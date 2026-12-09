//! Background worker: owns a `tokio` runtime and all I/O.
//!
//! The GUI thread never blocks on network/parse/download. It sends [`Command`]s
//! over a channel and receives [`Event`]s. The worker runs the
//! [`freecamp_core::pipeline::Pipeline`] for downloads and the protocol parsers
//! for fetches, translating everything into events.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use freecamp_core::bandcamp::download::DownloadFormat;
use freecamp_core::bandcamp::page::{parse_album_page, AlbumPage};
use freecamp_core::bandcamp::url::{classify_url, UrlKind};
use freecamp_core::collection::{parse_collection, CollectionItem};
use freecamp_core::config::Settings;
use freecamp_core::http::{build_client, ClientOptions};
use freecamp_core::pipeline::{FnReporter, Pipeline, Progress, RunOptions};

/// Commands the GUI sends to the worker.
#[derive(Debug, Clone)]
pub enum Command {
    /// Fetch releases from URLs (no download).
    Fetch { urls: Vec<String> },
    /// Fetch the signed-in user's purchased collection.
    FetchCollection,
    /// Start downloading the given URLs.
    Download {
        urls: Vec<String>,
        out_dir: String,
        pattern: String,
    },
    /// Download selected collection items.
    DownloadCollection(Vec<CollectionItem>),
    /// Stop the current download.
    Stop,
    /// Request a cover preview image by art id.
    Cover { art_id: u64 },
    /// Replace the worker's settings (after the user saves them).
    UpdateSettings(Box<Settings>),
    /// Quit the worker.
    Quit,
}

/// Events the worker sends to the GUI.
#[derive(Debug, Clone)]
pub enum Event {
    /// A URL was classified / had problems.
    Url {
        input: String,
        kind: String,
        notes: Vec<String>,
    },
    /// An album was discovered and added to the list.
    AlbumDiscovered {
        id: u64,
        title: String,
        artist: String,
        url: String,
        /// The Bandcamp page that led to this release (album link or artist page).
        source: String,
        is_free: bool,
        tracks: Vec<TrackRow>,
        art_id: Option<u64>,
        release_date: String,
    },
    /// A standalone track was discovered.
    TrackDiscovered {
        id: u64,
        title: String,
        artist: String,
        url: String,
        is_free: bool,
        art_id: Option<u64>,
        duration_secs: f64,
    },
    /// A log line.
    Log { level: LogLevel, message: String },
    /// Download progress for a named file (fraction 0..=1).
    Progress { name: String, fraction: f32 },
    /// A file finished.
    FileDone { name: String },
    /// A release finished.
    ReleaseDone { title: String, files: usize },
    /// The whole run finished.
    Finished { jobs: usize, files: usize },
    /// A per-job failure.
    Failed { title: String, message: String },
    /// A purchased collection item.
    CollectionItem {
        item_id: u64,
        item_type: String,
        title: String,
        download_url: Option<String>,
    },
    /// Fetch finished.
    FetchDone,
    /// Cover preview bytes (decoded on the UI thread).
    CoverBytes { art_id: u64, bytes: Option<Vec<u8>> },
}

/// A track row for the GUI list.
#[derive(Debug, Clone)]
pub struct TrackRow {
    pub number: u32,
    pub title: String,
    /// Track duration in seconds (0.0 when unknown).
    pub duration_secs: f64,
    pub is_free: bool,
    pub has_free_download: bool,
    pub is_available: bool,
    pub has_own_cover: bool,
    pub art_id: Option<u64>,
    pub selected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

/// The worker handle the GUI holds.
pub struct Worker {
    tx: tokio::sync::mpsc::UnboundedSender<Command>,
}

impl Worker {
    /// Spawn the worker thread. Returns the handle and the event receiver.
    pub fn spawn(settings: Settings) -> (Self, tokio::sync::mpsc::UnboundedReceiver<Event>) {
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<Command>();
        let (ev_tx, ev_rx) = tokio::sync::mpsc::unbounded_channel::<Event>();

        std::thread::Builder::new()
            .name("freecamp-worker".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("worker runtime");
                rt.block_on(run_worker(settings, cmd_rx, ev_tx));
            })
            .expect("spawn worker thread");

        (Self { tx: cmd_tx }, ev_rx)
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }
}

async fn run_worker(
    mut settings: Settings,
    mut cmd_rx: tokio::sync::mpsc::UnboundedReceiver<Command>,
    ev_tx: tokio::sync::mpsc::UnboundedSender<Event>,
) {
    while let Some(cmd) = cmd_rx.recv().await {
        match cmd {
            Command::Fetch { urls } => {
                handle_fetch(&settings, &urls, &ev_tx).await;
                let _ = ev_tx.send(Event::FetchDone);
            }
            Command::FetchCollection => {
                handle_fetch_collection(&settings, &ev_tx).await;
            }
            Command::Download {
                urls,
                out_dir,
                pattern,
            } => {
                handle_download(&settings, &urls, &out_dir, &pattern, &ev_tx).await;
            }
            Command::DownloadCollection(items) => {
                handle_collection_download(&settings, &items, &ev_tx).await;
            }
            Command::Stop => {
                STOP.store(true, Ordering::SeqCst);
                if let Some(c) = COLLECTION_CANCEL.get() {
                    c.cancel();
                }
            }
            Command::Cover { art_id } => {
                handle_cover(art_id, &ev_tx).await;
            }
            Command::UpdateSettings(next) => {
                settings = *next;
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: "settings updated".to_string(),
                });
            }
            Command::Quit => break,
        }
    }
}

static STOP: AtomicBool = AtomicBool::new(false);

static COLLECTION_CANCEL: std::sync::OnceLock<freecamp_core::download::CancelFlag> =
    std::sync::OnceLock::new();

async fn handle_fetch_collection(
    settings: &Settings,
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
) {
    let client = match make_client(settings, true) {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            return;
        }
    };
    let account = match client
        .get("https://bandcamp.com/account")
        .send()
        .await
        .and_then(|r| r.error_for_status())
    {
        Ok(r) => r,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection: {e} (identity cookie required)"),
            });
            return;
        }
    };
    let account_html = match account.text().await {
        Ok(h) => h,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection read: {e}"),
            });
            return;
        }
    };
    // The owner download links render on the public fan page, not /account.
    let decoded = account_html.replace("&quot;", "\"");
    let username = decoded
        .find("\"username\":\"")
        .and_then(|p| {
            let rest = &decoded[p + 12..];
            rest.find('\"').map(|e| rest[..e].to_string())
        })
        .unwrap_or_default();
    let collection_url = if username.is_empty() {
        "https://bandcamp.com/account".to_string()
    } else {
        format!("https://bandcamp.com/{username}")
    };
    let resp = match client
        .get(&collection_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
    {
        Ok(r) => r,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection {collection_url}: {e}"),
            });
            return;
        }
    };
    let html = match resp.text().await {
        Ok(h) => h,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection read: {e}"),
            });
            return;
        }
    };
    match parse_collection(&html) {
        Ok(items) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Info,
                message: format!("collection: {} item(s)", items.len()),
            });
            for it in items {
                let _ = ev_tx.send(Event::CollectionItem {
                    item_id: it.item_id,
                    item_type: it.item_type,
                    title: it.title,
                    download_url: it.download_url,
                });
            }
        }
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Warn,
                message: format!("collection parse: {e}"),
            });
        }
    }
}

fn collection_safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

async fn handle_collection_download(
    settings: &Settings,
    items: &[CollectionItem],
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
) {
    let client = match make_client(settings, true) {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            return;
        }
    };
    let cancel = COLLECTION_CANCEL.get_or_init(freecamp_core::download::CancelFlag::new);
    cancel.reset();
    let format = DownloadFormat::from_name(&settings.free.format).unwrap_or(DownloadFormat::Flac);
    let out_dir = std::path::PathBuf::from(&settings.download_path);
    let mut files = 0usize;
    let mut jobs = 0usize;
    for it in items {
        if cancel.is_cancelled() {
            break;
        }
        let Some(page_url) = it.download_url.as_deref() else {
            continue;
        };
        jobs += 1;
        let title = if it.title.trim().is_empty() {
            format!("item-{}", it.item_id)
        } else {
            it.title.clone()
        };
        let dir = out_dir.join(collection_safe(&title));
        if let Err(e) = tokio::fs::create_dir_all(&dir).await {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("mkdir {}: {e}", dir.display()),
            });
            continue;
        }
        let direct =
            match freecamp_core::free::resolve_collection_download_url(&client, page_url, format)
                .await
            {
                Ok(u) => u,
                Err(e) => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Error,
                        message: format!("resolve {title}: {e}"),
                    });
                    continue;
                }
            };
        let dest = dir.join(format!("{}.zip", collection_safe(&title)));
        let opts = freecamp_core::download::DownloadOptions {
            connections: settings.download.max_connections_per_file.max(1),
            resume: settings.download.resume,
            delete_incomplete_on_failure: settings.download.delete_incomplete_on_failure,
        };
        let _ = ev_tx.send(Event::Progress {
            name: title.clone(),
            fraction: 0.01,
        });
        match freecamp_core::download::download_file(&client, &direct, &dest, &opts, cancel).await {
            Ok(_) => {
                let is_zip = tokio::fs::read(&dest)
                    .await
                    .map(|b| b.len() >= 4 && &b[0..4] == b"PK\x03\x04")
                    .unwrap_or(false);
                if is_zip {
                    match freecamp_core::archive::unpack(&dest, &dir) {
                        Ok(unpacked) => {
                            let _ = tokio::fs::remove_file(&dest).await;
                            files += unpacked.len();
                            for f in unpacked {
                                let _ = ev_tx.send(Event::FileDone {
                                    name: f.display().to_string(),
                                });
                            }
                        }
                        Err(e) => {
                            let _ = ev_tx.send(Event::Log {
                                level: LogLevel::Warn,
                                message: format!("unpack {title}: {e}"),
                            });
                        }
                    }
                } else {
                    files += 1;
                    let _ = ev_tx.send(Event::FileDone {
                        name: dest.display().to_string(),
                    });
                }
                let _ = ev_tx.send(Event::Progress {
                    name: title.clone(),
                    fraction: 1.0,
                });
                let _ = ev_tx.send(Event::ReleaseDone { title, files: 1 });
            }
            Err(e) => {
                let _ = ev_tx.send(Event::Failed {
                    title,
                    message: e.to_string(),
                });
            }
        }
    }
    let _ = ev_tx.send(Event::Finished { jobs, files });
}

fn make_client(settings: &Settings, use_identity: bool) -> freecamp_core::Result<reqwest::Client> {
    // Identity is the only cookie needed; load it from the encrypted store.
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let identity = if use_identity {
        freecamp_core::auth::load_identity(&exe_dir)
    } else {
        None
    };
    let opts = ClientOptions {
        identity,
        ..Default::default()
    };
    let _ = settings;
    build_client(&opts)
}

async fn handle_fetch(
    settings: &Settings,
    urls: &[String],
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
) {
    let client = match make_client(settings, true) {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            return;
        }
    };

    for raw in urls {
        let norm = classify_url(raw);
        let _ = ev_tx.send(Event::Url {
            input: raw.clone(),
            kind: format!("{:?}", norm.kind),
            notes: norm.notes.clone(),
        });
        for n in &norm.notes {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Warn,
                message: format!("{raw}: {n}"),
            });
        }
        match norm.kind {
            UrlKind::Track | UrlKind::Album => match fetch_page(&client, norm.url.as_str()).await {
                Ok(page) => emit_page(&page, norm.url.as_str(), ev_tx),
                Err(e) => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Error,
                        message: format!("fetch {}: {e}", norm.url),
                    });
                }
            },
            UrlKind::Music | UrlKind::Band => {
                match fetch_discography(&client, norm.url.as_str()).await {
                    Ok(rels) => {
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Info,
                            message: format!("found {} release(s)", rels.len()),
                        });
                        for rel in rels {
                            if let Ok(page) = fetch_page(&client, &rel.url).await {
                                emit_page(&page, norm.url.as_str(), ev_tx);
                            }
                        }
                    }
                    Err(e) => {
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Error,
                            message: format!("discography {}: {e}", norm.url),
                        });
                    }
                }
            }
            UrlKind::Download => {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: format!("download link: {raw}"),
                });
            }
            UrlKind::Unknown => {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Warn,
                    message: format!("unrecognised url: {raw}"),
                });
            }
        }
    }
}

fn emit_page(page: &AlbumPage, source: &str, ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>) {
    use freecamp_core::model::ReleaseKind;
    let tracks: Vec<TrackRow> = page
        .to_tracks()
        .iter()
        .map(|t| TrackRow {
            number: t.number,
            title: t.title.clone(),
            duration_secs: t.duration_secs,
            is_free: t.is_free,
            has_free_download: t.has_free_download,
            is_available: t.is_available,
            has_own_cover: t.artwork.as_ref().map(|a| a.is_distinct).unwrap_or(false),
            art_id: t.artwork.as_ref().map(|a| a.art_id),
            selected: false,
        })
        .collect();
    match page.release_kind {
        ReleaseKind::Track => {
            let _ = ev_tx.send(Event::TrackDiscovered {
                id: page.id,
                title: page.title.clone(),
                artist: page.artist.clone(),
                url: page.url.clone(),
                is_free: page.is_free,
                art_id: page.art_id,
                duration_secs: tracks.first().map(|t| t.duration_secs).unwrap_or(0.0),
            });
        }
        ReleaseKind::Album => {
            let _ = ev_tx.send(Event::AlbumDiscovered {
                id: page.id,
                title: page.title.clone(),
                artist: page.artist.clone(),
                url: page.url.clone(),
                source: source.to_string(),
                is_free: page.is_free,
                tracks,
                art_id: page.art_id,
                release_date: page.release_date.clone().unwrap_or_default(),
            });
        }
    }
}

async fn fetch_page(client: &reqwest::Client, url: &str) -> freecamp_core::Result<AlbumPage> {
    let resp = client.get(url).send().await?;
    let resp = resp.error_for_status()?;
    let html = resp.text().await?;
    parse_album_page(&html)
}

async fn fetch_discography(
    client: &reqwest::Client,
    url: &str,
) -> freecamp_core::Result<Vec<freecamp_core::bandcamp::discography::LabelRelease>> {
    let resp = client.get(url).send().await?;
    let resp = resp.error_for_status()?;
    let html = resp.text().await?;
    freecamp_core::bandcamp::discography::parse_discography(&html)
}

async fn handle_cover(art_id: u64, ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>) {
    let client = match make_client(&Settings::default(), false) {
        Ok(c) => c,
        Err(_) => {
            let _ = ev_tx.send(Event::CoverBytes {
                art_id,
                bytes: None,
            });
            return;
        }
    };
    let url = freecamp_core::artwork::preview_url(art_id);
    let bytes = async {
        let resp = client.get(&url).send().await.ok()?;
        let b = resp.bytes().await.ok()?;
        Some(b.to_vec())
    }
    .await;
    let _ = ev_tx.send(Event::CoverBytes { art_id, bytes });
}

async fn handle_download(
    settings: &Settings,
    urls: &[String],
    out_dir: &str,
    pattern: &str,
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
) {
    STOP.store(false, Ordering::SeqCst);
    let client = match make_client(settings, true) {
        Ok(c) => Arc::new(c),
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            return;
        }
    };

    let mut s = settings.clone();
    s.download_path = out_dir.to_string();
    if !pattern.is_empty() {
        s.pattern = pattern.to_string();
    }
    let opts = RunOptions {
        settings: s,
        free: freecamp_core::free::FreeOptions::default(),
        out_dir: PathBuf::from(out_dir),
        state_file: PathBuf::from(out_dir).join(".freecamp-state.json"),
    };

    let ev = ev_tx.clone();
    let reporter = Arc::new(FnReporter::new(move |p: Progress| match p {
        Progress::Log { level, message } => {
            let lvl = match level {
                freecamp_core::pipeline::LogLevel::Info => LogLevel::Info,
                freecamp_core::pipeline::LogLevel::Warn => LogLevel::Warn,
                freecamp_core::pipeline::LogLevel::Error => LogLevel::Error,
            };
            let _ = ev.send(Event::Log {
                level: lvl,
                message,
            });
        }
        Progress::Resolving { title } => {
            let _ = ev.send(Event::Log {
                level: LogLevel::Info,
                message: format!("resolve: {title}"),
            });
        }
        Progress::Downloading { name } => {
            let _ = ev.send(Event::Progress {
                name,
                fraction: 0.0,
            });
        }
        Progress::Done { name } => {
            let _ = ev.send(Event::FileDone { name });
        }
        Progress::ReleaseDone { title, files } => {
            let _ = ev.send(Event::ReleaseDone { title, files });
        }
        Progress::Failed { title, message } => {
            let _ = ev.send(Event::Failed { title, message });
        }
        Progress::Finished { jobs, files } => {
            let _ = ev.send(Event::Finished { jobs, files });
        }
        _ => {}
    }));

    let pipeline = Pipeline::new(client.as_ref().clone(), opts, reporter);
    let p2 = pipeline.clone();
    tokio::spawn(async move {
        loop {
            if STOP.load(Ordering::SeqCst) {
                p2.cancel();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    });

    match pipeline.run(urls).await {
        Ok(_) => {}
        Err(freecamp_core::Error::Cancelled) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Warn,
                message: "cancelled".into(),
            });
        }
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: e.to_string(),
            });
        }
    }
}

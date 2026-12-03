//! Background worker: owns a `tokio` runtime and all I/O.
//!
//! The GUI thread never blocks on network/parse/download. It sends [`Command`]s
//! over a channel and receives [`Event`]s. The worker runs the
//! [`freecamp_core::pipeline::Pipeline`] for downloads and the protocol parsers
//! for fetches, translating everything into events.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use freecamp_core::bandcamp::page::{parse_album_page, AlbumPage};
use freecamp_core::bandcamp::url::{classify_url, UrlKind};
use freecamp_core::config::Settings;
use freecamp_core::http::{build_client, ClientOptions};
use freecamp_core::pipeline::{FnReporter, Pipeline, Progress, RunOptions};

/// Commands the GUI sends to the worker.
#[derive(Debug, Clone)]
pub enum Command {
    /// Fetch releases from URLs (no download).
    Fetch { urls: Vec<String> },
    /// Start downloading the given URLs.
    Download {
        urls: Vec<String>,
        out_dir: String,
        pattern: String,
    },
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
        is_free: bool,
        tracks: Vec<TrackRow>,
        art_id: Option<u64>,
    },
    /// A standalone track was discovered.
    TrackDiscovered {
        id: u64,
        title: String,
        artist: String,
        url: String,
        is_free: bool,
        art_id: Option<u64>,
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
            Command::Download {
                urls,
                out_dir,
                pattern,
            } => {
                handle_download(&settings, &urls, &out_dir, &pattern, &ev_tx).await;
            }
            Command::Stop => {
                STOP.store(true, Ordering::SeqCst);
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

fn make_client(settings: &Settings) -> freecamp_core::Result<reqwest::Client> {
    // Identity is the only cookie needed; load it from the encrypted store.
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let identity = freecamp_core::auth::load_identity(&exe_dir);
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
    let client = match make_client(settings) {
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
                Ok(page) => emit_page(&page, ev_tx),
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
                                emit_page(&page, ev_tx);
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
            UrlKind::Unknown => {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Warn,
                    message: format!("unrecognised url: {raw}"),
                });
            }
        }
    }
}

fn emit_page(page: &AlbumPage, ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>) {
    use freecamp_core::model::ReleaseKind;
    let tracks: Vec<TrackRow> = page
        .to_tracks()
        .iter()
        .map(|t| TrackRow {
            number: t.number,
            title: t.title.clone(),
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
            });
        }
        ReleaseKind::Album => {
            let _ = ev_tx.send(Event::AlbumDiscovered {
                id: page.id,
                title: page.title.clone(),
                artist: page.artist.clone(),
                url: page.url.clone(),
                is_free: page.is_free,
                tracks,
                art_id: page.art_id,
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
    let client = match make_client(&Settings::default()) {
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
    let client = match make_client(settings) {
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

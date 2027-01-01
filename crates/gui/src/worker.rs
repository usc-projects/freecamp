//! Background worker: owns a `tokio` runtime and all I/O.
//!
//! The GUI thread never blocks on network/parse/download. It sends [`Command`]s
//! over a channel and receives [`Event`]s. The worker runs the
//! [`freecamp_core::pipeline::Pipeline`] for downloads and the protocol parsers
//! for fetches, translating everything into events.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use freecamp_core::bandcamp::download::DownloadFormat;
use freecamp_core::bandcamp::enrich::{enrich_tracks, EnrichOptions};
use freecamp_core::bandcamp::page::{parse_album_page, AlbumPage};
use freecamp_core::bandcamp::url::{classify_url, UrlKind};
use freecamp_core::collection::{
    extract_fan_id, fetch_collection_items_page, resolve_fresh_collection_links,
    CollectionIdentity, CollectionItem, CollectionItemsPage, FreshLinkOutcome,
    COLLECTION_FIRST_TOKEN,
};
use freecamp_core::config::Settings;
use freecamp_core::download::{download_file_observed, CancelFlag, FileProgress};
use freecamp_core::http::{build_client, ClientOptions};
use freecamp_core::ledger::{CollectionRef, CollectionStateRow, JobSeed, JobState, Ledger};
use freecamp_core::model::{DescriptionState, LicenceKind, QualitySource, Track as ModelTrack};
use freecamp_core::pipeline::{FnReporter, JobRequest, Pipeline, Progress, RunOptions};

/// Detailed fetch statistics for a completed fetch session.
#[derive(Debug, Clone, Default)]
pub struct FetchStats {
    /// Unique identifier for this fetch operation.
    pub fetch_id: u64,
    /// Total releases discovered in discography/listing.
    pub discovered: usize,
    /// Pages successfully fetched and parsed.
    pub pages_fetched: usize,
    /// Pages that failed to fetch or parse.
    pub pages_failed: usize,
    /// Album releases emitted to GUI.
    pub albums_emitted: usize,
    /// Standalone tracks emitted to GUI.
    pub tracks_emitted: usize,
    /// Errors with URLs and reasons.
    pub errors: Vec<(String, String)>,
}

/// One download job request from the GUI selection.
#[derive(Debug, Clone)]
pub struct DownloadItem {
    pub url: String,
    /// Restrict an album to these track numbers (None = all tracks).
    pub only_tracks: Option<Vec<u32>>,
}

/// Bandcamp account/session state shown in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthState {
    #[default]
    NotLoggedIn,
    LoggingIn,
    CaptchaRequired,
    /// Waiting for the user to paste the emailed confirmation link.
    WaitingEmailConfirmation,
    VerifyingSession,
    LoggedIn,
    LoginFailed,
}

/// Commands the GUI sends to the worker.
#[derive(Debug, Clone)]
pub enum Command {
    /// Fetch releases from URLs (no download).
    Fetch { fetch_id: u64, urls: Vec<String> },
    /// GUI reports acceptance statistics for a fetch operation.
    FetchAccepted {
        fetch_id: u64,
        albums_accepted: usize,
        tracks_accepted: usize,
        duplicates_skipped: usize,
        list_limit_rejected: usize,
        emitted_albums: usize,
        emitted_tracks: usize,
    },
    /// Fetch the signed-in user's purchased collection.
    FetchCollection,
    /// Start downloading the given items (selection-honouring).
    Download {
        items: Vec<DownloadItem>,
        out_dir: String,
        pattern: String,
    },
    /// Download selected collection items.
    DownloadCollection(Vec<CollectionItem>),
    /// Pause current transfers (queue + partials preserved).
    Pause,
    /// Resume paused transfers.
    Resume,
    /// Legacy alias for Pause (principal control is Pause/Resume).
    Stop,
    /// Request a cover preview image by art id.
    Cover { art_id: u64 },
    /// Log in with credentials on a worker-owned session (the same
    /// HTTP client + Cookie Jar is kept for CAPTCHA retries and the
    /// 2FA confirmation link). The password transits only through the
    /// worker task/channel and is never logged or persisted.
    Login { username: String, password: String },
    /// Confirm a pending login with the `login_confirmed` link pasted
    /// from the user's email. The link is a credential: never logged.
    ConfirmLoginLink { url: String },
    /// Log out: clear the stored identity and any pending login
    /// session. Local collection data is untouched.
    Logout,
    /// Replace the worker's settings (after the user saves them).
    UpdateSettings(Box<Settings>),
    /// Graceful shutdown: stop accepting jobs, pause transfers, persist
    /// state, checkpoint the ledger, then acknowledge via
    /// [`Event::ShutdownAck`] and terminate the worker thread.
    Shutdown,
    /// Quit the worker (legacy; no acknowledgement).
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
        fetch_id: u64,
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
        licence_kind: LicenceKind,
        license_name: Option<String>,
        copyright_notice: Option<String>,
        acquisition: freecamp_core::model::AcquisitionKind,
        price: Option<f64>,
        currency: Option<String>,
        is_preorder: bool,
        subscriber_only: bool,
        has_package_artwork: bool,
        has_packages: bool,
    },
    /// A standalone track was discovered.
    TrackDiscovered {
        fetch_id: u64,
        id: u64,
        title: String,
        artist: String,
        url: String,
        is_free: bool,
        art_id: Option<u64>,
        duration_secs: f64,
        licence_kind: LicenceKind,
        license_name: Option<String>,
    },
    /// A log line.
    Log { level: LogLevel, message: String },
    /// Download progress for a named file (fraction 0..=1).
    Progress { name: String, fraction: f32 },
    /// Real byte progress (stable release/track identity, never just a path).
    Bytes {
        release_key: String,
        track_key: String,
        artwork: bool,
        name: String,
        received: u64,
        total: u64,
    },
    /// A transfer finished. `artwork=true` must never count as a track.
    FileDone {
        release_key: String,
        track_key: String,
        artwork: bool,
        name: String,
    },
    /// Measured audio properties from a completed file (Stage 3D).
    TrackQuality {
        release_key: String,
        track_key: String,
        sample_rate_hz: Option<u32>,
        bit_depth: Option<u8>,
        sample_rate_source: QualitySource,
        bit_depth_source: QualitySource,
    },
    /// A release finished (stable release identity).
    ReleaseDone {
        release_key: String,
        title: String,
        files: usize,
    },
    /// The whole run finished.
    Finished { jobs: usize, files: usize },
    /// A per-job failure (stable release identity).
    Failed {
        release_key: String,
        title: String,
        message: String,
    },
    /// A purchased collection item (stable identity:
    /// account + item_id + item_type; tralbum_id may be 0 = unknown).
    /// `download_url` is the transient signed owner link, if exposed.
    CollectionItem {
        account: String,
        item_id: u64,
        item_type: String,
        tralbum_id: u64,
        canonical_url: Option<String>,
        title: String,
        artist: Option<String>,
        download_url: Option<String>,
    },
    /// A collection fetch finished and persisted to the ledger;
    /// `known_total` is the recomputed persisted membership count.
    /// The GUI reloads its rows from the ledger (signed download
    /// URLs are never carried by collection rows).
    CollectionFetchDone { account: String, known_total: i64 },
    /// A collection fetch attempt ended (success or failure). Always
    /// sent after `CollectionFetchDone` when applicable, so the GUI
    /// can clear its in-flight guard on error paths too.
    CollectionFetchFinished,
    /// Detailed fetch statistics for the completed fetch session.
    FetchStats {
        /// Unique identifier for this fetch operation.
        fetch_id: u64,
        /// Total releases discovered in discography/listing.
        discovered: usize,
        /// Pages successfully fetched and parsed.
        pages_fetched: usize,
        /// Pages that failed to fetch or parse.
        pages_failed: usize,
        /// Album releases emitted to GUI.
        albums_emitted: usize,
        /// Standalone tracks emitted to GUI.
        tracks_emitted: usize,
        /// Errors with URLs and reasons.
        errors: Vec<(String, String)>,
    },
    /// GUI acceptance statistics for a fetch operation.
    FetchAccepted {
        fetch_id: u64,
        albums_accepted: usize,
        tracks_accepted: usize,
        duplicates_skipped: usize,
        list_limit_rejected: usize,
        emitted_albums: usize,
        emitted_tracks: usize,
    },
    /// Fetch finished (simple completion signal).
    FetchDone { fetch_id: u64 },
    /// Graceful shutdown completed; worker terminates after this.
    ShutdownAck,
    /// Cover preview bytes (decoded on the UI thread).
    CoverBytes { art_id: u64, bytes: Option<Vec<u8>> },
    /// Account/session state changed (Settings block). `message` is a
    /// sanitized, user-facing explanation (never credentials/tokens).
    AuthState {
        state: AuthState,
        username: Option<String>,
        message: Option<String>,
    },
}

/// A track row for the GUI list.
#[derive(Debug, Clone, Default)]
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
    pub title_link: Option<String>,
    pub selected: bool,
    pub dl_state: RowDlState,
    pub dl_received: u64,
    pub dl_total: u64,
    /// Numbering-gap placeholder (display-only, never selectable/actionable).
    pub is_placeholder: bool,
    /// Restored-unverified marker (standalone tracks: persisted via
    /// the snapshot entry's `needs_update`; cleared on fresh fetch).
    pub needs_update: bool,
    /// Track-page description enrichment (Stage 3C; display is later UI work).
    pub description: Option<String>,
    pub description_state: DescriptionState,
    pub licence_kind: LicenceKind,
    pub license_name: Option<String>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub sample_rate_source: QualitySource,
    pub bit_depth_source: QualitySource,
    // ---- Stage 3E status inputs ----
    pub artist: Option<String>,
    pub can_stream: bool,
    pub official_download: Option<bool>,
    pub unreleased: bool,
    pub copyright_notice: Option<String>,
}

/// Per-row download state (Stage 2 table badges; icons/colours are Stage 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowDlState {
    #[default]
    Idle,
    Downloading,
    Paused,
    Completed,
    Failed,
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
    finished_rx: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Worker {
    /// Spawn the worker thread. Returns the handle and the event receiver.
    pub fn spawn(settings: Settings) -> (Self, tokio::sync::mpsc::UnboundedReceiver<Event>) {
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<Command>();
        let (ev_tx, ev_rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();

        std::thread::Builder::new()
            .name("freecamp-worker".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("worker runtime");
                rt.block_on(run_worker(settings, cmd_rx, ev_tx));
                let _ = done_tx.send(());
            })
            .expect("spawn worker thread");

        (
            Self {
                tx: cmd_tx,
                finished_rx: Mutex::new(done_rx),
            },
            ev_rx,
        )
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    /// Wait (bounded) for the worker thread to terminate.
    pub fn wait_finished(&self, timeout: std::time::Duration) -> bool {
        match self.finished_rx.lock() {
            Ok(rx) => rx.recv_timeout(timeout).is_ok(),
            Err(_) => false,
        }
    }
}

type SharedSettings = Arc<Mutex<Settings>>;
type ActiveFlags = Arc<Mutex<Vec<CancelFlag>>>;

fn register_flag(flags: &ActiveFlags, flag: CancelFlag) {
    if let Ok(mut v) = flags.lock() {
        v.push(flag);
    }
}

fn unregister_flag(flags: &ActiveFlags) {
    if let Ok(mut v) = flags.lock() {
        v.pop();
    }
}

fn ledger_for(_settings: &Settings) -> Option<Arc<Ledger>> {
    // Shared resolver: GUI and CLI land on the same ledger for a profile.
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let db = freecamp_core::config::ledger_path_for_exe(&exe_dir);
    match Ledger::open(&db) {
        Ok(l) => Some(Arc::new(l)),
        Err(_) => None,
    }
}

async fn run_worker(
    settings: Settings,
    mut cmd_rx: tokio::sync::mpsc::UnboundedReceiver<Command>,
    ev_tx: tokio::sync::mpsc::UnboundedSender<Event>,
) {
    let settings: SharedSettings = Arc::new(Mutex::new(settings));
    let active_flags: ActiveFlags = Arc::new(Mutex::new(Vec::new()));
    // The in-progress login session (one HTTP client + Cookie Jar),
    // kept between the credential submit and the pasted 2FA link.
    let pending_login: Arc<Mutex<Option<Arc<freecamp_core::auth::LoginSession>>>> =
        Arc::new(Mutex::new(None));
    let login_inflight = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let collection_inflight = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut tasks: tokio::task::JoinSet<()> = tokio::task::JoinSet::new();
    while let Some(cmd) = cmd_rx.recv().await {
        // Reap finished tasks so the set does not grow without bound.
        while let Some(res) = tasks.try_join_next() {
            if let Err(e) = res {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Warn,
                    message: format!("worker task ended: {e}"),
                });
            }
        }
        match cmd {
            Command::Shutdown => {
                // 1) Stop accepting new jobs (loop breaks below after the
                //    protocol) and pause active transfers cooperatively.
                if let Ok(v) = active_flags.lock() {
                    for f in v.iter() {
                        f.pause();
                    }
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: "shutdown: pausing transfers".to_string(),
                });
                // 2) Wait for tasks to observe pause and persist their
                //    .part sidecars / ledger states (bounded grace).
                wait_tasks(&mut tasks, std::time::Duration::from_secs(3)).await;
                // 3) Cancel stragglers (e.g. paused discovery waits), then
                //    wait again briefly before aborting what remains.
                if !tasks.is_empty() {
                    if let Ok(v) = active_flags.lock() {
                        for f in v.iter() {
                            f.cancel();
                        }
                    }
                    wait_tasks(&mut tasks, std::time::Duration::from_secs(5)).await;
                }
                if !tasks.is_empty() {
                    tasks.abort_all();
                    while tasks.join_next().await.is_some() {}
                }
                // 4) Checkpoint the ledger WAL into the database file.
                let snapshot = settings.lock().map(|s| s.clone()).unwrap_or_default();
                if let Some(ledger) = ledger_for(&snapshot) {
                    if let Err(e) = ledger.checkpoint() {
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Warn,
                            message: format!("shutdown checkpoint: {e}"),
                        });
                    }
                }
                // 5) Acknowledge, then terminate (thread signals completion
                //    to the GUI after the runtime stops).
                let _ = ev_tx.send(Event::ShutdownAck);
                break;
            }
            Command::Quit => break,
            Command::Pause | Command::Stop => {
                if let Ok(v) = active_flags.lock() {
                    for f in v.iter() {
                        f.pause();
                    }
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: "paused".to_string(),
                });
            }
            Command::Resume => {
                if let Ok(v) = active_flags.lock() {
                    for f in v.iter() {
                        f.resume();
                    }
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: "resumed".to_string(),
                });
            }
            Command::UpdateSettings(next) => {
                if let Ok(mut s) = settings.lock() {
                    *s = *next;
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: "settings updated".to_string(),
                });
            }
            job_cmd => match job_cmd {
                Command::Fetch { fetch_id, urls } => {
                    let st = Arc::clone(&settings);
                    let ev = ev_tx.clone();
                    tasks.spawn(async move {
                        let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                        handle_fetch(fetch_id, &snapshot, &urls, &ev).await;
                        let _ = ev.send(Event::FetchDone { fetch_id });
                    });
                }
                Command::FetchAccepted {
                    fetch_id,
                    albums_accepted,
                    tracks_accepted,
                    duplicates_skipped,
                    list_limit_rejected,
                    emitted_albums,
                    emitted_tracks,
                } => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Info,
                        message: format!(
                            "fetch accepted [{}]: albums_accepted={}, tracks_accepted={}, duplicates_skipped={}, list_limit_rejected={}, emitted_albums={}, emitted_tracks={}",
                            fetch_id,
                            albums_accepted,
                            tracks_accepted,
                            duplicates_skipped,
                            list_limit_rejected,
                            emitted_albums,
                            emitted_tracks
                        ),
                    });
                }
                Command::FetchCollection => {
                    use std::sync::atomic::Ordering;
                    if collection_inflight.swap(true, Ordering::SeqCst) {
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Warn,
                            message: "collection fetch already in progress".into(),
                        });
                    } else {
                        let st = Arc::clone(&settings);
                        let ev = ev_tx.clone();
                        let inflight = Arc::clone(&collection_inflight);
                        tasks.spawn(async move {
                            let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                            handle_fetch_collection(&snapshot, &ev).await;
                            inflight.store(false, Ordering::SeqCst);
                            let _ = ev.send(Event::CollectionFetchFinished);
                        });
                    }
                }
                Command::Download {
                    items,
                    out_dir,
                    pattern,
                } => {
                    let st = Arc::clone(&settings);
                    let ev = ev_tx.clone();
                    let flags = Arc::clone(&active_flags);
                    tasks.spawn(async move {
                        let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                        handle_download(&snapshot, &items, &out_dir, &pattern, &ev, &flags).await;
                    });
                }
                Command::DownloadCollection(items) => {
                    let st = Arc::clone(&settings);
                    let ev = ev_tx.clone();
                    let flags = Arc::clone(&active_flags);
                    tasks.spawn(async move {
                        let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                        handle_collection_download(&snapshot, &items, &ev, &flags).await;
                    });
                }
                Command::Cover { art_id } => {
                    let ev = ev_tx.clone();
                    tasks.spawn(async move {
                        handle_cover(art_id, &ev).await;
                    });
                }
                Command::Login { username, password } => {
                    use std::sync::atomic::Ordering;
                    if login_inflight.swap(true, Ordering::SeqCst) {
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Warn,
                            message: "login already in progress".into(),
                        });
                    } else {
                        let st = Arc::clone(&settings);
                        let ev = ev_tx.clone();
                        let pending = Arc::clone(&pending_login);
                        let inflight = Arc::clone(&login_inflight);
                        tasks.spawn(async move {
                            let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                            handle_login(&snapshot, username, &password, &ev, &pending).await;
                            inflight.store(false, Ordering::SeqCst);
                        });
                    }
                }
                Command::ConfirmLoginLink { url } => {
                    let st = Arc::clone(&settings);
                    let ev = ev_tx.clone();
                    let pending = Arc::clone(&pending_login);
                    tasks.spawn(async move {
                        let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                        handle_confirm_login_link(&snapshot, &url, &ev, &pending).await;
                    });
                }
                Command::Logout => {
                    let st = Arc::clone(&settings);
                    let ev = ev_tx.clone();
                    let pending = Arc::clone(&pending_login);
                    tasks.spawn(async move {
                        let snapshot = st.lock().map(|s| s.clone()).unwrap_or_default();
                        if let Ok(mut slot) = pending.lock() {
                            *slot = None;
                        }
                        let (storage, _exe) = auth_dirs(&snapshot);
                        freecamp_core::auth::clear_identity(&storage);
                        let _ = ev.send(Event::AuthState {
                            state: AuthState::NotLoggedIn,
                            username: None,
                            message: None,
                        });
                    });
                }
                _ => unreachable!("control commands handled above"),
            },
        }
    }
}

/// Wait until all tasks finish or the timeout elapses.
async fn wait_tasks(tasks: &mut tokio::task::JoinSet<()>, timeout: std::time::Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    while !tasks.is_empty() {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, tasks.join_next()).await {
            Ok(Some(_)) => continue,
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

/// Resolve (username, fan_id) for the signed-in account. The
/// username comes from the /account page data; the fan_id from the
/// `fan_data` object there, falling back to the public fan page.
/// Either may be missing when not signed in / not exposed.
async fn fetch_fan_account(client: &reqwest::Client) -> (String, Option<u64>) {
    let mut username = String::new();
    let mut fan_id = None;
    if let Ok(resp) = client.get("https://bandcamp.com/account").send().await {
        if resp.status().is_success() {
            if let Ok(html) = resp.text().await {
                let decoded = html.replace("&quot;", "\"");
                username = decoded
                    .find("\"username\":\"")
                    .and_then(|p| {
                        let rest = &decoded[p + 12..];
                        rest.find('"').map(|e| rest[..e].to_string())
                    })
                    .unwrap_or_default();
                fan_id = extract_fan_id(&decoded);
            }
        }
    }
    if fan_id.is_none() && !username.is_empty() {
        let url = format!("https://bandcamp.com/{username}");
        if let Ok(resp) = client.get(&url).send().await {
            if resp.status().is_success() {
                if let Ok(html) = resp.text().await {
                    fan_id = extract_fan_id(&html.replace("&quot;", "\""));
                }
            }
        }
    }
    (username, fan_id)
}

/// Persistable ledger `source_url` for a collection job: the public
/// canonical URL when known, else a stable identity string. Signed
/// download URLs are NEVER stored (they expire and are credentials).
fn collection_source_url(it: &CollectionItem) -> String {
    match &it.canonical_url {
        Some(u) if !u.is_empty() => u.clone(),
        _ => format!("collection:{}:{}", it.item_type, it.item_id),
    }
}

/// Whether the boundary-stop incremental enumeration may be used.
/// Permitted ONLY after a confirmed complete previous enumeration
/// with no interrupted fetch since (`enumeration_complete=true` as
/// read BEFORE this fetch's `begin`). Rows in `collection_items`
/// alone prove nothing: an interrupted initial fetch leaves rows
/// behind, and stopping at the first of them would never finish the
/// enumeration; likewise an interrupted incremental fetch leaves its
/// newest writes as false boundary markers. Any other state forces a
/// full safe enumeration to `more_available=false`.
fn collection_mode_incremental(prev_state: Option<&CollectionStateRow>) -> bool {
    matches!(prev_state, Some(st) if st.complete)
}

/// Token-paginated enumeration loop: each page is upserted as one
/// ledger transaction under `epoch`. In incremental mode the loop
/// stops (without writing) at the first item in `known` (snapshot
/// taken before `begin`); in full mode it runs to
/// `more_available=false`. Any page/upsert failure aborts with the
/// state left incomplete and prior batches persisted (stale-write
/// protection is enforced by the ledger's epoch checks).
async fn run_collection_enumeration<F, Fut>(
    mut fetch_page: F,
    ledger: &Ledger,
    account: &str,
    epoch: i64,
    incremental: bool,
    known: &HashSet<(u64, String)>,
) -> Result<(), String>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = freecamp_core::Result<CollectionItemsPage>>,
{
    let mut token = COLLECTION_FIRST_TOKEN.to_string();
    let mut sort_index: i64 = 0;
    loop {
        let page = fetch_page(token.clone()).await.map_err(|e| e.to_string())?;
        let (prefix, boundary) = if incremental {
            match page
                .items
                .iter()
                .position(|it| known.contains(&(it.item_id, it.item_type.clone())))
            {
                Some(pos) => (page.items[..pos].to_vec(), true),
                None => (page.items.clone(), false),
            }
        } else {
            (page.items.clone(), false)
        };
        if !prefix.is_empty() {
            let refs: Vec<CollectionRef> = prefix
                .iter()
                .enumerate()
                .map(|(i, it)| CollectionRef {
                    account: account.to_string(),
                    item_id: it.item_id as i64,
                    item_type: it.item_type.clone(),
                    tralbum_id: it.tralbum_id as i64,
                    canonical_url: it.canonical_url.clone(),
                    sort_index: sort_index + i as i64,
                    title: it.title.clone(),
                    artist: it.artist.clone(),
                    download_exposed: it.download_exposed,
                    last_seen_epoch: epoch,
                })
                .collect();
            sort_index += refs.len() as i64;
            ledger
                .upsert_collection_batch(account, epoch, &refs)
                .map_err(|e| e.to_string())?;
            // Persist stable tracklist fields (no URLs) for items
            // whose tracklist was exposed in this response.
            for it in &prefix {
                if let Some(tracks) = &it.tracks {
                    let track_refs: Vec<freecamp_core::ledger::CollectionTrackRef> = tracks
                        .iter()
                        .enumerate()
                        .map(|(i, t)| freecamp_core::ledger::CollectionTrackRef {
                            track_id: t.id as i64,
                            track_number: t.track_number,
                            title: t.title.clone(),
                            artist: t.artist.clone(),
                            duration_secs: t.duration_secs,
                            formats: t.formats.join(","),
                            sort_index: i as i64,
                        })
                        .collect();
                    ledger
                        .replace_collection_tracks(
                            account,
                            it.item_id as i64,
                            &it.item_type,
                            &track_refs,
                        )
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        if boundary || !page.more_available {
            return Ok(());
        }
        if page.items.is_empty() {
            return Err("collection fetch: empty page while more available".into());
        }
        if page.last_token.is_empty() || page.last_token == token {
            return Err("collection fetch: pagination token did not advance".into());
        }
        token = page.last_token;
    }
}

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
    let (username, fan_id) = fetch_fan_account(&client).await;
    if username.is_empty() {
        let (storage_dir, _exe_dir) = auth_dirs(settings);
        let has_identity = freecamp_core::auth::load_identity(&storage_dir).is_some();
        let message = if has_identity {
            "collection: saved Bandcamp session is invalid or expired; please log in again in Settings"
        } else {
            "collection: sign-in required (log in in Settings or save an identity)"
        };
        let _ = ev_tx.send(Event::Log {
            level: LogLevel::Error,
            message: message.into(),
        });
        if has_identity {
            let _ = ev_tx.send(Event::AuthState {
                state: AuthState::NotLoggedIn,
                username: None,
                message: Some("saved session invalid or expired — please log in again".into()),
            });
        }
        return;
    }
    let Some(fan_id) = fan_id else {
        let _ = ev_tx.send(Event::Log {
            level: LogLevel::Error,
            message: "collection: could not determine fan_id from the account page".into(),
        });
        return;
    };
    let Some(ledger) = ledger_for(settings) else {
        let _ = ev_tx.send(Event::Log {
            level: LogLevel::Error,
            message: "collection: ledger unavailable".into(),
        });
        return;
    };
    // Snapshot of previously known membership (before this fetch's
    // epoch) plus the PREVIOUS enumeration state, read before
    // `begin` clears `complete`. Incremental boundary-stop mode is
    // allowed only after a confirmed complete enumeration (see
    // `collection_mode_incremental`); an interrupted previous fetch
    // (initial or incremental) forces safe full recovery here.
    let known_existing = match ledger.read_collection_items(&username) {
        Ok(v) => v,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection: {e}"),
            });
            return;
        }
    };
    let known: HashSet<(u64, String)> = known_existing
        .iter()
        .map(|r| (r.item_id as u64, r.item_type.clone()))
        .collect();
    let prev_state = match ledger.read_collection_state(&username) {
        Ok(s) => s,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection: {e}"),
            });
            return;
        }
    };
    let incremental = collection_mode_incremental(prev_state.as_ref());
    let epoch = match ledger.begin_collection_fetch(&username) {
        Ok(e) => e,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection: {e}"),
            });
            return;
        }
    };
    let outcome = run_collection_enumeration(
        |token: String| {
            let client = &client;
            async move { fetch_collection_items_page(client, fan_id, &token, 100).await }
        },
        &ledger,
        &username,
        epoch,
        incremental,
        &known,
    )
    .await;
    match outcome {
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("collection fetch incomplete: {e}"),
            });
        }
        Ok(()) => match ledger.complete_collection_fetch(&username, epoch) {
            Ok(total) => {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: format!(
                        "collection: {total} item(s){}",
                        if incremental {
                            " (incremental update)"
                        } else {
                            " (full fetch)"
                        }
                    ),
                });
                let _ = ev_tx.send(Event::CollectionFetchDone {
                    account: username,
                    known_total: total,
                });
            }
            Err(e) => {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Error,
                    message: format!("collection: {e}"),
                });
            }
        },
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
    active_flags: &ActiveFlags,
) {
    let ledger = ledger_for(settings);
    let client = match make_client(settings, true) {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
            return;
        }
    };
    // Fresh links are resolved per item via search_items; that needs
    // the account fan_id (derived once, never persisted).
    let (_account, fan_id) = fetch_fan_account(&client).await;
    let Some(fan_id) = fan_id else {
        let _ = ev_tx.send(Event::Log {
            level: LogLevel::Error,
            message: "collection download: could not determine fan_id (sign-in required)".into(),
        });
        let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
        return;
    };
    let cancel = CancelFlag::new();
    register_flag(active_flags, cancel.clone());
    let format = DownloadFormat::from_name(&settings.free.format).unwrap_or(DownloadFormat::Flac);
    let format_label = if settings.free.format.trim().is_empty() {
        "FLAC".to_string()
    } else {
        settings.free.format.clone()
    };
    let out_dir = std::path::PathBuf::from(&settings.download_path);
    let mut files = 0usize;
    let mut jobs = 0usize;
    for it in items {
        if cancel.is_cancelled() {
            break;
        }
        if cancel.is_paused() {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Info,
                message: "paused".to_string(),
            });
            break;
        }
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
        let source_key = format!("collection:{}", it.item_id);
        jobs += 1;
        // Completed + directory still holds audio -> never re-download.
        let already = ledger.as_ref().map(|l| {
            l.find_completed_by_source(&source_key, &format_label)
                .map(|rows| {
                    !rows.is_empty()
                        && std::fs::read_dir(&dir)
                            .map(|mut rd| {
                                rd.any(|e| {
                                    e.map(|e| {
                                        e.path()
                                            .extension()
                                            .and_then(|x| x.to_str())
                                            .map(|x| {
                                                matches!(
                                                    x.to_lowercase().as_str(),
                                                    "mp3"
                                                        | "flac"
                                                        | "wav"
                                                        | "aiff"
                                                        | "m4a"
                                                        | "ogg"
                                                        | "opus"
                                                )
                                            })
                                            .unwrap_or(false)
                                    })
                                    .unwrap_or(false)
                                })
                            })
                            .unwrap_or(false)
                })
                .unwrap_or(false)
        });
        if already == Some(true) {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Info,
                message: format!("skip (done): {title}"),
            });
            continue;
        }
        // Fresh-link resolution via search_items: search by the
        // stored title, match by stable ids, hand the transient
        // redownload URL straight to the pagedata resolver. Nothing
        // here writes the Collection or stores the signed URL.
        let identity = CollectionIdentity {
            item_id: it.item_id,
            item_type: it.item_type.clone(),
            tralbum_id: it.tralbum_id,
        };
        let page_url =
            match resolve_fresh_collection_links(&client, fan_id, &identity, &it.title).await {
                FreshLinkOutcome::Resolved(links) => links.redownload_url,
                FreshLinkOutcome::NotFound => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Warn,
                        message: format!("resolve {title}: not found in collection search"),
                    });
                    continue;
                }
                FreshLinkOutcome::Ambiguous => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Warn,
                        message: format!("resolve {title}: ambiguous collection match"),
                    });
                    continue;
                }
                FreshLinkOutcome::FoundNoRedownloadUrl => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Warn,
                        message: format!("resolve {title}: no download link exposed"),
                    });
                    continue;
                }
                FreshLinkOutcome::ApiError(m) => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Error,
                        message: format!("resolve {title}: {m}"),
                    });
                    continue;
                }
            };
        let direct =
            match freecamp_core::free::resolve_collection_download_url(&client, &page_url, format)
                .await
            {
                Ok(u) => u,
                Err(_) => {
                    // The signed link may have expired between search and
                    // use: re-resolve ONCE via a fresh search_items call.
                    let retry_url =
                        match resolve_fresh_collection_links(&client, fan_id, &identity, &it.title)
                            .await
                        {
                            FreshLinkOutcome::Resolved(links) => Some(links.redownload_url),
                            _ => None,
                        };
                    match retry_url {
                        Some(u2) => {
                            match freecamp_core::free::resolve_collection_download_url(
                                &client, &u2, format,
                            )
                            .await
                            {
                                Ok(u) => u,
                                Err(_) => {
                                    let _ = ev_tx.send(Event::Log {
                                        level: LogLevel::Error,
                                        message: format!(
                                            "resolve {title}: download link expired/unavailable"
                                        ),
                                    });
                                    continue;
                                }
                            }
                        }
                        None => {
                            let _ = ev_tx.send(Event::Log {
                                level: LogLevel::Error,
                                message: format!(
                                    "resolve {title}: download link expired/unavailable"
                                ),
                            });
                            continue;
                        }
                    }
                }
            };
        let dest = dir.join(format!("{}.zip", collection_safe(&title)));
        let job_id = ledger.as_ref().and_then(|l| {
            l.upsert_job(&JobSeed {
                kind: "collection".into(),
                source_key: source_key.clone(),
                // Stable provenance only — never the signed URL.
                source_url: collection_source_url(it),
                format_label: format_label.clone(),
                dest_final: dest.clone(),
                dest_part: freecamp_core::download::part_path(&dest),
                etag: None,
                last_modified: None,
                total_size: None,
                state: JobState::Downloading,
            })
            .ok()
        });
        let opts = freecamp_core::download::DownloadOptions {
            connections: settings.download.max_connections_per_file.max(1),
            resume: settings.download.resume,
            delete_incomplete_on_failure: settings.download.delete_incomplete_on_failure,
            max_retries: settings.download.max_retries.max(1),
            retry_cooldown_secs: settings.download.retry_cooldown_secs,
            allow_html_page: true,
        };
        let _ = ev_tx.send(Event::Progress {
            name: title.clone(),
            fraction: 0.01,
        });
        let progress = FileProgress::new(&dest);
        let sampler = {
            let ev2 = ev_tx.clone();
            let p2 = progress.clone();
            let name2 = title.clone();
            let source_key2 = source_key.clone();
            tokio::spawn(async move {
                let mut last: Option<(u64, u64)> = None;
                loop {
                    let cur = (p2.received(), p2.total());
                    if last != Some(cur) {
                        let _ = ev2.send(Event::Bytes {
                            release_key: source_key2.clone(),
                            track_key: String::new(),
                            artwork: false,
                            name: name2.clone(),
                            received: cur.0,
                            total: cur.1,
                        });
                        last = Some(cur);
                    }
                    if p2.completed() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            })
            .abort_handle()
        };
        let dl = download_file_observed(&client, &direct, &dest, &opts, &cancel, progress).await;
        sampler.abort();
        match dl {
            Ok(()) => {
                let sha = freecamp_core::download::verify_media_file(&dest)
                    .ok()
                    .map(|i| i.sha256);
                let is_zip = std::fs::File::open(&dest)
                    .and_then(|mut f| {
                        use std::io::Read;
                        let mut h = [0u8; 4];
                        f.read_exact(&mut h).map(|_| h == *b"PK\x03\x04")
                    })
                    .unwrap_or(false);
                if is_zip {
                    match freecamp_core::archive::unpack(&dest, &dir) {
                        Ok(unpacked) => {
                            let _ = tokio::fs::remove_file(&dest).await;
                            files += unpacked.len();
                            for f in unpacked {
                                let _ = ev_tx.send(Event::FileDone {
                                    release_key: source_key.clone(),
                                    track_key: String::new(),
                                    artwork: false,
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
                        release_key: source_key.clone(),
                        track_key: String::new(),
                        artwork: false,
                        name: dest.display().to_string(),
                    });
                }
                if let (Some(l), Some(id)) = (&ledger, job_id) {
                    let _ = l.mark_completed(id, sha.as_deref(), None);
                }
                let _ = ev_tx.send(Event::Progress {
                    name: title.clone(),
                    fraction: 1.0,
                });
                let _ = ev_tx.send(Event::ReleaseDone {
                    release_key: source_key.clone(),
                    title,
                    files: 1,
                });
            }
            Err(freecamp_core::Error::Paused) => {
                if let (Some(l), Some(id)) = (&ledger, job_id) {
                    let _ = l.set_state(id, JobState::Paused);
                }
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: format!("paused: {title}"),
                });
                break;
            }
            Err(e) => {
                if let (Some(l), Some(id)) = (&ledger, job_id) {
                    let retryable = matches!(e, freecamp_core::Error::Http(_))
                        || e.to_string().contains("transient:");
                    let _ = l.set_state(
                        id,
                        if retryable {
                            JobState::Retryable
                        } else {
                            JobState::Failed
                        },
                    );
                }
                let _ = ev_tx.send(Event::Failed {
                    release_key: source_key.clone(),
                    title,
                    message: e.to_string(),
                });
            }
        }
    }
    unregister_flag(active_flags);
    let _ = ev_tx.send(Event::Finished { jobs, files });
}

type PendingLogin = Arc<Mutex<Option<Arc<freecamp_core::auth::LoginSession>>>>;

fn send_auth(
    ev: &tokio::sync::mpsc::UnboundedSender<Event>,
    state: AuthState,
    username: Option<String>,
    message: Option<String>,
) {
    let _ = ev.send(Event::AuthState {
        state,
        username,
        message,
    });
}

/// After an identity cookie arrives: verify the session against
/// `/account` FIRST, and only then persist the new identity
/// (a failed attempt never overwrites a previously saved session).
async fn finish_verified_login(
    settings: &Settings,
    session: &freecamp_core::auth::LoginSession,
    identity: &str,
    ev: &tokio::sync::mpsc::UnboundedSender<Event>,
    pending: &PendingLogin,
) {
    use freecamp_core::auth::SessionCheck;
    send_auth(ev, AuthState::VerifyingSession, None, None);
    match session.verify_session().await {
        Ok(SessionCheck::Valid { username }) => {
            let (storage_dir, _exe) = auth_dirs(settings);
            match freecamp_core::auth::save_identity(&storage_dir, identity) {
                Ok(()) => {
                    if let Ok(mut slot) = pending.lock() {
                        *slot = None;
                    }
                    send_auth(ev, AuthState::LoggedIn, username, None);
                }
                Err(e) => {
                    send_auth(
                        ev,
                        AuthState::LoginFailed,
                        None,
                        Some(format!("could not save session: {e}")),
                    );
                }
            }
        }
        Ok(SessionCheck::Invalid) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some("login session was not accepted by Bandcamp".into()),
            );
        }
        Err(e) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some(format!("session check failed: {e}")),
            );
        }
    }
}

async fn handle_login(
    settings: &Settings,
    username: String,
    password: &str,
    ev: &tokio::sync::mpsc::UnboundedSender<Event>,
    pending: &PendingLogin,
) {
    use freecamp_core::auth::{LoginAttempt, LoginSession};
    send_auth(ev, AuthState::LoggingIn, None, None);
    let session = match LoginSession::new() {
        Ok(s) => Arc::new(s),
        Err(e) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some(format!("login client: {e}")),
            );
            return;
        }
    };
    if let Ok(mut slot) = pending.lock() {
        *slot = Some(session.clone());
    }
    // CAPTCHA through the existing browser/proxy mechanism; the
    // solve runs on this worker task (GUI thread never blocks).
    let solve = |challenge: freecamp_core::auth::CaptchaChallenge| async move {
        send_auth(ev, AuthState::CaptchaRequired, None, None);
        let ch = freecamp_core::captcha::Challenge {
            host: challenge.host,
            sitekey: challenge.sitekey,
        };
        freecamp_core::captcha::solve_with(
            freecamp_core::browser::find()?,
            ch,
            std::time::Duration::from_secs(180),
        )
        .await
    };
    let outcome = freecamp_core::auth::run_login(&session, &username, password, solve, 3).await;
    match outcome {
        Ok(LoginAttempt::Success { identity }) => {
            finish_verified_login(settings, &session, &identity, ev, pending).await;
        }
        Ok(LoginAttempt::TwoFactorRequired) => {
            send_auth(
                ev,
                AuthState::WaitingEmailConfirmation,
                None,
                Some(
                    "Bandcamp sent a confirmation email. Paste the login_confirmed link from that email below."
                        .into(),
                ),
            );
        }
        Ok(LoginAttempt::InvalidCredentials) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some("invalid username or password".into()),
            );
        }
        Ok(LoginAttempt::CaptchaRejected) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some("CAPTCHA was rejected; press Log in and solve it again".into()),
            );
        }
        Ok(LoginAttempt::CaptchaCancelled) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some("CAPTCHA cancelled (browser closed or timed out)".into()),
            );
        }
        Ok(LoginAttempt::CsrfMissing) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some(
                    "could not read the login form; the server layout may have changed — manual identity paste still works"
                        .into(),
                ),
            );
        }
        Ok(LoginAttempt::UnknownResponse { status }) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some(format!("unexpected response from Bandcamp (HTTP {status})")),
            );
        }
        Ok(other) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some(format!("login did not complete: {other:?}")),
            );
        }
        Err(e) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some(format!("login network error: {e}")),
            );
        }
    }
}

async fn handle_confirm_login_link(
    settings: &Settings,
    url: &str,
    ev: &tokio::sync::mpsc::UnboundedSender<Event>,
    pending: &PendingLogin,
) {
    use freecamp_core::auth::LoginAttempt;
    let session = pending.lock().ok().and_then(|slot| slot.clone());
    let Some(session) = session else {
        send_auth(
            ev,
            AuthState::LoginFailed,
            None,
            Some("no login in progress; please log in again".into()),
        );
        return;
    };
    send_auth(ev, AuthState::VerifyingSession, None, None);
    match session.confirm_email_link(url).await {
        Ok(LoginAttempt::Success { identity }) => {
            finish_verified_login(settings, &session, &identity, ev, pending).await;
        }
        Ok(LoginAttempt::InvalidConfirmLink) => {
            // Stay in the waiting state so the user can paste a
            // corrected link; nothing was requested or stored.
            send_auth(
                ev,
                AuthState::WaitingEmailConfirmation,
                None,
                Some("link rejected: expected https://bandcamp.com/login_confirmed?…".into()),
            );
        }
        Ok(LoginAttempt::ConfirmLinkExpired) => {
            if let Ok(mut slot) = pending.lock() {
                *slot = None;
            }
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some(
                    "confirmation link expired or invalid; please log in again to receive a new email"
                        .into(),
                ),
            );
        }
        Ok(other) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some(format!("confirmation did not complete: {other:?}")),
            );
        }
        Err(e) => {
            send_auth(
                ev,
                AuthState::LoginFailed,
                None,
                Some(format!("confirmation network error: {e}")),
            );
        }
    }
}

/// Resolved `auth.dat` storage directory plus the executable
/// directory (legacy location), from the user's selected location.
fn auth_dirs(settings: &Settings) -> (PathBuf, PathBuf) {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let storage = freecamp_core::config::config_dir(settings.location, &exe_dir);
    (storage, exe_dir)
}

fn make_client(settings: &Settings, use_identity: bool) -> freecamp_core::Result<reqwest::Client> {
    // Identity is the only cookie needed; load it from the encrypted
    // store in the user's selected storage directory (portable:
    // `data/` next to the executable). The old executable-directory
    // location is never read or migrated.
    let (storage_dir, _exe_dir) = auth_dirs(settings);
    let identity = if use_identity {
        freecamp_core::auth::load_identity(&storage_dir)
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
    fetch_id: u64,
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
        let redacted_raw = freecamp_core::free::redact_signed_url_params(raw);
        let _ = ev_tx.send(Event::Url {
            input: redacted_raw.clone(),
            kind: format!("{:?}", norm.kind),
            notes: norm.notes.clone(),
        });
        for n in &norm.notes {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Warn,
                message: format!("{}: {}", redacted_raw, n),
            });
        }
        match norm.kind {
            UrlKind::Track | UrlKind::Album => match fetch_page(&client, norm.url.as_str()).await {
                Ok(page) => {
                    let mut tracks = page.to_tracks();
                    if !matches!(page.release_kind, freecamp_core::model::ReleaseKind::Track) {
                        // Bounded enrichment for direct album fetches only
                        // (discography bulk fetches stay unenriched).
                        let report = enrich_tracks(
                            &client,
                            &page.url,
                            page.acquisition,
                            page.minimum_price_nonzero,
                            &mut tracks,
                            &EnrichOptions::for_fetch(),
                        )
                        .await;
                        if report.fetched > 0 || report.failed > 0 {
                            let _ = ev_tx.send(Event::Log {
                                level: LogLevel::Info,
                                message: format!(
                                    "track enrichment {}: {} fetched, {} failed",
                                    page.title, report.fetched, report.failed
                                ),
                            });
                        }
                    }
                    emit_page(fetch_id, &page, norm.url.as_str(), tracks, ev_tx)
                }
                Err(e) => {
                    let _ = ev_tx.send(Event::Log {
                        level: LogLevel::Error,
                        message: format!(
                            "fetch {}: {e}",
                            freecamp_core::free::redact_signed_url_params(norm.url.as_str())
                        ),
                    });
                }
            },
            UrlKind::Music | UrlKind::Band => {
                // Track fetch statistics for this session
                let mut stats = FetchStats {
                    fetch_id,
                    discovered: 0,
                    pages_fetched: 0,
                    pages_failed: 0,
                    albums_emitted: 0,
                    tracks_emitted: 0,
                    errors: Vec::new(),
                };
                match fetch_discography(&client, norm.url.as_str()).await {
                    Ok(rels) => {
                        stats.discovered = rels.len();
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Info,
                            message: format!("found {} release(s)", rels.len()),
                        });
                        for rel in rels {
                            match fetch_page(&client, &rel.url).await {
                                Ok(page) => {
                                    stats.pages_fetched += 1;
                                    // Track what type of page it is
                                    match page.release_kind {
                                        freecamp_core::model::ReleaseKind::Album => {
                                            stats.albums_emitted += 1
                                        }
                                        freecamp_core::model::ReleaseKind::Track => {
                                            stats.tracks_emitted += 1
                                        }
                                    }
                                    // Bulk discography: no per-track enrichment.
                                    let tracks = page.to_tracks();
                                    emit_page(fetch_id, &page, norm.url.as_str(), tracks, ev_tx);
                                }
                                Err(e) => {
                                    stats.pages_failed += 1;
                                    stats.errors.push((rel.url.clone(), e.to_string()));
                                    let _ = ev_tx.send(Event::Log {
                                        level: LogLevel::Error,
                                        message: format!(
                                            "fetch page {}: {e}",
                                            freecamp_core::free::redact_signed_url_params(
                                                rel.url.as_str()
                                            )
                                        ),
                                    });
                                }
                            }
                        }
                    }
                    Err(e) => {
                        stats.errors.push((
                            freecamp_core::free::redact_signed_url_params(norm.url.as_str()),
                            e.to_string(),
                        ));
                        let _ = ev_tx.send(Event::Log {
                            level: LogLevel::Error,
                            message: format!(
                                "discography {}: {e}",
                                freecamp_core::free::redact_signed_url_params(norm.url.as_str())
                            ),
                        });
                    }
                }
                // Emit detailed stats before completion
                let _ = ev_tx.send(Event::FetchStats {
                    fetch_id: stats.fetch_id,
                    discovered: stats.discovered,
                    pages_fetched: stats.pages_fetched,
                    pages_failed: stats.pages_failed,
                    albums_emitted: stats.albums_emitted,
                    tracks_emitted: stats.tracks_emitted,
                    errors: stats.errors,
                });
            }
            UrlKind::Download => {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Info,
                    message: format!(
                        "download link: {}",
                        freecamp_core::free::redact_signed_url_params(raw)
                    ),
                });
            }
            UrlKind::Unknown => {
                let _ = ev_tx.send(Event::Log {
                    level: LogLevel::Warn,
                    message: format!(
                        "unrecognised url: {}",
                        freecamp_core::free::redact_signed_url_params(raw.as_str())
                    ),
                });
            }
        }
    }
}

fn emit_page(
    fetch_id: u64,
    page: &AlbumPage,
    source: &str,
    model_tracks: Vec<ModelTrack>,
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
) {
    use freecamp_core::model::ReleaseKind;
    let tracks: Vec<TrackRow> = model_tracks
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
            title_link: t.title_link.clone(),
            selected: false,
            dl_state: RowDlState::Idle,
            dl_received: 0,
            dl_total: 0,
            is_placeholder: t.is_placeholder,
            needs_update: false,
            description: t.description.clone(),
            description_state: t.description_state,
            licence_kind: t.licence_kind,
            license_name: t.license.as_ref().map(|l| l.name.clone()),
            sample_rate_hz: t.quality.sample_rate_hz,
            bit_depth: t.quality.bit_depth,
            sample_rate_source: t.sample_rate_source,
            bit_depth_source: t.bit_depth_source,
            artist: t.artist.clone(),
            can_stream: t.can_stream,
            official_download: t.official_download,
            unreleased: t.unreleased,
            copyright_notice: t.copyright_notice.clone(),
        })
        .collect();
    match page.release_kind {
        ReleaseKind::Track => {
            let _ = ev_tx.send(Event::TrackDiscovered {
                fetch_id,
                id: page.id,
                title: page.title.clone(),
                artist: page.artist.clone(),
                url: page.url.clone(),
                is_free: page.is_free,
                art_id: page.art_id,
                duration_secs: tracks.first().map(|t| t.duration_secs).unwrap_or(0.0),
                licence_kind: page.licence_kind,
                license_name: page.license.as_ref().map(|l| l.name.clone()),
            });
        }
        ReleaseKind::Album => {
            let _ = ev_tx.send(Event::AlbumDiscovered {
                fetch_id,
                id: page.id,
                title: page.title.clone(),
                artist: page.artist.clone(),
                url: page.url.clone(),
                source: source.to_string(),
                is_free: page.is_free,
                tracks,
                art_id: page.art_id,
                release_date: page.release_date.clone().unwrap_or_default(),
                licence_kind: page.licence_kind,
                license_name: page.license.as_ref().map(|l| l.name.clone()),
                copyright_notice: page.copyright_notice.clone(),
                acquisition: page.acquisition,
                price: page.price,
                currency: page.price_currency.clone(),
                is_preorder: page.is_preorder,
                subscriber_only: page.subscriber_only,
                has_package_artwork: page.packages.iter().any(|pk| !pk.artwork_ids.is_empty()),
                has_packages: !page.packages.is_empty(),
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
    items: &[DownloadItem],
    out_dir: &str,
    pattern: &str,
    ev_tx: &tokio::sync::mpsc::UnboundedSender<Event>,
    active_flags: &ActiveFlags,
) {
    let client = match make_client(settings, true) {
        Ok(c) => c,
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: format!("client: {e}"),
            });
            // Finished is emitted on every exit path (no stuck GUI state).
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
            return;
        }
    };

    let mut s = settings.clone();
    s.download_path = out_dir.to_string();
    if !pattern.is_empty() {
        s.pattern = pattern.to_string();
    }
    let ledger = ledger_for(&s);
    if ledger.is_none() {
        let _ = ev_tx.send(Event::Log {
            level: LogLevel::Warn,
            message: "download ledger unavailable (continuing without it)".to_string(),
        });
    }
    let free_opts = freecamp_core::free::FreeOptions {
        format: DownloadFormat::from_name(&s.free.format).unwrap_or(DownloadFormat::Flac),
        country: s.free.country.clone(),
        postcode: s.free.postcode.clone(),
        download: freecamp_core::download::DownloadOptions {
            connections: s.download.max_connections_per_file.max(1),
            resume: s.download.resume,
            delete_incomplete_on_failure: s.download.delete_incomplete_on_failure,
            max_retries: s.download.max_retries.max(1),
            retry_cooldown_secs: s.download.retry_cooldown_secs,
            allow_html_page: false,
        },
        ..Default::default()
    };
    let opts = RunOptions {
        settings: s,
        free: free_opts,
        out_dir: PathBuf::from(out_dir),
        state_file: PathBuf::from(out_dir).join(".freecamp-state.json"),
        ledger,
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
        Progress::Bytes {
            key,
            name,
            received,
            total,
        } => {
            let _ = ev.send(Event::Bytes {
                release_key: key.release,
                track_key: key.track,
                artwork: key.artwork,
                name,
                received,
                total,
            });
        }
        Progress::TrackQuality {
            key,
            sample_rate_hz,
            bit_depth,
            sample_rate_source,
            bit_depth_source,
            ..
        } => {
            let _ = ev.send(Event::TrackQuality {
                release_key: key.release,
                track_key: key.track,
                sample_rate_hz,
                bit_depth,
                sample_rate_source,
                bit_depth_source,
            });
        }
        Progress::StateChanged { title, state } => {
            let _ = ev.send(Event::Log {
                level: LogLevel::Info,
                message: format!("{title}: {state}"),
            });
        }
        Progress::Done { key, name } => {
            let _ = ev.send(Event::FileDone {
                release_key: key.release,
                track_key: key.track,
                artwork: key.artwork,
                name,
            });
        }
        Progress::ReleaseDone {
            release_key,
            title,
            files,
        } => {
            let _ = ev.send(Event::ReleaseDone {
                release_key,
                title,
                files,
            });
        }
        Progress::Failed {
            release_key,
            title,
            message,
        } => {
            let _ = ev.send(Event::Failed {
                release_key,
                title,
                message,
            });
        }
        Progress::Finished { jobs, files } => {
            let _ = ev.send(Event::Finished { jobs, files });
        }
        _ => {}
    }));

    let pipeline = Pipeline::new(client, opts, reporter);
    register_flag(active_flags, (*pipeline.control_flag()).clone());
    let requests: Vec<JobRequest> = items
        .iter()
        .map(|i| JobRequest {
            url: i.url.clone(),
            only_tracks: i.only_tracks.clone(),
        })
        .collect();
    let result = pipeline.run_items(&requests).await;
    unregister_flag(active_flags);
    match result {
        Ok(_) => {}
        Err(freecamp_core::Error::Cancelled) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Warn,
                message: "cancelled".into(),
            });
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
        }
        Err(freecamp_core::Error::Paused) => {
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
        }
        Err(e) => {
            let _ = ev_tx.send(Event::Log {
                level: LogLevel::Error,
                message: e.to_string(),
            });
            let _ = ev_tx.send(Event::Finished { jobs: 0, files: 0 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_source_url_never_uses_signed_download_url() {
        // Persisted job provenance must be stable and public: the
        // canonical URL when known, else the stable identity string.
        // A signed download_url (even if present on the row) must
        // never be written to the ledger.
        let mut it = CollectionItem {
            item_id: 15047877,
            item_type: "album".into(),
            download_url: Some("https://bandcamp.com/download?sig=SOURCESECRET".into()),
            canonical_url: Some("https://x.bandcamp.com/album/dios".into()),
            ..CollectionItem::default()
        };
        let stored = collection_source_url(&it);
        assert_eq!(stored, "https://x.bandcamp.com/album/dios");
        assert!(!stored.contains("SOURCESECRET"));
        it.canonical_url = None;
        let stored = collection_source_url(&it);
        assert_eq!(stored, "collection:album:15047877");
        assert!(!stored.contains("SOURCESECRET"));
    }

    // ---- Stage 5B.3.1: interrupted-enumeration recovery ----

    fn enum_page_item(id: u64) -> freecamp_core::collection::CollectionPageItem {
        freecamp_core::collection::CollectionPageItem {
            item_id: id,
            item_type: "album".into(),
            tralbum_id: id,
            tralbum_type: "a".into(),
            title: format!("Rel {id}"),
            artist: format!("Band {id}"),
            tracks: None,
            canonical_url: format!("https://x.bandcamp.com/album/rel-{id}"),
            download_exposed: false,
        }
    }

    fn enum_page(ids: &[u64], more: bool, token: &str) -> Result<CollectionItemsPage, String> {
        Ok(CollectionItemsPage {
            items: ids.iter().map(|&id| enum_page_item(id)).collect(),
            more_available: more,
            last_token: token.into(),
        })
    }

    /// Production fetch sequence with a scripted page source: known
    /// snapshot + previous state are read BEFORE `begin`, the mode
    /// comes from `collection_mode_incremental`, then the shared
    /// enumeration loop runs and completion is marked on success.
    async fn drive_collection_fetch(
        ledger: &Ledger,
        account: &str,
        pages: Vec<Result<CollectionItemsPage, String>>,
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> Result<(), String> {
        use std::collections::VecDeque;
        let known_existing = ledger.read_collection_items(account).unwrap();
        let known: HashSet<(u64, String)> = known_existing
            .iter()
            .map(|r| (r.item_id as u64, r.item_type.clone()))
            .collect();
        let prev_state = ledger.read_collection_state(account).unwrap();
        let incremental = collection_mode_incremental(prev_state.as_ref());
        let epoch = ledger.begin_collection_fetch(account).unwrap();
        let mut queue: VecDeque<Result<CollectionItemsPage, String>> = pages.into();
        let mut fetch = move |_token: String| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let item = queue.pop_front().unwrap_or_else(|| {
                Ok(CollectionItemsPage {
                    items: Vec::new(),
                    more_available: false,
                    last_token: String::new(),
                })
            });
            Box::pin(async move { item.map_err(freecamp_core::Error::other) })
                as std::pin::Pin<
                    Box<
                        dyn std::future::Future<Output = freecamp_core::Result<CollectionItemsPage>>
                            + Send,
                    >,
                >
        };
        run_collection_enumeration(&mut fetch, ledger, account, epoch, incremental, &known).await?;
        ledger
            .complete_collection_fetch(account, epoch)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn calls_counter() -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0))
    }

    fn ledger_ids(ledger: &Ledger, account: &str) -> HashSet<i64> {
        ledger
            .read_collection_items(account)
            .unwrap()
            .iter()
            .map(|r| r.item_id)
            .collect()
    }

    #[tokio::test]
    async fn interrupted_initial_fetch_recovers_by_full_enumeration() {
        let ledger = Ledger::open_memory().unwrap();
        // First attempt: two pages land, third fails mid-enumeration.
        let calls = calls_counter();
        let attempt = drive_collection_fetch(
            &ledger,
            "acct",
            vec![
                enum_page(&[50, 49], true, "t1"),
                enum_page(&[48, 47], true, "t2"),
                Err("network down".into()),
            ],
            calls,
        )
        .await;
        assert!(attempt.is_err());
        let st = ledger.read_collection_state("acct").unwrap().unwrap();
        assert!(!st.complete, "interrupted initial fetch stays incomplete");
        assert_eq!(ledger_ids(&ledger, "acct"), HashSet::from([50, 49, 48, 47]));
        // Recovery: previous state is incomplete, so the mode must be
        // FULL even though rows exist — enumeration runs past the
        // already-imported pages to the end (46, 45 included).
        let calls = calls_counter();
        drive_collection_fetch(
            &ledger,
            "acct",
            vec![
                enum_page(&[50, 49], true, "t1"),
                enum_page(&[48, 47], true, "t2"),
                enum_page(&[46, 45], false, ""),
            ],
            calls,
        )
        .await
        .unwrap();
        assert_eq!(
            ledger_ids(&ledger, "acct"),
            HashSet::from([50, 49, 48, 47, 46, 45]),
            "recovery reached records after the already-imported ones"
        );
        let st = ledger.read_collection_state("acct").unwrap().unwrap();
        assert!(st.complete);
        assert_eq!(st.known_total, 6);
    }

    #[tokio::test]
    async fn interrupted_incremental_recovers_fully_including_gap_item() {
        let ledger = Ledger::open_memory().unwrap();
        // Seed a confirmed-complete collection.
        drive_collection_fetch(
            &ledger,
            "acct",
            vec![enum_page(&[10, 9, 8], false, "")],
            calls_counter(),
        )
        .await
        .unwrap();
        assert!(
            ledger
                .read_collection_state("acct")
                .unwrap()
                .unwrap()
                .complete
        );
        // Incremental attempt: new items 13, 12 land, then failure
        // before the boundary item is reached.
        let attempt = drive_collection_fetch(
            &ledger,
            "acct",
            vec![enum_page(&[13, 12], true, "t1"), Err("network down".into())],
            calls_counter(),
        )
        .await;
        assert!(attempt.is_err());
        assert!(
            !ledger
                .read_collection_state("acct")
                .unwrap()
                .unwrap()
                .complete
        );
        assert_eq!(
            ledger_ids(&ledger, "acct"),
            HashSet::from([13, 12, 10, 9, 8])
        );
        // Recovery: state is incomplete, so the next fetch must NOT
        // stop at 13 (written by the interrupted attempt). Full
        // enumeration includes 11, which sits between 12 and the old
        // boundary item 10 and would otherwise be missed forever.
        drive_collection_fetch(
            &ledger,
            "acct",
            vec![enum_page(&[13, 12, 11, 10, 9, 8], false, "")],
            calls_counter(),
        )
        .await
        .unwrap();
        assert_eq!(
            ledger_ids(&ledger, "acct"),
            HashSet::from([13, 12, 11, 10, 9, 8]),
            "gap item 11 recovered by full enumeration"
        );
        let st = ledger.read_collection_state("acct").unwrap().unwrap();
        assert!(st.complete);
        assert_eq!(st.known_total, 6);
    }

    #[tokio::test]
    async fn completed_state_incremental_still_stops_at_first_known() {
        let ledger = Ledger::open_memory().unwrap();
        drive_collection_fetch(
            &ledger,
            "acct",
            vec![enum_page(&[10, 9, 8], false, "")],
            calls_counter(),
        )
        .await
        .unwrap();
        // Normal incremental: one new item (11), then the first
        // previously known item (10) is the boundary. Page 2 must
        // never be fetched.
        let calls = calls_counter();
        drive_collection_fetch(
            &ledger,
            "acct",
            vec![
                enum_page(&[11, 10, 9], true, "t1"),
                enum_page(&[8], false, ""),
            ],
            calls.clone(),
        )
        .await
        .unwrap();
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "incremental stopped at first known item without fetching more"
        );
        assert_eq!(ledger_ids(&ledger, "acct"), HashSet::from([11, 10, 9, 8]));
        let st = ledger.read_collection_state("acct").unwrap().unwrap();
        assert!(st.complete);
        assert_eq!(st.known_total, 4);
    }

    #[tokio::test]
    async fn enumeration_persists_artist_and_tracks_to_ledger() {
        // End-to-end ingestion gap from 5B.4/5B.6: page items must
        // land in SQLite with artist + stable tracklist fields, and
        // only the public canonical URL (never signed values).
        let ledger = Ledger::open_memory().unwrap();
        let mut item = enum_page_item(60);
        item.artist = "Band Sixty".into();
        item.tracks = Some(vec![
            freecamp_core::collection::TracklistTrack {
                id: 6001,
                title: "Song A".into(),
                artist: "Band Sixty".into(),
                track_number: 1,
                duration_secs: 200.0,
                formats: vec!["mp3-128".into(), "mp3-flac".into()],
            },
            freecamp_core::collection::TracklistTrack {
                id: 6002,
                title: "Song B".into(),
                artist: "Band Sixty".into(),
                track_number: 2,
                duration_secs: 180.0,
                formats: vec!["mp3-128".into()],
            },
        ]);
        let page = CollectionItemsPage {
            items: vec![item],
            more_available: false,
            last_token: String::new(),
        };
        drive_collection_fetch(&ledger, "acct", vec![Ok(page)], calls_counter())
            .await
            .unwrap();
        let items = ledger.read_collection_items("acct").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].artist, "Band Sixty");
        assert_eq!(
            items[0].canonical_url, "https://x.bandcamp.com/album/rel-60",
            "only the public canonical URL is persisted"
        );
        let tracks = ledger.read_collection_tracks("acct", 60, "album").unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].track_id, 6001);
        assert_eq!(tracks[0].track_number, 1);
        assert_eq!(tracks[0].duration_secs, 200.0);
        assert_eq!(tracks[1].formats, "mp3-128");
        let st = ledger.read_collection_state("acct").unwrap().unwrap();
        assert!(st.complete);
    }

    #[test]
    fn incremental_mode_requires_confirmed_complete_state() {
        let mk = |complete: bool| CollectionStateRow {
            complete,
            last_fetch_at: 0,
            known_total: 3,
            fetch_epoch: 1,
            fetch_started_at: 0,
        };
        assert!(!collection_mode_incremental(None));
        assert!(!collection_mode_incremental(Some(&mk(false))));
        assert!(collection_mode_incremental(Some(&mk(true))));
    }

    #[test]
    fn shutdown_is_acknowledged_and_thread_terminates() {
        let (worker, mut rx) = Worker::spawn(Settings::default());
        // Idle worker: shutdown must ack promptly and the thread must end.
        worker.send(Command::Shutdown);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut acked = false;
        while std::time::Instant::now() < deadline {
            match rx.blocking_recv() {
                Some(Event::ShutdownAck) => {
                    acked = true;
                    break;
                }
                Some(_) => continue,
                None => break,
            }
        }
        assert!(acked, "ShutdownAck received");
        assert!(
            worker.wait_finished(std::time::Duration::from_secs(5)),
            "worker thread terminated after ack"
        );
    }

    #[test]
    fn pause_with_no_active_job_is_immediate() {
        let (worker, mut rx) = Worker::spawn(Settings::default());
        worker.send(Command::Pause);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut saw_paused = false;
        while std::time::Instant::now() < deadline {
            match rx.blocking_recv() {
                Some(Event::Log { message, .. }) if message == "paused" => {
                    saw_paused = true;
                    break;
                }
                Some(_) => continue,
                None => break,
            }
        }
        assert!(saw_paused, "pause acknowledged immediately");
        worker.send(Command::Shutdown);
        let _ = worker.wait_finished(std::time::Duration::from_secs(5));
    }
}

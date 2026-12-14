//! Individual track-page enrichment (Stage 3C).
//!
//! The album-page parser stays authoritative for the catalogue listing and
//! never fetches anything. This module fills gaps that only an individual
//! `/track/` page can answer — track-specific descriptions, exact CC
//! licence versions, and per-track acquisition where the album payload is
//! silent — under a bounded fetch policy:
//!
//! * fetch only when a specific need is detected (`has_info` for
//!   descriptions; incomplete licence evidence; ambiguous per-track
//!   acquisition on a paid/PWYW album);
//! * identical track-page URLs are fetched once per enrichment run;
//! * bounded concurrency (clamped 1..=8) plus start-time pacing;
//! * placeholders and tracks without a page URL are never fetched;
//! * a failed fetch never mutates album-page facts (description tracks
//!   are marked `FetchFailed`, everything else is left intact);
//! * no cookies/identity are used and no payloads are persisted.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;

use crate::error::Error;
use crate::model::{AcquisitionKind, DescriptionState, LicenceKind, Track, TrackDataSource};

use super::page::{licence_kind_from_notice, parse_album_page, AlbumPage};

/// Fetch-policy knobs for one enrichment run.
#[derive(Debug, Clone)]
pub struct EnrichOptions {
    pub fetch_descriptions: bool,
    pub fetch_licences: bool,
    pub fetch_acquisition: bool,
    /// Maximum simultaneous track-page requests (clamped 1..=8).
    pub concurrency: usize,
    /// Minimum spacing between request starts.
    pub pacing_ms: u64,
}

impl Default for EnrichOptions {
    fn default() -> Self {
        Self {
            fetch_descriptions: true,
            fetch_licences: true,
            fetch_acquisition: false,
            concurrency: 4,
            pacing_ms: 150,
        }
    }
}

impl EnrichOptions {
    /// Policy used by interactive direct-album Fetch: descriptions,
    /// licences, and bounded acquisition probing (eligibility is gated
    /// per-track in `track_needs`, Stage 3C.1).
    pub fn for_fetch() -> Self {
        Self {
            fetch_acquisition: true,
            ..Self::default()
        }
    }
}

/// Outcome counters for one enrichment run.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EnrichReport {
    /// Unique track pages successfully fetched and parsed.
    pub fetched: usize,
    /// Unique track pages that failed (network/HTTP/parse).
    pub failed: usize,
    /// Tracks sharing an already-fetched URL in this run.
    pub deduped: usize,
    /// Tracks needing enrichment but lacking a usable page URL.
    pub skipped_no_url: usize,
    /// Tracks needing no enrichment under the active options.
    pub skipped_not_needed: usize,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Needs {
    description: bool,
    licence: bool,
    acquisition: bool,
}

impl Needs {
    fn any(self) -> bool {
        self.description || self.licence || self.acquisition
    }
}

/// Album-acquisition gate for per-track acquisition probing (Stage 3C.1):
/// only paid albums (fixed price, or PWYW with a positive minimum) leave
/// per-track freeness ambiguous. Free/PWYW-0/None albums already resolve
/// the required fact at album level.
fn album_acquisition_eligible(acq: AcquisitionKind) -> bool {
    match acq {
        AcquisitionKind::FixedPrice => true,
        AcquisitionKind::PayWhatYouWant { min } => min.map(|m| m > 0.0).unwrap_or(false),
        _ => false,
    }
}

/// Stage 3C.2 extension: a Free/PWYW-0 album whose payload carries a
/// positive `minimum_price_nonzero` has *unresolved* per-track
/// acquisition (S4+ Alter: offer price 0 but minimum_price_nonzero 7.99,
/// and its track pages price at 1.0). Only this evidence triggers
/// probing on free albums — S1 (PWYW-0, no such field) is never probed.
fn free_album_unresolved(acq: AcquisitionKind, album_minimum_price_nonzero: Option<f64>) -> bool {
    let freeish = matches!(acq, AcquisitionKind::Free)
        || matches!(acq, AcquisitionKind::PayWhatYouWant { min: Some(0.0) });
    freeish
        && album_minimum_price_nonzero
            .map(|m| m > 0.0)
            .unwrap_or(false)
}

fn track_needs(
    track: &Track,
    album_acquisition: AcquisitionKind,
    album_minimum_price_nonzero: Option<f64>,
    opts: &EnrichOptions,
) -> Needs {
    // Description: a later explicit Fetch may retry a failed attempt, but
    // a successfully fetched empty description is never re-requested.
    let description = opts.fetch_descriptions
        && track.has_info
        && matches!(
            track.description_state,
            DescriptionState::NotFetched | DescriptionState::FetchFailed
        );
    let licence = opts.fetch_licences
        && (track.licence_kind == LicenceKind::Unknown
            || (track.licence_kind == LicenceKind::CreativeCommons && track.license.is_none()));
    // Acquisition (Stage 3C.1 conservative policy): real track only,
    // official download evidenced, free status not already established,
    // not already probed, parent album paid (gate above). Stream-only
    // tracks (official_download == Some(false)) never probe.
    let acquisition = opts.fetch_acquisition
        && !track.is_placeholder
        && !track.has_free_download
        && !track.is_free
        && !track.acquisition_checked
        && track.official_download == Some(true)
        && (album_acquisition_eligible(album_acquisition)
            || free_album_unresolved(album_acquisition, album_minimum_price_nonzero));
    Needs {
        description,
        licence,
        acquisition,
    }
}

fn absolutize(album_url: &str, link: &str) -> Option<String> {
    if link.starts_with("http://") || link.starts_with("https://") {
        return Some(link.to_string());
    }
    let base = url::Url::parse(album_url).ok()?;
    base.join(link).ok().map(|u| u.to_string())
}

/// Merge one fetched track page into a track record. Pure and total:
/// a page without the needed evidence leaves the track unchanged
/// (except the description outcome state).
pub(crate) fn apply_track_page(track: &mut Track, page: &AlbumPage, needs: Needs) {
    let mut applied = false;
    if needs.description {
        match page.description.as_deref().map(str::trim) {
            Some(desc) if !desc.is_empty() => {
                track.description = Some(desc.to_string());
                track.description_state = DescriptionState::FetchedHasDescription;
            }
            _ => {
                track.description = None;
                track.description_state = DescriptionState::FetchedNoDescription;
            }
        }
        applied = true;
    }
    if needs.licence {
        if let Some(lic) = &page.license {
            track.license = Some(lic.clone());
            track.licence_kind = LicenceKind::CreativeCommons;
            applied = true;
        }
        if let Some(notice) = &page.copyright_notice {
            let kind = licence_kind_from_notice(Some(notice), page.license.is_some());
            if kind != LicenceKind::Unknown {
                track.copyright_notice = Some(notice.clone());
                track.licence_kind = kind;
                applied = true;
            }
        }
    }
    if needs.acquisition {
        track.acquisition_checked = true;
        applied = true;
        let raw0 = page.tracks.first();
        if page.free_download_page.is_some() || page.price == Some(0.0) {
            track.has_free_download = true;
            track.is_free = true;
            applied = true;
        }
        if let Some(raw) = raw0 {
            if raw.official_download.is_some() {
                track.official_download = raw.official_download;
            }
            if let Some(a) = &raw.artist {
                track.artist = Some(a.clone());
            }
        }
    }
    if applied {
        track.source = TrackDataSource::TrackPage;
    }
}

async fn fetch_track_page(client: &Client, url: &str) -> Result<AlbumPage, Error> {
    let resp = client.get(url).send().await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(Error::other(format!("track page {url}: HTTP {status}")));
    }
    let html = resp.text().await?;
    parse_album_page(&html)
}

/// Enrich `tracks` in place from their individual track pages.
/// Album-page facts already extracted are never corrupted by failures.
pub async fn enrich_tracks(
    client: &Client,
    album_url: &str,
    album_acquisition: AcquisitionKind,
    album_minimum_price_nonzero: Option<f64>,
    tracks: &mut [Track],
    opts: &EnrichOptions,
) -> EnrichReport {
    let mut report = EnrichReport::default();
    // Group needing tracks by absolute page URL (dedup within the run).
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    let mut needs_map: HashMap<usize, Needs> = HashMap::new();
    for (idx, track) in tracks.iter().enumerate() {
        if track.is_placeholder {
            continue;
        }
        let needs = track_needs(track, album_acquisition, album_minimum_price_nonzero, opts);
        if !needs.any() {
            report.skipped_not_needed += 1;
            continue;
        }
        let url = track
            .title_link
            .as_deref()
            .and_then(|link| absolutize(album_url, link));
        match url {
            Some(u) => {
                needs_map.insert(idx, needs);
                groups.entry(u).or_default().push(idx);
            }
            None => report.skipped_no_url += 1,
        }
    }
    if groups.is_empty() {
        return report;
    }
    report.deduped = groups
        .values()
        .map(|g| g.len().saturating_sub(1))
        .sum::<usize>();

    let semaphore = Arc::new(tokio::sync::Semaphore::new(opts.concurrency.clamp(1, 8)));
    let pacing = Arc::new(tokio::sync::Mutex::new(std::time::Instant::now()));
    let pacing_ms = opts.pacing_ms;
    // Fetch each unique URL once, concurrently (bounded), then merge.
    let mut handles = Vec::new();
    for (url, idxs) in groups {
        let client = client.clone();
        let sem = semaphore.clone();
        let pacing = pacing.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire().await;
            if pacing_ms > 0 {
                let mut last = pacing.lock().await;
                let earliest = *last + Duration::from_millis(pacing_ms);
                let now = std::time::Instant::now();
                if earliest > now {
                    tokio::time::sleep(earliest - now).await;
                }
                *last = std::time::Instant::now();
            }
            let fetched = fetch_track_page(&client, &url).await;
            (idxs, fetched)
        }));
    }
    for h in handles {
        match h.await {
            Ok((idxs, Ok(page))) => {
                report.fetched += 1;
                for idx in idxs {
                    let needs = needs_map.get(&idx).copied().unwrap_or_default();
                    apply_track_page(&mut tracks[idx], &page, needs);
                }
            }
            Ok((idxs, Err(_e))) => {
                report.failed += 1;
                for idx in idxs {
                    let needs = needs_map.get(&idx).copied().unwrap_or_default();
                    if needs.description {
                        tracks[idx].description_state = DescriptionState::FetchFailed;
                    }
                }
            }
            Err(_) => {
                report.failed += 1;
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bandcamp::page::parse_album_page;
    use crate::model::ReleaseKind;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Minimal HTTP server mapping paths to (status, body, delay_ms).
    struct TestServer {
        addr: std::net::SocketAddr,
        hits: Arc<std::sync::Mutex<Vec<String>>>,
        inflight: Arc<AtomicUsize>,
        max_inflight: Arc<AtomicUsize>,
    }

    async fn start_server(routes: Vec<(String, u16, String, u64)>) -> TestServer {
        let hits = Arc::new(std::sync::Mutex::new(Vec::new()));
        let inflight = Arc::new(AtomicUsize::new(0));
        let max_inflight = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let map: std::collections::HashMap<String, (u16, String, u64)> = routes
            .into_iter()
            .map(|(p, s, b, d)| (p, (s, b, d)))
            .collect();
        let map = Arc::new(map);
        let (h2, i2, m2) = (hits.clone(), inflight.clone(), max_inflight.clone());
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let (hits, inflight, max_inflight, map) =
                    (h2.clone(), i2.clone(), m2.clone(), map.clone());
                tokio::spawn(async move {
                    let cur = inflight.fetch_add(1, Ordering::SeqCst) + 1;
                    max_inflight.fetch_max(cur, Ordering::SeqCst);
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        match sock.read(&mut chunk).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                        }
                    }
                    let req = String::from_utf8_lossy(&buf).to_string();
                    let path = req
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .split('?')
                        .next()
                        .unwrap_or("/")
                        .to_string();
                    hits.lock().unwrap().push(path.clone());
                    let (status, body, delay) = map
                        .get(&path)
                        .cloned()
                        .unwrap_or_else(|| (404, "not found".into(), 0));
                    if delay > 0 {
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    inflight.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        TestServer {
            addr,
            hits,
            inflight,
            max_inflight,
        }
    }

    fn fixture(name: &str) -> String {
        match name {
            "TS1a" => include_str!("../../tests/fixtures/bandcamp/TS1a.html").to_string(),
            "TS1b" => include_str!("../../tests/fixtures/bandcamp/TS1b.html").to_string(),
            "TS2a" => include_str!("../../tests/fixtures/bandcamp/TS2a.html").to_string(),
            "TS2b" => include_str!("../../tests/fixtures/bandcamp/TS2b.html").to_string(),
            "TS4a" => include_str!("../../tests/fixtures/bandcamp/TS4a.html").to_string(),
            "TS14a" => include_str!("../../tests/fixtures/bandcamp/TS14a.html").to_string(),
            "TS4pa" => include_str!("../../tests/fixtures/bandcamp/TS4pa.html").to_string(),
            "TS4pb" => include_str!("../../tests/fixtures/bandcamp/TS4pb.html").to_string(),
            "S1" => include_str!("../../tests/fixtures/bandcamp/S1.html").to_string(),
            "S2" => include_str!("../../tests/fixtures/bandcamp/S2.html").to_string(),
            "S4" => include_str!("../../tests/fixtures/bandcamp/S4.html").to_string(),
            "S4p" => include_str!("../../tests/fixtures/bandcamp/S4p.html").to_string(),
            "S14" => include_str!("../../tests/fixtures/bandcamp/S14.html").to_string(),
            _ => panic!("unknown fixture {name}"),
        }
    }

    fn fast_opts() -> EnrichOptions {
        EnrichOptions {
            fetch_descriptions: true,
            fetch_licences: true,
            fetch_acquisition: true,
            concurrency: 2,
            pacing_ms: 0,
        }
    }

    #[tokio::test]
    async fn ts1a_description_is_tracks_own_not_albums() {
        let album_page = parse_album_page(&fixture("S1")).unwrap();
        let mut tracks = album_page.to_tracks();
        let album_desc = album_page.description.clone();
        assert!(tracks[0].has_info);
        let srv = start_server(vec![(
            "/track/run-that-trap-instrumental".into(),
            200,
            fixture("TS1a"),
            0,
        )])
        .await;
        let url = format!("http://{}/album/free-music-creative-commons", srv.addr);
        // Restrict to the single track for a focused assertion.
        let mut one = vec![tracks[0].clone()];
        let report = enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut one,
            &fast_opts(),
        )
        .await;
        assert_eq!(report.fetched, 1);
        assert_eq!(
            one[0].description_state,
            DescriptionState::FetchedHasDescription
        );
        let desc = one[0].description.clone().expect("description present");
        assert!(
            desc.contains("Trap Instrumental"),
            "own description: {desc}"
        );
        assert_ne!(Some(desc), album_desc, "must not copy album description");
        let _ = &mut tracks;
    }

    #[tokio::test]
    async fn ts14a_has_info_false_causes_no_fetch() {
        let page = parse_album_page(&fixture("S14")).unwrap();
        let mut tracks = page.to_tracks();
        assert!(tracks.iter().all(|t| !t.has_info));
        let srv = start_server(vec![]).await;
        let url = format!("http://{}/album/x", srv.addr);
        let report = enrich_tracks(
            &Client::new(),
            &url,
            page.acquisition,
            page.minimum_price_nonzero,
            &mut tracks,
            &fast_opts(),
        )
        .await;
        assert_eq!(report.fetched, 0);
        assert!(srv.hits.lock().unwrap().is_empty(), "no unnecessary fetch");
        assert!(tracks
            .iter()
            .all(|t| t.description_state == DescriptionState::NotFetched));
    }

    #[tokio::test]
    async fn ts2a_exact_cc_version_and_ts2b_copyright() {
        // Album-side: track 2 already Copyright from ld notice.
        let album_page = parse_album_page(&fixture("S2")).unwrap();
        let tracks = album_page.to_tracks();
        assert_eq!(tracks[1].licence_kind, LicenceKind::Copyright);
        assert_eq!(tracks[0].licence_kind, LicenceKind::CreativeCommons);
        assert!(tracks[0].license.is_none(), "no version from album page");
        // Enrich track 1 from its own page: exact BY-SA version appears.
        let srv = start_server(vec![(
            "/track/flung-around-phobos".into(),
            200,
            fixture("TS2a"),
            0,
        )])
        .await;
        let url = format!("http://{}/album/compilation", srv.addr);
        let mut one = vec![tracks[0].clone()];
        let report = enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut one,
            &fast_opts(),
        )
        .await;
        assert_eq!(report.fetched, 1);
        let lic = one[0].license.clone().expect("licence enriched");
        assert!(lic.name.contains("BY"), "exact CC name: {}", lic.name);
        assert!(
            lic.name.contains("SA") && lic.name.contains("4.0"),
            "BY-SA 4.0: {}",
            lic.name
        );
        assert_eq!(one[0].source, TrackDataSource::TrackPage);
        // Standalone TS2b page itself parses as Copyright (not Unknown).
        let p2 = parse_album_page(&fixture("TS2b")).unwrap();
        assert_eq!(p2.release_kind, ReleaseKind::Track);
        let t2 = p2.to_tracks();
        assert_eq!(t2.len(), 1);
        assert_eq!(t2[0].licence_kind, LicenceKind::Copyright);
    }

    #[tokio::test]
    async fn ts4a_per_track_free_from_track_page() {
        let album_page = parse_album_page(&fixture("S4")).unwrap();
        assert!(!album_page.tracks[0].has_free_download);
        let mut tracks = album_page.to_tracks();
        let srv = start_server(vec![("/track/wiesenmilch".into(), 200, fixture("TS4a"), 0)]).await;
        let url = format!("http://{}/album/my-setup-is-upset", srv.addr);
        let mut one = vec![tracks[0].clone()];
        let report = enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut one,
            &fast_opts(),
        )
        .await;
        assert_eq!(report.fetched, 1);
        assert!(one[0].has_free_download, "track page proves per-track free");
        assert!(one[0].is_free);
        assert_eq!(one[0].source, TrackDataSource::TrackPage);
        // Album acquisition itself is unchanged by track enrichment.
        assert!(matches!(
            album_page.acquisition,
            AcquisitionKind::PayWhatYouWant { .. } | AcquisitionKind::FixedPrice
        ));
        let _ = &mut tracks;
    }

    #[tokio::test]
    async fn failed_fetch_preserves_album_facts() {
        let album_page = parse_album_page(&fixture("S1")).unwrap();
        let mut one = vec![album_page.to_tracks()[0].clone()];
        let before = one[0].clone();
        let srv = start_server(vec![(
            "/track/run-that-trap-instrumental".into(),
            500,
            "server error".into(),
            0,
        )])
        .await;
        let url = format!("http://{}/album/x", srv.addr);
        let report = enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut one,
            &fast_opts(),
        )
        .await;
        assert_eq!(report.failed, 1);
        assert_eq!(one[0].description_state, DescriptionState::FetchFailed);
        assert_eq!(one[0].description, before.description);
        assert_eq!(one[0].title, before.title);
        assert_eq!(one[0].licence_kind, before.licence_kind);
        assert_eq!(one[0].source, TrackDataSource::AlbumPage);
    }

    #[tokio::test]
    async fn fetched_empty_description_is_not_copied_album_text() {
        // TS14a track page has no about text; using it as the description
        // source for a has_info track must yield FetchedNoDescription.
        let album_page = parse_album_page(&fixture("S1")).unwrap();
        let mut one = vec![album_page.to_tracks()[0].clone()];
        let srv = start_server(vec![(
            "/track/run-that-trap-instrumental".into(),
            200,
            fixture("TS14a"),
            0,
        )])
        .await;
        let url = format!("http://{}/album/x", srv.addr);
        enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut one,
            &fast_opts(),
        )
        .await;
        assert_eq!(
            one[0].description_state,
            DescriptionState::FetchedNoDescription
        );
        assert!(one[0].description.is_none());
    }

    #[tokio::test]
    async fn duplicate_urls_fetched_once_and_concurrency_bounded() {
        let album_page = parse_album_page(&fixture("S1")).unwrap();
        let base = album_page.to_tracks();
        let mut tracks: Vec<Track> = base.iter().take(6).cloned().collect();
        // Duplicate the first track's URL onto tracks 2 and 3.
        let dup_url = tracks[0].title_link.clone();
        tracks[1].title_link = dup_url.clone();
        tracks[2].title_link = dup_url.clone();
        let srv = start_server(vec![
            (
                "/track/run-that-trap-instrumental".into(),
                200,
                fixture("TS1a"),
                120,
            ),
            (
                "/track/lonely-instrumental".into(),
                200,
                fixture("TS1a"),
                120,
            ),
            (
                "/track/find-your-way-instrumental-with-hook".into(),
                200,
                fixture("TS1a"),
                120,
            ),
            ("/track/marinate".into(), 200, fixture("TS1a"), 120),
        ])
        .await;
        let url = format!("http://{}/album/x", srv.addr);
        let opts = EnrichOptions {
            concurrency: 2,
            pacing_ms: 0,
            ..fast_opts()
        };
        let report = enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut tracks,
            &opts,
        )
        .await;
        let hits = srv.hits.lock().unwrap().clone();
        let dup_hits = hits
            .iter()
            .filter(|h| *h == "/track/run-that-trap-instrumental")
            .count();
        assert_eq!(dup_hits, 1, "duplicate URL fetched once: {hits:?}");
        assert!(report.deduped >= 2, "dedup counted: {report:?}");
        assert!(
            srv.max_inflight.load(Ordering::SeqCst) <= 2,
            "concurrency bound respected (max={})",
            srv.max_inflight.load(Ordering::SeqCst)
        );
        let _ = srv.inflight.load(Ordering::SeqCst);
    }

    #[tokio::test]
    async fn placeholders_are_never_fetched() {
        let album_page = parse_album_page(&fixture("S1")).unwrap();
        let mut tracks = album_page.to_tracks();
        tracks.push(Track {
            number: 99,
            title: "Hidden track".into(),
            title_link: Some("/track/run-that-trap-instrumental".into()),
            has_info: true,
            is_placeholder: true,
            ..Default::default()
        });
        let srv = start_server(vec![(
            "/track/run-that-trap-instrumental".into(),
            200,
            fixture("TS1a"),
            0,
        )])
        .await;
        let url = format!("http://{}/album/x", srv.addr);
        let mut one = vec![tracks[0].clone(), tracks.last().unwrap().clone()];
        let before_hits = srv.hits.lock().unwrap().len();
        let _ = before_hits;
        enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut one,
            &fast_opts(),
        )
        .await;
        let hits = srv.hits.lock().unwrap().clone();
        assert_eq!(hits.len(), 1, "only the real track fetched: {hits:?}");
        assert_eq!(one[1].description_state, DescriptionState::NotFetched);
    }
    #[tokio::test]
    async fn s4_direct_fetch_discovers_individually_free_track() {
        // Stage 3C.1: album is PWYW-minimum (paid); track 1's own page
        // proves it is individually free. Other tracks 404 (not free /
        // unavailable evidence) and stay unchanged.
        let album_page = parse_album_page(&fixture("S4")).unwrap();
        let acq_before = album_page.acquisition;
        let mut tracks: Vec<Track> = album_page.to_tracks().into_iter().take(3).collect();
        let srv = start_server(vec![("/track/wiesenmilch".into(), 200, fixture("TS4a"), 0)]).await;
        let url = format!("http://{}/album/my-setup-is-upset", srv.addr);
        let report = enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut tracks,
            &fast_opts(),
        )
        .await;
        assert!(tracks[0].has_free_download && tracks[0].is_free);
        assert!(tracks[0].acquisition_checked);
        assert_eq!(tracks[0].source, TrackDataSource::TrackPage);
        assert!(!tracks[1].has_free_download, "404 leaves facts unchanged");
        assert!(
            !tracks[1].acquisition_checked,
            "failed probe is not marked checked"
        );
        assert_eq!(report.fetched, 1);
        assert_eq!(report.failed, 2);
        let hits = srv.hits.lock().unwrap().clone();
        assert_eq!(hits.len(), 3, "each eligible track probed once: {hits:?}");
        assert_eq!(
            album_page.acquisition, acq_before,
            "album acquisition never changed by track enrichment"
        );
    }

    #[tokio::test]
    async fn s4pp_album_free_tracks_are_not_probed() {
        // Tracks 12/13 are already established free by the album payload:
        // acquisition probing must skip them entirely.
        let album_page = parse_album_page(&fixture("S4")).unwrap();
        let pp = parse_album_page(include_str!("../../tests/fixtures/bandcamp/S4pp.html")).unwrap();
        let all = pp.to_tracks();
        let mut tracks = vec![
            all.iter().find(|t| t.number == 12).unwrap().clone(),
            all.iter().find(|t| t.number == 1).unwrap().clone(),
        ];
        assert!(tracks[0].has_free_download);
        let srv = start_server(vec![]).await; // everything 404
        let url = format!("http://{}/album/x", srv.addr);
        let report = enrich_tracks(
            &Client::new(),
            &url,
            pp.acquisition,
            pp.minimum_price_nonzero,
            &mut tracks,
            &fast_opts(),
        )
        .await;
        let hits = srv.hits.lock().unwrap().clone();
        assert_eq!(hits.len(), 1, "only the non-free track probed: {hits:?}");
        assert!(
            !hits[0].contains("along-the-ditch"),
            "free track 12 never fetched"
        );
        assert_eq!(report.fetched, 0);
        let _ = album_page;
    }

    #[tokio::test]
    async fn stream_only_track_is_never_acquisition_probed() {
        // S1 track 13: stream present, official_download explicitly false.
        let album_page = parse_album_page(&fixture("S1")).unwrap();
        let mut tracks = vec![album_page.to_tracks()[12].clone()];
        assert!(tracks[0].can_stream);
        assert_eq!(tracks[0].official_download, Some(false));
        let srv = start_server(vec![]).await;
        let url = format!("http://{}/album/x", srv.addr);
        let opts = EnrichOptions {
            fetch_descriptions: false,
            fetch_licences: false,
            fetch_acquisition: true,
            concurrency: 2,
            pacing_ms: 0,
        };
        enrich_tracks(
            &Client::new(),
            &url,
            AcquisitionKind::FixedPrice,
            None,
            &mut tracks,
            &opts,
        )
        .await;
        assert!(
            srv.hits.lock().unwrap().is_empty(),
            "stream-only track must not enter acquisition probing"
        );
    }

    #[tokio::test]
    async fn combined_needs_share_one_fetch() {
        // One track needing description + licence + acquisition:
        // a single request must serve all three.
        let album_page = parse_album_page(&fixture("S4")).unwrap();
        let mut track = album_page.to_tracks()[0].clone();
        track.has_info = true;
        track.licence_kind = LicenceKind::Unknown;
        track.license = None;
        let mut tracks = vec![track];
        let srv = start_server(vec![("/track/wiesenmilch".into(), 200, fixture("TS4a"), 0)]).await;
        let url = format!("http://{}/album/my-setup-is-upset", srv.addr);
        let report = enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut tracks,
            &fast_opts(),
        )
        .await;
        assert_eq!(report.fetched, 1);
        assert_eq!(srv.hits.lock().unwrap().len(), 1, "exactly one request");
        assert!(tracks[0].has_free_download, "acquisition applied");
        assert!(tracks[0].acquisition_checked);
        assert_eq!(
            tracks[0].licence_kind,
            LicenceKind::Copyright,
            "licence applied"
        );
        assert_ne!(
            tracks[0].description_state,
            DescriptionState::NotFetched,
            "description attempted in the same fetch"
        );
    }

    #[tokio::test]
    async fn fetch_failed_description_retries_on_next_run() {
        let album_page = parse_album_page(&fixture("S1")).unwrap();
        let mut tracks = vec![album_page.to_tracks()[0].clone()];
        tracks[0].title_link = Some("/track/run-that-trap-instrumental".into());
        let bad = start_server(vec![(
            "/track/run-that-trap-instrumental".into(),
            500,
            "err".into(),
            0,
        )])
        .await;
        let url1 = format!("http://{}/album/x", bad.addr);
        enrich_tracks(
            &Client::new(),
            &url1,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut tracks,
            &fast_opts(),
        )
        .await;
        assert_eq!(tracks[0].description_state, DescriptionState::FetchFailed);
        // Later explicit Fetch: retry succeeds.
        let good = start_server(vec![(
            "/track/run-that-trap-instrumental".into(),
            200,
            fixture("TS1a"),
            0,
        )])
        .await;
        let url2 = format!("http://{}/album/x", good.addr);
        let report = enrich_tracks(
            &Client::new(),
            &url2,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut tracks,
            &fast_opts(),
        )
        .await;
        assert_eq!(report.fetched, 1);
        assert_eq!(
            tracks[0].description_state,
            DescriptionState::FetchedHasDescription
        );
        assert!(tracks[0]
            .description
            .as_deref()
            .unwrap_or("")
            .contains("Trap"));
    }

    #[tokio::test]
    async fn fetched_no_description_is_never_refetched() {
        let album_page = parse_album_page(&fixture("S1")).unwrap();
        let mut tracks = vec![album_page.to_tracks()[0].clone()];
        tracks[0].title_link = Some("/track/run-that-trap-instrumental".into());
        let srv = start_server(vec![(
            "/track/run-that-trap-instrumental".into(),
            200,
            fixture("TS14a"),
            0,
        )])
        .await;
        let url = format!("http://{}/album/x", srv.addr);
        enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut tracks,
            &fast_opts(),
        )
        .await;
        assert_eq!(
            tracks[0].description_state,
            DescriptionState::FetchedNoDescription
        );
        let hits_after_first = srv.hits.lock().unwrap().len();
        enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut tracks,
            &fast_opts(),
        )
        .await;
        assert_eq!(
            srv.hits.lock().unwrap().len(),
            hits_after_first,
            "empty successful fetch must not be repeated"
        );
    }
    #[tokio::test]
    async fn s4p_free_album_individually_paid_tracks_enriched() {
        // Stage 3C.2: Alter is a free-priced album (PWYW-0 offer) but its
        // payload carries minimum_price_nonzero=7.99 — unresolved evidence
        // that triggers bounded acquisition probing. Track pages price
        // tracks at 1.0 (paid): enriched tracks stay NOT free, checked.
        let album_page = parse_album_page(&fixture("S4p")).unwrap();
        assert_eq!(album_page.price, Some(0.0));
        assert_eq!(album_page.minimum_price_nonzero, Some(7.99));
        let acq_before = album_page.acquisition;
        let mut tracks: Vec<Track> = album_page.to_tracks().into_iter().take(2).collect();
        assert!(tracks.iter().all(|t| !t.has_free_download));
        assert!(tracks.iter().all(|t| t.official_download == Some(true)));
        let srv = start_server(vec![
            ("/track/hiraeth".into(), 200, fixture("TS4pa"), 0),
            ("/track/the-void-between".into(), 200, fixture("TS4pb"), 0),
        ])
        .await;
        let url = format!("http://{}/album/alter", srv.addr);
        let report = enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut tracks,
            &fast_opts(),
        )
        .await;
        assert_eq!(report.fetched, 2);
        assert_eq!(srv.hits.lock().unwrap().len(), 2, "one probe per track");
        for t in &tracks {
            assert!(t.acquisition_checked, "probe recorded");
            assert!(!t.has_free_download, "individually paid: not free");
            assert!(!t.is_free);
            assert_eq!(t.source, TrackDataSource::TrackPage);
        }
        assert_eq!(
            album_page.acquisition, acq_before,
            "album acquisition unchanged"
        );
    }

    #[tokio::test]
    async fn s1_pwyw_zero_album_is_not_acquisition_probed() {
        // PWYW-0 with no minimum_price_nonzero evidence: album-level free
        // already resolves track acquisition; zero acquisition probes.
        let album_page = parse_album_page(&fixture("S1")).unwrap();
        assert_eq!(album_page.minimum_price_nonzero, None);
        let mut tracks: Vec<Track> = album_page.to_tracks().into_iter().take(3).collect();
        let srv = start_server(vec![]).await;
        let url = format!("http://{}/album/x", srv.addr);
        let opts = EnrichOptions {
            fetch_descriptions: false,
            fetch_licences: false,
            fetch_acquisition: true,
            concurrency: 2,
            pacing_ms: 0,
        };
        enrich_tracks(
            &Client::new(),
            &url,
            album_page.acquisition,
            album_page.minimum_price_nonzero,
            &mut tracks,
            &opts,
        )
        .await;
        assert!(
            srv.hits.lock().unwrap().is_empty(),
            "PWYW-0 S1: no acquisition probes"
        );
        assert!(tracks.iter().all(|t| !t.acquisition_checked));
    }

    #[tokio::test]
    async fn unresolved_free_album_probe_is_bounded_and_deduped() {
        // S11a shape: PWYW-0 offer + minimum_price_nonzero=7.0 also counts
        // as unresolved; a duplicated URL still fetches once.
        let page =
            parse_album_page(include_str!("../../tests/fixtures/bandcamp/S11a.html")).unwrap();
        assert_eq!(page.minimum_price_nonzero, Some(7.0));
        let mut tracks = page.to_tracks();
        let srv = start_server(vec![]).await; // 404 everything
        let url = format!("http://{}/album/x", srv.addr);
        let opts = EnrichOptions {
            fetch_descriptions: false,
            fetch_licences: false,
            fetch_acquisition: true,
            concurrency: 2,
            pacing_ms: 0,
        };
        let report = enrich_tracks(
            &Client::new(),
            &url,
            page.acquisition,
            page.minimum_price_nonzero,
            &mut tracks,
            &opts,
        )
        .await;
        assert_eq!(
            report.failed, 1,
            "single-track unresolved album probed once"
        );
        assert_eq!(srv.hits.lock().unwrap().len(), 1);
    }
}

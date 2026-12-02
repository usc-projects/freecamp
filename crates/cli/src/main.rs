//! Freecamp command-line interface.
//!
//! Designed to be scriptable and agent-friendly: every subcommand supports
//! `--json` for machine-readable output and uses stable exit codes.
//!
//! Exit codes: `0` success, `1` general error, `2` bad arguments, `3` network/
//! protocol error.

use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use freecamp_core::bandcamp::url::classify_url;
use freecamp_core::http::ClientOptions;

#[derive(Parser)]
#[command(
    name = "freecamp",
    version,
    about = "Cross-platform Bandcamp downloader"
)]
struct Cli {
    /// Emit machine-readable JSON instead of human text.
    #[arg(long, global = true)]
    json: bool,
    /// Path to a Netscape cookie file (for purchased releases).
    #[arg(long, global = true)]
    cookies: Option<String>,
    /// Bandcamp identity cookie value.
    #[arg(long, global = true)]
    identity: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Fetch releases from URLs without downloading.
    Fetch {
        /// Release, track or /music URLs.
        urls: Vec<String>,
    },
    /// Download the given release URLs to the current directory.
    Download {
        /// Release, track or /music URLs.
        urls: Vec<String>,
        /// Output directory (defaults to the current directory).
        #[arg(short, long, default_value = ".")]
        out: String,
    },
    /// Print the version and exit.
    Version,
}

fn main() -> ExitCode {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();

    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("failed to start async runtime: {e}");
            return ExitCode::from(1);
        }
    };

    match cli.cmd {
        Cmd::Version => {
            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({ "version": freecamp_core::VERSION })
                );
            } else {
                println!("Freecamp {}", freecamp_core::VERSION);
            }
            ExitCode::SUCCESS
        }
        Cmd::Fetch { urls } => {
            let json = cli.json;
            let cookies = cli.cookies.clone();
            let identity = cli.identity.clone();
            rt.block_on(run_fetch(json, cookies, identity, urls))
        }
        Cmd::Download { urls, out } => {
            let json = cli.json;
            let cookies = cli.cookies.clone();
            let identity = cli.identity.clone();
            rt.block_on(run_download(json, cookies, identity, urls, out))
        }
    }
}

fn build_client(
    cookies: Option<String>,
    identity: Option<String>,
) -> freecamp_core::Result<reqwest::Client> {
    let opts = ClientOptions {
        cookie_file: cookies.map(std::path::PathBuf::from),
        identity,
        ..Default::default()
    };
    default_client_with(opts)
}

fn default_client_with(opts: ClientOptions) -> freecamp_core::Result<reqwest::Client> {
    freecamp_core::http::build_client(&opts)
}

async fn run_fetch(
    json: bool,
    cookies: Option<String>,
    identity: Option<String>,
    urls: Vec<String>,
) -> ExitCode {
    let client = match build_client(cookies, identity) {
        Ok(c) => c,
        Err(e) => {
            report_err(json, &e.to_string(), 1);
            return ExitCode::from(1);
        }
    };

    let mut results = Vec::new();
    for raw in &urls {
        let norm = classify_url(raw);
        let entry = fetch_one(&client, &norm).await;
        results.push(serde_json::json!({
            "input": raw,
            "url": norm.url.as_str(),
            "kind": format!("{:?}", norm.kind),
            "notes": norm.notes,
            "result": entry,
        }));
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&results).unwrap());
    } else {
        for r in &results {
            println!("{} -> {}", r["input"], r["url"]);
            if let Some(err) = r["result"]["error"].as_str() {
                println!("  error: {err}");
            } else {
                println!("  {}", r["result"]);
            }
        }
    }
    ExitCode::SUCCESS
}

async fn fetch_one(
    client: &reqwest::Client,
    norm: &freecamp_core::bandcamp::url::NormalizedUrl,
) -> serde_json::Value {
    use freecamp_core::bandcamp::url::UrlKind;
    match norm.kind {
        UrlKind::Track | UrlKind::Album => match fetch_page(client, norm.url.as_str()).await {
            Ok(page) => serde_json::json!({
                "title": page.title,
                "artist": page.artist,
                "tracks": page.tracks.len(),
                "is_free": page.is_free,
            }),
            Err(e) => serde_json::json!({ "error": e.to_string() }),
        },
        UrlKind::Music | UrlKind::Band => {
            match fetch_discography(client, norm.url.as_str()).await {
                Ok(rels) => serde_json::json!({ "releases": rels.len() }),
                Err(e) => serde_json::json!({ "error": e.to_string() }),
            }
        }
        UrlKind::Unknown => serde_json::json!({ "error": "unrecognised url" }),
    }
}

async fn fetch_page(
    client: &reqwest::Client,
    url: &str,
) -> freecamp_core::Result<freecamp_core::bandcamp::page::AlbumPage> {
    let resp = client.get(url).send().await?;
    let resp = resp.error_for_status()?;
    let html = resp.text().await?;
    freecamp_core::bandcamp::page::parse_album_page(&html)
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

async fn run_download(
    json: bool,
    cookies: Option<String>,
    identity: Option<String>,
    urls: Vec<String>,
    out: String,
) -> ExitCode {
    let client = match build_client(cookies, identity) {
        Ok(c) => Arc::new(c),
        Err(e) => {
            report_err(json, &e.to_string(), 1);
            return ExitCode::from(1);
        }
    };
    let out = std::path::PathBuf::from(out);
    let cancel = Arc::new(freecamp_core::download::CancelFlag::new());
    let opts = freecamp_core::download::DownloadOptions::default();

    let mut failures = 0;
    for raw in &urls {
        let norm = classify_url(raw);
        match norm.kind {
            freecamp_core::bandcamp::url::UrlKind::Track
            | freecamp_core::bandcamp::url::UrlKind::Album => {
                match fetch_page(&client, norm.url.as_str()).await {
                    Ok(page) => {
                        for (i, t) in page.to_tracks().iter().enumerate() {
                            if t.stream_url.is_empty() {
                                continue;
                            }
                            let dest = out.join(format!("{}_{:02}.mp3", safe(&page.title), i + 1));
                            let res = freecamp_core::download::download_file(
                                &client,
                                &t.stream_url,
                                &dest,
                                &opts,
                                &cancel,
                            )
                            .await;
                            match res {
                                Ok(p) => {
                                    if json {
                                        println!(
                                            "{}",
                                            serde_json::json!({ "file": dest, "received": p.received() })
                                        );
                                    } else {
                                        println!(
                                            "downloaded {} ({} bytes)",
                                            dest.display(),
                                            p.received()
                                        );
                                    }
                                }
                                Err(e) => {
                                    failures += 1;
                                    report_err(json, &format!("{}: {e}", dest.display()), 3);
                                    if e.to_string().contains("cancelled") {
                                        return ExitCode::from(3);
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        failures += 1;
                        report_err(json, &format!("fetch {}: {e}", norm.url), 3);
                    }
                }
            }
            _ => {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({ "skipped": raw, "reason": "not a track/album" })
                    );
                } else {
                    println!("skipped {raw} (not a track/album)");
                }
            }
        }
    }

    if failures > 0 {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    }
}

fn safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn report_err(json: bool, msg: &str, _code: u8) {
    if json {
        println!("{}", serde_json::json!({ "error": msg }));
    } else {
        eprintln!("error: {msg}");
    }
}

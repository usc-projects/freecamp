//! Freecamp command-line interface.
//!
//! Designed to be scriptable and agent-friendly: every subcommand supports
//! `--json` for machine-readable output and uses stable exit codes.
//!
//! Exit codes: `0` success, `1` general error, `2` bad arguments, `3` network/
//! protocol error, `130` cancelled.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use freecamp_core::bandcamp::url::classify_url;
use freecamp_core::config::Settings;
use freecamp_core::http::{build_client, ClientOptions};
use freecamp_core::pipeline::{FnReporter, LogLevel, Pipeline, Progress, RunOptions};

#[derive(Parser)]
#[command(
    name = "freecamp-cli",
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
    /// Download format for free releases (flac, mp3-320, mp3-v0, aac, ogg, alac, wav, aiff).
    #[arg(long, global = true, default_value = "flac")]
    format: String,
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
    /// Download the given release URLs.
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
            let format = cli.format.clone();
            let cli2 = Cli {
                json,
                cookies,
                identity,
                format,
                cmd: Cmd::Version,
            };
            rt.block_on(run_fetch(&cli2, urls))
        }
        Cmd::Download { urls, out } => {
            let json = cli.json;
            let cookies = cli.cookies.clone();
            let identity = cli.identity.clone();
            let format = cli.format.clone();
            let cli2 = Cli {
                json,
                cookies,
                identity,
                format,
                cmd: Cmd::Version,
            };
            rt.block_on(run_download(&cli2, urls, out))
        }
    }
}

fn make_client(cli: &Cli) -> freecamp_core::Result<reqwest::Client> {
    let opts = ClientOptions {
        cookie_file: cli.cookies.as_ref().map(PathBuf::from),
        identity: cli.identity.clone(),
        ..Default::default()
    };
    build_client(&opts)
}

async fn run_fetch(cli: &Cli, urls: Vec<String>) -> ExitCode {
    let client = match make_client(cli) {
        Ok(c) => c,
        Err(e) => return report_err(cli.json, &e.to_string(), 1),
    };

    let mut results = Vec::new();
    for raw in &urls {
        let norm = classify_url(raw);
        let entry = fetch_one(&client, &norm).await;
        let redacted_input = freecamp_core::free::redact_signed_url_params(raw);
        let redacted_url = freecamp_core::free::redact_signed_url_params(norm.url.as_str());
        results.push(serde_json::json!({
            "input": redacted_input,
            "url": redacted_url,
            "kind": format!("{:?}", norm.kind),
            "notes": norm.notes,
            "result": entry,
        }));
    }

    if cli.json {
        println!("{}", serde_json::to_string_pretty(&results).unwrap());
    } else {
        for r in &results {
            println!("{} -> {}", r["input"], r["url"]);
            if let Some(err) = r["result"]["error"].as_str() {
                println!("  error: {err}");
            } else {
                let res = &r["result"];
                println!("  title:  {}", res["title"].as_str().unwrap_or(""));
                println!("  artist: {}", res["artist"].as_str().unwrap_or(""));
                println!("  tracks: {}", res["tracks"].as_u64().unwrap_or(0));
                println!("  free:   {}", res["is_free"].as_bool().unwrap_or(false));
                if let Some(releases) = res["releases"].as_u64() {
                    println!("  releases: {releases}");
                }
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
        UrlKind::Download => serde_json::json!({ "download": norm.url.as_str() }),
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

async fn run_download(cli: &Cli, urls: Vec<String>, out: String) -> ExitCode {
    let client = match make_client(cli) {
        Ok(c) => c,
        Err(e) => return report_err(cli.json, &e.to_string(), 1),
    };

    // Configure options from CLI + defaults.
    let fmt = freecamp_core::bandcamp::download::DownloadFormat::from_name(&cli.format);
    let settings = Settings {
        download_path: out.clone(),
        free: freecamp_core::config::FreeSettings {
            format: cli.format.clone(),
            ..Default::default()
        },
        ..Default::default()
    };

    let mut free = freecamp_core::free::FreeOptions::default();
    if let Some(fmt) = fmt {
        free.format = fmt;
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    // Exclusive profile lock before opening the ledger: a second process
    // must never run startup recovery against this process's live jobs.
    let _profile_lock = match freecamp_core::config::ProfileLock::acquire_for_exe(&exe_dir) {
        Ok(l) => l,
        Err(e) => return report_err(cli.json, &e.to_string(), 1),
    };
    let ledger =
        freecamp_core::ledger::Ledger::open(&freecamp_core::config::ledger_path_for_exe(&exe_dir))
            .ok()
            .map(Arc::new);

    let opts = RunOptions {
        settings,
        free,
        out_dir: PathBuf::from(&out),
        state_file: PathBuf::from(&out).join(".freecamp-state.json"),
        ledger,
    };

    // Reporter: JSON lines or human lines.
    let json = cli.json;
    let human = !json && std::io::stderr().is_terminal();
    let reporter: Arc<dyn freecamp_core::pipeline::ProgressReporter> =
        Arc::new(FnReporter::new(move |ev: Progress| {
            if json {
                println!("{}", serde_json::to_string(&ev).unwrap());
            } else if human {
                match ev {
                    Progress::Log { level, message } => {
                        let tag = match level {
                            LogLevel::Info => "info",
                            LogLevel::Warn => "warn",
                            LogLevel::Error => "error",
                        };
                        eprintln!("[{tag}] {message}");
                    }
                    Progress::Bytes {
                        name,
                        received,
                        total,
                        ..
                    } => {
                        if let Some(pct) =
                            received.checked_mul(100).and_then(|n| n.checked_div(total))
                        {
                            eprintln!("{name}: {pct}%");
                        }
                    }
                    Progress::Done { name, .. } => eprintln!("done: {name}"),
                    Progress::Failed { title, message, .. } => {
                        eprintln!("failed: {title}: {message}")
                    }
                    _ => {}
                }
            }
        }));

    let pipeline = Pipeline::new(client, opts, reporter);

    // Ctrl-C cancels.
    let p2 = pipeline.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            p2.cancel();
        }
    });

    match pipeline.run(&urls).await {
        Ok(summary) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({ "ok": true, "jobs": summary.jobs, "files": summary.files })
                );
            } else {
                println!("done: {} job(s), {} file(s)", summary.jobs, summary.files);
            }
            ExitCode::SUCCESS
        }
        Err(freecamp_core::Error::Cancelled) => {
            let _ = report_err(json, "cancelled", 130);
            ExitCode::from(130)
        }
        Err(e) => report_err(json, &e.to_string(), 3),
    }
}

fn report_err(json: bool, msg: &str, code: u8) -> ExitCode {
    if json {
        println!("{}", serde_json::json!({ "error": msg }));
    } else {
        eprintln!("error: {msg}");
    }
    ExitCode::from(code)
}

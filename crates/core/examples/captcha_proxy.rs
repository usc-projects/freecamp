//! Local captcha solve via MITM proxy + browser.
//! Run: cargo run -p freecamp-core --example captcha_proxy -- <host> [sitekey]
use std::io::Write;
use std::time::Duration;

// Bandcamp login page reCAPTCHA Enterprise public site key (from
// enterprise.js?render=... on bandcamp.com/login). Not a secret.
const DEFAULT_SITEKEY: &str = "6LeBNSocAAAAADrhkgX9-hQq4E4K1P_HVzB7IDFD";

fn main() {
    let host = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "bandcamp.com".into());
    let sitekey = std::env::args()
        .nth(2)
        .unwrap_or_else(|| DEFAULT_SITEKEY.into());

    let level = std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into());
    let filter = tracing_subscriber::EnvFilter::new(level);
    let log_dir = std::env::temp_dir().join("freecamp_session");
    std::fs::create_dir_all(&log_dir).ok();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_dir.join("captcha.log"))
        .ok();
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_ansi(false);
    let reg = tracing_subscriber::registry().with(filter).with(fmt_layer);
    if let Some(f) = file {
        use std::sync::Mutex;
        let file_layer = tracing_subscriber::fmt::layer()
            .with_target(false)
            .with_ansi(false)
            .with_writer(Mutex::new(f));
        reg.with(file_layer).init();
    } else {
        reg.init();
    }

    let (all, diag) = freecamp_core::browser::discover_all();
    for line in &diag {
        println!("  {line}");
    }
    let browser = if std::env::var("FREECAMP_BROWSER").is_ok() {
        all.into_iter().next()
    } else if all.is_empty() {
        println!("no browser found; set FREECAMP_BROWSER");
        return;
    } else if all.len() == 1 {
        all.into_iter().next()
    } else {
        println!("\nSelect a browser:");
        for (i, b) in all.iter().enumerate() {
            println!("  {}) {} ({})", i + 1, b.name, b.path.display());
        }
        print!("choice [1]: ");
        std::io::stdout().flush().ok();
        let mut s = String::new();
        std::io::stdin().read_line(&mut s).ok();
        let idx = s.trim().parse::<usize>().unwrap_or(1).saturating_sub(1);
        let n = all.len();
        all.into_iter().nth(idx.min(n - 1))
    };
    let browser = match browser {
        Some(b) => b,
        None => return,
    };
    println!(
        "using {} ({}) sitekey={}",
        browser.name,
        browser.path.display(),
        sitekey
    );

    let ch = freecamp_core::captcha::Challenge { host, sitekey };
    let rt = tokio::runtime::Runtime::new().unwrap();
    match rt.block_on(freecamp_core::captcha::solve_with(
        browser,
        ch,
        Duration::from_secs(300),
    )) {
        Ok(t) if t.is_empty() => println!("session ended (browser closed)"),
        Ok(t) => println!("TOKEN len={}", t.len()),
        Err(e) => println!("ERR: {e}"),
    }
}

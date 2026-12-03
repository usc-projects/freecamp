//! Local captcha solve via MITM proxy + browser.
//! Run: cargo run -p freecamp-core --example captcha_proxy -- <host> <sitekey>
use std::io::Write;
use std::time::Duration;

fn main() {
    // Init logging so tracing::info!/warn! from the library are visible.
    // Default INFO; override with RUST_LOG (e.g. RUST_LOG=debug).
    let level = std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into());
    let filter = tracing_subscriber::EnvFilter::new(level);
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    let host = std::env::args().nth(1).expect("host e.g. bandcamp.com");
    let sitekey = std::env::args().nth(2).expect("sitekey");

    // Browser discovery + interactive selection if no override.
    let (all, diag) = freecamp_core::browser::discover_all();
    for line in &diag {
        println!("  {line}");
    }
    let browser = if std::env::var("FREECAMP_BROWSER").is_ok() {
        all.into_iter().next()
    } else if all.is_empty() {
        println!("no browser found; set FREECAMP_BROWSER=<path>");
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
    println!("using {} ({})", browser.name, browser.path.display());

    let ch = freecamp_core::captcha::Challenge {
        host: host.clone(),
        sitekey,
    };
    println!("launching {} for {host}; solve the captcha…", browser.name);
    let rt = tokio::runtime::Runtime::new().unwrap();
    match rt.block_on(freecamp_core::captcha::solve_with(
        browser,
        ch,
        Duration::from_secs(300),
    )) {
        Ok(t) => println!("TOKEN len={}", t.len()),
        Err(e) => println!("ERR: {e}"),
    }
}

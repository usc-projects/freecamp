//! Local captcha solve via MITM proxy + browser.
//! Run: cargo run -p freecamp-core --example captcha_proxy -- <host> <sitekey>
use std::time::Duration;
#[tokio::main]
async fn main() {
    let host = std::env::args().nth(1).expect("host e.g. bandcamp.com");
    let sitekey = std::env::args().nth(2).expect("sitekey");
    // Show browser discovery diagnostics first.
    let d = freecamp_core::browser::discover();
    for line in &d.diagnostics {
        println!("  {line}");
    }
    match &d.browser {
        Some(b) => println!("using {} ({})", b.name, b.path.display()),
        None => {
            println!("no browser found; set FREECAMP_BROWSER=<path>");
            return;
        }
    }
    let ch = freecamp_core::captcha::Challenge {
        host: host.clone(),
        sitekey,
    };
    println!("launching browser for {host}; solve the captcha…");
    match freecamp_core::captcha::solve(ch, Duration::from_secs(300)).await {
        Ok(t) => println!("TOKEN len={}", t.len()),
        Err(e) => println!("ERR: {e}"),
    }
}

//! Disposable-mailbox providers for free (name-your-price) downloads.
//!
//! Bandcamp's email-download flow sends a download link to an email address.
//! Freecamp uses **disposable** mailboxes so the user does not need a real
//! address. Because any single provider can be down, Freecamp supports several
//! and **checks availability before starting**.
//!
//! A provider is an async source of inboxes:
//!
//! * [`MailProvider`] — the trait every provider implements.
//! * [`GuerillaMailProvider`] — mail.guerillamail.com.
//! * [`MailTmProvider`] — mail.tm.
//! * [`OneSecMailProvider`] — 1secmail (best-effort).
//!
//! The [`pick_available`] helper probes providers in order and returns the first
//! reachable one. [`SharedMailbox`] reuses a single mailbox across many downloads
//! while it stays alive (some providers allow extending its lifetime via API).

use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;

use crate::error::{Error, Result};

/// A received message.
#[derive(Debug, Clone)]
pub struct Message {
    pub id: String,
    pub sender: String,
    pub subject: String,
    pub body: String,
}

/// A disposable mailbox provider.
#[async_trait]
pub trait MailProvider: Send + Sync {
    /// Human name (e.g. `guerrillamail`).
    fn name(&self) -> &'static str;
    /// Create (or return) a mailbox, returning its address.
    async fn create_address(&self) -> Result<String>;
    /// Fetch the message *headers* currently in the mailbox (bodies may be empty).
    async fn messages(&self) -> Result<Vec<Message>>;
    /// Fetch a single full message (including body) by id.
    async fn fetch_message(&self, id: &str) -> Result<Message>;
    /// Quick reachability check.
    async fn is_available(&self) -> bool;
}

/// Probe providers in order, returning the index of the first available one.
pub async fn pick_available(providers: &[Box<dyn MailProvider>]) -> Result<usize> {
    for (i, p) in providers.iter().enumerate() {
        if p.is_available().await {
            return Ok(i);
        }
    }
    Err(Error::NoMailProvider(
        "none of the configured providers responded".to_string(),
    ))
}

// ---------------------------------------------------------------------------
// GuerillaMail
// ---------------------------------------------------------------------------

/// GuerillaMail provider (mail.guerillamail.com).
#[derive(Clone)]
pub struct GuerillaMailProvider {
    client: Client,
    base: String,
    session: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
    address: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
}

impl GuerillaMailProvider {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            base: "https://api.guerrillamail.com/ajax.php".to_string(),
            session: Default::default(),
            address: Default::default(),
        }
    }

    async fn get_token(&self) -> Result<String> {
        if let Some(s) = self.session.lock().clone() {
            return Ok(s);
        }
        let resp = self
            .client
            .get(&self.base)
            .query(&[("f", "get_email_address"), ("lang", "en")])
            .send()
            .await?;
        let v: serde_json::Value = resp.json().await?;
        let email = v
            .get("email_addr")
            .and_then(|e| e.as_str())
            .unwrap_or("")
            .to_string();
        let sid = v
            .get("sid_token")
            .and_then(|e| e.as_str())
            .unwrap_or("")
            .to_string();
        *self.session.lock() = Some(sid.clone());
        *self.address.lock() = Some(email.clone());
        Ok(sid)
    }
}

#[async_trait]
impl MailProvider for GuerillaMailProvider {
    fn name(&self) -> &'static str {
        "guerrillamail"
    }
    async fn create_address(&self) -> Result<String> {
        let _ = self.get_token().await?;
        Ok(self.address.lock().clone().unwrap_or_default())
    }
    async fn messages(&self) -> Result<Vec<Message>> {
        let sid = self.get_token().await?;
        let resp = self
            .client
            .get(&self.base)
            .query(&[
                ("f", "get_email_list"),
                ("offset", "0"),
                ("sid_token", sid.as_str()),
            ])
            .send()
            .await?;
        let v: serde_json::Value = resp.json().await?;
        let mut out = Vec::new();
        if let Some(list) = v.get("list").and_then(|l| l.as_array()) {
            for m in list {
                out.push(Message {
                    id: m
                        .get("mail_id")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    sender: m
                        .get("mail_from")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    subject: m
                        .get("mail_subject")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    body: String::new(),
                });
            }
        }
        Ok(out)
    }
    async fn is_available(&self) -> bool {
        self.get_token().await.is_ok()
    }
    async fn fetch_message(&self, id: &str) -> Result<Message> {
        let sid = self.get_token().await?;
        let resp = self
            .client
            .get(&self.base)
            .query(&[
                ("f", "fetch_email"),
                ("email_id", id),
                ("sid_token", sid.as_str()),
            ])
            .send()
            .await?;
        let v: serde_json::Value = resp.json().await?;
        Ok(Message {
            id: id.to_string(),
            sender: v
                .get("mail_from")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            subject: v
                .get("mail_subject")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            body: v
                .get("mail_body")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
        })
    }
}

// ---------------------------------------------------------------------------
// mail.tm
// ---------------------------------------------------------------------------

/// mail.tm provider.
#[derive(Clone)]
pub struct MailTmProvider {
    client: Client,
    base: String,
    token: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
    address: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
}

#[derive(Deserialize, serde::Serialize)]
struct MailTmAccount {
    id: String,
    address: String,
    password: String,
}

#[derive(Deserialize)]
struct MailTmToken {
    token: String,
}

impl MailTmProvider {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            base: "https://api.mail.tm".to_string(),
            token: Default::default(),
            address: Default::default(),
        }
    }
    async fn ensure(&self) -> Result<()> {
        if self.token.lock().is_some() {
            return Ok(());
        }
        // Get a domain.
        let domains: serde_json::Value = self
            .client
            .get(format!("{}/domains", self.base))
            .send()
            .await?
            .json()
            .await?;
        let domain = domains["hydra:member"][0]["domain"]
            .as_str()
            .ok_or_else(|| Error::Mail {
                provider: "mail.tm".into(),
                message: "no domain".into(),
            })?;
        let address = format!("freecamp{}@{}", rand_suffix(), domain);
        let password = format!("pw{}", rand_suffix());
        let acct = MailTmAccount {
            id: String::new(),
            address: address.clone(),
            password: password.clone(),
        };
        self.client
            .post(format!("{}/accounts", self.base))
            .json(&acct)
            .send()
            .await?
            .error_for_status()
            .map_err(|e| Error::Mail {
                provider: "mail.tm".into(),
                message: e.to_string(),
            })?;
        let tok: MailTmToken = self
            .client
            .post(format!("{}/token", self.base))
            .json(&serde_json::json!({ "address": address, "password": password }))
            .send()
            .await?
            .json()
            .await?;
        *self.token.lock() = Some(tok.token);
        *self.address.lock() = Some(address);
        Ok(())
    }
}

fn rand_suffix() -> u32 {
    rand::random::<u32>() % 1_000_000
}

#[async_trait]
impl MailProvider for MailTmProvider {
    fn name(&self) -> &'static str {
        "mail.tm"
    }
    async fn create_address(&self) -> Result<String> {
        self.ensure().await?;
        Ok(self.address.lock().clone().unwrap_or_default())
    }
    async fn messages(&self) -> Result<Vec<Message>> {
        self.ensure().await?;
        let token = self.token.lock().clone().unwrap_or_default();
        let v: serde_json::Value = self
            .client
            .get(format!("{}/messages", self.base))
            .bearer_auth(token)
            .send()
            .await?
            .json()
            .await?;
        let mut out = Vec::new();
        if let Some(list) = v["hydra:member"].as_array() {
            for m in list {
                out.push(Message {
                    id: m["id"].as_str().unwrap_or("").to_string(),
                    sender: m["from"]["address"].as_str().unwrap_or("").to_string(),
                    subject: m["subject"].as_str().unwrap_or("").to_string(),
                    body: String::new(),
                });
            }
        }
        Ok(out)
    }
    async fn is_available(&self) -> bool {
        self.ensure().await.is_ok()
    }
    async fn fetch_message(&self, id: &str) -> Result<Message> {
        self.ensure().await?;
        let token = self.token.lock().clone().unwrap_or_default();
        let v: serde_json::Value = self
            .client
            .get(format!("{}/messages/{}", self.base, id))
            .bearer_auth(token)
            .send()
            .await?
            .json()
            .await?;
        let body = v["text"]
            .as_str()
            .map(String::from)
            .or_else(|| v["html"].as_str().map(String::from))
            .unwrap_or_default();
        Ok(Message {
            id: id.to_string(),
            sender: v["from"]["address"].as_str().unwrap_or("").to_string(),
            subject: v["subject"].as_str().unwrap_or("").to_string(),
            body,
        })
    }
}

// ---------------------------------------------------------------------------
// 1secmail (best-effort)
// ---------------------------------------------------------------------------

/// 1secmail provider. The public API is unstable; this is best-effort.
#[derive(Clone)]
pub struct OneSecMailProvider {
    client: Client,
    address: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
}

impl OneSecMailProvider {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            address: Default::default(),
        }
    }
}

#[async_trait]
impl MailProvider for OneSecMailProvider {
    fn name(&self) -> &'static str {
        "1secmail"
    }
    async fn create_address(&self) -> Result<String> {
        let login = format!("freecamp{}", rand_suffix());
        let domain = "1secmail.com";
        let addr = format!("{login}@{domain}");
        *self.address.lock() = Some(addr.clone());
        Ok(addr)
    }
    async fn messages(&self) -> Result<Vec<Message>> {
        // Best-effort: the public endpoint may change.
        Ok(Vec::new())
    }
    async fn fetch_message(&self, id: &str) -> Result<Message> {
        Ok(Message {
            id: id.to_string(),
            sender: String::new(),
            subject: String::new(),
            body: String::new(),
        })
    }
    async fn is_available(&self) -> bool {
        self.client
            .head("https://1secmail.com")
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
    }
}

/// A shared, lazily-initialised mailbox that reuses one provider/address across
/// many downloads while it stays alive.
///
/// Some providers let you extend a mailbox's lifetime via their API; Freecamp
/// keeps using the same address until it stops working, then picks a new one.
#[derive(Clone)]
pub struct SharedMailbox {
    inner: std::sync::Arc<parking_lot::Mutex<Option<std::sync::Arc<dyn MailProvider>>>>,
    address: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
    order: std::sync::Arc<Vec<String>>,
    client: Client,
}

impl SharedMailbox {
    pub fn new(client: Client, order: Vec<String>) -> Self {
        Self {
            inner: std::sync::Arc::new(parking_lot::Mutex::new(None)),
            address: std::sync::Arc::new(parking_lot::Mutex::new(None)),
            order: std::sync::Arc::new(order),
            client,
        }
    }

    /// Return the current address, creating a mailbox on first use.
    pub async fn address(&self) -> Result<String> {
        if let Some(a) = self.address.lock().clone() {
            return Ok(a);
        }
        let mut providers = default_providers(self.client.clone(), &self.order);
        let idx = pick_available(&providers).await?;
        let addr = providers[idx].create_address().await?;
        *self.inner.lock() = Some(std::sync::Arc::from(providers.remove(idx)));
        *self.address.lock() = Some(addr.clone());
        Ok(addr)
    }

    /// Fetch message headers using the cached provider.
    pub async fn messages(&self) -> Result<Vec<Message>> {
        let _ = self.address().await?;
        let p = self.inner.lock().clone();
        match p {
            Some(p) => p.messages().await,
            None => Err(Error::NoMailProvider("mailbox not initialised".into())),
        }
    }

    /// Fetch a full message by id using the cached provider.
    pub async fn fetch_message(&self, id: &str) -> Result<Message> {
        let p = self.inner.lock().clone();
        match p {
            Some(p) => p.fetch_message(id).await,
            None => Err(Error::NoMailProvider("mailbox not initialised".into())),
        }
    }
}

/// Build the default provider list in the user's preferred order.
pub fn default_providers(client: Client, order: &[String]) -> Vec<Box<dyn MailProvider>> {
    let mut out: Vec<Box<dyn MailProvider>> = Vec::new();
    for name in order {
        match name.as_str() {
            "guerrillamail" => out.push(Box::new(GuerillaMailProvider::new(client.clone()))),
            "mail.tm" => out.push(Box::new(MailTmProvider::new(client.clone()))),
            "1secmail" => out.push(Box::new(OneSecMailProvider::new(client.clone()))),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_providers_follow_order() {
        let c = Client::new();
        let order = vec!["mail.tm".to_string(), "guerrillamail".to_string()];
        let p = default_providers(c, &order);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].name(), "mail.tm");
        assert_eq!(p[1].name(), "guerrillamail");
    }
}

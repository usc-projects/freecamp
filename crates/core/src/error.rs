//! The crate-wide error type.
//!
//! A single [`Error`] enum keeps the public surface small while still letting
//! callers match on the variants they care about (network, parse, protocol,
//! filesystem, …). [`Result`] is the crate's `type Result<T> = std::result::Result<T, Error>`.

use std::path::PathBuf;

/// The result type used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors produced by Freecamp.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// An HTTP request failed.
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// A URL could not be parsed.
    #[error("invalid url: {0}")]
    InvalidUrl(#[from] url::ParseError),

    /// The page was fetched but did not contain the expected data.
    #[error("parse error: {0}")]
    Parse(String),

    /// The Bandcamp protocol returned an unexpected/unsupported response.
    #[error("protocol error: {0}")]
    Protocol(String),

    /// The requested resource is not available for download.
    #[error("not available: {0}")]
    NotAvailable(String),

    /// No disposable-mailbox provider is currently reachable.
    #[error("no reachable mail provider: {0}")]
    NoMailProvider(String),

    /// A mail provider reported a failure.
    #[error("mail provider error: {provider}: {message}")]
    Mail { provider: String, message: String },

    /// Filesystem / IO failure, carrying the relevant path where known.
    #[error("io error: {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// A generic IO error without a specific path.
    #[error("io error: {0}")]
    IoMsg(#[from] std::io::Error),

    /// (De)serialization failure.
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    /// A TOML (de)serialization failure.
    #[error("config error: {0}")]
    Toml(#[from] toml::de::Error),

    /// The operation was cancelled by the user.
    #[error("cancelled")]
    Cancelled,

    /// The operation was paused by the user; partial state is preserved.
    #[error("paused")]
    Paused,

    /// A completed transfer failed content verification and was not finalised.
    #[error("verification failed: {0}")]
    VerifyFailed(String),

    /// Atomic replacement failed in a recoverable intermediate state:
    /// the original survives only at `backup`, the replacement at
    /// `replacement`, and the destination may be absent. Nothing was
    /// cleaned up; a later `recover_replacement` can restore it.
    #[error("recoverable replacement failure: target={target} backup={backup} replacement={replacement}: {source}")]
    RecoverableReplacement {
        target: PathBuf,
        backup: PathBuf,
        replacement: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// A metadata field cannot be represented in the target file format.
    #[error("unsupported field {field} for format {format}")]
    UnsupportedField { field: String, format: String },

    /// A supplied argument or setting is invalid.
    #[error("invalid argument: {0}")]
    Invalid(String),

    /// Any other error, with a free-form message.
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// Construct a parse error.
    pub fn parse(msg: impl Into<String>) -> Self {
        Error::Parse(msg.into())
    }

    /// Construct a protocol error.
    pub fn protocol(msg: impl Into<String>) -> Self {
        Error::Protocol(msg.into())
    }

    /// Construct a free-form error.
    pub fn other(msg: impl Into<String>) -> Self {
        Error::Other(msg.into())
    }

    /// Construct an IO error tied to a path.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }
}

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Errors produced by `deostone-launch` during preparation, verification, or process launch.
#[derive(Debug)]
pub enum LaunchError {
    NoDataDir,
    Io {
        context: String,
        source: io::Error,
    },
    Http {
        context: String,
        source: reqwest::Error,
    },
    Json {
        context: String,
        source: serde_json::Error,
    },
    Zip {
        path: PathBuf,
        source: zip::result::ZipError,
    },
    VersionNotFound(String),
    MissingField(String),
    Sha1Mismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },
    JavaNotFound(String),
    SecurityAlert {
        filename: String,
        sha256: String,
        family: String,
    },
    Other(String),
}

impl LaunchError {
    pub fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub fn http(context: impl Into<String>, source: reqwest::Error) -> Self {
        Self::Http {
            context: context.into(),
            source,
        }
    }

    pub fn json(context: impl Into<String>, source: serde_json::Error) -> Self {
        Self::Json {
            context: context.into(),
            source,
        }
    }
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDataDir => write!(f, "could not resolve OS local application data directory"),
            Self::Io { context, source } => write!(f, "{context}: {source}"),
            Self::Http { context, source } => write!(f, "{context}: {source}"),
            Self::Json { context, source } => write!(f, "{context}: {source}"),
            Self::Zip { path, source } => {
                write!(f, "failed to read zip archive {}: {source}", path.display())
            }
            Self::VersionNotFound(ver) => write!(f, "Minecraft version '{ver}' not found in manifest"),
            Self::MissingField(msg) => write!(f, "missing required manifest field: {msg}"),
            Self::Sha1Mismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "SHA-1 mismatch for {}: expected {expected}, got {actual}",
                path.display()
            ),
            Self::JavaNotFound(msg) => write!(f, "Java runtime not found: {msg}"),
            Self::SecurityAlert {
                filename,
                sha256,
                family,
            } => write!(
                f,
                "SECURITY ALERT: Blocked malicious mod '{filename}' ({family}, SHA-256: {sha256})"
            ),
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for LaunchError {}

pub type Result<T> = std::result::Result<T, LaunchError>;

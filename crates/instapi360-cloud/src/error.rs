//! Error and result types for the Insta360 cloud client.

use std::io;

/// Result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;

/// All failures the client can surface.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Transport-level failure (DNS, TLS, connection, timeout). The URL is
    /// stripped, so signed download links never reach logs.
    #[error("http transport error: {0}")]
    Http(#[source] reqwest::Error),

    /// The API returned a non-zero `code`/`errCode` in its JSON envelope.
    #[error("api error {code}: {message}")]
    Api {
        /// The envelope `code`, or the HTTP status when the body is not an envelope.
        code: i64,
        /// The API message. URLs in it are replaced with `<url>`.
        message: String,
    },

    /// Authentication / session problem (missing, expired, or rejected token).
    #[error("auth error: {0}")]
    Auth(String),

    /// A request header name or value is invalid (e.g. a token with control
    /// characters).
    #[error("invalid header: {0}")]
    Header(String),

    /// A response body could not be decoded into the expected shape.
    #[error("decode error: {0}")]
    Decode(#[from] serde_json::Error),

    /// Local I/O failure while writing a downloaded file.
    #[error("io error: {0}")]
    Io(#[from] io::Error),

    /// A download ended early: fewer bytes than the server declared.
    #[error("partial download: got {got} of {expected} bytes")]
    Partial {
        /// The bytes that the file holds, resume offset included.
        got: u64,
        /// The full size of the file, from the API or the response headers.
        expected: u64,
    },

    /// A resume started from a local file that does not match the remote one
    /// (the local file is longer than the remote file).
    #[error("cannot resume: local file has {local} bytes, remote has {remote}")]
    ResumeMismatch {
        /// The size of the local partial file in bytes.
        local: u64,
        /// The size of the remote file in bytes.
        remote: u64,
    },
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error::Http(e.without_url())
    }
}

impl Error {
    /// True when re-authenticating (refresh / re-login) is the right recovery.
    #[must_use]
    pub fn is_auth(&self) -> bool {
        matches!(self, Error::Auth(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_auth_errors_are_auth() {
        assert!(Error::Auth("x".into()).is_auth());
        assert!(
            !Error::Api {
                code: 1,
                message: "m".into()
            }
            .is_auth()
        );
        assert!(!Error::Header("s".into()).is_auth());
    }

    #[test]
    fn messages() {
        assert_eq!(
            Error::Api {
                code: 7,
                message: "m".into()
            }
            .to_string(),
            "api error 7: m"
        );
        assert_eq!(
            Error::Partial {
                got: 1,
                expected: 2
            }
            .to_string(),
            "partial download: got 1 of 2 bytes"
        );
        assert_eq!(
            Error::ResumeMismatch {
                local: 3,
                remote: 2
            }
            .to_string(),
            "cannot resume: local file has 3 bytes, remote has 2"
        );
        let io: Error = std::io::Error::other("disk").into();
        assert!(io.to_string().starts_with("io error"));
        let d: Error = serde_json::from_str::<u8>("x").unwrap_err().into();
        assert!(d.to_string().starts_with("decode error"));
    }
}

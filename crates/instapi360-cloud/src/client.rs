//! The HTTP client: header assembly, authenticated request dispatch and
//! envelope decoding. The endpoint methods live in the submodules.

mod account;
mod media;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use reqwest::Method;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::redirect::Policy;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::config::ClientConfig;
use crate::error::{Error, Result};
use crate::model::Envelope;
use crate::redact::redact_urls;
use crate::session::Session;

/// A "pc"+32-hex trace id, derived from a per-request seed (splitmix64 twice).
fn trace_hex(seed: u64) -> String {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let a = x ^ (x >> 31);
    let mut y = a.wrapping_add(0x9E37_79B9_7F4A_7C15);
    y = (y ^ (y >> 30)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let b = y ^ (y >> 29);
    format!("{a:016x}{b:016x}")
}

/// Async client for the Insta360 cloud API.
#[derive(Clone)]
pub struct Client {
    /// Plain client for CDN downloads (no API headers, default redirects).
    http: reqwest::Client,
    /// Client for API calls, which carry the session token.
    api: reqwest::Client,
    /// The identity values sent as headers with each API call.
    cfg: ClientConfig,
    /// Account/app API host (`/account/*`, `/app/*`).
    base: String,
    /// Cloud media API host (`/cloud/service/*`) — a different host.
    cloud_base: String,
    /// The next trace id seed. It starts at a random value, and clones share it.
    nonce_seed: std::sync::Arc<AtomicU64>,
}

impl Client {
    /// Constructs a client from config.
    ///
    /// A stalled connection fails after the read timeout instead of hanging;
    /// the timeout is per read, so long downloads are not cut off.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Http`] when the TLS or HTTP stack cannot be built.
    pub fn new(cfg: ClientConfig) -> Result<Self> {
        let builder = || {
            reqwest::Client::builder()
                .user_agent(cfg.user_agent.clone())
                .connect_timeout(Duration::from_secs(30))
                .read_timeout(Duration::from_secs(120))
        };
        let http = builder().build()?;
        let api = builder().redirect(api_redirect_policy()).build()?;
        let base = cfg.region.openapi_base().to_string();
        let cloud_base = cfg.region.cloud_base().to_string();
        // Random start, so trace ids differ between runs.
        let seed = {
            use std::hash::{BuildHasher, Hasher};
            std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish()
        };
        Ok(Client {
            http,
            api,
            base,
            cloud_base,
            cfg,
            nonce_seed: std::sync::Arc::new(AtomicU64::new(seed)),
        })
    }

    /// Access the underlying reqwest client (used by the download path for the
    /// OSS GET, which carries no API headers).
    #[must_use]
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Assemble the standard identity + auth headers for an API call.
    fn build_headers(&self, session: Option<&Session>) -> Result<HeaderMap> {
        let mut h = HeaderMap::new();
        let mut put = |name: &str, val: &str| -> Result<()> {
            if val.is_empty() {
                return Ok(());
            }
            let n = HeaderName::from_bytes(name.as_bytes())
                .map_err(|e| Error::Header(format!("bad header name {name}: {e}")))?;
            let v = HeaderValue::from_str(val)
                .map_err(|e| Error::Header(format!("bad header value for {name}: {e}")))?;
            h.insert(n, v);
            Ok(())
        };

        // Client identity — header names/values taken verbatim from the live
        // desktop app's outgoing requests (recovered from process memory).
        put("app_version", &self.cfg.app_version)?;
        put("app_traffic", &self.cfg.app_traffic)?;
        put("X-Equipment-Code", &self.cfg.equipment_code)?;
        put("x-insta360-platform", self.cfg.platform.header_value())?; // "pc/windows"
        put("X-Language", &self.cfg.language)?;
        put("X-MainLand", self.cfg.region.mainland_flag())?;
        put("Referer", "https://cloud.insta360.com/")?;
        // Trace id format observed: "pc" + 32 lowercase hex.
        let seed = self.nonce_seed.fetch_add(1, Ordering::Relaxed);
        put("X-Insta360-Trace-Id", &format!("pc{}", trace_hex(seed)))?;

        // Auth. The desktop app sends the session JWT in the `Authentication`
        // header; some endpoints also accept `X-User-Token`. Send both so we
        // work regardless of which the endpoint checks.
        if let Some(s) = session {
            put("Authentication", &s.user_token)?;
            put("X-User-Token", &s.user_token)?;
        }

        Ok(h)
    }

    /// Send a JSON API request and decode the `data` payload from the envelope.
    async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        url: &str,
        session: Option<&Session>,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<T> {
        let headers = self.build_headers(session)?;
        let mut req = self.api.request(method, url).headers(headers);
        if !query.is_empty() {
            req = req.query(query);
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;

        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(Error::Auth(format!("401 from {url}")));
        }

        let env: Envelope<T> = serde_json::from_str(&text).map_err(|e| Error::Api {
            code: i64::from(status.as_u16()),
            message: format!(
                "bad response from {url} (http {status}): {e}; body: {}",
                redact_urls(&text.chars().take(200).collect::<String>())
            ),
        })?;

        if !env.is_ok() {
            let code = env.code.unwrap_or(-1);
            // The API uses a dedicated code for token expiry; treat as auth.
            let raw = env.message.unwrap_or_default();
            // Classify on the raw text: redaction could remove the "token" hint.
            let is_auth = code == 401 || raw.to_lowercase().contains("token");
            let msg = redact_urls(&raw);
            if is_auth {
                return Err(Error::Auth(format!("api code {code}: {msg}")));
            }
            return Err(Error::Api { code, message: msg });
        }

        env.data.ok_or_else(|| Error::Api {
            code: 0,
            message: "empty data".into(),
        })
    }
}

/// API requests carry the session token in custom headers, which reqwest does
/// not strip on a redirect: only follow redirects to Insta360 HTTPS hosts.
fn api_redirect_policy() -> Policy {
    Policy::custom(|attempt| {
        let url = attempt.url();
        let trusted = url.scheme() == "https" && url.host_str().is_some_and(is_insta360_host);
        if !trusted {
            attempt.stop()
        } else if attempt.previous().len() >= 10 {
            attempt.error("too many redirects")
        } else {
            attempt.follow()
        }
    })
}

/// `insta360.com` or one of its subdomains.
fn is_insta360_host(host: &str) -> bool {
    host == "insta360.com" || host.ends_with(".insta360.com")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;

    #[test]
    fn insta360_hosts() {
        assert!(is_insta360_host("openapi-g.insta360.com"));
        assert!(is_insta360_host("insta360.com"));
        assert!(!is_insta360_host("evilinsta360.com"));
        assert!(!is_insta360_host("insta360.com.evil.net"));
    }

    #[tokio::test]
    async fn api_redirect_to_foreign_host_does_not_send_token() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let foreign = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let foreign_addr = foreign.local_addr().unwrap();
        let foreign_hit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hit = foreign_hit.clone();
        tokio::spawn(async move {
            let (mut sock, _) = foreign.accept().await.unwrap();
            hit.store(true, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"code":0,"data":{}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });
        let api = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_addr = api.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = api.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{foreign_addr}/steal\r\nContent-Length: 0\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let client = Client::new(ClientConfig::windows(crate::Region::Global)).unwrap();
        let session = Session::from_token("SECRET");
        let r: Result<Value> = client
            .request(
                Method::GET,
                &format!("http://{api_addr}/x"),
                Some(&session),
                &[],
                None,
            )
            .await;
        assert!(r.is_err());
        assert!(
            !foreign_hit.load(Ordering::SeqCst),
            "redirect target must not be contacted"
        );
    }
}

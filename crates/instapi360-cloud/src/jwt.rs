//! Unverified decoding of session JWT payloads.

use serde_json::Value;

/// Decodes the payload (the second dot-separated part) of `token` as JSON.
///
/// The signature is not verified. Returns `None` when `token` is not a JWT
/// with a base64url JSON payload.
fn jwt_payload(token: &str) -> Option<Value> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Decode a JWT's `exp` (unix seconds) without verifying the signature.
#[must_use]
pub fn jwt_exp(token: &str) -> Option<i64> {
    jwt_payload(token)?
        .get("exp")
        .and_then(serde_json::Value::as_i64)
}

/// If `token` looks like an Insta360 **session** token (a JWT whose payload
/// carries `openId`), return its `exp` (unix seconds). Used to pick the real
/// session token out of arbitrary strings scraped from a browser session.
#[must_use]
pub fn session_token_exp(token: &str) -> Option<i64> {
    let p = jwt_payload(token)?;
    if p.get("openId").is_some() {
        p.get("exp").and_then(serde_json::Value::as_i64)
    } else {
        None
    }
}

//! Entry points for the fuzz targets in `fuzz/`.
//!
//! The parsers are private to the crate. This module makes them reachable for
//! `cargo fuzz` only: it exists with the `fuzzing` feature, and it is not part
//! of the stable API.

use serde_json::Value;

use crate::model::PageCursor;
use crate::parse::{parse_file_parts, parse_media, parse_media_page};
use crate::redact::redact_urls;

/// Parses `data` as an API response body and runs every JSON shape parser on it.
///
/// The bytes come from the network in real use, so no input may cause a panic.
pub fn api_json(data: &[u8]) {
    let Ok(value) = serde_json::from_slice::<Value>(data) else {
        return;
    };

    let _page = parse_media_page(&value, &PageCursor::first(50));
    let _parts = parse_file_parts(&value);
    let _media = parse_media(&value);
}

/// Decodes `token` as a session JWT, as `login` and `import-token` do with
/// untrusted strings.
pub fn jwt(token: &str) {
    let _exp = crate::jwt_exp(token);
    let _session_exp = crate::session_token_exp(token);
}

/// Redacts URLs in `text` and checks that no `http://` or `https://` URL
/// stays in the result.
///
/// # Panics
///
/// Panics when the output still contains a URL scheme, so the fuzzer reports
/// a leak as a crash.
pub fn redact(text: &str) {
    let out = redact_urls(text);

    assert!(
        !out.contains("http://") && !out.contains("https://"),
        "redact_urls must remove every http(s) URL, but left one in {out:?}"
    );
}

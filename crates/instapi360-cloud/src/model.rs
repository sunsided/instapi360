//! Wire and domain types for cloud media.
//!
//! The API wraps every response in an envelope `{ code, ... , data }`. Media
//! items can be **multi-file** (an X5 dual-lens `.insv` is two files,
//! `VID_..._00_*.insv` + `VID_..._10_*.insv`; an Ace Pro 2 clip is one). We
//! model one logical [`Media`] as an asset owning a list of [`FilePart`]s.

use serde::{Deserialize, Serialize};

/// Standard response envelope. Insta360 has used both `code` and `errCode`
/// across versions, and both `errInfo`/`msg` for the message; accept all.
#[derive(Debug, Deserialize)]
pub struct Envelope<T> {
    /// The result code (`code` or `errCode`). `0` or `None` means success.
    #[serde(alias = "errCode")]
    pub code: Option<i64>,
    /// The result message (`message`, `msg` or `errInfo`), if any.
    #[serde(alias = "errInfo", alias = "msg", alias = "message")]
    pub message: Option<String>,
    /// The payload. Some successful calls send no payload.
    pub data: Option<T>,
}

impl<T> Envelope<T> {
    /// `true` when the envelope reports success (`code` is 0 or absent).
    pub fn is_ok(&self) -> bool {
        self.code.unwrap_or(0) == 0
    }
}

/// Opaque identifier for a cloud media item.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MediaId(pub String);

impl std::fmt::Display for MediaId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Kind of media, derived from the API's `mediaType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    /// 360 footage (`.insv`), single- or dual-lens.
    Insv360,
    /// Flat / standard video (`.mp4`).
    FlatVideo,
    /// Photo (`.insp`/`.jpg`/`.dng`).
    Photo,
    /// Unknown / not yet mapped.
    Other,
}

/// One downloadable file belonging to a [`Media`]. For dual-lens 360 clips
/// there are two of these.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilePart {
    /// Original filename, e.g. `VID_20250514_192854_00_005.insv`.
    pub file_name: String,
    /// Size in bytes as reported by the API (`fileSize`).
    pub size: u64,
    /// Signed download URL (Alibaba OSS). Short-lived — resolve just-in-time.
    pub url: String,
    /// Expected MD5 if the API provides one, for integrity checking.
    pub md5: Option<String>,
}

/// A logical cloud media asset (may span multiple [`FilePart`]s).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Media {
    /// The cloud id (`mediaId`). Use it for detail and download requests.
    pub id: MediaId,
    /// Display / base name (`mediaName`).
    pub name: String,
    /// The kind, from the file extension or the API's `mediaType`.
    pub kind: MediaKind,
    /// Original size in bytes summed across parts (`downOriginalSize`).
    pub size_original: u64,
    /// Capture time (unix seconds) if known (`mediaTime`/`create_time`).
    pub time_unix: Option<i64>,
    /// Camera model if the API reports it (`camera_name`).
    pub camera: Option<String>,
    /// The files that make up this asset.
    pub parts: Vec<FilePart>,
}

/// One page of a media listing plus the cursor to fetch the next page.
#[derive(Debug, Clone)]
pub struct MediaPage {
    /// The media items on this page, in API order. Items without an id are dropped.
    pub items: Vec<Media>,
    /// Total item count reported by the API (`totalCount`), if present.
    pub total: Option<u64>,
    /// Opaque cursor / next page token; `None` when there are no more pages.
    pub next: Option<PageCursor>,
}

/// Pagination request cursor.
#[derive(Debug, Clone, Default)]
pub struct PageCursor {
    /// Page index (1-based) or offset, depending on the endpoint.
    pub page: u32,
    /// Page size.
    pub count: u32,
}

impl PageCursor {
    /// The cursor for page 1, with `count` items for each page.
    #[must_use]
    pub fn first(count: u32) -> Self {
        PageCursor { page: 1, count }
    }

    /// The cursor for the page after this one, with the same page size.
    ///
    /// The page number cannot overflow in practice: a listing stops at the
    /// API's total, which is far below `u32::MAX` pages.
    #[must_use]
    pub fn next(&self) -> Self {
        PageCursor {
            page: self.page + 1,
            count: self.count,
        }
    }
}

/// Authenticated account profile (subset we need). Parsed by hand in
/// `Client::profile`, because the API's overlapping keys defeat serde aliases.
#[derive(Debug, Clone)]
pub struct Profile {
    /// The account id (`userId` and similar keys), if the API sends one.
    pub user_id: Option<String>,
    /// The account email address, if the API sends one.
    pub email: Option<String>,
    /// The display name (`nickName` and similar keys), if the API sends one.
    pub name: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_accepts_both_field_spellings() {
        let a: Envelope<u8> = serde_json::from_str(r#"{"code":0,"msg":"ok","data":1}"#).unwrap();
        assert!(a.is_ok());
        assert_eq!(a.message.as_deref(), Some("ok"));
        let b: Envelope<u8> = serde_json::from_str(r#"{"errCode":5,"errInfo":"bad"}"#).unwrap();
        assert!(!b.is_ok());
        assert_eq!((b.code, b.message.as_deref()), (Some(5), Some("bad")));
        let c: Envelope<u8> = serde_json::from_str(r#"{"data":2}"#).unwrap();
        assert!(c.is_ok(), "a missing code reads as success for reads");
    }

    #[test]
    fn cursor_pages_forward() {
        let c = PageCursor::first(50);
        assert_eq!((c.page, c.count), (1, 50));
        let n = c.next().next();
        assert_eq!((n.page, n.count), (3, 50));
    }

    #[test]
    fn media_id_displays_raw() {
        assert_eq!(MediaId("abc".into()).to_string(), "abc");
    }
}

//! Lenient JSON parsers for API responses. Field names and shapes vary across
//! API versions, so each value is looked up under several keys.

use std::path::Path;

use serde_json::Value;

use crate::model::{FilePart, Media, MediaId, MediaKind, MediaPage, PageCursor};

/// The first of `keys` in `v` that holds an unsigned integer, as a JSON number
/// or as a decimal string.
pub(crate) fn as_u64(v: &Value, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(n) = v.get(k) {
            if let Some(u) = n.as_u64() {
                return Some(u);
            }
            if let Some(s) = n.as_str() {
                if let Ok(u) = s.parse() {
                    return Some(u);
                }
            }
        }
    }
    None
}

/// The first of `keys` in `v` that holds a JSON string.
pub(crate) fn as_str(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
            return Some(s.to_string());
        }
    }
    None
}

/// The media kind of `name`. The file extension decides first; the API's
/// `mediaType` decides when the extension is unknown.
fn classify(media_type: Option<&str>, name: &str) -> MediaKind {
    let extension = Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("insv") => return MediaKind::Insv360,
        Some("insp" | "jpg" | "dng") => return MediaKind::Photo,
        Some("mp4") => return MediaKind::FlatVideo,
        _ => {}
    }

    match media_type {
        Some(t) if t.contains("photo") || t.contains("image") => MediaKind::Photo,
        Some(t) if t.contains("video") => MediaKind::FlatVideo,
        _ => MediaKind::Other,
    }
}

/// Extract the file parts from a media/detail/download JSON object.
pub(crate) fn parse_file_parts(v: &Value) -> Vec<FilePart> {
    // `paths` is the download-resolve shape ([{index,name,size,url}]); the
    // others cover detail/upload variants.
    let arr = [
        "paths",
        "files",
        "fileList",
        "mediaUploadRespList",
        "downloadList",
    ]
    .iter()
    .find_map(|k| v.get(k).and_then(|x| x.as_array()))
    // Some responses nest under `data`.
    .or_else(|| {
        v.get("data").and_then(|d| {
            ["paths", "files", "fileList"]
                .iter()
                .find_map(|k| d.get(k).and_then(|x| x.as_array()))
        })
    });

    if let Some(items) = arr {
        return items
            .iter()
            .filter_map(|it| {
                let url = as_str(it, &["download_url", "downloadUrl", "url", "downloadPath"])?;
                let name = as_str(it, &["fileName", "file_name", "name"])
                    .unwrap_or_else(|| fallback_name(&url, "part"));
                let size = as_u64(it, &["fileSize", "size", "mediaSize"]).unwrap_or(0);
                // File hashes only: `coverMd5` is the thumbnail's hash.
                let md5 = as_str(it, &["md5", "fileMd5"]);
                Some(FilePart {
                    file_name: name,
                    size,
                    url,
                    md5,
                })
            })
            .collect();
    }

    // Single-file shape: a bare download_url on the object itself.
    if let Some(url) = as_str(v, &["download_url", "downloadUrl", "url", "downloadPath"]) {
        let name = as_str(v, &["mediaName", "fileName", "name"])
            .unwrap_or_else(|| fallback_name(&url, "media"));
        let size = as_u64(v, &["downOriginalSize", "fileSize", "mediaSize"]).unwrap_or(0);
        let md5 = as_str(v, &["md5", "fileMd5"]);
        return vec![FilePart {
            file_name: name,
            size,
            url,
            md5,
        }];
    }

    Vec::new()
}

/// Parse a single media object (list/detail item, field names from the live API).
pub(crate) fn parse_media(v: &Value) -> Option<Media> {
    let id = as_str(v, &["mediaId", "id", "uuid"])?;
    let name = as_str(v, &["mediaName", "name", "fileName"]).unwrap_or_else(|| id.clone());
    let media_type = as_str(v, &["mediaType", "type"]);
    let kind = classify(media_type.as_deref(), &name);
    let size = as_u64(
        v,
        &["mediaSize", "downOriginalSize", "fileSize", "file_size"],
    )
    .unwrap_or(0);
    let time = as_u64(
        v,
        &["createTime", "mediaTime", "create_time", "upload_time_s"],
    )
    .and_then(unix_seconds);
    let camera = as_str(v, &["cameraType", "camera_name", "cameraName", "camera"]);

    // Prefer the download-resolve `paths` (with URLs); otherwise synthesize
    // name-only parts from `fileItems` (array of filenames) so the part count
    // and multi-file grouping are correct even in a plain listing.
    let mut parts = parse_file_parts(v);
    if parts.is_empty() {
        if let Some(items) = v.get("fileItems").and_then(|x| x.as_array()) {
            parts = items
                .iter()
                .filter_map(|x| x.as_str())
                .map(|n| FilePart {
                    file_name: n.to_string(),
                    size: 0,
                    url: String::new(),
                    md5: None,
                })
                .collect();
        }
    }
    Some(Media {
        id: MediaId(id),
        name,
        kind,
        size_original: size,
        time_unix: time,
        camera,
        parts,
    })
}

/// A timestamp in unix seconds from an API time value.
///
/// The API sends unix milliseconds (for example `createTime` 1787429512249),
/// and some older fields send seconds. Values above 10^12 are milliseconds.
/// Returns `None` for a value that does not fit an `i64`.
fn unix_seconds(value: u64) -> Option<i64> {
    let seconds = if value > 1_000_000_000_000 {
        value / 1000
    } else {
        value
    };

    i64::try_from(seconds).ok()
}

/// Parse a list response into a page.
pub(crate) fn parse_media_page(v: &Value, cursor: &PageCursor) -> MediaPage {
    let arr = ["list", "mediaVos", "mediaInfos", "medias", "items"]
        .iter()
        .find_map(|k| v.get(k).and_then(|x| x.as_array()))
        .cloned()
        .or_else(|| v.as_array().cloned())
        .unwrap_or_default();

    let items: Vec<Media> = arr.iter().filter_map(parse_media).collect();
    let total = as_u64(v, &["total_count", "totalCount", "total", "count"]);
    let got_so_far = u64::from(cursor.page) * u64::from(cursor.count);
    let next = match total {
        Some(t) if got_so_far < t && !items.is_empty() => Some(cursor.next()),
        None if u32::try_from(items.len()) == Ok(cursor.count) => Some(cursor.next()),
        _ => None,
    };

    MediaPage { items, total, next }
}

/// The last path segment of `url`, or `default` when it has none. Never taken
/// from the query string or fragment: a signed URL carries its signature there.
fn fallback_name(url: &str, default: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    path.rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(default)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_name_excludes_signed_query() {
        let v = serde_json::json!({"paths":[{"url":"https://x.example/a/VID_1.insv?Expires=1&Signature=SECRET","size":5}]});
        let parts = parse_file_parts(&v);
        assert_eq!(parts[0].file_name, "VID_1.insv");
        assert!(!parts[0].file_name.contains("SECRET"));
    }

    #[test]
    fn single_file_fallback_name_excludes_signed_query() {
        let v = serde_json::json!({"downloadUrl":"https://x.example/a/VID_2.insv?Expires=1&Signature=SECRET","fileSize":5});
        let parts = parse_file_parts(&v);
        assert_eq!(parts[0].file_name, "VID_2.insv");
        let v = serde_json::json!({"downloadUrl":"https://x.example/?Signature=SECRET"});
        assert_eq!(parse_file_parts(&v)[0].file_name, "media");
    }

    #[test]
    fn cover_md5_is_not_a_file_md5() {
        let v = serde_json::json!({"paths":[{"url":"https://x/a/VID_1.insv","name":"VID_1.insv","size":5,"coverMd5":"0123456789abcdef0123456789abcdef"}]});
        assert_eq!(parse_file_parts(&v)[0].md5, None);
        let v = serde_json::json!({"downloadUrl":"https://x/a/VID_1.insv","fileSize":5,"coverMd5":"0123456789abcdef0123456789abcdef"});
        assert_eq!(parse_file_parts(&v)[0].md5, None);
        let v = serde_json::json!({"paths":[{"url":"https://x/a/VID_1.insv","size":5,"fileMd5":"0123456789abcdef0123456789abcdef"}]});
        assert!(parse_file_parts(&v)[0].md5.is_some());
    }

    #[test]
    fn media_page_next_cursor() {
        let items = |n: usize| -> Vec<Value> {
            (0..n)
                .map(|i| serde_json::json!({"mediaId": format!("m{i}")}))
                .collect()
        };
        let next = |v: Value, page: u32| {
            let c = PageCursor { page, count: 2 };
            parse_media_page(&v, &c).next.map(|n| n.page)
        };
        // Total known: more pages until page * count reaches it.
        assert_eq!(
            next(serde_json::json!({"list": items(2), "totalCount": 5}), 1),
            Some(2)
        );
        assert_eq!(
            next(serde_json::json!({"list": items(1), "totalCount": 5}), 3),
            None
        );
        assert_eq!(
            next(serde_json::json!({"list": [], "totalCount": 5}), 2),
            None
        );
        // Total unknown: a full page means there may be more, a short one ends.
        assert_eq!(next(serde_json::json!({"list": items(2)}), 1), Some(2));
        assert_eq!(next(serde_json::json!({"list": items(1)}), 2), None);
        // Bare array shape.
        let page = parse_media_page(&Value::Array(items(2)), &PageCursor::first(2));
        assert_eq!(page.items.len(), 2);
    }
}

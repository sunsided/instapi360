//! Cloud media endpoints on the regional service host: listing, detail and
//! download resolution.

use reqwest::Method;
use serde_json::Value;

use super::Client;
use crate::error::{Error, Result};
use crate::model::{FilePart, Media, MediaId, MediaPage, PageCursor};
use crate::parse::{parse_file_parts, parse_media, parse_media_page};
use crate::session::Session;

impl Client {
    /// Lists one page of cloud media
    /// (`GET service-*/cloud/service/media/view/list?pageNumber&pageSize`).
    ///
    /// `next` in the result is the cursor for the following page, or `None`
    /// after the last page.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Http`] on a transport failure, [`Error::Auth`] when the
    /// API rejects the session, and [`Error::Api`] for any other API error or
    /// a body that is not a JSON envelope.
    pub async fn list_media(&self, session: &Session, cursor: PageCursor) -> Result<MediaPage> {
        let url = format!("{}/cloud/service/media/view/list", self.cloud_base);
        let q = [
            ("pageNumber", cursor.page.to_string()),
            ("pageSize", cursor.count.to_string()),
        ];
        let raw: Value = self
            .request(Method::GET, &url, Some(session), &q, None)
            .await?;
        Ok(parse_media_page(&raw, &cursor))
    }

    /// Fetches the full detail of one media item
    /// (`GET service-*/cloud/service/media/view/detail?mediaId`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Http`] on a transport failure, [`Error::Auth`] when the
    /// API rejects the session, and [`Error::Api`] for any other API error or
    /// a body that is not a JSON envelope.
    /// [`Error::Api`] also means that the response holds no media item.
    pub async fn media_detail(&self, session: &Session, id: &MediaId) -> Result<Media> {
        let url = format!("{}/cloud/service/media/view/detail", self.cloud_base);
        let q = [("mediaId", id.0.clone())];
        let raw: Value = self
            .request(Method::GET, &url, Some(session), &q, None)
            .await?;
        parse_media(&raw).ok_or_else(|| Error::Api {
            code: 0,
            message: "detail had no media".into(),
        })
    }

    /// Resolve the signed CDN download URL(s) for a media item
    /// (`GET service-*/cloud/service/media/download?mediaId`). Returns one
    /// [`FilePart`] per file (the response's `data.paths[]`).
    ///
    /// The `resourceKey` URLs are short-lived (~24h) — download promptly.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Http`] on a transport failure, [`Error::Auth`] when the
    /// API rejects the session, and [`Error::Api`] for any other API error or
    /// a body that is not a JSON envelope.
    /// [`Error::Api`] also means that the response holds no file part.
    pub async fn resolve_download(&self, session: &Session, id: &MediaId) -> Result<Vec<FilePart>> {
        let url = format!("{}/cloud/service/media/download", self.cloud_base);
        let q = [("mediaId", id.0.clone())];
        let raw: Value = self
            .request(Method::GET, &url, Some(session), &q, None)
            .await?;
        let parts = parse_file_parts(&raw);
        if parts.is_empty() {
            return Err(Error::Api {
                code: 0,
                message: "download response had no file parts".into(),
            });
        }
        Ok(parts)
    }
}

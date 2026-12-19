//! Streaming, resumable downloads of file parts from OSS signed URLs.
//!
//! The core [`Client::download_part`] takes any `AsyncWrite` sink and an optional
//! starting offset (HTTP `Range`) so it serves both the CLI (writing to a file)
//! and a future Android caller without the core crate touching the filesystem.

use futures::StreamExt;
use reqwest::StatusCode;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::client::Client;
use crate::error::{Error, Result};
use crate::model::FilePart;

/// Progress callback: `(bytes_done, total_bytes_if_known)`.
pub trait ProgressSink: FnMut(u64, Option<u64>) {}
impl<T: FnMut(u64, Option<u64>)> ProgressSink for T {}

impl Client {
    /// Stream one [`FilePart`] into `sink`, resuming from byte `from`.
    ///
    /// * `from` — resume offset; pass 0 for a fresh download. Sent as an HTTP
    ///   `Range: bytes=from-` header. `sink` must already hold those `from`
    ///   bytes (e.g. a file opened for append). A server that ignores the range
    ///   is handled; a part that is already complete returns `Ok` at once.
    /// * `progress` — invoked as bytes arrive with the running total.
    ///
    /// On a `403` (OSS URL expired) the caller should re-`resolve_download` and
    /// retry with the new URL and the same `from`.
    ///
    /// # Errors
    ///
    /// - [`Error::Auth`] when the CDN answers `403`: the signed URL has expired.
    /// - [`Error::Http`] on a transport failure or another HTTP error status.
    /// - [`Error::Io`] when `sink` fails to write.
    /// - [`Error::Partial`] when the body ends before the expected size.
    /// - [`Error::ResumeMismatch`] when the local data is longer than the remote file.
    pub async fn download_part<W, P>(
        &self,
        part: &FilePart,
        mut sink: W,
        from: u64,
        mut progress: P,
    ) -> Result<()>
    where
        W: AsyncWrite + Unpin,
        P: ProgressSink,
    {
        let Some((resp, skip)) = self.open_range(part, from, &mut progress).await? else {
            return Ok(());
        };

        let total = expected_total(part.size, resp.content_length(), from, skip);
        progress(from, total);

        let (done, left) = stream_body(resp, &mut sink, from, skip, total, &mut progress).await?;
        check_complete(from, done, left, total)
    }

    /// Sends the ranged GET for `part` from byte `from` and sorts out the status.
    ///
    /// Returns `None` when the part is already complete (`416` at the end of
    /// the file), else the response and the number of leading body bytes to
    /// skip. That count is `from` when the server ignored the range and sent
    /// the whole file (`200`), and `0` for a `206` answer.
    async fn open_range<P: ProgressSink>(
        &self,
        part: &FilePart,
        from: u64,
        progress: &mut P,
    ) -> Result<Option<(reqwest::Response, u64)>> {
        let mut req = self.http().get(&part.url);
        if from > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={from}-"));
        }

        let resp = req.send().await?;
        let status = resp.status();
        if status == StatusCode::FORBIDDEN {
            return Err(Error::Auth(
                "OSS url expired (403) — re-resolve download".into(),
            ));
        }

        if from > 0 && status == StatusCode::RANGE_NOT_SATISFIABLE {
            // Nothing exists past `from`: complete, unless the remote is shorter.
            let remote = content_range_total(&resp).or((part.size > 0).then_some(part.size));
            if let Some(remote) = remote.filter(|&remote| remote != from) {
                return Err(Error::ResumeMismatch {
                    local: from,
                    remote,
                });
            }

            progress(from, Some(from));
            return Ok(None);
        }

        let resp = resp.error_for_status()?;
        let skip = if status == StatusCode::PARTIAL_CONTENT {
            0
        } else {
            from
        };

        Ok(Some((resp, skip)))
    }
}

/// The full size of the file in bytes, if known.
///
/// The declared part size wins. Otherwise the content length gives it: for a
/// `206` answer (`skip == 0`) the body starts at `from`, for a `200` answer
/// the body is the whole file.
fn expected_total(declared: u64, content_len: Option<u64>, from: u64, skip: u64) -> Option<u64> {
    if declared > 0 {
        Some(declared)
    } else if skip == 0 {
        content_len.map(|len| len.saturating_add(from))
    } else {
        content_len
    }
}

/// Writes the response body to `sink` and drops its first `skip` bytes.
///
/// Returns the file position after the last byte written (it starts at
/// `from`) and the count of skip bytes that the body did not supply.
async fn stream_body<W, P>(
    resp: reqwest::Response,
    sink: &mut W,
    from: u64,
    mut skip: u64,
    total: Option<u64>,
    progress: &mut P,
) -> Result<(u64, u64)>
where
    W: AsyncWrite + Unpin,
    P: ProgressSink,
{
    let mut done = from;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        let cut = usize::try_from(skip).map_or(chunk.len(), |s| s.min(chunk.len()));
        let (dropped, kept) = chunk.split_at(cut);
        skip -= dropped.len() as u64;
        sink.write_all(kept).await?;
        done = done.saturating_add(kept.len() as u64);
        progress(done, total);
    }

    sink.flush().await?;
    Ok((done, skip))
}

/// Checks that the download reached the end of the file.
///
/// `left` is the count of skip bytes that a full-file (`200`) body did not
/// supply: then the remote file is shorter than the local one.
fn check_complete(from: u64, done: u64, left: u64, total: Option<u64>) -> Result<()> {
    if left > 0 {
        return Err(Error::ResumeMismatch {
            local: from,
            remote: from - left,
        });
    }

    match total {
        Some(expected) if done < expected => Err(Error::Partial {
            got: done,
            expected,
        }),
        _ => Ok(()),
    }
}

/// The complete length from a `Content-Range: bytes */N` (or `a-b/N`) header.
fn content_range_total(resp: &reqwest::Response) -> Option<u64> {
    resp.headers()
        .get(reqwest::header::CONTENT_RANGE)?
        .to_str()
        .ok()?
        .rsplit('/')
        .next()?
        .trim()
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientConfig, Region};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Serve one canned HTTP response on a local port; returns its URL.
    async fn serve_once(response: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            sock.write_all(response.as_bytes()).await.unwrap();
            sock.shutdown().await.unwrap();
        });
        format!("http://{addr}/VID.insv")
    }

    fn part(url: String, size: u64) -> FilePart {
        FilePart {
            file_name: "VID.insv".into(),
            size,
            url,
            md5: None,
        }
    }

    async fn fetch(url: String, size: u64, from: u64) -> (Result<()>, Vec<u8>) {
        let client = Client::new(ClientConfig::windows(Region::Global)).unwrap();
        let mut sink = Vec::new();
        let r = client
            .download_part(&part(url, size), &mut sink, from, |_, _| {})
            .await;
        (r, sink)
    }

    #[tokio::test]
    async fn range_ignored_by_server_does_not_duplicate_bytes() {
        let url = serve_once("HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789").await;
        let (r, sink) = fetch(url, 10, 4).await;
        r.unwrap();
        assert_eq!(sink, b"456789");
    }

    #[tokio::test]
    async fn partial_content_is_appended_as_is() {
        let url = serve_once(
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4-9/10\r\nContent-Length: 6\r\n\r\n456789",
        )
        .await;
        let (r, sink) = fetch(url, 0, 4).await;
        r.unwrap();
        assert_eq!(sink, b"456789");
    }

    #[tokio::test]
    async fn range_not_satisfiable_at_end_is_complete() {
        let url = serve_once(
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */10\r\nContent-Length: 0\r\n\r\n",
        )
        .await;
        let (r, sink) = fetch(url, 0, 10).await;
        r.unwrap();
        assert_eq!(sink, b"");
    }

    #[tokio::test]
    async fn local_file_longer_than_remote_is_an_error() {
        let url = serve_once(
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */8\r\nContent-Length: 0\r\n\r\n",
        )
        .await;
        let (r, _) = fetch(url, 0, 10).await;
        assert!(matches!(
            r,
            Err(Error::ResumeMismatch {
                local: 10,
                remote: 8
            })
        ));
    }

    #[tokio::test]
    async fn short_body_is_partial() {
        let url = serve_once("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n012").await;
        let (r, _) = fetch(url, 10, 0).await;
        assert!(matches!(
            r,
            Err(Error::Partial {
                got: 3,
                expected: 10
            })
        ));
    }
}

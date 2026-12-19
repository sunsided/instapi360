//! # instapi360
//!
//! Access your own media in the Insta360 cloud. This crate re-exports
//! [`instapi360_cloud`], the async client library, so `instapi360` and
//! `instapi360-cloud` give the same API.
//!
//! - Library: depend on this crate or on [`instapi360-cloud`](https://crates.io/crates/instapi360-cloud).
//! - Command-line tool: `cargo install --locked instapi360-cli` installs the
//!   `instapi360` binary ([`instapi360-cli`](https://crates.io/crates/instapi360-cli)).
//!
//! ```no_run
//! # async fn run() -> instapi360::Result<()> {
//! use instapi360::{Client, ClientConfig, PageCursor, Region, Session};
//!
//! let client = Client::new(ClientConfig::windows(Region::Global))?;
//! let session = Session::from_token("<captured X-User-Token>");
//! let page = client.list_media(&session, PageCursor::first(50)).await?;
//! println!("{} item(s)", page.items.len());
//! # Ok(()) }
//! ```

#![forbid(unsafe_code)]

#[doc(inline)]
pub use instapi360_cloud::*;

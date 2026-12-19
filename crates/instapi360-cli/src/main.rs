//! `instapi360` — CLI over `instapi360-cloud`: import a session token, inspect the
//! account, list cloud media, and download originals.
//!
//! Session model: sign in once (`login` in a real browser, or `import-token`),
//! then the session renews itself headlessly via `/account/v2/refreshToken`.

#![forbid(unsafe_code)]

#[cfg(feature = "login")]
mod login;
mod store;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use clap::{Parser, Subcommand};
use directories::ProjectDirs;
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use instapi360_cloud::{
    Client, ClientConfig, FilePart, MediaId, PageCursor, Region, Session, SessionStore,
};
use store::{AppConfig, FileSessionStore};
use tokio::io::BufWriter;

/// List and download original media from the Insta360 cloud
#[derive(Parser)]
#[command(name = "instapi360", version)]
struct Cli {
    /// Cloud region.
    #[arg(long, value_enum, default_value = "global", global = true)]
    region: RegionArg,

    /// Override the per-install equipment code (X-Equipment-Code).
    #[arg(long, env = "INSTA360_EQUIPMENT_CODE", global = true)]
    equipment_code: Option<String>,

    /// The command to run.
    #[command(subcommand)]
    cmd: Command,
}

/// The `--region` values. Each one maps to a [`Region`].
#[derive(Copy, Clone, clap::ValueEnum)]
enum RegionArg {
    /// Global cloud (EU media host). The default.
    Global,
    /// Mainland China cloud.
    Cn,
    /// Insta360 test environment.
    Test,
    /// US cloud (Virginia media host).
    Us,
}

impl From<RegionArg> for Region {
    fn from(r: RegionArg) -> Self {
        match r {
            RegionArg::Global => Region::Global,
            RegionArg::Cn => Region::Cn,
            RegionArg::Test => Region::Test,
            RegionArg::Us => Region::Us,
        }
    }
}

/// The CLI subcommands.
#[derive(Subcommand)]
enum Command {
    /// Store a session token from the app, so the CLI can act headlessly and
    /// renew the session without re-login.
    ImportToken {
        /// The session/access token value.
        token: String,
    },
    /// Renew the stored session (mints a fresh token from the current one).
    Refresh,
    /// Interactive login: open a browser, sign in, capture the session token.
    /// (Requires the `login` feature — on by default.)
    Login,
    /// Show the authenticated account profile.
    Whoami,
    /// List cloud media.
    List {
        /// Page size.
        #[arg(long, default_value_t = 50)]
        count: u32,
        /// Fetch and print all pages, not just the first.
        #[arg(long)]
        all: bool,
    },
    /// Print the files of one media item (`file_name<TAB>size<TAB>md5`), never the signed URLs. Downloads nothing.
    Parts {
        /// A `mediaId`.
        media_id: String,
    },
    /// Download directly from a resolved CDN resourceKey URL (bypasses the API).
    /// Useful today: paste a `SOURCE_URL` from the app's `download.db`.
    DownloadUrl {
        /// The full https URL including `?resourceKey=...`.
        url: String,
        /// Output directory.
        #[arg(long, default_value = "./footage")]
        out: PathBuf,
        /// Resume a partial file.
        #[arg(long)]
        resume: bool,
    },
    /// Download a media item (or `all`) to a directory.
    Download {
        /// A `mediaId`, or the literal `all`.
        target: String,
        /// Output directory.
        #[arg(long, default_value = "./footage")]
        out: PathBuf,
        /// Resume partial files instead of re-downloading.
        #[arg(long)]
        resume: bool,
    },
}

/// The per-user config directory, for example `~/.config/instapi360` on Linux.
fn config_dir() -> Result<PathBuf> {
    let pd = ProjectDirs::from("com", "instapi360", "instapi360")
        .ok_or_else(|| anyhow!("cannot determine config directory"))?;
    Ok(pd.config_dir().to_path_buf())
}

/// The client config for the region from `cli` and the resolved equipment code.
fn build_config(cli: &Cli, equipment_code: String) -> ClientConfig {
    let mut cfg = ClientConfig::windows(cli.region.into());
    cfg.equipment_code = equipment_code;
    cfg
}

/// Resolve the equipment code: explicit flag/env wins (and is persisted);
/// otherwise a saved value; otherwise a newly generated random one.
fn resolve_equipment_code(cli: &Cli, cfg_path: &std::path::Path) -> String {
    let mut app = AppConfig::load(cfg_path);
    if let Some(ec) = &cli.equipment_code {
        if app.equipment_code.as_deref() != Some(ec) {
            app.equipment_code = Some(ec.clone());
            let _ = app.save(cfg_path);
        }
        return ec.clone();
    }
    if let Some(ec) = app.equipment_code.clone() {
        return ec;
    }
    let generated = store::generate_equipment_code();
    app.equipment_code = Some(generated.clone());
    let _ = app.save(cfg_path);
    generated
}

/// Loads the stored session, or fails with a hint to sign in first.
fn load_session(store: &FileSessionStore) -> Result<Session> {
    store
        .load()?
        .ok_or_else(|| anyhow!("no session — run `instapi360 import-token <TOKEN>` first"))
}

/// Seconds before expiry at which we proactively renew (3 days).
const REFRESH_MARGIN_SECS: i64 = 3 * 24 * 3600;

/// The current time in unix seconds. A clock before 1970 reads as `0`.
fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A human note like " (expires in 29 days)" from a unix-seconds expiry.
fn expiry_note(exp: i64) -> String {
    let days = (exp - now_unix()) / 86_400;
    if days < 0 {
        " (expired)".to_string()
    } else {
        format!(" (expires in {days} days)")
    }
}

/// Load the session and renew it if it is missing an expiry or within the
/// refresh margin, persisting the fresh token. Keeps the CLI usable without the
/// user ever manually refreshing.
async fn ensure_fresh(client: &Client, store: &FileSessionStore) -> Result<Session> {
    let session = load_session(store)?;
    let due = session.expires_at.is_none() || session.is_expired(now_unix() + REFRESH_MARGIN_SECS);
    if !due {
        return Ok(session);
    }
    match client.refresh(&session).await {
        Ok(renewed) => {
            store.save(&renewed)?;
            Ok(renewed)
        }
        // If renewal fails but the token is still valid, proceed with it.
        Err(e) if !session.is_expired(now_unix()) => {
            eprintln!("warning: token refresh failed ({e}); using existing token");
            Ok(session)
        }
        Err(e) => Err(e).context("session expired and refresh failed — re-import a token"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    init_tracing();

    let cli = Cli::parse();
    let dir = config_dir()?;
    let store = FileSessionStore::new(dir.join("session.json"));
    let equipment_code = resolve_equipment_code(&cli, &dir.join("config.json"));
    let client = Client::new(build_config(&cli, equipment_code)).context("building client")?;

    match &cli.cmd {
        Command::ImportToken { token } => import_token(&store, token),
        Command::Refresh => refresh(&client, &store).await,
        Command::Login => login(&store).await,
        Command::Whoami => whoami(&client, &store).await,
        Command::List { count, all } => list(&client, &store, *count, *all).await,
        Command::Parts { media_id } => parts(&client, &store, media_id).await,
        Command::DownloadUrl { url, out, resume } => download_url(&client, url, out, *resume).await,
        Command::Download {
            target,
            out,
            resume,
        } => download(&client, &store, target, out, *resume).await,
    }
}

/// Sends log output to stderr. `RUST_LOG` sets the filter; the default is
/// `instapi360=info`.
fn init_tracing() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "instapi360=info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
}

/// `import-token`: stores `token` as the session, with the expiry from its JWT payload.
fn import_token(store: &FileSessionStore, token: &str) -> Result<()> {
    let mut session = Session::from_token(token.trim());
    session.expires_at = instapi360_cloud::jwt_exp(&session.user_token);
    store.save(&session)?;
    println!(
        "Token stored at {}{}",
        store.path().display(),
        session.expires_at.map(expiry_note).unwrap_or_default()
    );

    Ok(())
}

/// `refresh`: renews the stored session now, whatever its expiry.
async fn refresh(client: &Client, store: &FileSessionStore) -> Result<()> {
    let session = load_session(store)?;
    let renewed = client
        .refresh(&session)
        .await
        .context("refreshing session")?;
    store.save(&renewed)?;
    println!(
        "Session refreshed{}",
        renewed.expires_at.map(expiry_note).unwrap_or_default()
    );

    Ok(())
}

/// `login`: signs in through a browser window and stores the session.
#[cfg(feature = "login")]
async fn login(store: &FileSessionStore) -> Result<()> {
    login::run(store).await
}

/// `login` in a build without the `login` feature: always fails with a hint.
#[cfg(not(feature = "login"))]
#[expect(
    clippy::unused_async,
    reason = "same signature as the login-feature version, so main calls both alike"
)]
async fn login(_store: &FileSessionStore) -> Result<()> {
    Err(anyhow!(
        "this build was compiled without the `login` feature. Rebuild with \
         it enabled, or use `import-token` — the sign-in endpoint is \
         reCAPTCHA-gated so login needs a real browser."
    ))
}

/// `whoami`: prints the account id, email and name of the session.
async fn whoami(client: &Client, store: &FileSessionStore) -> Result<()> {
    let session = ensure_fresh(client, store).await?;
    let p = client.profile(&session).await.context("fetching profile")?;
    println!(
        "user_id: {}\nemail:   {}\nname:    {}",
        p.user_id.unwrap_or_default(),
        p.email.unwrap_or_default(),
        p.name.unwrap_or_default(),
    );

    Ok(())
}

/// `list`: prints one line for each media item, `count` items for each page.
/// With `all`, it follows the pages to the end.
async fn list(client: &Client, store: &FileSessionStore, count: u32, all: bool) -> Result<()> {
    let session = ensure_fresh(client, store).await?;
    let mut cursor = PageCursor::first(count);
    let mut shown = 0u64;
    loop {
        let page = client
            .list_media(&session, cursor.clone())
            .await
            .context("listing media")?;
        for m in &page.items {
            shown += 1;
            println!(
                "{:<28}  {:>12}  {:>2} part(s)  {}",
                m.id,
                human_size(m.size_original),
                m.parts.len().max(1),
                m.name
            );
        }

        match (all, page.next) {
            (true, Some(next)) => cursor = next,
            _ => break,
        }
    }

    eprintln!("{shown} item(s) listed");
    Ok(())
}

/// `parts`: prints the name, size and MD5 of each file of one media item.
/// The signed URLs are not printed.
async fn parts(client: &Client, store: &FileSessionStore, media_id: &str) -> Result<()> {
    let session = ensure_fresh(client, store).await?;
    let parts = client
        .resolve_download(&session, &MediaId(media_id.to_owned()))
        .await
        .context("resolving parts")?;
    for p in parts {
        // The name comes from the API: control characters could drive the terminal.
        let name: String = p
            .file_name
            .chars()
            .map(|c| if c.is_control() { '_' } else { c })
            .collect();
        println!(
            "{}\t{}\t{}",
            name,
            p.size,
            p.md5.unwrap_or_else(|| "-".into())
        );
    }

    Ok(())
}

/// `download-url`: downloads one signed CDN URL into `out`, without the API.
async fn download_url(client: &Client, url: &str, out: &Path, resume: bool) -> Result<()> {
    tokio::fs::create_dir_all(out).await?;
    let file_name = url
        .split(['?', '#'])
        .next()
        .and_then(|u| u.rsplit('/').next())
        .filter(|n| !n.is_empty())
        .unwrap_or("download.bin");
    // HEAD for size so the progress bar is accurate.
    let size = client
        .http()
        .head(url)
        .send()
        .await
        .ok()
        .and_then(|r| r.content_length())
        .unwrap_or(0);
    let part = FilePart {
        file_name: sanitize(file_name),
        size,
        url: url.to_owned(),
        md5: None,
    };

    let dest = out.join(&part.file_name);
    fetch_to_file(client, &part, &dest, resume, &MultiProgress::new()).await?;
    println!("Saved {}", dest.display());
    Ok(())
}

/// `download`: downloads one media item, or all of them when `target` is `all`.
///
/// One failed item does not stop the rest. An auth failure does, because each
/// later item fails the same way.
async fn download(
    client: &Client,
    store: &FileSessionStore,
    target: &str,
    out: &Path,
    resume: bool,
) -> Result<()> {
    let session = ensure_fresh(client, store).await?;
    let ids = if target == "all" {
        all_media_ids(client, &session).await?
    } else {
        vec![MediaId(target.to_owned())]
    };

    tokio::fs::create_dir_all(out).await?;
    let mp = MultiProgress::new();
    let total = ids.len();
    let mut failed = 0usize;
    for id in ids {
        let Err(e) = download_one(client, &session, &id, out, resume, &mp).await else {
            continue;
        };

        let e = e.context(format!("downloading {id}"));
        if e.downcast_ref::<instapi360_cloud::Error>()
            .is_some_and(instapi360_cloud::Error::is_auth)
        {
            return Err(e);
        }

        eprintln!("error: {e:#}");
        failed += 1;
    }

    if failed > 0 {
        return Err(anyhow!(
            "{failed} of {total} item(s) failed — rerun with --resume to retry"
        ));
    }

    Ok(())
}

/// The ids of all media in the account, in listing order.
async fn all_media_ids(client: &Client, session: &Session) -> Result<Vec<MediaId>> {
    let mut cursor = PageCursor::first(100);
    let mut ids = Vec::new();
    loop {
        let page = client.list_media(session, cursor.clone()).await?;
        ids.extend(page.items.into_iter().map(|m| m.id));
        match page.next {
            Some(next) => cursor = next,
            None => return Ok(ids),
        }
    }
}

/// Downloads every part of media item `id` into its own folder under `out`.
async fn download_one(
    client: &Client,
    session: &Session,
    id: &MediaId,
    out: &Path,
    resume: bool,
    mp: &MultiProgress,
) -> Result<()> {
    let parts = client.resolve_download(session, id).await?;
    // One logical asset -> its own subdirectory, so multi-part clips stay grouped.
    let asset_dir = out.join(sanitize(&id.0));
    tokio::fs::create_dir_all(&asset_dir).await?;

    for part in &parts {
        let dest = asset_dir.join(sanitize(&part.file_name));
        fetch_to_file(client, part, &dest, resume, mp).await?;
    }
    println!("Saved {} part(s) to {}", parts.len(), asset_dir.display());
    Ok(())
}

/// Download `part` into `dest` with a progress bar. With `resume`, an existing
/// file is continued from its current length (or skipped when complete).
async fn fetch_to_file(
    client: &Client,
    part: &FilePart,
    dest: &Path,
    resume: bool,
    mp: &MultiProgress,
) -> Result<()> {
    let from = if resume {
        tokio::fs::metadata(dest).await.map_or(0, |m| m.len())
    } else {
        0
    };
    if from > 0 && from == part.size {
        return Ok(()); // already complete
    }

    let pb = mp.add(ProgressBar::new(part.size.max(1)));
    pb.set_style(
        ProgressStyle::with_template(
            "{msg:<32} [{bar:32}] {bytes:>10}/{total_bytes:<10} {bytes_per_sec}",
        )
        .expect("static progress template is valid")
        .progress_chars("=>-"),
    );
    pb.set_message(part.file_name.clone());
    pb.set_position(from);

    let file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(from > 0)
        .truncate(from == 0)
        .open(dest)
        .await?;
    client
        .download_part(part, BufWriter::new(file), from, |done, total| {
            if let Some(t) = total {
                pb.set_length(t);
            }
            pb.set_position(done);
        })
        .await
        .with_context(|| {
            format!(
                "downloading {} (if resuming fails, delete the file or rerun without --resume)",
                dest.display()
            )
        })?;
    pb.finish();
    Ok(())
}

/// `bytes` as a short human size with binary units, for example `1.5 GB`.
#[expect(
    clippy::cast_precision_loss,
    reason = "display only: one decimal place, far coarser than the f64 rounding above 2^53 bytes"
)]
fn human_size(bytes: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut b = bytes as f64;
    let mut i = 0;
    while b >= 1024.0 && i < U.len() - 1 {
        b /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} {}", U[0])
    } else {
        format!("{b:.1} {}", U[i])
    }
}

/// A safe single path component: unusual characters become `_`, and a name
/// that is empty or only dots (`.`, `..`) gets a `_` prefix so it never
/// points at the folder itself or its parent.
fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.chars().all(|c| c == '.') {
        format!("_{s}")
    } else {
        s
    }
}

/// Tests for the CLI helpers.
#[cfg(test)]
mod tests {
    use std::path::{Component, Path};

    use proptest::prelude::*;

    use super::sanitize;

    proptest! {
        /// Any name becomes exactly one normal path component, so a download
        /// never leaves its target folder.
        #[test]
        fn sanitize_gives_one_normal_component(name in any::<String>()) {
            let safe = sanitize(&name);
            let mut components = Path::new(&safe).components();

            prop_assert!(matches!(components.next(), Some(Component::Normal(_))), "{safe:?}");
            prop_assert!(components.next().is_none(), "{safe:?}");
        }
    }

    #[test]
    fn sanitize_never_escapes_the_folder() {
        assert_eq!(sanitize("VID_1.insv"), "VID_1.insv");
        assert_eq!(sanitize("a/../b"), "a_.._b");
        assert_eq!(sanitize(".."), "_..");
        assert_eq!(sanitize("."), "_.");
        assert_eq!(sanitize(""), "_");
    }
}

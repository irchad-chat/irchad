//! `/api/admin/*` (D110): the accounts in `[admin] accounts` add and remove
//! emoji, stickers and soundboard clips from the apps, and with `edit_config`
//! replace chadd.toml itself, after which chadd restarts.

use std::io::Write as _;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use chad_proto::chadd::{
    AdminInfo, ApiError, Emoji, MAX_EMOJI, MAX_EMOJI_BYTES, MAX_SOUND_BYTES, MAX_SOUNDS,
    MAX_STICKERS, emoji_name,
};
use sha2::Sha256;

use crate::api::{self, ApiResult, fail};
use crate::config::Config;
use crate::routes::AppState;
use crate::{emoji, files, oauth, redact, sounds};

type Fail = (StatusCode, Json<ApiError>);

/// Largest chadd.toml taken; the dev one is about 4 KiB.
pub const MAX_CONFIG: usize = 256 << 10;

/// The admin behind the request's session token.
fn admin(state: &AppState, headers: &HeaderMap) -> Result<String, Fail> {
    let account = api::session_account(state, headers)?;
    let cfg = state.config.admin.as_ref();
    if !cfg.is_some_and(|a| a.is_admin(&account)) {
        return Err(fail(
            StatusCode::FORBIDDEN,
            "Only the network's admins can do that.",
        ));
    }
    if !state.admin.allow(account.to_ascii_lowercase()) {
        return Err(fail(StatusCode::TOO_MANY_REQUESTS, "Slow down a little."));
    }
    Ok(account)
}

fn edits_config(state: &AppState) -> bool {
    state.config.admin.as_ref().is_some_and(|a| a.edit_config)
}

/// [`admin`], and one who may touch chadd.toml.
fn config_admin(state: &AppState, headers: &HeaderMap) -> Result<String, Fail> {
    let account = admin(state, headers)?;
    if !edits_config(state) {
        return Err(fail(
            StatusCode::FORBIDDEN,
            "This server's config can only be changed on the server.",
        ));
    }
    Ok(account)
}

pub async fn info(State(state): State<Arc<AppState>>, headers: HeaderMap) -> ApiResult<AdminInfo> {
    admin(&state, &headers)?;
    Ok(Json(AdminInfo {
        edit_config: edits_config(&state),
    }))
}

/// A strong ETag for the config's bytes. Keyed, so it can't be used to guess
/// the secrets the admin isn't shown (D111): this process's key, and an ETag
/// only has to last until the save restarts it.
fn etag(key: &str, bytes: &[u8]) -> String {
    use hmac::Mac as _;
    let mut mac = hmac::Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC takes any key");
    mac.update(bytes);
    format!("\"{}\"", hex::encode(&mac.finalize().into_bytes()[..16]))
}

pub async fn get_config(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Err(e) = config_admin(&state, &headers) {
        return e.into_response();
    }
    let path = &state.config.path;
    let read = tokio::fs::read_to_string(path)
        .await
        .map_err(anyhow::Error::from)
        .and_then(|text| {
            Ok((
                redact::redact(&text)?,
                etag(&state.session_secret, text.as_bytes()),
            ))
        });
    match read {
        Ok((shown, tag)) => (
            [
                (header::CONTENT_TYPE, "text/plain; charset=utf-8".to_owned()),
                (header::CACHE_CONTROL, "no-store".to_owned()),
                (header::ETAG, tag),
            ],
            shown,
        )
            .into_response(),
        Err(e) => {
            tracing::error!("admin: reading {}: {e:#}", path.display());
            fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Couldn't read the config.",
            )
            .into_response()
        }
    }
}

pub async fn put_config(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match replace_config(&state, &headers, &body).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(serde_json::json!({}))).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn replace_config(state: &AppState, headers: &HeaderMap, body: &[u8]) -> Result<(), Fail> {
    let account = config_admin(state, headers)?;
    let bad = |m: &str| fail(StatusCode::BAD_REQUEST, m);
    let text = std::str::from_utf8(body)
        .map_err(|_| bad("The config must be UTF-8 text."))?
        .to_owned();
    let path = state.config.path.clone();
    // Two admins editing at once: the second to save must see the first's
    // change, not overwrite it. So the edit has to say what it started from.
    let want = headers
        .get(header::IF_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .ok_or_else(|| {
            fail(
                StatusCode::PRECONDITION_REQUIRED,
                "Send the config's ETag as If-Match, so no one else's edit is lost.",
            )
        })?;
    // One edit at a time, so the If-Match check and the write are one step.
    let _edit = state.config_edit.lock().await;
    let key = state.session_secret.clone();
    tokio::task::spawn_blocking(move || {
        let now = std::fs::read_to_string(&path).map_err(|e| io_fail(&path, &e))?;
        if etag(&key, now.as_bytes()) != want {
            return Err(fail(
                StatusCode::PRECONDITION_FAILED,
                "Someone else changed the config. Load it again.",
            ));
        }
        // Secrets back in, and nothing changed that only the server may change.
        let (text, secrets) = redact::merge(&now, &text).map_err(|e| bad(&e))?;
        // Checked the way startup checks it, so a bad edit can't keep chadd down.
        check_config(&text, &path).map_err(|e| bad(&redact::hide(&format!("{e:#}"), &secrets)))?;
        write_config(&path, text.as_bytes()).map_err(|e| io_fail(&path, &e))
    })
    .await
    .map_err(|e| api::internal(&e))??;
    tracing::warn!(%account, "admin: replaced the config; restarting");
    state.restart.notify_one();
    Ok(())
}

/// What startup would make of `text`, short of serving it.
fn check_config(text: &str, path: &FsPath) -> anyhow::Result<()> {
    let config = Config::from_text(text, path)?;
    // Reads the key files startup reads (and makes the refresh key if it's new).
    if let Some(d) = &config.discord {
        oauth::OAuth::load(d, &config.discovery()?.chadd.api)?;
    }
    Ok(())
}

/// Replaces `path`, keeping the old one as `<path>.bak`.
fn write_config(path: &FsPath, text: &[u8]) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let _ = std::fs::copy(path, path.with_file_name(format!("{name}.bak")));
    let tmp = path.with_file_name(format!(".{name}.new"));
    let renamed = write_synced(&tmp, text)
        .and_then(|()| {
            // It may hold secrets: keep the old file's mode.
            if let Ok(m) = std::fs::metadata(path) {
                std::fs::set_permissions(&tmp, m.permissions())?;
            }
            Ok(())
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if renamed.is_ok() {
        return Ok(());
    }
    // A file bind-mounted on its own (deploy/compose.yaml) can't be renamed
    // over, nor its directory written: then it's rewritten in place.
    let _ = std::fs::remove_file(&tmp);
    write_synced(path, text)
}

fn write_synced(path: &FsPath, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

fn io_fail(path: &FsPath, e: &std::io::Error) -> Fail {
    tracing::error!("admin: {}: {e}", path.display());
    let message = if matches!(
        e.kind(),
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
    ) {
        "chadd isn't allowed to write there. Is it mounted read-only?"
    } else {
        "Couldn't write the file."
    };
    fail(StatusCode::INTERNAL_SERVER_ERROR, message)
}

/// What an `/api/admin/<kind>/<file>` path changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Emoji,
    Sticker,
    Sound,
}

impl Kind {
    fn noun(self) -> &'static str {
        match self {
            Self::Emoji => "emoji",
            Self::Sticker => "sticker",
            Self::Sound => "sound",
        }
    }

    fn dir(self, state: &AppState) -> Result<PathBuf, Fail> {
        let none = |m: &str| fail(StatusCode::NOT_FOUND, m);
        match self {
            Self::Emoji => state.config.emoji.as_ref().map(|e| e.dir.clone()),
            Self::Sticker => state.config.emoji.as_ref().map(|e| e.dir.join("stickers")),
            Self::Sound => state.config.sounds.as_ref().map(|s| s.dir.clone()),
        }
        .ok_or_else(|| match self {
            Self::Emoji | Self::Sticker => {
                none("This server has no custom emoji ([emoji] in chadd.toml).")
            }
            Self::Sound => none("This server has no soundboard ([sounds] in chadd.toml)."),
        })
    }

    /// Where the lock for changes of this kind lives. Emoji and stickers share
    /// one: a name can't be both.
    fn lock_dir(self, state: &AppState) -> Result<PathBuf, Fail> {
        match self {
            Self::Emoji | Self::Sticker => Self::Emoji.dir(state),
            Self::Sound => self.dir(state),
        }
    }

    /// What `file` is listed under, if it's a name this kind may have. Two
    /// files with one key are one item.
    fn key(self, file: &str) -> Option<String> {
        match self {
            Self::Emoji | Self::Sticker => emoji_name(file).map(str::to_owned),
            Self::Sound => sounds::valid(file).then(|| {
                file.rsplit_once('.')
                    .map_or(file, |(s, _)| s)
                    .to_ascii_lowercase()
            }),
        }
    }

    /// `body` is a file of the type `file`'s extension says.
    fn check(self, file: &str, body: &[u8]) -> Result<(), Fail> {
        let ext = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        let (max, sniffed) = match self {
            Self::Emoji | Self::Sticker => (MAX_EMOJI_BYTES, files::sniff(body)),
            Self::Sound => (MAX_SOUND_BYTES, sniff_sound(body)),
        };
        if body.len() as u64 > max {
            return Err(fail(
                StatusCode::PAYLOAD_TOO_LARGE,
                &format!("A {} can be {} MiB at most.", self.noun(), max >> 20),
            ));
        }
        if ext.is_none() || sniffed != ext.as_deref() {
            return Err(fail(
                StatusCode::BAD_REQUEST,
                &format!("That isn't a .{} file.", ext.as_deref().unwrap_or_default()),
            ));
        }
        Ok(())
    }
}

/// The sound type the leading bytes say, as its extension.
fn sniff_sound(b: &[u8]) -> Option<&'static str> {
    let at = |i: usize, m: &[u8]| b.get(i..i + m.len()) == Some(m);
    if at(0, b"ID3") || matches!(b, [0xff, x, ..] if x & 0xe0 == 0xe0) {
        Some("mp3")
    } else if at(0, b"OggS") {
        Some("ogg")
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        Some("wav")
    } else if at(0, b"fLaC") {
        Some("flac")
    } else {
        None
    }
}

fn bad_name(kind: Kind) -> Fail {
    fail(
        StatusCode::BAD_REQUEST,
        match kind {
            Kind::Emoji | Kind::Sticker => {
                "Names are 2 to 32 of a-z, 0-9 and _, then .png, .jpg, .gif or .webp."
            }
            Kind::Sound => {
                "Names are up to 100 of A-Z, a-z, 0-9, space, ., - and _, then .mp3, .ogg, .wav or .flac."
            }
        },
    )
}

async fn put(
    state: &AppState,
    headers: &HeaderMap,
    kind: Kind,
    file: String,
    body: Bytes,
) -> Response {
    let res = async {
        let account = admin(state, headers)?;
        let dir = kind.dir(state)?;
        let key = kind.key(&file).ok_or_else(|| bad_name(kind))?;
        kind.check(&file, &body)?;
        let emoji_dir = state.config.emoji.as_ref().map(|e| e.dir.clone());
        let lock = kind.lock_dir(state)?;
        let stored = file.clone();
        tokio::task::spawn_blocking(move || {
            locked(&lock, || {
                store(kind, &dir, emoji_dir.as_deref(), &key, &stored, &body)
            })
        })
        .await
        .map_err(|e| api::internal(&e))??;
        tracing::info!(%account, %file, "admin: added a {}", kind.noun());
        Ok::<_, Fail>(())
    }
    .await;
    if let Err(e) = res {
        return e.into_response();
    }
    match kind {
        Kind::Emoji | Kind::Sticker => {
            state.emoji.forget();
            let name = emoji_name(&file).unwrap_or_default().to_owned();
            let sticker = kind == Kind::Sticker;
            (
                StatusCode::CREATED,
                Json(Emoji {
                    name,
                    file,
                    sticker,
                }),
            )
                .into_response()
        }
        Kind::Sound => (StatusCode::CREATED, Json(sounds::sound(file))).into_response(),
    }
}

/// Runs `f` holding `dir/.admin.lock`, so changes to one directory happen one
/// at a time: the name and count checks, the write and the clean-up are one
/// step. It's a file lock, not a mutex, because several chadds may share a
/// directory (deploy/compose.yaml's two do). The OS drops it if chadd dies.
fn locked<T>(dir: &FsPath, f: impl FnOnce() -> Result<T, Fail>) -> Result<T, Fail> {
    std::fs::create_dir_all(dir).map_err(|e| io_fail(dir, &e))?;
    let path = dir.join(".admin.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| io_fail(&path, &e))?;
    file.lock().map_err(|e| io_fail(&path, &e))?;
    f()
    // Unlocked when `file` closes.
}

/// Writes `body` as `dir/file`, replacing whatever else in `dir` has `key`.
fn store(
    kind: Kind,
    dir: &FsPath,
    emoji_dir: Option<&FsPath>,
    key: &str,
    file: &str,
    body: &[u8],
) -> Result<(), Fail> {
    let conflict = |m: String| Err(fail(StatusCode::CONFLICT, &m));
    // What clients see now: one name is one thing, and the lists are capped.
    let (count, other) = match (kind, emoji_dir) {
        (Kind::Sound, _) => {
            let listed = sounds::list_dir(dir);
            let same = |s: &&chad_proto::chadd::Sound| kind.key(&s.file).as_deref() == Some(key);
            (listed.iter().filter(|s| !same(s)).count(), false)
        }
        (_, Some(emoji_dir)) => {
            let listed = emoji::list_dir(emoji_dir);
            let sticker = kind == Kind::Sticker;
            let other = listed.iter().any(|e| e.name == key && e.sticker != sticker);
            let count = listed
                .iter()
                .filter(|e| e.sticker == sticker && e.name != key)
                .count();
            (count, other)
        }
        (_, None) => (0, false),
    };
    if other {
        let there = if kind == Kind::Sticker {
            "an emoji"
        } else {
            "a sticker"
        };
        return conflict(format!("There's already {there} called :{key}:."));
    }
    let max = match kind {
        Kind::Emoji => MAX_EMOJI,
        Kind::Sticker => MAX_STICKERS,
        Kind::Sound => MAX_SOUNDS,
    };
    if count >= max {
        return conflict(format!(
            "This server is full: {max} is the most. Remove one first."
        ));
    }

    std::fs::create_dir_all(dir).map_err(|e| io_fail(dir, &e))?;
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(|e| api::internal(&e))?;
    // A dot first: no listing shows it while it's being written.
    let tmp = dir.join(format!(".upload-{}", hex::encode(nonce)));
    let path = dir.join(file);
    if let Err(e) = write_synced(&tmp, body).and_then(|()| std::fs::rename(&tmp, &path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_fail(&path, &e));
    }
    // `party.gif` replaces `party.png`.
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(other) = e.file_name().into_string() else {
            continue;
        };
        if other != file && kind.key(&other).as_deref() == Some(key) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(())
}

async fn delete(state: &AppState, headers: &HeaderMap, kind: Kind, file: String) -> Response {
    let res = async {
        let account = admin(state, headers)?;
        let dir = kind.dir(state)?;
        let missing = format!("There's no {} {file}.", kind.noun());
        let gone = move || fail(StatusCode::NOT_FOUND, &missing);
        if kind.key(&file).is_none() {
            return Err(gone());
        }
        let path = dir.join(&file);
        let lock = kind.lock_dir(state)?;
        tokio::task::spawn_blocking(move || {
            locked(&lock, || {
                match std::fs::symlink_metadata(&path) {
                    Ok(m) if m.is_file() => {}
                    _ => return Err(gone()),
                }
                std::fs::remove_file(&path).map_err(|e| io_fail(&path, &e))
            })
        })
        .await
        .map_err(|e| api::internal(&e))??;
        tracing::info!(%account, %file, "admin: removed a {}", kind.noun());
        Ok::<_, Fail>(())
    }
    .await;
    match res {
        Ok(()) => {
            if kind != Kind::Sound {
                state.emoji.forget();
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => e.into_response(),
    }
}

type Args = (State<Arc<AppState>>, HeaderMap, Path<String>);

pub async fn put_emoji((State(s), h, Path(f)): Args, body: Bytes) -> Response {
    put(&s, &h, Kind::Emoji, f, body).await
}
pub async fn put_sticker((State(s), h, Path(f)): Args, body: Bytes) -> Response {
    put(&s, &h, Kind::Sticker, f, body).await
}
pub async fn put_sound((State(s), h, Path(f)): Args, body: Bytes) -> Response {
    put(&s, &h, Kind::Sound, f, body).await
}
pub async fn delete_emoji((State(s), h, Path(f)): Args) -> Response {
    delete(&s, &h, Kind::Emoji, f).await
}
pub async fn delete_sticker((State(s), h, Path(f)): Args) -> Response {
    delete(&s, &h, Kind::Sticker, f).await
}
pub async fn delete_sound((State(s), h, Path(f)): Args) -> Response {
    delete(&s, &h, Kind::Sound, f).await
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::{Router, body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;
    use crate::routes::router;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";
    const GIF: &[u8] = b"GIF89a rest";
    const WAV: &[u8] = b"RIFF\0\0\0\0WAVEfmt ";

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        state: Arc<AppState>,
        app: Router,
    }

    fn config_text(root: &FsPath, name: &str) -> String {
        let p = |s: &str| root.join(s).display().to_string().replace('\\', "/");
        format!(
            r#"
            origin = "https://chat.example.com"
            name = "{name}"
            [admin]
            accounts = ["Alice"]
            edit_config = true
            [emoji]
            dir = "{}"
            [sounds]
            dir = "{}"
            {}
            "#,
            p("emoji"),
            p("sounds"),
            crate::config::tests::KEYS
        )
    }

    fn state_for(path: &FsPath) -> (Arc<AppState>, Router) {
        let state = Arc::new(AppState::new(Config::load(path).unwrap()).unwrap());
        (state.clone(), router(state))
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let path = root.join("chadd.toml");
        std::fs::write(&path, config_text(&root, "x")).unwrap();
        let (state, app) = state_for(&path);
        Fixture {
            _dir: dir,
            root,
            state,
            app,
        }
    }

    impl Fixture {
        async fn call(
            &self,
            method: &str,
            uri: &str,
            account: Option<&str>,
            headers: &[(&str, &str)],
            body: &[u8],
        ) -> (u16, HeaderMap, Vec<u8>) {
            let mut req = Request::builder().method(method).uri(uri);
            if let Some(a) = account {
                let token = api::mint_session(&self.state, a).unwrap().0;
                req = req.header("authorization", format!("Bearer {token}"));
            }
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            let res = self
                .app
                .clone()
                .oneshot(req.body(Body::from(body.to_vec())).unwrap())
                .await
                .unwrap();
            let (parts, body) = res.into_parts();
            let body = body.collect().await.unwrap().to_bytes().to_vec();
            (parts.status.as_u16(), parts.headers, body)
        }

        /// As alice, the admin: just the status.
        async fn admin(&self, method: &str, uri: &str, body: &[u8]) -> u16 {
            self.call(method, uri, Some("alice"), &[], body).await.0
        }

        async fn emoji(&self) -> Vec<(String, String, bool)> {
            self.state.emoji.forget();
            let (_, _, b) = self.call("POST", "/api/emoji", None, &[], b"{}").await;
            serde_json::from_slice::<Vec<Emoji>>(&b)
                .unwrap()
                .into_iter()
                .map(|e| (e.name, e.file, e.sticker))
                .collect()
        }
    }

    #[tokio::test]
    async fn only_admins() {
        let f = fixture();
        assert_eq!(f.call("GET", "/api/admin", None, &[], b"").await.0, 401);
        assert_eq!(
            f.call("GET", "/api/admin", Some("bob"), &[], b"").await.0,
            403
        );
        // Accounts compare case-insensitively.
        let (status, _, body) = f.call("GET", "/api/admin", Some("alice"), &[], b"").await;
        assert_eq!(status, 200);
        let info: AdminInfo = serde_json::from_slice(&body).unwrap();
        assert!(info.edit_config);
        let (status, ..) = f
            .call("PUT", "/api/admin/emoji/party.png", Some("bob"), &[], PNG)
            .await;
        assert_eq!(status, 403);
        assert!(!f.root.join("emoji/party.png").exists());
    }

    #[tokio::test]
    async fn emoji_and_stickers() {
        let f = fixture();
        assert_eq!(f.admin("PUT", "/api/admin/emoji/party.png", PNG).await, 201);
        assert_eq!(
            f.emoji().await,
            [("party".into(), "party.png".into(), false)]
        );
        // Same name, new type: replaces it.
        assert_eq!(f.admin("PUT", "/api/admin/emoji/party.gif", GIF).await, 201);
        assert_eq!(
            f.emoji().await,
            [("party".into(), "party.gif".into(), false)]
        );
        assert!(!f.root.join("emoji/party.png").exists());
        // One name is one thing.
        assert_eq!(
            f.admin("PUT", "/api/admin/stickers/party.png", PNG).await,
            409
        );
        assert_eq!(
            f.admin("PUT", "/api/admin/stickers/wave.png", PNG).await,
            201
        );
        assert_eq!(f.admin("PUT", "/api/admin/emoji/wave.png", PNG).await, 409);
        assert_eq!(
            f.emoji().await,
            [
                ("party".into(), "party.gif".into(), false),
                ("wave".into(), "wave.png".into(), true)
            ]
        );
        // The bytes must be what the name says, and the name a good one.
        assert_eq!(f.admin("PUT", "/api/admin/emoji/fake.png", GIF).await, 400);
        assert_eq!(
            f.admin("PUT", "/api/admin/emoji/page.png", b"<html>").await,
            400
        );
        for bad in [
            "Caps.png",
            "x.png",
            "a.svg",
            "..%2Fescape.png",
            "%2E%2E",
            "a%5Cb.png",
        ] {
            let uri = format!("/api/admin/emoji/{bad}");
            assert_eq!(f.admin("PUT", &uri, PNG).await, 400, "{bad}");
        }
        assert!(!f.root.join("escape.png").exists());
        let big = [PNG, &vec![0; MAX_EMOJI_BYTES as usize]].concat();
        assert_eq!(f.admin("PUT", "/api/admin/emoji/huge.png", &big).await, 413);

        assert_eq!(
            f.admin("DELETE", "/api/admin/emoji/party.gif", b"").await,
            204
        );
        assert_eq!(
            f.admin("DELETE", "/api/admin/emoji/party.gif", b"").await,
            404
        );
        assert_eq!(
            f.admin("DELETE", "/api/admin/stickers/wave.png", b"").await,
            204
        );
        assert!(f.emoji().await.is_empty());
        // Nothing half-written was left behind.
        let mut left: Vec<_> = std::fs::read_dir(f.root.join("emoji"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, [".admin.lock", "stickers"]);
    }

    /// Two admins at once never leave a name with two files, or none.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_edits_are_serialized() {
        let f = Arc::new(fixture());
        let tasks: Vec<_> = (0..24)
            .map(|i| {
                let f = f.clone();
                tokio::spawn(async move {
                    let (uri, body) = if i % 2 == 0 {
                        ("/api/admin/emoji/party.png", PNG)
                    } else {
                        ("/api/admin/emoji/party.gif", GIF)
                    };
                    f.admin("PUT", uri, body).await
                })
            })
            .collect();
        for t in tasks {
            assert_eq!(t.await.unwrap(), 201);
        }
        let party: Vec<_> = std::fs::read_dir(f.root.join("emoji"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with("party."))
            .collect();
        assert_eq!(party.len(), 1, "{party:?}");
    }

    #[tokio::test]
    async fn sounds() {
        let f = fixture();
        let (status, _, body) = f
            .call(
                "PUT",
                "/api/admin/sounds/Air%20horn.wav",
                Some("alice"),
                &[],
                WAV,
            )
            .await;
        assert_eq!(status, 201);
        let s: chad_proto::chadd::Sound = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            (s.name.as_str(), s.file.as_str()),
            ("Air horn", "Air horn.wav")
        );
        assert_eq!(f.admin("PUT", "/api/admin/sounds/beep.mp3", WAV).await, 400);
        assert_eq!(
            f.admin("PUT", "/api/admin/sounds/.hidden.wav", WAV).await,
            400
        );
        assert_eq!(f.admin("PUT", "/api/admin/sounds/run.exe", WAV).await, 400);
        assert_eq!(
            f.admin("DELETE", "/api/admin/sounds/Air%20horn.wav", b"")
                .await,
            204
        );
        assert!(!f.root.join("sounds/Air horn.wav").exists());
    }

    #[tokio::test]
    async fn config_round_trip() {
        let f = fixture();
        let path = f.root.join("chadd.toml");
        let (status, headers, body) = f
            .call("GET", "/api/admin/config", Some("alice"), &[], b"")
            .await;
        assert_eq!(status, 200);
        // Secrets are write-only (D111).
        let shown = String::from_utf8(body).unwrap();
        let secret = "0123456789abcdef0123456789abcdef";
        assert!(!shown.contains(secret), "{shown}");
        assert!(shown.contains(r#"secret = "<unchanged>""#), "{shown}");
        let tag = headers[header::ETAG].to_str().unwrap().to_owned();

        let fresh = [("if-match", tag.as_str())];
        // Sent back as shown, it keeps them.
        let new = shown.replace(r#"name = "x""#, r#"name = "Renamed""#);
        let saved = config_text(&f.root, "Renamed");
        // Where secrets go stays put.
        let elsewhere = shown.replace("http://ergo:8089", "https://evil.example");
        let (status, _, body) = f
            .call(
                "PUT",
                "/api/admin/config",
                Some("alice"),
                &fresh,
                elsewhere.as_bytes(),
            )
            .await;
        assert_eq!(status, 400);
        assert!(String::from_utf8_lossy(&body).contains("ergo.api"));
        // A startup error never shows a kept secret.
        let short = shown.replace(
            r#"key = "devkey""#,
            r#"key = "devkey"
            oops = 1"#,
        );
        let (status, _, body) = f
            .call(
                "PUT",
                "/api/admin/config",
                Some("alice"),
                &fresh,
                short.as_bytes(),
            )
            .await;
        assert_eq!(status, 400);
        assert!(!String::from_utf8_lossy(&body).contains(secret));
        // An edit must say what it started from.
        let (status, ..) = f
            .call(
                "PUT",
                "/api/admin/config",
                Some("alice"),
                &[],
                new.as_bytes(),
            )
            .await;
        assert_eq!(status, 428);
        // chadd wouldn't start with it: nothing changes.
        let (status, _, body) = f
            .call(
                "PUT",
                "/api/admin/config",
                Some("alice"),
                &fresh,
                b"origin = 1",
            )
            .await;
        assert_eq!(status, 400, "{}", String::from_utf8_lossy(&body));
        let (status, ..) = f
            .call("PUT", "/api/admin/config", Some("bob"), &[], new.as_bytes())
            .await;
        assert_eq!(status, 403);
        let stale = [("if-match", "\"0000\"")];
        let (status, ..) = f
            .call(
                "PUT",
                "/api/admin/config",
                Some("alice"),
                &stale,
                new.as_bytes(),
            )
            .await;
        assert_eq!(status, 412);
        assert_ne!(std::fs::read_to_string(&path).unwrap(), saved);

        let (status, ..) = f
            .call(
                "PUT",
                "/api/admin/config",
                Some("alice"),
                &fresh,
                new.as_bytes(),
            )
            .await;
        assert_eq!(status, 202);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        assert_eq!(
            std::fs::read_to_string(f.root.join("chadd.toml.bak")).unwrap(),
            config_text(&f.root, "x")
        );
        tokio::time::timeout(Duration::from_secs(1), f.state.restart.notified())
            .await
            .expect("asked to restart");
        // The first admin's ETag is stale now: a second edit from it is refused.
        let (status, ..) = f
            .call(
                "PUT",
                "/api/admin/config",
                Some("alice"),
                &fresh,
                new.as_bytes(),
            )
            .await;
        assert_eq!(status, 412);
    }

    #[tokio::test]
    async fn config_needs_edit_config() {
        let f = fixture();
        let path = f.root.join("chadd.toml");
        let text = config_text(&f.root, "x").replace("edit_config = true", "");
        std::fs::write(&path, &text).unwrap();
        let (state, app) = state_for(&path);
        let f = Fixture { state, app, ..f };
        assert_eq!(f.admin("GET", "/api/admin/config", b"").await, 403);
        assert_eq!(
            f.admin("PUT", "/api/admin/config", text.as_bytes()).await,
            403
        );
        // Assets are still theirs.
        assert_eq!(f.admin("PUT", "/api/admin/emoji/party.png", PNG).await, 201);
    }

    #[test]
    fn sniffs_sounds() {
        assert_eq!(sniff_sound(b"ID3\x04"), Some("mp3"));
        assert_eq!(sniff_sound(b"\xff\xfb\x90"), Some("mp3"));
        assert_eq!(sniff_sound(b"OggS\0"), Some("ogg"));
        assert_eq!(sniff_sound(b"fLaC"), Some("flac"));
        assert_eq!(sniff_sound(WAV), Some("wav"));
        assert_eq!(sniff_sound(b"RIFF\0\0\0\0WEBP"), None);
        assert_eq!(sniff_sound(b"\xff"), None);
    }
}

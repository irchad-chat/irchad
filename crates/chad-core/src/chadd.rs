//! Calls to chadd: a session token from the account password, then LiveKit
//! join tokens, uploads, link previews and proxied images with it. Responses
//! are bounded (D14).

use std::sync::Arc;
use std::time::Duration;

use web_time::Instant;

use chad_proto::chadd::{
    self, AdminInfo, ApiError, Game, GifPage, GifSearch, LinkPreview, LoginRequest, LoginResponse,
    OAuthExchangeRequest, OAuthOutcome, OAuthRegisterRequest, PasswordRequest, PreviewRequest,
    RedactedRequest, RedactedResponse, RefreshRequest, RefreshResponse, Sound, UploadResponse,
    VoiceTokenRequest, VoiceTokenResponse,
};
use serde::{Serialize, de::DeserializeOwned};
use url::Url;

use crate::{GameList, discovery};

const MAX_BODY: usize = 16 << 10;
/// A page of GIFs: a few URLs each, 40 at most.
const MAX_GIFS: usize = 256 << 10;
/// chadd's own cap on proxied images.
pub const MAX_MEDIA: usize = 8 << 20;
/// chadd's own caps on soundboard clips and the list.
const MAX_SOUND: usize = 4 << 20;
const MAX_SOUNDS: usize = 64 << 10;
/// Room for `chadd::MAX_EMOJI` of the longest names.
const MAX_EMOJI: usize = 64 << 10;
/// chadd's own cap on chadd.toml.
const MAX_CONFIG: usize = 256 << 10;
/// A full page of the longest msgids, as JSON.
const MAX_REDACTED: usize = 256 << 10;
/// Pages of tombstones per connect; the rest waits for the next one.
const REDACTED_PAGES: usize = 10;

/// A chadd session token and when to stop using it.
#[derive(Debug, Clone)]
pub struct Session {
    pub token: String,
    pub until: Instant,
}

pub enum Error {
    /// The session is no good (expired, or chadd restarted).
    Unauthorized(String),
    Other(String),
}

impl Error {
    pub fn message(self) -> String {
        match self {
            Self::Unauthorized(m) | Self::Other(m) => m,
        }
    }
}

/// Logs in on first use and again when the session runs out or is refused.
/// Shared by every call on a network, across reconnects.
pub struct Client {
    pub api: Url,
    account: String,
    /// `None` for a guest: no chadd session. The refresh token on a network
    /// that signs in with Discord (D96).
    password: Option<String>,
    /// `password` is a refresh token.
    pub discord: bool,
    session: Arc<tokio::sync::Mutex<Option<Session>>>,
}

impl Client {
    pub fn new(
        api: Url,
        account: String,
        password: Option<String>,
        session: Arc<tokio::sync::Mutex<Option<Session>>>,
    ) -> Self {
        Self {
            api,
            account,
            password,
            discord: false,
            session,
        }
    }

    /// chadd restarted (D110): the session it signed is no good.
    pub async fn forget_session(&self) {
        *self.session.lock().await = None;
    }

    /// `f` with a session token, logging in first if there's none, or retrying
    /// once with a fresh one if chadd refuses it.
    // Owned arguments, not `AsyncFn`: its futures can't be proven `Send` yet.
    pub async fn call<T, F>(&self, f: impl Fn(Url, String) -> F) -> Result<T, String>
    where
        F: Future<Output = Result<T, Error>>,
    {
        // Classic networks (D72) have no chadd; their "api" is the IRC origin.
        if !matches!(self.api.scheme(), "https" | "http") {
            return Err("That isn't available on this network.".into());
        }
        let Some(password) = &self.password else {
            return Err("That needs an account. Sign up to use it.".into());
        };
        let live = |s: &Session| s.until > Instant::now();
        let current = self.session.lock().await.clone().filter(live);
        if let Some(s) = &current {
            match f(self.api.clone(), s.token.clone()).await {
                Err(Error::Unauthorized(_)) => {}
                r => return r.map_err(Error::message),
            }
        }
        let token = {
            // Held while logging in, so concurrent calls log in once.
            let mut session = self.session.lock().await;
            let fresh = session
                .clone()
                .filter(|s| live(s) && current.as_ref().is_none_or(|c| c.token != s.token));
            match fresh {
                Some(s) => s.token,
                None => {
                    let s = if self.discord {
                        // The refresh token it hands back isn't kept: the one
                        // we have stays good, and the next connect saves a new one.
                        oauth_refresh(&self.api, password).await.map(|r| r.1)
                    } else {
                        login(&self.api, &self.account, password).await
                    };
                    let s = s.map_err(Error::message)?;
                    *session = Some(s.clone());
                    s.token
                }
            }
        };
        f(self.api.clone(), token).await.map_err(Error::message)
    }
}

impl Client {
    /// A LiveKit token for `channel`'s call: with our session, or as `guest`
    /// (our nick) for a meeting (D86).
    pub async fn voice_token(
        &self,
        channel: &str,
        guest: Option<&str>,
    ) -> Result<VoiceTokenResponse, String> {
        if let Some(name) = guest {
            return meeting_token(&self.api, channel, name)
                .await
                .map_err(Error::message);
        }
        self.call(|api, t| {
            let channel = channel.to_owned();
            async move { voice_token(&api, &t, &channel).await }
        })
        .await
    }
}

pub async fn login(api: &Url, account: &str, password: &str) -> Result<Session, Error> {
    let req = LoginRequest {
        account: account.to_owned(),
        password: password.to_owned(),
    };
    let r: LoginResponse = post(api, chadd::LOGIN, None, &req).await?;
    Ok(session(r.token, r.expires_in))
}

fn session(token: String, expires_in: u64) -> Session {
    // A minute early, so it doesn't run out mid-request.
    let ttl = Duration::from_secs(expires_in.min(86_400)).saturating_sub(Duration::from_secs(60));
    Session {
        token,
        until: Instant::now() + ttl,
    }
}

/// The `irchad://oauth` code and our PKCE verifier: an account, or a name to pick (D96).
pub async fn oauth_exchange(api: &Url, code: &str, verifier: &str) -> Result<OAuthOutcome, Error> {
    let req = OAuthExchangeRequest {
        code: code.to_owned(),
        verifier: verifier.to_owned(),
    };
    post(api, chadd::OAUTH_EXCHANGE, None, &req).await
}

/// Makes the account a Discord sign-in asked for.
pub async fn oauth_register(api: &Url, ticket: &str, account: &str) -> Result<OAuthOutcome, Error> {
    let req = OAuthRegisterRequest {
        ticket: ticket.to_owned(),
        account: account.to_owned(),
    };
    post(api, chadd::OAUTH_REGISTER, None, &req).await
}

/// Before each connect: a JWT for SASL, a session, and a new refresh token.
/// [`Error::Unauthorized`] means the user has to sign in with Discord again.
pub async fn oauth_refresh(api: &Url, refresh: &str) -> Result<(RefreshResponse, Session), Error> {
    let req = RefreshRequest {
        refresh: refresh.to_owned(),
    };
    let r: RefreshResponse = post(api, chadd::OAUTH_REFRESH, None, &req).await?;
    // Bounded like everything else from the server (D14).
    let ok = (1..=64).contains(&r.account.len())
        && (1..=4096).contains(&r.irc_token.len())
        && (1..=4096).contains(&r.refresh.len());
    if !ok {
        return Err(Error::Other(
            "The server sent something odd. Try again later.".into(),
        ));
    }
    let s = session(r.session.clone(), r.expires_in);
    Ok((r, s))
}

/// A password for other IRC clients, on an account that signs in with Discord.
pub async fn set_password(api: &Url, session: &str, password: &str) -> Result<(), Error> {
    let req = PasswordRequest {
        password: password.to_owned(),
    };
    let json = serde_json::to_vec(&req).map_err(|e| Error::Other(e.to_string()))?;
    request(
        api,
        chadd::OAUTH_PASSWORD,
        Some(session),
        Body::Json(json),
        MAX_BODY,
    )
    .await
    .map(drop)
}

/// Has chadd delete the account with its messages and uploads (D69). Done once
/// chadd has queued it; the account is gone moments later.
/// With `session` (a Discord account, D96) instead of the password.
pub async fn delete_account(
    api: &Url,
    account: &str,
    password: &str,
    session: Option<&str>,
) -> Result<(), Error> {
    let req = LoginRequest {
        account: account.to_owned(),
        password: if session.is_some() {
            String::new()
        } else {
            password.to_owned()
        },
    };
    let json = serde_json::to_vec(&req).map_err(|e| Error::Other(e.to_string()))?;
    request(
        api,
        chadd::ACCOUNT_DELETE,
        session,
        Body::Json(json),
        MAX_BODY,
    )
    .await
    .map(drop)
}

/// Msgids chadd deleted after `since` (D69), and the cursor to keep. With no
/// `since` (a new device), just the cursor. `None` if chadd can't be asked or
/// answers nonsense: nothing to redact this time.
pub async fn redacted(api: &Url, since: Option<u64>) -> Option<(Vec<String>, u64)> {
    catch_up(since, |since| async move {
        let json = serde_json::to_vec(&RedactedRequest { since }).ok()?;
        let bytes = request(api, chadd::REDACTED, None, Body::Json(json), MAX_REDACTED)
            .await
            .ok()?;
        parse(&bytes).ok()
    })
    .await
}

/// `redacted`'s paging and checks, over any way of fetching a page.
async fn catch_up<F: Future<Output = Option<RedactedResponse>>>(
    since: Option<u64>,
    mut page: impl FnMut(Option<u64>) -> F,
) -> Option<(Vec<String>, u64)> {
    let mut ids = Vec::new();
    let mut cursor = since;
    for _ in 0..REDACTED_PAGES {
        let r = page(cursor).await?;
        if r.ids.len() > chadd::REDACTED_PAGE {
            return None;
        }
        let Some(c) = cursor else {
            return Some((ids, r.next));
        };
        // Behind us: chadd lost its log. Start over from where it is now.
        if r.next < c {
            return Some((ids, r.next));
        }
        ids.extend(r.ids.into_iter().filter(|i| chadd::valid_msgid(i)));
        cursor = Some(r.next);
        if r.next - c < chadd::REDACTED_PAGE as u64 {
            break;
        }
    }
    cursor.map(|c| (ids, c))
}

pub async fn voice_token(
    api: &Url,
    session: &str,
    channel: &str,
) -> Result<VoiceTokenResponse, Error> {
    let req = VoiceTokenRequest {
        channel: channel.to_owned(),
    };
    post(api, chadd::VOICE_TOKEN, Some(session), &req).await
}

/// A guest's token for a meeting's call (D86): no session, just the link.
pub async fn meeting_token(
    api: &Url,
    channel: &str,
    name: &str,
) -> Result<VoiceTokenResponse, Error> {
    let req = chad_proto::meeting::MeetingTokenRequest {
        channel: channel.to_owned(),
        name: name.to_owned(),
    };
    post(api, chadd::MEETING_TOKEN, None, &req).await
}

/// Starts a meeting (D86).
pub async fn create_meeting(
    api: &Url,
    session: &str,
) -> Result<chad_proto::meeting::CreateMeetingResponse, Error> {
    let r: chad_proto::meeting::CreateMeetingResponse =
        post(api, chadd::MEETING, Some(session), &()).await?;
    // Server input (D14): it must name a meeting channel.
    if !chad_proto::meeting::is_meeting(&r.channel) {
        return Err(Error::Other(
            "The server sent something odd. Try again later.".into(),
        ));
    }
    Ok(r)
}

/// A public link for our screen share (D87), and the token to publish it.
pub async fn create_stream(
    api: &Url,
    session: &str,
    req: &chad_proto::stream::CreateStreamRequest,
) -> Result<chad_proto::stream::CreateStreamResponse, Error> {
    let r: chad_proto::stream::CreateStreamResponse =
        post(api, chadd::STREAM, Some(session), req).await?;
    // Server input (D14): a link and a LiveKit URL we'd open, a sane token.
    let ok = matches!(r.url.scheme(), "https" | "http")
        && livekit_url(&r.livekit)
        && chad_proto::stream::code_of_room(&r.room).is_some()
        && token_ok(&r.token);
    if !ok {
        return Err(Error::Other(
            "The server sent something odd. Try again later.".into(),
        ));
    }
    Ok(r)
}

/// A token to watch a call member's public share from its room (D87).
pub async fn stream_token(
    api: &Url,
    session: &str,
    code: &str,
) -> Result<chad_proto::stream::StreamTokenResponse, Error> {
    let req = chad_proto::stream::StreamTokenRequest {
        code: code.to_owned(),
    };
    let r: chad_proto::stream::StreamTokenResponse =
        post(api, chadd::STREAM_TOKEN, Some(session), &req).await?;
    if !livekit_url(&r.livekit) || !token_ok(&r.token) {
        return Err(Error::Other(
            "The server sent something odd. Try again later.".into(),
        ));
    }
    Ok(r)
}

fn livekit_url(u: &Url) -> bool {
    matches!(u.scheme(), "wss" | "ws" | "https" | "http")
}

fn token_ok(t: &str) -> bool {
    !t.is_empty() && t.len() <= 4096
}

/// Uploads a file; the URL it's served at.
pub async fn upload(api: &Url, session: &str, name: &str, bytes: Vec<u8>) -> Result<Url, Error> {
    // RFC 6266's `filename*` carries any name; chadd sanitizes it anyway.
    let quoted: String = name
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    let body = Body::Raw {
        // Stripped here, not by chadd, because chadd isn't trusted (D14, D115).
        bytes: crate::scrub::strip(bytes),
        disposition: format!("attachment; filename*=UTF-8''{quoted}"),
    };
    let r: UploadResponse =
        parse(&request(api, chadd::UPLOAD, Some(session), body, MAX_BODY).await?)?;
    Ok(r.url)
}

pub async fn preview(api: &Url, session: &str, url: &str) -> Result<LinkPreview, Error> {
    let req = PreviewRequest {
        url: url.to_owned(),
    };
    post(api, chadd::PREVIEW, Some(session), &req).await
}

/// The image at `url`, fetched by chadd.
pub async fn media(api: &Url, session: &str, url: &str) -> Result<Vec<u8>, Error> {
    let req = PreviewRequest {
        url: url.to_owned(),
    };
    let json = serde_json::to_vec(&req).map_err(|e| Error::Other(e.to_string()))?;
    request(
        api,
        chadd::MEDIA,
        Some(session),
        Body::Json(json),
        MAX_MEDIA,
    )
    .await
}

/// A page of GIFs from chadd's provider.
pub async fn gifs(
    api: &Url,
    session: &str,
    query: String,
    pos: Option<String>,
) -> Result<GifPage, Error> {
    let req = GifSearch { query, pos };
    let json = serde_json::to_vec(&req).map_err(|e| Error::Other(e.to_string()))?;
    let mut page: GifPage =
        parse(&request(api, chadd::GIFS, Some(session), Body::Json(json), MAX_GIFS).await?)?;
    page.gifs.truncate(40);
    page.gifs
        .retain(|g| g.url.scheme() == "https" && g.preview.scheme() == "https" && g.id.len() <= 64);
    for g in &mut page.gifs {
        g.title = g
            .title
            .chars()
            .filter(|c| !c.is_control())
            .take(300)
            .collect();
    }
    page.next = page.next.filter(|n| n.len() <= 128);
    Ok(page)
}

/// The network's custom emoji as chadd lists them, for `emoji::custom` to
/// check. No session: guests see them too.
pub async fn emoji(api: &Url) -> Result<Vec<chadd::Emoji>, Error> {
    parse(
        &request(
            api,
            chadd::EMOJI,
            None,
            Body::Json(b"{}".to_vec()),
            MAX_EMOJI,
        )
        .await?,
    )
}

/// The soundboard; names and files checked (D14).
pub async fn sounds(api: &Url, session: &str) -> Result<Vec<Sound>, Error> {
    let mut sounds: Vec<Sound> = parse(
        &request(
            api,
            chadd::SOUNDS,
            Some(session),
            Body::Json(b"{}".to_vec()),
            MAX_SOUNDS,
        )
        .await?,
    )?;
    sounds.truncate(200);
    sounds.retain(|s| s.file.len() <= 100 && !s.file.contains(['/', '\\']));
    for s in &mut sounds {
        s.name = s
            .name
            .chars()
            .filter(|c| !c.is_control())
            .take(40)
            .collect();
    }
    Ok(sounds)
}

/// Discord's game list; ids and names checked (D14). `None` when the copy
/// tagged `etag` is still current.
pub async fn games(
    api: &Url,
    session: &str,
    etag: Option<&str>,
) -> Result<Option<GameList>, Error> {
    let Some((body, etag)) = request_if(
        api,
        chadd::GAMES,
        Some(session),
        Body::Json(b"{}".to_vec()),
        chad_proto::MAX_GAMES_BYTES,
        etag,
    )
    .await?
    else {
        return Ok(None);
    };
    let mut games: Vec<Game> = parse(&body)?;
    games.truncate(200_000);
    games.retain(|g| (1..=20).contains(&g.id.len()) && g.id.bytes().all(|b| b.is_ascii_digit()));
    for g in &mut games {
        g.name = chad_proto::one_line(&g.name, 100);
        g.executables.truncate(16);
        g.executables
            .retain_mut(|e| chadd::executable(e).map(|n| *e = n).is_some());
    }
    Ok(Some(GameList { games, etag }))
}

/// One soundboard clip's bytes.
pub async fn sound(api: &Url, session: &str, file: &str) -> Result<Vec<u8>, Error> {
    let req = Sound {
        name: String::new(),
        file: file.to_owned(),
    };
    let json = serde_json::to_vec(&req).map_err(|e| Error::Other(e.to_string()))?;
    request(
        api,
        chadd::SOUND,
        Some(session),
        Body::Json(json),
        MAX_SOUND,
    )
    .await
}

enum Body {
    Empty,
    Json(Vec<u8>),
    Raw {
        bytes: Vec<u8>,
        disposition: String,
    },
    Typed {
        bytes: Vec<u8>,
        content_type: &'static str,
    },
}

/// What [`admin_put`] and [`admin_delete`] change (D110).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminAsset {
    Emoji,
    Sticker,
    Sound,
}

impl AdminAsset {
    /// What a file picker should offer. `jpeg` is there to pick; it goes up
    /// as `jpg` ([`Self::extension`]).
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Emoji | Self::Sticker => &["png", "jpg", "jpeg", "gif", "webp"],
            Self::Sound => &["mp3", "ogg", "wav", "flac"],
        }
    }

    /// The largest file chadd takes.
    pub fn max_bytes(self) -> u64 {
        match self {
            Self::Emoji | Self::Sticker => chadd::MAX_EMOJI_BYTES,
            Self::Sound => chadd::MAX_SOUND_BYTES,
        }
    }

    /// The extension a picked `file_name` goes up with, if it's one chadd
    /// takes for this kind.
    pub fn extension(self, file_name: &str) -> Option<String> {
        let ext = file_name.rsplit_once('.')?.1.to_ascii_lowercase();
        let ext = if ext == "jpeg" { "jpg".to_owned() } else { ext };
        self.extensions().contains(&ext.as_str()).then_some(ext)
    }

    /// Whether chadd takes `file` (name and extension) as this kind's name:
    /// the same rules it checks.
    pub fn file_ok(self, file: &str) -> bool {
        match self {
            Self::Emoji | Self::Sticker => chadd::emoji_name(file).is_some(),
            Self::Sound => {
                file.len() <= 100
                    && !file.starts_with('.')
                    && file
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '))
                    && file
                        .rsplit_once('.')
                        .is_some_and(|(_, e)| self.extensions().contains(&e))
            }
        }
    }

    /// A name chadd will take, made from a picked file's name without its
    /// extension. It may still be too short: check with [`Self::file_ok`].
    pub fn suggest(self, stem: &str) -> String {
        match self {
            Self::Emoji | Self::Sticker => {
                let mut name = String::new();
                for c in stem.chars().flat_map(char::to_lowercase) {
                    let c = if c.is_ascii_lowercase() || c.is_ascii_digit() {
                        c
                    } else {
                        '_'
                    };
                    if !(c == '_' && name.ends_with('_')) {
                        name.push(c);
                    }
                }
                name.trim_matches('_').chars().take(32).collect()
            }
            Self::Sound => stem
                .trim_start_matches('.')
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                        c
                    } else {
                        '_'
                    }
                })
                .take(90)
                .collect(),
        }
    }

    /// What the add form says about this kind, for every app.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Emoji => {
                "Shown in messages as :name:. PNG, JPEG, GIF or WebP, up to 1 MB. \
                 Names are 2 to 32 of a–z, 0–9 and _."
            }
            Self::Sticker => {
                "Drawn big when a message is just its :name:. The same files and \
                 names as emoji, and a name can't be both."
            }
            Self::Sound => {
                "Clips for the soundboard. MP3, Ogg, WAV or FLAC, up to 4 MB. \
                 The first 10 seconds play."
            }
        }
    }

    fn endpoint(self, api: &Url, file: &str) -> Result<String, Error> {
        let base = match self {
            Self::Emoji => chadd::ADMIN_EMOJI,
            Self::Sticker => chadd::ADMIN_STICKERS,
            Self::Sound => chadd::ADMIN_SOUNDS,
        };
        let mut url =
            Url::parse(&chadd::endpoint(api, base)).map_err(|e| Error::Other(e.to_string()))?;
        // Percent-encoded: a sound may have spaces in its name.
        url.path_segments_mut()
            .map_err(|()| Error::Other("The server's API address is odd.".into()))?
            .push(file);
        Ok(url.into())
    }
}

/// What this account may change on the network, or why not: chadd answers
/// `403` to everyone but `[admin] accounts`. Only worth asking when the
/// discovery document says `chadd.admin`.
pub async fn admin_info(api: &Url, session: &str) -> Result<AdminInfo, Error> {
    let url = chadd::endpoint(api, chadd::ADMIN);
    let (body, _) = send(
        reqwest::Method::GET,
        &url,
        Some(session),
        Body::Empty,
        MAX_BODY,
        None,
    )
    .await?
    .unwrap_or_default();
    parse(&body)
}

/// chadd.toml as it is on the server, and the ETag to pass back to
/// [`admin_set_config`].
pub async fn admin_config(api: &Url, session: &str) -> Result<(String, Option<String>), Error> {
    let url = chadd::endpoint(api, chadd::ADMIN_CONFIG);
    let (body, etag) = send(
        reqwest::Method::GET,
        &url,
        Some(session),
        Body::Empty,
        MAX_CONFIG,
        None,
    )
    .await?
    .unwrap_or_default();
    let text = String::from_utf8(body)
        .map_err(|_| Error::Other("The server sent something odd. Try again later.".into()))?;
    Ok((text, etag))
}

/// Replaces chadd.toml. `etag` is the one [`admin_config`] gave: if another
/// admin saved in between, this fails ("Someone else changed the config")
/// rather than overwrite them. On success chadd restarts, so every chadd
/// session, this one included, has to sign in again.
pub async fn admin_set_config(
    api: &Url,
    session: &str,
    text: String,
    etag: &str,
) -> Result<(), Error> {
    let url = chadd::endpoint(api, chadd::ADMIN_CONFIG);
    let body = Body::Typed {
        bytes: text.into_bytes(),
        content_type: "text/plain; charset=utf-8",
    };
    let when = Some((reqwest::header::IF_MATCH, etag));
    send(
        reqwest::Method::PUT,
        &url,
        Some(session),
        body,
        MAX_BODY,
        when,
    )
    .await?;
    Ok(())
}

/// Adds or replaces an emoji, sticker or soundboard clip. `file` is its name
/// with the extension its bytes call for, e.g. `party_parrot.gif`.
pub async fn admin_put(
    api: &Url,
    session: &str,
    kind: AdminAsset,
    file: &str,
    bytes: Vec<u8>,
) -> Result<(), Error> {
    let url = kind.endpoint(api, file)?;
    let body = Body::Typed {
        bytes,
        content_type: "application/octet-stream",
    };
    send(
        reqwest::Method::PUT,
        &url,
        Some(session),
        body,
        MAX_BODY,
        None,
    )
    .await?;
    Ok(())
}

/// Removes an emoji, sticker or soundboard clip, by its `file`.
pub async fn admin_delete(
    api: &Url,
    session: &str,
    kind: AdminAsset,
    file: &str,
) -> Result<(), Error> {
    let url = kind.endpoint(api, file)?;
    send(
        reqwest::Method::DELETE,
        &url,
        Some(session),
        Body::Empty,
        MAX_BODY,
        None,
    )
    .await?;
    Ok(())
}

async fn post<T: DeserializeOwned>(
    api: &Url,
    path: &str,
    bearer: Option<&str>,
    body: &impl Serialize,
) -> Result<T, Error> {
    let json = serde_json::to_vec(body).map_err(|e| Error::Other(e.to_string()))?;
    parse(&request(api, path, bearer, Body::Json(json), MAX_BODY).await?)
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|e| {
        tracing::warn!("chadd: {e}");
        Error::Other("The server sent something odd. Try again later.".into())
    })
}

/// The body of a 2xx answer, at most `max` bytes.
async fn request(
    api: &Url,
    path: &str,
    bearer: Option<&str>,
    body: Body,
    max: usize,
) -> Result<Vec<u8>, Error> {
    let answer = request_if(api, path, bearer, body, max, None).await?;
    Ok(answer.map(|(b, _)| b).unwrap_or_default())
}

/// [`request`] with `If-None-Match: etag`: `None` when the server answers 304
/// Not Modified, else the body and its ETag.
async fn request_if(
    api: &Url,
    path: &str,
    bearer: Option<&str>,
    body: Body,
    max: usize,
    etag: Option<&str>,
) -> Result<Option<(Vec<u8>, Option<String>)>, Error> {
    let url = chadd::endpoint(api, path);
    let when = etag.map(|e| (reqwest::header::IF_NONE_MATCH, e));
    send(reqwest::Method::POST, &url, bearer, body, max, when).await
}

/// One call to `url`, with `when` as a conditional header: `None` when the
/// server answers 304 Not Modified to it, else the body and its ETag.
async fn send(
    method: reqwest::Method,
    url: &str,
    bearer: Option<&str>,
    body: Body,
    max: usize,
    when: Option<(reqwest::header::HeaderName, &str)>,
) -> Result<Option<(Vec<u8>, Option<String>)>, Error> {
    let unreachable = |e: reqwest::Error| {
        tracing::warn!("chadd {url}: {e:?}");
        Error::Other("Couldn't reach the server. Try again in a bit.".into())
    };
    let req = discovery::client(url)
        .map_err(unreachable)?
        .request(method, url);
    let mut req = match body {
        Body::Empty => req,
        Body::Json(json) => req
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(json),
        Body::Raw { bytes, disposition } => req
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .header(reqwest::header::CONTENT_DISPOSITION, disposition)
            // Big files on slow uplinks: well past the default timeout.
            .timeout(Duration::from_secs(600))
            .body(bytes),
        Body::Typed {
            bytes,
            content_type,
        } => req
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .timeout(Duration::from_secs(120))
            .body(bytes),
    };
    if let Some(t) = bearer {
        req = req.bearer_auth(t);
    }
    let not_modified = when
        .as_ref()
        .is_some_and(|(h, _)| h == reqwest::header::IF_NONE_MATCH);
    if let Some((h, v)) = when {
        req = req.header(h, v);
    }
    let resp = req.send().await.map_err(unreachable)?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_MODIFIED && not_modified {
        return Ok(None);
    }
    // An ETag is visible ASCII; anything else or oversized is dropped (D14).
    let tag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.len() <= 128)
        .map(str::to_owned);
    let bytes = discovery::body(resp, max.max(MAX_BODY))
        .await
        .map_err(unreachable)?;
    if status.is_success() {
        let bytes = bytes.ok_or_else(|| Error::Other("That's too big.".into()))?;
        return Ok(Some((bytes, tag)));
    }
    let bytes = bytes.unwrap_or_default();
    let message = serde_json::from_slice::<ApiError>(&bytes)
        .map(|e| e.error.chars().take(200).collect())
        .unwrap_or_else(|_| format!("The server said no ({status})."));
    Err(if status == reqwest::StatusCode::UNAUTHORIZED {
        Error::Unauthorized(message)
    } else {
        Error::Other(message)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A log of `n` msgids, served the way chadd pages it.
    fn log(n: u64) -> impl FnMut(Option<u64>) -> std::future::Ready<Option<RedactedResponse>> {
        move |since| {
            let next = since.map_or(n, |s| {
                (s + chadd::REDACTED_PAGE as u64).min(n).max(s.min(n))
            });
            let ids = since.map_or(0, |s| s.min(n))..next;
            std::future::ready(Some(RedactedResponse {
                ids: ids.map(|i| format!("m{i}")).collect(),
                next,
            }))
        }
    }

    #[test]
    fn admin_names_chadd_takes() {
        let (emoji, sound) = (AdminAsset::Emoji, AdminAsset::Sound);
        assert_eq!(emoji.suggest("Party Parrot!!"), "party_parrot");
        assert_eq!(emoji.suggest("__x__"), "x");
        assert!(emoji.file_ok("party_parrot.gif"));
        assert!(!emoji.file_ok("Party.gif"));
        assert_eq!(sound.suggest(".air horn (1)"), "air horn _1_");
        assert!(sound.file_ok("air horn _1_.mp3"));
        assert!(!sound.file_ok("a/b.mp3"));
        assert!(!sound.file_ok("x.exe"));
        assert_eq!(emoji.extension("Photo.JPEG").as_deref(), Some("jpg"));
        assert_eq!(emoji.extension("clip.mp3"), None);
        assert_eq!(sound.extension("Clip.Wav").as_deref(), Some("wav"));
    }

    #[tokio::test]
    async fn catches_up() {
        // A new device: only the cursor.
        assert_eq!(catch_up(None, log(5)).await, Some((vec![], 5)));
        let (ids, next) = catch_up(Some(3), log(5)).await.unwrap();
        assert_eq!((ids, next), (vec!["m3".to_owned(), "m4".to_owned()], 5));
        assert_eq!(catch_up(Some(5), log(5)).await, Some((vec![], 5)));
        // Pages until the end, at most REDACTED_PAGES of them.
        let (ids, next) = catch_up(Some(0), log(2500)).await.unwrap();
        assert_eq!((ids.len(), next), (2500, 2500));
        let (ids, next) = catch_up(Some(0), log(50_000)).await.unwrap();
        assert_eq!((ids.len(), next), (10_000, 10_000));
        // chadd lost its log: resync, redact nothing.
        assert_eq!(catch_up(Some(9), log(5)).await, Some((vec![], 5)));
    }

    #[tokio::test]
    async fn distrusts_chadd() {
        let page = |ids: Vec<&str>, next| {
            let ids: Vec<String> = ids.into_iter().map(str::to_owned).collect();
            move |_| {
                std::future::ready(Some(RedactedResponse {
                    ids: ids.clone(),
                    next,
                }))
            }
        };
        let (ids, _) = catch_up(Some(0), page(vec!["ok", "", "a b", "x:y"], 4))
            .await
            .unwrap();
        assert_eq!(ids, ["ok"]);
        let flood = vec!["m"; chadd::REDACTED_PAGE + 1];
        assert_eq!(catch_up(Some(0), page(flood, 2000)).await, None);
        assert_eq!(catch_up(Some(0), |_| std::future::ready(None)).await, None);
    }
}

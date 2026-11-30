use std::fmt::Write as _;
use std::{net::SocketAddr, path::Path};

use anyhow::Context;
use chad_proto::discovery::{self, Discovery, Registration};
use serde::Deserialize;
use url::Url;

/// chadd's TOML config. Every endpoint URL defaults to a path under `origin`,
/// matching the Caddy routing in `deploy/Caddyfile`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_listen")]
    pub listen: SocketAddr,
    /// Public origin of the network, e.g. `https://chat.example.com`.
    pub origin: Url,
    pub name: String,
    pub icon: Option<Url>,
    /// The channel every chad is put in, e.g. `#lobby`.
    pub home: Option<String>,
    /// Invite page colors; anything left out keeps the logo's palette.
    #[serde(default)]
    pub colors: Colors,
    #[serde(default = "default_registration")]
    pub registration: Registration,
    /// Apps offer "Continue as guest". Set it when ergo lets people in
    /// without an account (`accounts.require-sasl.enabled: false`).
    #[serde(default)]
    pub guests: bool,
    /// Where the landing page links client builds: `<downloads>/{latest,nightly}/<asset>`,
    /// asset names as in `.gitea/workflows/release.yml`.
    #[serde(default = "default_downloads")]
    pub downloads: Url,
    #[serde(default)]
    pub endpoints: Endpoints,
    pub ergo: Ergo,
    pub livekit: Livekit,
    /// Leave out to turn uploads off.
    pub uploads: Option<Uploads>,
    /// Leave out to turn the GIF picker off.
    pub gifs: Option<Gifs>,
    /// Leave out for no soundboard.
    pub sounds: Option<Sounds>,
    /// Leave out for no custom emoji.
    pub emoji: Option<Emoji>,
    /// Leave out to keep nothing on disk; concurrent fetches are still shared.
    pub cache: Option<Cache>,
    /// Download Discord's list of detectable games at startup and daily, so
    /// clients can name the game a Rich Presence update is from. It's an
    /// undocumented Discord endpoint that may change or go away.
    #[serde(default)]
    pub discord_games: bool,
    /// Leave out to turn account deletion by chadd off; clients then only unregister.
    pub delete: Option<Delete>,
    /// Leave out to turn meetings and public streams off (D86, D87).
    pub meetings: Option<Meetings>,
    /// "Sign in with Discord" (D96). Leave out to turn it off.
    pub discord: Option<Discord>,
    /// Accounts that manage the network from the apps (D110). Leave out to
    /// turn `/api/admin` off.
    pub admin: Option<Admin>,
    /// The file this was read from, which `/api/admin/config` rewrites.
    #[serde(skip)]
    pub path: std::path::PathBuf,
}

/// Remote administration from the apps (D110).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Admin {
    /// IRC accounts, compared case-insensitively. They can add and remove
    /// emoji, stickers and soundboard clips.
    pub accounts: Vec<String>,
    /// They can also edit this file, except that secrets are write-only and
    /// the addresses and paths they could leak through are left to the
    /// server (`redact`, D111).
    #[serde(default)]
    pub edit_config: bool,
}

impl Admin {
    pub fn is_admin(&self, account: &str) -> bool {
        self.accounts
            .iter()
            .any(|a| a.eq_ignore_ascii_case(account))
    }
}

/// Meetings guests join from a link, with no account (D86).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meetings {
    /// Signs meeting codes. Changing it ends every link handed out.
    pub secret: String,
    /// How long a meeting link works.
    #[serde(default = "default_meeting_hours")]
    pub ttl_hours: u32,
}

fn default_meeting_hours() -> u32 {
    24
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colors {
    #[serde(default)]
    pub light: Palette,
    #[serde(default)]
    pub dark: Palette,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Palette {
    pub background: Option<Color>,
    /// The card behind the invite.
    pub surface: Option<Color>,
    pub text: Option<Color>,
    pub muted: Option<Color>,
    /// The join button is a gradient from `accent` to `accent_2`.
    pub accent: Option<Color>,
    pub accent_2: Option<Color>,
    /// Text on the join button.
    pub on_accent: Option<Color>,
}

impl Palette {
    /// `--name: value;` pairs, each unset field taking `defaults` (field order).
    pub fn css(&self, defaults: [&str; 7]) -> String {
        let fields = [
            ("bg", &self.background),
            ("card", &self.surface),
            ("fg", &self.text),
            ("muted", &self.muted),
            ("accent", &self.accent),
            ("accent-2", &self.accent_2),
            ("on-accent", &self.on_accent),
        ];
        let mut css = String::new();
        for ((name, c), d) in fields.iter().zip(defaults) {
            let _ = write!(css, "--{name}: {};", c.as_ref().map_or(d, |c| &c.0));
        }
        css
    }
}

/// A `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` color; nothing else reaches the page's CSS.
#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
pub struct Color(String);

impl TryFrom<String> for Color {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        match s.strip_prefix('#') {
            Some(hex)
                if [3, 4, 6, 8].contains(&hex.len())
                    && hex.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                Ok(Self(s))
            }
            _ => Err(format!("{s:?} is not a #hex color")),
        }
    }
}

/// Link previews and `/api/media` images, kept on disk for a day. Must not be
/// under `uploads.dir`, which is served publicly.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cache {
    pub dir: std::path::PathBuf,
    /// Least recently used items go past this.
    #[serde(default = "default_cache_bytes")]
    pub max_bytes: u64,
    /// Bigger items are served but not kept.
    #[serde(default = "default_cache_item")]
    pub max_item: u64,
}

fn default_cache_bytes() -> u64 {
    1 << 30
}

fn default_cache_item() -> u64 {
    8 << 20
}

/// The soundboard: every mp3, ogg, wav or flac file in `dir`, named after the
/// file. Admins add and remove files by hand; no restart needed.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sounds {
    pub dir: std::path::PathBuf,
}

/// Custom emoji: every `<name>.png`, `.jpg`, `.gif` or `.webp` in `dir` is
/// `:name:` (`chad_proto::chadd::emoji_name`). Admins add and remove files by
/// hand; no restart needed. Everything in `dir` is served to anyone.
/// The images in `dir/stickers` are stickers (D103).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Emoji {
    pub dir: std::path::PathBuf,
}

/// KLIPY's GIF API, searched on behalf of clients (D30, D31).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gifs {
    /// KLIPY's app key. Stays on the server.
    pub key: String,
    /// Requests go to `<api>/<key>/gifs/{search,trending}`.
    #[serde(default = "default_gifs_api")]
    pub api: Url,
    /// `off`, `low`, `medium` or `high`.
    #[serde(default = "default_content_filter")]
    pub content_filter: String,
}

fn default_gifs_api() -> Url {
    Url::parse("https://api.klipy.com/api/v1/").expect("static URL")
}

fn default_content_filter() -> String {
    "medium".into()
}

/// Files go to `<dir>/<id>/<name>` and are served at `<origin>/uploads/…`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Uploads {
    pub dir: std::path::PathBuf,
    #[serde(default = "default_max_bytes")]
    pub max_bytes: u64,
}

fn default_max_bytes() -> u64 {
    25 << 20
}

/// Account deletion (D69): chadd opers up on ergo's plaintext listener, then
/// unregisters the account, redacts its messages and deletes its uploads.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delete {
    /// ergo's plaintext IRC listener, e.g. `127.0.0.1:6667`. Keep it on loopback.
    pub irc: String,
    /// An oper whose class has `accreg`, `history` and `nofakelag`.
    pub oper: String,
    pub oper_password: String,
    /// ergo's `server.output-path`, where `HISTSERV EXPORT` writes.
    pub export_dir: std::path::PathBuf,
    /// Queued deletions (`jobs/`) and the msgids deleted so far (`redacted.log`).
    pub state_dir: std::path::PathBuf,
}

/// "Sign in with Discord" (D96): chadd is the Discord OAuth2 client and signs
/// the JWTs ergo's `accounts.jwt-auth` takes over SASL `IRCV3BEARER`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Discord {
    /// The Discord application's client ID. Its redirect must be
    /// `<chadd api>/oauth/discord/callback`.
    pub client_id: String,
    /// A file holding the client secret, so it stays out of this one.
    pub client_secret_file: std::path::PathBuf,
    /// Ed25519 private key, PKCS#8 PEM (`openssl genpkey -algorithm ed25519`).
    /// ergo's `jwt-auth` gets the public half (`openssl pkey -pubout`).
    pub signing_key: std::path::PathBuf,
    /// Which Discord user is which account (`discord.json`), and the key that
    /// signs refresh tokens (`refresh.key`, made on first start).
    pub state_dir: std::path::PathBuf,
    /// Discord's API; only tests change it.
    #[serde(default = "default_discord_api")]
    pub api: Url,
}

fn default_discord_api() -> Url {
    Url::parse("https://discord.com/api/v10/").expect("static URL")
}

/// ergo's HTTP API, for checking passwords (`docs/notes/ergo-api.md`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ergo {
    /// e.g. `http://ergo:8089`. Every API call is fully privileged, so keep it
    /// off the public internet.
    pub api: Url,
    /// One of ergo's `api.bearer-tokens`.
    pub token: String,
}

/// Must match the LiveKit server's `keys`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Livekit {
    pub key: String,
    pub secret: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoints {
    pub irc_websocket: Option<Url>,
    pub chadd_api: Option<Url>,
    pub livekit: Option<Url>,
    /// The web client, where meeting links send guests. Default `<origin>/chat/`.
    pub web: Option<Url>,
    /// Shown on the invite page for regular IRC clients. Default `ircs://<origin host>:6697`.
    pub ircs: Option<Url>,
}

fn default_listen() -> SocketAddr {
    ([0, 0, 0, 0], 8080).into()
}

fn default_downloads() -> Url {
    Url::parse("https://downloads.gentoo.party/irchad/").expect("static URL")
}

fn default_registration() -> Registration {
    Registration::Open
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::from_text(&text, path).with_context(|| format!("loading {}", path.display()))
    }

    /// `text` as if it were the file at `path`.
    pub fn from_text(text: &str, path: &Path) -> anyhow::Result<Self> {
        let mut config: Self = toml::from_str(text)?;
        // Lets one config file serve whatever host/port the deployment uses.
        if let Ok(origin) = std::env::var("CHADD_ORIGIN") {
            config.origin = origin.parse().context("parsing CHADD_ORIGIN")?;
        }
        config.path = path.to_owned();
        config.validate()?;
        Ok(config)
    }

    #[cfg(test)]
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let config: Self = toml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> anyhow::Result<()> {
        let config = self;
        anyhow::ensure!(
            matches!(config.origin.scheme(), "https" | "http"),
            "origin must be an http(s) URL"
        );
        // Validate derived URLs up front rather than on first request.
        config.discovery()?;
        anyhow::ensure!(
            config.home.as_ref().is_none_or(|h| h.starts_with('#')
                && h.len() <= 64
                && !h.contains(|c: char| c == ',' || c.is_whitespace() || c.is_control())),
            "home must be a channel name like \"#lobby\""
        );
        anyhow::ensure!(
            config.livekit.secret.len() >= 32,
            "livekit.secret must be at least 32 characters"
        );
        if let Some(m) = &config.meetings {
            anyhow::ensure!(
                m.secret.len() >= 32,
                "meetings.secret must be at least 32 characters"
            );
            anyhow::ensure!(
                (1..=24 * 30).contains(&m.ttl_hours),
                "meetings.ttl_hours must be 1 to 720"
            );
        }
        config.web()?;
        if let Some(d) = &config.discord {
            anyhow::ensure!(
                !d.client_id.is_empty() && d.client_id.bytes().all(|b| b.is_ascii_digit()),
                "discord.client_id must be the application's numeric ID"
            );
            anyhow::ensure!(
                !d.api.cannot_be_a_base() && d.api.as_str().ends_with('/'),
                "discord.api must be a base URL ending in /"
            );
        }
        if let Some(a) = &config.admin {
            anyhow::ensure!(
                !a.accounts.is_empty()
                    && a.accounts.iter().all(|a| (1..=64).contains(&a.len())
                        && !a.contains(|c: char| c.is_whitespace() || c.is_control())),
                "admin.accounts must list one or more account names"
            );
        }
        if let Some(g) = &config.gifs {
            anyhow::ensure!(
                g.api.scheme() == "https" && !g.api.cannot_be_a_base(),
                "gifs.api must be an https URL"
            );
            anyhow::ensure!(
                matches!(g.content_filter.as_str(), "off" | "low" | "medium" | "high"),
                "gifs.content_filter must be off, low, medium or high"
            );
        }
        Ok(())
    }

    /// The web client's URL, ending in `/`.
    pub fn web(&self) -> anyhow::Result<Url> {
        Ok(match &self.endpoints.web {
            Some(u) => u.clone(),
            None => self.origin.join("/chat/")?,
        })
    }

    pub fn ircs(&self) -> anyhow::Result<Url> {
        Ok(match &self.endpoints.ircs {
            Some(u) => u.clone(),
            None => Url::parse(&format!(
                "ircs://{}:6697",
                self.origin.host_str().unwrap_or_default()
            ))?,
        })
    }

    pub fn discovery(&self) -> anyhow::Result<Discovery> {
        let ws_origin = {
            let mut u = self.origin.clone();
            let scheme = if u.scheme() == "https" { "wss" } else { "ws" };
            u.set_scheme(scheme)
                .map_err(|()| anyhow::anyhow!("cannot derive websocket URL from origin"))?;
            u
        };
        let or = |o: &Option<Url>, base: &Url, path: &str| match o {
            Some(u) => Ok(u.clone()),
            None => base.join(path),
        };
        Ok(Discovery {
            version: discovery::VERSION,
            name: self.name.clone(),
            icon: self.icon.clone(),
            home: self.home.clone(),
            irc: discovery::Irc {
                websocket: or(&self.endpoints.irc_websocket, &ws_origin, "/irc")?,
            },
            chadd: discovery::Chadd {
                api: or(&self.endpoints.chadd_api, &self.origin, "/api")?,
                uploads: self.uploads.as_ref().map(|u| discovery::Uploads {
                    max_bytes: u.max_bytes,
                }),
                gifs: self.gifs.as_ref().map(|_| discovery::Gifs {
                    provider: "KLIPY".into(),
                }),
                games: self.discord_games,
                emoji: self.emoji.is_some(),
                delete: self.delete.is_some(),
                meetings: self.meetings.is_some(),
                discord: self.discord.is_some(),
                admin: self.admin.is_some(),
            },
            livekit: discovery::Livekit {
                url: or(&self.endpoints.livekit, &ws_origin, "/livekit")?,
            },
            registration: self.registration,
            guests: self.guests,
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const KEYS: &str = r#"
        [ergo]
        api = "http://ergo:8089"
        token = "t"
        [livekit]
        key = "devkey"
        secret = "0123456789abcdef0123456789abcdef"
    "#;

    #[test]
    fn derives_endpoints_from_origin() {
        let c = Config::parse(&format!(
            r#"
            origin = "https://chat.example.com"
            name = "Chad Network"
            {KEYS}
            "#
        ))
        .unwrap();
        let d = c.discovery().unwrap();
        assert_eq!(d.irc.websocket.as_str(), "wss://chat.example.com/irc");
        assert_eq!(d.chadd.api.as_str(), "https://chat.example.com/api");
        assert_eq!(d.livekit.url.as_str(), "wss://chat.example.com/livekit");
        assert_eq!(d.registration, Registration::Open);
        assert!(!d.guests);
    }

    #[test]
    fn endpoint_overrides_win() {
        let c = Config::parse(&format!(
            r#"
            origin = "https://chat.example.com"
            name = "x"
            registration = "closed"
            guests = true
            [endpoints]
            livekit = "wss://lk.example.com"
            {KEYS}
            "#
        ))
        .unwrap();
        let d = c.discovery().unwrap();
        assert_eq!(d.livekit.url.as_str(), "wss://lk.example.com/");
        assert_eq!(d.registration, Registration::Closed);
        assert!(d.guests);
    }

    #[test]
    fn colors_are_hex_only() {
        let parse = |c: &str| {
            Config::parse(&format!(
                "origin = \"https://x.example\"\nname = \"x\"\n[colors.dark]\naccent = \"{c}\"\n{KEYS}"
            ))
        };
        let c = parse("#a6e3a1").unwrap();
        let css = c.colors.dark.css(["d"; 7]);
        assert!(css.contains("--accent: #a6e3a1;") && css.contains("--bg: d;"));
        assert!(parse("red").is_err());
        assert!(parse("#fff;}body{").is_err());
    }
}

//! `GET <origin>/.well-known/irchad.json`

use serde::{Deserialize, Serialize};
use url::Url;

pub const WELL_KNOWN_PATH: &str = "/.well-known/irchad.json";
pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovery {
    pub version: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Url>,
    /// The channel every chad is put in; its chanops list the official channels
    /// in its `chad/channels` metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    pub irc: Irc,
    pub chadd: Chadd,
    pub livekit: Livekit,
    pub registration: Registration,
    /// Set when people can join with just a nickname, no account. ergo decides
    /// (`accounts.require-sasl`); this only tells apps whether to offer it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guests: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Irc {
    pub websocket: Url,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chadd {
    pub api: Url,
    /// Set when chadd takes uploads (`POST <api>/upload`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uploads: Option<Uploads>,
    /// Set when chadd searches GIFs for its users (`POST <api>/gifs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gifs: Option<Gifs>,
    /// Set when chadd serves Discord's game list (`POST <api>/games`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub games: bool,
    /// Set when chadd has custom emoji (`POST <api>/emoji`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub emoji: bool,
    /// Set when chadd deletes accounts with their messages and uploads
    /// (`POST <api>/account/delete`) and serves `POST <api>/redacted` (D69).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delete: bool,
    /// Set when members can start meetings guests join from a link
    /// (`POST <api>/meeting`, D86).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub meetings: bool,
    /// Set when chadd signs people in with Discord ([`crate::chadd::OAUTH_DISCORD_START`], D96).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub discord: bool,
    /// Set when some accounts may change emoji, stickers, sounds and maybe
    /// chadd.toml from the apps ([`crate::chadd::ADMIN`], D110).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub admin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Uploads {
    /// Largest file accepted, in bytes.
    pub max_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gifs {
    /// Who the GIFs come from, for the picker's attribution (e.g. `KLIPY`).
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Livekit {
    pub url: Url,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Registration {
    Open,
    Closed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_architecture_example() {
        let json = r#"{
          "version": 1,
          "name": "Chad Network",
          "icon": "https://chat.example.com/icon.png",
          "irc":     { "websocket": "wss://chat.example.com/irc" },
          "chadd":   { "api": "https://chat.example.com/api" },
          "livekit": { "url": "wss://chat.example.com/livekit" },
          "registration": "open"
        }"#;
        let d: Discovery = serde_json::from_str(json).unwrap();
        assert_eq!(d.version, VERSION);
        assert_eq!(d.registration, Registration::Open);
        assert!(!d.guests);
        assert_eq!(d.irc.websocket.as_str(), "wss://chat.example.com/irc");
    }
}

//! Snapshot records the UI reads from a `Client`.

/// What a server offers on the sign-in screen (`Client::discover`).
#[derive(uniffi::Record)]
pub struct Server {
    /// The network's id, as in `Network::network`.
    pub origin: String,
    pub name: String,
    /// Takes sign-ups: offer "Sign up".
    pub sign_up: bool,
    /// Lets people in with just a nickname: offer "Continue as guest".
    pub guests: bool,
    /// Offer "Sign in with Discord" (D96).
    pub discord: bool,
    /// A classic IRC network, not an IrChad server (D72).
    pub classic: bool,
}

#[derive(uniffi::Record)]
pub struct Network {
    pub network: String,
    pub name: String,
    pub nick: String,
    pub icon: Option<String>,
    /// `None` when connected; otherwise what's going on.
    pub status: Option<String>,
    /// Won't retry by itself: sign in again (`sign_in`).
    pub failed: bool,
    /// Waiting for the code from the sign-up email (`verify`).
    pub needs_code: bool,
    pub guest: bool,
    /// Signs in with Discord (D96): "sign in again" is `Client::discord_start`
    /// with `network`, and there's no password to type.
    pub discord: bool,
    /// We're an IRC operator: we can delete anyone's message.
    pub oper: bool,
    /// Who GIF search comes from, if the network has it.
    pub gifs: Option<String>,
    /// Largest upload in bytes, if the network takes them.
    pub uploads: Option<u64>,
    /// chadd has admins, who may be us: ask with `Client::admin` (D110).
    pub admin: bool,
    /// Read receipts in DMs are on for this account (`Client::set_receipts`).
    pub receipts: bool,
    pub unread: bool,
    pub mentions: u32,
    pub voice: Option<String>,
}

#[derive(uniffi::Enum)]
pub enum Lock {
    None,
    Off,
    On,
    Verified,
    Changed,
}

#[derive(uniffi::Record)]
pub struct Buffer {
    pub target: String,
    pub dm: bool,
    pub topic: String,
    pub unread: u32,
    pub mentions: u32,
    pub online: Option<bool>,
    pub away: bool,
    pub encryption: Lock,
    pub typing: Vec<String>,
    pub history_start: bool,
    /// Who's in the voice room.
    pub voice: Vec<String>,
    /// Channels: ops haven't turned voice off.
    pub voice_allowed: bool,
    /// DMs: the msgid of ours to show "Seen" under (D68), and when they read it
    /// (ms since the epoch).
    pub seen: Option<String>,
    pub seen_at: Option<i64>,
}

#[derive(uniffi::Record)]
pub struct LinkPreview {
    pub title: Option<String>,
    pub description: Option<String>,
    pub site: Option<String>,
    /// Load with `Client::media`, never directly (D25).
    pub image: Option<String>,
}

#[derive(uniffi::Record)]
pub struct Gif {
    /// May be empty.
    pub title: String,
    /// A small rendition for the picker.
    pub preview: String,
    /// What goes in the message.
    pub url: String,
    /// Of `preview`, in pixels.
    pub width: u32,
    pub height: u32,
}

#[derive(uniffi::Record)]
pub struct GifPage {
    pub gifs: Vec<Gif>,
    /// Pass as `pos` for the next page; `None` at the end.
    pub next: Option<String>,
    /// Why there are no GIFs, in words for the user.
    pub error: Option<String>,
}

/// Where a verification with someone is (`chad_core::VerifyState`).
#[derive(uniffi::Enum, Debug, Clone, PartialEq, Eq)]
pub enum Sas {
    /// They asked: `SasStep::Accept` or `Cancel`.
    Incoming,
    Waiting,
    /// Compare with what they see: `SasStep::Match` or `Cancel`.
    Compare {
        emoji: Vec<SasEmoji>,
    },
    Done,
    Failed {
        reason: String,
    },
}

#[derive(uniffi::Record, Debug, Clone, PartialEq, Eq)]
pub struct SasEmoji {
    pub emoji: String,
    pub name: String,
}

#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SasStep {
    Start,
    Accept,
    Match,
    Cancel,
}

impl From<chad_core::VerifyState> for Sas {
    fn from(s: chad_core::VerifyState) -> Self {
        use chad_core::VerifyState as V;
        match s {
            V::Incoming => Sas::Incoming,
            V::Waiting => Sas::Waiting,
            V::Compare(e) => Sas::Compare {
                emoji: e
                    .into_iter()
                    .map(|(emoji, name)| SasEmoji {
                        emoji: emoji.into(),
                        name: name.into(),
                    })
                    .collect(),
            },
            V::Done => Sas::Done,
            V::Failed(reason) => Sas::Failed { reason },
        }
    }
}

#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    Image,
    Video,
    /// One of this network's uploads that isn't media.
    File,
    Page,
}

#[derive(uniffi::Record, Debug, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    pub kind: LinkKind,
}

/// A run of message text in one style (`chad_core::format`).
#[derive(uniffi::Record, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub mono: bool,
    /// 0xRRGGBB.
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    /// An `http(s)` link; `text` is the URL.
    pub link: bool,
    /// An `@`-mention (D66): `text` is the nick as written, this the name to
    /// show (the person's current display name or nick).
    pub mention: Option<String>,
    /// A custom emoji: `text` is its `:name:`, this its image's URL
    /// (`Client::media`). Show the text until the image is there.
    pub emoji: Option<String>,
}

/// One of a network's custom emoji; `:name:` in a message or as a reaction.
#[derive(uniffi::Record)]
pub struct CustomEmoji {
    pub name: String,
    /// Its image, for `Client::media`.
    pub url: String,
    /// A sticker (D103): in its own picker tab, posted as a message of its own.
    pub sticker: bool,
}

/// Someone in the `@` list.
#[derive(uniffi::Record, Debug, PartialEq, Eq)]
pub struct Nick {
    /// What goes in the draft.
    pub nick: String,
    /// What the list shows: the display name if they set one.
    pub shown: String,
}

impl From<chad_core::format::Span> for Span {
    fn from(s: chad_core::format::Span) -> Self {
        let rgb = |c: [u8; 3]| u32::from_be_bytes([0, c[0], c[1], c[2]]);
        Span {
            text: s.text,
            bold: s.bold,
            italic: s.italic,
            underline: s.underline,
            strike: s.strike,
            mono: s.mono,
            fg: s.fg.map(rgb),
            bg: s.bg.map(rgb),
            link: s.link,
            mention: None,
            emoji: None,
        }
    }
}

#[derive(uniffi::Record)]
pub struct Reaction {
    /// The character, or a custom emoji's `:name:`.
    pub emoji: String,
    /// The custom emoji's image, if `emoji` names one.
    pub image: Option<String>,
    pub nicks: Vec<String>,
}

#[derive(uniffi::Record)]
pub struct Message {
    /// Stable for the UI's list keys: the msgid, or a local one until echoed.
    pub key: String,
    pub msgid: Option<String>,
    pub time: i64,
    pub nick: String,
    /// Display name if they set one.
    pub shown: String,
    /// None for guests (no account).
    pub account: Option<String>,
    pub avatar: Option<String>,
    /// Without formatting, for copying and quoting.
    pub text: String,
    /// `text` with its formatting and links.
    pub spans: Vec<Span>,
    /// The message is nothing but a sticker (D103): its image, for
    /// `Client::media`, to draw big in place of the text once it's there.
    pub sticker: Option<String>,
    pub action: bool,
    pub notice: bool,
    pub reply_to: Option<String>,
    pub pending: bool,
    pub failed: Option<String>,
    pub redacted: bool,
    /// Changed by an edit since it was sent.
    pub edited: bool,
    pub encrypted: bool,
    /// Encrypted, but it didn't decrypt.
    pub undecryptable: bool,
    pub mention: bool,
    pub own: bool,
    pub reactions: Vec<Reaction>,
    /// The http(s) links in `text`, in order.
    pub links: Vec<Link>,
    /// The nicks it `@`-mentions (D66), to pass back when editing it.
    pub mentions: Vec<String>,
}

#[derive(uniffi::Record)]
pub struct Member {
    pub nick: String,
    pub shown: String,
    pub prefix: String,
    pub away: bool,
    /// IRC operator.
    pub oper: bool,
    /// Services account; `None` for guests (not logged in).
    pub account: Option<String>,
}

#[derive(uniffi::Record)]
pub struct Profile {
    pub display_name: Option<String>,
    pub avatar: Option<String>,
    /// Their `chad/activity` ("Playing Celeste"), already sanitized by chad-core.
    pub activity: Option<String>,
    /// The track behind a "Listening to"/"Watching" activity.
    pub music: Option<Music>,
    /// `activity` as shown, with its verb as an icon (D116).
    pub shown_activity: Option<ShownActivity>,
}

/// An activity line for display: show `kind`'s icon in its color, then the text.
#[derive(uniffi::Record)]
pub struct ShownActivity {
    pub kind: ActivityKind,
    /// The line without its verb, as on the profile card.
    pub text: String,
    /// For lists: only the artist of a song.
    pub short: String,
}

#[derive(uniffi::Enum)]
pub enum ActivityKind {
    Game,
    Music,
    Video,
    Screen,
}

impl ShownActivity {
    pub(crate) fn new(line: &str, artist: Option<&str>) -> Self {
        use chad_core::activity::{Kind, shown};
        let (kind, text) = shown(line, artist, false);
        Self {
            kind: match kind {
                Kind::Game => ActivityKind::Game,
                Kind::Music => ActivityKind::Music,
                Kind::Video => ActivityKind::Video,
                Kind::Screen => ActivityKind::Screen,
            },
            text: text.to_owned(),
            short: shown(line, artist, true).1.to_owned(),
        }
    }
}

/// `chad/music`, checked by chad-core.
#[derive(uniffi::Record)]
pub struct Music {
    /// Unix second the track (as it's playing now) began.
    pub start: u64,
    /// Seconds; 0 when unknown (no progress then).
    pub length: u32,
    /// A link to it on a known music or video site, https only.
    pub url: Option<String>,
}

/// One of someone's devices with encrypted DMs on.
#[derive(uniffi::Record)]
pub struct Device {
    pub id: String,
    /// Its signing key, for comparing by eye.
    pub fingerprint: String,
    pub verified: bool,
    /// This install.
    pub this: bool,
}

/// Someone blocked (`Client::blocks`).
#[derive(uniffi::Record)]
pub struct Blocked {
    /// For `Client::unblock`.
    pub mask: String,
    /// Who they were when blocked.
    pub nick: String,
    /// `None` when blocked by host (a guest).
    pub account: Option<String>,
}

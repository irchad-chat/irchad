//! The chadd.toml settings an admin can change from the apps (D112). The rest
//! of the file needs the server's filesystem anyway, so it's left to the
//! server. Edits go through `toml_edit`, so comments and layout survive and
//! keys nobody touched are written back as they were.

use chad_proto::discovery::Registration;
use toml_edit::{DocumentMut, Item, Value};

/// chadd's default `uploads.max_bytes`.
const DEFAULT_MAX_BYTES: u64 = 25 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettings {
    pub name: String,
    pub registration: Registration,
    pub guests: bool,
    pub discord_games: bool,
    /// Empty for none.
    pub home: String,
    /// The icon's URL; empty for none.
    pub icon: String,
    /// `None` when uploads are off (`[uploads]` needs a directory, so turning
    /// them on is done on the server).
    pub upload_max_bytes: Option<u64>,
}

impl ServerSettings {
    /// The settings in chadd.toml's `text`. `Err` is for the admin to read.
    pub fn parse(text: &str) -> Result<Self, String> {
        let doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
        let str_at = |k: &str| doc.get(k).and_then(Item::as_str).unwrap_or_default();
        let bool_at = |k: &str| doc.get(k).and_then(Item::as_bool).unwrap_or_default();
        Ok(Self {
            name: str_at("name").to_owned(),
            registration: match str_at("registration") {
                "closed" => Registration::Closed,
                _ => Registration::Open,
            },
            guests: bool_at("guests"),
            discord_games: bool_at("discord_games"),
            home: str_at("home").to_owned(),
            icon: str_at("icon").to_owned(),
            upload_max_bytes: doc.get("uploads").map(|u| {
                u.get("max_bytes")
                    .and_then(Item::as_integer)
                    .and_then(|n| u64::try_from(n).ok())
                    .unwrap_or(DEFAULT_MAX_BYTES)
            }),
        })
    }

    /// `text` with these settings in it. Only the ones that differ from what
    /// `text` has are written, so an unchanged file comes back byte for byte.
    pub fn apply(&self, text: &str) -> Result<String, String> {
        let was = Self::parse(text)?;
        let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
        if self.name != was.name {
            set(&mut doc, &["name"], Some(self.name.as_str().into()));
        }
        if self.registration != was.registration {
            let r = match self.registration {
                Registration::Open => "open",
                Registration::Closed => "closed",
            };
            set(&mut doc, &["registration"], Some(r.into()));
        }
        for (key, now, then) in [
            ("guests", self.guests, was.guests),
            ("discord_games", self.discord_games, was.discord_games),
        ] {
            if now != then {
                set(&mut doc, &[key], Some(now.into()));
            }
        }
        for (key, now, then) in [
            ("home", &self.home, &was.home),
            ("icon", &self.icon, &was.icon),
        ] {
            let now = now.trim();
            if now != then {
                set(&mut doc, &[key], (!now.is_empty()).then(|| now.into()));
            }
        }
        if let (Some(now), Some(then)) = (self.upload_max_bytes, was.upload_max_bytes)
            && now != then
        {
            let n = i64::try_from(now).map_err(|_| "That upload limit is too big.".to_owned())?;
            set(&mut doc, &["uploads", "max_bytes"], Some(n.into()));
        }
        Ok(doc.to_string())
    }
}

/// Sets (or with `None` removes) the key at `path`, keeping the comments and
/// spacing around it. Dotted keys and inline tables are the same keys.
fn set(doc: &mut DocumentMut, path: &[&str], value: Option<Value>) {
    let Some((key, parents)) = path.split_last() else {
        return;
    };
    let mut table = doc.as_item_mut();
    for p in parents {
        let Some(t) = table.get_mut(p) else {
            return;
        };
        table = t;
    }
    let Some(table) = table.as_table_like_mut() else {
        return;
    };
    match (table.get_mut(key).and_then(Item::as_value_mut), value) {
        (Some(v), Some(mut new)) => {
            *new.decor_mut() = v.decor().clone();
            *v = new;
        }
        (_, None) => drop(table.remove(key)),
        (None, Some(new)) => drop(table.insert(key, Item::Value(new))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r##"# top
name = "Chad" # the network's name
origin = "https://chat.example.com"
home = "#lobby"

[uploads]
dir = "/srv/uploads"

[livekit]
secret = "<unchanged>"
"##;

    #[test]
    fn reads_and_defaults() {
        let s = ServerSettings::parse(TEXT).unwrap();
        assert_eq!(s.name, "Chad");
        assert_eq!(s.registration, Registration::Open);
        assert!(!s.guests && !s.discord_games);
        assert_eq!(s.home, "#lobby");
        assert_eq!(s.icon, "");
        assert_eq!(s.upload_max_bytes, Some(DEFAULT_MAX_BYTES));
        let off = ServerSettings::parse("name = \"x\"\n").unwrap();
        assert_eq!(off.upload_max_bytes, None);
    }

    #[test]
    fn unchanged_is_byte_for_byte() {
        let s = ServerSettings::parse(TEXT).unwrap();
        assert_eq!(s.apply(TEXT).unwrap(), TEXT);
    }

    #[test]
    fn writes_only_what_changed() {
        let mut s = ServerSettings::parse(TEXT).unwrap();
        s.name = "Chads".into();
        s.registration = Registration::Closed;
        s.guests = true;
        s.home = String::new();
        s.icon = " https://x.example/i.png ".into();
        s.upload_max_bytes = Some(50 << 20);
        let out = s.apply(TEXT).unwrap();
        assert!(
            out.starts_with("# top\nname = \"Chads\" # the network's name\n"),
            "{out}"
        );
        assert!(!out.contains("home"));
        assert!(out.contains("registration = \"closed\""));
        assert!(out.contains("guests = true"));
        assert!(out.contains("icon = \"https://x.example/i.png\""));
        assert!(out.contains(&format!("max_bytes = {}", 50 << 20)));
        assert!(out.contains("secret = \"<unchanged>\""));
        assert_eq!(
            ServerSettings::parse(&out).unwrap(),
            ServerSettings {
                icon: "https://x.example/i.png".into(),
                ..s
            }
        );
        // Uploads off stay off: that needs a directory on the server.
        let mut off = ServerSettings::parse("name = \"x\"\n").unwrap();
        off.upload_max_bytes = Some(1);
        assert!(!off.apply("name = \"x\"\n").unwrap().contains("uploads"));
    }

    #[test]
    fn inline_tables() {
        let text = "name = \"x\"\nuploads = { dir = \"/u\", max_bytes = 10 }\n";
        let mut s = ServerSettings::parse(text).unwrap();
        assert_eq!(s.upload_max_bytes, Some(10));
        s.upload_max_bytes = Some(20);
        assert_eq!(
            s.apply(text).unwrap(),
            "name = \"x\"\nuploads = { dir = \"/u\", max_bytes = 20 }\n"
        );
    }
}

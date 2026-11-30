//! chadd.toml as `/api/admin/config` shows and takes it (D111). Secrets are
//! write-only: they read as [`UNCHANGED`], which keeps them on save. The
//! fields that decide where secrets and users' passwords go, or what chadd
//! serves, are changed on the server only, since otherwise a secret could be
//! read back by pointing them elsewhere.

use toml_edit::{DocumentMut, Item};

/// What a secret reads as, and, sent back, means "keep it".
pub const UNCHANGED: &str = chad_proto::chadd::CONFIG_UNCHANGED;

/// Write-only values.
const SECRETS: &[&[&str]] = &[
    &["ergo", "token"],
    &["livekit", "secret"],
    &["meetings", "secret"],
    &["delete", "oper_password"],
    &["gifs", "key"],
];

/// Changed on the server only. Each one either receives a secret or users'
/// passwords (an API URL, an endpoint the apps use, the origin they're
/// derived from), decides what the public is served (a directory, the
/// download links) or what chadd reads (a key file's path).
const LOCKED: &[&[&str]] = &[
    &["listen"],
    &["origin"],
    &["downloads"],
    &["endpoints"],
    &["ergo", "api"],
    &["gifs", "api"],
    &["delete", "irc"],
    &["delete", "export_dir"],
    &["delete", "state_dir"],
    &["discord", "api"],
    &["discord", "client_secret_file"],
    &["discord", "signing_key"],
    &["discord", "state_dir"],
    &["uploads", "dir"],
    &["emoji", "dir"],
    &["sounds", "dir"],
    &["cache", "dir"],
];

fn name(path: &[&str]) -> String {
    path.join(".")
}

fn item<'a>(doc: &'a DocumentMut, path: &[&str]) -> Option<&'a Item> {
    let (first, rest) = path.split_first()?;
    rest.iter().try_fold(doc.get(first)?, |i, k| i.get(k))
}

fn item_mut<'a>(doc: &'a mut DocumentMut, path: &[&str]) -> Option<&'a mut Item> {
    let (first, rest) = path.split_first()?;
    rest.iter()
        .try_fold(doc.get_mut(first)?, |i, k| i.get_mut(k))
}

fn lookup<'a>(t: &'a toml::Table, path: &[&str]) -> Option<&'a toml::Value> {
    let (first, rest) = path.split_first()?;
    rest.iter()
        .try_fold(t.get(*first)?, |v, k| v.as_table()?.get(*k))
}

/// Sets the value at `item`, keeping the comments and spacing around it.
fn replace(item: &mut Item, value: toml_edit::Value) {
    match item.as_value_mut() {
        Some(v) => {
            let decor = v.decor().clone();
            *v = value;
            *v.decor_mut() = decor;
        }
        None => *item = Item::Value(value),
    }
}

/// The config as an admin sees it: every secret [`UNCHANGED`].
pub fn redact(text: &str) -> anyhow::Result<String> {
    let mut doc: DocumentMut = text.parse()?;
    for path in SECRETS {
        if let Some(i) = item_mut(&mut doc, path) {
            replace(i, UNCHANGED.into());
        }
    }
    Ok(doc.to_string())
}

/// What an admin sent made real: each [`UNCHANGED`] secret back to what `old`
/// has. Also the secret values in it, to keep out of error messages. `Err`
/// says why it can't be saved, in words for the admin.
pub fn merge(old: &str, new: &str) -> Result<(String, Vec<String>), String> {
    let old_doc: DocumentMut = old
        .parse()
        .map_err(|_| "The config on the server doesn't parse. Fix it there.".to_owned())?;
    let mut doc: DocumentMut = new.parse().map_err(|e| format!("{e}"))?;
    let mut secrets = Vec::new();
    for path in SECRETS {
        let Some(i) = item_mut(&mut doc, path) else {
            continue;
        };
        if i.as_str() == Some(UNCHANGED) {
            let Some(was) = item(&old_doc, path).and_then(Item::as_value) else {
                return Err(format!("{} has no value yet: type one in.", name(path)));
            };
            replace(i, was.clone());
        }
        if let Some(s) = i.as_str() {
            secrets.push(s.to_owned());
        }
    }
    let merged = doc.to_string();
    let before: toml::Table = toml::from_str(old).map_err(|e| format!("{e}"))?;
    let after: toml::Table =
        toml::from_str(&merged).map_err(|e| hide(&format!("{e}"), &secrets))?;
    for path in LOCKED {
        if lookup(&before, path) != lookup(&after, path) {
            return Err(format!(
                "{} can only be changed on the server, where chadd.toml is.",
                name(path)
            ));
        }
    }
    Ok((merged, secrets))
}

/// `message` with every one of `secrets` in it shown as [`UNCHANGED`].
pub fn hide(message: &str, secrets: &[String]) -> String {
    secrets
        .iter()
        .filter(|s| !s.is_empty())
        .fold(message.to_owned(), |m, s| m.replace(s.as_str(), UNCHANGED))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = r#"name = "x"
origin = "https://chat.example.com"

[ergo]
api = "http://ergo:8089"
token = "ergo-token" # the API's bearer token

[livekit]
key = "devkey"
secret = "livekit-secret-0123456789abcdef0123"
"#;

    #[test]
    fn secrets_read_as_unchanged() {
        let shown = redact(OLD).unwrap();
        assert!(!shown.contains("ergo-token") && !shown.contains("livekit-secret"));
        assert!(shown.contains(r#"token = "<unchanged>" # the API's bearer token"#));
        // Everything else is as it was.
        assert_eq!(
            shown.replace(r#""<unchanged>""#, "S"),
            OLD.replace(r#""ergo-token""#, "S")
                .replace(r#""livekit-secret-0123456789abcdef0123""#, "S")
        );
        // Dotted keys and inline tables are the same keys.
        let dotted =
            redact("ergo.token = \"t\"\nlivekit = { key = \"k\", secret = \"s\" }\n").unwrap();
        assert_eq!(
            dotted,
            "ergo.token = \"<unchanged>\"\nlivekit = { key = \"k\", secret = \"<unchanged>\" }\n"
        );
    }

    #[test]
    fn unchanged_keeps_and_new_replaces() {
        let edited = redact(OLD)
            .unwrap()
            .replace(r#"name = "x""#, r#"name = "y""#)
            .replace(
                r#"secret = "<unchanged>""#,
                r#"secret = "a-new-livekit-secret-0123456789abcdef""#,
            );
        let (merged, secrets) = merge(OLD, &edited).unwrap();
        assert!(merged.contains(r#"name = "y""#));
        assert!(merged.contains(r#"token = "ergo-token" # the API's bearer token"#));
        assert!(merged.contains("a-new-livekit-secret"));
        assert_eq!(secrets.len(), 2);
        assert_eq!(hide("bad: ergo-token!", &secrets), "bad: <unchanged>!");
    }

    #[test]
    fn locked_fields_stay() {
        let shown = redact(OLD).unwrap();
        for (from, to) in [
            ("http://ergo:8089", "https://evil.example"),
            ("https://chat.example.com", "https://evil.example"),
        ] {
            let e = merge(OLD, &shown.replace(from, to)).unwrap_err();
            assert!(e.contains("only be changed on the server"), "{e}");
        }
        // Adding one counts as changing it.
        let e = merge(OLD, &format!("{shown}\n[uploads]\ndir = \"/\"\n")).unwrap_err();
        assert!(e.starts_with("uploads.dir"), "{e}");
        let e = merge(
            OLD,
            &format!("{shown}\n[endpoints]\nchadd_api = \"https://evil.example\"\n"),
        )
        .unwrap_err();
        assert!(e.starts_with("endpoints"), "{e}");
    }

    #[test]
    fn unchanged_needs_something_to_keep() {
        let e = merge(OLD, &format!("{OLD}\n[gifs]\nkey = \"<unchanged>\"\n")).unwrap_err();
        assert!(e.starts_with("gifs.key"), "{e}");
    }
}

//! User scripts (Luau, D117): `.lua` files the user drops in a folder and
//! loads with `/script load`, like HexChat's. They're trusted, but each runs
//! in its own state with a time budget per call and a memory cap, so a buggy
//! one can't hang or exhaust the app.
//!
//! Scripts `require("@chad")` for the API every platform has, and the app
//! adds its own table to it (`chad.desktop`), which `chad.has` reports.

use crate::{ChatMessage, Command, NetCommand};
pub use mlua;
use mlua::{Function, Lua, Table, VmState};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Longest one call into a script may run.
const BUDGET: Duration = Duration::from_millis(250);
/// Each script's heap.
const MEMORY: usize = 64 << 20;
const HOOKS: &str = "chad.hooks";
const COMMANDS: &str = "chad.commands";
/// Watched metadata values we hold, across all networks.
const MAX_CACHED: usize = 100_000;

/// Something scripts asked the app to do.
#[derive(Debug)]
pub enum Action {
    Core(Command),
    /// Text for the user: output, or a script's error.
    Print(String),
    /// A script wants this metadata key: `NetCommand::WatchMetadata` on every
    /// network, and on networks added later ([`Scripts::watched`]).
    Watch(String),
}

/// (network, folded target, key) → value.
type Cache = HashMap<(String, String, String), String>;

pub struct Script {
    pub name: String,
    path: PathBuf,
    pub lua: Lua,
}

/// Sets up the platform's table on a new script's state.
type Install = Box<dyn Fn(&Lua, &Table) -> mlua::Result<()>>;

pub struct Scripts {
    dir: PathBuf,
    platform: &'static str,
    install: Install,
    scripts: Vec<Script>,
    out: Rc<RefCell<Vec<Action>>>,
    watched: Rc<RefCell<BTreeSet<String>>>,
    cache: Rc<RefCell<Cache>>,
}

struct Deadline(Instant);

/// Runs `f` against `lua` with a fresh time budget.
pub fn guarded<R>(lua: &Lua, f: impl FnOnce() -> mlua::Result<R>) -> mlua::Result<R> {
    lua.set_app_data(Deadline(Instant::now() + BUDGET));
    f()
}

impl Scripts {
    /// `dir` holds the scripts loaded by name. `install` fills `chad.<platform>`.
    pub fn new(
        dir: PathBuf,
        platform: &'static str,
        install: impl Fn(&Lua, &Table) -> mlua::Result<()> + 'static,
    ) -> Self {
        Self {
            dir,
            platform,
            install: Box::new(install),
            scripts: Vec::new(),
            out: Rc::default(),
            watched: Rc::default(),
            cache: Rc::default(),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Script> {
        self.scripts.iter()
    }

    /// What scripts asked for since the last call.
    pub fn drain(&mut self) -> Vec<Action> {
        std::mem::take(&mut *self.out.borrow_mut())
    }

    pub fn print(&self, text: impl Into<String>) {
        self.out.borrow_mut().push(Action::Print(text.into()));
    }

    /// A `/command` typed in `target`. Returns whether a script (or `/script`
    /// itself) took it; if not, it goes to the network as usual.
    pub fn command(&mut self, network: &str, target: &str, line: &str) -> bool {
        let Some(line) = line.strip_prefix('/') else {
            return false;
        };
        let (name, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let (name, args) = (name.to_lowercase(), args.trim());
        if name == "script" {
            self.builtin(args);
            return true;
        }
        for s in &self.scripts {
            let f: Option<Function> = s
                .lua
                .named_registry_value::<Table>(COMMANDS)
                .and_then(|t| t.get(name.as_str()))
                .ok()
                .flatten();
            if let Some(f) = f {
                let r = guarded(&s.lua, || {
                    let cx = s.lua.create_table()?;
                    cx.set("network", network)?;
                    cx.set("target", target)?;
                    f.call::<()>((args, cx))
                });
                if let Err(e) = r {
                    self.print(format!("{}: {e}", s.name));
                }
                return true;
            }
        }
        false
    }

    /// A new message from someone else, as it arrives.
    pub fn message(&mut self, network: &str, target: &str, m: &ChatMessage) {
        self.fire("message", |lua| {
            let t = lua.create_table()?;
            t.set("network", network)?;
            t.set("target", target)?;
            t.set("nick", m.nick.as_str())?;
            t.set("account", m.account.as_deref())?;
            t.set("text", m.text.as_str())?;
            t.set("msgid", m.msgid.as_deref())?;
            t.set("time", m.time)?;
            t.set("mention", m.mention)?;
            Ok(t)
        });
    }

    /// Every metadata key a script has asked for, for a network just added.
    pub fn watched(&self) -> Vec<String> {
        self.watched.borrow().iter().cloned().collect()
    }

    /// `Event::Metadata`: runs the key's `on` hooks if the value changed.
    pub fn metadata(&mut self, network: &str, target: &str, key: &str, value: Option<&str>) {
        let k = (network.to_owned(), crate::view::key(target), key.to_owned());
        let old = {
            let mut c = self.cache.borrow_mut();
            match value {
                Some(v) if c.len() < MAX_CACHED || c.contains_key(&k) => c.insert(k, v.to_owned()),
                Some(_) => None,
                None => c.remove(&k),
            }
        };
        if old.as_deref() == value {
            return;
        }
        self.fire(&format!("metadata {key}"), |lua| {
            let t = lua.create_table()?;
            t.set("network", network)?;
            t.set("target", target)?;
            t.set("key", key)?;
            t.set("value", value)?;
            t.set("old", old.as_deref())?;
            Ok(t)
        });
    }

    /// A network is gone: drop what we held for it.
    pub fn forget(&mut self, network: &str) {
        self.cache.borrow_mut().retain(|k, _| k.0 != network);
    }

    /// Calls every script's `chad.on(event)` hooks with the table `arg` builds.
    fn fire(&self, event: &str, arg: impl Fn(&Lua) -> mlua::Result<Table>) {
        for s in &self.scripts {
            let r = guarded(&s.lua, || {
                let Some(hooks) = s
                    .lua
                    .named_registry_value::<Table>(HOOKS)?
                    .get::<Option<Table>>(event)?
                else {
                    return Ok(());
                };
                let a = arg(&s.lua)?;
                for f in hooks.sequence_values::<Function>() {
                    f?.call::<()>(&a)?;
                }
                Ok(())
            });
            if let Err(e) = r {
                self.print(format!("{}: {e}", s.name));
            }
        }
    }

    fn builtin(&mut self, args: &str) {
        let (verb, arg) = args.split_once(' ').unwrap_or((args, ""));
        let arg = arg.trim();
        match verb {
            "load" if !arg.is_empty() => {
                let path = self.resolve(arg);
                match self.load(&path) {
                    Ok(name) => self.print(format!("Loaded {name}.")),
                    Err(e) => self.print(e),
                }
            }
            "unload" if self.unload(arg) => self.print(format!("Unloaded {arg}.")),
            "unload" => self.print(format!("No script named {arg} is loaded.")),
            "reload" => match self.scripts.iter().find(|s| s.name == arg) {
                Some(s) => {
                    let path = s.path.clone();
                    match self.load(&path) {
                        Ok(name) => self.print(format!("Reloaded {name}.")),
                        Err(e) => self.print(e),
                    }
                }
                None => self.print(format!("No script named {arg} is loaded.")),
            },
            "list" | "" => {
                let names: Vec<_> = self.scripts.iter().map(|s| s.name.as_str()).collect();
                self.print(if names.is_empty() {
                    format!(
                        "No scripts loaded. Put .lua files in {}.",
                        self.dir.display()
                    )
                } else {
                    format!("Loaded: {}", names.join(", "))
                });
            }
            _ => self
                .print("Usage: /script load <name or path> | unload <name> | reload <name> | list"),
        }
    }

    /// A bare name is `<dir>/<name>.lua`; anything with a slash or `.lua` is a path.
    fn resolve(&self, arg: &str) -> PathBuf {
        if arg.ends_with(".lua") || arg.contains(['/', '\\']) {
            PathBuf::from(arg)
        } else {
            self.dir.join(format!("{arg}.lua"))
        }
    }

    /// Loads (or replaces) the script at `path`, named by its file stem.
    pub fn load(&mut self, path: &Path) -> Result<String, String> {
        let name = path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| format!("{} isn't a file.", path.display()))?;
        let source = std::fs::read_to_string(path)
            .map_err(|e| format!("Can't read {}: {e}", path.display()))?;
        let lua = self.state().map_err(|e| format!("{name}: {e}"))?;
        // `@path` names the chunk so its `require`s resolve next to it.
        guarded(&lua, || {
            lua.load(&source)
                .set_name(format!("@{}", path.display()))
                .exec()
        })
        .map_err(|e| format!("{name}: {e}"))?;
        self.unload(&name);
        self.scripts.push(Script {
            name: name.clone(),
            path: path.to_owned(),
            lua,
        });
        Ok(name)
    }

    pub fn unload(&mut self, name: &str) -> bool {
        let before = self.scripts.len();
        self.scripts.retain(|s| s.name != name);
        self.scripts.len() != before
    }

    fn state(&self) -> mlua::Result<Lua> {
        let lua = Lua::new();
        lua.set_memory_limit(MEMORY)?;
        lua.set_interrupt(|lua| match lua.app_data_ref::<Deadline>() {
            Some(d) if Instant::now() > d.0 => Err(mlua::Error::runtime("took too long")),
            _ => Ok(VmState::Continue),
        });
        lua.set_named_registry_value(HOOKS, lua.create_table()?)?;
        lua.set_named_registry_value(COMMANDS, lua.create_table()?)?;

        let chad = lua.create_table()?;
        let platform = self.platform;
        chad.set("platform", platform)?;
        chad.set(
            "has",
            lua.create_function(move |_, what: String| Ok(what == platform))?,
        )?;
        chad.set(
            "on",
            lua.create_function(|lua, (event, f): (String, Function)| on(lua, &event, f))?,
        )?;
        chad.set(
            "command",
            lua.create_function(|lua, (name, f): (String, Function)| {
                lua.named_registry_value::<Table>(COMMANDS)?
                    .set(name.to_lowercase(), f)
            })?,
        )?;
        let out = self.out.clone();
        chad.set(
            "send",
            lua.create_function(
                move |_, (network, target, text): (String, String, String)| {
                    out.borrow_mut().push(Action::Core(Command::Net {
                        network,
                        cmd: NetCommand::Send {
                            target,
                            text,
                            reply_to: None,
                            mentions: Vec::new(),
                        },
                    }));
                    Ok(())
                },
            )?,
        )?;
        let out = self.out.clone();
        chad.set(
            "print",
            lua.create_function(move |_, text: String| {
                out.borrow_mut().push(Action::Print(text));
                Ok(())
            })?,
        )?;
        let (out, watched, cache) = (self.out.clone(), self.watched.clone(), self.cache.clone());
        chad.set(
            "metadata",
            lua.create_function(move |lua, key: String| {
                if !crate::net::valid_metadata_key(&key) {
                    return Err(mlua::Error::runtime(format!(
                        "{key:?} isn't a metadata key"
                    )));
                }
                if watched.borrow_mut().insert(key.clone()) {
                    out.borrow_mut().push(Action::Watch(key.clone()));
                }
                metadata_handle(lua, key, out.clone(), cache.clone())
            })?,
        )?;
        let own = lua.create_table()?;
        (self.install)(&lua, &own)?;
        chad.set(platform, own)?;
        lua.register_module("@chad", chad)?;
        Ok(lua)
    }
}

/// `chad.metadata(key)`: `:on(fn(m))`, `:get(network, target)`, `:set(network, value)`.
fn metadata_handle(
    lua: &Lua,
    key: String,
    out: Rc<RefCell<Vec<Action>>>,
    cache: Rc<RefCell<Cache>>,
) -> mlua::Result<Table> {
    let h = lua.create_table()?;
    h.set("key", key.as_str())?;
    let event = format!("metadata {key}");
    h.set(
        "on",
        lua.create_function(move |lua, (_, f): (Table, Function)| on(lua, &event, f))?,
    )?;
    let k = key.clone();
    h.set(
        "get",
        lua.create_function(move |_, (_, network, target): (Table, String, String)| {
            let id = (network, crate::view::key(&target), k.clone());
            Ok(cache.borrow().get(&id).cloned())
        })?,
    )?;
    h.set(
        "set",
        lua.create_function(
            move |_, (_, network, value): (Table, String, Option<String>)| {
                out.borrow_mut().push(Action::Core(Command::Net {
                    network,
                    cmd: NetCommand::SetMetadata {
                        key: key.clone(),
                        value,
                    },
                }));
                Ok(())
            },
        )?,
    )?;
    Ok(h)
}

/// Adds `f` to `event`'s hooks.
fn on(lua: &Lua, event: &str, f: Function) -> mlua::Result<()> {
    let hooks: Table = lua.named_registry_value(HOOKS)?;
    let list = match hooks.get::<Option<Table>>(event)? {
        Some(l) => l,
        None => {
            let l = lua.create_table()?;
            hooks.set(event, &l)?;
            l
        }
    };
    list.push(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scripts(dir: &Path) -> Scripts {
        Scripts::new(dir.to_owned(), "desktop", |lua, t| {
            t.set("hello", lua.create_function(|_, ()| Ok("hi"))?)
        })
    }

    fn write(dir: &Path, name: &str, src: &str) {
        std::fs::write(dir.join(format!("{name}.lua")), src).unwrap();
    }

    #[test]
    fn commands_hooks_and_platform() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "echo",
            r#"
            local chad = require("@chad")
            assert(chad.has("desktop") and not chad.has("android"))
            assert(chad.desktop.hello() == "hi")
            chad.command("echo", function(args, cx) chad.send(cx.network, cx.target, args) end)
            chad.on("message", function(m) chad.print(m.nick .. ": " .. m.text) end)
            "#,
        );
        let mut s = scripts(dir.path());
        assert!(s.command("net", "#a", "/script load echo"));
        assert!(matches!(&s.drain()[..], [Action::Print(t)] if t == "Loaded echo."));
        assert!(s.command("net", "#a", "/ECHO hi there"));
        assert!(!s.command("net", "#a", "/nope"));
        let m = ChatMessage {
            nick: "bob".into(),
            text: "yo".into(),
            ..Default::default()
        };
        s.message("net", "#a", &m);
        let out = s.drain();
        assert!(
            matches!(&out[0], Action::Core(Command::Net { network, cmd: NetCommand::Send { target, text, .. } })
            if network == "net" && target == "#a" && text == "hi there")
        );
        assert!(matches!(&out[1], Action::Print(t) if t == "bob: yo"));
        assert!(s.command("net", "#a", "/script unload echo"));
        assert!(!s.command("net", "#a", "/echo"));
    }

    #[test]
    fn example_script_runs() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "example",
            include_str!("../../../docs/examples/example.lua"),
        );
        let mut s = Scripts::new(dir.path().to_owned(), "desktop", |lua, t| {
            t.set(
                "panel",
                lua.create_function(|_, (_, _): (String, Function)| Ok(()))?,
            )
        });
        assert!(s.command("net", "#a", "/script load example"));
        assert!(s.command("net", "#a", "/hello"));
        let m = ChatMessage {
            nick: "bob".into(),
            text: "PING?".into(),
            ..Default::default()
        };
        s.message("net", "#a", &m);
        let out = s.drain();
        assert!(
            matches!(&out[1], Action::Core(Command::Net { cmd: NetCommand::Send { text, .. }, .. }) if text == "hello world")
        );
        assert!(
            matches!(&out[2], Action::Print(t) if t == "bob said ping in #a"),
            "{out:?}"
        );
    }

    #[test]
    fn nightreign_plays_when_someone_starts() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "nightreign",
            include_str!("../../../docs/examples/nightreign.lua"),
        );
        let played = Rc::new(RefCell::new(Vec::new()));
        let p = played.clone();
        let mut s = Scripts::new(dir.path().to_owned(), "desktop", move |lua, t| {
            let p = p.clone();
            t.set(
                "play",
                lua.create_function(move |_, f: String| {
                    p.borrow_mut().push(f);
                    Ok(())
                })?,
            )
        });
        s.load(&dir.path().join("nightreign.lua")).unwrap();
        let watch = s.drain();
        assert!(matches!(&watch[..], [Action::Watch(k)] if k == "chad/activity"));
        assert_eq!(s.watched(), ["chad/activity"]);
        let mut set = |nick: &str, v: Option<&str>| s.metadata("n", nick, "chad/activity", v);
        let game = Some("Playing ELDEN RING NIGHTREIGN");
        set("Bob", game);
        set("bob", game); // the reconnect burst repeats it
        set("carol", Some("Playing Elden Ring"));
        set("bob", None);
        set("bob", Some("Streaming ELDEN RING NIGHTREIGN"));
        assert_eq!(played.borrow().len(), 2);
        assert!(
            matches!(&s.drain()[..], [Action::Print(t), _] if t == "Bob is playing ELDEN RING NIGHTREIGN!")
        );
    }

    #[test]
    fn metadata_get_and_set() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "m",
            r#"
            local chad = require("@chad")
            local raid = chad.metadata("chad/x/raid")
            chad.command("raid", function(args, cx)
              chad.print(tostring(raid:get(cx.network, "Bob")))
              raid:set(cx.network, args)
            end)
            assert(not pcall(chad.metadata, "Not A Key"))
            "#,
        );
        let mut s = scripts(dir.path());
        s.load(&dir.path().join("m.lua")).unwrap();
        s.metadata("n", "bob", "chad/x/raid", Some("9pm"));
        s.drain();
        s.command("n", "#a", "/raid 10pm");
        let out = s.drain();
        assert!(matches!(&out[0], Action::Print(t) if t == "9pm"));
        assert!(
            matches!(&out[1], Action::Core(Command::Net { network, cmd: NetCommand::SetMetadata { key, value } })
            if network == "n" && key == "chad/x/raid" && value.as_deref() == Some("10pm"))
        );
    }

    #[test]
    fn runaway_scripts_are_stopped() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "spin", "while true do end");
        let mut s = scripts(dir.path());
        let e = s.load(&dir.path().join("spin.lua")).unwrap_err();
        assert!(e.contains("took too long"), "{e}");
        write(
            dir.path(),
            "hog",
            "local t = {} for i = 1, 1e9 do t[i] = string.rep('x', 1048576) .. i end",
        );
        let e = s.load(&dir.path().join("hog.lua")).unwrap_err();
        assert!(e.contains("memory"), "{e}");
        // A broken hook reports and the rest of the app carries on.
        write(
            dir.path(),
            "bad",
            r#"require("@chad").on("message", function() error("boom") end)"#,
        );
        s.load(&dir.path().join("bad.lua")).unwrap();
        s.message("n", "#a", &ChatMessage::default());
        assert!(matches!(&s.drain()[..], [Action::Print(t)] if t.contains("boom")));
    }
}

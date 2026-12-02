//! User scripts (D117): the `chad.desktop` API, and running what scripts ask for.

use super::*;
use chad_core::script::{self, Scripts, mlua};
use mlua::{Function, Table, UserData, UserDataMethods};

/// Each script's panels, title → draw function, in its registry.
const PANELS: &str = "chad.desktop.panels";

/// Scripts load by name from `<data dir>/scripts`.
pub(super) fn new(data_dir: &std::path::Path, voice: Voice) -> Scripts {
    let dir = data_dir.join("scripts");
    Scripts::new(dir.clone(), "desktop", move |lua, desktop| {
        lua.set_named_registry_value(PANELS, lua.create_table()?)?;
        // `play(file)`: a sound to us alone, `file` relative to the scripts folder.
        let (dir, voice) = (dir.clone(), voice.clone());
        desktop.set(
            "play",
            lua.create_function(move |_, file: String| {
                let path = dir.join(&file);
                let bytes = std::fs::read(&path).map_err(|e| {
                    mlua::Error::runtime(format!("can't read {}: {e}", path.display()))
                })?;
                let voice = voice.clone();
                // Decoding takes a moment; never on the UI thread.
                std::thread::spawn(move || {
                    let clip =
                        std::panic::catch_unwind(|| chad_media::load_sound(bytes.into(), &file))
                            .unwrap_or_else(|_| Err("It's damaged.".into()));
                    match clip {
                        Ok(clip) => voice.play_local(clip),
                        Err(e) => tracing::warn!("script sound {}: {e}", path.display()),
                    }
                });
                Ok(())
            })?,
        )?;
        // `panel(title, draw)`: a window that calls `draw(ui)` every frame.
        desktop.set(
            "panel",
            lua.create_function(|lua, (title, draw): (String, Function)| {
                lua.named_registry_value::<Table>(PANELS)?.set(title, draw)
            })?,
        )
    })
}

/// The `ui` a panel draws with, valid only during its `draw` call.
struct Ui<'a>(&'a mut egui::Ui);

impl UserData for Ui<'_> {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method_mut("label", |_, ui, text: String| {
            ui.0.label(text);
            Ok(())
        });
        m.add_method_mut("heading", |_, ui, text: String| {
            ui.0.heading(text);
            Ok(())
        });
        m.add_method_mut("button", |_, ui, text: String| {
            Ok(ui.0.button(text).clicked())
        });
        m.add_method_mut("separator", |_, ui, ()| {
            ui.0.separator();
            Ok(())
        });
    }
}

impl App {
    /// Sends and shows what scripts asked for.
    pub(super) fn script_actions(&mut self) {
        for a in self.scripts.drain() {
            match a {
                script::Action::Core(cmd) => self.core.send(cmd),
                script::Action::Print(text) => self.toast(text),
                script::Action::Watch(key) => {
                    for n in &self.view.nets {
                        let keys = vec![key.clone()];
                        self.send(&n.info.network, NetCommand::WatchMetadata { keys });
                    }
                }
            }
        }
    }

    pub(super) fn script_panels(&mut self, ctx: &egui::Context) {
        let mut failed = Vec::new();
        for s in self.scripts.iter() {
            let Ok(panels) = s.lua.named_registry_value::<Table>(PANELS) else {
                continue;
            };
            for (title, draw) in panels.pairs::<String, Function>().flatten() {
                egui::Window::new(&title)
                    .id(egui::Id::unique(("script", &s.name, &title)))
                    .show(ctx, |ui| {
                        let r = script::guarded(&s.lua, || {
                            s.lua
                                .scope(|scope| draw.call::<()>(scope.create_userdata(Ui(ui))?))
                        });
                        if let Err(e) = r {
                            failed.push((s.name.clone(), title.clone(), e));
                        }
                    });
            }
        }
        // A broken panel closes, or it'd fail again every frame.
        for (name, title, e) in failed {
            if let Some(s) = self.scripts.iter().find(|s| s.name == name)
                && let Ok(panels) = s.lua.named_registry_value::<Table>(PANELS)
            {
                let _ = panels.set(title, mlua::Nil);
            }
            self.toast(format!("{name}: {e}"));
        }
    }
}

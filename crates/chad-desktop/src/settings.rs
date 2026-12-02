//! User preferences, persisted by eframe's storage (per user).

use std::collections::HashMap;
use std::sync::{Once, OnceLock};

use chad_media::{AudioSettings, Encoder, ScreenSettings};
use serde::{Deserialize, Serialize};

use crate::overlay::OverlaySettings;
use crate::platform::ptt::PttBind;
use crate::screen::Layout;
use crate::theme;

pub const KEY: &str = "settings";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub font_size: f32,
    pub notify: Notify,
    pub audio: AudioSettings,
    pub ptt: PttBind,
    /// Hold to talk to `whisper_to` only (D71); works in either input mode.
    pub whisper: Option<PttBind>,
    /// Hold to send a censor bleep instead of the mic.
    pub bleep: Option<PttBind>,
    /// Accounts the whisper key talks to, when they're in the call.
    pub whisper_to: Vec<String>,
    /// Voice volume per account, 0.0..=2.0.
    pub volumes: HashMap<String, f32>,
    /// Screen share audio volume per account, 0.0..=2.0.
    pub screen_volumes: HashMap<String, f32>,
    pub screen: ScreenSettings,
    /// The ScreenCast portal's token for the last thing shared, so it doesn't
    /// ask again.
    pub restore_token: Option<String>,
    /// Images, previews and avatars load by themselves; off, each waits for a click.
    pub load_media: bool,
    /// Images and previews in messages from people without an account; off,
    /// their links stay plain links.
    pub guest_media: bool,
    /// Away after this many idle minutes; 0 never.
    pub away_after: u32,
    /// Away by choice, on every network.
    pub away: bool,
    pub check_updates: bool,
    /// Download a newer build and offer to restart into it, where IrChad
    /// can replace itself (`update::blocker`, D76).
    pub auto_update: bool,
    /// Opening a channel splits the window instead of replacing the one on screen.
    pub panes: bool,
    /// Where a watched screen share goes.
    pub stage: Layout,
    /// Closing the window leaves IrChad in the tray (Windows).
    pub tray_on_close: bool,
    /// Start at sign-in (Windows).
    pub autostart: bool,
    /// Share the game we're playing as `chad/activity`: its Discord Rich
    /// Presence, or its executable seen running.
    pub share_activity: bool,
    /// Share what a media player is playing as `chad/activity`.
    pub share_music: bool,
    /// Show "Playing IrChad" in a running Discord.
    pub show_in_discord: bool,
    /// And which server and voice channel, with a button to join it.
    pub discord_details: bool,
    /// Media players whose songs `share_music` shares: MPRIS bus names (e.g.
    /// `spotify`) on Linux, app ids (e.g. `Spotify.exe`) on Windows.
    /// Opt-in per player, so a browser tab's title never leaks by surprise.
    pub music_players: Vec<String>,
    /// Say which player it's on: "Listening to X on Spotify".
    pub music_player_name: bool,
    /// The game overlay (D74).
    pub overlay: OverlaySettings,
    /// A network has been signed in to: the first-launch cards are over.
    pub welcomed: bool,
    /// No server bar while there's only one network.
    pub rail_single_hide: bool,
    /// Server bar folded away (Ctrl+B).
    pub rail_collapsed: bool,
    /// The call we were in when last saved, (network, channel): the next
    /// start offers to rejoin it.
    pub last_call: Option<(String, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            font_size: 14.0,
            notify: Notify::MentionsAndDms,
            audio: AudioSettings::default(),
            ptt: PttBind::default(),
            whisper: None,
            bleep: None,
            whisper_to: Vec::new(),
            volumes: HashMap::new(),
            screen_volumes: HashMap::new(),
            screen: ScreenSettings::default(),
            restore_token: None,
            load_media: true,
            guest_media: true,
            away_after: 10,
            away: false,
            check_updates: true,
            auto_update: true,
            panes: true,
            stage: Layout::default(),
            tray_on_close: true,
            autostart: false,
            share_activity: false,
            share_music: false,
            show_in_discord: true,
            discord_details: false,
            music_players: Vec::new(),
            music_player_name: false,
            overlay: OverlaySettings::default(),
            welcomed: false,
            rail_single_hide: true,
            rail_collapsed: false,
            last_call: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Notify {
    All,
    MentionsAndDms,
    Never,
}

/// egui's own looks, the Catppuccin flavors, and theme files (`theme.rs`).
/// The first three keep the names `ThemePreference` serializes to, so older
/// settings still load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    Dark,
    Light,
    System,
    Latte,
    Frappe,
    Macchiato,
    Mocha,
    /// `<data dir>/themes/<name>.toml`.
    Custom(String),
}

/// Label column width, shared by every settings grid so they line up.
pub const LABEL_W: f32 = 140.0;

impl Settings {
    pub fn apply(&self, ctx: &egui::Context) {
        theme::apply(ctx, &self.theme, self.font_size.clamp(10.0, 24.0) / 12.5);
    }

    /// One section's rows, all but [`Section::Voice`] (see `voice::settings`).
    /// Returns true when something changed.
    /// `players`: media players seen running, to choose which may share.
    pub fn ui(&mut self, ui: &mut egui::Ui, section: Section, players: &[String]) -> bool {
        let before = self.clone();
        let (mut dragging, mut released) = (false, false);
        egui::Grid::new("settings")
            .num_columns(2)
            .min_col_width(LABEL_W)
            .show(ui, |ui| match section {
                Section::Appearance => {
                    ui.label("Theme");
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.theme, Theme::Dark, "Dark");
                            ui.selectable_value(&mut self.theme, Theme::Light, "Light");
                            ui.selectable_value(&mut self.theme, Theme::System, "Match system");
                        });
                        ui.horizontal(|ui| {
                            ui.weak("Catppuccin");
                            ui.selectable_value(&mut self.theme, Theme::Latte, "Latte");
                            ui.selectable_value(&mut self.theme, Theme::Frappe, "Frappé");
                            ui.selectable_value(&mut self.theme, Theme::Macchiato, "Macchiato");
                            ui.selectable_value(&mut self.theme, Theme::Mocha, "Mocha");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.weak("Yours");
                            for name in theme::names(ui.ctx()) {
                                let value = Theme::Custom(name.clone());
                                ui.selectable_value(&mut self.theme, value, name);
                            }
                            if ui
                                .button("Themes folder")
                                .on_hover_text(
                                    "Theme files (.toml) go here; saving one shows it at once",
                                )
                                .clicked()
                            {
                                crate::platform::open_folder(theme::dir(ui.ctx()));
                            }
                            ui.hyperlink_to("Writing a theme", theme::DOCS);
                        });
                        if let Some(e) = theme::error(ui.ctx()) {
                            ui.colored_label(ui.visuals().error_fg_color, e);
                        }
                    });
                    ui.end_row();

                    let l = ui.label("Text size");
                    let r = ui
                        .add(
                            egui::Slider::new(&mut self.font_size, 10.0..=24.0)
                                .step_by(1.0)
                                .fixed_decimals(0),
                        )
                        .labelled_by(l.id);
                    // Resizing mid-drag moves the slider under the pointer and feeds back into it.
                    dragging = r.dragged();
                    released = r.drag_stopped();
                    ui.end_row();

                    ui.label("Layout");
                    ui.checkbox(
                        &mut self.panes,
                        "Open channels side by side (Ctrl+arrows move between them)",
                    );
                    ui.end_row();

                    ui.label("Server bar");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut self.rail_single_hide, "Hide it with only one network");
                        ui.checkbox(&mut self.rail_collapsed, "Collapsed (Ctrl+B)");
                    });
                    ui.end_row();
                }
                Section::Chat => {
                    ui.label("Notify me about");
                    ui.vertical(|ui| {
                        ui.radio_value(&mut self.notify, Notify::All, "Every message");
                        ui.radio_value(
                            &mut self.notify,
                            Notify::MentionsAndDms,
                            "Mentions and direct messages",
                        );
                        ui.radio_value(&mut self.notify, Notify::Never, "Nothing");
                    });
                    ui.end_row();

                    ui.label("Images");
                    ui.checkbox(
                        &mut self.load_media,
                        "Show images, link previews and avatars without a click",
                    );
                    ui.end_row();

                    ui.label("");
                    ui.checkbox(
                        &mut self.guest_media,
                        "Show images and link previews from guests (no account)",
                    );
                    ui.end_row();
                }
                Section::Screen => {
                    let hint = |ui: &mut egui::Ui, text: &str| {
                        ui.label(egui::RichText::new(text).small().weak());
                    };
                    ui.label("Encoder");
                    ui.vertical(|ui| {
                        let e = &mut self.screen.encoder;
                        ui.radio_value(e, Encoder::Auto, "Automatic");
                        hint(ui, "The best your graphics card can do.");
                        ui.radio_value(e, Encoder::Compatible, "Best compatibility (H.264)");
                        hint(ui, "Plays in every browser and is lighter for viewers.");
                        ui.radio_value(e, Encoder::Software, "Software");
                        hint(
                            ui,
                            "Uses the CPU. Try it if your share stutters or won't start.",
                        );
                        ui.add_space(4.0);
                        match hardware_encoder(ui.ctx()) {
                            Some(Some(hw)) => hint(ui, &format!("Graphics card encoder: {hw}")),
                            Some(None) => hint(
                                ui,
                                "No graphics card encoder found, so it's always the CPU.",
                            ),
                            None => hint(ui, "Looking for a graphics card encoder…"),
                        }
                    });
                    ui.end_row();

                    crate::screen::options(ui, &mut self.screen);
                }
                Section::General => {
                    let l = ui.label("Away");
                    ui.horizontal(|ui| {
                        ui.label("after");
                        ui.add(egui::DragValue::new(&mut self.away_after).range(0..=240))
                            .labelled_by(l.id);
                        ui.label("idle minutes (0: never)");
                    });
                    ui.end_row();

                    ui.label("Activity");
                    ui.checkbox(&mut self.share_activity, "Share what I'm playing")
                        .on_hover_text(
                            "Games Discord knows are spotted while they run, and games \
                             with Discord Rich Presence report details to IrChad. While \
                             Discord is running, those report to Discord instead.",
                        );
                    ui.end_row();

                    #[cfg(any(target_os = "linux", windows))]
                    {
                        ui.label("");
                        ui.checkbox(&mut self.show_in_discord, "Show IrChad in Discord")
                            .on_hover_text(
                                "While Discord is running, your Discord profile says \
                                 you're playing IrChad.",
                            );
                        ui.end_row();
                        if self.show_in_discord {
                            ui.label("");
                            ui.checkbox(&mut self.discord_details, "Say where")
                                .on_hover_text(
                                    "The server you're on and the voice channel you're in, \
                                     with a button to join the server.",
                                );
                            ui.end_row();
                        }
                        ui.label("");
                        ui.checkbox(&mut self.share_music, "Share what I'm listening to")
                            .on_hover_text(
                                "The song or video playing in the media players you pick \
                                 below, with how far in it is and, from Spotify and \
                                 browsers on Linux, a link to it.",
                            );
                        ui.end_row();
                        if self.share_music {
                            ui.label("");
                            ui.checkbox(&mut self.music_player_name, "Say which player")
                                .on_hover_text("\"Listening to Song by Artist on Spotify\"");
                            ui.end_row();
                            ui.label("");
                            ui.vertical(|ui| music_players(ui, &mut self.music_players, players));
                            ui.end_row();
                        }
                    }

                    ui.label("Updates");
                    ui.checkbox(&mut self.check_updates, "Tell me when a new version is out");
                    ui.end_row();
                    ui.label("");
                    let blocker = crate::update::blocker();
                    ui.add_enabled(
                        self.check_updates && blocker.is_none(),
                        egui::Checkbox::new(
                            &mut self.auto_update,
                            "Download it, then offer to restart into it",
                        ),
                    )
                    .on_disabled_hover_text(blocker.unwrap_or("Needs the option above."));
                    ui.end_row();
                }
                #[cfg(windows)]
                Section::Windows => {
                    ui.label("Closing");
                    ui.checkbox(
                        &mut self.tray_on_close,
                        "Keep running in the system tray after close",
                    );
                    ui.end_row();

                    ui.label("Startup");
                    ui.checkbox(&mut self.autostart, "Auto-start with Windows");
                    ui.end_row();
                }
                Section::Voice | Section::Overlay | Section::Blocked => {}
            });
        (*self != before && !dragging) || released
    }
}

/// [`chad_media::hardware_encoder`], probed off the UI thread on first use
/// (it can take a moment to wake the GPU). `None` until it's done.
fn hardware_encoder(ctx: &egui::Context) -> Option<Option<&'static str>> {
    static FOUND: OnceLock<Option<&'static str>> = OnceLock::new();
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = FOUND.set(chad_media::hardware_encoder());
            ctx.request_repaint();
        });
    });
    FOUND.get().copied()
}

/// The settings window's pages, in its side nav.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Appearance,
    Chat,
    Voice,
    Screen,
    Overlay,
    General,
    Blocked,
    #[cfg(windows)]
    Windows,
}

impl Section {
    pub const ALL: &[Section] = &[
        Section::Appearance,
        Section::Chat,
        Section::Voice,
        Section::Screen,
        Section::Overlay,
        Section::General,
        Section::Blocked,
        #[cfg(windows)]
        Section::Windows,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Section::Appearance => "Appearance",
            Section::Chat => "Chat",
            Section::Voice => "Voice",
            Section::Screen => "Screen Sharing",
            Section::Overlay => "Game Overlay",
            Section::General => "General",
            Section::Blocked => "Blocked Users",
            #[cfg(windows)]
            Section::Windows => "Windows",
        }
    }
}

/// A checkbox per media player, running or picked before: only those ticked share.
#[cfg(any(target_os = "linux", windows))]
fn music_players(ui: &mut egui::Ui, picked: &mut Vec<String>, seen: &[String]) {
    ui.weak("Share from these players only:");
    let mut all: Vec<String> = seen.iter().chain(picked.iter()).cloned().collect();
    all.sort();
    all.dedup();
    if all.is_empty() {
        ui.weak("No media players running. Start one to pick it here.");
    }
    for p in all {
        let mut on = picked.contains(&p);
        let label = if seen.contains(&p) {
            p.clone()
        } else {
            format!("{p} (not running)")
        };
        if ui.checkbox(&mut on, label).changed() {
            if on {
                picked.push(p);
            } else {
                picked.retain(|x| *x != p);
            }
        }
    }
}

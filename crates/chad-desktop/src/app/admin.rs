//! "Manage server…" (D110): a network's admins add and remove its custom
//! emoji, stickers and soundboard clips, and change the network's settings
//! in chadd.toml (D112).

use chad_core::{AdminAsset, AdminInfo, Registration, ServerSettings};

use super::*;

/// The window's pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AdminTab {
    Emoji,
    Stickers,
    Sounds,
    Config,
}

impl AdminTab {
    fn name(self) -> &'static str {
        match self {
            Self::Emoji => "Emoji",
            Self::Stickers => "Stickers",
            Self::Sounds => "Sounds",
            Self::Config => "Settings",
        }
    }

    fn kind(self) -> Option<AdminAsset> {
        match self {
            Self::Emoji => Some(AdminAsset::Emoji),
            Self::Stickers => Some(AdminAsset::Sticker),
            Self::Sounds => Some(AdminAsset::Sound),
            Self::Config => None,
        }
    }
}

/// A picked file, read off the UI thread: (its tab, stem, extension, bytes).
type PickedFile = (AdminTab, Result<(String, String, Vec<u8>), String>);

pub(super) struct AdminWindow {
    network: String,
    /// `None` until chadd says whether we're an admin.
    info: Option<Result<AdminInfo, String>>,
    tab: AdminTab,
    /// The file to upload and the name it goes up as, without the extension.
    picked: Option<(String, Blob)>,
    name: String,
    /// An upload or removal is on its way.
    busy: bool,
    error: Option<String>,
    /// The file whose remove button was clicked once: a second click removes it.
    confirm: Option<String>,
    files: (mpsc::Sender<PickedFile>, mpsc::Receiver<PickedFile>),
    config: ConfigEditor,
}

#[derive(Default)]
struct ConfigEditor {
    /// chadd.toml as the server has it, its ETag and the settings in it;
    /// `None` until it's loaded.
    loaded: Option<(String, String, ServerSettings)>,
    /// The settings as edited.
    edit: Option<ServerSettings>,
    loading: bool,
    saving: bool,
    /// "Save…" was clicked: asked once more, since chadd restarts.
    confirm: bool,
    error: Option<String>,
    /// Saved, so chadd is restarting.
    saved: bool,
}

impl AdminWindow {
    fn new(network: String) -> Self {
        Self {
            network,
            info: None,
            tab: AdminTab::Emoji,
            picked: None,
            name: String::new(),
            busy: false,
            error: None,
            confirm: None,
            files: mpsc::channel(),
            config: ConfigEditor::default(),
        }
    }

    fn switch(&mut self, tab: AdminTab) {
        if self.tab != tab {
            self.tab = tab;
            self.picked = None;
            self.name.clear();
            self.error = None;
            self.confirm = None;
        }
    }
}

/// Asks for a file of `tab`'s kind and reads it into `tx`.
fn pick(tx: mpsc::Sender<PickedFile>, ctx: egui::Context, tab: AdminTab, kind: AdminAsset) {
    let label = if kind == AdminAsset::Sound {
        "Sounds"
    } else {
        "Images"
    };
    let max = kind.max_bytes();
    let dialog = rfd::AsyncFileDialog::new().add_filter(label, kind.extensions());
    tokio::spawn(async move {
        let Some(f) = dialog.pick_file().await else {
            return;
        };
        let path = f.path().to_owned();
        tokio::task::spawn_blocking(move || {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let file_name = path.file_name().unwrap_or_default().to_string_lossy();
            let read = kind
                .extension(&file_name)
                .ok_or_else(|| "chadd doesn't take that kind of file here.".to_owned())
                .and_then(|ext| {
                    super::read_file(&path, max)
                        .map(|b| (stem, ext, b))
                        .map_err(|e| format!("Couldn't use that file: {e}"))
                });
            let _ = tx.send((tab, read));
            ctx.request_repaint();
        });
    });
}

impl App {
    /// Opens "Manage server…" for `network`, asking chadd who we are first.
    pub(super) fn open_admin(&mut self, network: String) {
        self.send(&network, NetCommand::Admin);
        self.send(&network, NetCommand::Emoji);
        self.send(&network, NetCommand::Sounds);
        self.admin = Some(AdminWindow::new(network));
    }

    pub(super) fn admin_window(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.admin else {
            return;
        };
        let Some(ni) = self.view.net(&w.network) else {
            self.admin = None;
            return;
        };
        while let Ok((tab, read)) = w.files.1.try_recv() {
            let Some(kind) = tab.kind().filter(|_| tab == w.tab) else {
                continue;
            };
            match read {
                Ok((stem, ext, bytes)) => {
                    w.name = kind.suggest(&stem);
                    w.picked = Some((ext, Blob(bytes.into())));
                    w.error = None;
                }
                Err(e) => w.error = Some(e),
            }
        }
        let net = &mut self.view.nets[ni];
        let mut out = Vec::new();
        let mut open = true;
        egui::Window::new(format!("Manage {}", net.info.name))
            .id(egui::Id::unique("admin-window"))
            .open(&mut open)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .default_size([520.0, 560.0])
            .collapsible(false)
            .show(ctx, |ui| {
                let edit_config = match &w.info {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking you're an admin…");
                        });
                        return;
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(e).color(ui.visuals().error_fg_color));
                        return;
                    }
                    Some(Ok(info)) => info.edit_config,
                };
                ui.horizontal(|ui| {
                    for tab in [
                        AdminTab::Emoji,
                        AdminTab::Stickers,
                        AdminTab::Sounds,
                        AdminTab::Config,
                    ] {
                        if tab == AdminTab::Config && !edit_config {
                            continue;
                        }
                        if ui
                            .add(egui::Button::selectable(w.tab == tab, tab.name()))
                            .clicked()
                        {
                            w.switch(tab);
                        }
                    }
                });
                ui.separator();
                match w.tab.kind() {
                    Some(kind) => assets_page(ui, w, kind, net, &mut out),
                    None => config_page(ui, &mut w.config, &mut out),
                }
            });
        if !open {
            self.admin = None;
        }
        let network = self.view.nets[ni].info.network.clone();
        for cmd in out {
            self.send(&network, cmd);
        }
    }

    /// `Event::Admin`, `AdminConfig`, `AdminConfigSaved` and `AdminChanged`.
    pub(super) fn admin_event(&mut self, event: Event) {
        let mine = |w: &AdminWindow, network: &str| w.network == network;
        match event {
            Event::Admin { network, result } => {
                if let Some(w) = self.admin.as_mut().filter(|w| mine(w, &network)) {
                    if result.as_ref().is_ok_and(|i| !i.edit_config) && w.tab == AdminTab::Config {
                        w.switch(AdminTab::Emoji);
                    }
                    w.info = Some(result);
                }
            }
            Event::AdminConfig { network, result } => {
                if let Some(w) = self.admin.as_mut().filter(|w| mine(w, &network)) {
                    let c = &mut w.config;
                    c.loading = false;
                    match result.and_then(|(text, etag)| {
                        let s = ServerSettings::parse(&text)
                            .map_err(|e| format!("chadd.toml doesn't parse: {e}"))?;
                        Ok((text, etag, s))
                    }) {
                        Ok(loaded) => {
                            c.edit = Some(loaded.2.clone());
                            c.loaded = Some(loaded);
                            c.error = None;
                        }
                        Err(e) => c.error = Some(e),
                    }
                }
            }
            Event::AdminConfigSaved { network, result } => {
                match self.admin.as_mut().filter(|w| mine(w, &network)) {
                    Some(w) => {
                        let c = &mut w.config;
                        c.saving = false;
                        match result {
                            Ok(()) => {
                                c.saved = true;
                                c.loaded = None;
                            }
                            Err(e) => c.error = Some(e),
                        }
                    }
                    None => match result {
                        Ok(()) => self.toast("Config saved. chadd is restarting.".into()),
                        Err(e) => self.toast(e),
                    },
                }
            }
            Event::AdminChanged {
                network,
                kind,
                file,
                deleted,
                result,
            } => {
                if result.is_ok() {
                    // Same name, new picture or clip: drop the copies we have.
                    if let Some(ni) = self.net_idx(&network) {
                        let net = &mut self.view.nets[ni];
                        let stem = file.rsplit_once('.').map_or(file.as_str(), |(s, _)| s);
                        for e in net.emoji.iter().filter(|e| e.name == stem) {
                            net.ui.media.forget(e.url.as_str());
                        }
                    }
                    if kind == AdminAsset::Sound {
                        self.clips.remove(&(network.clone(), file.clone()));
                    }
                }
                match (self.admin.as_mut().filter(|w| mine(w, &network)), result) {
                    (Some(w), result) => {
                        w.busy = false;
                        match result {
                            Ok(()) if !deleted => {
                                w.picked = None;
                                w.name.clear();
                                w.error = None;
                            }
                            Ok(()) => w.error = None,
                            Err(e) => w.error = Some(e),
                        }
                    }
                    (None, Err(e)) => self.toast(e),
                    (None, Ok(())) => {}
                }
            }
            _ => {}
        }
    }
}

/// The Emoji, Stickers or Sounds page: the add form, then what's there.
fn assets_page(
    ui: &mut egui::Ui,
    w: &mut AdminWindow,
    kind: AdminAsset,
    net: &mut chad_core::view::Net<NetUi, BufUi>,
    out: &mut Vec<NetCommand>,
) {
    ui.label(RichText::new(kind.hint()).weak());
    ui.add_space(4.0);
    if ui
        .add_enabled(
            !w.busy,
            egui::Button::new(format!("{} Choose a file…", icons::FILE)),
        )
        .clicked()
    {
        pick(w.files.0.clone(), ui.ctx().clone(), w.tab, kind);
    }
    if let Some((ext, bytes)) = &w.picked {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let l = ui.label("Name");
            ui.add_enabled(
                !w.busy,
                egui::TextEdit::singleline(&mut w.name).desired_width(220.0),
            )
            .labelled_by(l.id);
            ui.label(RichText::new(format!(".{ext}")).weak());
        });
        let file = format!("{}.{ext}", w.name);
        let valid = kind.file_ok(&file);
        let taken = match kind {
            AdminAsset::Sound => net.sounds.iter().any(|s| {
                s.file.rsplit_once('.').map(|(s, _)| s.to_ascii_lowercase())
                    == Some(w.name.to_ascii_lowercase())
            }),
            _ => net
                .emoji
                .iter()
                .any(|e| e.name == w.name && e.sticker == (kind == AdminAsset::Sticker)),
        };
        if !valid {
            ui.label(
                RichText::new("That name won't do; see the rules above.")
                    .small()
                    .color(ui.visuals().warn_fg_color),
            );
        } else if taken {
            ui.label(
                RichText::new("This replaces the one with that name.")
                    .small()
                    .weak(),
            );
        }
        let (go, cancel) = footer(ui, "Upload", valid && !w.busy, w.busy);
        if go {
            w.busy = true;
            w.error = None;
            out.push(NetCommand::AdminPut {
                kind,
                file,
                bytes: bytes.clone(),
            });
        } else if cancel {
            w.picked = None;
            w.name.clear();
        }
    }
    if let Some(e) = &w.error {
        ui.label(RichText::new(e).color(ui.visuals().error_fg_color));
    }
    ui.separator();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut any = false;
            if kind == AdminAsset::Sound {
                for s in &net.sounds {
                    any = true;
                    ui.horizontal(|ui| {
                        ui.label(&s.name);
                        ui.label(RichText::new(&s.file).small().weak());
                        remove_button(ui, w, kind, &s.file, out);
                    });
                }
            } else {
                let sticker = kind == AdminAsset::Sticker;
                for e in net.emoji.iter().filter(|e| e.sticker == sticker) {
                    any = true;
                    let file = e
                        .url
                        .path_segments()
                        .and_then(|mut s| s.next_back())
                        .unwrap_or_default()
                        .to_owned();
                    ui.horizontal(|ui| {
                        let side = if sticker { 48.0 } else { 28.0 };
                        let img = if sticker {
                            net.ui.media.sticker_image(ui, e, side)
                        } else {
                            net.ui.media.emoji_image(ui, e, side)
                        };
                        match img {
                            Some(img) => {
                                ui.add(img);
                            }
                            None => {
                                ui.add_sized([side, side], egui::Spinner::new());
                            }
                        }
                        ui.label(format!(":{}:", e.name));
                        remove_button(ui, w, kind, &file, out);
                    });
                }
            }
            if !any {
                ui.label(RichText::new("None yet.").weak());
            }
        });
}

/// A remove button that asks once more before removing `file`.
fn remove_button(
    ui: &mut egui::Ui,
    w: &mut AdminWindow,
    kind: AdminAsset,
    file: &str,
    out: &mut Vec<NetCommand>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if w.confirm.as_deref() == Some(file) {
            if ui.button("Keep").clicked() {
                w.confirm = None;
            }
            let remove = RichText::new("Remove").color(ui.visuals().error_fg_color);
            if ui.add_enabled(!w.busy, egui::Button::new(remove)).clicked() {
                w.busy = true;
                w.confirm = None;
                out.push(NetCommand::AdminDelete {
                    kind,
                    file: file.to_owned(),
                });
            }
        } else if ui
            .add_enabled(!w.busy, egui::Button::new(icons::TRASH))
            .tip(&format!("Remove {file}"))
            .clicked()
        {
            w.confirm = Some(file.to_owned());
        }
    });
}

/// The settings page: the parts of chadd.toml that don't need the server's
/// filesystem, as a form. Saving restarts chadd.
fn config_page(ui: &mut egui::Ui, c: &mut ConfigEditor, out: &mut Vec<NetCommand>) {
    if c.saved {
        ui.label("Saved. chadd is restarting and will be back in a few seconds.");
        ui.label(
            RichText::new("Voice, uploads and the rest sign in to it again by themselves. IRC isn't affected.")
                .weak(),
        );
        if ui.button("Load them again").clicked() {
            *c = ConfigEditor::default();
        }
        return;
    }
    if c.loaded.is_none() && !c.loading && c.error.is_none() {
        c.loading = true;
        out.push(NetCommand::AdminConfig);
    }
    let (Some((text, etag, server)), Some(s)) = (&c.loaded, &mut c.edit) else {
        if c.loading {
            ui.spinner();
        }
        if let Some(e) = &c.error {
            ui.label(RichText::new(e).color(ui.visuals().error_fg_color));
            if ui.button("Try again").clicked() {
                c.error = None;
            }
        }
        return;
    };
    let dirty = s != server;
    let mut reload = false;
    ui.add_enabled_ui(!c.saving, |ui| {
        egui::Grid::new("server-settings")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let label = ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(260.0))
                    .labelled_by(label.id);
                ui.end_row();

                let label = ui.label("Icon");
                ui.add(
                    egui::TextEdit::singleline(&mut s.icon)
                        .hint_text("https://…/icon.png")
                        .desired_width(260.0),
                )
                .labelled_by(label.id)
                .tip("The image's URL. Leave empty for none.");
                ui.end_row();

                let label = ui.label("Home channel");
                ui.add(
                    egui::TextEdit::singleline(&mut s.home)
                        .hint_text("#lobby")
                        .desired_width(260.0),
                )
                .labelled_by(label.id)
                .tip("Every chad is put in it. Leave empty for none.");
                ui.end_row();

                ui.label("Sign-ups");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut s.registration, Registration::Open, "Open");
                    ui.radio_value(&mut s.registration, Registration::Closed, "Closed");
                });
                ui.end_row();

                ui.label("");
                ui.checkbox(&mut s.guests, "Offer \"Continue as guest\"")
                    .tip("Only works when ergo lets people in without an account.");
                ui.end_row();

                ui.label("");
                ui.checkbox(&mut s.discord_games, "Name the games people play")
                    .tip("Downloads Discord's list of games daily. It's an undocumented endpoint that may go away.");
                ui.end_row();

                ui.label("Upload limit");
                match &mut s.upload_max_bytes {
                    Some(bytes) => {
                        let mut mib = *bytes >> 20;
                        let drag = egui::DragValue::new(&mut mib)
                            .range(1..=10_240)
                            .suffix(" MiB");
                        if ui.add(drag).changed() {
                            *bytes = mib << 20;
                        }
                    }
                    None => {
                        ui.label(RichText::new("Uploads are off. They're turned on on the server.").weak());
                    }
                }
                ui.end_row();
            });
    });
    ui.add_space(8.0);
    if let Some(e) = &c.error {
        ui.label(RichText::new(e).color(ui.visuals().error_fg_color));
    }
    ui.horizontal(|ui| {
        if c.confirm {
            ui.label("Saving restarts chadd. Go ahead?");
            let sel = ui.visuals().selection;
            let go = egui::Button::new(RichText::new("Save and restart").color(sel.stroke.color))
                .fill(sel.bg_fill);
            if ui.add(go).clicked() {
                c.confirm = false;
                match s.apply(text) {
                    Ok(text) => {
                        c.saving = true;
                        c.error = None;
                        out.push(NetCommand::AdminSetConfig {
                            text,
                            etag: etag.clone(),
                        });
                    }
                    Err(e) => c.error = Some(e),
                }
            }
            if ui.button("Cancel").clicked() {
                c.confirm = false;
            }
            return;
        }
        if ui
            .add_enabled(dirty && !c.saving, egui::Button::new("Save…"))
            .clicked()
        {
            c.confirm = true;
        }
        if ui
            .add_enabled(dirty && !c.saving, egui::Button::new("Discard changes"))
            .clicked()
        {
            *s = server.clone();
            c.error = None;
        }
        // Someone else saved meanwhile: with no edits to lose, fetch theirs.
        if ui
            .add_enabled(!dirty && !c.saving, egui::Button::new("Reload"))
            .tip("Load the settings from the server again")
            .clicked()
        {
            reload = true;
        }
        if c.saving {
            ui.spinner();
        }
    });
    ui.add_space(4.0);
    ui.label(RichText::new("Everything else in chadd.toml is changed on the server.").weak());
    if reload {
        *c = ConfigEditor::default();
    }
}

/// Screenshots: a network we're admin of, with the window open on `tab`.
#[cfg(all(test, target_os = "linux"))]
impl App {
    pub(crate) fn shot_admin(&mut self, ctx: &egui::Context, tab: &str) {
        let network = "https://chat.localhost:8443".to_owned();
        self.settings.welcomed = true;
        self.handle(
            Event::Network(chad_core::NetworkInfo {
                network: network.clone(),
                name: "Chad Dev Network".into(),
                icon: None,
                nick: "alice".into(),
                state: ConnState::Connected,
                guest: false,
                discord: false,
                oper: false,
                uploads: None,
                gifs: None,
                games: false,
                meetings: false,
                emoji: true,
                admin: true,
                receipts: false,
                lag_ms: None,
            }),
            ctx,
        );
        let url = |f: &str| Url::parse(&format!("{network}/emoji/{f}")).unwrap();
        let emoji = |name: &str, sticker| chad_core::CustomEmoji {
            name: name.into(),
            url: url(&format!(
                "{}{name}.png",
                if sticker { "stickers/" } else { "" }
            )),
            sticker,
        };
        self.handle(
            Event::Emoji {
                network: network.clone(),
                emoji: vec![
                    emoji("chad", false),
                    emoji("party_parrot", false),
                    emoji("wave", true),
                ],
            },
            ctx,
        );
        self.handle(
            Event::Sounds {
                network: network.clone(),
                result: Ok(vec![chad_core::Sound {
                    name: "Air horn".into(),
                    file: "Air_horn.wav".into(),
                }]),
            },
            ctx,
        );
        self.open_admin(network.clone());
        self.admin_event(Event::Admin {
            network: network.clone(),
            result: Ok(AdminInfo { edit_config: true }),
        });
        let w = self.admin.as_mut().unwrap();
        match tab {
            "sounds" => w.switch(AdminTab::Sounds),
            "config" => {
                w.switch(AdminTab::Config);
                let text = "name = \"Chad Dev Network\"\nhome = \"#general\"\n\n[uploads]\ndir = \"/srv/uploads\"\n\n[admin]\naccounts = [\"alice\"]\nedit_config = true\n";
                let s = ServerSettings::parse(text).unwrap();
                w.config.edit = Some(ServerSettings {
                    name: "Chad Test Network".into(),
                    guests: true,
                    ..s.clone()
                });
                w.config.loaded = Some((text.into(), "\"tag\"".into(), s));
                w.config.confirm = true;
            }
            _ => {
                w.picked = Some(("gif".into(), Blob(Vec::new().into())));
                w.name = "Party Parrot".into();
            }
        }
    }
}

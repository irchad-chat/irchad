//! How the app looks: the built-in themes, and theme files people write for
//! themselves in `<data dir>/themes/<name>.toml` (`site/src/pages/docs/themes.md`).
//!
//! Every built-in theme is a [`Look`] too, so one path styles them all. Each
//! apply starts from egui's stock style, so nothing from the last theme stays.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use egui::style::WidgetVisuals;
use egui::{
    Color32, Context, CornerRadius, FontData, FontFamily, Id, Style, ThemePreference, Visuals,
};
use serde::{Deserialize, Deserializer, de::Error as _};

use crate::settings::Theme;
use crate::{catppuccin, icons};

pub const DOCS: &str = "https://irchad.chat/docs/themes";
const MAX_FILE: u64 = 1 << 20;
const MAX_FONT: u64 = 64 << 20;
const MAX_THEMES: usize = 200;

macro_rules! palette {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        /// Colors a theme sets; the ones it leaves out come from its base.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        pub struct Palette {
            $($(#[$doc])* #[serde(deserialize_with = "hex")] pub $name: Option<Color32>,)*
        }

        impl Palette {
            pub const EMPTY: Palette = Palette { $($name: None,)* };

            /// `self`, with what it leaves out taken from `base`.
            fn or(self, base: Palette) -> Palette {
                Palette { $($name: self.$name.or(base.$name),)* }
            }
        }
    };
}

palette! {
    /// Text and icons.
    text,
    /// Windows and panels.
    background,
    /// Buttons and other widgets at rest.
    widget,
    hover,
    pressed,
    /// Faint stripes: hovered messages, alternating rows.
    faint,
    /// Outlines of widgets and windows.
    border,
    /// Text boxes and other sunken areas.
    extreme,
    /// Code spans and blocks.
    code,
    link,
    warn,
    error,
    /// Selected text and items (dimmed to sit behind text).
    selection,
    /// The selected server, link previews.
    accent,
    /// Text on accent, danger and unread fills.
    on_accent,
    /// Leave and disconnect buttons, poor connections.
    danger,
    /// Mention badges and the "New messages" line.
    unread,
    /// Messages that mention you.
    mention,
    online,
    away,
    /// The ring around someone talking in voice.
    speaking,
    whisper,
}

/// The colors egui's [`Visuals`] have no slot for, resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub accent: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub unread: Color32,
    pub mention: Color32,
    pub online: Color32,
    pub away: Color32,
    pub speaking: Color32,
    pub whisper: Color32,
}

impl Default for Colors {
    fn default() -> Self {
        let green = Color32::from_rgb(35, 165, 90);
        Self {
            accent: Color32::from_rgb(88, 101, 242),
            on_accent: Color32::WHITE,
            danger: Color32::from_rgb(218, 55, 60),
            unread: Color32::from_rgb(237, 66, 69),
            mention: Color32::from_rgb(250, 166, 26),
            online: green,
            away: Color32::from_rgb(240, 178, 50),
            speaking: green,
            whisper: Color32::from_rgb(160, 130, 235),
        }
    }
}

/// The current theme's [`Colors`].
pub fn colors(ctx: &Context) -> Colors {
    ctx.data(|d| d.get_temp(Id::unique("theme-colors")))
        .unwrap_or_default()
}

fn hex<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Color32>, D::Error> {
    let s = String::deserialize(d)?;
    Color32::from_hex(&s).map(Some).map_err(|_| {
        D::Error::custom(format!(
            "{s:?} isn't a color: write \"#rrggbb\" or \"#rrggbbaa\""
        ))
    })
}

fn widgets(v: &mut Visuals) -> [&mut WidgetVisuals; 5] {
    let w = &mut v.widgets;
    [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ]
}

fn fill(w: &mut WidgetVisuals, c: Color32) {
    w.bg_fill = c;
    w.weak_bg_fill = c;
}

impl Palette {
    /// Puts the colors that have a place in egui's visuals there.
    fn apply(&self, v: &mut Visuals) {
        if let Some(c) = self.text {
            for w in widgets(v) {
                w.fg_stroke.color = c;
            }
            v.selection.stroke.color = c;
        }
        if let Some(c) = self.background {
            v.window_fill = c;
            v.panel_fill = c;
            fill(&mut v.widgets.noninteractive, c);
        }
        if let Some(c) = self.widget {
            fill(&mut v.widgets.inactive, c);
            fill(&mut v.widgets.open, c);
        }
        if let Some(c) = self.hover {
            fill(&mut v.widgets.hovered, c);
        }
        if let Some(c) = self.pressed {
            fill(&mut v.widgets.active, c);
        }
        if let Some(c) = self.border {
            for w in widgets(v) {
                w.bg_stroke.color = c;
            }
            v.window_stroke.color = c;
        }
        if let Some(c) = self.selection {
            v.selection.bg_fill = c.linear_multiply(if v.dark_mode { 0.2 } else { 0.4 });
        }
        let slots = [
            (self.faint, &mut v.faint_bg_color),
            (self.extreme, &mut v.extreme_bg_color),
            (self.code, &mut v.code_bg_color),
            (self.link, &mut v.hyperlink_color),
            (self.warn, &mut v.warn_fg_color),
            (self.error, &mut v.error_fg_color),
        ];
        for (c, slot) in slots {
            if let Some(c) = c {
                *slot = c;
            }
        }
    }

    fn colors(&self) -> Colors {
        let d = Colors::default();
        Colors {
            accent: self.accent.unwrap_or(d.accent),
            on_accent: self.on_accent.unwrap_or(d.on_accent),
            danger: self.danger.unwrap_or(d.danger),
            unread: self.unread.unwrap_or(d.unread),
            mention: self.mention.unwrap_or(d.mention),
            online: self.online.unwrap_or(d.online),
            away: self.away.unwrap_or(d.away),
            speaking: self.speaking.unwrap_or(d.speaking),
            whisper: self.whisper.unwrap_or(d.whisper),
        }
    }
}

/// What a theme file builds on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Base {
    #[default]
    Dark,
    Light,
    Latte,
    Frappe,
    Macchiato,
    Mocha,
}

impl Base {
    fn theme(self) -> egui::Theme {
        match self {
            Base::Light | Base::Latte => egui::Theme::Light,
            _ => egui::Theme::Dark,
        }
    }

    fn palette(self) -> Palette {
        match self {
            Base::Dark | Base::Light => Palette::default(),
            Base::Latte => catppuccin::LATTE,
            Base::Frappe => catppuccin::FRAPPE,
            Base::Macchiato => catppuccin::MACCHIATO,
            Base::Mocha => catppuccin::MOCHA,
        }
    }
}

/// A theme file.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    pub base: Base,
    pub colors: Palette,
    /// Corner radius of widgets, windows and menus, in points.
    pub rounding: Option<f32>,
    /// Times egui's spacing between and inside widgets.
    pub spacing: Option<f32>,
    /// Outline width of widgets and windows, in points.
    pub border_width: Option<f32>,
    /// Font files; relative paths are from the themes folder, `~/` is home.
    pub font: Option<PathBuf>,
    pub bold_font: Option<PathBuf>,
    pub mono_font: Option<PathBuf>,
    /// Merged into egui's whole `Style` last. Its names are egui's own, so
    /// it can break when egui updates.
    pub egui: Option<toml::Table>,
}

impl Look {
    fn of(theme: &Theme, dir: &Path) -> Result<Look, String> {
        let base = match theme {
            Theme::Dark | Theme::System => Base::Dark,
            Theme::Light => Base::Light,
            Theme::Latte => Base::Latte,
            Theme::Frappe => Base::Frappe,
            Theme::Macchiato => Base::Macchiato,
            Theme::Mocha => Base::Mocha,
            Theme::Custom(name) => return load(dir, name),
        };
        Ok(Look {
            base,
            ..Look::default()
        })
    }

    /// The knobs that aren't colors.
    fn shape(&self, s: &mut Style) {
        let finite = |x: Option<f32>| x.filter(|x| x.is_finite());
        if let Some(r) = finite(self.rounding) {
            let r = CornerRadius::same(r.clamp(0.0, 32.0) as u8);
            for w in widgets(&mut s.visuals) {
                w.corner_radius = r;
            }
            s.visuals.window_corner_radius = r;
            s.visuals.menu_corner_radius = r;
        }
        if let Some(w) = finite(self.border_width) {
            let w = w.clamp(0.0, 4.0);
            for x in widgets(&mut s.visuals) {
                x.bg_stroke.width = w;
            }
            s.visuals.window_stroke.width = w;
        }
        if let Some(k) = finite(self.spacing) {
            let k = k.clamp(0.25, 3.0);
            s.spacing.item_spacing *= k;
            s.spacing.button_padding *= k;
            s.spacing.indent *= k;
        }
    }
}

/// A file stem from the themes folder, not a path out of it.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\'])
}

fn load(dir: &Path, name: &str) -> Result<Look, String> {
    let file = format!("{name}.toml");
    if !valid_name(name) {
        return Err(format!("{name:?} isn't a theme name"));
    }
    let mut text = String::new();
    std::fs::File::open(dir.join(&file))
        .and_then(|f| f.take(MAX_FILE + 1).read_to_string(&mut text))
        .map_err(|e| format!("{file}: {e}"))?;
    if text.len() as u64 > MAX_FILE {
        return Err(format!("{file}: bigger than 1 MiB"));
    }
    toml::from_str(&text).map_err(|e| format!("{file}: {e}"))
}

/// Puts `theme` on every style, with text `text_scale` times egui's size.
/// What went wrong shows in the theme settings ([`error`]).
pub fn apply(ctx: &Context, theme: &Theme, text_scale: f32) {
    let dir = dir(ctx);
    let mut errors = Vec::new();
    let look = Look::of(theme, &dir).unwrap_or_else(|e| {
        errors.push(e);
        Look::default()
    });
    let palette = look.colors.or(look.base.palette());
    let target = look.base.theme();
    for (t, visuals) in [
        (egui::Theme::Dark, Visuals::dark()),
        (egui::Theme::Light, Visuals::light()),
    ] {
        let mut style = Style {
            visuals,
            ..Style::default()
        };
        for font in style.text_styles.values_mut() {
            font.size *= text_scale;
        }
        if t == target {
            palette.apply(&mut style.visuals);
            look.shape(&mut style);
            if let Some(table) = &look.egui
                && let Err(e) = raw(&mut style, table)
            {
                errors.push(e);
            }
        }
        ctx.set_style_of(t, style);
    }
    ctx.set_theme(match theme {
        Theme::System => ThemePreference::System,
        _ => target.into(),
    });
    fonts(ctx, &look, &dir, &mut errors);
    ctx.data_mut(|d| {
        d.insert_temp(Id::unique("theme-colors"), palette.colors());
        d.insert_temp(Id::unique("theme-error"), errors.join("\n"));
    });
}

/// `[egui]`, merged into what serde makes of `style`.
fn raw(style: &mut Style, table: &toml::Table) -> Result<(), String> {
    fn merge(base: &mut serde_json::Value, patch: serde_json::Value) {
        match (base, patch) {
            (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
                for (k, v) in p {
                    merge(b.entry(k).or_insert(serde_json::Value::Null), v);
                }
            }
            (b, p) => *b = p,
        }
    }
    let e = |e: serde_json::Error| format!("[egui]: {e}");
    let mut v = serde_json::to_value(&*style).map_err(e)?;
    merge(&mut v, serde_json::to_value(table).map_err(e)?);
    // Non-finite floats come through as null, and fail here.
    *style = serde_json::from_value(v).map_err(e)?;
    Ok(())
}

fn resolve(dir: &Path, p: &Path) -> PathBuf {
    match (p.strip_prefix("~"), std::env::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => dir.join(p),
    }
}

fn read_font(p: &Path) -> Result<FontData, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(p)
        .and_then(|f| f.take(MAX_FONT + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{}: {e}", p.display()))?;
    if bytes.len() as u64 > MAX_FONT {
        return Err(format!("{}: bigger than 64 MiB", p.display()));
    }
    // TrueType, OpenType, Apple TrueType, collections. egui skips a font it
    // can't parse, but this says why.
    if !matches!(
        bytes.get(..4),
        Some(b"\0\x01\0\0" | b"OTTO" | b"true" | b"ttcf")
    ) {
        return Err(format!("{}: not a TrueType or OpenType font", p.display()));
    }
    Ok(FontData::from_owned(bytes))
}

type FontKey = Vec<Option<(PathBuf, Option<SystemTime>)>>;

/// The theme's fonts ahead of the built-in ones. Only reads them when a path
/// or file changed, since this runs on every settings change.
fn fonts(ctx: &Context, look: &Look, dir: &Path, errors: &mut Vec<String>) {
    let paths = [&look.font, &look.bold_font, &look.mono_font]
        .map(|p| p.as_deref().map(|p| resolve(dir, p)));
    let key: FontKey = paths
        .iter()
        .map(|p| {
            let p = p.as_ref()?;
            Some((
                p.clone(),
                std::fs::metadata(p).and_then(|m| m.modified()).ok(),
            ))
        })
        .collect();
    let id = Id::unique("theme-fonts");
    if let Some((last, errs)) = ctx.data(|d| d.get_temp::<(FontKey, Vec<String>)>(id))
        && last == key
    {
        errors.extend(errs);
        return;
    }
    let mut defs = icons::fonts();
    let mut errs = Vec::new();
    let [font, bold, mono] = paths.map(|p| match p.as_deref().map(read_font) {
        Some(Ok(data)) => Some(Arc::new(data)),
        Some(Err(e)) => {
            errs.push(e);
            None
        }
        None => None,
    });
    let mut first = |family: FontFamily, name: &str, data: Arc<FontData>| {
        defs.font_data.insert(name.into(), data);
        defs.families
            .entry(family)
            .or_default()
            .insert(0, name.into());
    };
    let bold_family = FontFamily::Name(icons::BOLD.into());
    if let Some(f) = &font {
        first(FontFamily::Proportional, "theme", f.clone());
    }
    // A bold face if there is one, else the regular one, so headers match.
    if let Some(f) = bold.or(font) {
        first(bold_family, "theme-bold", f);
    }
    if let Some(f) = mono {
        first(FontFamily::Monospace, "theme-mono", f);
    }
    ctx.set_fonts(defs);
    errors.extend(errs.iter().cloned());
    ctx.data_mut(|d| d.insert_temp(id, (key, errs)));
}

/// The themes folder, set by [`watch`].
pub fn dir(ctx: &Context) -> PathBuf {
    ctx.data(|d| d.get_temp(Id::unique("theme-dir")))
        .unwrap_or_default()
}

/// What went wrong applying the theme, if anything.
pub fn error(ctx: &Context) -> Option<String> {
    ctx.data(|d| d.get_temp::<String>(Id::unique("theme-error")))
        .filter(|e| !e.is_empty())
}

/// The theme files in the folder, by name.
pub fn names(ctx: &Context) -> Vec<String> {
    ctx.data(|d| d.get_temp(Id::unique("theme-names")))
        .unwrap_or_default()
}

/// A theme file was added, changed or removed since the last call.
pub fn reloaded(ctx: &Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(Id::unique("theme-reloaded")))
        .unwrap_or(false)
}

type Scan = Vec<(String, Option<SystemTime>, u64)>;

fn scan(dir: &Path) -> Scan {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Scan = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()? != "toml" {
                return None;
            }
            let name = path.file_stem()?.to_str()?.to_owned();
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            valid_name(&name).then(|| (name, meta.modified().ok(), meta.len()))
        })
        .take(MAX_THEMES)
        .collect();
    found.sort();
    found
}

/// Uses `dir` as the themes folder and looks at it every second, so saving a
/// theme file shows at once.
// shortcut: polls mtimes once a second; a notify/inotify watch would be instant and idle.
pub fn watch(ctx: &Context, dir: PathBuf) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("theme-dir"), dir.clone()));
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("themes".into())
        .spawn(move || {
            let _ = std::fs::create_dir_all(&dir);
            let mut last = None;
            loop {
                let now = scan(&dir);
                if last.as_ref() != Some(&now) {
                    let names: Vec<String> = now.iter().map(|(n, ..)| n.clone()).collect();
                    ctx.data_mut(|d| {
                        d.insert_temp(Id::unique("theme-names"), names);
                        d.insert_temp(Id::unique("theme-reloaded"), true);
                    });
                    ctx.request_repaint();
                    last = Some(now);
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("no theme watcher: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_theme() {
        let look: Look = toml::from_str(
            r##"
            base = "mocha"
            rounding = 2
            colors = { accent = "#ff79c6", mention = "#ffb86c30" }
            [egui.spacing]
            item_spacing = { x = 3, y = 5 }
            "##,
        )
        .unwrap();
        assert_eq!(look.base, Base::Mocha);
        assert_eq!(
            look.colors.accent,
            Some(Color32::from_rgb(0xff, 0x79, 0xc6))
        );
        let p = look.colors.or(look.base.palette());
        assert_eq!(p.text, catppuccin::MOCHA.text);
        assert_eq!(p.colors().accent, Color32::from_rgb(0xff, 0x79, 0xc6));
        assert_eq!(p.colors().away, Colors::default().away);

        let mut style = Style::default();
        raw(&mut style, look.egui.as_ref().unwrap()).unwrap();
        assert_eq!(style.spacing.item_spacing, egui::vec2(3.0, 5.0));
        // The rest survives the round trip.
        assert_eq!(
            style.spacing.button_padding,
            Style::default().spacing.button_padding
        );
        assert_eq!(style.text_styles, Style::default().text_styles);
    }

    /// The `[egui]` example in site/src/pages/docs/themes.md.
    #[test]
    fn docs_example() {
        let table: toml::Table = toml::from_str(
            r#"
            [spacing]
            scroll = { bar_width = 4, floating = true }
            [visuals]
            window_shadow = { offset = [0, 0], blur = 0, spread = 0, color = [0, 0, 0, 0] }
            striped = true
            "#,
        )
        .unwrap();
        let mut s = Style::default();
        raw(&mut s, &table).unwrap();
        assert_eq!(s.spacing.scroll.bar_width, 4.0);
        assert!(s.visuals.striped);
        assert_eq!(s.visuals.window_shadow.color, Color32::TRANSPARENT);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(toml::from_str::<Look>("colour = {}").is_err());
        assert!(toml::from_str::<Look>("colors = { text = \"red\" }").is_err());
        assert!(toml::from_str::<Look>("base = \"system\"").is_err());
        let table: toml::Table = toml::from_str("[spacing]\nindent = nan").unwrap();
        assert!(raw(&mut Style::default(), &table).is_err());
        // Clamped, never NaN.
        let look: Look =
            toml::from_str("rounding = nan\nspacing = 100\nborder_width = -1").unwrap();
        let mut s = Style::default();
        look.shape(&mut s);
        assert_eq!(s.spacing.indent, Style::default().spacing.indent * 3.0);
        assert_eq!(s.visuals.widgets.inactive.bg_stroke.width, 0.0);
        assert!(!valid_name("../x") && !valid_name(".hidden") && valid_name("dracula"));
    }
}

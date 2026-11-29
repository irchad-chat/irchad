//! Catppuccin flavors as theme palettes.
//!
//! Adapted from <https://github.com/catppuccin/egui> (MIT, © 2023 Catppuccin),
//! which only supports egui up to 0.33. Only the colors the visuals use are
//! kept, under the names of what they color: rosewater links, maroon errors,
//! peach warnings, blue selection, overlay1 borders, surface0 widgets and
//! faint stripes, surface1 pressed, surface2 hovered, base background,
//! mantle code, crust sunken areas.

use egui::Color32;

use crate::theme::Palette;

const fn c(r: u8, g: u8, b: u8) -> Option<Color32> {
    Some(Color32::from_rgb(r, g, b))
}

pub const LATTE: Palette = Palette {
    link: c(220, 138, 120),
    error: c(230, 69, 83),
    warn: c(254, 100, 11),
    selection: c(30, 102, 245),
    text: c(76, 79, 105),
    border: c(140, 143, 161),
    hover: c(172, 176, 190),
    pressed: c(188, 192, 204),
    widget: c(204, 208, 218),
    faint: c(204, 208, 218),
    background: c(239, 241, 245),
    code: c(230, 233, 239),
    extreme: c(220, 224, 232),
    ..Palette::EMPTY
};

pub const FRAPPE: Palette = Palette {
    link: c(242, 213, 207),
    error: c(234, 153, 156),
    warn: c(239, 159, 118),
    selection: c(140, 170, 238),
    text: c(198, 208, 245),
    border: c(131, 139, 167),
    hover: c(98, 104, 128),
    pressed: c(81, 87, 109),
    widget: c(65, 69, 89),
    faint: c(65, 69, 89),
    background: c(48, 52, 70),
    code: c(41, 44, 60),
    extreme: c(35, 38, 52),
    ..Palette::EMPTY
};

pub const MACCHIATO: Palette = Palette {
    link: c(244, 219, 214),
    error: c(238, 153, 160),
    warn: c(245, 169, 127),
    selection: c(138, 173, 244),
    text: c(202, 211, 245),
    border: c(128, 135, 162),
    hover: c(91, 96, 120),
    pressed: c(73, 77, 100),
    widget: c(54, 58, 79),
    faint: c(54, 58, 79),
    background: c(36, 39, 58),
    code: c(30, 32, 48),
    extreme: c(24, 25, 38),
    ..Palette::EMPTY
};

pub const MOCHA: Palette = Palette {
    link: c(245, 224, 220),
    error: c(235, 160, 172),
    warn: c(250, 179, 135),
    selection: c(137, 180, 250),
    text: c(205, 214, 244),
    border: c(127, 132, 156),
    hover: c(88, 91, 112),
    pressed: c(69, 71, 90),
    widget: c(49, 50, 68),
    faint: c(49, 50, 68),
    background: c(30, 30, 46),
    code: c(24, 24, 37),
    extreme: c(17, 17, 27),
    ..Palette::EMPTY
};

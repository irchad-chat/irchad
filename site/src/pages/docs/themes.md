---
layout: ../../layouts/Docs.astro
title: Themes
description: "Write your own IrChad theme: colors, corners, spacing and fonts in a small text file, applied as soon as you save it."
order: 5.5
---

Besides the built-in looks, the desktop app can use themes you write yourself. A theme is a small text file. You pick the colors, how round the corners are, how roomy things look, and the fonts. Only your app changes, and nobody else in the chat sees your theme.

## Making one

1. Open **Settings → Appearance** and click **Themes folder**.
2. In that folder, make a file whose name ends in `.toml`, like `pink.toml`. The part before `.toml` is the theme's name.
3. The name appears next to **Yours** under **Theme**. Click it.

Every time you save the file, IrChad applies it again within a second, so you can keep it open in an editor and watch your changes. If something in the file is wrong, the settings show the line and what's wrong with it, and the app uses the plain dark look until you fix it.

Where the folder is:

| System | Folder |
|---|---|
| Linux | `~/.local/share/irchad/themes` |
| Linux, Flatpak | `~/.var/app/party.gentoo.IrChad/data/irchad/themes` |
| Windows | `%APPDATA%\IrChad\data\themes` |

## An example

```toml
# Start from one of the built-in looks, then change what you like.
base = "mocha"

rounding = 2        # corner radius in points, 0 to 32
spacing = 1.2       # 1 is normal; 0.25 to 3
border_width = 1    # outline width in points, 0 to 4

font = "Inter-Regular.ttf"          # next to this file, or "~/fonts/…"
bold_font = "Inter-Bold.ttf"
mono_font = "~/.local/share/fonts/IosevkaTerm-Regular.ttf"

[colors]
accent = "#ff79c6"
text = "#f8f8f2"
background = "#282a36"
widget = "#44475a"
mention = "#ffb86c"
```

Everything is optional. An empty file is the plain dark look.

## Settings

| Setting | What it does |
|---|---|
| `base` | The look to start from: `dark`, `light`, `latte`, `frappe`, `macchiato` or `mocha`. `light` and `latte` are light themes, and the rest are dark. |
| `rounding` | How round corners are on buttons, windows and menus, in points. |
| `spacing` | Multiplies the space between and inside buttons and rows. `1.5` is roomier, and `0.8` is tighter. |
| `border_width` | How thick outlines are around buttons and windows. `0` means no outlines. |
| `font` | A `.ttf` or `.otf` file for all text. Characters it doesn't have, like emoji, still come from the built-in fonts. |
| `bold_font` | The bold face, used for names and headers. Without it, `font` is used for those too. |
| `mono_font` | The font for code. |

Font paths are relative to the themes folder. Start one with `~/` for your home folder. The Flatpak can only read files in its own folders, so put the fonts in the themes folder.

## Colors

Write colors as `"#rrggbb"`. Add two more digits, as in `"#rrggbbaa"`, to make one see-through. Any color you leave out comes from `base`.

| Color | Where it shows |
|---|---|
| `text` | Text and icons |
| `background` | Windows and panels |
| `widget` | Buttons and other controls |
| `hover` | A control under the mouse |
| `pressed` | A control being clicked |
| `faint` | The stripe behind a message under the mouse |
| `border` | Outlines of controls and windows |
| `extreme` | Text boxes and other sunken areas |
| `code` | Behind code |
| `link` | Links |
| `warn` | Warnings |
| `error` | Errors |
| `selection` | Selected text and items, dimmed so text stays readable |
| `accent` | The selected network in the server bar, and the edge of link previews |
| `on_accent` | Text on a colored button or badge |
| `danger` | Leave and disconnect buttons, and a poor connection |
| `unread` | Mention counts and the "New messages" line |
| `mention` | Messages that mention you (its stripe and a faint background) |
| `online` | Online dots, and a good voice connection |
| `away` | Away dots |
| `speaking` | The ring around someone talking in voice, and your mic meter |
| `whisper` | The ring and label for whispers |

## For tinkerers: anything egui can do

IrChad draws its window with [egui](https://github.com/emilk/egui). An `[egui]` section in a theme is merged into egui's own style settings, after everything above. This lets you change things the settings above don't cover, using egui's names:

```toml
[egui.spacing]
scroll = { bar_width = 4, floating = true }

[egui.visuals]
window_shadow = { offset = [0, 0], blur = 0, spread = 0, color = [0, 0, 0, 0] }
striped = true
```

To see every name, look at egui's [`Style`](https://docs.rs/egui/latest/egui/style/struct.Style.html). These names belong to egui and can change when IrChad updates to a newer egui, so a theme that uses them may stop working after an update. IrChad ignores names egui doesn't know, and a wrong value shows as an error.

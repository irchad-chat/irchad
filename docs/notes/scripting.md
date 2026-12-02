# Scripting spike (D117)

User scripts in Luau, HexChat-style: the user drops a `.lua` file in `<data dir>/scripts/` and types `/script load <name>`.
Nothing is ever downloaded or loaded automatically. Desktop only for now; the web client never gets scripts.

## What the spike built

- `chad_core::script` (cargo feature `scripting`, off by default, so `chad-web` never links Luau).
  - One `mlua::Lua` per script, so unloading is just dropping it.
  - Each call into a script gets 250 ms (Luau interrupt callback) and each state a 64 MB heap. Errors, including those two, are reported as `<script>: <error>` and the app carries on.
  - `require("@chad")`: `on(event, fn)`, `command(name, fn)`, `send(network, target, text)`, `print(text)`, `platform`, `has(name)`, and `chad.<platform>`, filled in by the app.
  - Events: `message` (another user's new message, the same ones that may notify: `view::notifiable`).
  - `chad.metadata(key)` returns a handle: `:on(fn(m))` with `m.network`, `m.target`, `m.value` and `m.old`, `:get(network, target)`, and `:set(network, value)` for your own metadata (`nil` deletes).
    Asking for a key watches it on every network, including ones added later (`NetCommand::WatchMetadata`). Core adds watched keys to its login `METADATA SUB`, so the reconnect burst brings current values. When already connected, it sends `SUB` and then `SYNC` for each joined channel.
    Core sends `Event::Metadata` only for watched keys. After a reconnect, a watched value the burst doesn't repeat (it was deleted while we were away) comes as a delete once the sync `PING` returns. People who join after us are asked for watched keys along with their profile.
    The host caches their values (100k max), fires `on` only when a value actually changes, and keeps the old one. `SetMetadata` refuses IrChad's own keys (`chad/voice`, `avatar`, …).
  - `/script load <name|path>`, `unload`, `reload`, `list`. A name means `<dir>/<name>.lua`. Anything with a slash or ending in `.lua` is a path.
- `chad-desktop` (`app/scripts.rs`): `chad.desktop.panel(title, draw)` opens a window that calls `draw(ui)` every frame, with `ui:label`, `ui:heading`, `ui:button` (returns clicked) and `ui:separator`. A panel whose `draw` errors is closed.
  `chad.desktop.play(file)` plays a sound (relative to the scripts folder) to you alone, in or out of a call: `Voice::play_local` opens a playback-only `Notification` stream (PipeWire) or default output (cpal), never the mic, and closes it when the clip ends.
  Any `/line` in the composer goes to scripts first. If none takes it, it's sent as before.

## Example

[`docs/examples/example.lua`](../examples/example.lua): a `/hello` command, a `message` hook and a desktop panel.
[`docs/examples/nightreign.lua`](../examples/nightreign.lua): a sound when someone starts playing ELDEN RING NIGHTREIGN, from `chad/activity` metadata.
Copy it to the scripts folder (`~/.local/share/irchad/scripts/` on Linux, `%APPDATA%\IrChad\data\scripts\` on Windows) and type `/script load example`.
`chad-core`'s tests load both, so they can't silently rot.

## Findings

- `mlua` 0.12 with `luau` + `vendored` builds out of the box (C++ via cc). No system Lua needed. Windows CI hasn't been checked yet.
- Luau's default `require` in mlua is the filesystem one, resolving relative to the chunk name (`@<path>`). That's fine for trusted scripts and lets them split into modules. Registered modules need an `@` name, hence `@chad`.
- There's no `io`, and `os` only has time functions, so the API is the only way to touch the system. That makes it portable to mobile later.
- Immediate-mode panels through `Lua::scope` work: the `ui` userdata borrows `&mut egui::Ui` only for the call, and using it afterwards is a Lua error, not UB.
- Running scripts on the UI thread is fine at this size. A slow hook can stall a frame by up to the 250 ms budget.

## Not done yet

- Autoload of `<data dir>/scripts` at startup, and a Settings page (list, reload, errors).
- More events: join/part/nick/topic, metadata changes, voice (participant, speaking, screen share, LiveKit data messages).
- `chad.storage` (a per-script data dir), timers, and `chad.http` if needed.
- Output goes to toasts, not the buffer the command came from.
- Rate limit on what scripts send.
- Mobile (`chad.android`, `chad.ios`) behind UniFFI, with declarative UI only.

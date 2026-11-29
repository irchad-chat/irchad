# Right-click context menus for messages and users

## Context
Right-click is inconsistent today: a nick in the chat log and a member-list row show a menu with only "Block" (`chatlog.rs:635`, `app/sidebar.rs:806`). A DM entry in the buffer list shows "Close conversation / Block" (`app/sidebar.rs:586`). Avatars and message bodies have no menu at all.
The goal is one shared **user menu** that appears everywhere a user is shown, and a **message menu** on message rows. The message menu shows the message's actions, a divider, then the author's user options.
Opers also get **Kill** and **Ban** (a network ban through ergo's `UBAN`), each behind a confirm dialog that takes a reason.

## User menu (shared)
New `pub fn user_menu(ui, nick, account: Option<&str>, own: bool, oper: bool, card: Option<egui::Id>, actions: &mut Vec<Action>)` in `chatlog.rs`, next to `profile_card`. Its items, in order:
- **View profile**: `egui::Popup::open_id(ui.ctx(), card)` for the same popup id a left-click toggles (`r.id.with("card")`). Shown only when `card` is `Some`.
- **Send DM** → `Action::OpenDm(nick)` (only when `!own`)
- **Block** → `Action::Block(nick, account)` (only when `!own`)
- When `oper && !own`: a separator, then **Kill…** → `Action::Kill(nick)` and **Ban…** → `Action::Ban(nick, account)`

Extend the `Action` enum (`chatlog.rs:55`) with `Kill(String)` and `Ban(String, Option<String>)`.

### Call sites
1. **Chat log name label** (`chatlog.rs:~634`): replace the Block-only `context_menu` with `user_menu(.., Some(r.id.with("card")), ..)`. The `!m.own` gate goes away, so your own name gets "View profile".
2. **Chat log avatar** (`av`, `chatlog.rs:592`): `av.context_menu(|ui| user_menu(..same card id as the label..))`. `av` is created before the label, so carry its response out to where the card id is known.
3. **Member list row** (`app/sidebar.rs:806`): replace the Block-only menu with `user_menu(.., Some(r.id.with("card")), ..)`. Collect the result into a local `Vec<Action>` and route it through the new `App::user_action` (below), which replaces the ad-hoc `block` and `dm` locals.
4. **DM buffer entry** (`app/sidebar.rs:586`): keep "Close conversation", add a separator, then `user_menu` for `b.info.target`. Add a card popup anchored to `resp` with id `resp.id.with("card")` and `open_memory(None)`, so only "View profile" opens it. It reuses `chatlog::profile_card`, with the member looked up from the profiles map or a guessed `Member` (as `chatlog.rs:613` does). Drop the existing duplicate "Block".

`oper` comes from `n.info.oper` (our own oper status). It's already passed to the chat log as `extras.oper` (`app/chat.rs:105`). In the sidebar, read `self.view.nets[ni].info.oper`.

## Message menu
In `row_ui` (`chatlog.rs:537`), wrap the row content in `ui.scope_builder(UiBuilder::new().sense(Sense::click()), ..)`. The scope's response is registered before its children, so links, names and buttons inside still win their own clicks. On that response, call `.context_menu(..)` (skip it for `m.redacted`):
- **Reply** → `Action::Reply(index)`; **Add reaction** → `Action::PickReaction { msgid, at: pointer pos }`. Both need a msgid.
- **Edit** (own, not `Crypt::Failed`) → `Action::Edit(index)`; **Delete** (own or oper) → `Action::Delete`. These use the same conditions as `toolbar` (`chatlog.rs:870-880`).
- **Copy text** → `ui.ctx().copy_text(parsed.plain.clone())`
- **Copy message ID** → `copy_text(msgid)`. Shown only when there's a msgid.
- `ui.separator()`, then `user_menu(m.nick, m.account, m.own, extras.oper, Some(name-label card id), actions)`. The card id is only known for rows that show a header. Continuation rows pass the id computed from the same label id, or `None` if that isn't stable, in which case they skip "View profile".

Pass `oper` and `own_nick` into `row_ui`, because it currently gets them only through `extras`/`toolbar`.

## Kill / Ban dialog
- `app/chat.rs:819` gets new arms: `Action::Kill(nick)` and `Action::Ban(nick, account)` set `self.view.moderate = Some(Moderate { network, kind: Kill|Ban, nick, account, reason: String::new() })`.
  Factor the OpenDm / Block / Kill / Ban arms into `App::user_action(&mut self, network, Action)` so the sidebar can share them.
- New `moderate_dialog` in `app/dialogs.rs`, called from `dialogs()`, following the `remove_dialog` pattern with `egui::Modal`. The title is "Kill {nick}?" or "Ban {nick} from the network?", followed by a single-line reason field and Cancel and Confirm buttons, with Confirm styled as an error. On confirm it sends the NetCommand and clears the state.

## Core (`chad-core`)
- In `lib.rs` NetCommand, next to `Block`: add `Kill { nick: String, reason: String }` and `Ban { nick: String, account: Option<String>, reason: String }`.
- In `net/command.rs:285`:
  - `Kill` sends `KILL <nick> :<reason>`.
  - `Ban` sends `UBAN ADD <account or nick> [reason]`. Before implementing, check the exact syntax against ergo's `HELP UBAN` on the dev stack (`127.0.0.1:6667`). It decides whether an account or nick target suspends the account, and where the reason goes.
  - Validate both: reject a nick or account that is empty or contains space, `\r`, `\n`, `,` or a leading `:`. Return `Event::Error` rather than sending (D14: the nick came from the server). Reuse whatever check `block()` already applies, if there is one.
  - Default reason: "Killed by an operator" / "Banned by an operator".
- Add tests in `crates/chad-core/src/net/tests/`, following `chat_classic.rs:109`. Check the emitted lines for Kill and Ban, and that a hostile nick (`"a b"`, `"x\r\nQUIT"`) sends nothing.

## Files
- `crates/chad-desktop/src/chatlog.rs`: `user_menu`, `Action` variants, the row/avatar/name menus
- `crates/chad-desktop/src/app/sidebar.rs`: member row and DM entry menus
- `crates/chad-desktop/src/app/chat.rs`: action routing, `user_action`
- `crates/chad-desktop/src/app/dialogs.rs`: `moderate_dialog`, plus `moderate` state on the view struct
- `crates/chad-core/src/lib.rs`, `crates/chad-core/src/net/command.rs`, `net/tests/`: Kill/Ban

## Verification
- `cargo clippy -q -p chad-core -p chad-desktop --all-targets --message-format=short`, then `cargo test -q -p chad-core`
- Screenshots: add `shots.rs` scenarios that secondary-click a message row, a nick and a member row through accesskit, then `shot(..)`. Run `cargo test -p chad-desktop shots -- --nocapture` and inspect `target/shots/*.png`.
- Manual check against the dev stack (`docker compose -f deploy/compose.yaml up -d`, `python3 deploy/seed.py`), testing as both a normal user and an oper (`/raw OPER ...`):
  - Right-click a message: message actions, a divider, then the user actions.
  - Right-click an avatar, a nick, a member row and a DM entry: the user menu, where "View profile" opens the same card as left-click.
  - As an oper: Kill… and Ban… appear and open the dialog. Confirm and check the target is disconnected or banned in a second client.
  - As a non-oper: Kill and Ban are absent.

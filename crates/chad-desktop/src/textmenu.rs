//! Right-click menus on text.
//!
//! egui collapses a label's or field's selection on any button press, so by
//! the time a context menu opens, the text the user right-clicked is no longer
//! selected. [`keep`] snapshots the selection on the right press and puts it
//! back while the menu, or the clipboard event it asked for, is in flight.

use egui::{Event, Id, PointerButton, Ui};

pub fn keep<T: Clone + Send + Sync + 'static>(
    ui: &Ui,
    id: Id,
    hovered: bool,
    load: impl FnOnce() -> Option<T>,
    store: impl FnOnce(T),
) {
    let (pressed, busy) = ui.input(|i| {
        let pressed = i.pointer.button_pressed(PointerButton::Secondary);
        let busy = pressed
            || i.pointer.button_down(PointerButton::Secondary)
            || i.pointer.button_released(PointerButton::Secondary)
            || i.events
                .iter()
                .any(|e| matches!(e, Event::Copy | Event::Cut | Event::Paste(_)));
        (pressed, busy)
    });
    if pressed && hovered {
        match load() {
            Some(t) => ui.data_mut(|d| {
                d.insert_temp(id, t);
            }),
            None => ui.data_mut(|d| d.remove::<T>(id)),
        }
        return;
    }
    match ui.data(|d| d.get_temp::<T>(id)) {
        Some(t) if busy || egui::Popup::is_any_open(ui.ctx()) => store(t),
        Some(_) => ui.data_mut(|d| d.remove::<T>(id)),
        None => {}
    }
}

/// Copy, cut or paste through the platform, as the keyboard shortcut would;
/// the event lands next frame on whatever has the selection or focus.
pub fn request(ui: &Ui, cmd: egui::ViewportCommand) {
    ui.ctx().send_viewport_cmd(cmd);
    ui.ctx().request_repaint();
}

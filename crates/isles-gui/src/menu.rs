//! The application menu and the quit key.
//!
//! gpui installs no menu of its own: on macOS a window without one has no
//! *Quit* item, so Cmd-Q does nothing. [`install`] adds a menu with *Quit
//! Tuple Isles* and binds Cmd-Q (and Ctrl-Q elsewhere) to it.

use gpui::{App, KeyBinding, Menu, MenuItem};

/// Quits the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, gpui::Action)]
#[action(namespace = tuple_isles)]
pub struct Quit;

/// The keys that quit: Cmd-Q on macOS, Ctrl-Q on Linux and Windows.
pub const QUIT_KEYS: &str = if cfg!(target_os = "macos") {
    "cmd-q"
} else {
    "ctrl-q"
};

/// Installs the application menu and the quit key in `cx`.
pub fn install(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([KeyBinding::new(QUIT_KEYS, Quit, None)]);
    cx.set_menus([Menu::new("Tuple Isles").items([MenuItem::action("Quit Tuple Isles", Quit)])]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{OwnedMenuItem, TestAppContext};

    #[gpui::test]
    fn the_quit_key_is_bound_to_quit(cx: &TestAppContext) {
        cx.update(install);
        let expected = KeyBinding::new(QUIT_KEYS, Quit, None);
        let bound = cx.update(|cx| {
            cx.key_bindings()
                .borrow()
                .bindings_for_action(&Quit)
                .map(|b| b.keystrokes().to_vec())
                .collect::<Vec<_>>()
        });
        assert_eq!(bound, vec![expected.keystrokes().to_vec()]);
        assert!(cx.update(|cx| cx.is_action_available(&Quit)));
    }

    #[gpui::test]
    fn the_menu_has_a_quit_item(cx: &TestAppContext) {
        cx.update(install);
        let menus = cx.update(|cx| cx.get_menus()).unwrap();
        assert_eq!(menus.len(), 1);
        assert_eq!(menus[0].name.as_ref(), "Tuple Isles");
        assert!(matches!(
            menus[0].items.as_slice(),
            [OwnedMenuItem::Action { name, .. }] if name == "Quit Tuple Isles"
        ));
    }
}

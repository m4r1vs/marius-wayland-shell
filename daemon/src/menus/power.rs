//! Turn the machine off and what is like it
use crate::server::Backend;

/// The menu does not exist until this is true
pub const READY: bool = false;

/// `window.settings` is `power` of settings.json. Any key can be missing, then
/// this menu uses the default of nix/home-manager.nix itself, without a file all of them:
/// `lock`, `suspend`, `hibernate`, `shutdown`, `reboot`, `firmware` and `wrap` are lists of a program and its arguments,
/// `entries` is a list of `{id, title, icon, keywords, confirm, danger, keepsSession, wrap, run}`
pub fn power(_window: &Backend) {}

//! Turn the machine off and what is like it
use crate::server::Backend;

/// The menu does not exist until this is true
pub const READY: bool = false;

/// `window.settings` is `power` of settings.json. All keys can be missing, nix/home-manager.nix has the defaults:
/// `lock`, `suspend`, `hibernate`, `shutdown`, `reboot`, `firmware` and `wrap` are lists of a program and its arguments,
/// `entries` is a list of `{id, title, icon, keywords, confirm, danger, keepsSession, wrap, run}`
pub fn power(_window: &Backend) {}

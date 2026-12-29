//! The hosts of the SSH configuration
use crate::server::Backend;

/// The menu does not exist until this is true
pub const READY: bool = false;

/// `window.settings` is `ssh` of settings.json. Any key can be missing, then
/// this menu uses the default of nix/home-manager.nix itself:
/// `terminal` is a list with `{host}` in it, `remote` a text or null, `plainHosts` a list, `configFile` a path or null
pub fn ssh(_window: &Backend) {}

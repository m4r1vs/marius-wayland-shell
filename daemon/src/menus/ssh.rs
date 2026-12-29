//! The hosts of the SSH configuration
use crate::server::Backend;

/// The menu does not exist until this is true
pub const READY: bool = false;

/// `window.settings` is `ssh` of settings.json. All keys can be missing, nix/home-manager.nix has the defaults:
/// `terminal` is a list with `{host}` in it, `remote` a text or null, `plainHosts` a list, `configFile` a path or null
pub fn ssh(_window: &Backend) {}

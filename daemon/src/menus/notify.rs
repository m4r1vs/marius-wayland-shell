//! For what ends after its window is gone. Everything else is said in the window
#![allow(dead_code)] // Until the menus that use it are there
use gtk4::{gio, glib, prelude::*};
use std::collections::HashMap;

/// `icon` is a name of the icon theme, as in the specification of freedesktop
pub fn notify(summary: &str, body: &str, icon: &str, urgent: bool) {
    let escaped = glib::markup_escape_text(body);
    let hints: HashMap<&str, glib::Variant> = HashMap::from([("urgency", (if urgent { 2u8 } else { 1u8 }).to_variant())]);
    let actions: Vec<String> = vec![];
    let args = ("wayland-shell", 0u32, icon, summary, escaped.as_str(), actions, hints, -1i32).to_variant();
    let sent = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).and_then(|bus| bus.call_sync(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications", "Notify", Some(&args), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE));
    if let Err(error) = sent { eprintln!("{summary}: {body} (no notification: {error})") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menus::test::{Service, isolated_bus};

    #[test]
    fn arrives() {
        isolated_bus();
        let service = Service::own("org.freedesktop.Notifications", "/org/freedesktop/Notifications", "<node><interface name='org.freedesktop.Notifications'><method name='Notify'>
            <arg type='s' direction='in'/><arg type='u' direction='in'/><arg type='s' direction='in'/><arg type='s' direction='in'/><arg type='s' direction='in'/><arg type='as' direction='in'/><arg type='a{sv}' direction='in'/>
            <arg type='i' direction='in'/><arg type='u' direction='out'/></method></interface></node>", |_, _| Some((1u32,).to_variant()));
        notify("Could not connect", "a <b> & c", "bluetooth", true);
        let (method, args) = service.calls.recv_timeout(std::time::Duration::from_secs(5)).expect("a call");
        assert_eq!(method, "Notify");
        assert_eq!(args.child_value(0).str(), Some("wayland-shell"));
        assert_eq!((args.child_value(2).str(), args.child_value(3).str(), args.child_value(4).str()), (Some("bluetooth"), Some("Could not connect"), Some("a &lt;b&gt; &amp; c")));
    }
}

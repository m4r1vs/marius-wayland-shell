//! For what ends after its window is gone. Everything else is said in the window
use gtk4::{gio, glib, prelude::*};
use std::collections::HashMap;

/// How much attention it wants, by the names of freedesktop
#[derive(Clone, Copy)]
pub enum Urgency { Low, Normal, Critical }

/// `icon` is a name of the icon theme, as in the specification of freedesktop
pub fn notify(summary: &str, body: &str, icon: &str, urgency: Urgency) { send(summary, body, icon, urgency, None) }

/// For news that are soon old: gone after a few seconds and in no history, and the next one with this `tag` takes its place
pub fn brief(tag: &str, summary: &str, body: &str, icon: &str, urgency: Urgency) { send(summary, body, icon, urgency, Some(tag)) }

/// Milliseconds that a brief one stays
const BRIEF: i32 = 4000;

fn send(summary: &str, body: &str, icon: &str, urgency: Urgency, tag: Option<&str>) {
    let escaped = glib::markup_escape_text(body);
    let mut hints: HashMap<&str, glib::Variant> = HashMap::from([("urgency", (urgency as u8).to_variant())]);
    if let Some(tag) = tag { hints.extend([("transient", true.to_variant()), ("x-canonical-private-synchronous", format!("wayland-shell-{tag}").to_variant())]) }
    let actions: Vec<String> = vec![];
    let args = ("wayland-shell", 0u32, icon, summary, escaped.as_str(), actions, hints, if tag.is_some() { BRIEF } else { -1 }).to_variant();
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
        let next = || service.calls.recv_timeout(std::time::Duration::from_secs(5)).expect("a call");
        let hint = |args: &glib::Variant, name: &str| glib::VariantDict::new(Some(&args.child_value(6))).lookup_value(name, None);
        notify("Could not connect", "a <b> & c", "bluetooth", Urgency::Critical);
        let (method, args) = next();
        assert_eq!(method, "Notify");
        assert_eq!(args.child_value(0).str(), Some("wayland-shell"));
        assert_eq!((args.child_value(2).str(), args.child_value(3).str(), args.child_value(4).str()), (Some("bluetooth"), Some("Could not connect"), Some("a &lt;b&gt; &amp; c")));
        assert_eq!((hint(&args, "urgency").and_then(|u| u.get::<u8>()), hint(&args, "transient").is_some(), args.child_value(7).get::<i32>()), (Some(2), false, Some(-1)));
        brief("wifi", "Wi-Fi", "Connected", "network-wireless", Urgency::Low);
        let (_, args) = next();
        assert_eq!((hint(&args, "urgency").and_then(|u| u.get::<u8>()), hint(&args, "transient").and_then(|t| t.get::<bool>()), args.child_value(7).get::<i32>()), (Some(0), Some(true), Some(4000)));
        assert_eq!(hint(&args, "x-canonical-private-synchronous").and_then(|t| t.get::<String>()).as_deref(), Some("wayland-shell-wifi"));
    }
}

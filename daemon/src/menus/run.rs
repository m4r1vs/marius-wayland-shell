//! Programs that menus start
use gtk4::{gio, glib, prelude::*};

/// A unit of its own, so the program does not count as a part of the shell and goes on without it
pub fn scope(pid: u32, name: &str) -> Result<(), glib::Error> {
    let properties = vec![("PIDs", vec![pid].to_variant()), ("Slice", "app.slice".to_variant()), ("CollectMode", "inactive-or-failed".to_variant()), ("Description", name.to_variant())];
    let others: Vec<(String, Vec<(String, glib::Variant)>)> = vec![];
    let unit = (format!("app-wayland_shell-{pid}.scope"), "fail", properties, others).to_variant();
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?.call_sync(Some("org.freedesktop.systemd1"), "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager",
        "StartTransientUnit", Some(&unit), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE).map(|_| ())
}

#[cfg(test)]
mod tests {
    /// Needs the systemd of a session: cargo test -- --ignored
    #[test]
    #[ignore]
    fn own_scope() {
        let mut child = std::process::Command::new("sleep").arg("5").spawn().expect("sleep");
        super::scope(child.id(), "Test of wayland-shell").expect("scope");
        let path = format!("/proc/{}/cgroup", child.id());
        let mut group = String::new();
        for _ in 0..40 {
            group = std::fs::read_to_string(&path).expect("cgroup");
            if group.contains("app-wayland_shell-") { break }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        child.kill().expect("kill");
        child.wait().expect("wait");
        assert!(group.contains("app.slice/app-wayland_shell-"), "{group}");
    }
}

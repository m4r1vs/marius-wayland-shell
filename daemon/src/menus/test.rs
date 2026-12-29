//! For the tests of menus. All that start a program or a service begin with `isolated`, so none of them can reach the
//! real one: test/isolated.sh cargo test --offline
use super::Backend;
use crate::server::Event;
use async_channel::{Receiver, Sender, unbounded};
use gtk4::{gio, glib, prelude::*};
use protocol::*;
use std::{env, fs, process::exit, sync::mpsc, thread, time::Duration};

unsafe extern "C" { fn getuid() -> u32; }

fn refuse(why: &str) -> ! { eprintln!("this test only runs in test/isolated.sh: {why}"); exit(97) }

/// Ends all tests with 97 if anything of the user could be reached
pub fn isolated() {
    if env::var("ISOLATED").as_deref() != Ok("1") { refuse("ISOLATED is not 1") }
    let uid = unsafe { getuid() }.to_string();
    let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let real = passwd.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|p| p.get(2) == Some(&uid.as_str())).and_then(|p| p.get(5).map(|h| h.to_string()));
    let home = env::var("HOME").unwrap_or_else(|_| refuse("there is no HOME"));
    let empty = || fs::read_dir(&home).is_ok_and(|mut dir| dir.next().is_none());
    if real.as_ref() == Some(&home) && !empty() { refuse("HOME is the real one") }
    let live = env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if live.is_empty() || live.contains(&format!("/run/user/{uid}")) { refuse("the session bus is not a private one") }
}
/// The same for tests that need the system bus, which is a private one there
pub fn isolated_bus() {
    isolated();
    let bus = env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap_or_default();
    if bus.is_empty() || bus.contains("/run/dbus/system_bus_socket") { refuse("the system bus is the real one") }
}

/// A menu without a window: what the shell would send, and what it gets
#[allow(dead_code)] // Until a menu is tested with it
pub struct Menu { pub to: Sender<FromShell>, from: Receiver<Event>, seen: Vec<ToShell> }
#[allow(dead_code)]
impl Menu {
    pub fn start(run: fn(&Backend), args: &[&str], settings: serde_json::Value) -> Self {
        isolated();
        let ((to, events), (window, from)) = (unbounded(), unbounded());
        let backend = Backend { session: 1, window, events, args: args.iter().map(|a| a.to_string()).collect(), settings };
        thread::spawn(move || run(&backend));
        Self { to, from, seen: vec![] }
    }
    pub fn send(&self, message: FromShell) { let _ = self.to.send_blocking(message); }
    pub fn pick(&self, view: &str, id: &str, action: &str) { self.send(FromShell::Pick(Pick { view: view.into(), id: id.into(), action: action.into(), ..Default::default() })) }
    /// The next message for which `wanted` is true, within five seconds. The ones before it are skipped
    pub fn expect(&mut self, what: &str, wanted: impl Fn(&ToShell) -> bool) -> ToShell {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < end {
            match self.from.try_recv() {
                Ok(Event::Message(_, message)) => { self.seen.push(message.clone()); if wanted(&message) { return message } }
                Ok(_) => {}
                Err(async_channel::TryRecvError::Empty) => thread::sleep(Duration::from_millis(5)),
                Err(_) => break,
            }
        }
        panic!("no {what} in\n{}", self.log())
    }
    /// All messages so far, one in each line
    pub fn log(&self) -> String { self.seen.iter().map(|m| serde_json::to_string(m).expect("json") + "\n").collect() }
}

/// A made up D-Bus service on the private bus, for as long as it is kept
pub struct Service { pub calls: mpsc::Receiver<(String, glib::Variant)>, stop: glib::MainLoop }
impl Service {
    /// `answer` gets the method and its arguments. `None` is an error
    pub fn own(name: &'static str, path: &'static str, xml: &'static str, answer: impl Fn(&str, &glib::Variant) -> Option<glib::Variant> + Send + Sync + 'static) -> Self {
        isolated_bus();
        let ((told, calls), (ready, wait), context) = (mpsc::channel(), mpsc::channel(), glib::MainContext::new());
        let stop = glib::MainLoop::new(Some(&context), false);
        let main = stop.clone();
        thread::spawn(move || context.with_thread_default(|| {
            let bus = super::bus::system().expect("the private bus");
            let (node, answer) = (gio::DBusNodeInfo::for_xml(xml).expect("xml"), std::sync::Arc::new(answer));
            for interface in node.interfaces() {
                let (told, answer) = (told.clone(), answer.clone());
                bus.register_object(path, interface).method_call(move |_, _, _, _, method, args, reply| {
                    let _ = told.send((method.to_string(), args.clone()));
                    match answer(method, &args) { Some(value) => reply.return_value(Some(&value)), None => reply.return_dbus_error("org.example.Error", "no") }
                }).build().expect("object");
            }
            super::bus::call(&bus, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName", Some(&(name, 0u32).to_variant()), super::bus::SHORT).expect("name");
            let _ = ready.send(());
            main.run();
        }));
        wait.recv().expect("the service");
        Self { calls, stop }
    }
}
impl Drop for Service { fn drop(&mut self) { self.stop.quit() } }

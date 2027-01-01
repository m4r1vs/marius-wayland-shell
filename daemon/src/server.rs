//! The socket, and the programs behind menus. All of it runs in threads and talks to the window
//! through channels: a slow back end or client never holds up a frame.
use crate::{menus, theme::config};
use async_channel::{Receiver, Sender, unbounded};
use gtk4::glib;
use protocol::*;
use serde::Deserialize;
use std::{collections::{BTreeMap, BTreeSet, HashMap}, env, fs, io::{self, BufReader, Read}, net::Shutdown, os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}},
    process::{Child, Command, Stdio}, sync::{LazyLock, Mutex, atomic::{AtomicU64, Ordering}}, path::{Path, PathBuf}, thread};

// They are read at once
#[allow(clippy::large_enum_variant)]
pub enum Event {
    Open { session: u64, name: String, given: Given, view: Option<View>, to: Sender<FromShell>, at: i64 },
    Message(u64, ToShell),
    /// The back end is gone, with what went wrong
    End(u64, Option<String>),
    Stats(Sender<FromShell>),
    Warm(Vec<Row>),
    /// Close the menu that is open, and say when its window has given up the keyboard
    Close(Sender<FromShell>),
}

/// What the caller has added to the name of a menu
#[derive(Default, PartialEq)]
pub struct Given { pub args: Vec<String>, pub env: BTreeMap<String, String> }

/// The side of a back end, for those inside of the shell too
pub struct Backend {
    pub session: u64, pub window: Sender<Event>, pub events: Receiver<FromShell>,
    /// Those of `wayland-shell menu NAME [ARG]…`
    #[allow(dead_code)] // Until a menu uses them
    pub args: Vec<String>,
    /// Its part of settings.json, `null` if there is none
    #[allow(dead_code)]
    pub settings: serde_json::Value,
}
impl Backend {
    pub fn send(&self, message: ToShell) -> bool { self.window.send_blocking(Event::Message(self.session, message)).is_ok() }
    pub fn next(&self) -> Option<FromShell> { self.events.recv_blocking().ok() }
}

/// A menu in menus.json
#[derive(Deserialize, Default)]
#[serde(default)]
struct Registered {
    run: Vec<String>,
    /// Variables of the client that it gets, with a `*` at the end for all that start like this
    env: Vec<String>,
    view: Option<View>,
}

#[derive(Default)]
struct Shared { dnd: BTreeSet<String>, menu: Option<String>, watchers: Vec<Sender<FromShell>> }
static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(Default::default);
static SESSION: AtomicU64 = AtomicU64::new(1);

fn states(shared: &Shared) -> FromShell {
    FromShell::States(States { dnd: Some(!shared.dnd.is_empty()), menu: Some(shared.menu.clone().unwrap_or_default()), locked: locked(), theme: None })
}
fn change(what: impl FnOnce(&mut Shared)) {
    let mut shared = SHARED.lock().expect("shared");
    what(&mut shared);
    let now = states(&shared);
    shared.watchers.retain(|w| w.try_send(now.clone()).is_ok());
}
pub fn menu_is(name: Option<&str>) {
    let name = name.map(String::from);
    thread::spawn(move || change(|s| s.menu = name));
}

/// From the compositor, so it is right with any lock screen. `None` if it does not say
pub fn locked() -> Option<bool> {
    let mut stream = UnixStream::connect(format!("{}/hypr/{}/.socket.sock", env::var("XDG_RUNTIME_DIR").ok()?, env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?)).ok()?;
    stream.set_read_timeout(Some(std::time::Duration::from_millis(200))).ok()?;
    io::Write::write_all(&mut stream, b"j/locked").ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    match serde_json::from_str::<serde_json::Value>(&answer).ok()?.get("locked")? {
        serde_json::Value::Bool(on) => Some(*on),
        serde_json::Value::String(on) => on.parse().ok(),
        _ => None,
    }
}

pub fn listen(window: Sender<Event>) -> io::Result<()> {
    let path = socket();
    if UnixStream::connect(&path).is_ok() { return Err(io::Error::other("another one is running")) }
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    thread::spawn(move || for stream in listener.incoming().flatten() {
        let (window, at) = (window.clone(), glib::monotonic_time());
        thread::spawn(move || {
            let answer = stream.try_clone();
            if let Err(error) = client(stream, window, at) && let Ok(to) = answer {
                let _ = write(to, &FromShell::Error(Failure { text: error.to_string() }));
            }
        });
    });
    Ok(())
}

fn client(stream: UnixStream, window: Sender<Event>, at: i64) -> io::Result<()> {
    let to = stream.try_clone()?;
    let mut from = BufReader::new(stream);
    let mut line = Vec::new();
    if io::BufRead::read_until(&mut Read::take(&mut from, MAX_LINE as u64), b'\n', &mut line)? == 0 { return Ok(()) }
    // An answer, as a client that is newer would wait forever
    let request = serde_json::from_slice(&line).map_err(|_| io::Error::other("the shell does not know this request, it may be older than the program"))?;
    let (sender, answers) = unbounded();
    let answer_all = |answers: Receiver<FromShell>| while let Ok(m) = answers.recv_blocking() { if write(&to, &m).is_err() { break } };
    match request {
        Request::Menu(menu) => open_menu(menu, window, at, to),
        Request::Open(open) => {
            check(open.v)?;
            let session = SESSION.fetch_add(1, Ordering::Relaxed);
            let _ = window.send_blocking(Event::Open { session, name: String::new(), given: Given::default(), view: open.view, to: sender, at });
            thread::spawn(move || {
                let _ = forward(session, &mut from, &window);
                let _ = window.send_blocking(Event::End(session, None));
            });
            answer_all(answers);
            let _ = to.shutdown(Shutdown::Both);
            Ok(())
        }
        Request::Get(_) => write(&to, &states(&SHARED.lock().expect("shared"))),
        Request::Watch(_) => {
            { let mut shared = SHARED.lock().expect("shared"); let now = states(&shared); let _ = sender.try_send(now); shared.watchers.push(sender); }
            answer_all(answers);
            Ok(())
        }
        Request::Dnd(dnd) => { change(|s| if dnd.on { s.dnd.insert(dnd.by); } else { s.dnd.remove(&dnd.by); }); write(&to, &FromShell::Ok(Empty {})) }
        Request::Stats(_) => { let _ = window.send_blocking(Event::Stats(sender)); answer_all(answers); Ok(()) }
        Request::Close(_) => { let _ = window.send_blocking(Event::Close(sender)); answer_all(answers); Ok(()) }
        Request::Lock(_) | Request::Refresh(_) => Err(io::Error::other("this version has no bar and no lock screen yet")),
    }
}

fn check(version: u32) -> io::Result<()> {
    if version > VERSION { return Err(io::Error::other("the shell is older than this program, restart it")) }
    match locked() {
        Some(false) => Ok(()),
        Some(true) => Err(io::Error::other("the session is locked")),
        None => Err(io::Error::other("Hyprland does not say whether the session is locked")),
    }
}

fn forward(session: u64, from: &mut impl io::BufRead, window: &Sender<Event>) -> io::Result<()> {
    while let Some(message) = read(from)? { if window.send_blocking(Event::Message(session, message)).is_err() { break } }
    Ok(())
}

fn open_menu(mut menu: Menu, window: Sender<Event>, at: i64, client: UnixStream) -> io::Result<()> {
    check(menu.v)?;
    // Read each time, so a rebuild needs no reload. One with the name of a built in menu replaces it
    let path = env::var_os("WAYLAND_SHELL_MENUS").map_or_else(|| config("menus.json"), PathBuf::from);
    let mut registered: HashMap<String, Registered> = match fs::read(&path) {
        Ok(text) => serde_json::from_slice(&text).map_err(|error| io::Error::other(format!("{}: {error}", path.display())))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => HashMap::new(),
        Err(error) => return Err(error),
    };
    let known = registered.remove(&menu.name);
    let builtin = if known.is_none() { menus::find(&menu.name) } else { None };
    if known.is_none() && builtin.is_none() { return Err(io::Error::other(format!("there is no menu {}", menu.name))) }
    // Never with defaults instead of a file that is damaged: they could be the wrong commands
    let settings = match &builtin { Some(menu_) if menu_.settings => settings(&menu.name)?, _ => serde_json::Value::Null };
    let known = known.unwrap_or_default();
    let wanted = |name: &str| known.env.iter().any(|w| w.strip_suffix('*').map_or(w == name, |start| name.starts_with(start)));
    menu.env.retain(|name, _| wanted(name));
    let given = Given { args: menu.args.clone(), env: menu.env.clone() };
    let session = SESSION.fetch_add(1, Ordering::Relaxed);
    let (sender, answers) = unbounded();
    let _ = window.send_blocking(Event::Open { session, name: menu.name.clone(), given, view: known.view.clone(), to: sender, at });
    let (events_to, events) = unbounded();
    let mut child: Option<Child> = None;
    let mut stdin = None;
    if let Some(builtin) = builtin {
        let backend = Backend { session, window: window.clone(), events, args: menu.args, settings };
        thread::spawn(move || { (builtin.run)(&backend); let _ = backend.window.send_blocking(Event::End(session, None)); });
    } else {
        match program(&known, menu) {
            Ok(mut started) => {
                stdin = started.stdin.take();
                let mut stdout = BufReader::new(started.stdout.take().expect("piped"));
                let window = window.clone();
                child = Some(started);
                thread::spawn(move || { let _ = forward(session, &mut stdout, &window); let _ = window.send_blocking(Event::End(session, None)); });
            }
            Err(error) => { let _ = window.send_blocking(Event::End(session, Some(error.to_string()))); }
        }
    }
    let mut client = Some(client);
    while let Ok(message) = answers.recv_blocking() {
        // The client may leave as soon as it is open
        if matches!(message, FromShell::Opened(_) | FromShell::Closed(_)) { client = client.filter(|c| write(c, &message).is_ok()) }
        if let Some(to) = &mut stdin { let _ = write(to, &message); }
        let _ = events_to.try_send(message);
    }
    // Its input ends, it may still finish what it does
    drop((stdin, events_to));
    if let Some(mut child) = child { let _ = child.wait(); }
    Ok(())
}

/// The part of `settings.json` for this menu. Read each time, so a rebuild needs no restart
fn settings(menu: &str) -> io::Result<serde_json::Value> {
    settings_in(&env::var_os("WAYLAND_SHELL_SETTINGS").map_or_else(|| config("settings.json"), PathBuf::from), menu)
}
fn settings_in(path: &Path, menu: &str) -> io::Result<serde_json::Value> {
    match fs::read(path) {
        Ok(text) => {
            let mut all: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&text).map_err(|error| io::Error::other(format!("{}: {error}", path.display())))?;
            Ok(all.get_mut(menu).map(serde_json::Value::take).unwrap_or_default())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(serde_json::Value::Null),
        Err(error) => Err(error),
    }
}

fn program(known: &Registered, menu: Menu) -> io::Result<Child> {
    let (program, args) = known.run.split_first().ok_or_else(|| io::Error::other("the menu has no program"))?;
    let mut command = Command::new(program);
    command.args(args).args(menu.args).envs(menu.env).stdin(Stdio::piped()).stdout(Stdio::piped());
    if let Some(cwd) = menu.cwd.filter(|cwd| cwd.is_dir()) { command.current_dir(cwd); }
    command.spawn().map_err(|error| io::Error::other(format!("{program}: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_settings_are_no_defaults() {
        let path = env::temp_dir().join(format!("wayland-shell-settings-{}.json", std::process::id()));
        assert_eq!(settings_in(&path, "power").expect("a missing file"), serde_json::Value::Null);
        for (text, wanted) in [(r#"{"power":{"lock":["a"]},"ssh":{}}"#, Some(r#"{"lock":["a"]}"#)), ("{}", Some("null")), (r#"{"power":"#, None), ("[]", None), ("", None)] {
            fs::write(&path, text).expect("a file");
            assert_eq!(settings_in(&path, "power").ok().map(|v| v.to_string()).as_deref(), wanted, "{text}");
        }
        fs::remove_file(&path).expect("the file");
    }
}

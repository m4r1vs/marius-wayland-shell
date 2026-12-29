//! Menus of the shell itself. They are back ends like all others, only without a process.
use crate::{history, server::Backend};
use gtk4::{gio, glib, prelude::*};
use protocol::*;
use std::{env, fs, io::{self, Write}, os::unix::fs::DirBuilderExt, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Mutex, OnceLock}, thread};

pub fn find(name: &str) -> Option<fn(&Backend)> {
    match name { "search" => Some(search), "clipboard" => Some(clipboard), "emoji" => Some(emoji), _ => None }
}

/// The programs from last time by name, without how often they are used
static APPS: Mutex<Vec<Row>> = Mutex::new(Vec::new());

pub fn read_apps() -> Vec<Row> {
    let mut rows: Vec<Row> = gio::AppInfo::all().into_iter().filter(|app| app.should_show()).filter_map(|app| {
        let app = app.downcast::<gio_unix::DesktopAppInfo>().ok()?;
        let icon = app.icon().and_then(|icon| IconExt::to_string(&icon)).map(|icon| Icon { app: Some(icon.into()), ..Default::default() });
        let mut keywords: Vec<String> = app.keywords().iter().map(|k| k.to_string()).collect();
        keywords.extend(app.id().map(String::from));
        Some(Row { subtitle: app.generic_name().map(String::from).filter(|t| !t.is_empty()), icon, keywords: Some(keywords.join(" ")), ..Row::new(app.id()?, app.name()) })
    }).collect();
    rows.sort_by_cached_key(|row| row.title.to_lowercase());
    APPS.lock().expect("apps").clone_from(&rows);
    rows
}

fn search(window: &Backend) {
    window.send(ToShell::View(Box::new(View { id: "search".into(), placeholder: Some("Launch a Program…".into()), ..Default::default() })));
    let old = APPS.lock().expect("apps").clone();
    let weights = history::weights();
    window.send(ToShell::Rows(history::order(old.clone(), &weights)));
    let new = read_apps();
    if new != old { window.send(ToShell::Clear(Empty {})); window.send(ToShell::Rows(history::order(new, &weights))); }
    window.send(ToShell::Done(Empty {}));
    while let Some(event) = window.next() {
        let FromShell::Pick(pick) = event else { continue };
        window.send(ToShell::Close(Empty {}));
        let Some(app) = gio_unix::DesktopAppInfo::new(&pick.id) else { continue };
        match launch(&app) { Ok(()) => history::started(&pick.id), Err(error) => eprintln!("could not start {}: {error}", pick.id) }
    }
}

/// Without what is only meant for the shell. The pictures would be loaded by our version of librsvg otherwise
fn context() -> gio::AppLaunchContext {
    let context = gio::AppLaunchContext::new();
    for (name, _) in env::vars_os() {
        if name == "GDK_PIXBUF_MODULE_FILE" || name.to_string_lossy().starts_with("WAYLAND_SHELL_") { context.unsetenv(name) }
    }
    context
}

fn launch(app: &gio_unix::DesktopAppInfo) -> Result<(), glib::Error> {
    let context = context();
    let name = app.name();
    context.connect_launched(move |_, _, about| {
        let pid = glib::VariantDict::new(Some(about)).lookup::<i32>("pid").ok().flatten();
        // One that D-Bus has started has a unit already, and no process of ours
        if let Some(pid) = pid.filter(|pid| *pid > 0) && let Err(error) = scope(pid as u32, &name) { eprintln!("no scope for {name}: {error}") }
    });
    app.launch(&[], Some(&context))
}

/// A unit of its own, so the program does not count as a part of the shell and goes on without it
fn scope(pid: u32, name: &str) -> Result<(), glib::Error> {
    let properties = vec![("PIDs", vec![pid].to_variant()), ("Slice", "app.slice".to_variant()), ("CollectMode", "inactive-or-failed".to_variant()), ("Description", name.to_variant())];
    let others: Vec<(String, Vec<(String, glib::Variant)>)> = vec![];
    let unit = (format!("app-wayland_shell-{pid}.scope"), "fail", properties, others).to_variant();
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?.call_sync(Some("org.freedesktop.systemd1"), "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager",
        "StartTransientUnit", Some(&unit), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE).map(|_| ())
}

#[cfg(test)]
mod tests {
    #[test]
    fn about_a_picture() {
        let of = |text| super::picture(text).map(|(title, more)| format!("{title}, {more}"));
        assert_eq!(of("4 MiB png 2200x900").as_deref(), Some("PNG Image, 2200 × 900 · 4 MiB"));
        assert_eq!(of("812 B jpeg 12000x24").as_deref(), Some("JPEG Image, 12\u{202f}000 × 24 · 812 B"));
        for odd in ["", "4 MiB", "4 MiB png", "4 MiB png x", "4 MiB png 1xü"] { assert_eq!(of(odd), None) }
    }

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

const SHOWN_BYTES: usize = 1200;

fn cliphist(args: &[&str]) -> io::Result<Vec<u8>> {
    let output = Command::new("cliphist").args(args).stderr(Stdio::null()).output()?;
    if output.status.success() { Ok(output.stdout) } else { Err(io::Error::other("cliphist failed")) }
}

/// `4 MiB png 800x900` as a title and what is below it
fn picture(about: &str) -> Option<(String, String)> {
    let (rest, sides) = about.rsplit_once(' ')?;
    let (size, format) = rest.rsplit_once(' ')?;
    let (width, height) = sides.split_once('x')?;
    // 12 000, but 1200
    let digits = |n: &str| if n.len() > 4 { format!("{}\u{202f}{}", &n[..n.len() - 3], &n[n.len() - 3..]) } else { n.to_string() };
    if ![width, height].iter().all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) { return None }
    Some((format!("{} Image", format.to_uppercase()), format!("{} × {} · {size}", digits(width), digits(height))))
}

/// `line` is ID, a tab and a preview without line breaks. The row has the text itself, or the picture as a file
fn entry(line: &str, dir: &Path) -> Option<Row> {
    let (id, preview) = line.split_once('\t')?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return None }
    if let Some(about) = preview.strip_prefix("[[ binary data ").and_then(|t| t.strip_suffix(" ]]")) {
        let path = dir.join(id);
        if !path.exists() {
            let data = cliphist(&["decode", id]).ok()?;
            // Text that looks like this
            if data.starts_with(b"[[ binary") { return Some(Row::new(id, preview)) }
            let new = dir.join(format!("{id}.new"));
            fs::write(&new, data).ok()?;
            fs::rename(new, &path).ok()?;
        }
        let (title, subtitle) = picture(about).unwrap_or(("Image".into(), about.into()));
        return Some(Row { image: Some(path), subtitle: Some(subtitle), keywords: Some(format!("image {about}")), ..Row::new(id, title) });
    }
    let text = cliphist(&["decode", id]).ok()?;
    let text = String::from_utf8_lossy(&text[..text.len().min(SHOWN_BYTES)]);
    let text = text.trim_end_matches('\u{fffd}').trim();
    let color = Some(text).filter(|t| matches!(t.len(), 4 | 7) && t.starts_with('#') && t[1..].bytes().all(|b| b.is_ascii_hexdigit()));
    Some(Row { icon: color.map(|c| Icon { color: Some(c.into()), ..Default::default() }), ..Row::new(id, text) })
}

fn clipboard(window: &Backend) {
    window.send(ToShell::View(Box::new(View {
        id: "clipboard".into(), placeholder: Some("Search your Clipboard…".into()), empty: Some("Nothing was copied yet".into()),
        icon: Icon::name("copy"), accent: Accent::Tertiary, lines: 8, sort: Sort::None,
        actions: vec![Action::new("paste", "Paste"), Action { key: Some("ctrl+c".into()), ..Action::new("copy", "Copy") },
            Action { key: Some("alt+x".into()), confirm: Some("Delete?".into()), danger: true, ..Action::new("delete", "Delete") }],
        ..Default::default()
    })));
    let fail = |text: &str| { window.send(ToShell::Error(Failure { text: text.into() })); };
    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join("wayland-shell/clipboard");
    let _ = fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    let Ok(list) = cliphist(&["list"]) else {
        // It also fails before anything was stored. The window stays open with this until it is closed
        fail("There is no clipboard history yet");
        while window.next().is_some() {}
        return
    };
    let list = String::from_utf8_lossy(&list);
    // Browsers also store the HTML of what was copied
    let lines: Vec<&str> = list.lines().filter(|line| !line.contains("\t<meta http-equiv=")).collect();
    // Those that are visible first, then the rest. Each needs a process, so several at once
    let (first, rest) = lines.split_at(lines.len().min(12));
    for part in [first].into_iter().chain(rest.chunks(48)) {
        let rows = thread::scope(|scope| {
            let jobs: Vec<_> = part.chunks(part.len().div_ceil(6).max(1)).map(|lines| scope.spawn(|| lines.iter().filter_map(|l| entry(l, &dir)).collect::<Vec<_>>())).collect();
            jobs.into_iter().flat_map(|job| job.join().unwrap_or_default()).collect()
        });
        if !window.send(ToShell::Rows(rows)) { return }
    }
    window.send(ToShell::Done(Empty {}));
    let mut paste = false;
    while let Some(event) = window.next() {
        match event {
            FromShell::Pick(pick) if pick.action == "delete" => {
                let Some(line) = lines.iter().find(|line| line.split('\t').next() == Some(&pick.id)) else { continue };
                match pipe(Command::new("cliphist").arg("delete"), format!("{line}\n").as_bytes()) {
                    Ok(()) => { let _ = fs::remove_file(dir.join(&pick.id)); window.send(ToShell::Remove(vec![pick.id])); }
                    Err(_) => fail("It could not be deleted"),
                }
            }
            FromShell::Pick(pick) => match cliphist(&["decode", &pick.id]).and_then(|data| copy(&data)) {
                Ok(()) => { paste = pick.action == "paste" && !dir.join(&pick.id).exists(); window.send(ToShell::Close(Empty {})); }
                Err(_) => fail("It could not be copied"),
            },
            FromShell::Closed(_) if paste => paste_it(),
            _ => {}
        }
    }
}

/// Emoji, name and keywords, from nix/emoji.py
static EMOJI: OnceLock<Vec<Row>> = OnceLock::new();

/// Without those that the font does not have yet, which would be empty boxes
pub fn read_emoji(context: &gtk4::pango::Context) {
    let font = context.load_font(&gtk4::pango::FontDescription::from_string("emoji 34"));
    let drawn = |c: char| matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{20e3}') || font.as_ref().is_none_or(|font| font.has_char(c));
    let rows = include_str!(env!("WAYLAND_SHELL_EMOJI")).lines().filter_map(|line| {
        let mut parts = line.split('\t');
        let (emoji, name, words) = (parts.next()?, parts.next()?, parts.next()?);
        let icon = Icon { text: Some(emoji.into()), ..Default::default() };
        emoji.chars().all(drawn).then(|| Row { icon: Some(icon), keywords: Some(words.into()), ..Row::new(emoji, name) })
    });
    let _ = EMOJI.set(rows.collect());
}

fn emoji(window: &Backend) {
    window.send(ToShell::View(Box::new(View { id: "emoji".into(), placeholder: Some("Find an Emoji…".into()), layout: Layout::Grid, accent: Accent::Tertiary, ..Default::default() })));
    window.send(ToShell::Rows(EMOJI.get().cloned().unwrap_or_default()));
    window.send(ToShell::Done(Empty {}));
    let mut paste = false;
    while let Some(event) = window.next() {
        match event {
            FromShell::Pick(pick) if copy(pick.id.as_bytes()).is_ok() => { paste = true; window.send(ToShell::Close(Empty {})); }
            FromShell::Pick(_) => { window.send(ToShell::Error(Failure { text: "It could not be copied".into() })); }
            FromShell::Closed(_) if paste => paste_it(),
            _ => {}
        }
    }
}

/// The focus is back where it was by now
fn paste_it() {
    if let Ok(command) = env::var("WAYLAND_SHELL_PASTE") { let _ = Command::new("sh").args(["-c", &command]).status(); }
}

fn copy(data: &[u8]) -> io::Result<()> {
    let mut command = Command::new("wl-copy");
    if !data.contains(&0) { command.args(["--type", "text/plain"]); }
    pipe(&mut command, data)
}
fn pipe(command: &mut Command, data: &[u8]) -> io::Result<()> {
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    child.stdin.take().expect("piped").write_all(data)?;
    if child.wait()?.success() { Ok(()) } else { Err(io::Error::other("failed")) }
}

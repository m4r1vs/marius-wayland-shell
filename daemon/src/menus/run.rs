//! Programs that menus start
#![allow(dead_code)] // Until power and ssh are there
use gtk4::{gio, glib, prelude::*};
use std::{env, fs, io::{self, Read, Seek, Write}, os::unix::{fs::OpenOptionsExt, process::CommandExt}, path::PathBuf, process::{Child, Command, Output, Stdio}, sync::atomic::{AtomicU32, Ordering}, thread, time::{Duration, Instant}};

/// Without what is only meant for the shell: pictures would be loaded by our version of librsvg otherwise
fn own(name: &std::ffi::OsStr) -> bool { name == "GDK_PIXBUF_MODULE_FILE" || name.to_string_lossy().starts_with("WAYLAND_SHELL_") }

fn command(argv: &[String]) -> io::Result<Command> {
    let (program, args) = argv.split_first().ok_or_else(|| io::Error::other("there is no command"))?;
    let mut command = Command::new(program);
    command.args(args);
    for (name, _) in env::vars_os().filter(|(name, _)| own(name)) { command.env_remove(name); }
    Ok(command)
}
fn failed(argv: &[String], error: io::Error) -> io::Error { io::Error::new(error.kind(), format!("{}: {error}", argv.first().map_or("", String::as_str))) }

/// Runs a program to its end, with `stdin` as its input, and kills it after `limit`. The output is there whatever its
/// exit code is
pub fn run(argv: &[String], stdin: &[u8], limit: Duration) -> io::Result<Output> {
    let mut command = command(argv)?;
    // A group of its own, so what it has started itself ends with it
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn().map_err(|e| failed(argv, e))?;
    let (mut to, stdin) = (child.stdin.take().expect("piped"), stdin.to_vec());
    thread::spawn(move || to.write_all(&stdin));
    let read = |mut from: Box<dyn Read + Send>| { let (done, data) = std::sync::mpsc::channel(); thread::spawn(move || { let mut all = vec![]; let _ = from.read_to_end(&mut all); let _ = done.send(all); }); data };
    let (out, err) = (read(Box::new(child.stdout.take().expect("piped"))), read(Box::new(child.stderr.take().expect("piped"))));
    let end = Instant::now() + limit;
    let Some(status) = wait(&mut child, end)? else {
        kill_group(child.id());
        let _ = child.wait();
        return Err(io::Error::new(io::ErrorKind::TimedOut, format!("{} does not answer", argv[0])));
    };
    // Something that it left running can still hold the pipes
    let rest = || end.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
    Ok(Output { status, stdout: out.recv_timeout(rest()).unwrap_or_default(), stderr: err.recv_timeout(rest()).unwrap_or_default() })
}

fn wait(child: &mut Child, end: Instant) -> io::Result<Option<std::process::ExitStatus>> {
    let mut pause = Duration::from_millis(1);
    loop {
        if let Some(status) = child.try_wait()? { return Ok(Some(status)) }
        if Instant::now() >= end { return Ok(None) }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

fn kill_group(pid: u32) {
    unsafe extern "C" { fn kill(pid: i32, signal: i32) -> i32; }
    // The child is not reaped yet, so the number is still its own
    unsafe { kill(-(pid as i32), 9); }
}

/// Starts a program that goes on without the window and without the shell, in a unit with this name. Without systemd it
/// is only detached. What it writes goes to the journal, as for programs from the launcher
pub fn start(argv: &[String], name: &str) -> io::Result<()> {
    let mut child = spawn(argv, name, Stdio::inherit())?;
    thread::spawn(move || child.wait());
    Ok(())
}

/// The same for something that should not take long. Says what is wrong if it cannot start or ends with an error within
/// `limit`: the first line that it has written, or how it ended. `None` if it is well or still runs
pub fn attempt(argv: &[String], name: &str, limit: Duration) -> Option<String> {
    // A file and not a pipe: without the shell, the program would be killed when it writes into that
    let file = nameless();
    let stderr = file.as_ref().ok().and_then(|f| f.try_clone().ok()).map_or_else(Stdio::null, Stdio::from);
    let mut child = match spawn(argv, name, stderr) { Ok(child) => child, Err(error) => return Some(error.to_string()) };
    let status = wait(&mut child, Instant::now() + limit).ok()?;
    let Some(status) = status else { thread::spawn(move || child.wait()); return None };
    if status.success() { return None }
    let mut text = vec![];
    if let Ok(mut file) = file { let _ = file.rewind(); let _ = file.take(4096).read_to_end(&mut text); }
    let text = String::from_utf8_lossy(&text);
    Some(text.lines().map(str::trim).find(|l| !l.is_empty()).map_or_else(|| status.to_string(), String::from))
}

/// A file that is gone when nobody has it open any more
fn nameless() -> io::Result<fs::File> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let dir = env::var_os("XDG_RUNTIME_DIR").map_or_else(env::temp_dir, PathBuf::from);
    let path = dir.join(format!("wayland-shell-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let file = fs::OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path)?;
    fs::remove_file(&path)?;
    Ok(file)
}

fn spawn(argv: &[String], name: &str, stderr: Stdio) -> io::Result<Child> {
    let child = command(argv)?.stdin(Stdio::null()).stdout(Stdio::null()).stderr(stderr).process_group(0).spawn().map_err(|e| failed(argv, e))?;
    if let Err(error) = scope(child.id(), name) { eprintln!("no scope for {name}: {error}") }
    Ok(child)
}

/// A unit of its own, so the program does not count as a part of the shell and goes on without it
pub fn scope(pid: u32, name: &str) -> Result<(), glib::Error> {
    let properties = vec![("PIDs", vec![pid].to_variant()), ("Slice", "app.slice".to_variant()), ("CollectMode", "inactive-or-failed".to_variant()), ("Description", name.to_variant())];
    let others: Vec<(String, Vec<(String, glib::Variant)>)> = vec![];
    let unit = (format!("app-wayland_shell-{pid}.scope"), "fail", properties, others).to_variant();
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?.call_sync(Some("org.freedesktop.systemd1"), "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager",
        "StartTransientUnit", Some(&unit), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE).map(|_| ())
}

/// Environment for programs that GLib starts
pub fn context() -> gio::AppLaunchContext {
    let context = gio::AppLaunchContext::new();
    for (name, _) in env::vars_os().filter(|(name, _)| own(name)) { context.unsetenv(name) }
    context
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menus::test::isolated;
    fn argv(all: &[&str]) -> Vec<String> { all.iter().map(|a| a.to_string()).collect() }
    const LONG: Duration = Duration::from_secs(10);

    #[test]
    fn runs_with_input_and_output() {
        isolated();
        let out = run(&argv(&["sh", "-c", "cat; echo no >&2; exit 3"]), b"hello", LONG).expect("run");
        assert_eq!((out.stdout.as_slice(), out.stderr.as_slice(), out.status.code()), (&b"hello"[..], &b"no\n"[..], Some(3)));
        assert!(run(&argv(&["/does/not/exist"]), b"", LONG).expect_err("no such program").to_string().starts_with("/does/not/exist: "));
        assert!(run(&[], b"", LONG).is_err());
    }

    #[test]
    fn is_killed_after_the_limit() {
        isolated();
        let before = Instant::now();
        // With a child of its own that holds the pipe
        let error = run(&argv(&["sh", "-c", "sleep 30 & sleep 30"]), b"", Duration::from_millis(200)).expect_err("too slow");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(before.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn says_why_it_failed() {
        isolated();
        let of = |script: &str| attempt(&argv(&["sh", "-c", script]), "test", LONG);
        assert_eq!(of("echo; echo 'Access denied' >&2; echo more >&2; exit 1").as_deref(), Some("Access denied"));
        assert_eq!(of("exit 0"), None);
        assert_eq!(of("exit 4").as_deref(), Some("exit status: 4"));
        assert_eq!(attempt(&argv(&["sleep", "2"]), "test", Duration::from_millis(50)), None);
        assert!(attempt(&argv(&["/does/not/exist"]), "test", LONG).is_some_and(|e| e.starts_with("/does/not/exist: ")));
    }

    /// The programs that menus call by name, in the place of the real ones: test/fake-bin
    #[test]
    fn fakes_answer() {
        isolated();
        let ask = |all: &[&str]| run(&argv(all), b"", LONG).map(|o| (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned())).expect("fake");
        let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"));
        let config = dir.join("fakes_answer").to_string_lossy().into_owned();
        fs::write(format!("{config}.answers"), "box me box.example.org\n").expect("answers");
        assert_eq!(ask(&["ssh", "-G", "-F", &config, "box"]), (true, "host box\nuser me\nhostname box.example.org\nport 22\n".into()));
        assert!(!ask(&["ssh", "-G", "-F", &config, "other"]).0);
        fs::write(dir.join("rfkill.state"), "blocked unblocked\n").expect("state");
        let soft = || serde_json::from_str::<serde_json::Value>(&ask(&["rfkill", "--json", "--output", "TYPE,SOFT,HARD"]).1).expect("json")["rfkilldevices"][0]["soft"].clone();
        assert_eq!(soft(), "blocked");
        assert!(ask(&["rfkill", "unblock", "bluetooth"]).0);
        assert_eq!(soft(), "unblocked");
        fs::remove_file(dir.join("rfkill.state")).expect("remove");
    }

    /// Needs the systemd of a session, so it is the only one that is not isolated: cargo test -- --ignored
    #[test]
    #[ignore]
    fn own_scope() {
        let mut child = Command::new("sleep").arg("5").spawn().expect("sleep");
        scope(child.id(), "Test of wayland-shell").expect("scope");
        let path = format!("/proc/{}/cgroup", child.id());
        let mut group = String::new();
        for _ in 0..40 {
            group = std::fs::read_to_string(&path).expect("cgroup");
            if group.contains("app-wayland_shell-") { break }
            thread::sleep(Duration::from_millis(25));
        }
        child.kill().expect("kill");
        child.wait().expect("wait");
        assert!(group.contains("app.slice/app-wayland_shell-"), "{group}");
    }
}

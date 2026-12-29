//! The hosts of the SSH configuration
use super::{notify::{Urgency, notify}, run};
use crate::server::Backend;
use gtk4::glib;
use protocol::*;
use serde::Deserialize;
use std::{collections::{HashMap, HashSet}, fs, io, path::{Path, PathBuf}, sync::{Mutex, PoisonError, atomic::{AtomicBool, AtomicUsize, Ordering}}, thread, time::Duration};

/// The menu does not exist until this is true
pub const READY: bool = true;

/// How long ssh may take to say where a host leads to. A `Match exec` of the configuration can be slow
const LIMIT: Duration = Duration::from_secs(2);
/// So many of them at once
const JOBS: usize = 8;

/// `ssh` of settings.json, with the defaults of nix/home-manager.nix
#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Settings { terminal: Vec<String>, remote: Option<String>, plain_hosts: Vec<String>, config_file: Option<String> }
impl Default for Settings { fn default() -> Self { Self { terminal: vec!["xdg-terminal-exec".into()], remote: None, plain_hosts: vec![], config_file: None } } }
impl Settings {
    fn read(from: &serde_json::Value) -> Result<Self, String> {
        // A list would be taken as a value for each key
        let all = if from.is_null() { Self::default() } else if !from.is_object() { return Err("they are no object".into()) } else { Self::deserialize(from).map_err(|error| error.to_string())? };
        if all.terminal.is_empty() { Err("there is no terminal".into()) } else { Ok(all) }
    }
    /// ssh reads its own files unless there is another one, and without those of the system then
    fn ssh(&self, home: &Path, more: &[&str]) -> Vec<String> {
        let file = self.config_file.as_deref().map(|file| ["-F".into(), at_home(file, home)]);
        ["ssh".to_string()].into_iter().chain(file.into_iter().flatten()).chain(more.iter().map(|a| a.to_string())).collect()
    }
    /// The terminal with ssh in it
    fn command(&self, host: &str, home: &Path) -> Vec<String> {
        let plain = self.plain_hosts.iter().any(|h| h == host);
        // After `--`, a name that starts with a dash is no option
        let ssh = if plain { self.ssh(home, &["--", host]) } else { self.ssh(home, &["-t", "--", host]) };
        self.terminal.iter().map(|a| a.replace("{host}", host)).chain(ssh).chain(self.remote.clone().filter(|_| !plain)).collect()
    }
}

fn at_home(path: &str, home: &Path) -> String { path.strip_prefix("~/").map_or_else(|| path.into(), |rest| home.join(rest).to_string_lossy().into_owned()) }

/// The words of a line as ssh takes them apart: quotes can be anywhere, and a `#` only begins a comment where a word would
fn words(line: &str) -> Vec<String> {
    let (mut all, mut letters) = (vec![], line.chars().peekable());
    loop {
        while letters.next_if(|c| c.is_whitespace()).is_some() {}
        if letters.peek().is_none_or(|c| *c == '#') { return all }
        let (mut word, mut quote) = (String::new(), None);
        while let Some(c) = letters.next_if(|c| quote.is_some() || !c.is_whitespace()) {
            match c {
                '\\' if letters.peek().is_some_and(|n| matches!(n, '\\' | '\'' | '"') || *n == ' ' && quote.is_none()) => word.extend(letters.next()),
                '\'' | '"' if quote.is_none() => quote = Some(c),
                _ if quote == Some(c) => quote = None,
                _ => word.push(c),
            }
        }
        all.push(word);
    }
}

/// The keyword in lower case and what is after it. Between them are spaces or one `=`
fn directive(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let rest = line[end..].trim_start();
    Some((line[..end].to_lowercase(), words(rest.strip_prefix('=').unwrap_or(rest)))).filter(|(keyword, _)| !keyword.starts_with('#'))
}

/// `*`, `?` and `[a-z]` as in a shell, where a dot at the start has to be written
fn fits(pattern: &[char], name: &[char]) -> bool {
    match pattern {
        [] => name.is_empty(),
        ['*', rest @ ..] => (0..=name.len()).any(|n| fits(rest, &name[n..])),
        ['?', rest @ ..] => !name.is_empty() && fits(rest, &name[1..]),
        ['[', rest @ ..] if rest.iter().skip(2).any(|c| *c == ']') || rest.get(1) == Some(&']') => {
            let Some((c, name)) = name.split_first() else { return false };
            let not = matches!(rest[0], '!' | '^');
            let rest = &rest[usize::from(not)..];
            // One that is first is no end
            let Some(end) = rest.iter().skip(1).position(|c| *c == ']').map(|p| p + 1) else { return false };
            let (mut set, mut found) = (&rest[..end], false);
            while let Some((from, more)) = set.split_first() {
                (found, set) = match more { ['-', to, more @ ..] => (found || (from..=to).contains(&c), more), _ => (found || from == c, more) };
            }
            found != not && fits(&rest[end + 1..], name)
        }
        [p, rest @ ..] => name.first() == Some(p) && fits(rest, &name[1..]),
    }
}
/// The files of a path with patterns in it, in the order of their names
fn files(path: &str) -> Vec<PathBuf> {
    let mut found = vec![PathBuf::from("/")];
    for part in path.split('/').filter(|part| !part.is_empty()) {
        if !part.contains(['*', '?', '[']) { for path in &mut found { path.push(part) } continue }
        let pattern: Vec<char> = part.chars().collect();
        found = found.iter().flat_map(|dir| {
            let mut names: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
            names.retain(|name| (!name.starts_with('.') || part.starts_with('.')) && fits(&pattern, &name.chars().collect::<Vec<_>>()));
            names.sort();
            names.into_iter().map(|name| dir.join(name)).collect::<Vec<_>>()
        }).collect();
    }
    found.retain(|path| path.is_file());
    found
}

/// All names that are in the configuration, in their order
struct Hosts<'a> { home: &'a Path, /** This machine */ own: &'a str, read: HashSet<PathBuf>, names: Vec<String> }
impl<'a> Hosts<'a> {
    fn of(file: &Path, home: &'a Path, own: &'a str) -> io::Result<Self> {
        let mut hosts = Self { home, own, read: HashSet::new(), names: vec![] };
        match hosts.file(file) { Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error), _ => Ok(hosts) }
    }
    fn file(&mut self, path: &Path) -> io::Result<()> {
        // Each once, so files that include each other have an end
        if !self.read.insert(path.canonicalize()?) { return Ok(()) }
        for line in String::from_utf8_lossy(&fs::read(path)?).lines() {
            match directive(line) {
                Some((keyword, paths)) if keyword == "include" => for path in paths {
                    let path = at_home(&path, self.home);
                    let path = if path.starts_with('/') { path } else { self.home.join(".ssh").join(path).to_string_lossy().into_owned() };
                    // As ssh does it: one that cannot be read is not there
                    for file in files(&path) { let _ = self.file(&file); }
                },
                Some((keyword, names)) if keyword == "host" => for name in names { self.name(name) },
                _ => {}
            }
        }
        Ok(())
    }
    fn name(&mut self, name: String) {
        if name.is_empty() || name.contains(['*', '?']) || name.starts_with('!') || name.strip_suffix(".local").unwrap_or(&name) == self.own { return }
        if !self.names.contains(&name) { self.names.push(name) }
    }
    /// `x.local` is the same as `x`, so it is not shown next to it. It can still be typed
    fn shown(&self) -> Vec<&String> { self.names.iter().filter(|name| !name.strip_suffix(".local").is_some_and(|short| self.names.iter().any(|n| n == short))).collect() }
    /// The names for what was typed, the best one first. Each word has to be in them as it is: letters that are only
    /// somewhere in a name would lead to another machine. A whole name is found even if it is not shown
    fn found(&self, text: &str) -> Vec<&String> {
        let (shown, lower) = (self.shown(), text.to_lowercase());
        let place = |name: &String| {
            if name == text { return Some(0) }
            let own = name.to_lowercase();
            if own == lower { return Some(1) }
            if !shown.contains(&name) { return None }
            lower.split_whitespace().map(|word| own.find(word).map(|at| if at == 0 { 0 } else if own[..at].ends_with(char::is_alphanumeric) { 2 } else { 1 })).sum::<Option<usize>>().map(|sum| sum + 2)
        };
        let mut found: Vec<(usize, &String)> = self.names.iter().filter_map(|name| Some((place(name)?, name))).collect();
        found.sort_by_key(|(place, _)| *place);
        found.into_iter().map(|(_, name)| name).collect()
    }
}

/// `text` is what was typed when the row was found. It comes back as the action, and so says whether the rows were still
/// those of an older text when the user pressed Enter
fn row(host: &str, hint: Option<&String>, text: &str) -> Row { Row { hint: hint.cloned(), actions: vec![Action::new(text, "Connect")], ..Row::new(host, host) } }

/// `user@hostname`, from what `ssh -G` says
fn target(answer: &str) -> Option<String> {
    let of = |key: &str| answer.lines().find_map(|line| line.split_once(' ').filter(|(k, _)| *k == key)).map(|(_, value)| value.trim()).filter(|value| !value.is_empty());
    Some(format!("{}@{}", of("user")?, of("hostname")?))
}

pub fn ssh(window: &Backend) { menu(window, &glib::home_dir(), &glib::host_name()) }

fn menu(window: &Backend, home: &Path, own: &str) {
    let mut view = View { id: "main".into(), columns: 3, input: Input::Query, placeholder: Some("SSH into a Remote…".into()), icon: Icon::name("terminal"), ..Default::default() };
    let show = |view: &View| { window.send(ToShell::View(Box::new(view.clone()))); };
    let fail = |text: String| { window.send(ToShell::Error(Failure { text })); };
    let settings = match Settings::read(&window.settings) {
        Ok(settings) => settings,
        Err(error) => { show(&view); fail(format!("The settings of the SSH menu are wrong: {error}")); while window.next().is_some() {} return }
    };
    let file = PathBuf::from(at_home(settings.config_file.as_deref().unwrap_or("~/.ssh/config"), home));
    let name = file.strip_prefix(home).map_or_else(|_| file.display().to_string(), |rest| format!("~/{}", rest.display()));
    let hosts = match Hosts::of(&file, home, own) {
        Ok(hosts) => hosts,
        Err(error) => { show(&view); fail(format!("Could not read {name}: {error}")); while window.next().is_some() {} return }
    };
    let shown = hosts.shown();
    if shown.is_empty() { view.empty = Some(format!("No hosts in {name}")) } else { view.other = Some(Other::new("typed", "Not in the list", When::Nomatch)) }
    show(&view);
    window.send(ToShell::Rows(shown.iter().map(|host| row(host, None, "")).collect()));
    if !shown.is_empty() { view.busy = true; show(&view) } else { window.send(ToShell::Done(Empty {})); }

    // Those that are not shown come last. Rows are sent again while typing, so what is known of them is kept. Nothing is
    // sent without the lock, or a hint could be for rows that are not there yet
    let all: Vec<&String> = shown.iter().copied().chain(hosts.names.iter().filter(|name| !shown.contains(name))).collect();
    let hints: Mutex<HashMap<&String, String>> = Mutex::default();
    let (next, left, closed) = (AtomicUsize::new(0), AtomicUsize::new(all.len()), AtomicBool::new(false));
    thread::scope(|scope| {
        // Only ssh itself knows where a host leads to, with all patterns and `Match`. The rows do not wait for it
        for _ in 0..JOBS.min(all.len()) {
            scope.spawn(|| while let Some(host) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                if closed.load(Ordering::Relaxed) { return }
                let answer = run::run(&settings.ssh(home, &["-G", "--", host]), b"", LIMIT).ok().filter(|o| o.status.success());
                if let Some(hint) = answer.and_then(|o| target(&String::from_utf8_lossy(&o.stdout))) {
                    let mut hints = hints.lock().unwrap_or_else(PoisonError::into_inner);
                    hints.insert(host, hint.clone());
                    window.send(ToShell::Update(Update { id: host.to_string(), hint: Some(hint), ..Default::default() }));
                }
                if left.fetch_sub(1, Ordering::Relaxed) == 1 { window.send(ToShell::Done(Empty {})); }
            });
        }
        let host = loop {
            match window.next() {
                None | Some(FromShell::Closed(_)) => break None,
                Some(FromShell::Query(typed)) => {
                    let (text, hints) = (typed.text.trim(), hints.lock().unwrap_or_else(PoisonError::into_inner));
                    window.send(ToShell::Set(hosts.found(text).into_iter().map(|host| row(host, hints.get(host), text)).collect()));
                }
                Some(FromShell::Pick(pick)) => {
                    // Enter can be faster than the rows for what was typed. Then the text counts, not the row that was there
                    let text = pick.query.trim();
                    let found = hosts.found(text);
                    let chosen = found.iter().find(|host| ***host == pick.id && pick.action == text).or(found.first());
                    if let Some(host) = chosen { break Some(host.to_string()) }
                    fail(format!("Unknown host: {text}"));
                }
                _ => {}
            }
        };
        closed.store(true, Ordering::Relaxed);
        let Some(host) = host else { return };
        window.send(ToShell::Close(Empty {}));
        // The terminal gets the focus only once the menu has given it up
        while window.next().is_some_and(|event| !matches!(event, FromShell::Closed(_))) {}
        if let Err(error) = run::start(&settings.command(&host, home), &format!("ssh {host}")) { notify("Could not open a terminal", &error.to_string(), "dialog-error", Urgency::Normal) }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menus::test::{Menu, isolated};
    use serde_json::{Value, json};
    use std::env;

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/fixtures/ssh");
    fn home() -> PathBuf { Path::new(DIR).join("home") }
    fn argv(all: &[&str]) -> Vec<String> { all.iter().map(|a| a.to_string()).collect() }

    #[test]
    fn words_of_a_line() {
        for (line, wanted) in [
            ("Host a b", "host: a, b"), ("  hOsT=a", "host: a"), ("Host = a # b", "host: a"), ("HostName\t\"with # inside\" #x", "hostname: with # inside"), ("Host a#b", "host: a#b"), ("Host 'x y' z\"1 2\"", "host: x y, z1 2"),
            (r#"Host a\ b "c\"d" e\f"#, r#"host: a b, c"d, e\f"#), ("Host #", "host: "), ("Host \"\"", "host: "),
        ] {
            let (keyword, words) = directive(line).expect(line);
            assert_eq!(format!("{keyword}: {}", words.join(", ")), wanted, "{line}");
        }
        for nothing in ["", "   ", "# Host a", "#Host a", "Host"] { assert_eq!(directive(nothing), None, "{nothing}") }
    }

    #[test]
    fn patterns_of_files() {
        let of = |pattern: &str, name: &str| fits(&pattern.chars().collect::<Vec<_>>(), &name.chars().collect::<Vec<_>>());
        for (pattern, yes, no) in [("*.conf", "a.conf", "a.conf~"), ("?a*", "xab", "a"), ("[a-c]1", "b1", "d1"), ("[!a-c]1", "d1", "b1"), ("[]x]", "]", "a"), ("a[", "a[", "a"), ("*a*b", "xaxbab", "ba"), ("[a]", "a", "[a]")] {
            assert!(of(pattern, yes), "{pattern} {yes}");
            assert!(!of(pattern, no), "{pattern} {no}");
        }
        let config = home().join(".ssh/conf.d/*.conf").to_string_lossy().into_owned();
        assert_eq!(files(&config).iter().map(|f| f.file_name().expect("a name").to_string_lossy().into_owned()).collect::<Vec<_>>(), ["10-home.conf", "20-work.conf"]);
        assert!(files("/does/not/*/exist").is_empty());
    }

    /// Order, comments, quotes, patterns, includes that go around in a circle, and this machine itself
    #[test]
    fn hosts_of_a_configuration() {
        let home = home();
        let hosts = Hosts::of(&home.join(".ssh/config"), &home, "thishost").expect("hosts");
        assert_eq!(hosts.names, ["alpha", "beta.example.org", "nas.local", "nas", "printer.local", "build", "build-2", "gate", "quoted name", "windows", "windows.local", "-dash", "last"]);
        assert_eq!(hosts.shown(), ["alpha", "beta.example.org", "nas", "printer.local", "build", "build-2", "gate", "quoted name", "windows", "-dash", "last"]);
        assert!(Hosts::of(&home.join("none"), &home, "x").expect("no file is no error").names.is_empty());
        assert!(Hosts::of(&home, &home, "x").is_err());
    }

    /// Enter opens the first one, so it must never be a machine that was not meant
    #[test]
    fn hosts_for_a_text() {
        let home = home();
        let all = ["printer.local", "pi", "pi.local", "nas", "nas.local", "nas.localnet.example", "db-main", "main", "Box", "box", "two words", "words"];
        let hosts = Hosts { home: &home, own: "thishost", read: HashSet::new(), names: argv(&all) };
        for (text, wanted) in [
            ("", "printer.local pi nas nas.localnet.example db-main main Box box two words words"),
            // Known, but not shown, and letters of another one
            ("pi.local", "pi.local"), ("PI.LOCAL", "pi.local"), ("nas.local", "nas.local nas.localnet.example"), ("nas.loc", "nas.localnet.example"), ("pi.loc", ""),
            ("pte", ""), ("ns", ""), ("pi", "pi"), ("in", "printer.local db-main main"), ("main", "main db-main"), ("LOCAL", "printer.local nas.localnet.example"),
            ("box", "box Box"), ("Box", "Box box"), ("main db", "db-main"), ("two words", "two words"), ("words", "words two words"), ("main x", ""),
        ] { assert_eq!(hosts.found(text).into_iter().map(String::as_str).collect::<Vec<_>>().join(" "), wanted, "{text}") }
    }

    #[test]
    fn where_it_leads() {
        assert_eq!(target("host a\nuser me\nhostname box.example.org\nport 22\nuserknownhostsfile x\n").as_deref(), Some("me@box.example.org"));
        for odd in ["", "user me\n", "hostname x\n", "user \nhostname x\n"] { assert_eq!(target(odd), None) }
    }

    #[test]
    fn commands() {
        let of = |settings: Value, host: &str| Settings::read(&settings).expect("settings").command(host, Path::new("/home/me"));
        assert_eq!(of(Value::Null, "box"), argv(&["xdg-terminal-exec", "ssh", "-t", "--", "box"]));
        let settings = json!({"terminal": ["term", "--title=ssh {host}", "-e"], "remote": "echo \"$HOME\"; exec sh", "plainHosts": ["windows"], "configFile": null});
        assert_eq!(of(settings.clone(), "box"), argv(&["term", "--title=ssh box", "-e", "ssh", "-t", "--", "box", "echo \"$HOME\"; exec sh"]));
        assert_eq!(of(settings, "windows"), argv(&["term", "--title=ssh windows", "-e", "ssh", "--", "windows"]));
        assert_eq!(of(json!({"configFile": "~/hosts"}), "box"), argv(&["xdg-terminal-exec", "ssh", "-F", "/home/me/hosts", "-t", "--", "box"]));
        for wrong in [json!({"terminal": []}), json!({"terminal": "foot"}), json!([])] { assert!(Settings::read(&wrong).is_err(), "{wrong}") }
    }

    /// The menu on the made up configuration, with the ssh of test/fake-bin
    #[test]
    fn whole_menu() {
        isolated();
        fn run(window: &Backend) { menu(window, &home(), "thishost") }
        let file = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR")).join("ssh-terminal");
        let (config, terminal) = (home().join(".ssh/config"), format!("{DIR}/terminal"));
        let settings = json!({"terminal": ["sh", terminal, file, "--title=ssh {host}"], "remote": "exec \"$SHELL\" -l", "plainHosts": ["windows", "windows.local"], "configFile": config});
        // `rows` is the text that the rows were for
        let pick = |menu: &mut Menu, id: &str, rows: &str, query: &str| menu.send(FromShell::Pick(Pick { view: "main".into(), id: id.into(), action: rows.into(), query: query.into(), ..Default::default() }));
        let typed = |menu: &mut Menu, text: &str| { menu.send(FromShell::Query(Text { view: "main".into(), text: text.into() })); let ToShell::Set(rows) = menu.expect("rows", |m| matches!(m, ToShell::Set(_))) else { panic!() }; rows };
        let mut menu = Menu::start(run, &[], settings.clone());
        menu.expect("rows", |m| matches!(m, ToShell::Rows(rows) if rows.len() == 11 && rows.iter().all(|r| r.hint.is_none())));
        // `beta.example.org` has no answer, `gate` takes too long
        menu.expect("the end of the hints", |m| matches!(m, ToShell::Done(_)));
        let log = menu.log();
        for (host, hint) in [("alpha", Some("ada@10.0.0.7")), ("nas", Some("root@nas.example.org")), ("windows", Some("tester@windows")), ("beta.example.org", None), ("gate", None)] {
            assert_eq!(log.contains(&format!(r#"{{"update":{{"id":"{host}","#)), hint.is_some(), "{host}\n{log}");
            if let Some(hint) = hint { assert!(log.contains(&format!(r#"{{"update":{{"id":"{host}","hint":"{hint}"}}}}"#)), "{host}\n{log}") }
        }
        // Rows that come again have their hints, also one that was not there before
        let of = |rows: Vec<Row>| rows.into_iter().map(|r| format!("{} {} [{}]", r.title, r.hint.unwrap_or_default(), r.actions[0].id)).collect::<Vec<_>>();
        assert_eq!(of(typed(&mut menu, " Nas ")), ["nas root@nas.example.org [Nas]"]);
        assert_eq!(of(typed(&mut menu, "windows.local")), ["windows.local tester@windows.example.org [windows.local]"]);
        assert_eq!(typed(&mut menu, "").len(), 11);
        assert!(typed(&mut menu, "pnt").is_empty());
        // Text that is no host stays in the window, with whatever row was still there
        for (id, rows, text) in [("", "typed", " nowhere "), ("alpha", "", "nowhere"), ("printer.local", "p", "pnt")] {
            pick(&mut menu, id, rows, text);
            menu.expect("the error", |m| matches!(m, ToShell::Error(e) if e.text == format!("Unknown host: {}", text.trim())));
        }
        menu.send(FromShell::Closed(Closed::default()));
        for (id, rows, query, wanted) in [("alpha", "al", "al", "--title=ssh alpha\nssh\n-F\nCONFIG\n-t\n--\nalpha\nexec \"$SHELL\" -l\n"), ("", "typed", " nas.local ", "--title=ssh nas.local\nssh\n-F\nCONFIG\n-t\n--\nnas.local\nexec \"$SHELL\" -l\n"), ("", "typed", "windows.local", "--title=ssh windows.local\nssh\n-F\nCONFIG\n--\nwindows.local\n")] {
            let _ = fs::remove_file(&file);
            let mut menu = Menu::start(run, &[], settings.clone());
            menu.expect("rows", |m| matches!(m, ToShell::Rows(_)));
            pick(&mut menu, id, rows, query);
            menu.expect("the end", |m| matches!(m, ToShell::Close(_)));
            thread::sleep(Duration::from_millis(50));
            assert!(!file.exists(), "the terminal was there before the window was gone");
            menu.send(FromShell::Closed(Closed::default()));
            for _ in 0..1000 { if file.exists() { break } thread::sleep(Duration::from_millis(5)) }
            assert_eq!(fs::read_to_string(&file).expect("the terminal").replace(&*config.to_string_lossy(), "CONFIG"), wanted);
        }
        // Which one it is: chosen among the rows for this text, or Enter came before those
        for (id, rows, query, wanted) in [("build-2", "build", "build", "build-2"), ("build-2", "b", "build", "build"), ("alpha", "", "windows.local", "windows.local"), ("last", "", "", "last"), ("", "typed", "gat", "gate"), ("nas", "nas", "", "alpha")] {
            let _ = fs::remove_file(&file);
            let mut menu = Menu::start(run, &[], settings.clone());
            menu.expect("rows", |m| matches!(m, ToShell::Rows(_)));
            pick(&mut menu, id, rows, query);
            menu.expect("the end", |m| matches!(m, ToShell::Close(_)));
            menu.send(FromShell::Closed(Closed::default()));
            for _ in 0..1000 { if file.exists() { break } thread::sleep(Duration::from_millis(5)) }
            assert!(fs::read_to_string(&file).expect("the terminal").starts_with(&format!("--title=ssh {wanted}\n")), "{id} [{rows}] {query}");
        }
    }

    #[test]
    fn without_hosts() {
        isolated();
        let mut menu = Menu::start(ssh, &[], json!({"configFile": "/does/not/exist"}));
        menu.expect("the page", |m| matches!(m, ToShell::View(v) if v.empty.as_deref() == Some("No hosts in /does/not/exist") && v.other.is_none()));
        menu.expect("the end", |m| matches!(m, ToShell::Done(_)));
        let mut menu = Menu::start(ssh, &[], Value::Null);
        menu.expect("the page", |m| matches!(m, ToShell::View(v) if v.empty.as_deref() == Some("No hosts in ~/.ssh/config")));
        Menu::start(ssh, &[], json!({"configFile": "/"})).expect("the error", |m| matches!(m, ToShell::Error(e) if e.text.starts_with("Could not read /: ")));
        Menu::start(ssh, &[], json!({"terminal": []})).expect("the error", |m| matches!(m, ToShell::Error(e) if e.text == "The settings of the SSH menu are wrong: there is no terminal"));
    }
}

//! Turn the machine off and what is like it
use super::{bus::{self, Answer, Happened, Pump}, notify::{Urgency, notify}, run};
use crate::server::Backend;
use gtk4::gio;
use protocol::*;
use serde::Deserialize;
use std::time::{Duration, Instant};

/// The menu does not exist until this is true
pub const READY: bool = true;

/// What only some machines can do, and how logind is asked for it. It only answers, nothing happens
const ASKED: [(&str, &str); 2] = [("hibernate", "CanHibernate"), ("bios", "CanRebootToFirmwareSetup")];
/// The window waits 40 ms for its first rows, so they come before that. What has no answer yet is there as well, but
/// cannot be chosen
const FIRST: Duration = Duration::from_millis(30);
/// Then it is taken as a yes
const PATIENCE: Duration = Duration::from_millis(300);

/// `power` of settings.json, with the defaults of nix/home-manager.nix
#[derive(Deserialize)]
#[serde(default)]
struct Settings { lock: Vec<String>, suspend: Vec<String>, hibernate: Vec<String>, shutdown: Vec<String>, reboot: Vec<String>, firmware: Vec<String>, wrap: Vec<String>, entries: Vec<Entry> }
impl Default for Settings {
    fn default() -> Self {
        let argv = |all: &[&str]| all.iter().map(|a| a.to_string()).collect();
        Self {
            lock: argv(&["loginctl", "lock-session"]), suspend: argv(&["systemctl", "suspend"]), hibernate: argv(&["systemctl", "hibernate"]), shutdown: argv(&["systemctl", "poweroff"]),
            reboot: argv(&["systemctl", "reboot"]), firmware: argv(&["systemctl", "reboot", "--firmware-setup"]), wrap: vec![], entries: vec![],
        }
    }
}

/// One tile, and all there is to know about it
#[derive(Deserialize, Default, Debug, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct Entry { id: String, title: String, icon: Option<String>, keywords: Option<String>, /** The question before it runs */ confirm: Option<String>, /** Everything is still there afterwards */ keeps_session: bool, wrap: bool, run: Vec<String> }

/// All that can be offered, in their order, with the commands as they are run
fn entries(settings: &serde_json::Value) -> Result<Vec<Entry>, String> {
    // A list would be taken as a value for each key, and an empty one would be all defaults
    if !settings.is_null() && !settings.is_object() { return Err("they are no object".into()) }
    let Settings { lock, suspend, hibernate, shutdown, reboot, firmware, wrap, entries } = if settings.is_null() { Settings::default() } else { Settings::deserialize(settings).map_err(|error| error.to_string())? };
    let ends = |id: &str, title: &str, run| Entry { id: id.into(), title: title.into(), icon: Some(id.into()), confirm: Some(format!("{title}?")), wrap: true, run, ..Default::default() };
    let keeps = |id: &str, title: &str, run| Entry { confirm: None, wrap: false, keeps_session: true, ..ends(id, title, run) };
    let mut all = vec![
        ends("shutdown", "Shut down", shutdown), ends("reboot", "Reboot", reboot), keeps("suspend", "Suspend", suspend), keeps("hibernate", "Hibernate", hibernate),
        keeps("lockscreen", "Lock screen", lock), ends("bios", "Reboot to BIOS", firmware),
    ];
    // As with rows: a known id replaces what is there. So what is shown is always what runs. What it does not say stays as
    // it was: another title for `shutdown` must not turn off the machine without a question. An empty question is none
    for entry in entries {
        match all.iter_mut().find(|e| e.id == entry.id) {
            Some(old) => *old = Entry { icon: entry.icon.or(old.icon.take()), confirm: entry.confirm.or(old.confirm.is_some().then(|| format!("{}?", entry.title))), keeps_session: entry.keeps_session || old.keeps_session, wrap: entry.wrap || old.wrap, ..entry },
            None => all.push(entry),
        }
    }
    for entry in &mut all {
        if entry.id.is_empty() || entry.title.is_empty() { return Err("an entry has no id or no title".into()) }
        if entry.run.is_empty() { return Err(format!("there is no command for {}", entry.title)) }
        if entry.wrap { entry.run.splice(0..0, wrap.iter().cloned()); }
    }
    Ok(all)
}

/// `off`: it cannot be chosen, or not yet
fn row(entry: &Entry, off: bool) -> Row {
    Row {
        icon: entry.icon.as_deref().and_then(Icon::name), keywords: entry.keywords.clone(), state: [(entry.keeps_session, State::Active), (off, State::Disabled)].into_iter().filter_map(|(on, state)| on.then_some(state)).collect(),
        actions: vec![Action::new("run", &entry.title)],
        ..Row::new(&entry.id, &entry.title)
    }
}

fn view(rows: usize) -> View {
    View {
        id: "main".into(), layout: Layout::Buttons, columns: if rows > 6 { 4 } else { 3 }, search: Search::Title, placeholder: Some("Power Menu…".into()), icon: Icon::name("shutdown"),
        // Only for the words. Text is no command, so nothing is done with it
        other: Some(Other::new("none", "Nothing matches", When::Nomatch)), ..Default::default()
    }
}

/// The question, if it says what it is about. `Are you sure?` does not
fn question(entry: &Entry) -> Option<&str> { entry.confirm.as_deref().filter(|q| q.to_lowercase().contains(&entry.title.to_lowercase())) }

/// `reboot into Windows`: the question has a verb, the title of an entry may be only a name
fn what(entry: &Entry) -> String {
    let mut letters = question(entry).map_or(entry.title.as_str(), |q| q.trim_end_matches('?').trim()).chars();
    // Only the first one, for the sake of BIOS and Windows
    format!("{}{}", letters.next().map(|c| c.to_lowercase().to_string()).unwrap_or_default(), letters.as_str())
}
fn complaint(entry: &Entry) -> String { format!("Could not {}", what(entry)) }

/// The page that asks before it runs. The first answer is the one that was meant, so a second Enter is enough
const ASKS: &str = "confirm";
fn ask(entry: &Entry) -> [ToShell; 2] {
    let placeholder = entry.confirm.as_deref().filter(|_| question(entry).is_none()).unwrap_or("Are you sure?");
    let view = View { id: ASKS.into(), parent: Some("main".into()), columns: 2, placeholder: Some(placeholder.into()), select: Some("yes".into()), ..view(0) };
    let answer = |id: &str, title: &str, icon: Option<Icon>, state| Row { icon, state, actions: vec![Action::new("run", title)], ..Row::new(id, title) };
    let yes = answer("yes", &format!("Yes, {}", what(entry)), entry.icon.as_deref().and_then(Icon::name), vec![]);
    [ToShell::View(Box::new(view)), ToShell::Set(vec![yes, answer("no", "No, cancel", Icon::name("cancel"), vec![State::Active])])]
}

/// Whether the machine can do it. What is only held up by some program right now, or needs a password, is still offered
fn can(bus: Answer<gio::DBusConnection>, service: &str, method: &str) -> bool {
    let answer = bus.and_then(|bus| bus::call(&bus, service, "/org/freedesktop/login1", "org.freedesktop.login1.Manager", method, None, PATIENCE.as_millis() as i32));
    // Without logind nobody knows
    !answer.is_ok_and(|answer| matches!(answer.try_child_value(0).as_ref().and_then(|a| a.str()), Some("no" | "na")))
}

pub fn power(window: &Backend) { Pump::run(window.events.clone(), |pump| menu(window, pump, "org.freedesktop.login1")) }

fn menu(window: &Backend, pump: &Pump<(&'static str, bool)>, logind: &'static str) {
    let all = match entries(&window.settings) {
        Ok(all) => all,
        Err(error) => {
            window.send(ToShell::View(Box::new(view(0))));
            window.send(ToShell::Error(Failure { text: format!("The settings of the power menu are wrong: {error}") }));
            while !matches!(pump.next(None), Happened::Closed) {}
            return
        }
    };
    let page = view(all.len());
    window.send(ToShell::View(Box::new(page.clone())));
    let (start, mut open, mut cannot) = (Instant::now(), ASKED.map(|(id, _)| id).to_vec(), vec![]);
    for (id, method) in ASKED { pump.job(move |bus| (id, can(bus, logind, method))) }
    // Once they are there no tile comes, goes or moves: the same keys always reach the same one, whatever logind says and
    // when
    let mut tiles: Vec<&Entry> = vec![];
    // What the other page asks about. Until the user is back from that, nothing is sent for this one
    let mut asked: Option<&Entry> = None;
    let entry = loop {
        let limit = (!open.is_empty()).then(|| if tiles.is_empty() { FIRST } else { PATIENCE }.saturating_sub(start.elapsed()));
        match pump.next(limit) {
            Happened::Closed => return,
            // A pick can still be from the page before
            Happened::Shell(FromShell::Pick(pick)) => match asked {
                Some(entry) if pick.view == ASKS && pick.id == "yes" => break entry,
                Some(_) if pick.view == ASKS && pick.id == "no" => { window.send(ToShell::Close(Empty {})); return }
                None if pick.view == "main" => match all.iter().find(|e| e.id == pick.id) {
                    Some(entry) if entry.confirm.as_deref().is_some_and(|q| !q.is_empty()) => {
                        asked = Some(entry);
                        for message in ask(entry) { window.send(message); }
                        continue
                    }
                    Some(entry) => break entry,
                    None => continue,
                },
                _ => continue,
            },
            Happened::Shell(FromShell::Back(back)) if asked.is_some() && back.view == ASKS => {
                asked = None;
                window.send(ToShell::View(Box::new(view(tiles.len()))));
            }
            // One that is too late changes nothing, the user may be about to choose
            Happened::Job((id, can)) if open.contains(&id) => {
                open.retain(|o| *o != id);
                if !can { cannot.push(id) }
                if tiles.is_empty() && !open.is_empty() { continue }
            }
            Happened::Time => if !tiles.is_empty() { open.clear() },
            _ => continue,
        }
        if asked.is_some() { continue }
        if tiles.is_empty() {
            tiles = all.iter().filter(|e| !cannot.contains(&e.id.as_str())).collect();
            let fewer = view(tiles.len());
            if fewer != page { window.send(ToShell::View(Box::new(fewer))); }
        }
        window.send(ToShell::Set(tiles.iter().map(|e| row(e, open.contains(&e.id.as_str()) || cannot.contains(&e.id.as_str()))).collect()));
    };
    window.send(ToShell::Close(Empty {}));
    // First the window goes, then what may take a while. Nothing that it could still say would change that
    while !matches!(pump.next(Some(Duration::from_secs(1))), Happened::Closed | Happened::Time) {}
    #[cfg(test)]
    tests::only_fakes(entry);
    // What ends the session can first wait for programs to end, and only then the real command can fail
    let limit = Duration::from_secs(if entry.wrap || !entry.keeps_session { 20 } else { 5 });
    if let Some(error) = run::attempt(&entry.run, &entry.title, limit) { notify(&complaint(entry), &error, "dialog-error", Urgency::Critical) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menus::test::{Menu, Service, isolated_bus};
    use gtk4::glib::prelude::*;
    use serde_json::{Value, json};
    use std::{env, fs, path::PathBuf, thread};

    /// It writes down what it is called with, one line for each call, and does nothing else
    const FAKE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/fixtures/power/command");
    /// In a test nothing else runs, whatever its settings say
    pub fn only_fakes(entry: &Entry) { assert!(entry.run.len() > 3 && entry.run[..2] == ["sh", FAKE] && entry.run[2].starts_with(&env::var("XDG_RUNTIME_DIR").expect("a directory")), "not a fake: {:?}", entry.run) }

    /// All commands that there are, so no default is left. Each test has a file of its own
    fn fakes(test: &str) -> (Value, PathBuf) {
        let file = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR")).join(format!("power-{test}"));
        let _ = fs::remove_file(&file);
        let mut settings: Value = ["lock", "suspend", "hibernate", "shutdown", "reboot", "firmware"].map(|name| (name.to_string(), json!(["sh", FAKE, file, name]))).into_iter().collect::<serde_json::Map<_, _>>().into();
        settings["entries"] = json!([{"id": "other", "title": "Other", "icon": "windows", "keywords": "start the other one", "confirm": "Reboot into Other?", "wrap": true, "run": ["other", "a b"]}, {"id": "exit", "title": "Log out", "run": ["sh", FAKE, file, "exit"]}]);
        settings["wrap"] = json!(["sh", FAKE, file, "wrap"]);
        for entry in entries(&settings).expect("settings") { only_fakes(&entry) }
        (settings, file)
    }
    fn calls(file: &PathBuf) -> String { fs::read_to_string(file).unwrap_or_default() }

    /// Data only, nothing of it is run
    #[test]
    fn rows_of_the_defaults() {
        let all = entries(&Value::Null).expect("defaults");
        assert_eq!(all, entries(&json!({})).expect("the same"));
        let of = |e: &Entry| format!("{} | {} | {} | {} | {}", e.id, e.title, e.confirm.as_deref().unwrap_or("-"), if e.keeps_session { "keeps" } else { "ends" }, e.run.join(" "));
        assert_eq!(all.iter().map(of).collect::<Vec<_>>(), [
            "shutdown | Shut down | Shut down? | ends | systemctl poweroff", "reboot | Reboot | Reboot? | ends | systemctl reboot",
            "suspend | Suspend | - | keeps | systemctl suspend", "hibernate | Hibernate | - | keeps | systemctl hibernate",
            "lockscreen | Lock screen | - | keeps | loginctl lock-session", "bios | Reboot to BIOS | Reboot to BIOS? | ends | systemctl reboot --firmware-setup",
        ]);
        for entry in &all {
            assert!(std::panic::catch_unwind(|| only_fakes(entry)).is_err(), "{} is no fake", entry.id);
            let row = row(entry, false);
            assert_eq!((row.state == [State::Active], entry.confirm.is_some(), row.actions[0].confirm.is_some()), (entry.keeps_session, !entry.keeps_session, false), "{}", entry.id);
            assert_eq!(row.icon, Icon::name(&entry.id));
        }
    }

    #[test]
    fn rows_of_settings() {
        let settings = json!({"lock": ["mylock"], "wrap": ["first", "--now"], "entries": [
            {"id": "windows", "title": "Windows", "icon": "windows", "keywords": "reboot into Windows", "confirm": "Reboot into Windows?", "keepsSession": false, "wrap": true, "run": ["other", "x y"]},
            {"id": "exit", "title": "Log out", "icon": "close", "keywords": "", "confirm": null, "keepsSession": true, "run": ["bye"]},
            {"id": "reboot", "title": "Restart", "run": ["again"]}, {"id": "lockscreen", "title": "Lock", "icon": "key", "confirm": "Lock it?", "run": ["mylock"]}, {"id": "bios", "title": "Firmware", "confirm": "", "run": ["setup"]}]});
        let all = entries(&settings).expect("settings");
        let run = |id: &str| all.iter().find(|e| e.id == id).expect("an entry").run.join("|");
        assert_eq!(all.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["shutdown", "reboot", "suspend", "hibernate", "lockscreen", "bios", "windows", "exit"]);
        assert_eq!((run("shutdown"), run("bios"), run("windows")), ("first|--now|systemctl|poweroff".into(), "first|--now|setup".into(), "first|--now|other|x y".into()));
        assert_eq!((run("lockscreen"), run("suspend"), run("hibernate"), run("exit")), ("mylock".into(), "systemctl|suspend".into(), "systemctl|hibernate".into(), "bye".into()));
        // In the place of a row of ours, which loses its question only if that is said
        assert_eq!((run("reboot"), all[1].title.as_str(), &all[1].icon), ("first|--now|again".into(), "Restart", &Some("reboot".into())));
        assert_eq!(all[1].confirm.as_deref(), Some("Restart?"));
        assert_eq!((all[4].confirm.clone(), all[4].keeps_session, &all[4].icon), (Some("Lock it?".into()), true, &Some("key".into())));
        assert_eq!(all[5].confirm.as_deref(), Some(""));
        let windows = row(&all[6], false);
        assert_eq!((windows.keywords.as_deref(), all[6].confirm.as_deref()), (Some("reboot into Windows"), Some("Reboot into Windows?")));
        assert_eq!((all[7].confirm.clone(), row(&all[7], false).state, row(&all[7], true).state), (None, vec![State::Active], vec![State::Active, State::Disabled]));
        assert_eq!([5, 6, 7, 8].map(|n| view(n).columns), [3, 3, 4, 4]);
    }

    #[test]
    fn wrong_settings_are_no_defaults() {
        for (settings, wanted) in [(json!({"shutdown": "poweroff"}), "expected a sequence"), (json!({"reboot": []}), "no command for Reboot"), (json!({"entries": [{"id": "a", "title": "A"}]}), "no command for A"), (json!({"entries": [{"run": ["a"]}]}), "no id"), (json!([]), "no object")] {
            let error = entries(&settings).expect_err("wrong");
            assert!(error.contains(wanted), "{settings}: {error}");
        }
        isolated_bus();
        let mut menu = Menu::start(power, &[], json!({"shutdown": "poweroff"}));
        menu.expect("the error", |m| matches!(m, ToShell::Error(e) if e.text.starts_with("The settings of the power menu are wrong: ")));
        menu.pick("main", "shutdown", "run");
        menu.send(FromShell::Closed(Closed::default()));
        assert!(!menu.log().contains("Close"));
    }

    #[test]
    fn what_went_wrong() {
        let of = |title: &str, confirm: Option<&str>| complaint(&Entry { title: title.into(), confirm: confirm.map(String::from), ..Default::default() });
        assert_eq!(of("Shut down", Some("Shut down?")), "Could not shut down");
        assert_eq!(of("Reboot to BIOS", Some("Reboot to BIOS?")), "Could not reboot to BIOS");
        assert_eq!(of("Lock screen", None), "Could not lock screen");
        assert_eq!(of("Windows", Some("Reboot into Windows?")), "Could not reboot into Windows");
        assert_eq!(of("Log out", Some("Are you sure?")), "Could not log out");
    }

    #[test]
    fn questions() {
        let of = |title: &str, confirm: &str| {
            let [ToShell::View(view), ToShell::Set(rows)] = ask(&Entry { title: title.into(), confirm: Some(confirm.into()), icon: Some("reboot".into()), ..Default::default() }) else { panic!("no page") };
            assert_eq!((view.parent.as_deref(), view.select.as_deref(), view.columns, view.layout), (Some("main"), Some("yes"), 2, Layout::Buttons));
            assert_eq!(rows.iter().map(|r| (r.id.as_str(), r.state.len())).collect::<Vec<_>>(), [("yes", 0), ("no", 1)]);
            format!("{} {} | {}", view.placeholder.expect("a question"), rows[0].title, rows[1].title)
        };
        assert_eq!(of("Shut down", "Shut down?"), "Are you sure? Yes, shut down | No, cancel");
        assert_eq!(of("Windows", "Reboot into Windows?"), "Are you sure? Yes, reboot into Windows | No, cancel");
        assert_eq!(of("Work", "End all meetings?"), "End all meetings? Yes, work | No, cancel");
    }

    fn start(logind: &'static str, settings: Value) -> Menu {
        // The name of the service is no argument of a menu
        fn yes(window: &Backend) { Pump::run(window.events.clone(), |pump| menu(window, pump, "org.example.LoginYes")) }
        fn no(window: &Backend) { Pump::run(window.events.clone(), |pump| menu(window, pump, "org.example.LoginNo")) }
        fn slow(window: &Backend) { Pump::run(window.events.clone(), |pump| menu(window, pump, "org.example.LoginSlow")) }
        fn late(window: &Backend) { Pump::run(window.events.clone(), |pump| menu(window, pump, "org.example.LoginLate")) }
        fn nobody(window: &Backend) { Pump::run(window.events.clone(), |pump| menu(window, pump, "org.example.LoginNobody")) }
        Menu::start(match logind { "yes" => yes, "no" => no, "slow" => slow, "late" => late, _ => nobody }, &[], settings)
    }
    /// Those that cannot be chosen are in brackets
    fn ids(message: ToShell) -> String { let ToShell::Set(rows) = message else { panic!("no rows") }; rows.iter().map(|r| if r.state.contains(&State::Disabled) { format!("[{}]", r.id) } else { r.id.clone() }).collect::<Vec<_>>().join(" ") }
    const XML: &str = "<node><interface name='org.freedesktop.login1.Manager'><method name='CanHibernate'><arg type='s' direction='out'/></method><method name='CanRebootToFirmwareSetup'><arg type='s' direction='out'/></method></interface></node>";

    /// Only what the machine can do, and only a question for logind
    #[test]
    fn asks_logind() {
        isolated_bus();
        let (settings, file) = fakes("logind");
        const ALL: &str = "shutdown reboot suspend hibernate lockscreen bios other exit";
        let yes = Service::own("org.example.LoginYes", "/org/freedesktop/login1", XML, |method, _| Some((if method == "CanHibernate" { "challenge" } else { "inhibitor-blocked" },).to_variant()));
        // A busy machine can be late with the answers, then there is a `set` before this one
        let everything = |m: &ToShell| matches!(m, ToShell::Set(_)) && ids(m.clone()) == ALL;
        start("yes", settings.clone()).expect("all rows", everything);
        let mut asked: Vec<String> = yes.calls.try_iter().map(|(method, _)| method).collect();
        asked.sort();
        assert_eq!(asked, ["CanHibernate", "CanRebootToFirmwareSetup"]);
        let _no = Service::own("org.example.LoginNo", "/org/freedesktop/login1", XML, |method, _| Some((if method == "CanHibernate" { "na" } else { "no" },).to_variant()));
        let mut menu = start("no", settings.clone());
        // Fewer tiles are in fewer columns
        assert_eq!(ids(menu.expect("rows", |m| matches!(m, ToShell::Set(_)))), "shutdown reboot suspend lockscreen other exit");
        assert_eq!(menu.log().matches(r#""columns":"#).count(), 2);
        assert!(menu.log().contains(r#""columns":3"#));
        start("nobody", settings.clone()).expect("all rows", everything);
        let _slow = Service::own("org.example.LoginSlow", "/org/freedesktop/login1", XML, |_, _| { thread::sleep(Duration::from_secs(3)); Some(("na",).to_variant()) });
        let (mut menu, before) = (start("slow", settings.clone()), Instant::now());
        assert_eq!(ids(menu.expect("the first rows", |m| matches!(m, ToShell::Set(_)))), "shutdown reboot suspend [hibernate] lockscreen [bios] other exit");
        assert!(before.elapsed() < Duration::from_secs(2), "{:?}", before.elapsed());
        assert_eq!(ids(menu.expect("all rows", |m| matches!(m, ToShell::Set(_)))), ALL);
        assert!(before.elapsed() < Duration::from_secs(2), "{:?}", before.elapsed());
        assert_eq!(menu.log().matches(r#""columns":"#).count(), 1);
        // After the first rows: what the machine can do comes to life, the rest stays where it is
        let _late = Service::own("org.example.LoginLate", "/org/freedesktop/login1", XML, |method, _| { thread::sleep(Duration::from_millis(100)); Some((if method == "CanHibernate" { "yes" } else { "no" },).to_variant()) });
        let mut menu = start("late", settings);
        assert_eq!(ids(menu.expect("the first rows", |m| matches!(m, ToShell::Set(_)))), "shutdown reboot suspend [hibernate] lockscreen [bios] other exit");
        const LAST: &str = "shutdown reboot suspend hibernate lockscreen [bios] other exit";
        menu.expect("Hibernate", |m| matches!(m, ToShell::Set(_)) && ids(m.clone()) == LAST);
        thread::sleep(PATIENCE);
        menu.pick("main", "suspend", "run");
        menu.expect("the end", |m| matches!(m, ToShell::Close(_)));
        assert_eq!(menu.log().matches(r#""columns":"#).count(), 1);
        assert_eq!(ids(menu.log().lines().rfind(|l| l.starts_with(r#"{"set":"#)).map(|l| serde_json::from_str(l).expect("rows")).expect("rows")), LAST);
        assert_eq!(calls(&file), "");
    }

    /// Closes first, then runs what was picked, once
    #[test]
    fn runs_the_command() {
        isolated_bus();
        let (settings, file) = fakes("run");
        for (id, wanted) in [("shutdown", "[wrap][sh][FAKE][FILE][shutdown]"), ("reboot", "[wrap][sh][FAKE][FILE][reboot]"), ("bios", "[wrap][sh][FAKE][FILE][firmware]"), ("other", "[wrap][other][a b]"),
            ("suspend", "[suspend]"), ("hibernate", "[hibernate]"), ("lockscreen", "[lock]"), ("exit", "[exit]")] {
            let mut menu = start("nobody", settings.clone());
            menu.expect("rows", |m| matches!(m, ToShell::Set(_)));
            menu.pick("main", "nonsense", "run");
            menu.pick("main", id, "run");
            menu.pick("main", id, "run");
            if ["shutdown", "reboot", "bios", "other"].contains(&id) {
                menu.expect("the question", |m| matches!(m, ToShell::Set(rows) if rows[0].id == "yes"));
                menu.pick("main", "yes", "run");
                thread::sleep(Duration::from_millis(50));
                assert!(!menu.log().contains(r#""close""#), "{id} without an answer");
                menu.pick("confirm", "yes", "run");
            }
            menu.expect("the end", |m| matches!(m, ToShell::Close(_)));
            thread::sleep(Duration::from_millis(50));
            assert_eq!(calls(&file), "", "{id} ran before the window was gone");
            menu.send(FromShell::Closed(Closed::default()));
            let end = Instant::now() + Duration::from_secs(5);
            while calls(&file).is_empty() && Instant::now() < end { thread::sleep(Duration::from_millis(5)) }
            thread::sleep(Duration::from_millis(50));
            assert_eq!(calls(&file).replace(FAKE, "FAKE").replace(&*file.to_string_lossy(), "FILE"), format!("{wanted}\n"));
            fs::remove_file(&file).expect("the file");
        }
        // Back to the tiles, and the other answer
        let mut menu = start("nobody", settings.clone());
        menu.expect("rows", |m| matches!(m, ToShell::Set(_)));
        menu.pick("main", "reboot", "run");
        menu.expect("the question", |m| matches!(m, ToShell::Set(rows) if rows[0].title == "Yes, reboot"));
        menu.send(FromShell::Back(Back { view: "confirm".into() }));
        menu.expect("the page", |m| matches!(m, ToShell::View(view) if view.id == "main"));
        menu.expect("the tiles", |m| matches!(m, ToShell::Set(rows) if rows[0].id == "shutdown"));
        menu.pick("main", "shutdown", "run");
        menu.expect("the other question", |m| matches!(m, ToShell::Set(rows) if rows[0].title == "Yes, shut down"));
        menu.pick("confirm", "no", "run");
        menu.expect("the end", |m| matches!(m, ToShell::Close(_)));
        menu.send(FromShell::Closed(Closed::default()));
        thread::sleep(Duration::from_millis(100));
        assert_eq!(calls(&file), "");
        // Closed without a choice
        let mut menu = start("nobody", settings);
        menu.expect("rows", |m| matches!(m, ToShell::Set(_)));
        menu.send(FromShell::Closed(Closed::default()));
        menu.pick("main", "shutdown", "run");
        thread::sleep(Duration::from_millis(100));
        assert_eq!(calls(&file), "");
    }
}

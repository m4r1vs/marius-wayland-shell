//! A page for each thing that a view, a row or a message can do, to look at and for test/check.sh:
//! `wayland-shell menu pages NAME`. Writes the events it gets to `events` in the runtime directory
use protocol::*;
use std::{env, fs::File, io::Write, path::PathBuf, thread, time::Duration};

/// What a page shows first. Lines of JSON as in PROTOCOL.md, `DIR` is where the pictures are
const PAGES: &[(&str, &str)] = &[
    ("search", r#"
{"view": {"id": "main", "placeholder": "Night Light…", "search": "title", "icon": {"name": "night"}}}
{"rows": [{"id": "off", "title": "Off", "hint": "6500K", "icon": {"name": "all-day"}}, {"id": "warm", "title": "Warmer", "hint": "300K less", "icon": {"name": "candle"}, "keywords": "red"}, {"id": "on", "title": "Evening", "hint": "On", "icon": {"name": "evening"}}]}"#),
    ("query", r#"
{"view": {"id": "q1", "input": "query", "placeholder": "Calculate…", "query": "42 ", "icon": {"name": "calculator"}}}
{"rows": [{"id": "clear", "title": "Another Question", "icon": {"name": "edit"}}, {"id": "next", "title": "Go On", "icon": {"name": "continue"}}]}"#),
    ("hint", r#"
{"view": {"id": "main", "input": "query", "placeholder": "Ask a Question…", "hint": "Answers come from the assistant · start with . for a short one", "icon": {"path": "DIR/face.png"}, "busy": false}}
{"rows": [{"id": "a", "title": "What Is on This Page?", "icon": {"name": "ask"}}, {"id": "b", "title": "Answer the Last Mail", "icon": {"name": "reply"}}]}"#),
    ("large", r#"
{"view": {"id": "main", "input": "query", "placeholder": "Ask Again…", "icon": {"name": "calculator"}, "body": {"caption": "distance to the moon", "text": "384 400 km", "detail": "On average, from center to center"}}}
{"rows": [{"id": "copy", "title": "Copy", "icon": {"name": "copy"}}, {"id": "go", "title": "Continue", "icon": {"name": "continue"}}]}"#),
    ("middle", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Action…", "icon": {"name": "schedule"}, "body": {"icon": {"name": "schedule"}, "state": "active", "caption": "Schedule", "text": "A brief of the morning with the weather & <all> meetings", "detail": "Every weekday at 07:30 · next in 9 h"}}}
{"rows": [{"id": "run", "title": "Run Now", "icon": {"name": "run"}}, {"id": "pause", "title": "Pause", "icon": {"name": "pause"}}, {"id": "delete", "title": "Delete", "icon": {"name": "delete"}, "state": ["urgent"]}]}"#),
    ("long", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Action…", "body": {"icon": {"name": "conversation"}, "state": "urgent", "caption": "Conversation", "text": "LONG", "detail": "Two hours ago"}}}
{"rows": [{"id": "open", "title": "Open", "icon": {"name": "open"}}, {"id": "copy", "title": "Copy", "icon": {"name": "copy"}}, {"id": "pin", "title": "Pin", "icon": {"name": "pin"}}]}"#),
    ("text", r#"
{"view": {"id": "main", "parent": "start", "layout": "text", "input": "none", "placeholder": "Radio Doctor", "icon": {"name": "diagnose"}, "body": {"icon": {"name": "info"}, "caption": "Radio doctor", "text": "awdl0: up\nchannel 6\n  scan   ok   12 ms", "mono": true}}}
{"rows": [{"id": "never", "title": "Never Shown"}]}"#),
    ("values", r#"
{"view": {"id": "main", "input": "query", "placeholder": "Preset, Kelvin or %…", "icon": {"name": "evening"}, "empty": "A preset, 3400 K or 85 %"}}
{"rows": [{"id": "evening", "title": "Evening", "icon": {"name": "dusk"}}, {"id": "night", "title": "Night", "icon": {"name": "night"}}, {"id": "off", "title": "Off", "icon": {"name": "light-off"}}]}"#),
    ("silent", r#"
{"view": {"id": "main", "input": "query", "placeholder": "Only Told…"}}
{"rows": [{"id": "a", "title": "First", "icon": {"name": "note"}}, {"id": "b", "title": "Second", "icon": {"name": "note"}, "state": ["active"]}, {"id": "c", "title": "Third", "icon": {"name": "note"}}]}"#),
    ("always", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Select Folder…", "icon": {"name": "folder"}, "other": {"id": "path", "label": "Use this path", "when": "always", "icon": {"name": "folder-open"}}}}
{"rows": [{"id": "docs", "title": "~/Documents", "icon": {"name": "folder"}}, {"id": "pics", "title": "~/Pictures", "icon": {"name": "folder"}}]}"#),
    ("cards", r#"
{"view": {"id": "main", "layout": "tiles", "columns": 3, "search": "title", "placeholder": "Room or Brightness…", "icon": {"name": "lights"}, "other": {"id": "level", "label": "Set brightness", "when": "number"}}}
{"rows": [{"id": "r1", "title": "Living Room", "subtitle": "Relax", "value": "45 %", "icon": {"name": "light-on"}, "state": ["active"]}, {"id": "r2", "title": "Kitchen 10", "subtitle": "Bright", "value": "100 %", "icon": {"name": "light-on"}, "state": ["active"]}, {"id": "r3", "title": "Bedroom", "value": "Off", "icon": {"name": "light-off"}}, {"id": "r4", "title": "Hall", "subtitle": "Two of three on", "value": "10 %", "icon": {"name": "light-on"}, "state": ["busy"]}]}"#),
    ("set", r#"
{"view": {"id": "main", "columns": 2, "search": "title", "placeholder": "Device or Action…", "icon": {"name": "bluetooth"}}}
{"set": [{"id": "mouse", "title": "Mouse", "hint": "Paired", "icon": {"name": "mouse"}, "section": "Devices"}, {"id": "keys", "title": "Keyboard", "hint": "Paired", "icon": {"name": "keyboard"}, "section": "Devices"}, {"id": "buds", "title": "Earbuds", "hint": "Paired", "icon": {"name": "earbuds"}, "section": "Devices"}, {"id": "power", "title": "Power", "hint": "On", "icon": {"name": "switch-on"}, "section": "Switches"}, {"id": "scan", "title": "Scan", "hint": "Off", "icon": {"name": "switch-off"}, "section": "Switches"}]}"#),
    ("sections", r#"
{"view": {"id": "main", "layout": "tiles", "columns": 4, "search": "title", "placeholder": "Scene or Light…", "icon": {"name": "lights"}}}
{"rows": [{"id": "s1", "title": "Relax", "icon": {"name": "scene"}, "section": "Scenes"}, {"id": "s2", "title": "Read", "icon": {"name": "scene"}, "section": "Scenes", "state": ["active"]}, {"id": "l1", "title": "Lamp", "hint": "45 %", "icon": {"name": "light-on"}, "section": "Lights", "state": ["active"]}, {"id": "l2", "title": "Ceiling", "hint": "Off", "icon": {"name": "light-off"}, "section": "Lights"}, {"id": "l3", "title": "Shelf", "hint": "Off", "icon": {"name": "light-off"}, "section": "Lights"}]}"#),
    ("pictures", r#"
{"view": {"id": "main", "layout": "tiles", "columns": 3, "width": "wide", "search": "title", "placeholder": "Select a Wallpaper…", "icon": {"name": "pictures"}}}"#),
    ("states", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Project or Action…", "icon": {"name": "folder"}}}
{"rows": [{"id": "new", "title": "New Project", "icon": {"name": "add"}, "state": ["quiet"]}, {"id": "p1", "title": "Garden", "hint": "2 h ago", "icon": {"name": "folder"}, "state": ["pinned"]}, {"id": "p2", "title": "A project whose name is so long that it has to be cut before the pin", "hint": "Yesterday", "icon": {"name": "folder"}, "state": ["pinned"]}, {"id": "b1", "title": "Headphones", "hint": "Connecting…", "icon": {"name": "headphones"}, "state": ["busy"]}, {"id": "b2", "title": "Speaker", "hint": "Connected", "icon": {"name": "speaker"}, "state": ["active", "busy"]}, {"id": "v", "title": "Volume", "value": "45 %", "icon": {"name": "volume"}}]}"#),
    ("tiles", r#"
{"view": {"id": "main", "layout": "tiles", "columns": 4, "search": "title", "placeholder": "Headphones", "icon": {"name": "headphones"}}}
{"rows": [{"id": "t1", "title": "Connected", "hint": "Connecting…", "icon": {"name": "connect"}, "state": ["busy"]}, {"id": "t2", "title": "Paired", "hint": "On", "icon": {"name": "link"}, "state": ["active", "pinned"]}, {"id": "t3", "title": "Rename", "icon": {"name": "edit"}, "state": ["quiet"]}, {"id": "t4", "title": "Trusted", "hint": "Off", "icon": {"name": "trusted"}}]}"#),
    ("direct", r#"
{"view": {"id": "device", "parent": "main", "placeholder": "A Device…"}}
{"rows": [{"id": "on", "title": "Connect"}]}"#),
    ("danger", r#"
{"view": {"id": "main", "layout": "tiles", "columns": 3, "search": "title", "placeholder": "Power Menu…", "icon": {"name": "shutdown"}}}
{"rows": [{"id": "lock", "title": "Lock", "icon": {"name": "lockscreen"}, "state": ["active"]}, {"id": "off", "title": "Shut Down", "icon": {"name": "shutdown"}, "actions": [{"id": "open", "label": "Shut down", "confirm": "Shut down?", "danger": true}]}, {"id": "wake", "title": "Wake Up", "icon": {"name": "evening"}, "actions": [{"id": "open", "label": "Wake", "confirm": "Really?"}]}]}"#),
    ("keys", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Search Networks…", "icon": {"name": "wifi-4"}}}
{"rows": [{"id": "home", "title": "Home", "icon": {"name": "wifi-4"}, "hint": "Connected", "state": ["active"], "actions": [{"id": "open", "label": "Connect"}, {"id": "off", "label": "Disconnect", "key": "alt+d"}, {"id": "forget", "label": "Forget", "key": "alt+f", "confirm": "Forget it?", "danger": true}]}, {"id": "cafe", "title": "Café", "icon": {"name": "wifi-2"}}]}"#),
    ("leaves", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Search Networks…", "actions": [{"id": "open", "label": "Connect"}, {"id": "forget", "label": "Forget", "key": "alt+f", "confirm": "Forget it?", "danger": true}]}}
{"rows": [{"id": "gone", "title": "Out of Reach Soon", "icon": {"name": "wifi-1"}}, {"id": "home", "title": "Home", "icon": {"name": "wifi-4"}}, {"id": "cafe", "title": "Café", "icon": {"name": "wifi-2"}}]}"#),
    ("notes", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Try Something…"}}
{"rows": [{"id": "good", "title": "Works", "icon": {"name": "check"}}, {"id": "bad", "title": "Fails", "icon": {"name": "failed"}}, {"id": "same", "title": "Says Nothing", "icon": {"name": "note"}}]}"#),
    ("select", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Late Rows…", "select": "third"}}
{"rows": [{"id": "first", "title": "First"}, {"id": "second", "title": "Second"}]}"#),
    ("alone", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Nothing Here…", "text": "", "empty": ""}}
{"done": {}}"#),
    ("longest", r#"
{"view": {"id": "main", "columns": 2, "search": "title", "placeholder": "LONG", "hint": "LONG", "status": "LONG", "icon": {"name": "note"}, "body": {"icon": {"name": "note"}, "caption": "LONG", "text": "LONG", "detail": "LONG"}, "actions": [{"id": "open", "label": "Open"}, {"id": "more", "label": "LONG", "key": "alt+m", "confirm": "LONG"}]}}
{"rows": [{"id": "a", "title": "LONG", "hint": "LONG", "icon": {"name": "note"}}, {"id": "b", "title": "LONG", "section": "LONG"}]}"#),
    ("folders", r#"
{"view": {"id": "main", "layout": "tiles", "columns": 4, "lines": 2, "search": "title", "placeholder": "Folder or Document…", "icon": {"name": "folder"}}}"#),
    // While it is busy, its picture gets a shape behind it
    ("asks", r#"
{"view": {"id": "main", "input": "query", "placeholder": "Ask a Question…", "icon": {"path": "DIR/face.png"}}}
{"rows": [{"id": "a", "title": "What Is on This Page?", "icon": {"name": "ask"}}]}"#),
    // Can only take a question once the program knows more
    ("late", r#"
{"view": {"id": "ask", "input": "text", "placeholder": "Ask a Question…"}}"#),
    ("secret", r#"
{"view": {"id": "password", "layout": "prompt", "input": "secret", "placeholder": "Password for Café…", "icon": {"name": "lockscreen"}}}"#),
    ("found", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Select Folder…", "icon": {"name": "folder"}, "other": {"id": "path", "label": "Use this path", "when": "always"}}}
{"done": {}}"#),
    // The ones that are found go again
    ("goes", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Select Folder…", "icon": {"name": "folder"}, "other": {"id": "path", "label": "Use this path", "when": "always"}}}
{"rows": [{"id": "docs", "title": "~/Documents"}, {"id": "down", "title": "~/Downloads"}, {"id": "pics", "title": "~/Pictures"}, {"id": "clips", "title": "~/Music and Videos"}]}"#),
    ("leads", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Conversation…"}}
{"rows": [{"id": "reply", "title": "Reply"}, {"id": "copy", "title": "Copy"}, {"id": "pin", "title": "Pin"}]}"#),
    // Registered with this view, so the program only says it again before it has rows
    ("early", r#"
{"view": {"id": "main", "search": "title", "placeholder": "Note…"}}"#),
    ("order", r#"
{"view": {"id": "main", "sort": "none", "placeholder": "Room…", "icon": {"name": "lights"}}}
{"rows": [{"id": "off", "title": "The Small Lamps"}, {"id": "hall", "title": "Hall"}]}"#),
    ("sliders", r##"
{"view": {"id": "main", "search": "title", "placeholder": "Living Room…", "icon": {"name": "lights"}}}
{"rows": [{"id": "desk", "title": "Desk Lamp", "icon": {"name": "light-on", "colors": ["#ffd27d", "#ff8a4c"]}, "state": ["active"], "slider": {"value": 60, "unit": "%", "least": "Off", "label": "Brightness"}}, {"id": "shelf", "title": "Shelf", "icon": {"name": "light-on"}, "state": ["active"], "slider": {"value": 30, "unit": "%", "least": "Off", "label": "Brightness"}}, {"id": "autumn", "title": "Autumn", "icon": {"name": "scene", "colors": ["#d9774b", "#f4c95d", "#8d5b4c"]}}]}"##),
    ("room-cards", r#"
{"view": {"id": "main", "layout": "tiles", "columns": 3, "search": "title", "placeholder": "Select a Room…", "icon": {"name": "lights"}}}
{"rows": [{"id": "r1", "title": "Living Room", "subtitle": "Relax", "icon": {"name": "light-on"}, "state": ["active"], "slider": {"value": 45, "unit": "%", "least": "Off", "label": "Brightness"}}, {"id": "r2", "title": "Kitchen", "subtitle": "Bright", "icon": {"name": "light-on"}, "state": ["active"], "slider": {"value": 100, "unit": "%", "least": "Off", "label": "Brightness"}}, {"id": "r3", "title": "Bedroom", "icon": {"name": "light-off"}, "slider": {"value": 0, "unit": "%", "least": "Off", "label": "Brightness"}}]}"#),
    ("meters", r#"
{"view": {"id": "main", "scan": true, "placeholder": "Devices…", "icon": {"name": "bluetooth"}, "body": {"progress": 0.45, "parts": [{"icon": {"name": "laptop"}, "title": "This PC", "state": "active"}, {"icon": {"name": "headphones", "level": {"value": 0.18, "form": "ring", "low": true}}, "title": "Headphones", "text": "18 %", "state": "active", "link": "done"}, {"icon": {"name": "web"}, "title": "Internet", "text": "Checking…", "link": "busy"}]}}}
{"rows": [{"id": "hp", "title": "Headphones", "hint": "Connected · 18 %", "icon": {"name": "headphones", "level": {"value": 0.18, "form": "ring", "low": true}}, "state": ["active"]}, {"id": "net", "title": "Home Wi-Fi", "hint": "Strong", "icon": {"name": "wifi-4", "level": {"value": 0.85, "form": "signal"}}, "level": {"value": 0.85, "form": "signal"}}, {"id": "dl", "title": "report.pdf", "hint": "60 %", "icon": {"name": "document"}, "progress": 0.6}]}"#),
    ("chart", r#"
{"view": {"id": "main", "follow": true, "search": "title", "placeholder": "Night Light…", "icon": {"name": "evening"}, "body": {"caption": "Solar curve", "text": "4500 K", "chart": {"line": [0.25, 0.25, 0.6, 1.0, 1.0, 0.7, 0.3, 0.25], "now": 0.55, "marks": [{"at": 0.25, "text": "06:30"}, {"at": 0.55, "text": "Now", "strong": true}, {"at": 0.82, "text": "20:15"}]}}}}
{"rows": [{"id": "auto", "title": "Automatic", "hint": "Follows the sun", "icon": {"name": "evening"}, "state": ["active"]}, {"id": "warm", "title": "Warm", "hint": "3500 K", "icon": {"name": "evening"}}, {"id": "off", "title": "Off", "hint": "6500 K", "icon": {"name": "sun"}}]}"#),
    ("diff", r#"
{"view": {"id": "main", "layout": "tiles", "columns": 3, "placeholder": "Translate or Rewrite…", "icon": {"name": "translate"}, "body": {"caption": "Polished · Original note", "text": "We didnt saw did not see any errors in the build.", "marks": [{"from": 3, "to": 12, "mark": "removed"}, {"from": 13, "to": 24, "mark": "added"}]}}}
{"rows": [{"id": "compare", "title": "Compare", "subtitle": "Side by side", "icon": {"name": "compare"}}, {"id": "en", "title": "English", "icon": {"text": "EN"}, "section": "Translate to"}, {"id": "de", "title": "German", "icon": {"text": "DE"}, "section": "Translate to"}, {"id": "polish", "title": "Polish", "icon": {"name": "polish"}, "section": "Rewrite"}, {"id": "slack", "title": "For Slack", "icon": {"name": "slack"}, "section": "Rewrite"}, {"id": "formal", "title": "Formal", "icon": {"name": "formal"}, "section": "Rewrite"}]}"#),
    ("shortcut", r#"
{"view": {"id": "main", "placeholder": "Filter…"}}
{"rows": [{"id": "recent:alpha", "title": "Alpha", "section": "Recent", "state": ["shortcut"]}, {"id": "alpha", "title": "Alpha", "section": "All"}, {"id": "beta", "title": "Beta", "section": "All"}]}"#),
    ("preview", r#"
{"view": {"id": "main", "preview": true, "placeholder": "Merge Requests…", "icon": {"name": "code"}}}
{"rows": [{"id": "mr:1", "title": "Refactor theme tokens", "subtitle": "ui · !42", "steps": [{"state": "done", "label": "build"}, {"state": "done", "label": "test"}, {"state": "failed", "label": "lint"}]}, {"id": "mr:2", "title": "Add battery telemetry", "subtitle": "sys · !43", "steps": [{"state": "done", "label": "build"}, {"state": "running", "label": "test"}, {"state": "waiting", "label": "deploy"}]}]}"#),
    ("markdown-preview", r#"
{"view": {"id": "main", "preview": true, "placeholder": "Notes…", "icon": {"name": "obsidian"}}}
{"rows": [{"id": "n1", "title": "Field Notes", "subtitle": "Journal", "section": "Last 24 Hours"}, {"id": "n2", "title": "German Hyphenation", "subtitle": "Archive", "section": "Last 7 Days"}]}"#),
    ("markdown-text", r#"
{"view": {"id": "main", "layout": "text", "input": "none", "width": "wide", "placeholder": "Answer", "icon": {"name": "message"}}}
"#),
    ("md-file", r#"
{"view": {"id": "main", "preview": true, "placeholder": "Document…", "icon": {"name": "obsidian"}}}
{"rows": [{"id": "doc", "title": "Document", "subtitle": "Markdown"}]}"#),
    ("icons", ""),
];

fn say(line: &str) {
    match serde_json::from_str::<ToShell>(line) { Ok(message) => { send(message); } Err(error) => panic!("{error}: {line}") }
}

/// `85 %` or `3400K`, and what Enter does with it
fn value(text: &str) -> Option<String> {
    let text = text.trim();
    let digits = text.trim_end_matches(['K', 'k', '%']).trim_end();
    let n: u32 = digits.parse().ok()?;
    Some(if text.ends_with('%') || n <= 100 && digits == text { format!("Set brightness to {n} %") } else { format!("Set {n} K") })
}
/// The page `values` searches itself, so it can say what Enter will do: for a value that is the only row, else those with
/// the text in them, first the ones that begin with it
fn values(text: &str) {
    let lines = PAGES.iter().find(|(name, _)| *name == "values").expect("values").1;
    let Some(ToShell::Rows(mut rows)) = lines.lines().filter_map(|l| serde_json::from_str(l).ok()).nth(1) else { panic!("a view and rows") };
    if let Some(title) = value(text) { send(ToShell::Set(vec![Row { icon: Icon::name("check"), ..Row::new("value", title) }])); return }
    let text = text.trim().to_lowercase();
    rows.retain(|row| row.title.to_lowercase().contains(&text));
    rows.sort_by_key(|row| !row.title.to_lowercase().starts_with(&text));
    send(ToShell::Set(rows));
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let page = args.first().map_or("search", String::as_str);
    let run = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"));
    let mut log = File::create(run.join("events")).expect("events");
    let dir = env::var("PAGES_DIR").unwrap_or_else(|_| run.join("pictures").to_string_lossy().into_owned());
    let Some((_, lines)) = PAGES.iter().find(|(name, _)| *name == page) else { send(ToShell::Error(Failure { text: format!("There is no page {page}") })); return events().for_each(drop) };
    let long = (1..=60).map(|i| format!("Sentence {i} of a text that is too long to be seen at once.")).collect::<Vec<_>>().join(" ");
    for line in lines.lines().filter(|l| !l.is_empty()) { say(&line.replace("DIR", &dir).replace("LONG", &long).replace(r#""columns": 4"#, if args.get(1).is_some() { r#""columns": 4, "lines": 2"# } else { r#""columns": 4"# })) }
    match page {
        // First only the names, as from a cache that is not there yet
        "pictures" => {
            let mut names: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("wall")).collect();
            names.sort();
            send(ToShell::Rows(names.iter().map(|n| Row { state: if n.contains("-3") { vec![State::Active, State::Pinned] } else { vec![] }, icon: n.contains("-5").then(|| Icon::name("failed")).flatten(), ..Row::new(n, n.split('.').next().unwrap_or(n)) }).collect()));
            thread::sleep(Duration::from_millis(400));
            for name in names.iter().filter(|n| !n.contains("-5")) { send(ToShell::Update(Update { id: name.clone(), image: Some(PathBuf::from(&dir).join(name)), ..Default::default() })); }
        }
        "select" => { thread::spawn(|| { thread::sleep(Duration::from_millis(500)); send(ToShell::Rows(vec![Row::new("third", "Third"), Row::new("fourth", "Fourth")])); }); }
        // A second, long title and more of them than there is room for
        "folders" => {
            let name = |i: usize| match i % 3 { 0 => format!("Folder {i}"), 1 => format!("Minutes of the meeting about the garden {i}"), _ => format!("A_name_without_any_spaces_that_is_long_{i}") };
            send(ToShell::Rows((1..=22).map(|i| Row { icon: Icon::name(if i % 3 == 0 { "folder" } else { "note" }), hint: (i % 5 == 0).then(|| "Yesterday".into()), ..Row::new(format!("f{i}"), name(i)) }).collect()));
        }
        "late" => { thread::spawn(|| { thread::sleep(Duration::from_millis(900)); say(r#"{"view": {"id": "ask", "input": "query", "placeholder": "Ask a Question…"}}"#) }); }
        "secret" => { thread::spawn(move || {
            thread::sleep(Duration::from_millis(900));
            say(r#"{"view": {"id": "other", "placeholder": "The Radio Is Off"}}"#);
            say(r#"{"row": {"id": "on", "title": "Turn On"}}"#);
            thread::sleep(Duration::from_millis(300));
            say(lines.lines().nth(1).expect("a view"));
        }); }
        "found" => { thread::spawn(|| { thread::sleep(Duration::from_millis(900)); say(r#"{"set": [{"id": "docs", "title": "~/Documents", "icon": {"name": "folder"}}, {"id": "pics", "title": "~/Pictures", "icon": {"name": "folder"}}]}"#) }); }
        "early" => { thread::sleep(Duration::from_millis(25)); say(r#"{"rows": [{"id": "a", "title": "A Note"}, {"id": "b", "title": "Another One"}]}"#) }
        "leaves" => { thread::spawn(|| { thread::sleep(Duration::from_millis(1200)); send(ToShell::Remove(vec!["gone".into()])); }); }
        "markdown-text" => {
            let text = concat!(
                "# Editorial Answer\n\n",
                "The keeper of the northern lamp counted the swells before breakfast, as she had every morning since the autumn storms. ",
                "Inline math $E = mc^2$ sits on the baseline beside **bold**, *italic*, ~~struck~~, and `code`.\n\n",
                "$$\n\\bar{v} = \\frac{1}{n} \\sum_{i=1}^{n} \\frac{d_i}{t_i}\n$$\n\n",
                "> [!TIP]\n> Shared between every menu via `Body.markdown`.\n\n",
                "```rust\nfn greet(name: &str) -> String {\n    format!(\"Hello, {name}!\")\n}\n```\n\n",
                "| Mode | Power | Runtime |\n|:--|--:|--:|\n| Saver | 6 W | 11 h |\n| Balanced | 11 W | 6 h |\n"
            );
            send(ToShell::View(Box::new(View {
                id: "main".into(),
                layout: Layout::Text,
                input: Input::None,
                width: Width::Wide,
                placeholder: Some("Editorial Answer".into()),
                icon: Icon::name("message"),
                body: Some(Body {
                    caption: Some("Shared Markdown renderer".into()),
                    text: Some(text.into()),
                    markdown: true,
                    ..Default::default()
                }),
                ..Default::default()
            })));
            send(ToShell::Done(Empty {}));
        }
        "icons" => {
            send(ToShell::View(Box::new(View { id: "main".into(), columns: 3, placeholder: Some("Icon…".into()), ..Default::default() })));
            let names: std::collections::BTreeMap<String, String> = serde_json::from_str(include_str!("../../../daemon/src/icons.json")).expect("icons");
            send(ToShell::Rows(names.keys().map(|n| Row { icon: Icon::name(n), ..Row::new(n, n) }).collect()));
        }
        _ => {}
    }
    let mut back = false;
    for event in events() {
        writeln!(log, "{}", serde_json::to_string(&event).expect("json")).expect("events");
        if let (FromShell::Query(typed), "values") = (&event, page) { values(&typed.text) }
        if let (FromShell::Select(sel), "chart") = (&event, page) {
            let (temp, line) = match sel.id.as_str() {
                "warm" => ("3500 K", vec![0.35, 0.35, 0.35, 0.35, 0.35, 0.35, 0.35, 0.35]),
                "off" => ("6500 K", vec![1.0; 8]),
                _ => ("4500 K", vec![0.25, 0.25, 0.6, 1.0, 1.0, 0.7, 0.3, 0.25]),
            };
            send(ToShell::View(Box::new(View {
                id: "main".into(), follow: true, search: Search::Title, placeholder: Some("Night Light…".into()), icon: Icon::name("evening"),
                body: Some(Body {
                    caption: Some("Solar curve".into()), text: Some(temp.into()),
                    chart: Some(Chart { line, now: 0.55, marks: vec![ChartMark { at: 0.25, text: "06:30".into(), strong: false }, ChartMark { at: 0.55, text: "Now".into(), strong: true }, ChartMark { at: 0.82, text: "20:15".into(), strong: false }] }),
                    ..Default::default()
                }),
                ..Default::default()
            })));
        }
        if let (FromShell::Select(sel), "preview") = (&event, page) {
            match sel.id.as_str() {
                "mr:2" => send(ToShell::Preview(Box::new(Preview {
                    id: "mr:2".into(),
                    caption: Some("Pipeline #89 · Running".into()),
                    title: Some("Add battery telemetry".into()),
                    facts: vec![Fact { icon: None, label: Some("Branch".into()), value: "feat/battery".into() }],
                    entries: vec![
                        Entry { title: "build".into(), state: Progress::Done, hint: Some("0:28".into()), since: None, section: Some("Build".into()) },
                        Entry { title: "unit-tests".into(), state: Progress::Running, hint: Some("0:12".into()), since: None, section: Some("Test".into()) },
                        Entry { title: "deploy".into(), state: Progress::Waiting, hint: None, since: None, section: Some("Deploy".into()) },
                    ],
                    ..Default::default()
                }))),
                _ => send(ToShell::Preview(Box::new(Preview {
                    id: "mr:1".into(),
                    caption: Some("Pipeline #88 · Failed".into()),
                    title: Some("Refactor theme tokens".into()),
                    facts: vec![Fact { icon: None, label: Some("Branch".into()), value: "theme-tokens".into() }, Fact { icon: Icon::name("checked"), label: None, value: "2 of 3 passed".into() }],
                    entries: vec![
                        Entry { title: "build".into(), state: Progress::Done, hint: Some("0:31".into()), since: None, section: Some("Build".into()) },
                        Entry { title: "test".into(), state: Progress::Done, hint: Some("1:05".into()), since: None, section: Some("Test".into()) },
                        Entry { title: "lint".into(), state: Progress::Failed, hint: Some("0:14".into()), since: None, section: Some("Test".into()) },
                    ],
                    text: Some("$ cargo clippy -- -D warnings\nerror: unused variable `accent`\n  --> src/theme.rs:14:9\n".into()),
                    mono: true,
                    find: vec!["unused".into()],
                    ..Default::default()
                }))),
            };
        }
        if let (FromShell::Select(sel), "markdown-preview") = (&event, page) {
            let (title, caption, facts, text, find) = match sel.id.as_str() {
                "n2" => (
                    "German Hyphenation",
                    "Archive  ·  Edited 3 days ago",
                    vec![Fact { icon: None, label: Some("Sprache".into()), value: "Deutsch".into() }],
                    concat!(
                        "Die Überprüfung der Energieversorgung im Dauerbetrieb zeigt eine gleichmäßige Entladungskurve ",
                        "ohne plötzliche Spannungseinbrüche. Mit ==Hervorhebungen==, [[Projekte/Notizen|Verweisen]] und #hardware/akku.\n\n",
                        "> [!CAUTION]\n> Keine ungesicherten Werte übernehmen.\n"
                    ),
                    vec![],
                ),
                _ => (
                    "Field Notes",
                    "Journal  ·  Edited 2 h ago",
                    vec![
                        Fact { icon: None, label: None, value: "#editorial #design".into() },
                        Fact { icon: Icon::name("checked"), label: None, value: "1 of 2 done".into() },
                    ],
                    concat!(
                        "Notes with **bold**, *italic*, ==highlighted==, `inline_code`, $x^2 + y^2 = r^2$, [[Harbour|harbour log]], and #notes/daily.\n\n",
                        "- [x] Verify native math layout\n- [ ] Check hyphenated justification\n\n",
                        "> [!NOTE]\n> Callouts and quotes match the editorial stylesheet.\n\n",
                        "```sh\n# Print the tide table\nfor day in mon tue wed; do\n  echo \"$day\"\ndone\n```\n\n",
                        "| Column | Value |\n|:--|--:|\n| Height | 4.2 m |\n| Swell | calm |\n\n",
                        "![Local diagram](face.png)\n\n",
                        "![Blocked remote](https://example.org/blocked.png)\n"
                    ),
                    vec!["highlighted".into()],
                ),
            };
            let mut images = std::collections::BTreeMap::new();
            let face = PathBuf::from(&dir).join("face.png");
            if face.is_file() { images.insert("face.png".into(), face); }
            send(ToShell::Preview(Box::new(Preview {
                id: sel.id.clone(),
                caption: Some(caption.into()),
                title: Some(title.into()),
                facts,
                text: Some(text.into()),
                markdown: true,
                find,
                images,
                ..Default::default()
            })));
        }
        if let (FromShell::Select(sel), "md-file") = (&event, page) {
            let file_path = args.get(1).cloned().unwrap_or_default();
            let content = std::fs::read_to_string(&file_path).unwrap_or_else(|e| format!("Failed to read {file_path}: {e}"));
            let title = PathBuf::from(&file_path).file_name().and_then(|n| n.to_str()).unwrap_or("Document").to_string();
            send(ToShell::Preview(Box::new(Preview {
                id: sel.id.clone(),
                caption: Some(title),
                text: Some(content),
                markdown: true,
                ..Default::default()
            })));
        }
        // Two pages, opened on the second one
        if let (FromShell::Back(_), "direct") = (&event, page) { say(r#"{"view": {"id": "main", "placeholder": "All Devices…"}}"#); say(r#"{"set": [{"id": "in", "title": "A Device"}]}"#) }
        let FromShell::Pick(pick) = &event else { continue };
        match (page, pick.id.as_str()) {
            ("diff", "compare") => say(r#"{"view": {"id": "main", "layout": "tiles", "columns": 3, "placeholder": "Translate or Rewrite…", "icon": {"name": "translate"}, "body": {"caption": "German", "text": "Wir haben keine Fehler im Build gesehen.", "before": {"caption": "Original", "text": "We did not see any errors in the build."}}}}"#),
            ("direct", "in") => { say(lines.lines().nth(1).expect("a view")); say(r#"{"set": [{"id": "on", "title": "Connect"}]}"#) }
            ("query", "clear") => say(r#"{"view": {"id": "q1", "input": "query", "placeholder": "Calculate…", "query": ""}}"#),
            ("query", _) => { say(r#"{"view": {"id": "q2", "parent": "q1", "input": "query", "placeholder": "Go On…", "query": "7 * "}}"#); say(r#"{"row": {"id": "end", "title": "End"}}"#) }
            // A device that was found, one that is connected and first, and one that is gone
            ("set", "keys") => say(r#"{"set": [{"id": "buds", "title": "Earbuds", "hint": "Connected", "icon": {"name": "earbuds"}, "section": "Devices", "state": ["active"]}, {"id": "new", "title": "Speaker", "hint": "New", "icon": {"name": "speaker"}, "section": "Devices"}, {"id": "keys", "title": "Keyboard", "hint": "Paired", "icon": {"name": "keyboard"}, "section": "Devices"}, {"id": "power", "title": "Power", "hint": "On", "icon": {"name": "switch-on"}, "section": "Switches"}]}"#),
            ("set", "power") => say(r#"{"set": [{"id": "buds", "title": "Earbuds", "icon": {"name": "earbuds"}}, {"id": "scan", "title": "Scan", "icon": {"name": "switch-off"}}]}"#),
            // Gone, and there again
            ("goes", "docs") if !back => {
                back = true;
                say(r#"{"set": [{"id": "pics", "title": "~/Pictures"}]}"#);
                thread::spawn(|| { thread::sleep(Duration::from_millis(400)); say(r#"{"set": [{"id": "docs", "title": "~/Documents"}, {"id": "pics", "title": "~/Pictures"}]}"#) });
            }
            ("goes", "down") => say(r#"{"set": [{"id": "docs", "title": "~/Documents"}, {"id": "pics", "title": "~/Pictures"}]}"#),
            ("goes", "clips") => say(r#"{"remove": ["clips"]}"#),
            ("leads", _) => { say(r#"{"view": {"id": "ask", "parent": "main", "search": "title", "placeholder": "Nothing Here…"}}"#); say(r#"{"done": {}}"#) }
            ("select", _) => say(r#"{"view": {"id": "main", "search": "title", "placeholder": "Late Rows…", "select": "first"}}"#),
            ("asks", _) => say(&r#"{"view": {"id": "main", "input": "query", "placeholder": "Ask a Question…", "busy": true, "icon": {"path": "DIR/face.png"}}}"#.replace("DIR", &dir)),
            ("longest", _) => { let mut text = long.clone(); text.push_str(&"w".repeat(400)); send(ToShell::Error(Failure { text })); }
            ("notes", "good") => say(r#"{"note": {"text": "Copied"}}"#),
            ("notes", "bad") => say(r#"{"error": {"text": "Could not connect: it is out of reach"}}"#),
            ("notes", _) => {}
            _ => { send(ToShell::Close(Empty {})); }
        }
    }
}

//! Bluetooth with devices that are made up but as slow as real ones: a back end like the later ones.
//! Not the real thing, so that a test cannot disconnect anything.
use protocol::*;
use std::{collections::BTreeMap, sync::{Arc, Mutex}, thread, time::Duration};

#[derive(Clone)]
struct Device { name: &'static str, icon: &'static str, battery: Option<u8>, connected: bool, paired: bool, trusted: bool, working: Option<&'static str> }
struct Controller { on: bool, scan: bool, devices: BTreeMap<&'static str, Device> }
type Shared = Arc<Mutex<(Controller, Option<String>)>>;

fn wait(ms: u64) { thread::sleep(Duration::from_millis(ms)) }
fn switch(id: &str, title: &str, icon: &str, on: bool) -> Row {
    Row { hint: Some(if on { "On" } else { "Off" }.into()), icon: Icon::name(icon), state: if on { vec![State::Active] } else { vec![] }, ..Row::new(id, title) }
}
fn device(id: &str, d: &Device) -> Row {
    let hint = match (d.working, d.connected, d.battery) {
        (Some(working), ..) => working.into(),
        (_, true, Some(battery)) => format!("Connected · {battery}%"),
        (_, true, None) => "Connected".into(),
        _ if d.paired => "Paired".into(),
        _ => "New".into(),
    };
    Row { hint: Some(hint), icon: Icon::name(d.icon), state: if d.connected { vec![State::Active] } else { vec![] },
        actions: vec![Action::new("open", "Details"), Action { key: Some("alt+c".into()), ..Action::new("toggle", "Connect") }], ..Row::new(id, d.name) }
}

fn main_page(shared: &Shared, select: Option<String>) {
    let mut lock = shared.lock().unwrap();
    lock.1 = None;
    let c = &lock.0;
    let base = View { id: "main".into(), icon: Icon::name("bluetooth"), select, columns: 2, ..Default::default() };
    if !c.on {
        send(ToShell::View(Box::new(View { id: "off".into(), layout: Layout::Tiles, accent: Accent::Off, columns: 1, placeholder: Some("Bluetooth Is Off".into()), icon: Icon::name("disconnect"), ..base })));
        send(ToShell::Row(Row { icon: Icon::name("bluetooth"), ..Row::new("power", "Turn on") }));
        return;
    }
    let connected = c.devices.values().filter(|d| d.connected).count();
    send(ToShell::View(Box::new(View { placeholder: Some("Device or Action…".into()), status: Some(format!("{connected} connected")), busy: c.scan, ..base })));
    let mut rows: Vec<Row> = c.devices.iter().map(|(id, d)| device(id, d)).collect();
    rows.extend([switch("power", "Power", "switch-on", true), switch("scan", "Scan", "refresh", c.scan)]);
    send(ToShell::Rows(rows));
}
fn device_page(shared: &Shared, id: &str) {
    let mut lock = shared.lock().unwrap();
    lock.1 = Some(id.into());
    let Some(d) = lock.0.devices.get(id) else { return };
    send(ToShell::View(Box::new(View { id: "device".into(), parent: Some("main".into()), layout: Layout::Tiles, columns: 4, input: Input::Filter, placeholder: Some(d.name.into()),
        status: Some(d.battery.map_or(id.into(), |b| format!("{b}% · {id}"))), icon: Icon::name(d.icon), busy: d.working.is_some(), ..Default::default() })));
    send(ToShell::Rows(tiles(d)));
}
fn tiles(d: &Device) -> Vec<Row> {
    let mut connect = switch("connected", "Connected", "connect", d.connected);
    if let Some(working) = d.working { connect.hint = Some(working.into()) }
    vec![connect, switch("paired", "Paired", "link", d.paired), switch("trusted", "Trusted", "trusted", d.trusted), Row { icon: Icon::name("back"), ..Row::new("back", "Back") }]
}

/// Like the real one: seconds, while everything else can still be used
fn toggle(shared: &Shared, id: String) {
    let change = |f: &dyn Fn(&mut Device)| {
        let mut lock = shared.lock().unwrap();
        let page = lock.1.clone();
        let Some((key, d)) = lock.0.devices.iter_mut().find(|(k, _)| **k == id) else { return false };
        f(d);
        match page.as_deref() { None => { send(ToShell::Row(device(key, d))); } Some(open) if open == id => { send(ToShell::Rows(tiles(d))); } _ => {} }
        d.connected
    };
    if shared.lock().unwrap().0.devices.get(id.as_str()).is_none_or(|d| d.working.is_some()) { return }
    let was = change(&|d| d.working = Some(if d.connected { "Disconnecting…" } else { "Connecting…" }));
    wait(1800);
    if id == "44:01" { change(&|d| d.working = None); send(ToShell::Error(Failure { text: "Could not connect to MX Keys: it is out of reach".into() })); return }
    change(&|d| { d.working = None; d.connected = !was; d.paired = true });
    let connected = shared.lock().unwrap().0.devices.values().filter(|d| d.connected).count();
    if shared.lock().unwrap().1.is_none() { send(ToShell::View(Box::new(View { id: "main".into(), icon: Icon::name("bluetooth"), columns: 2, placeholder: Some("Device or Action…".into()), status: Some(format!("{connected} connected")), ..Default::default() }))); }
}

fn main() {
    let d = |name, icon, battery, connected| Device { name, icon, battery, connected, paired: true, trusted: true, working: None };
    let devices = BTreeMap::from([("11:01", d("Galaxy Buds", "headphones", Some(80), true)), ("22:01", d("MX Master 3S", "mouse", Some(55), true)),
        ("33:01", d("Pixel 11", "phone", None, false)), ("44:01", d("MX Keys", "keyboard", None, false)), ("55:01", d("Living Room Speaker", "speaker", None, false))]);
    let shared: Shared = Arc::new(Mutex::new((Controller { on: true, scan: false, devices }, None)));
    // bluetoothctl needs a while for all devices
    wait(300);
    main_page(&shared, None);
    { let shared = shared.clone(); thread::spawn(move || loop {
        wait(3000);
        let mut lock = shared.lock().unwrap();
        let here = lock.1.is_none() && lock.0.on;
        if let Some(d) = lock.0.devices.get_mut("11:01") && let Some(b) = &mut d.battery { *b = b.saturating_sub(1).max(5); if here && d.connected && d.working.is_none() { send(ToShell::Update(Update { id: "11:01".into(), hint: device("11:01", d).hint, ..Default::default() })); } }
    }); }
    for event in events() {
        let open = shared.lock().unwrap().1.clone();
        match event {
            FromShell::Back(_) => main_page(&shared, open),
            FromShell::Pick(pick) => match (pick.id.as_str(), open) {
                ("back", _) => main_page(&shared, open_id(&shared)),
                ("power", _) => { wait(200); let on = { let c = &mut shared.lock().unwrap().0; c.on = !c.on; c.on }; main_page(&shared, on.then(|| "power".into())) }
                ("scan", _) => {
                    let on = { let c = &mut shared.lock().unwrap().0; c.scan = !c.scan; c.scan };
                    main_page(&shared, Some("scan".into()));
                    if on { let shared = shared.clone(); thread::spawn(move || for (id, name) in [("66:01", "Kitchen TV"), ("77:01", "WH-1000XM6"), ("88:01", "Unknown Device")] {
                        wait(700);
                        let mut lock = shared.lock().unwrap();
                        if !lock.0.scan { return }
                        let new = Device { name, icon: "bluetooth", battery: None, connected: false, paired: false, trusted: false, working: None };
                        if lock.1.is_none() { send(ToShell::Row(device(id, &new))); }
                        lock.0.devices.insert(id, new);
                    }); }
                }
                ("connected", Some(id)) => { let shared = shared.clone(); thread::spawn(move || toggle(&shared, id)); }
                (id, None) if pick.action == "toggle" => { let (shared, id) = (shared.clone(), id.to_string()); thread::spawn(move || toggle(&shared, id)); }
                (id, None) => device_page(&shared, id),
                _ => {}
            },
            _ => {}
        }
    }
}
fn open_id(shared: &Shared) -> Option<String> { shared.lock().unwrap().1.clone() }

//! Devices of BlueZ. `Menu` knows what BlueZ has and what the user looks at, and makes the whole page from that again after
//! each change, so a page is never older than the last signal. It does nothing itself: what is to be done are `Order`s,
//! which `bluetooth` carries out in threads, as all of them can take long.
use super::{bus::{self, *}, here, notify::{self, Urgency}, run};
use crate::server::Backend;
use gtk4::{gio, glib::{self, variant::ObjectPath}, prelude::*};
use protocol::*;
use std::{collections::{BTreeMap, BTreeSet}, thread, time::{Duration, Instant}};

/// The menu does not exist until this is true
pub const READY: bool = true;

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const AGENTS: &str = "org.bluez.AgentManager1";
const AGENT: &str = "/wayland_shell/agent";
const AGENT_XML: &str = "<node><interface name='org.bluez.Agent1'><method name='Release'/><method name='Cancel'/>
    <method name='RequestPinCode'><arg type='o' direction='in'/><arg type='s' direction='out'/></method><method name='DisplayPinCode'><arg type='o' direction='in'/><arg type='s' direction='in'/></method>
    <method name='RequestPasskey'><arg type='o' direction='in'/><arg type='u' direction='out'/></method><method name='DisplayPasskey'><arg type='o' direction='in'/><arg type='u' direction='in'/><arg type='q' direction='in'/></method>
    <method name='RequestConfirmation'><arg type='o' direction='in'/><arg type='u' direction='in'/></method><method name='RequestAuthorization'><arg type='o' direction='in'/></method>
    <method name='AuthorizeService'><arg type='o' direction='in'/><arg type='s' direction='in'/></method></interface></node>";

const NOT_RUNNING: &str = "Bluetooth is not running";
const NO_ADAPTER: &str = "No Bluetooth adapter found";
const HARD: &str = "Bluetooth is blocked by a hardware switch";
/// How long a device may need to pair before it asks for a code. People need longer to type one
const PAIRING: Duration = Duration::from_secs(30);
/// Only if BlueZ itself never answers. It gives up on a code after a minute
const NEVER: i32 = 180_000;
/// The property that shows a discovery
const SCAN: &str = "Discovering";
/// Nobody tells when a switch is moved, so it is asked for as long as that is what the page says
const AGAIN: Duration = Duration::from_secs(2);
/// Signals come in groups, like an adapter and then all of its devices. The window gets the end of a group, or this much later
const GROUP: Duration = Duration::from_millis(15);
const GROUP_END: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Block { No, Soft, Hard }

/// What a device is busy with
#[derive(Debug, Clone, Copy, PartialEq)]
enum Doing { Connecting, Disconnecting, Pairing { connect: bool }, Forgetting }

struct Work {
    doing: Doing, since: Instant,
    /// It has asked for a code, so the user decides how long it takes
    asked: bool,
    /// Why it does not work, if we know better than BlueZ. An empty one is what the user wanted
    why: Option<String>,
    /// It was paired just now, and this connects what it can do
    paired: bool,
    /// The device as it was, as BlueZ can lose it while it pairs
    about: Interfaces,
}

/// What the agent was asked, about the device at `path`
#[derive(Debug, Clone, PartialEq)]
struct Question { path: String, kind: Kind }
#[derive(Debug, Clone, PartialEq)]
enum Kind { Confirm(String), Allow, Pin, Passkey, Show { code: String, typed: usize } }

#[derive(Debug, PartialEq)]
enum Reply { Yes, Pin(String), Passkey(u32), Rejected, Canceled }

/// What has to be done outside of the menu
#[derive(Debug, PartialEq)]
enum Order {
    AskBlock, TurnOn, Scan(bool),
    Set { path: String, property: &'static str, on: bool },
    Bond(String), Connect(String), Disconnect(String), Forget(String), CancelPairing(String),
    Answer(Reply), Notify(String),
}
/// How it went
enum Done { Block(Block), On(Result<(), String>), Scan(bool, Answer<()>), Set(String, &'static str, Answer<()>), Device(String, Answer<()>) }

#[derive(Debug, Clone, PartialEq)]
enum At { Main, Device(String) }

enum Service { Asking, Gone(String), There }

struct Menu {
    service: Service,
    objects: Objects,
    /// Paths of devices in the order in which they came, so new ones are at the end
    seen: Vec<String>,
    /// Always the same one if there are several
    adapter: Option<String>,
    /// Why there is no adapter or one that is off. `None` if that is not known
    block: Option<Block>,
    asking: bool,
    /// The adapter is being turned on or off
    turning: Option<bool>,
    /// The discovery is ours
    scan: bool,
    /// Switches that BlueZ has not answered yet, by path and property. Until then nobody knows what another press means
    setting: BTreeSet<(String, &'static str)>,
    /// By the path of the device
    work: BTreeMap<String, Work>,
    question: Option<Question>,
    at: At,
    closed: bool,
    select: Option<String>,
    /// The rows are other ones than when something was typed
    afresh: bool,
    /// The user looks for something new, which is first then. `Some(true)` until there is something to select
    hunting: Option<bool>,
    /// How close the new ones are, in steps that do not flicker
    near: BTreeMap<String, usize>,
    /// The device that could not be connected, until something else is tried
    failed: Option<String>,
    /// What the window has
    view: Option<View>,
    rows: Vec<Row>,
    out: Vec<ToShell>,
    orders: Vec<Order>,
}

struct Device { address: String, name: String, named: bool, icon: &'static str, connected: bool, bonded: bool, trusted: bool, battery: Option<u8>, near: Option<usize> }

fn yes(of: Option<&Properties>, name: &str) -> Option<bool> { of?.get(name)?.get() }
fn text(of: Option<&Properties>, name: &str) -> Option<String> { of?.get(name)?.get() }

/// Words for how close a device is, by its signal in dBm. From the first number on it is the next one
const NEAR: [&str; 3] = ["Further away", "Near", "Very close"];
const STEPS: [i16; 2] = [-70, -50];
/// So much more than a step it has to be to get over it
const SURE: i16 = 4;
/// The row that stands where the next device will be
const LOOKING: &str = "looking";

/// What turns the direction of the text around it. Names of devices and networks can have it in them
pub(super) fn turns(c: char) -> bool { matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') }
/// A device can send any name: without what is no text
fn clean(name: &str) -> String { name.chars().filter(|c| !c.is_control() && !turns(*c)).collect::<String>().trim().into() }
/// For a sentence, which has to stay one: a name can have 248 bytes, and what a service says can be of any length
pub(super) fn brief(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= most { text } else { format!("{}…", text.chars().take(most - 1).collect::<String>().trim_end()) }
}
/// With the longest usual reason this is still one line in the window
const NAME: usize = 28;
pub(super) const REASON: usize = 100;

fn icon(name: &str) -> &'static str {
    match name {
        "audio-headset" | "audio-headphones" => "headphones",
        name if name.starts_with("audio-") => "speaker",
        "input-keyboard" => "keyboard",
        "input-mouse" | "input-tablet" => "mouse",
        "input-gaming" => "gamepad",
        "phone" => "phone",
        "computer" => "laptop",
        _ => "bluetooth",
    }
}

impl Device {
    fn new(about: &Interfaces) -> Self {
        let d = about.get(DEVICE);
        let address = text(d, "Address").unwrap_or_default();
        // Without a name, the alias is the address with dashes
        let name = Some(clean(&text(d, "Alias").or(text(d, "Name")).unwrap_or_default())).filter(|n| !n.is_empty() && *n != address.replace(':', "-"));
        Self {
            named: name.is_some(), name: name.unwrap_or_else(|| address.clone()), address, icon: icon(&text(d, "Icon").unwrap_or_default()),
            connected: yes(d, "Connected") == Some(true), trusted: yes(d, "Trusted") == Some(true),
            // An old BlueZ does not tell the difference
            bonded: yes(d, "Bonded").or(yes(d, "Paired")) == Some(true),
            battery: about.get(BATTERY).and_then(|b| b.get("Percentage")?.get()), near: None,
        }
    }
    fn id(&self) -> String { format!("device:{}", self.address) }

    fn level(&self) -> Option<Level> { self.battery.filter(|_| self.connected).map(Level::battery) }
    /// This computer, the device, and what is between them
    fn line(&self, doing: Option<Doing>, failed: bool) -> Vec<Part> {
        let link = match doing { Some(Doing::Connecting | Doing::Pairing { .. }) => Link::Busy, _ if failed => Link::Failed, _ if self.connected && !matches!(doing, Some(Doing::Disconnecting | Doing::Forgetting)) => Link::Done, _ => Link::Open };
        let title = doing.map_or(if self.connected { "Connected" } else if failed { "No connection" } else { "Not connected" }, Doing::text);
        let icon = Icon { level: self.level().filter(|_| link == Link::Done), ..Icon::name(self.icon).unwrap_or_default() };
        let text = icon.level.as_ref().map(|_| format!("{}% battery", self.battery.unwrap_or(0)));
        let state = match link { Link::Done => State::Active, Link::Failed => State::Urgent, Link::Busy => State::Other, _ => State::Disabled };
        vec![here(), Part { icon: Some(icon), title: Some(title.into()), text, state, link }]
    }

    fn row(&self, doing: Option<Doing>) -> Row {
        let (hint, state) = match (self.connected, self.bonded, self.battery) {
            (true, true, Some(battery)) => (format!("Connected · {battery}%"), Some(State::Active)),
            (true, true, None) => ("Connected".into(), Some(State::Active)),
            (true, false, _) => ("Connected · Unbonded".into(), Some(State::Urgent)),
            (false, true, _) => ("Paired".into(), None),
            (false, false, _) => ("New".into(), None),
        };
        let mut icon = Icon::name(self.icon);
        if let Some(icon) = &mut icon { icon.level = self.level() }
        let (section, level, hint) = if !self.bonded && !self.connected {
            let level = self.near.map(|near| Level::signal([0.4, 0.7, 1.0][near]));
            let hint = doing.map_or_else(|| self.near.map_or(hint, |near| NEAR[near].into()), |d| d.text().into());
            ("Nearby", level, hint)
        } else {
            ("Devices", None, doing.map_or(hint, |d| d.text().into()))
        };
        Row {
            hint: Some(hint), icon, level, section: Some(section.into()),
            state: state.into_iter().chain(doing.map(|_| State::Busy)).collect(), ..Row::new(self.id(), &self.name)
        }
    }

    fn tiles(&self, doing: Option<Doing>) -> Vec<Row> {
        // The one that was used shows what happens, the other one has to wait for that
        let first = matches!(doing, Some(Doing::Connecting | Doing::Disconnecting | Doing::Pairing { connect: true }));
        let busy = |mut row: Row, mine: bool| {
            match doing {
                Some(doing) if first == mine => { row.hint = Some(doing.text().into()); row.state.push(State::Busy) }
                Some(_) => row.state.push(State::Disabled),
                None => {}
            }
            row
        };
        let forget = Action { confirm: Some("Forget it?".into()), danger: true, ..Action::new("forget", "Forget") };
        let paired = Row { actions: if self.bonded { vec![forget] } else { vec![] }, ..switch("paired", "Paired", "link", self.bonded) };
        vec![busy(switch("connected", "Connected", "connect", self.connected), true), busy(paired, false), switch("trusted", "Trusted", "trusted", self.trusted)]
    }
}

impl Doing {
    fn text(self) -> &'static str { match self { Self::Connecting => "Connecting…", Self::Disconnecting => "Disconnecting…", Self::Pairing { .. } => "Pairing…", Self::Forgetting => "Forgetting…" } }
}

fn switch(id: &str, title: &str, icon: &str, on: bool) -> Row {
    Row { hint: Some(if on { "On" } else { "Off" }.into()), icon: Icon::name(icon), state: if on { vec![State::Active] } else { vec![] }, ..Row::new(id, title) }
}

/// Why something did not work, as the end of a sentence
fn reason(fault: &Fault) -> String {
    if fault.absent() { return NOT_RUNNING.into() }
    if fault.late() { return "it does not answer".into() }
    let text = ["br-connection-", "le-connection-"].iter().find_map(|start| fault.text.strip_prefix(start)).unwrap_or(&fault.text);
    match (fault.name.strip_prefix("org.bluez.Error.").unwrap_or_default(), text) {
        (_, "page-timeout" | "Host is down") | ("ConnectionAttemptFailed", _) => "it is turned off or too far away",
        (_, "timeout" | "Connection timed out") | ("AuthenticationTimeout", _) => "it does not answer",
        (_, "profile-unavailable") => "nothing on this computer can use it",
        (_, "sdp-search" | "gatt-browsing") => "it does not say what it can do",
        (_, "refused" | "Connection refused") | ("AuthenticationRejected", _) => "it has refused",
        (_, "aborted-by-remote" | "abort-by-remote") => "it has ended the connection",
        (_, "aborted-by-local" | "abort-by-local" | "canceled") => "it was cancelled",
        // It was not us, as we know that ourselves
        ("AuthenticationCanceled", _) => "it has ended the pairing",
        (_, "busy" | "already-connected") | ("InProgress" | "Busy", _) => "it is busy with another connection",
        (_, "concurrent-connection-limit") => "too many devices are connected",
        (_, "adapter-not-powered") | ("NotReady", _) => "Bluetooth is off",
        (_, "key-missing") => "it has forgotten this computer. Forget it here too and pair again",
        (_, "not-supported") | ("NotSupported", _) => "this computer cannot do that",
        ("AuthenticationFailed", _) => "it did not accept the pairing",
        ("Blocked", _) => "it is blocked",
        ("DoesNotExist", _) => "it is gone",
        (_, "") => return fault.name.clone(),
        _ => return brief(text, REASON),
    }.into()
}
/// The same for the adapter, which is no device that is connected
fn trouble(fault: &Fault) -> String {
    if matches!(fault.name.as_str(), "org.bluez.Error.InProgress" | "org.bluez.Error.Busy") { "Bluetooth is busy".into() } else { reason(fault) }
}

impl Menu {
    fn new() -> Self {
        Self { service: Service::Asking, objects: BTreeMap::new(), seen: vec![], adapter: None, block: None, asking: false, turning: None, scan: false, setting: BTreeSet::new(), work: BTreeMap::new(), question: None, at: At::Main,
            closed: false, select: None, afresh: false, hunting: None, near: BTreeMap::new(), failed: None, view: None, rows: vec![], out: vec![], orders: vec![] }
    }

    // ---- What there is

    fn adapter(&self) -> Option<&Properties> { self.objects.get(self.adapter.as_ref()?)?.get(ADAPTER) }
    fn is(&self, property: &str) -> bool { yes(self.adapter(), property) == Some(true) }
    fn powered(&self) -> bool { self.is("Powered") }
    fn device(&self, path: &str) -> Option<Device> {
        self.objects.get(path).filter(|o| o.contains_key(DEVICE)).or_else(|| self.work.get(path).map(|w| &w.about)).map(Device::new).map(|d| Device { near: self.near.get(path).copied(), ..d })
    }
    fn sets(&self, path: &str, property: &'static str) -> bool { self.setting.contains(&(path.to_string(), property)) }
    fn gone(&self) -> bool { matches!(self.service, Service::Gone(_)) }
    fn doing(&self, path: &str) -> Option<Doing> { self.work.get(path).map(|w| w.doing) }

    /// Connected ones, then paired ones, then what a scan has found, there with those last that nobody can recognize
    fn devices(&self) -> Vec<(&String, Device)> {
        let mut all: Vec<_> = self.seen.iter().filter_map(|path| Some((path, self.device(path)?))).collect();
        // Among the new ones the closest is most likely the one that somebody holds next to the computer
        let far = |d: &Device| NEAR.len() - d.near.map_or(0, |n| n + 1);
        all.sort_by_key(|(_, d)| if d.connected { (0, 0) } else if d.bonded { (1, 0) } else { (if d.named { 2 } else { 3 }, far(d)) });
        all
    }

    /// BlueZ was asked for everything
    fn load(&mut self, found: Answer<Objects>) {
        match found {
            Ok(objects) => { self.service = Service::There; self.objects = objects }
            Err(fault) => {
                self.objects.clear();
                // Also if the unit that the bus wants to start is not there
                let gone = fault.absent() || fault.name.contains("systemd1") || fault.name.contains("Spawn");
                self.service = Service::Gone(if gone { NOT_RUNNING.into() } else { format!("Bluetooth does not work: {}", reason(&fault)) });
            }
        }
        self.changed();
    }

    /// Returns whether everything has to be loaded again
    fn signal(&mut self, signal: Signal) -> bool {
        match signal {
            Signal::Service(true) => return true,
            Signal::Service(false) => { self.objects.clear(); self.service = Service::Gone(NOT_RUNNING.into()) }
            Signal::Added { path, interfaces } => self.objects.entry(path).or_default().extend(interfaces),
            Signal::Removed { path, interfaces } => if let Some(object) = self.objects.get_mut(&path) {
                object.retain(|name, _| !interfaces.contains(name));
                if !object.contains_key(DEVICE) && !object.contains_key(ADAPTER) { self.objects.remove(&path); }
            },
            Signal::Changed { path, interface, now, gone } => if let Some(properties) = self.objects.get_mut(&path).and_then(|o| o.get_mut(&interface)) {
                properties.retain(|name, _| !gone.contains(name));
                properties.extend(now);
            },
            Signal::Other { .. } => return false,
        }
        self.changed();
        false
    }

    /// What follows from other objects
    fn changed(&mut self) {
        if self.adapter().is_none() {
            // One that is on, if there are several
            let all: Vec<_> = self.objects.iter().filter_map(|(path, object)| Some((path, object.get(ADAPTER)?))).collect();
            self.adapter = all.iter().find(|(_, a)| yes(Some(a), "Powered") == Some(true)).or(all.first()).map(|(path, _)| path.to_string());
        }
        let ours = |object: &Interfaces| object.get(DEVICE).is_some_and(|d| text(Some(d), "Adapter") == self.adapter);
        let new: Vec<String> = self.objects.iter().filter(|(path, object)| ours(object) && !self.seen.contains(path)).map(|(path, _)| path.clone()).collect();
        let seen = self.seen.iter().filter(|path| self.work.contains_key(*path) || self.objects.get(*path).is_some_and(ours)).cloned().chain(new).collect();
        self.seen = seen;
        let now: BTreeMap<String, i16> = self.objects.iter().filter_map(|(path, o)| Some((path.clone(), o.get(DEVICE)?.get("RSSI")?.get()?))).collect();
        self.near = now.into_iter().map(|(path, signal)| {
            let step = |signal: i16| STEPS.iter().filter(|from| signal >= **from).count();
            let last = self.near.get(&path).copied();
            // Between the two it stays what it was
            let near = last.map_or(step(signal), |last| last.clamp(step(signal - SURE), step(signal + SURE)));
            (path, near)
        }).collect();
        if self.powered() { self.block = None } else {
            (self.hunting, self.failed) = (None, None);
            (self.scan, self.question, self.at) = (false, None, At::Main);
            // Why it is off or not there
            if matches!(self.service, Service::There) && self.block.is_none() { self.ask_block() }
        }
        if let At::Device(path) = &self.at && !self.seen.contains(path) {
            (self.at, self.afresh) = (At::Main, true);
            // The page still has its name
            let name = self.view.as_ref().filter(|v| v.id.starts_with("device:")).and_then(|v| v.placeholder.clone()).unwrap_or_else(|| "The device".into());
            if !self.closed { self.fail(format!("{} is not there any more", brief(&name, NAME))) }
        }
    }
    fn ask_block(&mut self) { if !std::mem::replace(&mut self.asking, true) { self.orders.push(Order::AskBlock) } }

    // ---- What the user sees

    fn page(&self) -> (View, Vec<Row>) {
        let plain = View { id: "main".into(), icon: Icon::name("bluetooth"), search: Search::Title, ..Default::default() };
        let main = View { placeholder: Some("Device or Action…".into()), columns: 2, ..plain.clone() };
        let says = |text: &str| (View { id: "message".into(), accent: Accent::Off, icon: Icon::name("disconnect"), input: Input::None, placeholder: Some("Bluetooth".into()), empty: Some(text.into()), ..plain.clone() }, vec![]);
        let (there, on, turning_on) = (self.adapter().is_some(), self.powered(), self.turning == Some(true));
        match &self.service {
            Service::Gone(text) => return says(text),
            Service::Asking => return (View { busy: true, ..main }, vec![]),
            Service::There if on => {}
            _ if self.block == Some(Block::Hard) => return says(HARD),
            _ if !there && !turning_on && self.block == Some(Block::No) => return says(NO_ADAPTER),
            // It can still be blocked, which is not known yet
            _ if !there && !turning_on && self.block.is_none() => return (View { busy: true, ..main }, vec![]),
            _ => {
                let (hint, state) = if turning_on { (Some("Turning on…".into()), vec![State::Busy]) } else { (None, vec![]) };
                let row = Row { icon: Icon::name("bluetooth"), hint, state, ..Row::new("power-on", "Turn on") };
                return (View { id: "off".into(), layout: Layout::Tiles, columns: 1, accent: Accent::Off, icon: Icon::name("disconnect"), placeholder: Some("Bluetooth Is Off".into()), busy: turning_on, ..plain }, vec![row]);
            }
        }
        if let Some(question) = &self.question { return self.code(question, plain) }
        if let At::Device(path) = &self.at && let Some(d) = self.device(path) {
            let doing = self.doing(path);
            let mut tiles = d.tiles(doing);
            if self.sets(path, "Trusted") { tiles[2].state.push(State::Busy) }
            let body = Body { parts: d.line(doing, self.failed.as_ref() == Some(path)), ..Default::default() };
            return (View { id: d.id(), parent: Some("main".into()), layout: Layout::Tiles, columns: 3, icon: Icon::name(d.icon), busy: doing.is_some(), status: Some(d.address.clone()), placeholder: Some(d.name.clone()), body: Some(body), ..plain }, tiles);
        }
        let devices = self.devices();
        let connected = devices.iter().filter(|(_, d)| d.connected).count();
        let status = if connected > 0 { format!("{connected} connected") } else { "None connected".into() };
        let scan = self.scan || self.is("Discovering");
        let mut power = switch("power-off", "Power", "switch-on", true);
        if self.turning == Some(false) { (power.hint, power.state) = (Some("Turning off…".into()), vec![State::Busy]) }
        let waits = |property| self.adapter.as_ref().is_some_and(|path| self.sets(path, property));
        let switches = [("scan", "Scan", scan, waits(SCAN)), ("pairable", "Pairable", self.is("Pairable"), waits("Pairable")), ("discoverable", "Discoverable", self.is("Discoverable"), waits("Discoverable"))];
        let switches = [power].into_iter().chain(switches.map(|(id, title, on, waits)| {
            let mut row = switch(id, title, if on { "switch-on" } else { "switch-off" }, on);
            if waits { row.state.push(State::Busy) }
            row
        })).map(|row| Row { section: Some("Switches".into()), ..row });
        let (mut new, mut known): (Vec<Row>, Vec<Row>) = (vec![], vec![]);
        for (path, d) in &devices { if d.bonded || d.connected { &mut known } else { &mut new }.push(d.row(self.doing(path))) }
        if scan { new.push(Row { icon: Icon::name("find"), hint: Some("Put yours in pairing mode".into()), section: Some("Nearby".into()), state: vec![State::Busy, State::Quiet], ..Row::new(LOOKING, "Looking for devices…") }) }
        let rows = if self.hunting.is_some() { new.into_iter().chain(known).chain(switches).collect() } else { known.into_iter().chain(new).chain(switches).collect() };
        (View { status: Some(status), busy: scan, scan, ..main }, rows)
    }

    /// The page for what the agent was asked
    fn code(&self, question: &Question, plain: View) -> (View, Vec<Row>) {
        let (name, id, icon) = self.device(&question.path).map_or(("the device".into(), String::new(), "bluetooth"), |d| (d.name.clone(), d.id(), d.icon));
        let view = View { id: format!("code:{id}"), parent: Some(id), icon: Icon::name(icon), placeholder: Some(format!("Pair with {name}")), ..plain };
        let name = brief(&name, NAME);
        let answers = |yes: &str| vec![Row { icon: Icon::name("check"), ..Row::new("yes", yes) }, Row { icon: Icon::name("cancel"), ..Row::new("no", "No") }];
        let body = |caption: String, code: &str, detail: Option<String>| Some(Body { caption: Some(caption), text: Some(code.into()), detail, size: Size::Large, ..Default::default() });
        match &question.kind {
            Kind::Confirm(code) => (View { body: body(format!("Does {name} show the same code?"), code, None), ..view }, answers("Yes, they match")),
            Kind::Allow => (View { body: Some(Body { text: Some(format!("{name} wants to pair")), ..Default::default() }), ..view }, answers("Allow")),
            Kind::Pin | Kind::Passkey => {
                let text = if question.kind == Kind::Pin { "It is in the manual of the device, often 0000 or 1234" } else { "The device shows it" };
                (View { layout: Layout::Prompt, input: Input::Text, placeholder: Some(format!("Code for {name}…")), text: Some(text.into()), icon: Icon::name("key"), ..view }, vec![])
            }
            Kind::Show { code, typed } => {
                let detail = match typed { 0 => "And press Enter there".into(), n => format!("{}{}", "●".repeat((*n).min(code.len())), "○".repeat(code.len().saturating_sub(*n))) };
                (View { layout: Layout::Text, input: Input::None, busy: true, body: body(format!("Type this code on {name}"), code, Some(detail)), ..view }, vec![])
            }
        }
    }

    /// Tells the window what is different now
    fn show(&mut self) {
        if self.closed { return self.out.clear() }
        let (view, rows) = self.page();
        // Once, and only one with a name. From then on the selection is the user's
        if self.hunting == Some(true) && view.id == "main" && let Some((_, first)) = self.devices().iter().find(|(_, d)| !d.bonded && !d.connected && d.named) {
            (self.hunting, self.select) = (Some(false), Some(first.id()));
        }
        let id = self.view.as_ref().map(|old| old.id.clone());
        // From a page that was about the adapter, all of it begins again
        if view.id == "main" && id.as_ref().is_some_and(|id| ["off", "message"].contains(&id.as_str())) { (self.afresh, self.select) = (true, rows.first().map(|row| row.id.clone())) }
        let (select, query) = (self.select.take(), std::mem::take(&mut self.afresh).then(String::new));
        // An error comes after the page that it is about
        let errors = std::mem::take(&mut self.out);
        // Not without a reason, as it takes back a question
        if self.view.as_ref() != Some(&view) || select.is_some() || query.is_some() { self.out.push(ToShell::View(Box::new(View { select, query, ..view.clone() }))) }
        // Those of another page are gone with it
        if id.as_ref() != Some(&view.id) { self.rows.clear() }
        if rows != self.rows { self.out.push(ToShell::Set(rows.clone())) }
        // The shell takes an error for the end of what it was busy with
        if !errors.is_empty() { self.out.extend(errors.into_iter().chain(view.busy.then(|| ToShell::View(Box::new(view.clone()))))) }
        (self.view, self.rows) = (Some(view), rows);
    }

    /// In the window, or as a notification if that is gone. Without BlueZ the page itself says why nothing works
    fn fail(&mut self, text: String) { if self.closed { self.orders.push(Order::Notify(text)) } else if !self.gone() { self.out.push(ToShell::Error(Failure { text })) } }

    // ---- What the user does

    /// Not for something that was sent before the page was another one
    fn sees(&self, view: &str) -> bool { self.view.as_ref().is_some_and(|v| v.id == view) }

    fn pick(&mut self, pick: &Pick) {
        if !self.sees(&pick.view) { return }
        if self.question.is_some() { return self.answer(if pick.id == "yes" { Reply::Yes } else { Reply::Rejected }) }
        // What was typed was to find this one, and would hide the others: what a scan finds, or what else a device can do
        (self.afresh, self.select) = (true, Some(pick.id.clone()));
        match (pick.id.as_str(), self.at.clone(), self.adapter.clone()) {
            ("power-on", ..) if self.turning.is_none() => { self.turning = Some(true); self.orders.push(Order::TurnOn) }
            // One that is connected without being paired is paired, not disconnected: BlueZ rejects those sooner or later
            ("connected", At::Device(path), _) => if let Some(d) = self.device(&path) {
                self.start(&path, match (d.bonded, d.connected) { (true, true) => Doing::Disconnecting, (true, false) => Doing::Connecting, _ => Doing::Pairing { connect: true } });
            },
            ("paired", At::Device(path), _) => {
                let bonded = self.device(&path).is_some_and(|d| d.bonded);
                // Only if that is what the tile has asked about
                if bonded == (pick.action == "forget") { self.start(&path, if bonded { Doing::Forgetting } else { Doing::Pairing { connect: false } }) }
            }
            ("trusted", At::Device(path), _) => { let on = !self.device(&path).is_some_and(|d| d.trusted); self.set(path, "Trusted", on) }
            (id, At::Main, _) if id.starts_with("device:") => {
                let path = self.devices().into_iter().find(|(_, d)| d.id() == id).map(|(path, _)| path.clone());
                if let Some(path) = path { self.at = At::Device(path); self.select = Some("connected".into()) }
            }
            ("power-off", At::Main, Some(path)) if self.turning.is_none() => { self.turning = Some(false); self.orders.push(Order::Set { path, property: "Powered", on: false }) }
            ("scan", At::Main, Some(path)) => if self.setting.insert((path, SCAN)) { self.orders.push(Order::Scan(!(self.scan || self.is(SCAN)))) },
            ("pairable", At::Main, Some(path)) => self.set(path, "Pairable", !self.is("Pairable")),
            ("discoverable", At::Main, Some(path)) => self.set(path, "Discoverable", !self.is("Discoverable")),
            _ => {}
        }
    }

    /// Not again before there is an answer
    fn set(&mut self, path: String, property: &'static str, on: bool) {
        if self.setting.insert((path.clone(), property)) { self.orders.push(Order::Set { path, property, on }) }
    }

    fn start(&mut self, path: &str, doing: Doing) {
        let Some(about) = self.objects.get(path).filter(|_| !self.work.contains_key(path)).cloned() else { return };
        self.failed = None;
        self.work.insert(path.into(), Work { doing, since: Instant::now(), asked: false, why: None, paired: false, about });
        let path = path.to_string();
        self.orders.push(match doing { Doing::Connecting => Order::Connect(path), Doing::Disconnecting => Order::Disconnect(path), Doing::Pairing { .. } => Order::Bond(path), Doing::Forgetting => Order::Forget(path) });
    }

    fn back(&mut self, view: &str) {
        if !self.sees(view) { return }
        if self.question.is_some() { return self.answer(Reply::Canceled) }
        self.failed = None;
        let At::Device(path) = std::mem::replace(&mut self.at, At::Main) else { return };
        self.select = self.device(&path).map(|d| d.id());
    }

    fn submit(&mut self, view: &str, typed: &str) {
        if !self.sees(view) { return }
        let (kind, typed) = (self.question.as_ref().map(|q| q.kind.clone()), typed.trim());
        match kind {
            Some(Kind::Pin) if (1..=16).contains(&typed.len()) => self.answer(Reply::Pin(typed.into())),
            Some(Kind::Pin) => self.fail("A code has 1 to 16 letters or digits".into()),
            Some(Kind::Passkey) => match typed.parse().ok().filter(|_| typed.len() <= 6 && typed.bytes().all(|b| b.is_ascii_digit())) {
                Some(code) => self.answer(Reply::Passkey(code)),
                None => self.fail("This code has up to 6 digits and nothing else".into()),
            },
            _ => {}
        }
    }

    // ---- Pairing with a code

    /// Something that BlueZ wants from the agent. `None` if it gets its answer later. Where no other program has an agent,
    /// BlueZ makes ours the default one, which it also asks about devices that come by themselves. Those get the answer that
    /// they would get without us: only what was started here is asked about or allowed
    fn asked(&mut self, method: &str, args: &glib::Variant) -> Option<Reply> {
        let arg = |n: usize| (args.n_children() > n).then(|| args.child_value(n));
        let words = |n| arg(n).and_then(|v| v.str().map(String::from)).unwrap_or_default();
        let digits = || format!("{:06}", arg(1).and_then(|v| v.get::<u32>()).unwrap_or_default());
        let path = words(0);
        let doing = self.doing(&path);
        let kind = match method {
            "Cancel" | "Release" => { self.question = None; return Some(Reply::Yes) }
            // What is not trusted wants to use what it is for, which is fine while we connect it
            "AuthorizeService" => return Some(if matches!(doing, Some(Doing::Pairing { .. } | Doing::Connecting)) { Reply::Yes } else { Reply::Rejected }),
            "RequestConfirmation" => Kind::Confirm(digits()),
            "RequestAuthorization" => Kind::Allow,
            "RequestPinCode" => Kind::Pin,
            "RequestPasskey" => Kind::Passkey,
            "DisplayPasskey" => Kind::Show { code: digits(), typed: arg(2).and_then(|v| v.get::<u16>()).unwrap_or_default().into() },
            "DisplayPinCode" => Kind::Show { code: clean(&words(1)), typed: 0 },
            _ => return Some(Reply::Rejected),
        };
        if !matches!(doing, Some(Doing::Pairing { .. })) { return Some(Reply::Rejected) }
        let shows = matches!(kind, Kind::Show { .. });
        if let Some(work) = self.work.get_mut(&path) {
            work.asked = true;
            if self.closed && !shows { work.why = Some("it needs a code, and the menu is closed".into()) }
        }
        if self.closed { return Some(if shows { Reply::Yes } else { Reply::Canceled }) }
        // BlueZ asks one question at a time, so the last one is over
        self.at = At::Device(path.clone());
        self.question = Some(Question { path, kind });
        // Without the code of an earlier try, which the window would put back
        self.afresh |= !shows;
        shows.then_some(Reply::Yes)
    }

    fn answer(&mut self, reply: Reply) {
        let Some(question) = self.question.take() else { return };
        if matches!(reply, Reply::Rejected | Reply::Canceled) && let Some(work) = self.work.get_mut(&question.path) { work.why = Some(String::new()) }
        self.orders.push(match question.kind { Kind::Show { .. } => Order::CancelPairing(question.path), _ => Order::Answer(reply) });
    }

    /// Devices that still have to say anything while they pair, and since when
    fn silent(&self) -> impl Iterator<Item = (&String, Duration)> {
        self.work.iter().filter(|(_, w)| matches!(w.doing, Doing::Pairing { .. }) && !w.asked && w.why.is_none()).map(|(path, w)| (path, w.since.elapsed()))
    }
    fn waits_for_switch(&self) -> bool { self.block == Some(Block::Hard) && !self.closed && !self.asking }
    /// When to look again although nothing has happened
    fn deadline(&self) -> Option<Duration> {
        self.silent().map(|(_, since)| PAIRING.saturating_sub(since)).chain(self.waits_for_switch().then_some(AGAIN)).min()
    }
    fn time(&mut self) {
        let late: Vec<String> = self.silent().filter(|(_, since)| *since >= PAIRING).map(|(path, _)| path.clone()).collect();
        for path in late {
            if let Some(work) = self.work.get_mut(&path) { work.why = Some("it does not answer".into()) }
            self.orders.push(Order::CancelPairing(path));
        }
        if self.waits_for_switch() { self.ask_block() }
    }

    // ---- How it went

    fn done(&mut self, done: Done) {
        match &done {
            Done::Scan(..) => self.setting.retain(|(_, property)| *property != SCAN),
            Done::Set(path, name, _) => { self.setting.remove(&(path.clone(), *name)); }
            _ => {}
        }
        match done {
            Done::Block(block) => { self.asking = false; if !self.powered() { self.block = Some(block) } }
            Done::On(result) => {
                self.turning = None;
                match result {
                    Ok(()) => {}
                    Err(why) if why == HARD => { self.block = Some(Block::Hard); if self.closed { self.fail(why) } }
                    Err(why) => { self.ask_block(); self.fail(format!("Could not turn on Bluetooth: {why}")) }
                }
            }
            Done::Scan(on, Ok(())) => {
                self.scan = on && self.powered();
                // Not if that is a switch: what is found comes above it, and it would stay selected
                if self.at == At::Main { self.select = if self.scan { Some(LOOKING.into()) } else { self.devices().first().map(|(_, d)| d.id()) } }
                if self.scan { self.hunting = Some(true) }
                if self.closed && self.scan { self.orders.push(Order::Scan(false)) }
            }
            Done::Scan(_, Err(_)) if self.closed => {}
            // The discovery of somebody else cannot be ended
            Done::Scan(false, Err(fault)) if fault.text == "No discovery started" => { self.scan = false; self.fail("Another program is scanning".into()) }
            Done::Scan(on, Err(fault)) => self.fail(format!("Could not {} the scan: {}", if on { "start" } else { "end" }, trouble(&fault))),
            Done::Set(_, name, result) => {
                if name == "Powered" { self.turning = None }
                if let Err(fault) = result { self.fail(match name { "Powered" => format!("Could not turn off Bluetooth: {}", trouble(&fault)), name => format!("Could not change {name}: {}", trouble(&fault)) }) }
            }
            Done::Device(path, result) => self.finished(&path, result),
        }
    }

    fn finished(&mut self, path: &str, result: Answer<()>) {
        let (Some(device), order) = (self.device(path), self.devices().iter().map(|(p, _)| p.to_string()).collect::<Vec<_>>()) else { return };
        let Some(work) = self.work.remove(path) else { return };
        if self.question.as_ref().is_some_and(|q| q.path == path) { self.question = None }
        let mut problem = None;
        match (result, work.why) {
            // Also if BlueZ calls it connected, which only means that the two have talked while they paired
            (Ok(()), _) if work.doing == (Doing::Pairing { connect: true }) => {
                self.start(path, Doing::Connecting);
                if let Some(work) = self.work.get_mut(path) { work.paired = true }
            }
            (Ok(()), _) if work.doing == Doing::Forgetting => {
                self.objects.remove(path);
                if self.at == At::Device(path.into()) {
                    (self.at, self.afresh) = (At::Main, true);
                    // What is in its place now
                    let place = order.iter().position(|p| p == path).unwrap_or(0);
                    let rest: Vec<&String> = order.iter().filter(|p| *p != path).collect();
                    self.select = Some(rest.get(place).or(rest.last()).and_then(|p| self.device(p)).map_or("power-off".into(), |d| d.id()));
                }
            }
            (Ok(()), _) => {}
            // The user did not want it any more
            (Err(_), Some(why)) if why.is_empty() => {}
            // It is paired and connected, which is all that a device can do that has nothing for this computer. Others
            // connect the rest themselves at the same time
            (Err(_), _) if work.paired && device.connected => {}
            (Err(fault), why) => {
                if matches!(work.doing, Doing::Connecting | Doing::Pairing { .. }) { self.failed = Some(path.into()) }
                let what = match work.doing { Doing::Connecting => "connect to", Doing::Disconnecting => "disconnect", Doing::Pairing { .. } => "pair with", Doing::Forgetting => "forget" };
                problem = Some(format!("Could not {what} {}: {}", brief(&device.name, NAME), if self.gone() { NOT_RUNNING.into() } else { why.unwrap_or_else(|| reason(&fault)) }));
            }
        }
        self.changed();
        if let Some(problem) = problem { self.fail(problem) }
    }

    /// The window is gone. What was started goes on, but nobody can answer a question any more
    fn close(&mut self) {
        self.closed = true;
        if self.question.as_ref().is_some_and(|q| !matches!(q.kind, Kind::Show { .. })) { self.answer(Reply::Canceled) }
        self.question = None;
        if self.scan && !self.setting.iter().any(|(_, property)| *property == SCAN) { self.orders.push(Order::Scan(false)) }
    }
}

// ---- What the orders do

fn blocked() -> Block {
    let argv = ["rfkill", "--json", "--output", "TYPE,SOFT,HARD"].map(String::from);
    run::run(&argv, b"", Duration::from_secs(2)).map_or(Block::No, |out| block_in(&out.stdout))
}
/// There can be several for one adapter. If it cannot be read, nothing is blocked as far as we know
fn block_in(json: &[u8]) -> Block {
    let all: serde_json::Value = serde_json::from_slice(json).unwrap_or_default();
    let is = |kind: &str| all["rfkilldevices"].as_array().is_some_and(|all| all.iter().any(|d| d["type"] == "bluetooth" && d[kind] == "blocked"));
    if is("hard") { Block::Hard } else if is("soft") { Block::Soft } else { Block::No }
}

/// The adapter needs a moment after it was blocked, or is only there then
fn turn_on(bus: &gio::DBusConnection, adapter: Option<String>) -> Result<(), String> {
    match blocked() {
        Block::Hard => return Err(HARD.into()),
        Block::Soft => {
            let out = run::run(&["rfkill", "unblock", "bluetooth"].map(String::from), b"", Duration::from_secs(2)).map_err(|e| e.to_string())?;
            if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("it stays blocked").trim_start_matches("rfkill: ").into()) }
        }
        Block::No => {}
    }
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        let path = objects(bus, BLUEZ, "/").map_err(|fault| reason(&fault)).and_then(|all| {
            adapter.clone().filter(|path| all.contains_key(path)).or_else(|| all.iter().find(|(_, o)| o.contains_key(ADAPTER)).map(|(path, _)| path.clone())).ok_or_else(|| "there is no adapter".into())
        });
        let left = end.saturating_duration_since(Instant::now()).as_millis().max(200) as i32;
        let on = path.and_then(|path| {
            call(bus, BLUEZ, &path, "org.freedesktop.DBus.Properties", "Set", Some(&(ADAPTER, "Powered", true.to_variant()).to_variant()), left).and_then(|_| get(bus, BLUEZ, &path, ADAPTER, "Powered")).map_err(|fault| reason(&fault))
        });
        let why = match on { Ok(on) if on.get() == Some(true) => return Ok(()), Ok(_) => "it stays off".into(), Err(why) => why };
        if Instant::now() >= end { return Err(why) }
        thread::sleep(Duration::from_millis(200));
    }
}

/// Pairs, and trusts it then. `bus` has to be the connection of our agent, as BlueZ asks the agent of whoever calls `Pair`,
/// and ends the pairing when that connection is gone
fn bond(bus: &gio::DBusConnection, path: &str) -> Answer<()> {
    let is = |name| get(bus, BLUEZ, path, DEVICE, name).ok().and_then(|v| v.get::<bool>());
    let bonded = || is("Bonded").or_else(|| is("Paired")) == Some(true);
    let fault = |name: &str| Err(Fault { name: format!("org.bluez.Error.{name}"), text: String::new() });
    if bonded() { return Ok(()) }
    if is("Paired") == Some(true) {
        // Connecting alone can leave a device paired but not bonded, and `Pair` fails for as long as BlueZ knows it like
        // this. So it is forgotten, and has to be found again
        let adapter = parent(path);
        remove(bus, path)?;
        let ours = call(bus, BLUEZ, adapter, ADAPTER, "StartDiscovery", None, SHORT).is_ok();
        let found = (0..20).any(|_| { thread::sleep(Duration::from_millis(300)); objects(bus, BLUEZ, "/").is_ok_and(|all| all.contains_key(path)) });
        if ours { let _ = call(bus, BLUEZ, adapter, ADAPTER, "StopDiscovery", None, SHORT); }
        if !found { return fault("ConnectionAttemptFailed") }
    }
    call(bus, BLUEZ, path, DEVICE, "Pair", None, NEVER)?;
    // BlueZ rejects keyboards and mice that are not bonded
    if !(0..10).any(|n| { if n > 0 { thread::sleep(Duration::from_millis(100)) } bonded() }) { return fault("AuthenticationFailed") }
    let _ = bus::set(bus, BLUEZ, path, DEVICE, "Trusted", &true.to_variant());
    Ok(())
}

/// The adapter of a device
fn parent(path: &str) -> &str { path.rsplit_once('/').map_or("", |(adapter, _)| adapter) }
fn remove(bus: &gio::DBusConnection, path: &str) -> Answer<()> {
    let object = ObjectPath::try_from(path).map_err(|_| Fault { name: "error".into(), text: "this is no device".into() })?;
    call(bus, BLUEZ, parent(path), ADAPTER, "RemoveDevice", Some(&(object,).to_variant()), LONG).map(|_| ())
}

fn respond(call: &gio::DBusMethodInvocation, reply: Reply) {
    // An answer takes the call with it
    let call = call.clone();
    match reply {
        Reply::Yes => call.return_value(None),
        Reply::Pin(code) => call.return_value(Some(&(code,).to_variant())),
        Reply::Passkey(code) => call.return_value(Some(&(code,).to_variant())),
        Reply::Rejected => call.return_dbus_error("org.bluez.Error.Rejected", "Rejected"),
        Reply::Canceled => call.return_dbus_error("org.bluez.Error.Canceled", "Canceled"),
    }
}

pub fn bluetooth(window: &Backend) {
    let mut menu = Menu::new();
    let tell = |menu: &mut Menu| { menu.show(); for message in menu.out.drain(..) { window.send(message); } };
    tell(&mut menu);
    Pump::<Done>::run(window.events.clone(), |pump| {
        let bus = match system() { Ok(bus) => bus, Err(fault) => {
            menu.load(Err(fault));
            tell(&mut menu);
            while !matches!(pump.next(None), Happened::Closed) {}
            return
        } };
        // The agent and a discovery are ours for as long as this connection is there
        let _signals = pump.watch(&bus, BLUEZ);
        let _agent = pump.serve(&bus, AGENT, AGENT_XML).inspect_err(|fault| eprintln!("no agent: {}", fault.text));
        let agent = |method: &str, args: glib::Variant| { let _ = call(&bus, BLUEZ, "/org/bluez", AGENTS, method, Some(&args), SHORT); };
        let path = || ObjectPath::try_from(AGENT).expect("a path");
        let load = |menu: &mut Menu| { let found = objects(&bus, BLUEZ, "/"); if found.is_ok() { agent("RegisterAgent", (path(), "KeyboardDisplay").to_variant()) } menu.load(found) };
        load(&mut menu);
        let (mut waiting, mut jobs): (Option<gio::DBusMethodInvocation>, usize) = (None, 0);
        let mut group: Option<Instant> = None;
        loop {
            if group.is_some_and(|since| since.elapsed() >= GROUP_END) { group = None }
            if group.is_none() { tell(&mut menu) }
            for order in std::mem::take(&mut menu.orders) {
                let (ours, adapter) = (bus.clone(), menu.adapter.clone());
                let job: Box<dyn FnOnce(Answer<gio::DBusConnection>) -> Done + Send> = match order {
                    Order::AskBlock => Box::new(|_| Done::Block(blocked())),
                    Order::TurnOn => Box::new(move |bus| Done::On(bus.map_err(|fault| reason(&fault)).and_then(|bus| turn_on(&bus, adapter)))),
                    Order::Scan(on) => Box::new(move |_| Done::Scan(on, call(&ours, BLUEZ, &adapter.unwrap_or_default(), ADAPTER, if on { "StartDiscovery" } else { "StopDiscovery" }, None, SHORT).map(|_| ()))),
                    Order::Set { path, property, on } => Box::new(move |bus| { let result = bus.and_then(|bus| bus::set(&bus, BLUEZ, &path, if property == "Trusted" { DEVICE } else { ADAPTER }, property, &on.to_variant())); Done::Set(path, property, result) }),
                    Order::Bond(path) => Box::new(move |_| { let result = bond(&ours, &path); Done::Device(path, result) }),
                    Order::Connect(path) => Box::new(move |bus| { let result = bus.and_then(|bus| call(&bus, BLUEZ, &path, DEVICE, "Connect", None, LONG)).map(|_| ()); Done::Device(path, result) }),
                    Order::Disconnect(path) => Box::new(move |bus| { let result = bus.and_then(|bus| call(&bus, BLUEZ, &path, DEVICE, "Disconnect", None, LONG)).map(|_| ()); Done::Device(path, result) }),
                    Order::Forget(path) => Box::new(move |bus| { let result = bus.and_then(|bus| remove(&bus, &path)); Done::Device(path, result) }),
                    // The end of the pairing itself says how it went
                    Order::CancelPairing(path) => { thread::spawn(move || call(&ours, BLUEZ, &path, DEVICE, "CancelPairing", None, SHORT)); continue }
                    Order::Answer(reply) => { if let Some(call) = waiting.take() { respond(&call, reply) } continue }
                    Order::Notify(text) => { notify::brief("bluetooth", "Bluetooth", &text, "bluetooth", Urgency::Normal); continue }
                };
                jobs += 1;
                pump.job(job);
            }
            if menu.closed && jobs == 0 { break }
            let next = pump.next(if group.is_some() { Some(GROUP) } else { menu.deadline() });
            group = matches!(next, Happened::Signal(_)).then(|| group.unwrap_or_else(Instant::now));
            match next {
                Happened::Shell(FromShell::Pick(pick)) => menu.pick(&pick),
                Happened::Shell(FromShell::Back(back)) => menu.back(&back.view),
                Happened::Shell(FromShell::Submit(typed)) => menu.submit(&typed.view, &typed.text),
                Happened::Shell(_) => {}
                Happened::Signal(signal) => if menu.signal(signal) { load(&mut menu) },
                Happened::Call(call) => {
                    let reply = menu.asked(&call.method, &call.args);
                    // The one before is over then, but not because of a device that nobody pairs
                    if reply != Some(Reply::Rejected) && let Some(last) = waiting.take() { respond(&last, Reply::Canceled) }
                    match reply { Some(reply) => respond(&call.reply, reply), None => waiting = Some(call.reply) }
                }
                Happened::Job(done) => {
                    jobs -= 1;
                    // The signals of what it has changed may not be here yet
                    if !matches!(done, Done::Block(_)) {
                        let found = objects(&bus, BLUEZ, "/");
                        // One that only takes too long has not lost anything
                        if found.as_ref().err().is_none_or(Fault::absent) { menu.load(found) }
                    }
                    menu.done(done);
                }
                Happened::Closed => menu.close(),
                Happened::Time => menu.time(),
            }
        }
        agent("UnregisterAgent", (path(),).to_variant());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const HCI: &str = "/org/bluez/hci0";
    fn path(n: u8) -> String { format!("{HCI}/dev_{n}") }
    fn values(all: &[(&str, glib::Variant)]) -> Properties { all.iter().map(|(name, value)| (name.to_string(), value.clone())).collect() }
    fn adapter(on: bool) -> Interfaces { [(ADAPTER.to_string(), values(&[("Powered", on.to_variant()), ("Pairable", true.to_variant())]))].into() }
    /// `flags`: c(onnected), p(aired), b(onded), t(rusted)
    fn device(n: u8, name: &str, flags: &str) -> (String, Interfaces) {
        let is = |flag| flags.contains(flag).to_variant();
        let all = values(&[("Address", format!("AA:{n:02}").to_variant()), ("Alias", name.to_variant()), ("Adapter", HCI.to_variant()), ("Connected", is('c')), ("Paired", is('p')), ("Bonded", is('b')), ("Trusted", is('t'))]);
        (path(n), [(DEVICE.to_string(), all)].into())
    }
    fn fault(name: &str, text: &str) -> Fault { Fault { name: format!("org.bluez.Error.{name}"), text: text.into() } }

    /// What the window has got since the last time
    fn told(menu: &mut Menu) -> Vec<ToShell> { menu.show(); std::mem::take(&mut menu.out) }
    fn orders(menu: &mut Menu) -> Vec<Order> { std::mem::take(&mut menu.orders) }
    fn with(devices: &[(u8, &str, &str)]) -> Menu {
        let mut menu = Menu::new();
        told(&mut menu);
        menu.load(Ok(devices.iter().map(|(n, name, flags)| device(*n, name, flags)).chain([(HCI.to_string(), adapter(true))]).collect()));
        told(&mut menu);
        menu
    }
    fn page(menu: &Menu) -> &View { menu.view.as_ref().expect("a page") }
    fn ids(menu: &Menu) -> Vec<&str> { menu.rows.iter().map(|r| r.id.as_str()).collect() }
    fn row<'a>(menu: &'a Menu, id: &str) -> &'a Row { menu.rows.iter().find(|r| r.id == id).expect("the row") }
    fn pick(menu: &mut Menu, id: &str, action: &str) -> Vec<Order> {
        let view = page(menu).id.clone();
        menu.pick(&Pick { view, id: id.into(), action: action.into(), ..Default::default() });
        told(menu);
        orders(menu)
    }
    fn error(all: &[ToShell]) -> Option<&str> { all.iter().find_map(|m| if let ToShell::Error(f) = m { Some(f.text.as_str()) } else { None }) }
    fn change(menu: &mut Menu, n: u8, name: &str, value: bool) { menu.signal(Signal::Changed { path: path(n), interface: DEVICE.into(), now: values(&[(name, value.to_variant())]), gone: vec![] }); }
    fn ask(menu: &mut Menu, method: &str, args: glib::Variant) -> Option<Reply> { let reply = menu.asked(method, &args); told(menu); reply }

    #[test]
    fn list_of_devices() {
        let mut menu = with(&[(1, "Mouse", "pb"), (2, "Headphones", "cpb"), (3, "Gamepad", "cp"), (4, "AA-04", ""), (5, "Phone", ""), (6, "Bad\x1b\u{202e}name\n", "")]);
        assert_eq!(ids(&menu), ["device:AA:02", "device:AA:03", "device:AA:01", "device:AA:05", "device:AA:06", "device:AA:04", "power-off", "scan", "pairable", "discoverable"]);
        let hint = |menu: &Menu, id| row(menu, id).hint.clone().unwrap_or_default();
        assert_eq!((hint(&menu, "device:AA:02"), hint(&menu, "device:AA:03"), hint(&menu, "device:AA:01"), hint(&menu, "device:AA:05")), ("Connected".into(), "Connected · Unbonded".into(), "Paired".into(), "New".into()));
        assert_eq!((row(&menu, "device:AA:03").state.as_slice(), row(&menu, "device:AA:06").title.as_str(), row(&menu, "device:AA:04").title.as_str()), (&[State::Urgent][..], "Badname", "AA:04"));
        assert_eq!(page(&menu).status.as_deref(), Some("2 connected"));
        menu.signal(Signal::Added { path: path(2), interfaces: [(BATTERY.to_string(), values(&[("Percentage", 80u8.to_variant())]))].into() });
        assert!(matches!(told(&mut menu).as_slice(), [ToShell::Set(_)]), "no new page, as that would take a question back");
        assert_eq!(hint(&menu, "device:AA:02"), "Connected · 80%");
        assert_eq!(row(&menu, "device:AA:02").icon.as_ref().and_then(|i| i.level.clone()), Some(Level::battery(80)));
        assert_eq!(row(&menu, "device:AA:03").icon.as_ref().and_then(|i| i.level.clone()), None);
        // The strength of the signal sets how close a new device is, and small changes stay in the same step
        menu.signal(Signal::Changed { path: path(5), interface: DEVICE.into(), now: values(&[("RSSI", (-60i16).to_variant())]), gone: vec![] });
        assert!(matches!(told(&mut menu).as_slice(), [ToShell::Set(_)]));
        assert_eq!((hint(&menu, "device:AA:05"), row(&menu, "device:AA:05").section.as_deref()), ("Near".into(), Some("Nearby")));
        for rssi in [-58i16, -72, -48] {
            menu.signal(Signal::Changed { path: path(5), interface: DEVICE.into(), now: values(&[("RSSI", rssi.to_variant())]), gone: vec![] });
            assert!(told(&mut menu).is_empty(), "hysteresis keeps {rssi} in Near");
        }
        menu.signal(Signal::Changed { path: path(2), interface: DEVICE.into(), now: values(&[("RSSI", (-40i16).to_variant())]), gone: vec![] });
        assert!(told(&mut menu).is_empty(), "connected devices ignore RSSI");
    }

    #[test]
    fn battery_rings() {
        let mut menu = with(&[(1, "Headphones", "cpb"), (2, "Mouse", "cpb"), (3, "Gamepad", "cp"), (4, "Speaker", "pb")]);
        for (n, pct) in [(1, 80u8), (2, 20), (4, 15)] {
            menu.signal(Signal::Added { path: path(n), interfaces: [(BATTERY.to_string(), values(&[("Percentage", pct.to_variant())]))].into() });
        }
        told(&mut menu);
        let level = |id| row(&menu, id).icon.as_ref().and_then(|i| i.level.clone());
        assert_eq!(level("device:AA:01"), Some(Level { value: 0.8, form: Form::Ring, low: false }));
        assert_eq!(level("device:AA:02"), Some(Level { value: 0.2, form: Form::Ring, low: true }));
        assert_eq!(level("device:AA:03"), None, "no battery means no ring");
        assert_eq!(level("device:AA:04"), None, "disconnected device has no ring");
    }

    #[test]
    fn device_connection_line() {
        let mut menu = with(&[(1, "Headphones", "pb")]);
        menu.signal(Signal::Added { path: path(1), interfaces: [(BATTERY.to_string(), values(&[("Percentage", 18u8.to_variant())]))].into() });
        told(&mut menu);
        let parts = |menu: &Menu| page(menu).body.as_ref().expect("body").parts.clone();
        pick(&mut menu, "device:AA:01", "select");
        let p = parts(&menu);
        assert_eq!((p.len(), p[0].title.as_deref(), p[1].title.as_deref(), p[1].link, p[1].state), (2, Some("This computer"), Some("Not connected"), Link::Open, State::Disabled));
        assert_eq!(p[1].icon.as_ref().and_then(|i| i.level.clone()), None);
        // Connecting
        pick(&mut menu, "connected", "select");
        let p = parts(&menu);
        assert_eq!((p[1].title.as_deref(), p[1].link, p[1].state), (Some("Connecting…"), Link::Busy, State::Other));
        // Failed
        menu.done(Done::Device(path(1), Err(fault("Failed", "br-connection-page-timeout"))));
        told(&mut menu);
        let p = parts(&menu);
        assert_eq!((p[1].title.as_deref(), p[1].link, p[1].state), (Some("No connection"), Link::Failed, State::Urgent));
        // Back clears failed state
        menu.back("device:AA:01");
        told(&mut menu);
        pick(&mut menu, "device:AA:01", "select");
        assert_eq!(parts(&menu)[1].link, Link::Open);
        // Connected with low battery ring and text
        pick(&mut menu, "connected", "select");
        change(&mut menu, 1, "Connected", true);
        menu.done(Done::Device(path(1), Ok(())));
        told(&mut menu);
        let p = parts(&menu);
        assert_eq!((p[1].title.as_deref(), p[1].text.as_deref(), p[1].link, p[1].state), (Some("Connected"), Some("18% battery"), Link::Done, State::Active));
        assert_eq!(p[1].icon.as_ref().and_then(|i| i.level.clone()), Some(Level::battery(18)));
        // Disconnecting clears ring
        pick(&mut menu, "connected", "select");
        let p = parts(&menu);
        assert_eq!((p[1].title.as_deref(), p[1].text.as_deref(), p[1].link, p[1].icon.as_ref().and_then(|i| i.level.clone())), (Some("Disconnecting…"), None, Link::Open, None));
    }

    #[test]
    fn scanning_and_proximity() {
        let mut menu = with(&[(1, "Headphones", "cpb")]);
        pick(&mut menu, "scan", "select");
        menu.done(Done::Scan(true, Ok(())));
        assert!(matches!(&told(&mut menu)[0], ToShell::View(v) if v.scan && v.busy && v.select.as_deref() == Some(LOOKING)));
        assert_eq!(ids(&menu)[0], LOOKING);
        // Unnamed device arrives first: does not steal selection from Looking
        let (p_unnamed, o_unnamed) = device(2, "AA-02", "");
        menu.signal(Signal::Added { path: p_unnamed, interfaces: o_unnamed });
        assert!(told(&mut menu).iter().all(|m| !matches!(m, ToShell::View(v) if v.select.is_some())));
        // Named devices arrive with different RSSIs: first named gets selected once, Nearby sorted closest first
        let add_near = |menu: &mut Menu, n: u8, name: &str, rssi: i16| {
            let (p, mut o) = device(n, name, "");
            o.get_mut(DEVICE).unwrap().insert("RSSI".into(), rssi.to_variant());
            menu.signal(Signal::Added { path: p, interfaces: o });
        };
        add_near(&mut menu, 3, "Far", -80);
        assert!(matches!(&told(&mut menu)[0], ToShell::View(v) if v.select.as_deref() == Some("device:AA:03")));
        add_near(&mut menu, 4, "Close", -45);
        add_near(&mut menu, 5, "Mid", -60);
        let msgs = told(&mut menu);
        assert!(msgs.iter().all(|m| !matches!(m, ToShell::View(v) if v.select.is_some())), "selection stays with the user once picked");
        assert_eq!(&ids(&menu)[..5], ["device:AA:04", "device:AA:05", "device:AA:03", "device:AA:02", LOOKING]);
        assert_eq!((row(&menu, "device:AA:04").hint.as_deref(), row(&menu, "device:AA:05").hint.as_deref(), row(&menu, "device:AA:03").hint.as_deref()), (Some("Very close"), Some("Near"), Some("Further away")));
        // Hysteresis: -52 keeps Close in Very close; -55 drops it to Near; -46 promotes Far -> Close
        menu.signal(Signal::Changed { path: path(4), interface: DEVICE.into(), now: values(&[("RSSI", (-52i16).to_variant())]), gone: vec![] });
        assert!(told(&mut menu).is_empty());
        menu.signal(Signal::Changed { path: path(4), interface: DEVICE.into(), now: values(&[("RSSI", (-55i16).to_variant())]), gone: vec![] });
        told(&mut menu);
        assert_eq!(row(&menu, "device:AA:04").hint.as_deref(), Some("Near"));
        menu.signal(Signal::Changed { path: path(3), interface: DEVICE.into(), now: values(&[("RSSI", (-46i16).to_variant())]), gone: vec![] });
        told(&mut menu);
        assert_eq!(ids(&menu)[0], "device:AA:03");
        assert_eq!(row(&menu, "device:AA:03").hint.as_deref(), Some("Very close"));
    }

    #[test]
    fn only_devices_of_one_adapter() {
        let (other, mut foreign) = ("/org/bluez/hci1", device(9, "Foreign", "pb").1);
        foreign.get_mut(DEVICE).unwrap().insert("Adapter".into(), other.to_variant());
        let mut menu = Menu::new();
        menu.load(Ok([(HCI.to_string(), adapter(false)), (other.to_string(), adapter(true)), device(1, "Mouse", "pb"), (format!("{other}/dev_9"), foreign)].into()));
        told(&mut menu);
        assert_eq!((menu.adapter.as_deref(), ids(&menu)[0]), (Some(other), "device:AA:09"), "the one that is on");
        menu.signal(Signal::Removed { path: other.into(), interfaces: vec![ADAPTER.into()] });
        told(&mut menu);
        assert_eq!((menu.adapter.as_deref(), page(&menu).id.as_str()), (Some(HCI), "off"));
    }

    #[test]
    fn tiles_of_a_device() {
        let mut menu = with(&[(1, "Mouse", "pb"), (2, "Gamepad", "cp")]);
        assert_eq!(pick(&mut menu, "device:AA:01", "select"), []);
        assert_eq!((page(&menu).placeholder.as_deref(), page(&menu).status.as_deref(), ids(&menu)), (Some("Mouse"), Some("AA:01"), vec!["connected", "paired", "trusted"]));
        assert_eq!(pick(&mut menu, "connected", "select"), [Order::Connect(path(1))]);
        assert_eq!((row(&menu, "connected").hint.as_deref(), row(&menu, "paired").state.contains(&State::Disabled)), (Some("Connecting…"), true));
        assert_eq!(pick(&mut menu, "connected", "select"), [], "once is enough");
        change(&mut menu, 1, "Connected", true);
        menu.done(Done::Device(path(1), Ok(())));
        told(&mut menu);
        assert_eq!((row(&menu, "connected").hint.as_deref(), page(&menu).busy), (Some("On"), false));
        assert_eq!(pick(&mut menu, "connected", "select"), [Order::Disconnect(path(1))]);
        menu.done(Done::Device(path(1), Err(fault("Failed", "br-connection-busy"))));
        assert_eq!(error(&told(&mut menu)), Some("Could not disconnect Mouse: it is busy with another connection"));
        assert_eq!(pick(&mut menu, "trusted", "select"), [Order::Set { path: path(1), property: "Trusted", on: true }]);
        menu.done(Done::Set(path(1), "Trusted", Ok(())));
        menu.back("device:AA:01");
        assert!(matches!(&told(&mut menu)[0], ToShell::View(v) if v.id == "main" && v.select.as_deref() == Some("device:AA:01")));
        // Connected, but not bonded: that is not a device to disconnect
        pick(&mut menu, "device:AA:02", "select");
        assert_eq!(pick(&mut menu, "connected", "select"), [Order::Bond(path(2))]);
        menu.done(Done::Device(path(2), Ok(())));
        assert_eq!(orders(&mut menu), [Order::Connect(path(2))]);
    }

    #[test]
    fn forgetting() {
        let mut menu = with(&[(1, "Mouse", "pb"), (2, "Keyboard", "pb"), (3, "Speaker", "pb")]);
        pick(&mut menu, "device:AA:02", "select");
        assert_eq!(row(&menu, "paired").actions.iter().map(|a| (a.id.as_str(), a.confirm.as_deref(), a.danger)).collect::<Vec<_>>(), [("forget", Some("Forget it?"), true)]);
        assert_eq!(pick(&mut menu, "paired", "select"), [], "not without the question");
        assert_eq!(pick(&mut menu, "paired", "forget"), [Order::Forget(path(2))]);
        menu.signal(Signal::Removed { path: path(2), interfaces: vec![DEVICE.into()] });
        assert_eq!((error(&told(&mut menu)), page(&menu).id.as_str()), (None, "device:AA:02"), "that is what was asked for");
        menu.done(Done::Device(path(2), Ok(())));
        assert!(matches!(&told(&mut menu)[0], ToShell::View(v) if v.id == "main" && v.select.as_deref() == Some("device:AA:03") && v.query.as_deref() == Some("")));
        assert!(!ids(&menu).contains(&"device:AA:02"));
    }

    #[test]
    fn a_device_goes() {
        let mut menu = with(&[(1, "Mouse", "pb"), (2, "Phone", "")]);
        pick(&mut menu, "device:AA:02", "select");
        menu.signal(Signal::Removed { path: path(2), interfaces: vec![DEVICE.into()] });
        let all = told(&mut menu);
        assert_eq!((error(&all), page(&menu).id.as_str()), (Some("Phone is not there any more"), "main"));
        assert!(matches!(all.last(), Some(ToShell::Error(_))), "after its page, or that would take it away");
        // A pick that was on its way is for a page that is not there any more
        menu.pick(&Pick { view: "device:AA:02".into(), id: "connected".into(), ..Default::default() });
        assert!(orders(&mut menu).is_empty());
    }

    #[test]
    fn codes() {
        let mut menu = with(&[(1, "Phone", "")]);
        let six = (ObjectPath::try_from(path(1)).unwrap(), 42317u32).to_variant();
        let start = |menu: &mut Menu| { if page(menu).id == "main" { pick(menu, "device:AA:01", "select"); } assert_eq!(pick(menu, "paired", "select"), [Order::Bond(path(1))]) };
        start(&mut menu);
        assert_eq!(ask(&mut menu, "RequestConfirmation", six.clone()), None);
        assert_eq!((page(&menu).body.as_ref().and_then(|b| b.text.as_deref()), ids(&menu)), (Some("042317"), vec!["yes", "no"]), "with all six digits");
        assert_eq!(pick(&mut menu, "yes", "select"), [Order::Answer(Reply::Yes)]);
        menu.done(Done::Device(path(1), Err(fault("AuthenticationFailed", "Authentication Failed"))));
        assert_eq!(error(&told(&mut menu)), Some("Could not pair with Phone: it did not accept the pairing"));
        // What the user does not want is no error
        for (id, reply) in [("no", Reply::Rejected), ("", Reply::Canceled)] {
            start(&mut menu);
            ask(&mut menu, "RequestConfirmation", six.clone());
            if id.is_empty() { menu.back("code:device:AA:01"); told(&mut menu); assert_eq!(orders(&mut menu), [Order::Answer(reply)]) } else { assert_eq!(pick(&mut menu, id, "select"), [Order::Answer(reply)]) }
            menu.done(Done::Device(path(1), Err(fault("AuthenticationCanceled", ""))));
            assert_eq!((error(&told(&mut menu)), page(&menu).id.as_str()), (None, "device:AA:01"));
        }
        // To type here
        start(&mut menu);
        let one = (ObjectPath::try_from(path(1)).unwrap(),).to_variant();
        ask(&mut menu, "RequestPasskey", one.clone());
        for wrong in ["", "12a", "+12", "1234567"] { menu.submit("code:device:AA:01", wrong); assert!(error(&told(&mut menu)).is_some() && orders(&mut menu).is_empty(), "{wrong}") }
        menu.submit("code:device:AA:01", "004711");
        assert_eq!(orders(&mut menu), [Order::Answer(Reply::Passkey(4711))]);
        for _ in 0..2 {
            menu.asked("RequestPinCode", &one);
            assert!(matches!(told(&mut menu).as_slice(), [ToShell::View(v)] if v.id == "code:device:AA:01" && v.query.as_deref() == Some("")), "without what was typed before, also on the same page");
        }
        menu.submit("code:device:AA:01", "0000");
        assert_eq!(orders(&mut menu), [Order::Answer(Reply::Pin("0000".into()))]);
        // To type there
        assert_eq!(ask(&mut menu, "DisplayPasskey", (ObjectPath::try_from(path(1)).unwrap(), 5291u32, 2u16).to_variant()), Some(Reply::Yes));
        assert_eq!(page(&menu).body.as_ref().map(|b| (b.text.clone().unwrap(), b.detail.clone().unwrap())), Some(("005291".into(), "●●○○○○".into())));
        ask(&mut menu, "Cancel", ().to_variant());
        assert_eq!(page(&menu).id, "device:AA:01");
        // Nobody is there to answer
        ask(&mut menu, "RequestPinCode", one.clone());
        menu.close();
        assert_eq!(orders(&mut menu), [Order::Answer(Reply::Canceled)]);
        menu.done(Done::Device(path(1), Err(fault("AuthenticationCanceled", ""))));
        assert_eq!(orders(&mut menu), []);
    }

    /// BlueZ also asks us about devices that come by themselves, if there is no other agent
    #[test]
    fn what_nobody_has_started() {
        let mut menu = with(&[(1, "Mouse", "pb"), (2, "Headphones", ""), (3, "Old Phone", "cpb")]);
        let (came, about) = device(9, "Your Mouse (again)", "c");
        menu.signal(Signal::Added { path: came, interfaces: about });
        told(&mut menu);
        let of = |n| ObjectPath::try_from(path(n)).unwrap();
        let all = |n| [
            ("RequestConfirmation", (of(n), 4711u32).to_variant()), ("RequestAuthorization", (of(n),).to_variant()), ("RequestPinCode", (of(n),).to_variant()), ("RequestPasskey", (of(n),).to_variant()),
            ("DisplayPasskey", (of(n), 4711u32, 0u16).to_variant()), ("DisplayPinCode", (of(n), "0000").to_variant()), ("AuthorizeService", (of(n), "uuid").to_variant()),
        ];
        let refused = |menu: &mut Menu, n| for (method, args) in all(n) {
            assert_eq!(menu.asked(method, &args), Some(Reply::Rejected), "{method} of {n}");
            assert!(told(menu).is_empty(), "nothing in the window changes: {method} of {n}");
        };
        // Known, bonded, connected, new or not there at all
        for n in [1, 2, 3, 9, 8] { refused(&mut menu, n) }
        // Nor while another device is paired, whose question stays
        pick(&mut menu, "device:AA:02", "select");
        pick(&mut menu, "paired", "select");
        assert_eq!(ask(&mut menu, "RequestConfirmation", (of(2), 42317u32).to_variant()), None);
        for n in [1, 3, 9] { refused(&mut menu, n) }
        assert_eq!(page(&menu).id, "code:device:AA:02");
        assert_eq!(pick(&mut menu, "yes", "select"), [Order::Answer(Reply::Yes)]);
        // It may be used while it is paired and connected, and then only if it is trusted, which BlueZ knows itself
        let service = |menu: &mut Menu, n| menu.asked("AuthorizeService", &(of(n), "uuid").to_variant());
        assert_eq!(service(&mut menu, 2), Some(Reply::Yes));
        menu.done(Done::Device(path(2), Ok(())));
        assert_eq!(service(&mut menu, 2), Some(Reply::Rejected));
        told(&mut menu);
        menu.back("device:AA:02");
        told(&mut menu);
        pick(&mut menu, "device:AA:01", "select");
        assert_eq!(pick(&mut menu, "connected", "select"), [Order::Connect(path(1))]);
        assert_eq!(service(&mut menu, 1), Some(Reply::Yes));
        assert_eq!(menu.asked("RequestAuthorization", &(of(1),).to_variant()), Some(Reply::Rejected), "connecting is not pairing");
        change(&mut menu, 1, "Connected", true);
        menu.done(Done::Device(path(1), Ok(())));
        told(&mut menu);
        assert_eq!(pick(&mut menu, "connected", "select"), [Order::Disconnect(path(1))]);
        assert_eq!(service(&mut menu, 1), Some(Reply::Rejected), "nor while it is disconnected");
    }

    #[test]
    fn a_code_after_the_window_is_gone() {
        let mut menu = with(&[(1, "Phone", "")]);
        pick(&mut menu, "device:AA:01", "select");
        pick(&mut menu, "paired", "select");
        menu.close();
        assert_eq!(menu.asked("RequestPinCode", &(ObjectPath::try_from(path(1)).unwrap(),).to_variant()), Some(Reply::Canceled));
        menu.done(Done::Device(path(1), Err(fault("AuthenticationCanceled", ""))));
        assert_eq!(orders(&mut menu), [Order::Notify("Could not pair with Phone: it needs a code, and the menu is closed".into())]);
    }

    #[test]
    fn a_device_that_says_nothing() {
        let mut menu = with(&[(1, "Phone", ""), (2, "Radio", "")]);
        assert_eq!(menu.deadline(), None);
        pick(&mut menu, "device:AA:01", "select");
        pick(&mut menu, "paired", "select");
        assert!(menu.deadline().is_some_and(|left| left <= PAIRING));
        menu.work.get_mut(&path(1)).unwrap().since -= PAIRING;
        menu.time();
        assert_eq!((orders(&mut menu), menu.deadline()), (vec![Order::CancelPairing(path(1))], None));
        menu.done(Done::Device(path(1), Err(fault("AuthenticationCanceled", ""))));
        assert_eq!(error(&told(&mut menu)), Some("Could not pair with Phone: it does not answer"));
    }

    #[test]
    fn off_and_blocked() {
        let mut menu = Menu::new();
        assert!(matches!(told(&mut menu).as_slice(), [ToShell::View(v)] if v.busy && v.id == "main"));
        menu.load(Ok([(HCI.to_string(), adapter(false))].into()));
        assert_eq!(orders(&mut menu), [Order::AskBlock]);
        told(&mut menu);
        assert_eq!((page(&menu).id.as_str(), ids(&menu)), ("off", vec!["power-on"]));
        menu.done(Done::Block(Block::Soft));
        assert!(told(&mut menu).is_empty());
        assert_eq!(pick(&mut menu, "power-on", "select"), [Order::TurnOn]);
        assert_eq!(pick(&mut menu, "power-on", "select"), []);
        menu.done(Done::On(Err("it stays off".into())));
        assert_eq!(error(&told(&mut menu)), Some("Could not turn on Bluetooth: it stays off"));
        assert_eq!(orders(&mut menu), [Order::AskBlock]);
        menu.done(Done::Block(Block::Hard));
        told(&mut menu);
        assert_eq!((page(&menu).empty.as_deref(), menu.deadline()), (Some(HARD), Some(AGAIN)));
        menu.time();
        assert_eq!(orders(&mut menu), [Order::AskBlock]);
        menu.done(Done::Block(Block::No));
        told(&mut menu);
        assert_eq!((page(&menu).id.as_str(), menu.deadline()), ("off", None));
        // The page begins again with a device, not with the switch that is the only row at first
        menu.load(Ok([(HCI.to_string(), adapter(true)), device(1, "Mouse", "pb")].into()));
        assert!(matches!(&told(&mut menu)[0], ToShell::View(v) if v.id == "main" && v.select.as_deref() == Some("device:AA:01")));
    }

    #[test]
    fn no_adapter_and_no_service() {
        let mut menu = Menu::new();
        menu.load(Ok(Objects::new()));
        told(&mut menu);
        assert!(page(&menu).busy);
        menu.done(Done::Block(Block::No));
        told(&mut menu);
        assert_eq!(page(&menu).empty.as_deref(), Some(NO_ADAPTER));
        menu.signal(Signal::Service(false));
        told(&mut menu);
        assert_eq!(page(&menu).empty.as_deref(), Some(NOT_RUNNING));
        assert!(menu.signal(Signal::Service(true)), "all is asked for again");
        // Some laptops take the adapter off the bus while it is blocked
        menu.block = Some(Block::Soft);
        menu.load(Ok(Objects::new()));
        told(&mut menu);
        assert_eq!(page(&menu).id, "off");
    }

    /// The view with which the window is told to empty its field, and what is selected then
    fn emptied(all: &[ToShell]) -> Option<&str> { all.iter().find_map(|m| if let ToShell::View(v) = m { v.query.as_deref().filter(|q| q.is_empty()).and(v.select.as_deref()) } else { None }) }

    #[test]
    fn switches() {
        let mut menu = with(&[(1, "Mouse", "pb"), (2, "Phone", "")]);
        let press = |menu: &mut Menu, id: &str| { let view = page(menu).id.clone(); menu.pick(&Pick { view, id: id.into(), ..Default::default() }); told(menu) };
        let busy = |menu: &Menu, id: &str| row(menu, id).state.contains(&State::Busy);
        // The text that has found the switch would hide what a scan finds
        assert_eq!(emptied(&press(&mut menu, "scan")), Some("scan"));
        assert_eq!((orders(&mut menu), busy(&menu, "scan")), (vec![Order::Scan(true)], true));
        press(&mut menu, "scan");
        assert_eq!(orders(&mut menu), [], "nobody knows yet what a second one would mean");
        menu.done(Done::Scan(true, Err(fault("InProgress", "Operation already in progress"))));
        assert_eq!((error(&told(&mut menu)), busy(&menu, "scan")), (Some("Could not start the scan: Bluetooth is busy"), false), "not with a connection, as that is about devices");
        for (id, property) in [("pairable", "Pairable"), ("discoverable", "Discoverable")] {
            assert_eq!(emptied(&press(&mut menu, id)), Some(id), "it stays selected");
            assert!(matches!(orders(&mut menu).as_slice(), [Order::Set { property: p, .. }] if *p == property) && busy(&menu, id));
            press(&mut menu, id);
            assert_eq!(orders(&mut menu), []);
            menu.done(Done::Set(HCI.into(), property, Ok(())));
            told(&mut menu);
            assert!(!busy(&menu, id));
        }
        assert_eq!(emptied(&press(&mut menu, "device:AA:01")), Some("connected"), "and not what was typed there the last time");
        assert_eq!(emptied(&press(&mut menu, "trusted")), Some("trusted"));
        assert_eq!((orders(&mut menu).len(), busy(&menu, "trusted")), (1, true));
        press(&mut menu, "trusted");
        assert_eq!(orders(&mut menu), []);
        // Of this device only
        menu.back("device:AA:01");
        told(&mut menu);
        pick(&mut menu, "device:AA:02", "select");
        assert!(!busy(&menu, "trusted"));
        // The end of a scan is on its way already
        let mut menu = with(&[]);
        menu.scan = true;
        press(&mut menu, "scan");
        assert_eq!(orders(&mut menu), [Order::Scan(false)]);
        menu.close();
        assert_eq!(orders(&mut menu), []);
    }

    #[test]
    fn long_names() {
        let mut menu = with(&[(1, &"Überlang 🎧 ".repeat(20), "pb")]);
        pick(&mut menu, "device:AA:01", "select");
        pick(&mut menu, "connected", "select");
        menu.done(Done::Device(path(1), Err(fault("Failed", "br-connection-page-timeout"))));
        assert_eq!(error(&told(&mut menu)), Some("Could not connect to Überlang 🎧 Überlang 🎧 Überl…: it is turned off or too far away"));
        assert_eq!(page(&menu).placeholder.as_deref().map(|p| p.chars().count()), Some(219), "the window cuts this one itself");
        let long = reason(&fault("Failed", &"no luck\n".repeat(200)));
        assert!(long.chars().count() <= REASON && long.starts_with("no luck no luck") && long.ends_with('…'), "{long}");
        assert_eq!((brief("a b", 3), brief("a bc", 3)), ("a b".into(), "a…".into()));
    }

    #[test]
    fn paired_and_connected() {
        let gone = || Err(fault("Failed", "br-connection-profile-unavailable"));
        let mut menu = with(&[(1, "Frame", "")]);
        pick(&mut menu, "device:AA:01", "select");
        let pair = |menu: &mut Menu, connected| {
            assert_eq!(pick(menu, "connected", "select"), [Order::Bond(path(1))]);
            for (name, on) in [("Connected", connected), ("Paired", true), ("Bonded", true)] { change(menu, 1, name, on) }
            menu.done(Done::Device(path(1), Ok(())));
            assert_eq!(orders(menu), [Order::Connect(path(1))]);
            menu.done(Done::Device(path(1), gone()));
            let told = told(menu);
            error(&told).map(String::from)
        };
        assert_eq!(pair(&mut menu, true), None, "the tile says that it is connected");
        change(&mut menu, 1, "Bonded", false);
        assert_eq!(pair(&mut menu, false).as_deref(), Some("Could not connect to Frame: nothing on this computer can use it"));
        // Without having been paired it is the only thing that was asked for
        assert_eq!(pick(&mut menu, "connected", "select"), [Order::Connect(path(1))]);
        change(&mut menu, 1, "Connected", true);
        menu.done(Done::Device(path(1), gone()));
        assert!(error(&told(&mut menu)).is_some());
    }

    #[test]
    fn bluez_ends_while_it_pairs() {
        let late = || Err(Fault { name: "org.freedesktop.DBus.Error.NoReply".into(), text: "Message recipient disconnected".into() });
        for closed in [false, true] {
            let mut menu = with(&[(1, "Phone", "")]);
            pick(&mut menu, "device:AA:01", "select");
            pick(&mut menu, "paired", "select");
            if closed { menu.close() }
            menu.signal(Signal::Service(false));
            menu.done(Done::Device(path(1), late()));
            let all = told(&mut menu);
            assert_eq!(error(&all), None, "the phone is not the problem");
            if closed { assert_eq!(orders(&mut menu), [Order::Notify(format!("Could not pair with Phone: {NOT_RUNNING}"))]) } else { assert_eq!(page(&menu).empty.as_deref(), Some(NOT_RUNNING)) }
        }
    }

    #[test]
    fn scanning() {
        let mut menu = with(&[]);
        assert_eq!(pick(&mut menu, "scan", "select"), [Order::Scan(true)]);
        menu.done(Done::Scan(true, Ok(())));
        told(&mut menu);
        assert!(page(&menu).busy && row(&menu, "scan").state.contains(&State::Active));
        assert_eq!(pick(&mut menu, "scan", "select"), [Order::Scan(false)]);
        menu.done(Done::Scan(false, Err(fault("Failed", "No discovery started"))));
        assert_eq!(error(&told(&mut menu)), Some("Another program is scanning"));
        // It must not go on without a window
        pick(&mut menu, "scan", "select");
        menu.close();
        menu.done(Done::Scan(true, Ok(())));
        assert_eq!(orders(&mut menu), [Order::Scan(false)]);
        menu.done(Done::Scan(false, Ok(())));
        assert_eq!(orders(&mut menu), []);
    }

    #[test]
    fn rfkill() {
        let one = |kind: &str, soft: &str, hard: &str| format!(r#"{{"type":"{kind}","soft":"{soft}","hard":"{hard}"}}"#);
        let all = |of: &[String]| block_in(format!(r#"{{"rfkilldevices":[{}]}}"#, of.join(",")).as_bytes());
        assert_eq!(all(&[one("wlan", "blocked", "blocked"), one("bluetooth", "unblocked", "unblocked")]), Block::No);
        assert_eq!(all(&[one("bluetooth", "unblocked", "unblocked"), one("bluetooth", "blocked", "unblocked")]), Block::Soft);
        assert_eq!(all(&[one("bluetooth", "blocked", "blocked")]), Block::Hard);
        assert_eq!((block_in(b""), block_in(b"no json")), (Block::No, Block::No));
    }
}

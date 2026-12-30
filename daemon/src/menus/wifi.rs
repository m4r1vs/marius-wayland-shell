//! Networks of NetworkManager. As in bluetooth.rs, `Menu` knows what there is and what the user looks at, makes the whole
//! page from that after each change, and leaves what is to be done to `wifi` as `Order`s.
//!
//! A password comes from the field, goes to NetworkManager over D-Bus and is forgotten. It must not get into an argument,
//! a file, the log or a text that is shown, so it is a `Secret` on its way, and errors that quote it are replaced.
use super::{here, bluetooth::{REASON, brief, turns}, bus::{self, *}, notify::{self, Urgency}};
use crate::server::Backend;
use gtk4::{gio, glib::{Variant, variant::ObjectPath}, prelude::*};
use protocol::*;
use std::{collections::{BTreeMap, BTreeSet, HashMap}, fmt, time::{Duration, Instant}};

/// The menu does not exist until this is true
pub const READY: bool = true;

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const SAVED: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const KIND: &str = "802-11-wireless";
const SECURITY: &str = "802-11-wireless-security";

const NOT_RUNNING: &str = "NetworkManager is not running";
const NO_ADAPTER: &str = "No Wi-Fi adapter found";
const HARD: &str = "Wi-Fi is blocked by a hardware switch";
const LOGIN: &str = "This network needs a user name. Set it up in the network settings first";
const WRONG: &str = "Wrong password";

/// NM_DEVICE_STATE, and why it is `FAILED`
const UNMANAGED: u32 = 10;
const READY_TO_USE: u32 = 30;
/// The password was right, or there is none
const ADDRESS: u32 = 70;
const CONNECTED: u32 = 100;
const DEACTIVATING: u32 = 110;
const FAILED: u32 = 120;
const NO_SECRETS: u32 = 7;
/// NM_ACTIVE_CONNECTION_STATE
const ACTIVATED: u32 = 2;
const ENDED: u32 = 4;

/// A scan takes two to four seconds, and its end can get lost
const SCAN: Duration = Duration::from_secs(10);
/// NetworkManager tries several times on its own, and waits 45 s for an address
const JOIN: Duration = Duration::from_secs(90);
/// How long the radio may take, and then the adapter
const TURN: Duration = Duration::from_secs(3);
const START: Duration = Duration::from_secs(10);
/// Signals come in groups, such as one for each network. The window gets the end of a group, or this much later
const GROUP: Duration = Duration::from_millis(15);
const GROUP_END: Duration = Duration::from_millis(80);

#[derive(Clone, PartialEq)]
struct Secret(String);
impl fmt::Debug for Secret { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("Secret") } }

/// What has to be known to connect
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind { Open, Owe, Wep, Psk, Sae, Login }

/// All access points with the same name
#[derive(Debug, Clone, PartialEq)]
struct Network { ssid: Vec<u8>, point: String, strength: u8, connected: bool, security: String, kind: Kind }

/// A connection that NetworkManager has stored
#[derive(Debug, Clone, PartialEq)]
struct Known { ssid: Vec<u8>, timestamp: u64, kind: Kind }

/// Something that we connect
#[derive(Debug)]
struct Try {
    number: usize, network: Network, since: Instant,
    /// Both are known when NetworkManager has answered, `connection` also before if it was stored already
    active: Option<String>, connection: Option<String>,
    /// Made for this, so it goes if it does not work
    new: bool,
    /// Why the adapter has failed
    reason: Option<u32>,
    /// The user wants another one now
    old: bool,
}

/// What has to be done outside of the menu
#[derive(Debug, PartialEq)]
enum Order {
    Scan { device: String }, Know(Vec<String>), Radio(bool), Quit,
    Activate { number: usize, connection: String, device: String },
    Add { number: usize, network: Network, password: Option<Secret>, device: String },
    Replace { number: usize, connection: String, kind: Kind, password: Secret, device: String },
    Disconnect { ssid: Vec<u8>, device: String }, Delete { ssid: Option<Vec<u8>>, connections: Vec<String> },
    Notify { text: String, good: bool },
}
/// How it went
enum Done {
    Scan(Answer<()>), Known(BTreeMap<String, Known>), Radio(bool, Answer<()>),
    /// The active connection, and the stored one
    Join(usize, Answer<(String, String)>),
    Row(Vec<u8>, &'static str, Answer<()>), Deleted,
}

#[derive(Debug, Clone, PartialEq)]
enum At { Main, Password { network: Network, connection: Option<String> } }
enum Service { Asking, Gone(String), There }

struct Menu {
    service: Service,
    objects: Objects,
    /// Always the same one if there are several
    adapter: Option<String>,
    /// By the path of the connection. `None` until they were read
    known: Option<BTreeMap<String, Known>>,
    reading: bool,
    /// They have changed since
    stale: bool,
    /// The adapter is ready and was asked for a scan
    looked: bool,
    /// Something to connect as soon as we know whether it needs a password
    want: Option<Vec<u8>>,
    /// Since when, and `LastScan` before
    scan: Option<(Instant, i64)>,
    /// The radio is being turned on
    turning: Option<Instant>,
    tries: Vec<Try>,
    count: usize,
    /// Active connections that are not there any more: the answer that names one can come after it is gone
    ended: BTreeSet<String>,
    /// What is done with a network, except connecting it
    work: BTreeMap<Vec<u8>, &'static str>,
    /// Networks as they are listed, and what that depends on. The signal changes all the time, the order must not
    order: Vec<Vec<u8>>,
    sorted: (BTreeSet<Vec<u8>>, Option<Vec<u8>>, i64),
    at: At,
    closed: bool,
    select: Option<String>,
    /// The rows are other ones than when something was typed
    afresh: bool,
    /// The network that could not be connected and why, and whether that was after the password
    broken: Option<(Network, String, bool)>,
    /// What the window has
    view: Option<View>,
    rows: Vec<Row>,
    out: Vec<ToShell>,
    orders: Vec<Order>,
}

fn value<T: gtk4::glib::variant::FromVariant>(of: Option<&Properties>, name: &str) -> Option<T> { of?.get(name)?.get() }
/// `None` if it is `/`, which means nothing
fn path(of: Option<&Properties>, name: &str) -> Option<String> { of?.get(name)?.str().filter(|p| *p != "/").map(String::from) }

/// A network can have any name, also one that turns the text around it
fn name(ssid: &[u8]) -> String { String::from_utf8_lossy(ssid).chars().filter(|c| !turns(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect() }
fn id(ssid: &[u8]) -> String { ssid.iter().map(|b| format!("{b:02x}")).collect() }
/// The same steps as `bars`, in words
fn strong(strength: u8) -> &'static str { ["No signal", "Weak", "Fair", "Good", "Strong"][[5, 30, 55, 80].iter().filter(|over| strength > **over).count()] }
fn signal(strength: u8) -> Option<Icon> { Some(Icon { level: Some(Level::signal(f64::from(strength) / 100.0)), ..Icon::name(&bars(strength)).unwrap_or_default() }) }
fn bars(strength: u8) -> String { format!("wifi-{}", [5, 30, 55, 80].iter().filter(|over| strength > **over).count()) }

/// As nmcli says it
fn security(flags: u32, wpa: u32, rsn: u32) -> (String, Kind) {
    const PSK: u32 = 0x100; const EAP: u32 = 0x200; const SAE: u32 = 0x400; const OWE: u32 = 0x800; const OWE_TM: u32 = 0x1000; const EAP_192: u32 = 0x2000;
    let (all, wep) = (wpa | rsn, flags & 1 != 0 && wpa | rsn == 0);
    let words = [("WEP", wep), ("WPA1", wpa != 0), ("WPA2", rsn & (PSK | EAP) != 0), ("WPA3", rsn & SAE != 0), ("OWE", all & OWE != 0), ("OWE-TM", all & OWE_TM != 0), ("802.1X", all & EAP != 0), ("WPA-EAP-SUITE-B-192", all & EAP_192 != 0)];
    let text = words.iter().filter(|(_, is)| *is).map(|(word, _)| *word).collect::<Vec<_>>().join("/");
    let kind = if all & PSK != 0 { Kind::Psk } else if all & SAE != 0 { Kind::Sae } else if all & (EAP | EAP_192) != 0 { Kind::Login } else if all & (OWE | OWE_TM) != 0 { Kind::Owe } else if wep { Kind::Wep } else { Kind::Open };
    (if text.is_empty() { "Open".into() } else { text }, kind)
}

impl Kind {
    fn password(self) -> bool { matches!(self, Self::Wep | Self::Psk | Self::Sae) }
    /// What is wrong with a password that cannot be right
    fn check(self, password: &str) -> Option<&'static str> {
        let hex = password.len() == 64 && password.bytes().all(|b| b.is_ascii_hexdigit());
        (self == Self::Psk && !hex && !(8..=63).contains(&password.len())).then_some("The password of this network has 8 to 63 characters")
    }
    /// The settings of a connection. NetworkManager adds the rest from the access point
    fn settings(self, password: Option<&str>) -> Option<HashMap<String, Variant>> {
        let mut all = HashMap::new();
        let mut add = |name: &str, value: Variant| { all.insert(name.to_string(), value); };
        let password = password.unwrap_or_default();
        match self {
            Self::Open | Self::Login => return None,
            Self::Owe => add("key-mgmt", "owe".to_variant()),
            Self::Psk | Self::Sae => {
                add("key-mgmt", if self == Self::Psk { "wpa-psk" } else { "sae" }.to_variant());
                add("psk", password.to_variant());
                // NetworkManager stores it, and does not ask an agent for it
                add("psk-flags", 0u32.to_variant());
            }
            Self::Wep => {
                let key = matches!(password.len(), 5 | 13) || (matches!(password.len(), 10 | 26) && password.bytes().all(|b| b.is_ascii_hexdigit()));
                add("key-mgmt", "none".to_variant());
                add("wep-key0", password.to_variant());
                add("wep-key-type", if key { 1u32 } else { 2 }.to_variant());
                add("wep-key-flags", 0u32.to_variant());
            }
        }
        Some(all)
    }
}

/// Why the adapter could not connect. `None` if somebody wanted that, such as another connection
fn failure(reason: Option<u32>) -> Option<String> {
    Some(match reason {
        Some(38 | 39 | 60) => return None,
        Some(NO_SECRETS) => WRONG,
        Some(53) => "Not in range",
        Some(5 | 6 | 15..=17) => "Could not get an address",
        Some(8) => "The network has ended the connection",
        Some(11) => "The network does not answer",
        Some(4) => "The adapter could not be set up",
        Some(9 | 10) => "The adapter could not log in",
        Some(35) => "The firmware of the adapter is missing",
        Some(36) => "The adapter is gone",
        Some(37) => "The computer went to sleep",
        Some(n) => return Some(format!("NetworkManager gave the reason {n}")),
        None => "The connection has ended",
    }.into())
}
fn reason(fault: &Fault) -> String {
    if fault.absent() { return NOT_RUNNING.into() }
    if fault.late() { return "NetworkManager does not answer".into() }
    match fault.name.rsplit('.').next().unwrap_or_default() {
        "PermissionDenied" | "NotAuthorized" | "AccessDenied" => "You are not allowed to do that".into(),
        "UnknownConnection" => "It is not saved any more".into(),
        "UnknownDevice" => "The adapter is gone".into(),
        "SpecificObjectNotFound" => "Not in range".into(),
        _ if fault.text.is_empty() => fault.name.clone(),
        _ => brief(&fault.text, REASON),
    }
}

impl Menu {
    fn new() -> Self {
        Self { service: Service::Asking, objects: BTreeMap::new(), adapter: None, known: None, reading: false, stale: false, looked: false, want: None, scan: None, turning: None, tries: vec![], count: 0, ended: BTreeSet::new(),
            work: BTreeMap::new(), order: vec![], sorted: Default::default(), at: At::Main, closed: false, select: None, afresh: false, broken: None, view: None, rows: vec![], out: vec![], orders: vec![] }
    }

    // ---- What there is

    fn of(&self, path: &str, interface: &str) -> Option<&Properties> { self.objects.get(path)?.get(interface) }
    fn device(&self, interface: &str) -> Option<&Properties> { self.of(self.adapter.as_ref()?, interface) }
    fn state(&self) -> u32 { value(self.device(DEVICE), "State").unwrap_or(0) }
    fn radio(&self) -> bool { value(self.of(ROOT, NM), "WirelessEnabled") != Some(false) }
    fn blocked(&self) -> bool { value(self.of(ROOT, NM), "WirelessHardwareEnabled") == Some(false) }
    fn last_scan(&self) -> i64 { value(self.device(WIRELESS), "LastScan").unwrap_or(-1) }
    fn knows(&self, ssid: &[u8]) -> Vec<&String> {
        let mut all: Vec<_> = self.known.iter().flatten().filter(|(_, known)| known.ssid == ssid).collect();
        all.sort_by_key(|(_, known)| std::cmp::Reverse(known.timestamp));
        all.into_iter().map(|(path, _)| path).collect()
    }
    /// One that somebody else connects
    fn connecting(&self) -> Option<&[u8]> {
        if !(READY_TO_USE + 1..CONNECTED).contains(&self.state()) { return None }
        let connection = path(self.of(&path(self.device(DEVICE), "ActiveConnection")?, ACTIVE), "Connection")?;
        self.known.as_ref()?.get(&connection).map(|known| known.ssid.as_slice())
    }

    /// Each access point as a network of its own. Those that hide their name are left out
    fn points(&self) -> Vec<Network> {
        let points = self.device(WIRELESS).and_then(|w| w.get("AccessPoints")).map(|list| list.iter().filter_map(|p| p.str().map(String::from)).collect::<Vec<_>>()).unwrap_or_default();
        let used = path(self.device(WIRELESS), "ActiveAccessPoint").filter(|_| self.state() == CONNECTED);
        points.into_iter().filter_map(|point| {
            let about = self.of(&point, POINT)?;
            let ssid = value::<Vec<u8>>(Some(about), "Ssid").filter(|ssid| ssid.iter().any(|b| *b != 0))?;
            let number = |name| value::<u32>(Some(about), name).unwrap_or(0);
            let ((security, kind), connected) = (security(number("Flags"), number("WpaFlags"), number("RsnFlags")), used.as_ref() == Some(&point));
            Some(Network { ssid, strength: value(Some(about), "Strength").unwrap_or(0), connected, security, kind, point })
        }).collect()
    }
    /// One for each name: the access point in use, or else the strongest
    fn networks(&self) -> BTreeMap<Vec<u8>, Network> {
        let mut all: BTreeMap<Vec<u8>, Network> = BTreeMap::new();
        for new in self.points() {
            if all.get(&new.ssid).is_none_or(|old| (new.connected, new.strength) > (old.connected, old.strength)) { all.insert(new.ssid.clone(), new); }
        }
        all
    }

    /// NetworkManager was asked for everything
    fn load(&mut self, found: Answer<Objects>) {
        match found {
            Ok(objects) => { self.service = Service::There; self.objects = objects; self.read() }
            Err(fault) => {
                self.objects.clear();
                // Also if the unit that the bus wants to start is not there
                let gone = fault.absent() || fault.name.contains("systemd1") || fault.name.contains("Spawn");
                self.service = Service::Gone(if gone { NOT_RUNNING.into() } else { format!("Wi-Fi does not work: {}", reason(&fault)) });
            }
        }
        self.changed();
    }

    /// Asks for what is stored
    fn read(&mut self) {
        if self.reading { self.stale = true; return }
        (self.reading, self.stale) = (true, false);
        self.orders.push(Order::Know(self.objects.iter().filter(|(_, o)| o.contains_key(SAVED)).map(|(path, _)| path.clone()).collect()));
    }

    /// Returns whether everything has to be loaded again
    fn signal(&mut self, signal: Signal) -> bool {
        match signal {
            Signal::Service(true) => return true,
            Signal::Service(false) => {
                self.objects.clear();
                (self.known, self.want) = (None, None);
                self.service = Service::Gone(NOT_RUNNING.into());
                for old in std::mem::take(&mut self.tries) { if self.closed && !old.old { self.failed(&old.network, NOT_RUNNING) } }
            }
            Signal::Added { path, interfaces } => {
                let saved = interfaces.contains_key(SAVED);
                self.objects.entry(path).or_default().extend(interfaces);
                if saved { self.read() }
            }
            Signal::Removed { path, interfaces } => {
                if let Some(object) = self.objects.get_mut(&path) {
                    object.retain(|name, _| !interfaces.contains(name));
                    if object.is_empty() { self.objects.remove(&path); }
                }
                if interfaces.iter().any(|i| i == SAVED) { self.read() }
                if interfaces.iter().any(|i| i == ACTIVE) { self.ended.insert(path); }
            }
            Signal::Changed { path, interface, now, gone } => if let Some(properties) = self.objects.get_mut(&path).and_then(|o| o.get_mut(&interface)) {
                properties.retain(|name, _| !gone.contains(name));
                properties.extend(now);
            },
            // This one says why, and comes before the active connection ends. The property has forgotten it soon after
            Signal::Other { path, interface, name, args } => match (interface.as_str(), name.as_str()) {
                (DEVICE, "StateChanged") if Some(&path) == self.adapter.as_ref() => if let Some((DEACTIVATING | FAILED, _, reason)) = args.get::<(u32, u32, u32)>() && let Some(last) = self.tries.last_mut() { last.reason = Some(reason) },
                (SAVED, "Updated") => self.read(),
                _ => return false,
            },
        }
        self.changed();
        false
    }

    /// What follows from other objects
    fn changed(&mut self) {
        if self.device(DEVICE).is_none() {
            let state = |about: &Interfaces| value::<u32>(about.get(DEVICE), "State").unwrap_or(0);
            // The one that is used, or could be
            self.adapter = self.objects.iter().filter(|(_, o)| o.contains_key(WIRELESS)).max_by_key(|(_, o)| state(o)).map(|(path, _)| path.clone());
        }
        let on = self.radio();
        if self.turning.is_some() && on && self.state() >= READY_TO_USE { self.turning = None }
        // It can always be found again on the page of networks, but not if there is none
        if !on || self.adapter.is_none() { self.at = At::Main; self.broken = None }
        // Not if it is lower, as it is when the adapter has begun again
        if self.scan.is_some_and(|(_, before)| self.last_scan() > before || !on || self.adapter.is_none()) { self.scan = None }
        let networks = self.networks();
        let connected = networks.values().find(|n| n.connected).map(|n| n.ssid.clone());
        if connected.is_some() { self.broken = None }
        let sorted = (networks.keys().cloned().collect(), connected, self.last_scan());
        if sorted != self.sorted {
            let mut all: Vec<_> = networks.into_values().collect();
            all.sort_by_key(|n| std::cmp::Reverse((n.connected, n.strength)));
            self.order = all.into_iter().map(|n| n.ssid).collect();
            self.sorted = sorted;
        }
        self.look();
    }

    /// Asks for a scan whenever the adapter has become ready
    fn look(&mut self) {
        let ready = matches!(self.service, Service::There) && self.radio() && self.state() >= READY_TO_USE && !self.closed;
        if ready && !std::mem::replace(&mut self.looked, ready) && let Some(device) = self.adapter.clone() {
            self.scan = Some((Instant::now(), self.last_scan()));
            self.orders.push(Order::Scan { device });
        }
        self.looked = ready;
    }

    // ---- What the user sees

    /// This computer, the network and the internet. A connection is made from left to right, and where it does not work
    /// is where the line is broken
    fn way(&self, networks: &BTreeMap<Vec<u8>, Network>) -> Body {
        let part = |icon: Option<Icon>, title: &str, text: Option<String>, state: State, link: Link| Part { icon, title: Some(title.into()), text, state, link };
        let internet = |text: Option<&str>, state, link| part(Icon::name("web"), "Internet", text.map(String::from), state, link);
        let ours = self.tries.iter().find(|t| !t.old).map(|t| t.network.ssid.as_slice());
        let used = networks.values().find(|n| n.connected);
        let parts = if let Some(ssid) = ours.or(self.connecting()).filter(|ssid| used.is_none_or(|n| n.ssid != *ssid)) {
            let network = networks.get(ssid);
            // Not those of the connection before
            let state = if used.is_none() { self.state() } else { 0 };
            let (first, second) = (state < ADDRESS, (ADDRESS..CONNECTED).contains(&state));
            let icon = network.map_or(Icon::name("wifi-0"), |n| signal(n.strength));
            [part(icon, &name(ssid), Some(if first { "Connecting…" } else { "Connected" }.into()), if first { State::Other } else { State::Active }, if first { Link::Busy } else { Link::Done }),
                internet(second.then_some("Getting an address…"), if second { State::Other } else { State::Disabled }, if second { Link::Busy } else { Link::Open })]
        } else if let Some(n) = used {
            let band = value::<u32>(self.of(&n.point, POINT), "Frequency").map(|mhz| match mhz { 0..3000 => "2.4 GHz", 3000..5925 => "5 GHz", _ => "6 GHz" });
            let text = [Some(strong(n.strength)), band].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            // NM_CONNECTIVITY_STATE. If it was not told whom to ask, or not to, it claims that everything works
            let looks = ["ConnectivityCheckAvailable", "ConnectivityCheckEnabled"].iter().all(|key| value::<bool>(self.of(ROOT, NM), key) == Some(true));
            let (text2, state, link) = match value::<u32>(self.of(ROOT, NM), "Connectivity").filter(|_| looks) {
                Some(1 | 3) => ("No answer", State::Urgent, Link::Failed), Some(2) => ("Wants you to log in", State::Urgent, Link::Failed), Some(4) => ("Works", State::Active, Link::Done),
                Some(_) => ("Checking…", State::Other, Link::Busy), None => ("Not checked", State::Other, Link::Done),
            };
            [part(signal(n.strength), &name(&n.ssid), Some(text), State::Active, Link::Done), internet(Some(text2), state, link)]
        } else if let Some((n, why, late)) = &self.broken {
            let icon = networks.get(&n.ssid).map_or(Icon::name("wifi-0"), |n| signal(n.strength));
            if *late { [part(icon, &name(&n.ssid), n.kind.password().then(|| "Password accepted".into()), State::Active, Link::Done), internet(Some(why), State::Urgent, Link::Failed)] }
            else { [part(icon, &name(&n.ssid), Some(why.clone()), State::Urgent, Link::Failed), internet(None, State::Disabled, Link::Open)] }
        } else {
            [part(Icon::name("wifi-0"), "No network", None, State::Disabled, Link::Open), internet(None, State::Disabled, Link::Open)]
        };
        Body { parts: [here()].into_iter().chain(parts).collect(), ..Default::default() }
    }

    fn page(&self) -> (View, Vec<Row>) {
        let plain = View { id: "main".into(), icon: Icon::name("wifi-4"), search: Search::Title, ..Default::default() };
        let main = View { placeholder: Some("Search Networks…".into()), ..plain.clone() };
        let says = |text: &str| (View { id: "message".into(), accent: Accent::Off, icon: Icon::name("wifi-off"), input: Input::None, placeholder: Some("Wi-Fi".into()), empty: Some(text.into()), ..plain.clone() }, vec![]);
        match &self.service {
            Service::Gone(text) => return says(text),
            Service::Asking => return (View { busy: true, ..main }, vec![]),
            Service::There => {}
        }
        let turning = self.turning.is_some();
        if self.adapter.is_none() { return says(NO_ADAPTER) }
        if self.blocked() && !turning { return says(HARD) }
        if !self.radio() || turning {
            let (hint, state) = if turning { (Some("Turning on…".into()), vec![State::Busy]) } else { (None, vec![]) };
            let row = Row { icon: Icon::name("wifi-4"), hint, state, ..Row::new("enable", "Enable Wi-Fi") };
            return (View { id: "off".into(), layout: Layout::Tiles, columns: 1, accent: Accent::Off, icon: Icon::name("wifi-off"), placeholder: Some("Wi-Fi Is Off".into()), busy: turning, ..plain }, vec![row]);
        }
        if let At::Password { network, .. } = &self.at {
            let text = format!("The network uses {}", network.security);
            return (View { id: "password".into(), parent: Some("main".into()), layout: Layout::Prompt, input: Input::Secret, icon: Icon::name("lockscreen"), placeholder: Some(format!("Password for {}…", name(&network.ssid))), text: Some(text), ..plain }, vec![]);
        }
        let (networks, other) = (self.networks(), self.connecting());
        let mut rows: Vec<Row> = self.order.iter().filter_map(|ssid| networks.get(ssid)).map(|n| self.row(n, other)).collect();
        // The row that turns it off would be the only one, and selected. Who has just turned it on may press Enter once more
        let waits = rows.is_empty() && self.scan.is_some() && self.state() >= READY_TO_USE;
        let text = match self.state() {
            UNMANAGED => Some("NetworkManager leaves this Wi-Fi adapter to others"),
            state if state < READY_TO_USE => Some("The Wi-Fi adapter is not ready"),
            _ if waits => Some("Scanning…"),
            _ if rows.is_empty() => Some("No networks"),
            _ => None,
        };
        if !waits { rows.push(Row { icon: Icon::name("wifi-off"), state: vec![State::Urgent], ..Row::new("disable", "Disable Wi-Fi") }) }
        let body = text.is_none().then(|| self.way(&networks));
        (View { body, text: text.map(String::from), ..main }, rows)
    }

    fn row(&self, n: &Network, other: Option<&[u8]>) -> Row {
        let ours = self.tries.iter().any(|t| !t.old && t.network.ssid == n.ssid);
        let doing = self.work.get(&n.ssid).copied().or((ours || other == Some(&n.ssid)).then_some("Connecting…"));
        let hint = doing.map_or_else(|| if n.connected { format!("Connected · {}", n.security) } else { n.security.clone() }, String::from);
        let action = |id: &str, label: &str, key: &str| Action { key: Some(key.into()), ..Action::new(id, label) };
        let disconnect = n.connected.then(|| action("disconnect", "Disconnect", "alt+d"));
        let forget = (!self.knows(&n.ssid).is_empty()).then(|| Action { confirm: Some("Forget it?".into()), danger: true, ..action("forget", "Forget", "alt+f") });
        Row {
            hint: Some(hint), icon: signal(n.strength), state: n.connected.then_some(State::Active).into_iter().chain(doing.map(|_| State::Busy)).collect(),
            actions: [Action::new("connect", "Connect")].into_iter().chain(disconnect).chain(forget).collect(), ..Row::new(id(&n.ssid), name(&n.ssid))
        }
    }

    /// Tells the window what is different now
    fn show(&mut self) {
        if self.closed { return self.out.clear() }
        let (view, rows) = self.page();
        let was = self.view.as_ref().map(|old| old.id.clone());
        // From a page about the adapter, all of it begins again. The first networks can come later than the page. Until then
        // the row that turns them off is selected, or one that the window remembers from before
        let bare = self.rows.len() < 2 && self.view.as_ref().is_some_and(|old| old.id == "main" && old.text.is_some());
        if view.id == "main" && was.as_ref().is_some_and(|id| ["off", "message"].contains(&id.as_str())) { self.afresh = true }
        if view.id == "main" && rows.len() > 1 && (self.afresh || bare) && self.select.is_none() { self.select = Some(rows[0].id.clone()) }
        let (select, query) = (self.select.take(), std::mem::take(&mut self.afresh).then(String::new));
        // An error comes after the page that it is about
        let told = std::mem::take(&mut self.out);
        // A page takes back a question, so one is only sent for a reason. The end of a scan is none
        let quiet = self.view.as_ref().is_some_and(|old| old.busy && View { busy: false, scan: false, ..old.clone() } == view);
        if quiet && select.is_none() && query.is_none() { self.out.push(ToShell::Done(Empty {})) }
        else if self.view.as_ref() != Some(&view) || select.is_some() || query.is_some() { self.out.push(ToShell::View(Box::new(View { select, query, ..view.clone() }))) }
        // Those of another page are gone with it
        if was.as_ref() != Some(&view.id) { self.rows.clear() }
        if rows != self.rows { self.out.push(ToShell::Set(rows.clone())) }
        // The shell takes an error for the end of what it was busy with
        let again = view.busy && told.iter().any(|m| matches!(m, ToShell::Error(_)));
        self.out.extend(told);
        if again { self.out.push(ToShell::View(Box::new(view.clone()))) }
        (self.view, self.rows) = (Some(view), rows);
    }

    /// Without NetworkManager the page itself says why nothing works
    fn fail(&mut self, text: String) { if self.closed { self.orders.push(Order::Notify { text, good: false }) } else if !matches!(self.service, Service::Gone(_)) { self.out.push(ToShell::Error(Failure { text })) } }
    /// Connecting did not work. The notification has nothing around it that says what this is about
    fn failed(&mut self, network: &Network, why: &str) {
        let name = name(&network.ssid);
        // The way shows where it is broken, and why
        let shown = self.broken.as_ref().is_some_and(|(n, ..)| n.ssid == network.ssid) && self.networks().values().all(|n| !n.connected);
        if !self.closed && shown && self.at == At::Main { return }
        self.fail(if self.closed { format!("Failed to connect to {name}: {why}") } else { format!("Could not connect to {name}: {why}") });
    }

    // ---- What the user does

    /// Not for something that was sent before the page was another one
    fn sees(&self, view: &str) -> bool { self.view.as_ref().is_some_and(|v| v.id == view) }

    fn pick(&mut self, pick: &Pick) {
        if !self.sees(&pick.view) { return }
        match pick.id.as_str() {
            "enable" if self.turning.is_none() => { self.turning = Some(Instant::now()); self.orders.push(Order::Radio(true)) }
            "disable" => self.orders.push(Order::Radio(false)),
            _ => {}
        }
        let Some(network) = self.networks().into_values().find(|n| id(&n.ssid) == pick.id) else { return };
        let (Some(device), false) = (self.adapter.clone(), self.work.contains_key(&network.ssid)) else { return };
        let ssid = network.ssid.clone();
        match pick.action.as_str() {
            "disconnect" if network.connected => { self.work.insert(ssid.clone(), "Disconnecting…"); self.orders.push(Order::Disconnect { ssid, device }) }
            "forget" => {
                let connections: Vec<String> = self.knows(&ssid).into_iter().cloned().collect();
                if connections.is_empty() { return }
                self.work.insert(ssid.clone(), "Forgetting…");
                self.orders.push(Order::Delete { ssid: Some(ssid), connections });
            }
            "disconnect" => {}
            _ if network.connected => self.out.push(ToShell::Note(Note { text: format!("Already connected to {}", name(&ssid)) })),
            _ if self.known.is_none() => self.want = Some(ssid),
            _ => self.join(network),
        }
    }

    /// Connects it, or asks for what is missing
    fn join(&mut self, network: Network) {
        if self.tries.iter().any(|t| !t.old && t.network.ssid == network.ssid) { return }
        if let Some(connection) = self.knows(&network.ssid).first().map(|c| c.to_string()) {
            // What was stored counts, not what the network can do besides
            let kind = self.known.iter().flatten().find(|(path, _)| **path == connection).map_or(network.kind, |(_, known)| known.kind);
            return self.start(Network { kind, ..network }, Some(connection.clone()), |number, _, device| Order::Activate { number, connection, device });
        }
        if network.kind == Kind::Login { return self.fail(LOGIN.into()) }
        if network.kind.password() { return self.ask(network, None) }
        self.start(network, None, |number, network, device| Order::Add { number, network, password: None, device });
    }

    /// The page for a password. The field is empty, as the window would put back what was typed for another network
    fn ask(&mut self, network: Network, connection: Option<String>) { (self.at, self.afresh) = (At::Password { network, connection }, true) }

    fn start(&mut self, network: Network, connection: Option<String>, order: impl FnOnce(usize, Network, String) -> Order) {
        let Some(device) = self.adapter.clone() else { return };
        // The adapter only does one, so whatever was on its way ends now
        self.broken = None;
        for before in &mut self.tries { before.old = true }
        self.count += 1;
        self.tries.push(Try { number: self.count, network: network.clone(), since: Instant::now(), active: None, new: connection.is_none(), connection, reason: None, old: false });
        self.orders.push(order(self.count, network, device));
    }

    fn submit(&mut self, view: &str, password: String) {
        if !self.sees(view) { return }
        let At::Password { network, connection } = &self.at else { return };
        if password.is_empty() { return self.back(view) }
        if let Some(why) = network.kind.check(&password) { return self.fail(why.into()) }
        let (mut network, connection, password) = (network.clone(), connection.clone(), Secret(password));
        if connection.is_none() {
            // Its access point may be another one by now. Not one that is protected in another way, as the password is not for that
            match self.points().into_iter().filter(|n| n.ssid == network.ssid && n.kind == network.kind).max_by_key(|n| n.strength) {
                Some(now) => network = now,
                None => return self.failed(&network, "Not in range"),
            }
        }
        self.at = At::Main;
        self.select = Some(id(&network.ssid));
        self.start(network, connection.clone(), |number, network, device| match connection {
            Some(connection) => Order::Replace { number, connection, kind: network.kind, password, device },
            None => Order::Add { number, network, password: Some(password), device },
        });
    }

    fn back(&mut self, view: &str) {
        if !self.sees(view) { return }
        if let At::Password { network, .. } = std::mem::replace(&mut self.at, At::Main) { self.select = Some(id(&network.ssid)) }
    }

    /// When to look again although nothing has happened
    fn deadline(&self) -> Option<Duration> {
        let turning = self.turning.map(|since| (if self.radio() { START } else { TURN }).saturating_sub(since.elapsed()));
        let scan = self.scan.map(|(since, _)| SCAN.saturating_sub(since.elapsed()));
        self.tries.iter().map(|t| JOIN.saturating_sub(t.since.elapsed())).chain(turning).chain(scan).min()
    }
    fn time(&mut self) {
        if self.scan.is_some_and(|(since, _)| since.elapsed() >= SCAN) { self.scan = None }
        if self.turning.is_some_and(|since| since.elapsed() >= if self.radio() { START } else { TURN }) {
            self.turning = None;
            // With the radio on, the page of networks says that the adapter is not ready
            if !self.radio() && !self.blocked() { self.fail(HARD.into()) }
        }
    }

    // ---- How it went

    /// Whether what we connect has come to an end
    fn check(&mut self) {
        for mut done in std::mem::take(&mut self.tries) {
            let active = done.active.as_ref().map(|path| if self.ended.contains(path) { ENDED } else { value(self.of(path, ACTIVE), "State").unwrap_or(0) });
            match active {
                Some(ACTIVATED) => {
                    if done.old { continue }
                    // The way says it while the window is open
                    if self.closed { self.orders.push(Order::Notify { text: format!("Connected to {}", name(&done.network.ssid)), good: true }) }
                }
                Some(ENDED) => self.lost(done),
                _ if done.since.elapsed() >= JOIN => { done.reason = Some(11); self.lost(done) }
                _ => self.tries.push(done),
            }
        }
    }

    fn lost(&mut self, done: Try) {
        // It would only be in the way, with a password that may be wrong
        if done.new && let Some(connection) = done.connection.clone() { self.orders.push(Order::Delete { ssid: None, connections: vec![connection] }) }
        let Some(why) = failure(done.reason).filter(|_| !done.old) else { return };
        self.broken = Some((done.network.clone(), why.clone(), matches!(done.reason, Some(5 | 6 | 15..=17))));
        if done.reason != Some(NO_SECRETS) { return self.failed(&done.network, &why) }
        self.wrong(done, &why);
    }

    /// Asks for the password again, unless the user does something else by now
    fn wrong(&mut self, done: Try, why: &str) {
        if done.network.kind == Kind::Login { return self.failed(&done.network, "Wrong user name or password. Change it in the network settings") }
        if self.closed || self.at != At::Main || !done.network.kind.password() { return self.failed(&done.network, why) }
        self.ask(done.network, done.connection.filter(|_| !done.new));
        self.fail(why.into());
    }

    fn done(&mut self, done: Done) {
        match done {
            Done::Scan(Ok(())) | Done::Deleted => {}
            // It scans already, has just done it, or cannot. If it knows nothing yet, the first one is more likely
            Done::Scan(Err(_)) => if !self.networks().is_empty() { self.scan = None },
            Done::Known(known) => {
                self.reading = false;
                self.known = Some(known);
                if self.stale { self.read() }
                if let Some(network) = self.want.take().and_then(|ssid| self.networks().remove(&ssid)).filter(|_| self.at == At::Main && !self.closed) { self.join(network) }
            }
            Done::Radio(false, Ok(())) => self.orders.push(Order::Quit),
            Done::Radio(true, Ok(())) => {}
            Done::Radio(on, Err(fault)) => { self.turning = None; self.fail(format!("Could not turn {} Wi-Fi: {}", if on { "on" } else { "off" }, reason(&fault))) }
            Done::Row(ssid, what, result) => {
                self.work.remove(&ssid);
                if let Err(fault) = result { self.fail(format!("Could not {what} {}: {}", name(&ssid), reason(&fault))) }
            }
            Done::Join(number, result) => {
                let Some(place) = self.tries.iter().position(|t| t.number == number) else { return };
                match result {
                    Ok((active, connection)) => { let this = &mut self.tries[place]; (this.active, this.connection) = (Some(active), Some(connection)) }
                    Err(fault) => {
                        let this = self.tries.remove(place);
                        let secret = fault.name.ends_with("InvalidProperty") && [".psk", ".wep-key"].iter().any(|p| fault.text.contains(p));
                        if this.old {} else if secret { self.wrong(this, WRONG) } else { self.failed(&this.network, &reason(&fault)) }
                    }
                }
            }
        }
    }
}

// ---- What the orders do

fn object(path: &str) -> Answer<ObjectPath> { ObjectPath::try_from(path).map_err(|_| Fault { name: "error".into(), text: "this is no path".into() }) }

/// What is stored for networks. A hotspot of our own is none
fn known(bus: &gio::DBusConnection, connections: &[String]) -> BTreeMap<String, Known> {
    connections.iter().filter_map(|path| Some((path.clone(), read(&settings(bus, path).ok()?)?))).collect()
}
type Settings = HashMap<String, HashMap<String, Variant>>;
fn settings(bus: &gio::DBusConnection, connection: &str) -> Answer<Settings> { Ok(call(bus, NM, connection, SAVED, "GetSettings", None, SHORT)?.child_value(0).get().unwrap_or_default()) }
fn read(settings: &Settings) -> Option<Known> {
    let (connection, wifi) = (settings.get("connection")?, settings.get(KIND)?);
    if connection.get("type")?.str() != Some(KIND) || wifi.get("mode").is_some_and(|mode| mode.str() == Some("ap")) { return None }
    let kind = match settings.get(SECURITY).and_then(|s| s.get("key-mgmt")?.str()) { None => Kind::Open, Some("wpa-psk") => Kind::Psk, Some("sae") => Kind::Sae, Some("owe") => Kind::Owe, Some("none") => Kind::Wep, Some(_) => Kind::Login };
    Some(Known { ssid: wifi.get("ssid")?.get()?, timestamp: connection.get("timestamp").and_then(|t| t.get()).unwrap_or(0), kind })
}

/// The active connection, and the stored one
fn activate(bus: &gio::DBusConnection, connection: &str, device: &str) -> Answer<(String, String)> {
    let args = (object(connection)?, object(device)?, object("/")?).to_variant();
    let active = call(bus, NM, ROOT, NM, "ActivateConnection", Some(&args), LONG)?;
    Ok((active.child_value(0).str().unwrap_or_default().into(), connection.into()))
}
fn add(bus: &gio::DBusConnection, network: &Network, password: Option<&str>, device: &str) -> Answer<(String, String)> {
    let mut settings = Settings::from([(KIND.to_string(), HashMap::from([("ssid".to_string(), network.ssid.to_variant())]))]);
    if let Some(security) = network.kind.settings(password) { settings.insert(SECURITY.into(), security); }
    let args = (settings, object(device)?, object(&network.point)?).to_variant();
    let answer = call(bus, NM, ROOT, NM, "AddAndActivateConnection", Some(&args), LONG)?;
    Ok((answer.child_value(1).str().unwrap_or_default().into(), answer.child_value(0).str().unwrap_or_default().into()))
}
/// Gives a stored connection another password
fn replace(bus: &gio::DBusConnection, connection: &str, kind: Kind, password: &str, device: &str) -> Answer<(String, String)> {
    let mut settings = settings(bus, connection)?;
    settings.entry(SECURITY.into()).or_default().extend(kind.settings(Some(password)).unwrap_or_default());
    call(bus, NM, connection, SAVED, "Update", Some(&(settings,).to_variant()), SHORT)?;
    activate(bus, connection, device)
}
/// NetworkManager may quote what it does not like
fn hide(fault: Fault, password: &str) -> Fault { if fault.text.contains(password) { Fault { text: "the settings are not valid".into(), ..fault } } else { fault } }

fn work(order: Order, bus: Answer<gio::DBusConnection>) -> Done {
    let ask = |bus: &gio::DBusConnection, path: &str, interface: &str, method: &str| call(bus, NM, path, interface, method, None, LONG).map(|_| ());
    match order {
        Order::Scan { device } => Done::Scan(bus.and_then(|bus| call(&bus, NM, &device, WIRELESS, "RequestScan", Some(&(HashMap::<String, Variant>::new(),).to_variant()), LONG)).map(|_| ())),
        Order::Know(connections) => Done::Known(bus.map(|bus| known(&bus, &connections)).unwrap_or_default()),
        Order::Radio(on) => Done::Radio(on, bus.and_then(|bus| bus::set(&bus, NM, ROOT, NM, "WirelessEnabled", &on.to_variant()))),
        Order::Activate { number, connection, device } => Done::Join(number, bus.and_then(|bus| activate(&bus, &connection, &device))),
        Order::Add { number, network, password, device } => {
            let password = password.map(|p| p.0);
            Done::Join(number, bus.and_then(|bus| add(&bus, &network, password.as_deref(), &device)).map_err(|fault| match &password { Some(p) => hide(fault, p), None => fault }))
        }
        Order::Replace { number, connection, kind, password, device } => Done::Join(number, bus.and_then(|bus| replace(&bus, &connection, kind, &password.0, &device)).map_err(|fault| hide(fault, &password.0))),
        Order::Disconnect { ssid, device } => Done::Row(ssid, "disconnect", bus.and_then(|bus| ask(&bus, &device, DEVICE, "Disconnect"))),
        Order::Delete { ssid, connections } => {
            let result = bus.and_then(|bus| connections.iter().map(|connection| ask(&bus, connection, SAVED, "Delete")).fold(Ok(()), Result::and));
            match ssid { Some(ssid) => Done::Row(ssid, "forget", result), None => Done::Deleted }
        }
        Order::Quit | Order::Notify { .. } => unreachable!("no job"),
    }
}

pub fn wifi(window: &Backend) {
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
        let _signals = pump.watch(&bus, NM);
        menu.load(objects(&bus, NM, "/org/freedesktop"));
        let (mut jobs, mut group): (usize, Option<Instant>) = (0, None);
        loop {
            menu.check();
            if group.is_some_and(|since| since.elapsed() >= GROUP_END) { group = None }
            if group.is_none() { tell(&mut menu) }
            for order in std::mem::take(&mut menu.orders) {
                match order {
                    Order::Quit => return,
                    Order::Notify { text, good } => {
                        let (icon, urgency) = if good { ("network-wireless", Urgency::Low) } else { ("network-wireless-offline", Urgency::Normal) };
                        notify::brief("wifi", "Wi-Fi", &text, icon, urgency);
                    }
                    order => { jobs += 1; pump.job(move |bus| work(order, bus)) }
                }
            }
            if menu.closed && jobs == 0 && menu.tries.is_empty() { break }
            let next = pump.next(if group.is_some() { Some(GROUP) } else { menu.deadline() });
            group = matches!(next, Happened::Signal(_)).then(|| group.unwrap_or_else(Instant::now));
            match next {
                Happened::Shell(FromShell::Pick(pick)) => menu.pick(&pick),
                Happened::Shell(FromShell::Back(back)) => menu.back(&back.view),
                Happened::Shell(FromShell::Submit(typed)) => menu.submit(&typed.view, typed.text),
                Happened::Shell(_) | Happened::Call(_) => {}
                Happened::Signal(signal) => if menu.signal(signal) { menu.load(objects(&bus, NM, "/org/freedesktop")) },
                Happened::Job(done) => { jobs -= 1; menu.done(done) }
                Happened::Closed => menu.closed = true,
                Happened::Time => menu.time(),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const WLAN: &str = "/org/freedesktop/NetworkManager/Devices/3";
    const PSK: u32 = 0x100;
    type Point<'a> = (&'a str, u8, u32, u32, u32);

    fn values(all: &[(&str, Variant)]) -> Properties { all.iter().map(|(name, value)| (name.to_string(), value.clone())).collect() }
    fn paths(all: &[String]) -> Variant { all.iter().map(|p| ObjectPath::try_from(p.as_str()).unwrap()).collect::<Vec<_>>().to_variant() }
    fn one(path: &str) -> Variant { ObjectPath::try_from(path).unwrap().to_variant() }
    fn point(n: usize) -> String { format!("/ap/{n}") }
    /// A radio that is on, an adapter in `state`, and the networks around it, of which the first one is used if it is connected
    fn world(state: u32, points: &[Point]) -> Objects {
        let used = if state == CONNECTED { point(0) } else { "/".into() };
        let adapter = [(DEVICE.to_string(), values(&[("State", state.to_variant())])),
            (WIRELESS.to_string(), values(&[("AccessPoints", paths(&(0..points.len()).map(point).collect::<Vec<_>>())), ("ActiveAccessPoint", one(&used)), ("LastScan", 1i64.to_variant())]))];
        let points = points.iter().enumerate().map(|(n, (ssid, strength, flags, wpa, rsn))| (point(n), Interfaces::from([(POINT.to_string(), values(&[
            ("Ssid", ssid.as_bytes().to_variant()), ("Strength", strength.to_variant()), ("Flags", flags.to_variant()), ("WpaFlags", wpa.to_variant()), ("RsnFlags", rsn.to_variant())]))])));
        [(ROOT.to_string(), Interfaces::from([(NM.to_string(), values(&[("WirelessEnabled", true.to_variant()), ("WirelessHardwareEnabled", true.to_variant())]))])), (WLAN.to_string(), adapter.into())].into_iter().chain(points).collect()
    }
    const AROUND: &[Point] = &[("Studio", 40, 1, 0, PSK), ("Studio", 90, 1, 0, PSK), ("Guest", 58, 0, 0, 0), ("Café", 67, 1, 0, PSK), ("campus", 50, 1, 0, 0x200), ("", 99, 1, 0, PSK)];

    fn told(menu: &mut Menu) -> Vec<ToShell> { menu.check(); menu.show(); std::mem::take(&mut menu.out) }
    fn orders(menu: &mut Menu) -> Vec<Order> { std::mem::take(&mut menu.orders) }
    /// `known` are the names of networks that are stored, at `/saved/<name>`
    fn with(objects: Objects, known: &[&str]) -> Menu {
        let mut menu = Menu::new();
        told(&mut menu);
        menu.load(Ok(objects));
        menu.done(Done::Known(known.iter().map(|n| (format!("/saved/{n}"), Known { ssid: n.as_bytes().into(), timestamp: 1, kind: Kind::Psk })).collect()));
        told(&mut menu);
        orders(&mut menu);
        menu
    }
    fn page(menu: &Menu) -> &View { menu.view.as_ref().expect("a page") }
    fn titles(menu: &Menu) -> Vec<&str> { menu.rows.iter().map(|r| r.title.as_str()).collect() }
    fn row<'a>(menu: &'a Menu, title: &str) -> &'a Row { menu.rows.iter().find(|r| r.title == title).expect("the row") }
    fn pick(menu: &mut Menu, title: &str, action: &str) -> Vec<ToShell> {
        let (view, id) = (page(menu).id.clone(), row(menu, title).id.clone());
        menu.pick(&Pick { view, id, action: action.into(), ..Default::default() });
        told(menu)
    }
    fn error(all: &[ToShell]) -> Option<&str> { all.iter().find_map(|m| if let ToShell::Error(f) = m { Some(f.text.as_str()) } else { None }) }
    fn note(all: &[ToShell]) -> Option<&str> { all.iter().find_map(|m| if let ToShell::Note(n) = m { Some(n.text.as_str()) } else { None }) }
    fn change(menu: &mut Menu, path: &str, interface: &str, all: &[(&str, Variant)]) { menu.signal(Signal::Changed { path: path.into(), interface: interface.into(), now: values(all), gone: vec![] }); }
    /// The active connection `/active/<n>` is there, is `state`, or is gone for this reason
    fn active(menu: &mut Menu, n: usize, state: u32) { menu.signal(Signal::Added { path: format!("/active/{n}"), interfaces: [(ACTIVE.to_string(), values(&[("State", state.to_variant())]))].into() }); }
    fn ends(menu: &mut Menu, n: usize, state: u32, reason: u32) {
        menu.signal(Signal::Other { path: WLAN.into(), interface: DEVICE.into(), name: "StateChanged".into(), args: (state, 50u32, reason).to_variant() });
        menu.signal(Signal::Removed { path: format!("/active/{n}"), interfaces: vec![ACTIVE.into()] });
    }

    #[test]
    fn list_of_networks() {
        let mut menu = with(world(CONNECTED, AROUND), &["Studio"]);
        assert_eq!(titles(&menu), ["Studio", "Café", "Guest", "campus", "Disable Wi-Fi"], "the one in use, then by signal");
        let about = |title| { let r = row(&menu, title); (r.hint.clone().unwrap_or_default(), r.icon.as_ref().and_then(|i| i.name.clone()).unwrap_or_default(), r.state.clone()) };
        assert_eq!(about("Studio"), ("Connected · WPA2".into(), "wifi-2".into(), vec![State::Active]), "of the one in use, although another one is stronger");
        assert_eq!((about("Guest").0, about("campus").0, about("Disable Wi-Fi").2), ("Open".into(), "WPA2/802.1X".into(), vec![State::Urgent]));
        let actions = |title| row(&menu, title).actions.iter().map(|a| a.id.as_str()).collect::<Vec<_>>();
        assert_eq!((actions("Studio"), actions("Guest")), (vec!["connect", "disconnect", "forget"], vec!["connect"]));
        // The signal alone moves nothing, a scan does
        change(&mut menu, &point(2), POINT, &[("Strength", 99u8.to_variant())]);
        assert!(matches!(told(&mut menu).as_slice(), [ToShell::Set(_)]));
        assert_eq!((titles(&menu)[2], row(&menu, "Guest").icon.as_ref().and_then(|i| i.name.as_deref())), ("Guest", Some("wifi-4")));
        change(&mut menu, WLAN, WIRELESS, &[("LastScan", 2i64.to_variant())]);
        assert!(told(&mut menu).iter().all(|m| !matches!(m, ToShell::View(_))), "the end of a scan is no new page, as that would take a question back");
        assert_eq!(titles(&menu)[1], "Guest");
    }

    #[test]
    fn words_of_nmcli() {
        for (flags, wpa, rsn, text, kind) in [(0, 0, 0, "Open", Kind::Open), (1, 0, 0, "WEP", Kind::Wep), (1, PSK, 0, "WPA1", Kind::Psk), (1, PSK, PSK, "WPA1/WPA2", Kind::Psk), (1, 0, PSK | 0x400, "WPA2/WPA3", Kind::Psk),
            (1, 0, 0x400, "WPA3", Kind::Sae), (1, 0, 0x200, "WPA2/802.1X", Kind::Login), (0, 0, 0x800, "OWE", Kind::Owe), (0, 0, 0x1000, "OWE-TM", Kind::Owe), (1, 0, 0x2000, "WPA-EAP-SUITE-B-192", Kind::Login)] {
            assert_eq!(security(flags, wpa, rsn), (text.to_string(), kind));
        }
        assert_eq!([0, 5, 6, 30, 31, 55, 56, 80, 81].map(bars), ["wifi-0", "wifi-0", "wifi-1", "wifi-1", "wifi-2", "wifi-2", "wifi-3", "wifi-3", "wifi-4"]);
        assert_eq!((name(b"Two\nLines\x1b"), id(b"A\n")), ("Two Lines ".into(), "410a".into()));
        assert_eq!(name("\u{202e}gnp.exe\u{2069}".as_bytes()), "gnp.exe", "nothing that turns the sentence around it");
    }

    #[test]
    fn settings_of_a_connection() {
        let of = |kind: Kind, password: &str| kind.settings(Some(password)).map(|all| { let mut all: Vec<_> = all.into_iter().map(|(name, value)| format!("{name}={}", value.print(false))).collect(); all.sort(); all.join(" ") });
        assert_eq!(of(Kind::Open, ""), None);
        assert_eq!(of(Kind::Psk, "secret 1").as_deref(), Some("key-mgmt='wpa-psk' psk-flags=0 psk='secret 1'"));
        assert_eq!(of(Kind::Sae, "x").as_deref(), Some("key-mgmt='sae' psk-flags=0 psk='x'"));
        assert_eq!(of(Kind::Wep, "12345").as_deref(), Some("key-mgmt='none' wep-key-flags=0 wep-key-type=1 wep-key0='12345'"));
        assert_eq!(of(Kind::Wep, "a phrase").as_deref(), Some("key-mgmt='none' wep-key-flags=0 wep-key-type=2 wep-key0='a phrase'"));
        for (password, good) in [("1234567", false), ("12345678", true), (&"x".repeat(63), true), (&"x".repeat(64), false), (&"a1".repeat(32), true)] { assert_eq!(Kind::Psk.check(password).is_none(), good, "{password}") }
        assert_eq!(Kind::Sae.check("1"), None);
    }

    #[test]
    fn what_is_stored() {
        let wifi = |kind: &str, mode: &str| Settings::from([("connection".into(), HashMap::from([("type".into(), kind.to_variant()), ("id".into(), "Another name".to_variant()), ("timestamp".into(), 7u64.to_variant())])),
            (KIND.into(), HashMap::from([("ssid".into(), b"Attic".to_variant()), ("mode".into(), mode.to_variant())]))]);
        assert_eq!(read(&wifi(KIND, "infrastructure")), Some(Known { ssid: b"Attic".into(), timestamp: 7, kind: Kind::Open }));
        for (stored, kind) in [("wpa-psk", Kind::Psk), ("sae", Kind::Sae), ("none", Kind::Wep), ("owe", Kind::Owe), ("wpa-eap", Kind::Login)] {
            let mut all = wifi(KIND, "infrastructure");
            all.insert(SECURITY.into(), HashMap::from([("key-mgmt".to_string(), stored.to_variant())]));
            assert_eq!(read(&all).map(|known| known.kind), Some(kind));
        }
        assert_eq!((read(&wifi("vpn", "infrastructure")), read(&wifi(KIND, "ap")), read(&Settings::new())), (None, None, None));
        // The one that was used last
        let mut menu = with(world(30, AROUND), &[]);
        menu.done(Done::Known([("/a", 1), ("/b", 9), ("/c", 5)].map(|(p, timestamp)| (p.to_string(), Known { ssid: b"Guest".into(), timestamp, kind: Kind::Open })).into()));
        assert_eq!(menu.knows(b"Guest"), ["/b", "/c", "/a"]);
    }

    #[test]
    fn connecting() {
        let mut menu = with(world(CONNECTED, AROUND), &["Studio", "Café"]);
        assert_eq!(note(&pick(&mut menu, "Studio", "connect")), Some("Already connected to Studio"));
        assert!(orders(&mut menu).is_empty());
        pick(&mut menu, "Café", "connect");
        assert_eq!(orders(&mut menu), [Order::Activate { number: 1, connection: "/saved/Café".into(), device: WLAN.into() }]);
        assert_eq!((row(&menu, "Café").hint.as_deref(), &row(&menu, "Café").state[..]), (Some("Connecting…"), &[State::Busy][..]));
        pick(&mut menu, "Café", "connect");
        assert!(orders(&mut menu).is_empty(), "once is enough");
        // The end can come before the answer that says what it was
        active(&mut menu, 1, 1);
        active(&mut menu, 1, ACTIVATED);
        menu.done(Done::Join(1, Ok(("/active/1".into(), "/saved/Café".into()))));
        assert_eq!((note(&told(&mut menu)), menu.tries.len()), (None, 0));
        // An open one that does not work is not kept
        pick(&mut menu, "Guest", "connect");
        assert!(matches!(orders(&mut menu).as_slice(), [Order::Add { number: 2, password: None, network, .. }] if network.ssid == b"Guest"));
        menu.done(Done::Join(2, Ok(("/active/2".into(), "/new".into()))));
        active(&mut menu, 2, 1);
        assert_eq!(told(&mut menu).len(), 0);
        ends(&mut menu, 2, FAILED, 5);
        assert_eq!(error(&told(&mut menu)), Some("Could not connect to Guest: Could not get an address"));
        assert_eq!(orders(&mut menu), [Order::Delete { ssid: None, connections: vec!["/new".into()] }]);
        assert_eq!(error(&pick(&mut menu, "campus", "connect")), Some(LOGIN));
    }

    #[test]
    fn another_one_instead() {
        let mut menu = with(world(30, AROUND), &["Café"]);
        pick(&mut menu, "Guest", "connect");
        menu.done(Done::Join(1, Ok(("/active/1".into(), "/new".into()))));
        pick(&mut menu, "Café", "connect");
        orders(&mut menu);
        ends(&mut menu, 1, DEACTIVATING, 60);
        assert_eq!((error(&told(&mut menu)), menu.tries.len()), (None, 1), "nobody wants the first one any more");
        assert_eq!(orders(&mut menu), [Order::Delete { ssid: None, connections: vec!["/new".into()] }]);
        // Also if it was somebody else
        menu.done(Done::Join(2, Ok(("/active/2".into(), "/saved/Café".into()))));
        ends(&mut menu, 2, DEACTIVATING, 60);
        assert_eq!((error(&told(&mut menu)), menu.tries.len(), orders(&mut menu)), (None, 0, vec![]));
    }

    #[test]
    fn passwords() {
        let mut menu = with(world(30, AROUND), &["Studio"]);
        pick(&mut menu, "Café", "connect");
        assert_eq!((page(&menu).id.as_str(), page(&menu).input, page(&menu).placeholder.as_deref()), ("password", Input::Secret, Some("Password for Café…")));
        // Half of it was typed, then the radio went off and on. The window has kept that for the page
        for on in [false, true] { change(&mut menu, ROOT, NM, &[("WirelessEnabled", on.to_variant())]); told(&mut menu); }
        orders(&mut menu);
        assert_eq!(page(&menu).id, "main");
        let new = pick(&mut menu, "Café", "connect");
        assert!(matches!(new.as_slice(), [ToShell::View(v)] if v.id == "password" && v.query.as_deref() == Some("")), "{new:?}");
        menu.submit("password", "short".into());
        assert_eq!(error(&told(&mut menu)), Some("The password of this network has 8 to 63 characters"));
        menu.submit("password", "wrong password".into());
        assert_eq!((told(&mut menu).len(), page(&menu).id.as_str(), row(&menu, "Café").hint.as_deref()), (2, "main", Some("Connecting…")));
        let all = orders(&mut menu);
        assert!(matches!(all.as_slice(), [Order::Add { password: Some(p), .. }] if p.0 == "wrong password"));
        assert!(!format!("{all:?}").contains("wrong"), "not even by accident");
        menu.done(Done::Join(1, Ok(("/active/1".into(), "/new".into()))));
        ends(&mut menu, 1, FAILED, NO_SECRETS);
        assert_eq!((error(&told(&mut menu)), page(&menu).id.as_str()), (Some(WRONG), "password"));
        assert_eq!(orders(&mut menu), [Order::Delete { ssid: None, connections: vec!["/new".into()] }]);
        menu.submit("password", String::new());
        told(&mut menu);
        assert_eq!((orders(&mut menu).len(), page(&menu).id.as_str()), (0, "main"), "an empty one goes back");
        // A stored one is changed
        pick(&mut menu, "Studio", "connect");
        orders(&mut menu);
        menu.done(Done::Join(2, Ok(("/active/2".into(), "/saved/Studio".into()))));
        ends(&mut menu, 2, FAILED, NO_SECRETS);
        assert_eq!(error(&told(&mut menu)), Some(WRONG));
        assert!(orders(&mut menu).is_empty(), "it is not deleted");
        menu.submit("password", "right password".into());
        assert!(matches!(orders(&mut menu).as_slice(), [Order::Replace { connection, password, .. }] if connection == "/saved/Studio" && password.0 == "right password"));
        assert_eq!(hide(Fault { name: "x".into(), text: "psk 'right password' is bad".into() }, "right password").text, "the settings are not valid");
    }

    #[test]
    fn another_access_point() {
        let mut menu = with(world(30, &[("Mesh", 80, 1, 0, PSK), ("Mesh", 90, 0, 0, 0), ("Mesh", 30, 1, 0, PSK), ("Mesh", 40, 1, 0, PSK)]), &[]);
        let leaves = |menu: &mut Menu, n: usize| menu.signal(Signal::Removed { path: point(n), interfaces: vec![POINT.into()] });
        leaves(&mut menu, 1);
        told(&mut menu);
        pick(&mut menu, "Mesh", "connect");
        // An open one with the same name comes, and the one from before goes
        menu.signal(Signal::Added { path: point(1), interfaces: world(30, &[("", 0, 0, 0, 0), ("Mesh", 90, 0, 0, 0)]).remove(&point(1)).unwrap() });
        leaves(&mut menu, 0);
        menu.submit("password", "a password".into());
        let all = orders(&mut menu);
        assert!(matches!(all.as_slice(), [Order::Add { network, password: Some(_), .. }] if network.point == point(3) && network.kind == Kind::Psk), "the strongest that needs it, {all:?}");
        ends(&mut menu, 1, FAILED, 5);
        let mut menu = with(world(30, &[("Mesh", 80, 1, 0, PSK)]), &[]);
        pick(&mut menu, "Mesh", "connect");
        leaves(&mut menu, 0);
        menu.submit("password", "a password".into());
        assert_eq!((orders(&mut menu), error(&told(&mut menu)), page(&menu).id.as_str()), (vec![], Some("Could not connect to Mesh: Not in range"), "password"));
        let fault = |text: String| Fault { name: format!("{NM}.Device.SpecificObjectNotFound"), text };
        assert_eq!(reason(&fault("The access point /ap/1 was not in the scan list.".into())), "Not in range");
        assert!(reason(&Fault { name: "x".into(), text: "x ".repeat(500) }).chars().count() <= REASON);
    }

    #[test]
    fn before_all_is_known() {
        let mut menu = Menu::new();
        assert!(matches!(told(&mut menu).as_slice(), [ToShell::View(v)] if v.busy && v.id == "main"));
        menu.load(Ok(world(30, AROUND)));
        told(&mut menu);
        assert_eq!(orders(&mut menu), [Order::Know(vec![]), Order::Scan { device: WLAN.into() }]);
        pick(&mut menu, "Café", "connect");
        assert_eq!((orders(&mut menu).len(), page(&menu).id.as_str()), (0, "main"), "it may not need a password");
        menu.done(Done::Known([("/saved".to_string(), Known { ssid: "Café".into(), timestamp: 0, kind: Kind::Sae })].into()));
        assert!(matches!(orders(&mut menu).as_slice(), [Order::Activate { .. }]));
        assert_eq!(menu.tries[0].network.kind, Kind::Sae, "as it is stored, although the network also has WPA2");
    }

    #[test]
    fn disconnect_and_forget() {
        let mut menu = with(world(CONNECTED, AROUND), &["Studio"]);
        pick(&mut menu, "Studio", "disconnect");
        assert_eq!(orders(&mut menu), [Order::Disconnect { ssid: b"Studio".into(), device: WLAN.into() }]);
        assert_eq!(row(&menu, "Studio").hint.as_deref(), Some("Disconnecting…"));
        menu.done(Done::Row(b"Studio".into(), "disconnect", Err(Fault { name: format!("{NM}.PermissionDenied"), text: "x".into() })));
        assert_eq!(error(&told(&mut menu)), Some("Could not disconnect Studio: You are not allowed to do that"));
        pick(&mut menu, "Studio", "forget");
        assert_eq!(orders(&mut menu), [Order::Delete { ssid: Some(b"Studio".into()), connections: vec!["/saved/Studio".into()] }]);
        pick(&mut menu, "Guest", "forget");
        assert!(orders(&mut menu).is_empty());
    }

    #[test]
    fn the_radio() {
        let mut menu = with(world(20, &[]), &[]);
        change(&mut menu, ROOT, NM, &[("WirelessEnabled", false.to_variant())]);
        told(&mut menu);
        assert_eq!((page(&menu).id.as_str(), titles(&menu)), ("off", vec!["Enable Wi-Fi"]));
        pick(&mut menu, "Enable Wi-Fi", "select");
        assert_eq!(orders(&mut menu), [Order::Radio(true)]);
        change(&mut menu, ROOT, NM, &[("WirelessEnabled", true.to_variant())]);
        told(&mut menu);
        assert!(page(&menu).busy && page(&menu).id == "off", "the adapter is not ready yet");
        change(&mut menu, WLAN, DEVICE, &[("State", 30u32.to_variant())]);
        told(&mut menu);
        assert_eq!((orders(&mut menu), page(&menu).id.as_str()), (vec![Order::Scan { device: WLAN.into() }], "main"));
        // The row that turns it off would be the only one, and one Enter too many turns it off again
        assert_eq!((titles(&menu), page(&menu).text.as_deref(), page(&menu).busy, page(&menu).scan), (vec![], Some("Scanning…"), false, false));
        menu.done(Done::Scan(Err(Fault { name: "x".into(), text: "it scans already".into() })));
        change(&mut menu, WLAN, WIRELESS, &[("LastScan", (-1i64).to_variant())]);
        told(&mut menu);
        assert!(menu.rows.is_empty(), "still nothing is known");
        // The first one is selected when they come, also if the window remembers another one
        let few = world(30, AROUND);
        for n in 0..AROUND.len() { menu.signal(Signal::Added { path: point(n), interfaces: few[&point(n)].clone() }); }
        change(&mut menu, WLAN, WIRELESS, &[("AccessPoints", few[WLAN][WIRELESS]["AccessPoints"].clone())]);
        assert!(matches!(&told(&mut menu)[0], ToShell::View(v) if v.select == Some(id("Studio".as_bytes()))));
        change(&mut menu, WLAN, WIRELESS, &[("AccessPoints", paths(&[]))]);
        told(&mut menu);
        // It is there if there are no networks, and does not stay selected when one comes
        change(&mut menu, WLAN, WIRELESS, &[("LastScan", 2i64.to_variant())]);
        told(&mut menu);
        assert_eq!((titles(&menu), page(&menu).text.as_deref()), (vec!["Disable Wi-Fi"], Some("No networks")));
        menu.load(Ok(world(30, AROUND)));
        assert!(matches!(&told(&mut menu)[0], ToShell::View(v) if v.select == Some(id("Studio".as_bytes()))));
        orders(&mut menu);
        pick(&mut menu, "Disable Wi-Fi", "select");
        assert_eq!(orders(&mut menu), [Order::Radio(false)]);
        menu.done(Done::Radio(false, Ok(())));
        assert_eq!(orders(&mut menu), [Order::Quit]);
        // It stays off
        change(&mut menu, ROOT, NM, &[("WirelessEnabled", false.to_variant())]);
        told(&mut menu);
        pick(&mut menu, "Enable Wi-Fi", "select");
        menu.turning = menu.turning.map(|since| since - TURN);
        menu.time();
        assert_eq!(error(&told(&mut menu)), Some(HARD));
        change(&mut menu, ROOT, NM, &[("WirelessHardwareEnabled", false.to_variant())]);
        told(&mut menu);
        assert_eq!(page(&menu).empty.as_deref(), Some(HARD));
    }

    #[test]
    fn what_is_missing() {
        let mut menu = with(world(30, &[]), &[]);
        assert_eq!((page(&menu).busy, page(&menu).scan, page(&menu).text.as_deref(), titles(&menu)), (false, false, Some("Scanning…"), vec![]));
        menu.done(Done::Scan(Err(Fault { name: "x".into(), text: "x".into() })));
        menu.scan = menu.scan.map(|(since, before)| (since - SCAN, before));
        menu.time();
        told(&mut menu);
        assert_eq!((page(&menu).busy, page(&menu).scan, page(&menu).text.as_deref(), titles(&menu)), (false, false, Some("No networks"), vec!["Disable Wi-Fi"]));
        menu.signal(Signal::Removed { path: WLAN.into(), interfaces: vec![DEVICE.into(), WIRELESS.into()] });
        told(&mut menu);
        assert_eq!(page(&menu).empty.as_deref(), Some(NO_ADAPTER));
        menu.signal(Signal::Service(false));
        menu.fail("Could not turn off Wi-Fi: NetworkManager does not answer".into());
        assert_eq!(error(&told(&mut menu)), None, "the page says why");
        assert_eq!(page(&menu).empty.as_deref(), Some(NOT_RUNNING));
        assert!(menu.signal(Signal::Service(true)), "all is asked for again");
    }

    #[test]
    fn after_the_window_is_gone() {
        let mut menu = with(world(30, AROUND), &["Café"]);
        pick(&mut menu, "Café", "connect");
        menu.closed = true;
        orders(&mut menu);
        menu.done(Done::Join(1, Ok(("/active/1".into(), "/saved/Café".into()))));
        ends(&mut menu, 1, FAILED, 53);
        assert!(told(&mut menu).is_empty());
        assert_eq!(orders(&mut menu), [Order::Notify { text: "Failed to connect to Café: Not in range".into(), good: false }]);
    }

    #[test]
    fn way_to_the_internet() {
        let parts = |menu: &Menu| page(menu).body.as_ref().expect("way").parts.clone();
        // Disconnected
        let mut menu = with(world(READY_TO_USE, AROUND), &["Café"]);
        let p = parts(&menu);
        assert_eq!((p.len(), p[0].title.as_deref(), p[1].title.as_deref(), p[1].link, p[2].title.as_deref(), p[2].link), (3, Some("This computer"), Some("No network"), Link::Open, Some("Internet"), Link::Open));
        assert!(row(&menu, "Studio").icon.as_ref().and_then(|i| i.level.as_ref()).is_some_and(|l| l.form == Form::Signal && (l.value - 0.9).abs() < 1e-9));
        // Connecting: before ADDRESS, then ADDRESS..CONNECTED
        pick(&mut menu, "Café", "connect");
        menu.done(Done::Join(1, Ok(("/active/1".into(), "/saved/Café".into()))));
        change(&mut menu, WLAN, DEVICE, &[("State", 50u32.to_variant())]);
        told(&mut menu);
        let p = parts(&menu);
        assert_eq!((p[1].title.as_deref(), p[1].text.as_deref(), p[1].link, p[2].text.as_deref(), p[2].link), (Some("Café"), Some("Connecting…"), Link::Busy, None, Link::Open));
        change(&mut menu, WLAN, DEVICE, &[("State", ADDRESS.to_variant())]);
        told(&mut menu);
        let p = parts(&menu);
        assert_eq!((p[1].text.as_deref(), p[1].link, p[2].text.as_deref(), p[2].link), (Some("Connected"), Link::Done, Some("Getting an address…"), Link::Busy));
        // Late failure (after password) shows broken link to Internet and suppresses duplicate error banner
        ends(&mut menu, 1, FAILED, 5);
        assert_eq!(error(&told(&mut menu)), None);
        let p = parts(&menu);
        assert_eq!((p[1].title.as_deref(), p[1].text.as_deref(), p[1].link, p[2].text.as_deref(), p[2].link, p[2].state),
            (Some("Café"), Some("Password accepted"), Link::Done, Some("Could not get an address"), Link::Failed, State::Urgent));
        // Early failure shows broken link to network
        pick(&mut menu, "Guest", "connect");
        menu.done(Done::Join(2, Ok(("/active/2".into(), "/new".into()))));
        ends(&mut menu, 2, FAILED, 53);
        assert_eq!(error(&told(&mut menu)), None);
        let p = parts(&menu);
        assert_eq!((p[1].title.as_deref(), p[1].text.as_deref(), p[1].link, p[1].state, p[2].link), (Some("Guest"), Some("Not in range"), Link::Failed, State::Urgent, Link::Open));
        // Connected with band, strength label, and NM connectivity states
        let mut menu = with(world(CONNECTED, AROUND), &["Studio"]);
        change(&mut menu, &point(0), POINT, &[("Strength", 85u8.to_variant()), ("Frequency", 5180u32.to_variant())]);
        change(&mut menu, ROOT, NM, &[("Connectivity", 4u32.to_variant())]);
        told(&mut menu);
        let p = parts(&menu);
        assert_eq!((p[1].title.as_deref(), p[1].text.as_deref(), p[1].link), (Some("Studio"), Some("Strong · 5 GHz"), Link::Done));
        assert!(p[1].icon.as_ref().and_then(|i| i.level.as_ref()).is_some_and(|l| l.form == Form::Signal && (l.value - 0.85).abs() < 1e-9));
        assert_eq!((p[2].text.as_deref(), p[2].state, p[2].link), (Some("Not checked"), State::Other, Link::Done), "without connectivity check enabled");
        change(&mut menu, ROOT, NM, &[("ConnectivityCheckAvailable", true.to_variant()), ("ConnectivityCheckEnabled", true.to_variant())]);
        for (state, text, ui, link) in [(4u32, "Works", State::Active, Link::Done), (2, "Wants you to log in", State::Urgent, Link::Failed), (1, "No answer", State::Urgent, Link::Failed), (3, "No answer", State::Urgent, Link::Failed), (0, "Checking…", State::Other, Link::Busy)] {
            change(&mut menu, ROOT, NM, &[("Connectivity", state.to_variant())]);
            told(&mut menu);
            let p = parts(&menu);
            assert_eq!((p[2].text.as_deref(), p[2].state, p[2].link), (Some(text), ui, link), "connectivity {state}");
        }
        assert_eq!([0, 20, 40, 60, 90].map(strong), ["No signal", "Weak", "Fair", "Good", "Strong"]);
    }
}

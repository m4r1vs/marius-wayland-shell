//! D-Bus for menus. A menu makes a `Pump` in its thread and gets everything through it: what the user does, signals,
//! calls to objects of its own, and the ends of its jobs. Calls here block, so those that take long belong into a job.
//! What is in a call is never logged, as it can be a password.
#![allow(dead_code)] // Until the menus that use it are there
use async_channel::{Receiver, Sender, unbounded};
use gtk4::{gio, glib::{self, Variant}, prelude::*};
use protocol::FromShell;
use std::{cell::Cell, collections::BTreeMap, future::{Future, poll_fn}, pin::pin, task::Poll, thread, time::Duration};

/// For most calls, in milliseconds
pub const SHORT: i32 = 5_000;
/// For those that wait for a device
pub const LONG: i32 = 30_000;

/// By interface and name
pub type Properties = BTreeMap<String, Variant>;
pub type Interfaces = BTreeMap<String, Properties>;
/// By path
pub type Objects = BTreeMap<String, Interfaces>;

/// What went wrong: the name of the error, such as `org.bluez.Error.Failed`, and what the service says about it
#[derive(Debug, Clone, PartialEq)]
pub struct Fault { pub name: String, pub text: String }
impl Fault {
    /// Nobody has this name on the bus, or there is no bus
    pub fn absent(&self) -> bool {
        ["org.freedesktop.DBus.Error.ServiceUnknown", "org.freedesktop.DBus.Error.NameHasNoOwner", "org.freedesktop.DBus.Error.Spawn.ServiceNotFound", "bus"].contains(&self.name.as_str())
    }
    pub fn late(&self) -> bool { ["org.freedesktop.DBus.Error.NoReply", "org.freedesktop.DBus.Error.Timeout", "late"].contains(&self.name.as_str()) }
}
impl From<glib::Error> for Fault {
    fn from(mut error: glib::Error) -> Self {
        let name = gio::DBusError::remote_error(&error).map(String::from);
        gio::DBusError::strip_remote_error(&mut error);
        let name = name.unwrap_or_else(|| if error.matches(gio::IOErrorEnum::TimedOut) { "late" } else { "error" }.into());
        Self { name, text: error.message().into() }
    }
}
pub type Answer<T> = Result<T, Fault>;

/// A connection of our own, so what is registered on it goes with it. `DBUS_SYSTEM_BUS_ADDRESS` replaces the real one
pub fn system() -> Answer<gio::DBusConnection> {
    let open = || {
        let address = gio::dbus_address_get_for_bus_sync(gio::BusType::System, gio::Cancellable::NONE)?;
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE)
    };
    open().map_err(|error: glib::Error| Fault { name: "bus".into(), text: error.message().into() })
}

/// `args` is a tuple, also for one argument: `Some(&(true,).to_variant())`. So is what comes back
pub fn call(bus: &gio::DBusConnection, dest: &str, path: &str, interface: &str, method: &str, args: Option<&Variant>, limit: i32) -> Answer<Variant> {
    bus.call_sync(Some(dest), path, interface, method, args, None, gio::DBusCallFlags::NONE, limit, gio::Cancellable::NONE).map_err(|error| {
        let fault = Fault::from(error);
        eprintln!("{method}: {}", fault.name);
        fault
    })
}
pub fn get(bus: &gio::DBusConnection, dest: &str, path: &str, interface: &str, property: &str) -> Answer<Variant> {
    let answer = call(bus, dest, path, "org.freedesktop.DBus.Properties", "Get", Some(&(interface, property).to_variant()), SHORT)?;
    Ok(plain(answer.child_value(0)))
}
pub fn all(bus: &gio::DBusConnection, dest: &str, path: &str, interface: &str) -> Answer<Properties> {
    Ok(properties(&call(bus, dest, path, "org.freedesktop.DBus.Properties", "GetAll", Some(&(interface,).to_variant()), SHORT)?.child_value(0)))
}
pub fn set(bus: &gio::DBusConnection, dest: &str, path: &str, interface: &str, property: &str, value: &Variant) -> Answer<()> {
    call(bus, dest, path, "org.freedesktop.DBus.Properties", "Set", Some(&(interface, property, value).to_variant()), SHORT).map(|_| ())
}
/// All that the object manager of a service at `path` has
pub fn objects(bus: &gio::DBusConnection, dest: &str, path: &str) -> Answer<Objects> {
    let answer = call(bus, dest, path, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None, SHORT)?;
    Ok(entries(&answer.child_value(0)).map(|(path, value)| (path, interfaces(&value))).collect())
}

/// Without the variants around it
fn plain(value: Variant) -> Variant { if value.type_() == glib::VariantTy::VARIANT { plain(value.child_value(0)) } else { value } }
/// Of a dictionary whose keys are texts or paths
fn entries(dict: &Variant) -> impl Iterator<Item = (String, Variant)> { dict.iter().filter_map(|e| Some((e.child_value(0).str()?.to_string(), e.child_value(1)))) }
fn properties(dict: &Variant) -> Properties { entries(dict).map(|(name, value)| (name, plain(value))).collect() }
fn interfaces(dict: &Variant) -> Interfaces { entries(dict).map(|(name, value)| (name, properties(&value))).collect() }
fn texts(list: &Variant) -> Vec<String> { list.iter().filter_map(|t| Some(t.str()?.to_string())).collect() }

#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    /// `gone` are the ones whose value has to be asked for
    Changed { path: String, interface: String, now: Properties, gone: Vec<String> },
    Added { path: String, interfaces: Interfaces },
    Removed { path: String, interfaces: Vec<String> },
    /// The service has started or ended
    Service(bool),
    Other { path: String, interface: String, name: String, args: Variant },
}

/// Something calls an object of ours. It has to be answered with `reply.return_value(…)` or `reply.return_dbus_error(…)`,
/// at any time
pub struct Call { pub method: String, pub args: Variant, pub reply: gio::DBusMethodInvocation }

pub enum Happened<J> {
    Shell(FromShell),
    Signal(Signal),
    Call(Call),
    Job(J),
    /// The window is gone. Comes once, and jobs still end after it
    Closed,
    /// The time that `next` was given is over
    Time,
}

/// `J` is what the jobs of this menu say when they are done
pub struct Pump<J> {
    context: glib::MainContext,
    events: Receiver<FromShell>,
    closed: Cell<bool>,
    signals: (Sender<Signal>, Receiver<Signal>),
    calls: (Sender<Call>, Receiver<Call>),
    jobs: (Sender<J>, Receiver<J>),
}

/// What is subscribed or registered, until it is dropped
#[must_use]
pub struct Keep { _signals: Vec<gio::SignalSubscription>, object: Option<(gio::DBusConnection, gio::RegistrationId)> }
impl Drop for Keep { fn drop(&mut self) { if let Some((bus, id)) = self.object.take() { let _ = bus.unregister_object(id); } } }

impl<J: Send + 'static> Pump<J> {
    /// `f` is the whole menu. Its thread has its own main loop then, which only runs in `next`
    pub fn run<R>(events: Receiver<FromShell>, f: impl FnOnce(&Self) -> R) -> R {
        let context = glib::MainContext::new();
        let pump = Self { context: context.clone(), events, closed: Cell::new(false), signals: unbounded(), calls: unbounded(), jobs: unbounded() };
        context.with_thread_default(|| f(&pump)).expect("a context of its own")
    }

    /// All signals of a service
    pub fn watch(&self, bus: &gio::DBusConnection, dest: &str) -> Keep {
        let to = self.signals.0.clone();
        let all = bus.subscribe_to_signal(Some(dest), None, None, None, None, gio::DBusSignalFlags::NONE, move |signal| {
            let (path, args) = (signal.object_path.to_string(), signal.parameters);
            let _ = to.try_send(match (signal.interface_name, signal.signal_name) {
                ("org.freedesktop.DBus.Properties", "PropertiesChanged") =>
                    Signal::Changed { path, interface: args.child_value(0).str().unwrap_or_default().into(), now: properties(&args.child_value(1)), gone: texts(&args.child_value(2)) },
                ("org.freedesktop.DBus.ObjectManager", "InterfacesAdded") => Signal::Added { path: args.child_value(0).str().unwrap_or_default().into(), interfaces: interfaces(&args.child_value(1)) },
                ("org.freedesktop.DBus.ObjectManager", "InterfacesRemoved") => Signal::Removed { path: args.child_value(0).str().unwrap_or_default().into(), interfaces: texts(&args.child_value(1)) },
                (interface, name) => Signal::Other { path, interface: interface.into(), name: name.into(), args: args.clone() },
            });
        });
        let to = self.signals.0.clone();
        let service = bus.subscribe_to_signal(Some("org.freedesktop.DBus"), Some("org.freedesktop.DBus"), Some("NameOwnerChanged"), None, Some(dest), gio::DBusSignalFlags::NONE, move |signal| {
            let _ = to.try_send(Signal::Service(signal.parameters.child_value(2).str().is_some_and(|owner| !owner.is_empty())));
        });
        Keep { _signals: vec![all, service], object: None }
    }

    /// An object of ours on the bus, such as an agent. `xml` describes one interface
    pub fn serve(&self, bus: &gio::DBusConnection, path: &str, xml: &str) -> Answer<Keep> {
        let node = gio::DBusNodeInfo::for_xml(xml)?;
        let interface = node.interfaces().first().ok_or_else(|| Fault { name: "error".into(), text: "the description has no interface".into() })?;
        let to = self.calls.0.clone();
        let id = bus.register_object(path, interface).method_call(move |_, _, _, _, method, args, reply| { let _ = to.try_send(Call { method: method.into(), args, reply }); }).build()?;
        Ok(Keep { _signals: vec![], object: Some((bus.clone(), id)) })
    }

    /// Something that takes long, in a thread and with a connection of its own. It goes on if the window is closed
    pub fn job(&self, f: impl FnOnce(Answer<gio::DBusConnection>) -> J + Send + 'static) {
        let done = self.jobs.0.clone();
        thread::spawn(move || { let _ = done.try_send(f(system())); });
    }

    /// Waits for whatever is first
    pub fn next(&self, limit: Option<Duration>) -> Happened<J> {
        self.context.block_on(async {
            let (mut events, mut signals, mut calls, mut jobs) = (pin!(self.events.recv()), pin!(self.signals.1.recv()), pin!(self.calls.1.recv()), pin!(self.jobs.1.recv()));
            let mut time = limit.map(glib::timeout_future);
            poll_fn(|cx| {
                // The user first, a flood of signals must not hold him up
                if !self.closed.get() && let Poll::Ready(event) = events.as_mut().poll(cx) {
                    return Poll::Ready(match event { Ok(FromShell::Closed(_)) | Err(_) => { self.closed.set(true); Happened::Closed } Ok(event) => Happened::Shell(event) });
                }
                if let Poll::Ready(Ok(call)) = calls.as_mut().poll(cx) { return Poll::Ready(Happened::Call(call)) }
                if let Poll::Ready(Ok(job)) = jobs.as_mut().poll(cx) { return Poll::Ready(Happened::Job(job)) }
                if let Poll::Ready(Ok(signal)) = signals.as_mut().poll(cx) { return Poll::Ready(Happened::Signal(signal)) }
                match &mut time { Some(time) => time.as_mut().poll(cx).map(|()| Happened::Time), None => Poll::Pending }
            }).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menus::test::{Service, isolated_bus};
    use protocol::Back;

    const NAME: &str = "org.example.Bus";
    const XML: &str = "<node><interface name='org.freedesktop.DBus.ObjectManager'><method name='GetManagedObjects'><arg type='a{oa{sa{sv}}}' direction='out'/></method></interface>
        <interface name='org.example.Bus1'><method name='Double'><arg type='i' direction='in'/><arg type='i' direction='out'/></method><method name='Fail'/><method name='Slow'/></interface></node>";

    fn service() -> Service {
        Service::own(NAME, "/", XML, |method, args| match method {
            "Double" => Some((args.child_value(0).get::<i32>()? * 2,).to_variant()),
            "GetManagedObjects" => {
                let path = glib::variant::ObjectPath::try_from("/a").ok()?;
                let properties = BTreeMap::from([("Name".to_string(), "Headphones".to_variant()), ("On".to_string(), true.to_variant())]);
                Some((BTreeMap::from([(path, BTreeMap::from([("org.example.Device1".to_string(), properties)]))]),).to_variant())
            }
            "Slow" => { thread::sleep(Duration::from_millis(600)); Some(().to_variant()) }
            _ => None,
        })
    }

    #[test]
    fn calls_and_faults() {
        let _service = service();
        let bus = system().expect("bus");
        let ask = |method, args: Option<&Variant>, limit| call(&bus, NAME, "/", "org.example.Bus1", method, args, limit);
        assert_eq!(ask("Double", Some(&(21i32,).to_variant()), SHORT).expect("call").child_value(0).get::<i32>(), Some(42));
        assert_eq!(ask("Fail", None, SHORT), Err(Fault { name: "org.example.Error".into(), text: "no".into() }));
        assert!(ask("Slow", None, 100).expect_err("too slow").late());
        assert!(call(&bus, "org.example.Nobody", "/", "a.b", "C", None, SHORT).expect_err("nobody").absent());
        let found = objects(&bus, NAME, "/").expect("objects");
        assert_eq!(found["/a"]["org.example.Device1"]["Name"].str(), Some("Headphones"));
        assert_eq!(found["/a"]["org.example.Device1"]["On"].get::<bool>(), Some(true));
    }

    #[test]
    fn the_first_of_all() {
        isolated_bus();
        let (to, events) = unbounded();
        Pump::<&str>::run(events, |pump| {
            let bus = system().expect("bus");
            let _keep = pump.watch(&bus, "org.example.Later");
            assert!(matches!(pump.next(Some(Duration::from_millis(20))), Happened::Time));
            pump.job(|bus| { assert!(bus.is_ok()); thread::sleep(Duration::from_millis(50)); "done" });
            to.try_send(FromShell::Back(Back::default())).expect("send");
            assert!(matches!(pump.next(None), Happened::Shell(FromShell::Back(_))));
            assert!(matches!(pump.next(None), Happened::Job("done")));
            // A service that comes and changes something
            let other = system().expect("bus");
            call(&other, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName", Some(&("org.example.Later", 0u32).to_variant()), SHORT).expect("name");
            assert!(matches!(pump.next(Some(Duration::from_secs(5))), Happened::Signal(Signal::Service(true))));
            let (now, gone) = (BTreeMap::from([("On", true.to_variant())]), vec!["Name"]);
            other.emit_signal(None, "/a", "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&("org.example.Device1", now, gone).to_variant())).expect("emit");
            let Happened::Signal(Signal::Changed { path, interface, now, gone }) = pump.next(Some(Duration::from_secs(5))) else { panic!("no signal") };
            assert_eq!((path.as_str(), interface.as_str(), now["On"].get::<bool>(), gone), ("/a", "org.example.Device1", Some(true), vec!["Name".to_string()]));
            // Once only, and jobs go on
            drop(to);
            pump.job(|_| "after");
            assert!(matches!(pump.next(None), Happened::Closed));
            assert!(matches!(pump.next(None), Happened::Job("after")));
        });
    }

    #[test]
    fn an_object_of_ours() {
        isolated_bus();
        let (_to, events) = unbounded();
        Pump::<Answer<Variant>>::run(events, |pump| {
            let bus = system().expect("bus");
            let _keep = pump.serve(&bus, "/agent", "<node><interface name='org.example.Agent1'><method name='Confirm'><arg type='u' direction='in'/><arg type='b' direction='out'/></method></interface></node>").expect("serve");
            let name = bus.unique_name().expect("name").to_string();
            pump.job(move |bus| call(&bus?, &name, "/agent", "org.example.Agent1", "Confirm", Some(&(123456u32,).to_variant()), SHORT));
            let Happened::Call(call) = pump.next(Some(Duration::from_secs(5))) else { panic!("no call") };
            assert_eq!((call.method.as_str(), call.args.child_value(0).get::<u32>()), ("Confirm", Some(123456)));
            call.reply.return_value(Some(&(true,).to_variant()));
            let Happened::Job(answer) = pump.next(Some(Duration::from_secs(5))) else { panic!("no answer") };
            assert_eq!(answer.expect("answer").child_value(0).get::<bool>(), Some(true));
        });
    }
}

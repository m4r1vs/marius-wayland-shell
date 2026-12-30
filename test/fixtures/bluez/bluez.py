"""BlueZ with a made up adapter and devices, a template of python-dbusmock. It behaves as src/device.c and src/adapter.c
do where that matters: the agent is the one of whoever calls Pair, a discovery belongs to its caller, a call takes a while.

What it was asked to do is in `bluez.calls` in the runtime directory, one line for each call. rfkill.state of the fake
rfkill decides whether the adapter can be turned on. A test changes the rest with methods of org.example.Radio, like
    dbus-send --system --print-reply --dest=org.bluez / org.example.Radio.Leave string:AA:00:00:00:00:01
or with Ask, when a device that nobody has picked wants something from the default agent, which is the first one, as in src/agent.c.
Parameters: {"adapter": false} without one, {"powered": false} with one that is off, and {"hides": true} takes it off the bus
while it is blocked, as some laptops do. {"scan": 700}: so long takes the start of a discovery,
and {"set": 900} so long to change a property of the adapter.
For showing it to people: {"around": true} gives devices that are found a signal, which changes when somebody carries them,
{"connect": 2500} is how long connecting takes, and {"battery": {"AA:00:00:00:00:02": 15}} connects these with that charge"""

import os
import re

import dbus
from dbusmock import OBJECT_MANAGER_IFACE, mockobject
from dbusmock.mockobject import DBusMockObject
from gi.repository import GLib

BUS_NAME = "org.bluez"
MAIN_OBJ = "/"
SYSTEM_BUS = True
IS_OBJECT_MANAGER = True

RADIO = "org.example.Radio"
ADAPTER = "org.bluez.Adapter1"
DEVICE = "org.bluez.Device1"
BATTERY = "org.bluez.Battery1"
AGENT = "org.bluez.Agent1"
HCI = "/org/bluez/hci0"

# `pair`: what the device wants to know, `fail`: why connecting does not work, `new`: only found by a scan,
# after so many ms, or only with Come if that is 0
DEVICES = {
    "AA:00:00:00:00:01": {"name": "Studio Headphones", "icon": "audio-headphones", "bonded": True, "connected": True, "battery": 80},
    "AA:00:00:00:00:02": {"name": "Travel Mouse", "icon": "input-mouse", "bonded": True},
    "AA:00:00:00:00:03": {"name": "Kitchen Speaker", "icon": "audio-card", "bonded": True, "fail": "br-connection-page-timeout"},
    "AA:00:00:00:00:04": {"name": "Gamepad", "icon": "input-gaming", "connected": True, "paired": True},
    "AA:00:00:00:00:05": {"name": "Slow Tablet", "icon": "input-tablet", "bonded": True, "slow": 6000},
    "BB:00:00:00:00:01": {"name": "Phone", "icon": "phone", "new": 300, "pair": "confirm", "battery": 64},
    "BB:00:00:00:00:02": {"name": "Desk Keyboard", "icon": "input-keyboard", "new": 600, "pair": "display"},
    "BB:00:00:00:00:03": {"name": "Old Car Radio", "icon": "audio-card", "new": 900, "pair": "pin"},
    "BB:00:00:00:00:04": {"name": "Label Printer\x1b[31m", "icon": "printer", "new": 1000, "pair": "passkey"},
    "BB:00:00:00:00:05": {"name": None, "icon": None, "new": 100},
    "BB:00:00:00:00:06": {"name": "Picture Frame", "icon": None, "new": 1100, "pair": "none", "fail": "br-connection-profile-unavailable"},
    "BB:00:00:00:00:07": {"name": "Doorbell", "icon": None, "new": 1200, "pair": "gives up"},
    # Asks for a code and gives up on it the first time
    "BB:00:00:00:00:08": {"name": "Hasty Radio", "icon": "audio-card", "new": 200, "pair": "hasty pin"},
    # As long as a name can be
    "BB:00:00:00:00:09": {"name": ("Überlanger Gerätename 🎧 " * 20).encode()[:246].decode(errors="ignore"), "icon": "audio-headset", "new": 0, "bonded": True, "fail": "br-connection-page-timeout"},
    "BB:00:00:00:00:0A": {"name": "Talkative Speaker of the Living Room", "icon": "audio-card", "new": 0, "bonded": True, "fail": "it failed for a reason that nobody has thought of, " * 6},
}
# How they are heard in dBm, in steps of a second. One is brought next to the computer
SIGNALS = {"BB:00:00:00:00:01": [-78, -70, -58, -44], "BB:00:00:00:00:02": [-62], "BB:00:00:00:00:03": [-84], "BB:00:00:00:00:04": [-66, -72, -80], "BB:00:00:00:00:05": [-90], "BB:00:00:00:00:06": [-74], "BB:00:00:00:00:07": [-88], "BB:00:00:00:00:08": [-60]}
STATE = {"agents": {}, "around": False, "connect": 900, "scans": set(), "starting": set(), "scan": 0, "set": 250}


def error(name, text):
    return dbus.exceptions.DBusException(text, name="org.bluez.Error." + name)


def told(line):
    with open(os.path.join(os.environ["XDG_RUNTIME_DIR"], "bluez.calls"), "a", encoding="utf-8") as calls:
        calls.write(line + "\n")


def blocked():
    try:
        with open(os.path.join(os.environ["XDG_RUNTIME_DIR"], "rfkill.state"), encoding="utf-8") as state:
            return "blocked" in state.read().split()
    except FileNotFoundError:
        return False


def later(ms, what, *args):
    GLib.timeout_add(ms, lambda: (what(*args), False)[1])


def path_of(address):
    return HCI + "/dev_" + address.replace(":", "_")


def the(address):
    return mockobject.objects.get(path_of(address))


def appear(path):
    mockobject.objects["/"].EmitSignal(OBJECT_MANAGER_IFACE, "InterfacesAdded", "oa{sa{sv}}", [dbus.ObjectPath(path), mockobject.objects[path].props])


def vanish(path):
    names = [n for n in mockobject.objects[path].props if n.startswith("org.bluez.")]
    mockobject.objects["/"].RemoveObject(path)
    mockobject.objects["/"].EmitSignal(OBJECT_MANAGER_IFACE, "InterfacesRemoved", "oas", [dbus.ObjectPath(path), names])


def add_device(address):
    about = DEVICES[address]
    if the(address):
        return
    bonded = about.get("bonded", False)
    props = {
        "Address": address, "Alias": about["name"] or address.replace(":", "-"), "Adapter": dbus.ObjectPath(HCI),
        "Paired": bonded or about.get("paired", False), "Bonded": bonded, "Trusted": bonded, "Blocked": False,
        "Connected": about.get("connected", False), "LegacyPairing": False,
    }
    props.update({"Name": about["name"]} if about["name"] else {})
    props.update({"Icon": about["icon"]} if about["icon"] else {})
    if STATE["around"] and address in SIGNALS:
        props["RSSI"] = dbus.Int16(SIGNALS[address][0])
    mockobject.objects["/"].AddObject(path_of(address), DEVICE, props, [], mock_class=Device)
    if STATE["around"] and address in SIGNALS:
        for n, signal in enumerate(SIGNALS[address][1:]):
            later(1400 * (n + 1), lambda s=signal: the(address) and STATE["scans"] and the(address).UpdateProperties(DEVICE, {"RSSI": dbus.Int16(s)}))
    if about.get("battery") and about.get("connected"):
        the(address).AddProperty(BATTERY, "Percentage", dbus.Byte(about["battery"]))
    appear(path_of(address))


class Adapter(DBusMockObject):
    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="ssv", out_signature="", async_callbacks=("done", "fail"))
    def Set(self, interface, name, value, done, fail):
        told(f"set {name} {'on' if value else 'off'}")

        def change():
            if name == "Powered" and value and blocked():
                return fail(error("Blocked", "Blocked through rfkill"))
            self.change(interface, name, value)
            return done()

        later(STATE["set"], change)

    def change(self, interface, name, value):
        new = {name: dbus.Boolean(value)}
        if name == "Powered" and not value:
            STATE["scans"].clear()
            new.update({"Discovering": dbus.Boolean(False), "Discoverable": dbus.Boolean(False)})
            for address in DEVICES:
                if the(address):
                    the(address).drop()
        self.UpdateProperties(interface, new)

    @dbus.service.method(ADAPTER, in_signature="", out_signature="", async_callbacks=("done", "fail"), sender_keyword="sender")
    def StartDiscovery(self, done, fail, sender):
        told("StartDiscovery")
        if not self.props[ADAPTER]["Powered"]:
            return fail(error("NotReady", "Resource Not Ready"))
        if sender in STATE["scans"] | STATE["starting"]:
            return fail(error("InProgress", "Operation already in progress"))
        STATE["starting"].add(sender)
        return later(STATE["scan"], lambda: (self.start(sender), done()))

    def start(self, sender):
        STATE["starting"].discard(sender)
        STATE["scans"].add(sender)
        self.connection.watch_name_owner(sender, lambda owner: owner or self.stop(sender))
        self.UpdateProperties(ADAPTER, {"Discovering": dbus.Boolean(True)})
        for address, about in DEVICES.items():
            if about.get("new") or about.get("gone"):
                later((about.get("new") or 500) * (3 if STATE["around"] else 1), lambda a=address: STATE["scans"] and add_device(a))

    def stop(self, sender):
        if sender in STATE["scans"]:
            STATE["scans"].discard(sender)
            told("discovery ended")
            if not STATE["scans"]:
                self.UpdateProperties(ADAPTER, {"Discovering": dbus.Boolean(False)})

    @dbus.service.method(ADAPTER, in_signature="", out_signature="", sender_keyword="sender")
    def StopDiscovery(self, sender):
        told("StopDiscovery")
        if sender not in STATE["scans"]:
            raise error("Failed", "No discovery started")
        self.stop(sender)

    @dbus.service.method(ADAPTER, in_signature="o", out_signature="", async_callbacks=("done", "fail"))
    def RemoveDevice(self, path, done, fail):
        device = mockobject.objects.get(path)
        if not device:
            return fail(error("DoesNotExist", "Does Not Exist"))
        address = device.address()
        told(f"RemoveDevice {address}")
        for word in ("bonded", "paired", "connected"):
            DEVICES[address].pop(word, None)
        DEVICES[address]["gone"] = True

        def remove():
            if path in mockobject.objects:
                vanish(path)
            done()
            # It is still near, so a running scan finds it again
            later(900, lambda: STATE["scans"] and add_device(address))

        return later(400, remove)


class Device(DBusMockObject):
    pairing = None

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="ssv", out_signature="")
    def Set(self, interface, name, value):
        told(f"set {name} {'on' if value else 'off'}")
        self.UpdateProperties(interface, {name: dbus.Boolean(value)})

    def address(self):
        return str(self.props[DEVICE]["Address"])

    def about(self):
        return DEVICES[self.address()]

    def drop(self):
        if self.props[DEVICE]["Connected"]:
            self.UpdateProperties(DEVICE, {"Connected": dbus.Boolean(False)})
            if BATTERY in self.props:
                del self.props[BATTERY]
                mockobject.objects["/"].EmitSignal(OBJECT_MANAGER_IFACE, "InterfacesRemoved", "oas", [dbus.ObjectPath(self.path), [BATTERY]])

    def join(self):
        self.UpdateProperties(DEVICE, {"Connected": dbus.Boolean(True)})
        if self.about().get("battery"):
            self.AddProperty(BATTERY, "Percentage", dbus.Byte(self.about()["battery"]))
            mockobject.objects["/"].EmitSignal(OBJECT_MANAGER_IFACE, "InterfacesAdded", "oa{sa{sv}}", [dbus.ObjectPath(self.path), {BATTERY: self.props[BATTERY]}])

    @dbus.service.method(DEVICE, in_signature="", out_signature="", async_callbacks=("done", "fail"))
    def Connect(self, done, fail):
        told(f"Connect {self.address()}")
        about = self.about()

        def connect():
            if about.get("fail"):
                return fail(error("Failed", about["fail"]))
            if self.path not in mockobject.objects:
                return fail(error("Failed", "br-connection-canceled"))
            if not self.props[DEVICE]["Connected"]:
                self.join()
            return done()

        later(about.get("slow", STATE["connect"]), connect)

    @dbus.service.method(DEVICE, in_signature="", out_signature="", async_callbacks=("done", "fail"))
    def Disconnect(self, done, fail):
        told(f"Disconnect {self.address()}")
        later(1000, lambda: (self.drop(), done()))

    @dbus.service.method(DEVICE, in_signature="", out_signature="")
    def CancelPairing(self):
        told(f"CancelPairing {self.address()}")
        if not self.pairing:
            raise error("DoesNotExist", "Does Not Exist")
        self.finish(error("AuthenticationCanceled", "Authentication Canceled"))

    def finish(self, problem=None):
        if not self.pairing:
            return
        (done, fail), self.pairing = self.pairing, None
        if problem:
            fail(problem)
            return
        self.about()["bonded"] = True
        self.UpdateProperties(DEVICE, {"Paired": dbus.Boolean(True), "Bonded": dbus.Boolean(True), "Connected": dbus.Boolean(True)})
        done()

    @dbus.service.method(DEVICE, in_signature="", out_signature="", async_callbacks=("done", "fail"), sender_keyword="sender")
    def Pair(self, done, fail, sender):
        told(f"Pair {self.address()}")
        if self.pairing:
            return fail(error("InProgress", "In Progress"))
        if self.props[DEVICE]["Paired"]:
            return fail(error("AlreadyExists", "Already Exists"))
        self.pairing = (done, fail)
        # That of the caller and no other one
        agent, capability = STATE["agents"].get(sender, (None, "NoInputNoOutput"))
        wants = self.about().get("pair", "none")
        if wants != "none" and capability == "NoInputNoOutput":
            return later(300, self.finish, error("AuthenticationFailed", "Authentication Failed"))
        return later(600, self.ask, wants, sender, agent)

    def ask(self, wants, sender, path):
        def answered(kind):
            def check(*value):
                right = {"confirm": not value, "pin": value == ("0000",), "passkey": value == (4711,)}[kind]
                told(f"answer {kind} {value[0] if value else 'yes'}")
                later(500, self.finish, None if right else error("AuthenticationFailed", "Authentication Failed"))
            return check

        def refused(problem):
            told(f"refused {problem.get_dbus_name()}")
            self.finish(error("AuthenticationRejected" if problem.get_dbus_name().endswith("Rejected") else "AuthenticationCanceled", "Authentication Canceled"))

        agent = path and dbus.Interface(self.connection.get_object(sender, path, introspect=False), AGENT)
        me, slow = dbus.ObjectPath(self.path), {"timeout": 60}
        if wants == "none":
            self.finish()
        elif wants == "confirm":
            agent.RequestConfirmation(me, dbus.UInt32(42317), reply_handler=answered("confirm"), error_handler=refused, **slow)
        elif wants == "pin":
            agent.RequestPinCode(me, reply_handler=answered("pin"), error_handler=refused, **slow)
        elif wants == "hasty pin":
            self.about()["pair"] = "pin"
            agent.RequestPinCode(me, reply_handler=lambda _: None, error_handler=lambda _: None, **slow)
            later(1500, lambda: (agent.Cancel(ignore_reply=True), self.finish(error("AuthenticationCanceled", "Authentication Canceled"))))
        elif wants == "passkey":
            agent.RequestPasskey(me, reply_handler=answered("passkey"), error_handler=refused, **slow)
        elif wants == "gives up":
            agent.RequestConfirmation(me, dbus.UInt32(123456), reply_handler=lambda: None, error_handler=lambda _: None, **slow)
            later(1500, lambda: (agent.Cancel(ignore_reply=True), self.finish(error("AuthenticationCanceled", "Authentication Canceled"))))
        elif wants == "display":
            # Somebody types it on the keyboard
            for entered in range(7):
                later(1 + 500 * entered, lambda n=entered: self.pairing and agent.DisplayPasskey(me, dbus.UInt32(805291), dbus.UInt16(n), ignore_reply=True))
            later(4200, self.finish)


class Agents(DBusMockObject):
    @dbus.service.method("org.bluez.AgentManager1", in_signature="os", out_signature="", sender_keyword="sender")
    def RegisterAgent(self, path, capability, sender):
        told(f"RegisterAgent {capability}")
        if sender in STATE["agents"]:
            raise error("AlreadyExists", "Already Exists")
        STATE["agents"][sender] = (path, capability or "KeyboardDisplay")
        self.connection.watch_name_owner(sender, lambda owner: owner or self.gone(sender))

    def gone(self, sender):
        if STATE["agents"].pop(sender, None):
            told("agent ended")

    @dbus.service.method("org.bluez.AgentManager1", in_signature="o", out_signature="", sender_keyword="sender")
    def UnregisterAgent(self, _path, sender):
        told("UnregisterAgent")
        if sender not in STATE["agents"]:
            raise error("DoesNotExist", "Does Not Exist")
        del STATE["agents"][sender]

    @dbus.service.method("org.bluez.AgentManager1", in_signature="o", out_signature="")
    def RequestDefaultAgent(self, _path):
        told("RequestDefaultAgent")


@dbus.service.method(RADIO, in_signature="s", out_signature="")
def Leave(_self, address):
    """A device goes out of reach for good, as BlueZ forgets one that was only found"""
    if the(address):
        vanish(path_of(address))


@dbus.service.method(RADIO, in_signature="ss", out_signature="")
def Ask(_self, method, address):
    if not STATE["agents"]:
        told(f"{method} without an agent")
        return
    owner, (path, _) = next(iter(STATE["agents"].items()))
    agent = dbus.Interface(mockobject.objects["/"].connection.get_object(owner, path, introspect=False), AGENT)
    more = {"RequestConfirmation": [dbus.UInt32(123456)], "AuthorizeService": ["00001124-0000-1000-8000-00805f9b34fb"]}.get(method, [])
    getattr(agent, method)(dbus.ObjectPath(path_of(address)), *more, timeout=60, reply_handler=lambda *_: told(f"{method} yes"), error_handler=lambda problem: told(f"{method} {problem.get_dbus_name()}"))


@dbus.service.method(RADIO, in_signature="s", out_signature="")
def Come(_self, address):
    add_device(address)


@dbus.service.method(RADIO, in_signature="s", out_signature="")
def Drop(_self, address):
    the(address).drop()


@dbus.service.method(RADIO, in_signature="s", out_signature="")
def Join(_self, address):
    the(address).join()


@dbus.service.method(RADIO, in_signature="si", out_signature="")
def Battery(_self, address, percent):
    the(address).UpdateProperties(BATTERY, {"Percentage": dbus.Byte(percent)})


@dbus.service.method(RADIO, in_signature="b", out_signature="")
def Power(_self, on):
    """Somebody else does it, or a key of the laptop"""
    mockobject.objects[HCI].change(ADAPTER, "Powered", on)


@dbus.service.method(RADIO, in_signature="b", out_signature="")
def Plug(_self, there):
    """The adapter itself"""
    plug(there, True)


def plug(there, powered):
    if there and HCI not in mockobject.objects:
        add_adapter(powered)
    elif not there and HCI in mockobject.objects:
        for path in [p for p in mockobject.objects if re.match(HCI + "/", p)] + [HCI]:
            vanish(path)


def add_adapter(powered):
    mockobject.objects["/"].AddObject(HCI, ADAPTER, {
        "Address": "00:00:5E:00:53:01", "Alias": "test", "Name": "test", "Powered": dbus.Boolean(powered),
        "Discovering": dbus.Boolean(False), "Pairable": dbus.Boolean(True), "Discoverable": dbus.Boolean(False),
    }, [], mock_class=Adapter)
    appear(HCI)
    for address, about in DEVICES.items():
        if "new" not in about:
            add_device(address)


def load(mock, parameters):
    if os.environ.get("DBUS_SYSTEM_BUS_ADDRESS", "").endswith("system_bus_socket") or "DBUS_SYSTEM_BUS_ADDRESS" not in os.environ:
        raise SystemExit("only on a private bus")
    mockobject.objects["/"] = mock
    if parameters.get("around"):
        DEVICES["BB:00:00:00:00:04"]["name"] = "Label Printer"
    STATE.update(around=parameters.get("around", False), connect=parameters.get("connect", 900))
    for address, percent in parameters.get("battery", {}).items():
        DEVICES[address].update(battery=int(percent), connected=True)
    STATE.update(scan=parameters.get("scan", 0), set=parameters.get("set", 250))
    mock.AddObject("/org/bluez", "org.bluez.AgentManager1", {}, [], mock_class=Agents)
    if parameters.get("hides"):
        GLib.timeout_add(100, lambda: (plug(not blocked(), False), True)[1])
    elif parameters.get("adapter", True):
        add_adapter(parameters.get("powered", True) and not blocked())

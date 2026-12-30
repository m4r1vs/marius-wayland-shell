"""NetworkManager with made up networks, a template of python-dbusmock. Its own template only answers; here an adapter goes
through the states of src/core/devices/nm-device.c, with the reasons of the real one when something does not work.

What it was asked to do is in `nm.calls` in the runtime directory, one line for each call. The settings of connections that
were made or changed are in `nm.settings`, with the password: a test looks there that it has arrived, and nowhere else.
A test changes the rest with methods of org.example.Radio, like
    dbus-send --system --print-reply --dest=org.freedesktop.NetworkManager /org/freedesktop org.example.Radio.Leave string:Guest
Parameters: {"wifi": false} without an adapter, {"radio": false} with it turned off, {"hardware": false} with a switch that
blocks it, {"empty": true} without networks, {"managed": false} with an adapter that is left to others,
{"first": 2500}: how long after the adapter is ready the first networks are found, 300 ms if it is not there.
For showing it to people: {"internet": true} says whether there is internet behind a network, which Guest only has after a login,
{"pace": 700} is how long each step of connecting takes, and {"walk": true} changes the signals as if somebody walks around"""

import json
import os

import dbus
from dbusmock import OBJECT_MANAGER_IFACE, mockobject
from dbusmock.mockobject import DBusMockObject
from gi.repository import GLib

BUS_NAME = "org.freedesktop.NetworkManager"
MAIN_OBJ = "/org/freedesktop"
SYSTEM_BUS = True
IS_OBJECT_MANAGER = True

RADIO = "org.example.Radio"
NM = "org.freedesktop.NetworkManager"
ROOT = "/org/freedesktop/NetworkManager"
DEVICE = NM + ".Device"
WIRELESS = DEVICE + ".Wireless"
POINT = NM + ".AccessPoint"
ACTIVE = NM + ".Connection.Active"
SAVED = NM + ".Settings.Connection"
WLAN = ROOT + "/Devices/3"
NONE = dbus.ObjectPath("/")

PASSWORD = "correct horse battery"
PSK, EAP, SAE, OWE = 0x100, 0x200, 0x400, 0x800
# SSID, strength, privacy, what WPA and WPA2 or newer can do. `late` is only found by a scan
NETWORKS = [
    ("Studio", 82, 1, 0, PSK), ("Studio", 40, 1, 0, PSK), ("Café Nord", 67, 1, 0, PSK | SAE), ("Guest", 58, 0, 0, 0), ("", 50, 1, 0, PSK),
    ("Attic", 48, 1, PSK, PSK), ("campus", 44, 1, 0, EAP), ("Old Bridge", 35, 1, 0, 0), ("Future", 28, 1, 0, SAE), ("No Address", 22, 0, 0, 0),
    ("Two\nLines", 12, 0, 0, OWE), ("Loft", 8, 1, 0, PSK | SAE), ("Far Away", 4, 1, 0, PSK),
    # Two access points of one network, and a name that turns the text around it, which is out of range as well
    ("Mesh", 3, 1, 0, PSK), ("Mesh", 2, 1, 0, PSK), ("\u202eTurned", 1, 0, 0, 0),
]
LATE = [("Late Riser", 60, 1, 0, PSK), ("Bus 42", 18, 0, 0, 0)]
# The name of a connection is only a name: that of the attic is another one, and the VPN is no network of the list
CONNECTIONS = [
    ("Studio", "802-11-wireless", "Studio", PASSWORD, 300), ("Home 1", "802-11-wireless", "Attic", "an old one", 200),
    ("Loft", "802-11-wireless", "Loft", "an old one", 20),
    ("Café Nord", "vpn", None, None, 100), ("Cable", "802-3-ethernet", None, None, 50),
]
STATE = {"count": 0, "try": 0, "active": None, "secrets": {}, "timer": None, "first": 300, "pace": 200, "internet": False}


def told(line):
    with open(os.path.join(os.environ["XDG_RUNTIME_DIR"], "nm.calls"), "a", encoding="utf-8") as calls:
        calls.write(line.replace("\n", " ") + "\n")


def record(what, settings):
    def text(value):
        if isinstance(value, dbus.Array) and value.signature == "y":
            return bytes(value).decode()
        return {str(k): text(v) for k, v in value.items()} if isinstance(value, dict) else [text(v) for v in value] if isinstance(value, dbus.Array) else value

    with open(os.path.join(os.environ["XDG_RUNTIME_DIR"], "nm.settings"), "a", encoding="utf-8") as file:
        file.write(json.dumps({what: text(settings)}, ensure_ascii=False, sort_keys=True) + "\n")


def later(ms, what, *args):
    return GLib.timeout_add(ms, lambda: (what(*args), False)[1])


def error(name, text):
    return dbus.exceptions.DBusException(text, name=NM + "." + name)


def ssid(name):
    return dbus.Array([dbus.Byte(b) for b in name.encode()], signature="y")


def the(path):
    return mockobject.objects.get(path)


def change(this, interface, new):
    """UpdateProperties of dbusmock cannot do it with paths"""
    this.props[interface].update(new)
    this.EmitSignal(dbus.PROPERTIES_IFACE, "PropertiesChanged", "sa{sv}as", [interface, dbus.Dictionary(new, signature="sv"), dbus.Array([], signature="s")])


def add(path, interface, props, kind, more=None):
    STATE["count"] += 1
    path = path.replace("*", str(STATE["count"]))
    the(MAIN_OBJ).AddObject(path, interface, props, [], mock_class=kind)
    for name, value in (more or {}).items():
        the(path).props[name] = value
    the(MAIN_OBJ).EmitSignal(OBJECT_MANAGER_IFACE, "InterfacesAdded", "oa{sa{sv}}", [dbus.ObjectPath(path), the(path).props])
    return dbus.ObjectPath(path)


def remove(path):
    names = list(the(path).props)
    the(MAIN_OBJ).RemoveObject(path)
    the(MAIN_OBJ).EmitSignal(OBJECT_MANAGER_IFACE, "InterfacesRemoved", "oas", [dbus.ObjectPath(path), names])


def point(path):
    return bytes(the(path).props[POINT]["Ssid"]).decode() if the(path) else ""


class Manager(DBusMockObject):
    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="ssv", out_signature="")
    def Set(self, _interface, name, value):
        told(f"set {name} {'on' if value else 'off'}")
        # With a switch that blocks it, it only remembers the wish
        radio(bool(value) and bool(self.props[NM]["WirelessHardwareEnabled"]))

    @dbus.service.method(NM, in_signature="ooo", out_signature="o")
    def ActivateConnection(self, connection, device, _specific):
        if not the(connection):
            raise error("UnknownConnection", "Connection does not exist")
        told(f"ActivateConnection {the(connection).name()}")
        return the(device).activate(connection)

    @dbus.service.method(NM, in_signature="a{sa{sv}}oo", out_signature="oo")
    def AddAndActivateConnection(self, settings, device, specific):
        name = point(specific)
        told(f"AddAndActivateConnection {name}")
        if not the(specific):
            raise error("Device.SpecificObjectNotFound", f"The access point {specific} was not in the scan list.")
        record("new", settings)
        security = settings.get("802-11-wireless-security", {})
        if security.get("key-mgmt") == "wpa-psk" and not 8 <= len(security.get("psk", "")) <= 64:
            raise error("Settings.Connection.InvalidProperty", "802-11-wireless-security.psk: property is invalid")
        secret = security.get("psk") or security.get("wep-key0")
        connection = add(ROOT + "/Settings/*", SAVED, {"Unsaved": False, "Flags": dbus.UInt32(0), "Filename": ""}, Saved)
        the(connection).settings = complete(name, "802-11-wireless", name, 0, security)
        STATE["secrets"][connection] = secret
        return connection, the(device).activate(connection)


def complete(name, kind, network, timestamp, security=None):
    settings = {"connection": dbus.Dictionary({"id": name, "uuid": f"00000000-0000-4000-8000-{abs(hash(name)) % 10**12:012}", "type": kind, "timestamp": dbus.UInt64(timestamp)}, signature="sv")}
    if network is not None:
        settings["802-11-wireless"] = dbus.Dictionary({"ssid": ssid(network), "mode": "infrastructure"}, signature="sv")
        if security:
            public = {k: v for k, v in security.items() if k not in ("psk", "wep-key0")}
            settings["802-11-wireless-security"] = dbus.Dictionary(public, signature="sv")
    settings["ipv4"] = dbus.Dictionary({"method": "auto", "addresses": dbus.Array([], signature="au")}, signature="sv")
    return dbus.Dictionary(settings, signature="sa{sv}")


class Saved(DBusMockObject):
    settings = None

    def name(self):
        return self.settings["connection"]["id"]

    def network(self):
        return bytes(self.settings.get("802-11-wireless", {}).get("ssid", b"")).decode()

    @dbus.service.method(SAVED, in_signature="", out_signature="a{sa{sv}}")
    def GetSettings(self):
        return self.settings

    @dbus.service.method(SAVED, in_signature="a{sa{sv}}", out_signature="")
    def Update(self, settings):
        told(f"Update {self.name()}")
        record("update", settings)
        STATE["secrets"][self.path] = settings["802-11-wireless-security"].get("psk")
        self.settings = complete(self.name(), "802-11-wireless", self.network(), 0, settings["802-11-wireless-security"])
        self.EmitSignal(SAVED, "Updated", "", [])

    @dbus.service.method(SAVED, in_signature="", out_signature="")
    def Delete(self):
        told(f"Delete {self.name()}")
        if STATE["active"] and the(STATE["active"]).props[ACTIVE]["Connection"] == self.path:
            the(WLAN).end(110, 38)
        STATE["secrets"].pop(self.path, None)
        remove(self.path)


class Device(DBusMockObject):
    def state(self, new, reason=0):
        old = self.props[DEVICE]["State"]
        change(self, DEVICE, {"State": dbus.UInt32(new), "StateReason": dbus.Struct((dbus.UInt32(new), dbus.UInt32(reason)), signature="uu")})
        self.EmitSignal(DEVICE, "StateChanged", "uuu", [dbus.UInt32(new), old, dbus.UInt32(reason)])

    def end(self, state, reason):
        """Whatever is active or on its way there"""
        active, STATE["active"] = STATE["active"], None
        STATE["try"] += 1
        if not active:
            return
        self.state(state, reason)
        change(the(active), ACTIVE, {"State": dbus.UInt32(4)})
        the(active).EmitSignal(ACTIVE, "StateChanged", "uu", [dbus.UInt32(4), dbus.UInt32(3)])
        change(self, WIRELESS, {"ActiveAccessPoint": NONE})
        change(self, DEVICE, {"ActiveConnection": NONE})
        remove(active)
        self.state(30, reason)

    def activate(self, connection):
        saved = the(connection)
        self.end(110, 60)
        points = [p for p in self.props[WIRELESS]["AccessPoints"] if point(p) == saved.network()]
        best = max(points, key=lambda p: the(p).props[POINT]["Strength"]) if points else NONE
        STATE["active"] = add(ROOT + "/ActiveConnection/*", ACTIVE, {
            "Connection": dbus.ObjectPath(connection), "SpecificObject": best, "Id": saved.name(), "Type": saved.settings["connection"]["type"],
            "State": dbus.UInt32(1), "Devices": dbus.Array([dbus.ObjectPath(WLAN)], signature="o"),
        }, DBusMockObject)
        change(self, DEVICE, {"ActiveConnection": STATE["active"]})
        number, network = STATE["try"], saved.network()
        # A WEP or an open network cannot tell that a password is wrong
        security = saved.settings.get("802-11-wireless-security", {})
        wrong = security.get("key-mgmt") in ("wpa-psk", "sae") and STATE["secrets"].get(connection) != PASSWORD
        steps = [(40, 0), (50, 0)]
        if network in ("Far Away", "\u202eTurned") or not points:
            steps += [(50, 0), (120, 53)]
        elif wrong:
            steps += [(60, 8), (120, 7)]
        elif network == "No Address":
            steps += [(70, 0), (120, 5)]
        else:
            steps += [(70, 0), (80, 0), (90, 0), (100, 0)]
        for n, (state, reason) in enumerate(steps):
            later(150 + STATE["pace"] * n, self.step, number, state, reason, best)
        return STATE["active"]

    def step(self, number, state, reason, best):
        if number != STATE["try"]:
            return
        if state == 120:
            self.end(120, reason)
            return
        self.state(state, reason)
        if state == 100 and STATE["internet"]:
            online(0)
            later(STATE["pace"], online, 2 if point(best) == "Guest" else 4)
        if state == 100:
            change(self, WIRELESS, {"ActiveAccessPoint": best})
            change(the(STATE["active"]), ACTIVE, {"State": dbus.UInt32(2)})
            the(STATE["active"]).EmitSignal(ACTIVE, "StateChanged", "uu", [dbus.UInt32(2), dbus.UInt32(1)])

    @dbus.service.method(DEVICE, in_signature="", out_signature="")
    def Disconnect(self):
        told("Disconnect")
        if not STATE["active"]:
            raise error("Device.NotActive", "This device is not active")
        self.end(110, 39)

    @dbus.service.method(WIRELESS, in_signature="a{sv}", out_signature="")
    def RequestScan(self, _options):
        told("RequestScan")
        if self.props[DEVICE]["State"] < 30:
            raise error("Device.NotAllowed", "Scanning not allowed while unavailable")
        # What is late comes after the first networks, and the end after both
        start = 500 if self.props[WIRELESS]["AccessPoints"] else max(500, STATE["first"] + 50)
        if not STATE.get("empty"):
            for n, network in enumerate(LATE):
                later(start + 200 * n, lambda w=network: self.props[DEVICE]["State"] >= 30 and w[0] not in map(point, self.props[WIRELESS]["AccessPoints"]) and appear(w))
        later(start + 600, lambda: change(self, WIRELESS, {"LastScan": dbus.Int64(self.props[WIRELESS]["LastScan"] + 1000)}))


def online(what):
    change(the(ROOT), NM, {"Connectivity": dbus.UInt32(what)})


def walk(n=0):
    """The one in use becomes weaker and then stronger again, another one the other way around"""
    way = [82, 70, 52, 38, 26, 38, 52, 70]
    for name, strength in (("Studio", way[n % 8]), ("Café Nord", 108 - way[n % 8]), ("Attic", 30 + way[(n + 3) % 8] // 2)):
        found = [p for p in the(WLAN).props[WIRELESS]["AccessPoints"] if point(p) == name] if the(WLAN) else []
        if found:
            change(the(found[0]), POINT, {"Strength": dbus.Byte(strength)})
    later(900, walk, n + 1)


def appear(network):
    name, strength, privacy, wpa, rsn = network
    new = add(ROOT + "/AccessPoint/*", POINT, {
        "Ssid": ssid(name), "Strength": dbus.Byte(strength), "Flags": dbus.UInt32(privacy), "WpaFlags": dbus.UInt32(wpa | 0x44 if wpa else 0), "RsnFlags": dbus.UInt32(rsn | 0x88 if rsn else 0),
        "HwAddress": f"00:00:5E:00:53:{STATE['count'] % 256:02X}", "Frequency": dbus.UInt32(5180), "Mode": dbus.UInt32(2),
    }, DBusMockObject)
    points(the(WLAN).props[WIRELESS]["AccessPoints"] + [new])
    return new


def points(all_of_them):
    change(the(WLAN), WIRELESS, {"AccessPoints": dbus.Array(all_of_them, signature="o")})


def leave(paths):
    points([p for p in the(WLAN).props[WIRELESS]["AccessPoints"] if p not in paths])
    for path in paths:
        remove(path)


def radio(on):
    if bool(the(ROOT).props[NM]["WirelessEnabled"]) == on:
        return
    change(the(ROOT), NM, {"WirelessEnabled": dbus.Boolean(on)})
    if WLAN not in mockobject.objects:
        return
    if on:
        # The supplicant needs a moment, and the first networks another one
        later(900, the(WLAN).state, 30)
        later(900 + STATE["first"], lambda: [appear(n) for n in NETWORKS])
    else:
        the(WLAN).end(110, 2)
        the(WLAN).state(20, 2)
        leave(list(the(WLAN).props[WIRELESS]["AccessPoints"]))


def plug(state):
    add(WLAN, DEVICE, {
        "Interface": "wlan0", "DeviceType": dbus.UInt32(2), "State": dbus.UInt32(state), "StateReason": dbus.Struct((dbus.UInt32(state), dbus.UInt32(0)), signature="uu"),
        "ActiveConnection": NONE, "Managed": state > 10,
    }, Device, {WIRELESS: {"ActiveAccessPoint": NONE, "AccessPoints": dbus.Array([], signature="o"), "LastScan": dbus.Int64(1000)}})
    if state < 30 or STATE.get("empty"):
        return
    for network in NETWORKS:
        appear(network)
    # It has been connected for long
    studio = next(p for p, o in mockobject.objects.items() if isinstance(o, Saved) and o.network() == "Studio")
    active = STATE["active"] = add(ROOT + "/ActiveConnection/*", ACTIVE, {
        "Connection": dbus.ObjectPath(studio), "SpecificObject": NONE, "Id": "Studio", "Type": "802-11-wireless", "State": dbus.UInt32(2), "Devices": dbus.Array([dbus.ObjectPath(WLAN)], signature="o"),
    }, DBusMockObject)
    change(the(WLAN), DEVICE, {"ActiveConnection": active})
    change(the(WLAN), WIRELESS, {"ActiveAccessPoint": next(p for p in the(WLAN).props[WIRELESS]["AccessPoints"] if point(p) == "Studio")})
    the(WLAN).state(100)


@dbus.service.method(RADIO, in_signature="s", out_signature="")
def Leave(_self, name):
    leave([p for p in the(WLAN).props[WIRELESS]["AccessPoints"] if point(p) == name])


@dbus.service.method(RADIO, in_signature="s", out_signature="")
def LeaveBest(_self, name):
    """The strongest access point of a network that has several"""
    leave([max((p for p in the(WLAN).props[WIRELESS]["AccessPoints"] if point(p) == name), key=lambda p: the(p).props[POINT]["Strength"])])


@dbus.service.method(RADIO, in_signature="si", out_signature="")
def Come(_self, name, strength):
    appear((name, strength, 1, 0, PSK))


@dbus.service.method(RADIO, in_signature="si", out_signature="")
def Strength(_self, name, strength):
    for path in the(WLAN).props[WIRELESS]["AccessPoints"]:
        if point(path) == name:
            change(the(path), POINT, {"Strength": dbus.Byte(strength)})


@dbus.service.method(RADIO, in_signature="s", out_signature="")
def Join(_self, name):
    """Somebody else connects it"""
    the(WLAN).activate(next(p for p, o in mockobject.objects.items() if isinstance(o, Saved) and o.network() == name))


@dbus.service.method(RADIO, in_signature="b", out_signature="")
def Power(_self, on):
    radio(on)


@dbus.service.method(RADIO, in_signature="b", out_signature="")
def Hardware(_self, on):
    change(the(ROOT), NM, {"WirelessHardwareEnabled": dbus.Boolean(on)})
    radio(on)


@dbus.service.method(RADIO, in_signature="b", out_signature="")
def Plug(_self, there):
    if there:
        plug(30)
    else:
        the(WLAN).end(110, 36)
        leave(list(the(WLAN).props[WIRELESS]["AccessPoints"]))
        remove(WLAN)


def load(mock, parameters):
    if os.environ.get("DBUS_SYSTEM_BUS_ADDRESS", "").endswith("system_bus_socket") or "DBUS_SYSTEM_BUS_ADDRESS" not in os.environ:
        raise SystemExit("only on a private bus")
    mockobject.objects[MAIN_OBJ] = mock
    STATE["empty"] = parameters.get("empty", False)
    STATE["first"] = parameters.get("first", 300)
    hardware = parameters.get("hardware", True)
    on = parameters.get("radio", True) and hardware
    add(ROOT, NM, {"WirelessEnabled": dbus.Boolean(on), "WirelessHardwareEnabled": dbus.Boolean(hardware), "State": dbus.UInt32(70)}, Manager)
    # The one with a cable is not for this menu
    add(ROOT + "/Devices/1", DEVICE, {"Interface": "eth0", "DeviceType": dbus.UInt32(1), "State": dbus.UInt32(100), "ActiveConnection": NONE}, DBusMockObject)
    for name, kind, network, secret, timestamp in CONNECTIONS:
        path = add(ROOT + "/Settings/*", SAVED, {"Unsaved": False, "Flags": dbus.UInt32(0), "Filename": ""}, Saved)
        the(path).settings = complete(name, kind, network, timestamp, {"key-mgmt": "sae" if network == "Loft" else "wpa-psk"} if network else None)
        STATE["secrets"][path] = secret
    STATE["pace"] = parameters.get("pace", 200)
    STATE["internet"] = parameters.get("internet", False)
    if STATE["internet"]:
        change(the(ROOT), NM, {"ConnectivityCheckAvailable": True, "ConnectivityCheckEnabled": True})
        online(4)
    if parameters.get("walk"):
        later(2500, walk)
    if parameters.get("wifi", True):
        plug(10 if not parameters.get("managed", True) else 30 if on else 20)

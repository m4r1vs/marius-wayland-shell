"""A made up logind for python-dbusmock, which only answers what the power menu asks. Without an answer in the parameters
it takes three seconds, and with "seconds" it takes that long for each one:
    "$PY" -m dbusmock --system -t FILE -p '{"CanHibernate": "yes", "CanRebootToFirmwareSetup": "na", "seconds": 0.1}'
Everything it was asked is in its output. It has none of the methods that do something."""

BUS_NAME = "org.freedesktop.login1"
MAIN_OBJ = "/org/freedesktop/login1"
MAIN_IFACE = "org.freedesktop.login1.Manager"
SYSTEM_BUS = True


def load(mock, parameters):
    for method in ("CanHibernate", "CanRebootToFirmwareSetup"):
        answer = parameters.get(method)
        wait = float(parameters.get("seconds", 0 if answer else 3))
        code = f"import time; time.sleep({wait}); ret = {str(answer or 'na')!r}"
        mock.AddMethod(MAIN_IFACE, method, "", "s", code)

"""A made up logind for python-dbusmock, which only answers what the power menu asks. Without an answer in the parameters
it takes three seconds:
    "$PY" -m dbusmock --system -t FILE -p '{"CanHibernate": "yes", "CanRebootToFirmwareSetup": "na"}'
Everything it was asked is in its output. It has none of the methods that do something."""

BUS_NAME = "org.freedesktop.login1"
MAIN_OBJ = "/org/freedesktop/login1"
MAIN_IFACE = "org.freedesktop.login1.Manager"
SYSTEM_BUS = True


def load(mock, parameters):
    for method in ("CanHibernate", "CanRebootToFirmwareSetup"):
        answer = parameters.get(method)
        code = f"ret = {str(answer)!r}" if answer else "import time; time.sleep(3); ret = 'na'"
        mock.AddMethod(MAIN_IFACE, method, "", "s", code)

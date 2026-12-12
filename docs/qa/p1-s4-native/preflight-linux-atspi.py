#!/usr/bin/env python3
"""Enable and verify the disposable AT-SPI session before product launch."""
import json
import os
from pathlib import Path

BUS = "org.a11y.Bus"
OBJECT = "/org/a11y/bus"
STATUS = "org.a11y.Status"
PROPERTIES = "org.freedesktop.DBus.Properties"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def verify_profile(env):
    require(env.get("DISPLAY") and env.get("DBUS_SESSION_BUS_ADDRESS"),
            "Missing private display/session bus")
    require(not env.get("AT_SPI_BUS_ADDRESS") and not env.get("WAYLAND_DISPLAY"),
            "Inherited accessibility or Wayland address")
    require(env.get("GSETTINGS_BACKEND") == "memory",
            "Accessibility preflight must not persist desktop settings")
    paths = [Path(env.get(key, "/")).resolve() for key in
             ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME",
              "XDG_DATA_HOME", "XDG_RUNTIME_DIR")]
    require(len(set(paths)) == len(paths) and
            len({p.parent for p in paths}) == 1 and
            all(p.is_dir() and p.stat().st_uid == os.getuid() and
                p.stat().st_mode & 0o077 == 0 for p in paths),
            "Expected distinct private HOME/XDG directories")


def enable_status(get_enabled, set_enabled):
    before = get_enabled()
    require(type(before) is bool, "Invalid initial AT-SPI status")
    if not before:
        set_enabled(True)
    after = get_enabled()
    require(after is True, "AT-SPI IsEnabled not confirmed after activation")
    return {"initial_is_enabled": before, "observed_is_enabled": after}


def main():
    verify_profile(os.environ)
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, Gio, GLib
    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)

    def call(interface, method, params=None, signature=None):
        return bus.call_sync(BUS, OBJECT, interface, method, params,
                             GLib.VariantType.new(signature) if signature else None,
                             Gio.DBusCallFlags.NONE, 5000, None)

    def get_enabled():
        return call(PROPERTIES, "Get", GLib.Variant("(ss)", (STATUS, "IsEnabled")),
                    "(v)").get_child_value(0).get_variant().get_boolean()

    def set_enabled(value):
        call(PROPERTIES, "Set", GLib.Variant("(ssv)", (STATUS, "IsEnabled",
             GLib.Variant("b", value))), "()")

    receipt = enable_status(get_enabled, set_enabled)
    # GetAddress and the registry must refer to the same fresh private bus;
    # do not export or consume an inherited AT_SPI_BUS_ADDRESS.
    address = call(BUS, "GetAddress", signature="(s)").unpack()[0]
    require(isinstance(address, str) and address.startswith("unix:"),
            "Missing local AT-SPI bus address")
    Atspi.set_timeout(2000, 5000)
    Atspi.init()
    require(Atspi.get_desktop(0) is not None, "Private AT-SPI registry unavailable")
    require(get_enabled() is True, "AT-SPI status changed after registry initialization")
    print(json.dumps(dict(receipt, registry_available=True,
                          settings_backend="memory", private_profile=True)))


if __name__ == "__main__":
    main()

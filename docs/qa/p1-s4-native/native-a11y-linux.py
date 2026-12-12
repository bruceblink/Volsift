#!/usr/bin/env python3
"""AT-SPI and X11 adapter for an isolated, process-owned native QA window.

No fixture-only product action, coordinate guessing or fallback to another
application. Only the private test session may receive keyboard input.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from x11_window import visible_product_windows

NAV_IDS = tuple("nav-" + page for page in
                ("overview", "scan", "findings", "cleanup", "activity", "settings"))
KEYS = {"down": "Down", "up": "Up", "enter": "Return", "escape": "Escape"}


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def run(*args, binary=False):
    return subprocess.run(args, check=True, timeout=12, capture_output=True,
                          text=not binary, env=dict(os.environ, LC_ALL="C")).stdout


def unique(items, description):
    require(len(items) <= 1, "Ambiguous " + description)
    return items[0] if items else None


def enabled_control(state_enabled, is_button, action_count):
    # AccessKit's AT-SPI mapping may mark a non-clickable push button
    # Enabled/Sensitive. For actionable button roles additionally require
    # the actual Click action; never invoke a disabled fixture control.
    return bool(state_enabled and (not is_button or action_count == 1))


def client_geometry(info):
    fields = {}
    for key in ("Absolute upper-left X", "Absolute upper-left Y", "Width", "Height"):
        matches = re.findall(r"^\s*" + re.escape(key) + r":\s*(-?\d+)\s*$",
                             info, re.MULTILINE)
        require(len(matches) == 1, "Missing or ambiguous X11 geometry: " + key)
        fields[key] = int(matches[0])
    rect = [fields["Absolute upper-left X"], fields["Absolute upper-left Y"],
            fields["Width"], fields["Height"]]
    require(rect[2] > 0 and rect[3] > 0, "Invalid X11 drawable geometry")
    return rect


def client_rect(bounds, client):
    # AccessKit atspi-common 0.19.1 defines CoordType::Window with
    # Point::ZERO origin, independent of cached outer/inner screen bounds.
    # X11 xwininfo supplies an independent drawable size. xdotool
    # --window and import -window both consume client-relative pixels.
    # Do not subtract the screen origin from window-local AT-SPI geometry.
    require(isinstance(bounds, list) and len(bounds) == 4 and
            all(type(value) is int for value in bounds),
            f"Missing or invalid AT-SPI window-local geometry: {bounds}")
    x, y, w, h = bounds
    _, _, cw, ch = client
    require(w > 0 and h > 0 and x >= 0 and y >= 0 and
            x + w <= cw and y + h <= ch,
            f"Control outside actual X11 drawable: {bounds} vs {client}")
    return bounds


def blue_samples(rgb, width, height, bounds):
    require(len(rgb) == width * height * 3, "Invalid decoded RGB screenshot")
    x, y, w, h = client_rect(bounds, [0, 0, width, height])
    count = 0
    for fy in (0.25, 0.50, 0.75):
        for fx in (0.60, 0.72, 0.84, 0.90):
            i = 3 * (int(y + h * fy) * width + int(x + w * fx))
            red, green, blue = rgb[i:i + 3]
            if blue >= 115 and blue - red >= 51 and blue - green >= 31:
                count += 1
    return count


class Adapter:
    def __init__(self, pid):
        require(os.environ.get("VOLSIFT_QA_ISOLATED_X11") == "1"
                and os.environ.get("DISPLAY") and os.environ.get("DBUS_SESSION_BUS_ADDRESS")
                and not os.environ.get("WAYLAND_DISPLAY"),
                "Private Xvfb and D-Bus QA session required")
        require(type(pid) is int and pid > 0, "Invalid process identity")
        import gi
        gi.require_version("Atspi", "2.0")
        from gi.repository import Atspi
        self.atspi = Atspi
        self.pid = pid
        Atspi.set_timeout(2000, 5000)
        Atspi.init()

    def window(self):
        return unique(visible_product_windows(self.pid, os.environ),
                      "owned visible Volsift X11 window")

    def app(self):
        desktop = self.atspi.get_desktop(0)
        require(desktop is not None, "AT-SPI registry unavailable")
        owned = []
        for index in range(desktop.get_child_count()):
            app = desktop.get_child_at_index(index)
            if app is not None and app.get_process_id() == self.pid:
                owned.append(app)
        return unique(owned, "AT-SPI application for launched PID")

    def foreground(self):
        window = self.window()
        def observe(command):
            result = subprocess.run(["xdotool", command], capture_output=True,
                                    text=True, timeout=12)
            if result.returncode == 1:
                return None
            result.check_returncode()
            return result.stdout.strip()
        active = observe("getactivewindow")
        focused = observe("getwindowfocus")
        return {"pid": self.pid,
                "frontmost_pid": self.pid if window and active == window else None,
                "application_active": bool(window and active == window),
                "window_focused": bool(window and focused == window),
                "window_id": window, "active_window_id": active,
                "focused_window_id": focused}

    def assert_foreground(self):
        state = self.foreground()
        require(state["application_active"] and state["window_focused"],
                f"Wrong foreground/focused X11 window: {state}")
        return state["window_id"]

    def nodes(self):
        app = self.app()
        if app is None:
            return None
        found = []
        stack = [(app, 0)]
        count = 0
        while stack:
            node, depth = stack.pop()
            count += 1
            require(depth <= 64 and count <= 4096, "AT-SPI tree exceeds fixture bounds")
            ident = node.get_accessible_id() if depth else ""
            if ident:
                states = node.get_state_set()
                component = node.get_component_iface()
                # Use one explicit window-local coordinate space for
                # input, capture pixels and focus/scroll geometry. SCREEN
                # may contain an unavailable/stale AccessKit inner origin.
                rect = component.get_extents(self.atspi.CoordType.WINDOW) if component else None
                labels = list(dict.fromkeys(s for s in (node.get_name(), node.get_description()) if s))
                is_button = node.get_role() in (self.atspi.Role.PUSH_BUTTON,
                                               self.atspi.Role.TOGGLE_BUTTON)
                action = node.get_action_iface() if is_button else None
                action_count = action.get_n_actions() if action else 0
                found.append((node, {"id": ident, "labels": labels,
                    "enabled": enabled_control(states.contains(self.atspi.StateType.ENABLED),
                                               is_button, action_count),
                    "focused": bool(states.contains(self.atspi.StateType.FOCUSED)),
                    "offscreen": not states.contains(self.atspi.StateType.SHOWING),
                    "bounds_coordinate_space": "AT-SPI window pixels",
                    "bounds": [rect.x, rect.y, rect.width, rect.height] if rect else None}))
            for index in reversed(range(node.get_child_count())):
                child = node.get_child_at_index(index)
                if child is not None:
                    stack.append((child, depth + 1))
        return found

    def lookup(self, identifier):
        nodes = self.nodes()
        require(nodes is not None, "Owned AT-SPI application missing")
        return unique([pair for pair in nodes if pair[1]["id"] == identifier],
                      "AT-SPI control " + identifier)

    def snapshot(self):
        if self.window() is None:
            return None
        pairs = self.nodes()
        if pairs is None:
            return None
        nodes = [record for _, record in pairs]
        focus = unique([node["id"] for node in nodes if node["focused"]],
                       "identified focused AT-SPI control")
        return {"pid": self.pid, "nodes": nodes, "focused_id": focus,
                "focus_observation": {"source": "AT-SPI StateType.FOCUSED", "id": focus},
                "window_state": self.foreground()}

    def activate(self):
        window = self.window()
        require(window is not None, "Owned visible window missing")
        before = self.foreground()
        if not (before["application_active"] and before["window_focused"]):
            run("xdotool", "windowactivate", "--sync", window)
        after = self.foreground()
        self.assert_foreground()
        return {"before": before, "after": after}

    def invoke(self, identifier):
        self.assert_foreground()
        pair = self.lookup(identifier)
        require(pair is not None and pair[1]["enabled"], "Missing enabled control " + identifier)
        node, record = pair
        # Exercise the actual visible navigation buttons with pointer input.
        # Settings and other controls use the native accessibility action,
        # just as the AX/UIA driver does; this is not full scroll coverage.
        if identifier in NAV_IDS:
            window = self.assert_foreground()
            client = client_geometry(run("xwininfo", "-id", window))
            x, y, w, h = client_rect(record["bounds"], client)
            require(not record["offscreen"], "Navigation button is offscreen")
            run("xdotool", "mousemove", "--window", window,
                str(x + w // 2), str(y + h // 2))
            require(self.assert_foreground() == window and
                    client_geometry(run("xwininfo", "-id", window)) == client,
                    "Window changed before navigation click")
            run("xdotool", "click", "1")
        else:
            action = node.get_action_iface()
            require(action is not None and action.get_n_actions() == 1,
                    "Missing unique AT-SPI action for " + identifier)
            require(action.do_action(0), "AT-SPI action rejected for " + identifier)
        return "invoked"

    def key(self, key):
        require(key in KEYS, "Unsupported native key")
        self.assert_foreground()
        run("xdotool", "key", "--clearmodifiers", KEYS[key])
        return "keyed"

    def capture(self, path, expected_nav):
        window = self.assert_foreground()
        client = client_geometry(run("xwininfo", "-id", window))
        # Keep the pointer away from the sidebar so hover cannot masquerade
        # as the selected navigation background.
        run("xdotool", "mousemove", "--window", window, str(client[2] - 3), "3")
        time.sleep(0.15)
        run("import", "-window", window, str(path))
        require(self.assert_foreground() == window and
                client_geometry(run("xwininfo", "-id", window)) == client,
                "Window changed during capture")
        width, height, colors = map(int, run("identify", "-format", "%w %h %k", str(path)).split())
        require([width, height] == client[2:] and colors > 100,
                "Blank or incorrectly sized X11 window capture")
        counts = {}
        if expected_nav != "-":
            require(expected_nav in NAV_IDS, "Unknown expected navigation")
            rgb = run("convert", str(path), "-alpha", "off", "-depth", "8", "rgb:-", binary=True)
            pairs = self.nodes()
            require(pairs is not None, "Missing AT-SPI navigation geometry")
            for identifier in NAV_IDS:
                record = unique([record for _, record in pairs if record["id"] == identifier],
                                "navigation " + identifier)
                require(record is not None, "Missing navigation " + identifier)
                rect = client_rect(record["bounds"], client)
                counts[identifier] = blue_samples(rgb, width, height, rect)
        return {"pid": self.pid, "window_id": window, "width": width, "height": height,
                "client_width": client[2], "client_height": client[3],
                "sample_colors": colors, "method": "owned X11 client window",
                "bounds_coordinate_space": "AT-SPI window pixels",
                "client_screen_geometry": client,
                "visual_nav": [key for key, value in counts.items() if value >= 6],
                "nav_blue_counts": counts}


def main():
    action, pid, *args = sys.argv[1:]
    adapter = Adapter(int(pid))
    if action == "list":
        result = adapter.snapshot()
        if result is None:
            return 3
    elif action == "activate-window":
        result = adapter.activate()
    elif action == "invoke":
        result = adapter.invoke(*args)
    elif action == "key":
        result = adapter.key(*args)
    elif action == "capture":
        result = adapter.capture(Path(args[0]), args[1])
    else:
        raise RuntimeError("Unknown native action")
    print(result if isinstance(result, str) else json.dumps(result, ensure_ascii=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())

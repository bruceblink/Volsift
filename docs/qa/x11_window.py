"""Identify only the visible Volsift windows belonging to the launched X11 process."""
import re
import subprocess

PRODUCT_NAME = "Volsift"


def visible_product_windows(pid, env):
    if not isinstance(pid, int) or pid <= 0:
        raise ValueError("Expected the launched process PID")
    result = subprocess.run(
        [
            "xdotool", "search", "--onlyvisible", "--all", "--pid", str(pid),
            "--name", "^" + re.escape(PRODUCT_NAME) + "$",
        ],
        env=env, capture_output=True, text=True, timeout=12,
    )
    # xdotool returns 1 when there is no match. The existing bounded launch
    # loop will retry discovery; never fall back to unrelated windows.
    if result.returncode == 1:
        return []
    result.check_returncode()
    return result.stdout.split()

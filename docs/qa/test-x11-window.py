"""Actual X11 selector regression; run in an isolated display via xvfb-run."""
import os
import pathlib
import re
import subprocess
import tempfile
import unittest

from x11_window import PRODUCT_NAME, visible_product_windows


# Test-owned windows; no product or user files are opened. GPUI's locked
# X11 backend also sets _NET_WM_PID (CARDINAL, 32 bits) on its native window.
FIXTURE = r"""
#include <X11/Xlib.h>
#include <X11/Xatom.h>
#include <stdio.h>
#include <unistd.h>

int main(void) {
    Display *d = XOpenDisplay(NULL);
    if (!d) return 2;
    const char *names[] = {"Volsift", "Diskloom", "Volsift preview", "Volsift"};
    Atom pid_atom = XInternAtom(d, "_NET_WM_PID", False);
    unsigned long pid = (unsigned long)getpid();
    for (int i = 0; i < 4; i++) {
        Window w = XCreateSimpleWindow(d, DefaultRootWindow(d),
            0, 0, 960, 640, 0, 0, 0);
        XStoreName(d, w, names[i]);
        XChangeProperty(d, w, pid_atom, XA_CARDINAL, 32,
                        PropModeReplace, (unsigned char *)&pid, 1);
        if (i != 3) XMapWindow(d, w);
        if (i == 0) printf("%lu\n", w);
    }
    XSync(d, False);
    fflush(stdout);
    (void)getchar();
    XCloseDisplay(d);
    return 0;
}
"""


class WindowIdentityTest(unittest.TestCase):
    def test_product_name_matches_rust_identity(self):
        repo = pathlib.Path(__file__).resolve().parents[2]
        source = (repo / "apps/diskloom-desktop/src/lib.rs").read_text()
        match = re.search(r'pub const PRODUCT_NAME: &str = "([^"]+)";', source)
        self.assertIsNotNone(match)
        self.assertEqual(match.group(1), PRODUCT_NAME)

    def test_actual_x11_selects_visible_exact_title_and_owner(self):
        self.assertTrue(os.environ.get("DISPLAY"), "Use xvfb-run for this test")
        with tempfile.TemporaryDirectory(prefix="volsift-x11-selector-") as directory:
            root = pathlib.Path(directory)
            source, binary = root / "fixture.c", root / "fixture"
            source.write_text(FIXTURE, encoding="utf-8")
            subprocess.run(
                ["cc", "-Wall", "-Wextra", "-Werror", str(source), "-lX11", "-o", str(binary)],
                check=True, timeout=30,
            )
            children = []
            try:
                for _ in range(2):
                    process = subprocess.Popen(
                        [str(binary)], stdin=subprocess.PIPE,
                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                    )
                    children.append(process)
                    # The fixture reports readiness only after XSync and mapping.
                    import select
                    ready, _, _ = select.select([process.stdout], [], [], 10)
                    self.assertTrue(ready, "X11 fixture did not become ready")
                    expected = process.stdout.readline().strip()
                    self.assertTrue(expected.isdecimal(), "Missing fixture window")
                    self.assertEqual(visible_product_windows(process.pid, os.environ), [expected])
                # Re-check the first PID now that a competing exact-title
                # process exists in the same display.
                first, second = children
                first_ids = visible_product_windows(first.pid, os.environ)
                second_ids = visible_product_windows(second.pid, os.environ)
                self.assertEqual(len(first_ids), 1)
                self.assertEqual(len(second_ids), 1)
                self.assertNotEqual(first_ids, second_ids)
                self.assertEqual(visible_product_windows(os.getpid(), os.environ), [])
            finally:
                for process in children:
                    try:
                        process.communicate(input="", timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.communicate(timeout=5)


if __name__ == "__main__":
    unittest.main()

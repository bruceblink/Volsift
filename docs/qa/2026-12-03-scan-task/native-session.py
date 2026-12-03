"""Start only an isolated Diskloom test instance on the existing QA X display.
The caller owns the DBus session. No real user directories are modified.
"""
import json, os, pathlib, signal, subprocess, time
root = pathlib.Path("/home/sprite/diskloom-scan-task-qa-20261203")
binary = pathlib.Path("/home/sprite/diskloom-ui-20261203/target/debug/diskloom-desktop")
profile = root / "native-profile"
for part in ["config", "data", "cache", "runtime"]:
    (profile / part).mkdir(parents=True, exist_ok=True)
(profile / "runtime").chmod(0o700)
config = profile/"config"/"xdg-desktop-portal"
config.mkdir(exist_ok=True)
(config/"portals.conf").write_text("[preferred]\ndefault=lxqt\norg.freedesktop.impl.portal.FileChooser=lxqt\n")
os.environ.update(DISPLAY=":100", XDG_CONFIG_HOME=str(profile/"config"), XDG_DATA_HOME=str(profile/"data"), XDG_CACHE_HOME=str(profile/"cache"), XDG_RUNTIME_DIR=str(profile/"runtime"), XDG_CURRENT_DESKTOP="LXQt", QT_QPA_PLATFORM="xcb", GPUI_A11Y_ACTIVE="1", LIBGL_ALWAYS_SOFTWARE="1", VK_ICD_FILENAMES="/usr/share/vulkan/icd.d/lvp_icd.json", RUST_BACKTRACE="1")
os.environ.pop("WAYLAND_DISPLAY", None)
os.environ.pop("DISKLOOM_UI_SCENARIO", None)
os.environ.pop("DISKLOOM_UI_PAGE", None)
subprocess.run(["xdotool","getdisplaygeometry"],check=True,timeout=10)
subprocess.run(["dbus-update-activation-environment","DISPLAY","XDG_RUNTIME_DIR","XDG_CURRENT_DESKTOP","QT_QPA_PLATFORM"],check=True,timeout=15)
(root/"native-session.json").write_text(json.dumps({key:os.environ[key] for key in ["DBUS_SESSION_BUS_ADDRESS","DISPLAY","XDG_RUNTIME_DIR"]}))
children = []
try:
    for exe, name in [("xdg-desktop-portal-lxqt","org.freedesktop.impl.portal.desktop.lxqt"),("xdg-desktop-portal","org.freedesktop.portal.Desktop")]:
        p = subprocess.Popen(["/usr/libexec/"+exe],stdout=(root/(exe+".log")).open("wb"),stderr=subprocess.STDOUT)
        children.append(p)
        ready = subprocess.run(["gdbus","wait","--session","--timeout","25",name],check=False,timeout=30)
        print(exe, "ready", ready.returncode, flush=True)
        if ready.returncode:
            raise RuntimeError("Portal readiness failed: "+exe)
    (root/"session-ready").write_text("ready\n")
    # Launch separate scenarios from a file. No automatic scanning or native
    # selection occurs unless the subsequent test explicitly clicks the UI.
    scenario = os.environ.get("DISKLOOM_QA_SCENARIO","")
    if scenario:
        os.environ["DISKLOOM_UI_SCENARIO"]=scenario
        os.environ["DISKLOOM_UI_PAGE"]="overview"
    with (root/"native-app.log").open("wb") as log:
        p = subprocess.Popen(["setpriv", "--bounding-set=-all", "--inh-caps=-all", "--ambient-caps=-all", str(binary)],stdout=log,stderr=subprocess.STDOUT)
        children.append(p)
        (root/"native-app.pid").write_text(str(p.pid))
        print("Diskloom PID",p.pid,flush=True)
        code=p.wait(timeout=420)
        (root/"native-app.exit").write_text(str(code))
        print("Diskloom exit",code,flush=True)
finally:
    for child in reversed(children):
        if child.poll() is None:
            child.terminate()
    for child in reversed(children):
        try:
            child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()

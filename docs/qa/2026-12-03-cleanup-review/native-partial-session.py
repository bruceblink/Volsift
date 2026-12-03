"""Run one task-owned Diskloom UI and portals. Does not perform clicks or scans."""
import hashlib,json,os,pathlib,signal,subprocess,time
root=pathlib.Path("/home/sprite/diskloom-cleanup-review-qa-20261203/partial-session")
binary=pathlib.Path((root/"binary-path.txt").read_text().strip()).resolve()
if not binary.is_file(): raise RuntimeError("Requested binary is absent")
profile=root/"native-profile"
for part in ["config","data","cache","runtime"]: (profile/part).mkdir(parents=True,exist_ok=True)
(profile/"runtime").chmod(0o700)
config=profile/"config"/"xdg-desktop-portal"
config.mkdir(exist_ok=True)
(config/"portals.conf").write_text("[preferred]\ndefault=lxqt\norg.freedesktop.impl.portal.FileChooser=lxqt\n")
os.environ.update(DISPLAY=":100",XDG_CONFIG_HOME=str(profile/"config"),XDG_DATA_HOME=str(profile/"data"),XDG_CACHE_HOME=str(profile/"cache"),XDG_RUNTIME_DIR=str(profile/"runtime"),XDG_CURRENT_DESKTOP="LXQt",QT_QPA_PLATFORM="xcb",GPUI_A11Y_ACTIVE="1",LIBGL_ALWAYS_SOFTWARE="1",VK_ICD_FILENAMES="/usr/share/vulkan/icd.d/lvp_icd.json",RUST_BACKTRACE="1")
os.environ.pop("WAYLAND_DISPLAY",None)
os.environ.pop("DISKLOOM_UI_SCENARIO",None)
os.environ.pop("DISKLOOM_UI_PAGE",None)
scenario_path=root/"scenario.txt"
scenario=scenario_path.read_text().strip() if scenario_path.exists() else ""
if scenario:
    os.environ["DISKLOOM_UI_SCENARIO"]=scenario
    os.environ["DISKLOOM_UI_PAGE"]="cleanup"
subprocess.run(["xdotool","getdisplaygeometry"],check=True,timeout=10)
subprocess.run(["dbus-update-activation-environment","DISPLAY","XDG_RUNTIME_DIR","XDG_CURRENT_DESKTOP","QT_QPA_PLATFORM"],check=True,timeout=15)
(root/"native-session.json").write_text(json.dumps({**{key:os.environ[key] for key in ["DBUS_SESSION_BUS_ADDRESS","DISPLAY","XDG_RUNTIME_DIR"]},"binary":str(binary),"binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"scenario":scenario},indent=2)+"\n")
children=[]
try:
    for exe,name in [("xdg-desktop-portal-lxqt","org.freedesktop.impl.portal.desktop.lxqt"),("xdg-desktop-portal","org.freedesktop.portal.Desktop")]:
        child=subprocess.Popen(["/usr/libexec/"+exe],stdout=(root/(exe+".log")).open("wb"),stderr=subprocess.STDOUT)
        children.append(child)
        ready=subprocess.run(["gdbus","wait","--session","--timeout","25",name],check=False,timeout=30)
        print(exe,"ready",ready.returncode,flush=True)
        if ready.returncode: raise RuntimeError("Portal not ready: "+exe)
    with (root/"native-app.log").open("wb") as log:
        child=subprocess.Popen([str(binary)],stdout=log,stderr=subprocess.STDOUT)
        children.append(child)
        (root/"native-app.pid").write_text(str(child.pid))
        (root/"session-ready").write_text("ready\n")
        print("Diskloom PID",child.pid,flush=True)
        code=child.wait(timeout=3600)
        (root/"native-app.exit").write_text(str(code)+"\n")
        print("Diskloom exit",code,flush=True)
finally:
    for child in reversed(children):
        if child.poll() is None: child.terminate()
    for child in reversed(children):
        try: child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()

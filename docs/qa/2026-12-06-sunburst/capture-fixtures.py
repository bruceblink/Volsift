"""Capture real GPUI windows using only explicit synthetic acceptance fixtures."""
import argparse, json, os, pathlib, subprocess, time

# Reuse the exact product-title and launched-process selector.
import sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent))
from x11_window import visible_product_windows

parser = argparse.ArgumentParser()
parser.add_argument("--binary", required=True, type=pathlib.Path)
parser.add_argument("--output", required=True, type=pathlib.Path)
args = parser.parse_args()
root = args.output.resolve()
root.mkdir(parents=True, exist_ok=True)
binary = args.binary.resolve()
assert binary.is_file()
env = os.environ.copy()
env.pop("WAYLAND_DISPLAY", None)
env.pop("DISKLOOM_UI_SCENARIO", None)
children = []
records = []
def stop(p):
    if p.poll() is None:
        p.terminate()
        try: p.wait(timeout=5)
        except subprocess.TimeoutExpired: p.kill(); p.wait(timeout=5)
def run(args, **kw):
    return subprocess.run(args, env=env, check=True, timeout=10, **kw)
try:
    for number in range(181, 200):
        if not pathlib.Path(f"/tmp/.X11-unix/X{number}").exists() and not pathlib.Path(f"/tmp/.X{number}-lock").exists():
            break
    else: raise RuntimeError("No unused test display")
    env["DISPLAY"] = f":{number}"
    profile = root / "profile"
    for part in ["home", "config", "data", "cache", "runtime"]:
        (profile/part).mkdir(parents=True, exist_ok=True)
    (profile/"runtime").chmod(0o700)
    env.update(HOME=str(profile/"home"), XDG_CONFIG_HOME=str(profile/"config"),
               XDG_DATA_HOME=str(profile/"data"), XDG_CACHE_HOME=str(profile/"cache"),
               XDG_RUNTIME_DIR=str(profile/"runtime"), XDG_CURRENT_DESKTOP="LXQt",
               LIBGL_ALWAYS_SOFTWARE="1", VK_ICD_FILENAMES="/usr/share/vulkan/icd.d/lvp_icd.json")
    xv = subprocess.Popen(["Xvfb",env["DISPLAY"],"-screen","0","1600x1000x24","-nolisten","tcp"], stdout=(root/"xvfb.log").open("wb"), stderr=subprocess.STDOUT)
    children.append(xv)
    for _ in range(30):
        if xv.poll() is not None: raise RuntimeError("Xvfb exited")
        if subprocess.run(["xdotool","getdisplaygeometry"],env=env,capture_output=True).returncode==0: break
        time.sleep(0.2)
    else: raise RuntimeError("Xvfb unavailable")
    wm=subprocess.Popen(["openbox"],env=env,stdout=(root/"openbox.log").open("wb"),stderr=subprocess.STDOUT)
    children.append(wm)
    time.sleep(0.5)
    run(["dbus-update-activation-environment","DISPLAY","XDG_RUNTIME_DIR","XDG_CURRENT_DESKTOP"])
    for scenario, sizes in [
      ("empty",[(1320,850)]), ("tree-results",[(1320,850),(1160,735),(980,640)]),
      ("tree-partial",[(1320,850)]), ("tree-zero",[(1320,850)])]:
        env.update(DISKLOOM_UI_SCENARIO=scenario,DISKLOOM_UI_PAGE="overview")
        with (root/f"{scenario}.log").open("wb") as log:
            proc=subprocess.Popen([str(binary)],env=env,stdout=log,stderr=subprocess.STDOUT)
            children.append(proc)
            try:
                win=None
                for _ in range(60):
                    if proc.poll() is not None: raise RuntimeError(f"{scenario} exited {proc.returncode}")
                    ids=visible_product_windows(proc.pid, env)
                    for candidate in ids:
                        info=subprocess.run(["xdotool","getwindowgeometry","--shell",candidate],env=env,capture_output=True,text=True).stdout
                        fields=dict(line.split("=",1) for line in info.splitlines() if "=" in line)
                        if int(fields.get("WIDTH","0"))>=900 and int(fields.get("HEIGHT","0"))>=600:
                            win=candidate; break
                    if win: break
                    time.sleep(0.25)
                if not win: raise RuntimeError(f"No window: {scenario}")
                for w,h in sizes:
                    run(["xdotool","windowmove",win,"15","35"])
                    run(["xdotool","windowsize","--sync",win,str(w),str(h)])
                    run(["xdotool","windowactivate","--sync",win])
                    path=root/f"{scenario}-{w}x{h}.jpg"
                    for attempt in range(1,9):
                        run(["xdotool","mousemove","--window",win,str(w//2+attempt),str(h//2)])
                        time.sleep(1.0)
                        run(["import","-window",win,"-quality","91",str(path)])
                        size,mean,colors=subprocess.check_output(["identify","-format","%wx%h %[fx:mean] %k",str(path)],text=True).split()
                        if size==f"{w}x{h}" and float(mean)>0.03 and int(colors)>100:
                            break
                        if attempt==4:
                            run(["xdotool","windowsize","--sync",win,str(w+2),str(h+2)])
                            run(["xdotool","windowsize","--sync",win,str(w),str(h)])
                    else: raise RuntimeError(f"Invalid capture {scenario} {w}x{h}: {size}, {mean}, {colors}")
                    records.append({"scenario":scenario,"source":"explicit ui-acceptance synthetic fixture; native GPUI X11 window","size":size,"file":path.name,"capture_attempt":attempt,"mean":float(mean),"colors":int(colors)})
                    (root/"captures.json").write_text(json.dumps(records,ensure_ascii=False,indent=2))
                    print(records[-1],flush=True)
            finally: stop(proc)
finally:
    for p in reversed(children): stop(p)

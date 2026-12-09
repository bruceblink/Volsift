"""P1-S3 native X11 interaction smoke, using explicit synthetic fixtures only."""
import argparse, hashlib, json, os, pathlib, subprocess, time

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
children, records = [], []

def run(args, **kw):
    return subprocess.run(args, env=env, check=True, timeout=12, **kw)

def stop(p):
    if p.poll() is None:
        p.terminate()
        try: p.wait(timeout=5)
        except subprocess.TimeoutExpired: p.kill(); p.wait(timeout=5)

def mouse(win, x, y, click=False):
    run(["xdotool", "mousemove", "--window", win, str(x), str(y)])
    time.sleep(0.22)
    if click: run(["xdotool", "click", "1"])
    time.sleep(0.3)

def key(*keys):
    run(["xdotool", "key", "--delay", "65", *keys])
    time.sleep(0.35)

def capture(win, name, action, width=1320, height=850):
    path=root/(name+".jpg")
    for attempt in range(1,7):
        time.sleep(0.5)
        run(["import","-window",win,"-quality","88",str(path)])
        size,mean,colors=subprocess.check_output(["identify","-format","%wx%h %[fx:mean] %k",str(path)],text=True).split()
        if size==f"{width}x{height}" and float(mean)>0.03 and int(colors)>100: break
    else: raise RuntimeError("Invalid capture: "+name)
    records.append({"file":path.name,"action":action,"size":size,"sha256":hashlib.sha256(path.read_bytes()).hexdigest()})
    (root/"captures.json").write_text(json.dumps(records,ensure_ascii=False,indent=2)+"\n")
    print(records[-1],flush=True)

def resize(win,w,h):
    run(["xdotool","windowmove",win,"15","35"])
    run(["xdotool","windowsize","--sync",win,str(w),str(h)])
    try: run(["xdotool","windowactivate","--sync",win])
    except subprocess.CalledProcessError: run(["xdotool","windowfocus","--sync",win])
    time.sleep(0.6)

def launch(scenario):
    e=env.copy(); e.update(DISKLOOM_UI_SCENARIO=scenario,DISKLOOM_UI_PAGE="overview")
    log=(root/(scenario+".log")).open("wb")
    p=subprocess.Popen([str(binary)],env=e,stdout=log,stderr=subprocess.STDOUT);children.append(p);log.close()
    for _ in range(60):
        if p.poll() is not None: raise RuntimeError(f"{scenario} exited {p.returncode}")
        ids=visible_product_windows(p.pid, env)
        for win in ids:
            fields=dict(line.split("=",1) for line in subprocess.run(["xdotool","getwindowgeometry","--shell",win],env=env,capture_output=True,text=True).stdout.splitlines() if "=" in line)
            if int(fields.get("WIDTH","0"))>=900 and int(fields.get("HEIGHT","0"))>=600:
                return p,win
        time.sleep(0.25)
    raise RuntimeError("No window: "+scenario)

try:
    for number in range(181,200):
        if not pathlib.Path(f"/tmp/.X11-unix/X{number}").exists() and not pathlib.Path(f"/tmp/.X{number}-lock").exists(): break
    else: raise RuntimeError("No unused display")
    env["DISPLAY"]=f":{number}"
    profile=root/"profile"
    for part in ["home","config","data","cache","runtime"]: (profile/part).mkdir(parents=True,exist_ok=True)
    (profile/"runtime").chmod(0o700)
    env.update(HOME=str(profile/"home"),XDG_CONFIG_HOME=str(profile/"config"),XDG_DATA_HOME=str(profile/"data"),XDG_CACHE_HOME=str(profile/"cache"),XDG_RUNTIME_DIR=str(profile/"runtime"),XDG_CURRENT_DESKTOP="LXQt",LIBGL_ALWAYS_SOFTWARE="1",VK_ICD_FILENAMES="/usr/share/vulkan/icd.d/lvp_icd.json")
    xv=subprocess.Popen(["Xvfb",env["DISPLAY"],"-screen","0","1600x1000x24","-nolisten","tcp"],stdout=(root/"xvfb.log").open("wb"),stderr=subprocess.STDOUT);children.append(xv)
    for _ in range(40):
        if xv.poll() is not None: raise RuntimeError("Xvfb exited")
        if subprocess.run(["xdotool","getdisplaygeometry"],env=env,capture_output=True).returncode==0: break
        time.sleep(0.2)
    else: raise RuntimeError("Xvfb unavailable")
    wm=subprocess.Popen(["openbox"],env=env,stdout=(root/"openbox.log").open("wb"),stderr=subprocess.STDOUT);children.append(wm)
    time.sleep(1)
    run(["dbus-update-activation-environment","DISPLAY","XDG_RUNTIME_DIR","XDG_CURRENT_DESKTOP"])
    proc,win=launch("tree-results")
    try:
        resize(win,1320,850)
        mouse(win,1200,80)
        capture(win,"01-root","root initial")
        mouse(win,478,383)
        capture(win,"02-chart-hover","hover largest sector")
        mouse(win,478,383,True)
        mouse(win,1200,80)
        capture(win,"03-drill","click largest sector; hover cleared")
        mouse(win,416,383,True)
        mouse(win,1200,80)
        capture(win,"04-center-back","click chart center")
        mouse(win,810,420)
        capture(win,"05-candidate-hover","hover candidate row")
        mouse(win,810,420,True)
        mouse(win,1200,80)
        capture(win,"06-candidate-focus","click candidate row")
        mouse(win,768,676,True)
        clipboard=subprocess.check_output(["xclip","-selection","clipboard","-o"],env=env,timeout=8).decode("utf-8")
        assert clipboard=="/验收夹具/开发项目/.cache", repr(clipboard)
        (root/"clipboard.json").write_text(json.dumps({"expected":"/验收夹具/开发项目/.cache","actual":clipboard,"match":True},ensure_ascii=False)+"\n")
        mouse(win,415,740,True)
        mouse(win,1200,80)
        capture(win,"07-preview","click add to cleanup preview; no execution")
        mouse(win,309,740,True)
        capture(win,"08-finding-detail","click candidate finding detail")
        key("Escape")
        mouse(win,373,183,True)
        mouse(win,1200,80)
        capture(win,"09-breadcrumb","click root breadcrumb")
        mouse(win,810,473,True)
        mouse(win,1200,80)
        capture(win,"10-aggregate","click other-items row")
        key(*(["Down"]*21))
        capture(win,"11-keyboard-page","21 Down keys after aggregate focus")
        key("Escape")
        mouse(win,1200,80)
        capture(win,"12-keyboard-back","Escape closes aggregate")
        mouse(win,1240,221,True)
        key("Down","Return")
        mouse(win,1200,80)
        capture(win,"17-keyboard-enter","Down then Enter drills first directory")
        key("Escape")
        mouse(win,1200,80)
        capture(win,"18-keyboard-parent","Escape returns from directory")
        resize(win,1160,735)
        mouse(win,1000,80)
        capture(win,"13-wide","root at wide threshold",1160,735)
        mouse(win,478,383,True)
        mouse(win,1000,80)
        capture(win,"19-wide-drill","wide threshold chart click",1160,735)
        mouse(win,416,383,True)
        resize(win,980,640)
        mouse(win,900,80)
        capture(win,"14-compact","root at compact minimum",980,640)
        mouse(win,635,373,True)
        mouse(win,900,80)
        capture(win,"20-compact-drill","compact chart click",980,640)
        mouse(win,575,373,True)
        mouse(win,900,550)
        run(["xdotool","click","--repeat","5","5"])
        time.sleep(0.4)
        capture(win,"21-compact-scroll","compact scroll exposes list; scan control remains fixed",980,640)
    finally: stop(proc)
    for scenario,name in [("tree-partial","15-partial"),("tree-zero","16-zero")]:
        proc,win=launch(scenario)
        try:
            resize(win,1320,850);mouse(win,1200,80);capture(win,name,scenario)
            if scenario=="tree-partial":
                mouse(win,1240,221,True)
                key(*(["Down"]*6))
                capture(win,"22-unknown","keyboard select unmeasured directory")
            else:
                mouse(win,810,265,True)
                mouse(win,1200,80)
                capture(win,"23-zero-drill","open empty directory without invented sector")
        finally: stop(proc)
finally:
    for p in reversed(children): stop(p)

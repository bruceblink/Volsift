"""P1-S4 native clipboard checks on long and non-Unicode real file names."""
import argparse, hashlib, json, os, pathlib, subprocess, tempfile, time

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

    with tempfile.TemporaryDirectory(prefix="diskloom-native-s4-") as owned:
        fixture=pathlib.Path(owned)/"真实扫描夹具"
        fixture.mkdir()
        logical=0
        for name,weights in [("开发项目",[360,120,80]),("文档",[145,45,10]),("媒体",[200,50,30]),(".cache",[60,20,10])]:
            directory=fixture/name
            directory.mkdir()
            nested=directory/"子目录"
            nested.mkdir()
            for i,weight in enumerate(weights):
                path=(directory if i==0 else nested)/f"文件-{i}"
                with path.open("xb") as stream:
                    stream.truncate(weight*1024*1024)
                logical+=weight*1024*1024
        for i in range(80):
            with (fixture/f"小文件-{i:02}").open("xb") as stream:
                stream.truncate(1024*1024)
            logical+=1024*1024
        (fixture/"空目录").mkdir()
        (fixture/"零字节文件").touch()
        long_name="long-"+"a"*230
        (fixture/"开发项目"/long_name).touch()
        with open(os.fsencode(fixture/"开发项目")+b"/native-\xff", "xb"):
            pass
        env["DISKLOOM_UI_REAL_SCAN_ROOT"]=str(fixture.resolve())
        proc,win=launch("real-tree")
        try:
            resize(win,1320,850)
            mouse(win,1190,80)
            capture(win,"01-before","explicit real fixture selected, no scan yet")
            mouse(win,1200,133,True)
            time.sleep(1.5)
            mouse(win,1200,80)
            capture(win,"02-real-scan","normal scan action completed; actual filesystem report")
            mouse(win,810,265,True)
            mouse(win,1200,80)
            capture(win,"03-real-drill","drill first measured directory")
            mouse(win,810,369,True)
            mouse(win,1200,80)
            capture(win,"04-long-path","select real long file")
            mouse(win,768,791,True)
            expected_long=str(fixture.resolve()/"开发项目"/long_name)
            actual_long=subprocess.check_output(["xclip","-selection","clipboard","-o"],env=env,timeout=8).decode("utf-8")
            assert actual_long==expected_long, (len(actual_long),len(expected_long))
            mouse(win,810,421,True)
            mouse(win,1200,80)
            capture(win,"05-native-path","select non-Unicode file")
            mouse(win,768,722,True)
            expected_native="unix-bytes-hex:"+(os.fsencode(fixture.resolve()/"开发项目")+b"/native-\xff").hex()
            actual_native=subprocess.check_output(["xclip","-selection","clipboard","-o"],env=env,timeout=8).decode("utf-8")
            assert actual_native==expected_native, (actual_native,expected_native)
            (root/"clipboard.json").write_text(json.dumps({"long":{"expected":expected_long,"actual":actual_long,"match":True},"native":{"expected":expected_native,"actual":actual_native,"match":True}},ensure_ascii=False,indent=2)+"\n")
            print("clipboard exact: long",len(actual_long.encode()),"bytes; native encoded",len(actual_native),"characters",flush=True)

            (root/"fixture.json").write_text(json.dumps({"logical_bytes":logical,"candidate_bytes":90*1024*1024,"largest_directory_bytes":560*1024*1024,"root":fixture.name,"entries":sum(1 for _ in fixture.rglob("*"))},ensure_ascii=False,indent=2)+"\n")
        finally:
            stop(proc)
finally:
    for p in reversed(children): stop(p)

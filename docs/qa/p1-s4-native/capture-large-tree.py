"""Measure actual GPUI process memory and X11-observed hover response on a generated real scan."""
import argparse, ctypes as C, ctypes.util, hashlib, importlib.util, json, math, os, pathlib, statistics, subprocess, tempfile, time

parser = argparse.ArgumentParser()
parser.add_argument("--binary", required=True, type=pathlib.Path)
parser.add_argument("--output", required=True, type=pathlib.Path)
parser.add_argument("--size", type=int, choices=[10000,100000,200000], required=True)
parser.add_argument("--samples", type=int, default=60)
args = parser.parse_args()
assert 20 <= args.samples <= 200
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
        ids=subprocess.run(["xdotool","search","--onlyvisible","--name","Diskloom"],env=env,capture_output=True,text=True).stdout.split()
        for win in ids:
            fields=dict(line.split("=",1) for line in subprocess.run(["xdotool","getwindowgeometry","--shell",win],env=env,capture_output=True,text=True).stdout.splitlines() if "=" in line)
            if int(fields.get("WIDTH","0"))>=900 and int(fields.get("HEIGHT","0"))>=600:
                return p,win
        time.sleep(0.25)
    raise RuntimeError("No window: "+scenario)


def load_fixture():
    source = pathlib.Path(__file__).resolve().parent.parent / "p1-s4-benchmark" / "run.py"
    spec = importlib.util.spec_from_file_location("fixture_generator", source)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.fixture

def rss(pid):
    status = pathlib.Path(f"/proc/{pid}/status").read_text().splitlines()
    return {key: int(next(line.split()[1] for line in status if line.startswith(key+":")))
            for key in ("VmRSS","VmHWM")}

def distribution(samples):
    return {"n":len(samples), "median_ms":statistics.median(samples),
            "p95_ms":sorted(samples)[math.ceil(.95*len(samples))-1], "max_ms":max(samples)}

class X11:
    # Direct XTEST and XGetImage avoid per-sample subprocess startup overhead.
    # Observe server pixels, not monitor scanout, compositor or accessibility.
    def __init__(self, display, window):
        self.x = C.CDLL(ctypes.util.find_library("X11"))
        self.xt = C.CDLL(ctypes.util.find_library("Xtst"))
        self.x.XOpenDisplay.argtypes=[C.c_char_p]; self.x.XOpenDisplay.restype=C.c_void_p
        self.d=self.x.XOpenDisplay(display.encode())
        if not self.d: raise RuntimeError("Cannot open X11 display")
        self.win=int(window)
        self.x.XDefaultRootWindow.argtypes=[C.c_void_p];self.x.XDefaultRootWindow.restype=C.c_ulong
        self.x.XTranslateCoordinates.argtypes=[C.c_void_p,C.c_ulong,C.c_ulong,C.c_int,C.c_int,C.POINTER(C.c_int),C.POINTER(C.c_int),C.POINTER(C.c_ulong)]
        self.xt.XTestFakeMotionEvent.argtypes=[C.c_void_p,C.c_int,C.c_int,C.c_int,C.c_ulong]
        self.x.XFlush.argtypes=[C.c_void_p]
        self.x.XGetImage.argtypes=[C.c_void_p,C.c_ulong,C.c_int,C.c_int,C.c_uint,C.c_uint,C.c_ulong,C.c_int];self.x.XGetImage.restype=C.c_void_p
        self.x.XGetPixel.argtypes=[C.c_void_p,C.c_int,C.c_int];self.x.XGetPixel.restype=C.c_ulong
        self.x.XDestroyImage.argtypes=[C.c_void_p]
        self.x.XCloseDisplay.argtypes=[C.c_void_p]
        self.root=self.x.XDefaultRootWindow(self.d)

    def close(self):
        self.x.XCloseDisplay(self.d)

    def point(self,x,y):
        rx=C.c_int();ry=C.c_int();child=C.c_ulong()
        if not self.x.XTranslateCoordinates(self.d,self.win,self.root,x,y,C.byref(rx),C.byref(ry),C.byref(child)):
            raise RuntimeError("XTranslateCoordinates failed")
        return rx.value,ry.value

    def move(self,position):
        if not self.xt.XTestFakeMotionEvent(self.d,-1,*position,0):
            raise RuntimeError("XTEST motion failed")
        self.x.XFlush(self.d)

    def signature(self,points):
        left=min(x for x,y in points);top=min(y for x,y in points)
        width=max(x for x,y in points)-left+1;height=max(y for x,y in points)-top+1
        img=self.x.XGetImage(self.d,self.win,left,top,width,height,C.c_ulong(-1).value,2)
        if not img: raise RuntimeError("XGetImage failed")
        try: return tuple(self.x.XGetPixel(img,x-left,y-top) for x,y in points)
        finally:self.x.XDestroyImage(img)

    def observe(self,points,expected,timeout=2):
        limit=time.monotonic()+timeout
        while time.monotonic()<limit:
            if self.signature(points)==expected:return time.monotonic_ns()
            time.sleep(.001)
        raise RuntimeError("Expected rendered pixel signature not observed")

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


    with tempfile.TemporaryDirectory(prefix="diskloom-native-large-") as owned:
        fixture=pathlib.Path(owned)/"fixture"
        fixture.mkdir()
        logical=load_fixture()(fixture,args.size)
        env["DISKLOOM_UI_REAL_SCAN_ROOT"]=str(fixture.resolve())
        proc,win=launch("real-tree")
        try:
            resize(win,1320,850)
            mouse(win,1200,80)
            initial=rss(proc.pid)
            capture(win,"01-before","explicit fixture selected, no scan")
            x11=X11(env["DISPLAY"],win)
            try:
                # First-ring interior points; same view coordinates at 1320x850.
                points=[(478,383),(354,383),(443,328),(384,438)]
                blank=x11.signature(points)
                mouse(win,1200,133,True)
                limit=time.monotonic()+30
                while x11.signature(points)==blank:
                    if proc.poll() is not None:raise RuntimeError("desktop exited")
                    if time.monotonic()>limit:raise RuntimeError("No rendered scan report")
                    time.sleep(.025)
                time.sleep(.6)
                mouse(win,1200,80)
                capture(win,"02-report","normal scan action completed on generated real files")
                scanned=rss(proc.pid)
                anchors=[(478,383),(354,383)]
                positions=[x11.point(*p) for p in anchors]
                signatures=[]
                for i,pos in enumerate(positions):
                    x11.move(pos);time.sleep(.35)
                    signatures.append(x11.signature(points))
                    capture(win,f"03-hover-{i}","hover chart anchor")
                if signatures[0]==signatures[1]:
                    raise RuntimeError(f"Hover anchors did not produce distinct rendered states: {signatures}")
                # Validate that both states are repeatable, then alternate.
                x11.move(positions[0]); x11.observe(points,signatures[0]); time.sleep(.05)
                samples=[]
                for i in range(args.samples):
                    target=(i+1)%2
                    if x11.signature(points)!=signatures[1-target]:
                        raise RuntimeError("Previous visual state was not stable")
                    start=time.monotonic_ns()
                    x11.move(positions[target])
                    end=x11.observe(points,signatures[target])
                    samples.append({"index":i,"target":target,"elapsed_ns":end-start})
                    time.sleep(.05)
                after=rss(proc.pid)
                capture(win,"04-after","completed alternating hover measurements")
            finally:
                x11.close()
            result={"entries":args.size,"fixture_logical_bytes":logical,
                    "profile":"debug ui-acceptance native GPUI process; no synthetic report",
                    "binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),
                    "method":"monotonic time immediately before XTEST motion to first XGetImage match with prevalidated distinct stable chart pixel signatures; 1ms polling sleep, includes X server round trips, not physical display scanout",
                    "points":points,"anchors":anchors,"signatures":signatures,
                    "rss_kib":{"before_scan":initial,"after_scan":scanned,"after_hover":after},
                    "hover":distribution([r["elapsed_ns"]/1e6 for r in samples]),"samples":samples,
                    "captures":records}
            (root/"metrics.json").write_text(json.dumps(result,ensure_ascii=False,indent=2)+"\n")
            print(json.dumps({k:v for k,v in result.items() if k not in ("samples","captures")},ensure_ascii=False,indent=2))
        finally:stop(proc)
finally:
    for p in reversed(children): stop(p)

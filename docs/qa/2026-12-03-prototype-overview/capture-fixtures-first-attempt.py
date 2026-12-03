"""Capture actual GPUI windows under a dedicated Xvfb, using synthetic reports."""
import json
import os
import pathlib
import select
import subprocess
import time

root = pathlib.Path("/home/sprite/diskloom-overview-qa-20261203")
binary = pathlib.Path("/home/sprite/diskloom-ui-20261203/target/debug/diskloom-desktop")
read_fd, write_fd = os.pipe()
xserver = subprocess.Popen(
    ["Xvfb", "-displayfd", str(write_fd), "-screen", "0", "1440x1000x24", "-nolisten", "tcp"],
    pass_fds=(write_fd,),
    stdout=subprocess.DEVNULL, stderr=(root/"xvfb.log").open("wb"),
)
os.close(write_fd)
records = []
try:
    if not select.select([read_fd], [], [], 8)[0]:
        raise RuntimeError("Xvfb did not announce a display")
    number = os.read(read_fd, 64).decode().strip()
    if not number.isdigit():
        raise RuntimeError("Invalid Xvfb display response")
    display = ":" + number
    for scenario in ["empty", "results", "partial"]:
        profile = root / ("profile-" + scenario)
        for part in ["config", "data", "cache", "runtime"]:
            (profile / part).mkdir(parents=True, exist_ok=True)
        (profile / "runtime").chmod(0o700)
        env = os.environ.copy()
        env.update(DISPLAY=display, XDG_CONFIG_HOME=str(profile/"config"), XDG_DATA_HOME=str(profile/"data"), XDG_CACHE_HOME=str(profile/"cache"), XDG_RUNTIME_DIR=str(profile/"runtime"), XDG_CURRENT_DESKTOP="LXQt", LIBGL_ALWAYS_SOFTWARE="1", VK_ICD_FILENAMES="/usr/share/vulkan/icd.d/lvp_icd.json", DISKLOOM_UI_SCENARIO=scenario, DISKLOOM_UI_PAGE="overview")
        env.pop("WAYLAND_DISPLAY", None)
        with (root / ("native-"+scenario+".log")).open("wb") as log:
            proc = subprocess.Popen([str(binary)], env=env, stdout=log, stderr=subprocess.STDOUT)
            try:
                end = time.monotonic()+15
                win = None
                while time.monotonic()<end:
                    if proc.poll() is not None:
                        raise RuntimeError(f"{scenario}: desktop exited {proc.returncode}")
                    result = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(proc.pid)], env=env, capture_output=True,text=True)
                    ids = result.stdout.split()
                    if not ids:
                        ids = subprocess.run(["xdotool","search","--onlyvisible","--name","Diskloom"],env=env,capture_output=True,text=True).stdout.split()
                    for candidate in ids:
                        info = subprocess.run(["xdotool","getwindowgeometry","--shell",candidate],env=env,capture_output=True,text=True).stdout
                        values = dict(line.split("=",1) for line in info.splitlines() if "=" in line)
                        if int(values.get("WIDTH","0"))>=900 and int(values.get("HEIGHT","0"))>=600:
                            win=candidate
                            break
                    if win:
                        break
                    time.sleep(0.5)
                if not win:
                    raise RuntimeError(f"{scenario}: no desktop window found")
                for width,height in ([(1440,900),(980,640)] if scenario=="results" else [(1440,900)]):
                    subprocess.run(["xdotool","windowmove",win,"0","0"],env=env,check=True,timeout=5)
                    subprocess.run(["xdotool","windowsize","--sync",win,str(width),str(height)],env=env,check=True,timeout=5)
                    time.sleep(1.5)
                    path=root/f"{scenario}-{width}x{height}.png"
                    subprocess.run(["import","-window",win,str(path)],env=env,check=True,timeout=8)
                    size=subprocess.check_output(["identify","-format","%wx%h",str(path)],text=True)
                    if size != f"{width}x{height}":
                        raise RuntimeError("Unexpected capture dimensions: "+size)
                    records.append({"scenario":scenario,"source":"ui-acceptance synthetic report","size":size,"screenshot":path.name})
                    (root/"native-captures.json").write_text(json.dumps(records,ensure_ascii=False,indent=2))
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
finally:
    os.close(read_fd)
    xserver.terminate()
    try:
        xserver.wait(timeout=4)
    except subprocess.TimeoutExpired:
        xserver.kill()
        xserver.wait()

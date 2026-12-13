#!/usr/bin/env bash
# 构建供本机窗口验收使用的未签名 macOS 调试应用包。
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "本脚本需要在 macOS 上运行。" >&2
  exit 2
fi
if [[ $# -gt 1 || ( $# -eq 1 && "$1" != "--open" ) ]]; then
  echo "用法：$0 [--open]" >&2
  exit 2
fi

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
cd "$repo"

# 构建、替换和启动由同一把锁保护，避免两个启动命令交替操作。
mkdir -p target
exec 9>target/.diskloom-debug.lock
if ! /usr/bin/lockf -t 15 9; then
  echo "已有调试包构建或启动任务。" >&2
  exit 1
fi

app="$repo/target/debug/Volsift.app"
if [[ $# -eq 0 && ( -e "$app" || -L "$app" ) ]]; then
  echo "调试应用包已存在。请先移走它：$app" >&2
  exit 2
fi

cargo build --locked -p diskloom-desktop --target-dir "$repo/target"

version="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c \
  'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="diskloom-desktop"))')"
stage="$(mktemp -d "$repo/target/.diskloom-debug-stage.XXXXXXXX")"
previous_app="$stage/previous-Volsift.app"
restore_previous=0
cleanup() {
  local result=$?
  trap - EXIT
  if [[ $restore_previous -eq 1 && ( -e "$previous_app" || -L "$previous_app" ) ]]; then
    if [[ -e "$app" || -L "$app" ]]; then
      if ! rm -rf -- "$app"; then
        echo "无法移除未完成的新调试包；旧包仍保留在：$previous_app" >&2
        result=1
        exit "$result"
      fi
    fi
    if mv "$previous_app" "$app"; then
      restore_previous=0
    else
      echo "无法恢复旧调试包，旧包仍保留在：$previous_app" >&2
      result=1
    fi
  fi
  if [[ $restore_previous -eq 0 ]]; then
    rm -rf -- "$stage" || echo "无法移除临时目录：$stage" >&2
  fi
  exit "$result"
}
trap cleanup EXIT
mkdir -p "$stage/Volsift.app/Contents/MacOS"
install -m 755 target/debug/volsift-desktop "$stage/Volsift.app/Contents/MacOS/Volsift"
python3 packaging/macos/write-info-plist.py "$stage/Volsift.app/Contents/Info.plist" "$version"
bash packaging/macos/build-app-icon.sh "$stage/Volsift.app"
plutil -lint "$stage/Volsift.app/Contents/Info.plist"
test "$(plutil -extract CFBundleIconFile raw "$stage/Volsift.app/Contents/Info.plist")" = Volsift.icns

# 只检查当前用户在本工作目录里运行的调试包和调试二进制。
debug_instances() {
  python3 - "$1" "$repo/target" <<'PY'
import ctypes
import os
import signal
import subprocess
import sys
import time

action, target = sys.argv[1:]
debug = target + "/debug/"
bundle = "Volsift.app/Contents/MacOS/Volsift"
binary = debug + "volsift-desktop"
app = debug + bundle
acceptance_app = target + "/visual-acceptance/" + bundle
uid = str(os.geteuid())
proc_pidpath = ctypes.CDLL("/usr/lib/libproc.dylib").proc_pidpath
proc_pidpath.argtypes = (ctypes.c_int, ctypes.c_void_p, ctypes.c_uint32)


def running():
    # 用内核提供的绝对路径识别进程，也可识别从相对路径启动的二进制。
    rows = subprocess.check_output(["/bin/ps", "-axo", "pid=,uid="], text=True)
    path = ctypes.create_string_buffer(4096)
    instances = {}
    for row in rows.splitlines():
        pid, owner = row.split()
        if owner == uid and proc_pidpath(int(pid), path, len(path)) > 0:
            executable = os.fsdecode(path.value)
            # Stop old binaries only at this exact checkout's debug paths.
            legacy = (
                debug + "diskloom-desktop",
                debug + "Diskloom.app/Contents/MacOS/Diskloom",
                target + "/visual-acceptance/Diskloom.app/Contents/MacOS/Diskloom",
            )
            if executable in (binary, app, acceptance_app, *legacy):
                instances[int(pid)] = executable
    return instances


if action == "stop":
    for pid in running():
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass

deadline = time.monotonic() + 10
while time.monotonic() < deadline:
    instances = running()
    if action == "stop" and not instances:
        sys.exit(0)
    if action == "wait" and list(instances.values()) == [app]:
        print(f"已启动唯一调试实例，PID {next(iter(instances))}。")
        sys.exit(0)
    time.sleep(0.2)

sys.exit("旧调试实例未在 10 秒内退出。" if action == "stop" else "未确认唯一调试实例。")
PY
}

if [[ $# -eq 1 ]]; then
  debug_instances stop

  if [[ -e "$app" || -L "$app" ]]; then
    mv "$app" "$previous_app"
    restore_previous=1
  fi
  if ! mv "$stage/Volsift.app" "$app"; then
    echo "无法安装新调试包；将恢复旧包。" >&2
    exit 1
  fi
else
  mv "$stage/Volsift.app" "$app"
fi
echo "本机调试应用包：$app"

if [[ $# -eq 1 ]]; then
  if ! /usr/bin/open -n "$app"; then
    echo "macOS 未能启动新调试包。将恢复旧包。" >&2
    exit 1
  fi
  restore_previous=0
  debug_instances wait
fi

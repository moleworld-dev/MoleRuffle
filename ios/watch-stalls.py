#!/usr/bin/env python3
"""仅在指定 iOS 模拟器启动静音测试，主队列停顿时采集本次启动进程的调用栈。"""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import time
from uuid import UUID

BUNDLE = "com.moleworld.moleruffle"


def sim(*args, env=None):
    return subprocess.check_output(["xcrun", "simctl", *args], env=env, text=True).strip()


def owns(pid, executable):
    process = subprocess.run(["ps", "-p", str(pid), "-o", "comm="], text=True,
                             stdout=subprocess.PIPE)
    return bool(process.stdout.strip()) and Path(process.stdout.strip()).resolve() == executable


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("device", type=UUID, help="已启动的测试模拟器 UDID")
    parser.add_argument("--seconds", type=int, default=600)
    args = parser.parse_args()
    if not 1 <= args.seconds <= 14400:
        parser.error("采样时长应在 1 到 14400 秒之间")
    device = str(args.device).upper()
    app = Path(sim("get_app_container", device, BUNDLE, "app"))
    tmp = Path(sim("get_app_container", device, BUNDLE, "data")) / "tmp"
    executable = (app / "moleruffle").resolve(strict=True)
    if device not in executable.parts or device not in tmp.parts:
        parser.error("无法确认测试设备目录")
    for row in sim("spawn", device, "launchctl", "list").splitlines():
        if BUNDLE in row and row.split()[0].isdigit():
            parser.error("已有游戏正在运行，未接管现有进程")
    # 每次新建私有目录，样本包含本机路径，不写入仓库。
    output = Path(tempfile.mkdtemp(prefix="mole-stalls-"))
    env = dict(os.environ, SIMCTL_CHILD_MOLE_SIM_WATCH="1", SIMCTL_CHILD_MOLE_MUTE="1")
    launch = sim("launch", device, BUNDLE, env=env)
    pid = int(launch.split()[-1])
    trigger = tmp / f"mole-watch-{pid}"
    print(f"静音监视进程 {pid}，样本目录 {output}", flush=True)
    start = time.monotonic()
    last = -3.0
    count = 0
    next_check = 0
    while count < 12 and (elapsed := time.monotonic() - start) < args.seconds:
        hit = elapsed - last >= 3 and trigger.is_file()
        if hit or elapsed >= next_check:
            if not owns(pid, executable):
                print("进程退出或已变化，停止监视")
                break
            next_check = elapsed + 2
        if hit and trigger.is_file():
            count += 1
            last = elapsed
            path = output / f"stall-{count:02}.txt"
            print(f"启动后 {elapsed:.2f} 秒主队列未响应，采集第 {count} 份", flush=True)
            subprocess.run(["sample", str(pid), "1", "5", "-file", path],
                           check=True, timeout=20)
        time.sleep(0.02)
    print(f"本次采集 {count} 份，未改变进程运行状态")


if __name__ == "__main__":
    main()

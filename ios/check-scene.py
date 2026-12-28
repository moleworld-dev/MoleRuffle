"""校验单次冷启动及多轮前后台日志。每轮前台保持至少 5 秒，画面仍需对照截图。"""
import argparse
import re
from pathlib import Path


def check(lines, cycles):
    starts = windows = pauses = cleanups = 0
    active = attached = False
    fps = []
    for line in lines:
        if "MoleRuffle 启动 |" in line:
            starts += 1
        elif "resumed: 窗口" in line:
            windows += 1
        elif "iOS 场景激活" in line:
            if active:
                raise ValueError("重复激活")
            active = True
            fps.append([])
        elif "iOS 窗口已挂到场景" in line:
            if not active or attached:
                raise ValueError("场景没有激活或重复绑定窗口")
            attached = True
        elif "iOS 场景暂停" in line:
            if not attached:
                raise ValueError("暂停前窗口未绑定")
            pauses += 1
            attached = active = False
        elif "进入后台,主动回收内存" in line:
            cleanups += 1
        elif match := re.search(r"\[perf\] FPS\s+(\d+)", line):
            if not attached:
                raise ValueError("窗口未绑定或在后台时仍出帧")
            fps[-1].append(int(match[1]))
    if starts != 1 or windows != 1:
        raise ValueError(f"启动 {starts} 次，创建窗口 {windows} 次，应各一次")
    if not attached or cleanups != pauses or pauses < cycles:
        raise ValueError(f"已绑定 {attached}，暂停 {pauses} 次，回收 {cleanups} 次，要求至少 {cycles} 轮")
    for i, samples in enumerate(fps):
        # 首个区间可能跨过后台，单看它无法证明画面仍在更新。
        if not any(samples[1:]):
            raise ValueError(f"第 {i + 1} 次激活后未持续出帧")
    print(f"冷启动一次、创建窗口一次、恢复 {pauses} 次，每次激活后均持续出帧")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("--cycles", type=int, default=3)
    args = parser.parse_args()
    try:
        with args.log.open(encoding="utf-8", errors="replace") as log:
            check(log, args.cycles)
    except ValueError as error:
        raise SystemExit(f"校验失败，{error}")

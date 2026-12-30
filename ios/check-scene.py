"""校验单次冷启动及多轮前后台日志。每轮前台保持至少 5 秒，画面仍需对照截图。"""
import argparse
import re
from pathlib import Path


def check(lines, cycles):
    if cycles < 0:
        raise ValueError("要求的恢复轮数不能为负数")
    started = window = active = attached = pending_cleanup = False
    activations = samples = 0
    sustained = False

    def check_frames():
        if not sustained:
            raise ValueError(f"第 {activations} 次激活后未持续出帧")

    for line in lines:
        if "MoleRuffle 启动 |" in line:
            if started:
                raise ValueError("重复启动")
            started = True
        elif "iOS 场景激活" in line:
            if not started or active:
                raise ValueError("缺少启动记录或重复激活")
            if pending_cleanup:
                raise ValueError(f"第 {activations} 次暂停后未回收就重新激活")
            active = True
            activations += 1
            samples = 0
            sustained = False
        elif "iOS 窗口已挂到场景" in line:
            if not active or attached:
                raise ValueError("场景没有激活或重复绑定窗口")
            attached = True
        elif "resumed: 窗口" in line:
            # 客户端在首次挂载成功后才打印窗口尺寸，后续激活复用此窗口。
            if not attached or activations != 1 or window:
                raise ValueError("窗口创建记录不在首次绑定后或重复创建窗口")
            window = True
        elif "iOS 场景暂停" in line:
            if not attached or not window:
                raise ValueError("暂停前未创建并绑定窗口")
            check_frames()
            attached = active = False
            pending_cleanup = True
        elif "进入后台,主动回收内存" in line:
            if not pending_cleanup:
                raise ValueError(f"第 {activations} 次激活期间回收或暂停后重复回收")
            pending_cleanup = False
        elif match := re.search(r"\[perf\] FPS\s+(\d+)", line):
            if not attached or not window:
                raise ValueError("窗口未创建、未绑定或在后台时仍出帧")
            # 首个区间可能跨过后台，单看它无法证明画面仍在更新。
            if samples and int(match[1]) > 0:
                sustained = True
            samples += 1
    if not attached or not window:
        raise ValueError("日志结束时窗口未创建或未绑定到活动场景")
    check_frames()
    resumes = activations - 1
    if resumes < cycles:
        raise ValueError(f"恢复 {resumes} 次，要求至少 {cycles} 轮")
    print(f"冷启动一次、创建窗口一次、恢复 {resumes} 次，每次激活后均持续出帧")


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

"""在 macOS 对同一个 mobile_player 测试程序交错跑开关对照。参数是可执行文件路径。"""
from pathlib import Path
from statistics import median
import os
import re
import subprocess
import sys

exe = Path(sys.argv[1]).resolve()
control = "--negative-control" in sys.argv[2:]
values = {key: [[], []] for key in ("内存", "位图帧P95", "复制", "混合", "复制混合总耗时")}
for trial in range(7):
    for index in (trial % 2, 1 - trial % 2):
        switch = str(0 if control else index)
        for test, flag in [("pixel_churn", "MOLE_BITMAP_GC"), ("row_copy", "MOLE_BITMAP_ROWS")]:
            result = subprocess.run(
                ["/usr/bin/time", "-l", exe, "--exact", test, "--nocapture"],
                env={**os.environ, flag: switch, "LC_ALL": "C"},
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
            )
            if result.returncode or "1 passed" not in result.stdout:
                sys.exit(result.stdout)
            def record(key, pattern):
                values[key][index].append(int(re.search(pattern, result.stdout)[1]))
            if test == "pixel_churn":
                record("内存", r"(\d+)\s+maximum resident set size")
                record("位图帧P95", r"P95 (\d+) 微秒")
            else:
                record("复制", r"复制 中位 (\d+)")
                record("混合", r"混合 中位 (\d+)")
                record("复制混合总耗时", r"总计 (\d+) 微秒")
failed = []
for name, pair in values.items():
    before, after = map(median, pair)
    print(name, before, after, "字节" if name == "内存" else "微秒", f"{before/after:.2f} 倍")
    if name in ("内存", "复制混合总耗时") and before < after * 2:
        failed.append(name)
if failed:
    sys.exit("未达到两倍对照阈值：" + "、".join(failed))

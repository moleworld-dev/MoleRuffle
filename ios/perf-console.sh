#!/bin/bash
# 在手机上启动 MoleRuffle,并把它的日志实时流到电脑、存成文件(需要手机已解锁;数据线最稳)。
# 用户在手机上正常玩,这边就能拿到游戏内各场景的 [perf] 行(通道数/来源/脏矩形/烘焙记忆/足迹)。
#
# 用法:ios/perf-console.sh [设备标识] [输出文件]
#   设备标识默认取第一台已配对的实体 iPhone;输出默认 target/ios-console/<时间>.log
#   结束:在手机上退出 App,或在这边 Ctrl-C。
# 之后汇总:ios/perf-console.sh --summary <日志文件>
set -euo pipefail
cd "$(dirname "$0")/.."

summary() {
  python3 - "$1" <<'PY'
import re, sys, statistics as st
rows = []
for line in open(sys.argv[1], errors="replace"):
    m = re.search(r"\[perf\] FPS\s+(\d+) \| render 均\s*([\d.]+)/峰\s*([\d.]+)ms \| 每帧 通道\s*([\d.]+)\((.*?)\) 拷贝段\s*([\d.]+) 绘制\s*([\d.]+)(?: 快路径\s*[\d.]+%)? \| 脏矩形 (.*?) \| 烘焙 (.*?)(?: \||$)", line)
    if m:
        rows.append(m.groups())
# 同一份日志按真实时间分段。只输出计数，不抄录含查询参数的请求地址。
from collections import Counter, defaultdict
from datetime import datetime
memory = []
domains = Counter()
pattern = re.compile(
    r"足迹 (\d+)MB (?:= GPU (\d+) \+ 堆 (\d+) \+ 其余 -?\d+|"
    r"\| 常驻 (\d+) 内部 (\d+) 压缩 (\d+) 可复用 (\d+) \| GPU (未知|\d+) 堆 (\d+)).*?"
    r"库位图 (\d+)\(\d+张\) 缓存位图 (\d+) 网格 (\d+)\((\d+)个\) "
    r"离屏池闲置 (\d+) 复用池 (\d+) 烘焙 (\d+) 脏矩形 (\d+).*?"
    r"GC (\d+)MB\((\d+)个对象\) 影片 (\d+)个/(\d+)MB 库 (\d+)个"
)
for line in open(sys.argv[1], errors="replace"):
    if "[加载域]" in line:
        label = line.rpartition("→")[2].strip()
        domains[label if label in ("默认:调用方的新子域", "指定:调用方当前域(currentDomain)") else "其他"] += 1
    if "[内存分类]" not in line:
        continue
    stamp = re.search(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d", line)
    match = pattern.search(line)
    if stamp and match:
        foot, old_gpu, old_heap, rss, internal, compressed, reusable, gpu, heap, *rest = match.groups()
        # 早期客户端将缺失的设备读数写成 0。旧的“其余”是由不可相减的指标计算的。
        gpu = old_gpu or gpu
        values = (foot, None if gpu in ("0", "未知") else gpu, old_heap or heap,
                  rss, internal, compressed, reusable, *rest)
        memory.append((datetime.fromisoformat(stamp[0]), tuple(int(v) if v else None for v in values)))
if domains:
    print("影片加载次数（同一场景可能加载多部影片）")
    for label, count in domains.items():
        print(f"  {label} {count}")
if memory:
    names = "足迹 显存 堆 常驻 内部 压缩 可复用 库位图 缓存位图 网格 网格数 离屏池闲置 复用池 烘焙 脏矩形 回收堆 对象数 影片数 影片大小 库数".split()
    start = memory[0][0]
    minutes = (memory[-1][0] - start).total_seconds() / 60
    print(f"内存分类共 {len(memory)} 次，跨度 {minutes:.1f} 分钟。除数量外单位均为 MiB")
    for name, values in zip(names, zip(*(row for _, row in memory))):
        values = [v for v in values if v is not None]
        if not values:
            continue
        print(f"  {name}　首次 {values[0]}　末次 {values[-1]}　变化 {values[-1]-values[0]:+d}　峰值 {max(values)}")
    groups = defaultdict(list)
    for timestamp, row in memory:
        groups[int((timestamp - start).total_seconds() // 300)].append(row)
    print("每五分钟中位数（含加载及恢复过程，请对照同一场景复访时刻）")
    for group, samples in sorted(groups.items()):
        fields = "　".join(f"{name} {st.median(valid):g}"
                          for name, column in zip(names, zip(*samples))
                          if name in "足迹 显存 堆 常驻 内部 压缩 可复用 缓存位图 网格数 对象数 影片数 库数".split()
                          if (valid := [v for v in column if v is not None]))
        print(f"  {group*5} 至 {(group+1)*5} 分钟　{len(samples)} 次　{fields}")
    if minutes < 30:
        print("采样不足 30 分钟，不能用于长时间稳定性验收。")
if not rows:
    sys.exit(0 if memory else "日志里没有 [perf] 行")
print(f"共 {len(rows)} 个统计窗口(约每 2 秒一个)")
for name, idx in (("render 均值 ms", 1), ("单帧峰值 ms", 2), ("每帧通道", 3), ("每帧绘制", 6)):
    vals = [float(r[idx]) for r in rows]
    print(f"  {name:<14} 中位 {st.median(vals):7.2f}  P90 {sorted(vals)[int(len(vals)*0.9)]:7.2f}  最大 {max(vals):7.2f}")
logic = [re.search(r"\| 逻辑 占用\s*([\d.]+)ms/秒 峰\s*([\d.]+)ms", l) for l in open(sys.argv[1], errors="replace") if "[perf]" in l]
logic = [m for m in logic if m]
if logic:
    for name, idx in (("逻辑 ms/秒", 1), ("逻辑单次峰值 ms", 2)):
        vals = [float(m[idx]) for m in logic]
        print(f"  {name:<14} 中位 {st.median(vals):7.2f}  P90 {sorted(vals)[int(len(vals)*0.9)]:7.2f}  最大 {max(vals):7.2f}")
worst = sorted(rows, key=lambda r: -float(r[3]))[:5]
print("通道最多的 5 个窗口:")
for r in worst:
    print(f"  通道 {r[3]}({r[4]}) render {r[1]}/{r[2]}ms | 脏矩形 {r[7]} | 烘焙 {r[8]}")
PY
}

if [[ "${1:-}" == "--summary" ]]; then
  summary "${2:?用法: ios/perf-console.sh --summary <日志文件>}"
  exit 0
fi

# 新系统(iOS 27.x 测试版)需要配套的 Xcode 测试版里的 devicectl 才能连上;构建仍用正式版(见 ios/_env.sh)。
for x in /Applications/Xcode-beta.app /Applications/Xcode.app; do
  [[ -x "$x/Contents/Developer/usr/bin/devicectl" || -d "$x/Contents/Developer" ]] && { export DEVELOPER_DIR="$x/Contents/Developer"; break; }
done

DEV="${1:-$(xcrun devicectl list devices 2>/dev/null | awk '/available \(paired\)/ && /physical/ {for (i=1;i<=NF;i++) if ($i ~ /^[0-9A-F-]{36}$/) {print $i; exit}}')}"
[[ -n "$DEV" ]] || { echo "找不到已配对且在线的 iPhone(解锁手机、连上数据线后再试)"; exit 1; }
OUT="${2:-target/ios-console/$(date +%Y%m%d-%H%M%S).log}"
mkdir -p "$(dirname "$OUT")"
echo "设备 $DEV → 日志 $OUT(手机上退出 App 或 Ctrl-C 结束)"
xcrun devicectl device process launch --console --terminate-existing --device "$DEV" com.moleworld.moleruffle 2>&1 | tee "$OUT"
echo
summary "$OUT" || true

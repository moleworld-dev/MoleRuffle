#!/bin/bash
# 静音离线回归。只对明确指定、已启动的模拟器执行测试，不启动或替换游戏。
set -euo pipefail
umask 077
cd "$(dirname "$0")/../.."
udid="${1:?请指定已启动模拟器的 UDID}"
source ios/_env.sh
export SDKROOT="$(xcrun --sdk iphonesimulator --show-sdk-path)"
export MOLE_MUTE=1 SIMCTL_CHILD_MOLE_MUTE=1
export RAYON_NUM_THREADS=1
xcrun simctl list devices booted --json | python3 -c '
import json,sys
if not any(d["udid"] == sys.argv[1] for ds in json.load(sys.stdin)["devices"].values() for d in ds):
    sys.exit("指定的模拟器未启动")
' "$udid"

work="$(mktemp -d /tmp/mole-offline.XXXXXXXX)"
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/scene"
cp desktop/tests/scene/*.swf "$work/scene/"
export SIMCTL_CHILD_MOLE_TEST_SCENES="$work/scene"
if [[ -n "${MOLE_BAG_PREVIEW_DIR:-}" ]]; then
    for i in 0 1 2 3; do
        cp "$MOLE_BAG_PREVIEW_DIR/preview$i.swf" "$work/scene/"
    done
    export SIMCTL_CHILD_MOLE_BAG_PREVIEW_DIR="$work/scene"
fi
if [[ -n "${MOLE_DEFEND_DIR:-}" ]]; then
    cp "$MOLE_DEFEND_DIR/defend.swf" "$work/scene/"
    export SIMCTL_CHILD_MOLE_DEFEND_DIR="$work/scene"
fi
cases=(--test delayed_bag --test scene_cycle)
if [[ "${MOLE_STRESS_GC:-0}" != 1 ]]; then
    cases+=(--test popup_cache --test mobile_player)
fi
cargo +stable test --locked --offline --release --target aarch64-apple-ios-sim \
    -j1 -p moleruffle-desktop "${cases[@]}" --no-run \
    --message-format=json-render-diagnostics > "$work/build.jsonl"
python3 - "$work" <<'PY'
import json, pathlib, shutil, sys
root = pathlib.Path(sys.argv[1])
for line in (root / "build.jsonl").read_text().splitlines():
    artifact = json.loads(line)
    if artifact.get("executable") and "test" in artifact["target"]["kind"]:
        shutil.copy(artifact["executable"], root / artifact["target"]["name"])
PY

run_case() {
    local test_bin="$1"
    shift
    xcrun simctl spawn "$udid" "$work/$test_bin" --test-threads=1 --nocapture "$@"
}
export SIMCTL_CHILD_MOLE_GC_SLICE=1 SIMCTL_CHILD_MOLE_GC_TIME_SLICE=0
export SIMCTL_CHILD_MOLE_BAG_GC=0
export SIMCTL_CHILD_MOLE_BAG_ATTACH=1 SIMCTL_CHILD_MOLE_IDLE_CAB=1
export SIMCTL_CHILD_MOLE_SCENE_GC=1 SIMCTL_CHILD_MOLE_DETACHED_LOADER_INFO=1
export SIMCTL_CHILD_MOLE_FAST_SCRIPTS=1 SIMCTL_CHILD_MOLE_FAST_CONSTRUCT=1
export SIMCTL_CHILD_MOLE_OWNED_FWS=1 SIMCTL_CHILD_MOLE_IMAGE_LIBRARY_GC=1
# 大堆专项。每次新建进程，模拟常驻对象，回收计时排除预热和结尾强制收集。
if [[ "${MOLE_STRESS_GC:-0}" == 1 ]]; then
    export SIMCTL_CHILD_MOLE_SCENE_PRUNE=1 SIMCTL_CHILD_MOLE_TEST_RESIDENT=1
    export SIMCTL_CHILD_MOLE_GC_SHARE_TICK=1 SIMCTL_CHILD_MOLE_GC_BATCH_SWEEP=1
    run_case scene_cycle
    run_case delayed_bag
    for mode in 000 100 110 111 111 110 100 000; do
        export SIMCTL_CHILD_MOLE_TEST_MOBILE_GC="${mode:0:1}"
        export SIMCTL_CHILD_MOLE_BAG_GC="${mode:1:1}"
        export SIMCTL_CHILD_MOLE_GC_TIME_SLICE="${mode:2:1}"
        echo "移动端提早回收、背包提示、限时回收 $mode"
        run_case delayed_bag --ignored natural_collection 2>&1 | tee -a "$work/heap$mode"
    done
    python3 - "$work" <<'CHECK_GC'
import pathlib, re, sys
root = pathlib.Path(sys.argv[1])
def samples(mode):
    data = (root / f"heap{mode}").read_text()
    rows = re.findall(r"峰值 (\d+) 库、(\d+) 字节，结尾回收后 (\d+) 库", data)
    if len(rows) != 2 or any(n != "7" for _, _, n in rows):
        sys.exit(f"大堆样例轮数或最终库数错误 {mode}: {rows}")
    return [(int(libs), int(heap)) for libs, heap, _ in rows]
baseline, early, bag, timed = map(samples, ("000", "100", "110", "111"))
for i in range(2):
    for metric in range(2):
        if not bag[i][metric] < min(baseline[i][metric], early[i][metric]):
            sys.exit(f"大堆背包的库数或堆峰值没有下降 {baseline} / {early} / {bag}")
print(f"千轮大堆背包（峰值库数，堆字节）{baseline} → {bag}；限时组 {timed}")
CHECK_GC
    exit 0
fi
for mode in 0 1; do
    echo "场景索引优化 MOLE_SCENE_PRUNE=$mode"
    export SIMCTL_CHILD_MOLE_SCENE_PRUNE="$mode"
    run_case scene_cycle
    run_case delayed_bag --include-ignored
done
# 场景索引固定开启，仅改变背包回收提示。比较同一二进制、同一批预览的峰值。
for mode in 0 1; do
    echo "背包回收提示 MOLE_BAG_GC=$mode"
    export SIMCTL_CHILD_MOLE_BAG_GC="$mode"
    run_case delayed_bag --ignored natural_collection 2>&1 | tee "$work/peak$mode"
done
python3 - "$work" <<'CHECK'
import pathlib, re, sys
def peak(mode):
    data = (pathlib.Path(sys.argv[1]) / f"peak{mode}").read_text()
    return tuple(map(int, re.search(r"峰值 (\d+) 库、(\d+) 字节", data).groups()))
before, after = peak(0), peak(1)
if not all(b < a for a, b in zip(before, after)):
    sys.exit(f"千轮背包的库数和堆峰值未同时下降 {before} → {after}")
print(f"千轮背包峰值（库数，堆字节）{before} → {after}")
CHECK
run_case mobile_player
if [[ -n "${MOLE_DEFEND_DIR:-}" ]]; then
    run_case mobile_player --ignored official_detached
fi
for pressure in 0 1; do
    export SIMCTL_CHILD_MOLE_TEST_PRESSURE="$pressure"
    run_case popup_cache --ignored
done

# 必须是指定的断言失败，避免把启动失败或找不到样例误判为负测成功。
export SIMCTL_CHILD_MOLE_SCENE_GC=0
if run_case scene_cycle >"$work/negative" 2>&1; then
    echo "关闭子域回收后仍通过，负测失效" >&2
    exit 1
fi
if ! grep -q '次卸载后的库数和影片数' "$work/negative"; then
    cat "$work/negative" >&2
    exit 1
fi
echo "关闭子域回收后按预期触发残留断言"

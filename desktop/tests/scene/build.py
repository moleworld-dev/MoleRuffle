"""在桌面版构建后运行 python3 desktop/tests/scene/build.py 重新生成离线样例。"""
from pathlib import Path
import struct
import subprocess
import tempfile

here = Path(__file__).resolve().parent
root = here.parents[2]
jar = root.parent / "ruffle-fork/tools/asc/asc.jar"
abc = max(root.glob("target/*/build/ruffle_core-*/out/playerglobal_import.abc"),
          key=lambda file: file.stat().st_mtime)
with tempfile.TemporaryDirectory() as temp:
    for name in ("Cycle", "Scene", "ReturnMap", "PixelChurn", "RowCopy", "Detached", "DetachedChild", "DefendProbe", "NestedGoto",
                 "Map_10015", "BagViewPanel", "ReplaceViews", "DelayedBag", "Task", "PeopleManageView", "ImageLifetime", "PopupCache", "PanelFrames"):
        source = Path(temp, name + ".as")
        source.write_bytes((here / source.name).read_bytes())
        symbol_name = {
            "Task": "com.mole.app.task.Task",
            "PeopleManageView": "com.view.PeopleView.PeopleManageView",
        }.get(name, name)
        subprocess.run(["java", "-XX:ActiveProcessorCount=1", "-classpath", jar,
                        "macromedia.asc.embedding.Main", "-AS3", "-import", abc,
                        "-swf", f"{symbol_name},64,64,24", source.name], cwd=temp, check=True)
        swf = bytearray(source.with_suffix(".swf").read_bytes())
        # 将类绑定到子时间轴而非根。根自带 LoaderInfo，不能复现脱离舞台的子元件。
        if name == "DetachedChild":
            tag = struct.pack("<HHH", (76 << 6) | 18, 1, 0) + b"DetachedChild\0"
            assert swf.count(tag) == 1
            sprite = struct.pack("<HHHHH", (39 << 6) | 8, 24, 1, 1 << 6, 0)
            symbol = struct.pack("<HHH", (76 << 6) | 18, 1, 24) + b"DetachedChild\0"
            swf = swf.replace(tag, sprite + symbol)
        # 场景带两个时间轴帧。若类丢失了符号绑定，空白影片剪辑只有一帧。
        if name == "PanelFrames":
            # 真实的单帧子时间轴才有可执行的帧脚本，动态空 MovieClip 没有。
            tag = struct.pack("<HHH", (76 << 6) | 16, 1, 0) + b"PanelFrames\0"
            assert swf.count(tag) == 1
            sprite = struct.pack("<HHHHH", (39 << 6) | 8, 24, 1, 1 << 6, 0)
            symbols = struct.pack("<HHH", (76 << 6) | 30, 2, 0) + b"PanelFrames\0"
            symbols += struct.pack("<H", 24) + b"PanelCursor\0"
            swf = swf.replace(tag, sprite + symbols)
        if name in ("NestedGoto", "PanelFrames"):
            swf[3] = 10  # SWF 10 起，子时间轴跳转会重入舞台的帧脚本遍历。
        if name in ("Scene", "NestedGoto"):
            assert swf[:3] == b"FWS" and swf[-2:] == b"\x40\x00"
            frame_count = 8 + (5 + 4 * (swf[8] >> 3) + 7) // 8 + 2
            assert struct.unpack_from("<H", swf, frame_count)[0] == 1
            struct.pack_into("<H", swf, frame_count, 2)
            swf.extend(b"\x40\x00")
        swf.extend(b"\x00\x00")
        struct.pack_into("<I", swf, 4, len(swf))
        (here / (name + ".swf")).write_bytes(swf)

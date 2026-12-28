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
    for name in ("Cycle", "Scene", "ReturnMap", "PixelChurn", "RowCopy"):
        source = Path(temp, name + ".as")
        source.write_bytes((here / source.name).read_bytes())
        subprocess.run(["java", "-XX:ActiveProcessorCount=1", "-classpath", jar,
                        "macromedia.asc.embedding.Main", "-AS3", "-import", abc,
                        "-swf", f"{name},64,64,24", source.name], cwd=temp, check=True)
        swf = bytearray(source.with_suffix(".swf").read_bytes())
        # 场景带两个时间轴帧。若类丢失了符号绑定，空白影片剪辑只有一帧。
        if name == "Scene":
            assert swf[:3] == b"FWS" and swf[-2:] == b"\x40\x00"
            frame_count = 8 + (5 + 4 * (swf[8] >> 3) + 7) // 8 + 2
            assert struct.unpack_from("<H", swf, frame_count)[0] == 1
            struct.pack_into("<H", swf, frame_count, 2)
            swf.extend(b"\x40\x00")
        swf.extend(b"\x00\x00")
        struct.pack_into("<I", swf, 4, len(swf))
        (here / (name + ".swf")).write_bytes(swf)

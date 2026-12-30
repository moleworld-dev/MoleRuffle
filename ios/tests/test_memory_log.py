"""对照新旧内存日志。常驻、压缩、可复用和分配器统计不能直接相加减。"""
import subprocess
import tempfile
import unittest
from pathlib import Path


SUMMARY = Path(__file__).resolve().parents[1] / "perf-console.sh"
CACHES = (
    " | GPU 内:库位图 17(6张) 缓存位图 25 网格 11(35个) 离屏池闲置 22 "
    "复用池 3 烘焙 1 脏矩形 54 | 堆内:GC 75MB(772个对象) 影片 63个/28MB 库 57个"
)


class MemoryLog(unittest.TestCase):
    def summary(self, *rows):
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "run.log"
            log.write_text("".join(
                f"2026-12-30T13:00:{i:02d}Z [内存分类] {row}{CACHES}\n"
                for i, row in enumerate(rows)))
            return subprocess.check_output(["bash", str(SUMMARY), "--summary", str(log)], text=True)

    def test_pressure_and_heap_are_separate(self):
        output = self.summary(
            "足迹 638MB | 常驻 1052 内部 506 压缩 130 可复用 326 | GPU 未知 堆 788",
            "足迹 747MB | 常驻 1015 内部 614 压缩 130 可复用 181 | GPU 未知 堆 720")
        for name, delta in [("足迹", "+109"), ("常驻", "-37"), ("可复用", "-145"), ("堆", "-68")]:
            self.assertIn("变化 " + delta, next(t for t in output.splitlines() if t.strip().startswith(name)))
        self.assertNotIn("其余", output)
        self.assertNotIn("显存　首次 0", output)

    def test_legacy_and_mixed_input(self):
        output = self.summary(
            "足迹 635MB = GPU 0 + 堆 788 + 其余 -153",
            "足迹 723MB | 常驻 912 内部 564 压缩 142 可复用 198 | GPU 321 堆 720")
        self.assertIn("内存分类共 2 次", output)
        self.assertIn("显存　首次 321", output)
        self.assertIn("足迹　首次 635　末次 723", output)
        self.assertNotIn("其余", output)


if __name__ == "__main__":
    unittest.main()

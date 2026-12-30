"""用与客户端相同的事件顺序检查单次启动和多轮恢复。"""
import io
import runpy
import unittest
from contextlib import redirect_stdout
from pathlib import Path


check = runpy.run_path(str(Path(__file__).parents[1] / "check-scene.py"))["check"]
START = "MoleRuffle 启动 | 服务器 测试"
ACTIVE = "iOS 场景激活"
ATTACH = "iOS 窗口已挂到场景 CGRect"
WINDOW = "resumed: 窗口 1920x1080 scale=2"
PAUSE = "iOS 场景暂停"
CLEANUP = "进入后台,主动回收内存"
FRAMES = ["[perf] FPS    0 |", "[perf] FPS   30 |"]
COLD = [START, ACTIVE, ATTACH, WINDOW, *FRAMES]
RESUME = [ACTIVE, ATTACH, *FRAMES]
CYCLE = [PAUSE, CLEANUP, *RESUME]


class CheckSceneTests(unittest.TestCase):
    def verify(self, lines, cycles=2):
        with redirect_stdout(io.StringIO()):
            check((f"INFO moleruffle_desktop: {line}\n" for line in lines), cycles)

    def test_normal(self):
        self.verify(COLD + CYCLE * 3)
        self.verify(COLD, cycles=0)

    def test_duplicate_cleanup_cannot_cover_missed_cycle(self):
        with self.assertRaises(ValueError):
            self.verify(COLD + [PAUSE, CLEANUP, CLEANUP] + RESUME + [PAUSE] + RESUME)

    def test_cleanup_before_pause(self):
        with self.assertRaises(ValueError):
            self.verify(COLD + [CLEANUP, PAUSE] + RESUME + CYCLE)

    def test_cleanup_after_resume(self):
        with self.assertRaises(ValueError):
            self.verify(COLD + [PAUSE] + RESUME + [CLEANUP] + CYCLE)

    def test_window_first_created_after_resume(self):
        with self.assertRaises(ValueError):
            self.verify([START, ACTIVE, ATTACH, *FRAMES, PAUSE, CLEANUP,
                         ACTIVE, ATTACH, WINDOW, *FRAMES] + CYCLE)

    def test_restart_and_missing_events(self):
        for lines in (COLD + CYCLE, COLD + CYCLE + COLD, COLD + CYCLE * 2 + [WINDOW],
                      COLD + CYCLE * 2 + [PAUSE, CLEANUP],
                      COLD + [PAUSE, CLEANUP, ACTIVE, *FRAMES] + CYCLE):
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                self.verify(lines)

    def test_frames_in_background_or_only_first_sample_positive(self):
        for lines in (COLD + [PAUSE, CLEANUP, *FRAMES] + RESUME + CYCLE,
                      COLD + [PAUSE, CLEANUP, ACTIVE, ATTACH, *reversed(FRAMES)] + CYCLE):
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                self.verify(lines)


if __name__ == "__main__":
    unittest.main()

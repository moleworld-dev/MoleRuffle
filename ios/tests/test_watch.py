"""仅启动隔离的本地测试进程，验证长停顿采样时机和后台误报。"""
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]


class WatchTest(unittest.TestCase):
    def test_live_stack(self):
        with tempfile.TemporaryDirectory() as tmp:
            binary = Path(tmp) / "probe"
            subprocess.run(["xcrun", "clang", "-O1", "-g", "-fobjc-arc", "-framework",
                            "Foundation", "-framework", "CoreFoundation", "-I", "desktop/src",
                            "ios/tests/watch.m", "-o", binary], cwd=ROOT, check=True)
            for flag in ["0", "1"]:
                with subprocess.Popen([binary], env={**os.environ, "MOLE_SIM_WATCH": flag},
                                      text=True, stdout=subprocess.PIPE) as child:
                    trigger = Path(child.stdout.readline().strip()) / f"mole-watch-{child.pid}"
                    start = time.monotonic()
                    times = []
                    pending = False
                    while child.poll() is None:
                        if time.monotonic() - start > 8:
                            child.terminate()
                            self.fail("测试程序未按时退出")
                        if trigger.exists():
                            if not pending:
                                times.append(time.monotonic() - start)
                                pending = True
                                out = Path(tmp) / f"stack-{flag}"
                                subprocess.run(["sample", str(child.pid), "1", "5", "-file", out],
                                               check=True, stdout=subprocess.DEVNULL,
                                               stderr=subprocess.DEVNULL)
                        else:
                            pending = False
                        time.sleep(0.01)
                    self.assertEqual(child.returncode, 0)
                    self.assertFalse(trigger.exists())
                    if flag == "0":
                        self.assertEqual(times, [])
                    else:
                        self.assertEqual(len(times), 1)
                        self.assertGreater(times[0], 0.86)
                        self.assertIn("model_long_task", out.read_text())
                        print(f"主线程长任务期间成功取样，测试进程启动后 {times[0]:.3f} 秒触发")


if __name__ == "__main__":
    unittest.main()

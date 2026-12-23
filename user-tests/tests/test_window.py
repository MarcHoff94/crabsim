"""Operates an xterm on a screen of its own through window.py, as a simulated user would.

    python3 -m unittest discover user-tests/tests

Needs Xvfb, xterm, xdotool, ImageMagick and Pillow.
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import window as tool  # noqa: E402

REVIEW = {part: "x" for part in tool.REVIEW}
HURDLE = {"wanted": "a", "did": "b", "expected": "c", "happened": "d", "weight": "annoyed me"}


class OnAScreen(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        os.environ["DISPLAY"] = ":87"
        cls.folder = tempfile.TemporaryDirectory()
        cls.got = Path(cls.folder.name) / "got"
        cls.got.touch()
        cls.screen = subprocess.Popen(["Xvfb", ":87", "-screen", "0", "800x600x24"],
                                      stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(1.5)
        cls.xterm = subprocess.Popen(
            ["xterm", "-T", "a test window", "-geometry", "80x24+0+0", "-e",
             sys.executable, str(HERE / "typed.py"), str(cls.got)],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(2)

    @classmethod
    def tearDownClass(cls):
        cls.xterm.terminate()
        cls.screen.terminate()
        cls.xterm.wait()
        cls.screen.wait()
        cls.folder.cleanup()

    def setUp(self):
        self.got.write_bytes(b"")
        self.home = tempfile.TemporaryDirectory()
        self.addCleanup(self.home.cleanup)
        home = Path(self.home.name)
        self.run_ = tool.Run(tool.Window("a test window"), home / "desk", home / "record")
        self.number = 0

    def do(self, action):
        self.number += 1
        self.run_.do(self.number, action if isinstance(action, str) else json.dumps(action))
        lines = (self.run_.record / "run.jsonl").read_text().splitlines()
        return json.loads(lines[-1])

    def test_a_click_lands_where_it_was_sent(self):
        self.do({"click": [303, 203]})
        self.do({"right_click": [303, 203]})
        presses = re.findall(rb"\x1b\[<(\d+);(\d+);(\d+)M", self.got.read_bytes())
        self.assertEqual([button for button, _, _ in presses], [b"0", b"2"])
        # xterm's cells are 6 by 13 pixels, counted from 1, after a border of 2.
        self.assertEqual(presses[0][1:], (b"51", b"16"))

    def test_a_double_click_presses_twice_and_a_drag_lets_go_elsewhere(self):
        self.do({"double_click": [100, 100]})
        self.assertEqual(len(re.findall(rb"\x1b\[<0;\d+;\d+M", self.got.read_bytes())), 2)
        self.got.write_bytes(b"")
        self.do({"drag": [100, 100, 400, 100]})
        got = self.got.read_bytes()
        down = re.search(rb"\x1b\[<0;(\d+);\d+M", got)
        up = re.search(rb"\x1b\[<0;(\d+);\d+m", got)
        self.assertGreater(int(up[1]), int(down[1]) + 40)

    def test_scrolling_down_and_up(self):
        self.do({"scroll": [100, 100, 3]})
        self.do({"scroll": [100, 100, -2]})
        got = self.got.read_bytes()
        self.assertEqual(len(re.findall(rb"\x1b\[<65;", got)), 3)
        self.assertEqual(len(re.findall(rb"\x1b\[<64;", got)), 2)

    def test_text_arrives_whole_and_a_held_key_is_held(self):
        self.do({"type": "8:00:00 Mill 1, 50s?"})
        self.do({"press": "ctrl+a"})
        self.do({"press": "enter"})
        self.assertEqual(self.got.read_bytes(), b"8:00:00 Mill 1, 50s?\x01\r")

    def test_a_line_break_in_a_text_is_the_enter_key(self):
        self.do({"type": "one\ntwo\n"})
        self.assertEqual(self.got.read_bytes(), b"one\rtwo\r")

    def test_what_cannot_be_done_is_refused_and_not_counted(self):
        for wrong in ["{", "[]", {"click": [1, 2], "look": True}, {"read": "a file"},
                      {"click": [900, 10]}, {"drag": [10, 10, 10, 900]}, {"click": "there"},
                      {"wait": 60}, {"press": "nokey"}, {"press": "win+a"}, {"type": ""},
                      {"scroll": [10, 10, 0]}, {"hurdle": {"wanted": "a"}},
                      {"hurdle": {**HURDLE, "weight": "terrible"}},
                      {"finish": {"answer": "5", "sure": "yes", "review": {}}}]:
            entry = self.do(wrong)
            self.assertIn("refused", entry, wrong)
            self.assertEqual(entry["actions"], 0, wrong)
        self.assertFalse(self.run_.over)

    def test_the_limits(self):
        self.run_.since_progress = tool.ASK_AFTER - 1
        self.do({"look": True})
        self.assertIn("real person", " ".join(self.run_.words("")))
        self.do({"progress": "the line is built"})
        self.assertEqual(self.run_.since_progress, 0)
        self.run_.since_progress = tool.STOP_AFTER
        self.assertIn("refused", self.do({"look": True}))
        self.do({"progress": "trying to go on"})
        self.assertIn("refused", self.do({"look": True}))
        self.assertNotIn("refused", self.do({"hurdle": HURDLE}))
        self.assertNotIn("refused", self.do({"give_up": {"why": "stuck", "review": REVIEW}}))
        self.assertTrue(self.run_.over)
        self.run_.since_progress, self.run_.actions = 0, tool.LIMIT
        self.assertIn("refused", self.do({"look": True}))

    def test_a_hurdle_keeps_the_picture_the_user_was_looking_at(self):
        self.do({"look": True})
        self.assertEqual(self.do({"hurdle": {**HURDLE, "box": [1, 2, 30, 40]}})["picture"], 1)

    def test_the_user_sees_the_window_with_a_strip_under_it(self):
        self.do({"look": True})
        with Image.open(self.run_.desk / "seen" / "1.png") as seen:
            self.assertEqual(seen.width, 800)
            self.assertGreater(seen.height, 600)
        with Image.open(self.run_.record / "pictures" / "1.png") as bare:
            self.assertEqual(bare.size, (800, 600))

    def test_a_window_that_is_gone_is_said_so(self):
        self.run_.window = tool.Window("no such window")
        self.assertIn("gone", self.do({"look": True})["refused"])

    def test_it_follows_the_files_as_they_come(self):
        home = Path(self.home.name)
        following = subprocess.Popen(
            [sys.executable, str(HERE.parent / "window.py"), str(home / "a"), str(home / "b"),
             "--title", "a test window"])
        self.addCleanup(following.kill)
        time.sleep(1)
        end = {"finish": {"answer": "5", "sure": "yes", "review": REVIEW}}
        for number, action in enumerate([{"look": True}, end], 1):
            (home / "a" / "do" / f"{number}.json").write_text(json.dumps(action))
            seen = home / "a" / "seen" / f"{number}.png"
            for _ in range(100):
                if seen.exists():
                    break
                time.sleep(0.05)
            self.assertTrue(seen.exists())
        self.assertEqual(following.wait(timeout=5), 0)


if __name__ == "__main__":
    unittest.main()

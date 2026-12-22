"""Makes a page from a small run written here, with one plain picture.

    python3 -m unittest discover user-tests/tests
"""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
REVIEW = {part: f"about {part}" for part in
          ("first_impression", "good", "confusing_or_ugly", "missing", "would_use_again")}


def hurdle(number, weight, **more):
    value = {"wanted": "w", "did": "d", "expected": "e", "happened": f"<b>{weight}</b>", "weight": weight, **more}
    return {"number": number, "time": 60.0 * number, "action": "hurdle", "value": value, "picture": 1, "actions": 1}


class Report(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)
        self.record, self.task = self.home / "record", self.home / "1-a-task"
        (self.record / "pictures").mkdir(parents=True)
        self.task.mkdir()
        Image.new("RGB", (400, 300), "white").save(self.record / "pictures" / "1.png")
        (self.task / "task.md").write_text("character: engineer\n---\n**Goal**\n\nBuild it.\n")
        (self.task / "answer.md").write_text("shortest way: 12\n")
        self.entries = [
            {"number": 1, "time": 0.0, "action": "look", "value": True, "actions": 1},
            hurdle(2, "annoyed me"),
            {"number": 3, "time": 1.0, "action": "hurdle", "value": {}, "refused": "no", "actions": 1},
            hurdle(4, "stopped me", box=[-10, 20, 5000, 40]),
            {"number": 5, "time": 300.0, "action": "finish", "actions": 40,
             "value": {"answer": "480", "sure": "very", "review": REVIEW}}]
        self.checked = {"commit": "abc", "cost": "cheap", "went": "Well.",
                        "answer": {"right": False, "words": "It is 522."},
                        "hurdles": {"2": {"verdict": "not checked"},
                                    "4": {"verdict": "confirmed", "words": "Same for me."}}}

    def report(self):
        (self.record / "run.jsonl").write_text("".join(json.dumps(entry) + "\n" for entry in self.entries))
        (self.record / "checked.json").write_text(json.dumps(self.checked))
        return subprocess.run([sys.executable, str(HERE.parent / "report.py"), str(self.record), str(self.task),
                               str(self.home / "out")], capture_output=True, text=True)

    def test_the_page_puts_the_worst_first_and_keeps_the_words(self):
        done = self.report()
        self.assertEqual(done.returncode, 0, done.stderr)
        page = (self.home / "out" / "index.html").read_text()
        self.assertLess(page.index('id="hurdle-1"><h2>1. &lt;b&gt;stopped me'), page.index('id="hurdle-2"'))
        self.assertIn("40, where the shortest way takes 12", page)
        self.assertIn("<dd>wrong</dd>", page)
        self.assertIn("Confirmed.</b> Same for me.", page)
        self.assertNotIn("<b>stopped me</b></h2>", page)
        self.assertEqual([file["as"] for file in json.loads(done.stdout)],
                         ["index.html", "hurdle-4.png", "hurdle-2.png"])

    def test_a_hurdle_without_a_verdict_is_refused(self):
        del self.checked["hurdles"]["2"]
        self.assertIn("hurdle 2 needs a verdict", self.report().stderr)

    def test_a_run_that_has_not_ended_is_refused(self):
        del self.entries[-1]
        self.assertIn("hasn't ended", self.report().stderr)

    def test_giving_up_is_an_outcome(self):
        self.entries[-1].update(action="give_up", value={"why": "lost", "review": REVIEW})
        self.assertEqual(self.report().returncode, 0)
        self.assertIn("<dd>gave up</dd>", (self.home / "out" / "index.html").read_text())


if __name__ == "__main__":
    unittest.main()

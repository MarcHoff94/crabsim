#!/usr/bin/env python3
"""Operates a window for a simulated user, who has only files to act and see with (ADR 0042).

    python3 window.py DESK RECORD [--title crabsim]

The user writes one action as DESK/do/1.json, then 2.json and so on, and reads the picture after it
as DESK/seen/1.png. A strip under the picture says what crabsim's test wants them to know: how many
actions are used, or what was wrong with the file. RECORD keeps every action in run.jsonl, with
the bare pictures, and is for the thread that leads the test. simulated-user.md, the agent's
definition, describes the actions to the user.

Needs an X display in DISPLAY, xdotool, ImageMagick's import, and Pillow.
"""

import argparse
import json
import subprocess
import sys
import textwrap
import time
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

LIMIT = 150
# Actions without progress after which the user is asked whether a person would go on, and after
# which they can only take notes and end.
ASK_AFTER = 25
STOP_AFTER = 30

WEIGHTS = ("stopped me", "slowed me down", "annoyed me")
HURDLE = ("wanted", "did", "expected", "happened", "weight")
HURDLE_MORE = ("would_have_helped", "kind", "box")
REVIEW = ("first_impression", "good", "confusing_or_ugly", "missing", "would_use_again")
KEYS = {
    "enter": "Return", "return": "Return", "esc": "Escape", "escape": "Escape", "tab": "Tab",
    "space": "space", "backspace": "BackSpace", "delete": "Delete", "home": "Home", "end": "End",
    "up": "Up", "down": "Down", "left": "Left", "right": "Right", "pageup": "Prior",
    "pagedown": "Next", "?": "question", ":": "colon", "/": "slash", "+": "plus", "-": "minus",
}
MODIFIERS = {"ctrl": "ctrl", "control": "ctrl", "shift": "shift", "alt": "alt"}


class Refused(Exception):
    """An action that can't be done as written. Its text goes to the user."""


def xdotool(*words):
    done = subprocess.run(["xdotool", *map(str, words)], capture_output=True, text=True)
    return done.stdout.strip(), done.stderr.strip()


def numbers(value, names):
    count = len(names.split(", "))
    if not (isinstance(value, list) and len(value) == count
            and all(isinstance(n, (int, float)) and not isinstance(n, bool) for n in value)):
        raise Refused(f"This action takes [{names}], in the picture's pixels.")
    return [round(n) for n in value]


def texts(value, needed, more=()):
    if not isinstance(value, dict):
        raise Refused("This note takes " + ", ".join(needed) + ".")
    missing = [name for name in needed if not str(value.get(name) or "").strip()]
    if missing:
        raise Refused("Not saved. Still missing: " + ", ".join(missing) + ".")
    unknown = [name for name in value if name not in needed and name not in more]
    if unknown:
        raise Refused("Not saved. I don't know " + ", ".join(unknown) + ".")
    return value


class Window:
    """The mouse, the keyboard and the picture of an X display."""

    def __init__(self, title):
        self.title = title

    def focus(self):
        found, _ = xdotool("search", "--name", self.title)
        if not found:
            return False
        xdotool("windowfocus", found.split()[0])
        return True

    def picture(self, path):
        subprocess.run(["import", "-window", "root", str(path)], check=True, capture_output=True)

    def size(self):
        width, height = xdotool("getdisplaygeometry")[0].split()
        return int(width), int(height)

    def go_to(self, x, y):
        width, height = self.size()
        if not (0 <= x < width and 0 <= y < height):
            raise Refused(f"[{x}, {y}] is outside the picture, which is {width} by {height}.")
        # The pointer arrives in two moves and rests before anything is pressed: egui misses a
        # click on a place that the pointer hasn't been over first.
        xdotool("mousemove", max(x - 3, 0), y)
        time.sleep(0.1)
        xdotool("mousemove", x, y)
        time.sleep(0.15)

    def click(self, x, y, button=1, times=1):
        self.go_to(x, y)
        xdotool("click", "--repeat", times, "--delay", 90, button)

    def drag(self, x, y, to_x, to_y):
        width, height = self.size()
        if not (0 <= to_x < width and 0 <= to_y < height):
            raise Refused(f"[{to_x}, {to_y}] is outside the picture, which is {width} by {height}.")
        self.go_to(x, y)
        xdotool("mousedown", 1)
        time.sleep(0.1)
        for step in range(1, 11):
            xdotool("mousemove", x + (to_x - x) * step // 10, y + (to_y - y) * step // 10)
            time.sleep(0.04)
        time.sleep(0.15)
        xdotool("mouseup", 1)

    def scroll(self, x, y, notches):
        if notches == 0 or abs(notches) > 20:
            raise Refused("Scroll by 1 to 20 notches, below 0 for up.")
        self.go_to(x, y)
        xdotool("click", "--repeat", abs(notches), "--delay", 60, 5 if notches > 0 else 4)

    def type(self, text):
        # A line break is pressed as Enter: typed, it arrives as a key the window doesn't know.
        for at, line in enumerate(text.split("\n")):
            if at > 0:
                xdotool("key", "Return")
                time.sleep(0.05)
            if line:
                xdotool("type", "--delay", 40, "--", line)

    def press(self, keys):
        *held, key = keys.split("+") if len(keys) > 1 and not keys.endswith("+") else [keys]
        unknown = [name for name in held if name.strip().lower() not in MODIFIERS]
        if unknown:
            raise Refused(f"I can hold ctrl, shift and alt, not {', '.join(unknown)}.")
        held = [MODIFIERS[name.strip().lower()] for name in held]
        key = key.strip() if len(key) > 1 else key
        # The modifier is down well before the key and up well after it: pressed as one, the
        # window can miss it, and Ctrl+A types an "a".
        for name in held:
            xdotool("keydown", name)
        time.sleep(0.12)
        _, wrong = xdotool("key", KEYS.get(key.lower(), key))
        time.sleep(0.12)
        for name in reversed(held):
            xdotool("keyup", name)
        if "No such key name" in wrong:
            raise Refused(f'There is no key called "{key}".')


class Run:
    """One simulated user's run: what they may still do, and the record of what they did."""

    def __init__(self, window, desk, record):
        self.window = window
        self.desk, self.record = Path(desk), Path(record)
        for folder in (self.desk / "do", self.desk / "seen", self.record / "pictures"):
            folder.mkdir(parents=True, exist_ok=True)
        self.actions = 0
        self.since_progress = 0
        self.over = False
        self.last = None

    def stopped(self):
        return self.actions >= LIMIT or self.since_progress >= STOP_AFTER

    def act(self, kind, value):
        """Does one action on the window."""
        window = self.window
        if kind == "look":
            return
        if kind == "wait":
            if not isinstance(value, (int, float)) or isinstance(value, bool) or not 0 < value <= 10:
                raise Refused("Wait 1 to 10 seconds.")
            time.sleep(value)
        elif kind in ("click", "double_click", "right_click"):
            x, y = numbers(value, "x, y")
            window.click(x, y, 3 if kind == "right_click" else 1, 2 if kind == "double_click" else 1)
        elif kind == "hover":
            window.go_to(*numbers(value, "x, y"))
            time.sleep(0.8)
        elif kind == "drag":
            window.drag(*numbers(value, "from x, from y, to x, to y"))
        elif kind == "scroll":
            window.scroll(*numbers(value, "x, y, notches"))
        elif not isinstance(value, str) or not value:
            raise Refused(f'"{kind}" takes a text.')
        elif kind == "type":
            window.type(value)
        else:
            window.press(value)

    def note(self, kind, value):
        """Keeps one note. Answers what to tell the user."""
        if kind == "progress":
            if not isinstance(value, str) or not value.strip():
                raise Refused("Say in a few words what part of the task is done.")
            if not self.stopped():
                self.since_progress = 0
            return "Noted."
        if kind == "hurdle":
            texts(value, HURDLE, HURDLE_MORE)
            if value["weight"] not in WEIGHTS:
                raise Refused("Not saved. The weight is one of: " + ", ".join(WEIGHTS) + ".")
            if "box" in value:
                numbers(value["box"], "left, top, width, height")
            return "The hurdle is noted, with the picture as it was before this note."
        texts(value, ("answer", "sure", "review") if kind == "finish" else ("why", "review"))
        texts(value["review"], REVIEW)
        self.over = True
        return "Saved. You are done. Thank you."

    def do(self, number, text):
        """Carries out the user's file and shows them the window after it."""
        entry = {"number": number, "time": round(time.time(), 1)}
        shot = self.record / "pictures" / f"{number}.png"
        open_before = self.window.focus()
        said = ""
        try:
            try:
                asked = json.loads(text)
            except ValueError as wrong:
                entry["text"] = text
                raise Refused(f"That file isn't JSON: {wrong}") from None
            if not isinstance(asked, dict) or len(asked) != 1:
                entry["text"] = text
                raise Refused("One action per file, such as {\"click\": [400, 300]}.")
            (kind, value), = asked.items()
            entry.update(action=kind, value=value)
            if kind in ("progress", "hurdle", "finish", "give_up"):
                if kind == "hurdle":
                    entry["picture"] = self.last
                said = self.note(kind, value)
            elif kind not in ("look", "wait", "click", "double_click", "right_click", "hover",
                              "drag", "scroll", "type", "press"):
                raise Refused(f'There is no action called "{kind}".')
            elif self.stopped():
                raise Refused("You can't act any more. Note hurdles if any are left, then "
                              "finish or give_up.")
            elif not open_before:
                raise Refused("The program's window is gone. Note it as a hurdle, then give_up.")
            else:
                self.act(kind, value)
                self.actions += 1
                self.since_progress += 1
                time.sleep(0.6)
        except Refused as refusal:
            said = str(refusal)
            entry["refused"] = said
        self.window.picture(shot)
        self.last = number
        entry.update(actions=self.actions, since_progress=self.since_progress)
        with open(self.record / "run.jsonl", "a", encoding="utf-8") as record:
            record.write(json.dumps(entry, ensure_ascii=False) + "\n")
        self.show(shot, number, self.words(said))

    def words(self, said):
        lines = [said] if said else []
        if not self.over:
            left = f"Action {self.actions} of {LIMIT}, {self.since_progress} since your last progress note."
            if self.stopped():
                left += " That was the last one: note what is left, then finish or give_up."
            elif self.since_progress >= ASK_AFTER:
                left += " Would a real person still go on here? If not, give_up."
            lines.append(left)
        return lines

    def show(self, shot, number, lines):
        """Writes the picture for the user, with the strip of words under it."""
        with Image.open(shot) as bare:
            bare = bare.convert("RGB")
        font = ImageFont.load_default(size=20)
        wrapped = [part for line in lines for part in textwrap.wrap(line, bare.width // 11)]
        strip = 12 + 28 * len(wrapped)
        seen = Image.new("RGB", (bare.width, bare.height + strip), (245, 245, 240))
        seen.paste(bare, (0, 0))
        draw = ImageDraw.Draw(seen)
        for row, line in enumerate(wrapped):
            draw.text((10, bare.height + 6 + 28 * row), line, fill=(20, 20, 20), font=font)
        # Named only once it is whole, so the user never reads half a picture.
        half = self.desk / "seen" / f".{number}.png"
        seen.save(half)
        half.rename(self.desk / "seen" / f"{number}.png")

    def follow(self):
        """Carries out 1.json, 2.json and so on, as the user writes them, until they end."""
        number = 1
        while not self.over:
            path = self.desk / "do" / f"{number}.json"
            if not path.exists():
                time.sleep(0.05)
                continue
            text = path.read_text(encoding="utf-8")
            time.sleep(0.05)
            if not text.strip() or text != path.read_text(encoding="utf-8"):
                continue  # still being written
            self.do(number, text)
            number += 1


def main():
    words = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    words.add_argument("desk")
    words.add_argument("record")
    words.add_argument("--title", default="crabsim", help="part of the window's title")
    given = words.parse_args()
    Run(Window(given.title), given.desk, given.record).follow()


if __name__ == "__main__":
    sys.exit(main())

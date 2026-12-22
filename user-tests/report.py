#!/usr/bin/env python3
"""Makes the page about one simulated user's run (ADR 0042).

    python3 report.py RECORD TASK OUT_FOLDER

RECORD is what window.py kept of the run, with a checked.json that the thread leading the test
writes after repeating the hurdles:

    {"commit": "1ea1d59", "cost": "14 minutes, about 210,000 tokens",
     "answer": {"right": false, "words": "522 is right, they said 480."},
     "went": "How the run went, in a few sentences.",
     "hurdles": {"17": {"verdict": "confirmed", "words": "What happened when I repeated it."}}}

A hurdle is named by its number in run.jsonl. A verdict is "confirmed", "couldn't be repeated" or
"not checked". TASK is the task's folder, with task.md and answer.md. The user's own words stay as
they wrote them. Needs Pillow.
"""

import html
import json
import re
import sys
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / ".claude/skills/show-example"))
from show import SHOWN_WIDTH, STYLE, marked  # noqa: E402

WEIGHTS = ("stopped me", "slowed me down", "annoyed me")
VERDICTS = ("confirmed", "couldn't be repeated", "not checked")
REVIEW = (("first_impression", "First impression"), ("good", "What was good"),
          ("confusing_or_ugly", "What was confusing or ugly"), ("missing", "What was missing"),
          ("would_use_again", "Would they use crabsim again?"))
PARTS = (("wanted", "Wanted"), ("did", "Did"), ("expected", "Expected"), ("happened", "Happened"),
         ("would_have_helped", "Would have helped"))

MORE_STYLE = """
.facts{display:grid;grid-template-columns:max-content minmax(0,1fr);gap:6px 20px;margin:16px 0 0;max-width:74ch}
.facts dt{color:var(--soft)}.facts dd{margin:0;white-space:pre-line}
.tags{color:var(--soft);margin:0 0 12px}.tags b{color:var(--ink)}
.checked{background:var(--ask);border-radius:10px;padding:12px 16px;margin:16px 0 0;max-width:74ch}
"""


def fail(message):
    sys.exit(f"report.py: {message}")


def said(text):
    return html.escape(str(text).strip())


def facts(pairs):
    rows = "".join(f"<dt>{name}</dt><dd>{said(value)}</dd>" for name, value in pairs if str(value or "").strip())
    return f'<dl class="facts">{rows}</dl>'


def read(record):
    entries = [json.loads(line) for line in (record / "run.jsonl").read_text(encoding="utf-8").splitlines()]
    done = [entry for entry in entries if "refused" not in entry]
    hurdles = [entry for entry in done if entry["action"] == "hurdle"]
    ends = [entry for entry in done if entry["action"] in ("finish", "give_up")]
    if not ends:
        fail("the run hasn't ended: it has no finish and no give_up")
    return entries, hurdles, ends[-1]


def picture_of(record, hurdle, out):
    """The picture the user was looking at, with their box marked if they gave a usable one."""
    source = record / "pictures" / f"{hurdle.get('picture')}.png"
    if not source.exists():
        return None
    with Image.open(source) as image:
        image = image.convert("RGB")
    left, top, width, height = hurdle["value"].get("box") or (0, 0, 0, 0)
    box = (max(left, 0), max(top, 0), min(left + width, image.width), min(top + height, image.height))
    if box[2] - box[0] > 1 and box[3] - box[1] > 1:
        image = marked(image, [("!", box)], SHOWN_WIDTH)
    name = f"hurdle-{hurdle['number']}.png"
    image.save(out / name)
    return name, image.size


def main():
    if len(sys.argv) != 4:
        fail("usage: report.py RECORD TASK OUT_FOLDER")
    record, task, out = map(Path, sys.argv[1:])
    entries, hurdles, end = read(record)
    if not (record / "checked.json").exists():
        fail(f"{record}/checked.json is missing: write down what you checked first")
    checked = json.loads((record / "checked.json").read_text(encoding="utf-8"))
    for name in ("commit", "cost", "answer", "went", "hurdles"):
        if name not in checked:
            fail(f'checked.json needs "{name}"')
    verdicts = checked["hurdles"]
    for hurdle in hurdles:
        verdict = verdicts.get(str(hurdle["number"]), {}).get("verdict")
        if verdict not in VERDICTS:
            fail(f"hurdle {hurdle['number']} needs a verdict, one of: {', '.join(VERDICTS)}")
    strangers = set(verdicts) - {str(hurdle["number"]) for hurdle in hurdles}
    if strangers:
        fail(f"checked.json has verdicts on hurdles the run doesn't have: {', '.join(sorted(strangers))}")

    out.mkdir(parents=True, exist_ok=True)
    head, goal = (task / "task.md").read_text(encoding="utf-8").split("\n---\n", 1)
    character = re.search(r"^character: *(\w+)", head, re.M)[1]
    shortest = re.search(r"^shortest way: *(\d+)", (task / "answer.md").read_text(encoding="utf-8"), re.M)[1]
    title = f"User test {task.name.replace('-', ' ')}, {character}"
    gave_up = end["action"] == "give_up"
    minutes = max(1, round((end["time"] - entries[0]["time"]) / 60))

    hurdles.sort(key=lambda hurdle: (WEIGHTS.index(hurdle["value"]["weight"]),
                                     VERDICTS.index(verdicts[str(hurdle["number"])]["verdict"]) == 1))
    files, sections = ["index.html"], []
    for at, hurdle in enumerate(hurdles, 1):
        value, check = hurdle["value"], verdicts[str(hurdle["number"])]
        tags = [f"<b>{said(value['weight'])}</b>", *([said(value["kind"])] if value.get("kind") else []),
                f"action {hurdle['actions']}"]
        body = [f'<section id="hurdle-{at}"><h2>{at}. {said(value["happened"])}</h2>',
                f'<p class="tags">{" · ".join(tags)}</p>',
                facts([(name, value.get(part)) for part, name in PARTS if part != "happened"])]
        picture = picture_of(record, hurdle, out)
        if picture:
            name, (width, height) = picture
            files.append(name)
            body.append(f'<figure><img loading="lazy" src="{name}" width="{width}" height="{height}" '
                        f'alt="The window at that moment"></figure>')
        words = f" {said(check['words'])}" if check.get("words") else ""
        body.append(f'<p class="checked"><b>{said(check["verdict"]).capitalize()}.</b>{words}</p></section>')
        sections.append("\n".join(body))

    right = "gave up" if gave_up else "right" if checked["answer"]["right"] else "wrong"
    counted = ", ".join(f"{sum(h['value']['weight'] == weight for h in hurdles)} “{weight}”" for weight in WEIGHTS)
    listed = "".join(f'<li><a href="#hurdle-{at}">{said(h["value"]["happened"])}</a> '
                     f'({said(h["value"]["weight"])}, {said(verdicts[str(h["number"])]["verdict"])})</li>'
                     for at, h in enumerate(hurdles, 1))
    answer = end["value"]["why"] if gave_up else f"{end['value']['answer']}\nHow sure: {end['value']['sure']}"
    review = facts([(name, end["value"]["review"].get(part)) for part, name in REVIEW])
    (out / "index.html").write_text(f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>{said(title)}</title>
<meta name="claude:search" content="{html.escape(title, quote=True)}. What a simulated first-time user of crabsim met on the way, with pictures, and their review.">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>{STYLE}{MORE_STYLE}</style></head><body>
<h1>{said(title)}</h1>
<p>A simulated user who had never seen crabsim tried this through its window alone. The hurdles and the review are in their words. What was checked afterwards is in the tinted boxes.</p>
{facts([("Outcome", right), ("Checked", checked["answer"]["words"]),
        ("Their answer" if not gave_up else "Why they gave up", answer),
        ("Actions", f"{end['actions']}, where the shortest way takes {shortest}"),
        ("Time and cost", f"{minutes} min in the window. {checked['cost']}"),
        ("Hurdles", counted), ("crabsim at", checked["commit"])])}
<section><h2>How it went</h2><p>{said(checked["went"])}</p>
<details><summary>The task they were given</summary><p style="white-space:pre-line">{said(goal.replace("**", ""))}</p></details></section>
<section><h2>Their review</h2>{review}</section>
<section><h2>Hurdles, the worst first</h2>{f"<ol>{listed}</ol>" if listed else "<p>None noted.</p>"}</section>
{chr(10).join(sections)}
</body></html>
""", encoding="utf-8")
    print(json.dumps([{"as": name, "path": str((out / name).resolve())} for name in files], indent=1))


if __name__ == "__main__":
    main()

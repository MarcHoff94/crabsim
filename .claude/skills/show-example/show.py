#!/usr/bin/env python3
"""Mark screenshots of crabsim's window and lay them out beside the text about them.

    python3 show.py example.json OUT_FOLDER

Writes one marked picture per entry in "pictures", and a page, index.html, that puts each picture
under its own text. SKILL.md, beside this file, describes example.json. Needs Pillow.
"""

import html
import json
import re
import string
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont, ImageStat

# Magenta: no state in crabsim has this colour, so a mark is never taken for part of the window.
MARK = (255, 45, 170)
# The width in points a picture usually gets on the page, which the marks are sized for.
SHOWN_WIDTH = 760


def fail(message):
    sys.exit(f"show.py: {message}")


def text_of(entry, key, where):
    value = entry.get(key)
    if not isinstance(value, str) or not value.strip():
        fail(f'{where} needs "{key}", a text')
    return value.strip()


def box_of(value, where):
    if not (isinstance(value, list) and len(value) == 4 and all(isinstance(n, (int, float)) for n in value)):
        fail(f"{where} must be [left, top, width, height] in the screenshot's own pixels")
    left, top, width, height = value
    if width <= 0 or height <= 0:
        fail(f"{where} has no size")
    return left, top, left + width, top + height


def inside(inner, outer):
    return inner[0] >= outer[0] and inner[1] >= outer[1] and inner[2] <= outer[2] and inner[3] <= outer[3]


def overlap(a, b):
    return max(0, min(a[2], b[2]) - max(a[0], b[0])) * max(0, min(a[3], b[3]) - max(a[1], b[1]))


def badge_place(image, box, radius, taken):
    """Where a box's letter goes: beside the box, off the other marks, over the emptiest spot."""
    left, top, right, bottom = box
    middle_x, middle_y = (left + right) / 2, (top + bottom) / 2
    away = radius + 3
    best = None
    for x, y in [
        (left - away, top), (right + away, top), (left - away, middle_y), (right + away, middle_y),
        (left, top - away), (right, top - away), (middle_x, top - away),
        (left, bottom + away), (right, bottom + away), (middle_x, bottom + away),
        (left, top), (right, top), (left, bottom), (right, bottom),
    ]:
        x = min(max(x, radius + 1), image.width - radius - 1)
        y = min(max(y, radius + 1), image.height - radius - 1)
        spot = (x - radius, y - radius, x + radius, y + radius)
        busy = ImageStat.Stat(image.crop(tuple(round(edge) for edge in spot)).convert("L")).stddev[0]
        cost = busy + 1000 * sum(overlap(spot, other) for other in taken) + 2 * overlap(spot, box)
        if best is None or cost < best[0]:
            best = (cost, spot)
    return best[1]


def marked(image, marks, width_shown):
    """A copy of the image with each mark's box and letter drawn on it."""
    unit = max(1.0, image.width / width_shown)
    radius, line = round(13 * unit), max(2, round(2.5 * unit))
    font = ImageFont.load_default(round(17 * unit))
    out = image.copy()
    draw = ImageDraw.Draw(out)
    for _, box in marks:
        draw.rounded_rectangle([edge + grow for edge, grow in zip(box, (-line - 1, -line - 1, line + 1, line + 1))],
                               radius=5 * unit, outline="white", width=line + 2)
        draw.rounded_rectangle([edge + grow for edge, grow in zip(box, (-line, -line, line, line))],
                               radius=4 * unit, outline=MARK, width=line)
    taken = [box for _, box in marks]
    for letter, box in marks:
        spot = badge_place(image, box, radius, [other for other in taken if other is not box])
        taken.append(spot)
        draw.ellipse(spot, fill=MARK, outline="white", width=max(1, round(1.5 * unit)))
        draw.text(((spot[0] + spot[2]) / 2, (spot[1] + spot[3]) / 2), letter, fill="white", font=font, anchor="mm",
                  stroke_width=max(1, round(0.4 * unit)), stroke_fill="white")
    return out


def rich(text, letters, where):
    """Escaped text, with {name} as that mark's letter, `code` and [words](https://...)."""
    out = html.escape(text, quote=True)
    for name in re.findall(r"\{([\w-]+)\}", out):
        if name not in letters:
            fail(f"{where} names the mark {{{name}}}, which no picture has")
    out = re.sub(r"`([^`]+)`", r"<code>\1</code>", out)
    out = re.sub(r"\[([^\]]+)\]\((https://[^)\s]+)\)", r'<a href="\2">\1</a>', out)
    return re.sub(r"\{([\w-]+)\}", lambda found: f'<b class="mark">{letters[found[1]]}</b>', out)


STYLE = """
:root{color-scheme:light dark;--bg:light-dark(#fff,#14161a);--ink:light-dark(#16181d,#eceef2);--soft:light-dark(#565c68,#a8aebb);
--line:light-dark(#d9dce3,#343943);--ask:light-dark(#fdeaf5,#3a1a2d);--mark:#c4007a}
:root[data-theme=light]{color-scheme:light}:root[data-theme=dark]{color-scheme:dark}
*{box-sizing:border-box;min-width:0}
body{margin:0 auto;padding:32px 20px 64px;max-width:1160px;background:var(--bg);color:var(--ink);
font:16px/1.55 Inter,system-ui,sans-serif;overflow-x:clip}
h1{font-size:32px;line-height:1.15;margin:0 0 12px}h2{font-size:23px;line-height:1.25;margin:0 0 8px}
p{margin:0 0 12px;max-width:70ch}a{color:inherit}code{font-size:.92em;overflow-wrap:anywhere}
.asks,.ask{background:var(--ask);border-radius:10px;padding:14px 18px}
.asks{margin:20px 0 0}.asks p{margin:0 0 6px;font-weight:600}.asks :is(ol,ul){margin:0;padding-left:24px}.asks li{margin:4px 0}
section{border-top:1px solid var(--line);margin-top:36px;padding-top:28px;scroll-margin-top:12px}
.ask{margin:16px 0 0;font-weight:600}
.made-up{color:var(--soft)}
figure{margin:16px 0 0}figure img{display:block;width:auto;height:auto;max-width:100%;max-height:max(480px,85vh);border-radius:8px;border:1px solid var(--line)}
.notes{list-style:none;margin:12px 0 0;padding:0}.notes li{display:grid;grid-template-columns:26px minmax(0,1fr);gap:10px;margin:8px 0;max-width:74ch}
.mark{display:inline-grid;place-items:center;width:24px;height:24px;border-radius:50%;background:var(--mark);color:#fff;font-size:14px;line-height:1}
details{margin-top:12px;color:var(--soft)}summary{cursor:pointer;min-height:32px}
"""


def main():
    if len(sys.argv) != 3:
        fail("usage: show.py example.json OUT_FOLDER")
    source, out = Path(sys.argv[1]), Path(sys.argv[2])
    example = json.loads(source.read_text(encoding="utf-8"))
    title = text_of(example, "title", "the example")
    lead = text_of(example, "lead", "the example")
    pictures = example.get("pictures")
    if not isinstance(pictures, list) or not pictures:
        fail('the example needs "pictures"')

    # Letters run on through the whole page, so that "C" means one place wherever it is said.
    letters = {}
    for at, picture in enumerate(pictures, 1):
        marks = picture.get("marks")
        if not isinstance(marks, dict) or not marks:
            fail(f'picture {at} needs "marks": what to look at in it')
        for name in marks:
            if name in letters:
                fail(f"two marks are called {name}")
            if len(letters) == len(string.ascii_uppercase):
                fail("more marks than letters: split the example")
            letters[name] = string.ascii_uppercase[len(letters)]

    out.mkdir(parents=True, exist_ok=True)
    asks, sections, files = [], [], []
    several = sum("question" in picture for picture in pictures) > 1
    for at, picture in enumerate(pictures, 1):
        where = f"picture {at}"
        heading = text_of(picture, "heading", where)
        about = text_of(picture, "text", where)
        made_up = text_of(picture, "made_up", where)
        image = Image.open(source.parent / text_of(picture, "file", where)).convert("RGB")
        whole = (0, 0, image.width, image.height)
        crop = box_of(picture["crop"], f"{where}'s crop") if "crop" in picture else whole
        if not inside(crop, whole):
            fail(f"{where}'s crop leaves the screenshot, which is {image.width} by {image.height}")
        crop = tuple(round(edge) for edge in crop)
        boxes, notes = [], []
        for name, mark in picture["marks"].items():
            box = box_of(mark.get("box"), f"{where}'s mark {name}")
            if not inside(box, crop):
                fail(f"{where}'s mark {name} lies outside the picture shown")
            boxes.append((letters[name], tuple(edge - crop[side % 2] for side, edge in enumerate(box))))
            note = rich(text_of(mark, "note", f"{where}'s mark {name}"), letters, where)
            notes.append(f'<li><b class="mark">{letters[name]}</b><span>{note}</span></li>')

        name = f"{at}-{re.sub(r'[^a-z0-9]+', '-', heading.lower()).strip('-')[:40].strip('-')}"
        shown = marked(image.crop(crop), boxes, SHOWN_WIDTH)
        shown.save(out / f"{name}.png")
        files.append(f"{name}.png")
        body = [f'<section id="picture-{at}">', f"<h2>{html.escape(heading)}</h2>", f"<p>{rich(about, letters, where)}</p>"]
        if made_up.lower() != "nothing":
            body.append(f'<p class="made-up"><b>Made up for this picture:</b> {rich(made_up, letters, where)}</p>')
        body.append(f'<figure><img src="{name}.png" width="{shown.width}" height="{shown.height}" '
                    f'alt="{html.escape(heading, quote=True)}"></figure>')
        body.append(f'<ul class="notes">{"".join(notes)}</ul>')
        if "question" in picture:
            question = rich(text_of(picture, "question", where), letters, where)
            asks.append(f'<li><a href="#picture-{at}">{question}</a></li>')
            body.append(f'<p class="ask">Question{f" {len(asks)}" if several else ""}: {question}</p>')
        if crop != whole:
            frame = image.copy()
            ImageDraw.Draw(frame).rectangle(crop, outline=MARK, width=4)
            frame.save(out / f"{name}-whole.png")
            files.append(f"{name}-whole.png")
            body.append(f'<details><summary>Where this is in the window</summary><figure><img loading="lazy" '
                        f'src="{name}-whole.png" width="{frame.width}" height="{frame.height}" '
                        f'alt="The whole window, with the part shown above framed"></figure></details>')
        body.append("</section>")
        sections.append("\n".join(body))

    asked = "Nothing to decide here." if not asks else "What I need from you" + (", by number:" if several else ":")
    listed = f"<{'ol' if several else 'ul'}>{''.join(asks)}</{'ol' if several else 'ul'}>" if asks else ""
    (out / "index.html").write_text(f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>{html.escape(title)}</title>
<meta name="claude:search" content="{html.escape(title, quote=True)}. Screenshots of crabsim's window with lettered marks, each beside the text and the question about it.">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>{STYLE}</style></head><body>
<h1>{html.escape(title)}</h1>
<p>{rich(lead, letters, "the lead")}</p>
<div class="asks"><p>{asked}</p>{listed}</div>
{chr(10).join(sections)}
</body></html>
""", encoding="utf-8")
    files.insert(0, "index.html")
    print(json.dumps([{"as": file, "path": str((out / file).resolve())} for file in files], indent=1))


if __name__ == "__main__":
    main()

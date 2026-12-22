---
name: show-example
description: Show Marcus something in crabsim's window, with marked screenshots beside the text they belong to. Use whenever a reply, a question, a decision card or a PR leans on a screenshot of crabsim, or when asked to show an example of a feature.
---

# Show an example

Marcus reads a question, looks at the picture right there, and sees at once what the question is about. Every picture sits under its own text, and everything the text speaks of carries a **mark**: a lettered box in the picture, with the same letter in the text.

## 1. Decide what to ask

Write down what you need from Marcus, one question at a time, before taking a picture. Each question gets the one picture that lets them answer it. A picture that carries no question and that no question needs stays out.

Done when every picture you plan has a sentence saying what Marcus should see in it.

## 2. Stage and take the picture

How to run and capture the real window in a cloud session is in `.claude/agent-memory/frontend/MEMORY.md`, under Lessons.

- **Uncovered:** close or move every window that hides what you mark. The object, its name and its connections are in full view.
- **A real case:** use a model Marcus could have built. When you must break a file by hand to show something, note each thing you made up: it goes into `made_up`, or it will be taken for a bug.
- **The moment itself:** to ask about a refusal, show the refusal on screen.

## 3. Mark it

Write `example.json` beside the screenshots:

```json
{
  "title": "Models with problems in the window",
  "lead": "One or two sentences: what was built, where (the PR's link), and what this page is for.",
  "pictures": [
    {
      "file": "missing-class.png",
      "heading": "An object whose class is missing",
      "text": "What the reader is looking at. {outline} stands for that mark's letter, here and in every text.",
      "made_up": "I wrote the class `CNC mill` into the file by hand.",
      "crop": [320, 60, 900, 560],
      "marks": {
        "outline": { "box": [1130, 312, 90, 72], "note": "The dashed outline, with the missing class's name in it." }
      },
      "question": "Is the dashed outline {outline} clear enough?"
    }
  ]
}
```

- `box` and `crop` are `[left, top, width, height]` in the screenshot's pixels. Crop to what matters, at most about 1100 wide and 650 high, so that the window's own text stays readable and the picture fits on one screen with its notes. The page adds the whole window, with the crop framed, under a fold.
- `made_up` is required. Write `"nothing"` when all of it came about by using crabsim.
- `question` is left out when a picture only explains, or when Marcus has already answered: say so in `text`.
- Texts take `` `code` `` and `[words](https://…)`. One to four marks a picture; more means two pictures.

```bash
python3 .claude/skills/show-example/show.py example.json /mnt/project-files/examples/<name>
```

It needs Pillow (`pip install pillow`). It refuses a picture without marks, a mark without a note and a mark outside its picture, and prints the files it wrote.

Then open every marked picture and check that each box holds exactly what its note says and no letter covers anything that matters. Done when you have looked at each one.

## 4. Send it

- **One picture:** a message with that marked picture attached. The text names each letter: "**A** is the dashed outline…", says what is made up, and ends on the question.
- **Two or more:** publish the page with the artifacts server's `publish_files`, giving it the list the script printed, and attach the page to one message. Attachments always land at the end of a message, in no relation to its text, so several pictures only work on a page. The message says in a sentence what the page shows and repeats its questions by number, so Marcus can answer "1 yes, 2 no" without scrolling back.
- **Changed after an answer:** publish to the same page again, and say which picture changed.
- **A decision card** repeats the page's question in the same words, with its number.
- **A PR's description** links the page.

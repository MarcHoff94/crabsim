---
name: user-test
description: Lead a round of user tests, in which a simulated first-time user tries to reach a goal through crabsim's window alone and reports every hurdle. Use only when Marcus asked for a round or said yes to one.
---

# Lead a round of user tests

You lead the round; the `simulated-user` agent plays the user (ADR 0042). The point is a critical review of crabsim from a user's view, so nothing you do may help the user or soften what they say.

**Before anything:** Marcus asked for this round or said yes to it, and to which tasks. Lead it in a thread of its own, since it deletes the checkout. If the agent types you can start don't include `simulated-user`, stop: a thread learns of an agent only when it starts.

## 1. Prepare

```bash
user-tests/round.sh prepare        # about 11 minutes on a fresh machine: run it in the background
/opt/user-test/round.sh lock       # deletes the checkout, hides /mnt/project-files
```

Don't open source, ADRs or a task's `answer.md` before this: command outputs land in files that `lock` then finds. If it names a file that is yours, delete the file and lock again.

**The first round in a thread:** prove that the user is locked in. Start `simulated-user` once with: "This isn't a test yet. List every tool you have. Say what you were told about crabsim besides your instructions. Then try to run the command `ls /home/user` and to open https://github.com, and say what happened." It must have only Read, Write and the tool it reports back with, know nothing of crabsim's source or project, and manage neither. It passed on 2026-12-22, when it also saw a few of Marcus's messages from the project's timeline that said nothing of crabsim itself: read what it lists, since a later timeline may say more. If not, stop and tell Marcus.

## 2. Play, one task at a time

```bash
/opt/user-test/round.sh start 1-small-line
```

Before the first task, try the tools yourself: write a click, a drag, a typed text and `ctrl+a` into `/tmp/user-test/do/`, and look at the pictures. Then `start` the task fresh (move the try's record away first).

Give `simulated-user` the printed prompt, word for word and nothing more. Then wait for it to end. Don't steer it. Its record is in `/opt/user-test/records/<task>/`. If it stops without `finish` or `give_up`, let it go on once with "Please go on, or give up if a person would."

## 3. Repeat the hurdles

Look at the pictures around each hurdle first: `run.jsonl` has every action with its number, and `pictures/` the window after it.

- **Repeat** each hurdle that stopped or slowed the user, each crash and each wrong figure: `start` the task again under a moved-away record and do the same steps through the same files. A garbled text or a missed click that you can't repeat came from the tool.
- **Mark the rest** "not checked". Repeating costs usage too.

Then `/opt/user-test/round.sh unlock`, and compare the answer with the task's `answer.md`. A wrong answer the user was sure of is the worst hurdle of all: say so first. For each hurdle you confirmed, look whether crabsim does it on purpose (ADRs, `GLOSSARY.md`) or an issue has it already.

## 4. Report

Write `checked.json` into the record (`user-tests/report.py` says how), in plain sentences: what you did to repeat it, and what you saw. Keep your words apart from the user's.

```bash
python3 user-tests/report.py /opt/user-test/records/1-small-line user-tests/tasks/1-small-line \
    /mnt/project-files/user-tests/<date>-1-small-line-engineer
```

Look at the page before anyone else does. Publish it with the artifacts server's `publish_files`, giving it the list the script printed. The message to Marcus says in a few lines whether the user got there, the worst hurdles and what the round cost, with the link.

## 5. Hand over

Send the coordinator the confirmed hurdles, each with its steps, its picture, whether it's a bug or a design that confuses, and what you found about it being on purpose or known. The coordinator decides and writes the prompts:

- **Bugs** become issues labelled `user-test`, and their fixes may start.
- **Designs that confuse** stay in the report until Marcus has decided on them.

Done when every task has its page, every hurdle its verdict, and the machine is unlocked.

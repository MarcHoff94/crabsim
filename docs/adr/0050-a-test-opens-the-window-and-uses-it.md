# A test opens the window and uses it

crabsim's window lives in a crate without Bevy, `crabsim-window` in `ui/window/`: its state, its panels, object windows and dialogs, and what the mouse does on the canvas. `crabsim-ui` stays the program and keeps what only Bevy can do. A test opens the same window without a screen, gives it a mouse and a keyboard, and runs its frames in the order the program does. GitHub runs these tests on every PR, and a failing one stops the merge.

We decided it with the owner on 2026-12-29, in a grilling session of one round (6 questions), and specified it in [spec issue 481](https://github.com/MarcHoff94/crabsim/issues/481). It is candidate 03 of the architecture review of the same day.

What we knew before deciding:

- The window's state could only be made in `main()`, so no test reached how keys, clicks, questions, saves and reads follow each other. Bugs there, such as an Enter that raised a question and answered it too, were found by hand.
- GitHub built none of the window, since Bevy is heavy and needs a desktop's libraries. The window's 781 tests ran only by hand.
- A throwaway copy without Bevy compiled with about 1,100 of `main.rs`'s 15,400 lines taken out. A test in it opened the window, dragged an object, waited for the save and undid it in 0.1 s. The 781 tests passed in 112 s, unoptimised, on 4 cores.

## Decision

- **The line runs where Bevy begins,** not where drawing begins. egui needs no Bevy, so everything drawn with it comes along. The shapes and lines on the canvas, the operating system's windows, and waking and pacing stay in `crabsim-ui`.
- **One constructor and one order of a frame,** used by the program and by tests. The mouse and keyboard come in as plain values.
- **The move changes nothing** the user sees, and bugs found are fixed on their own.
- **The window's tests run in a job of their own on GitHub,** beside the others, and another job checks that the program compiles with Bevy.
- **Every new gesture and every fixed window bug brings a test that does it in the whole window,** after eight common gestures to begin with.
- **One test guards the owner's rule of no noticeable delay** on a large model, with a wide limit because GitHub's machines vary.

## Considered Options

- **Only the plain modules in the new crate,** as the review proposed. Most of the 781 tests would run on GitHub, but whole gestures would still need Bevy built.
- **Tests that run the Bevy application without a screen.** They would cover the canvas's drawing too, but each build takes Bevy with it, and the state would still need its constructor.
- **The real window under Xvfb, with scripted clicks.** It stays the way to look at what Bevy draws. It is too slow and too easily disturbed for every PR.
- **Splitting `main.rs` into files alone.** Easier to read, but nothing more could be tested.

## Consequences

- **Performance:** nothing per event and nothing meant to change per frame. The build measures the real window's frames before and after.
- **What Bevy draws stays untested,** and so do the popped-out windows and the real screen.
- **The move touches nearly all of the window's code,** so no other work in `ui/` is open while it is.
- **The crate holds to egui's version that `bevy_egui` sets** (ADR 0006). A move to eframe, that ADR's fallback, would now cost `crabsim-ui` alone.
- **GitHub's machines are free for a public repository.** Were it private, these jobs would cost minutes on every PR.

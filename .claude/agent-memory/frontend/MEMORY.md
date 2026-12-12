# Frontend specialist's memory

## Direction

Marcus's. Agents propose changes in a PR or reply, and never edit this section themselves.

- The frontend is about the user's experience: an application that is easy to find one's way around. Marcus sees the experience as one of crabsim's major problems today (2026-12-11).
- There is no clear vision yet of how crabsim's window should look in the end. It is worked out with Marcus in a design round before larger UI work is built (2026-12-11).
- The first job is a review of today's window against the trial recordings, for where people and agents lost their way, as the input to that round.
- An MU loaded on a carrier is drawn visibly on it, never disappearing (carriers round, 2026-12-10).

## Decisions

- The window is Bevy with egui panels (ADR 0006).
- Every state has one colour throughout the app.

## Lessons

- `ui/src/main.rs` held 10,857 lines and 181 functions on 2026-12-11: every window, tab, dialog and the chat's drawing. Logic that lives in the plain-Rust modules can be tested without a window; drawing in `main.rs` can't.
- The UI isn't built in CI, and clippy had errors in it that predate CI (2026-12-08). Building it in a cloud session needs `apt-get update` and then `libasound2-dev libudev-dev`.
- The trial recordings are in the project's files under `trials/`, each with its chat log (`chat-*.acp`) and models.

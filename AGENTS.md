# Steno

- Read `DIRECTION.md` before you plan, and use the terms in `CONTEXT.md`.
- The README and CONTRIBUTING.md carry the 0rwx AI:W disclosure.

## Issue tracker

Issues live in GitHub Issues on mia-cx/steno. Use `gh`.

Wayfinding operations:

- The map is the open issue labelled `wayfinder:map`. Its tickets are sub-issues: `gh api repos/mia-cx/steno/issues/<map>/sub_issues`.
- Ticket types are the labels `wayfinder:research`, `wayfinder:prototype`, `wayfinder:grilling` and `wayfinder:task`.
- Blocking uses GitHub's issue dependencies: `gh api repos/mia-cx/steno/issues/<n>/dependencies/blocked_by`.
- A ticket is ready when it is open, unassigned, and every ticket that blocks it is closed. Assign it before you start.
- Research findings go in `docs/research/<name>.md` on a `research/<name>` branch, linked from the ticket.

## Code

- Read `docs/architecture.md` before you change code. It says which crate does what, and the rules between them.
- Build with `scripts/cargo`, never with `cargo` itself. Run `scripts/check` before every PR, because GitHub Actions isn't used here.

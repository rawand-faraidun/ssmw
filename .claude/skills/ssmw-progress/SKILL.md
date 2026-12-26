---
name: ssmw-progress
description: Keep SSMW's local planning files current — tick steps in build/_implementation.md and refresh build/_handover.md. Use at the end of every implementation step, before stopping work, or when asked about project progress.
---

# Progress & handover

`build/` is git-ignored local planning. Never commit it, never reference its paths from committed code or docs.

| File | Purpose |
|---|---|
| `build/_plan.md` | Accepted architecture & scope. Change only when the user agrees to a scope/design change; note it in its header. |
| `build/_implementation.md` | Tables, one row per item, **a status for each product**: ✅ done · 🚧 in progress · ⬜ to do · 📦 exists in the old repository, not checked here yet · ⏸ waits for the owner (its note starts with `Owner:`) · ➖ doesn't apply · ❌ dropped. |
| `build/tools/status.sh` | Counts the rows, lists what is next, ends with READY or NOT READY. |
| `build/_handover.md` | What someone (or a fresh session) needs to continue: state, last commits, decisions, gotchas, exact next action. |

## At the end of each step

1. Verify first (`verification-before-completion`): `cargo xtask check` (or the checks that exist so far) passes.
2. In `_implementation.md`: set the item in the right column, then its step; the next one 🚧; update the milestone in *Overview*; commit and caveats go into Notes. A change of the plan gets a dated line in the change log.
3. In `_handover.md`: update *Where we are*, *Next action*, *Waiting for the owner*, *Decisions since the start*, *Last commits* (`git log --oneline -5`). What cost time goes into `build/_lessons.md`.
4. Deviations from the plan are recorded in both files — never silently.

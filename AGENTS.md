# GR8 engineering rules

Read [MIGRATION.md](MIGRATION.md) before changing code. Communicate with the
founder in Russian. Use English in the repository. Inspect the current branch
and worktree first. Keep each change small, testable and reversible.

- GR8 is an independent full GNOME fork for Linux and Wayland. Keep upstream
  history, copyright, license notices and source pins. There is no OS work.
- All new GR8 implementation and test tools use Rust. Separate inherited code,
  actual ports, independent implementations and external libraries. Document
  unsafe invariants at every foreign boundary. Do not claim a port when code
  simply calls the original implementation.
- **Apply the [GNOME HIG](https://developer.gnome.org/hig/) to every GR8 user
  interface.** Read [DESIGN.md](DESIGN.md) before UI changes. Preserve Super
  overview and workspace gestures. Never use Super for app shortcuts.
- Use only disposable sandboxes and VMs for desktop tests. Do not alter the
  host session, security policy, packages, login manager or preferences.
  Settings defaults to a private memory backend.
- Follow [CHECKS.md](CHECKS.md) and [SESSION.md](SESSION.md). Report exactly
  what ran, skipped checks, regressions and any limits on the results.
- Commit each verified change and push it to `origin/main` in
  `pluseight8/GR8`. Verify that GitHub has the commit. Keep Git history
  intact and resolve divergence without force pushing.
- Get approval before publishing releases, opening issues, changing system
  settings or making major product and licensing decisions. Preserve user files
  and upstream history.

## Continuous migration

Continue the migration until GR8 is a functional GNOME fork with all of
its own executable code in Rust. Keep intervening revisions buildable
and runnable, with Wayland, XWayland, Overview, Super, workspace gestures
and existing GNOME functionality. Keep inherited code in the inventory
until it is replaced and removed. Inventory external system dependencies
separately. Remove compatibility adapters used only for the migration
once their last inherited callers have moved.

Start each iteration from [PROGRESS.md](PROGRESS.md) and choose the next
small independently testable slice using [ROADMAP.md](ROADMAP.md). Compare
with the pinned original and the maintained upstream branch before changing
an implementation. Move behavior and its state ownership together where
they form one lifetime boundary. Establish parity before deleting the
replaced native path. Check for regressions and exercise a disposable
graphical session on each affected backend before publishing. Report
intentional fixes separately. Keep the existing checks and workflows active.

Update MIGRATION.md, the roadmap when priorities change, and PROGRESS.md.
Record the latest verified revision, test and CI outcomes, remaining work,
blockers, the next concrete action and the measured Rust inventory. Commit
and push each verified increment, check its presence on GitHub and follow
CI through completion. Resolve regressions and continue with the next
independent slice without waiting for routine confirmation. If execution
is interrupted, leave a checkpoint from which work can resume. Investigate
local blockers and continue independent verification or migration work.

Completion requires the final source and dependency audit, a working full
desktop, passing functional, integration and regression tests, a security
and performance audit, green CI, current documentation, and removal of the
last migration-only adapter. The release and approval rules above apply
throughout the migration.

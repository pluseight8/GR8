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
- Do not push, publish, file issues or change system settings without explicit
  approval. Never force push, discard user files or rewrite upstream history.
  Get approval for project licensing, releases and major product decisions.

These rules cover the first authorized development stage. The long-term
architecture and release boundaries are still open.

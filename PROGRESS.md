# GR8 progress checkpoint

## Current checkpoint

- Latest hosted-green revision: `8e5c286d8c30c851d9de063e68768f76ddda1425`.
  [GitHub Actions](https://github.com/pluseight8/GR8/actions/runs/47864240612)
  passed both jobs for the pointer-rest increment with the repaired clock
  and workspace focus fixtures.
- Active stage: Window Geometry Ownership. The next slice covers saved
  maximize and fullscreen restore geometry.
- Completed: workspace manager layout and three generations, work-area cache
  ownership and retirement, and direct Rust reads for tile and fullscreen
  dispatch. Both backends passed native comparisons with pinned Mutter 51.1.
- The display focus generation, emission scope and pending notification now
  belong to an inline Rust owner. Local verification passed 88 Rust tests,
  512 comparisons with the former C owner, 20 native focus sessions, four
  ELF and GIR comparisons, and the isolated Shell Super and workspace swipe
  checks. The standalone owner comparison passed ASan and leak detection,
  with UBSan also covering the extracted C. [CI for the focus owner](https://github.com/pluseight8/GR8/actions/runs/47859481050)
  verifies the published increment.
- Both display clocks now belong to Rust. The combined native build passed
  the four ELF and GIR comparisons, 20 focus sessions, and the Wayland and
  XWayland activation comparisons. The clock probe matched 26,049 ordered
  traces and the Rust workspace passed 89 tests. The isolated Shell Super
  and workspace swipe checks also matched the pinned build. The
  [hosted clock tests](https://github.com/pluseight8/GR8/actions/runs/47860354726)
  verify the published increment.
- The pending autoraise registration and observed target now belong to Rust.
  Local checks passed 91 Rust tests, strict Clippy, native building and ABI/GIR
  comparison, and seven selected native scenarios. The replacement and
  destroyed-target case matched on both protocols. The isolated Shell Super
  and workspace swipe checks matched the reference.
- The [autoraise run](https://github.com/pluseight8/GR8/actions/runs/47862715990)
  found an overbroad C extraction in the clock probe. The clock and workspace
  focus probes now extract only the relevant declarations and provide the
  new accessor in their fixture. The full native differential probe step
  passed locally with those fixes and the pointer-rest owner.
- The pointer-rest source and optional strong window reference now belong
  to Rust. The private GLib comparison matched eight ordinary traces and
  passed three lifetime scenarios, including two source-destruction fixes.
  Five native scenarios and a separate XWayland pointer-rest case passed on
  both builds, along with ABI/GIR. The isolated Shell Super and workspace
  swipe checks matched the reference. The hosted jobs verify the published
  increment.
- The deferred-grab target and its signal handler now belong to Rust.
  The nested-grab fixture passed on both backends and builds. The native
  build, ABI/GIR, 93 Rust tests and Clippy passed. The isolated Shell Super
  and workspace swipe checks matched the reference.
- Four window geometry generations now belong to Rust. The private owner
  tests check independent updates and wraparound across 131,072 ordered
  transitions. Nine selected native scenarios and the five isolated Shell
  scale and buffer cases passed. The root workspace passed 95 Rust tests,
  and the isolated Shell Super and workspace swipe checks matched the
  reference.
- The unconstrained window rectangle and its validity now belong together
  to Rust. The source probe matched move/resize and monitor placement, frame
  conversions and X11 gravity. The workspace passed 97 Rust tests, and both
  native builds passed 19 scenarios including viewport and XWayland. The
  isolated Shell Super and workspace swipe checks matched the reference.
  A valid rectangle is published only by the current move/resize completion.
- Pointer-window observation now uses the same Rust owner type as deferred
  grab focus in a separate slot. The native fixture checks replacement and
  removal of an old observer target on Wayland and XWayland. Six selected
  native scenarios passed on both builds, the full differential probe step
  passed, and the isolated Shell Super and workspace swipe checks matched
  the reference. The root workspace passed 98 Rust tests.
- Open in display: sticky mouse focus, the observed focused window and
  native display/backend registration and teardown. Window geometry and
  workspace collection ownership remain independent boundaries in
  [ROADMAP.md](ROADMAP.md).
- Known limits: no physical input or output verification in the latest stage.
  Cache and reference geometry probes ran under sanitizers, while the full
  display server used its normal build. Miri was unavailable. The upstream
  work-area reentry abort is tracked separately from ordinary parity checks.
- Next action: move saved maximize and fullscreen restoration geometry
  together. Compare axis-specific saves, scale changes and restoration
  after dragging a window across outputs.

## Rust inventory for this tree

| Component | Rust share |
| --- | ---: |
| Mtk | 18.37% |
| Mutter core and backends | 3.21% |
| Clutter | 0.00% |
| Cogl | 0.00% |
| Mutter utilities and devkit | 0.00% |
| Shell and services | 0.00% |
| St | 0.00% |
| GNOME Extensions tool | 0.00% |
| Shell developer utilities | 0.00% |
| GR8 Settings | 100.00% |

Counts and exclusions are defined by the [migration inventory](MIGRATION.md#rust-source-by-component).

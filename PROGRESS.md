# GR8 progress checkpoint

## Current checkpoint

- Latest hosted-green revision: `b1a18a987975b69c6a29f714fc5926b0887b67bc`.
  [GitHub Actions](https://github.com/pluseight8/GR8/actions/runs/47858231666)
  passed both the Rust and native jobs for the continuous migration
  checkpoint. It carries the verified workspace cache implementation.
- Active stage: Display State Ownership. Pointer-rest and deferred grab focus
  are the next ownership boundaries.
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
- Open: pointer-rest and deferred focus. Window geometry and workspace
  collection ownership follow in [ROADMAP.md](ROADMAP.md).
- Known limits: no physical input or output verification in the latest stage.
  Cache and reference geometry probes ran under sanitizers, while the full
  display server used its normal build. Miri was unavailable. The upstream
  work-area reentry abort is tracked separately from ordinary parity checks.
- Next action: move the pointer-rest source and its payload lifetime into
  Rust. Compare cancellation, replacement, timeout completion, target
  removal and existing sloppy-focus sequences before moving deferred focus.

## Rust inventory for this tree

| Component | Rust share |
| --- | ---: |
| Mtk | 18.37% |
| Mutter core and backends | 2.99% |
| Clutter | 0.00% |
| Cogl | 0.00% |
| Mutter utilities and devkit | 0.00% |
| Shell and services | 0.00% |
| St | 0.00% |
| GNOME Extensions tool | 0.00% |
| Shell developer utilities | 0.00% |
| GR8 Settings | 100.00% |

Counts and exclusions are defined by the [migration inventory](MIGRATION.md#rust-source-by-component).

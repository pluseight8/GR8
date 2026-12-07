# GR8 progress checkpoint

## Current checkpoint

- Latest hosted-green implementation: `abae1fee673d2125f624f41a1075b347e450de9b`.
  [GitHub Actions](https://github.com/pluseight8/GR8/actions/runs/47853176371)
  passed both the Rust and native jobs. The implementation and checks use the
  same tree as the preceding workspace cache commit.
- Active stage: Display State Ownership. Pending pointer-rest and autoraise
  source ownership are the next boundaries.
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
  and workspace swipe checks also matched the pinned build. The hosted
  jobs verify the combined increment after publication.
- Open: pointer-rest, autoraise and deferred focus. Window geometry and
  workspace collection ownership follow in [ROADMAP.md](ROADMAP.md).
- Known limits: no physical input or output verification in the latest stage.
  Cache and reference geometry probes ran under sanitizers, while the full
  display server used its normal build. Miri was unavailable. The upstream
  work-area reentry abort is tracked separately from ordinary parity checks.
- Next action: move pending source and target lifetimes for pointer-rest
  and autoraise in independent increments. Compare cancellation, replacement,
  timeout completion, target removal and existing sloppy-focus sequences.

## Rust inventory for this tree

| Component | Rust share |
| --- | ---: |
| Mtk | 18.37% |
| Mutter core and backends | 2.93% |
| Clutter | 0.00% |
| Cogl | 0.00% |
| Mutter utilities and devkit | 0.00% |
| Shell and services | 0.00% |
| St | 0.00% |
| GNOME Extensions tool | 0.00% |
| Shell developer utilities | 0.00% |
| GR8 Settings | 100.00% |

Counts and exclusions are defined by the [migration inventory](MIGRATION.md#rust-source-by-component).

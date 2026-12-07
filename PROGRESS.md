# GR8 progress checkpoint

## Current checkpoint

- Latest verified implementation: `abae1fee673d2125f624f41a1075b347e450de9b`.
  [GitHub Actions](https://github.com/pluseight8/GR8/actions/runs/47853176371)
  passed both the Rust and native jobs. The implementation and checks use the
  same tree as the preceding workspace cache commit.
- Active stage: Display State Ownership. Focus and user timestamps are the
  next ownership boundary.
- Completed: workspace manager layout and three generations, work-area cache
  ownership and retirement, and direct Rust reads for tile and fullscreen
  dispatch. Both backends passed native comparisons with pinned Mutter 51.1.
- The display focus generation, emission scope and pending notification now
  belong to an inline Rust owner. Local verification passed 88 Rust tests,
  512 comparisons with the former C owner, 20 native focus sessions, four
  ELF and GIR comparisons, and the isolated Shell Super and workspace swipe
  checks. The standalone owner comparison passed ASan and leak detection,
  with UBSan also covering the extracted C. GitHub CI verifies this increment
  after publication.
- Open: focus and user timestamps, pointer-rest, autoraise and deferred
  focus. Window geometry and workspace collection ownership follow in
  [ROADMAP.md](ROADMAP.md).
- Known limits: no physical input or output verification in the latest stage.
  Cache and reference geometry probes ran under sanitizers, while the full
  display server used its normal build. Miri was unavailable. The upstream
  work-area reentry abort is tracked separately from ordinary parity checks.
- Next action: move the two MetaDisplay clock values into a Rust owner.
  Compare wraparound, timestamp recovery order and activation on both
  protocols while preserving the Wayland token comparison.

## Rust inventory for this tree

| Component | Rust share |
| --- | ---: |
| Mtk | 18.37% |
| Mutter core and backends | 2.91% |
| Clutter | 0.00% |
| Cogl | 0.00% |
| Mutter utilities and devkit | 0.00% |
| Shell and services | 0.00% |
| St | 0.00% |
| GNOME Extensions tool | 0.00% |
| Shell developer utilities | 0.00% |
| GR8 Settings | 100.00% |

Counts and exclusions are defined by the [migration inventory](MIGRATION.md#rust-source-by-component).

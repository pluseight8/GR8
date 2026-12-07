# GR8 progress checkpoint

## Current checkpoint

- Latest verified implementation: `abae1fee673d2125f624f41a1075b347e450de9b`.
  [GitHub Actions](https://github.com/pluseight8/GR8/actions/runs/47853176371)
  passed both the Rust and native jobs. The implementation and checks use the
  same tree as the preceding workspace cache commit.
- Active stage: Display State Ownership.
- Completed: workspace manager layout and three generations, work-area cache
  ownership and retirement, and direct Rust reads for tile and fullscreen
  dispatch. Both backends passed native comparisons with pinned Mutter 51.1.
- Open: display focus transaction and publication, focus and user timestamps,
  pointer-rest, autoraise and deferred focus. Window geometry and workspace
  collection ownership follow in [ROADMAP.md](ROADMAP.md).
- Known limits: no physical input or output verification in the latest stage.
  Cache and reference geometry probes ran under sanitizers, while the full
  display server used its normal build. Miri was unavailable. The upstream
  work-area reentry abort is tracked separately from ordinary parity checks.
- Next action: move MetaDisplay focus operation generation and publication
  state into one inline Rust owner. Run the existing nested-focus and destroyed
  target tests on Wayland and XWayland before moving timestamp or timer state.

## Rust inventory at the verified implementation

| Component | Rust share |
| --- | ---: |
| Mtk | 18.37% |
| Mutter core and backends | 2.85% |
| Clutter | 0.00% |
| Cogl | 0.00% |
| Mutter utilities and devkit | 0.00% |
| Shell and services | 0.00% |
| St | 0.00% |
| GNOME Extensions tool | 0.00% |
| Shell developer utilities | 0.00% |
| GR8 Settings | 100.00% |

Counts and exclusions are defined by the [migration inventory](MIGRATION.md#rust-source-by-component).

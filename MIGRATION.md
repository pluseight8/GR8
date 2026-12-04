# GR8 migration

## First engineering decision

The goal is a complete GNOME-derived desktop with all GR8-owned executable
code in Rust. Keep GNOME 51.1 as the initial reference and preserve a runnable
session during replacement. The project is still before its first release.

Import Mutter and Shell with full Git subtree history. A manifest alone would
not carry local edits and ancestry. Importing every upstream at once would
make review and security updates harder. Add a new component only when it
has a specified port or integration task. The release manifest determines
versions per component. Record separate tag commits and archive checksums
when archive and checkout inputs differ.

Start with a small, stateless piece of Mutter. Replace the implementation
behind its ABI, leaving callers untouched. This enables comparison and
rollback against the original commit. The C ABI is transitional. Its layout
assumptions and unsafe code need review on upstream and toolchain changes.
Retire the ABI as the final inherited caller moves to Rust. Reconsider this
approach for stateful modules, especially if it requires duplicate object
ownership or new non-Rust implementation code.

## Status and order

| Area | Current state | Next evidence required |
| --- | --- | --- |
| Monitor transforms | Six exported functions ported, C definitions removed | Physical rotation, scale and touch coordinate checks |
| Mtk, Mutter, Clutter, Cogl | Remaining code inherited | Port rectangle operations, then window placement. Compare edge rounding, constraints and mixed-scale layouts |
| Shell, St and GJS | Unmodified 51.1 | Test gesture delivery and cancellation. Port layout and interaction logic in slices, preserve focus and Super, then retire GJS |
| Settings | Original Rust window editor only | Test persistence and accessibility across apps. Map and port Control Center panels and settings services |
| Session, portals, lock and login | No GR8 port | Inventory interfaces and privileges, then test failure, recovery and privacy in disposable VMs |
| Extensions and applications | No GR8 port | Agree on supported apps, compatibility and permissions before porting |

GTK, Libadwaita, GLib/GIO and Graphene are external libraries in this stage.
Their long-term status, the final rendering stack, extension runtime and
licenses for original work remain open. Do not infer progress from Rust file
counts. Track each replacement by upstream commit, original symbols, removal
of old implementations, licenses, callers, tests and remaining dependencies.
Review new files and build commands for executable code in other languages.
The CI extension check is only a first filter.

## Maintenance and release gates

- Before each port, compare the pinned component with the maintained GNOME
  branch. Record relevant upstream fixes and translate them into regression
  tests in ported areas. Review license changes before importing.
- For rollback, rebuild the pinned reference into a separate staging tree
  and use a fresh test profile. Use VM snapshots for persisted settings.
- Before a public preview, complete one documented customization workflow,
  reproduce the build in a clean VM, verify gestures and accessibility,
  audit licenses and dependencies, and obtain publication approval.
- Before stable, close the inventory of owned components, eliminate inherited
  implementation code from those components, validate installation and
  recovery, and measure frame times, latency, memory and energy on real
  hardware against the reference.

Single-maintainer capacity, upstream API changes and security fixes constrain
the pace. Keep changes independently reviewable and defer broader device
integration and optional services. No distribution or OS images are in scope.

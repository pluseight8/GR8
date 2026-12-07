# GR8 migration roadmap

The target is a functional GNOME fork with all own executable code in Rust.
Upstream history and licenses apply to inherited implementations throughout
the migration. The roadmap can change as ownership boundaries and test
dependencies become clearer. [PROGRESS.md](PROGRESS.md) records the current
checkpoint, and [MIGRATION.md](MIGRATION.md) records the implementation
inventory and evidence.

## Mutter state ownership

1. **Display.** Rust owns the common focus transaction, clocks, input
   sources, repaint registrations, window stamps, Wayland membership and
   both window dispatch queues. Continue with X11 protocol registrations
   and display teardown. Preserve backend time contracts and revalidate
   owners after reentrant callbacks.
2. **Window geometry.** Move live geometry, restore rectangles and their
   commit-time ownership behind a single store. Rust owns the pending
   Wayland acknowledgment and its window's configure queue. Keep pending
   Wayland commits and XWayland configure operations distinct.
3. **Workspace collection and membership.** Rust owns the ordered manager
   collection and active identity, layout, manager generations, work-area
   cache, membership and MRU. Carry these ownership contracts through the
   lifecycle port and validate physical input and outputs.
4. **Window lifecycle.** Rust owns mapping inhibition, first-show
   maximization, suspension, pending visibility and geometry work, and
   compositor presentation. The startup timestamp, first-show focus
   routing and transient relationships also belong to Rust. Move
   remaining registration and teardown in stages that preserve
   object lifetimes and focus handoff on both backends.

## Remaining compositor and desktop

| Area | Dependency or validation gate |
| --- | --- |
| Mutter Core and Mtk | Finish remaining core providers, policies and geometry ownership. Preserve the public ABI and introspection while callers migrate. |
| Wayland and XWayland | Preserve protocol behavior, synchronization, scale, activation and focus. Compare traces and client-visible results against the pinned reference. |
| Input and display management | Verify physical input, output topology, rotation, scaling and hotplug in disposable test environments. |
| Clutter and Cogl | Inventory scene, event and rendering contracts, then port independently verifiable pieces. Measure rendering parity and performance. |
| St and GR8 Shell | Port widgets, layout and interaction in slices. Apply GNOME HIG and preserve accessibility, Overview, Super and workspace gestures. Track extension compatibility explicitly. |
| System services | Inventory session, lock, login, portals and their privilege boundaries. Verify live session behavior and failure recovery in disposable VMs. |
| Settings | Preserve existing settings and port the remaining panels and services. Check persistence, accessibility and interoperability. |
| Developer tools, other components and apps | Inventory and port each maintained component. Record its callers, licenses and acceptance checks. |

## Completion gates

- Account for every inherited implementation until it is replaced and removed.
  Track external system dependencies separately and audit intermediary build
  outputs and executable scripts for remaining own non-Rust code.
- Remove temporary compatibility code after its final callers migrate.
- Verify a complete desktop with both window backends and existing GNOME
  functionality. Complete functional, integration, regression, security and
  performance audits. Confirm CI and update the documentation before completion.

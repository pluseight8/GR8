# GR8 migration

## First engineering decision

The goal is a complete GNOME-derived desktop with all GR8-owned executable
code in Rust. Keep GNOME 51.1 as the initial reference and preserve a runnable
session during replacement. The project is still before its first release.
The [roadmap](ROADMAP.md) tracks the order of the remaining ownership and
desktop ports. The [progress checkpoint](PROGRESS.md) tracks the latest
verified revision, test evidence and the next implementation slice.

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
| Mtk rectangle geometry | Eighteen exported operations ported, GLib ownership and boxed type remain in C | Validate mixed-scale placement on hardware |
| Window placement | Rust sequences monitor choice, geometry hints, transient centering, first fit, cascade, denied-focus fallback and automaximize | Exercise pointer-driven placement with physical output changes |
| Window constraints | Rust prepares geometry, chooses constraint monitors, handles initial placement and anchored popup lifecycles, and computes constraint applicability and onscreen requirements | Port the remaining providers for live workspace regions and protocol effects as their object owners move |
| Monitor selection | Rust selects by center, overlap, maximum scale and directional neighbors, resolves live work-area monitors during topology changes, and sequences window monitor transitions | Port native monitor-selection hooks. Verify physical hotplug and scale |
| Move and resize | Rust prepares rectangles, drives constraints, calls the protocol backend, publishes geometry and runs monitor effects | Port protocol virtual methods and remaining constraint inputs. Exercise backend-scale reentry and physical output changes |
| Focus | Rust selects the default target, applies click, pointer, timestamp and activation policy, and sequences display and window focus, modal redirection, notifications, MRU and cleanup | Verify physical input and outputs. Carry the remaining native focus adapters through workspace and window lifecycle work |
| Window state | Rust owns MetaWindowConfig data and the pending request, dispatches config operations, sequences maximize, tile and fullscreen effects, and computes edge and restore geometry | Consolidate remaining dispatch adapters and port the remaining restoration and focus effects |
| Workspaces | Rust owns the ordered workspace collection and active identity, layout and manager generations, work-area cache, and each workspace's ordered membership and MRU. Rust controls activation, family and sticky moves, and manager lifecycle | Validate physical input and hotplug and carry workspace object retirement through the lifecycle port |
| Clutter and Cogl | Inherited | Define rendering and input interface boundaries |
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

For the geometry port, compared the pinned tag with GNOME's maintained
`gnome-51` branch at `5d5d68da8a6146d6c7d419567ef7cfa2baf4e210`. The rectangle,
placement and constraint sources are identical between those revisions.
The original callers retain effect application and most workspace, monitor
and focus policy. Treat the exported Mtk C ABI and GIR as compatibility
surfaces. Keep placement internals private to libmutter.
Check the empty work area case early. On crowded desktops, profile candidate
ordering before making performance claims about the first-fit port.

## Evidence for constraints, monitor selection and focus

The reference remains Mutter 51.1 at `9134e3a5869ce232bf95b77519005865747ba603`.
The same constraint, monitor selection and focus routines were checked in
the maintained `gnome-51` branch at `5d5d68da8a6146d6c7d419567ef7cfa2baf4e210`.
That branch also contains changes to display power timing and guards for
windows being unmanaged. Those changes are separate from this port.

The workspace manager and workspace sources are unchanged between pinned
51.1 and the same maintained branch. Rust now controls workspace activation
with a manager operation generation distinct from focus and geometry.
The Rust manager state owns the active identity and its ordered list.
A stack-scoped adapter retains the last workspace submitted to the compositor
during reentrant calls. A superseded operation reconciles visibility and keeps the
old active property observable. Animation submission and focus for a
nested compositor callback wait for the in-flight submission to return.
The [comparative probe](CHECKS.md#workspace-layout-and-switching) checks
notifications, visibility, MRU and the actual protocol focus.

Rust owns each workspace's membership order and MRU index, and updates both
before publishing membership signals. A window-specific generation stops
superseded effects while keeping the affected count notifications. The
indexes observe managed windows. Native consumers that cross an effect
hold a snapshot with strong references. The public window enumeration
retains its registry order, override-redirect filtering and transfer
contract. Tab fallback stops at the end of the MRU snapshot when it
finds no matching window.

Rust sequences workspace append, removal, reorder and count changes.
The manager's Rust collection keeps one canonical chain of GLib nodes
and accepts an active identity only when it belongs to that collection.
The public list remains transfer-none. Native constructors transfer the
nodes and their workspace references into the owner. Native retirement
frees detached nodes and releases their references. Across callbacks, the
adapter snapshots affected objects by strong reference, rechecks whether
they still belong to the manager, and derives notification indices from
the current list. An independent lifecycle generation drops stale count
targets after nested structural changes. The Shell WorkspaceTracker
continues to coordinate dynamic workspaces.

The manager GObject initializes and drops an inline Rust owner for layout
rows, columns, starting corner, orientation, the override flag, and the
independent activation, lifecycle and work-area generations. The C fields
were removed. Layout calculation and neighbor selection use the same Rust
owner. Native constraints read all three generations in one snapshot.
The activation payload remains a stack-scoped C adapter with strong
GObject references for synchronous compositor callbacks. The current
`gnome-51` tip `a9b9d117e975d493e3a649ca0d55d6e8e5507c7b` has the same
original workspace, manager and constraint sources as pinned 51.1.

Rust replaces the sequencing in `meta_window_focus` and
`meta_display_set_input_focus`, including unset and the former
`meta_display_update_focus_window` implementation. It also selects the
modal chain and updates the Rust-owned MRU index. C adapts the GObject,
Clutter, cgroup and protocol operations. The private Rust state in
`MetaDisplay` owns the focused window identity and timestamps. Its
operation generation, active signal scope and pending-notification bit
track synchronous reentry independently of either protocol.

The [focus comparison](CHECKS.md#focus-in-the-native-comparative-ci)
reproduces three inherited failures on pinned 51.1 and covers nested
focus routed through a second display signal. GR8 lets nested
focus requests complete without publishing the superseded target and
preserves the prior live target when a handler closes the new one. The
backend receives a corrected target, or a clear if the prior target is
unavailable. The normal transition preserves notification and Wayland
keyboard order. XWayland retains asynchronous ICCCM handoff and delayed
fallback for globally active input clients.

The shared native suite requires pointer-rest focus and X11 unminimize
geometry on the reference and GR8. The required unminimize check uses
the test plugin's zero-duration animations. The separate animated
diagnostic covers the original timing path and can still fail with an
inherited XSync frame warning.

When a logical output is removed, Mutter keeps the window's former
monitor until move/resize publishes the monitor transition. Wayland may
build a configure between the geometry update and that publication.
Pinned 51.1 used the retired monitor's index to query the new workspace
layout and aborted when that index was no longer present. GR8 resolves
the committed and target monitor in the current layout by object identity,
then falls back to the existing preferred-monitor ID and primary monitor
lookup. The workspace area lookup uses the resolved object directly.
With zero outputs the current-monitor area is empty and Wayland advertises
no bounds. The original order of monitor publication and protocol effects
is preserved. The monitor manager and the workspace keep their existing
object ownership. The maintained `gnome-51` tip
`a9b9d117e975d493e3a649ca0d55d6e8e5507c7b` still has the same bounds and
workspace lookup. See the [native hotplug checks](CHECKS.md#workspace-hotplug-with-mixed-scale-outputs).

The same removal exposed a saved unmaximize position entirely on the
removed output. Both maximize and fullscreen restoration now use the
existing Rust monitor intersection and constraint solver when the
target intersects no live output. Restores that still intersect an
output retain the original behavior.

Constraint solving checks the active workspace identity, its activation
generation, the existing workspace lifecycle and window membership
generations, and a manager work-area generation. The latter tracks
invalidation, including for struts on another workspace that participates
in a sticky window's area. A cache rebuild does not make an older
snapshot current. The validator also stops further external callbacks
after a change. The geometry pipeline still handles mandatory Wayland
commit and X11 ConfigureRequest completion through its existing stale
constraint path. See the [display probes](DISPLAY-CHECKS.md).

- Constraint arithmetic matched 10,647 cases against extracted upstream
  functions. The intermediate comparison build checked both C and Rust
  while actual XWayland clients exercised size limits, resize increments
  and aspect ratio. After removal, [XWayland checks](XWAYLAND-CHECKS.md)
  cover the same client geometry, including an offscreen move, at two
  desktop resolutions. C still handles frame conversion.
- The Rust solver replaces `do_all_constraints` and the priority loop in
  `meta_window_constrain`. The original table of 13 constraints, individual
  priority thresholds and window setup remain in C. The Rust loop preserves
  the two passes, their short-circuit behavior, logging and the inclusive
  priority range. Exact-source comparison matched 1,026 traces for seeds
  0 through 1025. Thirteen isolated upstream stacking tests passed with each
  build, including Wayland external constraints, modal parenting and mapping
  or restoring without outputs.
- Rust also computes resize gravity, anchored coordinates, region fit,
  containment, overlap, clamp, clip and shove. GLib region lists and
  their lifetime remain in C. The exact-source probe matched 57,344
  evaluations with seed `0xc13f571c64b29abd`, including empty regions
  and warning counts. Nine upstream box tests, four ELF and four GIR
  comparisons and the Wayland and XWayland session comparisons passed.
- The tile, maximize and fullscreen constraints use a shared Rust
  implementation for applicability, target selection, per-axis updates
  and check-only and apply semantics. A C provider supplies live work
  areas, tile rectangles, struts and frame limits. Exact-source comparison
  matched 12,288 cases for seeds 0 through 2047, including call order.
  Seventeen upstream stacking scenarios passed with each build.
- The screen- and monitor-relative solver and the modal-dialog
  constraint now choose and apply geometry in Rust. The exact-source
  probe matched 8,192 additional cases with seed `0xc13f571c64b29abd`.
  Eleven isolated stacking scenarios passed with both builds. XWayland
  state and geometry matched. Raw signal counts varied between runs,
  including on the reference. The recorded differences were repeated
  position and size notifications for the same portrait fullscreen or
  restored rectangle.
- Anchored geometry now checks feasibility and runs flip, slide and
  resize in the original order in one callback-free Rust call. C
  reads the parent geometry and keeps the asynchronous Wayland popup
  state and pending result. The seed `0xc13f571c64b29abd` matched
  13,232 defined reference phases. In 3,152 separate phases the
  reference would read an undefined origin of an empty intersection.
  Rust keeps the origin and uses zero extent on the affected axes.
  Eleven stacking scenarios passed with each build, including
  popup chains, resize and flip. The Wayland trace and XWayland
  geometry matched.
- The titlebar and partial-visibility constraints now expand, solve and
  contract their usable region in Rust. Both passes re-evaluate the
  original thresholds, including cases with negative bottom margins.
  The exact-source probe matched 4,096 traces with seed
  `0xc13f571c64b29abd`, including the intermediate region, diagnostics
  and callback count. Eleven stacking scenarios passed with each build.
  The unused C region-expansion function was removed. C still decides
  applicability and queries X11 frame borders.
- Monitor selection matched 64,260 queries against the original C functions
  using empty, offset, negative-origin, equal-scale and multi-output layouts.
  The compositor also evaluated both versions on live window transitions.
  [Wayland display checks](DISPLAY-CHECKS.md) verify a scale-1 landscape
  display and an offset, rotated scale-1.25 output, then disable one output.
- The initial MRU comparison tested four primary selections and two
  fallback or empty decisions. Eight observable checkpoints compared window
  selection, close, minimize and workspace switching. The wider focus
  comparison above also covers pointer selection and the final handoff.

The public Mutter and Mtk ABI is preserved. These runs use virtual displays
and Mesa software rendering. They leave physical hotplug, output color and
timing, Wayland focus under a physical pointer, XWayland at mixed scales and
the complete upstream test suite as separate verification work.

Rust owns the startup workspace hint and the placement order. Explicit
desktop hints, sticky windows, transient inheritance and active-workspace
fallback reuse the live workspace membership path. The native adapter
re-reads parent and active workspace at the original effect boundaries.

Rust dispatches the X11 window desktop, current desktop and workspace
count requests. It keeps lookup before the sticky fallback and requests
X server time only for a valid root target with a zero timestamp.
The existing manager owns membership, activation and the workspace count.

## Workspace work-area ownership

`MetaWorkspace` initializes one Rust cache owner. Its typed collections
hold builtin struts and an immutable snapshot of the combined struts,
screen and per-monitor work areas, ordered spanning regions and edges.
Per-monitor records retain logical-monitor object identities by reference.
The C hash table, lists, rectangles and dirty flag were removed. The
workspace passes geometry and struts to Rust by value. Rust builds
regions and rectangular work areas in the original order, including empty
per-monitor results, warnings and minimum screen-area recovery. The two
inherited edge-splitting routines still run on temporary GLib lists.

An invalidation detaches the published snapshot and advances the local
build ticket even if the cache is already invalid. Publication checks
the ticket, the monitor serial and the three workspace manager generations.
It also compares the ordered monitor identities, geometry, scales and
transforms, since a logical layout can change without a new hardware serial.
A nested request can publish a replacement while the outer build is
emitting a warning. A removed workspace retires its owner and cannot
publish again. Snapshot release may run native callbacks after the
store mutation has finished. A recursive read during an unfinished build
can return an empty result until a snapshot is available. The outer getter
retries a superseded build once. Region sorting uses widened rectangle
areas for extents whose product overflowed the original C calculation.

| Consumer | Lifetime contract |
| --- | --- |
| Window constraint solver, placement within a solve and external constraints | The solve retains a snapshot. Its private GLib rectangle copies can be modified by legacy constraints and are freed with the solve. The strut expansion path uses an owned copy from the same snapshot. A newer generation cancels the outer solve before another external callback or geometric publication. |
| Interactive move, resize and edge resistance | The drag owns edge elements and sorts borrowed addresses in its own arrays. Invalidation clears those arrays. Edge publication rechecks the drag and the three workspace generations after building and emitting diagnostics. |
| Work-area queries, placement, monitor lookup, tiling and Wayland bounds | These receive rectangle values. Window-wide and sticky intersections pin the workspace list and selected monitor while querying. |
| Builtin strut getters and setters | The setter retains values in Rust after native monitor normalization. The test getter transfers an independent GLib copy. |
| X11 work-area properties | The publisher retains the workspaces, monitors and all derived snapshots until it writes both the per-monitor and whole-screen values. A newer workspace-list or work-area generation reschedules publication. |

Compatibility lists hold independent values and have one owner for
the lifetime of a solve or drag. A cached screen or logical-monitor
rectangle needs one FFI call. The native getter takes a snapshot handle
only when it needs to build the cache.
See the [work-area comparisons](CHECKS.md#workspace-work-area-cache).

## Evidence for window state transitions

The window configuration, constraint and workspace routines used by this
port were compared with the maintained `gnome-51` revision
`5d5d68da8a6146d6c7d419567ef7cfa2baf4e210`. Its window changes add guards
for move and resize on an unmanaging window and fix independent updates of
the X11 class and instance. The migrated calculations match the pinned
51.1 version.

- The native probe matched 79,321 original C calculations, including partial
  maximization, the 80% restore limit, empty geometry and odd-width tiles.
- The comparison build evaluated both paths in live sessions before the
  original calculations were removed. Thirteen checked transitions in
  Wayland and 26 in XWayland agreed with C.
- The cleaned build matched 17 [Wayland](DISPLAY-CHECKS.md) and 30
  [XWayland](XWAYLAND-CHECKS.md) checkpoints. Both move an existing window
  between workspaces and verify focus recovery. The mixed-scale cases use
  a 100% landscape output and an offset, rotated 125% output.

The final `MetaWindowConfig` GObject keeps one opaque Rust allocation.
Rust owns its frame, mode, initial and position flags, tile monitor and
fraction, weak tile partner and saved rectangle. It initializes, copies,
compares and releases the state. C retains type registration, the boxed
rectangle property, fullscreen property, notifications and public entry
points. The saved rectangle stays at one address until finalization,
including across updates and copy assignment. The minimized flag is still
a single slot in `MetaWindow`.

The allocation keeps the internal Rust layout out of GObject. Inline storage
would avoid one allocation but bind the adapter to a size and alignment.
On x86-64 the original private instance was 104 bytes. The new instance
uses 32 bytes plus 72 bytes of Rust state before allocator overhead.
A standalone clone and unref microbenchmark measured roughly 0.1 µs
additional per copy. Full-session performance has not been measured.

The original could return a closed tile partner when the active workspace
was elsewhere. A weak slot per configuration preserves non-owning semantics
and clears when the partner is disposed. The compatibility getter returns
only live managed partners. The pinned `gnome-51` tip
`a9b9d117e975d493e3a649ca0d55d6e8e5507c7b` has the same original config
implementation. See the [ownership comparisons](CHECKS.md#window-configuration-ownership).

The public config probe matched 512 flag and property sequences. The
comparison build also checked minimizing and restoring a visible window
and honoring an initial XWayland IconicState request from ICCCM hints.
The later XWayland run adds those two snapshots to the original 30.

C still owns protocol state, configure scheduling, geometry application
and animation effects. Focus effects use the shared Rust controller and
the native GObject signal adapters.

## Evidence for window configuration dispatch

The pinned 51.1 dispatcher, queue and edge updater were compared with
maintained `gnome-51` revision `5d5d68da8a6146d6c7d419567ef7cfa2baf4e210`.
The branch leaves these bodies unchanged. The related upstream changes
reject move, resize and monitor moves on unmanaging windows.

Rust now chooses the action order in `meta_window_process_config`. It
prioritizes tile over maximize, re-reads live state before fullscreen and
selects move-and-resize or resize-only for floating windows. C pins the
window and request for the synchronous callbacks. Existing effects retain
the same GObject and protocol call sites. Rust writes edge constraints
directly into the four existing fields.

Rust owns the configuration generation and an optional request containing
one strong GObject reference, its phase and the generation under which it
was queued. `MetaWindowPrivate` reserves aligned inline space of up to
40 bytes with no per-window allocation. Replacement publishes the complete
request before releasing the old reference. Finalization closes the slot
before dropping its reference. The idle path consumes a request, resumes it
only if current, and retains a stale reference until the original scope ends.
The initial Wayland and X11 setup still take ownership of any queued request.
The fullscreen continuation resumes only unfinished work after an output
returns. Geometry, commit, layout and membership generations remain separate.
The protocol Wayland queue and monitor reconfiguration scheduler remain inherited.

The dispatcher reads its generation directly from the pinned Rust slot
before applying effects and again after reentrant tile or maximize effects.
This removes one of eight native query cases and two Rust/C transitions
per generation check. Native application and geometry adapters still
query the generation where they perform their own freshness checks.

Tile and fullscreen effects now read both live Rust configuration owners
and the request generation directly. Each valid mode sample previously
called C for native readiness and then crossed back into Rust five times
for the generation, two tile modes and two fullscreen flags. It retains
one native readiness callback. The C accessor lends the two opaque owners
for the already pinned dispatch and the existing 27 Rust ABI entry points
used by the configuration compatibility adapter remain available.
The C adapter has 534 lines after this change, up from 531, since it now
lends the two owners to Rust. The reduction is in live calls on the mode path.

The native probe matched 768 dispatcher inputs, five focused geometry
and defer cases, four callback mutation and reentry cases and 144
edge-constraint inputs. Four lifecycle cases, two fullscreen continuation
cases and a real GObject weak-notification fixture cover the new guards
and queue ownership.
The cleaned fork matched the exported symbol names and types and GIR
metadata for libmutter, Mtk, Clutter and Cogl.

The [Wayland trace](DISPLAY-CHECKS.md#configure-and-signal-order)
compares configure, ack and client commit with actual GObject signals.
The [Wayland state](DISPLAY-CHECKS.md) and [XWayland state](XWAYLAND-CHECKS.md)
probes also compare workspace moves, focus, minimization, tiling and
restored geometry. The same Shell emits the same disposed-actor messages
with either build in the mixed-output workspace scenario.

All 11 selected upstream [stacking tests](CHECKS.md#mutter-stacking-tests-with-zero-active-outputs)
passed with each build. The headless tests cover deferred configuration and
first mapping while no outputs are active, then configure and restore
geometry when an output returns. The test backend runs these scenarios
with Wayland and XWayland clients.

Rust now coordinates axis removal and addition inside
`apply_maximize_config`. It reads the live axes, output availability and
request identity after removal. A newer request supersedes the older
one, and a request interrupted by output loss queues its outstanding
maximize and fullscreen steps. Both phases share the original pending
slot. The native harness retained parity with 79,321 reference cases.
The [live axis probe](DISPLAY-CHECKS.md#partial-maximize-reentry) measured
an identical ordinary exchange, the intentional preference for the
newer request during reentry, and continued Shell operation after
synchronous unmanagement. The pinned original crashed in that last
workload.

Rust also selects tile versus untile and fullscreen entry versus exit.
It sequences mode changes, compositor effects, notification and resize
steps, checking the live request and output availability at their
boundaries. The tile path retains match and drag handling. Fullscreen
entry retains animation before setting the mode, followed by raise,
notification and geometry. Native probes, live Wayland and XWayland
comparisons, the axis regressions, and 11 upstream stacking cases passed.
ELF symbols and GIR remained equal across the four libraries.

C still owns the grouped effects that call the compositor, emit GObject
signals and apply restored geometry. One Rust restore plan now chooses
between the unconstrained request, the saved fullscreen rectangle and
the axis-specific saved maximize rectangle. It also selects placement,
rectangle validity and the positive-size hint path. The probe compares
these choices and both rectangles across the 79,321 original inputs.
The restore helpers check teardown and request identity after animation,
resize and feature recalculation before forwarding the next effect.
Rust drives move/resize and monitor transitions through the effects below.
Hardware hotplug and arbitrary callbacks inside remaining protocol virtual
methods need separate verification.

## Evidence for move and resize

The reference is Mutter 51.1 at `9134e3a5869ce232bf95b77519005865747ba603`.
The maintained `gnome-51` branch checked for this port adds public-entry
guards for windows being unmanaged. GR8 applies the lifetime and freshness
checks at the common entry point, including direct move/resize calls. Its
per-window geometry, window-config and display-layout revisions are separate
from Wayland configure serials. The GObject remains the geometry owner.

- Rust runs post-backend effects in the reference order. The deterministic
  test checks all 64 result and placement combinations, then interrupts
  publication at position, size, monitor and transient effects. Aborted
  operations leave the caller's in-out rectangle untouched.
- Six [Wayland](DISPLAY-CHECKS.md) and six [XWayland](XWAYLAND-CHECKS.md)
  scenarios ran on each build with mixed-scale virtual outputs. Direct move
  and monitor removal inside notification matched. A direct nested move
  from either the position or size signal now survives the subsequent idle
  reflow. The reference reapplies the outer operation's old position.
  Closing a window from the geometry or monitor signal crashed the
  reference session. With the window held across Rust publication, GR8
  completes unmanage and keeps the compositor running. These are
  intentional fixes.
- The ordinary Wayland trace matched 73 configure, ack, commit and GObject
  events. The ordinary XWayland trace matched 113 GObject events and 17
  observable state checkpoints. The isolated upstream tests matched on 24
  stacking scenarios and seven protocol executables with 28 TAP cases per
  build. This covers pointer and keyboard resize, fractional scales 1.25
  and 1.5, stable rounding, fullscreen, tile matches and loss of all outputs.
  Four ELF symbol lists and four normalized GIR files matched the reference.

- Rust now applies the monitor transition order from `meta_window_update_monitor`.
  The backend still selects the main monitor using its protocol-specific
  rules. During publication, Rust sequences stickiness and workspace effects,
  backend scaling, leave and enter signals, the main-monitor property
  notification, feature recalculation, fullscreen detection and highest-scale
  notification. A same-monitor nested move keeps the transition current.
  A replacement monitor, unmanage or layout change stops obsolete effects.
  The deterministic test covers all 144 combinations of monitor identities,
  flags, workspace policy and scale changes, and interruptions at every
  effect. The isolated candidate passed 29 stacking and seven protocol
  targets, with four ELF and four normalized GIR matches.
- The monitor observer matched 11 Wayland and 15 XWayland events during
  ordinary transitions and matched both protocols during nested removal
  of the secondary output. It includes a Wayland transition where the
  old and new monitors share a numeric index. The display walk holds its
  window references across notifications. Wayland keeps the popup and parent
  alive across recursive monitor selection and holds the commit window
  across geometry publication.

- Rust now drives both preparation and completion of
  `meta_window_move_resize_internal`. It chooses frame geometry and gravity,
  runs constraints when applicable, handles initial placement and remapping,
  sequences the backend and publishes the resulting effects. The rectangle
  transfer C implementation was removed. The [exact-source probe](CHECKS.md#move-resize-preparation-and-publication)
  matched 8,192 sets of preparation and result flags and 8,192 proportional
  transfers. For a transfer with an undefined original division on a
  zero-length source axis, Rust centers that axis in the destination.
- The constraint solver checks freshness between callbacks and holds copies
  of the workspace regions for the duration of a solve. A superseded
  compositor request with no client response can stop before the backend.
  Rust still dispatches a live X11 configure request or Wayland commit using
  fresh geometry. For a Wayland resize commit it retains the client size in
  the current scale and skips the older commit when a newer commit has already
  entered the geometry pipeline. An interrupted or rebased request leaves
  the old caller's in-out rectangle untouched. The internal commit counter
  is separate from the protocol serial.
- The final candidate matched the ordinary Wayland and XWayland traces and
  reproduced the expected nested-move and unmanage fixes. The attached
  window traversal holds its window references and checks the parent
  request before each reposition. The hosted workflow now runs both
  reference and candidate through the geometry probe, interactive resize,
  tiling, output changes and selected Wayland and XWayland protocol suites.

The C boundary still supplies live GObject values and invokes Mutter's
Wayland/X11 virtual methods, workspace and compositor effects. The display
runs use virtual outputs. A real external constraint reproduced the nested
move in both protocols. For a live Wayland commit, GR8 applied the new
510 × 362 buffer at the nested position. On XWayland it answered the stale
500 × 300 resize with a synthetic ConfigureNotify reporting the current
420 × 280 bounds. The reference applied the older positions. The tests
record these intentional differences. Changing the backend's integer
geometry scale inside the same callback has deterministic test coverage.

## Window geometry finalization

The reference remains Mutter 51.1 at `9134e3a5869ce232bf95b77519005865747ba603`.
The maintained `gnome-51` tip `5d5d68da8a6146d6c7d419567ef7cfa2baf4e210`
has the same constraint and placement routines.

- Rust now evaluates all five anchored popup placement states. It updates
  the parent origin, selects temporary and pending geometry, checks
  applicability of flip, slide and resize, and stages the next pending
  rectangle. C passes the live window values and writes back the result.
  The Wayland configuration and acknowledgment state remains on the
  window. The [exact-source probe](CHECKS.md#window-constraint-comparison)
  matched 8,192 check and apply phases, including reactive and static
  popups and moves of their parents. Both native compositors passed the
  modal, popup, popup positioning and popup focus stacking scenarios.
  The linked differential helper is private to the Mutter library.
  The native exported-symbol lists and normalized GIR match the reference.
- Directional neighbor selection now uses the same Rust monitor snapshots as
  the other lookup paths. It preserves strict overlap along the shared
  edge and upstream list order when several outputs qualify. In addition
  to the 64,260 existing cases, 7,480 native comparisons matched Mutter
  51.1. All 12 public lookups matched in isolated Shell sessions with three
  virtual outputs, including offset neighbors and a 125% output.
- Rust handles frame and client rectangle conversions for public Mutter
  callers, maps visible and invisible X11 frame borders to surface bounds
  and computes Wayland commit buffer extents. C acquires frame borders and
  applies the resulting values to the existing protocol objects. The
  exact-source probe matched 15,360 cases, including aliasing, negative
  offsets and the IPC maximum-size sentinel. Isolated sessions matched
  the 73-event Wayland trace, 17 mixed-scale XWayland state checkpoints
  and eight XWayland geometry checkpoints at 1024 × 600. Native ELF
  exports and normalized GIR were compared for the four libraries.
- X11 gravity adjustment and the remaining unframing and client-region
  coordinate math share typed Rust frame conversions. The native
  comparison matched 24,576 additional gravity cases, including omitted
  borders and default gravity. All ten live `_NET_MOVERESIZE_WINDOW`
  gravity requests matched the reference on a decorated XWayland window.
- Rust sequences ordinary initial placement from eligibility and monitor
  selection through transient centering, the denied-focus path and the
  automaximize threshold. The adapter supplies the live monitor, window,
  preferences and existing effects. The [placement probe](CHECKS.md#initial-window-placement)
  matched 16,390 exact-source cases with and without XWayland, including
  the strict 80% work-area threshold. Five stacking cases matched across
  the reference and GR8, including multi-monitor placement, mapping
  maximized, restoration and mapping without an active output.
- Rust prepares the initial constraint rectangle, action and fixed axes,
  chooses the popup anchor or window candidate monitor with the original
  fallback order, and computes fullscreen monitor bounds. It also decides
  initial placement, deferred minimization, region requirements and the
  applicability of size, single-monitor, fullscreen visibility, titlebar
  and partial visibility checks. C supplies live effect arguments and
  short-circuits inactive priorities. The exact-source fixture matched
  8,192 cases each of setup, placement applicability and onscreen
  requirements. Neither the per-call values nor the copied workspace
  regions own persistent window state. Both native builds passed the
  25 workflow scenarios and the seven focused placement and popup tests.
  The four exported ELF symbol lists and normalized GIR files matched.

The geometry pipeline already calls `window-geometry.rs` directly for
request preparation and publication. Constraint setup reuses those move
flags and the same rectangle union as Mtk. The popup and initial-constraint
placement steps share the typed anchor rule, and X11 and general resize
share the gravity anchors. Constraint rules use `window-mode.rs` for the
mode predicates shared with the configuration paths.

`window-dispatch.rs` still invokes live window-state effects through C
and rechecks state between those effects. `window-state.rs` calculations
and the move/resize pipeline can use shared Rust types where the data is
already available by value. Combining the effects still requires access
to the current GObject state, window references, compositor and backend.
`gr8-placement.rs` links the modules with private entry points.

Rust owns the startup notification list, polling source, lookup and expiry
order. The public list remains a borrowed `GSList`, and C still supplies
sequence properties, synchronous GObject signals and startup protocol hooks.
Each timeout keeps its snapshot alive during callbacks, rechecks whether
each sequence is still registered and leaves a replacement source active
when a callback clears and repopulates the list. An already-removed entry
has no further removal effects. At `a9b9d117e9`, the maintained `gnome-51`
branch matches Mutter 51.1 for `src/core/startup-notification.c`.
The paired native build exercises xdg-activation, with legacy X11 startup
notification support disabled in the runner configuration.
Rust also owns each sequence's five construct-only strings, timestamp,
workspace and one-way completion flag. The native GObject subclass model,
properties and signal emissions stay in place. Completion publishes the
flag before emission so recursive completion preserves the original state
and event order.

Rust owns the launch context workspace reference and timestamp. It drives
legacy X11 startup notification selection and the fallback sequence for
Wayland. The GIO virtual methods, display environment, application info
and native sequence construction retain their existing adapters. Failure
retains the selected notification and sequence across synchronous completion.
Finalization releases the workspace reference left retained by Mutter 51.1.

`meta-launch-context.c` matches the maintained `gnome-51` tip `a9b9d117e9`
for the inherited launch code. Hosted CI models the optional libsn result
in the archive probe and exercises the fallback in both native backends.

Rust dispatches Wayland activation after checking the target's mapping
state. It prefers a matching protocol token to the startup registry and
uses the low 32 bits of fallback timestamps for unsigned recency checks.
It retains the selected sequence and window through workspace changes,
activation or attention, and completion. Rust also owns the deferred
requests and their copied token keys. Mapped and unmanaged notifications
disconnect the observer and detach the ordered batch before dispatch.
Each drain holds the window through the batch and stops on owner retirement.
The native adapters deliver GObject signals, validate serials and manage
wire resources. The activation source is identical at the Mutter 51.1 pin
and maintained
`gnome-51` tip `a9b9d117e9`.

Rust dispatches the GTK Wayland shell startup and focus requests. A focus
request snapshots workspace and time before completing and removing the
sequence. It then moves and activates the target, or requests attention if
the lookup finds no sequence. The launch notification checks for a
duplicate ID before the timestamp round trip and sequence creation.
`set_startup_id` only completes the matching sequence. The protocol objects
and native callbacks retain their interfaces. The adapter holds scoped
references during effects, skips window effects after retirement, and
avoids sequence creation if the display closes during the round trip.
The three handlers are unchanged in the maintained `gnome-51` tip
`a9b9d117e9` compared with Mutter 51.1.

Rust owns the GTK Wayland shell capability mask and its bound resources.
New bindings receive the current mask after registering. Button layout
changes publish an updated mask from newest to oldest, and unchanged
masks emit no event. The native adapter registers resources and sends
Wayland events. Rust skips a binding retired during publication, even if
a new binding reuses its resource address. Shell finalization removes the
preference listener after native client teardown. Both inherited
capability paths match the maintained `gnome-51` tip `a9b9d117e9`.

Rust owns the Wayland idle-inhibitor phase, session proxy reference,
resource liveness and D-Bus cookie. The owner selects Inhibit, UnInhibit
and retirement in the inherited order. Native code tracks surface and
actor observations and marshals GIO requests. Retirement disconnects the
observers and now releases the proxy reference held by the inhibitor.
A failed GIO reply leaves the inhibitor in its inherited phase, including
when its Wayland resource has been destroyed. The idle inhibitor source
is identical at the Mutter 51.1 pin and maintained `gnome-51` tip
`a9b9d117e9`.

Rust owns the xdg-foreign export registry shared by Wayland v1 and v2.
The registry owns its random source and keys and borrows native exports.
An export borrows its key until removal, and generated handles keep the
inherited format and collision retries. Rust also owns each export's
ordered imports, the optional child and its unmap subscription. It sends
invalidations newest first, unlinks the import, disconnects its observer,
clears its transient relationship and detaches its resource. The native
adapters validate roles, manipulate resources and apply transient changes.
An active retirement retains the export surface and defers final release
until effects return. A nested resource destructor detaches its handle
immediately so the outer retirement can finish using the current state.
The pinned Mutter 51.1 and maintained `gnome-51` revision `5d5d68da8a`
have the same foreign surface implementation.

Rust owns the pending, roleless, actor and cursor frame-callback queues.
Requests append, synchronized merges prepend, and roleless commits
append. Actor transfers append and cursor transfers prepend while
preserving order inside each batch. The queues transfer their intrusive
nodes in place, and the Wayland resource destructor can unlink a node
after any transfer. Rust detaches each callback before sending `done` and
uses a scoped destroy listener to acknowledge retirement during the send.
Disposal destroys queued resources without sending `done`. Native code
still creates the resource, frees its callback allocation, and provides
scheduling and timestamps. The scoped queue operations match Mutter 51.1
and maintained `gnome-51` at `a9b9d117e9`.

Rust owns the compositor's frame-callback surface registry. It preserves
newest-first delivery, duplicate suppression and the native actor and
stage-view eligibility checks. A delivery detaches its exact registration
before emitting, so nested removal or re-registration leaves later work
in the registry. Surfaces unregister on disposal. The migrated functions
also match maintained `gnome-51` at `a9b9d117e9`.

Rust owns the compositor's per-view frame callback sources, their
destroy observers and deadline decisions. Non-native backends deliver
immediately. The native backend preserves immediate delivery for elapsed
or absent deadlines, and coalesces future deadlines on the existing
source. Dispatch disarms before emitting, so a nested update can arm the
next deadline. Retirement disconnects the view observer before releasing
the source, including when a GLib dispatch still holds a reference.
Native code keeps timerfd setup, frame metadata and callback transport.
The original source policy matches maintained `gnome-51` at `a9b9d117e9`.

Rust owns compositor FIFO barrier surface membership through the shared
ordered registry. Native adapters provide actor visibility, primary-view
eligibility and transaction reconsideration. Rust detaches an eligible
registration before that effect and preserves any replacement registered
during dispatch. The inherited barrier functions match Mutter 51.1 and
maintained `gnome-51` at `a9b9d117e9`.

Rust owns the compositor's pending XWayland surface associations. It
matches a created surface to the waiting window and retires its exact
unmanaged observer after the native association. Each registration uses a
weak window reference and pins the window only during effects. Replacing
an ID disconnects the old observer, and a nested replacement survives an
older delivery. Shutdown disconnects the remaining observers. XWayland
still owns immediate lookup, role assignment and focus effects. The
pinned functions match maintained `gnome-51` at `a9b9d117e9`.

Rust owns the compositor's timed transaction queue and each registered
deadline. It rejects duplicate registrations and releases equal
timestamps newest first, matching GLib's sorted queue. Rust detaches a
due entry before native reconsideration, which can apply and free the
transaction. Pending transactions withdraw before teardown. Native
frame scheduling starts after publishing committed surface links, and
FIFO and buffer fences still gate native application. Rust also owns the
default-idle fallback source from maintained commit `180f4ede0e`. It
arms the earliest deadline, including transactions without a frame clock,
and disables the source while the queue is empty. The before-update path
can still release timed transactions. Teardown detaches the source before
finalizing the committed transactions.

Rust owns pending FIFO requests and commit timestamps on each Wayland
surface state. The protocol adapters report errors, and the actor and
transaction paths still consume the flags at the inherited points.
Maintained `gnome-51` commit `55b4d95a85` is ported separately from
ownership. Reset clears the explicit target, and merging cached states
keeps the later of two explicit timestamps. The unpatched 51.1
reference retains a target on reset and ignores source targets on merge. The
live synchronized subsurface probe checks the later cached target and
the accepted replacement target through presentation feedback. The
pinned reference reproduces the duplicate timestamp protocol error on
the reused pending object.
Maintained commit `f4154ec260` also limits FIFO publication to surfaces
with an actor frame clock. Rust applies the guard at the publication
point, and the native adapter queries the surface's current actor.

Rust owns pending Wayland color descriptions and representation fields
for alpha mode, coefficients and chroma location. It overlays each
requested field on the committed and applied state at the inherited
steps. Description replacement and synchronized merge publish the new
reference before retiring the previous GObject. Native protocols still
validate requests and the committed buffer format. The scoped paths
match Mutter 51.1 and maintained `gnome-51` at `a9b9d117e9`.

Rust owns the ordered committed transaction chain for each surface. A
transaction pins its entry surfaces while the queue stores borrowed
identities. Native surface application still precedes each chain advance,
and Rust dispatches successors in the original commit sequence order.
Withdrawal removes the exact queue membership before freeing the
transaction. The surface finalizes its empty owner.

Rust owns local subsurface synchronization mode and the cached transaction
slot. It delegates the parent role query and retains the inherited
synchronous default for an orphaned subsurface. Parent merge, desync and
resource destruction detach the cached transaction before transferring it.
Detaching before parent merge preserves a replacement cached during native
callbacks. The other scoped paths match 51.1 and maintained `gnome-51`
at `a9b9d117e9`.

The live synchronized subsurface comparison covers buffer retirement
while merging cached commits, replacement presentation, callback order
after the parent commit and the cached-state flush on desynchronization.

Rust owns each Wayland transaction entry's surface-state reference and
optional subsurface position. The first commit transfers the pending
reference and publishes an empty state for subsequent requests. Later
commits merge into the queued state and reset the pending object in
place. Merging transactions transfers an entire state when the
destination is empty, otherwise it releases the source reference after
the native payload merge. Retirement releases any remaining buffer use
before unrefing the state. Native adapters construct the GObject,
perform buffer effects and store the popup reposition payload. The
scoped archived paths match maintained `gnome-51` at `a9b9d117e9`.

Rust owns surface membership for each transaction. It retains each GObject
key, reuses existing entries and detaches the source batch in GLib bucket
order before merging. Distinct entries transfer intact. On a collision the
destination absorbs the entry payload, then Rust retires the source key
and entry in the inherited order. The table still uses GLib so equal
application sort keys preserve the inherited input order.

Rust allocates the transaction and retires it once. Committed retirement
withdraws registry membership, surface links and timing before detaching
buffer sources and releasing entry state. Pending retirement needs only
its owned sources and entries. The outer retirement retains the allocation
through native effects and suppresses a nested request to retire it.
The native layout mirror lasts while protocol adapters access its fields.

Rust prepares and publishes Wayland transactions. It inspects the initial
surface snapshot in GLib order, expands placement dependencies after
inspection and takes a fresh snapshot for committed links. The first
surface with the greatest explicit deadline supplies the frame clock.
Rust publishes the transaction and its links before registering the
deadline or reconsidering immediate application. This retains the
previous GR8 order, including timed commits without a frame clock from
maintained `gnome-51`. The unpatched 51.1 path ignored those deadlines.
Native adapters provide per-entry metadata, buffer source construction
and compositor effects.

Rust owns each Wayland transaction's pending buffer sources. Admission
checks for an existing registration, tries the explicit syncobj fence
first when supplied, then falls back to implicit DMA-buf readiness.
Rust retains the admitted GSource and attaches it to the thread-default
context. Dispatch removes the exact source before native transaction
reconsideration. Teardown detaches the registry before cancelling sources
and releasing transaction entries. Native adapters create both fence
types. The archived selection order matches maintained `gnome-51` at
`a9b9d117e9`. GR8 rejects stale dispatch and retains failed attachments
as blockers until teardown.

Rust owns compositor-wide committed transaction membership and shutdown
order. It preserves commit order and constant-time withdrawal of a later
transaction. Shutdown detaches each oldest registration before entering
native destruction, which retires timed membership, buffer sources and
surface state. Committed transactions borrow the registry handle. Pending
transaction disposal can still proceed without accessing the compositor.
The archived insertion and destruction paths match maintained `gnome-51`
at `a9b9d117e9`.

Rust assigns the commit sequence and tracks active dispatch in the
committed registry. Successor tickets are ordered and deduplicated.
The dispatcher revalidates the registration after readiness
checks and suppresses recursive application of an active transaction.
Withdrawal and reuse at the same address invalidate older tickets.
The shutdown drain suppresses new application attempts. Rust checks
timed registration, buffer sources, each surface's chain head, and
FIFO eligibility in the original order. Native hooks lend read-only
actor and FIFO fields and apply the surface payloads. Maintained
`gnome-51` commit `c6c1f2552b` checks the FIFO flags before querying the
actor. The generated blocker decisions match that clause as well as
the 51.1 reference, and the port retains the 51.1 query order.

Rust dispatches hierarchy preparation, surface application and reverse
child synchronization for each committed Wayland transaction. It sorts
the prepared surface snapshot with the inherited comparator. Linux libc
`qsort_r` retains the `qsort` engine and lets the native tree queries
travel with each call. The original comparisons do not give a total order.
The native hooks apply the surface payloads and publish queue successors.
The archived application path matches maintained `gnome-51` at
`a9b9d117e9`.

Rust owns the interactive tile preview mode, its 200 ms source and its
show/hide policy. Native code still selects edge candidates and draws
the preview. The show adapter re-reads the live mode after monitor
lookup, which can publish a diagnostic.

The Wayland fractional-scale binding, destroy handler ID and last sent
scale belong to Rust. The native adapter registers the protocol resource,
finds the preferred monitor and emits the wire event. Rust preserves the
original epsilon and 120-unit rounding. It publishes the scale before
sending and clears the binding before detaching its native user data, so
nested publication cannot restore a stale scale or address a retired
resource. The pinned source matches maintained `gnome-51` at `a9b9d117e9`.

Rust owns the prior Wayland output publication snapshot, including the
borrowed monitor, both strong mode references, layout, transform and the
two scale values. GR8 installs the new snapshot before releasing former
mode references, so a mode finalization callback observes the complete
new publication.

Rust also owns both newest-first output binding lists and drives
`wl_output` events, `xdg-output` events, versioned done events and the final
snapshot commit in that order. Existing native callers borrow the same
GList view. Hotplug still emits `output-destroyed` before clearing the
monitor and withdrawing the global, then the owner unlinks bindings
as it clears their native user data. GR8 skips retired or replaced
bindings in a running phase and stops an older publication when another
publication supersedes it or the output retires. The native adapters
retain the wire details. The inherited paths match the
maintained `gnome-51` tip `a9b9d117e9`.

Rust owns the compositor's active output index and detached hotplug
batches. It retains GLib's traversal order and the original monitor
specification hash and equality. Rebuilds reuse matching outputs and
install the new table before emitting retirement signals for removed
outputs. Each retired table has the original ten-second once source on
the thread-default main context. GR8 cancels pending sources and releases
their globals before the Wayland display is destroyed. Native readers
borrow the active table through a private inline accessor. An output
rebuild keeps its generation across native effects. A synchronous
replacement publishes immediately, and the superseded rebuild stops
reading monitor state and retires its detached tables. A new output
captures its monitor snapshot before announcing the global. The original
rebuild and its adapters match maintained `gnome-51` at `a9b9d117e9`.

Rust owns the per-surface presentation sequence and encodes presented
frame metadata. It preserves per-output frame deduplication, hardware
sequence wrap and the version 1 variable refresh rate rule. Native code
still identifies the output and client bindings, publishes events and
reports the one-time diagnostic. Those functions match `gnome-51` at
`a9b9d117e9`.

Rust owns presentation feedback from the pending request through cached
state merge, applied surface handoff and frame scheduling. Requests insert
newest first. A commit retires superseded feedback before transferring its
own list, including commits with no feedback. Reset and disposal drain
the live list, and native resource destruction unlinks the same record.
Native code retains resource creation, surface references and wire
events. The pending lifecycle matches Mutter 51.1 and maintained
`gnome-51` at `a9b9d117e9`.

Rust owns scheduled presentation feedback by stage view and frame. It
preserves GLib's traversal order, Wayland list splicing, and discard of
older frames on presentation. A monitor change replaces the view table
before retiring old records, and any detached delivery stops presenting
after a nested reset. GR8 disconnects the paint observer from its actual
stage before retirement and handles empty output lists as absent outputs.
Rust also owns the pre-paint waiting surface collection. It shares the
frame callback dispatcher's ordered membership and verifies the current
registration and view generation before moving feedback. Native code
still selects the actor's primary view and performs protocol resource
effects. Upstream `2db9c8996f` also migrates feedback from explicitly
discarded frames. That path needs the maintained Clutter/Cogl
frame-discarded signal, which is absent from the pinned renderer. The
scheduled queue uses Mutter 51.1's original behavior.

Rust owns each pending surface attachment, including the strong buffer
and texture references, the exact buffer resource destroy observer, and
the pending offset. Reset disconnects before releasing the buffer, and
commit disconnects before importing it. An attachment to a null or
destroyed resource still replaces the queued buffer. A synchronized merge
transfers the incoming references and releases the superseded committed
use before dropping the old references. Native code still validates the
protocol requests, imports and applies textures, and accounts for buffer
use and release. The attachment paths include the ownership correction
from `a164c54e63` in both the Mutter 51.1 pin and maintained
`gnome-51` at `a9b9d117e9`. Rust defines the pending offset merge as
32-bit wrapping when the sum exceeds the signed range.

Rust owns ordered pending subsurface placements and the strong child and
optional anchor references held by each operation. A synchronized merge
appends the source operations after the destination and leaves the source
empty. The transaction visits these operations for dependency registration
and geometry application. Reset detaches and retires the operations in
order. Native code still validates protocol requests, updates the
committed and applied GNode trees, and publishes monitor changes. The
placement paths match maintained `gnome-51` at `a9b9d117e9`.

Rust owns the pending buffer scale and transform and the surface's applied
mapping and committed client scale. Synchronized transactions merge scale
and transform independently. The committed scale is recorded before
explicit synchronization validation. Surface application publishes the
transform, then chooses the client scale or the effective XWayland scale
before applying viewport geometry. Output changes also refresh the
effective XWayland scale. Native protocol validation and rendering effects
keep their original order. The scoped source matches Mutter 51.1 and the
maintained `gnome-51` tip `a9b9d117e9`.

Rust owns both pending explicit synchronization points as an inline pair.
The protocol adapter creates the native GObject point when Rust first
needs the slot and updates its timeline and value on repeated requests.
Merge moves the incoming references and clears a previous point when the
new commit omits it. Reset detaches both slots before releasing the old
references. Merge also publishes both incoming slots before releasing
the old destination points, so retirement callbacks see the full pair
and can publish a later request. The native adapters retain validation
and protocol errors, DRM timeline operations, and the buffer release
and transaction readiness effects. The pinned ownership and validation
paths match maintained `gnome-51` at `a9b9d117e9`.

Rust owns the `wp_viewport` resource binding and its destroy handler,
using the same type as fractional-scale bindings. It also owns pending and
applied viewport geometry. Requests keep the 24.8 conversion and native
error priority. Transaction merge selects the latest source and destination
independently, and viewport destruction stages both unsets for the next
commit. Reset clears update flags and retains the raw pending payloads.
XWayland checks destination presence before normalization and preserves the
native old-coordinate reads, Rust publication and new-coordinate effects
in that order. Geometry readers take copied snapshots. The scoped paths
match maintained `gnome-51` at `a9b9d117e9`.

Rust owns pending surface and buffer damage and the pending input, opaque
and background blur region references. It copies request resources,
merges synchronized transactions, clears and resets ownership, and
applies regions in opaque, blur and input order. Native code still owns
the applied region fields and provides Mtk operations, renderer damage
effects and the current XWayland buffer scale. Shared Mtk references
preserve the Mutter 51.1 union semantics for input and opaque regions,
including the native diagnostics on an explicit default update. Blur
retains the latest update, including explicit unset. The scoped paths
match maintained `gnome-51` at `a9b9d117e9`.

Rust converts XWayland points and extents between stage and protocol
coordinates. The native bridge provides the effective scale and an
optional snapshot of the viewport and buffer dimensions. Rust preserves
the single-precision operation order, rotated source axis, Mtk rounding
and signed saturation from Mutter 51.1. A zero extent with a bufferless
viewport axis is defined as zero when the multiplication produces NaN.
The original conversion functions match maintained `gnome-51` at
`a9b9d117e9`.

### Geometry operation identities

| Counter | Advances when | Used to |
| --- | --- | --- |
| `config_serial` | `meta_window_process_config` starts processing a request | Identify the current window-state request and its deferred continuation |
| `geometry_serial` | Move/resize starts, including direct calls, or the backend takes a fresh snapshot for a required response | Prevent an older operation from publishing geometry, unconstrained bounds or `result_rect` after a newer action |
| `geometry_commit_serial` | A Wayland commit enters move/resize with the finish flag | Prevent an older commit from being rebased over a newer commit already handled by the geometry pipeline |
| `layout_serial` | A window enters reconciliation after the monitor manager changes configuration | Invalidate geometry and monitor effects prepared under the preceding output layout |
| `monitor_transition_serial` | The window's main logical monitor changes identity | Preserve monitor notifications through same-monitor nested moves and stop an obsolete monitor transition |

The last four counters now belong to one inline
[WindowGeometryState](mutter/src/core/window-geometry-state.rs). The former C
fields were removed. The window configuration request generation remains
in its existing Rust configuration slot. Start and rebase take a combined
snapshot. The frequent move and monitor predicates use boolean Rust queries
that compare only the generations relevant to that operation.

[UnconstrainedGeometry](mutter/src/core/window-unconstrained.rs) owns the
unconstrained frame rectangle and its validity. Successful current
move/resize publication writes both together. Initial geometry, monitor
relocation, scaling, popup placement, viewport conversion and X11 frame
extents preserve the current validity when updating the rectangle. Native
conversions use stack copies, so no reference into the Rust store crosses
the protocol or backend boundary.

[SavedGeometry](mutter/src/core/window-restore-geometry.rs) owns the saved
maximize and fullscreen rectangles. Wayland and X11 capture the applicable
axes with a single update to the maximize rectangle. The native drag and
scale paths update only the fields they affect. Fullscreen has its own
slot, and a pending `MetaWindowConfig` keeps its own request rectangle.
Scaling preserves the unbounded `INT_MAX` sentinel. Finite results use the
original float precision and truncation, with saturation for values outside
the C integer conversion range.

[BufferGeometry](mutter/src/core/window-buffer-geometry.rs) owns the
canonical window buffer rectangle in stage coordinates. Wayland updates the
size and origin as pairs at their existing commit and placement points.
X11 configuration and viewport rescaling replace the rectangle as a value.
The public `meta_window_get_buffer_rect` still returns a copy. Wayland and
X11 protocol-local state remains with its existing owners.

[WindowIconGeometry](mutter/src/core/window-icon-geometry.rs) owns the
optional icon rectangle. The X11 property path continues to update the
public API when `_NET_WM_ICON_GEOMETRY` is set or deleted. The getter
keeps its override-redirect guard, accepts a null output and leaves the
caller's output untouched when there is no rectangle.

[WindowRequestedGeometry](mutter/src/core/window-requested-geometry.rs)
owns the last X11 `ConfigureRequest` rectangle. Initial X attributes
and subsequent requests update this value. Frame setup and partial
requests read a copy. Coordinates in `WM_NORMAL_HINTS` remain ignored
while the property updates size constraints. X11 diagnostics compose
their temporary `XSizeHints` records from the existing normalized hints
and the Rust rectangle.

Rust owns the last accepted Wayland `xdg_toplevel` minimum and maximum
in client coordinates, and validates new limits against the effective
counterpart when only one changes. Pending requests also belong to Rust.
Surface-state reset clears both pending pairs, and merging overlays only
the minimum or maximum supplied by the incoming state. An explicit zero
pair remains distinct from an absent request. The normalized `MetaWindow`
hints retain their separate lifetime. Native commit processing
still updates geometry before applying minimum, maximum and feature
recalculation in that order. The Rust apply path re-reads the live maximum
after the native minimum effect. The [wire comparison](CHECKS.md#committed-wayland-size-hints)
checks both acknowledged commits and reports the configure pairs that
the `apply-limits` client ignores while waiting to exit.

Rust owns the four live window edge constraints and updates them together
for tiling, maximization and tile matches. The Wayland xdg and GTK
configuration paths and the X11 `_GTK_EDGE_CONSTRAINTS` property read
copies at their original protocol publication points.

Rust owns the last applied Wayland window scale and computes each
transition from that value. The backend still derives the current scale
from the live monitor. Native rescaling, Wayland actor synchronization
and ownership rechecks run before publishing the new applied scale.

Rust owns client-supplied frame extents. Wayland keeps the surface
borders in stage coordinates. X11 retains the difference between an
absent `_GTK_FRAME_EXTENTS` property and a property with zero borders.
Native server-side frame precedence, actor effects and X11 property
decoding remain at their existing boundaries. Frame conversions read
the current border from the Rust owner.

Rust owns the acknowledgment staged in the Wayland surface transaction.
Its optional unsigned serial distinguishes an explicit zero from an
absent acknowledgment. Reset clears the slot, and merging applies only
a supplied acknowledgment. Native commit paths use a copy of the serial
at the original read points.

Rust owns the per-window queue of sent Wayland configurations and the
queue's references to the native configurations. It preserves newest-first
lookup, the original unsigned serial comparison, resize classification
and removal order. Acknowledgment detaches the retired suffix before
releasing native references. Destructors can append new configurations
without borrowing the detached batch. Native code still owns the
configuration objects and wire notifications.

Rust owns the last-sent and last-acknowledged Wayland configuration
references. Publication of a sent snapshot follows the wire message and
precedes release of the displaced reference. This intentionally changes
the original reentry behavior. A destructor now observes the already-sent
snapshot and a nested send keeps the newest wire snapshot. A nested
acknowledgment still applies its geometry before the outer commit
completes. The outer commit publishes and uses its own acknowledged
snapshot, then releases the displaced nested reference.

Rust also owns the deferred Wayland window state-change marker. Only a
deferred move or resize with a state change sets the marker. It persists
through unrelated operations and through a commit without an acquired
configuration. The first commit that actually acquires a configuration
consumes it and adds the backend state-change flag at the original point.
Native code still supplies the move flags and applies the geometry.

Rust owns the last applied XDG window geometry request and the
resolved surface rectangle. Role reset clears both. Clipping and
subsurface bounds remain native. The caller takes a rectangle
snapshot by value and publishes through the Rust owner after
the native warning and fallback paths. Toplevel and popup callers
keep their existing rectangle getter.

Rust owns the pending XDG request in each Wayland surface transaction.
Its merge preserves the stored rectangle when the incoming transaction
only marks geometry dirty. The pending and applied owners exchange
rectangle values inside Rust. Protocol validation and warnings retain
their native order.

Rust owns the pending XDG popup positioner and token and the
receipt after application. Merging transfers the pending request.
The native adapter keeps the `repositioned`, popup configure and
surface configure wire order.

Rust owns the XDG popup's pending grab, active grab handle and
client-dismissal marker. Setup consumes the pending seat and serial
together. Rust also owns the popup grab stack and its client reference,
including outside-click dismissal and keyboard focus selection. Native
Wayland and Clutter services still deliver protocol errors, surface unmap
and focus effects. The dismissed role can observe its linked node until
the native callback returns.

The process-local geometry counters have separate lifetimes from the
Wayland configure serial. Rust rebases a still-required client response against
current geometry if an external constraint supersedes the request.
Wayland supplies the latest geometry scale at both ends of this rebase.
The [integer-scale cases](DISPLAY-CHECKS.md) verify a real 510 × 362
logical buffer at 100% and 200%, with both directions changing inside the
constraint callback. The final frame and buffer retain the nested move at
(520, 330) with size 1020 × 724 after the increase and 510 × 362 after the
decrease, including after acknowledging the follow-up configure.

The previous GR8 build used scale 1 in the rebase snapshot because the
getter was behind an undefined build conditional. On Mutter 51.1 the
equivalent callback invalidated a workspace region used by the outer
constraint. Both directions crashed the reference. The 200% to 100%
backtrace shows the check pass passing a null rectangle to
`mtk_rectangle_could_fit_rect`. GR8's workspace region copies and
freshness checks already protect that pass.

Turning off the 200% output inside the same callback leaves the nested
position on the remaining 100% output, with the 510 × 362 frame and
buffer through the configure acknowledgment. The archived reference exits
with a compositor fault in this removal case as well.

The newer-buffer check flushes a second real client commit at 502 × 348
logical pixels while the first geometry callback is active. The Wayland event source is
non-recursive, so the second request is queued until the first callback
returns. The observed frame settles at the newer size at both scales.
The per-surface FIFO transaction rule also orders application of queued
surface transactions. The pipeline unit test covers a newer commit that
has already entered the Rust path, which this live GSource does not allow
within that callback.

### Headless test determinism

The original GTK fixture used a resize request before mapping. With no
size in the first Wayland configure after an output returned, the GTK
client could acknowledge and commit its 100 × 147 default geometry
before applying that request. The shared fixture supplies a 200 × 200
default before mapping. The XWayland test waits for its decorated frame
to reach the stack tracker. The original size and stack assertions are
preserved for both builds. The updated case passed 16 consecutive traced
runs on each build. GitHub Actions preserves JUnit output for failed
native test attempts, including the Wayland protocol trace.

The mixed-scale interactive resize fixture uses a private monitor
configuration for virtual outputs at 100% and 200%. On both builds the
right-edge resize reached 600 × 200 with the second output as the main
monitor. Removing it during the grab restored the first output and
recomputed the frame to (0, 177) and 349 × 200. Further pointer motion
and grab completion left the frame at (0, 177) and 250 × 200. Protocol
traces show the client buffer scale sequence 1, 2 and 1.

## Remaining state ownership

The first window lifecycle owner holds the nested mapping inhibition count
and decides when to schedule the visibility recalculation. The first
inhibit and final release schedule the original native queue operation.
An unmatched release preserves the existing diagnostic. Wayland and X11
use the same owner without changing either protocol's visibility path.

Rust also owns the first-show auto-maximize request. Waiting for X11
reparenting and waiting on an idle are phases of the same owner. The idle
consumes only its own registration, retains the window through the native
maximize effect, and requests visibility afterward. Unmanage and finalize
cancel the exact GLib source even if the current thread-default context
has changed.

Rust owns Active, Hidden and Suspended, the nested suspension inhibitor
count and the timeout in one window owner. Entering Hidden attaches the
timeout before notification. Returning to Active claims the former
source, emits the notification, then cancels that source. This preserves
the native notification order and lets a synchronous handler schedule
a new Hidden timeout. Unmanage and finalization retire the live source.

Rust also owns the Wayland backend's last suspension observation. A
changed observation triggers the existing resend path. The path reads
the current observation after cloning the prior configure, since a
native callback can update it during the clone. The common window
suspension state and each outgoing configure payload keep their own
lifetimes.

Rust owns the per-window scheduling marker for visibility and geometry
work. The marker reserves requested bits before native queue insertion.
Visibility completion clears its bit before publication. A successor
queued by `window-visibility-updated` therefore remains visible to a
synchronous flush from a second raise. The native raise retains the
window across the flush and continues stacking only for a managed window.

Rust owns the display's pending visibility and geometry queues and
their MetaLater registrations. Each dispatch detaches its batch and
clears the registration before native effects. The batch retains live
window references until completion. Reentrant scheduling starts another
batch. Display close retires both queue registrations while the native
MetaLaters dispatcher is still alive.

Rust owns compositor registration, visibility and the pending
presentation effect of each window. It publishes visibility before the
native actor effect and retains a replacement effect submitted by a
nested callback. The native adapter pins the window, compositor and
actor for each effect. Compositor and protocol calls, workspace and
focus handoffs, and actor animations continue through their existing
interfaces. The privileged cursor-hotplug fixture now observes the
actor's public visibility while waiting for the test window.

Rust owns first-show eligibility, the launch timestamp and its
presence, and the choice of immediate or deferred focus after the
backend time roundtrip. An explicit zero launch time retains its
original meaning. The owner consumes first-show eligibility before
the native roundtrip and checks that the target and display are still
live before dispatching focus. Native type and placement eligibility
and timestamp comparison still run through their original callers.

Rust owns each window's strong transient parent reference and lazily
allocated array of borrowed children. Both links are published before
releasing the former parent. A reentrant change can replace the current
relationship, and the superseded caller skips its remaining work.
The setter rechecks for cycles after the native backend hook and
reads the active parent for workspace scope after focus effects.
Unmanage retains the relationship during the `unmanaging` and
`unmanaged` signals and retires it afterward. The existing public
parent getter and borrowed child-array contract remain available.
The paired XWayland [close fixtures](CHECKS.md#transient-window-relationships)
wait for native events before checking the post-close relationship.

Rust drives the window teardown phases from claiming the existing
`unmanaging` flag through the final release of the managed reference.
The native adapter still delivers both lifecycle signals and runs the
Wayland or X11 unmanage method. It reads the active workspace after
the focus diagnostic. GR8 claims before the first diagnostic so the
same window cannot be retired twice. The native Wayland role can clear
an already-claimed window binding through its existing cleanup path.
Attached dialogs and the old logical monitor stay alive across their
notifications. Synchronous display shutdown during an unmanage callback
remains a separate lifetime case because both operations share display
resources.

Rust decides workspace visibility and native presentation readiness.
The adapter supplies desktop-role ancestry, minimized ancestry, Wayland
buffer presence and XWayland frame readiness. The show-desktop
diagnostic and the postponed and bufferless paths keep their original
order. The GObject and protocol resources retain their existing owners.

Rust orders window construction publication. Native code still owns the
stack, compositor actor and signal. The Rust presentation owner is updated
after adding the actor and before thawing the stack. The Wayland and X11
call sites keep their original window-created timing. The native first-show check observes the actor after insertion.
Destruction during insertion requires a dedicated lifecycle case.

Rust owns each window's external constraints and their retained snapshot.
It preserves the GLib key order and checks operation and workspace freshness
before each native callback. A constraint removed during the solve stays
alive through the snapshot and is skipped when the registry no longer
contains it.

Rust owns the title and both WM_CLASS strings. The native adapter
uses the current borrowed title to format the diagnostic description
before notifying observers. The pinned setter defers writing the instance
when the class changes. Maintained gnome-51 updates both before notifying.

Rust owns window roles, tags and accessibility bus names and object paths.
The native getters return borrowed nullable strings in the same form.
Accessibility notifications publish the bus name before the object path,
and the second field is compared with its live value after any callback.

Rust owns one canonical size-hint record per window. It normalizes X11
increments, aspect ratios and gravity, and applies Wayland minimum,
maximum and scale changes. Core, compositor and backend callers take
copied snapshots. Rust publishes the complete record before emitting
diagnostics, so a nested update can replace it.

Rust owns the window's close dialog, response connection and exact GLib
retry source. Mutter's plugin still creates, shows, hides and focuses the
dialog. Liveness notification precedes recovery, and `unmanaging` precedes
dialog release. The maintained `gnome-51` tip `a9b9d117e9` retains
the 51.1 close-dialog paths. The ordinary plugin effects match the reference.
GR8 clears the old retry before invoking show, so a response during show
can schedule a new retry. Retirement prevents callbacks from a retained
dialog and holds the object through an in-progress native hook.
The native proxy supplies one static service table, so standalone
differential probes can link the Rust object with GLib and GObject.

Rust recalculates window features and skip-taskbar/pager policy. The same
native fields remain canonical for inherited callers. The adapter publishes
the current flags before a native screen/work-area query or notification
and reads them again after callbacks. This preserves the sequence of
skip-taskbar notification, sticky workspace update, X11 action update,
resize notification and frame invalidation. GR8 ends the dispatch if a
callback unmanages the window. The maintained `gnome-51` tip
`a9b9d117e9` retains the pinned 51.1 policy.

Rust selects the ICCCM state and orders the EWMH state and action atoms
from the live X11 fields. The native adapter writes client and frame
properties. After the state write, Rust reads the current fullscreen
selection and sequences the optional monitor property and GTK edge
update. The `gnome-51` tip `a9b9d117e9` retains the pinned 51.1
publication functions. Runtime verification is pending in GitHub Actions.

Rust dispatches incoming `_NET_WM_STATE` requests. It keeps Mutter's
atom precedence and reads each matched operation's current values after
the preceding effects. The ABOVE toggle still checks demands-attention.
Both maximize axes still use horizontal maximization for toggle, and
skip toggles use the published feature flags. The existing native window
effects use their current owners. GR8 ends a request if the window or its
X11 display retires during a native effect. The pinned source and the
maintained `gnome-51` tip `a9b9d117e9` have the same request branch.

| Native owner | Storage and lifetime | Candidate Rust boundary |
| --- | --- | --- |
| [MetaWindow](mutter/src/core/window-private.h) | The abstract GObject is shared by Wayland and X11 subclasses. It owns the live config GObject, monitor references and preferred monitor ID. Rust owns mapping inhibition, suspension, first-show maximization, compositor presentation, geometry generations, live edge constraints, the unconstrained, buffer, icon, saved restore and last X11 request rectangles, and the Wayland subclass configure queue. Rust owns normalized size hints. Placement state, focus and workspace flags remain native. The subclasses still own the native surface or X11 and frame state. | Move the remaining geometry providers in independent slices. Keep native virtual methods and C-facing accessors during the protocol ports. Keep workspace identity and focus changes transactional across objects. |
| [MetaDisplay](mutter/src/core/display-private.h) | Owns the workspace manager and drives registries, scheduled window operations, stack and selection. Rust owns the bounded focus transaction, observed focus and pointer identities, tracked input sources, display timestamps and repaint registrations. | Move native display registration and teardown in later slices, preserving the managed window identities and backend handoffs. |
| [MetaWorkspace](mutter/src/core/workspace-private.h) | Rust owns the membership and MRU indexes, immutable work-area snapshots and builtin struts. The workspace borrows its manager and display. | Carry the managed-window lifetime contract through the registration and unmanage ports. |
| [MetaWorkspaceManager](mutter/src/core/meta-workspace-manager-private.h) | Rust owns the ordered collection, its active identity, layout and independent activation, lifecycle and work-area generations. The GObject holds the scoped activation adapter and retires the detached workspace links. | Keep activation and object retirement coherent as the window lifecycle and compositor handoff move to Rust. |

Port the display focus transaction and the window geometry store in
independent slices. Keep membership and manager collection changes paired
across their notification boundaries.
Leave the backend objects for separate ports once the common owners are
stable. Pin C objects required for an individual effect, release the Rust
borrow before callbacks, and revalidate the same generation after reentry.

Rust owns the six GTK application and D-Bus identity strings. The public
nullable getters borrow the current strings. XWayland replaces and
notifies on each property reload, including repeated values and deletion.
Wayland publishes the batch through the original frozen GObject
notification queue and notifies only for changed values. Finalization
releases the six strings in the inherited order. The maintained
`gnome-51` tip `a9b9d117e9` keeps these setters and reloads from 51.1.

Rust owns the nullable sandboxed application ID and resolves it during
window construction. A successfully loaded Flatpak key file takes
precedence over the Snap security label even when the file has no ID.
Native readers keep the same procfs paths and GLib file and key handling.
The public getter borrows the string until its replacement or window
finalization. The resolver is unchanged between Mutter 51.1 and the
maintained `gnome-51` tip `a9b9d117e9`.

Rust owns the X11 `_MUTTER_HINTS` string with the window annotations.
The native property reader passes through the decoded text. Byte-for-byte
equality determines whether the existing `mutter-hints` notification
is emitted. The public nullable getter still borrows the current value.
GR8 releases a remaining hints string during window finalization, fixing
an omitted release in the pinned original. The reload policy is unchanged
at the maintained `gnome-51` tip `a9b9d117e9`.

Rust owns the explicit window startup ID and gives it precedence over the
XWayland group ID. The assignment policy chooses the original explicit ID
or legacy WM_CLASS path, then applies the startup workspace and timestamp
only when they are still missing. Native lookup and completion retain their
GObject contracts. The adapter pins the window, display, selected sequence
and a scoped copy of the ID across callbacks. The three inherited entry
points match the maintained `gnome-51` tip `a9b9d117e9`.

Rust also owns X11 group references, membership and both group metadata
strings. The weak per-display leader index stays independent of the group
owner. XCB attributes and property loading retain their order, including
constructor failure before registration. Final release unregisters the
leader before freeing client machine, startup ID and group storage. The
public group list returns an independent container with borrowed windows.
The layer pass traverses the owner’s rows while the stacks are frozen and
uses a separate list when thawing can emit signals.

Rust owns the X11 window's client-machine string and cached remote state.
The reload replaces the name, reports the diagnostic, then consults the
local hostname only for a present client name. The title policy preserves
the byte-bounded truncation check before any remote decoration. The native
adapter retains translation, X11 text decoding and visible-title property
updates. Wayland keeps reporting a local window. The policy is unchanged
between Mutter 51.1 and the maintained `gnome-51` tip `a9b9d117e9`.

Rust owns the XWayland window's ICCCM client leader and session client ID.
It checks the window's `WM_CLIENT_LEADER` first, then asks the native
transient walk for its first leader. A leader without `SM_CLIENT_ID` still
suppresses the workaround that reads an ID from the window itself. Native
XCB readers retain the property types and Latin-1 bytes, and later property
changes retain the original diagnostics. The maintained `gnome-51` source
matches Mutter 51.1 for these paths.

## Display state map

| State | Current ownership and boundary |
| --- | --- |
| Focus generation, emission scope and pending publication | [DisplayFocusState](mutter/src/core/display-focus-state.rs) owns all three values in aligned inline storage initialized and finalized by the display. The former C fields were removed. The dispatcher reads the live Rust generation after each native effect. |
| `focus_window` and backend focus | [DisplayFocusState](mutter/src/core/display-focus-state.rs) owns the observed window identity and updates it with the pending notification. C readers use the existing transfer-none `meta_display_get_focus_window` accessor. Native dispatch still holds temporary references to old and new targets. Backend handoff uses the Wayland seat or X11 focus and can synchronously reenter. |
| `last_focus_time`, `last_user_time` | [DisplayTimestamps](mutter/src/core/focus-activation.rs) owns both values, replaces their C fields, and handles focus timestamp selection and advancing user time. [Wayland activation dispatch](mutter/src/wayland/activation-dispatch.rs) compares the user timestamp as an unsigned value. X11 policy retains its distinct wraparound comparison. |
| Pending pointer-rest source and target | [PointerRest](mutter/src/core/pointer-rest.rs) owns the pending registration. Its GSource retains the Rust payload, including the sampled position and optional strong window reference. The former C source ID and payload were removed. |
| Pointer-window observation | [ObservedWindow](mutter/src/core/observed-window.rs) owns the observed pointer target and its unmanaging handler. The display attaches and disconnects the signal. |
| Sticky mouse focus | [StickyMouseFocus](mutter/src/core/sticky-mouse-focus.rs) owns the separate target observer, position sample, accumulated distance and idle source. It holds a reference to the actual `GSource`, detaches only the source that completed, and retires the idle before the display emits its closing signal. |
| Pending autoraise source and target | [AutoraiseState](mutter/src/core/display-autoraise.rs) owns the source ID and observed window together. The former C fields were removed. The display binds the native Mtk timer and window unmanage cancels it. Only the matching source and target can consume a registration before any stack or pointer effects. |
| Deferred grab focus | A separate [ObservedWindow](mutter/src/core/observed-window.rs) owns the deferred target and its unmanaging handler. GObject delivers the signal and performs the focus effect. The [X11 backend](mutter/src/x11/window-x11.c) owns its separate WM_TAKE_FOCUS and delayed default-focus path. |
| Deferred work areas and fullscreen coverage | [RepaintLaters](mutter/src/core/display-repaint-laters.rs) coalesces each phase and clears the running registration before the original effects. Close detaches both registrations in work-area then fullscreen order. The native `MetaLaters` dispatcher keeps the original phases. The work-area diagnostic now runs after registration so a logging callback observes the pending phase. |
| Window identities | Rust allocates the process-wide stamp and capture ID and the per-display stable sequence. [WindowStamps](mutter/src/core/display-window-stamps.rs) maps each immutable stamp to a borrowed managed window and removes it between `unmanaging` and `unmanaged`. Window enumeration and XID lookup keep their native interfaces. |
| Wayland window registry | [WaylandWindows](mutter/src/core/display-wayland-windows.rs) owns the managed Wayland membership set. Enumeration uses a temporary identity snapshot, applies existing visibility filters, sorts by pointer, removes aliases and applies the optional stable MRU sort. The X11 index retains its original ownership and participates in the same enumeration. |
| Startup notification registry | [StartupSequences](mutter/src/core/startup-sequences.rs) owns the borrowed GSList, its object references and polling source. The GObject and protocol adapters still supply sequence fields, signals and the native timer. |
| Wayland activation tokens | [Rust](mutter/src/wayland/activation-registry.rs) owns the app ID, committed key, startup sequence reference and signal handles, and the seat, serial and surface observation. Each Wayland resource and the registry independently retain the token and share one immutable key. The native adapter manages listener links, validates serials and emits events. |

Wayland publishes a startup sequence, sends the token event to the live
issuer and registers the token in the inherited order. Completion removes
the startup sequence first, then retires the same registration if it
survived its observers. Expiry retires the token and leaves sequence
removal to startup polling. The original code and the maintained
`gnome-51` tip `a9b9d117e9` use the same order. GR8 releases an uncommitted
token when its resource goes away and retains the native request data for
a live issuer after token retirement. Retirement still disconnects the
sequence handlers. The deferred activation queue is independent.

Replacing the requesting surface detaches its former destroy listener
before attaching the same link to the new surface. Native checks still
try keyboard authorization first, then the seat grab. Rust preserves the
first committed key if another commit finishes a native round trip in
the meantime. The native bridge posts the existing already-used error.

The display runs the GObject effects. The Rust emission scope stores only
the prior flag across the callback.
Native adapters retain the display and target and pass live closing and
target facts back to the dispatcher. The Rust owner compares them with
its generation and coalesces property notifications. The internal C
focus-generation accessor remains available for workspace and window
operations. See the [focus comparisons](CHECKS.md#focus-in-the-native-comparative-ci).

Startup seeds the two clocks from the same native round trip. Focus publishes
its timestamp after reserving the request and before the idle effect. The
window updates its own user time and then the display clock before sending
the property notification. Timestamp recovery reads the user clock again
after the focus diagnostic, which can reenter. Native code still owns the
round trip, window traversal and notifications. The maintained `gnome-51`
revision `a9b9d117e975d493e3a649ca0d55d6e8e5507c7b` has the same display
and backend timestamp contracts as the 51.1 reference.

Pointer-rest claims a replacement before removing the old source. A weak
notification caused by dropping the old target can queue a newer request.
The newer request keeps the slot and the superseded allocation is released
without being attached. Shutdown retires the slot before native removal.
Mtk attaches and removes sources on the same thread-default compositor
context. This migration retains that context contract.

Sticky mouse focus still samples the native Graphene distance and attaches
its idle to the compositor's thread-default context. Source cancellation
uses the owned identity, so a change to the current thread-default context
does not redirect cancellation. A nested idle replacement survives the
outer callback's completion. Retirement prevents idle work during display
teardown.

Deferred focus keeps the original `META_CURRENT_TIME` request on grab
release. It disconnects the observer when replacing a target or unmanaging
it. The release callback still clears the live slot after the native focus
effect. Replacing the slot synchronously inside that focus effect is outside
the tested transition sequence.

Rust owns the delayed X11 default-focus chain, its managed candidates,
signal handlers and timeout identity. The native adapter still sends
`WM_TAKE_FOCUS` and supplies the backend timestamp. The chain retires
its handlers and timeout when focus changes or its owner closes.

Rust owns the X11 Sync alarm index. The index copies the XID and borrows
the native counter until unregister. Xlib still creates and destroys the
alarms, and native code dispatches the counter callbacks.

Rust owns pending display pings, their window and serial lookups, and
timeout registrations. Pong, expiration and unmanage retire the live
entry before native effects. Native backends send the requests and
publish window liveness.

Rust owns the display's active event timestamp and Clutter filter
registration. Dispatch retains the original timestamp visibility and
reset rules. The native filter and X11 event handlers still interpret
the events.

Rust owns the requested and observed X11 focus XIDs, request serials
and dispatch origin. Native code still sends X requests and publishes
EWMH state. Focus publication retains its native objects through
callbacks and checks the target before using it after the roundtrip.

Rust indexes X11 groups by their leader XID. Native groups retain
their references, member ordering and public list contract.

Rust owns expected X11 unmaps, outstanding reparents and the
focus-restoration latch. X11 still issues frame operations and applies
focus, geometry and withdrawal effects in their original order.

Rust owns the XSync watchdog and the lifetime token for each window
or frame counter. Timeout and acknowledgment preserve the native
thaw order. Processing stops if thaw retired the counter.
The same owner tracks the signed current and wait serials, extended
mode and synchronization disablement. Acknowledgment re-reads live
state after thaw. The owner also tracks queued frame records, last draw
time and whether drawing is pending. Rust assigns, selects and retires
records in native newest-first order. Xlib still supplies the clock and
sends the DRAWN and TIMINGS messages. Delivery stops on retirement.

Rust owns per-window struts. It publishes the complete snapshot after
the native property read and invalidates a superseded update during
reentry or teardown. X11 decoding and work-area notifications stay native.

Rust owns the managed XID table and copies client, frame and user-time
alias keys. It retains GLib's bucket traversal for display disposal.
Native code keeps one reference per alias while unmanaging the snapshot.
Public window enumeration still sorts and deduplicates windows.

## Rust source by component

The inventory counts nonblank physical lines in Git-tracked, first-party
source, including maintained headers and comments. It includes the inherited
GNOME code in the denominator. It excludes vendor code, generated files,
test and example directories, top-level Rust test items and build artifacts.
The [source selection](checks/migration-inventory.rs) defines the component
boundaries and language extensions. This is a source inventory. The status
table and comparison results track behavioral coverage.

Run this from the repository root after staging new source files. Update the
table together with each accepted port.

```sh
rustc --edition 2024 checks/migration-inventory.rs -o build/migration-inventory
build/migration-inventory
```

<!-- rust-inventory:start -->
| Component | Rust | Other source | Rust share |
| --- | ---: | ---: | ---: |
| Mtk | 650 | 2889 | 18.37% |
| Mutter core and backends | 22266 | 220008 | 9.19% |
| Clutter | 0 | 89892 | 0.00% |
| Cogl | 0 | 59876 | 0.00% |
| Mutter utilities and devkit | 0 | 9561 | 0.00% |
| Shell and services | 0 | 92282 | 0.00% |
| St | 0 | 48576 | 0.00% |
| GNOME Extensions tool | 0 | 2970 | 0.00% |
| Shell developer utilities | 0 | 916 | 0.00% |
| GR8 Settings | 472 | 0 | 100.00% |
<!-- rust-inventory:end -->

## Maintenance and release gates

- Before each port, compare the pinned component with the maintained GNOME
  branch. Record relevant upstream fixes and translate them into regression
  tests in ported areas. Review license changes before importing.
- Retain the C path until the Rust result and affected callers have passed
  comparison. Rebuild and replay the same scenarios after removing it.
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

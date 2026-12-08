# GR8 progress checkpoint

## Current checkpoint

- Previous hosted-green checkpoint: `e395c516a79b506f3eb12b436d846dbb0911c903`.
  [GitHub Actions](https://github.com/pluseight8/GR8/actions/runs/48070520325)
  passed both jobs for the subsurface cache and transaction entry
  ownership, application order and surface membership.
- Display State Ownership is the active stage. Window and workspace
  lifecycle work continues at the display, compositor and shell boundaries.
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
- The saved maximize and fullscreen restore rectangles now belong to Rust.
  The local differential probe matched 8,192 capture and scale cases.
  The workspace passed 101 Rust tests, including finite out-of-range
  scaling and preservation of the fullscreen rectangle. Both builds passed
  15 native scenarios, including drag, resize and restore across outputs.
  The isolated Shell Super and workspace swipe checks matched the reference.
- The canonical buffer rectangle now belongs to Rust. The public getter
  still returns a rectangle by value through its native out parameter.
  The workspace passed 103 Rust tests. The native suite passed 17 selected
  scenarios per build, including subsurface, viewport and confinement.
  All five Shell buffer and scale cases passed, and the Super and workspace
  swipe checks matched the reference.
- Pointer-window observation now uses the same Rust owner type as deferred
  grab focus in a separate slot. The native fixture checks replacement and
  removal of an old observer target on Wayland and XWayland. Six selected
  native scenarios passed on both builds, the full differential probe step
  passed, and the isolated Shell Super and workspace swipe checks matched
  the reference. The root workspace passed 98 Rust tests.
- Sticky mouse focus now owns its target observer, position sample,
  accumulated distance and idle source in Rust. Exact GLib comparisons
  cover nested source replacement, close and a context change. Six native
  focus cases passed on both builds, the full differential probe step passed,
  and the isolated Shell Super and workspace swipe checks matched the
  reference. The root workspace passed 104 Rust tests.
- The observed keyboard focus window now belongs to the Rust transaction.
  The getter still transfers no ownership. The local comparison exercised
  20 Wayland and XWayland focus sessions. Eight native cases passed on each
  build, the ELF/GIR and full differential probes passed, and the workspace
  passed 105 Rust tests. Both isolated Shell sessions mapped Settings over
  XWayland and matched the Super and workspace swipe results.
- Each workspace now owns its membership and MRU indexes in Rust. Moves
  update both before notifications. The observer derives the expected order
  after each of 128 generated operations on Wayland and XWayland. Native
  snapshots pin windows while callers cross synchronous effects.
  The root workspace passed 108 Rust tests. Both builds passed 14 selected
  Meson cases and 24 live sessions in total, with four ELF/GIR comparisons
  and the full source-exact probe step. The isolated Shell Super and
  workspace swipe checks matched the reference.
- The ordered manager collection and active workspace now share the same
  Rust owner. The public borrowed GLib list keeps its canonical nodes.
  The local differential probe passed 128 sequences of 40 operations and
  covered mutations during notifications. The workspace passed 109 Rust
  tests. Both builds passed 19 selected Meson cases and 24 live membership
  sessions in total with four ELF/GIR comparisons. The lifecycle and
  work-area observers also exercised virtual output scale and reentry.
  The isolated Shell Super and workspace swipe checks matched the reference.
- Rust owns the optional window icon rectangle. The workspace passed
  110 Rust tests. The exact-source probe matched 2,048 generated sequences,
  and a real XWayland client set, replaced and deleted the property on both
  builds. The observer checked the public getter with and without an output.
  Five native scenarios passed on each build with four ELF/GIR comparisons.
  The isolated Shell Super and workspace swipe checks matched the reference.
- Rust owns nested mapping inhibition and the transitions that request
  visibility recalculation. The workspace passed 112 Rust tests. The
  exact-source probe matched 131,072 ordered observations including the
  state read from inside the queue adapter. Each build passed the four
  mapped-inhibition subtests, plus Wayland and XWayland interoperation
  and workspace removal while unmanaging. Four ELF/GIR comparisons passed.
  The isolated Shell Super and workspace swipe checks matched the reference.
- The last X11 ConfigureRequest rectangle now belongs to Rust. The
  2,048 generated tests verify its independence from normalized size
  hints. The live property-reload and position-only request sequence
  matches the pinned compositor. The workspace passed 113 Rust tests.
  Five native scenarios passed on each build with four ELF/GIR matches.
  The isolated Shell Super and workspace swipe checks matched the reference.
- Rust owns the two deferred display repaint registrations. Their probe
  matched 49,152 ordered requests and dispatches and checked teardown.
  The native work-area observer verified one notification for a batch
  followed by a separate frame scheduled from the callback. The workspace
  passed 115 Rust tests. Both builds passed 14 native cases and four
  ELF/GIR comparisons. The isolated Shell Super and workspace swipe
  checks matched the reference.
- Rust owns first-show maximization across reparenting and idle phases.
  The exact-source probe matched 16,384 ordered observations and
  separately verified that cancellation removes the source after a
  change of thread-default context. The workspace passed 116 Rust tests.
  Each build passed six native scenarios, including first-show
  maximization on Wayland and XWayland. Four ELF/GIR comparisons passed.
  The isolated Shell Super and workspace swipe checks matched the reference.
- Rust owns the display's managed-window stamp map. The native comparison
  checked the transition from visible during `unmanaging` to removed by
  `unmanaged` on Wayland and XWayland. The archival test matched 32,768
  operations including duplicate and missing entries. The workspace passed
  118 Rust tests. Both builds passed 14 native cases and four ELF/GIR
  comparisons. The isolated Shell Super and workspace swipe checks
  matched the reference.
- Rust owns accepted Wayland minimum and maximum sizes. The exact-source
  probe matched 16,384 ordered commit operations. The workspace passed
  121 Rust tests, including re-reading the maximum after a synchronous
  native minimum callback. Both builds passed six native scenarios and
  four ELF/GIR comparisons. Five integer-scale Shell geometry traces,
  including output removal, matched the previously verified GR8 traces.
  The isolated Shell Super and workspace swipe checks matched Mutter 51.1.
- Rust now owns both pending Wayland size pairs, including reset and
  partial merge across surface-state transactions. The exact-source
  probe also covers these operations and distinguishes absent hints
  from explicit zeroes. The workspace passed 122 Rust tests.
  The native comparison matched 21 and 11 protocol events in the two
  size-limit scenarios, with configure and acknowledgment linked by
  their serials. Six native cases passed on each build with four
  ELF/GIR matches. The isolated Shell Super and workspace swipe checks
  matched the reference.
- Rust owns window suspension state, inhibitors and the timeout.
  The exact-source probe matched 16,384 ordered observations. A directed
  case checks that a transition scheduled during notification keeps its
  new source. The workspace passed 123 Rust tests. The Wayland comparison
  matched 140 protocol events including 32 acknowledgments, and the
  XWayland observer matched eight states through close. Both builds
  passed six native cases and four ELF/GIR comparisons.
  The isolated Shell Super and workspace swipe checks matched the reference.
- The pending size-hint change made the accepted owner copyable. The
  redundant Rust storage finalizer is removed. Native Wayland resource
  finalization still runs and the Arch build no longer emits
  `dropping_copy_types` for the owner. The
  [pending owner's hosted check](https://github.com/pluseight8/GR8/actions/runs/47880370930)
  and the [following suspension check](https://github.com/pluseight8/GR8/actions/runs/47881365183)
  treated the warning as an error. The follow-up removes the call
  and its hosted Rust job passes. That follow-up's native run encountered
  the inherited XSync draw-time warning in `unminimize` on both builds.
  The affected native job was rerun for comparison.
- The `unminimize` fixture now waits for all views to present the
  maximized XWayland window before hiding it. Both builds run the same
  existing geometry and stacking assertions. On isolated native builds,
  each side passed 12 repetitions with animations disabled and one
  animated diagnostic after adding the fence. The composed main-tree
  verification also passed six repeats and one animated run per build.
- Rust owns managed Wayland membership. The differential probe matched
  65,536 lists and the mixed client observer checks Wayland and XWayland
  through the same public enumeration. The workspace passed 125 Rust tests.
  Both builds passed 14 selected native cases and four ELF/GIR matches.
  The isolated Shell Super and workspace swipe checks matched the reference.
- Rust owns the live edge constraints for tiling and maximization.
  The existing window-state probe checks the stored snapshots. XWayland
  matched five property values, and the Wayland tiling trace matched 21
  xdg configuration messages and 42 GTK message shapes. The workspace passed
  126 Rust tests. Both builds passed seven native cases and four ELF/GIR
  comparisons.
  The isolated Shell Super and workspace swipe checks matched the reference.
- Rust owns the last applied Wayland scale. The exact-source probe
  matched 16,384 ordered scale operations and the workspace passed
  127 Rust tests. The monitor-derived scale remains a live backend
  query while the applied scale records completed window effects. Seven
  native scenarios passed on each build with four ELF/GIR matches.
  Five isolated Shell integer-scale cases matched the previously
  verified GR8 traces. The isolated Shell Super and workspace swipe
  checks matched Mutter 51.1.
- Rust owns custom window frame extents and the X11 property-presence
  state. The original C comparison covers 12,288 ordered steps. The
  workspace passed 129 Rust tests. Both builds passed nine selected
  native cases and four ELF/GIR comparisons. Five live XWayland property
  observations and the five isolated Shell scale traces matched.
  The isolated Shell Super and workspace swipe checks matched the reference.
- Rust owns the per-window queue marker. The differential probe matched
  65,536 scheduling decisions, and the Wayland and XWayland observers
  confirmed that a nested visibility request survives synchronous flush.
  Both builds passed 12 selected native cases and four ELF/GIR matches.
  The workspace passed 130 Rust tests. The isolated Shell Super and
  workspace swipe checks matched the reference.
- Rust owns both display queues and the native registration identities.
  The original C probe matched 16,384 operations. The workspace passed
  131 Rust tests, including cleanup of an extracted batch. Both builds
  passed 14 native cases and four ELF/GIR comparisons. Their mixed
  Wayland and XWayland sessions matched the hide batch and the show
  batch scheduled from its callback. The isolated Shell Super and
  workspace swipe checks matched the reference.
- Rust owns the pending Wayland acknowledgment. The source probe covers
  24,576 ordered request, merge and reset operations, including an explicit
  zero serial. The live probe pairs each acknowledgment's serial with
  its configure and compares the associated surface commits. It matched
  54 normalized events. The workspace passed 132 Rust tests. Both builds
  passed eight selected native cases and four ELF/GIR comparisons.
  The isolated Shell Super and workspace swipe checks matched the reference.
- Rust owns the per-window Wayland configure queue and its native
  references. The source probe matched 2,048 sequences of four
  acknowledgments and their release effects, including a reentrant
  insertion. The native wire check matched 54 events. Both builds
  passed 11 selected cases and four ELF/GIR comparisons. The Rust
  workspace passed 133 tests. The isolated Shell Super and workspace
  swipe checks matched the reference.
- Rust owns both Wayland configure snapshot references. The native
  weak-notification fixture matched the ordering before the wire send
  and during acknowledgment. It verifies an intentional change after
  the wire send. A callback sees the outer sent snapshot and its later
  nested send remains current. Both builds passed 11 selected native
  cases and four ELF/GIR checks. The workspace passed 133 Rust tests.
  The reference wire comparison matched 54 events. The isolated Shell
  trace matched 73 protocol and GObject events against the previous GR8
  revision. Super and workspace swipe checks matched the reference.
- Rust owns the deferred Wayland window state-change marker. The
  source probe matched 2,048 sequences of six move and commit operations
  and checked that the flag is consumed only when a configure is
  acquired. Both builds passed 11 selected cases, four ELF/GIR
  comparisons and the 54-event wire comparison. The workspace passed
  134 Rust tests. The isolated Shell trace matched 73 events against
  the preceding GR8 revision, and Super and swipe checks matched the pin.
- Rust owns compositor registration, visibility and pending presentation
  effects. A newer reentrant effect remains queued after the outer
  publication finishes. Native adapters retain the active objects for the
  duration of the effect. The reference probe matched 12,288 generated
  operations. Both builds passed 15 selected native scenarios, the mixed
  Wayland and XWayland queue trace, and four ELF/GIR comparisons. The
  workspace passed 136 Rust tests. The isolated Shell Super and swipe
  checks matched the reference. The privileged KMS cursor test compiled
  on both builds, with runtime coverage still pending.
- Rust owns first-show eligibility, the launch timestamp and immediate
  or deferred focus routing. The timestamp keeps explicit zero distinct
  from an absent hint. A target that disappears during the native time
  roundtrip receives no superseded focus request. The source probe
  matched 8,192 operations. Four native sessions matched the focus,
  nested raise and shown signals, including under the hosted workflow's
  first-show commands. Both builds passed 15 selected native scenarios,
  the mixed queue trace and four ELF/GIR comparisons. The workspace passed
  137 Rust tests. The isolated Shell Super and swipe checks matched.
- Rust owns both directions of transient window relationships. The
  archived probe matched 12,288 operations. The GObject reentry
  fixture confirms that no superseded parent controls workspace
  scope. Native Wayland and XWayland observers matched link lifetime
  during unmanage and after retirement. The workspace passed 137
  Rust tests. Both builds passed 19 selected cases and four ELF/GIR
  comparisons. The isolated Shell Super and swipe checks matched.
- Rust owns the last Wayland suspension observation. The source probe
  matched 16,384 notification and configure operations, including
  reentry during cloning. Both builds passed nine selected scenarios,
  four ELF/GIR comparisons and 140 normalized wire events. Separate
  paired server traces matched 34 configure payloads, including seven
  suspended states. The workspace passed 138 Rust tests, and the
  isolated Shell Super and swipe checks matched the reference.
- Open in display: native display/backend registration and teardown. Window
  geometry and workspace object retirement remain independent boundaries
  in [ROADMAP.md](ROADMAP.md).
- Known limits: no physical input or output verification in the latest stage.
  Cache and reference geometry probes ran under sanitizers, while the full
  display server used its normal build. Miri was unavailable. The upstream
  work-area reentry abort is tracked separately from ordinary parity checks.
  One [hosted XWayland test](https://github.com/pluseight8/GR8/actions/runs/47883515727)
  failed in GR8 on a transient-parent sanity check immediately after close.
  The reference passed in that run. Both builds passed on the parent and
  two following revisions, and the same scenario passed six local repeats
  per build. The test can observe the managed-window list before the X11
  property update settles. The exact event ordering in the failed run is
  unknown. The hosted rerun passed with the assertion intact.
  [A later hosted run](https://github.com/pluseight8/GR8/actions/runs/47890857707)
  hit the same assertion in the pinned reference immediately after the
  same client command. A similar pinned fixture also failed locally
  at parent destruction. A fresh paired 19-case run passed with the
  assertions intact. The two affected fixtures now run the existing
  compositor wait before their post-destroy sanity check. Both fixtures
  passed 12 times on each build with all assertions retained.
  Their hosted run passed the stacking tests. A separate XWayland
  first-show observer saw focus and raise without a shown signal.
  The fixture now waits for an actual hidden pass before releasing
  first show. The unchanged signal checks passed 12 XWayland repeats
  on each build and paired Wayland and XWayland workflow commands.
  GitHub reported an [Actions disruption](https://stspg.io/cnznxb68y8n8).
  Some published revisions have no hosted jobs yet.
  The [Wayland size-hint cleanup rerun](https://github.com/pluseight8/GR8/actions/runs/47881762604/attempts/2)
  passed its Rust, ABI and native size-hint assertions. Its wire comparator
  found two extra GR8 configuration pairs after the final client commit.
  The size-update and acknowledgment traces preceding those pairs matched.
  The test client ignores configure after its second acknowledged commit.
  Both builds emitted identical trailing pairs in 15 local repeats per
  build. The comparator requires the applied events to match and
  reports only complete ignored pairs for the same surface. Local
  comparison matched 17 events through the second acknowledged commit.
  The invalid-limit scenario still matched all 11 events. Six Rust
  comparator tests passed.
  Explicit monitor relocation through reentrant callbacks still needs its
  own regression coverage.
  The native CI builds disable the optional legacy startup-notification
  integration. The launch-time owner has archived and live focus coverage.
- Rust owns applied XDG surface geometry. The source probe matched
  16,384 operations. Both builds passed nine selected scenarios and
  three additional fractional-scale checks. Four ELF/GIR pairs and
  the isolated Shell Super and swipe checks matched. The workspace
  passed 140 Rust tests.
- Rust owns pending XDG geometry through surface commits. The source
  probe matched 16,384 operations. Both builds passed 12 selected
  native cases and four ELF/GIR comparisons. The size-hint wire
  comparison matched 17 events through the two acknowledged commits.
  The workspace passed 142 Rust tests. The isolated Shell Super
  and swipe checks matched the reference.
- Rust owns the X11 Sync alarm index. The archived probe matched
  16,384 operations. The two live XWayland sessions matched alarm
  replacement, dispatch and retirement. Both builds passed six native
  scenarios and four ELF/GIR comparisons. The workspace passed 143
  Rust tests and the isolated Shell checks matched.
- Rust owns delayed X11 default focus. Five native cases passed on
  each build. Twenty Wayland and XWayland focus sessions and four
  ELF/GIR comparisons matched. The workspace passed 145 Rust tests.
  The isolated Shell Super and swipe checks matched. Both
  [hosted jobs passed](https://github.com/pluseight8/GR8/actions/runs/47898809230).
  The earlier restore revision's native job hit an X11 frame-timing warning
  during `unminimize` on pinned Mutter. The test passed on GR8 in that run,
  on both builds in the buffer rectangle run, and in the
  [restore revision's rerun](https://github.com/pluseight8/GR8/actions/runs/47869652864).
- Rust allocates window stamps, capture IDs and per-display stable
  sequences. The archive probe matched 4,096 operations. Both builds
  passed five native cases and four ELF/GIR comparisons. The workspace
  passed 148 Rust tests and the isolated Shell checks matched.
- Rust owns pending display pings. The archive probe matched 4,096
  operations. Eight live Wayland and XWayland sessions covered reply,
  timeout, recovery and close. Both builds passed four additional
  native cases and four ELF/GIR comparisons. The workspace passed
  150 Rust tests and the isolated Shell checks matched.
- Rust owns input dispatch time and the Clutter filter registration.
  The archive probe matched 2,048 dispatches. Eight native sessions,
  five additional cases per build and four ELF/GIR comparisons passed.
  The workspace passed 151 Rust tests and the isolated Shell checks matched.
- Rust owns X11 server focus state. The archive probe matched
  4,096 transactions. Six live XWayland sessions and five additional
  native cases per build passed. Four ELF/GIR comparisons matched.
  The workspace passed 153 Rust tests and the isolated Shell checks matched.
- Rust owns X11 group lookup by leader. The archive probe matched
  4,096 operations. Six live XWayland sessions covered replacement
  and retirement. Both builds passed five native cases and four
  ELF/GIR comparisons. The workspace passed 154 Rust tests and the
  isolated Shell checks matched.
- Rust owns expected unmap and reparent events and the focus
  restoration latch. The archive probe matched 16,384 operations.
  The live XWayland clients matched frame event order and withdrawal.
  Five native cases per build and four ELF/GIR comparisons passed.
  The workspace passed 156 Rust tests and the isolated Shell checks matched.
- Rust owns per-window struts. The archive probe matched 12,288
  property operations. XWayland matched seven work-area observations
  across four virtual monitor scales. Both builds passed five native
  cases and four ELF/GIR comparisons. The workspace passed 158 Rust tests
  and the isolated Shell checks matched.
- The headless map fixture now sets the GTK window's initial size before
  realization. All original assertions passed. The first buffer and
  window geometry were 200 × 200 in 12 traced runs per build. Three
  more runs per build passed on the integrated tree.
- Rust owns XSync resize watchdog lifetime. The archive probe matched
  4,096 operations. Six native XWayland sessions covered ack, timeout,
  late recovery and close. Five cases per build and four ELF/GIR
  comparisons passed. The workspace passed 160 Rust tests and the
  isolated Shell checks matched.
- Rust owns XSync acknowledgment state. The signed-state probe matched
  4,096 defined-range C operations. Six native XWayland runs verified
  the high serial word in frame feedback. Five cases per build and
  four ELF/GIR comparisons passed. The workspace passed 161 Rust tests
  and the isolated Shell checks matched.
- Rust owns XDG popup reposition requests and receipts. Both builds
  matched 207 wire events at each of 1× and 1.25×. Five native cases
  per build, four ELF/GIR comparisons, 162 Rust tests and the isolated
  Shell checks passed.
- Rust owns managed XID aliases and copies the keys. The archive probe
  matched 4,096 operations and the exact disposal order. Native frame
  transitions, five cases per build, four ELF/GIR comparisons and the
  isolated Shell checks passed.
- The native CI scenario matrix passed all 75 tests per build locally
  after the managed XID port, including zero-output cases.
- Rust owns XDG popup grab setup and dismissal state. The integrated
  comparison matched 204 normalized events per scale at 1× and 1.25×.
  Five native cases per build, four ELF/GIR comparisons, 163 Rust tests
  and the isolated Shell checks passed. Pre-port GR8 already showed
  variable parent activation configures outside the popup trace.
- Rust owns XSync frame feedback. The archive comparison matched 4,096
  frame operations. The two builds matched DRAWN and TIMINGS for the
  same 64-bit serial at the 2 ms wire delay across six live XWayland
  sessions. The new CI mode passed locally, along with five native cases
  per build, four ELF/GIR comparisons, 166 Rust tests and isolated Shell.
- Rust owns the close dialog, response connection and retry source.
  The archive probe matched normal plugin effects and checked retry
  replacement, retained dialog responses and retirement during show.
  Eight Wayland and XWayland ping sessions matched. Four native cases
  per build, four ELF/GIR comparisons, 166 Rust tests and isolated Shell
  passed. The live ping probe uses Mutter's default plugin.
- The standalone native comparisons exposed a link dependency on the
  compositor's dialog methods. The native window now supplies those
  methods through a static service table. The full differential probe
  step, paired liveness and ABI checks passed.
- Rust owns the Wayland popup grab stack and client reference. Nested
  grabs matched 42 popup and keyboard events. The integrated configure
  check matched 69 events. Five native cases and two additional wire
  cases per build, the full differential step, four ELF/GIR comparisons
  and 168 Rust tests passed. The isolated Shell inputs matched.
- Rust owns shared size hints. The archive comparison matched 2,048
  X11 and 2,048 Wayland sequences. Eight native XWayland runs and
  28 causal Wayland size events matched. Ten native cases per build,
  the differential step, four ELF/GIR comparisons and 169 Rust tests
  passed. The isolated Shell inputs matched.
- Rust recalculates window features and skip-taskbar/pager policy. The
  archive comparison matched 16,384 traces and the native XWayland
  workflow matched four ordered action lists. Ten native cases per
  build, the differential step, four ELF/GIR comparisons, 169 Rust tests
  and isolated Shell checks passed.
- Rust owns interactive tile preview state and timing. The archive
  matched 2,048 sequences of eight operations. Six native cases and
  three wire cases per build passed. The wire comparison matched 80
  events. The full differential step, four ELF/GIR comparisons and
  170 Rust tests and the isolated Shell checks passed. One earlier XWayland drag-cancel mismatch was
  unreproduced in repeated reference, preceding GR8 and final runs.
  Its cause is unknown.
- Rust owns the initial workspace hint and placement policy. The paired
  CI covers pinned-source decisions and Wayland and XWayland placement.
- Rust selects ICCCM state and EWMH state and action atoms, and
  sequences fullscreen-monitor and edge updates. The pinned source
  and paired XWayland probes cover client and frame publication.
- Rust decides workspace visibility and protocol readiness. The
  pinned presentation fixture compares both decisions and their
  query order.
- Rust dispatches incoming XWayland state requests with a live read
  before each mutation. Pinned-source ordered requests and the paired
  XWayland ABOVE toggle cover the existing protocol behavior.
- Rust dispatches X11 desktop assignment, activation and count requests.
  CI covers pinned inputs and live moves, absent targets, timestamps and
  sticky transitions.
- Rust owns per-window external constraint registration and snapshot order.
  The pinned probe compares registration and constraint effects. Native
  callbacks retain the existing Wayland and XWayland geometry boundaries.
- Rust sequences construction publication and the post-signal attention
  check. CI exercises pinned source ordering and live first-show effects.
- Rust drives window teardown phases, including focus handoff and managed
  reference release. The archive comparison and the paired native lifecycle
  cases cover the ordering.
- Rust owns tags, roles and accessibility metadata. The archive comparison
  covers property notifications and nested accessibility changes.
- Rust owns title and WM_CLASS. The pinned fixture and paired first-show
  fixtures cover borrowed getters, notification order and client metadata.
- Rust owns the GTK application and D-Bus identity strings. The archive
  probe covers the native Wayland batch and X11 property notification rules.
- Rust owns the startup sequence list and its polling source. The public
  borrowed list still uses GSList, and native code supplies the sequence
  properties and GObject signals. Both
  [startup registry jobs passed](https://github.com/pluseight8/GR8/actions/runs/47945505508).
- The sandboxed application ID and resolver order are moved to Rust.
  The archive probe covers resolver order and paired native first-show
  fixtures cover the nullable getter. Both
  [sandbox identity jobs passed](https://github.com/pluseight8/GR8/actions/runs/47946118158).
- Rust owns explicit startup IDs and the startup property assignment order.
  The archive probe and paired first-show fixtures cover inherited IDs and
  live startup values after completion.
- Rust owns X11 Mutter hints. The extended archive probe and paired
  XWayland property fixture await hosted verification. Finalization now
  releases a remaining hints string.
- Rust owns the startup sequence properties and idempotent completion
  state. The hosted probe exercises native GObject behavior, including
  derived and reentrant completion.
- Rust owns X11 group references, membership and startup/client machine
  metadata. Native XWayland supplies group selection and property reads.
- Rust owns launch context workspace and timestamp and dispatches startup
  registration or failure through native GIO and protocol services.
- Rust owns per-window X11 client-machine metadata and remote title
  selection. The archive and paired first-show checks observe the
  inherited metadata and remote title rules.
- Rust owns X11 session client IDs and the client leader selection order.
  Native XCB still validates the properties and supplies the transient walk.
- Rust dispatches Wayland window activation and retains the window and
  startup sequence through workspace and focus effects and completion.
- Rust owns deferred Wayland activation requests and retires the window
  observers. The queue detaches a pending batch before dispatch.
- Rust dispatches GTK Wayland launch, startup completion and focus
  requests. The archive comparison and the paired launch/completion wire
  test cover the vendor path.
- Rust owns the activation token registry and keeps independent references
  for the issuing resource and registered token. Native code still owns
  the resource callbacks, seat validation and sequence properties.
- Rust owns per-surface fractional-scale bindings and the last published
  scale. Native code still reads the preferred monitor and emits events.
- Rust owns GTK shell capabilities and the bound-resource list. The
  archive comparison and paired initial Wayland event cover the native
  publication order.
- Rust owns viewport bindings and request validation. The native commit
  applies pending source and destination geometry in its original phase.
- Rust owns idle inhibition request phases, the session proxy reference
  and the cookie. Native code still provides the GIO and Wayland effects.
- Rust owns activation token commit state, the application ID, the stored
  seat and serial, and startup sequence and surface observers. Native
  Wayland code still validates the serial and emits protocol events.
- Rust converts XWayland points and sizes. Native code supplies the
  effective scale and an optional viewport and buffer snapshot.
- Rust owns the prior Wayland output publication snapshot and both mode
  references. Native code still emits the protocol events for each resource.
- Rust owns xdg-foreign exports and the shared v1/v2 identifier registry.
  Native protocol adapters still notify importers and manage child surfaces.
- Rust owns pending and applied viewport geometry. The actor, cursor,
  scanout and XWayland bridge read copies during their native effects.
- Rust owns both Wayland output binding lists and sequences paired
  protocol publication. The archived and native fixtures await hosted
  verification.
- Rust owns xdg-foreign import membership and child observations for v1
  and v2. Native code still performs role checks and transient effects.
- Rust owns presentation frame sequences and wire metadata. The archive
  and paired wire fixtures cover versioned feedback and output events.
- Rust owns ready Wayland frame callback queues on actor and cursor
  roles. Native pending lists hand off their existing intrusive nodes.
- Rust owns the compositor's Wayland output index and timed hotplug
  retirement. The archive comparison includes GLib source dispatch and
  cancellation. Its rebuild generation preserves the published table
  when an in-process callback applies a newer topology during assembly.
- Rust owns pending buffer scale and transform, their applied snapshot,
  and committed scale for Wayland surfaces and subsurfaces.
- Rust owns presentation feedback scheduled by stage view and frame.
  The queue detaches due records before native effects and cancels
  stale delivery after a monitor reset.
- Rust owns the compositor frame-callback surface registry and dispatch
  order.
- Rust owns presentation surfaces awaiting paint. The frame callback and
  presentation collections share ordered registration and stale-member
  handling.
- Rust owns the frame callback deadline sources, observer lifetimes and
  reentrant rearm. The native source keeps the platform timerfd.
- Rust owns compositor FIFO barrier membership and ordered release.
  Native actor and transaction adapters retain the pinned release policy.
- Rust owns deferred XWayland surface associations and the exact lifetime
  of their unmanaged observers. Native XWayland performs role and focus
  effects.
- Rust owns timed transaction membership, ordering and deadlines. A
  default-idle fallback source releases due entries when stage updates
  stop, including commits without a frame clock.
- Rust owns each surface's committed transaction chain. Native code
  still applies the surface state.
- Rust owns explicit-to-implicit Wayland fence selection and per-transaction
  source membership, attachment and cancellation. Native adapters create
  the two fence source types.
- Rust owns compositor-wide committed Wayland transaction membership
  and FIFO shutdown. Shutdown detaches each entry before native retirement.
- Rust dispatches transaction successors in commit order and checks
  exact registrations around native readiness and application effects.
- Rust runs the hierarchy, application and child synchronization phases
  for committed Wayland transactions. The archived application-order
  probe uses the original comparator, shared libc sort and native effect
  stubs.
- Rust owns pending Wayland FIFO and commit timestamps, including
  request validation and the maintained timestamp reset and merge fix.
  The native comparison exercises multiple timed commits cached by a
  synchronized subsurface and the inherited duplicate timestamp error.
- FIFO publication requires a current actor frame clock, matching the
  maintained guard. A headless comparative fixture checks the guard
  independently of the visible presentation tests.
- Pending Wayland acquire and release points now belong to one Rust
  owner. The archived ownership comparison and the native test matrix
  are configured in CI. Physical DRM synchronization still needs
  validation on a capable device.
- Rust owns pending surface and buffer damage plus input, opaque and blur
  region references through request, merge, apply and reset. The archived
  source probe is registered in CI. It uses pinned Mtk for both paths and
  compares native default-region diagnostics. The compositor still applies
  renderer damage and owns the applied region fields.
- Rust owns pending Wayland buffer attachment references, destruction
  observation, texture transfer and offsets. Native buffer import and
  use-count actions remain at the protocol and transaction boundary.
- Rust owns pending Wayland color descriptions and per-field
  representation changes. The native path validates texture formats
  and consumes the committed and applied values.
- Rust now owns pending and roleless frame callbacks through request,
  merge, apply, role transfer, resource cancellation and disposal. The
  expanded archived comparison is registered in CI.
- Rust owns pending and applied Wayland presentation feedback. The
  differential probe covers replacement, reset and resource destruction,
  and the live wire probe checks pending discard order.
- Rust owns pending subsurface placement order and each operation's
  child and anchor references. The comparator and paired native
  subsurface tests are configured in CI.
- Rust owns local subsurface synchronization mode and each cached
  transaction until parent merge, desync or resource destruction.
- Rust owns transaction entry state and subsurface positions, including
  pending-state transfer, coalescing cached commits and ordered state
  retirement. Rust also owns membership and strong surface keys.
- Rust runs commit preparation, placement expansion, deadline selection
  and publication of the committed links.
- Rust decides transaction readiness, including timed membership, fence
  sources, surface-chain predecessors and actor-gated FIFO barriers.
- Rust allocates and retires Wayland transactions. Pending cleanup and
  committed withdrawal preserve the effects and reference-release order.
- The next slice is the remaining native surface lifecycle, beginning
  with ownership of the Wayland resource and destruction ordering.

## Rust inventory for this tree

| Component | Rust share |
| --- | ---: |
| Mtk | 18.37% |
| Mutter core and backends | 9.19% |
| Clutter | 0.00% |
| Cogl | 0.00% |
| Mutter utilities and devkit | 0.00% |
| Shell and services | 0.00% |
| St | 0.00% |
| GNOME Extensions tool | 0.00% |
| Shell developer utilities | 0.00% |
| GR8 Settings | 100.00% |

Counts and exclusions are defined by the [migration inventory](MIGRATION.md#rust-source-by-component).

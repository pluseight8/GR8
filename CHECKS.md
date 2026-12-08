# Building and checking Mutter

The root Cargo workspace has no external crates. Its tests link against GLib
and Graphene. Run these checks in the repository root and repeat them in
`settings/` for the editor and session probes.

```sh
cargo fmt --all --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --all-targets
```

## Compare the native libraries

Use a fresh build directory and a disposable Linux development environment.
The first local build used x86-64, Rust 1.99.1, Meson 1.12.1, Ninja 1.13.2,
the GNOME 51 development libraries and the options below. See
[upstream requirements](mutter/doc/building-and-running.md). The reference
and fork must use the same toolchain, libraries, options and machine.
For the manual pages, put `rst2man` on PATH. A separate project-local
environment with Docutils 0.22.4 works. The introspection scanner also
needs its own Python dependencies. Keep its system Python first on PATH.

```bash
set -euo pipefail
ref=9134e3a5869ce232bf95b77519005865747ba603
git merge-base --is-ancestor "$ref" HEAD
mkdir -p build
mkdir build/reference
git archive "$ref" | tar -x -C build/reference

options=(--prefix=/usr --libdir=lib --wrap-mode=nofallback
         -Dlibgnome_desktop=false -Dstartup_notification=false
         -Dprofiler=false -Dbash_completion=false -Dtests=disabled)
meson setup build/original build/reference "${options[@]}"
meson setup build/mutter mutter "${options[@]}"
ninja -C build/original -j4
ninja -C build/mutter -j4
rustc --edition=2024 checks/transform-parity.rs \
  -L native=build/original/mtk/mtk -o build/parity
rustc --edition=2024 checks/rectangle-parity.rs \
  -L native=build/original/mtk/mtk -o build/rectangle-parity
for tree in original mutter; do
  dir="$PWD/build/$tree/mtk/mtk"
  test -f "$dir/libmutter-mtk-51.so.0"
  LD_LIBRARY_PATH="$dir" build/parity > "build/$tree.txt"
  test "$(wc -l < "build/$tree.txt")" -eq 2160
  LD_LIBRARY_PATH="$dir" build/rectangle-parity > "build/rectangles-$tree.txt"
  test "$(wc -l < "build/rectangles-$tree.txt")" -eq 30295
  nm -D --defined-only "$dir/libmutter-mtk-51.so.0" \
    | awk '{ print $3 }' | sort > "build/$tree.exports"
done
cmp build/original.txt build/mutter.txt
cmp build/rectangles-original.txt build/rectangles-mutter.txt
cmp build/original.exports build/mutter.exports
meson install -C build/mutter --no-rebuild --destdir "$PWD/build/stage"
```

Never omit `--destdir`. See [SESSION.md](SESSION.md) to run the fork.
The local build excludes optional integrations and the upstream test suite.
Production builds and a full upstream regression run remain separate gates.

## Interpreting the results

The transform probe checks eight name round trips and inversions, 64 ordered pairs,
1,960 coordinate samples and 128 matrices. It serializes individual float
bit patterns. Compare both outputs from the same machine. Matching results
cover only these cases. Rust tests separately cover checked subtraction
and null handling because the C reference has no defined result for some
invalid inputs.

The rectangle probe compares union, intersection, overlap, containment,
adjacency, conversion, cropping, fractional scaling and all eight rotations
and reflections. It exercises negative origins, degenerate dimensions,
half-open edges, float rounding near 2²⁴ and outputs that alias inputs.
Rectangle arithmetic uses widened intermediate coordinates. Public geometry
outputs saturate at the C integer limits when a result cannot fit. Placement
keeps the existing coordinates or falls back to another candidate in those
cases. Upstream C arithmetic outside its representable range has no parity
guarantee.
Run the upstream rectangle test from
[`mutter/src/tests/mtk/rectangle-tests.c`](mutter/src/tests/mtk/rectangle-tests.c)
against each library for an additional check of the public Mtk ABI.

Meson checks integer, enum and Graphene layouts, then links
position-independent Rust objects into Mtk and libmutter. Compare
`nm -D --defined-only` for both builds and check `nm -u` on the objects after
compiler changes. Use [SESSION.md](SESSION.md) to compare real window placement.
Only native Linux builds have been exercised. Unknown names and invalid
enum arguments to scalar functions are fatal. Point and matrix operations
ignore invalid codes and null pointers. A point transformation with an
unrepresentable result leaves all four values unchanged.

The workflow in [`.github/workflows/rust.yml`](.github/workflows/rust.yml) runs
on pushes, pull requests and manual dispatches. The Ubuntu job checks both
Cargo workspaces, source provenance and the Rust inventory. The native job
uses the pinned Arch Linux image and package snapshot to build the pinned
reference and GR8 with the same dependencies. It compares exported symbol
names and types and GObject introspection metadata for Mutter, Mtk, Clutter
and Cogl. It also runs the transform, rectangle, constraint, monitor selection,
window state, window configuration, window dispatch and move/resize geometry
differential probes. Introspection comparisons normalize source line numbers
and checkout paths. The pinned GVDB commit comes from the GNOME mirror on GitHub.

The native job also runs selected upstream stacking and protocol cases with a
private mock bus and software rendering. The GNOME Shell session checks below use
separately staged Mutter and Shell builds. Dependency auditing and the release
license review require separate verification.

The archived Mutter 51.1 `map-after-headless` fixture sometimes failed
at `assert_size w/1 200 200` on both builds. After the output returned,
the compositor sent a 0 × 0 configure. The GTK client acknowledged it
and could commit a 100 × 147 default window before applying the resize
request. The shared test fixture now sets the GTK window's intended
200 × 200 size before native realization. The XWayland leg waits for a client/server
event barrier after focusing its decorated window. All original
geometry and stack assertions still run once against each build.

The shared sloppy-focus auto-raise case uses a 250 ms delay and retains
both its immediate and post-timeout stacking assertions. The 25 ms delay
allowed a contended runner to advance the timer before the immediate
assertion in pinned Mutter 51.1. The native activation scenarios clear
each private session's socket and XWayland authority files before launch
and wait for the compositor's D-Bus service on both backends.

The workflow runs this case with `WAYLAND_DEBUG=client`, runs the other
geometry tests for both builds even if a case fails, and uploads their
JUnit logs for the failed attempt. Those logs include client protocol
messages alongside failed assertions.

The workflow accepts manual dispatch when a GitHub push event does not
produce a run. Verify the run's head SHA against the revision under test.

## Initial window placement

```bash
rustc --edition 2024 -D warnings checks/placement-parity.rs -o build/placement-parity-check
build/placement-parity-check
```

The probe builds both the pinned `place.c` and the current adapter over
the same fixture. It links the production Rust placement object and
compares positions, live monitor and focus lookup order, diagnostic
paths and queued automaximize decisions with and without XWayland.

## Window constraint comparison

The constraint geometry probe also builds the exact original
`constrain_custom_rule` body. It compares 8,192 phases with Rust across
five anchored popup states, checking the result, temporary rectangle,
parent origin and pending coordinates. The existing anchor geometry
probe still covers the empty-intersection fallback independently.
The same probe compares constraint inputs, monitor fallback trace,
onscreen requirements and placement eligibility against the original
code for another 8,192 cases each.

Build the fork with Meson first. The Rust probe extracts the original
constraint functions from the pinned Git object and links the current Rust
object in a separate test library. It compares available constraints in
apply and check-only mode. The test adapter uses an identity frame conversion.
The real frame and compositor paths are covered by the
[XWayland](XWAYLAND-CHECKS.md) and [Wayland](SESSION.md) probes.

```sh
rustc --edition 2024 -D warnings checks/constraint-parity.rs -o build/constraint-parity-check
build/constraint-parity-check
```

For monitor selection, build both native Mutter versions first. The next
probe compiles the original C selection functions using snapshots and links
the current Rust object. The graphical probe also tests applying the result
to a real Wayland window.

```sh
rustc --edition 2024 -D warnings checks/monitor-selection-parity.rs -o build/monitor-parity-check
build/monitor-parity-check
```

## Window state comparison

After building the fork with Meson, run the exact-source differential probe.
It extracts the original helpers from the pinned Git object and links the
Rust code in a temporary comparison library.

```sh
rustc --edition 2024 -D warnings checks/window-state-parity.rs -o build/window-state-parity-check
build/window-state-parity-check
```

Replay the live sequences in [Wayland](DISPLAY-CHECKS.md) and
[XWayland](XWAYLAND-CHECKS.md) to compare saved geometry, state flags and
focus during and after output and workspace moves.

Check the public window configuration ABI after building both versions.
This covers GObject property access and the public fullscreen and maximize
setters, including nonstandard raw flags.

```bash
set -euo pipefail
rustc --edition 2024 -D warnings checks/window-config-parity.rs \
  -L native=build/original/src -o build/window-config-parity
for tree in original mutter; do
  LD_LIBRARY_PATH="$PWD/build/$tree/src:$PWD/build/$tree/mtk/mtk" \
    build/window-config-parity > "build/window-config-$tree.txt"
done
cmp build/window-config-original.txt build/window-config-mutter.txt
```

## Window configuration ownership

The native job links [the ownership probe](checks/config-ownership-parity.rs)
to each build's actual GObject adapter and the matching Mtk library. GR8
also links the production Rust object. It compares all configuration
operations, default values, property construction and notifications, copy
independence and equivalence, and the borrowed saved rectangle address.
The probe runs 10,000 refcount and dispose cycles and 4,096 deterministic
operations over eight independent objects. A GR8-only check performs
1,000 weak partner replacement and clone sequences. The live Wayland and
XWayland checks compare tile partner lookup after a close on an inactive
workspace. The reference reports the old partner while the observer keeps it
allocated, and GR8 reports no partner.

The XWayland case first maps a disposable window to finish X11 window
manager startup. The observer waits for the left tile's placement before
requesting the right tile and verifies the common edge before hiding the
workspace. The same setup runs against both builds.

The standalone probe also passed with ASan and leak detection on the Rust
owner, Rust probe and both C configuration adapters. UBSan additionally
instrumented the C adapters. GLib, Mtk and the full compositor sessions
used their ordinary builds. Miri was unavailable on the installed stable
toolchain and was not run.

## Window configuration dispatch and edge comparison

After building the fork, compare its linked Rust entry points with the
dispatcher, queue, and edge updater extracted from the pinned 51.1 commit.
The native fixture supplies observable window effects and uses real GObjects
in the pending slot.

The pending-slot probe covers 4,096 deterministic operations using real
GObjects. It checks stale generations, phase changes to the same object,
replacement before a nested weak-notification callback, and blocking
replacement during finalization. The standalone Rust and C fixture passed
ASan with leak detection. UBSan additionally covered the C fixture.
The required `close-pending-headless` stacking case closes Wayland and
XWayland windows while configure requests are deferred, restores an output,
and verifies geometry and focus on newly mapped clients on both builds.

The dispatch comparison advances the production slot generation during
a nested fullscreen request from a maximize callback. The reference
then sends a second fullscreen action from the outer request. GR8
preserves the nested result and leaves no pending request.

The mode sampling unit test mutates an existing configuration between
reads and advances the slot generation. The tile and fullscreen paths
read both owners again after effects. The native comparison covers both
protocols, tiling, fullscreen transitions and closing deferred requests.

```bash
set -euo pipefail
rustc --edition 2024 -D warnings checks/window-dispatch-parity.rs \
  -o build/window-dispatch-parity-check
build/window-dispatch-parity-check
```

The test covers the ordering of tile, maximize, fullscreen and geometry,
including booleans changed by a synchronous callback. Separate lifecycle
assertions cover unmanage and loss of all outputs between actions, pending
request replacement and reentry during weak notification. The edge check
covers both maximization axes, four tile modes, tile matches, and unrecognized
input values. Run the [live Wayland trace](DISPLAY-CHECKS.md#configure-and-signal-order)
and [XWayland checks](XWAYLAND-CHECKS.md) to verify compositor and client
effects with the same staged Shell.

## Move/resize preparation and publication

```bash
set -euo pipefail
cargo test --locked window_pipeline::tests
rustc --edition 2024 -D warnings checks/window-geometry-parity.rs \
  -o build/window-geometry-parity
build/window-geometry-parity
```

The parity probe extracts the original preparation, result flags and
monitor-relative geometry from the pinned Mutter commit. It uses seed
`0x7d57719cfbc583a1` for 8,192 geometry/dispatch inputs and 8,192 monitor
rectangle transfers. One defined Rust fallback covers an undefined
conversion in the original with a zero-length source axis. Pipeline tests
also exercise no monitor, a window tied to a drag, cancellation by a newer
operation, and the required backend response for a live X11 request or
Wayland commit.

Run the staged [Wayland](DISPLAY-CHECKS.md) and [XWayland](XWAYLAND-CHECKS.md)
geometry checks for nested moves from both geometry signals, client close
and output removal inside monitor notification. Compare the ordinary event
traces independently from the expected fixes. The external constraint checks
trigger nested moves before backend dispatch. They include a client buffer
commit on Wayland and verify the actual ConfigureNotify reply on XWayland.
The existing upstream
fractional-scale and stable-rounding protocol tests exercise configure and
acknowledgment across scale changes. Pointer edge resizing and both sides of
a tile match are covered by `partially-maximized` and `tiling`.
`interactive-resize-mixed-scale` uses a private monitor inventory with
100% and 200% outputs. It crosses the output boundary during an active
resize, removes the second output and completes the same grab on the
remaining output. CI supplies the same fixture and registration to both
compositor builds.

## Workspace layout and switching

The workspace probe extracts the original layout, neighbor and movement
logic from pinned Mutter 51.1. It compares 4,096 deterministic cases
using horizontal and vertical numbering, all four start corners,
Clutter default, LTR and RTL text directions, and partially filled grids.
It covers invalid or empty counts, out-of-range indices and checked
allocation bounds in six directed GR8 cases. Rust looks up neighbors
and switch directions without allocating a grid. The sound lookup
retains the original row-major search limit within the available cells.

The layout and lifecycle probes initialize the actual inline Rust manager
owner. They compare nested layout notifications and vary layout, override
and each generation independently. The Rust suite includes 256 generated
sequences of 64 state operations and reuse of the same GObject storage.
ASan covered the Rust state and UBSan covered the extracted C reference
fixtures. Native lifecycle checks exercise the GObject entry points.

The lifecycle oracle compares 128 sequences of 40 append, remove, reorder
and activation operations using the archived 51.1 implementation.
It checks count, index, active identity and both directions of the
public links. The native observer reads that same borrowed list during
manager notifications. Wayland and XWayland clients also exercise
membership and focus on the same collection. The work-area probe
compares virtual output scales of 100%, 125%, 150% and 200%.

The native workspace observer switches three real client windows across
three workspaces. Wayland reads seat focus, and XWayland checks X input
focus and `_NET_ACTIVE_WINDOW`. The usual transition preserves the order
of the manager signal, active property notifications and completion.

| Callback during activation of B from A | Original 51.1 | GR8 |
| --- | --- | --- |
| Activate C | The outer request regains B | C remains active and focused. The compositor receives A → C |
| Remove B | A later use of B fails the workspace index assertion | A stays active with coherent visibility and focus |
| Close the intended focus window | The remaining window on B receives focus | Same result with a live fallback target |

The membership probe checks the window membership property, the workspace
window count and the MRU list inside `window-removed`, `window-added` and
`workspace-changed` callbacks. It repeats after each of 128 deterministic
move and sticky operations on Wayland and XWayland. The original exposes
intermediate inconsistencies. A nested move from `window-removed` and
destruction from that callback also leave invalid final membership on the
reference. GR8 installs all touched lists before publication, and stale
signals from a superseded move cannot undo the inner result.

The Rust membership owner removes the native persistent member and MRU
lists. The observer derives the expected MRU order independently after
each generated operation, including the order of unaffected windows.
Focused comparisons cover ordinary moves, sticky windows, nested moves and
closure during notification, and subsequent focus selection. C callers
that keep a list across effects hold strong references in the snapshot.

The native family and drag fixtures exercise moves with parent and
transient windows and dragging across workspaces. The family fixture
checks propagation of sticky state from a modal child to its parent
on both backends. On XWayland it sets Mutter's modal type through the
test runner because the GTK test client advertises normal window type
even with the modal hint.

The isolated GNOME Shell session checks two Super transitions and
three-finger virtual touchscreen swipes. The active-workspace observer
reports `0 → 1 → 0` on the desktop and again in the overview with both
compositors. All six captured screen pairs match pixel for pixel.
Physical touchpad gestures use a separate event path.

The lifecycle differential runs 128 generated sequences of 40 append,
remove, reorder and count operations. It checks live workspace identity,
list order, active membership and window membership after every action.
Three directed cases cover nested removal and count changes. The native
manager probe compares the ordinary notification trace on both builds
and checks removal of an adjacent workspace from inside an active-index
callback. When an addition handler shrinks the list, the reference emits
the later addition indices for workspaces it already removed. GR8 emits
the addition that triggered the shrink, suppresses the later indices and
keeps one workspace active.

The scoped native comparison also exercises mixed-scale geometry and
output removal. A separate combined 100%/200% test uncovered an inherited
failure on both comparators when removing the 200% output with maximized
windows on an inactive workspace. Wayland's bounds calculation looked
up the former logical monitor number after the monitor disappeared.

## Focus in the native comparative CI

The native job runs the same 30 focus scenarios against the pinned Mutter
51.1 tree and GR8. They cover click, mouse and sloppy focus, keyboard
focus, autoraise, MRU, modal and sticky windows, workspace changes,
minimization, closing windows, zero outputs and X11 WM_TAKE_FOCUS.
The six Wayland activation cases cover mapping order, missing
serials and button/key press and release serials. The mouse and
restore fixtures assert both compositor focus and Wayland seat focus.

The [token registry probe](checks/wayland-activation-registry-parity.rs)
compares 512 archived callback traces, including completion before
registration, token lookup, normal completion, expiry and shutdown. An
additional 256 traces compare app ID copying, serial updates and native
authorization order. Five Rust-backed cases check independent resource
and sequence retirement, replacement during an observer callback,
registry teardown during completion and surface observer replacement.
The paired live replay supplies an app ID and exercises token creation,
issuer destruction, activation and subsequent lookup on both builds.

The required job also runs `sloppy-focus-pointer-rest`. The original
pointer fixture sometimes drained the real pointer-rest timer while
waiting for a redraw. The runner can now dispatch only the pointer
motion, assert actual pointer focus and check the unchanged keyboard
focus before waiting for the real focus event.

Both builds run the same `unminimize` assertions in the required job
with test-plugin animations disabled. They also run the animated case
once as a separate diagnostic. The fixture waits for presentation of the
maximized X11 window before minimizing it. It then waits for the minimize
effect before reconfiguring the hidden window. Earlier hosted runs hit a
frame assigned an XSync counter before any draw time was recorded on both
builds. The same geometry and stacking assertions still run, and failed
runs preserve the JUnit results from both builds.

The focus activation probe compares the Rust policy to C extracted from
51.1. It checks 16,616 X server time pairs, 19,128 display timestamps and
13,824 ordered activation traces. Generated values include zero, equality,
each side of the wrap and half range, and widened X11 time inputs. The
activation policy also checks the conditions for moving a transient,
switching workspaces, raising the window and requesting attention.
The native backends validate Wayland serials, emit Wayland events and drive
X11 protocol effects. The
[Wayland dispatch probe](checks/wayland-activation-dispatch-parity.rs) compares
2,304 Mutter 51.1 cases against the Rust object and native adapter.
It checks mapping gates, token preference, fallback timestamps, two
requests per case, and the order of workspace, focus, attention and
completion effects. A Rust-only fixture retires ordinary GObject owners
inside a mocked workspace effect and checks completion and finalization.

The [deferred queue probe](checks/wayland-activation-queue-parity.rs) compares
1,024 seeded sequences and two directed traces with the archived queue and
actual GObject mapped and unmanaged signals. It checks ordered delivery,
new batches during a drain, a nested notification for another window,
and closure during the first request. Rust-only cases verify target lifetime
and disconnection of the remaining observers at queue retirement. The
paired native `wayland-xdg-activation` suite exercises mapped and deferred
requests with the original Wayland clients.

The probe also compares 26,049 ordered display clock traces. It extracts
the reference and port recovery and window-update wrappers, including
their order around logging and property notification. The cases cover
clock initialization, monotonic user interaction within the X11 time domain,
wrap and half-range boundaries, and a diagnostic callback that advances
the user clock before recovery reads it again.

The standalone activation probes also compare live compositor sessions.
A valid Wayland token is consumed on its issuer, then replayed against
another mapped window with the same seat, surface and serial. Replay
leaves focus unchanged. A fresh token transfers focus in `leave → enter`
order. In the XWayland probe a real X server timestamp comes from
`PropertyNotify`. A stale `_NET_ACTIVE_WINDOW` request keeps the active
window and marks the minimized target for attention. A fresh request
restores and focuses the target and clears attention. CI compares the
stable client traces and retains raw logs on failure.

The [GTK shell startup probe](checks/gtk-shell-startup-parity.rs) compares
256 ordered sequences through the archived and current GTK Wayland
handlers. It checks lookup, duplicate launches, stored workspace and time,
completion, explicit removal, attention and activation. Three GR8-only
cases retire the target during completion or workspace changes, or close
the display during the launch timestamp round trip. The archived null-ID
comparison for `set_startup_id` uses an empty registry.
The paired Wayland client runs the existing GTK library with xdg-activation
disabled on the client and confirms `gtk_shell1.notify_launch` and
`gtk_shell1.set_startup_id` on the wire. The GTK-specific focus request
is covered by the source probe.

The [GTK shell resources probe](checks/gtk-shell-resources-parity.rs)
compares 256 ordered sequences through the archived and current
constructors, resource bindings, destructors and preference callbacks.
It checks initial capabilities, unchanged preferences, unrelated events
and broadcast order. A GR8-only case retires and replaces a binding
during dispatch. The paired GTK Wayland client compares the initial
`gtk_shell1.capabilities` payload. Preference-change broadcasts are
covered by the source probe.

The focus selection probe checks 4,096 generated and 72 directed traces
against the pinned workspace source. It covers click, mouse and sloppy
policy, pointer hit testing at fractional and shared edges, ancestor
and MRU fallback, deferred input focus and changes during the selection
callbacks. The intentional lifetime guard skips raising a window that
was unmanaged during its focus callback.

The click focus probe compares 4,096 generated pointer and touch
events and a directed asynchronous handoff against the original C.
It covers modifier and grab precedence, including inhibited shortcuts
and menus. Two intentional differences suppress stale drag or menu
effects after a callback replaces the request or unmanages its window.
The workspace probe also checks fresh MRU or clearing focus when the
candidate disappears before the request can move focus off the excluded
window. Twelve native focus scenarios passed on each compositor.

Rust pointer-policy tests cover motion sampling, pointer-rest timing,
containment query order and mouse versus sloppy desktop behavior. The
pointer adapter preserves a replacement timeout queued by a focus
callback. Ten strict native focus cases passed with the pointer port,
and exported ELF symbols and metadata matched for all four libraries.

The autoraise owner tests check cancellation before attaching a replacement,
the same target with a new source ID, and rejection of an old source or
target. The native comparisons include sloppy focus with autoraise, pointer
rest, click-to-focus, workspace unmanage and XWayland. Native scheduling still
uses the compositor's thread-default Mtk context. A separate disposable
test replaces the pending target and destroys its window before the timeout
on both Wayland and XWayland. Both reference sessions and both GR8 sessions
completed with the same outcome.

The pointer-rest owner probe uses real GLib sources and GObject references
in a private thread-default context. Eight ordinary traces match the pinned
C source. The directed tests verify that completion retains a replacement
queued by focus, that the latest request wins when releasing an old target
synchronously queues a new one, and that shutdown refuses a request from
source destruction. The original C can leave an extra registered timeout
in the latter two cases. The native Wayland test retains its pointer and
keyboard focus assertions. The XWayland comparison checks the same delayed
and eventual keyboard focus transitions.

The deferred-grab fixture opens two actual Clutter stage grabs and checks
that each backend waits for the last release to focus the newest pending
window. A second sequence destroys the newest target and checks that
releasing the grab does not choose the old target. This fixture runs on
both the pinned reference and GR8. It complements the existing overview
focus and X11 ICCCM default-focus checks.

The pointer-window fixture replaces the observed window, closes the former
target and checks that invalidating sticky focus still focuses the current
pointer window. It runs with real Wayland and XWayland clients on each
compositor. An owner test verifies that clearing one observer on a window
preserves the other observer's full handler ID.

The keyboard focus owner keeps the observed target and its pending property
publication in one Rust state. All C readers use the public transfer-none
getter. Twenty native focus sessions check normal and reentrant
transitions, destruction, MRU and protocol focus on Wayland and XWayland.

The sticky mouse focus probe runs the archived C callback and the Rust
owner with real GLib sources. The original loses the replacement ID when
an active callback schedules another idle, and it can run pending idle
work during close. GR8 cancels the exact source, retains a nested
replacement until it is consumed or canceled, and rejects scheduling after
retirement. A separate context-switch case verifies that cancellation does
not target the source in the newly current context.

The Rust observer and clients run a normal transition and four synchronous
reentry probes in both native compositors with Wayland and XWayland. The
validator checks the display and window notification order, all three
`has_focus` flags and the MRU order. The Wayland client reads
`wl_keyboard`. The XWayland client reads X input focus and
`_NET_ACTIVE_WINDOW`, requiring agreement on normal transitions and the
repaired transitions. The same traces ran in isolated GNOME Shell with
100% and 125% virtual outputs. The nested losing-focus handler calls the
public window activation API. The final state is captured before the
clients disconnect.

| Case | Pinned Mutter 51.1 | GR8 |
| --- | --- | --- |
| A → B | Display, only focus flag, MRU and seat agree on B | Same causal trace |
| B request invokes C in `focus-window` | Display and MRU report B, seat reports C, late handlers also receive B | Display, only focus flag, MRU and seat agree on C. Late handlers receive C |
| B request invokes C through a second display signal | Late handlers still receive B. X input focus can diverge from the reported active window | Display, only focus flag, MRU and input focus agree on C. Late handlers receive C |
| A loses focus and activates C | Display and MRU report B, both B and C have focus, seat reports C | Display, only focus flag, MRU and seat agree on C |
| B closes during `focus-window` | Display retains closed B and seat has no focus | Display, only focus flag, MRU and seat agree on A |

The display focus owner probe additionally compares the production Rust
owner with the C storage operations extracted from GR8 immediately before
the port. Pinned Mutter 51.1 does not have this generation or publication
slot. The probe checks 512 seeded sequences and a directed case for nested
emission, superseded operation requests and notification coalescing. A Rust
unit test checks generation wrap. The native cases above check the
corresponding client and compositor effects through real GObjects.

The attached-modal appearance probe checks the inherited focus and blur
notifications. It also checks four lifetime guards for callbacks that
change focus, detach a child, unmanage a parent or reparent an ancestor.
The adapter holds the GObjects while the callback runs and checks the
live ancestry links before continuing. Seven native modal and transient
scenarios passed on each compositor.

The modal selection probe compares 4,096 generated window trees against
the pinned C routine. It covers sibling order and deep branches, and
verifies that each new level is selected in the original list order.
The native adapter owns the list and reads the backend's readiness.

## Mutter stacking tests with zero active outputs

The upstream stacking runner uses a test backend that can remove and restore
the last virtual output. Prepare a disposable build environment with GTK 3
development files, umockdev (including its preload library), Python
dbusmock, XWayland and Mesa software rendering. Use the same source trees
and build options as in the native comparison. For these separate build
directories, override the test and introspection options as shown here.

```bash
stacking=(-Dtests=enabled -Dmutter_tests=false -Dcogl_tests=false
          -Dclutter_tests=false -Dinstalled_tests=false -Dintrospection=false)
for tree in reference mutter; do
  source="$tree"
  if [[ "$tree" == reference ]]; then source=build/reference; fi
  build="build/dispatch-stacking-$tree"
  meson setup "$build" "$source" "${options[@]}" "${stacking[@]}"
  ninja -C "$build" -j4 src/tests/mutter-test-runner src/tests/mutter-test-client \
    src/frames/mutter-x11-frames src/compositor/plugins/libdefault.so \
    data/gschemas.compiled src/tests/gschemas.compiled
done
```

Run the next block inside the disposable sandbox or VM, exposing the sources
and each build at their original absolute paths. Give the runner a private
user runtime and writable build outputs. Keep the host D-Bus sockets and
device nodes outside the sandbox.

```bash
export META_DBUS_RUNNER_DISABLE_LOGIND_PASSTHROUGH=1
export GSETTINGS_BACKEND=memory LIBGL_ALWAYS_SOFTWARE=1
for tree in reference mutter; do
  meson test --no-rebuild -C "build/dispatch-stacking-$tree" --print-errorlogs \
    unmaximize-headless map-after-headless maximize-unmaximize-race \
    fullscreen-after-tiled fullscreen-maximize fullscreen-unmaximize \
    move-maximized-to-monitor unmaximize-placement workspace-maximized \
    workspace-unmanaging-window workspace-only-on-primary-focus
done
```

`unmaximize-headless` covers deferred unmaximize and maximize with no
outputs, followed by geometry after a display returns. `map-after-headless`
covers first mapping and placement after an output returns. Both include
Wayland and XWayland clients.

## Workspace hotplug with mixed-scale outputs

The native job runs `workspace-hotplug` and `workspace-monitor-scale` with
private 100% and 200% virtual outputs and both Wayland and XWayland clients.
The first fixture removes a 200% output containing maximized windows on an
inactive workspace. It checks the new monitor, window geometry, visibility
and focus for both clients. It then removes the last output and adds a
replacement, checking fullscreen restore and unminimize. The second fixture
removes the output of a focused fullscreen window and changes the surviving
output from 200% to 100%. It checks fullscreen, minimized and maximized
windows across the change. The test plugin uses zero-duration animations.

Run these commands in the same disposable environment as the stacking
checks, with both fixtures and their monitor configuration overlaid on the
pinned reference as in the native workflow.

```bash
meson test --no-rebuild -C build/mutter --print-errorlogs \
  workspace-hotplug workspace-monitor-scale
meson test --no-rebuild -C build/original --print-errorlogs workspace-monitor-scale
meson test --no-rebuild -C build/original --print-errorlogs \
  --logbase workspace-hotplug-original workspace-hotplug
```

The last command is a separate reproduction. Pinned Mutter 51.1 aborts
while resolving the retired monitor's index in the new output list. The
workflow checks the corresponding assertion in the reference log. The
shared scale-change scenario and both GR8 scenarios must pass.

The hotplug fixture unmaximizes the Wayland window before removing the
last output. Mutter's runner also checks that every visible window
intersects its reported output, so this catches restoration to floating
geometry saved on the removed output.

## Constraint freshness

The [display probes](DISPLAY-CHECKS.md) cover nested moves and resizes,
monitor removal and scale changes, workspace A to B to A, replacement of the
active workspace, a window moving to a workspace with a different work area,
and a strut change with an immediate work-area cache rebuild.
The last four also run as required native Wayland checks. GR8 discards the
interrupted outer calculation before dispatching another external constraint.
A subsequent request must publish the expected position in the current region.
Before the fix, the previous GR8 could publish the stale outer position after
a workspace round trip or a strut change. The latter caused an invalidated
region read in a separate Mutter 51.1 Shell run.

## Window geometry generations

The Rust owner tests run 131,072 deterministic counter transitions and
check wraparound, independent layout and monitor updates, and rejection of
a rebase after a newer client commit. A direct move can supersede an
ordinary geometry publication while allowing a required client response to
rebase against the latest state. These tests do not use Wayland wire serials
as geometry identities.

The native checks cover interactive move and resize, XWayland resize with
work-area changes, client size constraints, fullscreen, and mixed output
scales. The five isolated [Shell scale and buffer cases](DISPLAY-CHECKS.md)
exercise both integer scale changes, output removal, and follow-up buffers
arriving while the older constraint is active.

## Unconstrained window rectangle

The two Rust owner tests check that initial and protocol updates preserve
validity, publication sets it, and monitor relocation preserves it. The
exact-source geometry probe compares 8,192 move and resize sequences,
8,192 monitor transfers, 15,360 frame/client/buffer conversions and 24,576
X11 gravity conversions. Native cases cover viewport, Wayland fractional
scale and popup placement, XWayland resizing, initial window mapping and
restoration across output changes.

## Saved maximize and fullscreen geometry

The saved-owner comparison extracts the Wayland and X11 capture routines
and the pinned size-scaling function. It compares 8,192 deterministic
requests with partial axes, acknowledged fields, drag state and scaling.
It also verifies that maximizing or rescaling does not modify the fullscreen
slot. A separate Rust test checks saturating a finite out-of-range dimension.

The `restore-cross-monitor` fixture maximizes a window, drags it to the
other output while it remains maximized and restores its original size
and the new position. It runs with real Wayland and XWayland clients on
both Mutter builds.

## Buffer geometry ownership

The buffer owner tests check whole, size-only and origin-only updates and
their change results. The native suite includes Wayland subsurfaces and
viewport tests, fractional scale, pointer confinement, and XWayland frame
and resize behavior. The exact-source frame/client/buffer comparison
continues to exercise the coordinate conversions.

## Icon geometry ownership

The icon probe compares 2,048 generated sequences against the public
getter and setter extracted from pinned Mutter 51.1. It checks setting
and clearing values, null queries, untouched outputs and override-redirect.
A live XWayland client sets, replaces and deletes `_NET_WM_ICON_GEOMETRY`.
The compositor observer reads the public getter after each PropertyNotify
update, and the native job compares the four client-visible states and
null-output query results with the reference.

## Nested mapping inhibition

The mapping probe compares 2,048 sequences of 64 operations with the
original public inhibit, release and query functions. The queue observer
checks the state visible as each recalculation is enqueued. The
`window-mapped-inhibit` native suite verifies the single and nested paths
on Wayland and XWayland. Its visibility assertions run on both builds.

## First-show maximization

The auto-maximize probe compares 512 sequences of 32 actions against the
original code with real GLib idles. It exercises reparenting, cancellation
and replacement queued synchronously in the native maximize effect. A
separate GR8 case checks exact-source cancellation after a context change.
The native `auto-maximize` and `auto-maximize-dialog` fixtures include
Wayland and XWayland with client-side and server-side decorations.

## X11 group ownership

The archived-source probe compares 225 cases covering XCB attribute failure,
property reload, reference release and removal order. It also checks the
owned list copy and the order of native registration, property loading and
retirement. The paired XWayland fixture observes membership through the
public Mutter API while a real client changes `WM_HINTS`, closes the last
member and reuses the leader. The first-show fixture checks the resulting
group `_NET_STARTUP_ID` fallback on XWayland and absence on Wayland.

## X11 session hints

The exact-source probe compares 512 ordered X11 session-property traces
with Mutter 51.1. It covers direct and transient-ancestor leaders, missing
or empty IDs, Latin-1 bytes and both workaround preference values. The
paired XWayland group session also checks the actual leader ID, the legacy
client-supplied ID and a leader without an ID through Mutter's X11 logs.

## Wayland idle inhibition

The [archived-source probe](checks/wayland-idle-inhibition-parity.rs) compares
1,024 seeded sequences and four directed cases. It checks actor visibility,
resource teardown during proxy creation and inhibition, pending visibility
changes, full-width cookies, and cancelled proxy creation. The native
adapters share the fixture's asynchronous service model and GVariant
payloads. A weak GObject observation separately verifies that successful
retirement releases GR8's session proxy. The paired `wayland-idle-inhibit`
suite runs Mutter's instant-destroy client against both compositors.

## Wayland foreign surfaces

The [archived-source probe](checks/wayland-xdg-foreign-parity.rs) compares
128 seeded export lifecycles and three directed cases with Mutter 51.1.
It checks handle bytes, collision retry and key reuse after retirement,
role validation, newest-first invalidation, and resource data clearing.
The ordinary traces also track child replacement, null assignment,
child unmap and explicit import destruction. Two GR8-only mock cases
retire the imported or exported resource during transient cleanup and
assert a single user-data clear for each resource. The paired
`wayland-xdg-foreign` suite exercises v1 and v2 transient chains and
imported child destruction.

## Wayland frame callbacks

The [deadline probe](checks/wayland-frame-deadlines-parity.rs) compares
128 seeded 80-step sequences and directed cases with the exact archived
Mutter 51.1 source. Real GLib sources attach to a private thread-default
context. The probe checks immediate delivery, future deadline coalescing,
view replacement and shutdown. GR8-only cases cover nested rearm and view
retirement during dispatch. The fixture stubs timerfd creation.

The [archived-source probe](checks/wayland-frame-callbacks-parity.rs) compares
512 seeded traces and two directed sequences using the pinned and current
surface, actor and cursor adapters. It exercises callback request order,
cached merge order, roleless application and teardown, role transfers,
redraw scheduling, native callback cancellation and timestamp width.
Two additional GR8-only transport cases use a mocked send to retire the
current or next resource and check listener cleanup.
The paired `wayland-xdg-shell`, `wayland-subsurface` and `wayland-cursor`
suites exercise the role paths in the running compositor.

The [compositor registry probe](checks/wayland-frame-callback-surfaces-parity.rs)
compares 512 seeded sequences using the exact archived entry points and
current adapters. It checks actor availability, primary-view and flush
selection, duplicate suppression, newest-first order and timestamp
truncation. Three GR8-only cases cover re-registration, retirement of an
upcoming surface and nested dispatch. The same paired native suites and
`wayland-stable-rounding` exercise delivery to real clients.

The registry probe also compares 512 FIFO barrier sequences against the
archived compositor. It checks actor availability, obscurity, mapped
state, primary-view selection and the order in which the compositor
unblocks transactions. A GR8-only case checks that release preserves
registrations created while reconsidering an eligible surface. The
paired native presentation probe sets a FIFO barrier on the first
buffer commit and waits for it on the next commit.

## Wayland surface transaction chains

The [cached commit probe](checks/wayland-subsurface-commit-parity.rs)
compares 256 deterministic sequences with the archived Mutter 51.1
sync and desync requests, local mode query, transaction creation and
parent handoff. A directed case reenters transaction creation during
parent merge and checks that Rust preserves the replacement cache.

The [surface transaction probe](checks/wayland-transaction-graph-parity.rs)
compares 512 seeded sequences of 96 operations using the archived Mutter
51.1 commit and application order. It checks same-surface ordering, shared
successors and independent progress across surfaces. Directed cases cover
commit during apply, exact withdrawal and stale head rejection.

The [live subsurface probe](checks/wayland-config-trace.rs) commits two
different SHM buffers to a synchronized child before committing its
parent. Round trips verify that only the superseded buffer is released
and only its presentation feedback is discarded while the child state
is cached. The parent commit presents the latest child buffer and
completes both frame callbacks newest first. A third child commit stays
cached until the child switches to desynchronized mode. Both trees run
the probe with XWayland enabled and disabled. The comparison uses event
order and ordinal IDs without wall-clock or commit-timing requests.

## Wayland transaction entry ownership

The [entry probe](checks/wayland-transaction-entry-parity.rs) compares
256 deterministic traces and a directed release case against the exact
archived Mutter 51.1 entry functions. It records pending state identity
across cached commits, whole-state transfer, latest subsurface position,
and release of the buffer use before GObject state finalization. The
native subsurface and popup suites exercise the corresponding roles.

The [membership probe](checks/wayland-transaction-entries-parity.rs)
compares 256 deterministic insertion, lookup, merge and teardown
sequences with the archived table functions. It verifies GLib key
order and normalized merge and retirement events. A directed case
checks that the destination keeps the inherited strong surface
reference until teardown, where the surface retires before its entry.
The same probe covers Rust allocation, explicit committed retirement,
retirement following successful apply and the compositor shutdown drain.
A nested retirement during surface unlink preserves the outer teardown.

## Wayland transaction commit preparation

The [commit probe](checks/wayland-transaction-commit-parity.rs) compares
512 ordered traces with the former native GR8 commit function at
`e395c516a7`. It covers mixed fence results, placement dependencies
adding new surfaces, busy surface queues, deadline ties, the deadline
boundary and timing without a frame clock. The paired live tests below
compare common wire behavior with Mutter 51.1.

## Committed Wayland transactions

The [committed queue probe](checks/wayland-committed-transactions-parity.rs)
compares 512 retirement traces with the archived Mutter 51.1 commit-link,
free and finalize paths. It checks out-of-order withdrawal, uncommitted
transaction disposal, FIFO shutdown and buffer-source destruction before
surface state. A GR8-only case withdraws one transaction and registers
another during the native shutdown effect, then checks the exact retirement
order.

The [dispatcher probe](checks/wayland-transaction-dispatch.rs) exercises
the production Rust owner in isolation. It checks deduplicated successor
order, blocked transactions, nested same-surface and independent dispatch,
shutdown reentry, and stale tickets when a transaction address is reused
during readiness or application.

The [application order probe](checks/wayland-transaction-apply-order-parity.rs)
compares 1024 generated transactions with Mutter 51.1. It checks placement
before sorting, state application, reverse child synchronization, and
successor publication on the same initial hash table key order. The
fixtures include absent payloads, reparenting, tied siblings and a
directed nested subsurface chain. The paired native subsurface suite
continues to exercise the real protocol and actor effects.

## Timed Wayland transactions

The [timed transaction probe](checks/wayland-timed-transactions-parity.rs)
compares 512 mixed schedules with the archived Mutter 51.1 compositor and
transaction release code linked to GLib. It varies FIFO wait and barrier
flags, actor availability, mapping and obscuration, missing entries,
surface-chain predecessors and pending fences. The same blocker decisions
are required with the FIFO clause from maintained commit `c6c1f2552b`.
Directed cases check the 51.1 actor-query order, the deadline boundary,
newest-first order for equal timestamps, duplicate registration, and
continued FIFO or fence blocking after timed release.
A GR8-only dispatch case checks withdrawal and replacement during the
native apply effect. The paired live Wayland probe sends a future
`wp_commit_timing_v1` timestamp on the second commit, alongside its FIFO
wait, and requires the presented timestamp to meet that deadline.
After the deadline, an independent surface requests a redraw so the
pinned before-update path can release the timed commit. With an idle
output, both builds missed the second feedback in the initial paired run.

The fallback check uses a real GLib source and verifies its default-idle
priority, earliest deadline, rearming after release or withdrawal, and
disconnection while a transaction is due. It checks that frame dispatch
can release the transaction first and that FIFO and fence blockers
survive fallback release. A separate GR8 live run omits the independent
redraw and compares the resulting presentation events.

## Pending Wayland commit scheduling

The [schedule probe](checks/wayland-pending-schedule-parity.rs) compares
512 deterministic traces against the archived Mutter 51.1 FIFO and
commit-timer request handlers. Its reset and merge reference includes
maintained commit `55b4d95a85`, which intentionally differs from 51.1.
Directed cases cover duplicate and invalid timestamps, destroyed surfaces,
zero, timestamp wrapping, reset followed by a new timestamp and merges
between timed and untimed states. The live timed transaction probe above
checks the common presentation order on both builds.
The same probe compares all combinations of a FIFO request, actor and
frame clock with the 51.1 publication block. It asserts the intentional
publication difference from maintained commit `f4154ec260` separately.

The live subsurface timing probe runs on both native builds with XWayland
enabled and disabled. A synchronized child caches an explicit zero and
then a future timestamp before the parent commits. Both builds must
preserve the same buffer retirement and frame callback order. GR8 checks
the presented timestamp against the later target, then sets a new timestamp
on the reused pending state and checks its presentation after desync.
Pinned 51.1 must instead return `wp_commit_timer_v1.timestamp_exists`
for the new request. The workflow records these expected outcomes
separately.

## Pending Wayland color payloads

The [color probe](checks/wayland-pending-color-parity.rs) compares
256 deterministic request, merge, apply, commit and reset traces with
the archived 51.1 code. GObject weak notifications record reference
retirement order. The native `wayland-color-representation` suite
checks the protocol and committed representation on both builds.

## Pending Wayland explicit synchronization

The [pending sync point probe](checks/wayland-pending-sync-points-parity.rs)
compares 256 seeded 64-step traces with the exact archived Mutter 51.1
setter, reset and merge. Real GObjects track point reuse, retirement
order, timeline and 64-bit point replacement, absent slots, and
bidirectional transaction merge. Two GR8-only cases check that a
retirement callback sees the complete pair and can update the live
slot during merge or clear. The fixture uses synthetic timelines and
does not exercise physical DRM syncobj submission or signaling.

## Pending Wayland attachments

The [attachment probe](checks/wayland-pending-attachment-parity.rs)
compares 256 deterministic sequences with the archived Mutter 51.1
request and state paths. Real GObject signals and weak notifications
report resource destruction and finalization. The trace covers legacy
attach and modern offset requests, same-buffer reattachment, an invalid
offset, resource destruction before and after commit, a null attachment,
offset-only merges, superseded use counts and texture transfer.
The fixture uses stand-ins for native import and uses bounded offsets
within the defined range of the original C arithmetic.

## Pending Wayland subsurface placement

The [subsurface placement probe](checks/wayland-subsurface-placements-parity.rs)
compares 256 deterministic sequences with the archived Mutter 51.1
enqueue, merge, transaction dependency traversal and retirement paths.
It checks empty queues, both merge directions, child-before-anchor
registration, optional anchors, and destruction order with real GObject
weak notifications. The paired native `wayland-subsurface` suite covers
reparenting, unmapping, and invalid placement requests.

## Wayland transaction buffer source readiness

The [buffer source probe](checks/wayland-transaction-buffer-sources-parity.rs)
compares 256 seeded sequences of 96 source admissions, deliveries and
cancellations with the archived Mutter 51.1 transaction adapters and commit
selection expression. It mocks implicit and explicit fence readiness on a
real private GLib context. The trace includes explicit-first selection,
fallback, duplicate suppression, the remaining blocker state during
reconsideration and cancellation from a running callback. Directed GR8
cases check reentrant admission after an explicit fence failure, stale
dispatch identity and cancellation after failed attachment.

## Window suspension

The suspension probe compares 512 sequences of 32 operations with the
archived Mutter code using actual GLib timeout sources. The directed
case checks that a nested transition to Hidden retains its new timeout.
The native Wayland suite compares normalized configure, ack and commit
events and tests timeout expiry. The XWayland observer compares GObject
suspend states through minimize, restore and close with a pending timeout.
The Wayland observation probe compares 2,048 sequences of eight
operations. It exercises resend suppression and reads the latest
observation after a reentrant configure clone. The existing native
wire check still compares the suspension configure, ack and commit
sequence on both Mutter builds.

## Per-window scheduling marker

The marker probe compares 65,536 enqueue, remove and flush decisions
with the archived code. A directed case exercises an unminimize request
queued by `window-visibility-updated`. On both backends, GR8's second
raise finishes the new request synchronously. Pinned Mutter handles
the request in its next asynchronous batch. Both runs wait for the two
notifications before closing the clients.

## Display window queues

The display queue probe compares 16,384 original list and MetaLater
operations, including prepend order, cancellation and nested successor
requests. A GLib lifetime check drops an original window reference inside
an extracted batch and checks finalization after batch cleanup. The mixed
native fixture verifies that a visibility batch hides Wayland and XWayland
windows together, and that restoring them from the callback starts a new
batch.

## X11 requested geometry

The source probe compares 2,048 generated sequences of requested rectangles
and normal size hints with Mutter 51.1. The native XWayland test publishes
size hints containing obsolete coordinates, observes the new minimum size,
then sends a position-only ConfigureRequest and checks that the preceding
size remains in effect. The [live fixture](XWAYLAND-CHECKS.md) compares
geometry in all three stages.

## Committed Wayland size hints

The shared size-hint owner is checked against 2,048 X11 normalization
sequences and 2,048 Wayland sequences covering min/max changes, clears
and fractional rescaling. The X11 comparison includes diagnostic order
and live constraints and property reloads through XWayland.

The accepted-hints probe compares 2,048 sequences of eight commits with
Mutter 51.1. It checks explicit zero, partial requests, resource
availability for errors, geometry reapplication and the order of native
minimum, maximum and feature effects. The native `wayland-xdg-shell` suite
includes applying limits and mapping an initial buffer that exceeds the
accepted maximum.

The pending-hints probe also exercises setter, reset and surface-state
merge through the same generated commit operations. A separate native
comparison normalizes client object IDs and configure serials while
retaining serial identity between dispatch and acknowledgment. The
`apply-limits` trace compares every captured event through the test
client's second acknowledged commit. The client ignores configures while
waiting for its final frame. Complete unacknowledged configure pairs for
the same surface after that commit are counted for both builds. A partial
pair, an event for another surface or a mismatch in the applied prefix
fails the comparison. The `invalid-limits` trace compares all captured
events. Six Rust tests cover these trace boundaries and failure cases.

## Live window edge constraints

The window-state comparison checks the stored edge snapshots in its
79,321 generated cases. Native tiling exercises the xdg configure state
lists and GTK edge messages. The XWayland test verifies
`_GTK_EDGE_CONSTRAINTS` for normal, left-tiled, right-tiled, maximized
and restored windows.

## Wayland pending surface regions and damage

The [source probe](checks/wayland-surface-regions-parity.rs) compares
512 deterministic sequences against the exact Mutter 51.1 request, merge,
reset and apply fragments. Both paths use the pinned Mtk region operations.
It covers damage in surface and buffer coordinates, copied request
regions, aliased pending and applied regions, empty and explicit default
updates, blur replacement and destruction, and rootless XWayland input
scaling. The probe compares both Mtk diagnostics that can occur when
merging an explicit default input or opaque region. The native paired
scenarios exercise the surrounding Wayland and XWayland surface paths.

## Wayland fractional-scale bindings

The [source probe](checks/fractional-scale-parity.rs) compares 1,536
resource, rebinding and preferred-scale traces with the exact Mutter 51.1
handlers. It checks initial monitor lookup, duplicate binding, unbound
publication, epsilon suppression, 120-unit rounding, and both destruction
orders. Directed Rust cases verify reentrant publication and clearing the
binding before surface destruction effects. Native CI runs the paired
`wayland-fractional-scale` and `wayland-stable-rounding` fixtures and
the existing mixed-scale output and XWayland geometry suites.

## Wayland output bindings and publication

The [source probe](checks/wayland-output-snapshot-parity.rs) compares
256 ordered sequences with archived Mutter 51.1. It extracts the native
binding and destruction entry points, checks the borrowed list and its
backlinks, and observes initial and repeated publication, both versioned
done paths, current and preferred modes, refresh rates, geometry,
transforms, fractional and XWayland-only scale changes, and hotplug
retirement. GR8-only cases check same-address replacement, nested
publication, retirement during dispatch and the complete replacement
snapshot during a mode finalization callback. Hosted CI runs the existing
paired fractional-scale, XWayland, mixed-scale resize and workspace
hotplug fixtures.

The [output index probe](checks/wayland-output-index-parity.rs) compares
128 rebuild sequences and nested hotplug from a retirement signal with
the exact archived rebuild and monitor-spec functions. It checks active,
inactive and empty monitor sets, reuse with equivalent specifications,
changed specifications, table order, lookup and retirement order. The
fixture dispatches real GLib sources in a private thread-default context
and advances their ready time. A GR8-only case closes the owner with
pending timers and verifies that the output and sources are released.
Two further GR8 cases inject a nested rebuild at global creation and in
a GObject weak notification during update. They verify that the newer
table stays visible, stale monitor work stops, and both detached tables
release their outputs. The fixture models the synchronous callbacks in a
private GLib context.

## Wayland presentation frame sequence

The [source probe](checks/presentation-feedback-parity.rs) compares
1,024 seeded sequences of 32 frames through both native adapters. It
covers same-frame deduplication, hardware sequence wrap, output changes,
absent outputs, client-specific output events, clock conversion and both
protocol versions. It compares eligibility for the one-time warning.
The paired Wayland wire probe checks two visible commits with simultaneous
version 1 and 2 feedback resources, both with and without XWayland enabled.
Virtual outputs do not exercise hardware variable refresh rate.

## Scheduled Wayland presentation feedback

The [source probe](checks/presentation-queue-parity.rs) compares 512 seeded
96-step schedules with Mutter 51.1. It checks ordered feedback and output
lookups across views, frame splicing, empty paints, older-frame discard,
resource destruction and monitor changes. The GR8-only nested reset case
checks that feedback already detached for dispatch is discarded after the
reset. Native CI also runs live version 1 and 2 feedback with and without
XWayland, plus the paired virtual hotplug and mixed-scale cases.

Another 256 schedules compare waiting-surface registration and after-paint
collection with the exact archived handlers. A directed case checks
newest-first readiness, duplicate registration, empty feedback, missing
actors, a different primary view and disposal. Rust-only cases cover
registration replacement and a monitor reset during readiness.

The same probe compares 512 pending feedback traces using the archived and
current request, merge, apply, reset and resource unlink code. A directed
case checks newest-first retirement, merging from an empty state and
client destruction while pending. The paired live
Wayland probe destroys a surface with uncommitted version 1 and 2
feedback and checks that both are discarded newest first. It runs with
XWayland enabled and disabled.

## Wayland buffer scale and transform

The [source probe](checks/buffer-mapping-parity.rs) compares 1,024
sequences with Mutter 51.1. It checks request validation, transaction reset
and merge, commit-time scale and later application. The XWayland provider
also records the transform visible at its scale lookup. Paired native CI
runs the upstream eight-transform rendering fixture, cursor scaling,
subsurfaces and the existing XWayland geometry tests.

## Wayland viewport requests

The [source probe](checks/viewport-parity.rs) compares 2,136 `set_source`
and `set_destination` requests with the exact Mutter 51.1 handlers. It
checks fixed-point boundaries, unset geometry, absent surface and pending
state, native error text and the resulting geometry. Another 1,024 cases
compare pinned source for reset, independent source and destination merges,
paired unset, XWayland normalization, refresh decisions and application.
They cover stale payloads and positive destination widths rounded to zero.
A Rust-backed check verifies that detaching a retired resource leaves the
current binding live. Paired stable-rounding, viewporter buffer, fractional
scale and XWayland cases exercise the native commit paths. The Wayland
cursor suite exercises shape and delayed cursor updates through the native
adapter.

## Deferred XWayland surface associations

The [source probe](checks/xwayland-associations-parity.rs) compares 512
seeded schedules against the archived compositor functions. It pairs
surface arrival and window unmanagement with real GObject observers and
checks effect order and observer membership. Rust-only cases cover ID
replacement, nested notification and replacement, finalization and
registry shutdown. Paired native CI also runs Mutter's `xwayland` and
`wayland-x11-interop` suites.

## XWayland coordinate conversion

The [source probe](checks/xwayland-coordinates-parity.rs) compares 32,768
seeded point and size scenarios through the four exact archived and actual
XWayland entry points. It covers both directions, the three Mtk rounding
strategies, rotated and unrotated crop sizes, buffer scale, absent outputs,
and signed saturation. A separate Rust case verifies a zero extent with a
bufferless viewport axis. Paired native XWayland geometry and viewport
tests continue to exercise the effect of conversions on managed windows.

## Applied Wayland geometry scale

The scale probe compares 2,048 sequences of eight factor, reconciliation
and actor publication operations against pinned Mutter. Native tests
exercise fractional scale, stable rounding, mixed-scale interactive
resize and monitor changes. The Shell integer-scale fixture compares
geometry when increasing or decreasing scale, removing an output and
receiving a newer client commit during a scale change.

## Custom window frame extents

The frame-extents probe compares 2,048 sequences of six X11 property,
Wayland surface and rescaling operations against archived Mutter.
The live XWayland comparison reads initial and changed
`_GTK_FRAME_EXTENTS`, explicit zeroes and property removal while the
window remains managed. Native tests also exercise Wayland fractional
scale, frame conversion and mixed-scale resize.

## Pending Wayland configure acknowledgment

The acknowledgment probe compares 2,048 sequences of twelve operations
covering request replacement, reset and batched merges, including zero
and wraparound values. The native comparison normalizes each xdg surface
and its paired wl_surface, then checks creation, configure, acknowledgment
and commit order. The same serial identifies a configure and its ack.
Both popup focus and fullscreen after tiling exercise the wire comparison.

## Wayland window configure queue

The queue probe drives 2,048 seeded sequences through the archived GList
code and the Rust queue. It compares four acknowledgment operations per
sequence, the selected configuration, the remaining serials, resize
classification and the order in which references are released. Directed
cases cover duplicate and wrapping serials, a missing initial
acknowledgment and an insertion during the release of a detached
configuration. The live trace comparison exercises the same configure,
acknowledgment and commit order from both builds.

## Wayland configure reference snapshots

The snapshot probe runs Mutter's archived configure and acknowledgment
paths alongside the Rust owner. GLib weak notifications observe what
happens when releasing an old configuration triggers a nested send or
acknowledgment. A nested send before the outer wire message keeps the
outer configuration last. After the outer wire message, the callback
sees that outer configuration and a later nested send remains last.
Each commit applies geometry from its own acknowledged snapshot,
including when release invokes a nested acknowledgment.

The same probe compares 2,048 seeded sequences of six move and commit
operations for the deferred state-change marker. It compares geometry
and move flags through immediate and deferred moves, matched and
missing acknowledgments, repeated commits and unrelated flag changes.

## Applied XDG surface geometry

The surface geometry probe compares 2,048 sequences of eight
operations against archived apply, reset and read code. It covers
clipping, empty geometry fallback, and nested resets and applications
during warnings. The native suites exercise invalid basic and
subsurface geometry, surface reuse, popups and XWayland. Causal
order is compared per client when several clients share a trace.
The same probe covers pending request, reset, merge, derived dirty
state and applied geometry. The size-hint probe checks the pending
geometry used for bounds validation.

## XDG popup reposition

The archive probe compares 16,384 operations. The native Rust client
checks zero and repeated tokens, queued requests, and closing with a
request outstanding at 1× and 1.25×.

## Window compositor presentation

The presentation probe compares 12,288 generated operations with the
archived show, hide and unmanage code. It covers buffer readiness,
drag-suppressed effects and pending effects. Directed tests retain native
objects through the effect and check that a newer queued effect survives
a nested publication. The mixed Wayland and XWayland window-queue
fixture observes the same hide and restore batches through native actors.
The privileged KMS cursor-hotplug test was built on both trees. Its
runtime requires a disposable KMS environment.

## First-show focus and startup time

The first-show probe compares 512 seeded sequences of 16 operations
against archived startup and first-show code. It covers an explicit
zero timestamp, clearing hints, adopting an already-mapped window
and immediate and deferred focus. Directed reentry checks consume the
first-show request once and skip focus if the native roundtrip loses
the target. On both Wayland and XWayland the signal observer checks
focus, nested raise and shown in that order.
The XWayland observer waits for an actual hidden visibility pass before
releasing the first show and checking those same signals.

## Transient window relationships

The transient-family probe compares 512 seeded sequences of 24
operations against archived setter and retirement code. A directed
GObject finalization test checks both links before recursive reparenting
and verifies that a superseded sticky parent does not change workspace
scope. Another reentrant backend operation checks cycle prevention.
The Wayland and XWayland retirement observers both verify linked state
during `unmanaging` and `unmanaged`, and unlinking after those
signals. The existing stacking and focus assertions remain enabled.
The two XWayland parent-close fixtures combine the native destroy and
the runner's existing event boundary before the sanity check runs.
This keeps the check on both the forward and reverse relationships
after the compositor processes the close and queued X11 events.

## Display ping and pong

The archive probe compares 4,096 operations. The native Wayland and
XWayland observers check an immediate pong, timeout, later recovery and
closing a window with a pending ping.

## Window close dialog

The [source probe](checks/window-close-dialog-parity.rs) compares creation,
show and focus, repeated Wait, retry, Force Close, and recovery with archived
Mutter 51.1. It also checks replacement of a retry during dispatch, a retained
dialog's disconnected response, and retirement inside the native show hook.
It uses real GLib sources and GObject signals with controlled plugin hooks.
The existing Wayland and XWayland ping observer covers notification, recovery
and closing with a pending ping in a nested Mutter session.

```sh
rustc --edition 2024 -D warnings checks/window-close-dialog-parity.rs -o build/probe-close-dialog
G_DEBUG=fatal-warnings build/probe-close-dialog
```

## Initial workspace placement

The pinned-source probe covers explicit, unavailable and sticky
desktop hints, transient inheritance and active-workspace fallback.
Paired Wayland stacking tests exercise workspace membership. The
XWayland wire check reads the published desktop after mapping.

## XWayland workspace requests

The pinned-source probe compares window desktop changes, root activation,
legacy timestamp lookup and signed desktop-count requests. The live
XWayland probe also checks absent desktops and stick and unstick
requests after mapping.

## Workspace visibility and readiness

The window presentation probe compares 4,096 visibility and readiness
traces with the pinned C bodies. It varies minimized ancestry, mapping
inhibition, desktop or dock roles, and the Wayland buffer and XWayland
frame gates. The native Wayland and XWayland scenarios exercise mapping
and focus effects with live protocol clients.

## Window creation publication

The presentation probe compares 256 archived construction and
window-created traces. The native first-show observer checks actor and
workspace availability when Wayland and XWayland publish a window.

## External constraints

The archive probe compares registration, removal and callback order for
1,024 seeded constraint sets. Separate Rust-backed cases check that a
superseding operation or a workspace switch stops the remaining callbacks.
The native suite runs the existing external constraint fixture.

## Window title and WM_CLASS

The identity probe compares 512 sequences of 32 updates to the title,
class and instance. It observes their values during native notifications
and checks description updates. Paired first-show fixtures supply X11
WM_CLASS and Wayland app ID and inspect the public getters.

## X11 client machine and remote titles

The [source probe](checks/x11-client-machine-parity.rs) compares 512
ordered sequences with the exact Mutter 51.1 reload and title functions.
The traces include absent, matching and remote hostnames, raw bytes and
hostname lookup failure. They also cover the previous classification in
the diagnostic, title properties before and after the length boundary,
multibyte titles and publication and deletion of the visible title.
The paired first-show probes check the public remote flag and decorated
title for an XWayland window. The Wayland window reports no remote host.

## Window tags, roles, Mutter hints and accessibility metadata

The archive probe compares 1,024 seeded sequences of nullable metadata,
including invalid UTF-8 bytes and a nested update during the accessibility
bus-name notification. It compares the pinned X11 hints reload and
borrowed getter for repeated values and deletion, empty strings, and
unmodified key/value bytes. The paired XWayland GTK identity fixture
also checks the public hints getter and GObject property during each
notification. A GTK property notification acknowledges each repeated
hints request so the fixture can check that it emitted no hint notification.
The native suite exercises the original Wayland toplevel tag fixture
on both builds.

## GTK window identity

The [source probe](checks/window-gtk-identity-parity.rs) compares 4,096
updates against the archived Wayland batch setter and X11 property reloads
in a real GObject notification queue. It covers nullable strings, repeated
updates, exact notification order and retirement. The paired native
XWayland test sets, repeats and deletes all six UTF-8 properties. It checks
the public borrowed getters and GObject property values from 18 callbacks.
The Wayland batch comparison runs at the window setter boundary.

```sh
rustc --edition 2024 -D warnings checks/window-gtk-identity-parity.rs -o build/probe-window-gtk-identity
build/probe-window-gtk-identity
```

## Startup sequence registry

The [source probe](checks/startup-sequence-parity.rs) compares registry
mutation, lookup, pending state, polling and ordered timeout/completion
effects with the exact Mutter 51.1 source in 2,048 seeded 14-step sequences
and directed cases. Both implementations share the fixture's clock and
native service model. A separate Rust case tests
removal during a notification and replacement of the polling source.
The paired native `wayland-xdg-activation` suite tests startup sequences
through the running compositor. The legacy X11 startup-notification
library is disabled in this build. XWayland runs the existing X11
activation probes with that configuration.

The [property probe](checks/startup-sequence-state-parity.rs) loads the
original and GR8 libraries and compares the real GObject properties,
borrowed and duplicated strings, and completion ordering. It checks
construct defaults, signed workspace and unsigned timestamp boundaries,
nullable and raw strings, and one completion across a recursive handler
and a derived class. The derived type exercises the GObject virtual
method with the optional native startup-notification library disabled.

## Launch context

The [source probe](checks/launch-context-parity.rs) compares 768 launch and
failure traces using the exact archived vfuncs and the production Rust
dispatch. It covers legacy X11 results, fallback registration, timestamp
boundaries, missing IDs and live timestamp changes during a legacy launch.
A Rust-only check removes the sequence during completion and observes
finalization of the retained workspace. The paired first-show sessions
exercise the actual GIO and Mutter APIs and assert the order of the added,
completed and removed events with the original workspace and timestamp.

## Sandboxed application ID

The [source probe](checks/window-sandboxed-id-parity.rs) compares 15 cases
through the pinned resolver and the Rust owner with its native readers.
The fixture substitutes file contents and checks the requested paths,
the PID and read order, retirement of an existing value, and nullable
results. Cases include malformed and incomplete Flatpak files, empty
IDs, and Snap profile labels containing raw bytes. The paired first-show
fixtures check the borrowed getter on ordinary Wayland and XWayland
clients. The source probe supplies Flatpak and Snap inputs in memory.

```sh
rustc --edition 2024 -D warnings checks/window-sandboxed-id-parity.rs -o build/probe-window-sandboxed-id
build/probe-window-sandboxed-id
```

## Window startup ID and assignment

The [source probe](checks/window-startup-parity.rs) compares 4,096 cases
against Mutter 51.1. It checks explicit and inherited startup IDs, WM_CLASS
fallback, the ordered sequence lookup, completion and property assignment,
and the live workspace and timestamp values after callbacks. Paired native
first-show fixtures check the public getter for an ordinary Wayland client
and an XWayland client inheriting the ID of an unmapped group leader.

## Window feature policy

The [source probe](checks/window-feature-policy-parity.rs) compares 16,384
seeded states and ordered effects with archived Mutter 51.1. It covers
Motif and normal size hints, window categories, screen-sized fixed windows,
work-area bounds, transient skip hints, and flags updated inside callbacks.
A separate case retires a window during `notify::skip-taskbar` and checks
that later effects are skipped.
The native `window-features` XWayland test compares the exact order of
`_NET_WM_ALLOWED_ACTIONS` after Motif and normal-hint changes and a
skip-taskbar request. Wayland and XWayland stacking tests exercise dialog,
fullscreen and resize behavior.

```sh
rustc --edition 2024 -D warnings checks/window-feature-policy-parity.rs -o build/probe-window-features
build/probe-window-features
```

## Window teardown

The [source probe](checks/window-unmanage-parity.rs) compares 65,536
ordinary teardown traces from Mutter 51.1 and the production adapter.
The traces include the focus handoff, workspace and backend retirement,
both signals and the final managed-window release. A separate comparison
changes the active workspace from the focus diagnostic and checks which
workspace receives the handoff. GR8-only cases cover duplicate teardown
from a diagnostic or the `unmanaging` signal and an attached
dialog whose sibling closes before the next iteration.

The paired native CI already exercises close with no output,
workspace removal during unmanage, transient teardown, and stamp lookup
across both lifecycle signals on Wayland and XWayland.

```sh
rustc --edition 2024 -D warnings checks/window-unmanage-parity.rs -o build/probe-window-unmanage
build/probe-window-unmanage
```

## X11 window property publication

The [source probe](checks/x11-window-property-parity.rs) compares 4,164
ICCCM and EWMH payloads with the pinned Mutter 51.1 selectors. It also
checks the fullscreen-monitor set and clear paths and edge update ordering.
The existing paired `window-features` XWayland scenario checks action
publication on both the client and frame, and the complete ordered state
properties during focused and minimized transitions.

The same probe compares 13,520 incoming state requests with the archived
client-message branch. It covers reversed and duplicate atoms, ignored
atoms, unknown actions, and live changes made by fullscreen and feature
effects. The Rust retirement case checks removal during raise. The
paired XWayland client sends STICKY before ABOVE and validates the
existing ABOVE toggle once STICKY has been published.

```sh
rustc --edition 2024 -D warnings checks/x11-window-property-parity.rs -o build/probe-x11-window-property
build/probe-x11-window-property
```

## Display event state

The archive probe compares 2,048 dispatches. Native Clutter and
XWayland checks compare the visible event timestamp, its reset and
filter retirement at display close.

## Deferred display repaint

The display repaint probe compares 1,024 seeded sequences of 48 actions
against the original work-area, fullscreen and close code. It checks
coalescing, separate registration phases, consumption before effects,
and work-area then fullscreen cancellation. The native work-area observer
queues three strut changes before a frame and schedules another change
from its first notification. Both builds publish one notification for
the initial batch and one for the subsequent update.

## X11 Sync alarm indexing

The differential probe compares 16,384 archived index operations.
The live XWayland test replaces a synchronization counter, verifies
alarm dispatch for both registrations and observes each retirement once.

## XSync resize watchdog

The archive probe compares 4,096 timer operations. Native XWayland
checks cover timely acknowledgment, timeout, late recovery and close
with a live timeout. A unit case covers retirement during thaw.
The signed-state probe compares another 4,096 defined-range C
operations. The native extended-mode client also validates the high
serial word in resize requests and frame-drawn feedback.

The archive probe compares another 4,096 frame feedback operations,
including the obscured path. The native CI frame probe checks DRAWN
before TIMINGS for the same 64-bit serial and checks the 2 ms wire delay.
The live client uses a visible undecorated window.

## Delayed X11 default focus

The focus comparisons cover ICCCM activation and target replacement.
Native cases exercise a closed target, cancellation when default focus
changes, and focus handoff to the next managed candidate.

## X11 server focus

The archive probe compares 4,096 transactions. Native XWayland checks
cover external focus changes, EWMH publication, and a focused child
retaining its top-level active-window hint.

## X11 window groups

The group index probe compares 4,096 archived operations. The
XWayland client verifies a leader change through WM_HINTS, retirement
after the last member and reuse of the leader XID.

## Managed X11 aliases

The archive probe compares 4,096 operations, including collision churn,
duplicate aliases and the exact GLib disposal snapshot order. The
live frame test exercises alias changes and withdrawal.

## XWayland frame transitions

The archive probe compares 16,384 operations. The native client compares
unmap, reparent and map order through decoration changes, focus on
detach and real withdrawal. Focus immediately after reattach varied
on both builds and is recorded separately.

## Per-window struts

The archive probe compares 12,288 operations. The native XWayland dock
exercises partial and legacy hints, fallback, removal and withdrawal on
monitors at 1×, 1.25×, 1.5× and 2×.

## Managed window stamps

The identity allocator probe compares 4,096 archived operations,
including sequence wrapping, the initial stamp, and capture-ID
random retries at the unsigned boundary.

The stamp registry probe drives 64 sequences of 512 operations through
the original C registry and the Rust owner. It compares registration,
duplicate rejection, missing lookup, removal and display independence.
A native observer checks three managed windows, the borrowed stamp
lookup before and after unmanage, and the original enumeration order.
The XWayland run also verifies the separate XID lookup.

## Managed Wayland window collection

The collection probe compares 65,536 ordered lists against the original
code across membership churn, XID aliases, override-redirect filtering
and equal MRU positions. The mixed live scenario lists two Wayland
windows and one XWayland window in the same compositor and verifies that
closing the first Wayland window leaves both other identities accessible.

## Workspace work-area cache

The native job compares 512 seeded C and Rust calculations for ordered
regions, edges, struts and work areas. Its FFI fixture retains a snapshot
after invalidation and retirement and verifies the monitor references.
It forces nested construction on an already invalid cache. The newer
result survives the stale outer publication attempt.

A separate native observer compares 12 records on four simultaneous
virtual outputs at 100%, 125%, 150% and 200%. It covers overlapping and
fully covering struts, invalidation of an inactive workspace, and cache
reuse. A GLib warning handler replaces the struts during construction
and queries the result recursively. Pinned 51.1 aborts with the original
`workspace->all_struts == NULL` assertion. GR8 returns the rebuilt region
to both calls and keeps it for the next lookup.

The native job also runs the inherited strut, unfullscreen, drag
invalidation, mixed-scale resize and zero-output fixtures. A separate
XWayland test invalidates the cache between resize updates on the same grab
and verifies the final width and position on both builds. ASan with leak
detection instruments the Rust archive and comparison program, and ASan
and UBSan instrument the original C boxes code in that comparison.
The full display server and external libraries run without instrumentation.
The available Rust toolchains had no Miri component.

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
window state and window configuration differential probes. Introspection
comparisons normalize source line numbers and checkout paths. The pinned
GVDB commit comes from the GNOME mirror on GitHub.

Graphical checks, dependency auditing and the release license review require
separate verification.

## Window constraint comparison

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

## Window configuration dispatch and edge comparison

After building the fork, compare its linked Rust entry points with the
dispatcher, queue, and edge updater extracted from the pinned 51.1 commit.
The native fixture supplies observable window effects and uses real GObjects
in the pending slot.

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

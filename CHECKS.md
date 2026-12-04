# Building the first port

The root Cargo workspace has no external crates. Run these checks in the
repository root and repeat them in `settings/` for the editor and Super probe.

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
for tree in original mutter; do
  dir="$PWD/build/$tree/mtk/mtk"
  test -f "$dir/libmutter-mtk-51.so.0"
  LD_LIBRARY_PATH="$dir" build/parity > "build/$tree.txt"
  test "$(wc -l < "build/$tree.txt")" -eq 2160
  nm -D --defined-only "$dir/libmutter-mtk-51.so.0" \
    | awk '{ print $3 }' | sort > "build/$tree.exports"
done
cmp build/original.txt build/mutter.txt
cmp build/original.exports build/mutter.exports
meson install -C build/mutter --no-rebuild --destdir "$PWD/build/stage"
```

Never omit `--destdir`. See [SESSION.md](SESSION.md) to run the fork.
The local build excludes optional integrations and the upstream test suite.
Production builds and a full upstream regression run remain separate gates.

## Interpreting the results

The probe checks eight name round trips and inversions, 64 ordered pairs,
1,960 coordinate samples and 128 matrices. It serializes individual float
bit patterns. Compare both outputs from the same machine. Matching results
cover only these cases. Rust tests separately cover checked subtraction
and null handling because the C reference has no defined result for some
invalid inputs.

The C header and inline predicates remain original. Meson checks enum and
Graphene layout assumptions, compiles a position-independent Rust object and
links it into the existing Mtk library. Check `nm -D --defined-only` for
the six exports and `nm -u` on the object after compiler changes.
Only native Linux builds have been exercised. Unknown names and invalid
enum arguments to scalar functions are fatal. Point and matrix operations
ignore invalid codes and null pointers. A point transformation with an
unrepresentable result leaves all four values unchanged.

The workflow in `.github/workflows/rust.yml` covers Cargo and source provenance.
Native comparisons, graphical checks, dependency auditing and the release
license review require separate verification.

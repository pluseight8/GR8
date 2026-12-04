# Mixed-scale Wayland display comparison

The window-placement probe also tests a landscape display at 100% and a
portrait display at 125%. The portrait display starts 200 logical pixels
below the landscape display. A real GTK Wayland surface requests fullscreen
on the portrait output and moves back to the landscape output when the
portrait output is disabled. The probe checks the selected connector,
Wayland-reported surface scale, output and surface size and number of
active outputs.

Use the build and staging instructions in [CHECKS.md](CHECKS.md) and
the `isolate` function from [SESSION.md](SESSION.md).
The test uses the same staged Shell for both builds and confirms both
loaded Mutter libraries against their staged copies. It changes display
configuration only on the private bus.

```bash
set -euo pipefail
cargo build --locked --manifest-path settings/Cargo.toml --example window-placement

display_probe() {
  local M="$2/usr" out="$W/display-layout-$1"
  local mutter=lib/libmutter-51.so.0.0.0
  local mtk=lib/mutter-51/libmutter-mtk-51.so.0.0.0
  local overlay=(--overlay-src "$W/fork-stage/usr")
  mkdir -p "$out"
  isolate --setenv XDG_SESSION_TYPE wayland --setenv XDG_CURRENT_DESKTOP GNOME \
    --setenv WAYLAND_DISPLAY wayland-0 --setenv GDK_BACKEND wayland \
    --setenv GSK_RENDERER cairo --setenv LIBGL_ALWAYS_SOFTWARE 1 \
    --setenv __EGL_VENDOR_LIBRARY_FILENAMES /usr/share/glvnd/egl_vendor.d/50_mesa.json \
    --setenv MESA_LOADER_DRIVER_OVERRIDE swrast --setenv GIO_USE_VFS local \
    --setenv GR8_DISPLAY_LAYOUT_TEST 1 \
    --ro-bind "$PWD/settings/target/debug/examples/window-placement" /window-placement \
    --ro-bind "$M/$mutter" /reference.so --ro-bind "$M/$mtk" /reference-mtk.so \
    --bind "$out" /output \
    timeout 55 dbus-run-session bash -ec '
      export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
      glib-compile-schemas /usr/share/glib-2.0/schemas
      gnome-shell --wayland --headless --no-x11 \
        --virtual-monitor 1440x900 --virtual-monitor 1600x1000 >/output/shell.log 2>&1 &
      pid=$!
      trap "kill \"$pid\"; wait \"$pid\"" EXIT
      gdbus wait --session org.gnome.Shell --timeout 12
      grep -Fq "/usr/$1" /proc/$pid/maps
      grep -Fq "/usr/$2" /proc/$pid/maps
      cmp /reference.so "/usr/$1"
      cmp /reference-mtk.so "/usr/$2"
      gdctl set --layout-mode logical \
        --logical-monitor --monitor Meta-0 --primary --x 0 --y 0 \
        --logical-monitor --monitor Meta-1 --scale 1.25 --transform 90 --x 1440 --y 200
      gdctl show > /output/display-before.txt
      /window-placement
      gdctl show > /output/display-after.txt
    ' bash "$mutter" "$mtk" >"$out/preview.txt" 2>"$out/probe.log"
  grep '^display-layout ' "$out/preview.txt" >"$out/layout.txt"
  test "$(wc -l < "$out/layout.txt")" -eq 4
}

display_probe original "$W/placement-original"
display_probe fork "$W/placement-fork"
for artifact in layout.txt display-before.txt display-after.txt; do
  cmp "$W/display-layout-original/$artifact" "$W/display-layout-fork/$artifact"
done
```

The expected geometry is a 360 × 240 window at scale 1, an 800 × 1280
fullscreen surface at scale 1.25, then a 1440 × 900 fullscreen surface at
scale 1. This covers the transition of an existing window to another output,
fullscreen constraints, fractional scale negotiation and active-output
removal from the layout. Physical hotplug, color management, direct scanout
and XWayland are outside this probe.

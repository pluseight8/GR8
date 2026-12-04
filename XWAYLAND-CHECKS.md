# XWayland window geometry comparison

Use the `isolate` function from [SESSION.md](SESSION.md) with the same staged
GNOME Shell for both Mutter builds. Build both versions with XWayland enabled
and identical options from [CHECKS.md](CHECKS.md). The sandbox needs the
`Xwayland` executable, Mesa EGL, Xlib and `xprop`. The latter checks that an
authenticated client can reach Mutter's X server and see its window manager.
Build the standalone probe with `rustc` and the Xlib development files.

```bash
set -euo pipefail
meson install -C build/original --no-rebuild --destdir "$W/placement-original"
meson install -C build/mutter --no-rebuild --destdir "$W/placement-fork"
rustc --edition 2024 -D warnings checks/xwayland-geometry.rs -o "$W/xwayland-geometry"

xwayland_probe() {
  local tree="$1" monitor="$2" stage="$3"
  local M="$stage/usr"
  local out="$W/xwayland-$tree-$monitor"
  local lib=lib/libmutter-51.so.0.0.0
  local mtk=lib/mutter-51/libmutter-mtk-51.so.0.0.0
  local overlay=(--overlay-src "$W/fork-stage/usr")
  mkdir -p "$out"
  isolate --setenv XDG_SESSION_TYPE wayland --setenv XDG_CURRENT_DESKTOP GNOME \
    --setenv WAYLAND_DISPLAY wayland-0 --setenv GDK_BACKEND wayland \
    --setenv GSK_RENDERER cairo --setenv LIBGL_ALWAYS_SOFTWARE 1 \
    --setenv __EGL_VENDOR_LIBRARY_FILENAMES /usr/share/glvnd/egl_vendor.d/50_mesa.json \
    --setenv MESA_LOADER_DRIVER_OVERRIDE swrast --setenv GIO_USE_VFS local \
    --ro-bind "$W/xwayland-geometry" /geometry-probe \
    --ro-bind "$M/$lib" /reference.so --ro-bind "$M/$mtk" /reference-mtk.so \
    --bind "$out" /output \
    timeout 55 dbus-run-session bash -ec '
      export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
      install -d -m 1777 /tmp/.X11-unix
      glib-compile-schemas /usr/share/glib-2.0/schemas
      gnome-shell --wayland --headless --virtual-monitor "$1" >/output/shell.log 2>&1 &
      pid=$!
      trap "kill \"$pid\"; wait \"$pid\"" EXIT
      gdbus wait --session org.gnome.Shell --timeout 12
      for attempt in {1..100}; do
        if grep -Fq "GNOME Shell started at" /output/shell.log; then break; fi
        sleep .1
      done
      grep -Fq "GNOME Shell started at" /output/shell.log
      grep -Fq "/usr/$2" /proc/$pid/maps
      grep -Fq "/usr/$3" /proc/$pid/maps
      cmp /reference.so "/usr/$2"
      cmp /reference-mtk.so "/usr/$3"
      DISPLAY=$(sed -nE "s/.*Using public X11 display (:[[:digit:]]+),.*/\1/p" /output/shell.log)
      [[ "$DISPLAY" =~ ^:[0-9]+$ ]]
      XAUTHORITY=$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type f -name ".mutter-Xwaylandauth.*")
      test -s "$XAUTHORITY"
      test -S "/tmp/.X11-unix/X${DISPLAY#:}"
      export DISPLAY XAUTHORITY
      xprop -root _NET_SUPPORTING_WM_CHECK | grep -q "window id #"
      ps -eo comm | grep -Fx Xwayland
      /geometry-probe
    ' bash "$monitor" "$lib" "$mtk" >"$out/result.log" 2>"$out/session.log"
  grep '^geometry ' "$out/result.log" >"$out/coordinates.txt"
  test "$(wc -l < "$out/coordinates.txt")" -eq 8
}

for monitor in 1440x900 1024x600; do
  xwayland_probe original "$monitor" "$W/placement-original"
  xwayland_probe fork "$monitor" "$W/placement-fork"
  cmp "$W/xwayland-original-$monitor/coordinates.txt" "$W/xwayland-fork-$monitor/coordinates.txt"
done
```

The probe maps X11 clients with standard `WM_NORMAL_HINTS`. It waits for
Mutter to report `WM_STATE` as Normal and checks dimensions from the X server
after each request. A warmup client lets startup work-area and frame handling
settle before any geometry is recorded. Positions use X11 root coordinates.
The cases cover initial placement, minimum and maximum size, constraining a
move towards a negative position, base size and resize increments, and
adjustment to a fixed 4:3 aspect ratio. Compare results only between
sessions using the same display and software configuration.

The private socket directory is created inside a fresh `/tmp`. The probe uses
the public display number and cookie created by Mutter in the private runtime
directory. A Mesa-only EGL loader allows the session to run without a host GPU.
XWayland may fall back from glamor to software rendering in this environment.
The comparison covers client geometry on one display at a time. Hardware
acceleration, X11 clipboard and input behavior, and mixed-scale X11 geometry
remain separate checks.

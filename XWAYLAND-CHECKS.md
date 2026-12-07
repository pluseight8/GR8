# XWayland window geometry and state comparison

Use the `isolate` function from [SESSION.md](SESSION.md) with the same staged
GNOME Shell for both Mutter builds. Build both versions with XWayland enabled
and identical options from [CHECKS.md](CHECKS.md). The sandbox needs the
`Xwayland` executable, Mesa EGL, Xlib, GIO and `xprop`. The latter checks that an
authenticated client can reach Mutter's X server and see its window manager.
Build the standalone probe with `rustc` and the Xlib and GIO development files.

```bash
set -euo pipefail
meson install -C build/original --no-rebuild --destdir "$W/placement-original"
meson install -C build/mutter --no-rebuild --destdir "$W/placement-fork"
rustc --edition 2024 -D warnings checks/xwayland-geometry.rs -o "$W/xwayland-geometry"
rustc --edition 2024 -D warnings --crate-type cdylib \
  checks/window-config-signals.rs -o "$W/window-config-signals.so"

xwayland_probe() {
  local tree="$1" monitor="$2" stage="$3" scenario="${4:-geometry}" pattern expected
  local M="$stage/usr"
  local out="$W/xwayland-$tree-$monitor-$scenario"
  local lib=lib/libmutter-51.so.0.0.0
  local mtk=lib/mutter-51/libmutter-mtk-51.so.0.0.0
  local overlay=(--overlay-src "$W/fork-stage/usr")
  local observer=()
  if [[ "$scenario" == geometry-* ]]; then
    observer=(--setenv GR8_WINDOW_GEOMETRY_TEST "${scenario#geometry-}")
  fi
  if [[ "$scenario" == geometry-external-protocol ]]; then
    observer+=(--setenv GR8_EXPECT_EXTERNAL_REPLY "$tree")
  fi
  mkdir -p "$out"
  isolate --setenv XDG_SESSION_TYPE wayland --setenv XDG_CURRENT_DESKTOP GNOME \
    --setenv WAYLAND_DISPLAY wayland-0 --setenv GDK_BACKEND wayland \
    --setenv GSK_RENDERER cairo --setenv LIBGL_ALWAYS_SOFTWARE 1 \
    --setenv __EGL_VENDOR_LIBRARY_FILENAMES /usr/share/glvnd/egl_vendor.d/50_mesa.json \
    --setenv MESA_LOADER_DRIVER_OVERRIDE swrast --setenv GIO_USE_VFS local \
    --setenv GR8_XWAYLAND_STATE_TEST "$scenario" "${observer[@]}" \
    --ro-bind "$W/xwayland-geometry" /geometry-probe \
    --ro-bind "$W/window-config-signals.so" /window-config-signals.so \
    --ro-bind "$M/$lib" /reference.so --ro-bind "$M/$mtk" /reference-mtk.so \
    --bind "$out" /output \
    timeout 55 dbus-run-session bash -ec '
      export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
      install -d -m 1777 /tmp/.X11-unix
      glib-compile-schemas /usr/share/glib-2.0/schemas
      monitors=(--virtual-monitor "$1")
      mixed=0
      if [[ "$GR8_XWAYLAND_STATE_TEST" == mixed || -n "${GR8_WINDOW_GEOMETRY_TEST:-}" ]]; then
        mixed=1
        monitors+=(--virtual-monitor 1600x1000)
      fi
      trace=()
      if [[ "$mixed" == 1 ]]; then
        trace=(GR8_WINDOW_CONFIG_TRACE=xwayland GR8_MONITOR_TRACE=1 LD_PRELOAD=/window-config-signals.so)
      fi
      env "${trace[@]}" gnome-shell --wayland --headless "${monitors[@]}" \
        >/output/shell.log 2>&1 &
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
      if [[ "$mixed" == 1 ]]; then
        gdctl set --layout-mode logical \
          --logical-monitor --monitor Meta-0 --primary --x 0 --y 0 \
          --logical-monitor --monitor Meta-1 --scale 1.25 --transform 90 --x 1440 --y 200
      fi
      if [[ "$GR8_XWAYLAND_STATE_TEST" == geometry ]]; then
        env -u GR8_XWAYLAND_STATE_TEST /geometry-probe
      else
        /geometry-probe
      fi
      kill -0 "$pid"
    ' bash "$monitor" "$lib" "$mtk" >"$out/result.log" 2>"$out/session.log"
  case "$scenario" in
    geometry) pattern=geometry; expected=8 ;;
    requested) pattern=geometry; expected=3 ;;
    single) pattern=state; expected=13 ;;
    mixed) pattern=state; expected=17 ;;
    iconic) pattern=state; expected=2 ;;
    geometry-*)
      grep '^geometry ' "$out/shell.log" >"$out/coordinates.txt"
      return ;;
  esac
  grep "^$pattern " "$out/result.log" >"$out/coordinates.txt"
  test "$(wc -l < "$out/coordinates.txt")" -eq "$expected"
}

for monitor in 1440x900 1024x600; do
  xwayland_probe original "$monitor" "$W/placement-original"
  xwayland_probe fork "$monitor" "$W/placement-fork"
  cmp "$W/xwayland-original-$monitor-geometry/coordinates.txt" \
      "$W/xwayland-fork-$monitor-geometry/coordinates.txt"
done

for scenario in single mixed iconic; do
  xwayland_probe original 1440x900 "$W/placement-original" "$scenario"
  xwayland_probe fork 1440x900 "$W/placement-fork" "$scenario"
  cmp "$W/xwayland-original-1440x900-$scenario/coordinates.txt" \
      "$W/xwayland-fork-1440x900-$scenario/coordinates.txt"
done

for tree in original fork; do
  xwayland_probe "$tree" 1440x900 "$W/placement-$tree" requested
done
cmp "$W/xwayland-original-1440x900-requested/coordinates.txt" \
    "$W/xwayland-fork-1440x900-requested/coordinates.txt"

for tree in original fork; do
  out="$W/xwayland-$tree-1440x900-mixed"
  grep '^gobject ' "$out/shell.log" >"$out/gobject.txt"
  grep '^monitor ' "$out/shell.log" >"$out/monitors.txt"
done
cmp "$W/xwayland-original-1440x900-mixed/gobject.txt" \
    "$W/xwayland-fork-1440x900-mixed/gobject.txt"
cmp "$W/xwayland-original-1440x900-mixed/monitors.txt" \
    "$W/xwayland-fork-1440x900-mixed/monitors.txt"

for mode in compare monitor nested resize-nested; do
  xwayland_probe original 1440x900 "$W/placement-original" "geometry-$mode"
  xwayland_probe fork 1440x900 "$W/placement-fork" "geometry-$mode"
  original="$W/xwayland-original-1440x900-geometry-$mode/coordinates.txt"
  fork="$W/xwayland-fork-1440x900-geometry-$mode/coordinates.txt"
  case "$mode" in
    nested|resize-nested)
      grep -q '^geometry end frame=240,210 ' "$original"
      grep -q '^geometry end frame=520,330 ' "$fork" ;;
    *) diff <(grep '^geometry end ' "$original") <(grep '^geometry end ' "$fork") ;;
  esac
done
diff <(grep '^monitor ' "$W/xwayland-original-1440x900-geometry-monitor/shell.log") \
     <(grep '^monitor ' "$W/xwayland-fork-1440x900-geometry-monitor/shell.log")
for mode in destroy monitor-destroy; do
  xwayland_probe fork 1440x900 "$W/placement-fork" "geometry-$mode"
  grep -q '^geometry end .*monitor=-1$' "$W/xwayland-fork-1440x900-geometry-$mode/coordinates.txt"
done

for tree in original fork; do
  for mode in external external-protocol; do
    xwayland_probe "$tree" 1440x900 "$W/placement-$tree" "geometry-$mode"
  done
  grep -qx 'geometry configure external reply verified' \
    "$W/xwayland-$tree-1440x900-geometry-external-protocol/result.log"
done
grep -q '^geometry external after outer frame=240,210 ' \
  "$W/xwayland-original-1440x900-geometry-external/coordinates.txt"
grep -q '^geometry external after outer frame=520,330 ' \
  "$W/xwayland-fork-1440x900-geometry-external/coordinates.txt"
grep -q '^geometry external after client request frame=520,330 ' \
  "$W/xwayland-fork-1440x900-geometry-external-protocol/coordinates.txt"
```

The geometry cases use an X11 client on the same mixed-scale virtual
layout. The client handles `WM_DELETE_WINDOW` in the destruction cases.
On the staged reference these cases produced an assertion failure during
the position signal and a compositor crash during monitor notification.

The client-driven external constraint case requests 500 × 300 with
`XResizeWindow`. After the constraint moves the window, GR8 answers the
superseded client request with a synthetic `ConfigureNotify` carrying the
current 420 × 280 geometry. The reference applies the earlier resize and
the client receives a real 500 × 300 notification.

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
The transition probe observes EWMH and ICCCM state, window geometry and
input focus. It restores a maximized window after fullscreen, preserves
tile state across minimize and unminimize, switches workspaces and moves
between a landscape 100% output and an offset, rotated 125% output. X11
coordinates can use a different scale from the logical Wayland layout.
The primary fullscreen snapshot waits for both the EWMH flag and the
entire primary output rectangle. A larger intermediate frame can arrive
while fullscreen is being applied.
The iconic case requests the initial minimized state via ICCCM hints.
The preceding window keeps focus until the test restores and activates
the new client.

The mixed run also compares the order and values of Mutter's GObject
signals from the actual XWayland windows. It recorded 113 matching
events with the pinned reference and cleaned fork. The comparison uses
coordinates, property values and workspace indices without X11 window
IDs or timestamps. XWayland's internal Wayland messages and X11 request
serials are outside this trace.

Repeated reference and fork runs can report different counts of adjacent
identical position and size notifications on the portrait fullscreen and
restored frames. Keep the raw traces for count comparisons. Projecting
only the repeated pairs for those frames to one pair yielded matching
107-line traces in the geometry port checks. The state and geometry
snapshots matched in all of those runs.

Hardware acceleration, clipboard and broader X11 input behavior require
separate checks.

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
cargo build --locked --manifest-path settings/Cargo.toml --example wayland-config-trace
rustc --edition 2024 -D warnings --crate-type cdylib \
  checks/window-config-signals.rs -o "$W/window-config-signals.so"

display_probe() {
  local scenario="${3:-layout}"
  local M="$2/usr" out="$W/display-$scenario-$1"
  local state_test=0
  local probe=window-placement
  local preferences=()
  local observer=()
  local mutter=lib/libmutter-51.so.0.0.0
  local mtk=lib/mutter-51/libmutter-mtk-51.so.0.0.0
  local overlay=(--overlay-src "$W/fork-stage/usr")
  mkdir -p "$out"
  if [[ "$scenario" != layout ]]; then
    printf '[org.gnome.desktop.notifications]\nshow-banners=false\n\n[org.gnome.mutter:GNOME]\nworkspaces-only-on-primary=false\ncenter-new-windows=false\n\n[org.gnome.desktop.wm.preferences]\nfocus-mode="click"\n' \
      > "$out/95-display-check.gschema.override"
    preferences=(--ro-bind "$out/95-display-check.gschema.override"
      /usr/share/glib-2.0/schemas/95-display-check.gschema.override)
  fi
  if [[ "$scenario" == state ]]; then
    state_test=1
  elif [[ "$scenario" == trace || "$scenario" == axis-* || "$scenario" == geometry-* ]]; then
    probe=wayland-config-trace
    observer=(--setenv GR8_WINDOW_CONFIG_TRACE 1 --setenv GR8_MONITOR_TRACE 1
      --ro-bind "$W/window-config-signals.so" /window-config-signals.so)
    if [[ "$scenario" == axis-* ]]; then
      observer+=(--setenv GR8_WINDOW_AXIS_TEST "${scenario#axis-}")
    elif [[ "$scenario" == geometry-* ]]; then
      observer+=(--setenv GR8_WINDOW_GEOMETRY_TEST "${scenario#geometry-}")
    fi
  fi
  isolate --setenv XDG_SESSION_TYPE wayland --setenv XDG_CURRENT_DESKTOP GNOME \
    --setenv WAYLAND_DISPLAY wayland-0 --setenv GDK_BACKEND wayland \
    --setenv GSK_RENDERER cairo --setenv LIBGL_ALWAYS_SOFTWARE 1 \
    --setenv __EGL_VENDOR_LIBRARY_FILENAMES /usr/share/glvnd/egl_vendor.d/50_mesa.json \
    --setenv MESA_LOADER_DRIVER_OVERRIDE swrast --setenv GIO_USE_VFS local \
    --setenv GR8_DISPLAY_LAYOUT_TEST 1 \
    --setenv GR8_WINDOW_STATE_TEST "$state_test" "${preferences[@]}" \
    "${observer[@]}" \
    --ro-bind "$PWD/settings/target/debug/examples/$probe" /display-probe \
    --ro-bind "$M/$mutter" /reference.so --ro-bind "$M/$mtk" /reference-mtk.so \
    --bind "$out" /output \
    timeout 55 dbus-run-session bash -ec '
      export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
      glib-compile-schemas /usr/share/glib-2.0/schemas
      shell_prefix=()
      if [[ "${GR8_WINDOW_CONFIG_TRACE:-}" == 1 ]]; then
        shell_prefix=(env LD_PRELOAD=/window-config-signals.so)
      fi
      : >/output/shell.log
      monitors=(--virtual-monitor 1440x900 --virtual-monitor 1600x1000)
      if [[ "${GR8_WINDOW_GEOMETRY_TEST:-}" == external-scale-* ]]; then
        monitors=(--virtual-monitor 1920x1200 --virtual-monitor 1920x1200)
      fi
      "${shell_prefix[@]}" gnome-shell --wayland --headless --no-x11 \
        "${monitors[@]}" >>/output/shell.log 2>&1 &
      pid=$!
      trap "kill \"$pid\"; wait \"$pid\"" EXIT
      gdbus wait --session org.gnome.Shell --timeout 12
      grep -Fq "/usr/$1" /proc/$pid/maps
      grep -Fq "/usr/$2" /proc/$pid/maps
      cmp /reference.so "/usr/$1"
      cmp /reference-mtk.so "/usr/$2"
      if [[ "$GR8_WINDOW_STATE_TEST" == 1 || "${GR8_WINDOW_CONFIG_TRACE:-}" == 1 ]]; then sleep 2; fi
      if [[ "${GR8_WINDOW_GEOMETRY_TEST:-}" != external-scale-* ]]; then
        gdctl set --layout-mode logical \
          --logical-monitor --monitor Meta-0 --primary --x 0 --y 0 \
          --logical-monitor --monitor Meta-1 --scale 1.25 --transform 90 --x 1440 --y 200
      fi
      gdctl show > /output/display-before.txt
      if [[ "${GR8_WINDOW_CONFIG_TRACE:-}" == 1 ]]; then
        /display-probe >>/output/shell.log
      else
        /display-probe
      fi
      gdctl show > /output/display-after.txt
      kill -0 "$pid"
    ' bash "$mutter" "$mtk" >"$out/preview.txt" 2>"$out/probe.log"
  if [[ "$scenario" == state ]]; then
    grep -E '^window-(state|bounds) ' "$out/preview.txt" >"$out/layout.txt"
    test "$(wc -l < "$out/layout.txt")" -eq 17
    sed -nE '/Gjs-CRITICAL.*disposed/{s/^.*Object /Object /; s/ \(0x[0-9a-f]+\),//; p;}' \
      "$out/shell.log" >"$out/disposed.txt"
  elif [[ "$scenario" == trace ]]; then
    grep -E '^(protocol|gobject) ' "$out/shell.log" >"$out/layout.txt"
    grep '^monitor ' "$out/shell.log" >"$out/monitors.txt"
    grep -q '^protocol complete$' "$out/layout.txt"
    grep -q '^gobject configure ' "$out/layout.txt"
    grep -q '^gobject unmanaged ' "$out/layout.txt"
  elif [[ "$scenario" == axis-* ]]; then
    grep '^axis ' "$out/shell.log" >"$out/layout.txt"
  elif [[ "$scenario" == geometry-* ]]; then
    grep '^geometry ' "$out/shell.log" >"$out/layout.txt"
  else
    grep '^display-layout ' "$out/preview.txt" >"$out/layout.txt"
    test "$(wc -l < "$out/layout.txt")" -eq 4
  fi
}

for scenario in layout state trace; do
  display_probe original "$W/placement-original" "$scenario"
  display_probe fork "$W/placement-fork" "$scenario"
  for artifact in layout.txt display-before.txt display-after.txt; do
    cmp "$W/display-$scenario-original/$artifact" "$W/display-$scenario-fork/$artifact"
  done
done
cmp "$W/display-state-original/disposed.txt" "$W/display-state-fork/disposed.txt"
cmp "$W/display-trace-original/monitors.txt" "$W/display-trace-fork/monitors.txt"

display_probe original "$W/placement-original" axis-compare
display_probe fork "$W/placement-fork" axis-compare
cmp "$W/display-axis-compare-original/layout.txt" "$W/display-axis-compare-fork/layout.txt"
grep -qx 'axis end 2' "$W/display-axis-compare-fork/layout.txt"
display_probe original "$W/placement-original" axis-nested
display_probe fork "$W/placement-fork" axis-nested
grep -qx 'axis end 3' "$W/display-axis-nested-original/layout.txt"
grep -qx 'axis end 1' "$W/display-axis-nested-fork/layout.txt"
display_probe fork "$W/placement-fork" axis-destroy
grep -qx 'axis close synchronous true' "$W/display-axis-destroy-fork/layout.txt"
grep -qx 'axis end 0' "$W/display-axis-destroy-fork/layout.txt"

for mode in compare monitor nested resize-nested; do
  display_probe original "$W/placement-original" "geometry-$mode"
  display_probe fork "$W/placement-fork" "geometry-$mode"
  original="$W/display-geometry-$mode-original/layout.txt"
  fork="$W/display-geometry-$mode-fork/layout.txt"
  case "$mode" in
    nested|resize-nested)
      grep -q '^geometry end frame=240,210 ' "$original"
      grep -q '^geometry end frame=520,330 ' "$fork" ;;
    *) diff <(grep '^geometry end ' "$original") <(grep '^geometry end ' "$fork") ;;
  esac
done
diff <(grep '^monitor ' "$W/display-geometry-monitor-original/shell.log") \
     <(grep '^monitor ' "$W/display-geometry-monitor-fork/shell.log")
for mode in destroy monitor-destroy; do
  display_probe fork "$W/placement-fork" "geometry-$mode"
  grep -q '^geometry end .*monitor=-1$' "$W/display-geometry-$mode-fork/layout.txt"
done

for tree in original fork; do
  for mode in external external-protocol; do
    display_probe "$tree" "$W/placement-$tree" "geometry-$mode"
  done
done
grep -q '^geometry external after outer frame=240,210 ' "$W/display-geometry-external-original/layout.txt"
grep -q '^geometry external after outer frame=520,330 ' "$W/display-geometry-external-fork/layout.txt"
original="$W/display-geometry-external-protocol-original/layout.txt"
initial=$(sed -nE 's/^geometry start frame=([^ ]+).*/\1/p' "$original")
grep -Fq "geometry external after client request frame=$initial 510x362 " "$original"
grep -q '^geometry external after client request frame=520,330 510x362 ' \
  "$W/display-geometry-external-protocol-fork/layout.txt"

for mode in up down remove newer-up newer-down; do
  display_probe fork "$W/placement-fork" "geometry-external-scale-$mode"
done

for mode in external-workspace-round-trip external-workspace-replace \
  external-workspace-membership external-strut; do
  display_probe fork "$W/placement-fork" "geometry-$mode"
  trace="$W/display-geometry-$mode-fork/layout.txt"
  initial=$(sed -n 's/^geometry start frame=//p' "$trace")
  outer=$(sed -n 's/^geometry external after outer frame=//p' "$trace")
  test -n "$initial"
  test "$outer" = "$initial"
  if grep -Fxq 'geometry external stale callback resumed' "$trace"; then exit 1; fi
  retry=240,210
  if [[ "$mode" == external-strut ]]; then retry=240,270; fi
  if [[ "$mode" == external-workspace-membership ]]; then
    grep -Fxq 'geometry external window work area moved to y=270' "$trace"
  fi
  grep -q "^geometry external after retry frame=$retry " "$trace"
done
```

Each geometry case starts a separate session. The monitor case disables the
secondary output via `gdctl` during `notify::main-monitor`. The resize case
uses the native Wayland configure, ack and buffer commit to trigger
`size-changed`. Running the two destruction cases against the staged
reference produced a compositor exit during synchronous unmanage.

The external constraint cases register a one-shot `MetaExternalConstraint`.
The callback moves the window before the outer constraint finishes. In the
client-driven case the client commits a new buffer without a pending resize
request from the compositor. GR8 applies the 510 × 362 buffer and publishes
the nested move. The reference applies the buffer at the older position.

The workspace checks run an external constraint during a switch away and
back, during removal and replacement of the active workspace, while moving
only the window to a different work area, and during installation of a top
strut followed by an immediate work-area cache read.
The interrupted move publishes no stale geometry or further constraint
callbacks. The new move uses the rebuilt region. Native CI runs the same
four Rust observer cases against standalone Mutter.

The integer scale cases configure two physical-layout virtual outputs and
switch the primary output from 100% to 200% and back from 200% to 100%
inside the external constraint. The client submits a real 510 × 362
logical buffer, then acknowledges the follow-up configure using that
same logical size. The observer checks scale, frame and buffer position
and size before and after the acknowledgment. Running these cases on
the initial pipeline revision reproduced the original-scale dimensions.
Running them on Mutter 51.1 reproduced a compositor crash while using the
invalidated workspace region during the resize.

The removal case turns off the 200% output inside the callback, places
the remaining output at the same origin and verifies the nested position
and 510 × 362 frame and buffer on the remaining output.

The newer-buffer cases flush a second 502 × 348 client commit while the
first constraint callback is active and runs the compositor main context.
The observer verifies that the Wayland event source stays non-recursive
and that the compositor publishes the first size before receiving the
queued request. It checks the newer frame and buffer through the follow-up
configure acknowledgment. The transaction queue also applies each surface's
first committed transaction before the next.

The expected geometry is a 360 × 240 window at scale 1, an 800 × 1280
fullscreen surface at scale 1.25, then a 1440 × 900 fullscreen surface at
scale 1. This covers the transition of an existing window to another output,
fullscreen constraints, fractional scale negotiation and active-output
removal from the layout. Physical hotplug, color management, direct scanout
and XWayland are outside this probe.

The state sequence maximizes a normal window, enters fullscreen on the
portrait output and switches away from its workspace and back. It restores
maximized and normal geometry, then tiles, minimizes, restores the tiled
window and moves it to another workspace. It compares surface state,
focus and sampled visible bounds. For minimization it observes that the
surface disappears and another window receives focus. This sequence uses
standard Shell shortcuts for workspace and window operations.

## Configure and signal order

The raw Rust Wayland client commits a real shared-memory buffer and waits
for initial focus to settle before sending state requests. It receives
maximize and fullscreen configures before acknowledging the latest one.
It then repeats fullscreen, changes the scale of the portrait output from
1.25 to 1 and disables that output during a later transition. It waits for the
expected configured dimensions after each layout change. It restores its
original 420 × 280 geometry, then destroys the window with one configure
still pending.

The Rust observer attaches to Mutter's GObject signals in the staged Shell.
Shell and the client append to the same log. The projection preserves client
request, configure receipt, acknowledgement, commit and lifecycle order,
along with GObject configure arguments, state notifications, geometry signals
and focus. Configure ordinals are local to the test window. The client
checks the real serial before sending each acknowledgement and the
compositor processes each commit before the next test step. The projection
omits object IDs, serial values and timestamps. On Mutter 51.1 and GR8
the 73 lines matched, with 15 configures, 7 acknowledgement and commit
pairs, 29 GObject events and one close with a pending configure. The trace
checks a single live Wayland window, with layout and workspace switching
also tested independently by the GTK probe above. Removing the last
logical monitor is outside the live trace because Mutter's DisplayConfig
interface rejects layouts with no logical monitors. The [upstream stacking
runner](CHECKS.md#mutter-stacking-tests-with-zero-active-outputs) covers
zero-output transitions for native Wayland and XWayland clients.

The `wayland-popup-reposition` Rust example exercises real XDG popup
grabs, individual and batched reposition requests, dismissal by a null
buffer, release of a later buffer, and rejection of a grab after mapping.
Run it with `WAYLAND_DEBUG=client` in the archived and GR8 headless
sessions at 1× and 1.25×. Compare the client's assertions and popup wire
events with serials numbered by configure order. Compare unrelated parent
activation configures separately. Their presence and position vary across
GR8 runs, including before the popup lifetime port.

The shared `popup-focus` fixture also compares nested grabs. Closing
the top popup restores keyboard focus to its parent. Clicking outside
dismisses the stack from the top and restores toplevel focus. CI runs
the extended fixture against both pinned Mutter and GR8.

## Interactive tile preview

The archive probe compares the 200 ms delay, live mode updates,
cancellation and rearming during a preview effect. The shared
`drag-tile-preview` fixture tiles a Wayland window, cancels an
XWayland drag with Escape, then tiles the XWayland window. Both builds
run it with the original input and compositor paths.

## Shell animation warnings

During the mixed-output state scenario both staged Mutter builds produced
65 disposed-object warnings in the same sequence after dropping timestamps
and addresses. They name 45 `Gjs_ui_workspaceAnimation_MonitorGroup` objects,
10 `Gjs_ui_workspaceAnimation_WorkspaceGroup` objects and 10
`Clutter.Actor` objects. These counts describe the Shell warnings in this
workload. The state, geometry and focus checkpoints also matched.

## Partial-maximize reentry

The three axis scenarios require an unstripped Mutter library and `nm`.
The observer sets the initial horizontal axis and invokes the private
dispatcher with a single vertical-only request. The ordinary switch logs
removal of the old direction and ends with the vertical axis in both builds.
In the nested scenario a real GObject notification dispatches a newer
horizontal request during unmaximize. Mutter 51.1 resumes the older
request and ends with both axes. GR8 ends with the newer horizontal axis.

In the destruction scenario the same notification requests client close
and dispatches the private main context until the native Wayland client
destroys its surface and Mutter emits `unmanaged`. GR8 returns to the
notification with the mode cleared and the Shell running. Running this
scenario against the 51.1 reference reproduced a compositor crash after
the synchronous `unmanaged` signal.

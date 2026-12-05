# Headless Shell integration test

This test builds GNOME Shell against the staged GR8 Mutter libraries and opens GR8 Settings on a private 1440 × 900 Wayland display. It checks which Mtk binary the Shell loaded, toggles the overview with two virtual Super presses, and checks the display configuration after each of eight transforms.

## Prerequisites

See [GR8 Settings](settings/README.md) for the Rust, GTK and Libadwaita build requirements.

Run the blocks from the repository root in the same Bash shell as an unprivileged user. The recipe was tested on x86-64 Linux with a merged `/usr`, Mesa software rendering, Bubblewrap with overlay support and unprivileged user namespaces. Use a suitably provisioned VM if the host lacks these facilities. Do not loosen host security settings.

Stage the fork of Mutter with `--prefix=/usr --libdir=lib`, GObject introspection and the remote desktop feature enabled, using `meson install -C build/mutter --destdir "$PWD/build/stage"`. Always supply the staging directory. The staged tree must contain `usr/lib/mutter-51`. The [Shell manifest](https://gitlab.gnome.org/GNOME/gnome-build-meta/-/blob/ce9862c8444238838cd0bc8800140c5e9575ea6a/elements/core/gnome-shell.bst) lists the GNOME 51.1 dependencies. The recipe also uses Rust, GTK4 development files, Meson, Ninja, D-Bus, systemd-id128 and Python GObject bindings.

The test can use development and runtime dependencies already present under `/usr`. On the original machine, missing Arch packages were extracted into `build/session/deps` after SHA-256 verification against the local pacman sync database. The private file `build/session/list` records names, hashes and URLs. No package installation hooks were run. The additional packages were evolution-data-server, geoclue, geocode-glib, gnome-autoar, gnome-desktop-4, gnome-desktop-common, gnome-session, gnome-settings-daemon, gweather-locations, libgdm, libgoa, libgweather-4, libical, libnma-common, libnma-gtk4, libphonenumber, libsass and sassc. This list depends on the starting image.

For Libadwaita applications, provide `xdg-desktop-portal` and `xdg-desktop-portal-gnome` in the sandbox. The original test added the GNOME backend (51.0-2) using the same verified package extraction. Without this backend, GSettings reported purple while the settings editor used blue. With the backend, the appearance portal returned the RGB components of `#9141ac`, and the enabled switches and Apply button appeared purple. The application follows the user's accent.

## Prepare the sandbox

The only writable host bindings are the named build and output directories. The sandbox gets private namespaces, a temporary home, an ephemeral filesystem overlay, a test bus and in-memory settings. It receives no host session sockets, network interfaces, input devices or GPU.

```bash
set -eu
W="$PWD/build/session"
M="$PWD/build/stage/usr"
test -e "$M/lib/mutter-51/libmutter-mtk-51.so"
mkdir -p "$W"/{deps/usr,fork-build,fork-stage,run}
echo "test:x:$(id -u):$(id -g):Tester:/home/test:/bin/bash" > "$W/passwd"
echo "test:x:$(id -g):" > "$W/group"
systemd-id128 new > "$W/id"
overlay=()
isolate() {
  bwrap --unshare-all --die-with-parent --new-session --clearenv \
    --proc /proc --dev /dev --dir /sys --tmpfs /tmp --dir /home/test \
    --ro-bind /etc/fonts /etc/fonts --ro-bind /etc/os-release /etc/os-release \
    --ro-bind "$W/passwd" /etc/passwd --ro-bind "$W/group" /etc/group \
    --ro-bind "$W/id" /etc/machine-id \
    --symlink usr/lib /lib --symlink usr/lib /lib64 \
    --symlink usr/bin /bin --symlink usr/bin /sbin \
    --overlay-src /usr --overlay-src "$W/deps/usr" --overlay-src "$M" \
    "${overlay[@]}" --tmp-overlay /usr \
    --setenv HOME /home/test --setenv USER test \
    --setenv XDG_RUNTIME_DIR /run/test --perms 0700 --dir /run/test \
    --setenv GSETTINGS_BACKEND memory --setenv LC_ALL C.UTF-8 \
    --setenv PATH /usr/bin "$@"
}
```

## Build Shell

Skip this block to rerun a previously staged build. The two subproject revisions come from the release manifest. GVC uses the release manifest pin, which differs from Shell's standalone wrap revision. The Shell source overlay is temporary. Meson operates offline.

```bash
subproject() {
  local dir="$W/$1"
  if ! test -d "$dir/.git"; then
    git init -q "$dir"
    git -C "$dir" fetch --depth=1 "https://gitlab.gnome.org/GNOME/$2.git" "$3"
    git -C "$dir" checkout --detach "$3"
  fi
  test "$(git -C "$dir" rev-parse HEAD)" = "$3"
  test -z "$(git -C "$dir" status --porcelain)"
}
subproject gvc libgnome-volume-control d2442f455844e5292cb4a74ffc66ecc8d7595a9f
subproject libshew libshew d16afc40412b565d2bbecf80335f54a19a978009

overlay=()
isolate --overlay-src "$PWD/gnome-shell" --tmp-overlay /src \
  --ro-bind "$W/gvc" /src/subprojects/gvc \
  --ro-bind "$W/libshew" /src/subprojects/libshew \
  --bind "$W/fork-build" /build --bind "$W/fork-stage" /dest bash -ec '
  meson setup /build /src --prefix=/usr --wrap-mode=nodownload -Dman=false -Dtests=false
  ninja -C /build -j4
  meson install -C /build --no-rebuild --destdir /dest
'
```

## Run checks

The test probe uses the private Mutter 51 virtual keyboard API inside the new bus. Its assertions require the test runtime directory, memory settings and the absence of host device and user-runtime directories. The probe shares the settings workspace dependencies through an example target. Do not run it independently on a live desktop.

For an additional visual test of three-finger touchscreen swipes, set `TOUCH_TEST=1` in the same Bash shell before running the block below. This requires PipeWire inside the sandbox. The default is keyboard only.

```bash
cargo build --manifest-path settings/Cargo.toml --locked --bins --example super
overlay=(--overlay-src "$W/fork-stage/usr")
schema=90_gr8.gschema.override
lib=lib/mutter-51/libmutter-mtk-51.so.0.0.0
isolate --setenv XDG_SESSION_TYPE wayland --setenv XDG_CURRENT_DESKTOP GNOME \
  --setenv WAYLAND_DISPLAY wayland-0 --setenv GDK_BACKEND wayland \
  --setenv GSK_RENDERER cairo --setenv LIBGL_ALWAYS_SOFTWARE 1 \
  --setenv __EGL_VENDOR_LIBRARY_FILENAMES /usr/share/glvnd/egl_vendor.d/50_mesa.json \
  --setenv MESA_LOADER_DRIVER_OVERRIDE swrast --setenv GIO_USE_VFS local \
  --ro-bind "$PWD/desktop/$schema" "/usr/share/glib-2.0/schemas/$schema" \
  --ro-bind "$PWD/settings/target/debug/gr8-settings" /usr/bin/gr8-settings \
  --ro-bind "$PWD/settings/target/debug/examples/super" /super \
  --ro-bind "$M/$lib" /reference.so --bind "$W/run" /output \
  timeout 65 dbus-run-session bash -ec '
  export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
  glib-compile-schemas /usr/share/glib-2.0/schemas
  gsettings get org.gnome.desktop.interface accent-color | grep purple
  if test "$2" = 1; then
    pipewire >/output/pipewire.log 2>&1 &
  fi
  gnome-shell --wayland --headless --no-x11 --virtual-monitor 1440x900 >/output/shell.log 2>&1 &
  pid=$!
  gdbus wait --session org.gnome.Shell --timeout 12
  sleep 3
  grep -Fm1 "/usr/$1" /proc/$pid/maps
  cmp /reference.so "/usr/$1"
  gdbus call --session --dest org.freedesktop.portal.Desktop \
    --object-path /org/freedesktop/portal/desktop \
    --method org.freedesktop.portal.Settings.ReadOne org.freedesktop.appearance accent-color
  /super
  for t in 90 180 270 flipped flipped-90 flipped-180 flipped-270 normal; do
    gdctl set --logical-monitor --monitor Meta-0 --primary --transform "$t"
    sleep 0.3
    gdctl show | grep "Transform: $t$"
  done
  WAYLAND_DEBUG=1 gr8-settings >/output/client.log 2>&1 &
  client=$!
  sleep 2
  grep -m1 "xdg_toplevel.*configure(" /output/client.log
  if test "$2" = 1; then
    /super --touch
    out=$(mktemp -d /output/swipes.XXXXXX)
    mapfile -t shots < <(find "$HOME" -name "Screenshot From *.png" | sort)
    test "${#shots[@]}" -eq 6
    for i in "${!shots[@]}"; do cp "${shots[$i]}" "$out/$((i+1)).png"; done
    echo "Review build/session/run/${out##*/}"
  fi
  kill "$client"
  kill "$pid"
  wait "$pid"
' bash "$lib" "${TOUCH_TEST:-0}"
```

Check that the appearance portal prints RGB values close to `(0.569, 0.255, 0.675)`. The automated input and display checks require the overview to change twice, `gdctl` to report each requested transform, and the GTK client to receive an XDG toplevel configuration. The order of the overview states depends on whether startup opened the overview. Slow software rendering may require longer waits. Shell and Wayland logs are in `build/session/run/`.

### Review the optional swipe test

Mutter maps touch positions using a stream of the private virtual monitor. The probe moves three contacts together, releases them, and invokes Shell's normal Shift+Print shortcut. It asserts the overview state. Confirm workspace changes visually in the six numbered images in the printed directory. A zero exit code alone does not establish a workspace change.

| Images | View | Expected sequence |
| --- | --- | --- |
| 1–3 | Desktop | GR8 Settings visible, empty adjacent workspace after swiping left, original window after swiping right |
| 4–6 | Overview | Original workspace centered, adjacent workspace centered, original workspace centered again |

Check the active workspace indicator at the top left as well. The virtual input indicator and screenshot notifications may be visible. This tests the touchscreen gesture path. Physical touchpad swipes arrive as distinct libinput gesture events and require separate testing.

## Scope

GDM, PolicyKit, login services, networking, audio and the camera are unavailable in the sandbox. Warnings about these services and client disconnects during shutdown are expected. This probe uses Wayland and Mesa software rendering. Use the separate [XWayland window checks](XWAYLAND-CHECKS.md) and [mixed-scale display checks](DISPLAY-CHECKS.md) for those configurations. A complete login, physical displays, GPU performance and touchpad gestures require additional tests.

The [mixed-scale workspace hotplug fixtures](CHECKS.md#workspace-hotplug-with-mixed-scale-outputs)
run against the native Mutter test compositor on a private display. Their
results cover virtual-output changes while window state is active.

## Compare window placement

Use the `isolate` function from **Prepare the sandbox** and the same staged
Shell for both runs. Build both Mutter versions using the same options in
[CHECKS.md](CHECKS.md). The probe measures visible surface bounds from Shell
screenshots. Each window paints a solid test color so the measured coordinates
exclude shadows and other compositor effects. The session uses software
rendering and a fresh settings profile for each run.

```bash
set -euo pipefail
meson install -C build/original --no-rebuild --destdir "$W/placement-original"
meson install -C build/mutter --no-rebuild --destdir "$W/placement-fork"
cargo build --locked --manifest-path settings/Cargo.toml --example window-placement

placement_probe() {
  local tree="$1" monitor="$2" mode="$3" direction="$4" attached="$5" centered=false
  local focus_test="${6:-0}"
  local out="$W/layout-$tree-$monitor-$mode-$direction-$attached"
  local lib=lib/libmutter-51.so.0.0.0
  local mtk=lib/mutter-51/libmutter-mtk-51.so.0.0.0
  local M="$W/placement-$tree/usr"
  local overlay=(--overlay-src "$W/fork-stage/usr")
  if [[ "$focus_test" == 1 ]]; then out="$W/focus-$tree"; fi
  mkdir -p "$out"
  if [[ "$mode" == centered ]]; then centered=true; fi
  printf '[org.gnome.mutter:GNOME]\ncenter-new-windows=%s\nattach-modal-dialogs=%s\n\n[org.gnome.desktop.notifications]\nshow-banners=false\n\n[org.gnome.desktop.wm.preferences]\nfocus-mode="click"\n' \
    "$centered" "$attached" > "$out/95-placement.gschema.override"
  isolate --setenv XDG_SESSION_TYPE wayland --setenv XDG_CURRENT_DESKTOP GNOME \
    --setenv WAYLAND_DISPLAY wayland-0 --setenv GDK_BACKEND wayland \
    --setenv GSK_RENDERER cairo --setenv LIBGL_ALWAYS_SOFTWARE 1 \
    --setenv __EGL_VENDOR_LIBRARY_FILENAMES /usr/share/glvnd/egl_vendor.d/50_mesa.json \
    --setenv MESA_LOADER_DRIVER_OVERRIDE swrast --setenv GIO_USE_VFS local \
    --setenv GR8_PLACEMENT_MODE "$mode" --setenv CLUTTER_TEXT_DIRECTION "$direction" \
    --setenv GR8_ATTACH_DIALOGS "$attached" \
    --setenv GR8_FOCUS_TEST "$focus_test" \
    --ro-bind "$out/95-placement.gschema.override" /usr/share/glib-2.0/schemas/95-placement.gschema.override \
    --ro-bind "$PWD/settings/target/debug/examples/window-placement" /window-placement \
    --ro-bind "$M/$lib" /reference.so --ro-bind "$M/$mtk" /reference-mtk.so \
    --bind "$out" /output \
    timeout 55 dbus-run-session bash -ec '
      export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
      glib-compile-schemas /usr/share/glib-2.0/schemas
      gnome-shell --wayland --headless --no-x11 --virtual-monitor "$1" >/output/shell.log 2>&1 &
      pid=$!
      trap "kill \"$pid\"; wait \"$pid\"" EXIT
      gdbus wait --session org.gnome.Shell --timeout 12
      grep -Fq "/usr/$2" /proc/$pid/maps
      grep -Fq "/usr/$3" /proc/$pid/maps
      cmp /reference.so "/usr/$2"
      cmp /reference-mtk.so "/usr/$3"
      /window-placement
    ' bash "$monitor" "$lib" "$mtk" >"$out/preview.txt" 2>"$out/probe.log"
  if [[ "$focus_test" == 1 ]]; then
    grep '^focus ' "$out/preview.txt" > "$out/focus.txt"
    test "$(wc -l < "$out/focus.txt")" -eq 8
    return
  fi
  grep '^geometry ' "$out/preview.txt" > "$out/coordinates.txt"
  local expected=8
  if [[ "$mode" == centered ]]; then expected=6; fi
  test "$(wc -l < "$out/coordinates.txt")" -eq "$expected"
}

for scenario in '1440x900 centered ltr true' '1440x900 centered rtl true' \
                '1440x900 first-fit ltr true' '1024x600 first-fit ltr true' \
                '1025x601 first-fit rtl true' '1440x900 first-fit ltr false'; do
  read -r monitor mode direction attached <<< "$scenario"
  placement_probe original "$monitor" "$mode" "$direction" "$attached"
  placement_probe fork "$monitor" "$mode" "$direction" "$attached"
  suffix="$monitor-$mode-$direction-$attached/coordinates.txt"
  cmp "$W/layout-original-$suffix" "$W/layout-fork-$suffix"
done

placement_probe original 1440x900 first-fit ltr true 1
placement_probe fork 1440x900 first-fit ltr true 1
cmp "$W/focus-original/focus.txt" "$W/focus-fork/focus.txt"
```

The probe measures the first window, a second window, its transient modal,
maximize, restore and tiling with Super+Left. The modal is measured with
attachment enabled and disabled. First-fit runs also exercise
two large windows that cannot fit side by side. Review the
[GNOME HIG window guidance](https://developer.gnome.org/hig/patterns/containers/windows.html)
and [scaling guidance](https://developer.gnome.org/hig/guidelines/adaptive.html).
The dialog stays within its parent in the tested scenarios. Tiling and
maximizing leave the top panel usable, including at the recommended
1024 × 600 desktop size. These checks cover measured Wayland surfaces at scale
one. The ABI probe separately exercises fractional rectangle scaling. Mixed
monitor layouts, physical devices, text reflow and Xwayland remain unverified.

The focus probe establishes a known MRU order using normal keyboard window
cycling, then closes and minimizes windows. It checks which client is active
after each operation and after a round trip to an empty workspace. Mouse and
sloppy focus require a separate input test.

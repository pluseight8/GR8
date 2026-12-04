# Headless Shell integration test

This test builds GNOME Shell against the staged GR8 Mutter libraries and opens GR8 Settings on a private 1440 × 900 Wayland display. It checks which Mtk binary the Shell loaded, toggles the overview with two virtual Super presses, and checks the display configuration after each of eight transforms.

## Prerequisites

Run the blocks from the repository root in the same Bash shell as an unprivileged user. The recipe was tested on x86-64 Linux with a merged `/usr`, Mesa software rendering, Bubblewrap with overlay support and unprivileged user namespaces. Use a suitably provisioned VM if the host lacks these facilities. Do not loosen host security settings.

Stage the fork of Mutter with `--prefix=/usr --libdir=lib`, GObject introspection and the remote desktop feature enabled, using `meson install -C build/mutter --destdir "$PWD/build/stage"`. Always supply the staging directory. The staged tree must contain `usr/lib/mutter-51`. The [Shell manifest](https://gitlab.gnome.org/GNOME/gnome-build-meta/-/blob/ce9862c8444238838cd0bc8800140c5e9575ea6a/elements/core/gnome-shell.bst) lists the GNOME 51.1 dependencies. The recipe also uses Rust, GTK4 development files, Meson, Ninja, D-Bus, systemd-id128 and Python GObject bindings.

The test can use development and runtime dependencies already present under `/usr`. On the original machine, missing Arch packages were extracted into `build/session/deps` after SHA-256 verification against the local pacman sync database. The private file `build/session/list` records names, hashes and URLs. No package installation hooks were run. The additional packages were evolution-data-server, geoclue, geocode-glib, gnome-autoar, gnome-desktop-4, gnome-desktop-common, gnome-session, gnome-settings-daemon, gweather-locations, libgdm, libgoa, libgweather-4, libical, libnma-common, libnma-gtk4, libphonenumber, libsass and sassc. This list depends on the starting image.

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
  timeout 45 dbus-run-session bash -ec '
  export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
  glib-compile-schemas /usr/share/glib-2.0/schemas
  gsettings get org.gnome.desktop.interface accent-color | grep purple
  gnome-shell --wayland --headless --no-x11 --virtual-monitor 1440x900 >/output/shell.log 2>&1 &
  pid=$!
  gdbus wait --session org.gnome.Shell --timeout 12
  sleep 3
  grep -Fm1 "/usr/$1" /proc/$pid/maps
  cmp /reference.so "/usr/$1"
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
  kill "$client"
  kill "$pid"
  wait "$pid"
' bash "$lib"
```

The run succeeds if the probe sees the overview change twice, `gdctl` reports each requested transform, and the GTK client receives an XDG toplevel configuration. The order of the overview states depends on whether startup opened the overview. Slow software rendering may require longer waits. Shell and Wayland logs are in `build/session/run/`.

## Scope

GDM, PolicyKit, login services, networking, audio and the camera are unavailable in the sandbox. Warnings about these services and client disconnects during shutdown are expected. The original Xwayland startup failed in the device-free sandbox while loading NVIDIA EGL. The test uses Wayland alone and selects Mesa. It does not validate Xwayland, authentication, a complete login session, rendering correctness on physical displays, GPU performance or touchpad gestures. The monitor check verifies reported configuration. Visual orientation and gesture behavior need separate hardware tests.

# GR8

GNOME. Rebuilt in Rust. Made Better.

GR8 is an independent Linux desktop project derived from GNOME. It is in
early development, with no public release or supported installation. It has
no affiliation with the GNOME Foundation.

The [pinned sources](upstream.toml) include the full histories of Mutter and
GNOME Shell 51.1. The first port replaces the six exported monitor transform
functions in Mutter's toolkit with Rust. The rest of the compositor and the
entire Shell still use inherited code. The goal is Rust throughout GR8-owned
software, including the shell, compositor, settings, services and applications.

## Try the window editor

In a disposable graphical session, run

```sh
cargo run --locked --manifest-path settings/Cargo.toml
```

Move title bar buttons, toggle Minimize and Maximize, or choose actions for
double and middle clicks. Apply and Discard operate on a private in-memory
profile by default. For requirements, live mode and compatibility, see
[GR8 Settings](settings/README.md). The editor can run independently of Shell.

## Build and verify

- [Mutter build and comparison with GNOME](CHECKS.md)
- [Isolated Shell session and input checks](SESSION.md)
- [Migration decisions, remaining work and release gates](MIGRATION.md)
- [GNOME HIG requirements for every interface](DESIGN.md)

The root Cargo workspace tests ported logic. **Use Meson to build Mutter.**
The editor has its own lockfile so the compositor unit tests require no GTK
crates or network access. `desktop/90_gr8.gschema.override` supplies a purple
accent and fallback background for the isolated session only.

## Licensing

Inherited files keep their notices and terms. The monitor transform port
retains GPL-2.0-or-later and its upstream attribution. See
[Mutter COPYING](mutter/COPYING) and [Shell COPYING](gnome-shell/COPYING).
Licenses for new original GR8 components and resources still need founder
approval. Distribution is on hold pending a component and trademark review.

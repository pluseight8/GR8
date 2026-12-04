# GR8 Settings

This standalone Rust prototype edits GNOME window preferences. GTK 4, GIO and
libadwaita are external libraries. The editor is original GR8 code and does not count toward
the port of GNOME Control Center.

## Build and try

Use Rust 1.92 or later, development headers for GTK 4.12+ and libadwaita 1.5+,
pkg-config and the compiled `org.gnome.desktop.wm.preferences` schema. From this directory
in a disposable test session, run

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked
```

By default, the editor opens a fresh private GSettings memory backend using
schema defaults. The preview follows your edits. **Apply** updates only that
backend. **Discard** reloads the last applied values. Closing drops pending
edits and ends the demo. The unit tests use memory backends and do not require
a display.

## Interface

The editor follows the [GNOME Human Interface Guidelines](https://developer.gnome.org/hig/)
using libadwaita's preferences page, grouped rows and toolbar view. Controls
inherit the system appearance. The preview uses the theme's accent color.
Switches update the draft immediately. The explicit Apply step protects the
desktop profile while the prototype is under evaluation.

Use Tab and Shift+Tab to move focus. Hold Alt to reveal access keys.

| Keys | Action |
| --- | --- |
| Alt+L / Alt+R | Place the buttons on the left or right |
| Alt+N / Alt+X | Toggle Minimize or Maximize |
| Alt+B / Alt+M | Expand the double or middle click options |
| Alt+A / Alt+D | Apply or discard pending edits |
| Ctrl+W / Ctrl+Q | Close the window or quit |

## Optional live mode

Only use `cargo run --locked -- --live` in a disposable user profile or VM.
**Apply** writes to the current user's default GSettings backend. An isolated
D-Bus session alone does not isolate persisted settings. There is no undo
history after Apply. Use a VM snapshot for rollback.

The editor writes only changed keys and checks for conflicting changes before
[staging them together](https://docs.gtk.org/gio/method.Settings.delay.html).
It reads back the resulting values. These checks cannot prevent concurrent
writes or guarantee persistence across restarts.

## Scope

The [GNOME window preference schema](https://github.com/GNOME/gsettings-desktop-schemas/blob/51.0/schemas/org.gnome.desktop.wm.preferences.gschema.xml.in)
defines the three keys used here.

- `button-layout` supports Close on the outer edge of either side with
  optional Maximize and Minimize buttons. When present, the legacy `appmenu`
  token stays opposite the buttons. Other layouts are displayed read-only to
  preserve their exact spelling and order.
- `action-double-click-titlebar` and `action-middle-click-titlebar` control
  clicks on the title bar. Unknown actions are displayed read-only.

The preview illustrates the window buttons. Applications with their own
decorations may ignore these preferences or render them differently.

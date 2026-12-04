# Interface standard

The [GNOME Human Interface Guidelines](https://developer.gnome.org/hig/)
are mandatory across GR8. Apply the relevant patterns to apps, settings,
Shell surfaces, dialogs, system feedback and extension UI. For a surface
without a corresponding app pattern, follow the design principles and check
the equivalent GNOME interaction. Keep the purpose, evidence and unresolved
questions in the review. Do not silently waive a guideline.

## Interaction and visual language

- Keep the Super overview and workspace gestures, including cancellation.
  Make customization discoverable without requiring a new workflow at login.
- Prefer [native controls](https://developer.gnome.org/hig/patterns.html)
  and [boxed lists](https://developer.gnome.org/hig/patterns/containers/boxed-lists.html).
  Use a switch for a binary setting and a visible pair of mutually exclusive
  choices for two alternatives. Follow the specific
  [drop-down](https://developer.gnome.org/hig/patterns/controls/drop-downs.html)
  and [writing](https://developer.gnome.org/hig/guidelines/writing-style.html)
  guidance for labels and access keys.
- Follow the [system style](https://developer.gnome.org/hig/guidelines/ui-styling.html),
  text scale, accent, dark mode, reduced motion and high contrast. Purple is
  the session default. Never force a brand color over a user's preference.
  Keep custom CSS local to content that has no native equivalent.
- Use native symbolic icons and typography. Pair color with labels or
  state indicators. Explain read-only controls and consequences of applying
  changes. Use transient messages for events and persistent text for states.

## Review before merging a UI change

1. Link the applicable HIG pages and identify the actual interaction tested.
2. Check [keyboard navigation](https://developer.gnome.org/hig/guidelines/keyboard.html),
   focus order, visible focus, unique access keys, shortcuts and cancellation.
3. Check [scaling](https://developer.gnome.org/hig/guidelines/adaptive.html)
   on a 1024 × 600 desktop, a wide window, narrow split view and enlarged
   text. Test 360 × 294 for phone-capable interfaces.
4. Check light and dark styles, high contrast, touch targets and accessible
   names, roles and state. Test [accessibility](https://developer.gnome.org/hig/guidelines/accessibility.html)
   with AT-SPI and a screen reader. Inspect long labels and RTL layouts.
5. Record screenshots and unresolved issues. Missing checks must be listed.
   Native widgets alone do not establish compliance.

Before shipping also review the app name, icon, launcher metadata,
translations, shortcuts and help. The current standalone editor is a
development preview.

## Window editor review

The first local check used GTK 4.24.2 and Libadwaita 1.10.0. The editor uses
linked Left and Right choices, switch rows and labeled action groups. A
scrolling preferences page keeps Apply and Discard available. The preview
changes immediately. Applying to a persistent profile requires live mode.

- Used keyboard access keys to change sides, switch buttons, choose a click
  action, apply and discard. Tested Ctrl+W and Ctrl+Q. Inspected accessible
  names and roles through AT-SPI.
- Inspected 360 × 294 and 1024 × 600 windows, a 22 pt font override,
  light style and dark high contrast. The controls take the system accent
  through the GNOME portal.
- Secondary labels use full foreground opacity for legibility. On the
  light screenshot their sampled contrast rose from around 3.2 to above
  12 against the background. This check covers sampled text only.

Screen reader interaction, complete focus traversal, translations, RTL,
physical touch targets and the minimum library versions remain unverified.

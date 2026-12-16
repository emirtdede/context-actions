# Verification and remaining scope

## Implemented

The pure-Rust Windows 11 application includes Windows Composition glass, six
floating themes (Windows Glass, Mica, Acrylic, AMOLED Black, Pure White, Dark
Gray), a reduced-motion-aware opening fade, context-based clipboard actions,
double-click invocation at an empty caret, global `Ctrl+Alt+Shift+Space` and
`Ctrl+Alt+Shift+Q` hotkeys, localized browser-provider menus, 27 local Unicode
transforms with multi-select and custom ordering, basic text counts, HTTP(S)
link opening, notification-area controls with automatically saved AMOLED
Settings, opt-in per-user startup (HKCU Run and MSIX `StartupTask`), radial
wheel with pure circular second-layer sub-wheels, five size presets, three
display modes, High Contrast support, a built-in 640x420 monochrome Setup and
Uninstall wizard (`--setup` / `--uninstall`), local portable ZIP + MSIX
packaging pipelines, and hosted GitHub Actions CI (`windows-2025` x64,
`windows-11-arm` arm64, `cargo audit`, `cargo deny check`, and unsigned artifact
uploads).

## Pending

- Code signing, Windows App Certification Kit (WACK) verification on an
  elevated machine, and clean-install qualification.
- Optional future customization enhancements (opacity slider, animation
  override, toolbar action reordering, editable shortcuts, per-app exclusions).
- Full UI Automation provider exposure for custom toolbar buttons and speech
  announcements.
- Closing and hover compositor animation and 10,000-cycle / 24-hour endurance
  stress runs.
- Physical ARM64 desktop hardware qualification beyond hosted `windows-11-arm` CI
  builds and unit tests.

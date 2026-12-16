# Verification and remaining scope

## Implemented

The portable x64 application includes Windows Composition glass, Dark and
Light themes, a reduced-motion-aware opening fade, context-based clipboard
actions, double-click invocation at an empty caret, localized browser-provider
menus, local transformations, basic text counts, HTTP(S) link opening, and
notification-area controls with automatically saved customization and opt-in per-user startup.
It also offers radial layout, multiple sizes and display modes, selectable browser
providers, visible-action preferences and a direct transformation assignment.

## Pending

- An independent installer and uninstall experience, signing, and clean-install
  qualification.
- A native settings window with opacity, animation override, action reordering, keyboard shortcut editing,
  application exclusions and behavior rules.
- Full keyboard navigation, UI Automation exposure for custom toolbar buttons,
  speech, richer clipboard formats and explicit paste-as-plain-text.
- Closing and hover compositor animation, improved positioning when the selected
  line is near a monitor edge, and session lifecycle coverage.
- Live application compatibility, actual edit and browser handoff verification,
  mixed-DPI checks, idle and performance measurements, accessibility review,
  the 10,000-cycle stress run and the 24-hour test.
- ARM64 hardware qualification and hosted workflow execution. The local
  workflow file alone does not establish that its hosted jobs pass.

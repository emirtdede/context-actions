# Context Actions Native

Run the portable x64 executable on Windows 11. Select text in an application
that exposes Windows UI Automation selection events. The floating toolbar uses
the Windows Composition host backdrop with a translucent tint and a separate
Direct2D foreground. When Windows transparency effects are disabled, high
contrast is enabled, or the compositor is unavailable, it uses a solid surface.

Copy is available for readable selections. Cut and Delete appear when Windows
UI Automation reports that the text is editable. Paste also requires Unicode
text on the clipboard. Double-click in an empty editable field to show all four
buttons. Paste is enabled when the clipboard contains text. Selection-dependent
buttons stay disabled until text is selected. Press Ctrl+Alt+Space to show
actions at the current caret. Click Copy once to see the brief Copied state. The toolbar
stays open while this state returns to Copy. Turkish and English follow the
Windows user interface language. Press Ctrl+Alt+Q to quit.

The utility uses a bounded COM worker, does not read password field contents, and holds
the selected text in memory temporarily. Copy writes to the clipboard only
after an explicit click. Cut, Paste and Delete validate the focused element
and selected text again before requesting the corresponding Windows keystroke.
The app has no network client.

Search and Translate open the provider you choose in your default browser.
Transform offers local Unicode, casing, whitespace, line and encoding operations.
It replaces safe, single-line results in supported editable fields and copies
results in read-only fields or when a transformation cannot be inserted safely.
Click the Context Actions notification-area icon to open the settings window.
The Transform and More panels open next to the toolbar and use its material.
Changes save automatically. Choose the theme, language, horizontal or radial
layout, icon and label display, size, visible actions, and browser providers.
Transform can open its menu or run one assigned operation directly.
The six themes apply to both the settings window and the toolbar. The settings window
previews the visible actions. Windows Glass uses a host backdrop on the toolbar
and a DWM glass surface in settings. Mica, Acrylic, Black, White, and Gray are
also available.
Defaults are Windows Glass, system language, horizontal layout, icon and label,
normal size, Google Search, and Google Translate to Turkish. When transparency
is disabled, Windows Glass follows the system's light or dark appearance.
Restore defaults also clears this application's optional startup registration.

See PRIVACY.md and docs/VERIFICATION.md for scope and validation details.

Build with the stable Rust MSVC toolchain:

    cargo build --locked --release

The executable is target/release/context-actions.exe. The portable binary is
unsigned. Application compatibility varies with each UI Automation provider.

The Windows Composition setup follows the approach used in PixelPerch (MIT).
See THIRD_PARTY_NOTICES.txt for its license.

# Context Actions Native

Run the portable x64 executable on Windows 11. Select text in an application
that exposes Windows UI Automation selection events. The floating toolbar uses
the Windows Desktop Acrylic backdrop when available and a solid surface in
high-contrast mode or when DWM rejects the backdrop.

Copy is available for readable selections. Cut and Delete appear when Windows
UI Automation reports that the text is editable. Paste also requires Unicode
text on the clipboard. Double-click in an empty editable field to show all four buttons. Paste is enabled when the clipboard contains text; selection-dependent buttons stay disabled until text is selected. Press Ctrl+Alt+Space to show actions at the current caret. Click Copy once to see the brief Copied state. The toolbar
stays open while this state returns to Copy. Turkish and English follow the
Windows user interface language. Press Ctrl+Alt+Q to quit.

The utility uses a bounded COM worker, excludes password fields, and holds
the selected text in memory temporarily. Copy writes to the clipboard only
after an explicit click. Cut, Paste and Delete validate the focused element
and selected text again before requesting the corresponding Windows keystroke.
The app has no network client.

Build with the stable Rust MSVC toolchain:

    cargo build --locked --release

The executable is target/release/context-actions.exe. The portable binary is
unsigned. Application compatibility varies with each UI Automation provider.

# Context Actions Native

A portable Rust utility for Windows 11. Run context-actions.exe and select text
in an application that exposes the UI Automation Text pattern and selection events.
Click Copy on the floating toolbar. Press Ctrl+Alt+Q to quit. The button follows
the Windows display language (Turkish or English).

The app uses a bounded COM worker to resolve selections, skips password fields,
keeps selection text in memory temporarily, and writes to the clipboard only
when Copy is clicked. It sends no simulated keystrokes and has no network client.

Build on Windows x64 with the stable Rust MSVC toolchain:

    cargo build --locked --release

The executable is at target/release/context-actions.exe. This is an unsigned
MVP. The initial toolbar includes Copy. Settings, additional actions, Glass,
animation, installer, and ARM64 qualification are outside this build.

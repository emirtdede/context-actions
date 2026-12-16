# Changelog

All notable changes to Context Actions are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.0] - 2026-12-16

### Added
- Native Rust (edition 2024) floating text-action toolbar for Windows 11 powered by Windows UI Automation, Direct2D, Direct3D 11, DirectWrite, and `Windows.UI.Composition`.
- Dual layout architecture: compact Horizontal Bar and segmented circular Radial Action Wheel with a second-layer circular sub-wheel for `More` and `Transform` pages.
- Six surface themes for the floating toolbar and live preview: Windows Glass, Soft Glass (Mica), Frosted Glass (Acrylic), AMOLED Black, Pure White, and Dark Gray, with automatic Windows High Contrast and WARP fallback support.
- Five toolbar size presets (Extra small, Small, Normal, Large, Extra large) and three button display modes (Icon and label, Icons only, Labels only).
- 27 local Unicode text transforms across casing, identifier styles, whitespace cleanup, line deduplication/sorting/reversing, Unicode NFC normalization, URL encoding, HTML entities, and Base64, with multi-select and custom ordering in the AMOLED Transform Manager (supporting High Contrast, Per-Monitor DPI, and keyboard reordering).
- Single-instance session guards (`Local\Vellium.ContextActions.SingleInstance` and `Installer`), direct-launch Settings activation, silent `--background` / MSIX `StartupTask` startup, native tray right-click context menu, persistent `Enabled` toggle, GPU reset / `WM_DISPLAYCHANGE` Composition recovery, and `WM_ENDSESSION` clean shutdown.
- AMOLED Settings window with live interactive preview across five selectable sample backdrops, automatic saving, visible action toggles, browser Search and Translate provider selection, and optional Start with Windows registration.
- Full bilingual Turkish (`tr-TR`) and English (`en-US`) interface following the Windows UI language or manual user selection.
- Native AMOLED About & Legal window displaying Vellium Teknoloji Anonim Şirketi identity, live legal references, official `@vellium.dev` copyable contact addresses, open-source license notices, and channel-aware Microsoft Store (MSIX) presentation.
- Built-in 100% pure-Rust frameless 640x420 monochrome Setup and Uninstall wizard (`--setup` / `--uninstall`) with 7 localized languages (English, Turkish, German, French, Spanish, Arabic RTL, Persian RTL), atomic install/upgrade rollback, Start Menu and Desktop shortcuts, custom folder picker, and Apps & Features uninstall registration.
- Microsoft Store MSIX packaging pipeline (`packaging/msix/AppxManifest.xml`, 27 monochrome tile assets, `scripts/package-msix.ps1`) and portable release pipeline (`scripts/package-portable.ps1` with CycloneDX 1.5 SBOM and SHA-256 verification).

### Security
- Zero background network traffic, zero telemetry, zero keystroke logging, and zero persistent clipboard history.
- Automatic suppression of the floating toolbar on UI Automation password fields; explicitly invoked hotkeys (`Ctrl+Alt+Shift+Space`) expose only Paste and Delete without reading password text.
- Re-verification of the focused element and selection bounds before dispatching Cut, Paste, or Delete keystrokes.
- Locked dependency graph (`Cargo.lock`) audited with `cargo audit` (0 advisories) and `cargo deny check`.

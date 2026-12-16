# Microsoft Store & GitHub Submission Checklist - Context Actions v1.0.0

## 1. MSIX Package Identity (Verify Against Partner Center App Reservation)
- **Package Identity Name:** `Vellium.ContextActions` *(Confirm exact reserved name in Partner Center -> Product Identity before upload; update `packaging/msix/AppxManifest.xml` if Microsoft assigns a different prefix.)*
- **Publisher:** `CN=1DDB196A-421B-4090-8DC2-62C1AD43C8F0`
- **Publisher Display Name:** `Vellium`
- **Version:** `1.0.0.0`
- **Architecture:** `x64` (`arm64` also supported via `scripts/package-msix.ps1 -Architecture arm64` on an ARM64 runner)
- **Supported Runtime Locales:** `en-US`, `tr-TR`
- **Store Signing:** Microsoft Store signs the uploaded MSIX automatically during certification; no third-party code-signing certificate is required for Store submission.
- **Store Policy 10.8.2 Compliance:** When running inside the MSIX package (`AppxManifest.xml` present alongside `Context Actions.exe`), external donation links (`GitHub Sponsors`) are automatically hidden in the About dialog.

## 2. Restricted Capability Justification (`runFullTrust` - 437 chars, <= 500 limit)
> Context Actions is a floating desktop productivity utility that displays quick text actions (Copy, Cut, Paste, Delete, local text transforms, and user-initiated browser Search/Translate) when the user selects text in other Windows desktop apps. It requires runFullTrust to listen to Windows UI Automation selection events, register a global hotkey (Ctrl+Alt+Space), observe pointer clicks outside the floating bar, and send verified edit actions. No background network requests or telemetry occur.

## 3. Notes for Certification (Reviewers)
1. Launch Context Actions from the Start menu; its monochrome icon appears in the Windows notification area (system tray).
2. Open Notepad or any text editor, type a sentence, and highlight a word with the mouse (or press `Ctrl+Alt+Space`).
3. The floating toolbar / radial wheel appears near the selection. Try Copy, Transform (e.g., Title Case or UPPERCASE), or More -> Copy plain text.
4. Click the notification-area icon to open Settings, preview all 6 themes and 5 sizes, open Transform options, and view About & Legal.
5. Password fields are intentionally suppressed during automatic selection and never read.
6. The application runs 100% offline locally; Search and Translate open the chosen website in the default browser only after an explicit click.
7. Press `Ctrl+Alt+Q` or click `Exit app` in Settings to close the app cleanly.

## 4. Local WACK (Windows App Certification Kit) Verification
Run from an **elevated Administrator PowerShell** before Partner Center upload:
```powershell
& "C:\Program Files (x86)\Windows Kits\10\App Certification Kit\appcert.exe" test `
  -appxpackagepath "C:\Users\emir\Desktop\Context Actions Native\dist\ContextActions_1.0.0.0_x64.msix" `
  -reportoutputpath "C:\Users\emir\Desktop\Context Actions Native\dist\wack-report.xml"
```
*(Note: WACK requires interactive elevation and a locally trusted test certificate if testing unsigned MSIX locally; Partner Center signs automatically on upload.)*

## 5. Partner Center Manual / Authorized Steps Remaining
- [ ] Reserve product name `Context Actions` in Partner Center and confirm exact `Identity Name` matches `packaging/msix/AppxManifest.xml`.
- [ ] Complete Age Ratings questionnaire in Partner Center UI.
- [ ] Set Pricing, Availability, and Markets per explicit publisher decision.
- [ ] Upload `dist/ContextActions_1.0.0.0_x64.msix` (and optional `arm64` MSIX from GitHub Actions).
- [ ] Upload all 13 verified PNGs from `dist/store-submission/images/` and apply `listing-en-US.md` + `listing-tr-TR.md`.
- [ ] Submit for Microsoft Store certification only after explicit approval.

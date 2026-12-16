# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `1.0.x` | Yes |

## Reporting a Vulnerability

If you discover a security vulnerability in **Context Actions**, please report it privately rather than opening a public GitHub issue.

- **Security contact:** [security@vellium.dev](mailto:security@vellium.dev)
- **Vulnerability Disclosure Policy (EN):** https://vellium.dev/en/legal/security-disclosure
- **Security Approach (EN):** https://vellium.dev/en/legal/security
- **Guvenlik Acigi Bildirimi (TR):** https://vellium.dev/tr/yasal/guvenlik-acigi-bildirimi
- **Guvenlik Yaklasimi (TR):** https://vellium.dev/tr/yasal/guvenlik-yaklasimi

Please include:
- A clear description of the issue and potential impact
- Steps to reproduce (Windows 11 build version, target application, and Context Actions version or distribution channel)
- Any proof-of-concept details needed to validate the fix

## Architectural Security Guarantees

- **Local-first and offline by default:** Context Actions contains no embedded HTTP client and makes zero background network requests.
- **No telemetry or tracking:** The application does not collect analytics, crash uploads, typed keystrokes, screenshots, or clipboard history.
- **Password field boundary:** Automatic selection handling suppresses the toolbar when Windows UI Automation marks the focused control as a password field (`UIA_IsPasswordPropertyId`). Explicit caret invocation (`Ctrl+Alt+Shift+Space`) offers only Paste and Delete without reading password contents.
- **Explicit clipboard and browser handoff:** Copy writes to the system clipboard only after an explicit click. Search and Translate launch the user-selected external provider in the default browser only upon an explicit click.
- **Supply-chain controls:** Release builds use `--locked` dependencies verified with `cargo audit` and `cargo deny check`, and portable distributions include a CycloneDX 1.5 SBOM (`sbom.cdx.json`) and `SHA256SUMS.txt`.

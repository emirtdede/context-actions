<div align="center">

<a href="https://vellium.dev" target="_blank" rel="noopener noreferrer">
  <img src="assets/vellium-banner.svg" alt="Vellium - Intelligent · Reliable · Enduring" width="100%" />
</a>

<br /><br />

# <img src="assets/icons/spark.svg" width="20" height="20" align="absmiddle" alt="" /> Context Actions - Native Windows 11 Floating Text Actions & Radial Wheel

</div>

---

<div align="center">

[![](https://img.shields.io/badge/Language-English-000000?style=for-the-badge&logo=googletranslate&logoColor=white)](#english-version)
&nbsp;&nbsp;&nbsp;&nbsp;
[![](https://img.shields.io/badge/Dil-T%C3%BCrk%C3%A7e-000000?style=for-the-badge&logo=googletranslate&logoColor=white)](#turkish-version)

</div>

---

<div align="center">

![Rust 2024](https://img.shields.io/badge/Rust-Edition%202024-000000?style=flat-square&logo=rust&logoColor=white)
![Windows 11](https://img.shields.io/badge/Windows%2011-x64%20%7C%20ARM64-000000?style=flat-square&logo=windows11&logoColor=white)
![Direct2D](https://img.shields.io/badge/UI-Direct2D%20%2B%20Composition-000000?style=flat-square&logo=directx&logoColor=white)
![Privacy](https://img.shields.io/badge/Privacy-100%25%20Local%20%7C%20Zero%20Telemetry-000000?style=flat-square&logo=shield&logoColor=white)
![License](https://img.shields.io/badge/License-MIT-000000?style=flat-square)
[![Sponsor](https://img.shields.io/badge/Sponsor-Vellium-000000?style=flat-square&logo=githubsponsors&logoColor=white)](https://github.com/sponsors/emirtdede)

<p>
  <a href="https://vellium.dev">vellium.dev</a>
  &nbsp;&middot;&nbsp;
  <a href="https://github.com/VelliumHQ">GitHub</a>
  &nbsp;&middot;&nbsp;
  <a href="PRIVACY.md">Privacy</a>
  &nbsp;&middot;&nbsp;
  <a href="SECURITY.md">Security</a>
  &nbsp;&middot;&nbsp;
  <a href="CHANGELOG.md">Changelog</a>
  &nbsp;&middot;&nbsp;
  <a href="https://vellium.dev/en/legal/terms">Terms of Service</a>
</p>

</div>

---

<a id="english-version"></a>
# English Version

<div align="center">
  <img src="assets/app-icon.svg" alt="Context Actions Logo" width="108" height="108" />
  <h3>Context Actions - Native Windows 11 Floating Text Actions & Radial Wheel</h3>
  <p><em>Pure Rust Win32 + Windows UI Automation + Direct2D &amp; Composition Host Backdrop + 27 Local Transforms + Built-in Native Setup</em></p>
  <p><strong>Windows 11 Desktop &amp; Microsoft Store (MSIX) &bull; Engineered &amp; Published by <a href="https://vellium.dev">Vellium</a></strong></p>
</div>

<br>

## <img src="assets/icons/overview.svg" width="20" height="20" align="absmiddle" alt="" /> Project Overview

**Context Actions** is a lightweight, 100% pure-Rust native Windows 11 utility that surfaces a floating text-action toolbar or segmented circular radial wheel whenever you select text in any application supporting Windows UI Automation. Copy, Cut, Paste, Delete, Search, Translate, 27 local Unicode text transforms, word statistics, and link actions stay right beside your cursor without switching windows or installing browser extensions.

Unlike web-wrapped desktop utilities, Context Actions renders directly through Direct3D 11, Direct2D, DirectWrite, and `Windows.UI.Composition` with zero Electron or WebView runtime overhead. When Windows transparency is disabled, High Contrast mode is active, or hardware acceleration is unavailable, it degrades cleanly to crisp anti-aliased solid surfaces and WARP software rendering.

The application is strictly local-first and offline by default. It contains no embedded HTTP client, logs zero keystrokes, collects zero telemetry, maintains no persistent clipboard history, and automatically suppresses itself on password fields.

---

## <img src="assets/icons/features.svg" width="20" height="20" align="absmiddle" alt="" /> Key Features

### <img src="assets/icons/bolt.svg" width="20" height="20" align="absmiddle" alt="" /> Floating Horizontal Bar & Segmented Radial Wheel
- **Dual native layouts:** Switch seamlessly between a compact horizontal pill bar and a segmented circular radial wheel.
- **Second-layer circular sub-wheel:** Opening **More** or **Transform** in radial mode transitions smoothly into a dedicated circular second wheel with paged navigation and zero background bounding artifacts.
- **Caret hotkey & empty-field support:** Double-click an empty editable field or press `Ctrl+Alt+Shift+Space` to summon actions at the current caret; press `Ctrl+Alt+Shift+Q` to quit immediately.
- **Inline feedback:** Clicking Copy displays a brief `Copied` confirmation state directly on the active toolbar before returning to ready state.

### <img src="assets/icons/palette.svg" width="20" height="20" align="absmiddle" alt="" /> Six Surface Materials, Five Sizes & Live Preview
- **Six floating themes:** Choose **Windows Glass**, **Soft Glass (Mica)**, **Frosted Glass (Acrylic)**, **AMOLED Black**, **Pure White**, or **Dark Gray**.
- **Five size presets & three content modes:** Scale from **Extra small** to **Extra large**, with **Icon and label**, **Icons only**, or **Labels only**.
- **AMOLED Settings with live preview:** Preview your exact visible actions, layout, and material live across five selectable sample backdrops, with every change saved automatically.
- **Bilingual & accessible:** Full Turkish (`tr-TR`) and English (`en-US`) UI following Windows system language or manual preference, plus full Windows High Contrast fidelity.

### <img src="assets/icons/cpu.svg" width="20" height="20" align="absmiddle" alt="" /> 27 Local Text Transforms & Pure-Rust Setup Wizard
- **27 offline Unicode transforms:** `UPPERCASE`, `lowercase`, `Title Case`, `Sentence case`, `Invert letter case`, `camelCase`, `PascalCase`, `snake_case`, `SCREAMING_SNAKE_CASE`, `kebab-case`, `Train-Case`, `dot.case`, trim whitespace, collapse repeated whitespace, remove blank lines, remove line breaks, join lines, remove duplicate lines, sort lines, reverse line order, normalize Unicode (NFC), URL encode/decode, HTML escape/unescape, and Base64 encode/decode.
- **Multi-select & custom ordering:** Enable, disable, and reorder transforms in the AMOLED Transform Manager. Selecting a single transform runs it directly on click; selecting two or more opens the paged transform menu.
- **Built-in 640x420 monochrome Setup & Uninstall:** Run `Context Actions.exe --setup` or `--uninstall` for a 100% pure-Rust frameless installer with 7 locales (English, Turkish, German, French, Spanish, Arabic RTL, Persian RTL), atomic upgrade rollback, folder selection, Start Menu/Desktop shortcuts, and Windows Apps & Features registration.

### <img src="assets/icons/shield.svg" width="20" height="20" align="absmiddle" alt="" /> Local-First Privacy & Password Protection
- **Zero background network traffic:** No analytics, crash uploads, update pings, or background connections.
- **Password field boundary:** Automatic selection suppresses the toolbar whenever UI Automation reports a password field. Explicit `Ctrl+Alt+Shift+Space` invocation exposes only Paste and Delete without reading password contents.
- **Verified edit dispatch:** Cut, Paste, and Delete re-validate the focused element and selection bounds before dispatching keystrokes.
- **Explicit browser handoff:** Search (Google, Bing, DuckDuckGo, or Ask every time) and Translate (Google Translate or DeepL to Turkish/English) open in your default browser only after an explicit click.

---

## <img src="assets/icons/layers.svg" width="20" height="20" align="absmiddle" alt="" /> Tech Stack

<div align="center">

![Rust](https://img.shields.io/badge/Rust-1.88%2B%20(Edition%202024)-000000?style=flat-square&logo=rust&logoColor=white)
![windows-rs](https://img.shields.io/badge/windows--rs-0.62.2-000000?style=flat-square&logo=windows&logoColor=white)
![Direct3D 11](https://img.shields.io/badge/Graphics-Direct3D%2011%20%2B%20Direct2D%20%2B%20DirectWrite-000000?style=flat-square)
![UI Automation](https://img.shields.io/badge/Accessibility-Windows%20UI%20Automation-000000?style=flat-square)
![MSIX](https://img.shields.io/badge/Packaging-MSIX%20%2B%20Portable%20ZIP-000000?style=flat-square)

</div>

### Core Native Engine
- **Language & Toolchain:** Rust (Edition `2024`), compiled with `lto = true`, `codegen-units = 1`, `strip = true`, and locked dependency resolution (`Cargo.lock`).
- **Windows API Bindings:** `windows = "=0.62.2"`, `windows-core = "=0.62.2"`, `windows-numerics = "=0.3.1"` covering Win32 Messaging, UI Automation, `Windows.UI.Composition`, Direct3D 11, Direct2D, DirectWrite, DWM, HiDPI, Shell, OLE, and Registry APIs.

### Local Text Processing
- **Unicode & Encodings:** `unicode-normalization = "=0.1.26"`, `unicode-segmentation = "=1.13.3"`, `base64 = "=0.22.1"`, `html-escape = "=0.2.13"`.

### Quality & Supply-Chain Verification
- **Static & Security Checks:** `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, `cargo audit`, `cargo deny check`, and CycloneDX 1.5 SBOM generation.

---

## <img src="assets/icons/folder.svg" width="20" height="20" align="absmiddle" alt="" /> Project Structure

```tree
Context Actions Native/
├── .cargo/
│   └── config.toml                 # Toolchain and build settings
├── .github/
│   └── workflows/
│       └── windows.yml             # CI matrix (x64 + arm64): lint, test, portable ZIP, MSIX, audit, deny
├── assets/
│   ├── app-icon.svg                # Canonical monochrome app emblem (SVG source)
│   ├── app.ico                     # Multi-size Win32 PE icon resource
│   ├── logo.svg                    # Pure-white toolbar glyph vector
│   ├── tray-dark.ico               # Dark tray icon for Windows Light taskbar
│   ├── tray-white.ico              # White tray icon for Windows Dark taskbar
│   ├── vellium-banner.svg          # Official Vellium corporate README banner
│   ├── vellium-logo-white.svg      # Official Vellium corporate vector mark
│   └── icons/                      # Canonical monochrome section SVG icons
├── docs/
│   └── VERIFICATION.md             # Manual and automated verification scope
├── packaging/
│   ├── msix/
│   │   ├── AppxManifest.xml        # Windows 11 MSIX manifest (Vellium.ContextActions)
│   │   └── Assets/                 # 27 monochrome MRT/unplated Windows 11 tile PNGs
│   └── store/
│       ├── listing-en-US.md        # Microsoft Store English listing copy
│       ├── listing-tr-TR.md        # Microsoft Store Turkish listing copy
│       ├── submission-checklist.md # Partner Center review notes and WACK checklist
│       └── visual_spec.json        # 13-asset Store Visual Studio specification
├── scripts/
│   ├── package-msix.ps1            # PRI indexing and MSIX packaging via Windows SDK
│   └── package-portable.ps1        # Portable x64/arm64 ZIP, CycloneDX SBOM, and SHA-256 sums
├── src/
│   ├── about.rs                    # AMOLED About & Legal window (channel-aware for MSIX)
│   ├── glass.rs                    # Direct3D 11 + Direct2D + Windows.UI.Composition backdrop
│   ├── main.rs                     # Entry point, single-instance guard, UI Automation worker
│   ├── menu.rs                     # Localization (TR/EN), tray icons, MSIX detection, preferences
│   ├── settings.rs                 # AMOLED Settings dialog and 5-backdrop live preview
│   ├── text.rs                     # 27 local Unicode text transforms and safe replacement rules
│   ├── toolbar.rs                  # Horizontal bar, GTA-style radial wheel, and circular sub-wheels
│   ├── transform_picker.rs         # AMOLED Transform multi-select and ordering dialog
│   └── installer/
│       ├── i18n.rs                 # 7-locale Setup/Uninstall copy including Arabic/Persian RTL
│       ├── mod.rs                  # 640x420 frameless monochrome Setup/Uninstall UI
│       └── ops.rs                  # Atomic install, upgrade rollback, shortcuts, and uninstall registry
├── build.rs                        # Embeds PE icon resource on Windows
├── Cargo.toml                      # Locked Rust 2024 crate manifest
├── Cargo.lock                      # Exact dependency lockfile
├── deny.toml                       # License, advisory, and source policy
├── CHANGELOG.md                    # Release history
├── LICENSE                         # MIT License
├── PRIVACY.md                      # Concise product privacy statement
├── SECURITY.md                     # Coordinated vulnerability disclosure policy
└── THIRD_PARTY_NOTICES.txt         # PixelPerch MIT attribution
```

---

## <img src="assets/icons/lock.svg" width="20" height="20" align="absmiddle" alt="" /> Architecture & Security Boundaries

```mermaid
flowchart TD
    U["User Text Selection or Ctrl+Alt+Shift+Space"] --> UIA["Bounded UI Automation COM Worker"]
    UIA -->|"Password field"| SUP["Suppress Auto-Popup / Safe Paste+Delete Only"]
    UIA -->|"Readable or Editable Selection"| TB["Floating Toolbar / Radial Wheel (Direct2D + Composition)"]
    TB -->|"Copy"| CLIP["System Clipboard (Explicit Click Only)"]
    TB -->|"Cut / Paste / Delete"| VER["Re-Verify Focus & Selection Bounds"]
    VER -->|"Verified"| KEY["Scoped Input Dispatch to Active Control"]
    TB -->|"27 Local Transforms"| TX["Local Rust Unicode Engine (src/text.rs)"]
    TX -->|"Safe Single-Line Editable"| VER
    TX -->|"Read-Only / Multi-Line"| CLIP
    TB -->|"Search / Translate (Explicit Click)"| BR["Default OS Browser URL Handoff"]
    TRAY["System Tray Icon"] --> SET["AMOLED Settings / Transform Manager / About"]
    SET <--> REG["HKCU Per-User Registry Preferences"]
```

**Security model.** Every UI Automation read executes inside a bounded COM worker thread and holds selected text only transiently in memory. No network client exists in the binary; Search and Translate pass the selected query to the default system browser exclusively when the user clicks those buttons. Distribution channel detection (`is_msix_packaged`) queries Windows package identity via `GetCurrentPackageFullName` locally so Microsoft Store builds adhere to Store policy without any external runtime calls.

---

## <img src="assets/icons/database.svg" width="20" height="20" align="absmiddle" alt="" /> Storage & Security Schema

| Boundary / Domain | Protection Mechanism | Contents & Guarantees |
| :--- | :--- | :--- |
| **User Preferences (`HKCU\Software\Vellium\Context Actions Native`)** | Per-user Windows Registry scope (no elevation required) | Theme, layout, size, button content, language, visible actions mask, Search/Translate provider, transform mask and custom order |
| **Optional Startup Registration** | Opt-in HKCU `Run` entry (desktop) or MSIX `StartupTask` | Created only when **Start with Windows** is enabled; cleared on uninstall or **Restore defaults** |
| **In-Memory Selection Buffer** | Transient RAM-only string inside bounded COM/UI boundary | Cleared when toolbar hides; never written to disk, log files, or telemetry |
| **Password Field Boundary** | `UIA_IsPasswordPropertyId` check before reading selection | Auto-popup suppressed; explicit caret invocation never reads password text |
| **System Clipboard** | Write-only on explicit user action | Updated only on Copy, Cut, or browser-safe transform replacement; zero clipboard history stored |
| **Browser Provider Handoff** | `ShellExecuteW` with `https://` validated provider templates | Triggered strictly by user click on Search or Translate; respects default browser privacy controls |

---

## <img src="assets/icons/sliders.svg" width="20" height="20" align="absmiddle" alt="" /> Installation & Usage

### Prerequisites (Building from Source)
- Windows 11 (`x64` or `arm64`)
- Stable Rust MSVC toolchain (`1.88+`, Edition `2024`)
- Optional for MSIX packaging: Windows 10/11 SDK (`makeappx.exe`, `makepri.exe`)

### Build & Run Locally

```powershell
# Verify formatting, lint, unit tests, and Direct3D rendering test
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked -- --ignored

# Supply-chain audit (requires cargo-audit and cargo-deny)
cargo audit
cargo deny check

# Build optimized release binary
cargo build --locked --release
```

The compiled executable is emitted at `target\release\context-actions.exe`.

### Runtime Controls & Built-in Installer Modes
- **Normal Launch:** Run `Context Actions.exe` directly to open Settings and stay active in the notification area; launching again brings the existing Settings window to the foreground (single-instance guard). Pass `--background` to start silently in the system tray.
- **System Tray Controls:** Left-click opens **Settings**; right-click opens the quick menu (**Settings**, **Enabled**, **About**, **Exit**).
- **Built-in Setup Wizard:** Run `Context Actions.exe --setup` (portable/desktop channel) to install locally with shortcuts and Apps & Features uninstall integration.
- **Built-in Uninstaller:** Run `Context Actions.exe --uninstall` (or remove from Windows Apps & Features).
- **Shortcuts:** `Ctrl+Alt+Shift+Space` opens actions at the active caret; `Ctrl+Alt+Shift+Q` exits the application cleanly.

---

## <img src="assets/icons/package.svg" width="20" height="20" align="absmiddle" alt="" /> Deployment & Distribution

### Portable Archive + CycloneDX SBOM

```powershell
./scripts/package-portable.ps1 -Architecture x64 -Binary target/release/context-actions.exe -Destination dist
```

Produces `dist/Context Actions x64.zip`, `dist/Context Actions x64.zip.sha256`, `sbom.cdx.json` (CycloneDX 1.5), and `SHA256SUMS.txt`.

### Microsoft Store MSIX Package

```powershell
./scripts/package-msix.ps1 -Architecture x64 -Binary target/release/context-actions.exe -Version 1.0.0.0 -Destination dist
```

Stages `packaging/msix/AppxManifest.xml` and all 27 monochrome tile assets, builds MRT resource indices via `makepri.exe`, and packs `dist/ContextActions_1.0.0.0_x64.msix` (+ `.sha256`) via `makeappx.exe`. Microsoft Store submission notes, listing copy, and WACK certification steps are maintained in `packaging/store/`.

### Continuous Integration
`.github/workflows/windows.yml` validates formatting, compilation, strict Clippy lints, unit tests, portable packaging, unsigned MSIX packaging across `x64` (`windows-2025`) and `arm64` (`windows-11-arm`), plus `cargo audit` and `cargo deny check`.

---

## <img src="assets/icons/scale.svg" width="20" height="20" align="absmiddle" alt="" /> License & Publisher

Released under the **MIT License** (see [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt)).

- **Publisher:** Vellium Teknoloji Anonim Şirketi (`© 2026 Vellium Teknoloji Anonim Şirketi`)
- **Website:** [https://vellium.dev](https://vellium.dev)
- **Official Contacts:** [contact@vellium.dev](mailto:contact@vellium.dev) &middot; [support@vellium.dev](mailto:support@vellium.dev) &middot; [privacy@vellium.dev](mailto:privacy@vellium.dev) &middot; [legal@vellium.dev](mailto:legal@vellium.dev) &middot; [security@vellium.dev](mailto:security@vellium.dev) &middot; [billing@vellium.dev](mailto:billing@vellium.dev)
- **Legal Documents:** [Legal Hub](https://vellium.dev/en/legal) &middot; [Company Information](https://vellium.dev/en/legal/company-information) &middot; [Privacy Policy](https://vellium.dev/en/legal/privacy) &middot; [Terms of Service](https://vellium.dev/en/legal/terms) &middot; [Support Policy](https://vellium.dev/en/legal/support) &middot; [Security Approach](https://vellium.dev/en/legal/security) &middot; [Vulnerability Disclosure](https://vellium.dev/en/legal/security-disclosure)
- **Community:** [GitHub](https://github.com/VelliumHQ) &middot; [LinkedIn](https://www.linkedin.com/company/vellium/) &middot; [X](https://x.com/VelliumDev) &middot; [Product Hunt](https://www.producthunt.com/@vellium) &middot; [Instagram](https://www.instagram.com/velliumdev/) &middot; [Threads](https://www.threads.com/@velliumdev) &middot; [Reddit](https://www.reddit.com/user/VelliumDev/) &middot; [Discord](https://discord.gg/ur9KBZBEdj)

---

<br>

---

<a id="turkish-version"></a>
# Türkçe Versiyon

<div align="center">
  <img src="assets/app-icon.svg" alt="Context Actions Logosu" width="108" height="108" />
  <h3>Context Actions - Windows 11 İçin Yerel Yüzen Metin İşlemleri ve Radyal Çark</h3>
  <p><em>Saf Rust Win32 + Windows UI Automation + Direct2D &amp; Composition Cam Yüzey + 27 Yerel Dönüştürme + Dahili Yerel Kurulum</em></p>
  <p><strong>Windows 11 Masaüstü ve Microsoft Store (MSIX) &bull; Geliştirici ve Yayıncı: <a href="https://vellium.dev">Vellium</a></strong></p>
</div>

<br>

## <img src="assets/icons/overview.svg" width="20" height="20" align="absmiddle" alt="" /> Proje Genel Bakışı

**Context Actions**, Windows UI Automation destekleyen herhangi bir Windows 11 uygulamasında metin seçtiğiniz anda imlecinizin yanında beliren, %100 saf Rust ile geliştirilmiş yerel bir metin işlem aracıdır. Kopyala, Kes, Yapıştır, Sil, Ara, Çevir, 27 yerel Unicode metin dönüştürme işlemi, kelime/karakter sayımı ve bağlantı işlemleri pencere değiştirmeden veya tarayıcı eklentisi kurmadan anında elinizin altında bulunur.

Web tabanlı masaüstü sarmalayıcıların aksine Context Actions doğrudan Direct3D 11, Direct2D, DirectWrite ve `Windows.UI.Composition` üzerinde çalışır; Electron veya WebView yükü taşımaz. Windows saydamlık efektleri kapalıyken, Yüksek Karşıtlık etkinken veya donanım hızlandırma kullanılamadığında keskin kenar yumuşatmalı opak yüzeylere ve WARP yazılım motoruna sorunsuz geçiş yapar.

Uygulama varsayılan olarak %100 yerel ve çevrimdışı çalışır. Gömülü HTTP istemcisi içermez, tuş kaydı tutmaz, telemetri toplamaz, kalıcı pano geçmişi oluşturmaz ve parola alanlarında otomatik açılmayı bastırır.

---

## <img src="assets/icons/features.svg" width="20" height="20" align="absmiddle" alt="" /> Öne Çıkan Özellikler

### <img src="assets/icons/bolt.svg" width="20" height="20" align="absmiddle" alt="" /> Yatay Yüzen Çubuk ve Dilimli Radyal Çark
- **İki yerel düzen:** Kompakt yatay araç çubuğu ile dilimli dairesel radyal çark arasında anında geçiş yapın.
- **İkinci katman dairesel alt çark:** Radyal düzende **Diğer** veya **Dönüştür** açıldığında arka plan kutusu veya görsel kalıntı olmadan ikinci bir dairesel alt çarka geçilir.
- **İmleç kısayolu ve boş alan desteği:** Boş düzenlenebilir bir alana çift tıklayın veya `Ctrl+Alt+Shift+Space` ile aktif imleçte menüyü çağırın; `Ctrl+Alt+Shift+Q` ile uygulamadan temiz şekilde çıkın.
- **Anlık geri bildirim:** Kopyala tıklandığında menü kapanmadan kısa süreli `Kopyalandı` onayı görünür.

### <img src="assets/icons/palette.svg" width="20" height="20" align="absmiddle" alt="" /> Altı Yüzey Teması, Beş Boyut ve Canlı Önizleme
- **Altı yüzen tema:** **Windows Cam**, **Mat Cam (Mika)**, **Buzlu Cam (Akrilik)**, **AMOLED Siyah**, **Saf Beyaz** ve **Koyu Gri**.
- **Beş boyut ve üç görünüm kipi:** **Çok küçük** ile **Çok büyük** arasında beş boyut; **İkon ve yazı**, **Yalnızca ikon** veya **Yalnızca yazı** seçenekleri.
- **Canlı önizlemeli AMOLED Ayarlar:** Görünür işlemleri, düzeni ve cam yüzeyleri beş farklı örnek arka plan üzerinde canlı önizleyin; tüm tercihler otomatik kaydedilir.
- **Çift dil ve erişilebilirlik:** Windows arayüz dilini izleyen veya elle seçilebilen tam Türkçe (`tr-TR`) ve İngilizce (`en-US`) desteği ile Windows Yüksek Karşıtlık uyumu.

### <img src="assets/icons/cpu.svg" width="20" height="20" align="absmiddle" alt="" /> 27 Yerel Metin Dönüştürme ve Saf Rust Kurulum Sihirbazı
- **27 çevrimdışı Unicode işlemi:** `BÜYÜK HARF`, `küçük harf`, `Başlık Biçimi`, `Cümle biçimi`, harf büyüklüğünü tersine çevirme, `camelCase`, `PascalCase`, `snake_case`, `SCREAMING_SNAKE_CASE`, `kebab-case`, `Train-Case`, `dot.case`, kenar boşluklarını ve tekrarlanan boşlukları temizleme, boş satırları ve satır sonlarını kaldırma, satırları birleştirme, yinelenen satırları kaldırma, satırları sıralama, satır sırasını tersine çevirme, Unicode normalizasyonu (NFC), URL kodlama/çözme, HTML kodlama/çözme ve Base64 kodlama/çözme.
- **Çoklu seçim ve özel sıralama:** AMOLED Dönüştürme Yöneticisi üzerinden istediğiniz işlemleri seçip sıralayın. Tek işlem seçiliyse düğme doğrudan çalıştırır; iki veya daha fazla işlem seçiliyse sayfalı menü açılır.
- **Dahili 640x420 monokrom Kurulum ve Kaldırma:** `Context Actions.exe --setup` veya `--uninstall` ile 7 dil (İngilizce, Türkçe, Almanca, Fransızca, İspanyolca, Arapça RTL, Farsça RTL), atomik yükseltme geri alımı, klasör seçimi, Başlat Menüsü/Masaüstü kısayolları ve Windows Uygulamalar ve Özellikler kaydı sunan saf Rust kurulum deneyimi.

### <img src="assets/icons/shield.svg" width="20" height="20" align="absmiddle" alt="" /> Yerel Gizlilik ve Parola Alanı Koruması
- **Arka plan ağ trafiği yok:** Analitik, hata raporu gönderimi, güncelleme yoklaması veya gizli bağlantı yapılmaz.
- **Parola alanı sınırı:** UI Automation parola alanı bildirdiğinde otomatik açılma engellenir; `Ctrl+Alt+Shift+Space` ile elle çağrıldığında parola okunmadan yalnızca Yapıştır ve Sil sunulur.
- **Doğrulanmış düzenleme:** Kes, Yapıştır ve Sil komutları gönderilmeden önce odaklı öğe ve seçim sınırları yeniden doğrulanır.
- **Açık tarayıcı aktarımı:** Ara ve Çevir işlemleri yalnızca kullanıcı tıkladığında seçili sağlayıcıyı varsayılan tarayıcıda açar.

---

## <img src="assets/icons/layers.svg" width="20" height="20" align="absmiddle" alt="" /> Teknoloji Yığını

- **Çekirdek:** Rust (Edition `2024`), `windows 0.62.2`, `windows-core 0.62.2`, `windows-numerics 0.3.1` (Direct3D 11, Direct2D, DirectWrite, `Windows.UI.Composition`, Windows UI Automation, Win32 Shell/DWM/HiDPI/Registry).
- **Yerel Metin İşleme:** `unicode-normalization 0.1.26`, `unicode-segmentation 1.13.3`, `base64 0.22.1`, `html-escape 0.2.13`.
- **Kalite ve Güvenlik:** `cargo fmt`, `cargo clippy -D warnings`, `cargo test --locked`, `cargo audit`, `cargo deny check`, CycloneDX 1.5 SBOM.

---

## <img src="assets/icons/sliders.svg" width="20" height="20" align="absmiddle" alt="" /> Kurulum ve Kullanım

### Kaynaktan Derleme ve Doğrulama

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked -- --ignored
cargo audit
cargo deny check
cargo build --locked --release
```

### Paketleme (Taşınabilir ZIP ve Microsoft Store MSIX)

```powershell
# Taşınabilir x64 arşivi + CycloneDX SBOM + SHA-256
./scripts/package-portable.ps1 -Architecture x64 -Binary target/release/context-actions.exe -Destination dist

# Microsoft Store x64 MSIX paketi + PRI dizini + SHA-256
./scripts/package-msix.ps1 -Architecture x64 -Binary target/release/context-actions.exe -Version 1.0.0.0 -Destination dist
```

- **Taşınabilir Kullanım:** `Context Actions.exe` dosyasını doğrudan çalıştırın (Ayarlar penceresi açılır ve tekil örnek kilidi tekrar açılışlarda mevcut pencereyi öne getirir; sessiz tepsi başlangıcı için `--background` kullanın). Tepsi ikonuna sol tık **Ayarlar**'ı, sağ tık hızlı menüyü açar.
- **Kurulum / Kaldırma:** `Context Actions.exe --setup` ile kurun, `Context Actions.exe --uninstall` veya Windows Ayarlar üzerinden kaldırın.

---

## <img src="assets/icons/scale.svg" width="20" height="20" align="absmiddle" alt="" /> Lisans ve Yayıncı

Bu proje **MIT Lisansı** altında sunulmaktadır (ayrıntılar için [LICENSE](LICENSE) ve [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt)).

- **Yayıncı:** Vellium Teknoloji Anonim Şirketi (`© 2026 Vellium Teknoloji Anonim Şirketi`)
- **Resmi Web Sitesi:** [https://vellium.dev](https://vellium.dev)
- **Resmi İletişim:** [contact@vellium.dev](mailto:contact@vellium.dev) &middot; [support@vellium.dev](mailto:support@vellium.dev) &middot; [privacy@vellium.dev](mailto:privacy@vellium.dev) &middot; [legal@vellium.dev](mailto:legal@vellium.dev) &middot; [security@vellium.dev](mailto:security@vellium.dev) &middot; [billing@vellium.dev](mailto:billing@vellium.dev)
- **Canlı Yasal Belgeler:** [Yasal Merkez](https://vellium.dev/tr/yasal) &middot; [Şirket Bilgileri](https://vellium.dev/tr/yasal/sirket-bilgileri) &middot; [Gizlilik Politikası](https://vellium.dev/tr/yasal/gizlilik-politikasi) &middot; [Hizmet Koşulları](https://vellium.dev/tr/yasal/hizmet-kosullari) &middot; [Destek Politikası](https://vellium.dev/tr/yasal/destek-politikasi) &middot; [Güvenlik Yaklaşımı](https://vellium.dev/tr/yasal/guvenlik-yaklasimi) &middot; [Güvenlik Açığı Bildirimi](https://vellium.dev/tr/yasal/guvenlik-acigi-bildirimi) &middot; [KVKK Aydınlatma Metni](https://vellium.dev/tr/yasal/kvkk-aydinlatma-metni)
- **Topluluk:** [GitHub](https://github.com/VelliumHQ) &middot; [LinkedIn](https://www.linkedin.com/company/vellium/) &middot; [X](https://x.com/VelliumDev) &middot; [Product Hunt](https://www.producthunt.com/@vellium) &middot; [Instagram](https://www.instagram.com/velliumdev/) &middot; [Threads](https://www.threads.com/@velliumdev) &middot; [Reddit](https://www.reddit.com/user/VelliumDev/) &middot; [Discord](https://discord.gg/ur9KBZBEdj)

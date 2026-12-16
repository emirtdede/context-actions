//! Native menus for the toolbar and notification area.
use super::{REQUESTS, Request, Selection, copy, text};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::Instant;
use windows::{
    Win32::{
        Foundation::*,
        Globalization::GetUserDefaultUILanguage,
        System::{Registry::*, Threading::GetCurrentThreadId},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

pub(super) const TRAY_EVENT: u32 = WM_APP + 4;
pub(super) const TOOL_MENU: u32 = WM_APP + 5;
pub(super) const REPLACE_FEEDBACK: u32 = WM_APP + 6;

thread_local! {
    static MENU_SOURCE: Cell<Option<HWND>> = const { Cell::new(None) };
}
pub(super) static ENABLED: AtomicBool = AtomicBool::new(true);
const DEFAULTS: u32 = 0xFF;
static PREFERENCES: AtomicU32 = AtomicU32::new(DEFAULTS);

#[derive(Clone, Copy)]
pub(super) enum Preference {
    Theme,
    Language,
    Layout,
    Content,
    Size,
    Search,
    Translation,
    Transform,
}

impl Preference {
    fn field(self) -> (u32, u32) {
        match self {
            Self::Theme => (26, 7),
            Self::Language => (10, 3),
            Self::Layout => (12, 1),
            Self::Content => (13, 3),
            Self::Size => (15, 3),
            Self::Search => (17, 3),
            Self::Translation => (19, 3),
            Self::Transform => (21, 31),
        }
    }

    pub(super) fn get(self) -> usize {
        let (shift, mask) = self.field();
        ((PREFERENCES.load(Relaxed) >> shift) & mask) as usize
    }

    fn set(self, choice: usize) {
        let (shift, mask) = self.field();
        let old = PREFERENCES.load(Relaxed);
        save_preferences((old & !(mask << shift)) | ((choice as u32 & mask) << shift));
    }
}

pub(super) fn visible(index: usize) -> bool {
    PREFERENCES.load(Relaxed) & (1 << index) != 0
}

pub(super) fn light_surface() -> bool {
    match Preference::Theme.get() {
        1 => false,
        2 => true,
        _ => {
            read_dword(
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"),
            ) == Some(1)
        }
    }
}

pub(super) fn tr() -> bool {
    // SAFETY: This reads the UI language of the current user.
    match Preference::Language.get() {
        1 => true,
        2 => false,
        _ => unsafe { GetUserDefaultUILanguage() & 0x3ff == 0x1f },
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

struct Menu(HMENU);

impl Menu {
    fn new() -> Option<Self> {
        // SAFETY: This creates an owned Win32 menu, released by Drop.
        unsafe { CreatePopupMenu().ok().map(Self) }
    }

    fn item(&self, id: usize, localized: (&str, &str), flags: MENU_ITEM_FLAGS) {
        let label = wide(if tr() { localized.0 } else { localized.1 });
        // SAFETY: Win32 copies the string synchronously.
        let _ = unsafe { AppendMenuW(self.0, MF_STRING | flags, id, PCWSTR(label.as_ptr())) };
    }

    fn submenu(&self, localized: (&str, &str), fill: impl FnOnce(&Menu)) {
        let Some(child) = Menu::new() else { return };
        fill(&child);
        let label = wide(if tr() { localized.0 } else { localized.1 });
        // SAFETY: On success the parent owns the submenu and releases it recursively.
        if unsafe { AppendMenuW(self.0, MF_POPUP, child.0.0 as usize, PCWSTR(label.as_ptr())) }
            .is_ok()
        {
            std::mem::forget(child);
        }
    }

    fn choices(
        &self,
        label: (&str, &str),
        pref: Preference,
        base: usize,
        choices: &[(&str, &str)],
    ) {
        self.submenu(label, |menu| {
            for (value, label) in choices.iter().copied().enumerate() {
                menu.item(base + value, label, checked(pref.get() == value));
            }
        });
    }

    fn choose(&self, hwnd: HWND) -> usize {
        // SAFETY: The current foreground window is used only as a dismissal reference.
        let source = unsafe { GetForegroundWindow() };
        MENU_SOURCE.with(|active| active.set(Some(source)));
        let result = self.track(hwnd);
        MENU_SOURCE.with(|active| active.set(None));
        result
    }

    fn track(&self, hwnd: HWND) -> usize {
        // SAFETY: hwnd owns the menu invocation; the menu and point remain live through the modal call.
        unsafe {
            let mut place = POINT::default();
            if GetCursorPos(&mut place).is_err() {
                return 0;
            }
            TrackPopupMenu(
                self.0,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                place.x,
                place.y,
                Some(0),
                hwnd,
                None,
            )
            .0 as usize
        }
    }
}

pub(super) fn dismiss_menu_on_click(point: POINT) {
    if !MENU_SOURCE.with(|active| active.get().is_some()) {
        return;
    }
    // SAFETY: Only a menu on this UI thread counts as an inside click. Never suppress mouse input.
    unsafe {
        let hit = WindowFromPoint(point);
        let mut class = [0_u16; 16];
        let len = GetClassNameW(hit, &mut class);
        let inside = len == 6
            && class[..6] == [35, 51, 50, 55, 54, 56]
            && GetWindowThreadProcessId(hit, None) == GetCurrentThreadId();
        if !inside {
            let _ = EndMenu();
        }
    }
}

pub(super) fn dismiss_menu_on_activation(foreground: HWND) {
    // A native menu window can receive focus without switching to another app.
    if MENU_SOURCE.with(|active| active.get().is_some_and(|source| source != foreground))
        && unsafe { GetWindowThreadProcessId(foreground, None) != GetCurrentThreadId() }
    {
        // SAFETY: The WinEvent callback runs on the thread that owns the menu.
        unsafe {
            let _ = EndMenu();
        }
    }
}

pub(super) fn replacement_feedback(hwnd: HWND, copied: bool) {
    let message = match (tr(), copied) {
        (true, true) => w!("Dönüştürülen metin panoya kopyalandı. Ctrl+V ile yapıştırabilirsin."),
        (false, true) => w!("The converted text was copied. Press Ctrl+V to paste it."),
        (true, false) => w!("Metin değiştirilemedi ve sonuç panoya kopyalanamadı."),
        (false, false) => w!("The text could not be replaced or copied."),
    };
    // SAFETY: The strings are static and this function runs on the application's UI thread.
    unsafe {
        MessageBoxW(
            Some(hwnd),
            message,
            w!("Context Actions"),
            MB_OK | MB_ICONINFORMATION,
        )
    };
}

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: This object owns the native menu.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

pub(super) fn notify_icon(hwnd: HWND, add: bool) {
    // SAFETY: The structure and shared system icon remain valid throughout Shell_NotifyIconW.
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY_EVENT,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            ..Default::default()
        };
        for (target, unit) in data.szTip.iter_mut().zip("Context Actions".encode_utf16()) {
            *target = unit;
        }
        let _ = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &data);
    }
}

pub(super) fn tray_menu(hwnd: HWND) {
    let Some(menu) = Menu::new() else { return };
    let enabled = ENABLED.load(Relaxed);
    menu.item(
        1,
        if enabled {
            ("Duraklat", "Pause")
        } else {
            ("Devam et", "Resume")
        },
        MF_ENABLED,
    );
    let startup = has_startup_entry();
    menu.item(
        4,
        ("Windows ile başlat", "Start with Windows"),
        if startup { MF_CHECKED } else { MF_ENABLED },
    );
    menu.choices(
        ("Tema", "Theme"),
        Preference::Theme,
        10,
        &[
            ("Windows Cam", "Windows Glass"),
            ("Siyah", "Black"),
            ("Beyaz", "White"),
            ("Mica", "Mica"),
            ("Acrylic", "Acrylic"),
        ],
    );
    menu.choices(
        ("Dil", "Language"),
        Preference::Language,
        20,
        &[
            ("Sistem", "System"),
            ("Türkçe", "Turkish"),
            ("İngilizce", "English"),
        ],
    );
    menu.choices(
        ("Düzen", "Layout"),
        Preference::Layout,
        30,
        &[("Yatay", "Horizontal"), ("Yuvarlak", "Radial")],
    );
    menu.choices(
        ("Düğme içeriği", "Button content"),
        Preference::Content,
        40,
        &[
            ("İkon ve yazı", "Icon and label"),
            ("Yalnızca ikon", "Icon only"),
            ("Yalnızca yazı", "Label only"),
        ],
    );
    menu.choices(
        ("Boyut", "Size"),
        Preference::Size,
        50,
        &[
            ("Normal", "Normal"),
            ("Küçük", "Small"),
            ("Büyük", "Large"),
            ("Çok büyük", "Extra large"),
        ],
    );
    menu.choices(
        ("Arama motoru", "Search engine"),
        Preference::Search,
        60,
        &[
            ("Google", "Google"),
            ("Bing", "Bing"),
            ("DuckDuckGo", "DuckDuckGo"),
            ("Her seferinde sor", "Ask every time"),
        ],
    );
    menu.choices(
        ("Çeviri servisi ve dil", "Translation service and language"),
        Preference::Translation,
        70,
        &[
            ("Google Çeviri → Türkçe", "Google Translate → Turkish"),
            ("Google Çeviri → İngilizce", "Google Translate → English"),
            ("DeepL → Türkçe", "DeepL → Turkish"),
            ("DeepL → İngilizce", "DeepL → English"),
        ],
    );
    menu.submenu(("Görünen işlemler", "Visible actions"), |child| {
        for (index, action) in super::toolbar::ACTIONS.into_iter().enumerate() {
            child.item(
                100 + index,
                (action.label(true, false), action.label(false, false)),
                checked(visible(index)),
            );
        }
    });
    menu.submenu(("Dönüştür düğmesi", "Transform button"), |child| {
        child.item(
            200,
            ("Menüyü aç", "Open menu"),
            checked(Preference::Transform.get() == 0),
        );
        for (index, (_, turkish, english)) in text::TRANSFORMS.iter().enumerate() {
            child.item(
                201 + index,
                (turkish, english),
                checked(Preference::Transform.get() == index + 1),
            );
        }
    });
    menu.item(5, ("Varsayılanlara dön", "Restore defaults"), MF_ENABLED);
    menu.item(2, ("Hakkında", "About"), MF_ENABLED);
    menu.item(3, ("Çıkış", "Exit"), MF_ENABLED);
    match menu.choose(hwnd) {
        1 => ENABLED.store(!enabled, Relaxed),
        2 => {
            let text = if tr() {
                w!("Context Actions 1.0.0\nVellium Teknoloji A.Ş.\nYerel metin araçları")
            } else {
                w!("Context Actions 1.0.0\nVellium Teknoloji A.Ş.\nLocal text tools")
            };
            // SAFETY: Dialog strings are static and the callback owns the window.
            unsafe { MessageBoxW(Some(hwnd), text, w!("Context Actions"), MB_OK) };
        }
        3 => {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        4 => toggle_startup(hwnd, startup),
        5 => {
            save_preferences(DEFAULTS);
            ENABLED.store(true, Relaxed);
            if startup {
                toggle_startup(hwnd, true);
            }
        }
        value @ 10..=14 => Preference::Theme.set(value - 10),
        value @ 20..=22 => Preference::Language.set(value - 20),
        value @ 30..=31 => Preference::Layout.set(value - 30),
        value @ 40..=42 => Preference::Content.set(value - 40),
        value @ 50..=53 => Preference::Size.set(value - 50),
        value @ 60..=63 => Preference::Search.set(value - 60),
        value @ 70..=73 => Preference::Translation.set(value - 70),
        value @ 100..=107 => save_preferences(PREFERENCES.load(Relaxed) ^ (1 << (value - 100))),
        value @ 200..=227 => Preference::Transform.set(value - 200),
        _ => {}
    }
}

const SETTINGS_KEY: PCWSTR = w!(r"Software\Vellium\Context Actions Native");
const STARTUP_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const STARTUP_NAME: PCWSTR = w!("Context Actions Native");

fn checked(value: bool) -> MENU_ITEM_FLAGS {
    if value { MF_CHECKED } else { MF_ENABLED }
}

pub(super) fn load_settings() {
    if let Some(value) = read_dword(SETTINGS_KEY, w!("Preferences")) {
        PREFERENCES.store(migrate_preferences(value), Relaxed);
    } else if let Some(value @ 0..=2) = read_dword(SETTINGS_KEY, w!("Theme")) {
        PREFERENCES.store(migrate_preferences(DEFAULTS | (value << 8)), Relaxed);
    }
}

fn migrate_preferences(value: u32) -> u32 {
    const OLD_THEME: u32 = 3 << 8;
    const THEME: u32 = 7 << 26;
    let legacy = (value & OLD_THEME) >> 8;
    let current = (value & THEME) >> 26;
    let theme = match (current, legacy) {
        (0, 1..=2) => legacy,
        (1..=4, _) => current,
        _ => 0,
    };
    (value & !(OLD_THEME | THEME)) | (theme << 26)
}

fn read_dword(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0_u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: Registry output is confined to one correctly sized DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut bytes),
        )
    };
    (status == ERROR_SUCCESS && bytes == size_of::<u32>() as u32).then_some(value)
}

fn save_preferences(value: u32) {
    // SAFETY: Only this application's settings value is written after a menu choice.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            SETTINGS_KEY,
            w!("Preferences"),
            REG_DWORD.0,
            Some((&value as *const u32).cast()),
            size_of::<u32>() as u32,
        )
    };
    if status == ERROR_SUCCESS {
        PREFERENCES.store(value, Relaxed);
    } else {
        let message = if tr() {
            w!("Tercih kaydedilemedi.")
        } else {
            w!("The preference could not be saved.")
        };
        // SAFETY: Both strings are static.
        unsafe { MessageBoxW(None, message, w!("Context Actions"), MB_OK | MB_ICONWARNING) };
    }
}

fn has_startup_entry() -> bool {
    let mut bytes = 0;
    // SAFETY: Only the size of this app's startup value is queried.
    (unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            STARTUP_KEY,
            STARTUP_NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    }) == ERROR_SUCCESS
}

fn toggle_startup(hwnd: HWND, enabled: bool) {
    use std::os::windows::ffi::OsStrExt;
    // SAFETY: Only this application's per-user value is touched, on a menu click.
    let success = unsafe {
        if enabled {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, STARTUP_KEY, STARTUP_NAME) == ERROR_SUCCESS
        } else if let Ok(exe) = std::env::current_exe() {
            let path: Vec<_> = [u16::from(b'"')]
                .into_iter()
                .chain(exe.as_os_str().encode_wide())
                .chain([u16::from(b'"'), 0])
                .collect();
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                STARTUP_KEY,
                STARTUP_NAME,
                REG_SZ.0,
                Some(path.as_ptr().cast()),
                (path.len() * size_of::<u16>()) as u32,
            ) == ERROR_SUCCESS
        } else {
            false
        }
    };
    if !success {
        let detail = if tr() {
            w!("Windows başlangıç tercihi kaydedilemedi.")
        } else {
            w!("Could not update the Windows startup preference.")
        };
        // SAFETY: Strings are static and hwnd belongs to this menu.
        unsafe {
            MessageBoxW(
                Some(hwnd),
                detail,
                w!("Context Actions"),
                MB_OK | MB_ICONWARNING,
            )
        };
    }
}

pub(super) fn toolbar_menu(hwnd: HWND, kind: usize, selection: Selection) {
    let Some(menu) = Menu::new() else { return };
    let Ok(text) = String::from_utf16(&selection.text) else {
        return;
    };
    match kind {
        1 => {
            let engine = Preference::Search.get();
            let id = if engine == 3 {
                for (id, title) in [(1, "Google"), (2, "Bing"), (3, "DuckDuckGo")] {
                    menu.item(id, (title, title), MF_ENABLED);
                }
                menu.choose(hwnd)
            } else {
                engine + 1
            };
            if let Some(url) = text::browser_url(id, &text) {
                open_browser(hwnd, &url);
            }
        }
        2 => {
            if let Some(url) = text::browser_url(11 + Preference::Translation.get(), &text) {
                open_browser(hwnd, &url);
            }
        }
        3 => {
            menu.item(
                0,
                if selection.editable {
                    ("Dönüştür ve yerleştir / kopyala", "Replace or copy result")
                } else {
                    ("Sonucu kopyala", "Copy result")
                },
                MF_DISABLED | MF_GRAYED,
            );
            for (index, (_, turkish, english)) in text::TRANSFORMS.iter().enumerate() {
                menu.item(index + 1, (turkish, english), MF_ENABLED);
            }
            let assigned = Preference::Transform.get();
            let choice = if assigned == 0 {
                menu.choose(hwnd)
            } else {
                assigned
            };
            if let Some(&(operation, _, _)) =
                choice.checked_sub(1).and_then(|i| text::TRANSFORMS.get(i))
                && let Some(result) = text::transform(operation, &text, tr())
                && !result.contains('\0')
            {
                let data: Vec<_> = result.encode_utf16().collect();
                if selection.editable && result.is_empty() {
                    if let Some(requests) = REQUESTS.get() {
                        let _ = requests.try_send(Request::Edit(
                            super::Action::Delete,
                            selection,
                            Instant::now(),
                        ));
                    }
                } else if selection.editable
                    && data.len() <= 4096
                    && !result.chars().any(char::is_control)
                {
                    let received = REQUESTS.get().is_some_and(|requests| {
                        requests
                            .try_send(Request::Replace(selection, data.clone(), Instant::now()))
                            .is_ok()
                    });
                    if !received {
                        replacement_feedback(hwnd, unsafe { copy(hwnd, &data) });
                    }
                } else {
                    // SAFETY: The menu declares the copy fallback before the user chooses a transform.
                    replacement_feedback(hwnd, unsafe { copy(hwnd, &data) });
                }
            }
        }
        4 => {
            let counts = if tr() {
                format!(
                    "{} kelime · {} karakter · {} satır",
                    text.split_whitespace().count(),
                    text.chars().count(),
                    text.lines().count()
                )
            } else {
                format!(
                    "{} words · {} characters · {} lines",
                    text.split_whitespace().count(),
                    text.chars().count(),
                    text.lines().count()
                )
            };
            menu.item(0, (&counts, &counts), MF_DISABLED | MF_GRAYED);
            if visible(5) {
                menu.item(3, ("Çevir (internet)", "Translate (online)"), MF_ENABLED);
            }
            menu.item(
                2,
                ("Düz metin olarak kopyala", "Copy plain text"),
                MF_ENABLED,
            );
            if safe_link(&text).is_some() {
                menu.item(1, ("Bağlantıyı aç", "Open link"), MF_ENABLED);
            }
            match menu.choose(hwnd) {
                1 => {
                    if let Some(link) = safe_link(&text) {
                        open_browser(hwnd, link);
                    }
                }
                2 => {
                    // SAFETY: The user explicitly chose to copy the selected text.
                    let _ = unsafe { copy(hwnd, &selection.text) };
                }
                3 => {
                    if let Some(url) = text::browser_url(11 + Preference::Translation.get(), &text)
                    {
                        open_browser(hwnd, &url);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

fn safe_link(text: &str) -> Option<&str> {
    let value = text.trim();
    let rest = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()
        && host.contains('.')
        && !host.contains('@')
        && value.len() <= 2000
        && !value.contains(['\\', '"', '\''])
        && !value.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then_some(value)
}

fn open_browser(hwnd: HWND, url: &str) {
    let url = wide(url);
    // SAFETY: Only fixed HTTPS endpoints or a validated HTTP(S) URL reach the shell. No command or parameters are passed.
    let _ = unsafe {
        ShellExecuteW(
            Some(hwnd),
            w!("open"),
            PCWSTR(url.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_migration_preserves_legacy_preferences_and_defaults_to_glass() {
        let layout = 1 << 12;
        assert_eq!(migrate_preferences(DEFAULTS), DEFAULTS);
        assert_eq!(
            migrate_preferences(DEFAULTS | layout | (2 << 8)),
            DEFAULTS | layout | (2 << 26)
        );
        assert_eq!(
            migrate_preferences(DEFAULTS | (4 << 26)),
            DEFAULTS | (4 << 26)
        );
        assert_eq!(migrate_preferences(DEFAULTS | (7 << 26)), DEFAULTS);
    }

    #[test]
    fn links_accept_only_http_with_no_credentials_or_control_characters() {
        assert!(safe_link("https://example.org/path?q=test").is_some());
        assert!(safe_link("file:///C:/example.txt").is_none());
        assert!(safe_link("https://user@example.org/").is_none());
        assert!(safe_link("https://example.org/\r\ntest").is_none());
    }
}

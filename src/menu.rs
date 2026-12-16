//! Native menus for the toolbar and notification area.
use super::{REQUESTS, Request, Selection, copy, text};
use std::cell::Cell;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};
use std::time::Instant;
use windows::{
    ApplicationModel::{StartupTask, StartupTaskState},
    Win32::{
        Foundation::*,
        Globalization::GetUserDefaultUILanguage,
        Graphics::Gdi::{COLOR_WINDOW, GetSysColor},
        Storage::Packaging::Appx::GetCurrentPackageFullName,
        System::{Com::*, Registry::*},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, h, w},
};

pub(super) const TRAY_EVENT: u32 = WM_APP + 4;
pub(super) const TOOL_MENU: u32 = WM_APP + 5;
pub(super) const REPLACE_FEEDBACK: u32 = WM_APP + 6;

pub(super) static ENABLED: AtomicBool = AtomicBool::new(true);
const DEFAULTS: u32 = 0xFF;
const DISABLED_BIT: u32 = 1 << 30;
static PREFERENCES: AtomicU32 = AtomicU32::new(DEFAULTS);
pub(super) const TRANSFORM_COUNT: usize = text::TRANSFORMS.len();
const ALL_TRANSFORMS_MASK: u32 = (1_u32 << TRANSFORM_COUNT) - 1;
static TRANSFORM_MASK: AtomicU32 = AtomicU32::new(ALL_TRANSFORMS_MASK);
static TRANSFORM_ORDER: Mutex<[u8; TRANSFORM_COUNT]> = Mutex::new(default_transform_order());

const fn default_transform_order() -> [u8; TRANSFORM_COUNT] {
    let mut order = [0_u8; TRANSFORM_COUNT];
    let mut i = 0;
    while i < TRANSFORM_COUNT {
        order[i] = i as u8;
        i += 1;
    }
    order
}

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
        let bits = PREFERENCES.load(Relaxed);
        if matches!(self, Self::Size) {
            let low = (bits >> 15) & 3;
            let high = (bits >> 29) & 1;
            return ((high << 2) | low) as usize;
        }
        let (shift, mask) = self.field();
        ((bits >> shift) & mask) as usize
    }

    pub(super) fn set(self, choice: usize) -> bool {
        let old = PREFERENCES.load(Relaxed);
        if matches!(self, Self::Size) {
            let val = (choice as u32) & 7;
            let cleared = old & !((3 << 15) | (1 << 29));
            let next = cleared | ((val & 3) << 15) | (((val >> 2) & 1) << 29);
            return save_preferences(next);
        }
        let (shift, mask) = self.field();
        save_preferences((old & !(mask << shift)) | ((choice as u32 & mask) << shift))
    }
}

pub(super) fn visible(index: usize) -> bool {
    PREFERENCES.load(Relaxed) & (1 << index) != 0
}

pub(super) fn light_surface() -> bool {
    match Preference::Theme.get() {
        1 | 5 => false,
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

pub(super) fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

pub(super) fn is_enabled() -> bool {
    ENABLED.load(Relaxed)
}

pub(super) fn set_enabled(hwnd: HWND, enabled: bool) {
    let old = PREFERENCES.load(Relaxed);
    let next = if enabled {
        old & !DISABLED_BIT
    } else {
        old | DISABLED_BIT
    };
    if save_preferences(next) {
        ENABLED.store(enabled, Relaxed);
    } else {
        notify_save_failed(hwnd);
    }
    refresh_tray_icon(hwnd);
    super::settings::sync_enabled();
}

pub(super) fn notify_save_failed(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    let message = if tr() {
        "Tercih kaydedilemedi."
    } else {
        "The preference could not be saved."
    };
    show_tray_toast(hwnd, message, true);
}

pub(super) fn show_tray_toast(hwnd: HWND, body: &str, warning: bool) {
    let mut data = build_tray_data(hwnd);
    data.uFlags |= NIF_INFO;
    data.dwInfoFlags =
        NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME | if warning { NIIF_WARNING } else { NIIF_INFO };
    for (target, unit) in data
        .szInfoTitle
        .iter_mut()
        .zip("Context Actions".encode_utf16())
    {
        *target = unit;
    }
    let max_body = data.szInfo.len().saturating_sub(1);
    for (target, unit) in data
        .szInfo
        .iter_mut()
        .take(max_body)
        .zip(body.encode_utf16())
    {
        *target = unit;
    }
    // SAFETY: Non-blocking native Windows tray notification scoped to our own icon.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

pub(super) fn replacement_feedback(hwnd: HWND, copied: bool) {
    let message = match (tr(), copied) {
        (true, true) => "Dönüştürülen metin panoya kopyalandı. Ctrl+V ile yapıştırabilirsin.",
        (false, true) => "Converted text copied to clipboard. Press Ctrl+V to paste.",
        (true, false) => "Metin değiştirilemedi ve sonuç panoya kopyalanamadı.",
        (false, false) => "The text could not be replaced or copied.",
    };
    show_tray_toast(hwnd, message, !copied);
}

const TRAY_WHITE_ICO: &[u8] = include_bytes!("../assets/tray-white.ico");
const TRAY_DARK_ICO: &[u8] = include_bytes!("../assets/tray-dark.ico");
const APP_ICO: &[u8] = include_bytes!("../assets/app.ico");

thread_local! {
    static TRAY_ICON_WHITE: Cell<Option<HICON>> = const { Cell::new(None) };
    static TRAY_ICON_DARK: Cell<Option<HICON>> = const { Cell::new(None) };
    static TITLEBAR_ICON_WHITE: Cell<Option<HICON>> = const { Cell::new(None) };
    static TITLEBAR_ICON_DARK: Cell<Option<HICON>> = const { Cell::new(None) };
    static APP_ICON: Cell<Option<HICON>> = const { Cell::new(None) };
    static APP_ICON_SMALL: Cell<Option<HICON>> = const { Cell::new(None) };
}

enum MsixStartupOp {
    Refresh {
        notify_hwnd: isize,
        notify_msg: u32,
    },
    Set {
        notify_hwnd: isize,
        notify_msg: u32,
        enable: bool,
    },
}

struct MsixStartupQueue {
    running: bool,
    pending: Option<MsixStartupOp>,
}

static MSIX_PACKAGED: OnceLock<bool> = OnceLock::new();
static MSIX_STARTUP_ENABLED: AtomicBool = AtomicBool::new(false);
static MSIX_STARTUP_QUEUE: Mutex<MsixStartupQueue> = Mutex::new(MsixStartupQueue {
    running: false,
    pending: None,
});

pub(super) fn is_msix_packaged() -> bool {
    *MSIX_PACKAGED.get_or_init(|| {
        let mut length = 0_u32;
        // SAFETY: Querying required length with NULL buffer is the canonical Windows API
        // check for MSIX/AppX package identity (returns APPMODEL_ERROR_NO_PACKAGE when unpackaged).
        let err = unsafe { GetCurrentPackageFullName(&mut length, None) };
        err == ERROR_INSUFFICIENT_BUFFER || err == ERROR_SUCCESS
    })
}

fn high_contrast_light_surface() -> Option<bool> {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: Standard read-only High Contrast & system window color check.
    unsafe {
        if SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&mut hc as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
        {
            let bg = GetSysColor(COLOR_WINDOW);
            let r = bg & 0xFF;
            let g = (bg >> 8) & 0xFF;
            let b = (bg >> 16) & 0xFF;
            return Some((r * 299 + g * 587 + b * 114) / 1000 > 128);
        }
    }
    None
}

fn high_contrast_light_caption() -> bool {
    high_contrast_light_surface().unwrap_or(false)
}

fn light_taskbar() -> bool {
    if let Some(hc_light) = high_contrast_light_surface() {
        return hc_light;
    }
    read_dword(
        w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        w!("SystemUsesLightTheme"),
    ) == Some(1)
}

fn select_ico_frame(ico: &[u8], target: i32) -> Option<&[u8]> {
    if ico.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if count == 0 || ico.len() < 6 + count * 16 {
        return None;
    }
    let target = target.max(1);
    let mut best_ge: Option<(i32, &[u8])> = None;
    let mut largest: Option<(i32, &[u8])> = None;
    for index in 0..count {
        let entry = &ico[6 + index * 16..6 + (index + 1) * 16];
        let dim = match entry[0] {
            0 => 256,
            v => i32::from(v),
        };
        let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let end = offset.checked_add(size)?;
        if size == 0 || end > ico.len() {
            continue;
        }
        let frame = &ico[offset..end];
        if dim >= target && best_ge.is_none_or(|(best, _)| dim < best) {
            best_ge = Some((dim, frame));
        }
        if largest.is_none_or(|(best, _)| dim > best) {
            largest = Some((dim, frame));
        }
    }
    best_ge.or(largest).map(|(_, frame)| frame)
}

fn load_ico_frame(ico: &[u8], width: i32, height: i32) -> Option<HICON> {
    let frame = select_ico_frame(ico, width.max(height))?;
    // SAFETY: The embedded ICO frame slice lives for the entire call to CreateIconFromResourceEx.
    unsafe { CreateIconFromResourceEx(frame, true, 0x0003_0000, width, height, LR_DEFAULTCOLOR) }
        .ok()
}

pub(super) fn tray_icon() -> Option<HICON> {
    let light = light_taskbar();
    let slot_ref = if light {
        &TRAY_ICON_DARK
    } else {
        &TRAY_ICON_WHITE
    };
    slot_ref.with(|slot| {
        if let Some(icon) = slot.get() {
            return Some(icon);
        }
        // SAFETY: Read standard small icon dimensions for the current DPI.
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
        let ico = if light { TRAY_DARK_ICO } else { TRAY_WHITE_ICO };
        let icon = load_ico_frame(ico, w, h)?;
        slot.set(Some(icon));
        Some(icon)
    })
}

pub(super) fn titlebar_icon() -> Option<HICON> {
    let light_hc = high_contrast_light_caption();
    let slot_ref = if light_hc {
        &TITLEBAR_ICON_DARK
    } else {
        &TITLEBAR_ICON_WHITE
    };
    slot_ref.with(|slot| {
        if let Some(icon) = slot.get() {
            return Some(icon);
        }
        // SAFETY: Read standard small icon dimensions for the window caption bar.
        // Light and dark variants stay alive until process shutdown so live windows/classes never hold a destroyed HICON.
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
        let ico = if light_hc {
            TRAY_DARK_ICO
        } else {
            TRAY_WHITE_ICO
        };
        let icon = load_ico_frame(ico, w, h)?;
        slot.set(Some(icon));
        Some(icon)
    })
}

pub(super) fn app_icon_small() -> Option<HICON> {
    APP_ICON_SMALL.with(|slot| {
        if let Some(icon) = slot.get() {
            return Some(icon);
        }
        // SAFETY: Read standard small icon dimensions for Task Manager and Shell views.
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
        let icon = load_ico_frame(APP_ICO, w, h)?;
        slot.set(Some(icon));
        Some(icon)
    })
}

pub(super) fn app_icon_large() -> Option<HICON> {
    APP_ICON.with(|slot| {
        if let Some(icon) = slot.get() {
            return Some(icon);
        }
        // SAFETY: Read standard large icon dimensions for taskbar and Alt+Tab.
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON)) };
        let icon = load_ico_frame(APP_ICO, w, h)?;
        slot.set(Some(icon));
        Some(icon)
    })
}

pub(super) fn release_icon() {
    for slot_ref in [
        &TRAY_ICON_WHITE,
        &TRAY_ICON_DARK,
        &TITLEBAR_ICON_WHITE,
        &TITLEBAR_ICON_DARK,
        &APP_ICON,
        &APP_ICON_SMALL,
    ] {
        if let Some(icon) = slot_ref.with(Cell::take) {
            // SAFETY: All windows and the shell icon have been removed before shutdown cleanup.
            let _ = unsafe { DestroyIcon(icon) };
        }
    }
}

fn build_tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY_EVENT,
        hIcon: tray_icon().unwrap_or_default(),
        ..Default::default()
    };
    let tip = if is_enabled() {
        "Context Actions"
    } else if tr() {
        "Context Actions (Duraklatıldı)"
    } else {
        "Context Actions (Paused)"
    };
    let max_tip = data.szTip.len().saturating_sub(1);
    for (target, unit) in data.szTip.iter_mut().take(max_tip).zip(tip.encode_utf16()) {
        *target = unit;
    }
    data
}

pub(super) fn show_tray_menu(hwnd: HWND) {
    const CMD_SETTINGS: usize = 1;
    const CMD_TOGGLE: usize = 2;
    const CMD_ABOUT: usize = 3;
    const CMD_EXIT: usize = 4;

    let turkish = tr();
    let settings_lbl = wide(if turkish { "Ayarlar" } else { "Settings" });
    let enabled_lbl = wide(if turkish { "Etkin" } else { "Enabled" });
    let about_lbl = wide(if turkish { "Hakkında" } else { "About" });
    let exit_lbl = wide(if turkish { "Çıkış" } else { "Exit" });

    // SAFETY: Creates a temporary Win32 popup menu for our notification icon and destroys it immediately.
    let command = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            let _ = super::settings::open(hwnd);
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, PCWSTR(settings_lbl.as_ptr()));
        let check_flag = if is_enabled() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(menu, check_flag, CMD_TOGGLE, PCWSTR(enabled_lbl.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_ABOUT, PCWSTR(about_lbl.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, PCWSTR(exit_lbl.as_ptr()));
        let _ = SetMenuDefaultItem(menu, CMD_SETTINGS as u32, 0);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let selected = TrackPopupMenuEx(
            menu,
            (TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        selected.0 as usize
    };

    match command {
        CMD_SETTINGS => {
            let _ = super::settings::open(hwnd);
        }
        CMD_TOGGLE => {
            set_enabled(hwnd, !is_enabled());
        }
        CMD_ABOUT => {
            super::about::open(hwnd);
        }
        CMD_EXIT => {
            // SAFETY: Posts WM_CLOSE to our own toolbar window for graceful shutdown.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        _ => {}
    }
}

pub(super) fn notify_icon(hwnd: HWND, add: bool) {
    let data = build_tray_data(hwnd);
    // SAFETY: The structure and owned icon remain valid throughout Shell_NotifyIconW.
    unsafe {
        let _ = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &data);
    }
}

pub(super) fn refresh_tray_icon(hwnd: HWND) {
    let data = build_tray_data(hwnd);
    // SAFETY: Updates only this process's tray icon when the Windows taskbar theme changes.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

pub(super) fn hotkey_conflict_notice(hwnd: HWND) {
    let message = if tr() {
        "Ctrl+Alt+Shift+Space kısayolu başka bir uygulama tarafından kullanılıyor."
    } else {
        "The Ctrl+Alt+Shift+Space shortcut is already used by another app."
    };
    show_tray_toast(hwnd, message, true);
}

pub(super) fn restore_defaults(hwnd: HWND, notify_hwnd: HWND, notify_msg: u32) {
    let mut ok = save_preferences(DEFAULTS);
    if ok {
        ENABLED.store(true, Relaxed);
    }
    // DEFAULTS already stores legacy Preference::Transform = 0, so skip the redundant registry write.
    ok &= save_transform_mask_inner(ALL_TRANSFORMS_MASK, false);
    ok &= save_transform_order(default_transform_order());
    if !ok {
        notify_save_failed(hwnd);
    }
    refresh_tray_icon(hwnd);
    if is_msix_packaged() {
        enqueue_msix_startup(MsixStartupOp::Set {
            notify_hwnd: notify_hwnd.0 as isize,
            notify_msg,
            enable: false,
        });
    } else if has_startup_entry() {
        toggle_startup(hwnd, true);
    }
}

pub(super) fn toggle_visibility(hwnd: HWND, index: usize) -> bool {
    let current = PREFERENCES.load(Relaxed);
    let bit = 1_u32 << index;
    let next = current ^ bit;
    if (next & 0xFF) == 0 {
        return false;
    }
    if save_preferences(next) {
        true
    } else {
        notify_save_failed(hwnd);
        false
    }
}

pub(super) fn transform_order() -> [u8; TRANSFORM_COUNT] {
    TRANSFORM_ORDER
        .lock()
        .map(|order| *order)
        .unwrap_or_else(|_| default_transform_order())
}

pub(super) fn transform_selected(transform_index: usize) -> bool {
    transform_index < TRANSFORM_COUNT
        && (TRANSFORM_MASK.load(Relaxed) & (1 << transform_index)) != 0
}

pub(super) fn selected_transforms() -> Vec<usize> {
    let mask = TRANSFORM_MASK.load(Relaxed) & ALL_TRANSFORMS_MASK;
    let order = transform_order();
    order
        .into_iter()
        .map(usize::from)
        .filter(|&idx| (mask & (1 << idx)) != 0)
        .collect()
}

pub(super) fn all_transforms_selected() -> bool {
    (TRANSFORM_MASK.load(Relaxed) & ALL_TRANSFORMS_MASK) == ALL_TRANSFORMS_MASK
}

pub(super) fn is_default_transform_order() -> bool {
    transform_order() == default_transform_order()
}

pub(super) fn toggle_transform(transform_index: usize) -> bool {
    if transform_index >= TRANSFORM_COUNT {
        return false;
    }
    let current = TRANSFORM_MASK.load(Relaxed) & ALL_TRANSFORMS_MASK;
    let bit = 1_u32 << transform_index;
    save_transform_mask(current ^ bit)
}

pub(super) fn move_transform(position: usize, delta: isize) -> Option<usize> {
    let target = position.checked_add_signed(delta)?;
    if position >= TRANSFORM_COUNT || target >= TRANSFORM_COUNT || position == target {
        return None;
    }
    let mut order = transform_order();
    order.swap(position, target);
    save_transform_order(order).then_some(target)
}

pub(super) fn select_all_transforms() -> bool {
    save_transform_mask(ALL_TRANSFORMS_MASK)
}

pub(super) fn clear_all_transforms() -> bool {
    save_transform_mask(0)
}

pub(super) fn reset_transform_order() -> bool {
    save_transform_order(default_transform_order())
}

fn direct_transform() -> Option<usize> {
    let selected = selected_transforms();
    (selected.len() == 1).then(|| selected[0] + 1)
}

fn validate_transform_order(raw: &[u8]) -> Option<[u8; TRANSFORM_COUNT]> {
    if raw.len() != TRANSFORM_COUNT {
        return None;
    }
    let mut seen = [false; TRANSFORM_COUNT];
    let mut order = [0_u8; TRANSFORM_COUNT];
    for (slot, &val) in order.iter_mut().zip(raw.iter()) {
        let idx = usize::from(val);
        if idx >= TRANSFORM_COUNT || seen[idx] {
            return None;
        }
        seen[idx] = true;
        *slot = val;
    }
    Some(order)
}

const SETTINGS_KEY: PCWSTR = w!(r"Software\Vellium\Context Actions Native");
const STARTUP_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const STARTUP_NAME: PCWSTR = w!("Context Actions Native");

pub(super) fn load_settings() {
    if let Some(value) = read_dword(SETTINGS_KEY, w!("Preferences")) {
        let migrated = migrate_preferences(value);
        PREFERENCES.store(migrated, Relaxed);
        ENABLED.store((migrated & DISABLED_BIT) == 0, Relaxed);
    } else if let Some(value @ 0..=2) = read_dword(SETTINGS_KEY, w!("Theme")) {
        let migrated = migrate_preferences(DEFAULTS | (value << 8));
        PREFERENCES.store(migrated, Relaxed);
        ENABLED.store(true, Relaxed);
    }
    let mask = match read_dword(SETTINGS_KEY, w!("TransformMask")) {
        Some(raw) => raw & ALL_TRANSFORMS_MASK,
        None => match Preference::Transform.get() {
            k if (1..=TRANSFORM_COUNT).contains(&k) => 1_u32 << (k - 1),
            _ => ALL_TRANSFORMS_MASK,
        },
    };
    TRANSFORM_MASK.store(mask, Relaxed);
    if let Some(order) = read_transform_order()
        && let Ok(mut slot) = TRANSFORM_ORDER.lock()
    {
        *slot = order;
    }
}

fn read_transform_order() -> Option<[u8; TRANSFORM_COUNT]> {
    let mut buf = [0_u8; TRANSFORM_COUNT];
    let mut bytes = TRANSFORM_COUNT as u32;
    // SAFETY: Registry output is bounded to TRANSFORM_COUNT bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            SETTINGS_KEY,
            w!("TransformOrder"),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    (status == ERROR_SUCCESS && bytes as usize == TRANSFORM_COUNT)
        .then(|| validate_transform_order(&buf))
        .flatten()
}

fn save_transform_mask(mask: u32) -> bool {
    save_transform_mask_inner(mask, true)
}

fn save_transform_mask_inner(mask: u32, sync_legacy_pref: bool) -> bool {
    let value = mask & ALL_TRANSFORMS_MASK;
    // SAFETY: Only this application's transform selection mask is written to HKCU.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            SETTINGS_KEY,
            w!("TransformMask"),
            REG_DWORD.0,
            Some((&value as *const u32).cast()),
            size_of::<u32>() as u32,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    TRANSFORM_MASK.store(value, Relaxed);
    if sync_legacy_pref {
        // Keep legacy single-choice preference synced when exactly one transform is active.
        let legacy = if value.count_ones() == 1 {
            value.trailing_zeros() as usize + 1
        } else {
            0
        };
        let _ = Preference::Transform.set(legacy);
    }
    true
}

fn save_transform_order(order: [u8; TRANSFORM_COUNT]) -> bool {
    // SAFETY: Only this application's transform order bytes are written to HKCU.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            SETTINGS_KEY,
            w!("TransformOrder"),
            REG_BINARY.0,
            Some(order.as_ptr().cast()),
            order.len() as u32,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    if let Ok(mut slot) = TRANSFORM_ORDER.lock() {
        *slot = order;
    }
    true
}

fn migrate_preferences(value: u32) -> u32 {
    const OLD_THEME: u32 = 3 << 8;
    const THEME: u32 = 7 << 26;
    let legacy = (value & OLD_THEME) >> 8;
    let current = (value & THEME) >> 26;
    let theme = match (current, legacy) {
        (0, 1..=2) => legacy,
        (1..=5, _) => current,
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

fn save_preferences(value: u32) -> bool {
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
        true
    } else {
        false
    }
}

fn enqueue_msix_startup(op: MsixStartupOp) {
    let should_spawn = {
        let Ok(mut q) = MSIX_STARTUP_QUEUE.lock() else {
            return;
        };
        // Never let a passive Refresh overwrite an explicit user Set request.
        let overwrite = !matches!(
            (&q.pending, &op),
            (
                Some(MsixStartupOp::Set { .. }),
                MsixStartupOp::Refresh { .. }
            )
        );
        if overwrite {
            q.pending = Some(op);
        }
        if q.running {
            false
        } else {
            q.running = true;
            true
        }
    };
    if !should_spawn {
        return;
    }
    std::thread::spawn(move || {
        // SAFETY: Dedicated MTA background thread so WinRT StartupTask never blocks WH_MOUSE_LL on the UI thread.
        let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        loop {
            let next = {
                let Ok(mut q) = MSIX_STARTUP_QUEUE.lock() else {
                    break;
                };
                match q.pending.take() {
                    Some(op) => op,
                    None => {
                        q.running = false;
                        break;
                    }
                }
            };
            match next {
                MsixStartupOp::Refresh {
                    notify_hwnd,
                    notify_msg,
                } => {
                    let state = StartupTask::GetAsync(h!("ContextActionsStartup"))
                        .ok()
                        .and_then(|op| op.join().ok())
                        .and_then(|task| task.State().ok());
                    let enabled = matches!(
                        state,
                        Some(StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy)
                    );
                    MSIX_STARTUP_ENABLED.store(enabled, Relaxed);
                    post_msix_startup_sync(notify_hwnd, notify_msg, 0);
                }
                MsixStartupOp::Set {
                    notify_hwnd,
                    notify_msg,
                    enable,
                } => {
                    let result = (|| -> Option<StartupTaskState> {
                        let task = StartupTask::GetAsync(h!("ContextActionsStartup"))
                            .ok()?
                            .join()
                            .ok()?;
                        if enable {
                            task.RequestEnableAsync().ok()?.join().ok()
                        } else {
                            let _ = task.Disable();
                            task.State().ok()
                        }
                    })();
                    let now_enabled = matches!(
                        result,
                        Some(StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy)
                    );
                    MSIX_STARTUP_ENABLED.store(now_enabled, Relaxed);
                    let open_settings_uri = match result {
                        Some(
                            StartupTaskState::DisabledByUser | StartupTaskState::DisabledByPolicy,
                        ) if enable => 1_usize,
                        None if enable => 1_usize,
                        _ => 0_usize,
                    };
                    post_msix_startup_sync(notify_hwnd, notify_msg, open_settings_uri);
                }
            }
        }
        if init {
            // SAFETY: Matches CoInitializeEx on this background thread.
            unsafe { CoUninitialize() };
        }
    });
}

fn post_msix_startup_sync(target: isize, notify_msg: u32, open_settings_uri: usize) {
    if target != 0 && notify_msg != 0 {
        // SAFETY: Posts a non-blocking refresh notification to our Settings HWND if still alive.
        unsafe {
            let hwnd = HWND(target as _);
            if IsWindow(Some(hwnd)).as_bool() {
                let _ = PostMessageW(Some(hwnd), notify_msg, WPARAM(open_settings_uri), LPARAM(0));
            }
        }
    }
}

pub(super) fn refresh_msix_startup_async(notify_hwnd: HWND, notify_msg: u32) {
    if !is_msix_packaged() {
        return;
    }
    enqueue_msix_startup(MsixStartupOp::Refresh {
        notify_hwnd: notify_hwnd.0 as isize,
        notify_msg,
    });
}

pub(super) fn open_windows_startup_settings(hwnd: HWND) {
    let uri = wide("ms-settings:startupapps");
    // SAFETY: Fixed Windows Settings URI for Startup Apps.
    let _ = unsafe {
        ShellExecuteW(
            Some(hwnd),
            w!("open"),
            PCWSTR(uri.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
}

pub(super) fn has_startup_entry() -> bool {
    if is_msix_packaged() {
        return MSIX_STARTUP_ENABLED.load(Relaxed);
    }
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

pub(super) fn toggle_startup_async(hwnd: HWND, notify_hwnd: HWND, notify_msg: u32, enabled: bool) {
    if is_msix_packaged() {
        enqueue_msix_startup(MsixStartupOp::Set {
            notify_hwnd: notify_hwnd.0 as isize,
            notify_msg,
            enable: !enabled,
        });
        return;
    }
    toggle_startup(hwnd, enabled);
}

pub(super) fn toggle_startup(hwnd: HWND, enabled: bool) {
    if is_msix_packaged() {
        toggle_startup_async(hwnd, HWND::default(), 0, enabled);
        return;
    }
    use std::os::windows::ffi::OsStrExt;
    // SAFETY: Only this application's per-user value is touched, on a menu click.
    let success = unsafe {
        if enabled {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, STARTUP_KEY, STARTUP_NAME) == ERROR_SUCCESS
        } else if let Ok(exe) = std::env::current_exe() {
            let path: Vec<_> = [u16::from(b'"')]
                .into_iter()
                .chain(exe.as_os_str().encode_wide())
                .chain("\" --background".encode_utf16())
                .chain([0])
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
            "Windows başlangıç tercihi kaydedilemedi."
        } else {
            "Could not update the Windows startup preference."
        };
        show_tray_toast(hwnd, detail, true);
    }
}

pub(super) fn toolbar_menu(hwnd: HWND, kind: usize, selection: Selection, selected: Option<usize>) {
    let Ok(text) = String::from_utf16(&selection.text) else {
        return;
    };
    match kind {
        1 => {
            let engine = Preference::Search.get();
            let id = selected.unwrap_or(if engine == 3 { 0 } else { engine + 1 });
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
            let choice = selected.unwrap_or_else(|| direct_transform().unwrap_or(0));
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
            match selected.unwrap_or(0) {
                1 => {
                    if let Some(link) = safe_link(&text) {
                        open_browser(hwnd, link);
                    }
                }
                2 => {
                    // SAFETY: The user explicitly chose to copy the selected text.
                    let copied = unsafe { copy(hwnd, &selection.text) };
                    let msg = match (tr(), copied) {
                        (true, true) => "Düz metin panoya kopyalandı.",
                        (false, true) => "Plain text copied to clipboard.",
                        (true, false) => "Metin panoya kopyalanamadı.",
                        (false, false) => "Could not copy text to clipboard.",
                    };
                    show_tray_toast(hwnd, msg, !copied);
                }
                3 => {
                    if let Some(url) = text::browser_url(11 + Preference::Translation.get(), &text)
                    {
                        open_browser(hwnd, &url);
                    }
                }
                6 => {
                    let engine = Preference::Search.get();
                    let id = if engine == 3 { 1 } else { engine + 1 };
                    if let Some(url) = text::browser_url(id, &text) {
                        open_browser(hwnd, &url);
                    }
                }
                7 => {
                    let _ = super::settings::open(hwnd);
                }
                _ => {}
            }
        }
        _ => {}
    }
}

pub(super) fn panel_items(
    kind: usize,
    selection: &Selection,
    radial: bool,
) -> Vec<(usize, String)> {
    if kind == 1 && Preference::Search.get() == 3 {
        return [(1, "Google"), (2, "Bing"), (3, "DuckDuckGo")]
            .into_iter()
            .map(|(id, label)| (id, label.into()))
            .collect();
    }
    if kind == 3 {
        let selected = selected_transforms();
        if selected.len() <= 1 {
            return Vec::new();
        }
        let turkish = tr();
        return selected
            .into_iter()
            .filter_map(|index| {
                let &(_, tr_label, en_label) = text::TRANSFORMS.get(index)?;
                Some((index + 1, if turkish { tr_label } else { en_label }.into()))
            })
            .collect();
    }
    if kind != 4 {
        return Vec::new();
    }
    let text = String::from_utf16_lossy(&selection.text);
    let label = |tr_text: &str, en_text: &str| {
        if tr() {
            tr_text.to_owned()
        } else {
            en_text.to_owned()
        }
    };
    let words = text.split_whitespace().count();
    let chars = text.chars().count();
    let lines = text.lines().count();
    if radial {
        let mut items = vec![(2, label("Düz metin\nkopyala", "Copy plain\ntext"))];
        if !selected_transforms().is_empty() {
            items.push((5, label("Dönüştür ›", "Transform ›")));
        }
        items.push((3, label("Çevir", "Translate")));
        items.push((6, label("Ara", "Search")));
        if safe_link(&text).is_some() {
            items.push((1, label("Bağlantıyı\naç", "Open\nlink")));
        }
        items.push((7, label("Ayarlar", "Settings")));
        let stats = if tr() {
            format!("{words} kelime\n{chars} krk · {lines} str")
        } else {
            format!("{words} words\n{chars} ch · {lines} ln")
        };
        items.push((0, stats));
        return items;
    }
    let stats = if tr() {
        format!("{words} kelime · {chars} karakter · {lines} satır")
    } else {
        format!("{words} words · {chars} characters · {lines} lines")
    };
    let mut items = vec![
        (0, stats),
        (2, label("Düz metin olarak kopyala", "Copy plain text")),
    ];
    if safe_link(&text).is_some() {
        items.push((1, label("Bağlantıyı aç", "Open link")));
    }
    if !visible(5) {
        items.push((3, label("Çevir (internet)", "Translate (online)")));
    }
    items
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

pub(super) fn open_external(hwnd: HWND, url: &str) {
    if !url.starts_with("https://") && !url.starts_with("mailto:") {
        return;
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return;
    }
    open_browser(hwnd, url);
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
    fn windows_loads_all_embedded_multi_dpi_icons() {
        assert!(tray_icon().is_some());
        assert!(titlebar_icon().is_some());
        assert!(app_icon_small().is_some());
        assert!(app_icon_large().is_some());
        for size in [16, 20, 24, 32, 48, 64] {
            for ico in [TRAY_WHITE_ICO, TRAY_DARK_ICO, APP_ICO] {
                let icon = load_ico_frame(ico, size, size);
                assert!(icon.is_some(), "failed to load icon frame for size {size}");
                // SAFETY: Owned HICON returned by CreateIconFromResourceEx.
                let _ = unsafe { DestroyIcon(icon.unwrap()) };
            }
        }
        release_icon();
    }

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
        assert_eq!(
            migrate_preferences(DEFAULTS | (5 << 26)),
            DEFAULTS | (5 << 26)
        );
        assert_eq!(migrate_preferences(DEFAULTS | (7 << 26)), DEFAULTS);
    }

    #[test]
    fn size_preference_packs_five_presets_without_disturbing_neighbors() {
        let base = DEFAULTS | (4 << 26) | (1 << 12) | (2 << 13) | (3 << 17);
        for size in 0..=4_u32 {
            let cleared = base & !((3 << 15) | (1 << 29));
            let packed = cleared | ((size & 3) << 15) | (((size >> 2) & 1) << 29);
            let decoded = (((packed >> 29) & 1) << 2) | ((packed >> 15) & 3);
            assert_eq!(decoded, size);
            assert_eq!((packed >> 26) & 7, 4);
            assert_eq!((packed >> 12) & 1, 1);
            assert_eq!((packed >> 13) & 3, 2);
            assert_eq!((packed >> 17) & 3, 3);
            assert_eq!(migrate_preferences(packed), packed);
        }
    }

    #[test]
    fn transform_order_validation_rejects_duplicates_and_out_of_range() {
        let default = default_transform_order();
        assert_eq!(validate_transform_order(&default), Some(default));
        let mut swapped = default;
        swapped.swap(0, 2);
        assert_eq!(validate_transform_order(&swapped), Some(swapped));
        let mut dup = default;
        dup[1] = 0;
        assert_eq!(validate_transform_order(&dup), None);
        assert_eq!(validate_transform_order(&default[..5]), None);
    }

    #[test]
    fn disabled_bit_and_visibility_guard_preserve_neighbors() {
        let with_disabled = DEFAULTS | (4 << 26) | (1 << 29) | DISABLED_BIT;
        assert_eq!(migrate_preferences(with_disabled), with_disabled);
        assert_ne!(with_disabled & DISABLED_BIT, 0);
        assert_eq!((with_disabled >> 26) & 7, 4);
        assert_eq!((with_disabled >> 29) & 1, 1);

        let only_copy = 1_u32 << 1;
        assert_eq!((only_copy ^ (1 << 1)) & 0xFF, 0);
    }

    #[test]
    fn links_accept_only_http_with_no_credentials_or_control_characters() {
        assert!(safe_link("https://example.org/path?q=test").is_some());
        assert!(safe_link("file:///C:/example.txt").is_none());
        assert!(safe_link("https://user@example.org/").is_none());
        assert!(safe_link("https://example.org/\r\ntest").is_none());
    }
}

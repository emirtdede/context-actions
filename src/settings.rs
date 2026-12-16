//! The notification-area icon opens one native settings window.
use super::{
    menu::{self, Preference},
    text,
    toolbar::{ACTIONS, Action, apply_backdrop, glass, icon_paths},
    transform_picker,
};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dwm::*,
            Dxgi::Common::*,
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::{
                BST_CHECKED, COMBOBOXINFO, DRAWITEMSTRUCT, GetComboBoxInfo, MARGINS,
                MEASUREITEMSTRUCT, ODS_COMBOBOXEDIT, ODS_FOCUS, ODS_SELECTED, SetWindowTheme,
                WM_MOUSELEAVE,
            },
            HiDpi::*,
            Input::KeyboardAndMouse::{
                GetFocus, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY,
                VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
            },
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

const TRANSFORM_CHANGED: u32 = WM_APP + 12;
const REBUILD_UI: u32 = WM_APP + 13;
const STARTUP_SYNC: u32 = WM_APP + 14;
const ID_ENABLED: usize = 310;
const ID_STARTUP: usize = 311;
const ID_RESTORE: usize = 312;
const ID_ABOUT: usize = 313;
const ID_EXIT: usize = 314;
const SETTINGS_STYLE: WINDOW_STYLE = WINDOW_STYLE(
    WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0,
);

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static OWNER: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static HOVERED: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static PALETTE: Cell<Option<Palette>> = const { Cell::new(None) };
    static FONT: Cell<HFONT> = const { Cell::new(HFONT(std::ptr::null_mut())) };
    static RENDERER: RefCell<Option<Renderer>> = const { RefCell::new(None) };
    static PREVIEW_BG: Cell<usize> = const { Cell::new(0) };
    static SWATCH_HOVER: Cell<Option<usize>> = const { Cell::new(None) };
}

// Win32 SS_OWNERDRAW, SS_RIGHT, and SS_NOTIFY styles for static child controls.
const WIDTH: i32 = 680;
const HEIGHT: i32 = 782;
const SECTIONS: [(i32, i32, i32, i32); 6] = [
    (16, 12, 664, 54),
    (16, 64, 334, 314),
    (346, 64, 664, 314),
    (16, 324, 664, 426),
    (16, 436, 664, 676),
    (16, 686, 664, 770),
];
const PREVIEW_STYLE: WINDOW_STYLE = WINDOW_STYLE(0x000D);
const SS_RIGHT_STYLE: WINDOW_STYLE = WINDOW_STYLE(0x0002);
const SS_NOTIFY_STYLE: WINDOW_STYLE = WINDOW_STYLE(0x0100);

#[derive(Clone, Copy)]
struct PreviewBackdrop {
    top_left: D2D1_COLOR_F,
    bottom_right: D2D1_COLOR_F,
    outline: D2D1_COLOR_F,
    light_backdrop: bool,
}

const PREVIEW_BACKDROPS: [PreviewBackdrop; 5] = [
    // 0: Windows 11 Bloom Blue
    PreviewBackdrop {
        top_left: rgba(18, 76, 188, 1.0),
        bottom_right: rgba(66, 132, 214, 1.0),
        outline: rgba(44, 56, 78, 1.0),
        light_backdrop: false,
    },
    // 1: Sunset Purple-Magenta
    PreviewBackdrop {
        top_left: rgba(82, 30, 152, 1.0),
        bottom_right: rgba(219, 39, 119, 1.0),
        outline: rgba(84, 44, 76, 1.0),
        light_backdrop: false,
    },
    // 2: Emerald Ocean Teal
    PreviewBackdrop {
        top_left: rgba(6, 95, 70, 1.0),
        bottom_right: rgba(14, 165, 233, 1.0),
        outline: rgba(36, 70, 82, 1.0),
        light_backdrop: false,
    },
    // 3: Bright Light Desktop
    PreviewBackdrop {
        top_left: rgba(218, 226, 238, 1.0),
        bottom_right: rgba(244, 247, 252, 1.0),
        outline: rgba(74, 80, 92, 1.0),
        light_backdrop: true,
    },
    // 4: Deep Night Slate
    PreviewBackdrop {
        top_left: rgba(14, 16, 24, 1.0),
        bottom_right: rgba(34, 40, 56, 1.0),
        outline: rgba(48, 52, 64, 1.0),
        light_backdrop: false,
    },
];

fn preview_backdrop(index: usize) -> PreviewBackdrop {
    PREVIEW_BACKDROPS[index.min(PREVIEW_BACKDROPS.len() - 1)]
}

fn transform_summary() -> String {
    let selected = menu::selected_transforms();
    let tr = menu::tr();
    if selected.is_empty() {
        return if tr {
            "Hiçbiri (0) · Düzenle".to_owned()
        } else {
            "None (0) · Customize".to_owned()
        };
    }
    if selected.len() == menu::TRANSFORM_COUNT {
        return if tr {
            format!("Tümü ({}) · Düzenle", menu::TRANSFORM_COUNT)
        } else {
            format!("All ({}) · Customize", menu::TRANSFORM_COUNT)
        };
    }
    let first_name = selected
        .first()
        .and_then(|&idx| text::TRANSFORMS.get(idx))
        .map_or("", |&(_, tr_s, en_s)| if tr { tr_s } else { en_s });
    if selected.len() == 1 {
        first_name.to_owned()
    } else if tr {
        format!("{} seçili · {first_name}", selected.len())
    } else {
        format!("{} selected · {first_name}", selected.len())
    }
}

// Natural ascending order in the Size dropdown mapped to backward-compatible storage IDs:
// 0 = Normal, 1 = Small, 2 = Large, 3 = Extra large, 4 = Extra small.
const SIZE_COMBO_TO_PREF: [usize; 5] = [4, 1, 0, 2, 3];

fn size_combo_to_pref(combo_index: usize) -> usize {
    SIZE_COMBO_TO_PREF.get(combo_index).copied().unwrap_or(0)
}

fn size_pref_to_combo(pref_value: usize) -> usize {
    SIZE_COMBO_TO_PREF
        .iter()
        .position(|&value| value == pref_value)
        .unwrap_or(2)
}

type Label = (&'static str, &'static str);
const FIELDS: &[(Preference, Label, &[Label])] = &[
    (
        Preference::Theme,
        ("Tema", "Theme"),
        &[
            ("Windows Cam", "Windows Glass"),
            ("AMOLED Siyah", "AMOLED Black"),
            ("Saf Beyaz", "Pure White"),
            ("Mat Cam (Mika)", "Soft Glass (Mica)"),
            ("Buzlu Cam (Akrilik)", "Frosted Glass (Acrylic)"),
            ("Koyu Gri", "Dark Gray"),
        ],
    ),
    (
        Preference::Language,
        ("Dil", "Language"),
        &[
            ("Sistem", "System"),
            ("Türkçe", "Turkish"),
            ("İngilizce", "English"),
        ],
    ),
    (
        Preference::Layout,
        ("Düzen", "Layout"),
        &[("Yatay", "Horizontal"), ("Yuvarlak", "Radial")],
    ),
    (
        Preference::Content,
        ("Düğme içeriği", "Button content"),
        &[
            ("İkon ve yazı", "Icon and label"),
            ("Yalnızca ikon", "Icon only"),
            ("Yalnızca yazı", "Label only"),
        ],
    ),
    (
        Preference::Size,
        ("Boyut", "Size"),
        &[
            ("Çok küçük", "Extra small"),
            ("Küçük", "Small"),
            ("Normal", "Normal"),
            ("Büyük", "Large"),
            ("Çok büyük", "Extra large"),
        ],
    ),
    (
        Preference::Search,
        ("Arama motoru", "Search engine"),
        &[
            ("Google", "Google"),
            ("Bing", "Bing"),
            ("DuckDuckGo", "DuckDuckGo"),
            ("Her seferinde sor", "Ask every time"),
        ],
    ),
    (
        Preference::Translation,
        ("Çeviri servisi ve dil", "Translation service and language"),
        &[
            ("Google Çeviri → Türkçe", "Google Translate → Turkish"),
            ("Google Çeviri → İngilizce", "Google Translate → English"),
            ("DeepL → Türkçe", "DeepL → Turkish"),
            ("DeepL → İngilizce", "DeepL → English"),
        ],
    ),
    (
        Preference::Transform,
        ("Dönüştür düğmesi", "Transform button"),
        &[("Menüyü aç", "Open menu")],
    ),
];

fn localized(label: Label) -> &'static str {
    if menu::tr() { label.0 } else { label.1 }
}

pub(super) fn open(owner: HWND) -> Result<()> {
    // SAFETY: All HWNDs and class resources belong to the application's UI thread.
    unsafe {
        let existing = WINDOW.with(Cell::get);
        if !existing.is_invalid() {
            let _ = ShowWindow(existing, SW_RESTORE);
            let _ = SetForegroundWindow(existing);
            return Ok(());
        }
        OWNER.with(|slot| slot.set(owner));
        let module = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("ContextActionsNativeSettings");
        let big_icon = menu::app_icon_large().unwrap_or_default();
        let small_icon = menu::titlebar_icon().unwrap_or_default();
        let definition = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: class,
            hbrBackground: HBRUSH::default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: big_icon,
            hIconSm: small_icon,
            ..Default::default()
        };
        RegisterClassExW(&definition);
        let title = menu::wide(localized((
            "Context Actions · Ayarlar",
            "Context Actions · Settings",
        )));
        let style = SETTINGS_STYLE;
        let rect = settings_rect(style);
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class,
            PCWSTR(title.as_ptr()),
            style,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(module),
            None,
        )?;
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(big_icon.0 as isize)),
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(small_icon.0 as isize)),
        );
        WINDOW.with(|slot| slot.set(hwnd));
        if let Err(error) = populate(hwnd) {
            WINDOW.with(|slot| slot.set(HWND::default()));
            let _ = DestroyWindow(hwnd);
            return Err(error);
        }
        apply_theme(hwnd);
        menu::refresh_msix_startup_async(hwnd, STARTUP_SYNC);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        Ok(())
    }
}

fn compute_settings_size(
    work_w: i32,
    work_h: i32,
    chrome_w: i32,
    chrome_h: i32,
    dpi: u32,
) -> (i32, i32, f64) {
    let avail_w = f64::from((work_w - chrome_w - 16).max(340));
    let avail_h = f64::from((work_h - chrome_h - 16).max(360));
    let scale = (f64::from(dpi.max(96)) / 96.0)
        .min(avail_w / f64::from(WIDTH))
        .min(avail_h / f64::from(HEIGHT))
        .max(0.5);
    let client_w = (f64::from(WIDTH) * scale).round() as i32;
    let client_h = (f64::from(HEIGHT) * scale).round() as i32;
    (client_w + chrome_w, client_h + chrome_h, scale)
}

unsafe fn settings_window_rect(
    monitor: HMONITOR,
    dpi: u32,
    style: WINDOW_STYLE,
    anchor: Option<POINT>,
) -> RECT {
    // SAFETY: Queries monitor work area and non-client frame metrics for our settings window.
    unsafe {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };
        let eff_dpi = dpi.max(96);
        let mut chrome = RECT::default();
        let _ = AdjustWindowRectExForDpi(&mut chrome, style, false, WS_EX_CONTROLPARENT, eff_dpi);
        let chrome_w = (chrome.right - chrome.left).max(0);
        let chrome_h = (chrome.bottom - chrome.top).max(0);
        let (width, height, _) = compute_settings_size(
            work.right - work.left,
            work.bottom - work.top,
            chrome_w,
            chrome_h,
            eff_dpi,
        );
        let (x, y) = if let Some(pt) = anchor {
            (
                pt.x.clamp(work.left, (work.right - width).max(work.left)),
                pt.y.clamp(work.top, (work.bottom - height).max(work.top)),
            )
        } else {
            (
                work.left + ((work.right - work.left - width) / 2).max(0),
                work.top + ((work.bottom - work.top - height) / 2).max(0),
            )
        };
        RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        }
    }
}

fn settings_rect(style: WINDOW_STYLE) -> RECT {
    // SAFETY: Read the work area and DPI for the monitor containing the tray click.
    unsafe {
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut dpi = 96;
        let mut vertical = 96;
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical);
        settings_window_rect(monitor, dpi, style, None)
    }
}

fn populate(hwnd: HWND) -> Result<()> {
    // SAFETY: Native controls receive valid parent handles and synchronously copied labels.
    unsafe {
        let mut bounds = RECT::default();
        GetClientRect(hwnd, &mut bounds)?;
        let scale = settings_scale(hwnd, bounds);
        let px = |value: i32| (f64::from(value) * scale).round() as i32;
        let font = CreateFontW(
            -px(13).max(8),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI Variable"),
        );
        FONT.with(|slot| slot.set(font));
        let control =
            |class, label: &str, id: usize, style: WINDOW_STYLE, rect: (i32, i32, i32, i32)| {
                let title = menu::wide(label);
                let (x, y, w, h) = rect;
                let child = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    PCWSTR(title.as_ptr()),
                    WS_CHILD | WS_VISIBLE | style,
                    px(x),
                    px(y),
                    px(w),
                    px(h),
                    Some(hwnd),
                    Some(HMENU(id as _)),
                    None,
                    None,
                )?;
                SendMessageW(
                    child,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
                let custom = if (100..107).contains(&id) {
                    Some(ControlFace::Combo)
                } else if id == 107 {
                    Some(ControlFace::Picker)
                } else if id == 301 {
                    Some(ControlFace::Swatches)
                } else if id == ID_ENABLED || id == ID_STARTUP || (200..208).contains(&id) {
                    Some(ControlFace::Check)
                } else if (ID_RESTORE..=ID_EXIT).contains(&id) {
                    Some(ControlFace::Button)
                } else if id != 300 {
                    Some(ControlFace::Label)
                } else {
                    None
                };
                if let Some(kind) = custom {
                    let _ = SetWindowSubclass(child, Some(themed_control), kind as usize, 0);
                }
                Ok::<HWND, windows::core::Error>(child)
            };
        for (id, label, bounds) in [
            (400, ("Araç çubuğu", "Toolbar"), (32, 20, 300, 26)),
            (401, ("Görünüm", "Appearance"), (32, 74, 286, 24)),
            (402, ("Davranış", "Behavior"), (362, 74, 286, 24)),
        ] {
            control(w!("STATIC"), localized(label), id, WINDOW_STYLE(0), bounds)?;
        }
        control(
            w!("STATIC"),
            localized(("Otomatik kaydedilir", "Saved automatically")),
            410,
            SS_RIGHT_STYLE,
            (428, 23, 220, 20),
        )?;
        let mut combo_height_px: Option<i32> = None;
        for (index, &(pref, label, choices)) in FIELDS.iter().enumerate() {
            let (column, row) = [
                (0, 0),
                (1, 0),
                (0, 1),
                (0, 2),
                (0, 3),
                (1, 1),
                (1, 2),
                (1, 3),
            ][index];
            let x = 32 + 330 * column;
            let y = 104 + 50 * row;
            control(
                w!("STATIC"),
                localized(label),
                500 + index,
                WINDOW_STYLE(0),
                (x, y, 286, 18),
            )?;
            if index == FIELDS.len() - 1 {
                let summary = transform_summary();
                let picker = control(
                    w!("BUTTON"),
                    &summary,
                    107,
                    WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    (x, y + 19, 286, 26),
                )?;
                if let Some(target_h) = combo_height_px {
                    let _ = SetWindowPos(
                        picker,
                        None,
                        px(x),
                        px(y + 19),
                        px(286),
                        target_h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                continue;
            }
            let list = control(
                w!("COMBOBOX"),
                "",
                100 + index,
                WS_TABSTOP
                    | WS_VSCROLL
                    | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS | CBS_OWNERDRAWFIXED) as u32),
                (x, y + 19, 286, 290),
            )?;
            if combo_height_px.is_none() {
                let mut rc = RECT::default();
                if GetWindowRect(list, &mut rc).is_ok() && rc.bottom > rc.top {
                    combo_height_px = Some(rc.bottom - rc.top);
                }
            }
            for &option in choices {
                let text = menu::wide(localized(option));
                SendMessageW(
                    list,
                    CB_ADDSTRING,
                    None,
                    Some(LPARAM(text.as_ptr() as isize)),
                );
            }
            let selected_index = if matches!(pref, Preference::Size) {
                size_pref_to_combo(pref.get())
            } else {
                pref.get()
            };
            SendMessageW(list, CB_SETCURSEL, Some(WPARAM(selected_index)), None);
        }
        control(
            w!("STATIC"),
            localized(("Görünen işlemler", "Visible actions")),
            403,
            WINDOW_STYLE(0),
            (32, 334, 300, 24),
        )?;
        let check = WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32);
        for (index, action) in ACTIONS.into_iter().enumerate() {
            let x = 32 + 157 * (index % 4) as i32;
            let y = 362 + 28 * (index / 4) as i32;
            let item = control(
                w!("BUTTON"),
                action.label(menu::tr(), false),
                200 + index,
                check,
                (x, y, 145, 24),
            )?;
            set_check(item, menu::visible(index));
        }
        control(
            w!("STATIC"),
            localized(("Önizleme", "Preview")),
            404,
            WINDOW_STYLE(0),
            (32, 446, 260, 24),
        )?;
        control(
            w!("STATIC"),
            localized(("Arka plan", "Backdrop")),
            411,
            SS_RIGHT_STYLE,
            (378, 446, 122, 24),
        )?;
        control(
            w!("STATIC"),
            "",
            301,
            SS_NOTIFY_STYLE | WS_TABSTOP,
            (508, 446, 140, 24),
        )?;
        control(w!("STATIC"), "", 300, PREVIEW_STYLE, (32, 474, 616, 188))?;
        let enabled = control(
            w!("BUTTON"),
            localized(("Etkin", "Enabled")),
            ID_ENABLED,
            check,
            (32, 696, 120, 24),
        )?;
        set_check(
            enabled,
            menu::ENABLED.load(std::sync::atomic::Ordering::Relaxed),
        );
        let startup = control(
            w!("BUTTON"),
            localized(("Windows ile başlat", "Start with Windows")),
            ID_STARTUP,
            check,
            (164, 696, 260, 24),
        )?;
        set_check(startup, menu::has_startup_entry());
        let push_style = WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32);
        control(
            w!("BUTTON"),
            localized(("Varsayılanları yükle", "Restore defaults")),
            ID_RESTORE,
            push_style,
            (32, 729, 178, 29),
        )?;
        control(
            w!("BUTTON"),
            localized(("Hakkında", "About")),
            ID_ABOUT,
            push_style,
            (434, 729, 100, 29),
        )?;
        control(
            w!("BUTTON"),
            localized(("Çıkış", "Exit app")),
            ID_EXIT,
            push_style,
            (544, 729, 104, 29),
        )?;
    }
    Ok(())
}

unsafe fn set_check(hwnd: HWND, checked: bool) {
    // SAFETY: hwnd is a native check box on the current UI thread.
    unsafe { SendMessageW(hwnd, BM_SETCHECK, Some(WPARAM(usize::from(checked))), None) };
}

fn rebuild(hwnd: HWND) {
    transform_picker::close();
    super::about::refresh_language();
    // SAFETY: Enumerate and destroy only this owned window's controls, replacing their font.
    unsafe {
        HOVERED.with(|slot| slot.set(HWND::default()));
        SWATCH_HOVER.with(|slot| slot.set(None));
        let _ = EnumChildWindows(Some(hwnd), Some(destroy_child), LPARAM(0));
        release_font();
        let title = menu::wide(localized((
            "Context Actions · Ayarlar",
            "Context Actions · Settings",
        )));
        let _ = SetWindowTextW(hwnd, PCWSTR(title.as_ptr()));
        let _ = populate(hwnd);
        apply_theme(hwnd);
    }
}

extern "system" fn destroy_child(hwnd: HWND, _: LPARAM) -> windows::core::BOOL {
    // SAFETY: EnumChildWindows supplies a child HWND of the settings window.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    true.into()
}

fn release_font() {
    let font = FONT.with(|slot| slot.replace(HFONT::default()));
    if !font.is_invalid() {
        // SAFETY: All controls have been destroyed before their owned font is released.
        let _ = unsafe { DeleteObject(font.into()) };
    }
}

pub(super) fn close() {
    let hwnd = WINDOW.with(Cell::get);
    if !hwnd.is_invalid() {
        // SAFETY: Closes only our owned settings window on the UI thread.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

pub(super) fn sync_enabled() {
    let hwnd = WINDOW.with(Cell::get);
    if !hwnd.is_invalid() {
        // SAFETY: Updates only the owned Enabled checkbox inside our live settings window.
        unsafe {
            if let Ok(check) = GetDlgItem(Some(hwnd), ID_ENABLED as i32) {
                set_check(check, menu::is_enabled());
                let _ = InvalidateRect(Some(check), None, false);
            }
        }
    }
}

pub(super) fn dispatch(message: &mut MSG) -> bool {
    let hwnd = WINDOW.with(Cell::get);
    if hwnd.is_invalid() {
        return false;
    }
    // SAFETY: The settings HWND and the message are owned by the current message loop.
    unsafe {
        if message.message == WM_KEYDOWN
            && message.wParam.0 == VK_ESCAPE.0 as usize
            && (message.hwnd == hwnd || IsChild(hwnd, message.hwnd).as_bool())
        {
            let focus = GetFocus();
            let combo_dropped =
                !focus.is_invalid() && SendMessageW(focus, CB_GETDROPPEDSTATE, None, None).0 != 0;
            if !combo_dropped {
                let _ = DestroyWindow(hwnd);
                return true;
            }
        }
        IsDialogMessageW(hwnd, message).as_bool()
    }
}

const fn rgb(red: u8, green: u8, blue: u8) -> COLORREF {
    COLORREF((red as u32) | ((green as u32) << 8) | ((blue as u32) << 16))
}

const fn rgba(red: u8, green: u8, blue: u8, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: red as f32 / 255.0,
        g: green as f32 / 255.0,
        b: blue as f32 / 255.0,
        a: alpha,
    }
}

fn from_colorref(color: COLORREF, alpha: f32) -> D2D1_COLOR_F {
    let value = color.0;
    D2D1_COLOR_F {
        r: (value & 0xFF) as f32 / 255.0,
        g: ((value >> 8) & 0xFF) as f32 / 255.0,
        b: ((value >> 16) & 0xFF) as f32 / 255.0,
        a: alpha,
    }
}

const fn d2d_rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

#[derive(Clone, Copy)]
struct Palette {
    background: D2D1_COLOR_F,
    section: D2D1_COLOR_F,
    control: D2D1_COLOR_F,
    control_hover: D2D1_COLOR_F,
    control_pressed: D2D1_COLOR_F,
    outline: D2D1_COLOR_F,
    check_outline: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    muted: D2D1_COLOR_F,
    accent: D2D1_COLOR_F,
    accent_text: D2D1_COLOR_F,
    popup_bg: D2D1_COLOR_F,
    popup_bg_ref: COLORREF,
    popup_text: D2D1_COLOR_F,
    popup_text_ref: COLORREF,
    section_ref: COLORREF,
    background_ref: COLORREF,
    high_contrast: bool,
}

#[derive(Clone, Copy)]
struct PreviewPalette {
    stage_top_left: D2D1_COLOR_F,
    stage_bottom_right: D2D1_COLOR_F,
    stage_outline: D2D1_COLOR_F,
    wedge: D2D1_COLOR_F,
    wedge_active: D2D1_COLOR_F,
    rim: D2D1_COLOR_F,
    accent_arc: D2D1_COLOR_F,
    hub: D2D1_COLOR_F,
    ink: D2D1_COLOR_F,
    active_ink: D2D1_COLOR_F,
}

fn system_palette() -> Palette {
    // SAFETY: Read system colors without modifying Windows settings.
    unsafe {
        let window_ref = COLORREF(GetSysColor(COLOR_WINDOW));
        let face_ref = COLORREF(GetSysColor(COLOR_BTNFACE));
        let text_ref = COLORREF(GetSysColor(COLOR_WINDOWTEXT));
        let accent_ref = COLORREF(GetSysColor(COLOR_HIGHLIGHT));
        let accent_text_ref = COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT));
        let window = from_colorref(window_ref, 1.0);
        let face = from_colorref(face_ref, 1.0);
        let text = from_colorref(text_ref, 1.0);
        let accent = from_colorref(accent_ref, 1.0);
        let accent_text = from_colorref(accent_text_ref, 1.0);
        Palette {
            background: window,
            section: window,
            control: face,
            control_hover: accent,
            control_pressed: accent,
            outline: text,
            check_outline: text,
            text,
            muted: text,
            accent,
            accent_text,
            popup_bg: window,
            popup_bg_ref: window_ref,
            popup_text: text,
            popup_text_ref: text_ref,
            section_ref: window_ref,
            background_ref: window_ref,
            high_contrast: true,
        }
    }
}

fn amoled_palette() -> Palette {
    // SAFETY: Read Windows accent colors without modifying system state.
    let (accent_ref, accent_text_ref) = unsafe {
        (
            COLORREF(GetSysColor(COLOR_HIGHLIGHT)),
            COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)),
        )
    };
    let bg_ref = rgb(0, 0, 0);
    let section_ref = rgb(10, 10, 13);
    let popup_bg_ref = rgb(16, 16, 20);
    let text_ref = rgb(245, 245, 247);
    Palette {
        background: rgba(0, 0, 0, 1.0),
        section: rgba(10, 10, 13, 1.0),
        control: rgba(20, 20, 24, 1.0),
        control_hover: rgba(30, 30, 36, 1.0),
        control_pressed: rgba(14, 14, 18, 1.0),
        outline: rgba(34, 34, 42, 1.0),
        check_outline: rgba(126, 126, 138, 1.0),
        text: rgba(245, 245, 247, 1.0),
        muted: rgba(148, 148, 160, 1.0),
        accent: from_colorref(accent_ref, 1.0),
        accent_text: from_colorref(accent_text_ref, 1.0),
        popup_bg: rgba(16, 16, 20, 1.0),
        popup_bg_ref,
        popup_text: rgba(245, 245, 247, 1.0),
        popup_text_ref: text_ref,
        section_ref,
        background_ref: bg_ref,
        high_contrast: false,
    }
}

fn preview_palette(
    theme: usize,
    light: bool,
    transparent: bool,
    colors: Palette,
    backdrop_index: usize,
) -> PreviewPalette {
    if colors.high_contrast {
        return PreviewPalette {
            stage_top_left: colors.control,
            stage_bottom_right: colors.control,
            stage_outline: colors.outline,
            wedge: colors.background,
            wedge_active: colors.accent,
            rim: colors.text,
            accent_arc: colors.accent,
            hub: colors.background,
            ink: colors.text,
            active_ink: colors.accent_text,
        };
    }
    let stage = preview_backdrop(backdrop_index);
    let glass_light = light || stage.light_backdrop;
    match (theme, transparent) {
        // Windows Cam: pure luminous clear frosted glass.
        (0, true) => {
            if glass_light {
                PreviewPalette {
                    stage_top_left: stage.top_left,
                    stage_bottom_right: stage.bottom_right,
                    stage_outline: stage.outline,
                    wedge: rgba(255, 255, 255, 0.56),
                    wedge_active: rgba(255, 255, 255, 0.82),
                    rim: rgba(148, 163, 184, 0.88),
                    accent_arc: rgba(0, 103, 192, 1.0),
                    hub: rgba(255, 255, 255, 0.68),
                    ink: rgba(18, 22, 30, 1.0),
                    active_ink: rgba(12, 16, 24, 1.0),
                }
            } else {
                PreviewPalette {
                    stage_top_left: stage.top_left,
                    stage_bottom_right: stage.bottom_right,
                    stage_outline: stage.outline,
                    wedge: rgba(255, 255, 255, 0.16),
                    wedge_active: rgba(56, 178, 255, 0.36),
                    rim: rgba(255, 255, 255, 0.40),
                    accent_arc: rgba(112, 214, 255, 1.0),
                    hub: rgba(255, 255, 255, 0.14),
                    ink: rgba(255, 255, 255, 1.0),
                    active_ink: rgba(255, 255, 255, 1.0),
                }
            }
        }
        // Acrylic: satin frosted translucent acrylic glass.
        (4, true) => {
            if glass_light {
                PreviewPalette {
                    stage_top_left: stage.top_left,
                    stage_bottom_right: stage.bottom_right,
                    stage_outline: stage.outline,
                    wedge: rgba(255, 255, 255, 0.68),
                    wedge_active: rgba(232, 244, 255, 0.90),
                    rim: rgba(142, 158, 180, 0.90),
                    accent_arc: rgba(0, 103, 192, 1.0),
                    hub: rgba(255, 255, 255, 0.78),
                    ink: rgba(16, 20, 28, 1.0),
                    active_ink: rgba(10, 14, 22, 1.0),
                }
            } else {
                PreviewPalette {
                    stage_top_left: stage.top_left,
                    stage_bottom_right: stage.bottom_right,
                    stage_outline: stage.outline,
                    wedge: rgba(255, 255, 255, 0.23),
                    wedge_active: rgba(68, 184, 255, 0.42),
                    rim: rgba(255, 255, 255, 0.46),
                    accent_arc: rgba(118, 218, 255, 1.0),
                    hub: rgba(255, 255, 255, 0.20),
                    ink: rgba(255, 255, 255, 1.0),
                    active_ink: rgba(255, 255, 255, 1.0),
                }
            }
        }
        // Mica: soft silky desktop-tinted ambient glass.
        (3, true) => {
            if glass_light {
                PreviewPalette {
                    stage_top_left: stage.top_left,
                    stage_bottom_right: stage.bottom_right,
                    stage_outline: stage.outline,
                    wedge: rgba(248, 250, 255, 0.74),
                    wedge_active: rgba(226, 240, 255, 0.92),
                    rim: rgba(168, 178, 194, 0.92),
                    accent_arc: rgba(0, 103, 192, 1.0),
                    hub: rgba(250, 252, 255, 0.84),
                    ink: rgba(20, 24, 32, 1.0),
                    active_ink: rgba(14, 18, 26, 1.0),
                }
            } else {
                PreviewPalette {
                    stage_top_left: stage.top_left,
                    stage_bottom_right: stage.bottom_right,
                    stage_outline: stage.outline,
                    wedge: rgba(242, 246, 255, 0.13),
                    wedge_active: rgba(68, 156, 244, 0.30),
                    rim: rgba(255, 255, 255, 0.28),
                    accent_arc: rgba(96, 205, 255, 1.0),
                    hub: rgba(242, 246, 255, 0.11),
                    ink: rgba(246, 248, 252, 1.0),
                    active_ink: rgba(255, 255, 255, 1.0),
                }
            }
        }
        // Pure White theme preview.
        (2, _) | (0 | 3 | 4, false) if light => PreviewPalette {
            stage_top_left: stage.top_left,
            stage_bottom_right: stage.bottom_right,
            stage_outline: stage.outline,
            wedge: rgba(255, 255, 255, 1.0),
            wedge_active: rgba(228, 241, 255, 1.0),
            rim: rgba(196, 204, 216, 1.0),
            accent_arc: rgba(0, 103, 192, 1.0),
            hub: rgba(245, 247, 250, 1.0),
            ink: rgba(20, 22, 26, 1.0),
            active_ink: rgba(12, 16, 24, 1.0),
        },
        // Gray theme preview (#1C1C1C).
        (5, _) => PreviewPalette {
            stage_top_left: stage.top_left,
            stage_bottom_right: stage.bottom_right,
            stage_outline: stage.outline,
            wedge: rgba(36, 36, 36, 1.0),
            wedge_active: rgba(44, 72, 108, 1.0),
            rim: rgba(84, 84, 92, 1.0),
            accent_arc: rgba(76, 194, 255, 1.0),
            hub: rgba(28, 28, 28, 1.0),
            ink: rgba(245, 245, 247, 1.0),
            active_ink: rgba(255, 255, 255, 1.0),
        },
        // Pure Black (AMOLED) theme preview (#000000).
        _ => PreviewPalette {
            stage_top_left: stage.top_left,
            stage_bottom_right: stage.bottom_right,
            stage_outline: stage.outline,
            wedge: rgba(0, 0, 0, 1.0),
            wedge_active: rgba(20, 48, 82, 1.0),
            rim: rgba(66, 66, 76, 1.0),
            accent_arc: rgba(76, 194, 255, 1.0),
            hub: rgba(8, 8, 10, 1.0),
            ink: rgba(245, 245, 247, 1.0),
            active_ink: rgba(255, 255, 255, 1.0),
        },
    }
}

fn palette() -> Palette {
    PALETTE.with(|colors| colors.get().unwrap_or_else(amoled_palette))
}

fn apply_theme(hwnd: HWND) {
    // SAFETY: The settings HWND is owned by this thread and attribute arguments are sized correctly.
    unsafe {
        let mut contrast = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let high_contrast = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some((&mut contrast as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
        // The settings popup is always pure AMOLED black (unless Windows High Contrast is enabled).
        // Selected themes apply exclusively to the preview and the floating toolbar.
        let _ = apply_backdrop(hwnd, DWMSBT_NONE, MARGINS::default());
        let dark_title = i32::from(!high_contrast);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_title as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        let small_icon = menu::titlebar_icon().unwrap_or_default();
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(small_icon.0 as isize)),
        );
        let (caption, border, text) = if high_contrast {
            (
                COLORREF(DWMWA_COLOR_DEFAULT),
                COLORREF(DWMWA_COLOR_DEFAULT),
                COLORREF(DWMWA_COLOR_DEFAULT),
            )
        } else {
            (rgb(0, 0, 0), rgb(30, 30, 36), rgb(245, 245, 247))
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption as *const COLORREF).cast(),
            size_of::<COLORREF>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border as *const COLORREF).cast(),
            size_of::<COLORREF>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&text as *const COLORREF).cast(),
            size_of::<COLORREF>() as u32,
        );
        let colors = if high_contrast {
            system_palette()
        } else {
            amoled_palette()
        };
        PALETTE.with(|palette| palette.set(Some(colors)));
        for id in 100..107 {
            if let Ok(combo) = GetDlgItem(Some(hwnd), id) {
                style_combobox_dropdown(combo, high_contrast);
            }
        }
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
        );
    }
}

fn settings_scale(hwnd: HWND, bounds: RECT) -> f64 {
    // SAFETY: Reads the DPI of the live settings window without changing its state.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    (f64::from(dpi) / 96.0)
        .min(f64::from(bounds.right.max(1)) / f64::from(WIDTH))
        .min(f64::from(bounds.bottom.max(1)) / f64::from(HEIGHT))
}

fn window_scale() -> f32 {
    let hwnd = WINDOW.with(Cell::get);
    if hwnd.is_invalid() {
        return 1.0;
    }
    let mut bounds = RECT::default();
    // SAFETY: Reads client bounds of our live settings window.
    if unsafe { GetClientRect(hwnd, &mut bounds) }.is_ok() {
        settings_scale(hwnd, bounds).max(0.5) as f32
    } else {
        1.0
    }
}

struct TextFormats {
    scale: f32,
    title: IDWriteTextFormat,
    heading: IDWriteTextFormat,
    field: IDWriteTextFormat,
    body: IDWriteTextFormat,
    body_center: IDWriteTextFormat,
    muted_right: IDWriteTextFormat,
    preview_normal: IDWriteTextFormat,
    preview_radial: IDWriteTextFormat,
    preview_compact: IDWriteTextFormat,
    preview_tiny: IDWriteTextFormat,
    preview_hub: IDWriteTextFormat,
}

impl TextFormats {
    fn new(write: &IDWriteFactory, scale: f32) -> Result<Self> {
        let make = |size: f32, weight: DWRITE_FONT_WEIGHT, align: DWRITE_TEXT_ALIGNMENT| {
            // SAFETY: DirectWrite factory and static strings live throughout format creation.
            unsafe {
                let format = write.CreateTextFormat(
                    w!("Segoe UI Variable"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    (size * scale).max(7.0),
                    w!(""),
                )?;
                format.SetTextAlignment(align)?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let ellipsis = write.CreateEllipsisTrimmingSign(&format)?;
                format.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    },
                    &ellipsis,
                )?;
                Ok::<IDWriteTextFormat, windows::core::Error>(format)
            }
        };
        Ok(Self {
            scale,
            title: make(
                18.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?,
            heading: make(
                15.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?,
            field: make(
                12.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?,
            body: make(
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?,
            body_center: make(
                13.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            muted_right: make(
                12.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?,
            preview_normal: make(
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            preview_radial: make(
                10.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
            preview_compact: make(8.8, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER)?,
            preview_tiny: make(7.7, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER)?,
            preview_hub: make(
                10.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?,
        })
    }
}

struct Renderer {
    factory: ID2D1Factory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    stroke_round: ID2D1StrokeStyle,
    write: IDWriteFactory,
    formats: TextFormats,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    buf_size: (i32, i32),
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: All GDI handles were created and owned exclusively by this Renderer.
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_bitmap.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_bitmap);
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(self.bitmap.into());
                }
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

impl Renderer {
    fn new(scale: f32) -> Result<Self> {
        // SAFETY: Direct2D, DirectWrite, and scratch GDI DC stay on the UI thread.
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = Self::create_target(&factory)?;
            let brush = target.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)?;
            let stroke_round = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let formats = TextFormats::new(&write, scale)?;
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            Ok(Self {
                factory,
                target,
                brush,
                stroke_round,
                write,
                formats,
                mem_dc,
                bitmap: HBITMAP::default(),
                old_bitmap: HGDIOBJ::default(),
                buf_size: (0, 0),
            })
        }
    }

    fn create_target(factory: &ID2D1Factory) -> Result<ID2D1DCRenderTarget> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        // SAFETY: Factory is valid and properties specify a supported 32-bit BGRA premultiplied target.
        unsafe { factory.CreateDCRenderTarget(&props) }
    }

    fn ensure_scale(&mut self, scale: f32) {
        if (self.formats.scale - scale).abs() > 0.01
            && let Ok(formats) = TextFormats::new(&self.write, scale)
        {
            self.formats = formats;
        }
    }

    fn ensure_buffer(&mut self, width: i32, height: i32) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        if self.buf_size.0 >= width && self.buf_size.1 >= height && !self.bitmap.is_invalid() {
            return true;
        }
        let target_w = self.buf_size.0.max(width);
        let target_h = self.buf_size.1.max(height);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: target_w,
                biHeight: -target_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: Create a 32-bit top-down DIBSection owned by this Renderer and swap cleanly.
        unsafe {
            let mut bits = std::ptr::null_mut();
            let Ok(next) =
                CreateDIBSection(Some(self.mem_dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                return false;
            };
            if next.is_invalid() {
                return false;
            }
            let prev = SelectObject(self.mem_dc, next.into());
            if self.old_bitmap.is_invalid() {
                self.old_bitmap = prev;
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            self.bitmap = next;
            self.buf_size = (target_w, target_h);
            true
        }
    }

    fn render_to_dc(
        &mut self,
        dc: HDC,
        dest: RECT,
        scale: f32,
        draw: impl FnOnce(&Self, f32, f32),
    ) -> PaintStatus {
        let width = dest.right - dest.left;
        let height = dest.bottom - dest.top;
        if !self.ensure_buffer(width, height) {
            return PaintStatus::Failed;
        }
        self.ensure_scale(scale);
        let local = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        // SAFETY: mem_dc holds a valid 32-bit DIBSection of at least width x height pixels.
        unsafe {
            if self.target.BindDC(self.mem_dc, &local).is_err() {
                return PaintStatus::Failed;
            }
            self.target.BeginDraw();
            self.target.SetTransform(&Matrix3x2::identity());
            self.target
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            draw(self, width as f32, height as f32);
            let finish = self.target.EndDraw(None, None);
            if let Err(err) = finish {
                if err.code() == D2DERR_RECREATE_TARGET
                    && let Ok(target) = Self::create_target(&self.factory)
                    && let Ok(brush) = target.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)
                {
                    self.target = target;
                    self.brush = brush;
                    return PaintStatus::Recreated;
                }
                return PaintStatus::Failed;
            }
            if BitBlt(
                dc,
                dest.left,
                dest.top,
                width,
                height,
                Some(self.mem_dc),
                0,
                0,
                SRCCOPY,
            )
            .is_ok()
            {
                PaintStatus::Drawn
            } else {
                PaintStatus::Failed
            }
        }
    }

    fn clear(&self, color: D2D1_COLOR_F) {
        // SAFETY: Called only between BeginDraw and EndDraw.
        unsafe {
            self.target.Clear(Some(&color));
        }
    }

    fn fill_round_rect(
        &self,
        rect: D2D_RECT_F,
        radius: f32,
        fill: D2D1_COLOR_F,
        outline: D2D1_COLOR_F,
        stroke_width: f32,
    ) {
        // SAFETY: Called only between BeginDraw and EndDraw.
        unsafe {
            let rounded = D2D1_ROUNDED_RECT {
                rect,
                radiusX: radius,
                radiusY: radius,
            };
            if fill.a > 0.0 {
                self.brush.SetColor(&fill);
                self.target.FillRoundedRectangle(&rounded, &self.brush);
            }
            if stroke_width > 0.0 && outline.a > 0.0 {
                let inset = stroke_width * 0.5;
                let border = D2D1_ROUNDED_RECT {
                    rect: d2d_rect(
                        rect.left + inset,
                        rect.top + inset,
                        rect.right - inset,
                        rect.bottom - inset,
                    ),
                    radiusX: (radius - inset).max(0.0),
                    radiusY: (radius - inset).max(0.0),
                };
                self.brush.SetColor(&outline);
                self.target
                    .DrawRoundedRectangle(&border, &self.brush, stroke_width, None);
            }
        }
    }

    fn fill_gradient_round_rect(
        &self,
        rect: D2D_RECT_F,
        radius: f32,
        start: D2D1_COLOR_F,
        end: D2D1_COLOR_F,
        outline: D2D1_COLOR_F,
    ) {
        // SAFETY: Called only between BeginDraw and EndDraw.
        unsafe {
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: start,
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: end,
                },
            ];
            let rounded = D2D1_ROUNDED_RECT {
                rect,
                radiusX: radius,
                radiusY: radius,
            };
            if let Ok(collection) = self.target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) && let Ok(grad) = self.target.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 {
                        X: rect.left,
                        Y: rect.top,
                    },
                    endPoint: Vector2 {
                        X: rect.right,
                        Y: rect.bottom,
                    },
                },
                None,
                &collection,
            ) {
                self.target.FillRoundedRectangle(&rounded, &grad);
            } else {
                self.brush.SetColor(&start);
                self.target.FillRoundedRectangle(&rounded, &self.brush);
            }
            if outline.a > 0.0 {
                let border = D2D1_ROUNDED_RECT {
                    rect: d2d_rect(
                        rect.left + 0.5,
                        rect.top + 0.5,
                        rect.right - 0.5,
                        rect.bottom - 0.5,
                    ),
                    radiusX: (radius - 0.5).max(0.0),
                    radiusY: (radius - 0.5).max(0.0),
                };
                self.brush.SetColor(&outline);
                self.target
                    .DrawRoundedRectangle(&border, &self.brush, 1.0, None);
            }
        }
    }

    fn fill_circle(
        &self,
        center: Vector2,
        radius: f32,
        fill: D2D1_COLOR_F,
        outline: D2D1_COLOR_F,
        stroke_width: f32,
    ) {
        // SAFETY: Called only between BeginDraw and EndDraw.
        unsafe {
            let ellipse = D2D1_ELLIPSE {
                point: center,
                radiusX: radius,
                radiusY: radius,
            };
            if fill.a > 0.0 {
                self.brush.SetColor(&fill);
                self.target.FillEllipse(&ellipse, &self.brush);
            }
            if stroke_width > 0.0 && outline.a > 0.0 {
                let inset = stroke_width * 0.5;
                let border = D2D1_ELLIPSE {
                    point: center,
                    radiusX: (radius - inset).max(0.5),
                    radiusY: (radius - inset).max(0.5),
                };
                self.brush.SetColor(&outline);
                self.target
                    .DrawEllipse(&border, &self.brush, stroke_width, None);
            }
        }
    }

    fn draw_wheel_wedge(
        &self,
        spec: WedgeSpec,
        fill: D2D1_COLOR_F,
        rim: D2D1_COLOR_F,
        accent_arc: Option<(D2D1_COLOR_F, f32)>,
    ) {
        let WedgeSpec {
            center,
            inner_r,
            outer_r,
            index,
            count,
            gap,
        } = spec;
        let (a0_out, a1_out) = sector_angles(index, count, outer_r, gap);
        let (a0_in, a1_in) = sector_angles(index, count, inner_r, gap);
        let large_out = if (a1_out - a0_out) > std::f64::consts::PI {
            D2D1_ARC_SIZE_LARGE
        } else {
            D2D1_ARC_SIZE_SMALL
        };
        let large_in = if (a1_in - a0_in) > std::f64::consts::PI {
            D2D1_ARC_SIZE_LARGE
        } else {
            D2D1_ARC_SIZE_SMALL
        };
        // SAFETY: Called only between BeginDraw and EndDraw using this thread's D2D factory.
        unsafe {
            if let Ok(geometry) = self.factory.CreatePathGeometry()
                && let Ok(sink) = geometry.Open()
            {
                sink.BeginFigure(on_circle(center, outer_r, a0_out), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: on_circle(center, outer_r, a1_out),
                    size: D2D_SIZE_F {
                        width: outer_r,
                        height: outer_r,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: large_out,
                });
                sink.AddLine(on_circle(center, inner_r, a1_in));
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: on_circle(center, inner_r, a0_in),
                    size: D2D_SIZE_F {
                        width: inner_r,
                        height: inner_r,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                    arcSize: large_in,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    self.brush.SetColor(&fill);
                    self.target.FillGeometry(&geometry, &self.brush, None);
                    self.brush.SetColor(&rim);
                    self.target.DrawGeometry(&geometry, &self.brush, 1.0, None);
                }
            }
            if let Some((arc_color, arc_width)) = accent_arc {
                let arc_r = (outer_r - arc_width * 0.45).max(inner_r + 1.0);
                let (arc0, arc1) = sector_angles(index, count, arc_r, gap);
                let large = if (arc1 - arc0) > std::f64::consts::PI {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                };
                if let Ok(arc_geo) = self.factory.CreatePathGeometry()
                    && let Ok(sink) = arc_geo.Open()
                {
                    sink.BeginFigure(on_circle(center, arc_r, arc0), D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: on_circle(center, arc_r, arc1),
                        size: D2D_SIZE_F {
                            width: arc_r,
                            height: arc_r,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: large,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        self.brush.SetColor(&arc_color);
                        self.target.DrawGeometry(
                            &arc_geo,
                            &self.brush,
                            arc_width,
                            Some(&self.stroke_round),
                        );
                    }
                }
            }
        }
    }

    fn draw_text(
        &self,
        text: &[u16],
        format: &IDWriteTextFormat,
        bounds: D2D_RECT_F,
        color: D2D1_COLOR_F,
    ) {
        if text.is_empty() {
            return;
        }
        // SAFETY: Called only between BeginDraw and EndDraw; text slice lives through DrawText.
        unsafe {
            self.brush.SetColor(&color);
            self.target.DrawText(
                text,
                format,
                &bounds,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn draw_line(&self, from: Vector2, to: Vector2, color: D2D1_COLOR_F, width: f32) {
        // SAFETY: Called only between BeginDraw and EndDraw.
        unsafe {
            self.brush.SetColor(&color);
            self.target
                .DrawLine(from, to, &self.brush, width, Some(&self.stroke_round));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaintStatus {
    Drawn,
    Recreated,
    Failed,
}

#[derive(Clone, Copy)]
struct WedgeSpec {
    center: Vector2,
    inner_r: f32,
    outer_r: f32,
    index: usize,
    count: usize,
    gap: f32,
}

fn sector_angles(index: usize, count: usize, radius: f32, gap: f32) -> (f64, f64) {
    let step = std::f64::consts::TAU / count.max(2) as f64;
    let mid = -std::f64::consts::FRAC_PI_2 + index as f64 * step;
    let delta = ((gap * 0.5) / radius.max(1.0)).clamp(0.0, 0.45) as f64;
    let half_gap = delta.asin().min(step * 0.42);
    (mid - step * 0.5 + half_gap, mid + step * 0.5 - half_gap)
}

fn on_circle(center: Vector2, radius: f32, angle: f64) -> Vector2 {
    let (sin, cos) = angle.sin_cos();
    Vector2 {
        X: center.X + cos as f32 * radius,
        Y: center.Y + sin as f32 * radius,
    }
}

fn with_renderer(
    hwnd: HWND,
    dc: HDC,
    dest: RECT,
    scale: f32,
    draw: impl FnOnce(&Renderer, f32, f32),
) -> bool {
    let status = RENDERER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Renderer::new(scale).ok();
        }
        if let Some(renderer) = slot.as_mut() {
            renderer.render_to_dc(dc, dest, scale, draw)
        } else {
            PaintStatus::Failed
        }
    });
    if status == PaintStatus::Recreated && !hwnd.is_invalid() {
        // SAFETY: Schedule a clean repaint on our owned window after D2DERR_RECREATE_TARGET.
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
    status == PaintStatus::Drawn
}

fn paint_sections(hwnd: HWND, dc: HDC, bounds: RECT) {
    let colors = palette();
    let scale = settings_scale(hwnd, bounds) as f32;
    let px = |value: i32| value as f32 * scale;
    let stroke = if colors.high_contrast {
        (1.5 * scale).max(1.0)
    } else {
        1.0
    };
    let painted = with_renderer(hwnd, dc, bounds, scale, |renderer, _, _| {
        renderer.clear(colors.background);
        let radius = 12.0 * scale;
        for (left, top, right, bottom) in SECTIONS {
            renderer.fill_round_rect(
                d2d_rect(px(left), px(top), px(right), px(bottom)),
                radius,
                colors.section,
                colors.outline,
                stroke,
            );
        }
    });
    if !painted {
        // SAFETY: Live DC from WM_PAINT.
        unsafe {
            FillRect(dc, &bounds, brush(dc, colors.background_ref));
        }
    }
}

fn invalidate_preview(hwnd: HWND) {
    // SAFETY: The preview is an owned standard static child window.
    if let Ok(preview) = unsafe { GetDlgItem(Some(hwnd), 300) } {
        let _ = unsafe { InvalidateRect(Some(preview), None, false) };
    }
}

fn brush(dc: HDC, color: COLORREF) -> HBRUSH {
    // SAFETY: The stock brush is never deleted; its color is scoped to this DC.
    unsafe {
        let _ = SetDCBrushColor(dc, color);
        HBRUSH(GetStockObject(DC_BRUSH).0)
    }
}

fn style_combobox_dropdown(combo: HWND, high_contrast: bool) {
    // SAFETY: Queries the owned ComboBox dropdown HWND and applies native dark theme & border.
    unsafe {
        let mut info = COMBOBOXINFO {
            cbSize: size_of::<COMBOBOXINFO>() as u32,
            ..Default::default()
        };
        if GetComboBoxInfo(combo, &mut info).is_err() || info.hwndList.is_invalid() {
            return;
        }
        let list = info.hwndList;
        if high_contrast {
            let _ = SetWindowTheme(list, w!(""), None);
            let dark = 0_i32;
            let border = COLORREF(DWMWA_COLOR_DEFAULT);
            let _ = DwmSetWindowAttribute(
                list,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark as *const i32).cast(),
                size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                list,
                DWMWA_BORDER_COLOR,
                (&border as *const COLORREF).cast(),
                size_of::<COLORREF>() as u32,
            );
        } else {
            let _ = SetWindowTheme(list, w!("DarkMode_Explorer"), None);
            let dark = 1_i32;
            let border = rgb(36, 36, 44);
            let corner = DWMWCP_ROUNDSMALL;
            let _ = DwmSetWindowAttribute(
                list,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark as *const i32).cast(),
                size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                list,
                DWMWA_BORDER_COLOR,
                (&border as *const COLORREF).cast(),
                size_of::<COLORREF>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                list,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
        }
    }
}

fn draw_preview(item: &DRAWITEMSTRUCT) {
    let colors = palette();
    let preview_colors = preview_palette(
        Preference::Theme.get(),
        menu::light_surface(),
        !colors.high_contrast && glass::transparency_enabled(),
        colors,
        PREVIEW_BG.with(Cell::get),
    );
    let actions: Vec<_> = ACTIONS
        .into_iter()
        .enumerate()
        .filter(|&(index, _)| menu::visible(index))
        .map(|(_, action)| action)
        .collect();
    let area = item.rcItem;
    let dc = item.hDC;
    let scale = window_scale();
    let mode = Preference::Content.get();
    let radial = Preference::Layout.get() == 1;
    let size_preset = Preference::Size.get();
    with_renderer(item.hwndItem, dc, area, scale, |renderer, width, height| {
        renderer.clear(colors.section);
        let stage = d2d_rect(0.0, 0.0, width, height);
        renderer.fill_gradient_round_rect(
            stage,
            10.0 * scale,
            preview_colors.stage_top_left,
            preview_colors.stage_bottom_right,
            preview_colors.stage_outline,
        );
        if actions.is_empty() {
            let message: Vec<u16> = localized(("Görünür işlem yok", "No visible actions"))
                .encode_utf16()
                .collect();
            renderer.draw_text(
                &message,
                &renderer.formats.body_center,
                stage,
                preview_colors.ink,
            );
            return;
        }
        let local_area = RECT {
            left: 0,
            top: 0,
            right: width.round() as i32,
            bottom: height.round() as i32,
        };
        let layout = preview_layout(local_area, actions.len(), size_preset, mode, radial, scale);
        let active_index = actions
            .iter()
            .position(|&action| action == Action::Copy)
            .unwrap_or(0);
        if layout.is_radial {
            let center = Vector2 {
                X: (layout.frame.left + layout.frame.right) as f32 * 0.5,
                Y: (layout.frame.top + layout.frame.bottom) as f32 * 0.5,
            };
            let gap = (3.0 * scale).max(2.0);
            let count = actions.len();
            for index in 0..count {
                let active = index == active_index;
                let fill = if active {
                    preview_colors.wedge_active
                } else {
                    preview_colors.wedge
                };
                let arc = active.then_some((preview_colors.accent_arc, (2.6 * scale).max(2.0)));
                renderer.draw_wheel_wedge(
                    WedgeSpec {
                        center,
                        inner_r: layout.inner_radius,
                        outer_r: layout.outer_radius,
                        index,
                        count,
                        gap,
                    },
                    fill,
                    preview_colors.rim,
                    arc,
                );
            }
            let hub_r = (layout.inner_radius - gap).max(10.0 * scale);
            renderer.fill_circle(center, hub_r, preview_colors.hub, preview_colors.rim, 1.0);
            if let Some(&active_action) = actions.get(active_index) {
                let hub_label: Vec<u16> = active_action
                    .label(menu::tr(), false)
                    .encode_utf16()
                    .collect();
                let hub_pad = 4.0 * scale;
                renderer.draw_text(
                    &hub_label,
                    &renderer.formats.preview_hub,
                    d2d_rect(
                        center.X - hub_r + hub_pad,
                        center.Y - hub_r + hub_pad,
                        center.X + hub_r - hub_pad,
                        center.Y + hub_r - hub_pad,
                    ),
                    preview_colors.ink,
                );
            }
        } else {
            renderer.fill_round_rect(
                d2d_rect(
                    layout.frame.left as f32,
                    layout.frame.top as f32,
                    layout.frame.right as f32,
                    layout.frame.bottom as f32,
                ),
                12.0 * scale,
                preview_colors.wedge,
                preview_colors.rim,
                1.0,
            );
            if let Some(active_cell) = layout.cells.get(active_index) {
                renderer.fill_round_rect(
                    d2d_rect(
                        active_cell.left as f32 + 2.0 * scale,
                        active_cell.top as f32,
                        active_cell.right as f32 - 2.0 * scale,
                        active_cell.bottom as f32,
                    ),
                    8.0 * scale,
                    preview_colors.wedge_active,
                    rgba(0, 0, 0, 0.0),
                    0.0,
                );
            }
        }
        let text_fmt = if layout.is_radial {
            if size_preset == 4 && actions.len() >= 6 {
                &renderer.formats.preview_tiny
            } else if actions.len() >= 6 || size_preset == 1 || size_preset == 4 {
                &renderer.formats.preview_compact
            } else {
                &renderer.formats.preview_radial
            }
        } else {
            &renderer.formats.preview_normal
        };
        let icon_px = layout.icon_size;
        let icon_scale = icon_px / 20.0;
        let stroke_w = (1.45 * icon_scale).max(1.0);
        for (index, (action, cell)) in actions.into_iter().zip(layout.cells).enumerate() {
            let left = cell.left as f32;
            let top = cell.top as f32;
            let right = cell.right as f32;
            let bottom = cell.bottom as f32;
            let item_color = if index == active_index {
                preview_colors.active_ink
            } else {
                preview_colors.ink
            };
            if mode != 2 {
                let icon_x = (left + right - icon_px) * 0.5;
                let icon_y = if mode == 1 {
                    (top + bottom - icon_px) * 0.5
                } else {
                    top + 1.0 * scale
                };
                for path in icon_paths(action, false) {
                    for segment in path.windows(2) {
                        let pt = |(x, y): (i32, i32)| Vector2 {
                            X: icon_x + x as f32 * icon_scale,
                            Y: icon_y + y as f32 * icon_scale,
                        };
                        renderer.draw_line(pt(segment[0]), pt(segment[1]), item_color, stroke_w);
                    }
                }
            }
            if mode != 1 {
                let text_top = if mode == 0 {
                    top + icon_px + 1.5 * scale
                } else {
                    top
                };
                let label: Vec<u16> = action.label(menu::tr(), false).encode_utf16().collect();
                renderer.draw_text(
                    &label,
                    text_fmt,
                    d2d_rect(left, text_top, right, bottom),
                    item_color,
                );
            }
        }
    });
}

struct PreviewGeometry {
    frame: RECT,
    cells: Vec<RECT>,
    is_radial: bool,
    inner_radius: f32,
    outer_radius: f32,
    icon_size: f32,
}

fn preview_layout(
    area: RECT,
    count: usize,
    size_preset: usize,
    mode: usize,
    radial: bool,
    scale: f32,
) -> PreviewGeometry {
    let scale = scale.max(0.5);
    let area_w = (area.right - area.left).max(1) as f32;
    let area_h = (area.bottom - area.top).max(1) as f32;
    let center_x = (area.left + area.right) as f32 * 0.5;
    let center_y = (area.top + area.bottom) as f32 * 0.5;
    if radial && count > 1 {
        let desired_d = [172.0_f32, 160.0, 178.0, 182.0, 152.0][size_preset.min(4)] * scale;
        let max_d = (area_h - 8.0 * scale).min(area_w - 16.0 * scale).max(32.0);
        let diameter = desired_d.min(max_d);
        let outer_r = diameter * 0.5;
        let inner_r = (outer_r * 0.34).max(16.0 * scale);
        let mid_r = (inner_r + outer_r) * 0.5;
        let band = (outer_r - inner_r).max(10.0);
        let compact = count >= 6 || size_preset == 4;
        let icon_size = if mode == 1 {
            (if compact { 14.0 } else { 16.5 }) * scale
        } else {
            (if compact { 10.5 } else { 12.5 }) * scale
        };
        let sector_chord =
            (2.0 * mid_r * (std::f32::consts::PI / count as f32).sin() - 5.0 * scale).max(14.0);
        let cell_w = match mode {
            1 => (icon_size + 4.0 * scale).min(sector_chord),
            _ => {
                let desired = if compact { 46.0 } else { 54.0 } * scale;
                desired.min(sector_chord).min(band * 1.15)
            }
        };
        let cell_h = match mode {
            0 => (icon_size + (if compact { 12.5 } else { 14.5 }) * scale).min(band - 6.0 * scale),
            1 => (icon_size + 4.0 * scale).min(band - 6.0 * scale),
            _ => (if compact { 14.5 } else { 16.0 } * scale).min(band - 6.0 * scale),
        };
        let hw = cell_w * 0.5;
        let hh = cell_h * 0.5;
        let safe_outer = (outer_r - 3.0 * scale).max(mid_r);
        let mut ring_r = mid_r;
        for index in 0..count {
            let angle = std::f64::consts::TAU * index as f64 / count as f64;
            let (s, c) = angle.sin_cos();
            let s = s.abs() as f32;
            let c = c.abs() as f32;
            let b = s * hw + c * hh;
            let q = hw * hw + hh * hh - safe_outer * safe_outer;
            let max_r = (-b + (b * b - q).max(0.0).sqrt()).max(inner_r);
            ring_r = ring_r.min(max_r);
        }
        let half_d = outer_r.round() as i32;
        let cx_i = center_x.round() as i32;
        let cy_i = center_y.round() as i32;
        let frame = RECT {
            left: cx_i - half_d,
            top: cy_i - half_d,
            right: cx_i + half_d,
            bottom: cy_i + half_d,
        };
        let cells = (0..count)
            .map(|index| {
                let angle = std::f64::consts::TAU * index as f64 / count as f64;
                let (sin, cos) = angle.sin_cos();
                let x = center_x + sin as f32 * ring_r;
                let y = center_y - cos as f32 * ring_r;
                RECT {
                    left: (x - hw).round() as i32,
                    top: (y - hh).round() as i32,
                    right: (x + hw).round() as i32,
                    bottom: (y + hh).round() as i32,
                }
            })
            .collect();
        return PreviewGeometry {
            frame,
            cells,
            is_radial: true,
            inner_radius: inner_r,
            outer_radius: outer_r,
            icon_size,
        };
    }
    let count_f = count.max(1) as f32;
    let base_step = [72.0_f32, 60.0, 80.0, 88.0, 50.0][size_preset.min(4)] * scale;
    let desired_step = if mode == 1 {
        base_step * 0.65
    } else {
        base_step
    };
    let padding_x = 12.0 * scale;
    let step = ((area_w - padding_x * 2.0) / count_f)
        .min(desired_step)
        .max(16.0);
    let pill_w = step * count_f + 12.0 * scale;
    let base_h = [52.0_f32, 44.0, 58.0, 64.0, 38.0][size_preset.min(4)] * scale;
    let desired_h = if mode == 0 { base_h } else { base_h * 0.78 };
    let pill_h = desired_h.min((area_h - 14.0 * scale).max(20.0));
    let frame_left = (center_x - pill_w * 0.5).round() as i32;
    let frame_top = (center_y - pill_h * 0.5).round() as i32;
    let frame = RECT {
        left: frame_left,
        top: frame_top,
        right: frame_left + pill_w.round() as i32,
        bottom: frame_top + pill_h.round() as i32,
    };
    let inner_pad_x = (6.0 * scale).round() as i32;
    let inner_pad_y = (5.0 * scale).round() as i32;
    let icon_size = if mode == 1 { 18.0 } else { 16.0 } * scale;
    let cells = (0..count)
        .map(|index| {
            let left = frame.left + inner_pad_x + (index as f32 * step).round() as i32;
            let right = frame.left + inner_pad_x + ((index + 1) as f32 * step).round() as i32;
            RECT {
                left,
                top: frame.top + inner_pad_y,
                right,
                bottom: frame.bottom - inner_pad_y,
            }
        })
        .collect();
    PreviewGeometry {
        frame,
        cells,
        is_radial: false,
        inner_radius: 0.0,
        outer_radius: 0.0,
        icon_size,
    }
}

#[derive(Clone, Copy)]
#[repr(usize)]
enum ControlFace {
    Combo = 1,
    Picker,
    Swatches,
    Check,
    Button,
    Label,
}

fn swatch_rect(index: usize, width: f32, height: f32, scale: f32) -> D2D_RECT_F {
    let count = PREVIEW_BACKDROPS.len() as f32;
    let size = (16.5 * scale).min(height - 7.0 * scale).max(10.0);
    let gap = 8.0 * scale;
    let total_w = count * size + (count - 1.0) * gap;
    let start_x = (width - total_w - 3.0 * scale).max(3.0 * scale);
    let left = start_x + index as f32 * (size + gap);
    let top = (height - size) * 0.5;
    d2d_rect(left, top, left + size, top + size)
}

fn swatch_hit(x: f32, y: f32, width: f32, height: f32, scale: f32) -> Option<usize> {
    let pad = 3.0 * scale;
    (0..PREVIEW_BACKDROPS.len()).find(|&index| {
        let rc = swatch_rect(index, width, height, scale);
        x >= rc.left - pad && x <= rc.right + pad && y >= rc.top - pad && y <= rc.bottom + pad
    })
}

unsafe extern "system" fn themed_control(
    hwnd: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: The subclass is installed only on this settings window's native controls.
    unsafe {
        if id == ControlFace::Swatches as usize {
            match message {
                WM_PAINT => {
                    let mut paint = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut paint);
                    paint_control(hwnd, dc, id);
                    let _ = EndPaint(hwnd, &paint);
                    return LRESULT(0);
                }
                WM_PRINTCLIENT => {
                    paint_control(hwnd, HDC(wp.0 as _), id);
                    return LRESULT(0);
                }
                WM_ERASEBKGND => return LRESULT(1),
                WM_MOUSEMOVE => {
                    let mut bounds = RECT::default();
                    if GetClientRect(hwnd, &mut bounds).is_ok() {
                        let px = i32::from((lp.0 & 0xffff) as i16) as f32;
                        let py = i32::from(((lp.0 >> 16) & 0xffff) as i16) as f32;
                        let hit = swatch_hit(
                            px,
                            py,
                            (bounds.right - bounds.left) as f32,
                            (bounds.bottom - bounds.top) as f32,
                            window_scale(),
                        );
                        if SWATCH_HOVER.with(Cell::get) != hit {
                            SWATCH_HOVER.with(|slot| slot.set(hit));
                            let mut track = TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            let _ = TrackMouseEvent(&mut track);
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                    return LRESULT(0);
                }
                WM_MOUSELEAVE => {
                    if SWATCH_HOVER.with(|slot| slot.replace(None)).is_some() {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    return LRESULT(0);
                }
                WM_GETDLGCODE => {
                    if lp.0 != 0 {
                        let msg = &*(lp.0 as *const MSG);
                        if msg.message == WM_KEYDOWN
                            && matches!(
                                VIRTUAL_KEY(msg.wParam.0 as u16),
                                VK_LEFT
                                    | VK_RIGHT
                                    | VK_UP
                                    | VK_DOWN
                                    | VK_HOME
                                    | VK_END
                                    | VK_SPACE
                                    | VK_RETURN
                            )
                        {
                            return LRESULT(DLGC_WANTMESSAGE as isize);
                        }
                    }
                    return LRESULT(DLGC_WANTARROWS as isize);
                }
                WM_SETFOCUS | WM_KILLFOCUS => {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    return LRESULT(0);
                }
                WM_KEYDOWN => {
                    let count = PREVIEW_BACKDROPS.len();
                    let cur = PREVIEW_BG.with(Cell::get);
                    let next = match VIRTUAL_KEY(wp.0 as u16) {
                        VK_LEFT | VK_UP => Some((cur + count - 1) % count),
                        VK_RIGHT | VK_DOWN | VK_SPACE | VK_RETURN => Some((cur + 1) % count),
                        VK_HOME => Some(0),
                        VK_END => Some(count - 1),
                        _ => None,
                    };
                    if let Some(chosen) = next {
                        PREVIEW_BG.with(|slot| slot.set(chosen));
                        let _ = InvalidateRect(Some(hwnd), None, false);
                        if let Ok(parent) = GetParent(hwnd) {
                            invalidate_preview(parent);
                        }
                        return LRESULT(0);
                    }
                    return DefSubclassProc(hwnd, message, wp, lp);
                }
                WM_LBUTTONDOWN => {
                    let _ = SetFocus(Some(hwnd));
                    let mut bounds = RECT::default();
                    if GetClientRect(hwnd, &mut bounds).is_ok() {
                        let px = i32::from((lp.0 & 0xffff) as i16) as f32;
                        let py = i32::from(((lp.0 >> 16) & 0xffff) as i16) as f32;
                        if let Some(chosen) = swatch_hit(
                            px,
                            py,
                            (bounds.right - bounds.left) as f32,
                            (bounds.bottom - bounds.top) as f32,
                            window_scale(),
                        ) {
                            PREVIEW_BG.with(|slot| slot.set(chosen));
                            let _ = InvalidateRect(Some(hwnd), None, false);
                            if let Ok(parent) = GetParent(hwnd) {
                                invalidate_preview(parent);
                            }
                        }
                    }
                    return LRESULT(0);
                }
                WM_NCDESTROY => {
                    SWATCH_HOVER.with(|slot| slot.set(None));
                    let _ = RemoveWindowSubclass(hwnd, Some(themed_control), id);
                    return DefSubclassProc(hwnd, message, wp, lp);
                }
                _ => return DefSubclassProc(hwnd, message, wp, lp),
            }
        }
        match message {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                paint_control(hwnd, dc, id);
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            WM_PRINTCLIENT => {
                paint_control(hwnd, HDC(wp.0 as _), id);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEMOVE if id != ControlFace::Label as usize => {
                let prev = HOVERED.with(Cell::get);
                if prev != hwnd {
                    HOVERED.with(|slot| slot.set(hwnd));
                    if !prev.is_invalid() {
                        let _ = InvalidateRect(Some(prev), None, false);
                    }
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                DefSubclassProc(hwnd, message, wp, lp)
            }
            WM_MOUSELEAVE if id != ControlFace::Label as usize => {
                if HOVERED.with(Cell::get) == hwnd {
                    HOVERED.with(|slot| slot.set(HWND::default()));
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                DefSubclassProc(hwnd, message, wp, lp)
            }
            WM_GETDLGCODE
                if id == ControlFace::Button as usize || id == ControlFace::Picker as usize =>
            {
                if lp.0 != 0 {
                    let msg = &*(lp.0 as *const MSG);
                    if msg.message == WM_KEYDOWN && VIRTUAL_KEY(msg.wParam.0 as u16) == VK_RETURN {
                        return LRESULT(DLGC_WANTMESSAGE as isize);
                    }
                }
                LRESULT(DLGC_BUTTON as isize)
            }
            WM_KEYDOWN
                if (id == ControlFace::Button as usize || id == ControlFace::Picker as usize)
                    && VIRTUAL_KEY(wp.0 as u16) == VK_RETURN =>
            {
                if (lp.0 & (1 << 30)) == 0 {
                    SendMessageW(hwnd, BM_CLICK, None, None);
                }
                LRESULT(0)
            }
            WM_SETTEXT if id != ControlFace::Combo as usize => {
                // Update text via DefWindowProcW so ButtonWndProc never paints classic Win32 white chrome.
                let result = DefWindowProcW(hwnd, message, wp, lp);
                let _ = InvalidateRect(Some(hwnd), None, false);
                result
            }
            WM_NCDESTROY => {
                if HOVERED.with(Cell::get) == hwnd {
                    HOVERED.with(|slot| slot.set(HWND::default()));
                }
                let _ = RemoveWindowSubclass(hwnd, Some(themed_control), id);
                DefSubclassProc(hwnd, message, wp, lp)
            }
            _ => {
                let result = DefSubclassProc(hwnd, message, wp, lp);
                if matches!(
                    message,
                    WM_SETFOCUS
                        | WM_KILLFOCUS
                        | WM_LBUTTONDOWN
                        | WM_LBUTTONUP
                        | WM_CAPTURECHANGED
                        | WM_ENABLE
                        | WM_KEYDOWN
                        | WM_KEYUP
                        | WM_CHAR
                        | WM_MOUSEWHEEL
                        | BM_SETCHECK
                        | BM_SETSTATE
                        | CB_SETCURSEL
                        | CB_SHOWDROPDOWN
                ) {
                    let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
                }
                result
            }
        }
    }
}

fn paint_control(hwnd: HWND, dc: HDC, id: usize) {
    let colors = palette();
    // SAFETY: hwnd, its message and painting DC are owned by our native subclass.
    unsafe {
        let mut bounds = RECT::default();
        if GetClientRect(hwnd, &mut bounds).is_err() {
            return;
        }
        let scale = window_scale();
        if id == ControlFace::Swatches as usize {
            let active = PREVIEW_BG.with(Cell::get);
            let hovered = SWATCH_HOVER.with(Cell::get);
            let focused = GetFocus() == hwnd;
            with_renderer(hwnd, dc, bounds, scale, |renderer, width, height| {
                renderer.clear(colors.section);
                if focused {
                    renderer.fill_round_rect(
                        d2d_rect(0.5, 0.5, width - 0.5, height - 0.5),
                        6.0 * scale,
                        rgba(0, 0, 0, 0.0),
                        colors.accent,
                        if colors.high_contrast { 2.0 } else { 1.4 },
                    );
                }
                for (index, swatch) in PREVIEW_BACKDROPS.iter().enumerate() {
                    let rc = swatch_rect(index, width, height, scale);
                    let radius = (rc.right - rc.left) * 0.5;
                    let is_active = index == active;
                    let is_hover = hovered == Some(index);
                    if is_active || is_hover {
                        let pad = 2.0 * scale;
                        let ring =
                            d2d_rect(rc.left - pad, rc.top - pad, rc.right + pad, rc.bottom + pad);
                        let ring_color = if is_active && focused {
                            colors.accent
                        } else if is_active {
                            colors.text
                        } else if colors.high_contrast {
                            colors.accent
                        } else {
                            rgba(180, 180, 198, 0.72)
                        };
                        renderer.fill_round_rect(
                            ring,
                            radius + pad,
                            rgba(0, 0, 0, 0.0),
                            ring_color,
                            (1.5 * scale).max(1.0),
                        );
                    }
                    let inner = d2d_rect(
                        rc.left + 1.0 * scale,
                        rc.top + 1.0 * scale,
                        rc.right - 1.0 * scale,
                        rc.bottom - 1.0 * scale,
                    );
                    renderer.fill_gradient_round_rect(
                        inner,
                        (radius - 1.0 * scale).max(2.0),
                        swatch.top_left,
                        swatch.bottom_right,
                        if colors.high_contrast {
                            colors.text
                        } else {
                            rgba(255, 255, 255, 0.22)
                        },
                    );
                }
            });
            return;
        }
        if id == ControlFace::Label as usize {
            let ctrl_id = GetDlgCtrlID(hwnd);
            let mut text = [0_u16; 160];
            let len = GetWindowTextW(hwnd, &mut text).max(0) as usize;
            let label = &text[..len];
            with_renderer(hwnd, dc, bounds, scale, |renderer, width, height| {
                renderer.clear(colors.section);
                let (format, color) = match ctrl_id {
                    400 => (&renderer.formats.title, colors.text),
                    401..=404 => (&renderer.formats.heading, colors.text),
                    410 | 411 => (&renderer.formats.muted_right, colors.muted),
                    _ => (&renderer.formats.field, colors.muted),
                };
                renderer.draw_text(label, format, d2d_rect(0.0, 0.0, width, height), color);
            });
            return;
        }
        let is_combo = id == ControlFace::Combo as usize;
        let is_picker = id == ControlFace::Picker as usize;
        let is_check = id == ControlFace::Check as usize;
        let state = if !is_combo {
            SendMessageW(hwnd, BM_GETSTATE, None, None).0
        } else {
            0
        };
        let focused = GetFocus() == hwnd;
        let hovered = HOVERED.with(Cell::get) == hwnd;
        let selected = state & BST_CHECKED.0 as isize != 0;
        let pressed = state & BST_PUSHED as isize != 0;
        let label = if !is_combo {
            let mut text = [0_u16; 160];
            let len = GetWindowTextW(hwnd, &mut text).max(0) as usize;
            text[..len].to_vec()
        } else {
            let item = SendMessageW(hwnd, CB_GETCURSEL, None, None).0;
            if item >= 0 {
                option_label(hwnd, item as usize).unwrap_or_default()
            } else {
                Vec::new()
            }
        };
        with_renderer(hwnd, dc, bounds, scale, |renderer, width, height| {
            renderer.clear(colors.section);
            let focus_width = if colors.high_contrast { 2.0 } else { 1.5 };
            if is_check {
                if focused {
                    renderer.fill_round_rect(
                        d2d_rect(0.5, 0.5, width - 0.5, height - 0.5),
                        5.0 * scale,
                        rgba(0, 0, 0, 0.0),
                        colors.accent,
                        focus_width,
                    );
                }
                let edge = 16.0 * scale;
                let left = 3.0 * scale;
                let top = (height - edge) * 0.5;
                let box_rect = d2d_rect(left, top, left + edge, top + edge);
                let fill = if selected {
                    colors.accent
                } else if colors.high_contrast {
                    colors.background
                } else if pressed {
                    colors.control_pressed
                } else if hovered {
                    colors.control_hover
                } else {
                    colors.control
                };
                let (border, box_stroke) = if colors.high_contrast {
                    if selected {
                        (colors.text, 1.5)
                    } else if hovered || pressed {
                        (colors.accent, 2.0)
                    } else {
                        (colors.check_outline, 1.25)
                    }
                } else if selected {
                    (colors.accent, 1.0)
                } else if hovered || pressed {
                    (colors.accent, 1.25)
                } else {
                    (colors.check_outline, 1.0)
                };
                renderer.fill_round_rect(box_rect, 4.0 * scale, fill, border, box_stroke);
                if selected {
                    let p0 = Vector2 {
                        X: left + edge * 0.24,
                        Y: top + edge * 0.52,
                    };
                    let p1 = Vector2 {
                        X: left + edge * 0.43,
                        Y: top + edge * 0.72,
                    };
                    let p2 = Vector2 {
                        X: left + edge * 0.77,
                        Y: top + edge * 0.30,
                    };
                    let mark_w = (1.75 * scale).max(1.25);
                    renderer.draw_line(p0, p1, colors.accent_text, mark_w);
                    renderer.draw_line(p1, p2, colors.accent_text, mark_w);
                }
                renderer.draw_text(
                    &label,
                    &renderer.formats.body,
                    d2d_rect(left + edge + 8.0 * scale, 0.0, width - 4.0 * scale, height),
                    colors.text,
                );
            } else {
                let fill = if pressed {
                    colors.control_pressed
                } else if hovered {
                    colors.control_hover
                } else {
                    colors.control
                };
                let border = if colors.high_contrast && focused && (hovered || pressed) {
                    colors.text
                } else if focused {
                    colors.accent
                } else {
                    colors.outline
                };
                let text_color = if colors.high_contrast && (hovered || pressed) {
                    colors.accent_text
                } else {
                    colors.text
                };
                renderer.fill_round_rect(
                    d2d_rect(0.0, 0.0, width, height),
                    6.0 * scale,
                    fill,
                    border,
                    if focused { focus_width } else { 1.0 },
                );
                if colors.high_contrast && focused && (hovered || pressed) {
                    let inset = 2.0 * scale;
                    renderer.fill_round_rect(
                        d2d_rect(inset, inset, width - inset, height - inset),
                        (6.0 * scale - inset).max(2.0),
                        rgba(0, 0, 0, 0.0),
                        colors.accent_text,
                        1.5,
                    );
                }
                if is_combo {
                    let cx = width - 13.0 * scale;
                    let cy = height * 0.5;
                    let arm = 3.5 * scale;
                    let drop = 2.0 * scale;
                    let pen_w = (1.35 * scale).max(1.0);
                    renderer.draw_line(
                        Vector2 {
                            X: cx - arm,
                            Y: cy - drop,
                        },
                        Vector2 {
                            X: cx,
                            Y: cy + drop,
                        },
                        text_color,
                        pen_w,
                    );
                    renderer.draw_line(
                        Vector2 {
                            X: cx,
                            Y: cy + drop,
                        },
                        Vector2 {
                            X: cx + arm,
                            Y: cy - drop,
                        },
                        text_color,
                        pen_w,
                    );
                    renderer.draw_text(
                        &label,
                        &renderer.formats.body,
                        d2d_rect(10.0 * scale, 0.0, width - 26.0 * scale, height),
                        text_color,
                    );
                } else if is_picker {
                    let cx = width - 13.0 * scale;
                    let cy = height * 0.5;
                    let dx = 2.2 * scale;
                    let dy = 3.6 * scale;
                    let pen_w = (1.35 * scale).max(1.0);
                    renderer.draw_line(
                        Vector2 {
                            X: cx - dx,
                            Y: cy - dy,
                        },
                        Vector2 { X: cx + dx, Y: cy },
                        text_color,
                        pen_w,
                    );
                    renderer.draw_line(
                        Vector2 { X: cx + dx, Y: cy },
                        Vector2 {
                            X: cx - dx,
                            Y: cy + dy,
                        },
                        text_color,
                        pen_w,
                    );
                    renderer.draw_text(
                        &label,
                        &renderer.formats.body,
                        d2d_rect(10.0 * scale, 0.0, width - 26.0 * scale, height),
                        text_color,
                    );
                } else {
                    renderer.draw_text(
                        &label,
                        &renderer.formats.body_center,
                        d2d_rect(8.0 * scale, 0.0, width - 8.0 * scale, height),
                        text_color,
                    );
                }
            }
        });
    }
}

fn option_label(hwnd: HWND, index: usize) -> Option<Vec<u16>> {
    // SAFETY: Read only from an owned native combo box; CB_GETLBTEXTLEN includes sufficient capacity.
    unsafe {
        let index = WPARAM(index);
        let length = SendMessageW(hwnd, CB_GETLBTEXTLEN, Some(index), None).0;
        if !(0..512).contains(&length) {
            return None;
        }
        let mut label = vec![0_u16; length as usize + 1];
        let copied = SendMessageW(
            hwnd,
            CB_GETLBTEXT,
            Some(index),
            Some(LPARAM(label.as_mut_ptr() as isize)),
        )
        .0;
        if copied < 0 {
            return None;
        }
        label.truncate(copied as usize);
        Some(label)
    }
}

fn draw_option(item: &DRAWITEMSTRUCT) {
    // Closed ComboBox face (ODS_COMBOBOXEDIT) is painted by themed_control's WM_PAINT with
    // rounded borders and dropdown chevron; defer to full repaint so wheel/type-ahead never
    // overwrites the closed face with flat dropdown list chrome.
    if item.itemState.0 & ODS_COMBOBOXEDIT.0 != 0 {
        // SAFETY: Invalidates only our owned ComboBox child HWND on the UI thread.
        let _ = unsafe { InvalidateRect(Some(item.hwndItem), None, false) };
        return;
    }
    let colors = palette();
    let selected = item.itemState.0 & ODS_SELECTED.0 != 0;
    let focused = item.itemState.0 & ODS_FOCUS.0 != 0;
    let background = if selected {
        colors.accent
    } else {
        colors.popup_bg
    };
    let color = if selected {
        colors.accent_text
    } else {
        colors.popup_text
    };
    let scale = window_scale();
    let label = (item.itemID != u32::MAX)
        .then(|| option_label(item.hwndItem, item.itemID as usize))
        .flatten();
    let mut combo_info = COMBOBOXINFO {
        cbSize: size_of::<COMBOBOXINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Queries the owned ComboBox's dropdown list HWND so target recreation invalidates it.
    let repaint_hwnd = unsafe {
        if GetComboBoxInfo(item.hwndItem, &mut combo_info).is_ok()
            && !combo_info.hwndList.is_invalid()
        {
            combo_info.hwndList
        } else {
            item.hwndItem
        }
    };
    with_renderer(
        repaint_hwnd,
        item.hDC,
        item.rcItem,
        scale,
        |renderer, width, height| {
            renderer.clear(background);
            if focused && !selected {
                renderer.fill_round_rect(
                    d2d_rect(0.0, 0.0, width, height),
                    0.0,
                    background,
                    colors.accent,
                    1.0,
                );
            }
            if let Some(ref text) = label {
                renderer.draw_text(
                    text,
                    &renderer.formats.body,
                    d2d_rect(10.0 * scale, 0.0, width - 6.0 * scale, height),
                    color,
                );
            }
        },
    );
}

extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: This procedure handles messages only for our settings HWND.
    unsafe {
        match message {
            WM_COMMAND => {
                let id = wp.0 & 0xffff;
                let notification = wp.0 >> 16;
                if notification == CBN_SELCHANGE as usize
                    && let Some(&(pref, _, _)) = id.checked_sub(100).and_then(|id| FIELDS.get(id))
                {
                    let selected = SendMessageW(HWND(lp.0 as _), CB_GETCURSEL, None, None).0;
                    if selected >= 0 {
                        let stored = if matches!(pref, Preference::Size) {
                            size_combo_to_pref(selected as usize)
                        } else {
                            selected as usize
                        };
                        if pref.set(stored) {
                            if id == 101 {
                                OWNER.with(|owner| menu::refresh_tray_icon(owner.get()));
                                let _ = PostMessageW(Some(hwnd), REBUILD_UI, WPARAM(0), LPARAM(0));
                            } else {
                                let _ = InvalidateRect(Some(HWND(lp.0 as _)), None, false);
                                invalidate_preview(hwnd);
                            }
                        } else {
                            let current = if matches!(pref, Preference::Size) {
                                size_pref_to_combo(pref.get())
                            } else {
                                pref.get()
                            };
                            SendMessageW(
                                HWND(lp.0 as _),
                                CB_SETCURSEL,
                                Some(WPARAM(current)),
                                None,
                            );
                            let _ = InvalidateRect(Some(HWND(lp.0 as _)), None, false);
                            OWNER.with(|owner| menu::notify_save_failed(owner.get()));
                        }
                    }
                } else if matches!(notification as u32, CBN_CLOSEUP | CBN_DROPDOWN)
                    && (100..107).contains(&id)
                {
                    let _ = InvalidateRect(Some(HWND(lp.0 as _)), None, false);
                } else if notification == BN_CLICKED as usize {
                    match id {
                        ID_ENABLED => {
                            OWNER.with(|owner| {
                                menu::set_enabled(owner.get(), !menu::is_enabled());
                            });
                            set_check(HWND(lp.0 as _), menu::is_enabled());
                        }
                        ID_STARTUP => {
                            OWNER.with(|owner| {
                                menu::toggle_startup_async(
                                    owner.get(),
                                    hwnd,
                                    STARTUP_SYNC,
                                    menu::has_startup_entry(),
                                );
                            });
                            set_check(HWND(lp.0 as _), menu::has_startup_entry());
                        }
                        ID_RESTORE => {
                            OWNER.with(|owner| {
                                menu::restore_defaults(owner.get(), hwnd, STARTUP_SYNC);
                            });
                            let _ = PostMessageW(Some(hwnd), REBUILD_UI, WPARAM(0), LPARAM(0));
                        }
                        ID_ABOUT => {
                            super::about::open(hwnd);
                        }
                        ID_EXIT => OWNER.with(|owner| {
                            let _ = PostMessageW(Some(owner.get()), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }),
                        107 => {
                            transform_picker::open(hwnd, TRANSFORM_CHANGED);
                        }
                        200..=207 => {
                            OWNER.with(|owner| {
                                let _ = menu::toggle_visibility(owner.get(), id - 200);
                            });
                            set_check(HWND(lp.0 as _), menu::visible(id - 200));
                            invalidate_preview(hwnd);
                        }
                        _ => {}
                    }
                }
                LRESULT(0)
            }
            TRANSFORM_CHANGED => {
                if let Ok(picker) = GetDlgItem(Some(hwnd), 107) {
                    let summary = menu::wide(&transform_summary());
                    let _ = SetWindowTextW(picker, PCWSTR(summary.as_ptr()));
                    let _ = InvalidateRect(Some(picker), None, false);
                }
                LRESULT(0)
            }
            REBUILD_UI => {
                rebuild(hwnd);
                LRESULT(0)
            }
            STARTUP_SYNC => {
                if let Ok(check) = GetDlgItem(Some(hwnd), ID_STARTUP as i32) {
                    set_check(check, menu::has_startup_entry());
                    let _ = InvalidateRect(Some(check), None, false);
                }
                if wp.0 != 0 {
                    menu::open_windows_startup_settings(hwnd);
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut bounds = RECT::default();
                if GetClientRect(hwnd, &mut bounds).is_ok() {
                    paint_sections(hwnd, dc, bounds);
                }
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let dc = HDC(wp.0 as _);
                let colors = palette();
                let _ = SetTextColor(dc, colors.popup_text_ref);
                let _ = SetBkColor(dc, colors.section_ref);
                LRESULT(brush(dc, colors.section_ref).0 as isize)
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let dc = HDC(wp.0 as _);
                let colors = palette();
                let _ = SetTextColor(dc, colors.popup_text_ref);
                let _ = SetBkColor(dc, colors.popup_bg_ref);
                LRESULT(brush(dc, colors.popup_bg_ref).0 as isize)
            }
            WM_MEASUREITEM if (100..107).contains(&wp.0) => {
                let measure = &mut *(lp.0 as *mut MEASUREITEMSTRUCT);
                measure.itemHeight = (20.0 * window_scale()).round().max(14.0) as u32;
                LRESULT(1)
            }
            WM_DRAWITEM if (100..107).contains(&wp.0) => {
                draw_option(&*(lp.0 as *const DRAWITEMSTRUCT));
                LRESULT(1)
            }
            WM_DRAWITEM if matches!(wp.0, ID_RESTORE..=ID_EXIT | 107) => {
                let item = &*(lp.0 as *const DRAWITEMSTRUCT);
                let face = if wp.0 == 107 {
                    ControlFace::Picker as usize
                } else {
                    ControlFace::Button as usize
                };
                paint_control(item.hwndItem, item.hDC, face);
                LRESULT(1)
            }
            WM_DRAWITEM if wp.0 == 300 => {
                draw_preview(&*(lp.0 as *const DRAWITEMSTRUCT));
                LRESULT(1)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
                apply_theme(hwnd);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = (wp.0 & 0xffff) as u32;
                let suggested = &*(lp.0 as *const RECT);
                let monitor = MonitorFromRect(suggested, MONITOR_DEFAULTTONEAREST);
                let bounds = settings_window_rect(
                    monitor,
                    dpi,
                    SETTINGS_STYLE,
                    Some(POINT {
                        x: suggested.left,
                        y: suggested.top,
                    }),
                );
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    bounds.left,
                    bounds.top,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                rebuild(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                transform_picker::close();
                super::about::close();
                HOVERED.with(|slot| slot.set(HWND::default()));
                SWATCH_HOVER.with(|slot| slot.set(None));
                let _ = EnumChildWindows(Some(hwnd), Some(destroy_child), LPARAM(0));
                release_font();
                RENDERER.with(|slot| *slot.borrow_mut() = None);
                WINDOW.with(|slot| slot.set(HWND::default()));
                PALETTE.with(|colors| colors.set(None));
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_reflects_horizontal_and_radial_layouts() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 616,
            bottom: 188,
        };
        let horizontal = preview_layout(area, 5, 0, 2, false, 1.0);
        let radial = preview_layout(area, 5, 0, 2, true, 1.0);
        assert!(!horizontal.is_radial);
        assert!(radial.is_radial);
        assert!(radial.inner_radius > 0.0 && radial.outer_radius > radial.inner_radius);
        assert!(
            horizontal.frame.right - horizontal.frame.left
                > horizontal.frame.bottom - horizontal.frame.top
        );
        assert_eq!(
            radial.frame.right - radial.frame.left,
            radial.frame.bottom - radial.frame.top
        );
        assert!(
            horizontal
                .cells
                .windows(2)
                .all(|pair| pair[0].top == pair[1].top)
        );
        assert!(
            radial
                .cells
                .windows(2)
                .any(|pair| pair[0].top != pair[1].top)
        );
        for cell in horizontal.cells.into_iter().chain(radial.cells) {
            assert!(cell.left >= area.left && cell.right <= area.right);
            assert!(cell.top >= area.top && cell.bottom <= area.bottom);
        }
    }

    #[test]
    fn radial_wheel_keeps_every_cell_inside_outer_ring_and_clear_of_hub() {
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            let area = RECT {
                left: 0,
                top: 0,
                right: (616.0 * scale).round() as i32,
                bottom: (188.0 * scale).round() as i32,
            };
            for count in 2..=8 {
                for size_preset in 0..=4 {
                    for mode in 0..=2 {
                        let layout = preview_layout(area, count, size_preset, mode, true, scale);
                        assert!(layout.is_radial);
                        let cx = (layout.frame.left + layout.frame.right) as f32 * 0.5;
                        let cy = (layout.frame.top + layout.frame.bottom) as f32 * 0.5;
                        assert!(layout.frame.left >= area.left);
                        assert!(layout.frame.right <= area.right);
                        assert!(layout.frame.top >= area.top);
                        assert!(layout.frame.bottom <= area.bottom);
                        for cell in &layout.cells {
                            let mx = (cell.left + cell.right) as f32 * 0.5;
                            let my = (cell.top + cell.bottom) as f32 * 0.5;
                            let center_dist = ((mx - cx).powi(2) + (my - cy).powi(2)).sqrt();
                            assert!(
                                center_dist > layout.inner_radius
                                    && center_dist < layout.outer_radius,
                                "cell center dist {center_dist} not inside ring ({}, {})",
                                layout.inner_radius,
                                layout.outer_radius
                            );
                            for (x, y) in [
                                (cell.left as f32, cell.top as f32),
                                (cell.right as f32, cell.top as f32),
                                (cell.left as f32, cell.bottom as f32),
                                (cell.right as f32, cell.bottom as f32),
                            ] {
                                let dist = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
                                assert!(
                                    dist <= layout.outer_radius - 1.5 * scale,
                                    "corner ({x},{y}) exceeded outer_radius {} (dist={dist}) for count={count} size={size_preset} mode={mode} scale={scale}",
                                    layout.outer_radius
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn settings_popup_stays_amoled_black_while_preview_reflects_each_theme_and_backdrop() {
        let popup = amoled_palette();
        assert_eq!(popup.background.r, 0.0);
        assert_eq!(popup.background.g, 0.0);
        assert_eq!(popup.background.b, 0.0);
        assert_eq!(popup.background.a, 1.0);

        let glass_preview = preview_palette(0, false, true, popup, 0);
        let acrylic_preview = preview_palette(4, false, true, popup, 1);
        let glass_on_light = preview_palette(0, false, true, popup, 3);
        let white_preview = preview_palette(2, true, false, popup, 4);
        let black_preview = preview_palette(1, false, false, popup, 0);
        assert!(glass_preview.wedge.a < 0.3);
        assert!(acrylic_preview.wedge.a > glass_preview.wedge.a);
        assert!(
            glass_on_light.ink.r < 0.2,
            "glass on bright backdrop must use dark ink"
        );
        assert_ne!(
            glass_preview.stage_top_left.r,
            acrylic_preview.stage_top_left.r
        );
        assert_eq!(white_preview.wedge.r, 1.0);
        assert_eq!(black_preview.wedge.r, 0.0);
        for combo in 0..5 {
            assert_eq!(size_pref_to_combo(size_combo_to_pref(combo)), combo);
        }
        assert_eq!(size_combo_to_pref(0), 4);
        assert_eq!(size_combo_to_pref(2), 0);
    }

    #[test]
    fn settings_window_scaling_preserves_aspect_ratio_and_avoids_dialog_id_collisions() {
        assert_ne!(ID_ENABLED, IDOK.0 as usize);
        assert_ne!(ID_STARTUP, IDCANCEL.0 as usize);
        let (win_w, win_h, scale) = compute_settings_size(1920, 1032, 24, 58, 144);
        assert!(win_w <= 1920 && win_h <= 1032);
        let client_w = (win_w - 24) as f64;
        let client_h = (win_h - 58) as f64;
        assert!((client_w / f64::from(WIDTH) - scale).abs() < 0.01);
        assert!((client_h / f64::from(HEIGHT) - scale).abs() < 0.01);
    }
}

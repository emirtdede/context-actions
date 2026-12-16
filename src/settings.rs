//! The notification-area icon opens one native settings window.
use super::{
    menu::{self, Preference},
    text,
    toolbar::{ACTIONS, Action, apply_backdrop, draw_icon, glass, solid_background},
};
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::{BST_CHECKED, DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
            HiDpi::*,
            Input::KeyboardAndMouse::GetFocus,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static OWNER: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static PALETTE: Cell<Option<Palette>> = const { Cell::new(None) };
    static FONT: Cell<HFONT> = const { Cell::new(HFONT(std::ptr::null_mut())) };
}

// Win32 SS_OWNERDRAW, for the static preview child.
const PREVIEW_STYLE: WINDOW_STYLE = WINDOW_STYLE(0x000D);

type Label = (&'static str, &'static str);
const FIELDS: &[(Preference, Label, &[Label])] = &[
    (
        Preference::Theme,
        ("Tema", "Theme"),
        &[
            ("Windows Cam", "Windows Glass"),
            ("Siyah", "Black"),
            ("Beyaz", "White"),
            ("Mica", "Mica"),
            ("Acrylic", "Acrylic"),
            ("Gri", "Gray"),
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
            ("Normal", "Normal"),
            ("Küçük", "Small"),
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

pub(super) fn open(owner: HWND) -> windows::core::Result<()> {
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
        let definition = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: class,
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: menu::tray_icon().unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&definition);
        let title = menu::wide(localized((
            "Context Actions · Ayarlar",
            "Context Actions · Settings",
        )));
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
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
        if let Err(error) = populate(hwnd) {
            let _ = DestroyWindow(hwnd);
            return Err(error);
        }
        WINDOW.with(|slot| slot.set(hwnd));
        apply_theme(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        Ok(())
    }
}

fn settings_rect(style: WINDOW_STYLE) -> RECT {
    // SAFETY: Read the work area and DPI for the monitor containing the tray click.
    unsafe {
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let mut dpi = 96;
        let mut vertical = 96;
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical);
        let work = info.rcWork;
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: 620 * dpi as i32 / 96,
            bottom: 506 * dpi as i32 / 96,
        };
        let _ = AdjustWindowRectExForDpi(&mut frame, style, false, WS_EX_CONTROLPARENT, dpi);
        let width = (frame.right - frame.left).min((work.right - work.left).max(500));
        let height = (frame.bottom - frame.top).min((work.bottom - work.top).max(360));
        let x = work.left + ((work.right - work.left - width) / 2).max(0);
        let y = work.top + ((work.bottom - work.top - height) / 2).max(0);
        RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        }
    }
}

fn populate(hwnd: HWND) -> windows::core::Result<()> {
    // SAFETY: Native controls receive valid parent handles and synchronously copied labels.
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let mut bounds = RECT::default();
        GetClientRect(hwnd, &mut bounds)?;
        let scale = (dpi as f64 / 96.0)
            .min(bounds.right as f64 / 620.0)
            .min(bounds.bottom as f64 / 506.0);
        let px = |value: i32| (f64::from(value) * scale).round() as i32;
        let font = CreateFontW(
            -px(14).max(8),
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
                let custom = if (100..108).contains(&id) {
                    Some(ControlFace::Combo)
                } else if id == 1 || id == 2 || (200..208).contains(&id) {
                    Some(ControlFace::Check)
                } else if (3..=5).contains(&id) {
                    Some(ControlFace::Button)
                } else {
                    None
                };
                if let Some(kind) = custom {
                    let _ = SetWindowSubclass(child, Some(themed_control), kind as usize, 0);
                }
                Ok::<HWND, windows::core::Error>(child)
            };
        control(
            w!("STATIC"),
            localized((
                "Değişiklikler otomatik kaydedilir.",
                "Changes are saved automatically.",
            )),
            0,
            WINDOW_STYLE(0),
            (24, 16, 570, 22),
        )?;
        for (index, &(pref, label, choices)) in FIELDS.iter().enumerate() {
            let x = 24 + 294 * (index % 2) as i32;
            let y = 46 + 54 * (index / 2) as i32;
            control(
                w!("STATIC"),
                localized(label),
                0,
                WINDOW_STYLE(0),
                (x, y, 278, 19),
            )?;
            let list = control(
                w!("COMBOBOX"),
                "",
                100 + index,
                WS_TABSTOP
                    | WS_VSCROLL
                    | WINDOW_STYLE((CBS_DROPDOWNLIST | CBS_HASSTRINGS | CBS_OWNERDRAWFIXED) as u32),
                (x, y + 20, 278, 280),
            )?;
            let options = choices.iter().copied().chain(
                (index == FIELDS.len() - 1)
                    .then_some(text::TRANSFORMS)
                    .into_iter()
                    .flatten()
                    .map(|&(_, tr, en)| (tr, en)),
            );
            for option in options {
                let text = menu::wide(localized(option));
                SendMessageW(
                    list,
                    CB_ADDSTRING,
                    None,
                    Some(LPARAM(text.as_ptr() as isize)),
                );
            }
            SendMessageW(list, CB_SETCURSEL, Some(WPARAM(pref.get())), None);
        }
        control(
            w!("STATIC"),
            localized(("Görünen işlemler", "Visible actions")),
            0,
            WINDOW_STYLE(0),
            (24, 268, 275, 20),
        )?;
        let check = WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32);
        for (index, action) in ACTIONS.into_iter().enumerate() {
            let x = 24 + 147 * (index % 4) as i32;
            let y = 292 + 23 * (index / 4) as i32;
            let item = control(
                w!("BUTTON"),
                action.label(menu::tr(), false),
                200 + index,
                check,
                (x, y, 139, 21),
            )?;
            set_check(item, menu::visible(index));
        }
        control(
            w!("STATIC"),
            localized(("Araç çubuğu önizlemesi", "Toolbar preview")),
            0,
            WINDOW_STYLE(0),
            (24, 346, 465, 19),
        )?;
        control(w!("STATIC"), "", 300, PREVIEW_STYLE, (24, 370, 572, 57))?;
        let enabled = control(
            w!("BUTTON"),
            localized(("Etkin", "Enabled")),
            1,
            check,
            (24, 436, 126, 22),
        )?;
        set_check(
            enabled,
            menu::ENABLED.load(std::sync::atomic::Ordering::Relaxed),
        );
        let startup = control(
            w!("BUTTON"),
            localized(("Windows ile başlat", "Start with Windows")),
            2,
            check,
            (157, 436, 250, 22),
        )?;
        set_check(startup, menu::has_startup_entry());
        control(
            w!("BUTTON"),
            localized(("Varsayılanları yükle", "Restore defaults")),
            3,
            WS_TABSTOP,
            (24, 468, 172, 26),
        )?;
        control(
            w!("BUTTON"),
            localized(("Hakkında", "About")),
            4,
            WS_TABSTOP,
            (394, 468, 96, 26),
        )?;
        control(
            w!("BUTTON"),
            localized(("Çıkış", "Exit app")),
            5,
            WS_TABSTOP,
            (498, 468, 98, 26),
        )?;
    }
    Ok(())
}

unsafe fn set_check(hwnd: HWND, checked: bool) {
    // SAFETY: hwnd is a native check box on the current UI thread.
    unsafe { SendMessageW(hwnd, BM_SETCHECK, Some(WPARAM(usize::from(checked))), None) };
}

fn rebuild(hwnd: HWND) {
    // SAFETY: Enumerate and destroy only this owned window's controls, replacing their font.
    unsafe {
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
        // SAFETY: All child controls have been destroyed before their owned font is released.
        let _ = unsafe { DeleteObject(font.into()) };
    }
}

pub(super) fn dispatch(message: &mut MSG) -> bool {
    let hwnd = WINDOW.with(Cell::get);
    // SAFETY: The settings HWND and the message are owned by the current message loop.
    !hwnd.is_invalid() && unsafe { IsDialogMessageW(hwnd, message).as_bool() }
}

#[derive(Clone, Copy)]
struct Palette {
    background: COLORREF,
    text: COLORREF,
    control: COLORREF,
    preview: COLORREF,
}

fn system_palette() -> Palette {
    // SAFETY: Read system colors without modifying Windows settings.
    unsafe {
        Palette {
            background: COLORREF(GetSysColor(COLOR_WINDOW)),
            text: COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
            control: COLORREF(GetSysColor(COLOR_WINDOW)),
            preview: COLORREF(GetSysColor(COLOR_BTNFACE)),
        }
    }
}

fn palette() -> Palette {
    PALETTE.with(|colors| colors.get().unwrap_or_else(system_palette))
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
        let theme = Preference::Theme.get();
        let light = menu::light_surface();
        let transparent = !high_contrast && glass::transparency_enabled();
        let material = match (transparent, theme) {
            (true, 0 | 4) => DWMSBT_TRANSIENTWINDOW,
            (true, 3) => DWMSBT_MAINWINDOW,
            _ => DWMSBT_NONE,
        };
        let dark_title = i32::from(!high_contrast && !light);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_title as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        let glass = apply_backdrop(hwnd, material);
        let colors = if high_contrast {
            system_palette()
        } else {
            Palette {
                background: if glass {
                    COLORREF(0)
                } else {
                    solid_background(theme, light)
                },
                text: if light {
                    COLORREF(0x181818)
                } else {
                    COLORREF(0xF5F5F5)
                },
                control: if light {
                    COLORREF(0xF8F8F8)
                } else {
                    COLORREF(0x343434)
                },
                preview: if light {
                    COLORREF(0xEDEDED)
                } else {
                    COLORREF(0x282828)
                },
            }
        };
        PALETTE.with(|palette| palette.set(Some(colors)));
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
        );
    }
}

fn invalidate_preview(hwnd: HWND) {
    // SAFETY: The preview is an owned standard static child window.
    if let Ok(preview) = unsafe { GetDlgItem(Some(hwnd), 300) } {
        let _ = unsafe { InvalidateRect(Some(preview), None, true) };
    }
}

fn brush(dc: HDC, color: COLORREF) -> HBRUSH {
    // SAFETY: The stock brush is never deleted; its color is scoped to this DC.
    unsafe {
        let _ = SetDCBrushColor(dc, color);
        HBRUSH(GetStockObject(DC_BRUSH).0)
    }
}

fn draw_preview(item: &DRAWITEMSTRUCT) {
    let colors = palette();
    let format = DT_VCENTER | DT_SINGLELINE | DT_CENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    let actions: Vec<_> = ACTIONS
        .into_iter()
        .enumerate()
        .filter(|&(index, action)| {
            menu::visible(index) && (action != Action::Translate || !menu::visible(7))
        })
        .map(|(_, action)| action)
        .collect();
    let area = item.rcItem;
    let dc = item.hDC;
    // SAFETY: DRAWITEMSTRUCT and its DC are valid during WM_DRAWITEM.
    unsafe {
        FillRect(dc, &area, brush(dc, colors.preview));
        let old_font = SelectObject(dc, FONT.with(Cell::get).into());
        let _ = SetBkMode(dc, TRANSPARENT);
        let _ = SetTextColor(dc, colors.text);
        if actions.is_empty() {
            let mut message: Vec<_> = localized(("Görünür işlem yok", "No visible actions"))
                .encode_utf16()
                .collect();
            let mut bounds = area;
            DrawTextW(dc, &mut message, &mut bounds, format);
        } else {
            let step = (area.right - area.left - 8) / actions.len() as i32;
            let mode = Preference::Content.get();
            let pen = CreatePen(PS_SOLID, 1, colors.text);
            let old_pen = SelectObject(dc, pen.into());
            for (index, action) in actions.into_iter().enumerate() {
                let left = area.left + 4 + step * index as i32;
                let mut bounds = RECT {
                    left,
                    top: area.top + 4,
                    right: left + step - 1,
                    bottom: area.bottom - 4,
                };
                FillRect(dc, &bounds, brush(dc, colors.control));
                if mode != 2 {
                    let y = if mode == 1 {
                        (bounds.top + bounds.bottom - 20) / 2
                    } else {
                        bounds.top + 3
                    };
                    draw_icon(dc, action, false, left + (step - 20) / 2, y, |value| value);
                }
                if mode != 1 {
                    if mode == 0 {
                        bounds.top += 22;
                    }
                    let mut label: Vec<_> =
                        action.label(menu::tr(), false).encode_utf16().collect();
                    DrawTextW(dc, &mut label, &mut bounds, format);
                }
            }
            let _ = SelectObject(dc, old_pen);
            let _ = DeleteObject(pen.into());
        }
        let _ = SelectObject(dc, old_font);
    }
}

#[derive(Clone, Copy)]
#[repr(usize)]
enum ControlFace {
    Combo = 1,
    Check,
    Button,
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
            WM_NCDESTROY => {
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
                        | WM_KEYDOWN
                        | WM_KEYUP
                        | BM_SETCHECK
                        | BM_SETSTATE
                        | CB_SETCURSEL
                        | CB_SHOWDROPDOWN
                ) {
                    let _ = InvalidateRect(Some(hwnd), None, false);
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
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let px = |value: i32| (value * dpi / 96).max(1);
        let labeled = id != ControlFace::Combo as usize;
        let check = id == ControlFace::Check as usize;
        let state = if labeled {
            SendMessageW(hwnd, BM_GETSTATE, None, None).0
        } else {
            0
        };
        let focused = GetFocus() == hwnd;
        let selected = state & BST_CHECKED.0 as isize != 0;
        let pressed = state & BST_PUSHED as isize != 0;
        let accent = COLORREF(GetSysColor(COLOR_HIGHLIGHT));
        let outline = if focused {
            accent
        } else if menu::light_surface() {
            COLORREF(0x929292)
        } else {
            COLORREF(0x6A6A6A)
        };
        FillRect(dc, &bounds, brush(dc, colors.background));
        let mut label_rect = bounds;
        let style = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        let label = if labeled {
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
        if check {
            let edge = px(14);
            let top = (bounds.bottom - edge) / 2;
            let box_rect = RECT {
                left: px(1),
                top,
                right: px(1) + edge,
                bottom: top + edge,
            };
            round_surface(
                dc,
                box_rect,
                px(4),
                if selected { accent } else { colors.control },
                outline,
            );
            if selected {
                let mark = [
                    POINT {
                        x: box_rect.left + px(3),
                        y: top + px(7),
                    },
                    POINT {
                        x: box_rect.left + px(6),
                        y: top + px(10),
                    },
                    POINT {
                        x: box_rect.left + px(11),
                        y: top + px(4),
                    },
                ];
                let pen = CreatePen(PS_SOLID, px(2), COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)));
                let old = SelectObject(dc, pen.into());
                let _ = Polyline(dc, &mark);
                let _ = SelectObject(dc, old);
                let _ = DeleteObject(pen.into());
            }
            label_rect.left += px(23);
        } else {
            bounds.right -= 1;
            bounds.bottom -= 1;
            round_surface(
                dc,
                bounds,
                px(9),
                if pressed {
                    colors.preview
                } else {
                    colors.control
                },
                outline,
            );
            if !labeled {
                let x = bounds.right - px(13);
                let y = bounds.bottom / 2;
                let pen = CreatePen(PS_SOLID, px(1), colors.text);
                let old = SelectObject(dc, pen.into());
                let _ = Polyline(
                    dc,
                    &[
                        POINT {
                            x: x - px(4),
                            y: y - px(2),
                        },
                        POINT { x, y: y + px(2) },
                        POINT {
                            x: x + px(4),
                            y: y - px(2),
                        },
                    ],
                );
                let _ = SelectObject(dc, old);
                let _ = DeleteObject(pen.into());
                label_rect.right -= px(25);
            }
            label_rect.left += px(9);
        }
        let alignment = if labeled && !check {
            DT_CENTER
        } else {
            DT_LEFT
        };
        draw_control_text(dc, label, label_rect, colors.text, style | alignment);
    }
}

fn round_surface(dc: HDC, bounds: RECT, radius: i32, fill: COLORREF, outline: COLORREF) {
    // SAFETY: The DC is active; the temporary pen is restored before deletion.
    unsafe {
        let fill = brush(dc, fill);
        let pen = CreatePen(PS_SOLID, 1, outline);
        let old_pen = SelectObject(dc, pen.into());
        let old_brush = SelectObject(dc, fill.into());
        let _ = RoundRect(
            dc,
            bounds.left,
            bounds.top,
            bounds.right,
            bounds.bottom,
            radius,
            radius,
        );
        let _ = SelectObject(dc, old_brush);
        let _ = SelectObject(dc, old_pen);
        let _ = DeleteObject(pen.into());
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

fn draw_control_text(
    dc: HDC,
    mut label: Vec<u16>,
    mut bounds: RECT,
    color: COLORREF,
    style: DRAW_TEXT_FORMAT,
) {
    // SAFETY: The label buffer and DC live throughout DrawTextW.
    unsafe {
        let old_font = SelectObject(dc, FONT.with(Cell::get).into());
        let _ = SetBkMode(dc, TRANSPARENT);
        let _ = SetTextColor(dc, color);
        DrawTextW(dc, &mut label, &mut bounds, style);
        let _ = SelectObject(dc, old_font);
    }
}

fn draw_option(item: &DRAWITEMSTRUCT) {
    let colors = palette();
    let dc = item.hDC;
    let mut bounds = item.rcItem;
    let mut background = colors.control;
    let mut color = colors.text;
    // SAFETY: The owning combo box provides a live painting DC and item identifier.
    unsafe {
        if item.itemState.0 & ODS_SELECTED.0 != 0 {
            background = COLORREF(GetSysColor(COLOR_HIGHLIGHT));
            color = COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT));
        }
        FillRect(dc, &bounds, brush(dc, background));
        if let Some(label) = option_label(item.hwndItem, item.itemID as usize) {
            bounds.left += 8;
            bounds.right -= 4;
            draw_control_text(
                dc,
                label,
                bounds,
                color,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }
        if item.itemState.0 & ODS_FOCUS.0 != 0 {
            let _ = DrawFocusRect(dc, &item.rcItem);
        }
    }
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
                        pref.set(selected as usize);
                        if id == 101 {
                            rebuild(hwnd);
                        } else if id == 100 {
                            apply_theme(hwnd);
                        } else {
                            invalidate_preview(hwnd);
                        }
                    }
                } else if notification == BN_CLICKED as usize {
                    match id {
                        1 => {
                            menu::ENABLED.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
                        }
                        2 => {
                            menu::toggle_startup(hwnd, menu::has_startup_entry());
                            set_check(HWND(lp.0 as _), menu::has_startup_entry());
                        }
                        3 => {
                            menu::restore_defaults(hwnd);
                            rebuild(hwnd);
                        }
                        4 => {
                            MessageBoxW(
                                Some(hwnd),
                                w!("Context Actions 1.0.0\nVellium Teknoloji A.Ş."),
                                w!("Context Actions"),
                                MB_OK,
                            );
                        }
                        5 => OWNER.with(|owner| {
                            let _ = PostMessageW(Some(owner.get()), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }),
                        200..=207 => {
                            menu::toggle_visibility(id - 200);
                            set_check(HWND(lp.0 as _), menu::visible(id - 200));
                            invalidate_preview(hwnd);
                        }
                        _ => {}
                    }
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let dc = HDC(wp.0 as _);
                let mut bounds = RECT::default();
                if GetClientRect(hwnd, &mut bounds).is_ok() {
                    FillRect(dc, &bounds, brush(dc, palette().background));
                }
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let dc = HDC(wp.0 as _);
                let colors = palette();
                let background = if matches!(message, WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX) {
                    colors.control
                } else {
                    colors.background
                };
                let _ = SetTextColor(dc, colors.text);
                let _ = SetBkColor(dc, background);
                LRESULT(brush(dc, background).0 as isize)
            }
            WM_MEASUREITEM if (100..108).contains(&wp.0) => {
                let measure = &mut *(lp.0 as *mut MEASUREITEMSTRUCT);
                measure.itemHeight = 20 * GetDpiForWindow(hwnd).max(96) / 96;
                LRESULT(1)
            }
            WM_DRAWITEM if (100..108).contains(&wp.0) => {
                draw_option(&*(lp.0 as *const DRAWITEMSTRUCT));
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
                let bounds = &*(lp.0 as *const RECT);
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
                let _ = EnumChildWindows(Some(hwnd), Some(destroy_child), LPARAM(0));
                release_font();
                WINDOW.with(|slot| slot.set(HWND::default()));
                PALETTE.with(|colors| colors.set(None));
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wp, lp),
        }
    }
}

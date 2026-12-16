//! AMOLED black multi-select and reorderable Transform manager dialog with a minimal Direct2D scrollbar.
use super::{menu, text};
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
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
                TrackMouseEvent, VIRTUAL_KEY, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_MENU,
                VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

const LOGICAL_W: i32 = 468;
const LOGICAL_H: i32 = 540;
const LIST_LEFT: f32 = 16.0;
const LIST_TOP: f32 = 60.0;
const LIST_RIGHT: f32 = 452.0;
const LIST_BOTTOM: f32 = 482.0;
const ROW_H: f32 = 34.0;
const SCROLLBAR_W: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    SelectAll,
    ResetOrder,
    Done,
    RowToggle(usize),
    RowUp(usize),
    RowDown(usize),
    Thumb,
    Track,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusTarget {
    SelectAll,
    ResetOrder,
    List(usize),
    Done,
}

#[derive(Default)]
struct State {
    owner: HWND,
    scale: f32,
    scroll: f32,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    focus: Option<FocusTarget>,
    last_row: usize,
    dragging: bool,
    drag_offset_y: f32,
    on_change_msg: u32,
}

thread_local! {
    static DIALOG: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static STATE: RefCell<State> = RefCell::new(State::default());
    static PAINTER: RefCell<Option<DialogPainter>> = const { RefCell::new(None) };
}

pub(super) fn open(owner: HWND, notify_msg: u32) {
    // SAFETY: All Win32 handles stay on the UI thread.
    unsafe {
        let existing = DIALOG.with(Cell::get);
        if !existing.is_invalid() {
            let _ = ShowWindow(existing, SW_RESTORE);
            let _ = SetForegroundWindow(existing);
            let _ = InvalidateRect(Some(existing), None, false);
            return;
        }
        let Ok(module_handle) = GetModuleHandleW(None) else {
            return;
        };
        let module = HINSTANCE(module_handle.0);
        let class = w!("ContextActionsNativeTransforms");
        let big_icon = menu::app_icon_large().unwrap_or_default();
        let small_icon = menu::titlebar_icon().unwrap_or_default();
        let definition = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(dialog_proc),
            hInstance: module,
            lpszClassName: class,
            hbrBackground: HBRUSH::default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: big_icon,
            hIconSm: small_icon,
            ..Default::default()
        };
        RegisterClassExW(&definition);
        let dpi = GetDpiForWindow(owner).max(96);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let mut owner_rc = RECT::default();
        let _ = GetWindowRect(owner, &mut owner_rc);
        let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        let mut mon_info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(monitor, &mut mon_info).as_bool() {
            mon_info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };
        let mut chrome = RECT::default();
        let _ = AdjustWindowRectExForDpi(&mut chrome, style, false, WINDOW_EX_STYLE(0), dpi);
        let chrome_w = (chrome.right - chrome.left).max(0);
        let chrome_h = (chrome.bottom - chrome.top).max(0);
        let avail_w = (work.right - work.left - chrome_w - 16).max(240) as f32;
        let avail_h = (work.bottom - work.top - chrome_h - 16).max(240) as f32;
        let scale = (dpi as f32 / 96.0)
            .min(avail_w / LOGICAL_W as f32)
            .min(avail_h / LOGICAL_H as f32)
            .max(0.5);
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: (LOGICAL_W as f32 * scale).round() as i32,
            bottom: (LOGICAL_H as f32 * scale).round() as i32,
        };
        let _ = AdjustWindowRectExForDpi(&mut frame, style, false, WINDOW_EX_STYLE(0), dpi);
        let win_w = frame.right - frame.left;
        let win_h = frame.bottom - frame.top;
        let x = (owner_rc.left + ((owner_rc.right - owner_rc.left - win_w) / 2))
            .clamp(work.left, (work.right - win_w).max(work.left));
        let y = (owner_rc.top + ((owner_rc.bottom - owner_rc.top - win_h) / 2))
            .clamp(work.top, (work.bottom - win_h).max(work.top));
        let title = menu::wide(if menu::tr() {
            "Dönüştür seçenekleri"
        } else {
            "Transform options"
        });
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.owner = owner;
            st.scale = scale;
            st.scroll = 0.0;
            st.hover = None;
            st.pressed = None;
            st.focus = None;
            st.last_row = 0;
            st.dragging = false;
            st.on_change_msg = notify_msg;
        });
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(title.as_ptr()),
            style,
            x,
            y,
            win_w,
            win_h,
            Some(owner),
            None,
            Some(module),
            None,
        ) else {
            return;
        };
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
        apply_window_chrome(hwnd);
        DIALOG.with(|slot| slot.set(hwnd));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

fn high_contrast_enabled() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: Standard read-only SPI_GETHIGHCONTRAST query.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some((&mut contrast as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

unsafe fn apply_window_chrome(hwnd: HWND) {
    let hc = high_contrast_enabled();
    let dark = i32::from(!hc);
    // SAFETY: Applies DWM dark/AMOLED chrome attributes strictly to our owned dialog HWND.
    unsafe {
        let small_icon = menu::titlebar_icon().unwrap_or_default();
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(small_icon.0 as isize)),
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        let (caption, border, text_c) = if hc {
            (
                COLORREF(DWMWA_COLOR_DEFAULT),
                COLORREF(DWMWA_COLOR_DEFAULT),
                COLORREF(DWMWA_COLOR_DEFAULT),
            )
        } else {
            (
                COLORREF(0x0000_0000),
                COLORREF(0x0024_1E1E),
                COLORREF(0x00F7_F5F5),
            )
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
            (&text_c as *const COLORREF).cast(),
            size_of::<COLORREF>() as u32,
        );
    }
}

fn ensure_row_visible(scroll: f32, pos: usize) -> f32 {
    let row_top = 6.0 + pos as f32 * ROW_H;
    let row_bottom = row_top + ROW_H;
    let view_h = LIST_BOTTOM - LIST_TOP;
    if row_top < scroll {
        row_top.clamp(0.0, max_scroll())
    } else if row_bottom > scroll + view_h {
        (row_bottom - view_h).clamp(0.0, max_scroll())
    } else {
        scroll
    }
}

pub(super) fn close() {
    let hwnd = DIALOG.with(Cell::get);
    if !hwnd.is_invalid() {
        // SAFETY: Closes only our owned dialog HWND on the UI thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn max_scroll() -> f32 {
    let content_h = menu::TRANSFORM_COUNT as f32 * ROW_H + 12.0;
    let viewport_h = LIST_BOTTOM - LIST_TOP;
    (content_h - viewport_h).max(0.0)
}

fn thumb_metrics(scroll: f32) -> (f32, f32, f32, f32) {
    let track_top = LIST_TOP + 6.0;
    let track_bottom = LIST_BOTTOM - 6.0;
    let track_h = (track_bottom - track_top).max(1.0);
    let content_h = menu::TRANSFORM_COUNT as f32 * ROW_H + 12.0;
    let viewport_h = LIST_BOTTOM - LIST_TOP;
    let thumb_h = ((viewport_h / content_h.max(1.0)) * track_h).clamp(28.0, track_h);
    let max_s = max_scroll();
    let ratio = if max_s > 0.0 {
        (scroll / max_s).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let thumb_top = track_top + ratio * (track_h - thumb_h);
    (track_top, track_bottom, thumb_top, thumb_h)
}

fn select_all_rect() -> D2D_RECT_F {
    rect(236.0, 18.0, 346.0, 44.0)
}

fn reset_order_rect() -> D2D_RECT_F {
    rect(354.0, 18.0, 452.0, 44.0)
}

fn done_rect() -> D2D_RECT_F {
    rect(364.0, 496.0, 452.0, 526.0)
}

fn row_rects(pos: usize, scroll: f32) -> (D2D_RECT_F, D2D_RECT_F, D2D_RECT_F) {
    let top = LIST_TOP + 6.0 + pos as f32 * ROW_H - scroll;
    let bottom = top + ROW_H;
    let row = rect(LIST_LEFT + 6.0, top, LIST_RIGHT - SCROLLBAR_W - 4.0, bottom);
    let btn_size = 24.0;
    let btn_top = top + (ROW_H - btn_size) * 0.5;
    let down = rect(
        row.right - btn_size - 4.0,
        btn_top,
        row.right - 4.0,
        btn_top + btn_size,
    );
    let up = rect(
        down.left - btn_size - 4.0,
        btn_top,
        down.left - 4.0,
        btn_top + btn_size,
    );
    (row, up, down)
}

fn contains(r: D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn hit_test(lx: f32, ly: f32, scroll: f32) -> Option<Hit> {
    if contains(select_all_rect(), lx, ly) {
        return Some(Hit::SelectAll);
    }
    if contains(reset_order_rect(), lx, ly) {
        return Some(Hit::ResetOrder);
    }
    if contains(done_rect(), lx, ly) {
        return Some(Hit::Done);
    }
    if (LIST_LEFT..=LIST_RIGHT).contains(&lx) && (LIST_TOP..=LIST_BOTTOM).contains(&ly) {
        let sb_left = LIST_RIGHT - SCROLLBAR_W;
        if lx >= sb_left {
            let (_, _, thumb_top, thumb_h) = thumb_metrics(scroll);
            if ly >= thumb_top && ly <= thumb_top + thumb_h {
                return Some(Hit::Thumb);
            }
            return Some(Hit::Track);
        }
        for pos in 0..menu::TRANSFORM_COUNT {
            let (row, up, down) = row_rects(pos, scroll);
            if row.bottom < LIST_TOP || row.top > LIST_BOTTOM {
                continue;
            }
            if contains(up, lx, ly) {
                return Some(Hit::RowUp(pos));
            }
            if contains(down, lx, ly) {
                return Some(Hit::RowDown(pos));
            }
            if contains(row, lx, ly) {
                return Some(Hit::RowToggle(pos));
            }
        }
    }
    None
}

fn notify_owner() {
    STATE.with(|s| {
        let st = s.borrow();
        if !st.owner.is_invalid() && st.on_change_msg != 0 {
            // SAFETY: Posts notification message to our live settings owner window.
            unsafe {
                let _ = PostMessageW(Some(st.owner), st.on_change_msg, WPARAM(0), LPARAM(0));
            }
        }
    });
}

extern "system" fn dialog_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: Handles messages solely for our owned transform picker HWND.
    unsafe {
        match message {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut bounds = RECT::default();
                let mut recreated = false;
                if GetClientRect(hwnd, &mut bounds).is_ok() {
                    let scale = ((bounds.right - bounds.left) as f32 / LOGICAL_W as f32)
                        .min((bounds.bottom - bounds.top) as f32 / LOGICAL_H as f32)
                        .max(0.5);
                    let (scroll, hover, pressed, focus, dragging) = STATE.with(|s| {
                        let mut st = s.borrow_mut();
                        st.scale = scale;
                        (st.scroll, st.hover, st.pressed, st.focus, st.dragging)
                    });
                    PAINTER.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        if slot.is_none() {
                            *slot = DialogPainter::new().ok();
                        }
                        if let Some(painter) = slot.as_mut() {
                            recreated = painter
                                .paint(dc, bounds, scale, scroll, hover, pressed, focus, dragging);
                        }
                    });
                }
                let _ = EndPaint(hwnd, &ps);
                if recreated {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
                let interactive = STATE.with(|s| {
                    matches!(
                        s.borrow().hover,
                        Some(
                            Hit::SelectAll
                                | Hit::ResetOrder
                                | Hit::Done
                                | Hit::RowToggle(_)
                                | Hit::RowUp(_)
                                | Hit::RowDown(_)
                        )
                    )
                });
                let cursor_id = if interactive { IDC_HAND } else { IDC_ARROW };
                if let Ok(cursor) = LoadCursorW(None, cursor_id) {
                    SetCursor(Some(cursor));
                }
                LRESULT(1)
            }
            WM_MOUSEMOVE => {
                let px = i32::from((lp.0 & 0xffff) as i16) as f32;
                let py = i32::from(((lp.0 >> 16) & 0xffff) as i16) as f32;
                let changed = STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    let scale = st.scale.max(0.5);
                    let lx = px / scale;
                    let ly = py / scale;
                    if st.dragging {
                        let (track_top, track_bottom, _, thumb_h) = thumb_metrics(st.scroll);
                        let range = (track_bottom - track_top - thumb_h).max(1.0);
                        let new_top =
                            (ly - st.drag_offset_y).clamp(track_top, track_bottom - thumb_h);
                        let next_scroll = ((new_top - track_top) / range) * max_scroll();
                        if (next_scroll - st.scroll).abs() > 0.1 {
                            st.scroll = next_scroll;
                            return true;
                        }
                        return false;
                    }
                    let next_hover = hit_test(lx, ly, st.scroll);
                    if next_hover != st.hover {
                        st.hover = next_hover;
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut track);
                        return true;
                    }
                    false
                });
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let changed = STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    if st.hover.is_some() && !st.dragging {
                        st.hover = None;
                        return true;
                    }
                    false
                });
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) as i16) as f32 / 120.0;
                let changed = STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    let next = (st.scroll - delta * ROW_H * 2.0).clamp(0.0, max_scroll());
                    if (next - st.scroll).abs() > 0.1 {
                        st.scroll = next;
                        return true;
                    }
                    false
                });
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let px = i32::from((lp.0 & 0xffff) as i16) as f32;
                let py = i32::from(((lp.0 >> 16) & 0xffff) as i16) as f32;
                let hit = STATE.with(|s| {
                    let st = s.borrow();
                    let scale = st.scale.max(0.5);
                    hit_test(px / scale, py / scale, st.scroll)
                });
                match hit {
                    Some(Hit::Thumb) => {
                        STATE.with(|s| {
                            let mut st = s.borrow_mut();
                            let ly = py / st.scale.max(0.5);
                            let (_, _, thumb_top, _) = thumb_metrics(st.scroll);
                            st.dragging = true;
                            st.drag_offset_y = ly - thumb_top;
                        });
                        SetCapture(hwnd);
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    Some(Hit::Track) => {
                        STATE.with(|s| {
                            let mut st = s.borrow_mut();
                            let ly = py / st.scale.max(0.5);
                            let (track_top, track_bottom, _, thumb_h) = thumb_metrics(st.scroll);
                            let range = (track_bottom - track_top - thumb_h).max(1.0);
                            let target =
                                (ly - thumb_h * 0.5).clamp(track_top, track_bottom - thumb_h);
                            st.scroll = ((target - track_top) / range) * max_scroll();
                        });
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    Some(Hit::SelectAll) => {
                        STATE.with(|s| s.borrow_mut().pressed = Some(Hit::SelectAll));
                        SetCapture(hwnd);
                        let changed = if menu::all_transforms_selected() {
                            menu::clear_all_transforms()
                        } else {
                            menu::select_all_transforms()
                        };
                        if changed {
                            notify_owner();
                        }
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    Some(Hit::ResetOrder) => {
                        if !menu::is_default_transform_order() {
                            STATE.with(|s| s.borrow_mut().pressed = Some(Hit::ResetOrder));
                            SetCapture(hwnd);
                            if menu::reset_transform_order() {
                                notify_owner();
                            }
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                    Some(Hit::Done) => {
                        let _ = DestroyWindow(hwnd);
                    }
                    Some(Hit::RowToggle(pos)) => {
                        let order = menu::transform_order();
                        if let Some(&idx) = order.get(pos)
                            && menu::toggle_transform(usize::from(idx))
                        {
                            notify_owner();
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                    Some(Hit::RowUp(pos)) if menu::move_transform(pos, -1).is_some() => {
                        STATE.with(|s| s.borrow_mut().pressed = Some(Hit::RowUp(pos)));
                        SetCapture(hwnd);
                        notify_owner();
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    Some(Hit::RowDown(pos)) if menu::move_transform(pos, 1).is_some() => {
                        STATE.with(|s| s.borrow_mut().pressed = Some(Hit::RowDown(pos)));
                        SetCapture(hwnd);
                        notify_owner();
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let px = i32::from((lp.0 & 0xffff) as i16) as f32;
                let py = i32::from(((lp.0 >> 16) & 0xffff) as i16) as f32;
                let (was_dragging, was_pressed, hover_changed) = STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    let was_d = st.dragging;
                    let was_p = st.pressed.take().is_some();
                    st.dragging = false;
                    let scale = st.scale.max(0.5);
                    let next_hover = hit_test(px / scale, py / scale, st.scroll);
                    let h_changed = st.hover != next_hover;
                    st.hover = next_hover;
                    (was_d, was_p, h_changed)
                });
                if was_dragging || was_pressed {
                    let _ = ReleaseCapture();
                }
                if was_dragging || was_pressed || hover_changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                let changed = STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    let was_d = st.dragging;
                    let was_p = st.pressed.take().is_some();
                    let was_h = st.hover.take().is_some();
                    st.dragging = false;
                    was_d || was_p || was_h
                });
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let key = VIRTUAL_KEY(wp.0 as u16);
                let alt_down = message == WM_SYSKEYDOWN
                    || (GetKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0;
                if message == WM_SYSKEYDOWN && !matches!(key, VK_UP | VK_DOWN) {
                    return DefWindowProcW(hwnd, message, wp, lp);
                }
                match key {
                    VK_ESCAPE => {
                        let _ = DestroyWindow(hwnd);
                    }
                    VK_TAB => {
                        let backward = (GetKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0;
                        let can_reset = !menu::is_default_transform_order();
                        STATE.with(|s| {
                            let mut st = s.borrow_mut();
                            let row = st.last_row.min(menu::TRANSFORM_COUNT - 1);
                            let mut order = Vec::with_capacity(4);
                            order.push(FocusTarget::SelectAll);
                            if can_reset {
                                order.push(FocusTarget::ResetOrder);
                            }
                            order.push(FocusTarget::List(row));
                            order.push(FocusTarget::Done);
                            let cur_idx = st.focus.and_then(|f| match f {
                                FocusTarget::List(_) => {
                                    order.iter().position(|t| matches!(t, FocusTarget::List(_)))
                                }
                                other => order.iter().position(|&t| t == other),
                            });
                            let next_idx = match cur_idx {
                                Some(idx) if backward => {
                                    if idx == 0 {
                                        order.len() - 1
                                    } else {
                                        idx - 1
                                    }
                                }
                                Some(idx) => (idx + 1) % order.len(),
                                None if backward => order.len() - 1,
                                None => 0,
                            };
                            let next_focus = order[next_idx];
                            st.focus = Some(next_focus);
                            if let FocusTarget::List(r) = next_focus {
                                st.scroll = ensure_row_visible(st.scroll, r);
                            }
                        });
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    VK_DOWN => {
                        let mut reordered = false;
                        STATE.with(|s| {
                            let mut st = s.borrow_mut();
                            let cur_row = match st.focus {
                                Some(FocusTarget::List(r)) => Some(r),
                                _ => None,
                            };
                            let cur = cur_row.unwrap_or(st.last_row);
                            if alt_down {
                                if let Some(next) = menu::move_transform(cur, 1) {
                                    st.focus = Some(FocusTarget::List(next));
                                    st.last_row = next;
                                    st.scroll = ensure_row_visible(st.scroll, next);
                                    reordered = true;
                                }
                            } else {
                                let next = if cur_row.is_none() {
                                    cur.min(menu::TRANSFORM_COUNT - 1)
                                } else {
                                    (cur + 1).min(menu::TRANSFORM_COUNT - 1)
                                };
                                st.focus = Some(FocusTarget::List(next));
                                st.last_row = next;
                                st.scroll = ensure_row_visible(st.scroll, next);
                            }
                        });
                        if reordered {
                            notify_owner();
                        }
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    VK_UP => {
                        let mut reordered = false;
                        STATE.with(|s| {
                            let mut st = s.borrow_mut();
                            let cur = match st.focus {
                                Some(FocusTarget::List(r)) => r,
                                _ => st.last_row,
                            };
                            if alt_down {
                                if let Some(next) = menu::move_transform(cur, -1) {
                                    st.focus = Some(FocusTarget::List(next));
                                    st.last_row = next;
                                    st.scroll = ensure_row_visible(st.scroll, next);
                                    reordered = true;
                                }
                            } else {
                                let next = cur.saturating_sub(1);
                                st.focus = Some(FocusTarget::List(next));
                                st.last_row = next;
                                st.scroll = ensure_row_visible(st.scroll, next);
                            }
                        });
                        if reordered {
                            notify_owner();
                        }
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    VK_SPACE | VK_RETURN => {
                        let target = STATE.with(|s| s.borrow().focus);
                        match target {
                            Some(FocusTarget::SelectAll) => {
                                let changed = if menu::all_transforms_selected() {
                                    menu::clear_all_transforms()
                                } else {
                                    menu::select_all_transforms()
                                };
                                if changed {
                                    notify_owner();
                                    let _ = InvalidateRect(Some(hwnd), None, false);
                                }
                            }
                            Some(FocusTarget::ResetOrder) => {
                                if !menu::is_default_transform_order()
                                    && menu::reset_transform_order()
                                {
                                    STATE.with(|s| {
                                        s.borrow_mut().focus = Some(FocusTarget::SelectAll)
                                    });
                                    notify_owner();
                                    let _ = InvalidateRect(Some(hwnd), None, false);
                                }
                            }
                            Some(FocusTarget::Done) => {
                                let _ = DestroyWindow(hwnd);
                            }
                            Some(FocusTarget::List(pos)) => {
                                let order = menu::transform_order();
                                if let Some(&idx) = order.get(pos)
                                    && menu::toggle_transform(usize::from(idx))
                                {
                                    notify_owner();
                                    let _ = InvalidateRect(Some(hwnd), None, false);
                                }
                            }
                            None if key == VK_RETURN => {
                                let _ = DestroyWindow(hwnd);
                            }
                            None => {}
                        }
                    }
                    VK_HOME => {
                        STATE.with(|s| {
                            let mut st = s.borrow_mut();
                            st.focus = Some(FocusTarget::List(0));
                            st.last_row = 0;
                            st.scroll = 0.0;
                        });
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    VK_END => {
                        STATE.with(|s| {
                            let mut st = s.borrow_mut();
                            let last = menu::TRANSFORM_COUNT - 1;
                            st.focus = Some(FocusTarget::List(last));
                            st.last_row = last;
                            st.scroll = max_scroll();
                        });
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    VK_NEXT | VK_PRIOR => {
                        let dir = if key == VK_NEXT { 6_isize } else { -6_isize };
                        STATE.with(|s| {
                            let mut st = s.borrow_mut();
                            let cur = match st.focus {
                                Some(FocusTarget::List(r)) => r as isize,
                                _ => st.last_row as isize,
                            };
                            let next =
                                (cur + dir).clamp(0, (menu::TRANSFORM_COUNT - 1) as isize) as usize;
                            st.focus = Some(FocusTarget::List(next));
                            st.last_row = next;
                            st.scroll = ensure_row_visible(st.scroll, next);
                        });
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                apply_window_chrome(hwnd);
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = (wp.0 & 0xffff) as u32;
                let suggested = &*(lp.0 as *const RECT);
                let monitor = MonitorFromRect(suggested, MONITOR_DEFAULTTONEAREST);
                let mut mon_info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
                let mut chrome = RECT::default();
                let _ = AdjustWindowRectExForDpi(
                    &mut chrome,
                    style,
                    false,
                    WINDOW_EX_STYLE(0),
                    dpi.max(96),
                );
                let chrome_w = (chrome.right - chrome.left).max(0);
                let chrome_h = (chrome.bottom - chrome.top).max(0);
                let (avail_w, avail_h, work_l, work_t, work_r, work_b) =
                    if GetMonitorInfoW(monitor, &mut mon_info).as_bool() {
                        let w = mon_info.rcWork;
                        (
                            (w.right - w.left - chrome_w - 16).max(240) as f32,
                            (w.bottom - w.top - chrome_h - 16).max(240) as f32,
                            w.left,
                            w.top,
                            w.right,
                            w.bottom,
                        )
                    } else {
                        (
                            (suggested.right - suggested.left - chrome_w).max(240) as f32,
                            (suggested.bottom - suggested.top - chrome_h).max(240) as f32,
                            suggested.left,
                            suggested.top,
                            suggested.right,
                            suggested.bottom,
                        )
                    };
                let scale = (dpi.max(96) as f32 / 96.0)
                    .min(avail_w / LOGICAL_W as f32)
                    .min(avail_h / LOGICAL_H as f32)
                    .max(0.5);
                let win_w = (LOGICAL_W as f32 * scale).round() as i32 + chrome_w;
                let win_h = (LOGICAL_H as f32 * scale).round() as i32 + chrome_h;
                let x = suggested.left.clamp(work_l, (work_r - win_w).max(work_l));
                let y = suggested.top.clamp(work_t, (work_b - win_h).max(work_t));
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    win_w,
                    win_h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                STATE.with(|s| s.borrow_mut().scale = scale);
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_DESTROY => {
                DIALOG.with(|slot| slot.set(HWND::default()));
                PAINTER.with(|slot| *slot.borrow_mut() = None);
                STATE.with(|s| *s.borrow_mut() = State::default());
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wp, lp),
        }
    }
}

struct DialogPainter {
    factory: ID2D1Factory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    stroke: ID2D1StrokeStyle,
    title_fmt: IDWriteTextFormat,
    body_fmt: IDWriteTextFormat,
    center_fmt: IDWriteTextFormat,
    muted_fmt: IDWriteTextFormat,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    buf_size: (i32, i32),
}

impl Drop for DialogPainter {
    fn drop(&mut self) {
        // SAFETY: Releases owned scratch GDI objects.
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

impl DialogPainter {
    fn new() -> Result<Self> {
        // SAFETY: Creates thread-local Direct2D/DirectWrite resources for this dialog.
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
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
            let target = factory.CreateDCRenderTarget(&props)?;
            let brush = target.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)?;
            let stroke = factory.CreateStrokeStyle(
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
            let make = |size: f32, weight: DWRITE_FONT_WEIGHT, align: DWRITE_TEXT_ALIGNMENT| {
                let fmt = write.CreateTextFormat(
                    w!("Segoe UI Variable"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )?;
                fmt.SetTextAlignment(align)?;
                fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let ellipsis = write.CreateEllipsisTrimmingSign(&fmt)?;
                fmt.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    },
                    &ellipsis,
                )?;
                Ok::<IDWriteTextFormat, windows::core::Error>(fmt)
            };
            let title_fmt = make(
                15.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let body_fmt = make(
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let center_fmt = make(
                12.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let muted_fmt = make(
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            Ok(Self {
                factory,
                target,
                brush,
                stroke,
                title_fmt,
                body_fmt,
                center_fmt,
                muted_fmt,
                mem_dc,
                bitmap: HBITMAP::default(),
                old_bitmap: HGDIOBJ::default(),
                buf_size: (0, 0),
            })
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
        // SAFETY: Creates a 32-bit top-down DIBSection for double-buffered dialog painting.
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

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &mut self,
        dc: HDC,
        bounds: RECT,
        scale: f32,
        scroll: f32,
        hover: Option<Hit>,
        pressed: Option<Hit>,
        focus: Option<FocusTarget>,
        dragging: bool,
    ) -> bool {
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        if !self.ensure_buffer(width, height) {
            return false;
        }
        let focused_row = match focus {
            Some(FocusTarget::List(r)) => Some(r),
            _ => None,
        };
        let local = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let tr = menu::tr();
        let order = menu::transform_order();
        let selected_count = menu::selected_transforms().len();
        let hc = high_contrast_enabled();
        // SAFETY: mem_dc holds a live 32-bit DIBSection of at least width x height pixels.
        unsafe {
            let accent = from_colorref(COLORREF(GetSysColor(COLOR_HIGHLIGHT)));
            let accent_text = from_colorref(COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)));
            let bg = if hc {
                from_colorref(COLORREF(GetSysColor(COLOR_WINDOW)))
            } else {
                rgba(0, 0, 0, 1.0)
            };
            let card_bg = if hc { bg } else { rgba(10, 10, 13, 1.0) };
            let text_main = if hc {
                from_colorref(COLORREF(GetSysColor(COLOR_WINDOWTEXT)))
            } else {
                rgba(245, 245, 247, 1.0)
            };
            let text_muted = if hc {
                text_main
            } else {
                rgba(138, 138, 152, 1.0)
            };
            let card_border = if hc { text_main } else { rgba(34, 34, 42, 1.0) };
            if self.target.BindDC(self.mem_dc, &local).is_err() {
                return false;
            }
            self.target.BeginDraw();
            self.target.SetTransform(&Matrix3x2 {
                M11: scale,
                M22: scale,
                ..Default::default()
            });
            self.target
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.target.Clear(Some(&bg));

            // Header title + selected count.
            let heading = if tr {
                format!("Dönüştür ({selected_count}/{})", menu::TRANSFORM_COUNT)
            } else {
                format!("Transform ({selected_count}/{})", menu::TRANSFORM_COUNT)
            };
            self.draw_text(
                &heading,
                &self.title_fmt,
                rect(18.0, 14.0, 228.0, 46.0),
                text_main,
            );

            // Top quick action pill buttons.
            let all_selected = menu::all_transforms_selected();
            let can_reset = !menu::is_default_transform_order();
            self.draw_pill_button(
                select_all_rect(),
                if all_selected {
                    if tr {
                        "Tümünü kaldır"
                    } else {
                        "Deselect all"
                    }
                } else if tr {
                    "Tümünü seç"
                } else {
                    "Select all"
                },
                hover == Some(Hit::SelectAll),
                pressed == Some(Hit::SelectAll),
                focus == Some(FocusTarget::SelectAll),
                true,
                hc,
            );
            self.draw_pill_button(
                reset_order_rect(),
                if tr {
                    "Sırayı sıfırla"
                } else {
                    "Reset order"
                },
                hover == Some(Hit::ResetOrder),
                pressed == Some(Hit::ResetOrder),
                focus == Some(FocusTarget::ResetOrder),
                can_reset,
                hc,
            );

            // List card surface.
            let list_rc = rect(LIST_LEFT, LIST_TOP, LIST_RIGHT, LIST_BOTTOM);
            self.fill_round(list_rc, 10.0, card_bg, card_border);

            // Clip rows inside the list card.
            let clip_rc = rect(
                LIST_LEFT + 2.0,
                LIST_TOP + 2.0,
                LIST_RIGHT - 2.0,
                LIST_BOTTOM - 2.0,
            );
            self.target
                .PushAxisAlignedClip(&clip_rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            for (pos, &idx_u8) in order.iter().enumerate() {
                let idx = usize::from(idx_u8);
                let (row_rc, up_rc, down_rc) = row_rects(pos, scroll);
                if row_rc.bottom < LIST_TOP || row_rc.top > LIST_BOTTOM {
                    continue;
                }
                let is_selected = menu::transform_selected(idx);
                let row_hovered = matches!(
                    hover,
                    Some(Hit::RowToggle(p) | Hit::RowUp(p) | Hit::RowDown(p)) if p == pos
                );
                let row_focused = focused_row == Some(pos);
                if row_hovered || row_focused {
                    let row_fill = if hc {
                        if row_hovered { accent } else { bg }
                    } else {
                        rgba(22, 22, 28, 1.0)
                    };
                    let row_border = if row_focused {
                        if hc && row_hovered { text_main } else { accent }
                    } else {
                        rgba(0, 0, 0, 0.0)
                    };
                    self.fill_round(row_rc, 7.0, row_fill, row_border);
                    if hc && row_focused && row_hovered {
                        self.brush.SetColor(&accent_text);
                        self.target.DrawRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: rect(
                                    row_rc.left + 1.5,
                                    row_rc.top + 1.5,
                                    row_rc.right - 1.5,
                                    row_rc.bottom - 1.5,
                                ),
                                radiusX: 5.5,
                                radiusY: 5.5,
                            },
                            &self.brush,
                            1.5,
                            None,
                        );
                    }
                }
                // Checkbox
                let cb_size = 16.0;
                let cb_left = row_rc.left + 8.0;
                let cb_top = row_rc.top + (ROW_H - cb_size) * 0.5;
                let cb_rc = rect(cb_left, cb_top, cb_left + cb_size, cb_top + cb_size);
                let (cb_fill, cb_border, check_ink) = if hc && row_hovered {
                    (bg, accent_text, text_main)
                } else if is_selected {
                    (accent, if hc { text_main } else { accent }, accent_text)
                } else if hc {
                    (bg, text_main, accent_text)
                } else {
                    (rgba(20, 20, 25, 1.0), rgba(116, 116, 128, 1.0), accent_text)
                };
                self.fill_round(cb_rc, 4.0, cb_fill, cb_border);
                if is_selected {
                    self.brush.SetColor(&check_ink);
                    let p0 = Vector2 {
                        X: cb_left + 3.8,
                        Y: cb_top + 8.3,
                    };
                    let p1 = Vector2 {
                        X: cb_left + 6.8,
                        Y: cb_top + 11.4,
                    };
                    let p2 = Vector2 {
                        X: cb_left + 12.2,
                        Y: cb_top + 4.8,
                    };
                    self.target
                        .DrawLine(p0, p1, &self.brush, 1.7, Some(&self.stroke));
                    self.target
                        .DrawLine(p1, p2, &self.brush, 1.7, Some(&self.stroke));
                }
                let label = text::TRANSFORMS
                    .get(idx)
                    .map_or("", |&(_, tr_s, en_s)| if tr { tr_s } else { en_s });
                self.draw_text(
                    label,
                    &self.body_fmt,
                    rect(
                        cb_rc.right + 10.0,
                        row_rc.top,
                        up_rc.left - 8.0,
                        row_rc.bottom,
                    ),
                    if hc && row_hovered {
                        accent_text
                    } else if is_selected {
                        text_main
                    } else {
                        text_muted
                    },
                );
                // Reorder up / down minimal buttons
                self.draw_arrow_button(up_rc, true, pos > 0, hover == Some(Hit::RowUp(pos)), hc);
                self.draw_arrow_button(
                    down_rc,
                    false,
                    pos + 1 < menu::TRANSFORM_COUNT,
                    hover == Some(Hit::RowDown(pos)),
                    hc,
                );
            }
            self.target.PopAxisAlignedClip();

            // Custom minimal AMOLED thin rounded vertical scrollbar.
            let (track_top, track_bottom, thumb_top, thumb_h) = thumb_metrics(scroll);
            let sb_x = LIST_RIGHT - 9.0;
            let track_rc = rect(sb_x, track_top, sb_x + 5.0, track_bottom);
            self.fill_round(
                track_rc,
                2.5,
                if hc { bg } else { rgba(18, 18, 24, 1.0) },
                rgba(0, 0, 0, 0.0),
            );
            let thumb_color = if hc {
                if dragging || hover == Some(Hit::Thumb) {
                    accent
                } else {
                    text_main
                }
            } else if dragging {
                rgba(118, 118, 138, 1.0)
            } else if hover == Some(Hit::Thumb) {
                rgba(88, 88, 106, 1.0)
            } else {
                rgba(54, 54, 66, 1.0)
            };
            let thumb_rc = rect(sb_x, thumb_top, sb_x + 5.0, thumb_top + thumb_h);
            self.fill_round(thumb_rc, 2.5, thumb_color, rgba(0, 0, 0, 0.0));

            // Footer hint + Done button.
            let hint = if selected_count == 0 {
                if tr {
                    "En az 1 seçenek seçin · 1: doğrudan · 2+: menü"
                } else {
                    "Select at least 1 option · 1: direct · 2+: menu"
                }
            } else if tr {
                "1 seçim doğrudan · 2+ menü · Alt+↑↓ sırayı değiştir"
            } else {
                "1 runs directly · 2+ opens menu · Alt+↑↓ reorder"
            };
            self.draw_text(
                hint,
                &self.muted_fmt,
                rect(18.0, 496.0, 356.0, 526.0),
                text_muted,
            );
            self.draw_pill_button(
                done_rect(),
                if tr { "Tamam" } else { "Done" },
                hover == Some(Hit::Done),
                pressed == Some(Hit::Done),
                focus == Some(FocusTarget::Done),
                true,
                hc,
            );

            let finish = self.target.EndDraw(None, None);
            if let Err(err) = finish
                && err.code() == D2DERR_RECREATE_TARGET
            {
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
                if let Ok(target) = self.factory.CreateDCRenderTarget(&props)
                    && let Ok(brush) = target.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)
                {
                    self.target = target;
                    self.brush = brush;
                    return true;
                }
                return false;
            }
            let _ = BitBlt(
                dc,
                bounds.left,
                bounds.top,
                width,
                height,
                Some(self.mem_dc),
                0,
                0,
                SRCCOPY,
            );
            false
        }
    }

    unsafe fn fill_round(
        &self,
        r: D2D_RECT_F,
        radius: f32,
        fill: D2D1_COLOR_F,
        border: D2D1_COLOR_F,
    ) {
        // SAFETY: Called only inside BeginDraw..EndDraw.
        unsafe {
            if fill.a > 0.0 {
                self.brush.SetColor(&fill);
                self.target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: r,
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &self.brush,
                );
            }
            if border.a > 0.0 {
                self.brush.SetColor(&border);
                self.target.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5),
                        radiusX: (radius - 0.5).max(0.0),
                        radiusY: (radius - 0.5).max(0.0),
                    },
                    &self.brush,
                    1.0,
                    None,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_pill_button(
        &self,
        r: D2D_RECT_F,
        text: &str,
        hovered: bool,
        pressed: bool,
        focused: bool,
        enabled: bool,
        hc: bool,
    ) {
        // SAFETY: Called only inside BeginDraw..EndDraw.
        unsafe {
            let accent = from_colorref(COLORREF(GetSysColor(COLOR_HIGHLIGHT)));
            let (fill, border, ink) = if hc {
                let win = from_colorref(COLORREF(GetSysColor(COLOR_WINDOW)));
                let txt = from_colorref(COLORREF(GetSysColor(COLOR_WINDOWTEXT)));
                let dis = from_colorref(COLORREF(GetSysColor(COLOR_GRAYTEXT)));
                let hitxt = from_colorref(COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)));
                if !enabled {
                    (win, dis, dis)
                } else if hovered || pressed || focused {
                    (accent, txt, hitxt)
                } else {
                    (win, txt, txt)
                }
            } else {
                let fill = if !enabled {
                    rgba(12, 12, 16, 1.0)
                } else if pressed {
                    rgba(14, 14, 18, 1.0)
                } else if hovered {
                    rgba(30, 30, 38, 1.0)
                } else {
                    rgba(18, 18, 23, 1.0)
                };
                let border = if !enabled {
                    rgba(28, 28, 36, 1.0)
                } else if focused {
                    accent
                } else if hovered || pressed {
                    rgba(66, 66, 80, 1.0)
                } else {
                    rgba(40, 40, 50, 1.0)
                };
                let ink = if enabled {
                    rgba(242, 242, 246, 1.0)
                } else {
                    rgba(92, 92, 106, 1.0)
                };
                (fill, border, ink)
            };
            self.fill_round(r, 8.0, fill, border);
            if focused && enabled {
                self.brush.SetColor(&if hc {
                    from_colorref(COLORREF(GetSysColor(COLOR_WINDOWTEXT)))
                } else {
                    accent
                });
                self.target.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(r.left + 1.0, r.top + 1.0, r.right - 1.0, r.bottom - 1.0),
                        radiusX: 7.0,
                        radiusY: 7.0,
                    },
                    &self.brush,
                    1.8,
                    None,
                );
            }
            self.draw_text(text, &self.center_fmt, r, ink);
        }
    }

    unsafe fn draw_arrow_button(
        &self,
        r: D2D_RECT_F,
        up: bool,
        enabled: bool,
        hovered: bool,
        hc: bool,
    ) {
        // SAFETY: Called only inside BeginDraw..EndDraw.
        unsafe {
            let (fill, border, ink) = if hc {
                let win = from_colorref(COLORREF(GetSysColor(COLOR_WINDOW)));
                let txt = from_colorref(COLORREF(GetSysColor(COLOR_WINDOWTEXT)));
                let dis = from_colorref(COLORREF(GetSysColor(COLOR_GRAYTEXT)));
                let hi = from_colorref(COLORREF(GetSysColor(COLOR_HIGHLIGHT)));
                let hitxt = from_colorref(COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)));
                if !enabled {
                    (win, dis, dis)
                } else if hovered {
                    (hi, txt, hitxt)
                } else {
                    (win, txt, txt)
                }
            } else {
                let fill = if enabled && hovered {
                    rgba(36, 36, 46, 1.0)
                } else if enabled {
                    rgba(18, 18, 24, 1.0)
                } else {
                    rgba(12, 12, 16, 1.0)
                };
                let border = if enabled && hovered {
                    rgba(72, 72, 86, 1.0)
                } else if enabled {
                    rgba(36, 36, 46, 1.0)
                } else {
                    rgba(24, 24, 30, 1.0)
                };
                let ink = if enabled {
                    rgba(220, 222, 232, 1.0)
                } else {
                    rgba(70, 70, 82, 1.0)
                };
                (fill, border, ink)
            };
            self.fill_round(r, 6.0, fill, border);
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            let dy = if up { -2.2 } else { 2.2 };
            self.brush.SetColor(&ink);
            self.target.DrawLine(
                Vector2 {
                    X: cx - 4.0,
                    Y: cy - dy,
                },
                Vector2 { X: cx, Y: cy + dy },
                &self.brush,
                1.4,
                Some(&self.stroke),
            );
            self.target.DrawLine(
                Vector2 { X: cx, Y: cy + dy },
                Vector2 {
                    X: cx + 4.0,
                    Y: cy - dy,
                },
                &self.brush,
                1.4,
                Some(&self.stroke),
            );
        }
    }

    unsafe fn draw_text(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        bounds: D2D_RECT_F,
        color: D2D1_COLOR_F,
    ) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: Called only inside BeginDraw..EndDraw.
        unsafe {
            self.brush.SetColor(&color);
            self.target.DrawText(
                &wide,
                format,
                &bounds,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

fn from_colorref(c: COLORREF) -> D2D1_COLOR_F {
    let v = c.0;
    D2D1_COLOR_F {
        r: (v & 0xFF) as f32 / 255.0,
        g: ((v >> 8) & 0xFF) as f32 / 255.0,
        b: ((v >> 16) & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

const fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

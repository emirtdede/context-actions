use super::{REQUESTS, Request, Selection, copy};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

#[path = "glass.rs"]
mod glass;
use windows::{
    Win32::{
        Foundation::*,
        Globalization::GetUserDefaultUILanguage,
        Graphics::{Dwm::*, Gdi::*},
        System::{DataExchange::IsClipboardFormatAvailable, Variant::*},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const CONFIRM: Duration = Duration::from_millis(1050);
const VISIBLE: Duration = Duration::from_secs(5);
const IDLE_TIMER: usize = 1;
const ACTIONS: [Action; 4] = [Action::Cut, Action::Copy, Action::Paste, Action::Delete];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Cut,
    Copy,
    Paste,
    Delete,
}

impl Action {
    fn label(self, tr: bool, copied: bool) -> &'static str {
        match (self, tr, copied) {
            (Self::Cut, true, _) => "Kes",
            (Self::Cut, false, _) => "Cut",
            (Self::Copy, true, true) => "Kopyalandı",
            (Self::Copy, false, true) => "Copied",
            (Self::Copy, true, false) => "Kopyala",
            (Self::Copy, false, false) => "Copy",
            (Self::Paste, true, _) => "Yapıştır",
            (Self::Paste, false, _) => "Paste",
            (Self::Delete, true, _) => "Sil",
            (Self::Delete, false, _) => "Delete",
        }
    }
}

pub(super) struct Surface {
    selection: Option<Selection>,
    actions: Vec<Action>,
    enabled: Vec<Action>,
    hover: Option<Action>,
    pressed: Option<Action>,
    copied_until: Option<Instant>,
    deadline: Option<Instant>,
    dpi: i32,
    glass: RefCell<Option<glass::Glass>>,
    attempted_glass: bool,
    high_contrast: bool,
}

impl Surface {
    pub(super) const fn new() -> Self {
        Self {
            selection: None,
            actions: Vec::new(),
            enabled: Vec::new(),
            hover: None,
            pressed: None,
            copied_until: None,
            deadline: None,
            dpi: 96,
            glass: RefCell::new(None),
            attempted_glass: false,
            high_contrast: false,
        }
    }

    pub(super) fn refresh(&mut self, hwnd: HWND, selection: Option<Selection>) {
        // SAFETY: Called on the toolbar's owning thread with its live HWND.
        unsafe {
            let Some(selection) = selection.filter(|item| {
                item.at.elapsed() <= super::MAX_AGE
                    && GetForegroundWindow().0 as isize == item.source
            }) else {
                if !self.selection.as_ref().is_some_and(|item| {
                    item.text.is_empty() && GetForegroundWindow().0 as isize == item.source
                }) {
                    self.hide(hwnd);
                }
                return;
            };
            if self.selection.as_ref().is_some_and(|old| {
                old.source == selection.source
                    && old.anchor == selection.anchor
                    && old.text == selection.text
                    && old.editable == selection.editable
                    && old.edit_target == selection.edit_target
            }) {
                return;
            }
            let monitor = MonitorFromPoint(selection.anchor, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut dpi = 96;
            let mut vertical = 96;
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                self.hide(hwnd);
                return;
            }
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical);
            self.dpi = dpi as i32;
            self.actions.clear();
            self.enabled.clear();
            let has_text = !selection.text.is_empty();
            let has_clipboard_text = IsClipboardFormatAvailable(13).is_ok();
            self.enabled.extend(ACTIONS.into_iter().filter(|action| {
                action_available(*action, has_text, selection.editable, has_clipboard_text)
            }));
            if has_text {
                self.actions.extend_from_slice(&self.enabled);
            } else {
                self.actions.extend(ACTIONS);
            }
            if self.actions.is_empty() {
                self.hide(hwnd);
                return;
            }
            let width = self.px(16) + self.px(76) * self.actions.len() as i32;
            let height = self.px(64);
            let work = info.rcWork;
            let above = selection.anchor.y.saturating_sub(height + self.px(10));
            let y = if has_text { above } else { above.max(work.top) };
            if work.right - work.left < width || y < work.top || y > work.bottom - height {
                self.hide(hwnd);
                return;
            }
            let x = (selection.anchor.x - width / 2).clamp(work.left, work.right - width);
            self.copied_until = None;
            self.hover = None;
            self.pressed = None;
            self.deadline = Some(Instant::now() + VISIBLE);
            self.selection = Some(selection);
            self.theme_changed(hwnd);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = SetTimer(Some(hwnd), IDLE_TIMER, 100, None);
            self.redraw(hwnd);
        }
    }

    pub(super) fn tick(&mut self, hwnd: HWND) {
        // SAFETY: GetForegroundWindow only reads the current foreground identity.
        let foreground = unsafe { GetForegroundWindow() }.0 as isize;
        let now = Instant::now();
        if self
            .selection
            .as_ref()
            .is_none_or(|item| item.source != foreground)
            || self.deadline.is_some_and(|deadline| now >= deadline)
        {
            self.hide(hwnd);
        } else if self.expire_confirmation(now) {
            // SAFETY: hwnd is the live toolbar window.
            self.redraw(hwnd);
        }
    }

    pub(super) fn pointer(&mut self, hwnd: HWND, message: u32, position: LPARAM) {
        let x = (position.0 as u16) as i16 as i32;
        let y = ((position.0 >> 16) as u16) as i16 as i32;
        let hit = self.hit(x, y);
        // SAFETY: Input messages and mouse tracking belong to the live toolbar window.
        unsafe {
            match message {
                WM_MOUSEMOVE => {
                    if self.hover != hit {
                        self.hover = hit;
                        self.redraw(hwnd);
                    }
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);
                }
                WM_MOUSELEAVE => {
                    self.hover = None;
                    self.pressed = None;
                    self.redraw(hwnd);
                }
                WM_LBUTTONDOWN => self.pressed = hit,
                WM_LBUTTONUP => {
                    if let Some(action) = self.pressed.take()
                        && Some(action) == hit
                        && let Some(item) = self.selection.as_ref()
                        && self.deadline.is_some_and(|end| Instant::now() < end)
                        && GetForegroundWindow().0 as isize == item.source
                    {
                        if action == Action::Copy {
                            if self.copied_until.is_none() && copy(hwnd, &item.text) {
                                self.confirm_copy(Instant::now());
                                self.redraw(hwnd);
                            }
                        } else if let Some(requests) = REQUESTS.get()
                            && requests
                                .try_send(Request::Edit(action, item.clone(), Instant::now()))
                                .is_ok()
                        {
                            self.hide(hwnd);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn update_theme(&mut self, hwnd: HWND) {
        if self.selection.is_some() {
            self.theme_changed(hwnd);
            self.redraw(hwnd);
        }
    }

    fn theme_changed(&mut self, hwnd: HWND) {
        // SAFETY: DWM receives pointers to correctly sized attributes and margins.
        unsafe {
            let mut contrast = HIGHCONTRASTW {
                cbSize: size_of::<HIGHCONTRASTW>() as u32,
                ..Default::default()
            };
            self.high_contrast = SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                Some((&mut contrast as *mut HIGHCONTRASTW).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok()
                && contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
            let set = |key, value: i32| {
                DwmSetWindowAttribute(hwnd, key, (&value as *const i32).cast(), 4)
            };
            let _ = set(
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                i32::from(!self.high_contrast),
            );
            let _ = set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0);
            let enabled = !self.high_contrast && glass::transparency_enabled();
            if enabled && !self.attempted_glass {
                self.attempted_glass = true;
                *self.glass.get_mut() = glass::Glass::new(hwnd).ok();
            } else if !enabled {
                self.attempted_glass = false;
                if let Some(surface) = self.glass.get_mut().take() {
                    surface.detach(hwnd);
                }
            }
        }
    }

    fn redraw(&self, hwnd: HWND) {
        // SAFETY: The toolbar owns hwnd. Its Composition resources are bound to this thread.
        unsafe {
            let mut glass = self.glass.borrow_mut();
            if let Some(surface) = glass.as_mut() {
                let mut bounds = RECT::default();
                if GetClientRect(hwnd, &mut bounds).is_ok()
                    && surface
                        .draw(
                            self,
                            bounds.right,
                            bounds.bottom,
                            GetUserDefaultUILanguage() & 0x3ff == 0x1f,
                        )
                        .is_ok()
                {
                    return;
                }
                if let Some(surface) = glass.take() {
                    surface.detach(hwnd);
                }
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    pub(super) fn paint(&self, hwnd: HWND) {
        // SAFETY: GDI objects are selected only during this paint and restored before deletion.
        unsafe {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            if self
                .glass
                .try_borrow()
                .is_ok_and(|surface| surface.is_some())
            {
                let _ = EndPaint(hwnd, &paint);
                return;
            }
            let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
            let old_brush = SelectObject(dc, brush.into());
            let text_color = if self.high_contrast {
                COLORREF(GetSysColor(COLOR_WINDOWTEXT))
            } else {
                rgb(244, 244, 247)
            };
            let background = if self.high_contrast {
                COLORREF(GetSysColor(COLOR_WINDOW))
            } else {
                rgb(33, 34, 39)
            };
            let _ = SetDCBrushColor(dc, background);
            FillRect(dc, &paint.rcPaint, brush);
            let font = CreateFontW(
                -self.px(12),
                0,
                0,
                0,
                500,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let old_font = SelectObject(dc, font.into());
            let _ = SetBkMode(dc, TRANSPARENT);
            let tr = GetUserDefaultUILanguage() & 0x3ff == 0x1f;
            for (index, action) in self.actions.iter().copied().enumerate() {
                let left = self.px(8) + index as i32 * self.px(76);
                let right = left + self.px(76);
                let confirmed = action == Action::Copy && self.copied_until.is_some();
                let mut ink = if self.enabled.contains(&action) {
                    text_color
                } else if self.high_contrast {
                    COLORREF(GetSysColor(COLOR_GRAYTEXT))
                } else {
                    rgb(154, 155, 163)
                };
                if self.hover == Some(action) && !confirmed {
                    let color = if self.high_contrast {
                        ink = COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT));
                        COLORREF(GetSysColor(COLOR_HIGHLIGHT))
                    } else {
                        rgb(63, 65, 74)
                    };
                    let _ = SetDCBrushColor(dc, color);
                    let old = SelectObject(dc, GetStockObject(NULL_PEN));
                    let _ = RoundRect(
                        dc,
                        left + self.px(2),
                        self.px(5),
                        right - self.px(2),
                        self.px(59),
                        self.px(17),
                        self.px(17),
                    );
                    let _ = SelectObject(dc, old);
                }
                if confirmed && !self.high_contrast {
                    ink = rgb(151, 236, 191);
                }
                let pen = CreatePen(PS_SOLID, self.px(2).max(1), ink);
                let old_pen = SelectObject(dc, pen.into());
                draw_icon(
                    dc,
                    action,
                    confirmed,
                    left + self.px(28),
                    self.px(11),
                    |value| self.px(value),
                );
                let _ = SelectObject(dc, old_pen);
                let _ = DeleteObject(pen.into());
                let _ = SetTextColor(dc, ink);
                let mut label: Vec<_> = action.label(tr, confirmed).encode_utf16().collect();
                let mut bounds = RECT {
                    left,
                    top: self.px(34),
                    right,
                    bottom: self.px(57),
                };
                DrawTextW(
                    dc,
                    &mut label,
                    &mut bounds,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            let _ = SelectObject(dc, old_font);
            let _ = SelectObject(dc, old_brush);
            let _ = DeleteObject(font.into());
            let _ = EndPaint(hwnd, &paint);
        }
    }

    fn confirm_copy(&mut self, now: Instant) {
        self.copied_until = Some(now + CONFIRM);
        self.deadline = Some(now + VISIBLE);
    }

    fn expire_confirmation(&mut self, now: Instant) -> bool {
        if self.copied_until.is_some_and(|until| now >= until) {
            self.copied_until = None;
            return true;
        }
        false
    }

    fn hit(&self, x: i32, y: i32) -> Option<Action> {
        let offset = x - self.px(8);
        if offset < 0 || y < self.px(5) || y >= self.px(59) {
            return None;
        }
        self.actions
            .get((offset / self.px(76)) as usize)
            .copied()
            .filter(|action| self.enabled.contains(action))
    }

    fn px(&self, dip: i32) -> i32 {
        dip * self.dpi / 96
    }

    fn hide(&mut self, hwnd: HWND) {
        self.selection = None;
        self.deadline = None;
        self.copied_until = None;
        // SAFETY: The timer and window are owned by this UI thread.
        unsafe {
            let _ = KillTimer(Some(hwnd), IDLE_TIMER);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn action_available(action: Action, has_text: bool, editable: bool, clipboard_text: bool) -> bool {
    match action {
        Action::Paste => editable && clipboard_text,
        Action::Copy => has_text,
        Action::Cut | Action::Delete => editable && has_text,
    }
}

const fn rgb(red: u32, green: u32, blue: u32) -> COLORREF {
    COLORREF(red | green << 8 | blue << 16)
}

fn draw_icon(dc: HDC, action: Action, confirmed: bool, x: i32, y: i32, px: impl Fn(i32) -> i32) {
    let paths = icon_paths(action, confirmed);
    // SAFETY: Each path is a small initialized point slice borrowed for the GDI call.
    for path in paths {
        let points: Vec<_> = path
            .iter()
            .map(|&(dx, dy)| POINT {
                x: x + px(dx),
                y: y + px(dy),
            })
            .collect();
        let _ = unsafe { Polyline(dc, &points) };
    }
}

fn icon_paths(action: Action, confirmed: bool) -> &'static [&'static [(i32, i32)]] {
    match (action, confirmed) {
        (_, true) => &[&[(3, 10), (8, 15), (17, 5)]],
        (Action::Cut, _) => &[
            &[(4, 4), (17, 16)],
            &[(16, 4), (6, 13)],
            &[(6, 13), (3, 12), (1, 15), (3, 18), (6, 17), (6, 13)],
        ],
        (Action::Copy, _) => &[
            &[(7, 7), (17, 7), (17, 17), (7, 17), (7, 7)],
            &[(4, 13), (3, 13), (3, 3), (13, 3), (13, 4)],
        ],
        (Action::Paste, _) => &[
            &[(6, 5), (4, 5), (4, 18), (16, 18), (16, 5), (14, 5)],
            &[(7, 3), (13, 3), (13, 7), (7, 7), (7, 3)],
            &[(7, 11), (13, 11)],
            &[(7, 14), (12, 14)],
        ],
        (Action::Delete, _) => &[
            &[(3, 6), (17, 6)],
            &[(5, 7), (6, 17), (14, 17), (15, 7)],
            &[(8, 6), (8, 3), (12, 3), (12, 6)],
            &[(9, 9), (9, 14)],
            &[(12, 9), (12, 14)],
        ],
    }
}

pub(super) fn attribute_allows_editing(value: &mut VARIANT) -> bool {
    // SAFETY: The VARIANT is freshly allocated by UIA and cleared exactly once here.
    unsafe {
        let editable = value.Anonymous.Anonymous.vt == VT_BOOL
            && VariantToBoolean(value).is_ok_and(|readonly| !readonly.as_bool());
        let _ = VariantClear(value);
        editable
    }
}

pub(super) fn send_edit(action: Action, source: isize) {
    let key = match action {
        Action::Cut => VK_X,
        Action::Paste => VK_V,
        Action::Delete => VK_DELETE,
        Action::Copy => return,
    };
    let stroke = |vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let key_flags = if action == Action::Delete {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    let inputs = [
        stroke(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
        stroke(key, key_flags),
        stroke(key, key_flags | KEYEVENTF_KEYUP),
        stroke(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    let sequence = if action == Action::Delete {
        &inputs[1..3]
    } else {
        &inputs
    };
    // SAFETY: This runs only after an explicit click and fresh UIA selection verification.
    // SendInput respects the Windows integrity boundary. Do not inherit user modifiers.
    unsafe {
        if [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
            .iter()
            .any(|vk| GetAsyncKeyState(i32::from(vk.0)) < 0)
            || GetForegroundWindow().0 as isize != source
        {
            return;
        }
        let _ = SendInput(sequence, size_of::<INPUT>() as i32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_confirmation_expires_before_the_toolbar() {
        let now = Instant::now();
        let mut surface = Surface::new();
        surface.confirm_copy(now);
        assert!(!surface.expire_confirmation(now + CONFIRM - Duration::from_millis(1)));
        assert!(surface.copied_until.is_some());
        assert!(surface.expire_confirmation(now + CONFIRM));
        assert!(surface.copied_until.is_none());
        assert_eq!(surface.deadline, Some(now + VISIBLE));
        assert_eq!(Action::Copy.label(true, true), "Kopyalandı");
        assert_eq!(Action::Copy.label(true, false), "Kopyala");
    }

    #[test]
    fn empty_editable_field_offers_only_paste_when_clipboard_has_text() {
        let allowed = ACTIONS.map(|action| action_available(action, false, true, true));
        assert_eq!(allowed, [false, false, true, false]);
        for action in ACTIONS {
            assert!(!action_available(action, false, true, false));
            assert!(!action_available(action, false, false, true));
        }
    }

    #[test]
    fn hit_testing_uses_the_visible_actions_in_display_order() {
        let mut surface = Surface::new();
        surface.dpi = 192;
        surface.actions = vec![Action::Cut, Action::Copy, Action::Delete];
        surface.enabled = surface.actions.clone();
        assert!(surface.hit(15, 50).is_none());
        assert!(surface.hit(45, 118).is_none());
        assert!(surface.hit(45, 50) == Some(Action::Cut));
        assert!(surface.hit(180, 50) == Some(Action::Copy));
        assert!(surface.hit(330, 50) == Some(Action::Delete));
        assert!(surface.hit(480, 50).is_none());
        surface.enabled = vec![Action::Copy];
        assert!(surface.hit(45, 50).is_none());
        assert!(surface.hit(180, 50) == Some(Action::Copy));
    }
}

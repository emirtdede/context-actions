use super::{REQUESTS, Request, Selection, copy, menu};
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};

#[path = "glass.rs"]
pub(super) mod glass;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{DataExchange::IsClipboardFormatAvailable, Variant::*},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::{MARGINS, WM_MOUSELEAVE},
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
const ROW_HEIGHT: i32 = 30;
const ROWS_PER_PAGE: usize = 7;
const SUBWHEEL_PAGE_SIZE: usize = 5;
pub(super) const PANEL_DISMISS: u32 = WM_APP + 7;
pub(super) const PANEL_CHOICE: u32 = WM_APP + 8;

thread_local! {
    static PANEL_OWNER: std::cell::Cell<Option<HWND>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelHit {
    Item(usize),
    Previous,
    Next,
    Back,
}

struct SubWheelSlot {
    hit: PanelHit,
    label: String,
    enabled: bool,
}

#[derive(Clone, Copy)]
struct PaginationButton {
    hit: PanelHit,
    label: &'static str,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    enabled: bool,
}

struct PanelPagination {
    page_text: String,
    label_left: i32,
    label_top: i32,
    label_right: i32,
    label_height: i32,
    previous: PaginationButton,
    next: PaginationButton,
}

struct Panel {
    kind: usize,
    items: Vec<(usize, String)>,
    page: usize,
    page_size: usize,
    hover: Option<PanelHit>,
    pressed: Option<PanelHit>,
    original: RECT,
    toolbar_y: i32,
    list_y: i32,
    width: i32,
    radial_subwheel: bool,
}

pub(super) fn dismiss_panel_outside(point: POINT) {
    PANEL_OWNER.with(|owner| {
        if let Some(hwnd) = owner.get() {
            // SAFETY: Inspect the HWND under the click and post a request to our UI thread.
            unsafe {
                if WindowFromPoint(point) != hwnd {
                    let _ = PostMessageW(Some(hwnd), PANEL_DISMISS, WPARAM(0), LPARAM(0));
                }
            }
        }
    });
}
pub(super) const ACTIONS: [Action; 8] = [
    Action::Cut,
    Action::Copy,
    Action::Paste,
    Action::Delete,
    Action::Search,
    Action::Translate,
    Action::Transform,
    Action::More,
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Cut,
    Copy,
    Paste,
    Delete,
    Search,
    Translate,
    Transform,
    More,
}

impl Action {
    pub(super) fn label(self, tr: bool, copied: bool) -> &'static str {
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
            (Self::Search, true, _) => "Ara",
            (Self::Search, false, _) => "Search",
            (Self::Translate, true, _) => "Çevir",
            (Self::Translate, false, _) => "Translate",
            (Self::Transform, true, _) => "Dönüştür",
            (Self::Transform, false, _) => "Transform",
            (Self::More, true, _) => "Diğer",
            (Self::More, false, _) => "More",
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
    glass_retry_after: Cell<Option<Instant>>,
    system_backdrop: bool,
    high_contrast: bool,
    radial: bool,
    content: usize,
    light: bool,
    panel: Option<Panel>,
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
            glass_retry_after: Cell::new(None),
            system_backdrop: false,
            high_contrast: false,
            radial: false,
            content: 0,
            light: false,
            panel: None,
        }
    }

    pub(super) fn open_panel(&mut self, hwnd: HWND, kind: usize) -> bool {
        let Some(selection) = self.selection.as_ref() else {
            return false;
        };
        let radial = self.is_wheel();
        let items = menu::panel_items(kind, selection, radial);
        if items.is_empty() {
            return false;
        }
        if self.panel.as_ref().is_some_and(|panel| panel.kind == kind) {
            self.close_panel(hwnd);
            return true;
        }
        let saved_original = self.panel.as_ref().map(|panel| panel.original);
        if self.panel.is_some() && !radial {
            self.close_panel(hwnd);
        }
        // SAFETY: All geometry queries and changes apply to the owned toolbar HWND.
        unsafe {
            let mut original = RECT::default();
            if let Some(prev) = saved_original {
                original = prev;
            } else if GetWindowRect(hwnd, &mut original).is_err() {
                return false;
            }
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return false;
            }
            let work = info.rcWork;
            if radial {
                let paged = items.len() > 8;
                let page_size = if paged {
                    SUBWHEEL_PAGE_SIZE
                } else {
                    items.len()
                };
                let slot_count = if paged { 7 } else { items.len().max(2) };
                let (_, main_outer) = self.wheel_radii();
                let (_, sub_outer) = wheel_radii_for(slot_count);
                let outer_r = main_outer.max(sub_outer);
                let diameter = (outer_r * 2.0).round() as i32;
                let pixel_d = self.px(diameter);
                if pixel_d > work.right - work.left || pixel_d > work.bottom - work.top {
                    return false;
                }
                let orig_cx = (original.left + original.right) / 2;
                let orig_cy = (original.top + original.bottom) / 2;
                let x = (orig_cx - pixel_d / 2).clamp(work.left, work.right - pixel_d);
                let y = (orig_cy - pixel_d / 2).clamp(work.top, work.bottom - pixel_d);
                self.hover = None;
                self.pressed = None;
                self.panel = Some(Panel {
                    kind,
                    items,
                    page: 0,
                    page_size,
                    hover: None,
                    pressed: None,
                    original,
                    toolbar_y: 0,
                    list_y: 0,
                    width: diameter,
                    radial_subwheel: true,
                });
                PANEL_OWNER.with(|owner| owner.set(Some(hwnd)));
                self.update_window_frame(hwnd, pixel_d, pixel_d);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    pixel_d,
                    pixel_d,
                    SWP_NOACTIVATE,
                );
                self.redraw(hwnd);
                return true;
            }
            let (w, h) = self.logical_size();
            let width = w.max(296);
            let logical_height = (work.bottom - work.top) * 96 / self.dpi;
            let available_rows = ((logical_height - h - 16) / ROW_HEIGHT).max(0) as usize;
            let paged = items.len() > available_rows.min(ROWS_PER_PAGE);
            let page_size = if paged {
                available_rows.saturating_sub(1)
            } else {
                available_rows
            }
            .min(ROWS_PER_PAGE);
            if page_size == 0 {
                return false;
            }
            let rows = items.len().min(page_size) as i32;
            let list_height = 16 + rows * ROW_HEIGHT + if paged { ROW_HEIGHT } else { 0 };
            let pixel_width = self.px(width);
            let pixel_height = self.px(h + list_height);
            if pixel_width > work.right - work.left || pixel_height > work.bottom - work.top {
                return false;
            }
            let below = original.top + pixel_height <= work.bottom;
            let toolbar_y = if below { 0 } else { list_height };
            let list_y = if below { h } else { 0 };
            let x = original.left.clamp(work.left, work.right - pixel_width);
            let y = (original.top - self.px(toolbar_y)).clamp(work.top, work.bottom - pixel_height);
            self.panel = Some(Panel {
                kind,
                items,
                page: 0,
                page_size,
                hover: None,
                pressed: None,
                original,
                toolbar_y,
                list_y,
                width,
                radial_subwheel: false,
            });
            PANEL_OWNER.with(|owner| owner.set(Some(hwnd)));
            self.update_window_frame(hwnd, pixel_width, pixel_height);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                pixel_width,
                pixel_height,
                SWP_NOACTIVATE,
            );
            self.redraw(hwnd);
        }
        true
    }

    pub(super) fn dismiss(&mut self, hwnd: HWND) {
        self.hide(hwnd);
    }

    fn close_panel(&mut self, hwnd: HWND) {
        let Some(panel) = self.panel.take() else {
            return;
        };
        PANEL_OWNER.with(|owner| owner.set(None));
        let bounds = panel.original;
        // SAFETY: Restore the owned toolbar's size and, where applicable, circular shape.
        unsafe {
            let width = bounds.right - bounds.left;
            let height = bounds.bottom - bounds.top;
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                bounds.left,
                bounds.top,
                width,
                height,
                SWP_NOACTIVATE,
            );
            self.update_window_frame(hwnd, width, height);
        }
        self.deadline = Some(Instant::now() + VISIBLE);
        self.redraw(hwnd);
    }

    fn panel_rows(&self) -> impl Iterator<Item = (PanelHit, &str, i32, i32, i32, bool)> + '_ {
        self.panel
            .iter()
            .filter(|panel| !panel.radial_subwheel)
            .flat_map(|panel| {
                let start = panel.page * panel.page_size;
                panel
                    .items
                    .iter()
                    .skip(start)
                    .take(panel.page_size)
                    .enumerate()
                    .map(move |(index, (id, name))| {
                        (
                            PanelHit::Item(index + start),
                            name.as_str(),
                            8,
                            panel.list_y + 8 + index as i32 * ROW_HEIGHT,
                            panel.width - 16,
                            *id != 0,
                        )
                    })
            })
    }

    fn panel_pagination(&self) -> Option<PanelPagination> {
        let panel = self.panel.as_ref()?;
        if panel.radial_subwheel || panel.items.len() <= panel.page_size {
            return None;
        }
        let tr = menu::tr();
        let btn_w = 88;
        let btn_h = 24;
        let gap = 6;
        let right_pad = 10;
        let top = panel.list_y + 8 + panel.page_size as i32 * ROW_HEIGHT + 3;
        let next_left = (panel.width - right_pad - btn_w).max(8);
        let prev_left = (next_left - gap - btn_w).max(8);
        let total_pages = panel.items.len().div_ceil(panel.page_size);
        let next_enabled = (panel.page + 1) * panel.page_size < panel.items.len();
        Some(PanelPagination {
            page_text: format!("{} / {total_pages}", panel.page + 1),
            label_left: 14,
            label_top: top,
            label_right: (prev_left - 8).max(14),
            label_height: btn_h,
            previous: PaginationButton {
                hit: PanelHit::Previous,
                label: if tr { "‹ Önceki" } else { "‹ Previous" },
                left: prev_left,
                top,
                width: btn_w,
                height: btn_h,
                enabled: panel.page > 0,
            },
            next: PaginationButton {
                hit: PanelHit::Next,
                label: if tr { "Sonraki ›" } else { "Next ›" },
                left: next_left,
                top,
                width: btn_w,
                height: btn_h,
                enabled: next_enabled,
            },
        })
    }

    fn subwheel_slots(&self) -> Vec<SubWheelSlot> {
        let Some(panel) = self.panel.as_ref().filter(|p| p.radial_subwheel) else {
            return Vec::new();
        };
        if panel.items.len() <= 8 {
            return panel
                .items
                .iter()
                .enumerate()
                .map(|(index, (id, label))| SubWheelSlot {
                    hit: PanelHit::Item(index),
                    label: label.clone(),
                    enabled: *id != 0,
                })
                .collect();
        }
        let tr = menu::tr();
        let start = panel.page * panel.page_size;
        let next_enabled = (panel.page + 1) * panel.page_size < panel.items.len();
        let make_item = |offset: usize| {
            let index = start + offset;
            if let Some((id, label)) = panel.items.get(index) {
                SubWheelSlot {
                    hit: PanelHit::Item(index),
                    label: label.clone(),
                    enabled: *id != 0,
                }
            } else {
                SubWheelSlot {
                    hit: PanelHit::Item(usize::MAX),
                    label: String::new(),
                    enabled: false,
                }
            }
        };
        // 7-wedge symmetric paged sub-wheel: 5 items around top/sides,
        // Sonraki › fixed at bottom-right (index 3) and ‹ Önceki fixed at bottom-left (index 4).
        vec![
            make_item(0),
            make_item(1),
            make_item(2),
            SubWheelSlot {
                hit: PanelHit::Next,
                label: if tr { "Sonraki ›" } else { "Next ›" }.into(),
                enabled: next_enabled,
            },
            SubWheelSlot {
                hit: PanelHit::Previous,
                label: if tr { "‹ Önceki" } else { "‹ Previous" }.into(),
                enabled: panel.page > 0,
            },
            make_item(3),
            make_item(4),
        ]
    }

    fn subwheel_page_text(&self) -> Option<String> {
        let panel = self.panel.as_ref().filter(|p| p.radial_subwheel)?;
        if panel.items.len() <= 8 {
            return None;
        }
        let total = panel.items.len().div_ceil(panel.page_size);
        Some(format!("{} / {total}", panel.page + 1))
    }

    fn panel_hit(&self, x: i32, y: i32) -> Option<PanelHit> {
        if self.is_radial_subwheel() {
            let slots = self.subwheel_slots();
            if slots.is_empty() {
                return None;
            }
            let (inner_r, outer_r) = self.active_wheel_radii();
            let scale = f64::from(self.dpi) / 96.0;
            let cx = f64::from(outer_r) * scale;
            let cy = f64::from(outer_r) * scale;
            let dx = f64::from(x) - cx;
            let dy = f64::from(y) - cy;
            let dist = dx.hypot(dy);
            let inner_px = f64::from(inner_r) * scale;
            let outer_px = f64::from(outer_r) * scale;
            if dist <= inner_px {
                return Some(PanelHit::Back);
            }
            if dist > outer_px {
                return None;
            }
            let count = slots.len();
            let step = std::f64::consts::TAU / count as f64;
            let angle = dx.atan2(-dy).rem_euclid(std::f64::consts::TAU);
            let index = (((angle + step * 0.5).rem_euclid(std::f64::consts::TAU)) / step).floor()
                as usize
                % count;
            let slot = slots.get(index)?;
            return slot.enabled.then_some(slot.hit);
        }
        if let Some(pager) = self.panel_pagination() {
            for button in [pager.previous, pager.next] {
                if button.enabled
                    && (self.px(button.left)..self.px(button.left + button.width)).contains(&x)
                    && (self.px(button.top)..self.px(button.top + button.height)).contains(&y)
                {
                    return Some(button.hit);
                }
            }
        }
        self.panel_rows()
            .find_map(|(hit, _, left, top, width, enabled)| {
                (enabled
                    && (self.px(left)..self.px(left + width)).contains(&x)
                    && (self.px(top)..self.px(top + ROW_HEIGHT)).contains(&y))
                .then_some(hit)
            })
    }

    pub(super) fn nchit(&self, hwnd: HWND, lp: LPARAM) -> Option<LRESULT> {
        if !self.is_circular() {
            return None;
        }
        let mut pt = POINT {
            x: i32::from((lp.0 & 0xffff) as i16),
            y: i32::from(((lp.0 >> 16) & 0xffff) as i16),
        };
        // SAFETY: Convert screen cursor coordinate into this owned window's client space.
        if !unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool() {
            return None;
        }
        let (_, outer_r) = self.active_wheel_radii();
        let center = f64::from(outer_r) * f64::from(self.dpi) / 96.0;
        let dist = (f64::from(pt.x) - center).hypot(f64::from(pt.y) - center);
        (dist > center).then_some(LRESULT(HTTRANSPARENT as isize))
    }

    pub(super) fn take_for_menu(&mut self, hwnd: HWND) -> Option<Selection> {
        let selection = self.selection.take();
        self.hide(hwnd);
        selection
    }

    pub(super) fn refresh(&mut self, hwnd: HWND, selection: Option<Selection>) {
        // SAFETY: Called on the toolbar's owning thread with its live HWND.
        unsafe {
            if !menu::ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
                self.hide(hwnd);
                return;
            }
            if self.panel.is_some() {
                return;
            }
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
                    && old.protected == selection.protected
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
            use menu::Preference;
            self.radial = Preference::Layout.get() == 1;
            self.content = Preference::Content.get();
            self.dpi = dpi as i32 * [100, 85, 115, 130, 72][Preference::Size.get().min(4)] / 100;
            self.actions.clear();
            self.enabled.clear();
            let has_text = !selection.text.is_empty();
            let has_clipboard_text = IsClipboardFormatAvailable(13).is_ok();
            let has_transforms = !menu::selected_transforms().is_empty();
            let candidates = if has_text {
                &ACTIONS[..]
            } else {
                &ACTIONS[..4]
            };
            for (index, action) in candidates.iter().copied().enumerate() {
                if !menu::visible(index)
                    || (selection.protected && !matches!(action, Action::Paste | Action::Delete))
                {
                    continue;
                }
                if action == Action::Transform && !has_transforms {
                    if has_text {
                        self.actions.push(action);
                    }
                    continue;
                }
                if action_available(action, has_text, selection.editable, has_clipboard_text)
                    || (selection.protected && action == Action::Delete)
                {
                    self.enabled.push(action);
                    self.actions.push(action);
                } else if !has_text {
                    self.actions.push(action);
                }
            }
            if self.actions.is_empty() {
                self.hide(hwnd);
                return;
            }
            let (width, height) = self.logical_size();
            let work = info.rcWork;
            self.dpi = self
                .dpi
                .min((work.right - work.left) * 96 / width)
                .min((work.bottom - work.top) * 96 / height)
                .max(1);
            let (width, height) = (self.px(width), self.px(height));
            if work.right - work.left < width || work.bottom - work.top < height {
                self.hide(hwnd);
                return;
            }
            let above = selection.anchor.y.saturating_sub(height + self.px(10));
            let below = selection.anchor.y.saturating_add(self.px(25));
            let preferred_y = if above >= work.top {
                above
            } else if below <= work.bottom - height {
                below
            } else {
                selection.anchor.y.saturating_sub(height / 2)
            };
            let y = preferred_y.clamp(work.top, work.bottom - height);
            let x = (selection.anchor.x - width / 2).clamp(work.left, work.right - width);
            self.copied_until = None;
            self.hover = None;
            self.pressed = None;
            self.deadline = Some(Instant::now() + VISIBLE);
            self.selection = Some(selection);
            self.theme_changed(hwnd);
            if self.glass.get_mut().is_none() {
                // WS_EX_NOREDIRECTIONBITMAP discards GDI output; never show an invisible
                // HWND_TOPMOST popup that would silently intercept pointer clicks.
                self.hide(hwnd);
                return;
            }
            self.update_window_frame(hwnd, width, height);
            let opening = !IsWindowVisible(hwnd).as_bool();
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE,
            );
            // Draw into the resized DirectComposition surface before making the popup visible so
            // transitioning from a smaller to a larger wheel never flashes a stale frame.
            self.redraw(hwnd);
            if self.glass.get_mut().is_none() {
                return;
            }
            if opening {
                let mut animation_enabled = windows::core::BOOL(0);
                if let Some(glass) = self.glass.get_mut().as_ref()
                    && SystemParametersInfoW(
                        SPI_GETCLIENTAREAANIMATION,
                        0,
                        Some((&mut animation_enabled as *mut windows::core::BOOL).cast()),
                        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                    )
                    .is_ok()
                    && animation_enabled.as_bool()
                {
                    let _ = glass.animate_open();
                }
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            let _ = SetTimer(Some(hwnd), IDLE_TIMER, 100, None);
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
            || (self.panel.is_none() && self.deadline.is_some_and(|deadline| now >= deadline))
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
        let panel_hit = self.panel_hit(x, y);
        // SAFETY: Input messages and mouse tracking belong to the live toolbar window.
        unsafe {
            match message {
                WM_MOUSEMOVE => {
                    let changed = self.panel.as_mut().is_some_and(|panel| {
                        let changed = panel.hover != panel_hit;
                        panel.hover = panel_hit;
                        changed
                    });
                    if self.hover != hit || changed {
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
                    if let Some(panel) = self.panel.as_mut() {
                        panel.hover = None;
                        panel.pressed = None;
                    }
                    self.redraw(hwnd);
                }
                WM_LBUTTONDOWN => {
                    self.pressed = hit;
                    if let Some(panel) = self.panel.as_mut() {
                        panel.pressed = panel_hit;
                    }
                }
                WM_LBUTTONUP => {
                    let panel_action = self.panel.as_mut().and_then(|panel| {
                        let row = panel.pressed.take().filter(|row| Some(*row) == panel_hit)?;
                        Some((panel.kind, row))
                    });
                    if let Some((kind, row)) = panel_action {
                        match row {
                            PanelHit::Back => {
                                self.close_panel(hwnd);
                            }
                            PanelHit::Item(index) => {
                                let item_id = self
                                    .panel
                                    .as_ref()
                                    .and_then(|p| p.items.get(index))
                                    .map_or(0, |&(id, _)| id);
                                if kind == 4 && item_id == 5 {
                                    if menu::selected_transforms().len() > 1 {
                                        let _ = self.open_panel(hwnd, 3);
                                    } else {
                                        let _ = PostMessageW(
                                            Some(hwnd),
                                            PANEL_CHOICE,
                                            WPARAM(3),
                                            LPARAM(0),
                                        );
                                    }
                                } else if kind == 4 && item_id == 6 {
                                    if menu::Preference::Search.get() == 3 {
                                        let _ = self.open_panel(hwnd, 1);
                                    } else {
                                        let _ = PostMessageW(
                                            Some(hwnd),
                                            PANEL_CHOICE,
                                            WPARAM(4),
                                            LPARAM(6),
                                        );
                                    }
                                } else if item_id != 0 {
                                    let _ = PostMessageW(
                                        Some(hwnd),
                                        PANEL_CHOICE,
                                        WPARAM(kind),
                                        LPARAM(item_id as isize),
                                    );
                                }
                            }
                            PanelHit::Previous => {
                                if let Some(panel) = self.panel.as_mut() {
                                    panel.page = panel.page.saturating_sub(1);
                                    panel.hover = None;
                                }
                                self.redraw(hwnd);
                            }
                            PanelHit::Next => {
                                if let Some(panel) = self.panel.as_mut() {
                                    let max_page = panel.items.len().saturating_sub(1)
                                        / panel.page_size.max(1);
                                    panel.page = (panel.page + 1).min(max_page);
                                    panel.hover = None;
                                }
                                self.redraw(hwnd);
                            }
                        }
                        return;
                    }
                    if let Some(action) = self.pressed.take()
                        && Some(action) == hit
                        && let Some(item) = self.selection.as_ref()
                        && (self.panel.is_some()
                            || self.deadline.is_some_and(|end| Instant::now() < end))
                        && GetForegroundWindow().0 as isize == item.source
                    {
                        if action == Action::Copy {
                            if self.copied_until.is_none() && copy(hwnd, &item.text) {
                                self.confirm_copy(Instant::now());
                                self.redraw(hwnd);
                            }
                        } else if let Some(item) = match action {
                            Action::Search => Some(1),
                            Action::Translate => Some(2),
                            Action::Transform => Some(3),
                            Action::More => Some(4),
                            _ => None,
                        } {
                            let _ =
                                PostMessageW(Some(hwnd), menu::TOOL_MENU, WPARAM(item), LPARAM(0));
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
        self.glass_retry_after.set(None);
        if self.selection.is_some() {
            self.theme_changed(hwnd);
            self.redraw(hwnd);
        }
    }

    pub(super) fn reset_graphics(&mut self, hwnd: HWND) {
        if let Some(surface) = self.glass.get_mut().take() {
            surface.detach();
        }
        self.glass_retry_after.set(None);
        if self.selection.is_some() {
            self.theme_changed(hwnd);
            self.redraw(hwnd);
        }
    }

    pub(super) fn shutdown(&mut self, hwnd: HWND) {
        self.hide(hwnd);
        if let Some(surface) = self.glass.get_mut().take() {
            surface.detach();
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
            self.light = menu::light_surface();
            let _ = set(
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                i32::from(!self.high_contrast && !self.light),
            );
            let theme = menu::Preference::Theme.get();
            let transparency = !self.high_contrast && glass::transparency_enabled();
            // The popup is created with WS_EX_NOREDIRECTIONBITMAP so DWM never allocates a GDI
            // redirection bitmap behind the circular wheel; Composition handles every theme,
            // including High Contrast and WARP software fallback.
            if self.glass.get_mut().is_none()
                && self
                    .glass_retry_after
                    .get()
                    .is_none_or(|until| Instant::now() >= until)
            {
                match glass::Glass::new(hwnd) {
                    Ok(surface) => {
                        *self.glass.get_mut() = Some(surface);
                        self.glass_retry_after.set(None);
                    }
                    Err(_) => {
                        self.glass_retry_after
                            .set(Some(Instant::now() + Duration::from_secs(2)));
                    }
                }
            }
            let using_comp = self.glass.get_mut().is_some();
            let material = if using_comp {
                DWMSBT_NONE
            } else {
                match (transparency, theme) {
                    (true, 3) => DWMSBT_MAINWINDOW,
                    (true, 4) => DWMSBT_TRANSIENTWINDOW,
                    _ => DWMSBT_NONE,
                }
            };
            let margins = if using_comp {
                MARGINS::default()
            } else {
                MARGINS {
                    cxLeftWidth: -1,
                    ..Default::default()
                }
            };
            self.system_backdrop = apply_backdrop(hwnd, material, margins);
            let mut rect = RECT::default();
            if GetClientRect(hwnd, &mut rect).is_ok() {
                self.update_window_frame(hwnd, rect.right - rect.left, rect.bottom - rect.top);
            }
        }
    }

    fn update_window_frame(&self, hwnd: HWND, width: i32, height: i32) {
        let using_comp = self.glass.try_borrow().is_ok_and(|g| g.is_some());
        let circular = self.is_circular();
        // SAFETY: Updates DWM frame attributes and region solely on our owned popup HWND.
        unsafe {
            let corner = if circular {
                DWMWCP_DONOTROUND.0
            } else {
                DWMWCP_ROUND.0
            };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const i32).cast(),
                size_of::<i32>() as u32,
            );
            let border: u32 = if using_comp || circular {
                DWMWA_COLOR_NONE
            } else {
                DWMWA_COLOR_DEFAULT
            };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                (&border as *const u32).cast(),
                size_of::<u32>() as u32,
            );
            if !using_comp && circular && width > 0 && height > 0 {
                let region = CreateEllipticRgn(0, 0, width + 1, height + 1);
                if !region.is_invalid() && SetWindowRgn(hwnd, Some(region), false) == 0 {
                    let _ = DeleteObject(region.into());
                }
            } else {
                SetWindowRgn(hwnd, None, false);
            }
        }
    }

    fn redraw(&mut self, hwnd: HWND) {
        let mut draw_ok = false;
        let mut failed_comp = false;
        // SAFETY: The toolbar owns hwnd. Its Composition resources are bound to this thread.
        unsafe {
            let mut glass = self.glass.borrow_mut();
            let mut bounds = RECT::default();
            if GetClientRect(hwnd, &mut bounds).is_ok()
                && let Some(surface) = glass.as_mut()
            {
                if surface
                    .draw(self, bounds.right, bounds.bottom, menu::tr())
                    .is_ok()
                {
                    draw_ok = true;
                } else {
                    if let Some(broken) = glass.take() {
                        broken.detach();
                    }
                    // Attempt one immediate DirectComposition rebuild (including WARP fallback)
                    // so GPU TDR / display resets recover visibly on WS_EX_NOREDIRECTIONBITMAP.
                    if let Ok(mut rebuilt) = glass::Glass::new(hwnd) {
                        if rebuilt
                            .draw(self, bounds.right, bounds.bottom, menu::tr())
                            .is_ok()
                        {
                            *glass = Some(rebuilt);
                            self.glass_retry_after.set(None);
                            draw_ok = true;
                        } else {
                            rebuilt.detach();
                            failed_comp = true;
                        }
                    } else {
                        failed_comp = true;
                    }
                }
            } else if glass.is_none() {
                failed_comp = true;
            }
        }
        if draw_ok {
            return;
        }
        if failed_comp {
            self.glass_retry_after
                .set(Some(Instant::now() + Duration::from_secs(2)));
            // Never keep an invisible WS_EX_NOREDIRECTIONBITMAP popup shown when Composition failed.
            self.hide(hwnd);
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
            let mut client = RECT::default();
            if GetClientRect(hwnd, &mut client).is_ok()
                && glass::draw_dc(dc, self, client, menu::tr())
            {
                let _ = EndPaint(hwnd, &paint);
                return;
            }
            let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
            let old_brush = SelectObject(dc, brush.into());
            let light = self.light;
            let text_color = if self.high_contrast {
                COLORREF(GetSysColor(COLOR_WINDOWTEXT))
            } else {
                if light {
                    rgb(0, 0, 0)
                } else {
                    rgb(244, 244, 247)
                }
            };
            // Black leaves the extended client frame clear for the DWM material.
            let background = if self.system_backdrop {
                COLORREF(0)
            } else if self.high_contrast {
                COLORREF(GetSysColor(COLOR_WINDOW))
            } else {
                solid_background(menu::Preference::Theme.get(), light)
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
            let tr = menu::tr();
            let wheel_mode = self.is_wheel();
            if wheel_mode {
                let (inner_r, outer_r) = self.wheel_radii();
                let (cx_f, cy_f) = self.wheel_center();
                let cx = self.px(cx_f.round() as i32);
                let cy = self.px(cy_f.round() as i32);
                let inner_px = self.px(inner_r.round() as i32);
                let outer_px = self.px(outer_r.round() as i32);
                let divider_color = if self.high_contrast {
                    COLORREF(GetSysColor(COLOR_WINDOWTEXT))
                } else if light {
                    rgb(210, 215, 224)
                } else {
                    rgb(72, 78, 90)
                };
                if let Some(hovered) = self.hover
                    && let Some(index) = self.actions.iter().position(|&item| item == hovered)
                {
                    let count = self.actions.len() as f64;
                    let step = std::f64::consts::TAU / count;
                    let start = -std::f64::consts::FRAC_PI_2 + (index as f64 - 0.5) * step;
                    let end = start + step;
                    let hover_color = if self.high_contrast {
                        COLORREF(GetSysColor(COLOR_HIGHLIGHT))
                    } else if light {
                        rgb(220, 232, 248)
                    } else {
                        rgb(52, 66, 88)
                    };
                    let _ = SetDCBrushColor(dc, hover_color);
                    let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
                    // GDI Pie winds counter-clockwise from radial1 to radial2.
                    let x1 = cx + (end.cos() * f64::from(outer_px)).round() as i32;
                    let y1 = cy + (end.sin() * f64::from(outer_px)).round() as i32;
                    let x2 = cx + (start.cos() * f64::from(outer_px)).round() as i32;
                    let y2 = cy + (start.sin() * f64::from(outer_px)).round() as i32;
                    let _ = Pie(
                        dc,
                        cx - outer_px,
                        cy - outer_px,
                        cx + outer_px,
                        cy + outer_px,
                        x1,
                        y1,
                        x2,
                        y2,
                    );
                    let _ = SelectObject(dc, old_pen);
                }
                let pen = CreatePen(PS_SOLID, self.px(2).max(1), divider_color);
                let old_pen = SelectObject(dc, pen.into());
                let count = self.actions.len();
                for index in 0..count {
                    let angle = -std::f64::consts::FRAC_PI_2
                        + (index as f64 - 0.5) * std::f64::consts::TAU / count as f64;
                    let (sin, cos) = angle.sin_cos();
                    let _ = MoveToEx(
                        dc,
                        cx + (cos * f64::from(inner_px)).round() as i32,
                        cy + (sin * f64::from(inner_px)).round() as i32,
                        None,
                    );
                    let _ = LineTo(
                        dc,
                        cx + (cos * f64::from(outer_px)).round() as i32,
                        cy + (sin * f64::from(outer_px)).round() as i32,
                    );
                }
                let hub_fill = if self.high_contrast {
                    COLORREF(GetSysColor(COLOR_WINDOW))
                } else if self.system_backdrop {
                    COLORREF(0)
                } else if light {
                    rgb(245, 247, 250)
                } else {
                    rgb(22, 24, 30)
                };
                let _ = SetDCBrushColor(dc, hub_fill);
                let _ = Ellipse(
                    dc,
                    cx - inner_px,
                    cy - inner_px,
                    cx + inner_px,
                    cy + inner_px,
                );
                let _ = SelectObject(dc, old_pen);
                let _ = DeleteObject(pen.into());
                if let Some(active) = self
                    .hover
                    .or_else(|| self.copied_until.is_some().then_some(Action::Copy))
                {
                    let confirmed = active == Action::Copy && self.copied_until.is_some();
                    let _ = SetTextColor(dc, text_color);
                    let mut hub_label: Vec<_> =
                        active.label(tr, confirmed).encode_utf16().collect();
                    let mut hub_rect = RECT {
                        left: cx - inner_px + self.px(4),
                        top: cy - inner_px + self.px(4),
                        right: cx + inner_px - self.px(4),
                        bottom: cy + inner_px - self.px(4),
                    };
                    DrawTextW(
                        dc,
                        &mut hub_label,
                        &mut hub_rect,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                }
            }
            for (index, action) in self.actions.iter().copied().enumerate() {
                let (left, top) = self.cell(index);
                let right = self.px(left + 76);
                let (left, top) = (self.px(left), self.px(top));
                let confirmed = action == Action::Copy && self.copied_until.is_some();
                let mut ink = if self.enabled.contains(&action) {
                    text_color
                } else if self.high_contrast {
                    COLORREF(GetSysColor(COLOR_GRAYTEXT))
                } else {
                    rgb(154, 155, 163)
                };
                if self.hover == Some(action) && !confirmed {
                    if self.high_contrast {
                        ink = COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT));
                    }
                    if !wheel_mode {
                        let color = if self.high_contrast {
                            COLORREF(GetSysColor(COLOR_HIGHLIGHT))
                        } else if light {
                            rgb(224, 230, 235)
                        } else {
                            rgb(53, 56, 64)
                        };
                        let _ = SetDCBrushColor(dc, color);
                        let old = SelectObject(dc, GetStockObject(NULL_PEN));
                        let _ = RoundRect(
                            dc,
                            left + self.px(2),
                            top + self.px(5),
                            right - self.px(2),
                            top + self.px(59),
                            self.px(17),
                            self.px(17),
                        );
                        let _ = SelectObject(dc, old);
                    }
                }
                if confirmed && !self.high_contrast {
                    ink = if light {
                        rgb(0, 102, 62)
                    } else {
                        rgb(151, 236, 191)
                    };
                }
                if self.content != 2 {
                    let pen = CreatePen(PS_SOLID, self.px(2).max(1), ink);
                    let old_pen = SelectObject(dc, pen.into());
                    draw_icon(
                        dc,
                        action,
                        confirmed,
                        left + self.px(28),
                        top + self.px(if self.content == 1 { 22 } else { 11 }),
                        |value| self.px(value),
                    );
                    let _ = SelectObject(dc, old_pen);
                    let _ = DeleteObject(pen.into());
                }
                if self.content != 1 {
                    let _ = SetTextColor(dc, ink);
                    let mut label: Vec<_> = action.label(tr, confirmed).encode_utf16().collect();
                    let mut bounds = RECT {
                        left,
                        top: top + self.px(if self.content == 2 { 0 } else { 34 }),
                        right,
                        bottom: top + self.px(if self.content == 2 { 64 } else { 57 }),
                    };
                    DrawTextW(
                        dc,
                        &mut label,
                        &mut bounds,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }
            }
            for (row, label, left, top, width, enabled) in self.panel_rows() {
                let mut bounds = RECT {
                    left: self.px(left),
                    top: self.px(top),
                    right: self.px(left + width),
                    bottom: self.px(top + ROW_HEIGHT),
                };
                if self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.hover == Some(row))
                {
                    let _ = SetDCBrushColor(
                        dc,
                        if light {
                            rgb(225, 231, 241)
                        } else {
                            rgb(52, 58, 70)
                        },
                    );
                    let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
                    let _ = RoundRect(
                        dc,
                        bounds.left,
                        bounds.top,
                        bounds.right,
                        bounds.bottom,
                        self.px(12),
                        self.px(12),
                    );
                    let _ = SelectObject(dc, old_pen);
                }
                let _ = SetTextColor(
                    dc,
                    if enabled {
                        text_color
                    } else {
                        rgb(135, 139, 150)
                    },
                );
                let mut label: Vec<_> = label.encode_utf16().collect();
                bounds.left += self.px(9);
                bounds.right -= self.px(8);
                DrawTextW(
                    dc,
                    &mut label,
                    &mut bounds,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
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

    fn is_wheel(&self) -> bool {
        self.radial && self.actions.len() > 1
    }

    fn is_radial_subwheel(&self) -> bool {
        self.panel
            .as_ref()
            .is_some_and(|panel| panel.radial_subwheel)
    }

    fn is_circular(&self) -> bool {
        self.is_wheel()
            && self
                .panel
                .as_ref()
                .is_none_or(|panel| panel.radial_subwheel)
    }

    fn wheel_radii(&self) -> (f32, f32) {
        wheel_radii_for(self.actions.len())
    }

    fn active_wheel_radii(&self) -> (f32, f32) {
        let (main_in, main_out) = self.wheel_radii();
        if let Some(panel) = self.panel.as_ref().filter(|p| p.radial_subwheel) {
            let slots = if panel.items.len() > 8 {
                7
            } else {
                panel.items.len().max(2)
            };
            let (_, sub_out) = wheel_radii_for(slots);
            let outer_r = main_out.max(sub_out);
            let inner_r = (outer_r * 0.33).round();
            (inner_r, outer_r)
        } else {
            (main_in, main_out)
        }
    }

    fn wheel_center(&self) -> (f32, f32) {
        let (_, outer_r) = self.active_wheel_radii();
        (outer_r, outer_r)
    }

    fn panel_action(&self) -> Option<Action> {
        self.panel.as_ref().and_then(|panel| match panel.kind {
            1 => Some(Action::Search),
            2 => Some(Action::Translate),
            3 => Some(Action::Transform),
            4 => Some(Action::More),
            _ => None,
        })
    }

    fn panel_divider_y(&self) -> Option<f32> {
        let panel = self.panel.as_ref().filter(|p| !p.radial_subwheel)?;
        Some(if panel.list_y > panel.toolbar_y {
            panel.list_y as f32 + 0.5
        } else {
            panel.toolbar_y as f32 - 0.5
        })
    }

    fn logical_size(&self) -> (i32, i32) {
        if self.is_wheel() {
            let (_, outer_r) = self.wheel_radii();
            let diameter = (outer_r * 2.0).round() as i32;
            (diameter, diameter)
        } else {
            (16 + 76 * self.actions.len() as i32, 64)
        }
    }

    fn cell(&self, index: usize) -> (i32, i32) {
        if !self.is_wheel() {
            return (
                8 + 76 * index as i32,
                self.panel.as_ref().map_or(0, |p| p.toolbar_y),
            );
        }
        let angle = std::f64::consts::TAU * index as f64 / self.actions.len() as f64;
        let (inner_r, outer_r) = self.wheel_radii();
        let radius = f64::from(inner_r + (outer_r - inner_r) * 0.54);
        let (cx, cy) = self.wheel_center();
        let (sin, cos) = angle.sin_cos();
        (
            (f64::from(cx) + sin * radius).round() as i32 - 38,
            (f64::from(cy) - cos * radius).round() as i32 - 31,
        )
    }

    fn hit(&self, x: i32, y: i32) -> Option<Action> {
        if self.is_radial_subwheel() {
            return None;
        }
        if self.is_wheel() {
            let (inner_r, outer_r) = self.wheel_radii();
            let (cx_f, cy_f) = self.wheel_center();
            let cx = f64::from(cx_f) * f64::from(self.dpi) / 96.0;
            let cy = f64::from(cy_f) * f64::from(self.dpi) / 96.0;
            let dx = f64::from(x) - cx;
            let dy = f64::from(y) - cy;
            let dist = dx.hypot(dy);
            let inner_px = f64::from(inner_r) * f64::from(self.dpi) / 96.0;
            let outer_px = f64::from(outer_r) * f64::from(self.dpi) / 96.0;
            if dist < inner_px || dist > outer_px {
                return None;
            }
            let count = self.actions.len();
            let step = std::f64::consts::TAU / count as f64;
            let angle = dx.atan2(-dy).rem_euclid(std::f64::consts::TAU);
            let index = (((angle + step * 0.5).rem_euclid(std::f64::consts::TAU)) / step).floor()
                as usize
                % count;
            let action = *self.actions.get(index)?;
            return self.enabled.contains(&action).then_some(action);
        }
        self.actions
            .iter()
            .copied()
            .enumerate()
            .find_map(|(index, action)| {
                let (left, top) = self.cell(index);
                ((self.px(left)..self.px(left + 76)).contains(&x)
                    && (self.px(top + 5)..self.px(top + 59)).contains(&y)
                    && self.enabled.contains(&action))
                .then_some(action)
            })
    }

    fn px(&self, dip: i32) -> i32 {
        dip * self.dpi / 96
    }

    fn hide(&mut self, hwnd: HWND) {
        self.selection = None;
        self.panel = None;
        PANEL_OWNER.with(|owner| owner.set(None));
        self.deadline = None;
        self.copied_until = None;
        // SAFETY: The timer and window are owned by this UI thread.
        unsafe {
            let _ = KillTimer(Some(hwnd), IDLE_TIMER);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn wheel_radii_for(count: usize) -> (f32, f32) {
    let count = count.max(2) as f64;
    let angle = std::f64::consts::PI / count;
    let mid_r = ((42.0 / angle.sin()).ceil() as f32).max(74.0);
    let outer_r = (mid_r / 0.68).round();
    let inner_r = (outer_r * 0.33).round();
    (inner_r, outer_r)
}

fn action_available(action: Action, has_text: bool, editable: bool, clipboard_text: bool) -> bool {
    match action {
        Action::Paste => editable && clipboard_text,
        Action::Copy | Action::Search | Action::Translate | Action::Transform | Action::More => {
            has_text
        }
        Action::Cut | Action::Delete => editable && has_text,
    }
}

pub(super) fn solid_background(theme: usize, light: bool) -> COLORREF {
    if theme == 5 {
        rgb(28, 28, 28)
    } else if light {
        rgb(255, 255, 255)
    } else {
        rgb(0, 0, 0)
    }
}

pub(super) fn apply_backdrop(
    hwnd: HWND,
    material: DWM_SYSTEMBACKDROP_TYPE,
    margins: MARGINS,
) -> bool {
    // SAFETY: Only the supplied app window is updated, with correctly sized DWM arguments.
    unsafe {
        let set = |value: DWM_SYSTEMBACKDROP_TYPE| {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&value.0 as *const i32).cast(),
                size_of::<i32>() as u32,
            )
        };
        if material != DWMSBT_NONE
            && set(material).is_ok()
            && DwmExtendFrameIntoClientArea(hwnd, &margins).is_ok()
        {
            return true;
        }
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS::default());
        let _ = set(DWMSBT_NONE);
        false
    }
}

const fn rgb(red: u32, green: u32, blue: u32) -> COLORREF {
    COLORREF(red | green << 8 | blue << 16)
}

pub(super) fn draw_icon(
    dc: HDC,
    action: Action,
    confirmed: bool,
    x: i32,
    y: i32,
    px: impl Fn(i32) -> i32,
) {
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

pub(super) fn icon_paths(action: Action, confirmed: bool) -> &'static [&'static [(i32, i32)]] {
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
        (Action::Search, _) => &[
            &[
                (11, 4),
                (6, 4),
                (3, 7),
                (3, 11),
                (6, 14),
                (11, 14),
                (14, 11),
                (14, 7),
                (11, 4),
            ],
            &[(13, 13), (18, 18)],
        ],
        (Action::Translate, _) => &[
            &[(2, 5), (11, 5)],
            &[(6, 2), (6, 5)],
            &[(3, 8), (10, 14)],
            &[(10, 5), (8, 10), (3, 14)],
            &[(11, 17), (15, 8), (19, 17)],
            &[(13, 13), (17, 13)],
        ],
        (Action::Transform, _) => &[&[(3, 7), (17, 7), (13, 3)], &[(17, 13), (3, 13), (7, 17)]],
        (Action::More, _) => &[
            &[(3, 10), (5, 10)],
            &[(9, 10), (11, 10)],
            &[(15, 10), (17, 10)],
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

pub(super) fn send_edit(action: Action, source: isize) -> bool {
    let key = match action {
        Action::Cut => VK_X,
        Action::Paste => VK_V,
        Action::Delete => VK_DELETE,
        _ => return false,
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
    dispatch_input(sequence, source)
}

pub(super) fn send_replacement(text: &[u16], source: isize) -> bool {
    let mut inputs = Vec::with_capacity(text.len() * 2);
    for &unit in text {
        for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wScan: unit,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            });
        }
    }
    dispatch_input(&inputs, source)
}

fn dispatch_input(inputs: &[INPUT], source: isize) -> bool {
    // SAFETY: This runs only after an explicit click and fresh UIA selection verification.
    // SendInput respects the Windows integrity boundary. Do not inherit user modifiers.
    unsafe {
        if [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
            .iter()
            .any(|vk| GetAsyncKeyState(i32::from(vk.0)) < 0)
            || GetForegroundWindow().0 as isize != source
        {
            return false;
        }
        SendInput(inputs, size_of::<INPUT>() as i32) as usize == inputs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attached_panel_preserves_toolbar_hit_targets_and_pages_choices() {
        let mut surface = Surface::new();
        surface.actions = vec![Action::Copy, Action::Transform];
        surface.enabled = surface.actions.clone();
        surface.panel = Some(Panel {
            kind: 3,
            items: (1..=10).map(|id| (id, id.to_string())).collect(),
            page: 0,
            page_size: 7,
            hover: None,
            pressed: None,
            original: RECT::default(),
            toolbar_y: 0,
            list_y: 64,
            width: 296,
            radial_subwheel: false,
        });
        assert!(surface.hit(110, 20) == Some(Action::Transform));
        assert!(surface.panel_hit(15, 75) == Some(PanelHit::Item(0)));
        let pager = surface.panel_pagination().expect("paged");
        assert_eq!(pager.previous.width, pager.next.width);
        assert!(!pager.previous.enabled);
        assert!(pager.next.enabled);
        assert!(pager.previous.left > 100);
        assert!(
            surface
                .panel_hit(pager.previous.left + 10, pager.previous.top + 10)
                .is_none()
        );
        assert!(
            surface.panel_hit(pager.next.left + 10, pager.next.top + 10) == Some(PanelHit::Next)
        );
        surface.panel.as_mut().unwrap().page = 1;
        let pager2 = surface.panel_pagination().expect("paged");
        assert!(pager2.previous.enabled);
        assert!(!pager2.next.enabled);
        assert!(surface.panel_hit(15, 75) == Some(PanelHit::Item(7)));
        assert!(
            surface.panel_hit(pager2.previous.left + 10, pager2.previous.top + 10)
                == Some(PanelHit::Previous)
        );
        assert!(
            surface
                .panel_hit(pager2.next.left + 10, pager2.next.top + 10)
                .is_none()
        );
    }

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
        assert_eq!(
            allowed,
            [false, false, true, false, false, false, false, false]
        );
        for action in ACTIONS {
            assert!(!action_available(action, false, true, false));
            assert!(!action_available(action, false, false, true));
        }
    }

    #[test]
    fn radial_buttons_share_geometry_with_hit_testing() {
        let mut surface = Surface::new();
        surface.radial = true;
        surface.actions = ACTIONS.to_vec();
        surface.enabled = surface.actions.clone();
        let (width, height) = surface.logical_size();
        assert_eq!(width, height);
        for (index, action) in ACTIONS.into_iter().enumerate() {
            let (left, top) = surface.cell(index);
            assert!(surface.hit(left + 38, top + 31) == Some(action));
        }
        assert!(surface.hit(width / 2, height / 2).is_none());
    }

    #[test]
    fn radial_subwheel_opens_pure_circular_second_wheel_without_box() {
        let mut surface = Surface::new();
        surface.radial = true;
        surface.actions = ACTIONS.to_vec();
        surface.enabled = surface.actions.clone();
        let (w, _) = surface.logical_size();
        surface.panel = Some(Panel {
            kind: 4,
            items: vec![
                (2, "Düz metin\nkopyala".into()),
                (5, "Dönüştür ›".into()),
                (3, "Çevir".into()),
                (6, "Ara".into()),
                (7, "Ayarlar".into()),
                (0, "2 kelime\n13 krk · 1 str".into()),
            ],
            page: 0,
            page_size: 6,
            hover: None,
            pressed: None,
            original: RECT::default(),
            toolbar_y: 0,
            list_y: 0,
            width: w,
            radial_subwheel: true,
        });
        assert!(surface.is_circular());
        assert!(surface.is_radial_subwheel());
        assert!(surface.panel_divider_y().is_none());
        assert!(surface.panel_pagination().is_none());
        let (inner_r, outer_r) = surface.active_wheel_radii();
        let cx = outer_r.round() as i32;
        let cy = outer_r.round() as i32;
        // Center hub returns Back, main wheel hits are suppressed.
        assert!(
            surface
                .hit(cx, cy - ((inner_r + outer_r) * 0.5) as i32)
                .is_none()
        );
        assert!(surface.panel_hit(cx, cy) == Some(PanelHit::Back));
        // Top slice (12 o'clock) hits item 0 ("Düz metin kopyala").
        assert!(
            surface.panel_hit(cx, cy - ((inner_r + outer_r) * 0.5) as i32)
                == Some(PanelHit::Item(0))
        );
        // Paged 27-item Transform sub-wheel keeps 7 symmetric wedges with fixed Prev/Next.
        surface.panel.as_mut().unwrap().kind = 3;
        surface.panel.as_mut().unwrap().items = (1..=27).map(|i| (i, format!("T{i}"))).collect();
        surface.panel.as_mut().unwrap().page_size = SUBWHEEL_PAGE_SIZE;
        let slots = surface.subwheel_slots();
        assert_eq!(slots.len(), 7);
        assert!(slots[3].hit == PanelHit::Next && slots[3].enabled);
        assert!(slots[4].hit == PanelHit::Previous && !slots[4].enabled);
        assert_eq!(surface.subwheel_page_text().as_deref(), Some("1 / 6"));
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

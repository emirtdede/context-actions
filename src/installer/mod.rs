//! Vellium standard 640x420 frameless monochrome dark Setup & Uninstall UI in pure Rust
//! using Direct2D, DirectWrite, and per-pixel alpha layered rendering (UpdateLayeredWindow).
mod i18n;
mod ops;

use i18n::{LOCALES, Locale};
use ops::{
    APP_NAME, APP_VERSION, ExistingInstall, InstallConfig, ProgressStage, UninstallConfig,
    default_install_dir, detect_existing_install, estimated_size_mb, launch_installed,
    pick_folder_dialog, run_install, run_uninstall, schedule_self_cleanup,
};
use std::{cell::RefCell, path::PathBuf, sync::Mutex, time::Instant};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::*,
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK,
                VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
                VK_UP,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

const CARD_W: f32 = 640.0;
const CARD_H: f32 = 420.0;
const SHADOW_PAD: f32 = 12.0;
const WIN_W: f32 = CARD_W + SHADOW_PAD * 2.0; // 664
const WIN_H: f32 = CARD_H + SHADOW_PAD * 2.0; // 444
const CARD_RADIUS: f32 = 22.0;
const TITLEBAR_H: f32 = 42.0;

const ANIM_TIMER: usize = 1;
const COPIED_TIMER: usize = 2;
const WM_WORKER_EVENT: u32 = WM_APP + 40;
const INSTALLER_MUTEX_NAME: PCWSTR = w!("Local\\Vellium.ContextActions.Installer");

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Setup,
    Uninstall,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Welcome,
    Progress,
    Done,
    Uninstall,
    Uninstalled,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    TitleDrag,
    Minimize,
    Close,
    PrimaryCta,
    SecondaryCta,
    OptionsToggle,
    HideOptions,
    LangDropdown,
    LangOption(usize),
    PathInput,
    BrowseDir,
    CheckDesktop,
    CheckStartMenu,
    CheckAutostart,
    OptionsInstallCta,
    CheckDeleteData,
    CopyError,
}

#[derive(Clone, Copy)]
struct RectF {
    l: f32,
    t: f32,
    r: f32,
    b: f32,
}

impl RectF {
    const fn new(l: f32, t: f32, w: f32, h: f32) -> Self {
        Self {
            l,
            t,
            r: l + w,
            b: t + h,
        }
    }

    fn mirror(self, rtl: bool) -> Self {
        if rtl {
            Self {
                l: CARD_W - self.r,
                t: self.t,
                r: CARD_W - self.l,
                b: self.b,
            }
        } else {
            self
        }
    }

    fn contains(self, x: f32, y: f32) -> bool {
        x >= self.l && x <= self.r && y >= self.t && y <= self.b
    }

    fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: SHADOW_PAD + self.l,
            top: SHADOW_PAD + self.t,
            right: SHADOW_PAD + self.r,
            bottom: SHADOW_PAD + self.b,
        }
    }
}

enum WorkerEvent {
    Progress {
        percent: u8,
        stage: ProgressStage,
    },
    InstallDone {
        exe_path: PathBuf,
    },
    UninstallDone {
        deferred_dir: Option<PathBuf>,
        deleted_data: bool,
    },
    Failed {
        is_uninstall: bool,
        message: String,
    },
}

static WORKER_EVENTS: Mutex<Vec<WorkerEvent>> = Mutex::new(Vec::new());

struct UiState {
    mode: Mode,
    screen: Screen,
    screen_changed_at: Instant,
    started_at: Instant,
    reduced_motion: bool,
    high_contrast: bool,
    scale: f32,
    locale: Locale,
    existing: Option<ExistingInstall>,
    install_dir: String,
    desktop_shortcut: bool,
    start_menu_shortcut: bool,
    autostart: bool,
    delete_user_data: bool,
    deleted_data_result: bool,
    options_open: bool,
    options_anim: f32, // 0.0 closed -> 1.0 open
    options_anim_from: f32,
    options_anim_at: Instant,
    lang_menu_open: bool,
    path_focused: bool,
    path_all_selected: bool,
    progress_pct: u8,
    progress_stage: ProgressStage,
    progress_is_uninstall: bool,
    installed_exe: Option<PathBuf>,
    deferred_self_cleanup: Option<PathBuf>,
    error_is_uninstall: bool,
    error_message: String,
    error_copied: bool,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    focused_hit: Option<Hit>,
    lang_focus_idx: usize,
    locale_changed: bool,
    worker_busy: bool,
    fast_timer: bool,
}

impl UiState {
    fn new(mode: Mode, initial_dir: Option<PathBuf>) -> Self {
        let existing = detect_existing_install();
        let autostart = existing.is_some() && crate::menu::has_startup_entry();
        Self::new_with(mode, initial_dir, existing, autostart)
    }

    fn new_with(
        mode: Mode,
        initial_dir: Option<PathBuf>,
        existing: Option<ExistingInstall>,
        autostart: bool,
    ) -> Self {
        let now = Instant::now();
        let dir = initial_dir
            .or_else(|| existing.as_ref().map(|e| e.install_dir.clone()))
            .unwrap_or_else(default_install_dir);
        let locale = Locale::detect_system();
        let lang_focus_idx = LOCALES.iter().position(|&l| l == locale).unwrap_or(0);
        Self {
            mode,
            screen: match mode {
                Mode::Setup => Screen::Welcome,
                Mode::Uninstall => Screen::Uninstall,
            },
            screen_changed_at: now,
            started_at: now,
            reduced_motion: !animations_enabled(),
            high_contrast: high_contrast_enabled(),
            scale: 1.0,
            locale,
            existing,
            install_dir: dir.to_string_lossy().into_owned(),
            desktop_shortcut: true,
            start_menu_shortcut: true,
            autostart,
            delete_user_data: false,
            deleted_data_result: false,
            options_open: false,
            options_anim: 0.0,
            options_anim_from: 0.0,
            options_anim_at: now,
            lang_menu_open: false,
            path_focused: false,
            path_all_selected: false,
            progress_pct: 0,
            progress_stage: ProgressStage::Validate,
            progress_is_uninstall: mode == Mode::Uninstall,
            installed_exe: None,
            deferred_self_cleanup: None,
            error_is_uninstall: false,
            error_message: String::new(),
            error_copied: false,
            hover: None,
            pressed: None,
            focused_hit: None,
            lang_focus_idx,
            locale_changed: false,
            worker_busy: false,
            fast_timer: false,
        }
    }

    fn wants_fast_timer(&self) -> bool {
        self.screen == Screen::Progress
            || (self.options_open && self.current_options_anim() < 1.0)
            || (!self.options_open && self.current_options_anim() > 0.0)
            || self.screen_changed_at.elapsed().as_secs_f32() < 0.35
    }

    fn set_screen(&mut self, next: Screen) {
        self.screen = next;
        self.screen_changed_at = Instant::now();
        self.lang_menu_open = false;
        self.path_focused = false;
        self.path_all_selected = false;
        self.hover = None;
        self.pressed = None;
        self.focused_hit = None;
        if next != Screen::Welcome {
            self.options_open = false;
            self.options_anim = 0.0;
        }
    }

    fn set_options_open(&mut self, open: bool) {
        if self.options_open == open {
            return;
        }
        self.options_anim_from = self.current_options_anim();
        self.options_open = open;
        self.options_anim_at = Instant::now();
        self.lang_menu_open = false;
        self.focused_hit = None;
        if !open {
            self.path_focused = false;
            self.path_all_selected = false;
        }
    }

    fn current_options_anim(&self) -> f32 {
        let target = if self.options_open { 1.0 } else { 0.0 };
        if self.reduced_motion {
            return target;
        }
        let elapsed = self.options_anim_at.elapsed().as_secs_f32();
        let t = (elapsed / 0.34).clamp(0.0, 1.0);
        let eased = cubic_out_vellium(t);
        self.options_anim_from + (target - self.options_anim_from) * eased
    }

    fn fade_up_progress(&self) -> (f32, f32) {
        if self.reduced_motion {
            return (1.0, 0.0);
        }
        let t = (self.screen_changed_at.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
        let e = cubic_out_vellium(t);
        (e, (1.0 - e) * 4.0)
    }
}

fn cubic_out_vellium(t: f32) -> f32 {
    // Smooth fast-out approximation matching cubic-bezier(0.22, 1, 0.36, 1).
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

thread_local! {
    static STATE: RefCell<Option<UiState>> = const { RefCell::new(None) };
    static PAINTER: RefCell<Option<InstallerPainter>> = const { RefCell::new(None) };
}

pub(crate) fn parse_cli_mode() -> Option<(Mode, Option<PathBuf>)> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mode = None;
    let mut custom_dir = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a.eq_ignore_ascii_case("--setup")
            || a.eq_ignore_ascii_case("--install")
            || a.eq_ignore_ascii_case("?setup=1")
        {
            mode = Some(Mode::Setup);
        } else if a.eq_ignore_ascii_case("--uninstall") || a.eq_ignore_ascii_case("?uninstall=1") {
            mode = Some(Mode::Uninstall);
        } else if a.eq_ignore_ascii_case("--install-dir")
            && let Some(next) = args.get(i + 1)
        {
            custom_dir = Some(PathBuf::from(next));
            i += 1;
        }
        i += 1;
    }
    mode.map(|m| (m, custom_dir))
}

pub(crate) fn run(mode: Mode, initial_dir: Option<PathBuf>) -> Result<()> {
    let Some(_guard) = crate::acquire_single_instance(INSTALLER_MUTEX_NAME) else {
        // SAFETY: Brings the already-running installer window to the foreground.
        unsafe {
            if let Ok(existing) = FindWindowW(w!("VelliumContextActionsSetup"), None)
                && !existing.is_invalid()
            {
                let mut pid = 0_u32;
                GetWindowThreadProcessId(existing, Some(&mut pid));
                if pid != 0 {
                    let _ = AllowSetForegroundWindow(pid);
                }
                let _ = ShowWindow(existing, SW_RESTORE);
                let _ = SetForegroundWindow(existing);
            }
        }
        return Ok(());
    };
    // SAFETY: Standard Win32 message loop for our frameless layered installer window.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("VelliumContextActionsSetup");
        let big_icon = crate::menu::app_icon_large().unwrap_or_default();
        let small_icon = crate::menu::app_icon_small().unwrap_or_default();
        let def = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: big_icon,
            hIconSm: small_icon,
            ..Default::default()
        };
        if RegisterClassExW(&def) == 0 {
            return Err(windows::core::Error::from_thread());
        }

        let initial_state = UiState::new(mode, initial_dir);
        let title_str = match mode {
            Mode::Setup => initial_state.locale.strings().setup_window_title,
            Mode::Uninstall => initial_state.locale.strings().uninstall_window_title,
        };
        let title_w = crate::menu::wide(title_str);

        // Center on the monitor containing the cursor.
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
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
        let mut dpi = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let scale =
            compute_installer_window_scale(work.right - work.left, work.bottom - work.top, dpi);
        let px_w = (WIN_W * scale).round() as i32;
        let px_h = (WIN_H * scale).round() as i32;
        let x = (work.left + ((work.right - work.left - px_w) / 2))
            .clamp(work.left, (work.right - px_w).max(work.left));
        let y = (work.top + ((work.bottom - work.top - px_h) / 2))
            .clamp(work.top, (work.bottom - px_h).max(work.top));

        let mut st = initial_state;
        st.scale = scale;
        STATE.with(|cell| *cell.borrow_mut() = Some(st));

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_APPWINDOW,
            class,
            PCWSTR(title_w.as_ptr()),
            WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU,
            x,
            y,
            px_w,
            px_h,
            None,
            None,
            Some(instance),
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

        render_layered(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetTimer(Some(hwnd), ANIM_TIMER, 80, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let cleanup_dir = STATE.with(|cell| {
            cell.borrow_mut()
                .take()
                .and_then(|s| s.deferred_self_cleanup)
        });
        PAINTER.with(|slot| *slot.borrow_mut() = None);
        crate::menu::release_icon();
        if let Some(dir) = cleanup_dir {
            schedule_self_cleanup(&dir);
        }
    }
    Ok(())
}

fn compute_installer_window_scale(work_w: i32, work_h: i32, dpi: u32) -> f32 {
    let avail_w = (work_w - 16).max(320) as f32;
    let avail_h = (work_h - 16).max(240) as f32;
    (dpi.max(96) as f32 / 96.0)
        .min(avail_w / WIN_W)
        .min(avail_h / WIN_H)
        .max(0.5)
}

fn animations_enabled() -> bool {
    let mut enabled = windows::core::BOOL(1);
    // SAFETY: Standard read-only SPI_GETCLIENTAREAANIMATION query.
    unsafe {
        if SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut windows::core::BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
        {
            return enabled.as_bool();
        }
    }
    true
}

fn high_contrast_enabled() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: Standard read-only SPI_GETHIGHCONTRAST query.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&mut hc as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

// Geometry helpers in card-local logical space [0..640, 0..420].
fn title_close_rect(rtl: bool) -> RectF {
    RectF::new(CARD_W - 8.0 - 34.0, 7.0, 34.0, 28.0).mirror(rtl)
}

fn title_min_rect(rtl: bool, hide_close: bool) -> RectF {
    let x = if hide_close {
        CARD_W - 8.0 - 34.0
    } else {
        CARD_W - 8.0 - 34.0 - 2.0 - 34.0
    };
    RectF::new(x, 7.0, 34.0, 28.0).mirror(rtl)
}

fn title_lang_rect(rtl: bool) -> RectF {
    RectF::new(
        CARD_W - 8.0 - 34.0 - 2.0 - 34.0 - 6.0 - 132.0,
        8.0,
        132.0,
        26.0,
    )
    .mirror(rtl)
}

fn welcome_cta_rect() -> RectF {
    RectF::new((CARD_W - 204.0) * 0.5, 266.0, 204.0, 46.0)
}

fn welcome_options_rect() -> RectF {
    RectF::new((CARD_W - 136.0) * 0.5, 320.0, 136.0, 30.0)
}

fn options_hide_rect(rtl: bool, sheet_y: f32) -> RectF {
    RectF::new(CARD_W - 24.0 - 116.0, sheet_y + 12.0, 116.0, 28.0).mirror(rtl)
}

fn options_lang_rect(rtl: bool, sheet_y: f32) -> RectF {
    RectF::new(CARD_W - 24.0 - 224.0, sheet_y + 52.0, 224.0, 34.0).mirror(rtl)
}

fn options_path_rect(rtl: bool, sheet_y: f32) -> RectF {
    RectF::new(24.0, sheet_y + 114.0, CARD_W - 48.0 - 104.0, 34.0).mirror(rtl)
}

fn options_browse_rect(rtl: bool, sheet_y: f32) -> RectF {
    RectF::new(CARD_W - 24.0 - 96.0, sheet_y + 114.0, 96.0, 34.0).mirror(rtl)
}

fn options_check_rect(rtl: bool, sheet_y: f32, index: usize) -> RectF {
    RectF::new(
        24.0,
        sheet_y + 160.0 + index as f32 * 28.0,
        CARD_W - 48.0,
        24.0,
    )
    .mirror(rtl)
}

fn options_cta_rect(rtl: bool, sheet_y: f32) -> RectF {
    RectF::new(CARD_W - 24.0 - 156.0, sheet_y + 320.0, 156.0, 40.0).mirror(rtl)
}

fn done_secondary_rect(rtl: bool) -> RectF {
    RectF::new(102.0, 342.0, 128.0, 46.0).mirror(rtl)
}

fn done_primary_rect(rtl: bool) -> RectF {
    RectF::new(240.0, 342.0, 298.0, 46.0).mirror(rtl)
}

fn uninstall_card_rect() -> RectF {
    RectF::new(32.0, 220.0, CARD_W - 64.0, 88.0)
}

fn uninstall_cancel_rect(rtl: bool) -> RectF {
    RectF::new(150.0, 342.0, 140.0, 46.0).mirror(rtl)
}

fn uninstall_confirm_rect(rtl: bool) -> RectF {
    RectF::new(300.0, 342.0, 190.0, 46.0).mirror(rtl)
}

fn uninstalled_close_rect() -> RectF {
    RectF::new((CARD_W - 200.0) * 0.5, 342.0, 200.0, 46.0)
}

fn failed_copy_rect(rtl: bool) -> RectF {
    RectF::new(146.0, 342.0, 174.0, 46.0).mirror(rtl)
}

fn failed_close_rect(rtl: bool) -> RectF {
    RectF::new(330.0, 342.0, 164.0, 46.0).mirror(rtl)
}

fn lang_dropdown_anchor(st: &UiState) -> Option<RectF> {
    let rtl = st.locale.is_rtl();
    if st.screen == Screen::Uninstall {
        Some(title_lang_rect(rtl))
    } else if st.screen == Screen::Welcome && st.options_open && st.current_options_anim() > 0.9 {
        Some(options_lang_rect(rtl, TITLEBAR_H))
    } else {
        None
    }
}

fn lang_option_rect(anchor: RectF, index: usize) -> RectF {
    let row_h = 28.0;
    let menu_w = anchor.r - anchor.l;
    let menu_top = anchor.b + 4.0;
    RectF::new(
        anchor.l,
        menu_top + 4.0 + index as f32 * row_h,
        menu_w,
        row_h,
    )
}

fn hit_test(st: &UiState, win_x: f32, win_y: f32) -> Option<Hit> {
    let cx = win_x - SHADOW_PAD;
    let cy = win_y - SHADOW_PAD;
    if !(0.0..=CARD_W).contains(&cx) || !(0.0..=CARD_H).contains(&cy) {
        return None;
    }
    let rtl = st.locale.is_rtl();

    // Open language menu intercepts ALL hits on top of everything so clicking its padding
    // or outside never falls through to controls underneath.
    if st.lang_menu_open
        && let Some(anchor) = lang_dropdown_anchor(st)
    {
        for i in 0..LOCALES.len() {
            if lang_option_rect(anchor, i).contains(cx, cy) {
                return Some(Hit::LangOption(i));
            }
        }
        if anchor.contains(cx, cy) {
            return Some(Hit::LangDropdown);
        }
        return None;
    }

    // Titlebar controls.
    if cy <= TITLEBAR_H {
        let hide_close = st.screen == Screen::Progress;
        if !hide_close && title_close_rect(rtl).contains(cx, cy) {
            return Some(Hit::Close);
        }
        if title_min_rect(rtl, hide_close).contains(cx, cy) {
            return Some(Hit::Minimize);
        }
        if st.screen == Screen::Uninstall && title_lang_rect(rtl).contains(cx, cy) {
            return Some(Hit::LangDropdown);
        }
        return Some(Hit::TitleDrag);
    }

    // Sliding Options Sheet when open on Welcome screen.
    let anim = st.current_options_anim();
    if st.screen == Screen::Welcome && anim > 0.5 {
        let sheet_y = TITLEBAR_H + (1.0 - anim) * CARD_H;
        if cy >= sheet_y {
            if options_hide_rect(rtl, sheet_y).contains(cx, cy) {
                return Some(Hit::HideOptions);
            }
            if options_lang_rect(rtl, sheet_y).contains(cx, cy) {
                return Some(Hit::LangDropdown);
            }
            if options_browse_rect(rtl, sheet_y).contains(cx, cy) {
                return Some(Hit::BrowseDir);
            }
            if options_path_rect(rtl, sheet_y).contains(cx, cy) {
                return Some(Hit::PathInput);
            }
            if options_check_rect(rtl, sheet_y, 0).contains(cx, cy) {
                return Some(Hit::CheckDesktop);
            }
            if options_check_rect(rtl, sheet_y, 1).contains(cx, cy) {
                return Some(Hit::CheckStartMenu);
            }
            if options_check_rect(rtl, sheet_y, 2).contains(cx, cy) {
                return Some(Hit::CheckAutostart);
            }
            if options_cta_rect(rtl, sheet_y).contains(cx, cy) {
                return Some(Hit::OptionsInstallCta);
            }
            return None;
        }
    }

    match st.screen {
        Screen::Welcome => {
            if welcome_cta_rect().contains(cx, cy) {
                return Some(Hit::PrimaryCta);
            }
            if welcome_options_rect().contains(cx, cy) {
                return Some(Hit::OptionsToggle);
            }
        }
        Screen::Progress => {}
        Screen::Done => {
            if done_primary_rect(rtl).contains(cx, cy) {
                return Some(Hit::PrimaryCta);
            }
            if done_secondary_rect(rtl).contains(cx, cy) {
                return Some(Hit::SecondaryCta);
            }
        }
        Screen::Uninstall => {
            if uninstall_card_rect().contains(cx, cy) {
                return Some(Hit::CheckDeleteData);
            }
            if uninstall_confirm_rect(rtl).contains(cx, cy) {
                return Some(Hit::PrimaryCta);
            }
            if uninstall_cancel_rect(rtl).contains(cx, cy) {
                return Some(Hit::SecondaryCta);
            }
        }
        Screen::Uninstalled => {
            if uninstalled_close_rect().contains(cx, cy) {
                return Some(Hit::PrimaryCta);
            }
        }
        Screen::Failed => {
            if failed_copy_rect(rtl).contains(cx, cy) {
                return Some(Hit::CopyError);
            }
            if failed_close_rect(rtl).contains(cx, cy) {
                return Some(Hit::PrimaryCta);
            }
        }
    }
    None
}

fn is_pointer_hit(hit: Option<Hit>) -> bool {
    !matches!(hit, None | Some(Hit::TitleDrag) | Some(Hit::PathInput))
}

fn push_worker_event(hwnd_raw: isize, event: WorkerEvent) {
    if let Ok(mut queue) = WORKER_EVENTS.lock() {
        queue.push(event);
    }
    // SAFETY: Posts a wakeup notification to the live installer HWND on the UI thread.
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd_raw as _)),
            WM_WORKER_EVENT,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

fn start_install_worker(hwnd: HWND, st: &mut UiState) {
    if st.worker_busy {
        return;
    }
    let cfg = InstallConfig {
        install_dir: PathBuf::from(st.install_dir.trim()),
        desktop_shortcut: st.desktop_shortcut,
        start_menu_shortcut: st.start_menu_shortcut,
        autostart: st.autostart,
        locale: st.locale,
        write_language_pref: st.existing.is_none() || st.locale_changed,
    };
    st.worker_busy = true;
    st.progress_is_uninstall = false;
    st.progress_pct = 5;
    st.progress_stage = ProgressStage::Validate;
    st.set_screen(Screen::Progress);

    let target = hwnd.0 as isize;
    std::thread::spawn(move || {
        let result = run_install(&cfg, |percent, stage| {
            push_worker_event(target, WorkerEvent::Progress { percent, stage });
        });
        match result {
            Ok(exe_path) => push_worker_event(target, WorkerEvent::InstallDone { exe_path }),
            Err(message) => push_worker_event(
                target,
                WorkerEvent::Failed {
                    is_uninstall: false,
                    message,
                },
            ),
        }
    });
}

fn start_uninstall_worker(hwnd: HWND, st: &mut UiState) {
    if st.worker_busy {
        return;
    }
    let dir = PathBuf::from(st.install_dir.trim());
    let cfg = UninstallConfig {
        install_dir: (!st.install_dir.trim().is_empty()).then_some(dir),
        delete_user_data: st.delete_user_data,
        locale: st.locale,
    };
    st.worker_busy = true;
    st.progress_is_uninstall = true;
    st.progress_pct = 8;
    st.progress_stage = ProgressStage::StopRunning;
    st.set_screen(Screen::Progress);

    let target = hwnd.0 as isize;
    let deleted = cfg.delete_user_data;
    std::thread::spawn(move || {
        let result = run_uninstall(&cfg, |percent, stage| {
            push_worker_event(target, WorkerEvent::Progress { percent, stage });
        });
        match result {
            Ok(deferred_dir) => push_worker_event(
                target,
                WorkerEvent::UninstallDone {
                    deferred_dir,
                    deleted_data: deleted,
                },
            ),
            Err(message) => push_worker_event(
                target,
                WorkerEvent::Failed {
                    is_uninstall: true,
                    message,
                },
            ),
        }
    });
}

fn update_window_title(hwnd: HWND, st: &UiState) {
    let title = match st.mode {
        Mode::Setup => st.locale.strings().setup_window_title,
        Mode::Uninstall => st.locale.strings().uninstall_window_title,
    };
    let wide = crate::menu::wide(title);
    // SAFETY: Updates window title on our owned HWND.
    let _ = unsafe { SetWindowTextW(hwnd, PCWSTR(wide.as_ptr())) };
}

fn handle_click(hwnd: HWND, hit: Hit) {
    let mut browse_current: Option<PathBuf> = None;
    let mut launch_exe: Option<PathBuf> = None;
    let mut close_now = false;
    let mut minimize_now = false;
    let mut copy_err: Option<String> = None;

    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(st) = guard.as_mut() else {
            return;
        };
        if st.lang_menu_open && !matches!(hit, Hit::LangDropdown | Hit::LangOption(_)) {
            st.lang_menu_open = false;
        }
        if hit != Hit::PathInput {
            st.path_focused = false;
            st.path_all_selected = false;
        }
        match hit {
            Hit::Minimize => minimize_now = true,
            Hit::Close => {
                if !st.worker_busy {
                    close_now = true;
                }
            }
            Hit::OptionsToggle => st.set_options_open(true),
            Hit::HideOptions => st.set_options_open(false),
            Hit::LangDropdown => {
                st.lang_menu_open = !st.lang_menu_open;
                if st.lang_menu_open {
                    st.lang_focus_idx = LOCALES.iter().position(|&l| l == st.locale).unwrap_or(0);
                }
            }
            Hit::LangOption(idx) => {
                if let Some(&loc) = LOCALES.get(idx) {
                    st.locale = loc;
                    st.locale_changed = true;
                    st.lang_focus_idx = idx;
                    st.lang_menu_open = false;
                    update_window_title(hwnd, st);
                }
            }
            Hit::PathInput => {
                st.path_focused = true;
                st.focused_hit = Some(Hit::PathInput);
                st.path_all_selected = false;
            }
            Hit::BrowseDir => browse_current = Some(PathBuf::from(st.install_dir.trim())),
            Hit::CheckDesktop => st.desktop_shortcut = !st.desktop_shortcut,
            Hit::CheckStartMenu => st.start_menu_shortcut = !st.start_menu_shortcut,
            Hit::CheckAutostart => st.autostart = !st.autostart,
            Hit::CheckDeleteData => st.delete_user_data = !st.delete_user_data,
            Hit::OptionsInstallCta => start_install_worker(hwnd, st),
            Hit::PrimaryCta => match st.screen {
                Screen::Welcome => start_install_worker(hwnd, st),
                Screen::Done => {
                    launch_exe = st.installed_exe.clone();
                    close_now = true;
                }
                Screen::Uninstall => start_uninstall_worker(hwnd, st),
                Screen::Uninstalled | Screen::Failed => close_now = true,
                Screen::Progress => {}
            },
            Hit::SecondaryCta => match st.screen {
                Screen::Done | Screen::Uninstall => close_now = true,
                _ => {}
            },
            Hit::CopyError => {
                copy_err = Some(st.error_message.clone());
                st.error_copied = true;
            }
            Hit::TitleDrag => {}
        }
    });

    if let Some(current) = browse_current
        && let Some(selected) = pick_folder_dialog(hwnd, &current)
    {
        STATE.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                st.install_dir = selected.to_string_lossy().into_owned();
            }
        });
    }
    if let Some(err_text) = copy_err {
        let wide: Vec<u16> = err_text.encode_utf16().collect();
        // SAFETY: hwnd is our live UI-thread window and wide is valid UTF-16.
        unsafe {
            let _ = crate::copy(hwnd, &wide);
            let _ = SetTimer(Some(hwnd), COPIED_TIMER, 1600, None);
        }
    }
    if let Some(exe) = launch_exe {
        launch_installed(&exe);
    }
    if minimize_now {
        // SAFETY: Minimizes only our owned installer HWND.
        let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
    }
    if close_now {
        // SAFETY: Destroys only our owned installer HWND.
        let _ = unsafe { DestroyWindow(hwnd) };
        return;
    }
    render_layered(hwnd);
}

fn drain_worker_events(hwnd: HWND) {
    let events: Vec<WorkerEvent> = WORKER_EVENTS
        .lock()
        .map(|mut q| q.drain(..).collect())
        .unwrap_or_default();
    if events.is_empty() {
        return;
    }
    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(st) = guard.as_mut() else {
            return;
        };
        for ev in events {
            match ev {
                WorkerEvent::Progress { percent, stage } => {
                    st.progress_pct = percent;
                    st.progress_stage = stage;
                }
                WorkerEvent::InstallDone { exe_path } => {
                    st.worker_busy = false;
                    st.progress_pct = 100;
                    st.installed_exe = Some(exe_path);
                    st.set_screen(Screen::Done);
                }
                WorkerEvent::UninstallDone {
                    deferred_dir,
                    deleted_data,
                } => {
                    st.worker_busy = false;
                    st.progress_pct = 100;
                    st.deferred_self_cleanup = deferred_dir;
                    st.deleted_data_result = deleted_data;
                    st.set_screen(Screen::Uninstalled);
                }
                WorkerEvent::Failed {
                    is_uninstall,
                    message,
                } => {
                    st.worker_busy = false;
                    st.error_is_uninstall = is_uninstall;
                    st.error_message = message;
                    st.error_copied = false;
                    st.set_screen(Screen::Failed);
                }
            }
        }
    });
    render_layered(hwnd);
}

extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: Processes Win32 messages strictly for our owned frameless installer HWND.
    unsafe {
        match message {
            WM_ERASEBKGND => LRESULT(1),
            WM_WORKER_EVENT => {
                drain_worker_events(hwnd);
                LRESULT(0)
            }
            WM_TIMER if wp.0 == ANIM_TIMER => {
                let (needs_frame, switch_timer) = STATE.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let Some(st) = guard.as_mut() else {
                        return (false, None);
                    };
                    let wants_fast = st.wants_fast_timer();
                    let next_ms = if wants_fast != st.fast_timer {
                        st.fast_timer = wants_fast;
                        Some(if wants_fast { 33_u32 } else { 80_u32 })
                    } else {
                        None
                    };
                    let draw = !st.reduced_motion || wants_fast;
                    (draw, next_ms)
                });
                if let Some(ms) = switch_timer {
                    let _ = SetTimer(Some(hwnd), ANIM_TIMER, ms, None);
                }
                if needs_frame && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                    render_layered(hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER if wp.0 == COPIED_TIMER => {
                let _ = KillTimer(Some(hwnd), COPIED_TIMER);
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.error_copied = false;
                    }
                });
                render_layered(hwnd);
                LRESULT(0)
            }
            WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
                let cursor_id = STATE.with(|cell| {
                    let guard = cell.borrow();
                    match guard.as_ref().and_then(|st| st.hover) {
                        Some(Hit::PathInput) => IDC_IBEAM,
                        other if is_pointer_hit(other) => IDC_HAND,
                        _ => IDC_ARROW,
                    }
                });
                if let Ok(cur) = LoadCursorW(None, cursor_id) {
                    SetCursor(Some(cur));
                }
                LRESULT(1)
            }
            WM_MOUSEMOVE => {
                let px = (lp.0 as u16) as i16 as f32;
                let py = ((lp.0 >> 16) as u16) as i16 as f32;
                let changed = STATE.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let Some(st) = guard.as_mut() else {
                        return false;
                    };
                    let next = hit_test(st, px / st.scale.max(0.5), py / st.scale.max(0.5));
                    if st.hover != next {
                        st.hover = next;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    render_layered(hwnd);
                }
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let changed = STATE.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let Some(st) = guard.as_mut() else {
                        return false;
                    };
                    if st.hover.is_some() {
                        st.hover = None;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    render_layered(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let px = (lp.0 as u16) as i16 as f32;
                let py = ((lp.0 >> 16) as u16) as i16 as f32;
                let hit = STATE.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let st = guard.as_mut()?;
                    let h = hit_test(st, px / st.scale.max(0.5), py / st.scale.max(0.5));
                    if h == Some(Hit::TitleDrag) {
                        st.lang_menu_open = false;
                        st.path_focused = false;
                        st.path_all_selected = false;
                        return h;
                    }
                    if h.is_none() {
                        st.lang_menu_open = false;
                        st.path_focused = false;
                        st.path_all_selected = false;
                    }
                    st.pressed = h;
                    h
                });
                if hit == Some(Hit::TitleDrag) {
                    let _ = ReleaseCapture();
                    SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        Some(WPARAM(HTCAPTION as usize)),
                        None,
                    );
                    return LRESULT(0);
                }
                render_layered(hwnd);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let px = (lp.0 as u16) as i16 as f32;
                let py = ((lp.0 >> 16) as u16) as i16 as f32;
                let clicked = STATE.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let st = guard.as_mut()?;
                    let pressed = st.pressed.take()?;
                    let now = hit_test(st, px / st.scale.max(0.5), py / st.scale.max(0.5));
                    (now == Some(pressed)).then_some(pressed)
                });
                if let Some(hit) = clicked {
                    handle_click(hwnd, hit);
                } else {
                    render_layered(hwnd);
                }
                LRESULT(0)
            }
            WM_CHAR => {
                let ch = char::from_u32(wp.0 as u32);
                let handled = STATE.with(|cell| {
                    let mut guard = cell.borrow_mut();
                    let Some(st) = guard.as_mut() else {
                        return false;
                    };
                    if !st.path_focused {
                        return false;
                    }
                    if let Some(c) = ch
                        && !c.is_control()
                    {
                        if st.path_all_selected {
                            st.install_dir.clear();
                            st.path_all_selected = false;
                        }
                        if st.install_dir.len() < 240 {
                            st.install_dir.push(c);
                            return true;
                        }
                    }
                    false
                });
                if handled {
                    render_layered(hwnd);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let vk = wp.0 as u16;
                let lang_open =
                    STATE.with(|cell| cell.borrow().as_ref().is_some_and(|st| st.lang_menu_open));
                if lang_open {
                    if vk == VK_ESCAPE.0 {
                        STATE.with(|cell| {
                            if let Some(st) = cell.borrow_mut().as_mut() {
                                st.lang_menu_open = false;
                            }
                        });
                        render_layered(hwnd);
                    } else if vk == VK_DOWN.0 {
                        STATE.with(|cell| {
                            if let Some(st) = cell.borrow_mut().as_mut() {
                                st.lang_focus_idx = (st.lang_focus_idx + 1) % LOCALES.len();
                            }
                        });
                        render_layered(hwnd);
                    } else if vk == VK_UP.0 {
                        STATE.with(|cell| {
                            if let Some(st) = cell.borrow_mut().as_mut() {
                                st.lang_focus_idx =
                                    (st.lang_focus_idx + LOCALES.len() - 1) % LOCALES.len();
                            }
                        });
                        render_layered(hwnd);
                    } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
                        let idx = STATE.with(|cell| {
                            cell.borrow()
                                .as_ref()
                                .map_or(0, |st| st.lang_focus_idx.min(LOCALES.len() - 1))
                        });
                        handle_click(hwnd, Hit::LangOption(idx));
                    } else if vk == VK_TAB.0 {
                        let backward = (GetKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0;
                        STATE.with(|cell| {
                            if let Some(st) = cell.borrow_mut().as_mut() {
                                st.lang_menu_open = false;
                                advance_installer_focus(st, backward);
                            }
                        });
                        render_layered(hwnd);
                    }
                    return LRESULT(0);
                }
                if vk == VK_TAB.0 {
                    let backward = (GetKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0;
                    STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            advance_installer_focus(st, backward);
                        }
                    });
                    render_layered(hwnd);
                    return LRESULT(0);
                }
                if vk == VK_ESCAPE.0 {
                    let consumed = STATE.with(|cell| {
                        let mut guard = cell.borrow_mut();
                        let Some(st) = guard.as_mut() else {
                            return false;
                        };
                        if st.options_open {
                            st.set_options_open(false);
                            return true;
                        }
                        st.worker_busy
                    });
                    if consumed {
                        render_layered(hwnd);
                    } else {
                        let _ = DestroyWindow(hwnd);
                    }
                    return LRESULT(0);
                }
                if vk == VK_BACK.0 || vk == VK_DELETE.0 {
                    let changed = STATE.with(|cell| {
                        let mut guard = cell.borrow_mut();
                        let Some(st) = guard.as_mut() else {
                            return false;
                        };
                        if !st.path_focused {
                            return false;
                        }
                        if st.path_all_selected {
                            st.path_all_selected = false;
                            let had = !st.install_dir.is_empty();
                            st.install_dir.clear();
                            had
                        } else if vk == VK_BACK.0 {
                            st.install_dir.pop().is_some()
                        } else {
                            false
                        }
                    });
                    if changed {
                        render_layered(hwnd);
                    }
                    return LRESULT(0);
                }
                let ctrl_down = (GetKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0;
                if ctrl_down && vk == b'A' as u16 {
                    let selected = STATE.with(|cell| {
                        let mut guard = cell.borrow_mut();
                        let Some(st) = guard.as_mut() else {
                            return false;
                        };
                        if st.path_focused && !st.install_dir.is_empty() {
                            st.path_all_selected = true;
                            true
                        } else {
                            false
                        }
                    });
                    if selected {
                        render_layered(hwnd);
                    }
                    return LRESULT(0);
                }
                if ctrl_down && vk == b'C' as u16 {
                    let text = STATE.with(|cell| {
                        cell.borrow()
                            .as_ref()
                            .filter(|st| st.path_focused)
                            .map(|st| st.install_dir.clone())
                    });
                    if let Some(text) = text {
                        let wide: Vec<u16> = text.encode_utf16().collect();
                        let _ = crate::copy(hwnd, &wide);
                    }
                    return LRESULT(0);
                }
                if ctrl_down && vk == b'V' as u16 {
                    let focused =
                        STATE.with(|cell| cell.borrow().as_ref().is_some_and(|st| st.path_focused));
                    if focused && let Some(raw_u16) = crate::read_clipboard_text(hwnd) {
                        let pasted = sanitize_pasted_path(&String::from_utf16_lossy(&raw_u16));
                        if !pasted.is_empty() {
                            STATE.with(|cell| {
                                if let Some(st) = cell.borrow_mut().as_mut() {
                                    st.install_dir = pasted;
                                    st.path_all_selected = false;
                                }
                            });
                            render_layered(hwnd);
                        }
                    }
                    return LRESULT(0);
                }
                if vk == VK_SPACE.0 {
                    let act = STATE.with(|cell| {
                        cell.borrow().as_ref().and_then(|st| {
                            if st.path_focused {
                                None
                            } else {
                                st.focused_hit
                            }
                        })
                    });
                    if let Some(hit) = act {
                        handle_click(hwnd, hit);
                    }
                    return LRESULT(0);
                }
                if vk == VK_RETURN.0 {
                    let act = STATE.with(|cell| {
                        cell.borrow().as_ref().and_then(|st| {
                            if let Some(focused) = st.focused_hit
                                && focused != Hit::PathInput
                            {
                                return Some(focused);
                            }
                            match st.screen {
                                Screen::Welcome if st.options_open => Some(Hit::OptionsInstallCta),
                                Screen::Welcome
                                | Screen::Done
                                | Screen::Uninstall
                                | Screen::Uninstalled
                                | Screen::Failed => Some(Hit::PrimaryCta),
                                Screen::Progress => None,
                            }
                        })
                    });
                    if let Some(hit) = act {
                        handle_click(hwnd, hit);
                    }
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let busy = STATE.with(|c| c.borrow().as_ref().is_some_and(|s| s.worker_busy));
                if !busy {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.reduced_motion = !animations_enabled();
                        st.high_contrast = high_contrast_enabled();
                    }
                });
                render_layered(hwnd);
                LRESULT(0)
            }
            WM_QUERYENDSESSION => {
                let busy = STATE.with(|c| c.borrow().as_ref().is_some_and(|s| s.worker_busy));
                LRESULT(isize::from(!busy))
            }
            WM_ENDSESSION if wp.0 != 0 => {
                let cleanup_dir = STATE.with(|cell| {
                    cell.borrow_mut()
                        .as_mut()
                        .and_then(|s| s.deferred_self_cleanup.take())
                });
                if let Some(dir) = cleanup_dir {
                    schedule_self_cleanup(&dir);
                }
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = (wp.0 & 0xffff) as u32;
                let bounds = &*(lp.0 as *const RECT);
                let monitor = MonitorFromRect(bounds, MONITOR_DEFAULTTONEAREST);
                let mut mon_info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let work = if GetMonitorInfoW(monitor, &mut mon_info).as_bool() {
                    mon_info.rcWork
                } else {
                    *bounds
                };
                let scale = compute_installer_window_scale(
                    work.right - work.left,
                    work.bottom - work.top,
                    dpi,
                );
                let px_w = (WIN_W * scale).round() as i32;
                let px_h = (WIN_H * scale).round() as i32;
                let x = bounds
                    .left
                    .clamp(work.left, (work.right - px_w).max(work.left));
                let y = bounds
                    .top
                    .clamp(work.top, (work.bottom - px_h).max(work.top));
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.scale = scale;
                    }
                });
                let _ = SetWindowPos(hwnd, None, x, y, px_w, px_h, SWP_NOZORDER | SWP_NOACTIVATE);
                render_layered(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), ANIM_TIMER);
                let _ = KillTimer(Some(hwnd), COPIED_TIMER);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wp, lp),
        }
    }
}

fn focusable_hits(st: &UiState) -> Vec<Hit> {
    match st.screen {
        Screen::Welcome if st.options_open => vec![
            Hit::HideOptions,
            Hit::LangDropdown,
            Hit::PathInput,
            Hit::BrowseDir,
            Hit::CheckDesktop,
            Hit::CheckStartMenu,
            Hit::CheckAutostart,
            Hit::OptionsInstallCta,
        ],
        Screen::Welcome => vec![
            Hit::PrimaryCta,
            Hit::OptionsToggle,
            Hit::Minimize,
            Hit::Close,
        ],
        Screen::Progress => vec![Hit::Minimize],
        Screen::Done => vec![
            Hit::PrimaryCta,
            Hit::SecondaryCta,
            Hit::Minimize,
            Hit::Close,
        ],
        Screen::Uninstall => vec![
            Hit::CheckDeleteData,
            Hit::PrimaryCta,
            Hit::SecondaryCta,
            Hit::LangDropdown,
            Hit::Minimize,
            Hit::Close,
        ],
        Screen::Uninstalled => vec![Hit::PrimaryCta, Hit::Minimize, Hit::Close],
        Screen::Failed => vec![Hit::CopyError, Hit::PrimaryCta, Hit::Minimize, Hit::Close],
    }
}

fn advance_installer_focus(st: &mut UiState, backward: bool) {
    let items = focusable_hits(st);
    if items.is_empty() {
        st.focused_hit = None;
        st.path_focused = false;
        return;
    }
    let next = match st
        .focused_hit
        .and_then(|h| items.iter().position(|&item| item == h))
    {
        Some(idx) if backward => {
            if idx == 0 {
                items.len() - 1
            } else {
                idx - 1
            }
        }
        Some(idx) => (idx + 1) % items.len(),
        None if backward => items.len() - 1,
        None => 0,
    };
    st.focused_hit = Some(items[next]);
    st.path_focused = st.focused_hit == Some(Hit::PathInput);
    st.path_all_selected = false;
}

#[derive(Clone, Copy)]
struct InstallerPalette {
    hc: bool,
    card_bg: D2D1_COLOR_F,
    sheet_bg: D2D1_COLOR_F,
    inner_card_bg: D2D1_COLOR_F,
    inner_card_hover_bg: D2D1_COLOR_F,
    input_bg: D2D1_COLOR_F,
    popup_bg: D2D1_COLOR_F,
    popup_item_hover: D2D1_COLOR_F,
    popup_item_active: D2D1_COLOR_F,
    text_primary: D2D1_COLOR_F,
    text_body: D2D1_COLOR_F,
    text_muted: D2D1_COLOR_F,
    text_on_hover: D2D1_COLOR_F,
    border: D2D1_COLOR_F,
    border_hover: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    rim: D2D1_COLOR_F,
    primary_bg: D2D1_COLOR_F,
    primary_hover_bg: D2D1_COLOR_F,
    primary_fg: D2D1_COLOR_F,
    primary_border: D2D1_COLOR_F,
    soft_bg: D2D1_COLOR_F,
    soft_hover_bg: D2D1_COLOR_F,
    soft_fg: D2D1_COLOR_F,
    soft_hover_fg: D2D1_COLOR_F,
    soft_border: D2D1_COLOR_F,
    soft_hover_border: D2D1_COLOR_F,
    check_on_bg: D2D1_COLOR_F,
    check_on_fg: D2D1_COLOR_F,
    check_off_bg: D2D1_COLOR_F,
    check_border: D2D1_COLOR_F,
    check_hover_border: D2D1_COLOR_F,
    link_hover_bg: D2D1_COLOR_F,
    link_fg: D2D1_COLOR_F,
    link_hover_fg: D2D1_COLOR_F,
    close_hover_bg: D2D1_COLOR_F,
    close_hover_fg: D2D1_COLOR_F,
    logo_bg: D2D1_COLOR_F,
    logo_border: D2D1_COLOR_F,
    logo_fg: D2D1_COLOR_F,
    burst_halo: D2D1_COLOR_F,
    burst_bg: D2D1_COLOR_F,
    burst_fg: D2D1_COLOR_F,
    error_bg: D2D1_COLOR_F,
    error_border: D2D1_COLOR_F,
    error_fg: D2D1_COLOR_F,
    progress_track: D2D1_COLOR_F,
    progress_fill: D2D1_COLOR_F,
    focus_ring: D2D1_COLOR_F,
}

fn with_alpha(mut c: D2D1_COLOR_F, opacity: f32) -> D2D1_COLOR_F {
    c.a *= opacity;
    c
}

fn installer_palette(hc: bool) -> InstallerPalette {
    if hc {
        // SAFETY: Standard Windows High Contrast system colors support both Light (Desert) and Dark themes.
        unsafe {
            let win = colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOW)), 1.0);
            let txt = colorref_to_d2d(COLORREF(GetSysColor(COLOR_WINDOWTEXT)), 1.0);
            let hi = colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHT)), 1.0);
            let hitxt = colorref_to_d2d(COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)), 1.0);
            return InstallerPalette {
                hc: true,
                card_bg: win,
                sheet_bg: win,
                inner_card_bg: win,
                inner_card_hover_bg: hi,
                input_bg: win,
                popup_bg: win,
                popup_item_hover: hi,
                popup_item_active: hi,
                text_primary: txt,
                text_body: txt,
                text_muted: txt,
                text_on_hover: hitxt,
                border: txt,
                border_hover: hi,
                divider: txt,
                rim: txt,
                primary_bg: hi,
                primary_hover_bg: txt,
                primary_fg: hitxt,
                primary_border: txt,
                soft_bg: win,
                soft_hover_bg: hi,
                soft_fg: txt,
                soft_hover_fg: hitxt,
                soft_border: txt,
                soft_hover_border: txt,
                check_on_bg: hi,
                check_on_fg: hitxt,
                check_off_bg: win,
                check_border: txt,
                check_hover_border: hi,
                link_hover_bg: hi,
                link_fg: txt,
                link_hover_fg: hitxt,
                close_hover_bg: hi,
                close_hover_fg: hitxt,
                logo_bg: win,
                logo_border: txt,
                logo_fg: txt,
                burst_halo: win,
                burst_bg: hi,
                burst_fg: hitxt,
                error_bg: win,
                error_border: txt,
                error_fg: txt,
                progress_track: win,
                progress_fill: hi,
                focus_ring: hi,
            };
        }
    }
    InstallerPalette {
        hc: false,
        card_bg: rgba(17, 17, 19, 1.0),
        sheet_bg: rgba(28, 28, 31, 1.0),
        inner_card_bg: rgba(28, 28, 31, 1.0),
        inner_card_hover_bg: rgba(35, 35, 40, 1.0),
        input_bg: rgba(17, 17, 19, 1.0),
        popup_bg: rgba(20, 20, 23, 1.0),
        popup_item_hover: rgba(255, 255, 255, 0.14),
        popup_item_active: rgba(255, 255, 255, 0.08),
        text_primary: rgba(250, 250, 250, 1.0),
        text_body: rgba(228, 228, 231, 1.0),
        text_muted: rgba(161, 161, 170, 1.0),
        text_on_hover: rgba(255, 255, 255, 1.0),
        border: rgba(255, 255, 255, 0.22),
        border_hover: rgba(255, 255, 255, 0.42),
        divider: rgba(255, 255, 255, 0.08),
        rim: rgba(255, 255, 255, 0.12),
        primary_bg: rgba(250, 250, 250, 1.0),
        primary_hover_bg: rgba(255, 255, 255, 1.0),
        primary_fg: rgba(9, 9, 11, 1.0),
        primary_border: rgba(0, 0, 0, 0.0),
        soft_bg: rgba(28, 28, 31, 1.0),
        soft_hover_bg: rgba(39, 39, 42, 1.0),
        soft_fg: rgba(250, 250, 250, 1.0),
        soft_hover_fg: rgba(250, 250, 250, 1.0),
        soft_border: rgba(255, 255, 255, 0.20),
        soft_hover_border: rgba(255, 255, 255, 0.32),
        check_on_bg: rgba(250, 250, 250, 1.0),
        check_on_fg: rgba(9, 9, 11, 1.0),
        check_off_bg: rgba(17, 17, 19, 1.0),
        check_border: rgba(255, 255, 255, 0.28),
        check_hover_border: rgba(255, 255, 255, 0.48),
        link_hover_bg: rgba(255, 255, 255, 0.06),
        link_fg: rgba(212, 212, 216, 1.0),
        link_hover_fg: rgba(255, 255, 255, 1.0),
        close_hover_bg: rgba(220, 38, 38, 1.0),
        close_hover_fg: rgba(255, 255, 255, 1.0),
        logo_bg: rgba(24, 24, 28, 1.0),
        logo_border: rgba(255, 255, 255, 0.16),
        logo_fg: rgba(250, 250, 250, 1.0),
        burst_halo: rgba(255, 255, 255, 0.08),
        burst_bg: rgba(250, 250, 250, 1.0),
        burst_fg: rgba(9, 9, 11, 1.0),
        error_bg: rgba(239, 68, 68, 0.20),
        error_border: rgba(239, 68, 68, 0.45),
        error_fg: rgba(248, 113, 113, 1.0),
        progress_track: rgba(39, 39, 42, 1.0),
        progress_fill: rgba(250, 250, 250, 1.0),
        focus_ring: rgba(255, 255, 255, 0.85),
    }
}

struct InstallerPainter {
    factory: ID2D1Factory,
    write: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    stroke_round: ID2D1StrokeStyle,
    titlebar_fmt: IDWriteTextFormat,
    h1_fmt: IDWriteTextFormat,
    h2_fmt: IDWriteTextFormat,
    h3_fmt: IDWriteTextFormat,
    sheet_title_fmt: IDWriteTextFormat,
    desc_fmt: IDWriteTextFormat,
    cta_primary_fmt: IDWriteTextFormat,
    cta_compact_fmt: IDWriteTextFormat,
    cta_soft_fmt: IDWriteTextFormat,
    link_fmt: IDWriteTextFormat,
    footer_fmt: IDWriteTextFormat,
    label_bold_fmt: IDWriteTextFormat,
    label_small_fmt: IDWriteTextFormat,
    input_fmt: IDWriteTextFormat,
    check_fmt: IDWriteTextFormat,
    hint_fmt: IDWriteTextFormat,
    error_bang_fmt: IDWriteTextFormat,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    buf_size: (i32, i32),
}

impl Drop for InstallerPainter {
    fn drop(&mut self) {
        // SAFETY: Frees GDI resources created exclusively by this painter.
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

impl InstallerPainter {
    fn new() -> Result<Self> {
        // SAFETY: Creates Direct2D/DirectWrite resources confined to the UI thread.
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
            let make = |size: f32,
                        weight: DWRITE_FONT_WEIGHT,
                        align: DWRITE_TEXT_ALIGNMENT,
                        wrap: bool|
             -> Result<IDWriteTextFormat> {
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
                fmt.SetParagraphAlignment(if wrap {
                    DWRITE_PARAGRAPH_ALIGNMENT_NEAR
                } else {
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER
                })?;
                fmt.SetWordWrapping(if wrap {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                })?;
                if !wrap {
                    let ellipsis = write.CreateEllipsisTrimmingSign(&fmt)?;
                    fmt.SetTrimming(
                        &DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        },
                        &ellipsis,
                    )?;
                }
                Ok(fmt)
            };
            let titlebar_fmt = make(
                12.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?;
            let h1_fmt = make(
                26.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let h2_fmt = make(
                22.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let h3_fmt = make(
                18.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let sheet_title_fmt = make(
                17.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?;
            let desc_fmt = make(
                13.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                true,
            )?;
            let cta_primary_fmt = make(
                15.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let cta_compact_fmt = make(
                14.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let cta_soft_fmt = make(
                14.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let link_fmt = make(
                13.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let footer_fmt = make(
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let label_bold_fmt = make(
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?;
            let label_small_fmt = make(
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?;
            let input_fmt = make(
                12.2,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?;
            let check_fmt = make(
                12.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                false,
            )?;
            let hint_fmt = make(
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                true,
            )?;
            let error_bang_fmt = make(
                30.0,
                DWRITE_FONT_WEIGHT_EXTRA_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            Ok(Self {
                factory,
                write,
                target,
                brush,
                stroke_round,
                titlebar_fmt,
                h1_fmt,
                h2_fmt,
                h3_fmt,
                sheet_title_fmt,
                desc_fmt,
                cta_primary_fmt,
                cta_compact_fmt,
                cta_soft_fmt,
                link_fmt,
                footer_fmt,
                label_bold_fmt,
                label_small_fmt,
                input_fmt,
                check_fmt,
                hint_fmt,
                error_bang_fmt,
                mem_dc,
                bitmap: HBITMAP::default(),
                old_bitmap: HGDIOBJ::default(),
                buf_size: (0, 0),
            })
        }
    }

    fn ensure_buffer(&mut self, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        if self.buf_size == (w, h) && !self.bitmap.is_invalid() {
            return true;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: Allocates a 32-bit premultiplied BGRA top-down DIBSection for UpdateLayeredWindow.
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
            self.buf_size = (w, h);
            true
        }
    }

    fn draw_text_dir(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        bounds: D2D_RECT_F,
        color: D2D1_COLOR_F,
        rtl: bool,
        start_align: bool,
    ) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: Active Direct2D BeginDraw..EndDraw context on UI thread.
        unsafe {
            let _ = fmt.SetReadingDirection(if rtl {
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            });
            // In DirectWrite, LEADING follows the reading direction (left in LTR, right in RTL).
            let _ = fmt.SetTextAlignment(if start_align {
                DWRITE_TEXT_ALIGNMENT_LEADING
            } else {
                DWRITE_TEXT_ALIGNMENT_CENTER
            });
            self.brush.SetColor(&color);
            self.target.DrawText(
                &wide,
                fmt,
                &bounds,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn draw_text_end(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        bounds: D2D_RECT_F,
        color: D2D1_COLOR_F,
        rtl: bool,
    ) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: Active Direct2D BeginDraw..EndDraw context on UI thread.
        unsafe {
            let _ = fmt.SetReadingDirection(if rtl {
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            });
            // TRAILING aligns to the inline-end edge (right in LTR, left in RTL).
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
            self.brush.SetColor(&color);
            self.target.DrawText(
                &wide,
                fmt,
                &bounds,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn fill_rr(&self, r: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F) {
        // SAFETY: Active Direct2D BeginDraw..EndDraw context on UI thread.
        unsafe {
            self.brush.SetColor(&color);
            self.target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: r,
                    radiusX: radius,
                    radiusY: radius,
                },
                &self.brush,
            );
        }
    }

    fn stroke_rr(&self, r: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F, width: f32) {
        // SAFETY: Active Direct2D BeginDraw..EndDraw context on UI thread.
        unsafe {
            self.brush.SetColor(&color);
            self.target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: r.left + 0.5,
                        top: r.top + 0.5,
                        right: r.right - 0.5,
                        bottom: r.bottom - 0.5,
                    },
                    radiusX: (radius - 0.5).max(0.0),
                    radiusY: (radius - 0.5).max(0.0),
                },
                &self.brush,
                width,
                None,
            );
        }
    }

    fn draw_soft_backdrop(&self, t: f32) {
        let blobs = [
            (
                CARD_W * (0.18 + 0.06 * (t * 0.21).sin()),
                CARD_H * (0.22 + 0.08 * (t * 0.17).cos()),
                CARD_W * 0.42,
                0.095_f32,
            ),
            (
                CARD_W * (0.86 + 0.05 * (t * 0.19 + 1.3).cos()),
                CARD_H * (0.80 + 0.07 * (t * 0.23).sin()),
                CARD_W * 0.36,
                0.075_f32,
            ),
            (
                CARD_W * (0.70 + 0.07 * (t * 0.13 + 2.1).sin()),
                CARD_H * (0.12 + 0.06 * (t * 0.29 + 0.7).cos()),
                CARD_W * 0.28,
                0.060_f32,
            ),
        ];
        // SAFETY: All Direct2D gradient resources stay strictly inside BeginDraw..EndDraw.
        unsafe {
            for (cx, cy, rad, alpha) in blobs {
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: rgba(255, 255, 255, alpha),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.55,
                        color: rgba(212, 212, 216, alpha * 0.35),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: rgba(255, 255, 255, 0.0),
                    },
                ];
                if let Ok(collection) = self.target.CreateGradientStopCollection(
                    &stops,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                ) {
                    let center = Vector2 {
                        X: SHADOW_PAD + cx,
                        Y: SHADOW_PAD + cy,
                    };
                    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center,
                        gradientOriginOffset: Vector2::default(),
                        radiusX: rad,
                        radiusY: rad,
                    };
                    if let Ok(radial) =
                        self.target
                            .CreateRadialGradientBrush(&props, None, &collection)
                    {
                        self.target.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: center,
                                radiusX: rad,
                                radiusY: rad,
                            },
                            &radial,
                        );
                    }
                }
            }
        }
    }

    fn draw_app_logo(&self, cx: f32, cy: f32, size: f32, opacity: f32, pal: &InstallerPalette) {
        let left = SHADOW_PAD + cx - size * 0.5;
        let top = SHADOW_PAD + cy - size * 0.5;
        let radius = size * 0.24;
        if !pal.hc {
            // Soft monochrome drop shadow behind logo badge.
            for (spread, dy, a) in [(6.0, 7.0, 0.16), (3.0, 4.0, 0.22)] {
                self.fill_rr(
                    D2D_RECT_F {
                        left: left - spread,
                        top: top + dy - spread * 0.5,
                        right: left + size + spread,
                        bottom: top + size + dy + spread * 0.5,
                    },
                    radius + spread * 0.5,
                    rgba(0, 0, 0, a * opacity),
                );
            }
        }
        let tile = D2D_RECT_F {
            left,
            top,
            right: left + size,
            bottom: top + size,
        };
        self.fill_rr(tile, radius, with_alpha(pal.logo_bg, opacity));
        self.stroke_rr(
            tile,
            radius,
            with_alpha(pal.logo_border, opacity),
            if pal.hc { 1.5 } else { 1.0 },
        );

        // Canonical assets/logo.svg geometry (viewBox 0..24).
        let pad = size * 0.18;
        let k = (size - pad * 2.0) / 24.0;
        let ox = left + pad;
        let oy = top + pad;
        // SAFETY: Active BeginDraw..EndDraw context on UI thread.
        unsafe {
            self.brush.SetColor(&with_alpha(pal.logo_fg, opacity));
            self.target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: ox + 2.5 * k,
                        top: oy + 4.5 * k,
                        right: ox + 21.5 * k,
                        bottom: oy + 15.0 * k,
                    },
                    radiusX: 4.25 * k,
                    radiusY: 4.25 * k,
                },
                &self.brush,
                (1.9 * k).max(1.8),
                Some(&self.stroke_round),
            );
            for dot_x in [7.4_f32, 12.0, 16.6] {
                self.target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: ox + dot_x * k,
                            Y: oy + 9.75 * k,
                        },
                        radiusX: 1.35 * k,
                        radiusY: 1.35 * k,
                    },
                    &self.brush,
                );
            }
            self.target.DrawLine(
                Vector2 {
                    X: ox + 6.5 * k,
                    Y: oy + 19.25 * k,
                },
                Vector2 {
                    X: ox + 17.5 * k,
                    Y: oy + 19.25 * k,
                },
                &self.brush,
                (1.9 * k).max(1.8),
                Some(&self.stroke_round),
            );
        }
    }

    fn draw_check_burst(&self, cx: f32, cy: f32, size: f32, opacity: f32, pal: &InstallerPalette) {
        let k = size / 96.0;
        let center = Vector2 {
            X: SHADOW_PAD + cx,
            Y: SHADOW_PAD + cy,
        };
        // SAFETY: Active BeginDraw..EndDraw context on UI thread.
        unsafe {
            if !pal.hc {
                // Drop shadow under badge.
                self.brush.SetColor(&rgba(0, 0, 0, 0.32 * opacity));
                self.target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: center.X,
                            Y: center.Y + 6.0 * k,
                        },
                        radiusX: 35.0 * k,
                        radiusY: 35.0 * k,
                    },
                    &self.brush,
                );
                // Outer halo r=42 rgba(255,255,255,0.08).
                self.brush.SetColor(&with_alpha(pal.burst_halo, opacity));
                self.target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: center,
                        radiusX: 42.0 * k,
                        radiusY: 42.0 * k,
                    },
                    &self.brush,
                );
            }
            // Inner circle r=32.
            self.brush.SetColor(&with_alpha(pal.burst_bg, opacity));
            self.target.FillEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: 32.0 * k,
                    radiusY: 32.0 * k,
                },
                &self.brush,
            );
            if pal.hc {
                self.brush.SetColor(&with_alpha(pal.border, opacity));
                self.target.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: center,
                        radiusX: 32.0 * k,
                        radiusY: 32.0 * k,
                    },
                    &self.brush,
                    1.5,
                    None,
                );
            }
            // Crisp checkmark: M34 48.5 L43.5 58 L62.5 38.5 (stroke-width 5.5).
            let p = |vx: f32, vy: f32| Vector2 {
                X: center.X + (vx - 48.0) * k,
                Y: center.Y + (vy - 48.0) * k,
            };
            self.brush.SetColor(&with_alpha(pal.burst_fg, opacity));
            self.target.DrawLine(
                p(34.0, 48.5),
                p(43.5, 58.0),
                &self.brush,
                5.5 * k,
                Some(&self.stroke_round),
            );
            self.target.DrawLine(
                p(43.5, 58.0),
                p(62.5, 38.5),
                &self.brush,
                5.5 * k,
                Some(&self.stroke_round),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_primary_pill(
        &self,
        rect: RectF,
        label: &str,
        hovered: bool,
        focused: bool,
        compact: bool,
        opacity: f32,
        rtl: bool,
        pal: &InstallerPalette,
    ) {
        let lift = if hovered && !pal.hc { -1.0 } else { 0.0 };
        let r = D2D_RECT_F {
            left: SHADOW_PAD + rect.l,
            top: SHADOW_PAD + rect.t + lift,
            right: SHADOW_PAD + rect.r,
            bottom: SHADOW_PAD + rect.b + lift,
        };
        let rad = (r.bottom - r.top) * 0.5;
        if !pal.hc {
            // Soft white luminance glow under pill.
            let glow_alpha = if hovered { 0.16 } else { 0.10 };
            self.fill_rr(
                D2D_RECT_F {
                    left: r.left - 3.0,
                    top: r.top + 3.0,
                    right: r.right + 3.0,
                    bottom: r.bottom + 6.0,
                },
                rad + 3.0,
                rgba(255, 255, 255, glow_alpha * opacity),
            );
        }
        let (fill, fg) = if pal.hc {
            if hovered {
                (pal.primary_hover_bg, pal.card_bg)
            } else {
                (pal.primary_bg, pal.primary_fg)
            }
        } else if hovered {
            (pal.primary_hover_bg, pal.primary_fg)
        } else {
            (pal.primary_bg, pal.primary_fg)
        };
        self.fill_rr(r, rad, with_alpha(fill, opacity));
        if pal.hc {
            self.stroke_rr(r, rad, with_alpha(pal.primary_border, opacity), 1.5);
        }
        if focused {
            self.draw_focus_ring(r, rad, pal);
        }
        let fmt = if compact {
            &self.cta_compact_fmt
        } else {
            &self.cta_primary_fmt
        };
        self.draw_text_dir(label, fmt, r, with_alpha(fg, opacity), rtl, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_soft_pill(
        &self,
        rect: RectF,
        label: &str,
        hovered: bool,
        focused: bool,
        opacity: f32,
        rtl: bool,
        pal: &InstallerPalette,
    ) {
        let r = rect.d2d();
        let rad = (r.bottom - r.top) * 0.5;
        self.fill_rr(
            r,
            rad,
            with_alpha(
                if hovered {
                    pal.soft_hover_bg
                } else {
                    pal.soft_bg
                },
                opacity,
            ),
        );
        self.stroke_rr(
            r,
            rad,
            with_alpha(
                if hovered {
                    pal.soft_hover_border
                } else {
                    pal.soft_border
                },
                opacity,
            ),
            if pal.hc { 1.5 } else { 1.0 },
        );
        if focused {
            self.draw_focus_ring(r, rad, pal);
        }
        self.draw_text_dir(
            label,
            &self.cta_soft_fmt,
            r,
            with_alpha(
                if hovered {
                    pal.soft_hover_fg
                } else {
                    pal.soft_fg
                },
                opacity,
            ),
            rtl,
            false,
        );
    }

    fn draw_focus_ring(&self, r: D2D_RECT_F, rad: f32, pal: &InstallerPalette) {
        self.stroke_rr(
            D2D_RECT_F {
                left: r.left - 2.5,
                top: r.top - 2.5,
                right: r.right + 2.5,
                bottom: r.bottom + 2.5,
            },
            rad + 2.5,
            pal.focus_ring,
            2.0,
        );
    }

    fn draw_chevron(&self, cx: f32, cy: f32, up: bool, color: D2D1_COLOR_F) {
        // 12x8 SVG chevron: up M1,6 L6,1 L11,6; down M1,1 L6,6 L11,1 (stroke-width 1.6).
        // SAFETY: Active BeginDraw..EndDraw context on UI thread.
        unsafe {
            self.brush.SetColor(&color);
            let (y_edge, y_tip) = if up {
                (cy + 2.5, cy - 2.5)
            } else {
                (cy - 2.5, cy + 2.5)
            };
            self.target.DrawLine(
                Vector2 {
                    X: cx - 5.0,
                    Y: y_edge,
                },
                Vector2 { X: cx, Y: y_tip },
                &self.brush,
                1.6,
                Some(&self.stroke_round),
            );
            self.target.DrawLine(
                Vector2 { X: cx, Y: y_tip },
                Vector2 {
                    X: cx + 5.0,
                    Y: y_edge,
                },
                &self.brush,
                1.6,
                Some(&self.stroke_round),
            );
        }
    }

    fn draw_checkbox(&self, x: f32, y: f32, checked: bool, hovered: bool, pal: &InstallerPalette) {
        let r = D2D_RECT_F {
            left: SHADOW_PAD + x,
            top: SHADOW_PAD + y,
            right: SHADOW_PAD + x + 16.0,
            bottom: SHADOW_PAD + y + 16.0,
        };
        if checked {
            self.fill_rr(r, 4.0, pal.check_on_bg);
            if pal.hc {
                self.stroke_rr(r, 4.0, pal.border, 1.2);
            }
            // SAFETY: Active BeginDraw..EndDraw context on UI thread.
            unsafe {
                self.brush.SetColor(&pal.check_on_fg);
                self.target.DrawLine(
                    Vector2 {
                        X: r.left + 3.6,
                        Y: r.top + 8.3,
                    },
                    Vector2 {
                        X: r.left + 6.7,
                        Y: r.top + 11.4,
                    },
                    &self.brush,
                    1.9,
                    Some(&self.stroke_round),
                );
                self.target.DrawLine(
                    Vector2 {
                        X: r.left + 6.7,
                        Y: r.top + 11.4,
                    },
                    Vector2 {
                        X: r.left + 12.4,
                        Y: r.top + 4.8,
                    },
                    &self.brush,
                    1.9,
                    Some(&self.stroke_round),
                );
            }
        } else {
            self.fill_rr(r, 4.0, pal.check_off_bg);
            self.stroke_rr(
                r,
                4.0,
                if hovered {
                    pal.check_hover_border
                } else {
                    pal.check_border
                },
                1.3,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_select_box(
        &self,
        rect: RectF,
        label: &str,
        hovered: bool,
        focused: bool,
        open: bool,
        rtl: bool,
        pal: &InstallerPalette,
    ) {
        let r = rect.d2d();
        let bg = if pal.hc && hovered {
            pal.soft_hover_bg
        } else {
            pal.input_bg
        };
        let fg = if pal.hc && hovered {
            pal.soft_hover_fg
        } else {
            pal.text_primary
        };
        let chev_col = if pal.hc && hovered {
            pal.soft_hover_fg
        } else {
            pal.text_muted
        };
        self.fill_rr(r, 9.0, bg);
        self.stroke_rr(
            r,
            9.0,
            if hovered || open {
                pal.border_hover
            } else {
                pal.border
            },
            if pal.hc { 1.4 } else { 1.0 },
        );
        if focused {
            self.draw_focus_ring(r, 9.0, pal);
        }
        let text_r = if rtl {
            D2D_RECT_F {
                left: r.left + 26.0,
                top: r.top,
                right: r.right - 10.0,
                bottom: r.bottom,
            }
        } else {
            D2D_RECT_F {
                left: r.left + 10.0,
                top: r.top,
                right: r.right - 26.0,
                bottom: r.bottom,
            }
        };
        self.draw_text_dir(label, &self.input_fmt, text_r, fg, rtl, true);
        let chev_x = if rtl { r.left + 14.0 } else { r.right - 14.0 };
        self.draw_chevron(chev_x, (r.top + r.bottom) * 0.5, open, chev_col);
    }

    fn draw_lang_popup(&self, anchor: RectF, st: &UiState, pal: &InstallerPalette) {
        let rtl = st.locale.is_rtl();
        let row_h = 28.0;
        let menu_h = 8.0 + LOCALES.len() as f32 * row_h;
        let menu_rect = RectF::new(anchor.l, anchor.b + 4.0, anchor.r - anchor.l, menu_h).d2d();
        if !pal.hc {
            // Drop shadow + solid #141417 dropdown panel.
            self.fill_rr(
                D2D_RECT_F {
                    left: menu_rect.left - 2.0,
                    top: menu_rect.top + 3.0,
                    right: menu_rect.right + 2.0,
                    bottom: menu_rect.bottom + 6.0,
                },
                11.0,
                rgba(0, 0, 0, 0.55),
            );
        }
        self.fill_rr(menu_rect, 10.0, pal.popup_bg);
        self.stroke_rr(menu_rect, 10.0, pal.border, if pal.hc { 1.5 } else { 1.0 });
        for (i, &loc) in LOCALES.iter().enumerate() {
            let row = lang_option_rect(anchor, i).d2d();
            let active = loc == st.locale;
            let hovered = st.hover == Some(Hit::LangOption(i)) || st.lang_focus_idx == i;
            if hovered || active {
                self.fill_rr(
                    D2D_RECT_F {
                        left: row.left + 4.0,
                        top: row.top + 1.0,
                        right: row.right - 4.0,
                        bottom: row.bottom - 1.0,
                    },
                    6.0,
                    if hovered {
                        pal.popup_item_hover
                    } else {
                        pal.popup_item_active
                    },
                );
            }
            let text = if st.screen == Screen::Uninstall {
                loc.compact_name()
            } else {
                loc.display_name()
            };
            let fg = if pal.hc && (hovered || active) {
                pal.text_on_hover
            } else if active || hovered {
                pal.text_primary
            } else {
                pal.text_body
            };
            self.draw_text_dir(
                text,
                &self.input_fmt,
                D2D_RECT_F {
                    left: row.left + 10.0,
                    top: row.top,
                    right: row.right - 10.0,
                    bottom: row.bottom,
                },
                fg,
                rtl,
                true,
            );
        }
    }

    fn render(&mut self, hwnd: HWND, st: &mut UiState) {
        let scale = st.scale.max(0.5);
        let px_w = (WIN_W * scale).round() as i32;
        let px_h = (WIN_H * scale).round() as i32;
        if !self.ensure_buffer(px_w, px_h) {
            return;
        }
        st.options_anim = st.current_options_anim();
        let rtl = st.locale.is_rtl();
        let s = st.locale.strings();
        let (fade_alpha, fade_dy) = st.fade_up_progress();
        let t = if st.reduced_motion {
            0.0
        } else {
            st.started_at.elapsed().as_secs_f32()
        };

        let local = RECT {
            left: 0,
            top: 0,
            right: px_w,
            bottom: px_h,
        };
        let pal = installer_palette(st.high_contrast);
        // SAFETY: mem_dc holds a valid 32-bit premultiplied BGRA DIBSection matching px_w x px_h.
        unsafe {
            for attempt in 0..2 {
                if self.target.BindDC(self.mem_dc, &local).is_err() {
                    return;
                }
                self.target.BeginDraw();
                self.target.SetTransform(&Matrix3x2 {
                    M11: scale,
                    M22: scale,
                    ..Default::default()
                });
                self.target
                    .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                self.target.Clear(Some(&D2D1_COLOR_F::default()));

                // Outer multi-layer ambient drop shadow around the 640x420 rounded card.
                let card_d2d = RectF::new(0.0, 0.0, CARD_W, CARD_H).d2d();
                if !pal.hc {
                    for (spread, dy, alpha) in [
                        (10.0_f32, 6.0_f32, 0.14_f32),
                        (7.0, 4.0, 0.18),
                        (4.0, 2.0, 0.22),
                        (1.5, 1.0, 0.24),
                    ] {
                        self.fill_rr(
                            D2D_RECT_F {
                                left: card_d2d.left - spread,
                                top: card_d2d.top + dy - spread * 0.6,
                                right: card_d2d.right + spread,
                                bottom: card_d2d.bottom + dy + spread * 0.6,
                            },
                            CARD_RADIUS + spread * 0.55,
                            rgba(0, 0, 0, alpha),
                        );
                    }
                }

                // Clip everything inside the 22px rounded card geometry!
                let clip_geo = self
                    .factory
                    .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                        rect: card_d2d,
                        radiusX: CARD_RADIUS,
                        radiusY: CARD_RADIUS,
                    });
                let layer = self.target.CreateLayer(None).ok();
                let clipped = if let (Ok(geo), Some(lay)) = (&clip_geo, &layer) {
                    let mut params = D2D1_LAYER_PARAMETERS {
                        contentBounds: card_d2d,
                        geometricMask: std::mem::ManuallyDrop::new(Some(geo.clone().into())),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS_NONE,
                    };
                    self.target.PushLayer(&params, lay);
                    // Direct2D PushLayer borrows geometricMask without taking COM ownership; drop
                    // the extra cloned ManuallyDrop reference immediately while `clip_geo` stays live.
                    std::mem::ManuallyDrop::drop(&mut params.geometricMask);
                    true
                } else {
                    false
                };

                // Card background + drifting monochrome SoftBackdropCanvas (disabled in HC).
                self.fill_rr(card_d2d, CARD_RADIUS, pal.card_bg);
                if !pal.hc {
                    self.draw_soft_backdrop(t);
                }

                // 42px Frameless Titlebar.
                let title_text = match st.mode {
                    Mode::Setup => s.setup_window_title,
                    Mode::Uninstall => s.uninstall_window_title,
                };
                let title_rect = RectF::new(20.0, 0.0, 360.0, TITLEBAR_H).mirror(rtl).d2d();
                self.draw_text_dir(
                    title_text,
                    &self.titlebar_fmt,
                    title_rect,
                    pal.text_muted,
                    rtl,
                    true,
                );

                // Uninstall-only compact language selector in titlebar.
                if st.screen == Screen::Uninstall {
                    let lr = title_lang_rect(rtl);
                    self.draw_select_box(
                        lr,
                        st.locale.compact_name(),
                        st.hover == Some(Hit::LangDropdown),
                        st.focused_hit == Some(Hit::LangDropdown),
                        st.lang_menu_open,
                        rtl,
                        &pal,
                    );
                }

                // Minimize & Close controls (Close hidden during Progress!).
                let hide_close = st.screen == Screen::Progress;
                let min_r = title_min_rect(rtl, hide_close).d2d();
                let min_hover = st.hover == Some(Hit::Minimize);
                let min_focus = st.focused_hit == Some(Hit::Minimize);
                if min_hover {
                    self.fill_rr(min_r, 6.0, pal.link_hover_bg);
                }
                if min_focus {
                    self.draw_focus_ring(min_r, 6.0, &pal);
                }
                self.brush.SetColor(&if min_hover {
                    pal.link_hover_fg
                } else {
                    pal.text_muted
                });
                let min_cx = (min_r.left + min_r.right) * 0.5;
                let min_cy = (min_r.top + min_r.bottom) * 0.5;
                self.target.DrawLine(
                    Vector2 {
                        X: min_cx - 5.0,
                        Y: min_cy,
                    },
                    Vector2 {
                        X: min_cx + 5.0,
                        Y: min_cy,
                    },
                    &self.brush,
                    1.4,
                    Some(&self.stroke_round),
                );

                if !hide_close {
                    let cls_r = title_close_rect(rtl).d2d();
                    let cls_hover = st.hover == Some(Hit::Close);
                    let cls_focus = st.focused_hit == Some(Hit::Close);
                    if cls_hover {
                        self.fill_rr(cls_r, 6.0, pal.close_hover_bg);
                    }
                    if cls_focus {
                        self.draw_focus_ring(cls_r, 6.0, &pal);
                    }
                    self.brush.SetColor(&if cls_hover {
                        pal.close_hover_fg
                    } else {
                        pal.text_muted
                    });
                    let cx = (cls_r.left + cls_r.right) * 0.5;
                    let cy = (cls_r.top + cls_r.bottom) * 0.5;
                    self.target.DrawLine(
                        Vector2 {
                            X: cx - 5.0,
                            Y: cy - 5.0,
                        },
                        Vector2 {
                            X: cx + 5.0,
                            Y: cy + 5.0,
                        },
                        &self.brush,
                        1.4,
                        Some(&self.stroke_round),
                    );
                    self.target.DrawLine(
                        Vector2 {
                            X: cx + 5.0,
                            Y: cy - 5.0,
                        },
                        Vector2 {
                            X: cx - 5.0,
                            Y: cy + 5.0,
                        },
                        &self.brush,
                        1.4,
                        Some(&self.stroke_round),
                    );
                }

                // Active Screen Content.
                match st.screen {
                    Screen::Welcome => {
                        self.draw_app_logo(CARD_W * 0.5, 110.0 + fade_dy, 96.0, fade_alpha, &pal);
                        // H1: strictly APP_NAME with ZERO version badge pill!
                        self.draw_text_dir(
                            APP_NAME,
                            &self.h1_fmt,
                            RectF::new(40.0, 168.0 + fade_dy, CARD_W - 80.0, 34.0).d2d(),
                            with_alpha(pal.text_primary, fade_alpha),
                            rtl,
                            false,
                        );
                        let desc = if let Some(ref old) = st.existing {
                            s.welcome_upgrade_desc
                                .replace("{old}", &old.version)
                                .replace("{ver}", APP_VERSION)
                        } else {
                            s.welcome_install_desc.replace("{ver}", APP_VERSION)
                        };
                        self.draw_text_dir(
                            &desc,
                            &self.desc_fmt,
                            RectF::new(85.0, 208.0 + fade_dy, 470.0, 44.0).d2d(),
                            with_alpha(pal.text_muted, fade_alpha),
                            rtl,
                            false,
                        );
                        let cta_label = if st.existing.is_some() {
                            s.cta_update
                        } else {
                            s.cta_install
                        };
                        self.draw_primary_pill(
                            welcome_cta_rect(),
                            cta_label,
                            st.hover == Some(Hit::PrimaryCta),
                            st.focused_hit == Some(Hit::PrimaryCta),
                            false,
                            fade_alpha,
                            rtl,
                            &pal,
                        );
                        let opt_r = welcome_options_rect();
                        let opt_hover = st.hover == Some(Hit::OptionsToggle);
                        let opt_focus = st.focused_hit == Some(Hit::OptionsToggle);
                        if opt_hover {
                            self.fill_rr(opt_r.d2d(), 8.0, pal.link_hover_bg);
                        }
                        if opt_focus {
                            self.draw_focus_ring(opt_r.d2d(), 8.0, &pal);
                        }
                        let opt_color = with_alpha(
                            if opt_hover {
                                pal.link_hover_fg
                            } else {
                                pal.link_fg
                            },
                            fade_alpha,
                        );
                        let text_off = if rtl { 8.0 } else { -8.0 };
                        self.draw_text_dir(
                            s.options_btn,
                            &self.link_fmt,
                            RectF::new(
                                opt_r.l + text_off,
                                opt_r.t,
                                opt_r.r - opt_r.l,
                                opt_r.b - opt_r.t,
                            )
                            .d2d(),
                            opt_color,
                            rtl,
                            false,
                        );
                        let chev_x = if rtl {
                            SHADOW_PAD + opt_r.l + 24.0
                        } else {
                            SHADOW_PAD + opt_r.r - 22.0
                        };
                        self.draw_chevron(
                            chev_x,
                            SHADOW_PAD + (opt_r.t + opt_r.b) * 0.5,
                            true,
                            opt_color,
                        );

                        self.draw_text_dir(
                            s.footer_caption,
                            &self.footer_fmt,
                            RectF::new(32.0, 384.0, CARD_W - 64.0, 20.0).d2d(),
                            with_alpha(pal.text_muted, fade_alpha),
                            rtl,
                            false,
                        );

                        // Sliding Options Sheet overlay (top: 42px, 340ms cubic-bezier slide).
                        if st.options_anim > 0.002 {
                            self.draw_options_sheet(st, rtl, &pal);
                        }
                    }
                    Screen::Progress => {
                        self.draw_app_logo(CARD_W * 0.5, 148.0 + fade_dy, 84.0, fade_alpha, &pal);
                        let title = if st.progress_is_uninstall {
                            s.uninstalling_title
                        } else if st.existing.is_some() {
                            s.updating_title
                        } else {
                            s.installing_title
                        };
                        self.draw_text_dir(
                            title,
                            &self.h3_fmt,
                            RectF::new(40.0, 204.0 + fade_dy, CARD_W - 80.0, 28.0).d2d(),
                            with_alpha(pal.text_primary, fade_alpha),
                            rtl,
                            false,
                        );
                        let stage_text = match st.progress_stage {
                            ProgressStage::Validate => s.stage_validate,
                            ProgressStage::StopRunning => s.stage_stop,
                            ProgressStage::CopyFiles => s.stage_copy,
                            ProgressStage::Shortcuts => s.stage_shortcuts,
                            ProgressStage::Finalize => s.stage_finalize,
                            ProgressStage::RemoveShortcuts => s.stage_remove_shortcuts,
                            ProgressStage::RemoveFiles => s.stage_remove_files,
                        };
                        self.draw_text_dir(
                            stage_text,
                            &self.check_fmt,
                            RectF::new(36.0, 340.0, 480.0, 20.0).mirror(rtl).d2d(),
                            pal.text_muted,
                            rtl,
                            true,
                        );
                        let pct_str = format!("{}%", st.progress_pct.min(100));
                        self.draw_text_end(
                            &pct_str,
                            &self.label_bold_fmt,
                            RectF::new(520.0, 340.0, 84.0, 20.0).mirror(rtl).d2d(),
                            pal.text_body,
                            rtl,
                        );
                        // 7px rounded progress track + fill (solid COLOR_HIGHLIGHT in High Contrast).
                        let track = RectF::new(36.0, 370.0, CARD_W - 72.0, 7.0).d2d();
                        self.fill_rr(track, 3.5, pal.progress_track);
                        if pal.hc {
                            self.stroke_rr(track, 3.5, pal.border, 1.0);
                        }
                        let fill_w = ((track.right - track.left)
                            * (f32::from(st.progress_pct.min(100)) / 100.0))
                            .max(12.0);
                        let fill_r = if rtl {
                            D2D_RECT_F {
                                left: track.right - fill_w,
                                top: track.top,
                                right: track.right,
                                bottom: track.bottom,
                            }
                        } else {
                            D2D_RECT_F {
                                left: track.left,
                                top: track.top,
                                right: track.left + fill_w,
                                bottom: track.bottom,
                            }
                        };
                        if pal.hc {
                            self.fill_rr(fill_r, 3.5, pal.progress_fill);
                        } else {
                            let phase = (t / 1.4).fract();
                            let span = track.right - track.left;
                            let start_x = track.left - span + phase * span * 2.0;
                            let stops = [
                                D2D1_GRADIENT_STOP {
                                    position: 0.0,
                                    color: rgba(212, 212, 216, 1.0),
                                },
                                D2D1_GRADIENT_STOP {
                                    position: 0.5,
                                    color: rgba(255, 255, 255, 1.0),
                                },
                                D2D1_GRADIENT_STOP {
                                    position: 1.0,
                                    color: rgba(212, 212, 216, 1.0),
                                },
                            ];
                            if let Ok(coll) = self.target.CreateGradientStopCollection(
                                &stops,
                                D2D1_GAMMA_2_2,
                                D2D1_EXTEND_MODE_WRAP,
                            ) && let Ok(lin) = self.target.CreateLinearGradientBrush(
                                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                                    startPoint: Vector2 {
                                        X: start_x,
                                        Y: fill_r.top,
                                    },
                                    endPoint: Vector2 {
                                        X: start_x + span,
                                        Y: fill_r.top,
                                    },
                                },
                                None,
                                &coll,
                            ) {
                                self.target.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: fill_r,
                                        radiusX: 3.5,
                                        radiusY: 3.5,
                                    },
                                    &lin,
                                );
                            } else {
                                self.fill_rr(fill_r, 3.5, pal.progress_fill);
                            }
                        }
                    }
                    Screen::Done => {
                        self.draw_check_burst(
                            CARD_W * 0.5,
                            130.0 + fade_dy,
                            88.0,
                            fade_alpha,
                            &pal,
                        );
                        self.draw_text_dir(
                            s.done_title,
                            &self.h2_fmt,
                            RectF::new(40.0, 188.0 + fade_dy, CARD_W - 80.0, 32.0).d2d(),
                            with_alpha(pal.text_primary, fade_alpha),
                            rtl,
                            false,
                        );
                        self.draw_text_dir(
                            s.done_desc,
                            &self.desc_fmt,
                            RectF::new(85.0, 226.0 + fade_dy, 470.0, 48.0).d2d(),
                            with_alpha(pal.text_muted, fade_alpha),
                            rtl,
                            false,
                        );
                        self.draw_soft_pill(
                            done_secondary_rect(rtl),
                            s.close_btn,
                            st.hover == Some(Hit::SecondaryCta),
                            st.focused_hit == Some(Hit::SecondaryCta),
                            fade_alpha,
                            rtl,
                            &pal,
                        );
                        self.draw_primary_pill(
                            done_primary_rect(rtl),
                            s.launch_btn,
                            st.hover == Some(Hit::PrimaryCta),
                            st.focused_hit == Some(Hit::PrimaryCta),
                            false,
                            fade_alpha,
                            rtl,
                            &pal,
                        );
                    }
                    Screen::Uninstall => {
                        self.draw_app_logo(CARD_W * 0.5, 92.0 + fade_dy, 72.0, fade_alpha, &pal);
                        self.draw_text_dir(
                            s.uninstall_title,
                            &self.h2_fmt,
                            RectF::new(40.0, 136.0 + fade_dy, CARD_W - 80.0, 30.0).d2d(),
                            with_alpha(pal.text_primary, fade_alpha),
                            rtl,
                            false,
                        );
                        let udesc = s.uninstall_desc.replace("{ver}", APP_VERSION);
                        self.draw_text_dir(
                            &udesc,
                            &self.desc_fmt,
                            RectF::new(72.0, 170.0 + fade_dy, 496.0, 42.0).d2d(),
                            with_alpha(pal.text_muted, fade_alpha),
                            rtl,
                            false,
                        );
                        // .setup-inner-card
                        let inner = uninstall_card_rect();
                        let inner_hover = st.hover == Some(Hit::CheckDeleteData);
                        let inner_focus = st.focused_hit == Some(Hit::CheckDeleteData);
                        self.fill_rr(
                            inner.d2d(),
                            14.0,
                            with_alpha(
                                if inner_hover {
                                    pal.inner_card_hover_bg
                                } else {
                                    pal.inner_card_bg
                                },
                                fade_alpha,
                            ),
                        );
                        self.stroke_rr(
                            inner.d2d(),
                            14.0,
                            with_alpha(
                                if pal.hc {
                                    pal.border
                                } else if inner_hover {
                                    rgba(255, 255, 255, 0.24)
                                } else {
                                    rgba(255, 255, 255, 0.12)
                                },
                                fade_alpha,
                            ),
                            if pal.hc { 1.5 } else { 1.0 },
                        );
                        if inner_focus {
                            self.draw_focus_ring(inner.d2d(), 14.0, &pal);
                        }
                        let cb_x = if rtl {
                            inner.r - 14.0 - 16.0
                        } else {
                            inner.l + 14.0
                        };
                        self.draw_checkbox(
                            cb_x,
                            inner.t + 15.0,
                            st.delete_user_data,
                            inner_hover,
                            &pal,
                        );
                        let label_r = RectF::new(
                            inner.l + 40.0,
                            inner.t + 12.0,
                            inner.r - inner.l - 54.0,
                            22.0,
                        )
                        .mirror(rtl)
                        .d2d();
                        self.draw_text_dir(
                            s.uninstall_data_label,
                            &self.label_bold_fmt,
                            label_r,
                            with_alpha(
                                if pal.hc && inner_hover {
                                    pal.text_on_hover
                                } else {
                                    pal.text_primary
                                },
                                fade_alpha,
                            ),
                            rtl,
                            true,
                        );
                        let hint_r = RectF::new(
                            inner.l + 40.0,
                            inner.t + 38.0,
                            inner.r - inner.l - 54.0,
                            40.0,
                        )
                        .mirror(rtl)
                        .d2d();
                        self.draw_text_dir(
                            s.uninstall_data_hint,
                            &self.hint_fmt,
                            hint_r,
                            with_alpha(
                                if pal.hc && inner_hover {
                                    pal.text_on_hover
                                } else {
                                    pal.text_muted
                                },
                                fade_alpha,
                            ),
                            rtl,
                            true,
                        );
                        self.draw_soft_pill(
                            uninstall_cancel_rect(rtl),
                            s.cancel_btn,
                            st.hover == Some(Hit::SecondaryCta),
                            st.focused_hit == Some(Hit::SecondaryCta),
                            fade_alpha,
                            rtl,
                            &pal,
                        );
                        self.draw_primary_pill(
                            uninstall_confirm_rect(rtl),
                            s.uninstall_btn,
                            st.hover == Some(Hit::PrimaryCta),
                            st.focused_hit == Some(Hit::PrimaryCta),
                            false,
                            fade_alpha,
                            rtl,
                            &pal,
                        );
                    }
                    Screen::Uninstalled => {
                        self.draw_check_burst(
                            CARD_W * 0.5,
                            132.0 + fade_dy,
                            88.0,
                            fade_alpha,
                            &pal,
                        );
                        self.draw_text_dir(
                            s.uninstalled_title,
                            &self.h2_fmt,
                            RectF::new(40.0, 190.0 + fade_dy, CARD_W - 80.0, 32.0).d2d(),
                            with_alpha(pal.text_primary, fade_alpha),
                            rtl,
                            false,
                        );
                        let msg = if st.deleted_data_result {
                            s.uninstalled_deleted_desc
                        } else {
                            s.uninstalled_kept_desc
                        };
                        self.draw_text_dir(
                            msg,
                            &self.desc_fmt,
                            RectF::new(85.0, 228.0 + fade_dy, 470.0, 48.0).d2d(),
                            with_alpha(pal.text_muted, fade_alpha),
                            rtl,
                            false,
                        );
                        self.draw_primary_pill(
                            uninstalled_close_rect(),
                            s.close_btn,
                            st.hover == Some(Hit::PrimaryCta),
                            st.focused_hit == Some(Hit::PrimaryCta),
                            false,
                            fade_alpha,
                            rtl,
                            &pal,
                        );
                    }
                    Screen::Failed => {
                        let center = Vector2 {
                            X: SHADOW_PAD + CARD_W * 0.5,
                            Y: SHADOW_PAD + 104.0 + fade_dy,
                        };
                        self.brush.SetColor(&with_alpha(pal.error_bg, fade_alpha));
                        self.target.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: center,
                                radiusX: 30.0,
                                radiusY: 30.0,
                            },
                            &self.brush,
                        );
                        self.brush
                            .SetColor(&with_alpha(pal.error_border, fade_alpha));
                        self.target.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: center,
                                radiusX: 29.5,
                                radiusY: 29.5,
                            },
                            &self.brush,
                            if pal.hc { 1.6 } else { 1.2 },
                            None,
                        );
                        self.draw_text_dir(
                            "!",
                            &self.error_bang_fmt,
                            RectF::new(CARD_W * 0.5 - 30.0, 74.0 + fade_dy, 60.0, 60.0).d2d(),
                            with_alpha(pal.error_fg, fade_alpha),
                            rtl,
                            false,
                        );
                        let ftitle = if st.error_is_uninstall {
                            s.failed_uninstall_title
                        } else {
                            s.failed_install_title
                        };
                        self.draw_text_dir(
                            ftitle,
                            &self.h2_fmt,
                            RectF::new(40.0, 148.0 + fade_dy, CARD_W - 80.0, 30.0).d2d(),
                            with_alpha(pal.text_primary, fade_alpha),
                            rtl,
                            false,
                        );
                        let err_box = RectF::new(40.0, 190.0 + fade_dy, CARD_W - 80.0, 122.0).d2d();
                        self.fill_rr(err_box, 12.0, with_alpha(pal.inner_card_bg, fade_alpha));
                        self.stroke_rr(
                            err_box,
                            12.0,
                            with_alpha(
                                if pal.hc {
                                    pal.border
                                } else {
                                    rgba(255, 255, 255, 0.12)
                                },
                                fade_alpha,
                            ),
                            if pal.hc { 1.5 } else { 1.0 },
                        );
                        self.draw_text_dir(
                            &st.error_message,
                            &self.hint_fmt,
                            D2D_RECT_F {
                                left: err_box.left + 14.0,
                                top: err_box.top + 12.0,
                                right: err_box.right - 14.0,
                                bottom: err_box.bottom - 12.0,
                            },
                            with_alpha(pal.text_body, fade_alpha),
                            rtl,
                            true,
                        );
                        self.draw_soft_pill(
                            failed_copy_rect(rtl),
                            if st.error_copied {
                                s.copied_btn
                            } else {
                                s.copy_details_btn
                            },
                            st.hover == Some(Hit::CopyError),
                            st.focused_hit == Some(Hit::CopyError),
                            fade_alpha,
                            rtl,
                            &pal,
                        );
                        self.draw_primary_pill(
                            failed_close_rect(rtl),
                            s.close_btn,
                            st.hover == Some(Hit::PrimaryCta),
                            st.focused_hit == Some(Hit::PrimaryCta),
                            false,
                            fade_alpha,
                            rtl,
                            &pal,
                        );
                    }
                }

                // Open custom monochrome language dropdown menu (always topmost inside card).
                if st.lang_menu_open
                    && let Some(anchor) = lang_dropdown_anchor(st)
                {
                    self.draw_lang_popup(anchor, st, &pal);
                }

                if clipped {
                    self.target.PopLayer();
                }

                // Outer crisp card rim.
                self.stroke_rr(
                    card_d2d,
                    CARD_RADIUS,
                    pal.rim,
                    if pal.hc { 1.6 } else { 1.0 },
                );

                if let Err(err) = self.target.EndDraw(None, None) {
                    if err.code() == D2DERR_RECREATE_TARGET {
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
                            && let Ok(brush) =
                                target.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)
                        {
                            self.target = target;
                            self.brush = brush;
                            if attempt == 0 {
                                continue;
                            }
                        }
                    }
                    return;
                }
                break;
            }

            let size = SIZE { cx: px_w, cy: px_h };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                None,
                Some(&size),
                Some(self.mem_dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    fn fit_trailing_input_text(&self, text: &str, max_width: f32) -> String {
        let measure = |candidate: &str| -> f32 {
            let wide: Vec<u16> = candidate.encode_utf16().collect();
            // SAFETY: DirectWrite factory and input_fmt live on this UI thread.
            unsafe {
                let Ok(layout) =
                    self.write
                        .CreateTextLayout(&wide, &self.input_fmt, 10_000.0, 34.0)
                else {
                    return 0.0;
                };
                let mut metrics = DWRITE_TEXT_METRICS::default();
                if layout.GetMetrics(&mut metrics).is_ok() {
                    metrics.widthIncludingTrailingWhitespace
                } else {
                    0.0
                }
            }
        };
        if measure(text) <= max_width {
            return text.to_owned();
        }
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut lo = 0_usize;
        let mut hi = chars.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let byte_idx = chars[mid].0;
            let candidate = format!("...{}", &text[byte_idx..]);
            if measure(&candidate) <= max_width {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        if lo < chars.len() {
            format!("...{}", &text[chars[lo].0..])
        } else {
            text.to_owned()
        }
    }

    fn draw_options_sheet(&self, st: &UiState, rtl: bool, pal: &InstallerPalette) {
        let s = st.locale.strings();
        let sheet_y = TITLEBAR_H + (1.0 - st.options_anim) * CARD_H;
        let sheet_rect = RectF::new(0.0, sheet_y, CARD_W, CARD_H - TITLEBAR_H).d2d();

        if !pal.hc {
            // Subtle upward drop shadow above the sliding sheet.
            self.fill_rr(
                D2D_RECT_F {
                    left: sheet_rect.left,
                    top: sheet_rect.top - 8.0,
                    right: sheet_rect.right,
                    bottom: sheet_rect.bottom,
                },
                CARD_RADIUS,
                rgba(0, 0, 0, 0.42 * st.options_anim),
            );
        }
        self.fill_rr(sheet_rect, CARD_RADIUS, pal.sheet_bg);
        self.stroke_rr(
            sheet_rect,
            CARD_RADIUS,
            if pal.hc {
                pal.border
            } else {
                rgba(255, 255, 255, 0.14)
            },
            if pal.hc { 1.5 } else { 1.0 },
        );

        // Header row: "Seçenekler" (17px/700) + "Gizle v".
        self.draw_text_dir(
            s.options_btn,
            &self.sheet_title_fmt,
            RectF::new(24.0, sheet_y + 12.0, 260.0, 28.0)
                .mirror(rtl)
                .d2d(),
            pal.text_primary,
            rtl,
            true,
        );
        let hide_r = options_hide_rect(rtl, sheet_y);
        let hide_hover = st.hover == Some(Hit::HideOptions);
        let hide_focus = st.focused_hit == Some(Hit::HideOptions);
        if hide_hover {
            self.fill_rr(hide_r.d2d(), 8.0, pal.link_hover_bg);
        }
        if hide_focus {
            self.draw_focus_ring(hide_r.d2d(), 8.0, pal);
        }
        let hide_col = if hide_hover {
            pal.link_hover_fg
        } else {
            pal.link_fg
        };
        let hide_text_r = RectF::new(
            hide_r.l + if rtl { 26.0 } else { 6.0 },
            hide_r.t,
            (hide_r.r - hide_r.l - 32.0).max(20.0),
            hide_r.b - hide_r.t,
        );
        self.draw_text_dir(
            s.hide_btn,
            &self.link_fmt,
            hide_text_r.d2d(),
            hide_col,
            rtl,
            false,
        );
        let chev_x = if rtl {
            SHADOW_PAD + hide_r.l + 14.0
        } else {
            SHADOW_PAD + hide_r.r - 14.0
        };
        self.draw_chevron(
            chev_x,
            SHADOW_PAD + (hide_r.t + hide_r.b) * 0.5,
            false,
            hide_col,
        );

        // Row 1: Language horizontal row.
        self.draw_text_dir(
            s.language_label,
            &self.label_bold_fmt,
            RectF::new(24.0, sheet_y + 52.0, 260.0, 34.0)
                .mirror(rtl)
                .d2d(),
            pal.text_primary,
            rtl,
            true,
        );
        self.draw_select_box(
            options_lang_rect(rtl, sheet_y),
            st.locale.display_name(),
            st.hover == Some(Hit::LangDropdown),
            st.focused_hit == Some(Hit::LangDropdown),
            st.lang_menu_open,
            rtl,
            pal,
        );

        // Row 2: Install folder vertical group (label + path input + "Değiştir...").
        self.draw_text_dir(
            s.install_dir_label,
            &self.label_small_fmt,
            RectF::new(24.0, sheet_y + 94.0, CARD_W - 48.0, 18.0)
                .mirror(rtl)
                .d2d(),
            pal.text_muted,
            rtl,
            true,
        );
        let path_r = options_path_rect(rtl, sheet_y).d2d();
        self.fill_rr(path_r, 9.0, pal.input_bg);
        self.stroke_rr(
            path_r,
            9.0,
            if st.path_focused {
                pal.focus_ring
            } else if st.hover == Some(Hit::PathInput) {
                pal.border_hover
            } else {
                pal.border
            },
            if st.path_focused || pal.hc { 1.5 } else { 1.0 },
        );
        let all_selected = st.path_focused && st.path_all_selected && !st.install_dir.is_empty();
        if all_selected {
            self.fill_rr(
                D2D_RECT_F {
                    left: path_r.left + 6.0,
                    top: path_r.top + 5.0,
                    right: path_r.right - 6.0,
                    bottom: path_r.bottom - 5.0,
                },
                5.0,
                if pal.hc {
                    pal.primary_bg
                } else {
                    rgba(76, 194, 255, 0.28)
                },
            );
        }
        let path_text_rect = D2D_RECT_F {
            left: path_r.left + 10.0,
            top: path_r.top,
            right: path_r.right - 10.0,
            bottom: path_r.bottom,
        };
        let path_display = if st.path_focused && !all_selected {
            let raw = format!("{}|", st.install_dir);
            self.fit_trailing_input_text(
                &raw,
                (path_text_rect.right - path_text_rect.left).max(40.0),
            )
        } else {
            st.install_dir.clone()
        };
        // Paths stay LTR for readability even in RTL UI.
        self.draw_text_dir(
            &path_display,
            &self.input_fmt,
            path_text_rect,
            if all_selected && pal.hc {
                pal.primary_fg
            } else {
                pal.text_primary
            },
            false,
            true,
        );
        let browse_r = options_browse_rect(rtl, sheet_y).d2d();
        let browse_hover = st.hover == Some(Hit::BrowseDir);
        let browse_focus = st.focused_hit == Some(Hit::BrowseDir);
        self.fill_rr(
            browse_r,
            9.0,
            if pal.hc {
                if browse_hover {
                    pal.soft_hover_bg
                } else {
                    pal.soft_bg
                }
            } else if browse_hover {
                rgba(63, 63, 70, 1.0)
            } else {
                rgba(39, 39, 42, 1.0)
            },
        );
        self.stroke_rr(browse_r, 9.0, pal.border, if pal.hc { 1.4 } else { 1.0 });
        if browse_focus {
            self.draw_focus_ring(browse_r, 9.0, pal);
        }
        self.draw_text_dir(
            s.browse_btn,
            &self.label_small_fmt,
            browse_r,
            if pal.hc && browse_hover {
                pal.soft_hover_fg
            } else {
                pal.text_primary
            },
            rtl,
            false,
        );

        // Row 3: 3 Checkboxes (Desktop, Start menu, Autostart - NO CLI checkbox).
        let checks = [
            (Hit::CheckDesktop, st.desktop_shortcut, s.opt_desktop),
            (
                Hit::CheckStartMenu,
                st.start_menu_shortcut,
                s.opt_start_menu,
            ),
            (Hit::CheckAutostart, st.autostart, s.opt_autostart),
        ];
        for (i, (hit, checked, label)) in checks.into_iter().enumerate() {
            let row = options_check_rect(rtl, sheet_y, i);
            let hovered = st.hover == Some(hit);
            let focused = st.focused_hit == Some(hit);
            if focused {
                self.draw_focus_ring(row.d2d(), 6.0, pal);
            }
            let cb_x = if rtl { row.r - 16.0 } else { row.l };
            self.draw_checkbox(cb_x, row.t + 4.0, checked, hovered, pal);
            let lbl_r = RectF::new(24.0 + 26.0, row.t, CARD_W - 48.0 - 26.0, 24.0)
                .mirror(rtl)
                .d2d();
            self.draw_text_dir(label, &self.check_fmt, lbl_r, pal.text_body, rtl, true);
        }

        // Row 4: Hint line.
        self.draw_text_dir(
            s.options_hint,
            &self.hint_fmt,
            RectF::new(24.0, sheet_y + 252.0, CARD_W - 48.0, 32.0)
                .mirror(rtl)
                .d2d(),
            pal.text_muted,
            rtl,
            true,
        );

        // Bottom bar: top divider + disk space note + compact 156x40 CTA pill.
        let div_y = SHADOW_PAD + sheet_y + 308.0;
        // SAFETY: Active BeginDraw..EndDraw context on UI thread.
        unsafe {
            self.brush.SetColor(&pal.divider);
            self.target.DrawLine(
                Vector2 {
                    X: SHADOW_PAD + 24.0,
                    Y: div_y,
                },
                Vector2 {
                    X: SHADOW_PAD + CARD_W - 24.0,
                    Y: div_y,
                },
                &self.brush,
                1.0,
                None,
            );
        }
        let disk_note = s
            .disk_space_note
            .replace("{mb}", &estimated_size_mb().to_string());
        self.draw_text_dir(
            &disk_note,
            &self.check_fmt,
            RectF::new(24.0, sheet_y + 320.0, CARD_W - 48.0 - 170.0, 40.0)
                .mirror(rtl)
                .d2d(),
            pal.text_muted,
            rtl,
            true,
        );
        let cta_label = if st.existing.is_some() {
            s.cta_update
        } else {
            s.cta_install
        };
        self.draw_primary_pill(
            options_cta_rect(rtl, sheet_y),
            cta_label,
            st.hover == Some(Hit::OptionsInstallCta),
            st.focused_hit == Some(Hit::OptionsInstallCta),
            true,
            1.0,
            rtl,
            pal,
        );
    }
}

fn render_layered(hwnd: HWND) {
    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(st) = guard.as_mut() else {
            return;
        };
        PAINTER.with(|pcell| {
            let mut pguard = pcell.borrow_mut();
            if pguard.is_none() {
                *pguard = InstallerPainter::new().ok();
            }
            if let Some(painter) = pguard.as_mut() {
                painter.render(hwnd, st);
            }
        });
    });
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

fn colorref_to_d2d(color: COLORREF, alpha: f32) -> D2D1_COLOR_F {
    let v = color.0;
    D2D1_COLOR_F {
        r: (v & 0xFF) as f32 / 255.0,
        g: ((v >> 8) & 0xFF) as f32 / 255.0,
        b: ((v >> 16) & 0xFF) as f32 / 255.0,
        a: alpha,
    }
}

fn sanitize_pasted_path(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_matches('"')
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect::<String>();
    trimmed.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::ops::validate_install_dir;
    use super::*;

    #[test]
    fn installer_state_machine_covers_all_six_screens_and_rtl_hit_testing() {
        let mut st = UiState::new_with(Mode::Setup, None, None, false);
        st.reduced_motion = true;
        assert_eq!(st.screen, Screen::Welcome);
        assert!(st.desktop_shortcut && st.start_menu_shortcut && !st.autostart);
        assert!(!st.delete_user_data);

        // Welcome hit targets (LTR)
        let cta = welcome_cta_rect();
        assert_eq!(
            hit_test(&st, SHADOW_PAD + cta.l + 10.0, SHADOW_PAD + cta.t + 10.0),
            Some(Hit::PrimaryCta)
        );
        let opt = welcome_options_rect();
        assert_eq!(
            hit_test(&st, SHADOW_PAD + opt.l + 10.0, SHADOW_PAD + opt.t + 10.0),
            Some(Hit::OptionsToggle)
        );

        // Options sheet open + Arabic RTL mirroring
        st.set_options_open(true);
        st.locale = Locale::Ar;
        assert!(st.locale.is_rtl());
        let rtl_cta = options_cta_rect(true, TITLEBAR_H);
        assert!(rtl_cta.l < 100.0);
        assert_eq!(
            hit_test(
                &st,
                SHADOW_PAD + rtl_cta.l + 10.0,
                SHADOW_PAD + rtl_cta.t + 10.0
            ),
            Some(Hit::OptionsInstallCta)
        );

        // Progress hides close button
        st.set_screen(Screen::Progress);
        let close_r = title_close_rect(true);
        assert_ne!(
            hit_test(
                &st,
                SHADOW_PAD + close_r.l + 5.0,
                SHADOW_PAD + close_r.t + 5.0
            ),
            Some(Hit::Close)
        );

        // Done screen
        st.set_screen(Screen::Done);
        let launch_r = done_primary_rect(true);
        assert_eq!(
            hit_test(
                &st,
                SHADOW_PAD + launch_r.l + 10.0,
                SHADOW_PAD + launch_r.t + 10.0
            ),
            Some(Hit::PrimaryCta)
        );

        // Uninstall screen has titlebar language selector and unchecked data card
        st.locale = Locale::Tr;
        st.set_screen(Screen::Uninstall);
        let tlang = title_lang_rect(false);
        assert_eq!(
            hit_test(
                &st,
                SHADOW_PAD + tlang.l + 10.0,
                SHADOW_PAD + tlang.t + 10.0
            ),
            Some(Hit::LangDropdown)
        );
        let card = uninstall_card_rect();
        assert_eq!(
            hit_test(&st, SHADOW_PAD + card.l + 10.0, SHADOW_PAD + card.t + 10.0),
            Some(Hit::CheckDeleteData)
        );

        // Uninstalled & Failed screens
        st.set_screen(Screen::Uninstalled);
        let uclose = uninstalled_close_rect();
        assert_eq!(
            hit_test(
                &st,
                SHADOW_PAD + uclose.l + 10.0,
                SHADOW_PAD + uclose.t + 10.0
            ),
            Some(Hit::PrimaryCta)
        );
        st.set_screen(Screen::Failed);
        let copy_r = failed_copy_rect(false);
        assert_eq!(
            hit_test(
                &st,
                SHADOW_PAD + copy_r.l + 10.0,
                SHADOW_PAD + copy_r.t + 10.0
            ),
            Some(Hit::CopyError)
        );
    }

    #[test]
    fn install_dir_validator_blocks_unsafe_and_relative_paths() {
        assert!(validate_install_dir(std::path::Path::new(""), Locale::Tr).is_err());
        assert!(validate_install_dir(std::path::Path::new("relative\\dir"), Locale::En).is_err());
        assert!(validate_install_dir(std::path::Path::new(r"C:\"), Locale::En).is_err());
        assert!(
            validate_install_dir(std::path::Path::new(r"C:\ContextActions"), Locale::En).is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new(r"C:\Windows\System32\App"), Locale::Tr)
                .is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new("C:/Windows/System32/App"), Locale::En)
                .is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new(r"\\server\share\dir\App"), Locale::En)
                .is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new(r"\\?\C:\Users\Test\App"), Locale::En)
                .is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new(r"C:\Users\..\Temp\App"), Locale::En)
                .is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new(r"C:\Users\.\Temp\App"), Locale::En).is_err()
        );
        assert!(
            validate_install_dir(
                std::path::Path::new(r"C:\Windows.\System32.\App"),
                Locale::Tr
            )
            .is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new(r"C:\Users\Public\App."), Locale::En)
                .is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new(r"C:\Users\Public \App"), Locale::En)
                .is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new(r"C:\Users\Public\CON\App"), Locale::En)
                .is_err()
        );
        assert!(
            validate_install_dir(
                std::path::Path::new(r"C:\Users\Public\NUL.txt\App"),
                Locale::En
            )
            .is_err()
        );
        assert!(
            validate_install_dir(
                std::path::Path::new(r"C:\Users\Public\CON .txt\App"),
                Locale::En
            )
            .is_err()
        );
        assert!(
            validate_install_dir(
                std::path::Path::new(r"C:\Users\Public\COM1\App"),
                Locale::En
            )
            .is_err()
        );
        assert!(
            validate_install_dir(std::path::Path::new(r"C:\Users\Public\App:ads"), Locale::En)
                .is_err()
        );
        assert!(
            validate_install_dir(
                std::path::Path::new(r"C:\Users\Public\App<bad>"),
                Locale::En
            )
            .is_err()
        );
        let normalized = validate_install_dir(
            std::path::Path::new("C:/Users/Public/ContextActions"),
            Locale::En,
        )
        .expect("forward-slash valid path must normalize");
        assert_eq!(
            normalized.to_string_lossy(),
            r"C:\Users\Public\ContextActions"
        );
        assert!(validate_install_dir(&default_install_dir(), Locale::Tr).is_ok());
    }

    #[test]
    fn installer_focus_cycle_covers_controls_forward_and_backward() {
        let mut st = UiState::new_with(Mode::Setup, None, None, false);
        st.reduced_motion = true;
        assert_eq!(st.focused_hit, None);
        advance_installer_focus(&mut st, false);
        assert_eq!(st.focused_hit, Some(Hit::PrimaryCta));
        advance_installer_focus(&mut st, false);
        assert_eq!(st.focused_hit, Some(Hit::OptionsToggle));
        advance_installer_focus(&mut st, true);
        assert_eq!(st.focused_hit, Some(Hit::PrimaryCta));

        st.set_options_open(true);
        assert_eq!(st.focused_hit, None);
        advance_installer_focus(&mut st, false);
        assert_eq!(st.focused_hit, Some(Hit::HideOptions));
        advance_installer_focus(&mut st, false);
        assert_eq!(st.focused_hit, Some(Hit::LangDropdown));
        advance_installer_focus(&mut st, false);
        assert_eq!(st.focused_hit, Some(Hit::PathInput));
        assert!(st.path_focused);
        advance_installer_focus(&mut st, false);
        assert_eq!(st.focused_hit, Some(Hit::BrowseDir));
        assert!(!st.path_focused);
    }

    #[test]
    fn self_cleanup_cmd_deletes_exe_and_folder_with_spaces() {
        let dir = std::env::temp_dir().join(format!(
            "Vellium Context Actions !TEMP! Cleanup Test ({})",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp cleanup dir");
        let exe = dir.join(ops::EXE_NAME);
        std::fs::write(&exe, b"test-exe-placeholder").expect("write placeholder exe");
        assert!(
            validate_install_dir(&dir, Locale::En).is_ok(),
            "temp dir must pass validator: {}",
            dir.display()
        );
        ops::schedule_self_cleanup(&dir);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while std::time::Instant::now() < deadline && dir.exists() {
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        let exe_gone = !exe.exists();
        let dir_gone = !dir.exists();
        if !dir_gone {
            let _ = std::fs::remove_dir_all(&dir);
        }
        assert!(exe_gone, "self-cleanup failed to delete executable");
        assert!(dir_gone, "self-cleanup failed to remove install directory");
    }

    #[test]
    fn installer_window_scale_clamps_within_constrained_work_area() {
        let s_hd_150 = compute_installer_window_scale(1366, 728, 144);
        assert!((WIN_W * s_hd_150).round() as i32 <= 1366);
        assert!((WIN_H * s_hd_150).round() as i32 <= 728);
        let s_compact_200 = compute_installer_window_scale(1280, 680, 192);
        assert!((WIN_W * s_compact_200).round() as i32 <= 1280);
        assert!((WIN_H * s_compact_200).round() as i32 <= 680);
        let s_4k_200 = compute_installer_window_scale(3840, 2100, 192);
        assert!((s_4k_200 - 2.0).abs() < 0.001);
    }

    #[test]
    fn locale_detection_maps_supported_languages_and_falls_back_to_english() {
        assert_eq!(Locale::from_primary_lang_id(0x1f), Locale::Tr);
        assert_eq!(Locale::from_primary_lang_id(0x09), Locale::En);
        assert_eq!(Locale::from_primary_lang_id(0x01), Locale::Ar);
        assert_eq!(Locale::from_primary_lang_id(0x29), Locale::Fa);
        assert_eq!(Locale::from_primary_lang_id(0x99), Locale::En);
        assert!(Locale::Ar.is_rtl());
        assert!(Locale::Fa.is_rtl());
        assert!(!Locale::Tr.is_rtl());
        assert!(!Locale::En.is_rtl());
    }

    #[test]
    fn sanitize_pasted_path_strips_quotes_and_control_chars() {
        assert_eq!(
            sanitize_pasted_path("  \"C:\\Users\\Test\\Apps\\Context Actions\"\r\n"),
            r"C:\Users\Test\Apps\Context Actions"
        );
        assert_eq!(sanitize_pasted_path("\r\n\t  "), "");
    }

    #[test]
    fn failed_fresh_install_rollback_cleans_created_artifacts_and_preserves_upgrade_backup() {
        let base = std::env::temp_dir().join(format!("VelliumRollbackTest_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);

        // Fresh install rollback removes new exe, newly copied docs, newly created shortcut, and empty dir.
        let fresh_dir = base.join("fresh_app");
        let shortcut_dir = base.join("shortcuts");
        std::fs::create_dir_all(&fresh_dir).expect("create fresh dir");
        std::fs::create_dir_all(&shortcut_dir).expect("create shortcut dir");
        let fresh_exe = fresh_dir.join(ops::EXE_NAME);
        let fresh_doc = fresh_dir.join("README.md");
        let fresh_lnk = shortcut_dir.join("Context Actions.lnk");
        let fresh_bak = fresh_dir.join("Context Actions.exe.bak");
        std::fs::write(&fresh_exe, b"new-exe").expect("write exe");
        std::fs::write(&fresh_doc, b"readme").expect("write doc");
        std::fs::write(&fresh_lnk, b"lnk").expect("write lnk");
        ops::rollback_failed_install_files(
            &fresh_dir,
            &fresh_exe,
            &fresh_bak,
            true,
            false,
            false,
            &[fresh_doc.clone(), fresh_lnk.clone()],
        );
        assert!(!fresh_exe.exists());
        assert!(!fresh_doc.exists());
        assert!(!fresh_lnk.exists());
        assert!(!fresh_dir.exists());

        // Upgrade rollback restores previous binary from backup and preserves existing dir.
        let up_dir = base.join("upgrade_app");
        std::fs::create_dir_all(&up_dir).expect("create upgrade dir");
        let up_exe = up_dir.join(ops::EXE_NAME);
        let up_bak = up_dir.join("Context Actions.exe.bak");
        let new_lnk = shortcut_dir.join("NewShortcut.lnk");
        std::fs::write(&up_exe, b"new-v2").expect("write new exe");
        std::fs::write(&up_bak, b"old-v1").expect("write backup exe");
        std::fs::write(&new_lnk, b"lnk").expect("write new lnk");
        ops::rollback_failed_install_files(
            &up_dir,
            &up_exe,
            &up_bak,
            true,
            true,
            true,
            std::slice::from_ref(&new_lnk),
        );
        assert_eq!(std::fs::read(&up_exe).expect("read restored"), b"old-v1");
        assert!(!up_bak.exists());
        assert!(!new_lnk.exists());
        assert!(up_dir.exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}

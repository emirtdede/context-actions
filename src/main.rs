#![windows_subsystem = "windows"]

use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    ApplicationModel::{Activation::ActivationKind, AppInstance},
    Win32::{
        Foundation::*,
        Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT},
        System::{Com::*, DataExchange::*, LibraryLoader::*, Memory::*, Ole::*, Threading::*},
        UI::{
            Accessibility::*, Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCWSTR, w},
};

#[windows::core::implement(IUIAutomationEventHandler)]
struct SelectionEvents;

impl IUIAutomationEventHandler_Impl for SelectionEvents_Impl {
    fn HandleAutomationEvent(
        &self,
        _: windows::core::Ref<IUIAutomationElement>,
        _: UIA_EVENT_ID,
    ) -> windows::core::Result<()> {
        // SAFETY: GetForegroundWindow reads the current window identity only.
        enqueue(unsafe { GetForegroundWindow() }, false);
        Ok(())
    }
}

fn enqueue(source: HWND, allow_caret: bool) {
    if menu::ENABLED.load(std::sync::atomic::Ordering::Relaxed)
        && !source.is_invalid()
        && let Some(requests) = REQUESTS.get()
    {
        let _ = requests.try_send(Request::Selection {
            source: source.0 as isize,
            at: Instant::now(),
            allow_caret,
        });
    }
}

mod about;
mod installer;
mod menu;
mod settings;
mod text;
mod toolbar;
mod transform_picker;

use toolbar::{Action, Surface};

const HOTKEY_EXIT: i32 = 1;
const HOTKEY_SHOW: i32 = 2;
const REFRESH: u32 = WM_APP + 1;
const ACTIVATE_EXISTING: u32 = WM_APP + 2;
const MAX_AGE: Duration = Duration::from_millis(650);
const INSTANCE_MUTEX_NAME: PCWSTR = w!("Local\\Vellium.ContextActions.SingleInstance");
const RESTORED_SEQ_VALID: u64 = 1 << 32;
static LAST_RESTORED_CLIPBOARD_SEQ: AtomicU64 = AtomicU64::new(0);

struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Closes the named session mutex handle created by this process.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn acquire_single_instance(name: PCWSTR) -> Option<InstanceGuard> {
    // SAFETY: Creates or opens a session-scoped named mutex for single-instance enforcement.
    unsafe {
        match CreateMutexW(None, false, name) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(handle);
                    return None;
                }
                Some(InstanceGuard(handle))
            }
            Err(err) => {
                // ERROR_ACCESS_DENIED indicates another (e.g. elevated) instance already owns the mutex.
                if err.code() == ERROR_ACCESS_DENIED.to_hresult() {
                    None
                } else {
                    Some(InstanceGuard(HANDLE::default()))
                }
            }
        }
    }
}

fn has_background_arg<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|arg| {
        let s = arg.as_ref();
        s.eq_ignore_ascii_case("--background")
            || s.eq_ignore_ascii_case("/background")
            || s.eq_ignore_ascii_case("--silent")
    })
}

fn started_in_background() -> bool {
    if has_background_arg(std::env::args().skip(1)) {
        return true;
    }
    if menu::is_msix_packaged()
        && let Ok(args) = AppInstance::GetActivatedEventArgs()
        && let Ok(kind) = args.Kind()
        && kind == ActivationKind::StartupTask
    {
        return true;
    }
    false
}

fn signal_existing_instance(background: bool) {
    if background {
        return;
    }
    // SAFETY: Finds only our own existing toolbar window and asks it to foreground Settings.
    unsafe {
        if let Ok(existing) = FindWindowW(w!("ContextActionsNativeToolbar"), None)
            && !existing.is_invalid()
        {
            let mut pid = 0_u32;
            GetWindowThreadProcessId(existing, Some(&mut pid));
            if pid != 0 {
                let _ = AllowSetForegroundWindow(pid);
            }
            let _ = PostMessageW(Some(existing), ACTIVATE_EXISTING, WPARAM(0), LPARAM(0));
        }
    }
}

#[derive(Clone)]
struct Selection {
    source: isize,
    at: Instant,
    anchor: POINT,
    text: Vec<u16>,
    editable: bool,
    protected: bool,
    edit_target: Option<Vec<i32>>,
}

enum Request {
    Selection {
        source: isize,
        at: Instant,
        allow_caret: bool,
    },
    Edit(Action, Selection, Instant),
    Replace(Selection, Vec<u16>, Instant),
}

struct Mailbox {
    latest_selection: Option<(isize, Instant, bool)>,
    commands: VecDeque<Request>,
    closed: bool,
}

struct WorkerQueue {
    inner: Mutex<Mailbox>,
    wake: Condvar,
}

impl WorkerQueue {
    fn new() -> Self {
        Self {
            inner: Mutex::new(Mailbox {
                latest_selection: None,
                commands: VecDeque::with_capacity(8),
                closed: false,
            }),
            wake: Condvar::new(),
        }
    }

    fn try_send(&self, request: Request) -> std::result::Result<(), ()> {
        let Ok(mut state) = self.inner.lock() else {
            return Err(());
        };
        if state.closed {
            return Err(());
        }
        match request {
            Request::Selection {
                source,
                at,
                allow_caret,
            } => {
                // Coalesce noisy selection bursts to the freshest event so the final selection
                // is never dropped, while preserving allow_caret for the same foreground window
                // so a trailing EVENT_OBJECT_TEXTSELECTIONCHANGED never cancels double-click/hotkey.
                let merged_allow = match state.latest_selection {
                    Some((prev_source, _, prev_allow)) if prev_source == source => {
                        prev_allow || allow_caret
                    }
                    _ => allow_caret,
                };
                state.latest_selection = Some((source, at, merged_allow));
            }
            cmd => {
                if state.commands.len() >= 16 {
                    return Err(());
                }
                state.commands.push_back(cmd);
            }
        }
        self.wake.notify_one();
        Ok(())
    }

    fn recv(&self) -> Option<Request> {
        let mut state = self.inner.lock().ok()?;
        loop {
            if let Some(cmd) = state.commands.pop_front() {
                return Some(cmd);
            }
            if let Some((source, at, allow_caret)) = state.latest_selection.take() {
                return Some(Request::Selection {
                    source,
                    at,
                    allow_caret,
                });
            }
            if state.closed {
                return None;
            }
            state = self.wake.wait(state).ok()?;
        }
    }

    fn close(&self) {
        if let Ok(mut state) = self.inner.lock() {
            state.closed = true;
            state.latest_selection = None;
            state.commands.clear();
            self.wake.notify_all();
        }
    }
}

const DEFER_THEME: u32 = 1 << 0;
const DEFER_DISPLAY: u32 = 1 << 1;
const DEFER_REFRESH: u32 = 1 << 2;
const DEFER_DISMISS: u32 = 1 << 3;
const DEFER_TRAY_ICON: u32 = 1 << 4;
const DEFER_SHUTDOWN: u32 = 1 << 5;

#[derive(Default)]
struct DeferredMessages {
    flags: u32,
    tool_menu: Option<usize>,
    panel_choice: Option<(usize, isize)>,
}

static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
static REQUESTS: OnceLock<Arc<WorkerQueue>> = OnceLock::new();
// Outer Option distinguishes "already consumed by an earlier REFRESH" (None)
// from "worker explicitly reported selection cleared" (Some(None)).
static PENDING: Mutex<Option<Option<Selection>>> = Mutex::new(None);
thread_local! {
    static CLICK_START: std::cell::Cell<Option<POINT>> = const { std::cell::Cell::new(None) };
    static LAST_CLICK: std::cell::Cell<Option<Click>> = const { std::cell::Cell::new(None) };
    static ACTIVE: std::cell::RefCell<Surface> = const { std::cell::RefCell::new(Surface::new()) };
    static DEFERRED: std::cell::RefCell<DeferredMessages> =
        std::cell::RefCell::new(DeferredMessages::default());
}

fn defer_flag(flag: u32) {
    DEFERRED.with(|slot| {
        let mut state = slot.borrow_mut();
        if (flag & DEFER_DISMISS) != 0 {
            state.flags &= !DEFER_REFRESH;
        }
        if (flag & DEFER_REFRESH) != 0 {
            state.flags &= !DEFER_DISMISS;
        }
        state.flags |= flag;
    });
}

fn drain_deferred(hwnd: HWND) {
    for _ in 0..8 {
        let pending = DEFERRED.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
        if pending.flags == 0 && pending.tool_menu.is_none() && pending.panel_choice.is_none() {
            return;
        }
        if (pending.flags & DEFER_SHUTDOWN) != 0 {
            ACTIVE.with(|active| {
                if let Ok(mut toolbar) = active.try_borrow_mut() {
                    toolbar.shutdown(hwnd);
                }
            });
            return;
        }
        // SAFETY: Check window liveness before draining deferred UI work.
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            DEFERRED.with(|slot| *slot.borrow_mut() = DeferredMessages::default());
            return;
        }
        if (pending.flags & DEFER_TRAY_ICON) != 0 {
            menu::refresh_tray_icon(hwnd);
        }
        if (pending.flags & DEFER_DISPLAY) != 0 {
            ACTIVE.with(|active| {
                if let Ok(mut toolbar) = active.try_borrow_mut() {
                    toolbar.reset_graphics(hwnd);
                } else {
                    defer_flag(DEFER_DISPLAY);
                }
            });
        } else if (pending.flags & DEFER_THEME) != 0 {
            ACTIVE.with(|active| {
                if let Ok(mut toolbar) = active.try_borrow_mut() {
                    toolbar.update_theme(hwnd);
                } else {
                    defer_flag(DEFER_THEME);
                }
            });
        }
        if (pending.flags & DEFER_REFRESH) != 0 {
            ACTIVE.with(|active| {
                if let Ok(mut toolbar) = active.try_borrow_mut() {
                    if let Some(selected) = PENDING.lock().ok().and_then(|mut slot| slot.take()) {
                        toolbar.refresh(hwnd, selected);
                    }
                } else {
                    defer_flag(DEFER_REFRESH);
                }
            });
        }
        if (pending.flags & DEFER_DISMISS) != 0 {
            ACTIVE.with(|active| {
                if let Ok(mut toolbar) = active.try_borrow_mut() {
                    toolbar.dismiss(hwnd);
                } else {
                    defer_flag(DEFER_DISMISS);
                }
            });
        }
        if let Some(kind) = pending.tool_menu {
            let selected = ACTIVE.with(|active| {
                let Ok(mut toolbar) = active.try_borrow_mut() else {
                    DEFERRED.with(|slot| slot.borrow_mut().tool_menu = Some(kind));
                    return None;
                };
                if toolbar.open_panel(hwnd, kind) {
                    None
                } else {
                    toolbar.take_for_menu(hwnd)
                }
            });
            if let Some(selection) = selected {
                menu::toolbar_menu(hwnd, kind, selection, None);
            }
        }
        if let Some((kind, choice_raw)) = pending.panel_choice {
            let choice = ACTIVE.with(|active| {
                if let Ok(mut toolbar) = active.try_borrow_mut() {
                    Some(toolbar.take_for_menu(hwnd))
                } else {
                    DEFERRED.with(|slot| slot.borrow_mut().panel_choice = Some((kind, choice_raw)));
                    None
                }
            });
            if let Some(Some(selection)) = choice {
                let chosen = (choice_raw != 0).then_some(choice_raw as usize);
                menu::toolbar_menu(hwnd, kind, selection, chosen);
            }
        }
    }
}

// All Win32 calls use handles from the current Windows session. The UI and COM
// worker own their respective resources; only integer window identities cross threads.
fn main() -> windows::core::Result<()> {
    if !menu::is_msix_packaged()
        && let Some((mode, initial_dir)) = installer::parse_cli_mode()
    {
        return installer::run(mode, initial_dir);
    }
    let background = started_in_background();
    let Some(_instance_guard) = acquire_single_instance(INSTANCE_MUTEX_NAME) else {
        signal_existing_instance(background);
        return Ok(());
    };
    menu::load_settings();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("ContextActionsNativeToolbar");
        let definition = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class,
            hIcon: menu::app_icon_large().unwrap_or_default(),
            hIconSm: menu::app_icon_small().unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassExW(&definition) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let popup = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
            class,
            w!("Context Actions"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance),
            None,
        )?;
        // Install OS hooks BEFORE spawning the UIA worker thread so any startup error cleans up
        // every owned handle without leaving a detached COM worker running into ExitProcess.
        let hook = SetWinEventHook(
            EVENT_OBJECT_TEXTSELECTIONCHANGED,
            EVENT_OBJECT_TEXTSELECTIONCHANGED,
            None,
            Some(on_selection),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        if hook.is_invalid() {
            let err = windows::core::Error::from_thread();
            let _ = DestroyWindow(popup);
            return Err(err);
        }
        let mouse_hook = match SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), Some(instance), 0) {
            Ok(h) => h,
            Err(err) => {
                let _ = UnhookWinEvent(hook);
                let _ = DestroyWindow(popup);
                return Err(err);
            }
        };
        let queue = Arc::new(WorkerQueue::new());
        let _ = REQUESTS.set(Arc::clone(&queue));
        let target = popup.0 as isize;
        let worker_handle =
            match std::thread::Builder::new()
                .name("selection".into())
                .spawn(move || {
                    // The worker initializes and uses its own MTA; no COM object crosses threads.
                    resolve_events(target, &queue);
                }) {
                Ok(handle) => handle,
                Err(_) => {
                    let _ = UnhookWindowsHookEx(mouse_hook);
                    let _ = UnhookWinEvent(hook);
                    let _ = DestroyWindow(popup);
                    return Err(windows::core::Error::from_hresult(E_FAIL));
                }
            };
        // Include MOD_SHIFT on both global hotkeys so Ctrl+Alt+Shift+Q and Ctrl+Alt+Shift+Space
        // never collide with AltGr+Q ('@') or AltGr+Space on Turkish-Q, German, and other
        // international keyboard layouts.
        let _ = RegisterHotKey(
            Some(popup),
            HOTKEY_EXIT,
            MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
            u32::from(b'Q'),
        );
        let show_hotkey_ok = RegisterHotKey(
            Some(popup),
            HOTKEY_SHOW,
            MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
            u32::from(VK_SPACE.0),
        )
        .is_ok();
        let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        menu::notify_icon(popup, true);
        if !show_hotkey_ok && !background {
            menu::hotkey_conflict_notice(popup);
        }
        if !background {
            let _ = settings::open(popup);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if settings::dispatch(&mut msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnregisterHotKey(Some(popup), HOTKEY_EXIT);
        let _ = UnregisterHotKey(Some(popup), HOTKEY_SHOW);
        let _ = UnhookWindowsHookEx(mouse_hook);
        let _ = UnhookWinEvent(hook);
        if let Some(queue) = REQUESTS.get() {
            queue.close();
        }
        let _ = worker_handle.join();
    }
    Ok(())
}

extern "system" fn on_selection(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // SAFETY: These read-only window queries run in the WinEvent callback.
    unsafe {
        let foreground = GetForegroundWindow();
        if !hwnd.is_invalid()
            && !foreground.is_invalid()
            && GetAncestor(hwnd, GA_ROOT) == foreground
        {
            enqueue(foreground, false);
        }
    }
}

#[derive(Clone, Copy)]
struct Click {
    source: isize,
    point: POINT,
    timestamp: u32,
}

impl Click {
    fn follows(self, first: Self, max_ms: u32, width: u32, height: u32) -> bool {
        self.source == first.source
            && self.timestamp.wrapping_sub(first.timestamp) <= max_ms
            && self.point.x.abs_diff(first.point.x) <= width
            && self.point.y.abs_diff(first.point.y) <= height
    }
}

extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    // SAFETY: Windows supplies MSLLHOOKSTRUCT for HC_ACTION. The hook only
    // observes real left-button releases and always forwards the message.
    unsafe {
        if code == HC_ACTION as i32
            && [
                WM_LBUTTONDOWN,
                WM_RBUTTONDOWN,
                WM_MBUTTONDOWN,
                WM_XBUTTONDOWN,
            ]
            .contains(&(message.0 as u32))
        {
            let point = (*(data.0 as *const MSLLHOOKSTRUCT)).pt;
            toolbar::dismiss_panel_outside(point);
        }
        if code == HC_ACTION as i32
            && (message.0 == WM_LBUTTONDOWN as usize || message.0 == WM_LBUTTONUP as usize)
        {
            let click = &*(data.0 as *const MSLLHOOKSTRUCT);
            if click.flags & LLMHF_INJECTED == 0 && message.0 == WM_LBUTTONDOWN as usize {
                CLICK_START.with(|start| start.set(Some(click.pt)));
            } else if click.flags & LLMHF_INJECTED == 0
                && CLICK_START.with(|start| {
                    start.take().is_some_and(|point| {
                        point.x.abs_diff(click.pt.x) <= GetSystemMetrics(SM_CXDRAG).max(0) as u32
                            && point.y.abs_diff(click.pt.y)
                                <= GetSystemMetrics(SM_CYDRAG).max(0) as u32
                    })
                })
            {
                let source = GetForegroundWindow();
                let hit = WindowFromPoint(click.pt);
                if !source.is_invalid() && GetAncestor(hit, GA_ROOT) == source {
                    let latest = Click {
                        source: source.0 as isize,
                        point: click.pt,
                        timestamp: click.time,
                    };
                    LAST_CLICK.with(|last| {
                        if last.get().is_some_and(|first| {
                            latest.follows(
                                first,
                                GetDoubleClickTime(),
                                (GetSystemMetrics(SM_CXDOUBLECLK).max(0) / 2) as u32,
                                (GetSystemMetrics(SM_CYDOUBLECLK).max(0) / 2) as u32,
                            )
                        }) {
                            last.set(None);
                            enqueue(source, true);
                        } else {
                            last.set(Some(latest));
                        }
                    });
                } else {
                    LAST_CLICK.with(|last| last.set(None));
                }
            }
        }
        CallNextHookEx(None, code, message, data)
    }
}

unsafe fn resolve_events(target: isize, queue: &WorkerQueue) {
    // SAFETY: COM is initialized and uninitialized on this worker thread.
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
        if let Ok(automation) =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        {
            if let Ok(settings) = automation.cast::<IUIAutomation2>() {
                let _ = settings.SetConnectionTimeout(150);
                let _ = settings.SetTransactionTimeout(200);
            }
            let listener: IUIAutomationEventHandler = SelectionEvents.into();
            let root = automation.GetRootElement().ok();
            let registered = root.as_ref().is_some_and(|root| {
                automation
                    .AddAutomationEventHandler(
                        UIA_Text_TextSelectionChangedEventId,
                        root,
                        TreeScope_Subtree,
                        None,
                        &listener,
                    )
                    .is_ok()
            });
            while let Some(request) = queue.recv() {
                let (source, at, allow_caret) = match request {
                    Request::Selection {
                        source,
                        at,
                        allow_caret,
                    } => (source, at, allow_caret),
                    Request::Edit(action, previous, clicked) => {
                        if (!previous.protected || matches!(action, Action::Paste | Action::Delete))
                            && edit_is_current(&automation, &previous, clicked)
                        {
                            toolbar::send_edit(action, previous.source);
                        }
                        continue;
                    }
                    Request::Replace(previous, replacement, clicked) => {
                        if !previous.protected {
                            replace_selected_text(
                                &automation,
                                &previous,
                                &replacement,
                                clicked,
                                HWND(target as _),
                            );
                        }
                        continue;
                    }
                };
                if at.elapsed() > MAX_AGE || GetForegroundWindow().0 as isize != source {
                    continue;
                }
                let selection = query(&automation, source, at)
                    .ok()
                    .filter(|item| allow_caret || !item.text.is_empty());
                if let Ok(mut slot) = PENDING.lock() {
                    *slot = Some(selection);
                }
                let target_hwnd = HWND(target as _);
                if PostMessageW(Some(target_hwnd), REFRESH, WPARAM(0), LPARAM(0)).is_err()
                    && !IsWindow(Some(target_hwnd)).as_bool()
                {
                    break;
                }
            }
            if registered && let Some(root) = &root {
                let _ = automation.RemoveAutomationEventHandler(
                    UIA_Text_TextSelectionChangedEventId,
                    root,
                    &listener,
                );
            }
        }
        CoUninitialize();
    }
}

enum ClipboardSnapshot {
    Empty,
    Text(Vec<u16>),
    ProtectedOrComplex,
}

impl Drop for ClipboardSnapshot {
    fn drop(&mut self) {
        if let Self::Text(text) = self {
            text.fill(0);
            std::hint::black_box(text);
        }
    }
}

fn should_fallback_copy_after_failed_replace(
    clipboard_checked: bool,
    preserve_existing_clipboard: bool,
    fallback_protected: bool,
) -> bool {
    if clipboard_checked {
        !preserve_existing_clipboard
    } else {
        !fallback_protected
    }
}

fn replace_selected_text(
    automation: &IUIAutomation,
    previous: &Selection,
    replacement: &[u16],
    clicked: Instant,
    hwnd: HWND,
) {
    let mut copied = false;
    let mut preserve_existing_clipboard = false;
    let mut clipboard_checked = false;
    if edit_is_current(automation, previous, clicked) {
        if is_browser_window(previous.source) {
            // Inspect clipboard atomically before mutating it: never clobber rich/non-text items
            // (HTML, RTF, Excel, images, files), oversized payloads, transiently locked clipboards,
            // or password-manager entries carrying monitor/history-exclusion formats.
            let snapshot = unsafe { snapshot_clipboard(hwnd) };
            clipboard_checked = true;
            match &snapshot {
                ClipboardSnapshot::ProtectedOrComplex => {
                    if toolbar::send_replacement(replacement, previous.source) {
                        return;
                    }
                    preserve_existing_clipboard = true;
                }
                ClipboardSnapshot::Empty | ClipboardSnapshot::Text(_) => {
                    let prior = match &snapshot {
                        ClipboardSnapshot::Text(prev_text) => Some(prev_text.as_slice()),
                        _ => None,
                    };
                    let write = unsafe { copy_with_privacy(hwnd, replacement, true) };
                    if write.copied {
                        if toolbar::send_edit(Action::Paste, previous.source) {
                            if let Some(seq_after) = write.restore_seq {
                                std::thread::sleep(Duration::from_millis(160));
                                unsafe {
                                    restore_clipboard_if_unchanged(hwnd, seq_after, prior);
                                }
                            }
                            return;
                        }
                        // Paste dispatch failed: replace the temporary privacy-tagged entry with a
                        // clean user-visible copy (or restore prior clipboard if clean copy fails)
                        // so ExcludeClipboardContentFromMonitorProcessing is never left behind.
                        copied = unsafe { copy(hwnd, replacement) };
                        if !copied && let Some(seq_after) = write.restore_seq {
                            unsafe {
                                restore_clipboard_if_unchanged(hwnd, seq_after, prior);
                            }
                        }
                        unsafe {
                            let _ = PostMessageW(
                                Some(hwnd),
                                menu::REPLACE_FEEDBACK,
                                WPARAM(usize::from(copied)),
                                LPARAM(0),
                            );
                        }
                        return;
                    }
                }
            }
        } else if toolbar::send_replacement(replacement, previous.source) {
            return;
        }
    }
    // SAFETY: Failed direct insertion falls back to copying the user-requested result unless
    // doing so would destroy non-text or password-manager clipboard content.
    unsafe {
        let fallback_protected = !clipboard_checked && clipboard_is_protected_or_complex(hwnd);
        if should_fallback_copy_after_failed_replace(
            clipboard_checked,
            preserve_existing_clipboard,
            fallback_protected,
        ) {
            copied |= !copied && copy(hwnd, replacement);
        }
        let _ = PostMessageW(
            Some(hwnd),
            menu::REPLACE_FEEDBACK,
            WPARAM(usize::from(copied)),
            LPARAM(0),
        );
    }
}

fn is_browser_window(source: isize) -> bool {
    let mut class = [0_u16; 64];
    // SAFETY: Read only the top-level HWND class into a fixed buffer.
    let len = unsafe { GetClassNameW(HWND(source as _), &mut class) };
    len > 0
        && matches!(
            String::from_utf16_lossy(&class[..len as usize]).as_str(),
            "Chrome_WidgetWin_1" | "MozillaWindowClass"
        )
}

fn edit_is_current(automation: &IUIAutomation, previous: &Selection, clicked: Instant) -> bool {
    // SAFETY: This runs on the initialized UI Automation worker.
    clicked.elapsed() <= MAX_AGE
        && unsafe { GetForegroundWindow().0 as isize } == previous.source
        && unsafe { query(automation, previous.source, Instant::now()) }.is_ok_and(|current| {
            current.editable
                && current.protected == previous.protected
                && current.text == previous.text
                && (current.text.is_empty()
                    || (current.anchor.x.abs_diff(previous.anchor.x) <= 2
                        && current.anchor.y.abs_diff(previous.anchor.y) <= 2))
                && previous.edit_target.is_some()
                && current.edit_target == previous.edit_target
                && clicked.elapsed() <= MAX_AGE
        })
}

unsafe fn query(
    automation: &IUIAutomation,
    source: isize,
    at: Instant,
) -> windows::core::Result<Selection> {
    // SAFETY: All interfaces are obtained and used in the initialized worker apartment.
    unsafe {
        let reject = || windows::core::Error::from_hresult(E_FAIL);
        let element = automation.GetFocusedElement()?;
        let mut foreground_pid = 0;
        GetWindowThreadProcessId(HWND(source as _), Some(&mut foreground_pid));
        if foreground_pid == 0 || element.CurrentProcessId()? as u32 != foreground_pid {
            return Err(reject());
        }
        if element.CurrentIsPassword()?.as_bool() {
            return protected_selection(&element, source, at);
        }
        let pattern = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)?;
        let selected = pattern.GetSelection()?;
        if selected.Length()? != 1 {
            return Err(reject());
        }
        let range = selected.GetElement(0)?;
        // Verify the enclosing element too, before reading any text.
        if range.GetEnclosingElement()?.CurrentIsPassword()?.as_bool() {
            return protected_selection(&element, source, at);
        }
        let text = range.GetText(16385)?;
        if text.len() > 16384
            || text.contains(&0)
            || (!text.is_empty() && text.to_string().trim().is_empty())
        {
            return Err(reject());
        }
        let editable = element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|value| value.CurrentIsReadOnly())
            .is_ok_and(|readonly| !readonly.as_bool())
            || range
                .GetAttributeValue(UIA_IsReadOnlyAttributeId)
                .is_ok_and(|value| toolbar::attribute_allows_editing(&value));
        let edit_target = editable.then(|| runtime_id(&element)).flatten();
        let anchor = if text.is_empty() {
            if edit_target.is_none() {
                return Err(reject());
            }
            caret_anchor(&element, &range)?
        } else {
            range_anchor(&range)?
        };
        Ok(Selection {
            source,
            at,
            anchor,
            text: text.to_vec(),
            editable: edit_target.is_some(),
            protected: false,
            edit_target,
        })
    }
}

fn protected_selection(
    element: &IUIAutomationElement,
    source: isize,
    at: Instant,
) -> windows::core::Result<Selection> {
    // SAFETY: The password field is inspected only for control metadata and bounds.
    unsafe {
        if !element.CurrentIsEnabled()?.as_bool()
            || !element.CurrentHasKeyboardFocus()?.as_bool()
            || element.CurrentControlType()? != UIA_EditControlTypeId
            || element
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .and_then(|pattern| pattern.CurrentIsReadOnly())
                .is_ok_and(|value| value.as_bool())
        {
            return Err(windows::core::Error::from_hresult(E_FAIL));
        }
        let edit_target =
            runtime_id(element).ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))?;
        Ok(Selection {
            source,
            at,
            anchor: field_anchor(element)?,
            text: Vec::new(),
            editable: true,
            protected: true,
            edit_target: Some(edit_target),
        })
    }
}

fn field_anchor(element: &IUIAutomationElement) -> windows::core::Result<POINT> {
    // SAFETY: Read only the element's bounds, never its value.
    let bounds = unsafe { element.CurrentBoundingRectangle()? };
    if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
        return Err(windows::core::Error::from_hresult(E_FAIL));
    }
    Ok(POINT {
        x: ((i64::from(bounds.left) + i64::from(bounds.right)) / 2) as i32,
        y: bounds.top,
    })
}

fn caret_anchor(
    element: &IUIAutomationElement,
    range: &IUIAutomationTextRange,
) -> windows::core::Result<POINT> {
    // SAFETY: UIA objects are confined to the initialized selection worker.
    unsafe {
        if let Ok(anchor) = range_anchor(range) {
            return Ok(anchor);
        }
        let mut active = windows::core::BOOL(0);
        if let Ok(pattern) =
            element.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
            && let Ok(caret) = pattern.GetCaretRange(&mut active)
            && active.as_bool()
            && let Ok(anchor) = range_anchor(&caret)
        {
            return Ok(anchor);
        }
        field_anchor(element)
    }
}

fn runtime_id(element: &IUIAutomationElement) -> Option<Vec<i32>> {
    // SAFETY: UIA returns an owned SAFEARRAY of 32-bit integers. Bound the ID
    // before copying and destroy the array on all successful allocation paths.
    unsafe {
        let array = element.GetRuntimeId().ok()?;
        if array.is_null() {
            return None;
        }
        let read = || {
            if SafeArrayGetDim(array) != 1
                || SafeArrayGetElemsize(array) as usize != size_of::<i32>()
            {
                return None;
            }
            let low = SafeArrayGetLBound(array, 1).ok()?;
            let high = SafeArrayGetUBound(array, 1).ok()?;
            let length = i64::from(high) - i64::from(low) + 1;
            if !(1..=64).contains(&length) {
                return None;
            }
            (low..=high)
                .map(|index| {
                    let mut part = 0_i32;
                    SafeArrayGetElement(array, &index, (&mut part as *mut i32).cast()).ok()?;
                    Some(part)
                })
                .collect()
        };
        let result = read();
        let _ = SafeArrayDestroy(array);
        result
    }
}

fn range_anchor(range: &IUIAutomationTextRange) -> windows::core::Result<POINT> {
    // SAFETY: UIA transfers ownership of a one-dimensional SAFEARRAY of doubles.
    // Each visible segment supplies x, y, width, height in screen pixels.
    unsafe {
        let bounds = range.GetBoundingRectangles()?;
        if bounds.is_null() {
            return Err(windows::core::Error::from_hresult(E_FAIL));
        }
        let result = (|| {
            if SafeArrayGetDim(bounds) != 1
                || SafeArrayGetElemsize(bounds) as usize != size_of::<f64>()
            {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            let low = SafeArrayGetLBound(bounds, 1)?;
            let high = SafeArrayGetUBound(bounds, 1)?;
            if i64::from(high) - i64::from(low) < 3 {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            let mut values = [0.0_f64; 4];
            for (index, value) in (low..=low + 3).zip(&mut values) {
                SafeArrayGetElement(bounds, &index, (value as *mut f64).cast())?;
            }
            let [left, top, width, height] = values;
            if !values.iter().all(|value| value.is_finite()) || width < 0.0 || height <= 0.0 {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            Ok(POINT {
                x: (left + width / 2.0) as i32,
                y: top as i32,
            })
        })();
        let _ = SafeArrayDestroy(bounds);
        result
    }
}

extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: The window procedure handles only messages for the window we created.
    unsafe {
        match message {
            WM_NCHITTEST => {
                if let Some(hit) = ACTIVE.with(|active| {
                    active
                        .try_borrow()
                        .ok()
                        .and_then(|toolbar| toolbar.nchit(hwnd, lp))
                }) {
                    return hit;
                }
                DefWindowProcW(hwnd, message, wp, lp)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_HOTKEY if wp.0 == HOTKEY_SHOW as usize => {
                enqueue(GetForegroundWindow(), true);
                LRESULT(0)
            }
            WM_HOTKEY if wp.0 == HOTKEY_EXIT as usize => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION if wp.0 != 0 => {
                DEFERRED.with(|slot| *slot.borrow_mut() = DeferredMessages::default());
                about::close();
                settings::close();
                ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        toolbar.shutdown(hwnd);
                    } else {
                        defer_flag(DEFER_SHUTDOWN);
                    }
                });
                menu::notify_icon(hwnd, false);
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                DEFERRED.with(|slot| *slot.borrow_mut() = DeferredMessages::default());
                if let Some(queue) = REQUESTS.get() {
                    queue.close();
                }
                about::close();
                settings::close();
                ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        toolbar.shutdown(hwnd);
                    } else {
                        defer_flag(DEFER_SHUTDOWN);
                    }
                });
                menu::notify_icon(hwnd, false);
                menu::release_icon();
                PostQuitMessage(0);
                LRESULT(0)
            }
            ACTIVATE_EXISTING => {
                let _ = settings::open(hwnd);
                let ran = ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        toolbar.update_theme(hwnd);
                        true
                    } else {
                        defer_flag(DEFER_THEME);
                        false
                    }
                });
                if ran {
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            registered
                if TASKBAR_CREATED
                    .get()
                    .is_some_and(|id| *id != 0 && *id == registered) =>
            {
                menu::notify_icon(hwnd, true);
                LRESULT(0)
            }
            menu::TRAY_EVENT if matches!(lp.0 as u32, WM_LBUTTONUP | WM_LBUTTONDBLCLK) => {
                let _ = settings::open(hwnd);
                let ran = ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        toolbar.update_theme(hwnd);
                        true
                    } else {
                        defer_flag(DEFER_THEME);
                        false
                    }
                });
                if ran {
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            menu::TRAY_EVENT if matches!(lp.0 as u32, WM_RBUTTONUP | WM_CONTEXTMENU) => {
                menu::show_tray_menu(hwnd);
                if !menu::is_enabled() {
                    let ran = ACTIVE.with(|active| {
                        if let Ok(mut toolbar) = active.try_borrow_mut() {
                            toolbar.dismiss(hwnd);
                            true
                        } else {
                            defer_flag(DEFER_DISMISS);
                            false
                        }
                    });
                    if ran {
                        drain_deferred(hwnd);
                    }
                }
                LRESULT(0)
            }
            menu::REPLACE_FEEDBACK => {
                menu::replacement_feedback(hwnd, wp.0 != 0);
                LRESULT(0)
            }
            toolbar::PANEL_DISMISS => {
                let ran = ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        toolbar.dismiss(hwnd);
                        true
                    } else {
                        defer_flag(DEFER_DISMISS);
                        false
                    }
                });
                if ran {
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            toolbar::PANEL_CHOICE => {
                let choice = ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        Some(toolbar.take_for_menu(hwnd))
                    } else {
                        DEFERRED.with(|slot| slot.borrow_mut().panel_choice = Some((wp.0, lp.0)));
                        None
                    }
                });
                if let Some(inner) = choice {
                    if let Some(selection) = inner {
                        let chosen = (lp.0 != 0).then_some(lp.0 as usize);
                        menu::toolbar_menu(hwnd, wp.0, selection, chosen);
                    }
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            menu::TOOL_MENU => {
                let (ran, selected) = ACTIVE.with(|active| {
                    let Ok(mut toolbar) = active.try_borrow_mut() else {
                        DEFERRED.with(|slot| slot.borrow_mut().tool_menu = Some(wp.0));
                        return (false, None);
                    };
                    if toolbar.open_panel(hwnd, wp.0) {
                        (true, None)
                    } else {
                        (true, toolbar.take_for_menu(hwnd))
                    }
                });
                if let Some(selection) = selected {
                    menu::toolbar_menu(hwnd, wp.0, selection, None);
                }
                if ran {
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            REFRESH => {
                let ran = ACTIVE.with(|active| {
                    let Ok(mut toolbar) = active.try_borrow_mut() else {
                        defer_flag(DEFER_REFRESH);
                        return false;
                    };
                    if let Some(selected) = PENDING.lock().ok().and_then(|mut slot| slot.take()) {
                        toolbar.refresh(hwnd, selected);
                    }
                    true
                });
                if ran {
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                let ran = ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        toolbar.tick(hwnd);
                        true
                    } else {
                        false
                    }
                });
                if ran {
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let ran = ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        toolbar.pointer(hwnd, message, lp);
                        true
                    } else {
                        false
                    }
                });
                if ran {
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let painted = ACTIVE.with(|active| {
                    if let Ok(surface) = active.try_borrow() {
                        surface.paint(hwnd);
                        true
                    } else {
                        false
                    }
                });
                if !painted {
                    // Always validate the update region on re-entrant WM_PAINT so Windows never
                    // spins infinitely re-delivering WM_PAINT.
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    let _ = EndPaint(hwnd, &ps);
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_DISPLAYCHANGE => {
                let ran = ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        toolbar.reset_graphics(hwnd);
                        true
                    } else {
                        defer_flag(DEFER_DISPLAY);
                        false
                    }
                });
                if ran {
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
                let ran = ACTIVE.with(|active| {
                    if let Ok(mut toolbar) = active.try_borrow_mut() {
                        toolbar.update_theme(hwnd);
                        true
                    } else {
                        defer_flag(DEFER_TRAY_ICON | DEFER_THEME);
                        false
                    }
                });
                if ran {
                    // Invoke Shell_NotifyIconW outside ACTIVE borrow so sent messages cannot re-enter ACTIVE.
                    menu::refresh_tray_icon(hwnd);
                    drain_deferred(hwnd);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wp, lp),
        }
    }
}

fn clipboard_formats_are_plain_text(
    formats: &[u32],
    is_own_restored: bool,
    hist_fmt: u32,
    cloud_fmt: u32,
) -> bool {
    const CF_TEXT: u32 = 1;
    const CF_OEMTEXT: u32 = 7;
    const CF_UNICODETEXT: u32 = 13;
    const CF_LOCALE: u32 = 16;
    let mut has_unicode = false;
    for &fmt in formats {
        if fmt == CF_UNICODETEXT {
            has_unicode = true;
        } else if matches!(fmt, CF_TEXT | CF_OEMTEXT | CF_LOCALE)
            || (is_own_restored
                && ((hist_fmt != 0 && fmt == hist_fmt) || (cloud_fmt != 0 && fmt == cloud_fmt)))
        {
            continue;
        } else {
            return false;
        }
    }
    has_unicode
}

enum OpenClipboardClass {
    Empty,
    PlainText(HGLOBAL, usize),
    ProtectedOrComplex,
}

unsafe fn classify_open_clipboard() -> OpenClipboardClass {
    // SAFETY: Caller holds OpenClipboard and will release it with CloseClipboard.
    unsafe {
        if CountClipboardFormats() == 0 {
            return OpenClipboardClass::Empty;
        }
        let cur_seq = GetClipboardSequenceNumber();
        let is_own_restored = LAST_RESTORED_CLIPBOARD_SEQ.load(Ordering::Relaxed)
            == (u64::from(cur_seq) | RESTORED_SEQ_VALID);
        let hist_fmt = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        let cloud_fmt = RegisterClipboardFormatW(w!("CanUploadToCloudClipboard"));
        let mut formats = Vec::with_capacity(8);
        let mut fmt = 0_u32;
        loop {
            fmt = EnumClipboardFormats(fmt);
            if fmt == 0 {
                break;
            }
            if formats.len() >= 128 {
                return OpenClipboardClass::ProtectedOrComplex;
            }
            formats.push(fmt);
        }
        if !clipboard_formats_are_plain_text(&formats, is_own_restored, hist_fmt, cloud_fmt) {
            return OpenClipboardClass::ProtectedOrComplex;
        }
        let Ok(handle) = GetClipboardData(13) else {
            return OpenClipboardClass::ProtectedOrComplex;
        };
        let mem = HGLOBAL(handle.0);
        let total_units = GlobalSize(mem) / size_of::<u16>();
        if total_units == 0 || total_units > 2_097_152 {
            return OpenClipboardClass::ProtectedOrComplex;
        }
        OpenClipboardClass::PlainText(mem, total_units)
    }
}

unsafe fn clipboard_is_protected_or_complex(hwnd: HWND) -> bool {
    // SAFETY: Inspects clipboard formats under one OpenClipboard lock without copying payload bytes.
    unsafe {
        let owner = IsWindow(Some(hwnd)).as_bool().then_some(hwnd);
        if OpenClipboard(owner).is_err() {
            return true;
        }
        let protected = matches!(
            classify_open_clipboard(),
            OpenClipboardClass::ProtectedOrComplex
        );
        let _ = CloseClipboard();
        protected
    }
}

unsafe fn snapshot_clipboard(hwnd: HWND) -> ClipboardSnapshot {
    // SAFETY: Acquires the clipboard lock once and enumerates every present format so rich/Office/
    // HTML/RTF/image/file payloads and password-manager entries (ExcludeClipboardContentFromMonitorProcessing,
    // Clipboard Viewer Ignore, CanIncludeInClipboardHistory) are never read or overwritten.
    unsafe {
        let owner = IsWindow(Some(hwnd)).as_bool().then_some(hwnd);
        if OpenClipboard(owner).is_err() {
            return ClipboardSnapshot::ProtectedOrComplex;
        }
        let result = match classify_open_clipboard() {
            OpenClipboardClass::Empty => ClipboardSnapshot::Empty,
            OpenClipboardClass::ProtectedOrComplex => ClipboardSnapshot::ProtectedOrComplex,
            OpenClipboardClass::PlainText(mem, total_units) => {
                let ptr = GlobalLock(mem).cast::<u16>();
                if ptr.is_null() {
                    ClipboardSnapshot::ProtectedOrComplex
                } else {
                    let slice = std::slice::from_raw_parts(ptr, total_units);
                    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                    let mut owned = slice[..len].to_vec();
                    let _ = GlobalUnlock(mem);
                    if owned
                        .last()
                        .is_some_and(|&u| (0xD800..=0xDBFF).contains(&u))
                    {
                        owned.pop();
                    }
                    ClipboardSnapshot::Text(owned)
                }
            }
        };
        let _ = CloseClipboard();
        result
    }
}

unsafe fn read_clipboard_text(hwnd: HWND) -> Option<Vec<u16>> {
    // SAFETY: Reads CF_UNICODETEXT into an owned Vec<u16> while the clipboard lock is held.
    // Returns None if the clipboard payload exceeds 2M UTF-16 units (~4 MB) rather than truncating.
    unsafe {
        let owner = IsWindow(Some(hwnd)).as_bool().then_some(hwnd);
        if IsClipboardFormatAvailable(13).is_err() || OpenClipboard(owner).is_err() {
            return None;
        }
        let result = (|| -> Option<Vec<u16>> {
            let handle = GetClipboardData(13).ok()?;
            let mem = HGLOBAL(handle.0);
            let total_units = GlobalSize(mem) / size_of::<u16>();
            if total_units == 0 || total_units > 2_097_152 {
                return None;
            }
            let ptr = GlobalLock(mem).cast::<u16>();
            if ptr.is_null() {
                return None;
            }
            let slice = std::slice::from_raw_parts(ptr, total_units);
            let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
            let mut owned = slice[..len].to_vec();
            let _ = GlobalUnlock(mem);
            // Never split a trailing UTF-16 high surrogate.
            if owned
                .last()
                .is_some_and(|&u| (0xD800..=0xDBFF).contains(&u))
            {
                owned.pop();
            }
            Some(owned)
        })();
        let _ = CloseClipboard();
        result
    }
}

unsafe fn set_clipboard_dword(format_name: PCWSTR, value: u32) {
    // SAFETY: Registers a standard Windows clipboard metadata format and transfers an owned DWORD block.
    unsafe {
        let fmt = RegisterClipboardFormatW(format_name);
        if fmt == 0 {
            return;
        }
        let Ok(block) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size_of::<u32>()) else {
            return;
        };
        let ptr = GlobalLock(block).cast::<u32>();
        if ptr.is_null() {
            let _ = GlobalFree(Some(block));
            return;
        }
        *ptr = value;
        let _ = GlobalUnlock(block);
        if SetClipboardData(fmt, Some(HANDLE(block.0))).is_err() {
            let _ = GlobalFree(Some(block));
        }
    }
}

unsafe fn with_clipboard_owner<R>(hwnd: HWND, f: impl FnOnce(HWND) -> R) -> Option<R> {
    // SAFETY: EmptyClipboard + SetClipboardData require a live owner HWND; if the main popup
    // was destroyed during shutdown, create a short-lived message-only STATIC window on this thread.
    unsafe {
        if IsWindow(Some(hwnd)).as_bool() {
            return Some(f(hwnd));
        }
        let temp = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
        .ok()?;
        let out = f(temp);
        let _ = DestroyWindow(temp);
        Some(out)
    }
}

struct ClipboardWrite {
    copied: bool,
    restore_seq: Option<u32>,
}

unsafe fn restore_clipboard_if_unchanged(hwnd: HWND, expected_seq: u32, prior: Option<&[u16]>) {
    // SAFETY: Checks GetClipboardSequenceNumber strictly while holding OpenClipboard so concurrent
    // copies from another process can never be overwritten (eliminates TOCTOU race).
    unsafe {
        let block = if let Some(text) = prior {
            let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, (text.len() + 1) * 2) else {
                return;
            };
            let output = GlobalLock(mem).cast::<u16>();
            if output.is_null() {
                let _ = GlobalFree(Some(mem));
                return;
            }
            std::ptr::copy_nonoverlapping(text.as_ptr(), output, text.len());
            let _ = GlobalUnlock(mem);
            Some(mem)
        } else {
            None
        };
        let transferred = with_clipboard_owner(hwnd, |owner| {
            let mut moved = false;
            let mut emptied_only = false;
            if OpenClipboard(Some(owner)).is_ok() {
                if GetClipboardSequenceNumber() == expected_seq && EmptyClipboard().is_ok() {
                    match block {
                        Some(mem) => {
                            moved = SetClipboardData(13, Some(HANDLE(mem.0))).is_ok();
                            if moved {
                                // Keep normal clipboard monitors working (never attach
                                // ExcludeClipboardContentFromMonitorProcessing on restore), while
                                // avoiding duplicate Windows Clipboard History/Cloud entries.
                                set_clipboard_dword(w!("CanIncludeInClipboardHistory"), 0);
                                set_clipboard_dword(w!("CanUploadToCloudClipboard"), 0);
                            }
                        }
                        None => {
                            emptied_only = true;
                        }
                    }
                }
                let _ = CloseClipboard();
            }
            // Capture LAST_RESTORED_CLIPBOARD_SEQ strictly AFTER CloseClipboard() because Windows
            // synthesizes CF_LOCALE / CF_TEXT / CF_OEMTEXT inside NtUserCloseClipboard and
            // increments GetClipboardSequenceNumber() for each synthesized format.
            if moved {
                if GetClipboardOwner().is_ok_and(|cur| cur == owner) {
                    LAST_RESTORED_CLIPBOARD_SEQ.store(
                        u64::from(GetClipboardSequenceNumber()) | RESTORED_SEQ_VALID,
                        Ordering::Relaxed,
                    );
                } else {
                    LAST_RESTORED_CLIPBOARD_SEQ.store(0, Ordering::Relaxed);
                }
            } else if emptied_only {
                LAST_RESTORED_CLIPBOARD_SEQ.store(0, Ordering::Relaxed);
            }
            moved
        })
        .unwrap_or(false);
        if let Some(mem) = block
            && !transferred
        {
            let _ = GlobalFree(Some(mem));
        }
    }
}

unsafe fn copy_with_privacy(
    hwnd: HWND,
    text: &[u16],
    exclude_from_history: bool,
) -> ClipboardWrite {
    // SAFETY: The allocated block has room for the UTF-16 text and terminator.
    // Successful SetClipboardData transfers ownership to Windows (so `block` is only freed
    // when `!result.copied`). GetClipboardSequenceNumber() is read strictly AFTER CloseClipboard()
    // so Windows's synthesized CF_LOCALE / CF_TEXT / CF_OEMTEXT increments are included, guarded
    // by GetClipboardOwner() == owner while `owner` is still live.
    unsafe {
        let Ok(block) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, (text.len() + 1) * 2) else {
            return ClipboardWrite {
                copied: false,
                restore_seq: None,
            };
        };
        let output = GlobalLock(block).cast::<u16>();
        if output.is_null() {
            let _ = GlobalFree(Some(block));
            return ClipboardWrite {
                copied: false,
                restore_seq: None,
            };
        }
        std::ptr::copy_nonoverlapping(text.as_ptr(), output, text.len());
        let _ = GlobalUnlock(block);
        let result = with_clipboard_owner(hwnd, |owner| {
            let mut copied = false;
            if OpenClipboard(Some(owner)).is_ok() {
                copied =
                    EmptyClipboard().is_ok() && SetClipboardData(13, Some(HANDLE(block.0))).is_ok();
                if copied && exclude_from_history {
                    set_clipboard_dword(w!("ExcludeClipboardContentFromMonitorProcessing"), 0);
                    set_clipboard_dword(w!("CanIncludeInClipboardHistory"), 0);
                    set_clipboard_dword(w!("CanUploadToCloudClipboard"), 0);
                }
                let _ = CloseClipboard();
            }
            if !copied {
                return ClipboardWrite {
                    copied: false,
                    restore_seq: None,
                };
            }
            if !exclude_from_history {
                LAST_RESTORED_CLIPBOARD_SEQ.store(0, Ordering::Relaxed);
            }
            let restore_seq = GetClipboardOwner()
                .ok()
                .filter(|&cur| cur == owner)
                .map(|_| GetClipboardSequenceNumber());
            ClipboardWrite {
                copied: true,
                restore_seq,
            }
        })
        .unwrap_or(ClipboardWrite {
            copied: false,
            restore_seq: None,
        });
        if !result.copied {
            let _ = GlobalFree(Some(block));
        }
        result
    }
}

unsafe fn copy(hwnd: HWND, text: &[u16]) -> bool {
    // SAFETY: Explicit user Copy action writes Unicode text to the clipboard normally.
    unsafe { copy_with_privacy(hwnd, text, false).copied }
}

#[cfg(test)]
mod click_tests {
    use super::*;

    #[test]
    fn a_double_click_requires_the_same_window_time_and_location() {
        let first = Click {
            source: 1,
            point: POINT { x: 100, y: 100 },
            timestamp: 200,
        };
        let second = Click {
            timestamp: 500,
            ..first
        };
        assert!(second.follows(first, 500, 2, 2));
        assert!(
            !Click {
                source: 2,
                ..second
            }
            .follows(first, 500, 2, 2)
        );
        assert!(
            !Click {
                timestamp: 701,
                ..second
            }
            .follows(first, 500, 2, 2)
        );
        assert!(
            !Click {
                point: POINT { x: 103, y: 100 },
                ..second
            }
            .follows(first, 500, 2, 2)
        );
    }

    #[test]
    fn single_instance_mutex_blocks_duplicate_acquisition_until_dropped() {
        let name = w!("Local\\Vellium.ContextActions.UnitTest.SingleInstance");
        let first = acquire_single_instance(name);
        assert!(first.is_some());
        assert!(acquire_single_instance(name).is_none());
        drop(first);
        assert!(acquire_single_instance(name).is_some());
    }

    #[test]
    fn background_arg_parser_detects_silent_startup_flags() {
        assert!(has_background_arg(["--background"]));
        assert!(has_background_arg(["/Background"]));
        assert!(has_background_arg(["--silent"]));
        assert!(!has_background_arg(["--setup"]));
        assert!(!has_background_arg(std::iter::empty::<&str>()));
    }

    #[test]
    fn worker_queue_coalesces_selection_bursts_and_prioritizes_commands() {
        let queue = WorkerQueue::new();
        let now = Instant::now();
        for source in 1..=20 {
            assert!(
                queue
                    .try_send(Request::Selection {
                        source,
                        at: now,
                        allow_caret: false,
                    })
                    .is_ok()
            );
        }
        let sel = Selection {
            source: 99,
            at: now,
            anchor: POINT { x: 10, y: 20 },
            text: vec![b'a' as u16],
            editable: true,
            protected: false,
            edit_target: Some(vec![1]),
        };
        assert!(queue.try_send(Request::Edit(Action::Cut, sel, now)).is_ok());

        // Edit command must dequeue ahead of coalesced selection burst.
        assert!(matches!(
            queue.recv(),
            Some(Request::Edit(Action::Cut, _, _))
        ));
        // Only the freshest selection (source == 20) survives coalescing.
        assert!(matches!(
            queue.recv(),
            Some(Request::Selection { source: 20, .. })
        ));
        queue.close();
        assert!(queue.recv().is_none());
    }

    #[test]
    fn worker_queue_preserves_allow_caret_when_coalescing_same_source() {
        let queue = WorkerQueue::new();
        let now = Instant::now();
        assert!(
            queue
                .try_send(Request::Selection {
                    source: 42,
                    at: now,
                    allow_caret: true,
                })
                .is_ok()
        );
        assert!(
            queue
                .try_send(Request::Selection {
                    source: 42,
                    at: now,
                    allow_caret: false,
                })
                .is_ok()
        );
        assert!(matches!(
            queue.recv(),
            Some(Request::Selection {
                source: 42,
                allow_caret: true,
                ..
            })
        ));
        // Switching foreground window resets allow_caret.
        assert!(
            queue
                .try_send(Request::Selection {
                    source: 42,
                    at: now,
                    allow_caret: true,
                })
                .is_ok()
        );
        assert!(
            queue
                .try_send(Request::Selection {
                    source: 99,
                    at: now,
                    allow_caret: false,
                })
                .is_ok()
        );
        assert!(matches!(
            queue.recv(),
            Some(Request::Selection {
                source: 99,
                allow_caret: false,
                ..
            })
        ));
    }

    #[test]
    fn clipboard_classifier_allows_plain_and_own_restore_but_protects_rich_and_secrets() {
        const HIST: u32 = 0xC101;
        const CLOUD: u32 = 0xC102;
        const EXCLUDE: u32 = 0xC103;
        const KEEPASS_IGNORE: u32 = 0xC104;
        const HTML_FMT: u32 = 0xC105;
        const RTF_FMT: u32 = 0xC106;

        // Standard plain text + synthesized Win32 text formats
        assert!(clipboard_formats_are_plain_text(&[13], false, HIST, CLOUD));
        assert!(clipboard_formats_are_plain_text(
            &[13, 1, 7, 16],
            false,
            HIST,
            CLOUD
        ));
        // Own restored plain text with history/cloud suppression tags stays transformable
        assert!(clipboard_formats_are_plain_text(
            &[13, 1, 7, 16, HIST, CLOUD],
            true,
            HIST,
            CLOUD
        ));
        // External password manager using CanIncludeInClipboardHistory must NOT be clobbered
        assert!(!clipboard_formats_are_plain_text(
            &[13, HIST],
            false,
            HIST,
            CLOUD
        ));
        // Monitor exclusion or KeePass Clipboard Viewer Ignore must be protected even if own flag
        assert!(!clipboard_formats_are_plain_text(
            &[13, EXCLUDE],
            true,
            HIST,
            CLOUD
        ));
        assert!(!clipboard_formats_are_plain_text(
            &[13, KEEPASS_IGNORE],
            false,
            HIST,
            CLOUD
        ));
        // Rich formats (HTML, RTF, Excel/images/files) coexisting with CF_UNICODETEXT are protected
        assert!(!clipboard_formats_are_plain_text(
            &[13, HTML_FMT],
            false,
            HIST,
            CLOUD
        ));
        assert!(!clipboard_formats_are_plain_text(
            &[13, RTF_FMT, 1, 16],
            false,
            HIST,
            CLOUD
        ));
        assert!(!clipboard_formats_are_plain_text(
            &[13, 15],
            false,
            HIST,
            CLOUD
        )); // CF_HDROP
        // Missing CF_UNICODETEXT
        assert!(!clipboard_formats_are_plain_text(&[], false, HIST, CLOUD));
        assert!(!clipboard_formats_are_plain_text(&[2], false, HIST, CLOUD)); // CF_BITMAP
    }

    #[test]
    fn fallback_copy_preserves_protected_clipboard_across_browser_and_non_browser_paths() {
        // Browser path already checked clipboard: preserve when protected, copy when plain/empty.
        assert!(!should_fallback_copy_after_failed_replace(
            true, true, false
        ));
        assert!(should_fallback_copy_after_failed_replace(true, false, true));
        // Non-browser or stale-edit path: inspect clipboard symmetrically before fallback copy.
        assert!(!should_fallback_copy_after_failed_replace(
            false, false, true
        ));
        assert!(should_fallback_copy_after_failed_replace(
            false, false, false
        ));
    }
}

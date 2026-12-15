#![windows_subsystem = "windows"]

use std::{
    sync::{
        Mutex, OnceLock,
        mpsc::{SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Globalization::GetUserDefaultUILanguage,
        Graphics::Gdi::*,
        System::{Com::*, DataExchange::*, LibraryLoader::*, Memory::*, Ole::*},
        UI::{Accessibility::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{Interface, w},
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
        enqueue(unsafe { GetForegroundWindow() });
        Ok(())
    }
}

fn enqueue(source: HWND) {
    if !source.is_invalid()
        && let Some(requests) = REQUESTS.get()
    {
        let _ = requests.try_send((source.0 as isize, Instant::now()));
    }
}

const REFRESH: u32 = WM_APP + 1;
const MAX_AGE: Duration = Duration::from_millis(650);

struct Selection {
    source: isize,
    at: Instant,
    anchor: POINT,
    text: Vec<u16>,
}

static REQUESTS: OnceLock<SyncSender<(isize, Instant)>> = OnceLock::new();
static PENDING: Mutex<Option<Selection>> = Mutex::new(None);
thread_local! {
    static ACTIVE: std::cell::RefCell<Option<Selection>> = const { std::cell::RefCell::new(None) };
}

// All Win32 calls use handles from the current Windows session. The UI and COM
// worker own their respective resources; only integer window identities cross threads.
fn main() -> windows::core::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("ContextActionsNativeToolbar");
        let definition = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 as usize + 1) as _),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&definition) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let popup = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class,
            w!("Context Actions"),
            WS_POPUP | WS_BORDER,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance),
            None,
        )?;
        let turkish = GetUserDefaultUILanguage() & 0x3ff == 0x1f;
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            if turkish { w!("Kopyala") } else { w!("Copy") },
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            0,
            0,
            1,
            1,
            Some(popup),
            Some(HMENU(1 as _)),
            Some(instance),
            None,
        )?;
        let (send, receive) = sync_channel(1);
        let _ = REQUESTS.set(send);
        let target = popup.0 as isize;
        std::thread::Builder::new()
            .name("selection".into())
            .spawn(move || {
                // The worker initializes and uses its own MTA; no COM object crosses threads.
                resolve_events(target, receive);
            })
            .map_err(|_| windows::core::Error::from_hresult(E_FAIL))?;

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
            return Err(windows::core::Error::from_thread());
        }
        let _ = RegisterHotKey(
            Some(popup),
            1,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            u32::from(b'Q'),
        );
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnregisterHotKey(Some(popup), 1);
        let _ = UnhookWinEvent(hook);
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
            enqueue(foreground);
        }
    }
}

unsafe fn resolve_events(target: isize, receive: std::sync::mpsc::Receiver<(isize, Instant)>) {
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
            if let Some(root) = &root {
                let _ = automation.AddAutomationEventHandler(
                    UIA_Text_TextSelectionChangedEventId,
                    root,
                    TreeScope_Subtree,
                    None,
                    &listener,
                );
            }
            while let Ok((source, at)) = receive.recv() {
                if at.elapsed() > MAX_AGE || GetForegroundWindow().0 as isize != source {
                    continue;
                }
                let selection = query(&automation, source, at).ok();
                if let Ok(mut slot) = PENDING.lock() {
                    *slot = selection;
                }
                if PostMessageW(Some(HWND(target as _)), REFRESH, WPARAM(0), LPARAM(0)).is_err() {
                    break;
                }
            }
        }
        CoUninitialize();
    }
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
        if foreground_pid == 0
            || element.CurrentProcessId()? as u32 != foreground_pid
            || element.CurrentIsPassword()?.as_bool()
        {
            return Err(reject());
        }
        let pattern = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)?;
        let selected = pattern.GetSelection()?;
        if selected.Length()? != 1 {
            return Err(reject());
        }
        let range = selected.GetElement(0)?;
        // Verify the enclosing element too, before reading any text.
        if range.GetEnclosingElement()?.CurrentIsPassword()?.as_bool() {
            return Err(reject());
        }
        let text = range.GetText(16385)?;
        if text.len() > 16384 || text.contains(&0) || text.to_string().trim().is_empty() {
            return Err(reject());
        }
        let anchor = range_anchor(&range)?;
        Ok(Selection {
            source,
            at,
            anchor,
            text: text.to_vec(),
        })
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
            if !values.iter().all(|value| value.is_finite()) || width <= 0.0 || height <= 0.0 {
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
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_HOTKEY => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            REFRESH => {
                let selection = PENDING.lock().ok().and_then(|mut slot| slot.take());
                let _ = ShowWindow(hwnd, SW_HIDE);
                ACTIVE.with(|active| active.replace(None));
                if let Some(selection) = selection
                    && selection.at.elapsed() <= MAX_AGE
                    && GetForegroundWindow().0 as isize == selection.source
                {
                    show(hwnd, selection.anchor);
                    ACTIVE.with(|active| active.replace(Some(selection)));
                    let _ = SetTimer(Some(hwnd), 1, 120, None);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                let keep = ACTIVE.with(|active| {
                    active.borrow().as_ref().is_some_and(|item| {
                        item.at.elapsed() < Duration::from_secs(4)
                            && GetForegroundWindow().0 as isize == item.source
                    })
                });
                if !keep {
                    dismiss(hwnd);
                }
                LRESULT(0)
            }
            WM_COMMAND if wp.0 == 1 => {
                ACTIVE.with(|active| {
                    if let Some(item) = active.borrow().as_ref()
                        && GetForegroundWindow().0 as isize == item.source
                        && item.at.elapsed() < Duration::from_secs(4)
                    {
                        copy(hwnd, &item.text);
                    }
                });
                dismiss(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wp, lp),
        }
    }
}

unsafe fn show(hwnd: HWND, point: POINT) {
    // SAFETY: Work area and child window are queried using live Win32 handles.
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let mut dpi = 96;
        let mut vertical = 96;
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical);
        let scale = |dip| dip * dpi as i32 / 96;
        let (width, height) = (scale(104), scale(48));
        let work = info.rcWork;
        if work.right - work.left < width || work.bottom - work.top < height {
            return;
        }
        let margin = scale(5);
        let x = (point.x - width / 2).clamp(work.left, work.right - width);
        let y = (point.y - height - scale(14)).clamp(work.top, work.bottom - height);
        if let Ok(button) = GetDlgItem(Some(hwnd), 1) {
            let _ = MoveWindow(
                button,
                margin,
                margin,
                width - 2 * margin - 2,
                height - 2 * margin - 2,
                true,
            );
        }
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

unsafe fn dismiss(hwnd: HWND) {
    // SAFETY: The timer and active selection belong to the current UI thread.
    unsafe {
        let _ = KillTimer(Some(hwnd), 1);
        let _ = ShowWindow(hwnd, SW_HIDE);
        ACTIVE.with(|active| active.replace(None));
    }
}

unsafe fn copy(hwnd: HWND, text: &[u16]) {
    // SAFETY: The allocated block has room for the UTF-16 text and terminator.
    // Successful SetClipboardData transfers ownership to Windows.
    unsafe {
        let Ok(block) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, (text.len() + 1) * 2) else {
            return;
        };
        let output = GlobalLock(block).cast::<u16>();
        if output.is_null() {
            let _ = GlobalFree(Some(block));
            return;
        }
        std::ptr::copy_nonoverlapping(text.as_ptr(), output, text.len());
        let _ = GlobalUnlock(block);
        let mut transferred = false;
        if OpenClipboard(Some(hwnd)).is_ok() {
            transferred =
                EmptyClipboard().is_ok() && SetClipboardData(13, Some(HANDLE(block.0))).is_ok();
            let _ = CloseClipboard();
        }
        if !transferred {
            let _ = GlobalFree(Some(block));
        }
    }
}

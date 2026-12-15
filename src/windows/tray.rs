//! A hidden top-level HWND receives shell events and second-launch requests
//! on GPUI's message loop. Demo and real instances have distinct classes.
use crate::{BarState, Cmd, Tab, demo, settings::BarItem};
use futures::channel::mpsc::UnboundedSender;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const CALLBACK: u32 = WM_APP + 1;
const LAUNCH: u32 = WM_APP + 2;
static SENDER: OnceLock<UnboundedSender<Cmd>> = OnceLock::new();
static RESTART: OnceLock<u32> = OnceLock::new();
static HIDDEN: AtomicBool = AtomicBool::new(false);
thread_local! {
    static HOST: RefCell<HWND> = const { RefCell::new(null_mut()) };
    static STATE: RefCell<Option<BarState>> = const { RefCell::new(None) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn send(cmd: Cmd) {
    if let Some(tx) = SENDER.get() {
        let _ = tx.unbounded_send(cmd);
    }
}

pub fn single_instance(tx: UnboundedSender<Cmd>) -> bool {
    let name = wide(if demo::on() {
        "Headroom.Demo.Tray"
    } else {
        "Headroom.Tray"
    });
    unsafe {
        // Keep this session-local mutex until process exit.
        let mutex = windows_sys::Win32::System::Threading::CreateMutexW(null(), 0, name.as_ptr());
        if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            for _ in 0..40 {
                let hwnd = FindWindowW(name.as_ptr(), null());
                if !hwnd.is_null() {
                    let cmd = std::env::args()
                        .find_map(|s| match s.as_str() {
                            "--cpu" => Some(2),
                            "--gpu" => Some(3),
                            "--settings" => Some(4),
                            _ => None,
                        })
                        .unwrap_or(0);
                    PostMessageW(hwnd, LAUNCH, cmd, 0);
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
        let _ = SENDER.set(tx);
        let _ = RESTART.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(null()),
            lpszClassName: name.as_ptr(),
            lpfnWndProc: Some(events),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            0,
            name.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        HOST.set(hwnd);
    }
    true
}

unsafe extern "system" fn events(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        LAUNCH => dispatch(w),
        CALLBACK if l as u32 == WM_LBUTTONUP => send(Cmd::Show),
        CALLBACK if l as u32 == WM_RBUTTONUP => unsafe {
            let menu = CreatePopupMenu();
            for (id, label) in [
                (1, "Memory"),
                (2, "CPU"),
                (3, "GPU"),
                (4, "Settings"),
                (5, "Quit Headroom"),
            ] {
                AppendMenuW(menu, MF_STRING, id, wide(label).as_ptr());
            }
            let mut p = POINT::default();
            GetCursorPos(&mut p);
            SetForegroundWindow(hwnd);
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                p.x,
                p.y,
                0,
                hwnd,
                null(),
            );
            DestroyMenu(menu);
            if id != 0 {
                dispatch(id as usize);
            }
        },
        _ if msg != 0 && Some(&msg) == RESTART.get() => {
            if let Some(state) = STATE.with_borrow(Clone::clone) {
                draw(&state, NIM_ADD);
            }
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    0
}

fn dispatch(id: usize) {
    send(match id {
        1 => Cmd::ShowTab(Tab::Memory),
        2 => Cmd::ShowTab(Tab::Cpu),
        3 => Cmd::ShowTab(Tab::Gpu),
        4 => Cmd::ShowSettings,
        5 => Cmd::Quit,
        _ => Cmd::Show,
    });
}

fn data() -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HOST.with_borrow(|h| *h),
        uID: 1,
        uCallbackMessage: CALLBACK,
        ..Default::default()
    }
}

fn copy_text(buf: &mut [u16], text: &str) {
    let n = buf.len() - 1;
    for (out, ch) in buf[..n].iter_mut().zip(text.encode_utf16()) {
        *out = ch;
    }
}

fn draw(state: &BarState, action: NOTIFY_ICON_MESSAGE) -> bool {
    let mut d = data();
    if d.hWnd.is_null() {
        return false;
    }
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    copy_text(
        &mut d.szTip,
        &format!("Headroom  {}\n{}", state.text(), state.tip),
    );
    let mut pixels = [0xff20242c_u32; 32 * 32];
    let fallback = [(BarItem::Ram, state.used_pct)];
    let bars = if state.items.is_empty() {
        &fallback[..]
    } else {
        &state.items
    };
    for (i, (kind, value)) in bars.iter().enumerate() {
        let color = match kind {
            BarItem::Cpu => 0xff63adff,
            BarItem::Ram => 0xff60e3b2,
            BarItem::Gpu => 0xffff7373,
        };
        for x in (3 + i * 27 / bars.len())..(1 + (i + 1) * 27 / bars.len()) {
            for y in 3..(3 + (*value as usize).min(100) * 25 / 100).max(5) {
                pixels[y * 32 + x] = color;
            }
        }
    }
    if state.level > 0 {
        pixels[28 * 32..].fill(if state.level == 2 {
            0xffff4343
        } else {
            0xffffb341
        });
    }
    unsafe {
        d.hIcon = CreateIcon(
            null_mut(),
            32,
            32,
            1,
            32,
            [0u8; 128].as_ptr(),
            pixels.as_ptr().cast(),
        );
        if d.hIcon.is_null() {
            return false;
        }
        let ok = Shell_NotifyIconW(action, &d) != 0;
        DestroyIcon(d.hIcon);
        ok
    }
}

pub struct Handle;
pub struct RamTray {
    pub state: BarState,
}

pub fn spawn(_: UnboundedSender<Cmd>) -> Option<Handle> {
    let state = BarState::default();
    if !draw(&state, NIM_ADD) {
        return None;
    }
    STATE.set(Some(state));
    Some(Handle)
}

impl Handle {
    pub fn update(&self, f: impl FnOnce(&mut RamTray)) {
        let mut tray = RamTray {
            state: BarState::default(),
        };
        f(&mut tray);
        if !draw(&tray.state, NIM_MODIFY) {
            draw(&tray.state, NIM_ADD);
        }
        STATE.set(Some(tray.state));
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        STATE.set(None);
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &data());
        }
    }
}

pub fn notify(_: &str, title: &str, body: &str) {
    if demo::on() {
        return;
    }
    let mut d = data();
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_WARNING;
    copy_text(&mut d.szInfoTitle, title);
    copy_text(&mut d.szInfo, body);
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

fn hwnd(window: &gpui::Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

pub fn hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

pub fn show(window: &gpui::Window) {
    if let Some(h) = hwnd(window) {
        HIDDEN.store(false, Ordering::Relaxed);
        unsafe {
            ShowWindow(h, SW_SHOW);
            SetForegroundWindow(h);
        }
    }
}

pub fn install_close_handler(window: &gpui::Window, cx: &gpui::App) {
    // GPUI quits when its last Windows window is destroyed.
    window.on_window_should_close(cx, |w, _| {
        if STATE.with_borrow(Option::is_some)
            && let Some(h) = hwnd(w)
        {
            HIDDEN.store(true, Ordering::Relaxed);
            unsafe {
                ShowWindow(h, SW_HIDE);
            }
            return false;
        }
        true
    });
}

pub fn executable(pid: i32) -> Option<std::path::PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::Win32::System::Threading::*;
    if pid <= 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
        if h.is_null() {
            return None;
        }
        let mut path = vec![0; 32768];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(h);
        (ok != 0).then(|| OsString::from_wide(&path[..len as usize]).into())
    }
}

// Ask visible windows to close so the app can prompt for unsaved work.
pub fn close_apps(app: &crate::collect::App) {
    unsafe extern "system" fn visit(h: HWND, arg: LPARAM) -> i32 {
        let app = unsafe { &*(arg as *const crate::collect::App) };
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(h, &mut pid);
        }
        if pid != std::process::id()
            && app.pids.contains(&(pid as i32))
            && unsafe { IsWindowVisible(h) } != 0
            && executable(pid as i32).is_some_and(|p| {
                p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case(&app.name))
            })
        {
            unsafe {
                PostMessageW(h, WM_CLOSE, 0, 0);
            }
        }
        1
    }
    unsafe {
        EnumWindows(Some(visit), app as *const _ as LPARAM);
    }
}

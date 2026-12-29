//! The desktop of Windows. A hidden window, in its own thread, has the icon of
//! the notification area and the global shortcut, and hears other starts.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, ERROR_HOTKEY_ALREADY_REGISTERED, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::System::DataExchange::{COPYDATASTRUCT, CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_SPACE};
use windows_sys::Win32::UI::Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NIN_SELECT, NINF_KEY, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub mod panel;

use super::signal::{self, Shortcut, Signal};
use super::{Area, SHORTCUTS, wide};

/// Of the hidden window. Other programs of the session can see it, so what it
/// hears is only a wish to show the window.
const CLASS: &str = "ToolsSlintDesktop";
const TITLE: &str = "Tools Slint (bandeja)";
/// Mark of the messages of another start.
const START: usize = 0x546f_6f6c;
/// Longest name of a tool.
const MAX_TOOL: usize = 64;

const SET_TRAY: u32 = WM_APP;
const SET_SHORTCUT: u32 = WM_APP + 1;
const ICON_EVENT: u32 = WM_APP + 2;
const PANEL_EVENT: u32 = WM_APP + 3;
/// Enter or space with the icon chosen.
const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;
const RETRY: usize = 1;
const HOTKEY: i32 = 1;

/// The hidden window, while its thread runs.
static WINDOW: AtomicIsize = AtomicIsize::new(0);

fn post(message: u32, value: usize) {
    // SAFETY: a message with numbers. With a window that is gone it only fails.
    unsafe { PostMessageW(WINDOW.load(Ordering::SeqCst) as HWND, message, value, 0) };
}

/// Identifier of the user, so that each one has its own window even with "run as".
fn user() -> String {
    // SAFETY: the buffer is aligned and as long as its size says, and the text
    // that Windows gives ends in zero and is freed once.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return String::new();
        }
        let mut buffer = [0u64; 32];
        let mut size = 0;
        let known = GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), size_of_val(&buffer) as u32, &mut size) != 0;
        CloseHandle(token);
        let mut text = std::ptr::null_mut();
        if !known || ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) == 0 {
            return String::new();
        }
        let length = (0..).take_while(|&at| *text.add(at) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        windows_sys::Win32::Foundation::LocalFree(text.cast());
        out
    }
}

/// Whether this is the only one of the user in this session. If not, the other
/// one shows its window, unless this one was going to be hidden.
pub fn claim(tool: Option<&str>, hidden: bool) -> bool {
    let user = user();
    let title = format!("{TITLE} {user}");
    let name = wide(&format!("Local\\com.warren.tools.slint.{user}"));
    // SAFETY: the name ends in zero. The handle stays open until the process ends, on purpose.
    let is_first = unsafe { !CreateMutexW(std::ptr::null(), 0, name.as_ptr()).is_null() && GetLastError() != ERROR_ALREADY_EXISTS };
    if !is_first {
        if hidden {
            return false;
        }
        if ask_to_show(&title, tool.unwrap_or_default()) {
            return false;
        }
        // One that does not answer is stuck, and must not stop this one.
        eprintln!("tools-slint: the open window does not answer");
    }
    let thread = std::thread::Builder::new().name("desktop".into()).spawn(move || run(&title));
    if let Err(error) = thread {
        eprintln!("tools-slint: {error}");
    }
    true
}

fn ask_to_show(title: &str, tool: &str) -> bool {
    let (class, title) = (wide(CLASS), wide(title));
    let end = Instant::now() + Duration::from_secs(3);
    let data = COPYDATASTRUCT { dwData: START, cbData: tool.len() as u32, lpData: tool.as_ptr().cast_mut().cast() };
    loop {
        // SAFETY: the texts end in zero, and `data` and `tool` live until the call returns.
        unsafe {
            let window = FindWindowW(class.as_ptr(), title.as_ptr());
            if !window.is_null() {
                let mut process = 0;
                GetWindowThreadProcessId(window, &mut process);
                // This one was just started by the user, so it can give the keyboard away.
                AllowSetForegroundWindow(process);
                let mut answer = 0;
                let sent = SendMessageTimeoutW(window, WM_COPYDATA, 0, &raw const data as LPARAM, SMTO_ABORTIFHUNG, 3000, &mut answer);
                return sent != 0 && answer == 1;
            }
        }
        // It can be starting too.
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn run(title: &str) {
    let (class, title) = (wide(CLASS), wide(title));
    // SAFETY: the texts and the structures live until each call returns.
    unsafe {
        let program = GetModuleHandleW(std::ptr::null());
        let description = WNDCLASSW { lpfnWndProc: Some(answer), hInstance: program, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&description);
        // A normal window and not one only for messages, which does not hear that the taskbar started again.
        let window = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), title.as_ptr(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), program, std::ptr::null());
        if window.is_null() {
            eprintln!("tools-slint: no desktop window: {}", std::io::Error::last_os_error());
            return;
        }
        WINDOW.store(window as isize, Ordering::SeqCst);
        // What was asked before the window was there.
        PostMessageW(window, WM_NULL, 0, 0);
        STATE.with_borrow_mut(|state| state.taskbar_message = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        let (tray, shortcut) = (WANTED_TRAY.swap(-1, Ordering::SeqCst), WANTED_SHORTCUT.swap(-1, Ordering::SeqCst));
        if tray >= 0 {
            post(SET_TRAY, tray as usize);
        }
        if shortcut >= 0 {
            post(SET_SHORTCUT, shortcut as usize);
        }
        let mut message = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

static WANTED_TRAY: AtomicIsize = AtomicIsize::new(-1);
static WANTED_SHORTCUT: AtomicIsize = AtomicIsize::new(-1);

fn want(place: &AtomicIsize, message: u32, value: usize) {
    place.store(value as isize, Ordering::SeqCst);
    if WINDOW.load(Ordering::SeqCst) != 0 {
        // The thread takes it if it was still starting.
        let value = place.swap(-1, Ordering::SeqCst);
        if value >= 0 {
            post(message, value as usize);
        }
    }
}

#[derive(Default)]
struct State {
    taskbar_message: u32,
    is_icon_wanted: bool,
    is_icon_shown: bool,
    /// Until when a taskbar that is not ready is tried again.
    patience: Option<Instant>,
}

thread_local! {
    static STATE: std::cell::RefCell<State> = std::cell::RefCell::default();
}

/// Shows or removes the icon. [`Signal::Tray`] tells when it is there, and that it is
/// not after waiting `patience` for the taskbar.
pub fn set_tray(on: bool, patience: Duration) {
    want(&WANTED_TRAY, SET_TRAY, if on { patience.as_millis() as usize + 1 } else { 0 });
}

pub fn system_chooses_shortcut() -> bool {
    false
}

/// Turns the shortcut on, with one of [`SHORTCUTS`], or off. [`Signal::Shortcut`] tells the result.
pub fn set_shortcut(choice: Option<usize>) {
    want(&WANTED_SHORTCUT, SET_SHORTCUT, choice.map_or(0, |choice| choice + 1));
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    // SAFETY: zeros are valid for all its fields.
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data
}

fn add_icon(window: HWND) -> bool {
    let mut data = icon_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = ICON_EVENT;
    for (to, from) in data.szTip.iter_mut().zip(wide("Tools")) {
        *to = from;
    }
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    // SAFETY: the icon is number 1 of packaging/windows.rc, and shared, so it is not freed.
    unsafe {
        let size = |metric| GetSystemMetrics(metric);
        data.hIcon = LoadImageW(GetModuleHandleW(std::ptr::null()), std::ptr::without_provenance(1), IMAGE_ICON, size(SM_CXSMICON), size(SM_CYSMICON), LR_SHARED).cast();
        Shell_NotifyIconW(NIM_ADD, &data) != 0 && {
            Shell_NotifyIconW(NIM_SETVERSION, &data);
            true
        }
    }
}

fn remove_icon(window: HWND) {
    // SAFETY: the structure lives until the call returns.
    unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(window)) };
}

fn update_icon(window: HWND) {
    let result = STATE.with_borrow_mut(|state| {
        if !state.is_icon_wanted || state.is_icon_shown {
            return None;
        }
        state.is_icon_shown = add_icon(window);
        if state.is_icon_shown {
            state.patience = None;
            return Some(true);
        }
        match state.patience {
            Some(end) if Instant::now() < end => {
                // SAFETY: the timer belongs to this window.
                unsafe { SetTimer(window, RETRY, 1000, None) };
                None
            }
            Some(_) => {
                state.patience = None;
                Some(false)
            }
            None => None,
        }
    });
    if let Some(is_shown) = result {
        signal::send(Signal::Tray(is_shown));
    }
}

fn change_shortcut(window: HWND, choice: usize) {
    // SAFETY: a window of this thread, and numbers.
    unsafe {
        UnregisterHotKey(window, HOTKEY);
        if choice == 0 {
            return signal::send(Signal::Shortcut(Shortcut::Off));
        }
        let shortcut = SHORTCUTS[(choice - 1).min(SHORTCUTS.len() - 1)];
        let mut keys = MOD_NOREPEAT;
        for (is_used, key) in [(shortcut.control, MOD_CONTROL), (shortcut.shift, MOD_SHIFT), (shortcut.alt, MOD_ALT)] {
            if is_used {
                keys |= key;
            }
        }
        signal::send(Signal::Shortcut(if RegisterHotKey(window, HOTKEY, keys, u32::from(VK_SPACE)) != 0 {
            Shortcut::Ready(shortcut.name.into())
        } else {
            match GetLastError() {
                ERROR_HOTKEY_ALREADY_REGISTERED => Shortcut::Failed(shortcut.taken()),
                code => Shortcut::Failed(format!("Windows no aceptó el atajo (error {code}).")),
            }
        }));
    }
}

fn show_menu(window: HWND, x: i32, y: i32) {
    let (open, mini, panel, quit) = (wide("Abrir"), wide("Miniventana"), wide("Panel fijo"), wide("Salir"));
    let mark = |place: &AtomicBool| if place.load(Ordering::SeqCst) { MF_CHECKED } else { MF_UNCHECKED };
    // SAFETY: the texts live until the menu closes, and it is destroyed once.
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, 1, open.as_ptr());
        AppendMenuW(menu, MF_STRING | mark(&IS_MINI_ON), 3, mini.as_ptr());
        AppendMenuW(menu, MF_STRING | mark(&IS_PANEL_ON), 4, panel.as_ptr());
        AppendMenuW(menu, MF_STRING, 2, quit.as_ptr());
        SetMenuDefaultItem(menu, 1, 0);
        // Without this, the menu does not close when something else is clicked.
        SetForegroundWindow(window);
        let side = if GetSystemMetrics(SM_MENUDROPALIGNMENT) != 0 { TPM_RIGHTALIGN } else { TPM_LEFTALIGN };
        let chosen = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | side, x, y, window, std::ptr::null());
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        chosen
    };
    match chosen {
        1 => signal::send(Signal::Show { tool: None, token: None }),
        2 => signal::send(Signal::Quit),
        3 => signal::send(Signal::ToggleMini),
        4 => signal::send(Signal::TogglePanel),
        _ => {}
    }
}

unsafe extern "system" fn answer(window: HWND, message: u32, value: WPARAM, data: LPARAM) -> LRESULT {
    match message {
        SET_TRAY => {
            let was_shown = STATE.with_borrow_mut(|state| {
                state.is_icon_wanted = value > 0;
                state.patience = (value > 0).then(|| Instant::now() + Duration::from_millis(value as u64 - 1));
                if state.is_icon_wanted { state.is_icon_shown } else { std::mem::take(&mut state.is_icon_shown) }
            });
            if value == 0 {
                remove_icon(window);
            } else if was_shown {
                signal::send(Signal::Tray(true));
            }
            update_icon(window);
            0
        }
        SET_SHORTCUT => {
            change_shortcut(window, value);
            0
        }
        WM_TIMER if value == RETRY => {
            // SAFETY: the timer belongs to this window.
            unsafe { KillTimer(window, RETRY) };
            update_icon(window);
            0
        }
        WM_HOTKEY => {
            // Windows lets come to the front only who had the last key, and the user
            // releases the keys over the other program. So it is taken at once, and
            // the thread of the main window can give it to that one.
            // SAFETY: the window is of this thread.
            unsafe { SetForegroundWindow(window) };
            signal::send(Signal::Search { token: None });
            0
        }
        ICON_EVENT => {
            match data as u32 & 0xffff {
                NIN_SELECT | KEY_SELECT => signal::send(Signal::Show { tool: None, token: None }),
                // The place comes as two numbers with sign.
                WM_CONTEXTMENU => show_menu(window, i32::from(value as u16 as i16), i32::from((value >> 16) as u16 as i16)),
                _ => {}
            }
            0
        }
        PANEL_EVENT => {
            match value as u32 {
                ABN_POSCHANGED => signal::send(Signal::Screens),
                ABN_FULLSCREENAPP => signal::send(Signal::Filled(data != 0)),
                _ => {}
            }
            0
        }
        WM_DISPLAYCHANGE => {
            signal::send(Signal::Screens);
            0
        }
        WM_COPYDATA => {
            // SAFETY: Windows copied it, and it is valid until this returns.
            let data = unsafe { &*(data as *const COPYDATASTRUCT) };
            if data.dwData != START || data.cbData as usize > MAX_TOOL {
                return 0;
            }
            let text = if data.cbData == 0 || data.lpData.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) } };
            let tool = std::str::from_utf8(text).ok().filter(|tool| !tool.is_empty()).map(str::to_owned);
            signal::send(Signal::Show { tool, token: None });
            1
        }
        // The taskbar started again, and it has no icons.
        _ if message >= 0xc000 && message == STATE.with_borrow(|state| state.taskbar_message) => {
            STATE.with_borrow_mut(|state| {
                state.is_icon_shown = false;
                state.patience = Some(Instant::now() + Duration::from_secs(10));
            });
            update_icon(window);
            // Nor does it know about the panel.
            signal::send(Signal::Screens);
            0
        }
        // SAFETY: the same values that came.
        _ => unsafe { DefWindowProcW(window, message, value, data) },
    }
}

/// Removes the icon at once. Without this it stays until the mouse goes over it.
pub fn leave() {
    panel::undock();
    let window = WINDOW.load(Ordering::SeqCst) as HWND;
    if !window.is_null() {
        remove_icon(window);
    }
}

/// Formats that password managers add to what must not be looked at.
const SECRET_FORMATS: [&str; 2] = ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore"];

/// The start of the text in the clipboard, up to about `limit` bytes. It is
/// read in another thread, so a program that does not answer stops nothing.
pub fn peek_clipboard(limit: usize, deliver: impl FnOnce(Option<String>) + Send + 'static) {
    super::in_big_thread(move || deliver(read_clipboard(limit)));
}

fn read_clipboard(limit: usize) -> Option<String> {
    const TEXT: u32 = 13; // CF_UNICODETEXT
    // SAFETY: the calls only take texts that end in zero.
    let is_secret = unsafe { SECRET_FORMATS.iter().any(|name| IsClipboardFormatAvailable(RegisterClipboardFormatW(wide(name).as_ptr())) != 0) };
    let bytes = if is_secret { None } else { read_format(TEXT, (limit + 4) * 2) }?;
    let units: Vec<u16> = bytes.as_chunks().0.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
    let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..end]))
}

/// The start of what the clipboard has in a format, up to `limit` bytes.
fn read_format(format: u32, limit: usize) -> Option<Vec<u8>> {
    // SAFETY: the memory is only read while it is locked, and up to its size.
    unsafe {
        if IsClipboardFormatAvailable(format) == 0 {
            return None;
        }
        // Another program can have it for a moment.
        if !(0..5).any(|_| {
            OpenClipboard(std::ptr::null_mut()) != 0 || {
                std::thread::sleep(Duration::from_millis(20));
                false
            }
        }) {
            return None;
        }
        let memory = GetClipboardData(format);
        let start = if memory.is_null() { std::ptr::null_mut() } else { GlobalLock(memory) };
        let bytes = (!start.is_null()).then(|| {
            let bytes = std::slice::from_raw_parts(start.cast::<u8>(), GlobalSize(memory).min(limit)).to_vec();
            GlobalUnlock(memory);
            bytes
        });
        CloseClipboard();
        bytes
    }
}

/// The image in the clipboard, as the content of a file.
pub fn clipboard_image() -> Option<Vec<u8>> {
    const DIB: u32 = 8; // CF_DIB
    // Browsers and others give it like this too, which keeps the transparency.
    // SAFETY: the text ends in zero.
    let png = unsafe { RegisterClipboardFormatW(wide("PNG").as_ptr()) };
    let is_whole = |image: &Vec<u8>| !image.is_empty() && image.len() < super::MAX_CLIPBOARD_IMAGE;
    read_format(png, super::MAX_CLIPBOARD_IMAGE).filter(is_whole).or_else(|| bitmap(&read_format(DIB, super::MAX_CLIPBOARD_IMAGE).filter(is_whole)?))
}

/// The clipboard has the content of a BMP without the start of the file, which tells where the pixels are.
fn bitmap(content: &[u8]) -> Option<Vec<u8>> {
    const MASKS: u32 = 3; // BI_BITFIELDS
    let long = |at: usize| content.get(at..at + 4).map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
    let (header, depth, kind, colors) = (long(0)?, long(12)? >> 16, long(16)?, long(32)?);
    let masks = if header == 40 && kind == MASKS { 12 } else { 0 };
    let palette = if colors > 0 { colors.min(256) } else if depth <= 8 { 1 << depth } else { 0 } * 4;
    let mut file = b"BM".to_vec();
    file.extend((content.len() as u32 + 14).to_le_bytes());
    file.extend([0; 4]);
    file.extend((14_u32.checked_add(header)? + masks + palette).to_le_bytes());
    file.extend(content);
    Some(file)
}

/// Gives the keyboard to a window that is on the screen.
pub fn activate(window: &slint::Window, _token: Option<&str>) {
    super::focus(window);
}

static IS_MINI_ON: AtomicBool = AtomicBool::new(false);
static IS_PANEL_ON: AtomicBool = AtomicBool::new(false);

/// The mark in the menu of the icon.
pub fn mark_mini(on: bool) {
    IS_MINI_ON.store(on, Ordering::SeqCst);
}

pub fn mark_panel(on: bool) {
    IS_PANEL_ON.store(on, Ordering::SeqCst);
}

/// Here a window can become a panel and back.
pub fn restart(_page: &str) {}

pub fn prepare_windows() -> Result<(), slint::PlatformError> {
    Ok(())
}

/// Here any window can be anywhere and over the others.
pub fn create_mini<T>(new: impl FnOnce() -> T) -> T {
    new()
}

pub fn is_mini_free() -> bool {
    true
}

/// A small window without a button in the taskbar. `size` is the one that it has to have, in logical pixels.
pub fn prepare_mini(window: &slint::Window, size: impl Fn() -> Option<(f32, f32)> + 'static) {
    use slint::winit_030::winit::event::WindowEvent;
    use slint::winit_030::winit::{dpi::PhysicalSize, platform::windows::WindowExtWindows};
    use slint::winit_030::{EventResult, WinitWindowAccessor};
    // While it is dragged to a screen with another scale, Windows changes its size before it tells
    // so, and the window library changes it again: it would be cut, or have an empty border.
    window.on_winit_window_event(move |window, event| {
        if let WindowEvent::ScaleFactorChanged { scale_factor, inner_size_writer } = event {
            let _ = window.dispatch_event_with_result(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: *scale_factor as f32 });
            if let Some((width, height)) = size() {
                // It took the new size with the old scale. No other event comes if it already has the right one,
                // and it would draw more than what fits.
                let pixels = |length: f32| (f64::from(length) * scale_factor).round() as u32;
                let size = slint::PhysicalSize::new(pixels(width), pixels(height));
                let _ = window.dispatch_event_with_result(slint::platform::WindowEvent::Resized { size: size.to_logical(*scale_factor as f32) });
                let _ = inner_size_writer.clone().request_inner_size(PhysicalSize::new(size.width, size.height));
            }
        }
        EventResult::Propagate
    });
    window.with_winit_window(|window| {
        window.set_skip_taskbar(true);
        window.set_undecorated_shadow(true);
    });
}

/// The window library already does it.
pub fn follow_scale() {}

/// The clipboard has no conditions.
pub fn copy_from_mini(_text: &str) -> bool {
    false
}

pub fn keeps_above() -> bool {
    true
}

/// The parts of the screens without the taskbar, the main one first.
pub fn screens() -> Vec<Area> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, areas: LPARAM) -> BOOL {
        // SAFETY: `areas` is the list below, which nobody else uses meanwhile, and the structure tells its size.
        unsafe {
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let RECT { left, top, right, bottom } = info.rcWork;
                let areas = &mut *(areas as *mut Vec<(bool, Area)>);
                areas.push((info.dwFlags & MONITORINFOF_PRIMARY == 0, Area { x: left, y: top, width: right - left, height: bottom - top }));
            }
        }
        1
    }
    let mut areas: Vec<(bool, Area)> = Vec::new();
    // SAFETY: the list lives until the call returns, which calls the function in this thread.
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(add), &raw mut areas as LPARAM) };
    areas.sort_by_key(|area| area.0);
    areas.into_iter().map(|area| area.1).collect()
}

/// The memory of what was drawn goes away with the window.
pub fn release_memory() {}

// =========================================================================
// Windows 시스템 트레이 + 글로벌 단축키(Ctrl+Shift+S/P/X) + 시작 프로그램 등록
// =========================================================================

use crate::MAIN_WINDOW_TITLE;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    None = 0,
    ShowWindow = 1,
    Capture = 2,
    Exit = 3,
    Replay = 4,
    Stop = 5,
    TogglePause = 6,
}

#[cfg(windows)]
pub mod tray_and_hotkey {
    use super::{TrayAction, MAIN_WINDOW_TITLE};
    use crate::capture::VirtualDesktopCapture;
    use crate::tts::TtsHandle;
    use eframe::egui;
    use std::sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering},
        Arc, Mutex, OnceLock,
    };
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    };
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, BringWindowToTop, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyMenu, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, IsIconic, IsWindow,
        IsWindowVisible, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW,
        SetForegroundWindow, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, HMENU,
        HWND_NOTOPMOST, HWND_TOPMOST, IDI_APPLICATION, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG,
        SW_HIDE, SW_RESTORE, SW_SHOW, SWP_FRAMECHANGED, SWP_NOOWNERZORDER, SWP_SHOWWINDOW,
        TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, WINDOW_EX_STYLE, WINDOW_STYLE,
        WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
        WM_USER, WNDCLASSW,
    };

    const HOTKEY_CAPTURE_ID: i32 = 1;
    const HOTKEY_STOP_ID: i32 = 2;
    const HOTKEY_PAUSE_ID: i32 = 3;
    const VK_S: u32 = b'S' as u32;
    const VK_X: u32 = b'X' as u32;
    const VK_P: u32 = b'P' as u32;
    const WM_TRAYICON: u32 = WM_USER + 1;

    const MENU_SHOW: usize = 1001;
    const MENU_CAPTURE: usize = 1002;
    const MENU_PAUSE: usize = 1003;
    const MENU_REPLAY: usize = 1004;
    const MENU_STOP: usize = 1005;
    const MENU_EXIT: usize = 1006;

    struct SharedState {
        ctx: egui::Context,
        action: Arc<AtomicU8>,
        tts: Option<TtsHandle>,
    }

    static SHARED: OnceLock<SharedState> = OnceLock::new();
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);
    static PRECAPTURED_DESKTOP: OnceLock<Mutex<Option<VirtualDesktopCapture>>> = OnceLock::new();
    static TRAY_STATUS_MSG: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    static CURRENT_TITLE: OnceLock<Mutex<String>> = OnceLock::new();

    fn title_slot() -> &'static Mutex<String> {
        CURRENT_TITLE.get_or_init(|| Mutex::new(MAIN_WINDOW_TITLE.to_string()))
    }

    pub fn set_window_title(title: &str) {
        unsafe {
            let _ = find_main_hwnd();
        }
        if let Ok(mut g) = title_slot().lock() {
            *g = title.to_string();
        }
    }

    fn precaptured_slot() -> &'static Mutex<Option<VirtualDesktopCapture>> {
        PRECAPTURED_DESKTOP.get_or_init(|| Mutex::new(None))
    }

    fn status_slot() -> &'static Mutex<Option<String>> {
        TRAY_STATUS_MSG.get_or_init(|| Mutex::new(None))
    }

    pub fn set_tray_status(msg: impl Into<String>) {
        if let Ok(mut g) = status_slot().lock() {
            *g = Some(msg.into());
        }
    }

    pub fn take_tray_status() -> Option<String> {
        status_slot().lock().ok().and_then(|mut g| g.take())
    }

    pub fn take_precaptured_desktop() -> Option<VirtualDesktopCapture> {
        precaptured_slot().lock().ok().and_then(|mut g| g.take())
    }

    pub fn hide_main_window_temporarily() {
        unsafe {
            if let Some(hwnd) = find_main_hwnd() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    /// 보더리스 오버레이 창을 듀얼/트리플 전체 가상 데스크탑 영역에 정확히 배치합니다.
    pub fn position_overlay_over_virtual_desktop(vx: i32, vy: i32, vw: i32, vh: i32) {
        unsafe {
            if let Some(hwnd) = find_main_hwnd() {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    vx,
                    vy,
                    vw,
                    vh,
                    SWP_SHOWWINDOW | SWP_FRAMECHANGED | SWP_NOOWNERZORDER,
                );
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }

    /// 캡처 종료/취소 후 일반 창 상태(최상위 해제 + 원래 위치/크기)로 복원합니다.
    pub fn restore_normal_window_pos(x: i32, y: i32, w: i32, h: i32) {
        unsafe {
            if let Some(hwnd) = find_main_hwnd() {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_SHOWWINDOW | SWP_FRAMECHANGED | SWP_NOOWNERZORDER,
                );
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 메인 앱 창의 Win32 HWND를 찾아 캐시합니다 (숨겨진 창도 FindWindowW로 탐색 가능).
    unsafe fn find_main_hwnd() -> Option<HWND> {
        let cached = MAIN_HWND.load(Ordering::SeqCst);
        if cached != 0 {
            let hwnd = HWND(cached as *mut core::ffi::c_void);
            if IsWindow(hwnd).as_bool() {
                return Some(hwnd);
            }
            MAIN_HWND.store(0, Ordering::SeqCst);
        }

        let cur_title = title_slot()
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| MAIN_WINDOW_TITLE.to_string());
        let title = to_wide(&cur_title);
        if let Ok(hwnd) = FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) {
            if !hwnd.0.is_null() {
                MAIN_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
                return Some(hwnd);
            }
        }
        None
    }

    /// 트레이에 숨겨진 메인 창을 Win32 API로 직접 복원하여 eframe의 이벤트 루프를 즉시 깨웁니다.
    unsafe fn restore_main_window() {
        if let Some(hwnd) = find_main_hwnd() {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        }
    }

    fn trigger_action(act: TrayAction, from_menu: bool) {
        if let Some(shared) = SHARED.get() {
            match act {
                TrayAction::Replay => {
                    if let Some(ref tts) = shared.tts {
                        if tts.has_text() {
                            tts.replay();
                            set_tray_status("최근 텍스트를 다시 재생합니다.");
                        } else {
                            set_tray_status("다시 읽을 텍스트가 없습니다.");
                        }
                    }
                    shared.ctx.request_repaint();
                    return;
                }
                TrayAction::TogglePause => {
                    if let Some(ref tts) = shared.tts {
                        let was_paused = tts.is_paused();
                        let was_speaking = tts.is_speaking();
                        let has_text = tts.has_text();
                        if was_paused || was_speaking || has_text {
                            tts.toggle_pause();
                            if was_paused {
                                set_tray_status("멈춘 위치에서 이어서 재생합니다.");
                            } else if was_speaking {
                                set_tray_status("재생을 일시 중지했습니다.");
                            } else {
                                set_tray_status("텍스트 읽기를 시작합니다.");
                            }
                        } else {
                            set_tray_status("읽을 텍스트가 없습니다.");
                        }
                    }
                    shared.ctx.request_repaint();
                    return;
                }
                TrayAction::Stop => {
                    if let Some(ref tts) = shared.tts {
                        tts.stop();
                        set_tray_status("재생을 중지했습니다.");
                    }
                    shared.ctx.request_repaint();
                    return;
                }
                TrayAction::ShowWindow => {
                    shared.action.store(act as u8, Ordering::SeqCst);
                    unsafe {
                        restore_main_window();
                    }
                    shared.ctx.request_repaint();
                    return;
                }
                TrayAction::Capture => {
                    let is_hidden = unsafe {
                        find_main_hwnd()
                            .map(|h| !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool())
                            .unwrap_or(true)
                    };
                    if is_hidden {
                        if from_menu {
                            std::thread::sleep(std::time::Duration::from_millis(120));
                        }
                        if let Ok(cap) = crate::capture::capture_virtual_desktop() {
                            if let Ok(mut slot) = precaptured_slot().lock() {
                                *slot = Some(cap);
                            }
                        }
                    }
                    shared.action.store(act as u8, Ordering::SeqCst);
                    unsafe {
                        restore_main_window();
                    }
                    shared.ctx.request_repaint();
                    return;
                }
                _ => {}
            }
            shared.action.store(act as u8, Ordering::SeqCst);
            shared.ctx.request_repaint();
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_HOTKEY => {
                if wparam.0 == HOTKEY_CAPTURE_ID as usize {
                    trigger_action(TrayAction::Capture, false);
                } else if wparam.0 == HOTKEY_STOP_ID as usize {
                    trigger_action(TrayAction::Stop, false);
                } else if wparam.0 == HOTKEY_PAUSE_ID as usize {
                    trigger_action(TrayAction::TogglePause, false);
                }
                LRESULT(0)
            }
            WM_TRAYICON => {
                let mouse_msg = (lparam.0 as u32) & 0xFFFF;
                match mouse_msg {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        trigger_action(TrayAction::ShowWindow, false);
                    }
                    WM_RBUTTONUP => {
                        show_context_menu(hwnd);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe fn show_context_menu(hwnd: HWND) {
        let Ok(hmenu) = CreatePopupMenu() else {
            return;
        };

        let (is_paused, is_speaking, has_text) = SHARED
            .get()
            .and_then(|s| s.tts.as_ref())
            .map(|t| (t.is_paused(), t.is_speaking(), t.has_text()))
            .unwrap_or((false, false, false));

        let label_show = to_wide("창 열기 (Show)");
        let label_capture = to_wide("화면 영역 선택 후 읽기 (Ctrl+Shift+S)");
        let label_pause = to_wide(if is_paused {
            "이어서 읽기 (Ctrl+Shift+P)"
        } else if is_speaking {
            "일시 중지 (Ctrl+Shift+P)"
        } else {
            "읽기 시작 (Ctrl+Shift+P)"
        });
        let label_replay = to_wide("최근 텍스트 다시 읽기");
        let label_stop = to_wide("재생 중지 (Ctrl+Shift+X)");
        let label_exit = to_wide("완전 종료 (Exit)");

        let pause_flags = if is_paused || is_speaking || has_text {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        let replay_flags = if has_text {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        let stop_flags = if is_paused || is_speaking {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };

        let _ = AppendMenuW(hmenu, MF_STRING, MENU_SHOW, PCWSTR(label_show.as_ptr()));
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            MENU_CAPTURE,
            PCWSTR(label_capture.as_ptr()),
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(hmenu, pause_flags, MENU_PAUSE, PCWSTR(label_pause.as_ptr()));
        let _ = AppendMenuW(
            hmenu,
            replay_flags,
            MENU_REPLAY,
            PCWSTR(label_replay.as_ptr()),
        );
        let _ = AppendMenuW(hmenu, stop_flags, MENU_STOP, PCWSTR(label_stop.as_ptr()));
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(hmenu, MF_STRING, MENU_EXIT, PCWSTR(label_exit.as_ptr()));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);

        let cmd = TrackPopupMenu(
            hmenu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );

        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(hmenu);

        match cmd.0 as usize {
            MENU_SHOW => trigger_action(TrayAction::ShowWindow, true),
            MENU_CAPTURE => trigger_action(TrayAction::Capture, true),
            MENU_PAUSE => trigger_action(TrayAction::TogglePause, true),
            MENU_REPLAY => trigger_action(TrayAction::Replay, true),
            MENU_STOP => trigger_action(TrayAction::Stop, true),
            MENU_EXIT => {
                EXIT_REQUESTED.store(true, Ordering::SeqCst);
                trigger_action(TrayAction::Exit, true);
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ => {}
        }
    }

    pub fn spawn_service(ctx: egui::Context, action: Arc<AtomicU8>, tts: Option<TtsHandle>) {
        let _ = SHARED.set(SharedState { ctx, action, tts });

        std::thread::spawn(move || unsafe {
            let hmodule = match GetModuleHandleW(None) {
                Ok(m) => m,
                Err(_) => return,
            };
            let hinstance = HINSTANCE(hmodule.0);

            let class_name = to_wide("ScOCRTTS_TrayWindowClass");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);

            let title = to_wide("ScOCRTTS Tray");
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND::default(),
                HMENU::default(),
                hinstance,
                None,
            ) {
                Ok(h) => h,
                Err(_) => return,
            };

            TRAY_HWND.store(hwnd.0 as isize, Ordering::SeqCst);

            let mods = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
            let _ = RegisterHotKey(hwnd, HOTKEY_CAPTURE_ID, mods, VK_S);
            let _ = RegisterHotKey(hwnd, HOTKEY_STOP_ID, mods, VK_X);
            let _ = RegisterHotKey(hwnd, HOTKEY_PAUSE_ID, mods, VK_P);

            let hicon = LoadIconW(hinstance, PCWSTR(1 as *const u16))
                .or_else(|_| LoadIconW(HINSTANCE::default(), IDI_APPLICATION))
                .unwrap_or_default();

            let mut nid = NOTIFYICONDATAW::default();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            nid.uCallbackMessage = WM_TRAYICON;
            nid.hIcon = hicon;

            let tip = "화면 영역 OCR & TTS (Ctrl+Shift+S)";
            let mut tip_buf = [0u16; 128];
            for (dst, src) in tip_buf.iter_mut().take(127).zip(tip.encode_utf16()) {
                *dst = src;
            }
            nid.szTip = tip_buf;

            let _ = Shell_NotifyIconW(NIM_ADD, &nid);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let _ = UnregisterHotKey(hwnd, HOTKEY_CAPTURE_ID);
            let _ = UnregisterHotKey(hwnd, HOTKEY_STOP_ID);
            let _ = UnregisterHotKey(hwnd, HOTKEY_PAUSE_ID);
            TRAY_HWND.store(0, Ordering::SeqCst);

            if EXIT_REQUESTED.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(150));
                std::process::exit(0);
            }
        });
    }

    pub fn shutdown() {
        let raw = TRAY_HWND.load(Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                let hwnd = HWND(raw as *mut core::ffi::c_void);
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

#[cfg(not(windows))]
pub mod tray_and_hotkey {
    use crate::capture::VirtualDesktopCapture;
    use crate::tts::TtsHandle;
    use eframe::egui;
    use std::sync::{atomic::AtomicU8, Arc};

    pub fn spawn_service(_ctx: egui::Context, _action: Arc<AtomicU8>, _tts: Option<TtsHandle>) {}
    pub fn set_window_title(_title: &str) {}
    pub fn take_tray_status() -> Option<String> {
        None
    }
    pub fn take_precaptured_desktop() -> Option<VirtualDesktopCapture> {
        None
    }
    pub fn hide_main_window_temporarily() {}
    pub fn position_overlay_over_virtual_desktop(_vx: i32, _vy: i32, _vw: i32, _vh: i32) {}
    pub fn restore_normal_window_pos(_x: i32, _y: i32, _w: i32, _h: i32) {}
    pub fn shutdown() {}
}

// =========================================================================
// Windows 시작 시 자동 실행 (레지스트리 HKCU\...\Run 등록/해제)
// =========================================================================

#[cfg(windows)]
pub mod auto_start {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
    };

    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "ScOCRTTS";

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn is_enabled() -> bool {
        unsafe {
            let subkey = to_wide(RUN_SUBKEY);
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                KEY_QUERY_VALUE,
                &mut hkey,
            )
            .is_err()
            {
                return false;
            }

            let val_name = to_wide(VALUE_NAME);
            let exists = RegQueryValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                None,
                None,
                None,
                None,
            )
            .is_ok();

            let _ = RegCloseKey(hkey);
            exists
        }
    }

    pub fn set_enabled(enable: bool) -> Result<(), String> {
        unsafe {
            let subkey = to_wide(RUN_SUBKEY);
            let mut hkey = HKEY::default();
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
            .ok()
            .map_err(|e| format!("시작 프로그램 레지스트리 열기 실패: {}", e))?;

            let val_name = to_wide(VALUE_NAME);
            let result = if enable {
                let exe_path = std::env::current_exe()
                    .map_err(|e| format!("실행 파일 경로 확인 실패: {}", e))?;
                let cmd = format!("\"{}\" --tray", exe_path.display());
                let wide_cmd = to_wide(&cmd);
                let byte_slice = std::slice::from_raw_parts(
                    wide_cmd.as_ptr() as *const u8,
                    wide_cmd.len() * 2,
                );
                RegSetValueExW(
                    hkey,
                    PCWSTR(val_name.as_ptr()),
                    0,
                    REG_SZ,
                    Some(byte_slice),
                )
                .ok()
                .map_err(|e| format!("시작 프로그램 등록 실패: {}", e))
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
                Ok(())
            };

            let _ = RegCloseKey(hkey);
            result
        }
    }
}

#[cfg(not(windows))]
pub mod auto_start {
    pub fn is_enabled() -> bool {
        false
    }
    pub fn set_enabled(_enable: bool) -> Result<(), String> {
        Err("자동 실행 등록은 Windows에서만 지원됩니다.".to_string())
    }
}

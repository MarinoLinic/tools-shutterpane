#[cfg(windows)]
mod imp {
    use crate::{
        app::{
            CaptureOutcomeFile, HubCaptureRequest, TrayCommand, TrayOpenRequest,
            run_tray_overlay_host, write_capture_result_atomic,
        },
        platform,
    };
    use anyhow::{Result, bail};
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        ptr,
        sync::{
            Arc, Mutex, OnceLock,
            atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering},
            mpsc,
        },
        thread,
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT,
            POINT, WPARAM,
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{
            Input::KeyboardAndMouse::{MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_SNAPSHOT},
            Shell::{
                NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
                NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, HICON,
                IDI_APPLICATION, IMAGE_ICON, KillTimer, LR_DEFAULTSIZE, LR_SHARED, LoadIconW,
                LoadImageW, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PostMessageW,
                PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
                SetTimer, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, TranslateMessage,
                WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP, WM_RBUTTONUP,
                WM_TIMER, WM_USER, WNDCLASSW,
            },
        },
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const TRAY_MUTEX_NAME: &str = "Local\\ShutterpaneTraySingleton";
    const CLASS_NAME: &str = "ShutterpaneTrayWindowClass";
    const WINDOW_TITLE: &str = "Shutterpane Tray";

    const ID_HOTKEY_CAPTURE: i32 = 1;
    const ID_HOTKEY_FULL: i32 = 2;
    const WM_APP_TRAY: u32 = WM_USER + 1;
    const WM_APP_RECLAIM_HOTKEY: u32 = WM_USER + 2;
    const WM_APP_QUERY_HOTKEY: u32 = WM_USER + 3;
    const WM_APP_HUB_CAPTURE: u32 = WM_USER + 4;
    const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
    const TRAY_ICON_ID: u32 = 1;

    const CMD_CAPTURE: usize = 1001;
    const CMD_FULL: usize = 1002;
    const CMD_RECORD: usize = 1003;
    const CMD_HUB: usize = 1004;
    const CMD_EXIT: usize = 1005;
    const CMD_STARTUP: usize = 1006;
    const CMD_CLAIM_PRTSC: usize = 1007;

    const RETRY_TIMER: usize = 1;
    static HOTKEY_ACTIVE: AtomicBool = AtomicBool::new(false);
    static FULL_HOTKEY_ACTIVE: AtomicBool = AtomicBool::new(false);
    static BALLOON_SHOWN: AtomicBool = AtomicBool::new(false);
    static RETRY_ATTEMPTS: AtomicU32 = AtomicU32::new(0);
    static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);

    struct TrayBridge {
        tx: Mutex<mpsc::Sender<TrayCommand>>,
        capture_active: Arc<AtomicBool>,
        ctx_slot: Arc<Mutex<Option<egui::Context>>>,
    }

    static TRAY_BRIDGE: OnceLock<TrayBridge> = OnceLock::new();

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    struct MutexGuard(HANDLE);
    impl Drop for MutexGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    fn spawn_self(args: &[&str]) {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.spawn();
    }

    fn request_repaint() {
        let Some(bridge) = TRAY_BRIDGE.get() else {
            return;
        };
        if let Ok(guard) = bridge.ctx_slot.lock()
            && let Some(ctx) = guard.as_ref()
        {
            ctx.request_repaint();
        }
    }

    fn signal_exit_overlay() {
        let Some(bridge) = TRAY_BRIDGE.get() else {
            return;
        };
        if let Ok(tx) = bridge.tx.lock() {
            let _ = tx.send(TrayCommand::Exit);
        }
        request_repaint();
    }

    fn launch_capture(preselect_primary: bool, record_area: bool) {
        launch_capture_with_result(preselect_primary, record_area, None);
    }

    fn launch_capture_with_result(
        preselect_primary: bool,
        record_area: bool,
        result_file: Option<std::path::PathBuf>,
    ) {
        let Some(bridge) = TRAY_BRIDGE.get() else {
            return;
        };
        if bridge.capture_active.swap(true, Ordering::AcqRel) {
            if let Some(rf) = &result_file {
                let _ = write_capture_result_atomic(rf, &CaptureOutcomeFile::Cancelled);
            }
            return;
        }
        let opened = (|| -> Result<()> {
            let desktop = platform::capture_virtual_desktop()?;
            let tx = bridge
                .tx
                .lock()
                .map_err(|_| anyhow::anyhow!("Capture overlay unavailable."))?;
            tx.send(TrayCommand::Open(TrayOpenRequest {
                desktop,
                preselect_primary,
                record_area,
                result_file: result_file.clone(),
            }))
            .map_err(|_| anyhow::anyhow!("Capture overlay unavailable."))?;
            Ok(())
        })();
        if let Err(error) = opened {
            bridge.capture_active.store(false, Ordering::Release);
            if let Some(rf) = &result_file {
                let _ = write_capture_result_atomic(
                    rf,
                    &CaptureOutcomeFile::Error {
                        message: error.to_string(),
                    },
                );
            }
            return;
        }
        request_repaint();
    }

    fn handle_hub_capture_request(pid: u32, seq: u32) {
        let req_path = HubCaptureRequest::path(pid, seq);
        let Ok(raw) = std::fs::read(&req_path) else {
            return;
        };
        let Ok(req) = serde_json::from_slice::<HubCaptureRequest>(&raw) else {
            return;
        };
        if std::fs::remove_file(&req_path).is_ok() {
            let result_path = HubCaptureRequest::result_path(&req_path);
            launch_capture_with_result(req.preselect_primary, req.record_area, Some(result_path));
        }
    }

    fn open_hub() {
        if !platform::show_window_by_title("Shutterpane") {
            spawn_self(&[]);
        }
    }

    unsafe fn load_tray_icon(hinst: *mut core::ffi::c_void) -> HICON {
        unsafe {
            // MAKEINTRESOURCEW(1): must stay 1, not align_of::<u16>() (2).
            #[allow(clippy::manual_dangling_ptr)]
            let handle = LoadImageW(
                hinst,
                1usize as *const u16,
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            );
            if !handle.is_null() {
                return handle as HICON;
            }
            LoadIconW(ptr::null_mut(), IDI_APPLICATION)
        }
    }

    fn build_notify_icon_data(hwnd: HWND, hicon: HICON, with_tip: bool) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: core::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | if with_tip { NIF_TIP } else { 0 },
            uCallbackMessage: WM_APP_TRAY,
            hIcon: hicon,
            ..Default::default()
        };
        if with_tip {
            let tip = if HOTKEY_ACTIVE.load(Ordering::Relaxed) {
                "Shutterpane - Press Print Screen to capture"
            } else {
                "Shutterpane (Print Screen already in use)"
            };
            copy_utf16_fixed(&mut nid.szTip, tip);
        }
        nid
    }

    fn copy_utf16_fixed(dst: &mut [u16], text: &str) {
        let encoded: Vec<u16> = text.encode_utf16().collect();
        let max_len = dst.len().saturating_sub(1);
        let n = encoded.len().min(max_len);
        dst[..n].copy_from_slice(&encoded[..n]);
        dst[n] = 0;
    }

    unsafe fn show_hotkey_blocked_balloon(hwnd: HWND) {
        unsafe {
            let hinst = GetModuleHandleW(ptr::null());
            let hicon = load_tray_icon(hinst);
            let mut nid = build_notify_icon_data(hwnd, hicon, true);
            nid.uFlags |= NIF_INFO;
            nid.dwInfoFlags = NIIF_WARNING;
            copy_utf16_fixed(&mut nid.szInfoTitle, "Shutterpane: Print Screen is in use");
            copy_utf16_fixed(
                &mut nid.szInfo,
                "Another app or Windows Snipping Tool holds Print Screen. Click here to fix it, or click the tray icon to capture.",
            );
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    // Explorer and other programs can still be starting at sign-in. Retry only
    // missing registrations and refresh the tooltip when the hotkey becomes free.
    unsafe fn register_tray(hwnd: HWND) {
        unsafe {
            for (active, id, modifiers) in [
                (&HOTKEY_ACTIVE, ID_HOTKEY_CAPTURE, MOD_NOREPEAT),
                (&FULL_HOTKEY_ACTIVE, ID_HOTKEY_FULL, MOD_NOREPEAT | MOD_SHIFT),
            ] {
                if !active.load(Ordering::Relaxed) {
                    active.store(
                        RegisterHotKey(hwnd, id, modifiers, VK_SNAPSHOT as u32) != 0,
                        Ordering::Relaxed,
                    );
                }
            }
            let hinst = GetModuleHandleW(ptr::null());
            let hicon = load_tray_icon(hinst);
            let nid = build_notify_icon_data(hwnd, hicon, true);
            let icon_ready = Shell_NotifyIconW(NIM_MODIFY, &nid) != 0
                || Shell_NotifyIconW(NIM_ADD, &nid) != 0;
            if icon_ready && HOTKEY_ACTIVE.load(Ordering::Relaxed)
                && FULL_HOTKEY_ACTIVE.load(Ordering::Relaxed)
            {
                KillTimer(hwnd, RETRY_TIMER);
            } else {
                let attempts = RETRY_ATTEMPTS.fetch_add(1, Ordering::Relaxed);
                if icon_ready
                    && attempts >= 1
                    && !HOTKEY_ACTIVE.load(Ordering::Relaxed)
                    && !BALLOON_SHOWN.swap(true, Ordering::Relaxed)
                {
                    show_hotkey_blocked_balloon(hwnd);
                }
                SetTimer(hwnd, RETRY_TIMER, 3000, None);
            }
        }
    }

    unsafe fn remove_tray_icon(hwnd: HWND) {
        unsafe {
            let nid = build_notify_icon_data(hwnd, ptr::null_mut(), false);
            Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    unsafe fn show_tray_menu(hwnd: HWND) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let capture = wide("Capture Area\tPrint Screen");
            let full = wide("Full Screen\tShift+Print Screen");
            let record = wide("Select Area && Record");
            let hub = wide("Open Shutterpane Hub");
            let startup = wide("Start with Windows");
            let claim = wide("Fix Print Screen (in use by another app)");
            let exit = wide("Exit Shutterpane");

            AppendMenuW(menu, MF_STRING, CMD_CAPTURE, capture.as_ptr());
            AppendMenuW(menu, MF_STRING, CMD_FULL, full.as_ptr());
            AppendMenuW(menu, MF_STRING, CMD_RECORD, record.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            AppendMenuW(menu, MF_STRING, CMD_HUB, hub.as_ptr());
            let startup_flags = MF_STRING
                | if platform::is_run_at_startup_enabled() {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
            AppendMenuW(menu, startup_flags, CMD_STARTUP, startup.as_ptr());
            if !HOTKEY_ACTIVE.load(Ordering::Relaxed) {
                AppendMenuW(menu, MF_STRING, CMD_CLAIM_PRTSC, claim.as_ptr());
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            AppendMenuW(menu, MF_STRING, CMD_EXIT, exit.as_ptr());

            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            SetForegroundWindow(hwnd);
            TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                hwnd,
                ptr::null(),
            );
            PostMessageW(hwnd, 0, 0, 0);
            DestroyMenu(menu);
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            let taskbar_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
            if taskbar_msg != 0 && msg == taskbar_msg {
                register_tray(hwnd);
                return 0;
            }
            match msg {
                WM_TIMER if wparam == RETRY_TIMER => {
                    register_tray(hwnd);
                    0
                }
                WM_HOTKEY => {
                    match wparam as i32 {
                        ID_HOTKEY_CAPTURE => launch_capture(false, false),
                        ID_HOTKEY_FULL => launch_capture(true, false),
                        _ => {}
                    }
                    0
                }
                WM_APP_QUERY_HOTKEY => {
                    if HOTKEY_ACTIVE.load(Ordering::Relaxed) {
                        1
                    } else {
                        0
                    }
                }
                WM_APP_RECLAIM_HOTKEY => {
                    register_tray(hwnd);
                    0
                }
                WM_APP_HUB_CAPTURE => {
                    handle_hub_capture_request(wparam as u32, lparam as u32);
                    0
                }
                WM_APP_TRAY => {
                    let event = lparam as u32;
                    if event == WM_LBUTTONUP {
                        launch_capture(false, false);
                    } else if event == WM_RBUTTONUP {
                        show_tray_menu(hwnd);
                    } else if event == NIN_BALLOONUSERCLICK {
                        open_hub();
                    }
                    0
                }
                WM_COMMAND => {
                    match wparam & 0xFFFF {
                        CMD_CAPTURE => launch_capture(false, false),
                        CMD_FULL => launch_capture(true, false),
                        CMD_RECORD => launch_capture(false, true),
                        CMD_HUB => open_hub(),
                        CMD_STARTUP => {
                            let next = !platform::is_run_at_startup_enabled();
                            let _ = platform::set_run_at_startup(next);
                        }
                        CMD_CLAIM_PRTSC => {
                            let _ = platform::claim_print_screen_from_snipping_tool();
                            register_tray(hwnd);
                            if !HOTKEY_ACTIVE.load(Ordering::Relaxed) {
                                open_hub();
                            }
                        }
                        CMD_EXIT => {
                            signal_exit_overlay();
                            DestroyWindow(hwnd);
                        }
                        _ => {}
                    }
                    0
                }
                WM_CLOSE => {
                    signal_exit_overlay();
                    DestroyWindow(hwnd);
                    0
                }
                WM_DESTROY => {
                    TRAY_HWND.store(0, Ordering::Release);
                    signal_exit_overlay();
                    UnregisterHotKey(hwnd, ID_HOTKEY_CAPTURE);
                    UnregisterHotKey(hwnd, ID_HOTKEY_FULL);
                    remove_tray_icon(hwnd);
                    PostQuitMessage(0);
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }

    fn run_tray_window_loop(ready_tx: mpsc::SyncSender<Result<()>>) {
        let init = (|| -> Result<HWND> {
            let hinst = unsafe { GetModuleHandleW(ptr::null()) };
            let class_w = wide(CLASS_NAME);
            let title_w = wide(WINDOW_TITLE);
            let taskbar_w = wide("TaskbarCreated");
            TASKBAR_CREATED_MSG.store(
                unsafe { RegisterWindowMessageW(taskbar_w.as_ptr()) },
                Ordering::Relaxed,
            );

            let wc = WNDCLASSW {
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinst,
                lpszClassName: class_w.as_ptr(),
                ..unsafe { core::mem::zeroed() }
            };
            if unsafe { RegisterClassW(&wc) } == 0 {
                bail!("Failed to register Shutterpane tray window class.");
            }

            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_w.as_ptr(),
                    title_w.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    hinst,
                    ptr::null(),
                )
            };
            anyhow::ensure!(!hwnd.is_null(), "Failed to create Shutterpane tray window.");
            TRAY_HWND.store(hwnd as isize, Ordering::Release);

            unsafe { register_tray(hwnd) };
            Ok(hwnd)
        })();

        match init {
            Ok(_hwnd) => {
                let _ = ready_tx.send(Ok(()));
            }
            Err(err) => {
                let _ = ready_tx.send(Err(err));
                return;
            }
        }

        let mut msg: MSG = unsafe { core::mem::zeroed() };
        loop {
            let status = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
            if status <= 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    pub fn is_running() -> bool {
        unsafe { !FindWindowW(wide(CLASS_NAME).as_ptr(), wide(WINDOW_TITLE).as_ptr()).is_null() }
    }

    pub fn run_tray() -> Result<()> {
        let mutex_name = wide(TRAY_MUTEX_NAME);
        let mutex = unsafe { CreateMutexW(ptr::null(), 0, mutex_name.as_ptr()) };
        if mutex.is_null() {
            bail!("Could not create Shutterpane tray instance lock.");
        }
        let _mutex_guard = MutexGuard(mutex);
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Ok(());
        }

        let (tx, rx) = mpsc::channel();
        let capture_active = Arc::new(AtomicBool::new(false));
        let ctx_slot = Arc::new(Mutex::new(None));
        let _ = TRAY_BRIDGE.set(TrayBridge {
            tx: Mutex::new(tx),
            capture_active: Arc::clone(&capture_active),
            ctx_slot: Arc::clone(&ctx_slot),
        });

        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let tray_thread = thread::Builder::new()
            .name("shutterpane-tray-win32".into())
            .spawn(move || run_tray_window_loop(ready_tx))?;

        ready_rx
            .recv()
            .unwrap_or_else(|_| bail!("Shutterpane tray thread exited unexpectedly."))?;

        let host_res = run_tray_overlay_host(rx, capture_active, ctx_slot);
        let hwnd_raw = TRAY_HWND.load(Ordering::Acquire);
        if hwnd_raw != 0 {
            unsafe {
                PostMessageW(hwnd_raw as HWND, WM_CLOSE, 0, 0);
            }
        }
        let _ = tray_thread.join();
        host_res
    }
}

#[cfg(not(windows))]
mod imp {
    use anyhow::{Result, bail};

    pub fn is_running() -> bool {
        false
    }

    pub fn run_tray() -> Result<()> {
        bail!("System tray mode is currently supported on Windows.")
    }
}

pub use imp::run_tray;
pub(crate) use imp::is_running;

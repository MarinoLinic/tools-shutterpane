use image::RgbaImage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayHotkeyStatus {
    Active,
    HotkeyBlocked { snipping_tool_enabled: bool },
    TrayStopped,
}

#[derive(Clone)]
pub struct CapturedDesktop {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: RgbaImage,
}

impl CapturedDesktop {
    pub fn bounds(&self) -> (i32, i32, u32, u32) {
        (self.origin_x, self.origin_y, self.width, self.height)
    }

    pub fn synthetic(width: u32, height: u32) -> Self {
        let mut img = RgbaImage::new(width, height);
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            let grid = ((x / 64) + (y / 64)) % 2 == 0;
            let base_r = if grid { 32u8 } else { 37u8 };
            let base_g = if grid { 36u8 } else { 42u8 };
            let base_b = if grid { 46u8 } else { 54u8 };
            let grad_x = ((x * 24) / width.max(1)) as u8;
            let grad_y = ((y * 18) / height.max(1)) as u8;
            *pixel = image::Rgba([
                base_r.saturating_add(grad_x / 2),
                base_g.saturating_add(grad_y / 2),
                base_b.saturating_add(grad_x / 3),
                255,
            ]);
        }
        Self {
            origin_x: 0,
            origin_y: 0,
            width,
            height,
            pixels: img,
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::CapturedDesktop;
    use anyhow::{Context, Result, bail};
    use image::RgbaImage;
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path, ptr};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
            CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC,
            GdiFlush, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
        },
        System::Threading::GetCurrentProcessId,
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
                SetProcessDpiAwarenessContext,
            },
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                AllowSetForegroundWindow, EnumWindows, FindWindowExW, FindWindowW,
                GetForegroundWindow, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW,
                GetWindowThreadProcessId, HWND_TOPMOST, IsWindowVisible,
                SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
                SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, SW_RESTORE, SWP_NOACTIVATE,
                SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow,
                SetProcessDPIAware, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
                WDA_EXCLUDEFROMCAPTURE,
            },
        },
    };

    struct ScreenDc(HDC);
    impl Drop for ScreenDc {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    ReleaseDC(ptr::null_mut(), self.0);
                }
            }
        }
    }

    pub fn enable_dpi_awareness() {
        unsafe {
            if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
                SetProcessDPIAware();
            }
        }
    }

    pub fn system_dpi_scale() -> f32 {
        enable_dpi_awareness();
        let dpi = unsafe { GetDpiForSystem() };
        if dpi == 0 {
            1.0
        } else {
            (dpi as f32 / 96.0).max(1.0)
        }
    }

    pub fn virtual_screen_rect() -> (i32, i32, u32, u32) {
        unsafe {
            let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32;
            let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32;
            (x, y, w, h)
        }
    }

    pub fn primary_screen_rect() -> (i32, i32, u32, u32) {
        unsafe {
            let w = GetSystemMetrics(SM_CXSCREEN).max(1) as u32;
            let h = GetSystemMetrics(SM_CYSCREEN).max(1) as u32;
            (0, 0, w, h)
        }
    }

    struct DesktopDibCache {
        dc: HDC,
        bmp: HBITMAP,
        prev: HGDIOBJ,
        bits: *mut u8,
        width: u32,
        height: u32,
    }

    impl DesktopDibCache {
        fn ensure(&mut self, screen_dc: HDC, w: u32, h: u32) -> Result<(*mut u8, usize)> {
            if self.width != w || self.height != h || self.dc.is_null() || self.bmp.is_null() || self.bits.is_null() {
                self.release();
                let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
                if mem_dc.is_null() {
                    bail!("Could not create compatible GDI memory DC.");
                }
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w as i32,
                        biHeight: -(h as i32), // Top-down scanlines.
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits: *mut c_void = ptr::null_mut();
                let bmp = unsafe {
                    CreateDIBSection(screen_dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0)
                };
                if bmp.is_null() || bits.is_null() {
                    unsafe { DeleteDC(mem_dc) };
                    bail!("CreateDIBSection failed while capturing desktop.");
                }
                let prev = unsafe { SelectObject(mem_dc, bmp) };
                self.dc = mem_dc;
                self.bmp = bmp;
                self.prev = prev;
                self.bits = bits as *mut u8;
                self.width = w;
                self.height = h;
            }
            let byte_len = (w as usize)
                .checked_mul(h as usize)
                .and_then(|px| px.checked_mul(4))
                .context("Desktop capture buffer overflow.")?;
            Ok((self.bits, byte_len))
        }

        fn release(&mut self) {
            unsafe {
                if !self.dc.is_null() && !self.prev.is_null() {
                    SelectObject(self.dc, self.prev);
                }
                if !self.bmp.is_null() {
                    DeleteObject(self.bmp);
                }
                if !self.dc.is_null() {
                    DeleteDC(self.dc);
                }
            }
            self.dc = ptr::null_mut();
            self.bmp = ptr::null_mut();
            self.prev = ptr::null_mut();
            self.bits = ptr::null_mut();
            self.width = 0;
            self.height = 0;
        }
    }

    impl Drop for DesktopDibCache {
        fn drop(&mut self) {
            self.release();
        }
    }

    thread_local! {
        static DESKTOP_DIB_CACHE: std::cell::RefCell<DesktopDibCache> =
            const { std::cell::RefCell::new(DesktopDibCache {
                dc: ptr::null_mut(),
                bmp: ptr::null_mut(),
                prev: ptr::null_mut(),
                bits: ptr::null_mut(),
                width: 0,
                height: 0,
            }) };
    }

    #[inline]
    fn swizzle_bgra_to_opaque_rgba(src: &[u8], dst: &mut [u8]) {
        let (src_pairs, src_rem) = src.as_chunks::<8>();
        let (dst_pairs, dst_rem) = dst.as_chunks_mut::<8>();
        for (s, d) in src_pairs.iter().zip(dst_pairs.iter_mut()) {
            let v = u64::from_ne_bytes(*s);
            let out = (v & 0x0000_FF00_0000_FF00)
                | ((v & 0x00FF_0000_00FF_0000) >> 16)
                | ((v & 0x0000_00FF_0000_00FF) << 16)
                | 0xFF00_0000_FF00_0000;
            d.copy_from_slice(&out.to_ne_bytes());
        }
        for (s, d) in src_rem.as_chunks::<4>().0.iter().zip(dst_rem.as_chunks_mut::<4>().0.iter_mut()) {
            let v = u32::from_ne_bytes(*s);
            let out = (v & 0x0000_FF00)
                | ((v & 0x00FF_0000) >> 16)
                | ((v & 0x0000_00FF) << 16)
                | 0xFF00_0000;
            d.copy_from_slice(&out.to_ne_bytes());
        }
    }

    pub fn capture_virtual_desktop() -> Result<CapturedDesktop> {
        enable_dpi_awareness();
        let (vx, vy, vw, vh) = virtual_screen_rect();
        if vw == 0 || vh == 0 {
            bail!("Virtual desktop has zero dimensions.");
        }
        let screen_dc = ScreenDc(unsafe { GetDC(ptr::null_mut()) });
        if screen_dc.0.is_null() {
            bail!("Could not acquire Windows screen DC.");
        }
        let rgba = DESKTOP_DIB_CACHE.with(|cell| -> Result<Vec<u8>> {
            let mut cache = cell.borrow_mut();
            let (bits, byte_len) = cache.ensure(screen_dc.0, vw, vh)?;
            let ok = unsafe {
                BitBlt(
                    cache.dc,
                    0,
                    0,
                    vw as i32,
                    vh as i32,
                    screen_dc.0,
                    vx,
                    vy,
                    SRCCOPY | CAPTUREBLT,
                )
            };
            if ok == 0 {
                bail!("BitBlt failed while capturing desktop.");
            }
            // Finish the GDI write before accessing the pixels of the selected DIB.
            unsafe { GdiFlush() };
            let raw = unsafe { std::slice::from_raw_parts(bits as *const u8, byte_len) };
            let mut rgba = vec![0u8; byte_len];
            swizzle_bgra_to_opaque_rgba(raw, &mut rgba);
            Ok(rgba)
        })?;
        let pixels = RgbaImage::from_raw(vw, vh, rgba)
            .context("Constructing RgbaImage from GDI DIB failed.")?;
        Ok(CapturedDesktop {
            origin_x: vx,
            origin_y: vy,
            width: vw,
            height: vh,
            pixels,
        })
    }

    struct EnumState {
        own_pid: u32,
        titles: Vec<String>,
    }

    unsafe extern "system" fn collect_window(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let state = &mut *(lparam as *mut EnumState);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == state.own_pid {
                return 1;
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return 1;
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if copied > 0 {
                let title = String::from_utf16_lossy(&buf[..copied as usize])
                    .trim()
                    .to_string();
                if !title.is_empty() && !state.titles.contains(&title) {
                    state.titles.push(title);
                }
            }
            1
        }
    }

    pub fn visible_window_titles() -> Vec<String> {
        let mut state = EnumState {
            own_pid: unsafe { GetCurrentProcessId() },
            titles: Vec::new(),
        };
        unsafe {
            EnumWindows(Some(collect_window), (&mut state as *mut EnumState) as LPARAM);
        }
        state.titles.sort_by_key(|t| t.to_lowercase());
        state.titles
    }

    pub fn exclude_window_from_capture_by_title(title: &str) -> bool {
        let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let hwnd = FindWindowW(ptr::null(), wide.as_ptr());
            if hwnd.is_null() {
                return false;
            }
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0
        }
    }

    fn owned_window(title: &str) -> HWND {
        let title = wide(title);
        let mut hwnd = ptr::null_mut();
        unsafe {
            loop {
                hwnd = FindWindowExW(ptr::null_mut(), hwnd, ptr::null(), title.as_ptr());
                if hwnd.is_null() {
                    return hwnd;
                }
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid == GetCurrentProcessId() {
                    return hwnd;
                }
            }
        }
    }

    pub fn position_capture_overlay(title: &str, x: i32, y: i32, w: u32, h: u32) -> bool {
        let hwnd = owned_window(title);
        unsafe {
            if hwnd.is_null() {
                return false;
            }
            // Align the client pixels with the desktop, even when the window
            // manager reserves a one-pixel top edge for a borderless shadow.
            use windows_sys::Win32::{
                Foundation::{POINT, RECT},
                Graphics::Gdi::ClientToScreen,
                UI::WindowsAndMessaging::GetWindowRect,
            };
            let mut outer = RECT::default();
            let mut origin = POINT::default();
            let (left, top) = if GetWindowRect(hwnd, &mut outer) != 0
                && ClientToScreen(hwnd, &mut origin) != 0
            {
                (x - (origin.x - outer.left), y - (origin.y - outer.top))
            } else {
                (x, y)
            };
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                left,
                top,
                w as i32,
                h as i32,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            ) != 0
        }
    }

    pub fn show_capture_overlay(title: &str) {
        let hwnd = owned_window(title);
        unsafe {
            if hwnd.is_null() {
                return;
            }
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
            );
            if GetForegroundWindow() != hwnd {
                SetForegroundWindow(hwnd);
            }
        }
    }

    pub fn hide_owned_window(title: &str) {
        let hwnd = owned_window(title);
        unsafe {
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    pub fn show_window_by_title(title: &str) -> bool {
        let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let hwnd = FindWindowW(ptr::null(), wide.as_ptr());
            if hwnd.is_null() {
                return false;
            }
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
            true
        }
    }

    pub fn flush_desktop_composition() {
        unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() };
    }

    // Four nonactivating panes leave a real hole in the desktop. They never
    // cover the recorded pixels, even for capture APIs that include overlays.
    pub struct RecordingShade(Vec<HWND>);

    impl RecordingShade {
        pub fn show(region: crate::annotations::SelectionRect) -> Option<Self> {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let (x, y, w, h) = virtual_screen_rect();
            let right = x + w as i32;
            let bottom = y + h as i32;
            let mut shade = Self(Vec::with_capacity(4));
            use windows_sys::Win32::{
                Graphics::Gdi::{BLACK_BRUSH, GetStockObject},
                System::LibraryLoader::GetModuleHandleW,
            };
            // STATIC's SS_BLACKRECT follows the Windows theme and can lighten
            // dark apps. Use a constant black brush with per-window opacity.
            let name = windows_sys::core::w!("ShutterpaneRecordingShade");
            let instance = unsafe { GetModuleHandleW(ptr::null()) };
            static REGISTERED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if !*REGISTERED.get_or_init(|| unsafe {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(DefWindowProcW),
                    hInstance: instance,
                    hbrBackground: GetStockObject(BLACK_BRUSH),
                    lpszClassName: name,
                    ..std::mem::zeroed()
                }) != 0
            }) {
                return None;
            }
            for (l, t, r, b) in [
                (x, y, right, region.y),
                (x, region.bottom(), right, bottom),
                (x, region.y, region.x, region.bottom()),
                (region.right(), region.y, right, region.bottom()),
            ] {
                if r <= l || b <= t { continue; }
                unsafe {
                    let pane = CreateWindowExW(
                        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                        name, windows_sys::core::w!("Shutterpane Shade"),
                        WS_POPUP, l, t, r - l, b - t,
                        ptr::null_mut(), ptr::null_mut(), instance, ptr::null(),
                    );
                    if pane.is_null() { return None; }
                    shade.0.push(pane);
                    if SetLayeredWindowAttributes(pane, 0, 130, LWA_ALPHA) == 0
                        || SetWindowPos(pane, HWND_TOPMOST, l, t, r - l, b - t,
                            SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOOWNERZORDER) == 0
                    {
                        return None;
                    }
                }
            }
            Some(shade)
        }
    }

    impl Drop for RecordingShade {
        fn drop(&mut self) {
            for hwnd in self.0.drain(..) {
                unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd); }
            }
        }
    }

    pub fn open_path(path: &Path) -> Result<()> {
        anyhow::ensure!(!path.as_os_str().is_empty(), "Missing capture path");
        let path = std::path::absolute(path)?;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let code = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                ptr::null(),
                wide.as_ptr(),
                ptr::null(),
                ptr::null(),
                1,
            )
        };
        anyhow::ensure!(code as usize > 32, "Could not open {}", path.display());
        Ok(())
    }

    pub fn reveal_in_explorer(path: &Path) -> Result<()> {
        if path.is_dir() {
            return open_path(path);
        }
        use windows_sys::Win32::{
            System::Com::{CoInitialize, CoUninitialize},
            UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems},
        };
        anyhow::ensure!(path.is_file(), "Cannot find saved file {}", path.display());
        let file = std::path::absolute(path)?;
        let wide: Vec<u16> = file.as_os_str().encode_wide().chain(Some(0)).collect();
        // Pass a shell item, never a command-line string containing /select,.
        let selected = unsafe {
            let init = CoInitialize(ptr::null());
            let item = ILCreateFromPathW(wide.as_ptr());
            let ok = !item.is_null() && SHOpenFolderAndSelectItems(item, 0, ptr::null(), 0) >= 0;
            if !item.is_null() { ILFree(item); }
            if init >= 0 { CoUninitialize(); }
            ok
        };
        if selected { Ok(()) } else { open_path(file.parent().context("Missing capture folder")?) }
    }

    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_VALUE: &str = "Shutterpane";
    const KB_SUBKEY: &str = r"Control Panel\Keyboard";
    const SNIP_VALUE: &str = "PrintScreenKeyForSnippingEnabled";
    pub(crate) const WM_APP_RECLAIM_HOTKEY: u32 = 0x0400 + 2; // WM_USER + 2
    pub(crate) const WM_APP_QUERY_HOTKEY: u32 = 0x0400 + 3; // WM_USER + 3
    pub(crate) const WM_APP_HUB_CAPTURE: u32 = 0x0400 + 4; // WM_USER + 4

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn legacy_startup_shortcut() -> Option<std::path::PathBuf> {
        std::env::var_os("APPDATA").map(|appdata| {
            std::path::PathBuf::from(appdata)
                .join(r"Microsoft\Windows\Start Menu\Programs\Startup\Shutterpane.lnk")
        })
    }

    fn reg_has_run_value() -> bool {
        use windows_sys::Win32::System::Registry::*;
        let subkey = wide(RUN_SUBKEY);
        let value = wide(RUN_VALUE);
        let mut hkey: HKEY = ptr::null_mut();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0
            {
                return false;
            }
            let mut kind: u32 = 0;
            let mut size: u32 = 0;
            let status = RegQueryValueExW(
                hkey,
                value.as_ptr(),
                ptr::null(),
                &mut kind,
                ptr::null_mut(),
                &mut size,
            );
            RegCloseKey(hkey);
            status == 0 && size > 0
        }
    }

    pub fn is_run_at_startup_enabled() -> bool {
        reg_has_run_value() || legacy_startup_shortcut().is_some_and(|p| p.is_file())
    }

    pub fn set_run_at_startup(enabled: bool) -> Result<()> {
        use windows_sys::Win32::System::Registry::*;
        let subkey = wide(RUN_SUBKEY);
        let value = wide(RUN_VALUE);
        let mut hkey: HKEY = ptr::null_mut();
        unsafe {
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            );
            anyhow::ensure!(status == 0, "Could not open Windows startup registry key (error {status}).");
            let op_status = if enabled {
                let exe = std::env::current_exe().context("Locate Shutterpane executable")?;
                let cmd = wide(&format!("\"{}\" --tray", exe.display()));
                let byte_len = (cmd.len() * 2) as u32;
                RegSetValueExW(
                    hkey,
                    value.as_ptr(),
                    0,
                    REG_SZ,
                    cmd.as_ptr() as *const u8,
                    byte_len,
                )
            } else {
                let del = RegDeleteValueW(hkey, value.as_ptr());
                // ERROR_FILE_NOT_FOUND (2) is fine when removing.
                if del == 2 { 0 } else { del }
            };
            RegCloseKey(hkey);
            anyhow::ensure!(op_status == 0, "Could not update Windows startup setting (error {op_status}).");
        }
        // Clean up any legacy Startup shortcut so Shutterpane never double-launches.
        if let Some(shortcut) = legacy_startup_shortcut()
            && shortcut.is_file()
        {
            let _ = std::fs::remove_file(shortcut);
        }
        Ok(())
    }

    pub fn is_snipping_tool_claiming_print_screen() -> bool {
        use windows_sys::Win32::System::Registry::*;
        let subkey = wide(KB_SUBKEY);
        let value = wide(SNIP_VALUE);
        let mut hkey: HKEY = ptr::null_mut();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0
            {
                return false;
            }
            let mut kind: u32 = 0;
            let mut data: u32 = 0;
            let mut size: u32 = core::mem::size_of::<u32>() as u32;
            let status = RegQueryValueExW(
                hkey,
                value.as_ptr(),
                ptr::null(),
                &mut kind,
                (&mut data as *mut u32) as *mut u8,
                &mut size,
            );
            RegCloseKey(hkey);
            status == 0 && kind == REG_DWORD && data != 0
        }
    }

    pub fn claim_print_screen_from_snipping_tool() -> Result<()> {
        use windows_sys::Win32::System::Registry::*;
        let subkey = wide(KB_SUBKEY);
        let value = wide(SNIP_VALUE);
        let mut hkey: HKEY = ptr::null_mut();
        unsafe {
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            );
            anyhow::ensure!(status == 0, "Could not open keyboard registry key (error {status}).");
            let data: u32 = 0;
            let set = RegSetValueExW(
                hkey,
                value.as_ptr(),
                0,
                REG_DWORD,
                (&data as *const u32) as *const u8,
                core::mem::size_of::<u32>() as u32,
            );
            RegCloseKey(hkey);
            anyhow::ensure!(set == 0, "Could not update Print Screen setting (error {set}).");
        }
        notify_tray_reclaim_hotkey();
        Ok(())
    }

    pub fn notify_tray_reclaim_hotkey() {
        let cls = wide("ShutterpaneTrayWindowClass");
        let title = wide("Shutterpane Tray");
        unsafe {
            let hwnd = FindWindowW(cls.as_ptr(), title.as_ptr());
            if !hwnd.is_null() {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    hwnd,
                    WM_APP_RECLAIM_HOTKEY,
                    0,
                    0,
                );
            }
        }
    }

    pub fn request_tray_hub_capture(pid: u32, seq: u32) -> bool {
        let cls = wide("ShutterpaneTrayWindowClass");
        let title = wide("Shutterpane Tray");
        unsafe {
            let hwnd = FindWindowW(cls.as_ptr(), title.as_ptr());
            if hwnd.is_null() {
                return false;
            }
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                hwnd,
                WM_APP_HUB_CAPTURE,
                pid as usize,
                seq as isize,
            ) != 0
        }
    }

    pub fn allow_tray_capture_focus() {
        let cls = wide("ShutterpaneTrayWindowClass");
        let title = wide("Shutterpane Tray");
        unsafe {
            let hwnd = FindWindowW(cls.as_ptr(), title.as_ptr());
            let mut pid = 0;
            if !hwnd.is_null() && GetWindowThreadProcessId(hwnd, &mut pid) != 0 {
                AllowSetForegroundWindow(pid);
            }
        }
    }

    pub fn tray_hotkey_status() -> super::TrayHotkeyStatus {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW};
        let cls = wide("ShutterpaneTrayWindowClass");
        let title = wide("Shutterpane Tray");
        unsafe {
            let hwnd = FindWindowW(cls.as_ptr(), title.as_ptr());
            if hwnd.is_null() {
                return super::TrayHotkeyStatus::TrayStopped;
            }
            let mut result: usize = 0;
            let ok = SendMessageTimeoutW(
                hwnd,
                WM_APP_QUERY_HOTKEY,
                0,
                0,
                SMTO_ABORTIFHUNG,
                200,
                &mut result,
            );
            if ok != 0 && result == 1 {
                super::TrayHotkeyStatus::Active
            } else {
                super::TrayHotkeyStatus::HotkeyBlocked {
                    snipping_tool_enabled: is_snipping_tool_claiming_print_screen(),
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::CapturedDesktop;
    use anyhow::{Result, bail};
    use std::{path::Path, process::Command};

    pub struct RecordingShade;
    impl RecordingShade {
        pub fn show(_: crate::annotations::SelectionRect) -> Option<Self> { None }
    }

    pub fn enable_dpi_awareness() {}

    pub fn system_dpi_scale() -> f32 {
        1.0
    }

    pub fn virtual_screen_rect() -> (i32, i32, u32, u32) {
        (0, 0, 1920, 1080)
    }

    pub fn primary_screen_rect() -> (i32, i32, u32, u32) {
        (0, 0, 1920, 1080)
    }

    pub fn capture_virtual_desktop() -> Result<CapturedDesktop> {
        bail!("Interactive desktop capture is currently supported on Windows.")
    }

    pub fn visible_window_titles() -> Vec<String> {
        Vec::new()
    }

    pub fn exclude_window_from_capture_by_title(_title: &str) -> bool {
        false
    }

    pub fn position_capture_overlay(_title: &str, _x: i32, _y: i32, _w: u32, _h: u32) -> bool {
        true
    }

    pub fn show_capture_overlay(_title: &str) {}

    pub fn hide_owned_window(_title: &str) {}

    pub fn show_window_by_title(_title: &str) -> bool {
        false
    }

    pub fn flush_desktop_composition() {}

    pub fn open_path(path: &Path) -> Result<()> {
        #[cfg(target_os = "macos")]
        Command::new("open").arg(path).spawn()?;
        #[cfg(all(unix, not(target_os = "macos")))]
        Command::new("xdg-open").arg(path).spawn()?;
        Ok(())
    }

    pub fn reveal_in_explorer(path: &Path) -> Result<()> {
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        open_path(dir)
    }

    pub fn is_run_at_startup_enabled() -> bool {
        false
    }

    pub fn set_run_at_startup(_enabled: bool) -> Result<()> {
        Ok(())
    }

    pub fn is_snipping_tool_claiming_print_screen() -> bool {
        false
    }

    pub fn claim_print_screen_from_snipping_tool() -> Result<()> {
        Ok(())
    }

    pub fn notify_tray_reclaim_hotkey() {}

    pub fn request_tray_hub_capture(_pid: u32, _seq: u32) -> bool {
        false
    }

    pub fn allow_tray_capture_focus() {}

    pub fn tray_hotkey_status() -> super::TrayHotkeyStatus {
        super::TrayHotkeyStatus::TrayStopped
    }
}

pub use imp::{
    RecordingShade, allow_tray_capture_focus, capture_virtual_desktop, claim_print_screen_from_snipping_tool,
    enable_dpi_awareness, exclude_window_from_capture_by_title, flush_desktop_composition,
    hide_owned_window, is_run_at_startup_enabled, is_snipping_tool_claiming_print_screen,
    notify_tray_reclaim_hotkey, open_path, position_capture_overlay, primary_screen_rect,
    request_tray_hub_capture, reveal_in_explorer, set_run_at_startup, show_capture_overlay,
    show_window_by_title, system_dpi_scale, tray_hotkey_status, virtual_screen_rect,
    visible_window_titles,
};

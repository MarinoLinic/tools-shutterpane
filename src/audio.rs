#[cfg(windows)]
mod imp {
    use crate::recorder_bridge::{AudioDevice, AudioDeviceList};
    use anyhow::{Context, Result, bail};
    use std::{
        ffi::c_void,
        fs::{self, File, OpenOptions},
        io::{BufWriter, Seek, SeekFrom, Write},
        mem,
        path::Path,
        ptr,
        thread,
        time::Duration,
    };

    const COINIT_MULTITHREADED: u32 = 0;
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106_u32 as i32;
    const CLSCTX_ALL: u32 = 23;
    const DEVICE_STATE_ACTIVE: u32 = 1;
    const FLOW_RENDER: i32 = 0;
    const FLOW_CAPTURE: i32 = 1;
    const ROLE_CONSOLE: i32 = 0;
    const STGM_READ: u32 = 0;
    const VT_LPWSTR: u16 = 31;
    const AUDCLNT_SHAREMODE_SHARED: i32 = 0;
    const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
    const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
    const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
    const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 2;
    const AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR: u32 = 4;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const SAMPLE_RATE: u32 = 48_000;
    const CHANNELS: u16 = 2;
    const BITS_PER_SAMPLE: u16 = 16;
    const BLOCK_ALIGN: u16 = 4;
    const BYTE_RATE: u32 = SAMPLE_RATE * BLOCK_ALIGN as u32;
    const MAX_WAV_DATA: u64 = (u32::MAX - 44) as u64;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid {
        data1: 0xBCDE_0395,
        data2: 0xE52F,
        data3: 0x467C,
        data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
    };
    const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid {
        data1: 0xA956_64D2,
        data2: 0x9614,
        data3: 0x4F35,
        data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
    };
    const IID_IAUDIO_CLIENT: Guid = Guid {
        data1: 0x1CB9_AD4C,
        data2: 0xDBFA,
        data3: 0x4C32,
        data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
    };
    const IID_IAUDIO_CAPTURE_CLIENT: Guid = Guid {
        data1: 0xC8AD_BD64,
        data2: 0xE71E,
        data3: 0x48A0,
        data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
    };

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PropertyKey {
        fmtid: Guid,
        pid: u32,
    }

    const PKEY_DEVICE_FRIENDLY_NAME: PropertyKey = PropertyKey {
        fmtid: Guid {
            data1: 0xA45C_254E,
            data2: 0xDF1C,
            data3: 0x4EFD,
            data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
        },
        pid: 14,
    };

    #[repr(C)]
    struct PropVariant {
        vt: u16,
        reserved1: u16,
        reserved2: u16,
        reserved3: u16,
        ptr: *mut c_void,
        ptr2: *mut c_void,
    }

    #[repr(C)]
    struct WaveFormatEx {
        w_format_tag: u16,
        n_channels: u16,
        n_samples_per_sec: u32,
        n_avg_bytes_per_sec: u32,
        n_block_align: u16,
        w_bits_per_sample: u16,
        cb_size: u16,
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
        fn CoTaskMemFree(pv: *mut c_void);
        fn PropVariantClear(pvar: *mut PropVariant) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceCounter(lp_performance_count: *mut i64) -> i32;
        fn QueryPerformanceFrequency(lp_frequency: *mut i64) -> i32;
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut c_void;
        fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    struct ComInit(bool);
    impl ComInit {
        fn new() -> Result<Self> {
            let hr = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED) };
            if hr >= 0 {
                Ok(Self(true))
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self(false))
            } else {
                bail!("CoInitializeEx failed (HRESULT 0x{:08X})", hr as u32);
            }
        }
    }
    impl Drop for ComInit {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct ComPtr(*mut c_void);
    impl ComPtr {
        #[inline]
        unsafe fn vtable_slot(&self, index: usize) -> *const c_void {
            unsafe {
                let vt = *(self.0 as *const *const *const c_void);
                *vt.add(index)
            }
        }
    }
    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                        mem::transmute(self.vtable_slot(2));
                    release(self.0);
                }
            }
        }
    }

    struct OwnerHandle(*mut c_void);
    impl OwnerHandle {
        fn open(pid: u32) -> Result<Self> {
            let h = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
            if h.is_null() {
                bail!("Could not open owner process {pid}.");
            }
            Ok(Self(h))
        }
        fn has_exited(&self) -> bool {
            unsafe { WaitForSingleObject(self.0, 0) != WAIT_TIMEOUT }
        }
    }
    impl Drop for OwnerHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    struct PropVariantGuard(PropVariant);
    impl Drop for PropVariantGuard {
        fn drop(&mut self) {
            unsafe {
                PropVariantClear(&mut self.0);
            }
        }
    }

    fn create_enumerator() -> Result<ComPtr> {
        let mut raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut raw,
            )
        };
        if hr < 0 || raw.is_null() {
            bail!("Failed to create Windows MMDeviceEnumerator (0x{:08X}).", hr as u32);
        }
        Ok(ComPtr(raw))
    }

    unsafe fn enum_audio_endpoints(enumerator: &ComPtr, flow: i32) -> Result<ComPtr> {
        type Fn = unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32;
        let f: Fn = unsafe { mem::transmute(enumerator.vtable_slot(3)) };
        let mut out: *mut c_void = ptr::null_mut();
        let hr = unsafe { f(enumerator.0, flow, DEVICE_STATE_ACTIVE, &mut out) };
        if hr < 0 || out.is_null() {
            bail!("EnumAudioEndpoints failed (0x{:08X}).", hr as u32);
        }
        Ok(ComPtr(out))
    }

    unsafe fn get_default_endpoint(enumerator: &ComPtr, flow: i32) -> Result<ComPtr> {
        type Fn = unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32;
        let f: Fn = unsafe { mem::transmute(enumerator.vtable_slot(4)) };
        let mut out: *mut c_void = ptr::null_mut();
        let hr = unsafe { f(enumerator.0, flow, ROLE_CONSOLE, &mut out) };
        if hr < 0 || out.is_null() {
            bail!("GetDefaultAudioEndpoint failed (0x{:08X}).", hr as u32);
        }
        Ok(ComPtr(out))
    }

    unsafe fn get_device_by_id(enumerator: &ComPtr, id: &str) -> Result<ComPtr> {
        type Fn = unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> i32;
        let f: Fn = unsafe { mem::transmute(enumerator.vtable_slot(5)) };
        let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
        let mut out: *mut c_void = ptr::null_mut();
        let hr = unsafe { f(enumerator.0, wide.as_ptr(), &mut out) };
        if hr < 0 || out.is_null() {
            bail!("GetDevice failed (0x{:08X}).", hr as u32);
        }
        Ok(ComPtr(out))
    }

    unsafe fn collection_count(collection: &ComPtr) -> Result<u32> {
        type Fn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
        let f: Fn = unsafe { mem::transmute(collection.vtable_slot(3)) };
        let mut count = 0u32;
        let hr = unsafe { f(collection.0, &mut count) };
        if hr < 0 {
            bail!("IMMDeviceCollection::GetCount failed (0x{:08X}).", hr as u32);
        }
        Ok(count)
    }

    unsafe fn collection_item(collection: &ComPtr, index: u32) -> Result<ComPtr> {
        type Fn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
        let f: Fn = unsafe { mem::transmute(collection.vtable_slot(4)) };
        let mut out: *mut c_void = ptr::null_mut();
        let hr = unsafe { f(collection.0, index, &mut out) };
        if hr < 0 || out.is_null() {
            bail!("IMMDeviceCollection::Item failed (0x{:08X}).", hr as u32);
        }
        Ok(ComPtr(out))
    }

    unsafe fn device_activate(device: &ComPtr, iid: &Guid) -> Result<ComPtr> {
        type Fn = unsafe extern "system" fn(
            *mut c_void,
            *const Guid,
            u32,
            *mut c_void,
            *mut *mut c_void,
        ) -> i32;
        let f: Fn = unsafe { mem::transmute(device.vtable_slot(3)) };
        let mut out: *mut c_void = ptr::null_mut();
        let hr = unsafe { f(device.0, iid, CLSCTX_ALL, ptr::null_mut(), &mut out) };
        if hr < 0 || out.is_null() {
            bail!("IMMDevice::Activate failed (0x{:08X}).", hr as u32);
        }
        Ok(ComPtr(out))
    }

    unsafe fn device_open_property_store(device: &ComPtr) -> Result<ComPtr> {
        type Fn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
        let f: Fn = unsafe { mem::transmute(device.vtable_slot(4)) };
        let mut out: *mut c_void = ptr::null_mut();
        let hr = unsafe { f(device.0, STGM_READ, &mut out) };
        if hr < 0 || out.is_null() {
            bail!("IMMDevice::OpenPropertyStore failed (0x{:08X}).", hr as u32);
        }
        Ok(ComPtr(out))
    }

    unsafe fn utf16_ptr_to_string(ptr_w: *const u16) -> String {
        if ptr_w.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        unsafe {
            while *ptr_w.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr_w, len);
            String::from_utf16_lossy(slice)
        }
    }

    unsafe fn device_get_id(device: &ComPtr) -> Result<String> {
        type Fn = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32;
        let f: Fn = unsafe { mem::transmute(device.vtable_slot(5)) };
        let mut raw: *mut u16 = ptr::null_mut();
        let hr = unsafe { f(device.0, &mut raw) };
        if hr < 0 || raw.is_null() {
            bail!("IMMDevice::GetId failed (0x{:08X}).", hr as u32);
        }
        let s = unsafe { utf16_ptr_to_string(raw) };
        unsafe { CoTaskMemFree(raw as *mut c_void) };
        Ok(s)
    }

    unsafe fn read_friendly_name(device: &ComPtr, fallback_id: &str) -> String {
        let Ok(store) = (unsafe { device_open_property_store(device) }) else {
            return fallback_id.to_string();
        };
        type Fn = unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut PropVariant) -> i32;
        let f: Fn = unsafe { mem::transmute(store.vtable_slot(5)) };
        let mut pv = PropVariantGuard(PropVariant {
            vt: 0,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            ptr: ptr::null_mut(),
            ptr2: ptr::null_mut(),
        });
        let hr = unsafe { f(store.0, &PKEY_DEVICE_FRIENDLY_NAME, &mut pv.0) };
        if hr >= 0 && pv.0.vt == VT_LPWSTR && !pv.0.ptr.is_null() {
            let name = unsafe { utf16_ptr_to_string(pv.0.ptr as *const u16) };
            if !name.is_empty() {
                return name;
            }
        }
        fallback_id.to_string()
    }

    fn enumerate_flow(enumerator: &ComPtr, flow: i32) -> Result<Vec<AudioDevice>> {
        let default_id = unsafe { get_default_endpoint(enumerator, flow) }
            .ok()
            .and_then(|d| unsafe { device_get_id(&d).ok() });
        let collection = unsafe { enum_audio_endpoints(enumerator, flow) }?;
        let count = unsafe { collection_count(&collection) }?;
        let mut list = Vec::with_capacity(count as usize);
        for i in 0..count {
            let item = unsafe { collection_item(&collection, i) }?;
            let id = unsafe { device_get_id(&item) }?;
            if id.is_empty() {
                continue;
            }
            let name = unsafe { read_friendly_name(&item, &id) };
            let is_default = default_id
                .as_deref()
                .is_some_and(|def| id.eq_ignore_ascii_case(def));
            list.push(AudioDevice {
                id,
                name,
                is_default,
            });
        }
        Ok(list)
    }

    fn resolve_device(enumerator: &ComPtr, flow: i32, spec: Option<&str>) -> Result<ComPtr> {
        let kind = if flow == FLOW_RENDER { "playback" } else { "microphone" };
        let Some(raw) = spec.map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default")) else {
            return unsafe { get_default_endpoint(enumerator, flow) }
                .with_context(|| format!("No default Windows {kind} device is available."));
        };
        if let Ok(by_id) = unsafe { get_device_by_id(enumerator, raw) } {
            return Ok(by_id);
        }
        let active = enumerate_flow(enumerator, flow)?;
        let exact = active
            .iter()
            .find(|d| d.name.eq_ignore_ascii_case(raw))
            .map(|d| d.id.as_str());
        let chosen = if exact.is_some() {
            exact
        } else {
            let needle = raw.to_lowercase();
            let mut hits = active
                .iter()
                .filter(|d| d.name.to_lowercase().contains(&needle))
                .map(|d| d.id.as_str());
            let first = hits.next();
            if hits.next().is_some() { None } else { first }
        };
        if let Some(id) = chosen {
            return unsafe { get_device_by_id(enumerator, id) };
        }
        bail!(
            "Selected {kind} device \"{raw}\" was not found among active Windows devices. \
             Pick another device or switch back to Windows default."
        );
    }

    unsafe fn audio_client_initialize(client: &ComPtr, loopback: bool) -> Result<()> {
        type Fn = unsafe extern "system" fn(
            *mut c_void,
            i32,
            u32,
            i64,
            i64,
            *const WaveFormatEx,
            *const Guid,
        ) -> i32;
        let f: Fn = unsafe { mem::transmute(client.vtable_slot(3)) };
        let fmt = WaveFormatEx {
            w_format_tag: 1,
            n_channels: CHANNELS,
            n_samples_per_sec: SAMPLE_RATE,
            n_avg_bytes_per_sec: BYTE_RATE,
            n_block_align: BLOCK_ALIGN,
            w_bits_per_sample: BITS_PER_SAMPLE,
            cb_size: 0,
        };
        let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if loopback {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        let hr = unsafe {
            f(
                client.0,
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                1_000_000,
                0,
                &fmt,
                ptr::null(),
            )
        };
        if hr < 0 {
            bail!("IAudioClient::Initialize failed (0x{:08X}).", hr as u32);
        }
        Ok(())
    }

    unsafe fn audio_client_start(client: &ComPtr) -> Result<()> {
        type Fn = unsafe extern "system" fn(*mut c_void) -> i32;
        let f: Fn = unsafe { mem::transmute(client.vtable_slot(10)) };
        let hr = unsafe { f(client.0) };
        if hr < 0 {
            bail!("IAudioClient::Start failed (0x{:08X}).", hr as u32);
        }
        Ok(())
    }

    unsafe fn audio_client_stop(client: &ComPtr) {
        type Fn = unsafe extern "system" fn(*mut c_void) -> i32;
        let f: Fn = unsafe { mem::transmute(client.vtable_slot(11)) };
        unsafe { f(client.0) };
    }

    unsafe fn audio_client_get_service(client: &ComPtr, iid: &Guid) -> Result<ComPtr> {
        type Fn = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
        let f: Fn = unsafe { mem::transmute(client.vtable_slot(14)) };
        let mut out: *mut c_void = ptr::null_mut();
        let hr = unsafe { f(client.0, iid, &mut out) };
        if hr < 0 || out.is_null() {
            bail!("IAudioClient::GetService failed (0x{:08X}).", hr as u32);
        }
        Ok(ComPtr(out))
    }

    unsafe fn capture_get_next_packet_size(packets: &ComPtr) -> Result<u32> {
        type Fn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
        let f: Fn = unsafe { mem::transmute(packets.vtable_slot(5)) };
        let mut frames = 0u32;
        let hr = unsafe { f(packets.0, &mut frames) };
        if hr < 0 {
            bail!("IAudioCaptureClient::GetNextPacketSize failed (0x{:08X}).", hr as u32);
        }
        Ok(frames)
    }

    unsafe fn capture_get_buffer(packets: &ComPtr) -> Result<(*mut u8, u32, u32, u64)> {
        type Fn = unsafe extern "system" fn(
            *mut c_void,
            *mut *mut u8,
            *mut u32,
            *mut u32,
            *mut u64,
            *mut u64,
        ) -> i32;
        let f: Fn = unsafe { mem::transmute(packets.vtable_slot(3)) };
        let mut data: *mut u8 = ptr::null_mut();
        let mut frames = 0u32;
        let mut flags = 0u32;
        let mut pos = 0u64;
        let mut qpc = 0u64;
        let hr = unsafe { f(packets.0, &mut data, &mut frames, &mut flags, &mut pos, &mut qpc) };
        if hr < 0 {
            bail!("IAudioCaptureClient::GetBuffer failed (0x{:08X}).", hr as u32);
        }
        Ok((data, frames, flags, qpc))
    }

    unsafe fn capture_release_buffer(packets: &ComPtr, frames: u32) {
        type Fn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
        let f: Fn = unsafe { mem::transmute(packets.vtable_slot(4)) };
        unsafe { f(packets.0, frames) };
    }

    fn qpc_freq() -> f64 {
        let mut freq = 0i64;
        unsafe { QueryPerformanceFrequency(&mut freq) };
        freq.max(1) as f64
    }

    fn qpc_now(freq: f64) -> f64 {
        let mut count = 0i64;
        unsafe { QueryPerformanceCounter(&mut count) };
        count as f64 / freq
    }

    struct WavEndpoint {
        is_loopback: bool,
        client: ComPtr,
        packets: ComPtr,
        writer: Option<BufWriter<File>>,
        frames_written: u64,
        started: bool,
        zeros: [u8; 8192],
    }

    impl WavEndpoint {
        fn open(
            enumerator: &ComPtr,
            loopback: bool,
            path: &Path,
            device_spec: Option<&str>,
        ) -> Result<Self> {
            let flow = if loopback { FLOW_RENDER } else { FLOW_CAPTURE };
            let device = resolve_device(enumerator, flow, device_spec)?;
            let client = unsafe { device_activate(&device, &IID_IAUDIO_CLIENT) }?;
            unsafe { audio_client_initialize(&client, loopback) }?;
            let packets = unsafe { audio_client_get_service(&client, &IID_IAUDIO_CAPTURE_CLIENT) }?;
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .with_context(|| format!("create WAV {}", path.display()))?;
            let mut writer = BufWriter::with_capacity(64 * 1024, file);
            let mut header = [0u8; 44];
            header[0..4].copy_from_slice(b"RIFF");
            header[8..16].copy_from_slice(b"WAVEfmt ");
            header[16..20].copy_from_slice(&16u32.to_le_bytes());
            header[20..22].copy_from_slice(&1u16.to_le_bytes());
            header[22..24].copy_from_slice(&CHANNELS.to_le_bytes());
            header[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
            header[28..32].copy_from_slice(&BYTE_RATE.to_le_bytes());
            header[32..34].copy_from_slice(&BLOCK_ALIGN.to_le_bytes());
            header[34..36].copy_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
            header[36..40].copy_from_slice(b"data");
            writer.write_all(&header)?;
            Ok(Self {
                is_loopback: loopback,
                client,
                packets,
                writer: Some(writer),
                frames_written: 0,
                started: false,
                zeros: [0u8; 8192],
            })
        }

        fn start(&mut self) -> Result<()> {
            unsafe { audio_client_start(&self.client) }?;
            self.started = true;
            Ok(())
        }

        fn pad(&mut self, target: u64) -> Result<()> {
            if target.saturating_mul(BLOCK_ALIGN as u64) > MAX_WAV_DATA {
                bail!("Audio WAV exceeds 4 GB; stop sooner.");
            }
            let Some(writer) = self.writer.as_mut() else {
                return Ok(());
            };
            let max_chunk_frames = (self.zeros.len() / BLOCK_ALIGN as usize) as u64;
            while self.frames_written < target {
                let count = (target - self.frames_written).min(max_chunk_frames);
                let byte_len = count as usize * BLOCK_ALIGN as usize;
                writer.write_all(&self.zeros[..byte_len])?;
                self.frames_written += count;
            }
            Ok(())
        }

        fn drain(&mut self, epoch: f64, muted: bool) -> Result<()> {
            let mut next = unsafe { capture_get_next_packet_size(&self.packets) }?;
            while next != 0 {
                let (data, frames, flags, qpc) = unsafe { capture_get_buffer(&self.packets) }?;
                let res = (|| -> Result<()> {
                    let target = ((qpc as f64 / 10_000_000.0 - epoch) * SAMPLE_RATE as f64)
                        .round()
                        .max(0.0) as u64;
                    if (flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR) == 0
                        && target > self.frames_written + 480
                    {
                        self.pad(target)?;
                    }
                    if muted || (flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0 || data.is_null() {
                        self.pad(self.frames_written + frames as u64)?;
                    } else {
                        let new_frames = self.frames_written + frames as u64;
                        if new_frames.saturating_mul(BLOCK_ALIGN as u64) > MAX_WAV_DATA {
                            bail!("Audio WAV exceeds 4 GB; stop sooner.");
                        }
                        let byte_len = frames as usize * BLOCK_ALIGN as usize;
                        let bytes = unsafe { std::slice::from_raw_parts(data, byte_len) };
                        if let Some(writer) = self.writer.as_mut() {
                            writer.write_all(bytes)?;
                        }
                        self.frames_written = new_frames;
                    }
                    Ok(())
                })();
                unsafe { capture_release_buffer(&self.packets, frames) };
                res?;
                next = unsafe { capture_get_next_packet_size(&self.packets) }?;
            }
            Ok(())
        }

        fn finish(&mut self, seconds: f64) -> Result<()> {
            let target = (seconds.max(0.0) * SAMPLE_RATE as f64).ceil() as u64;
            self.pad(target)
        }
    }

    impl Drop for WavEndpoint {
        fn drop(&mut self) {
            if self.started {
                unsafe { audio_client_stop(&self.client) };
            }
            if let Some(mut writer) = self.writer.take() {
                let _ = writer.flush();
                let data_bytes = self.frames_written.saturating_mul(BLOCK_ALIGN as u64);
                let riff_size = (data_bytes + 36).min(u32::MAX as u64) as u32;
                let data_size = data_bytes.min(u32::MAX as u64) as u32;
                if writer.seek(SeekFrom::Start(4)).is_ok() {
                    let _ = writer.write_all(&riff_size.to_le_bytes());
                }
                if writer.seek(SeekFrom::Start(40)).is_ok() {
                    let _ = writer.write_all(&data_size.to_le_bytes());
                }
                let _ = writer.flush();
            }
        }
    }

    pub fn list_audio_devices() -> Result<AudioDeviceList> {
        let _com = ComInit::new()?;
        let enumerator = create_enumerator()?;
        let microphones = enumerate_flow(&enumerator, FLOW_CAPTURE)?;
        let outputs = enumerate_flow(&enumerator, FLOW_RENDER)?;
        Ok(AudioDeviceList {
            microphones,
            outputs,
        })
    }

    pub fn run_capture_audio(
        work: &Path,
        mode: &str,
        owner_pid: u32,
        duration: f64,
        mic_device: Option<&str>,
        system_device: Option<&str>,
    ) -> Result<()> {
        let result = (|| -> Result<()> {
            if !matches!(mode, "microphone" | "system" | "both") {
                bail!("Invalid audio capture mode: {mode}");
            }
            let _com = ComInit::new()?;
            let enumerator = create_enumerator()?;
            let owner = OwnerHandle::open(owner_pid)?;
            let mut endpoints = Vec::with_capacity(2);
            if mode == "system" || mode == "both" {
                endpoints.push(WavEndpoint::open(
                    &enumerator,
                    true,
                    &work.join("system.wav"),
                    system_device,
                )?);
            }
            if mode == "microphone" || mode == "both" {
                endpoints.push(WavEndpoint::open(
                    &enumerator,
                    false,
                    &work.join("microphone.wav"),
                    mic_device,
                )?);
            }
            fs::write(work.join("ready"), "ready")?;
            let freq = qpc_freq();
            let waiting = qpc_now(freq);
            let start_path = work.join("start");
            let stop_path = work.join("stop");
            let mute_path = work.join("mic_muted");
            while !start_path.exists() {
                if owner.has_exited() || stop_path.exists() || qpc_now(freq) - waiting > 30.0 {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(5));
            }
            let epoch = qpc_now(freq);
            for ep in &mut endpoints {
                ep.start()?;
            }
            while !owner.has_exited()
                && !stop_path.exists()
                && (duration <= 0.0 || qpc_now(freq) - epoch < duration)
            {
                let mic_muted = mute_path.exists();
                for ep in &mut endpoints {
                    ep.drain(epoch, !ep.is_loopback && mic_muted)?;
                }
                thread::sleep(Duration::from_millis(5));
            }
            let final_muted = mute_path.exists();
            let elapsed = qpc_now(freq) - epoch;
            for ep in &mut endpoints {
                ep.drain(epoch, !ep.is_loopback && final_muted)?;
                ep.finish(elapsed)?;
            }
            Ok(())
        })();
        if let Err(err) = &result {
            let _ = fs::write(work.join("error.txt"), format!("{err:#}\n"));
        }
        result
    }
}

#[cfg(not(windows))]
mod imp {
    use crate::recorder_bridge::AudioDeviceList;
    use anyhow::{Result, bail};
    use std::path::Path;

    pub fn list_audio_devices() -> Result<AudioDeviceList> {
        Ok(AudioDeviceList::default())
    }

    pub fn run_capture_audio(
        _work: &Path,
        _mode: &str,
        _owner_pid: u32,
        _duration: f64,
        _mic_device: Option<&str>,
        _system_device: Option<&str>,
    ) -> Result<()> {
        bail!("WASAPI audio capture is only supported on Windows.")
    }
}

pub use imp::{list_audio_devices, run_capture_audio};

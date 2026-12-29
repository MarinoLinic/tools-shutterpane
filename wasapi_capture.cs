// Windows shared-mode capture, using the OS audio engine; no driver or package install.
// API reference: https://learn.microsoft.com/windows/win32/coreaudio/loopback-recording
// Compiled by Windows PowerShell 5.1 Add-Type (C# 5 syntax only).
using System;
using System.IO;
using System.Text;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;
using System.Collections.Generic;

namespace ScreenAudio {
    [StructLayout(LayoutKind.Sequential)]
    struct PropertyKey {
        public Guid fmtid;
        public uint pid;
        public PropertyKey(Guid fmtid, uint pid) {
            this.fmtid = fmtid;
            this.pid = pid;
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    struct PropVariant {
        public ushort vt;
        public ushort reserved1;
        public ushort reserved2;
        public ushort reserved3;
        public IntPtr ptr;
        public IntPtr ptr2;
    }

    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class Enumerator { }

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IDevices {
        void EnumAudioEndpoints(int flow, uint mask, out IDeviceCollection devices);
        void GetDefaultAudioEndpoint(int flow, int role, out IDevice device);
        void GetDevice([MarshalAs(UnmanagedType.LPWStr)] string id, out IDevice device);
    }

    [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IDeviceCollection {
        void GetCount(out uint count);
        void Item(uint index, out IDevice device);
    }

    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IDevice {
        void Activate(ref Guid iid, uint context, IntPtr parameters, [MarshalAs(UnmanagedType.IUnknown)] out object service);
        void OpenPropertyStore(uint access, out IPropertyStore store);
        void GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
    }

    [ComImport, Guid("886d8eeb-8cf2-4446-8d02-cdba1dbdcf99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore {
        void GetCount(out uint count);
        void GetAt(uint index, out PropertyKey key);
        void GetValue(ref PropertyKey key, out PropVariant value);
    }

    [ComImport, Guid("1CB9AD4C-DBFA-4C32-B178-C2F568A703B2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IClient {
        void Initialize(int mode, uint flags, long duration, long periodicity, IntPtr format, IntPtr session);
        void GetBufferSize(out uint frames);
        void GetStreamLatency(out long latency);
        void GetCurrentPadding(out uint frames);
        [PreserveSig] int IsFormatSupported(int mode, IntPtr format, out IntPtr closest);
        void GetMixFormat(out IntPtr format);
        void GetDevicePeriod(out long normal, out long minimum);
        void Start();
        void Stop();
        void Reset();
        void SetEventHandle(IntPtr handle);
        void GetService(ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object service);
    }

    [ComImport, Guid("C8ADBD64-E71E-48A0-A4DE-185C395CD317"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPackets {
        void GetBuffer(out IntPtr data, out uint frames, out uint flags, out ulong position, out ulong qpc);
        void ReleaseBuffer(uint frames);
        void GetNextPacketSize(out uint frames);
    }

    sealed class DeviceInfo {
        public string Id;
        public string Name;
        public bool IsDefault;
    }

    static class NativeAudio {
        [DllImport("ole32.dll")]
        public static extern int PropVariantClear(ref PropVariant pvar);

        public static readonly PropertyKey FriendlyNameKey =
            new PropertyKey(new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"), 14);

        public static string ReadFriendlyName(IDevice device, string fallbackId) {
            IPropertyStore store = null;
            PropVariant pv = new PropVariant();
            bool hasValue = false;
            try {
                device.OpenPropertyStore(0, out store);
                PropertyKey key = FriendlyNameKey;
                store.GetValue(ref key, out pv);
                hasValue = true;
                if (pv.vt == 31 && pv.ptr != IntPtr.Zero) {
                    string name = Marshal.PtrToStringUni(pv.ptr);
                    if (!String.IsNullOrEmpty(name)) return name;
                }
            } catch {
                // Fall back to endpoint ID if property store is unavailable.
            } finally {
                if (hasValue) {
                    try { PropVariantClear(ref pv); } catch { }
                }
                if (store != null) Marshal.ReleaseComObject(store);
            }
            return fallbackId;
        }

        public static List<DeviceInfo> Enumerate(int flow) {
            var list = new List<DeviceInfo>();
            IDevices devices = null;
            IDevice defaultDevice = null;
            IDeviceCollection collection = null;
            try {
                devices = (IDevices)new Enumerator();
                string defaultId = null;
                try {
                    devices.GetDefaultAudioEndpoint(flow, 0, out defaultDevice);
                    if (defaultDevice != null) {
                        defaultDevice.GetId(out defaultId);
                    }
                } catch {
                    // Systems without a default endpoint still return an empty/active list.
                } finally {
                    if (defaultDevice != null) {
                        Marshal.ReleaseComObject(defaultDevice);
                        defaultDevice = null;
                    }
                }
                devices.EnumAudioEndpoints(flow, 1U, out collection);
                uint count = 0;
                collection.GetCount(out count);
                for (uint i = 0; i < count; i++) {
                    IDevice item = null;
                    try {
                        collection.Item(i, out item);
                        string id;
                        item.GetId(out id);
                        if (String.IsNullOrEmpty(id)) continue;
                        string name = ReadFriendlyName(item, id);
                        bool isDefault = !String.IsNullOrEmpty(defaultId)
                            && String.Equals(id, defaultId, StringComparison.OrdinalIgnoreCase);
                        list.Add(new DeviceInfo { Id = id, Name = name, IsDefault = isDefault });
                    } finally {
                        if (item != null) Marshal.ReleaseComObject(item);
                    }
                }
            } finally {
                if (collection != null) Marshal.ReleaseComObject(collection);
                if (defaultDevice != null) Marshal.ReleaseComObject(defaultDevice);
                if (devices != null) Marshal.ReleaseComObject(devices);
            }
            return list;
        }

        public static IDevice ResolveDevice(IDevices devices, int flow, string deviceSpec) {
            bool isLoopback = (flow == 0);
            string kind = isLoopback ? "playback" : "microphone";
            if (String.IsNullOrEmpty(deviceSpec) || String.Equals(deviceSpec.Trim(), "default", StringComparison.OrdinalIgnoreCase)) {
                IDevice defaultDev;
                devices.GetDefaultAudioEndpoint(flow, 0, out defaultDev);
                return defaultDev;
            }
            string spec = deviceSpec.Trim();
            try {
                IDevice byId;
                devices.GetDevice(spec, out byId);
                return byId;
            } catch {
                // Allow selecting by exact friendly name or unique substring.
            }
            List<DeviceInfo> active = Enumerate(flow);
            string matchedId = null;
            for (int i = 0; i < active.Count; i++) {
                if (String.Equals(active[i].Name, spec, StringComparison.OrdinalIgnoreCase)) {
                    matchedId = active[i].Id;
                    break;
                }
            }
            if (matchedId == null) {
                int matches = 0;
                for (int i = 0; i < active.Count; i++) {
                    if (active[i].Name.IndexOf(spec, StringComparison.OrdinalIgnoreCase) >= 0) {
                        matchedId = active[i].Id;
                        matches++;
                    }
                }
                if (matches != 1) {
                    matchedId = null;
                }
            }
            if (matchedId != null) {
                IDevice resolved;
                devices.GetDevice(matchedId, out resolved);
                return resolved;
            }
            throw new IOException(
                "Selected " + kind + " device \"" + spec + "\" was not found among active Windows devices. " +
                "Pick another device or switch back to Windows default."
            );
        }

        public static string EscapeJson(string value) {
            if (value == null) return "";
            var sb = new StringBuilder(value.Length + 8);
            for (int i = 0; i < value.Length; i++) {
                char ch = value[i];
                switch (ch) {
                    case '\\': sb.Append("\\\\"); break;
                    case '"': sb.Append("\\\""); break;
                    case '\b': sb.Append("\\b"); break;
                    case '\f': sb.Append("\\f"); break;
                    case '\n': sb.Append("\\n"); break;
                    case '\r': sb.Append("\\r"); break;
                    case '\t': sb.Append("\\t"); break;
                    default:
                        if (ch < 0x20) {
                            sb.Append("\\u");
                            sb.Append(((int)ch).ToString("x4"));
                        } else {
                            sb.Append(ch);
                        }
                        break;
                }
            }
            return sb.ToString();
        }

        public static void AppendDeviceListJson(StringBuilder sb, List<DeviceInfo> items) {
            sb.Append('[');
            for (int i = 0; i < items.Count; i++) {
                if (i > 0) sb.Append(',');
                DeviceInfo d = items[i];
                sb.Append("{\"id\":\"").Append(EscapeJson(d.Id))
                  .Append("\",\"name\":\"").Append(EscapeJson(d.Name))
                  .Append("\",\"is_default\":").Append(d.IsDefault ? "true" : "false")
                  .Append('}');
            }
            sb.Append(']');
        }
    }

    sealed class Endpoint : IDisposable {
        public readonly bool IsLoopback;
        IDevices devices;
        IDevice device;
        IClient client;
        IPackets packets;
        BinaryWriter writer;
        long framesWritten;
        bool started;
        readonly byte[] zeros = new byte[8192];

        public Endpoint(bool loopback, string path, string deviceSpec) {
            IsLoopback = loopback;
            try {
                devices = (IDevices)new Enumerator();
                device = NativeAudio.ResolveDevice(devices, loopback ? 0 : 1, deviceSpec);
                Guid iid = typeof(IClient).GUID;
                object service;
                device.Activate(ref iid, 23, IntPtr.Zero, out service);
                client = (IClient)service;
                // PCM16 stereo 48 kHz, with Windows format/channel conversion.
                IntPtr format = Marshal.AllocHGlobal(18);
                try {
                    byte[] wave = new byte[18];
                    using (var stream = new MemoryStream(wave)) using (var w = new BinaryWriter(stream)) {
                        w.Write((ushort)1); w.Write((ushort)2); w.Write(48000); w.Write(192000);
                        w.Write((ushort)4); w.Write((ushort)16); w.Write((ushort)0);
                    }
                    Marshal.Copy(wave, 0, format, wave.Length);
                    client.Initialize(0, 0x88000000U | (loopback ? 0x20000U : 0U), 1000000, 0, format, IntPtr.Zero);
                } finally { Marshal.FreeHGlobal(format); }
                iid = typeof(IPackets).GUID;
                client.GetService(ref iid, out service);
                packets = (IPackets)service;
                writer = new BinaryWriter(new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read));
                writer.Write(System.Text.Encoding.ASCII.GetBytes("RIFF")); writer.Write(0);
                writer.Write(System.Text.Encoding.ASCII.GetBytes("WAVEfmt ")); writer.Write(16);
                writer.Write((ushort)1); writer.Write((ushort)2); writer.Write(48000); writer.Write(192000);
                writer.Write((ushort)4); writer.Write((ushort)16);
                writer.Write(System.Text.Encoding.ASCII.GetBytes("data")); writer.Write(0);
            } catch { Dispose(); throw; }
        }

        public void Start() { client.Start(); started = true; }

        void Pad(long target) {
            if (target * 4 > UInt32.MaxValue - 44) throw new IOException("Audio WAV exceeds 4 GB; stop sooner.");
            while (framesWritten < target) {
                int count = (int)Math.Min(zeros.Length / 4, target - framesWritten);
                writer.Write(zeros, 0, count * 4); framesWritten += count;
            }
        }

        public void Drain(double epoch, bool muted) {
            uint count;
            packets.GetNextPacketSize(out count);
            while (count != 0) {
                IntPtr data; uint frames, flags; ulong position, qpc;
                packets.GetBuffer(out data, out frames, out flags, out position, out qpc);
                try {
                    // Packet QPC timestamps are in 100 ns units. Preserve quiet loopback gaps.
                    long target = Math.Max(0, (long)Math.Round((qpc / 10000000.0 - epoch) * 48000));
                    if ((flags & 4) == 0 && target > framesWritten + 480) Pad(target);
                    if (muted || (flags & 2) != 0) Pad(framesWritten + frames);
                    else {
                        if ((framesWritten + frames) * 4 > UInt32.MaxValue - 44)
                            throw new IOException("Audio WAV exceeds 4 GB; stop sooner.");
                        byte[] bytes = new byte[checked((int)frames * 4)];
                        Marshal.Copy(data, bytes, 0, bytes.Length);
                        writer.Write(bytes); framesWritten += frames;
                    }
                } finally { packets.ReleaseBuffer(frames); }
                packets.GetNextPacketSize(out count);
            }
        }

        public void Finish(double seconds) { Pad((long)Math.Ceiling(seconds * 48000)); }

        public void Dispose() {
            try { if (started) client.Stop(); }
            finally {
                if (writer != null) {
                    long size = writer.BaseStream.Length;
                    writer.Seek(4, SeekOrigin.Begin); writer.Write((uint)(size - 8));
                    writer.Seek(40, SeekOrigin.Begin); writer.Write((uint)(size - 44));
                    writer.Dispose(); writer = null;
                }
                if (packets != null) { Marshal.ReleaseComObject(packets); packets = null; }
                if (client != null) { Marshal.ReleaseComObject(client); client = null; }
                if (device != null) { Marshal.ReleaseComObject(device); device = null; }
                if (devices != null) { Marshal.ReleaseComObject(devices); devices = null; }
            }
        }
    }

    public static class Capture {
        static double Now() { return Stopwatch.GetTimestamp() / (double)Stopwatch.Frequency; }

        public static string ListDevicesJson() {
            List<DeviceInfo> mics = NativeAudio.Enumerate(1);
            List<DeviceInfo> outputs = NativeAudio.Enumerate(0);
            var sb = new StringBuilder(256);
            sb.Append("{\"microphones\":");
            NativeAudio.AppendDeviceListJson(sb, mics);
            sb.Append(",\"outputs\":");
            NativeAudio.AppendDeviceListJson(sb, outputs);
            sb.Append('}');
            return sb.ToString();
        }

        public static void Run(string work, string mode, int ownerId, double duration) {
            Run(work, mode, ownerId, duration, null, null);
        }

        public static void Run(string work, string mode, int ownerId, double duration, string micDevice, string systemDevice) {
            var endpoints = new List<Endpoint>();
            string micMutePath = Path.Combine(work, "mic_muted");
            using (var owner = Process.GetProcessById(ownerId)) {
                try {
                    if (mode == "system" || mode == "both") {
                        endpoints.Add(new Endpoint(true, Path.Combine(work, "system.wav"), systemDevice));
                    }
                    if (mode == "microphone" || mode == "both") {
                        endpoints.Add(new Endpoint(false, Path.Combine(work, "microphone.wav"), micDevice));
                    }
                    File.WriteAllText(Path.Combine(work, "ready"), "ready");
                    double waiting = Now();
                    while (!File.Exists(Path.Combine(work, "start"))) {
                        if (owner.HasExited || File.Exists(Path.Combine(work, "stop")) || Now() - waiting > 30) return;
                        Thread.Sleep(5);
                    }
                    double epoch = Now();
                    foreach (var endpoint in endpoints) endpoint.Start();
                    while (!owner.HasExited && !File.Exists(Path.Combine(work, "stop")) && (duration <= 0 || Now() - epoch < duration)) {
                        bool micMuted = File.Exists(micMutePath);
                        foreach (var endpoint in endpoints) {
                            endpoint.Drain(epoch, !endpoint.IsLoopback && micMuted);
                        }
                        Thread.Sleep(5);
                    }
                    bool finalMicMuted = File.Exists(micMutePath);
                    foreach (var endpoint in endpoints) {
                        endpoint.Drain(epoch, !endpoint.IsLoopback && finalMicMuted);
                        endpoint.Finish(Now() - epoch);
                    }
                } finally { foreach (var endpoint in endpoints) endpoint.Dispose(); }
            }
        }
    }
}

# Virtual monitors for a test, and their scales. Load it with ". screens.ps1".
# ONLY for a machine that is thrown away, such as the one of GitHub Actions: it installs a display
# driver, needs administrator rights and leaves the driver there.
Add-Type @'
using System; using System.Collections.Generic; using System.ComponentModel; using System.Runtime.InteropServices; using System.Text;
public class Screens {
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Info { public int size; public Rect all, work; public uint flags; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string name; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Device { public int size; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string name; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string text; public uint flags; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string id, key; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Mode {
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string device; public short spec, driver, size, extra; public uint fields; public int x, y; public uint orientation, output;
    public short color, duplex, resolution, option, collate; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string form; public short pixels; public int bits, width, height, flags, frequency;
    public int icm, intent, media, dither, r1, r2, pw, ph;
  }
  [StructLayout(LayoutKind.Sequential)] struct Luid { public uint low; public int high; }
  [StructLayout(LayoutKind.Sequential)] struct Header { public int type; public int size; public Luid adapter; public uint id; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Source { public Header header; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string name; }
  [StructLayout(LayoutKind.Sequential)] struct GetScale { public Header header; public int min, now, max; }
  [StructLayout(LayoutKind.Sequential)] struct SetScale { public Header header; public int now; }
  delegate bool Each(IntPtr monitor, IntPtr dc, IntPtr rect, IntPtr data);
  [DllImport("user32")] static extern bool EnumDisplayMonitors(IntPtr dc, IntPtr clip, Each each, IntPtr data);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern bool GetMonitorInfoW(IntPtr monitor, ref Info info);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern bool EnumDisplayDevicesW(string name, uint at, ref Device device, uint flags);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern bool EnumDisplaySettingsW(string name, int at, ref Mode mode);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettingsExW(string name, ref Mode mode, IntPtr window, uint flags, IntPtr data);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettingsExW(string name, IntPtr mode, IntPtr window, uint flags, IntPtr data);
  [DllImport("user32")] static extern int GetDisplayConfigBufferSizes(uint flags, out int paths, out int modes);
  [DllImport("user32")] static extern int QueryDisplayConfig(uint flags, ref int paths, byte[] path, ref int modes, byte[] mode, IntPtr topology);
  [DllImport("user32")] static extern int SetDisplayConfig(int paths, IntPtr path, int modes, IntPtr mode, uint flags);
  [DllImport("user32")] static extern int DisplayConfigGetDeviceInfo(ref Source source);
  [DllImport("user32")] static extern int DisplayConfigGetDeviceInfo(ref GetScale scale);
  [DllImport("user32")] static extern int DisplayConfigSetDeviceInfo(ref SetScale scale);
  [DllImport("shcore")] static extern int GetDpiForMonitor(IntPtr monitor, int kind, out uint x, out uint y);
  [DllImport("shcore")] static extern int SetProcessDpiAwareness(int kind);
  [DllImport("user32")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
  static readonly int[] Steps = { 100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500 };

  public class Screen { public string Name, Card; public int X, Y, Width, Height, Scale, WorkX, WorkY, WorkRight, WorkBottom; public bool IsMain;
    public override string ToString() { return Name + " (" + Card + ") " + Width + "x" + Height + " at " + X + "," + Y + " " + Scale + " %" + (IsMain ? ", main" : ""); } }

  // Real pixels, whatever the scale of each monitor.
  public static void UsePixels() { SetProcessDpiAwareness(2); SetThreadDpiAwarenessContext(new IntPtr(-4)); }

  public static Screen[] All() {
    var cards = new Dictionary<string, string>();
    for (uint at = 0; ; at++) { var device = new Device(); device.size = Marshal.SizeOf(device); if (!EnumDisplayDevicesW(null, at, ref device, 0)) break; cards[device.name] = device.text; }
    var all = new List<Screen>();
    EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero, (monitor, dc, rect, data) => {
      var info = new Info(); info.size = Marshal.SizeOf(info); uint x, y;
      if (!GetMonitorInfoW(monitor, ref info)) return true;
      GetDpiForMonitor(monitor, 0, out x, out y);
      all.Add(new Screen { Name = info.name, Card = cards.ContainsKey(info.name) ? cards[info.name] : "", X = info.all.Left, Y = info.all.Top, Width = info.all.Right - info.all.Left, Height = info.all.Bottom - info.all.Top,
        Scale = (int) Math.Round(x * 100 / 96.0), IsMain = (info.flags & 1) != 0, WorkX = info.work.Left, WorkY = info.work.Top, WorkRight = info.work.Right, WorkBottom = info.work.Bottom });
      return true;
    }, IntPtr.Zero);
    all.Sort((a, b) => a.IsMain != b.IsMain ? (a.IsMain ? -1 : 1) : a.X.CompareTo(b.X));
    return all.ToArray();
  }

  // One desktop over all the monitors, not the same picture on each.
  public static int Extend() { return SetDisplayConfig(0, IntPtr.Zero, 0, IntPtr.Zero, 0x84); }

  // The size and the place of a monitor. Nothing changes until Apply.
  public static int Put(string name, int x, int y, int width, int height, bool main) {
    var mode = new Mode(); mode.size = (short) Marshal.SizeOf(mode); mode.device = ""; mode.form = "";
    mode.fields = 0x20 | 0x80000 | 0x100000; mode.x = x; mode.y = y; mode.width = width; mode.height = height;
    return ChangeDisplaySettingsExW(name, ref mode, IntPtr.Zero, 1u | 0x10000000u | (main ? 0x10u : 0u), IntPtr.Zero);
  }
  // Out of the desktop, as with "Disconnect this display" in the Settings of Windows.
  public static int Remove(string name) {
    var mode = new Mode(); mode.size = (short) Marshal.SizeOf(mode); mode.device = ""; mode.form = ""; mode.fields = 0x20 | 0x80000 | 0x100000;
    return ChangeDisplaySettingsExW(name, ref mode, IntPtr.Zero, 1u | 0x10000000u, IntPtr.Zero);
  }
  public static int Apply() { return ChangeDisplaySettingsExW(null, IntPtr.Zero, IntPtr.Zero, 0, IntPtr.Zero); }
  public static string Sizes(string name) {
    var found = new List<string>(); var mode = new Mode(); mode.size = (short) Marshal.SizeOf(mode);
    for (int at = 0; EnumDisplaySettingsW(name, at, ref mode); at++) { var text = mode.width + "x" + mode.height; if (!found.Contains(text)) found.Add(text); }
    return string.Join(" ", found);
  }

  static Header Find(string name) {
    int paths, modes; GetDisplayConfigBufferSizes(2, out paths, out modes);
    var path = new byte[paths * 72]; var mode = new byte[modes * 64];
    int error = QueryDisplayConfig(2, ref paths, path, ref modes, mode, IntPtr.Zero); if (error != 0) throw new Win32Exception(error);
    for (int at = 0; at < paths; at++) {
      var source = new Source(); source.header.type = 1; source.header.size = Marshal.SizeOf(source);
      source.header.adapter.low = BitConverter.ToUInt32(path, at * 72); source.header.adapter.high = BitConverter.ToInt32(path, at * 72 + 4); source.header.id = BitConverter.ToUInt32(path, at * 72 + 8);
      if (DisplayConfigGetDeviceInfo(ref source) == 0 && source.name == name) return source.header;
    }
    throw new Exception("no monitor " + name);
  }
  static GetScale Ask(string name) {
    var scale = new GetScale(); scale.header = Find(name); scale.header.type = -3; scale.header.size = Marshal.SizeOf(scale);
    int error = DisplayConfigGetDeviceInfo(ref scale); if (error != 0) throw new Win32Exception(error);
    return scale;
  }
  // The scales that the Settings of Windows offer for it.
  public static string Offered(string name) { var scale = Ask(name); var text = ""; for (int at = 0; at <= scale.max - scale.min && at < Steps.Length; at++) text += Steps[at] + " "; return text.Trim(); }
  // The same call that the Settings of Windows make.
  public static void Zoom(string name, int percent) {
    var scale = Ask(name); int at = Array.IndexOf(Steps, percent);
    if (at < 0 || at + scale.min > scale.max) throw new Exception(name + " does not offer " + percent + " %");
    var change = new SetScale(); change.header = scale.header; change.header.type = -4; change.header.size = Marshal.SizeOf(change); change.now = at + scale.min;
    int error = DisplayConfigSetDeviceInfo(ref change); if (error != 0) throw new Win32Exception(error);
  }
}
public class Devices {
  [StructLayout(LayoutKind.Sequential)] struct Data { public int size; public Guid kind; public uint node; public IntPtr reserved; }
  [DllImport("setupapi", SetLastError = true)] static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid kind, IntPtr window);
  [DllImport("setupapi", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool SetupDiCreateDeviceInfoW(IntPtr list, string name, ref Guid kind, string text, IntPtr window, uint flags, ref Data data);
  [DllImport("setupapi", SetLastError = true)] static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr list, ref Data data, uint what, byte[] value, int size);
  [DllImport("setupapi", SetLastError = true)] static extern bool SetupDiCallClassInstaller(uint action, IntPtr list, ref Data data);
  [DllImport("newdev", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr window, string id, string inf, uint flags, out bool restart);
  static void Need(bool done, string what) { if (!done) { var error = new Win32Exception(); throw new Exception(what + ": " + error.Message + " (0x" + error.NativeErrorCode.ToString("x") + ")"); } }
  // A device that is not plugged anywhere, and its driver. Windows checks the signature as always.
  public static void Add(string id, string inf) {
    var kind = new Guid("4d36e968-e325-11ce-bfc1-08002be10318"); var data = new Data(); data.size = Marshal.SizeOf(data);
    var list = SetupDiCreateDeviceInfoList(ref kind, IntPtr.Zero);
    Need(SetupDiCreateDeviceInfoW(list, "Display", ref kind, null, IntPtr.Zero, 1, ref data), "device");
    var text = Encoding.Unicode.GetBytes(id + "\0\0"); bool restart;
    Need(SetupDiSetDeviceRegistryPropertyW(list, ref data, 1, text, text.Length), "its id");
    Need(SetupDiCallClassInstaller(0x19, list, ref data), "register");
    Need(UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, id, inf, 1, out restart), "driver");
  }
}
'@
[Screens]::UsePixels()

$DriverUrl = 'https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download/25.7.23/VirtualDisplayDriver-x86.Driver.Only.zip'
$DriverSum = 'E24210692B442B39AF763536330CE78B423F19342B7A7792C26DE3944E418B3A'
function Get-Screens { [Screens]::All() }
function Wait-Screens([int] $Count, [int] $Seconds = 30) {
  $end = (Get-Date).AddSeconds($Seconds)
  while (@(Get-Screens).Count -ne $Count) {
    if ((Get-Date) -gt $end) { throw "$(@(Get-Screens).Count) monitors, and not $Count" }
    Start-Sleep -Milliseconds 300
  }
  # The taskbar and the windows take their place a moment later.
  Start-Sleep 2
}

# The driver is signed by the SignPath Foundation, which signs what it builds from open source.
# Nothing here changes how Windows checks signatures: its publisher is accepted, which is what the
# question "always trust software from" does, and only after Windows says that the signature is valid.
function Install-Screens([int] $Count) {
  $folder = "$env:TEMP\tools-slint-screens"; New-Item -ItemType Directory -Force $folder, C:\VirtualDisplayDriver | Out-Null
  $before = @(Get-Screens).Count
  $ProgressPreference = 'SilentlyContinue'
  Invoke-WebRequest $DriverUrl -OutFile "$folder\driver.zip" -UseBasicParsing
  if ((Get-FileHash "$folder\driver.zip" -Algorithm SHA256).Hash -ne $DriverSum) { throw 'the driver of the monitors is not the expected one' }
  Expand-Archive "$folder\driver.zip" $folder -Force
  $folder += '\VirtualDisplayDriver'
  foreach ($file in 'mttvdd.cat', 'MttVDD.dll') {
    $signature = Get-AuthenticodeSignature "$folder\$file"
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '^CN=SignPath Foundation,') { throw "the signature of ${file}: $($signature.StatusMessage)" }
  }
  (Get-Content "$folder\vdd_settings.xml" -Raw) -replace '<count>\d+<', "<count>$Count<" | Set-Content C:\VirtualDisplayDriver\vdd_settings.xml -Encoding UTF8
  $store = New-Object Security.Cryptography.X509Certificates.X509Store 'TrustedPublisher', 'LocalMachine'
  $store.Open('ReadWrite'); $store.Add($signature.SignerCertificate); $store.Close()
  [Devices]::Add('Root\MttVDD', "$folder\MttVDD.inf")
  Wait-Screens ($before + $Count)
}
# Plugs or unplugs all the virtual monitors at once.
function Connect-Screens([bool] $On) {
  $device = Get-PnpDevice -Class Display | Where-Object FriendlyName -eq 'Virtual Display Driver'
  if ($On) { $device | Enable-PnpDevice -Confirm:$false } else { $device | Disable-PnpDevice -Confirm:$false }
}

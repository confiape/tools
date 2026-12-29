# The window as a panel at one side of the screen: that the others leave it its space, writing in it, and going back.
# Changes the settings of the app, and leaves them as just installed. Uses the mouse and the keyboard, so do not touch them.
# Usage: panel.ps1 [-Program tools-slint.exe] [-Shots folder] [-Resize]
#   -Resize also changes the resolution of the screen for a moment.
# Ends with 1 if something failed.
param([string] $Program, [string] $Shots, [switch] $Resize)
. "$PSScriptRoot\driver.ps1"
$NoConsole = $true
Add-Type @'
using System; using System.Runtime.InteropServices;
public class Place {
  [StructLayout(LayoutKind.Sequential)] public struct Box { public int Left, Top, Right, Bottom; public override string ToString() { return Left + "," + Top + "," + Right + "," + Bottom; } }
  [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h, out Box box);
  [DllImport("user32")] static extern bool SystemParametersInfo(uint action, uint a, out Box box, uint b);
  [DllImport("user32")] public static extern int GetWindowLong(IntPtr h, int at);
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Mode {
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string device; public short version, driver, size, extra; public int fields, x, y, orientation, output;
    public short color, duplex, vertical, option, collate; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string form;
    public short logical; public int bits, width, height, flags, frequency, a, b, c, d, e, f, g, h;
  }
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettings(ref Mode mode, uint flags);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettings(IntPtr mode, uint flags);
  // Until the session ends, or with 0 the usual one.
  public static int Resize(int width, int height) {
    if (width == 0) { return ChangeDisplaySettings(IntPtr.Zero, 0); }
    var mode = new Mode { width = width, height = height, fields = 0x180000 }; mode.size = (short) Marshal.SizeOf(mode);
    return ChangeDisplaySettings(ref mode, 0);
  }
  public static Box Of(IntPtr h) { Box box; GetWindowRect(h, out box); return box; }
  public static Box Work() { Box box; SystemParametersInfo(0x30, 0, out box, 0); return box; }
}
'@
$failed = 0; $settings = "$env:APPDATA\tools-slint\settings"
function Save-Screen([string] $Name) {
  if (!$Shots) { return }
  New-Item -ItemType Directory -Force $Shots | Out-Null
  $all = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $picture = New-Object Drawing.Bitmap $all.Width, $all.Height
  [Drawing.Graphics]::FromImage($picture).CopyFromScreen($all.Left, $all.Top, 0, 0, $picture.Size)
  $picture.Save("$((Resolve-Path $Shots).Path)\$Name.png"); $picture.Dispose()
}
function Get-Panel { [Native]::FindWindow('Window Class', 'Tools Slint') }
function Get-State { "work $([Place]::Work()) panel $([Place]::Of((Get-Panel))) other $([Place]::Of($Other.MainWindowHandle))" }
function Check([string] $What, $Value) {
  if ($Value) { "ok   $What" } else { $script:failed++; "FAIL $What  $(Get-State)  $(try { Get-Text } catch { '' })"; Save-Screen "fail-$failed" }
}
function Soon([scriptblock] $Condition, [int] $Seconds = 10) {
  $end = (Get-Date).AddSeconds($Seconds)
  do { if (& $Condition) { return $true }; Start-Sleep -Milliseconds 150 } while ((Get-Date) -lt $end)
  $false
}
function Set-Root { $script:Window = Get-Panel; $script:Root = $Automation::FromHandle($Window) }
# The panel is at its side, the work area starts where it ends, and nothing else changed.
function Test-Beside([int] $Width, [bool] $Right = $true) {
  $panel = [Place]::Of((Get-Panel)); $work = [Place]::Work(); $size = [int] ($Width * $Scale)
  $vertical = $panel.Top -eq $Free.Top -and $panel.Bottom -eq $Free.Bottom -and $panel.Right - $panel.Left -eq $size
  if ($Right) { return $vertical -and $panel.Right -eq $Free.Right -and $work.Right -eq $panel.Left -and $work.Left -eq $Free.Left }
  $vertical -and $panel.Left -eq $Free.Left -and $work.Left -eq $panel.Right -and $work.Right -eq $Free.Right
}
# A maximized window has its borders out of the work area.
function Test-Other { $box = [Place]::Of($Other.MainWindowHandle); $work = [Place]::Work(); [Math]::Abs($box.Left - $work.Left) -le 12 -and [Math]::Abs($box.Right - $work.Right) -le 12 }
function Click-At([int] $X, [int] $Y) {
  [Windows.Forms.Cursor]::Position = New-Object Drawing.Point $X, $Y; Start-Sleep -Milliseconds 200
  [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 400
}
# What is out of sight is not published, and little of the page fits in the panel.
function Choose-Node([string] $Name) {
  $panel = [Place]::Of((Get-Panel))
  [Windows.Forms.Cursor]::Position = New-Object Drawing.Point ([int] (($panel.Left + $panel.Right) / 2)), ([int] ($panel.Top + ($panel.Bottom - $panel.Top) / 3))
  foreach ($turn in (@(4294967176) * 25 + @(120) * 50)) {
    if (@(Get-Nodes | Where-Object { $_.Name -eq $Name -and $_.Type -ne 'Text' }).Count) { break }
    [Native]::mouse_event(0x800, 0, 0, [uint32] $turn, [UIntPtr]::Zero); Start-Sleep -Milliseconds 120
  }
  Press-Node $Name
}

Remove-Item $settings -ErrorAction SilentlyContinue
$Free = [Place]::Work(); $Scale = [Drawing.Graphics]::FromHwnd([IntPtr]::Zero).DpiX / 96
$Other = Start-Process powershell.exe -PassThru -NoNewWindow -ArgumentList '-NoProfile', '-Command', "Add-Type -AssemblyName System.Windows.Forms; [Windows.Forms.Application]::Run((New-Object Windows.Forms.Form -Property @{ Text = 'otra'; WindowState = 'Maximized' }))"
$found = Soon { $script:OtherWindow = [Native]::FindWindow([NullString]::Value, 'otra'); $OtherWindow -ne 0 } 30
$Other = [pscustomobject]@{ Id = $Other.Id; MainWindowHandle = $OtherWindow }
Check 'the other window is there' ($found -and (Soon { Test-Other }))
Start-App settings
$normal = [Place]::Of($Window)
Press-Node 'Panel fijo'
Check 'it becomes a panel at the right, with its space' (Soon { Test-Beside 400 })
Set-Root
Check 'the maximized window ends where it starts' (Soon { Test-Other })
Save-Screen 'right'
"      $(Get-State)"
Choose-Node 'Izquierda'
Check 'it goes to the left' (Soon { (Test-Beside 400 $false) -and (Test-Other) })
Save-Screen 'left'
Choose-Node '480'
Check 'it can be wider' (Soon { (Test-Beside 480 $false) -and (Test-Other) })
Choose-Node 'Derecha'; Choose-Node '400'
Check 'and it comes back to the right' (Soon { (Test-Beside 400) -and (Test-Other) })
Start-Sleep 2
Check 'without complaints' ((Get-Text) -notmatch 'no le reserva')

if ($Resize) {
  $before = $Free
  $result = [Place]::Resize(1280, 1024)
  Start-Sleep 2
  $screen = [Place]::Work(); $Free.Right = 1280; $Free.Bottom = $screen.Bottom
  Check "it follows another resolution ($result)" ($result -eq 0 -and $screen.Bottom -gt 800 -and (Soon { (Test-Beside 400) -and (Test-Other) }))
  Save-Screen 'resized'
  "      $(Get-State)"
  [Place]::Resize(0, 0) | Out-Null
  $Free = $before
  Check 'and back' (Soon { (Test-Beside 400) -and (Test-Other) })
}

Start-Process $Program -ArgumentList base64 -NoNewWindow -Wait
Check 'a second start opens its tool there' ((Wait-Text 'Apto para URL') -and (Test-Beside 400))
Click-At ($Free.Left + 300) ($Free.Top + 300)
$place = @(Get-Nodes | Where-Object { $_.Name -eq 'Texto' -and $_.Type -ne 'Text' })[-1].Box
Click-At ($place.Left + $place.Width / 2) ($place.Top + $place.Height / 2)
[Windows.Forms.SendKeys]::SendWait('hola')
Check 'it can be written in after a click' (Wait-Text 'aG9sYQ==')
Save-Screen 'written'

Press-Node 'Volver a la ventana normal'
Check 'it goes back to a normal window, and gives the space back' (Soon { "$([Place]::Work())" -eq "$Free" -and (Test-Other) })
Set-Root
$again = [Place]::Of($Window)
# The usual size does not fit in a small screen.
$usual = [Math]::Min($normal.Right - $normal.Left, $Free.Right - $Free.Left)
Check 'with its usual size, inside the screen, and its borders' ([Math]::Abs($again.Right - $again.Left - $usual) -le 4 -and $again.Top -ge $Free.Top -and $again.Bottom -le $Free.Bottom -and ([Place]::GetWindowLong($Window, -16) -band 0xC00000))
Save-Screen 'normal'
"      $(Get-State)"
Stop-App

New-Item -ItemType Directory -Force (Split-Path $settings) | Out-Null
Set-Content $settings "panel=on`npanel-side=left" -Encoding ASCII
Start-App
Check 'it starts as a panel, where it was' (Soon { (Test-Beside 400 $false) -and (Test-Other) })
Check 'with the state of the computer below' (Wait-Text 'CPU \| \d+ % \| RAM \| .* \| Internet \| sin medir')
Save-Screen 'status'
Press-Node 'Cerrar'
Check 'closing it ends the program and gives the space back' ((Soon { $App.HasExited }) -and (Soon { "$([Place]::Work())" -eq "$Free" }))

Stop-App; Stop-Process -Id $Other.Id -Force
Remove-Item $settings -ErrorAction SilentlyContinue
"failures: $failed"
exit [int] ($failed -gt 0)

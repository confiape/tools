# The app among the rest of Windows: a single window, the notification area, the global
# shortcut, the clipboard and starting with the session. Changes the settings of the app and
# the clipboard, and leaves the first ones as a new user has them.
# Usage: desktop.ps1 [-Out result.txt]
param([string] $Out)
. "$PSScriptRoot\driver.ps1"
Add-Type @'
using System; using System.Runtime.InteropServices;
public class Desk {
  [DllImport("user32")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32")] public static extern bool RegisterHotKey(IntPtr h, int id, uint mods, uint key);
  [DllImport("user32")] public static extern bool UnregisterHotKey(IntPtr h, int id);
  [DllImport("user32", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
}
'@
$lines = @(); $folder = "$env:APPDATA\tools-slint"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
function Check([string] $What, $Value) { $script:lines += $(if ($Value) { "ok   $What" } else { "FAIL $What  $(try { (Get-Text).Substring(0, 300) } catch { '' })" }) }
function Soon([scriptblock] $Condition, [int] $Seconds = 8) {
  $end = (Get-Date).AddSeconds($Seconds)
  do { if (& $Condition) { return $true }; Start-Sleep -Milliseconds 150 } while ((Get-Date) -lt $end)
  $false
}
function Get-Main { [Native]::FindWindow('Window Class', 'Tools Slint') }
function Test-Shown { $main = Get-Main; $main -ne 0 -and [Desk]::IsWindowVisible($main) }
function Test-Front { (Test-Shown) -and [Desk]::GetForegroundWindow() -eq (Get-Main) }
function Get-Notepad { Get-Process notepad -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1 -ExpandProperty MainWindowHandle }
# After the window is made again.
function Update-Root { $script:Window = Get-Main; $script:Root = $Automation::FromHandle($Window) }
# The hidden window that has the icon.
function Get-Helper { [Desk]::FindWindowEx([IntPtr]::Zero, [IntPtr]::Zero, 'ToolsSlintDesktop', [NullString]::Value) }
function Send-Icon([int] $Event) { [Desk]::PostMessage((Get-Helper), 0x8002, [IntPtr]::Zero, [IntPtr] (0x10000 + $Event)) | Out-Null }
function Close-Main { [Desk]::PostMessage((Get-Main), 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null }
function Start-Again([string[]] $Arguments) {
  $options = @{ FilePath = $Program; PassThru = $true }
  if ($Arguments) { $options.ArgumentList = $Arguments }
  $second = Start-Process @options
  $second.WaitForExit(8000)
}
function Reset-Settings([string] $Text = '') { New-Item -ItemType Directory -Force $folder | Out-Null; [IO.File]::WriteAllText("$folder\settings", $Text) }
function Send-Shortcut { foreach ($step in @(0x11, 0), @(0x10, 0), @(0x20, 0), @(0x20, 2), @(0x10, 2), @(0x11, 2)) { [Native]::keybd_event($step[0], 0, $step[1], [UIntPtr]::Zero) }; Start-Sleep -Milliseconds 600 }
function Get-Private { $App.Refresh(); [math]::Round($App.PrivateMemorySize64 / 1MB, 1) }

try {
  # One window.
  Reset-Settings
  Start-App
  $idle = Get-Private
  Check 'a second start ends at once' (Start-Again)
  Check 'and opens the tool that it says' ((Start-Again 'slug') -and (Wait-Text 'Slug'))
  Check 'it is in front' (Soon { Test-Front })
  Press-Node 'Ajustes'
  Check 'a new user has no shortcut' ((Wait-Text 'Atajo global') -and (Get-Text) -notmatch 'Activo: ')
  Press-Node 'Atajo global'
  Check 'the shortcut is active when turned on' (Wait-Text 'Activo: Ctrl\+May')
  Check 'and it is remembered' ([IO.File]::ReadAllText("$folder\settings") -match 'shortcut=0')

  # The shortcut, from another program.
  # Several times: whether Windows lets the window come depends on who had the last key.
  $came = 0
  Start-Process notepad
  Soon { Get-Notepad } 15 | Out-Null
  foreach ($time in 1..12) {
    # Windows lets a program that has just pressed Alt choose the window in front.
    [Native]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)
    [Desk]::SetForegroundWindow((Get-Notepad)) | Out-Null
    [Native]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
    if (!(Soon { [Desk]::GetForegroundWindow() -eq (Get-Notepad) } 3)) { $lines += 'FAIL Notepad is not in front'; break }
    Start-Sleep -Milliseconds 300
    Send-Shortcut
    if (Soon { Test-Front } 2) { $came++ }
  }
  Check "the shortcut brings the window over another program: $came of 12" ($came -eq 12)
  Send-Keys 'slug{ENTER}' 600
  Check 'ready to search' (Wait-Text 'Slug')
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force

  # Starting with the session.
  Press-Node 'Ajustes'
  Press-Node 'Iniciar con el sistema'
  Check 'Run has the entry' ((Get-ItemProperty $run).'Tools Slint' -like '"*tools-slint.exe" --hidden')
  Press-Node 'Iniciar con el sistema'
  Check 'and it is gone when turned off' (!((Get-ItemProperty $run).PSObject.Properties.Name -contains 'Tools Slint'))

  # The notification area.
  Press-Node 'Seguir en la bandeja al cerrar'
  Start-Sleep 2
  Check 'there is a notification area' ((Get-Text) -notmatch 'no tiene bandeja')
  Close-Main
  Check 'closing hides the window' ((Soon { !(Test-Shown) }) -and !$App.HasExited)
  Start-Sleep 2; $hidden = Get-Private
  $App.Refresh(); $before = $App.TotalProcessorTime; Start-Sleep 5; $App.Refresh()
  $lines += "     private memory: $idle MB open, $hidden MB hidden; processor hidden in 5 s: $(($App.TotalProcessorTime - $before).TotalMilliseconds) ms"
  Send-Icon 0x400
  Check 'the icon brings it back' (Soon { Test-Shown })
  Update-Root; Close-Main; Soon { !(Test-Shown) } | Out-Null
  Send-Shortcut
  Check 'the shortcut too' (Soon { Test-Front })
  Update-Root; Close-Main; Soon { !(Test-Shown) } | Out-Null
  Check 'and a second start' ((Start-Again 'cidr') -and (Soon { Test-Front }))
  Update-Root
  Check 'with its tool' (Wait-Text 'CIDR')
  Close-Main; Soon { !(Test-Shown) } | Out-Null
  Send-Icon 0x7b; Start-Sleep 1; Send-Keys '{UP}{ENTER}' 800
  Check 'Salir ends the app' ($App.WaitForExit(6000))

  # Hidden from the start.
  $script:App = Start-Process $Program '--hidden' -PassThru; Start-Sleep 4
  $lines += "     private memory when it starts hidden: $(Get-Private) MB"
  Check 'it starts hidden' (!(Test-Shown) -and !$App.HasExited)
  Send-Icon 0x400
  Check 'and opens' (Soon { Test-Shown })
  Stop-App; Start-Sleep 1

  # A key that something else has.
  [Desk]::RegisterHotKey([IntPtr]::Zero, 9, 6, 0x20) | Out-Null
  Reset-Settings "shortcut=0`n"
  Start-App
  Check 'a taken key is told' (Wait-Text 'ya usa Ctrl\+May')
  [Desk]::UnregisterHotKey([IntPtr]::Zero, 9) | Out-Null
  Stop-App; Start-Sleep 1

  # The clipboard.
  [Windows.Forms.Clipboard]::SetText('{"nombre": "secreto"}')
  Start-App
  Check 'the clipboard is suggested, without its content' ((Wait-Text 'Copiaste un JSON') -and (Get-Text) -notmatch 'secreto')
  Press-Node 'Abrir en JSON Pretty'
  Check 'and opens in its tool' (Wait-Text 'secreto')
  Close-Main
  Check 'closing ends the app' ($App.WaitForExit(8000))
} catch { $lines += "FAIL $_" }
Stop-App
Reset-Settings
$lines
if ($Out) { $lines + 'done' | Set-Content $Out -Encoding UTF8 }

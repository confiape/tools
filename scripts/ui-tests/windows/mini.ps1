# The small status window and the rows that open files. Changes the settings of the app, the
# clipboard and the mouse, and leaves the settings as a new user has them.
# Usage: mini.ps1 -Image sample.png [-Out result.txt]     The image is core/data/ocr/sample.png.
# It moves no traffic to the internet but the question of the public address, at the end.
param([Parameter(Mandatory)] [string] $Image, [string] $Out)
. "$PSScriptRoot\driver.ps1"
Add-Type @'
using System; using System.Runtime.InteropServices;
public class Small {
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
  [DllImport("user32")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
  [DllImport("user32", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
  [DllImport("user32", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
}
'@
$lines = @(); $folder = "$env:APPDATA\tools-slint"; $work = "$env:TEMP\tools-slint-open"
function Check([string] $What, $Value) { $script:lines += $(if ($Value) { "ok   $What" } else { "FAIL $What  $(try { $text = Get-Text; $text.Substring(0, [math]::Min(500, $text.Length)) } catch { '' })" }) }
function Soon([scriptblock] $Condition, [int] $Seconds = 8) {
  $end = (Get-Date).AddSeconds($Seconds)
  do { if (& $Condition) { return $true }; Start-Sleep -Milliseconds 150 } while ((Get-Date) -lt $end)
  $false
}
function Reset-Settings([string] $Text = '') { New-Item -ItemType Directory -Force $folder | Out-Null; [IO.File]::WriteAllText("$folder\settings", $Text) }
function Get-Saved { [IO.File]::ReadAllText("$folder\settings") }
function Get-Mini { [Native]::FindWindow('Window Class', 'Tools: miniventana') }
function Get-Main { [Native]::FindWindow('Window Class', 'Tools Slint') }
function Test-Shown($Handle) { $Handle -ne 0 -and [Small]::IsWindowVisible($Handle) }
function Get-Place { $r = New-Object Small+Rect; [Small]::GetWindowRect((Get-Mini), [ref] $r) | Out-Null; $r }
function Use-Mini { $script:Root = $Automation::FromHandle((Get-Mini)) }
function Use-Main { $script:Window = Get-Main; $script:Root = $Automation::FromHandle($Window) }
function Close-Main { [Small]::PostMessage((Get-Main), 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null }
function Get-Private { $App.Refresh(); [math]::Round($App.PrivateMemorySize64 / 1MB, 1) }
function Get-Cpu([int] $Seconds) { $App.Refresh(); $before = $App.TotalProcessorTime; Start-Sleep $Seconds; $App.Refresh(); [math]::Round(($App.TotalProcessorTime - $before).TotalMilliseconds / $Seconds / 10, 3) }
# An application that is hidden from the start has no window to wait for.
function Start-Hidden { $script:App = Start-Process $Program '--hidden' -PassThru }

try {
  Reset-Settings "mini-hidden=public`n"
  Start-App 'settings'
  Check 'it is off at first' (!(Test-Shown (Get-Mini)))
  $plain = Get-Private
  Press-Node 'Miniventana de estado'
  Check 'it opens' (Soon { Test-Shown (Get-Mini) })
  Start-Sleep 5
  $both = Get-Private
  Use-Mini
  $text = Get-Text
  $lines += "     $text"
  Check 'it tells about the computer' (($text -match 'CPU') -and ($text -match 'RAM') -and ($text -match 'Red') -and ($text -match 'Disco') -and ($text -match 'Encendido') -and ($text -notmatch '…'))
  Check 'and not the public address' ($text -notmatch 'IP p')
  $place = Get-Place; $area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
  Check "in the corner, over the taskbar: $($place.Right),$($place.Bottom) of $($area.Right),$($area.Bottom)" (($area.Right - $place.Right) -in 0..40 -and ($area.Bottom - $place.Bottom) -in 0..40)
  $style = [Small]::GetWindowLongPtr((Get-Mini), -20).ToInt64()
  Check 'over the other windows' ($style -band 8)

  $copy = Get-Nodes | Where-Object { $_.Name -match '^Copiar ' } | Select-Object -First 1
  if ($copy) {
    Press-Node $copy.Name
    Start-Sleep -Milliseconds 300
    Check 'copying an address' ([Windows.Forms.Clipboard]::GetText() -match '^\d+\.\d+\.\d+\.\d+$')
    Press-Node 'Ocultar las IP'
    Check 'the addresses can be covered' ((Get-Text) -notmatch '\d+\.\d+\.\d+\.\d+')
    Press-Node 'Mostrar las IP'
  } else { $lines += '     no address: is there a network?' }

  # With the mouse, from its name.
  $x = $place.Left + 40; $y = $place.Top + 12
  [Windows.Forms.Cursor]::Position = New-Object Drawing.Point $x, $y; Start-Sleep -Milliseconds 200
  [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
  foreach ($step in 1..25) { [Windows.Forms.Cursor]::Position = New-Object Drawing.Point ($x - 12 * $step), ($y - 8 * $step); Start-Sleep -Milliseconds 25 }
  [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep 3
  $moved = Get-Place
  Check "it can be dragged: $($place.Left),$($place.Top) to $($moved.Left),$($moved.Top)" ([math]::Abs($place.Left - $moved.Left - 300) -lt 30 -and [math]::Abs($place.Top - $moved.Top - 200) -lt 30)
  Check 'and it is remembered' ((Get-Saved) -match 'mini-place=')

  Close-Main
  Check 'closing the main one leaves it' ((Soon { !(Test-Shown (Get-Main)) }) -and (Test-Shown (Get-Mini)) -and !$App.HasExited)
  Start-Sleep 3
  $only = Get-Private
  Use-Mini; Press-Node 'Abrir Tools'
  Check 'it brings the main one back' (Soon { Test-Shown (Get-Main) })
  Stop-App; Start-Sleep 1

  Start-Hidden
  Check 'it can start alone' ((Soon { Test-Shown (Get-Mini) } 15) -and !(Test-Shown (Get-Main)))
  Start-Sleep 2
  $again = Get-Place
  Check "in the same place: $($again.Left),$($again.Top)" ([math]::Abs($again.Left - $moved.Left) -le 2 -and [math]::Abs($again.Top - $moved.Top) -le 2)
  $lines += "     private memory: $plain MB main, $both MB both, $only MB small after both, $(Get-Private) MB started alone"
  $lines += "     processor with the small one in 60 s: $(Get-Cpu 60) % of a core"
  Use-Mini; Press-Node 'Cerrar la miniventana'
  Check 'closing the last window ends the app' ($App.WaitForExit(8000))
  Check 'and it stays off' ((Get-Saved) -match 'mini=off')

  Reset-Settings "tray=on`nmini-hidden=public`n"
  Start-Hidden; Start-Sleep 4
  $lines += "     private memory hidden, without it: $(Get-Private) MB"
  $helper = [Small]::FindWindowEx([IntPtr]::Zero, [IntPtr]::Zero, 'ToolsSlintDesktop', [NullString]::Value)
  # The menu of the icon: Abrir, Miniventana, Salir.
  [Small]::PostMessage($helper, 0x8002, [IntPtr]::Zero, [IntPtr] 0x1007b) | Out-Null
  Start-Sleep 1; Send-Keys '{UP}{UP}{ENTER}' 800
  Check 'the menu of the icon turns it on' (Soon { Test-Shown (Get-Mini) })
  Stop-App; Start-Sleep 1

  Reset-Settings "mini=on`n"
  Start-Hidden; Soon { Test-Shown (Get-Mini) } 15 | Out-Null
  Use-Mini
  Check 'the public address' (Soon { (Get-Text) -match 'IP p[^|]*\| [\d.:a-f]{7,}' } 25)
  Stop-App; Start-Sleep 1

  # Rows that open files.
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $work | Out-Null
  Copy-Item $Image "$work\uno.png"; Copy-Item $Image "$work\dos.png"
  [IO.File]::WriteAllText("$work\programa.bat", "echo hola > `"$work\RAN`"")
  Reset-Settings
  Start-App 'image-convert'
  $drop = (Get-Nodes | Where-Object { $_.Type -ne 'Text' -and $_.Name -match '^Elige' } | Select-Object -First 1).Name
  Select-Files $drop @("$work\uno.png", "$work\dos.png")
  Press-Node 'Convertir 2 imágenes'
  Wait-Text 'Guardado:' 30 | Out-Null
  # The rows are below what the window shows.
  $box = $Root.Current.BoundingRectangle
  [Windows.Forms.Cursor]::Position = New-Object Drawing.Point ([int]($box.X + $box.Width * 0.65)), ([int]($box.Y + $box.Height * 0.6))
  1..15 | ForEach-Object { [Native]::mouse_event(0x800, 0, 0, [uint32]4294967176, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60 }
  Check 'several files: each has its row' (Soon { @(Get-Nodes | Where-Object { $_.Type -eq 'Button' -and $_.Name -match '^Abrir (uno|dos)\.' }).Count -eq 2 } 30)
  $row = Get-Nodes | Where-Object { $_.Type -eq 'Button' -and $_.Name -match '^Abrir (uno|dos)\.' } | Select-Object -First 1
  $pattern = $null
  $can = $row -and $row.Element.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref] $pattern)
  Check 'and accessibility can press it' $can
  if ($can) {
    $front = $Automation::FocusedElement.Current.ProcessId
    $pattern.Invoke(); Start-Sleep 5
    $new = $Automation::FocusedElement.Current.ProcessId
    Check 'it opens in another program' (($new -ne $front) -and (Get-Text) -notmatch 'No se pudo abrir')
  }
  Stop-App; Start-Sleep 1

  Compress-Archive "$work\programa.bat", "$work\uno.png" "$work\paquete.zip"
  Start-App 'archive'
  $drop = (Get-Nodes | Where-Object { $_.Type -ne 'Text' -and $_.Name -match '^Elige' } | Select-Object -First 1).Name
  Select-Files $drop @("$work\paquete.zip")
  Press-Node 'Extraer todo'
  Check 'a program has no button to open it' ((Soon { @(Get-Nodes | Where-Object { $_.Type -eq 'Button' -and $_.Name -eq 'Abrir uno.png' }).Count } 20) -and !@(Get-Nodes | Where-Object { $_.Type -eq 'Button' -and $_.Name -match 'Abrir programa' }).Count)
  Check 'and nothing ran' (!(Test-Path "$work\RAN"))
} catch { $lines += "FAIL $_" }
Stop-App
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
Reset-Settings
$lines
if ($Out) { $lines + 'done' | Set-Content $Out -Encoding UTF8 }

# The small status window on several monitors with different scales: its size, dragging it from one
# to another, opening it again and taking away the monitor where it is.
# ONLY for a machine that is thrown away: it installs a display driver (see screens.ps1), changes
# the monitors and leaves the settings of the app as a new user has them.
# Usage: mini-screens.ps1 -Program tools-slint.exe -Disposable [-Shots folder]
# Ends with 1 if something failed.
param([Parameter(Mandatory)] [string] $Program, [switch] $Disposable, [string] $Shots)
if (!$Disposable) { throw 'this installs a display driver: use it only on a machine that is thrown away, with -Disposable' }
$Program = Resolve-Path $Program
# Before the other one, so that both see real pixels.
. "$PSScriptRoot\screens.ps1"
. "$PSScriptRoot\driver.ps1"
Add-Type @'
using System; using System.Runtime.InteropServices;
public class Small {
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
  [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
  [DllImport("user32")] public static extern int GetDpiForWindow(IntPtr h);
  [DllImport("user32")] static extern IntPtr GetWindowDpiAwarenessContext(IntPtr h);
  [DllImport("user32")] static extern int GetAwarenessFromDpiAwarenessContext(IntPtr context);
  // 2: it draws itself for each monitor. With less, Windows would stretch it and it would be blurry.
  public static int Awareness(IntPtr h) { return GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(h)); }
}
'@
$script:failed = 0; $folder = "$env:APPDATA\tools-slint"; $cursor = [Windows.Forms.Cursor]
if ($Shots) { $Shots = New-Item -ItemType Directory -Force $Shots }
function Check([string] $What, $Value) { if ($Value) { "ok   $What" } else { "FAIL $What"; $script:failed++; Save-Mini "fail-$failed" } }
function Soon([scriptblock] $Condition, [int] $Seconds = 8) {
  $end = (Get-Date).AddSeconds($Seconds)
  do { if (& $Condition) { return $true }; Start-Sleep -Milliseconds 150 } while ((Get-Date) -lt $end)
  $false
}
function Get-Mini { [Native]::FindWindow('Window Class', 'Tools: miniventana') }
function Get-Place {
  $r = New-Object Small+Rect; [Small]::GetWindowRect((Get-Mini), [ref] $r) | Out-Null
  [pscustomobject]@{ X = $r.Left; Y = $r.Top; Right = $r.Right; Bottom = $r.Bottom; Width = $r.Right - $r.Left; Height = $r.Bottom - $r.Top }
}
function Format-Place($Place) { "$($Place.Width)x$($Place.Height) at $($Place.X),$($Place.Y)" }
function Test-Near($One, $Other) { [math]::Abs($One.X - $Other.X) -le 2 -and [math]::Abs($One.Y - $Other.Y) -le 2 }
function Test-Inside($Place, $Screen) { $Place.X -ge $Screen.WorkX -and $Place.Y -ge $Screen.WorkY -and $Place.Right -le $Screen.WorkRight -and $Place.Bottom -le $Screen.WorkBottom }
function Save-Mini([string] $Name) {
  if (!$Shots -or !(Get-Mini)) { return }
  $place = Get-Place
  $picture = New-Object Drawing.Bitmap ($place.Width + 40), ($place.Height + 40)
  [Drawing.Graphics]::FromImage($picture).CopyFromScreen($place.X - 20, $place.Y - 20, 0, 0, $picture.Size)
  $picture.Save("$Shots\$Name.png"); $picture.Dispose()
}
function Start-Mini {
  # Alone, without the main window. A debug build opens a console, which could cover it.
  $script:App = Start-Process $Program '--hidden' -PassThru -NoNewWindow
  if (!(Soon { (Get-Mini) -ne 0 -and [Small]::IsWindowVisible((Get-Mini)) } 20)) { throw 'the small window does not open' }
  # More than one of its rounds of 2 s, where it could move by itself.
  Start-Sleep 5
}
function Stop-Mini { Stop-App; Start-Sleep 1 }
function Get-Screen([string] $Name) { Get-Screens | Where-Object Name -eq $Name }

# That it is drawn for the scale of its monitor, and nothing is cut.
function Test-Look([string] $What, $Screen) {
  $place = Get-Place; $scale = $Screen.Scale / 100
  Check "${What}: sharp, $($Screen.Scale) % ($(Format-Place $place))" ([Small]::Awareness((Get-Mini)) -eq 2 -and [Small]::GetDpiForWindow((Get-Mini)) -eq 96 * $scale -and [math]::Abs($place.Width - 246 * $scale) -le 1)
  $script:Root = $Automation::FromHandle((Get-Mini)); $nodes = @(Get-Nodes); $names = ($nodes | ForEach-Object Name) -join ' | '
  $out = @($nodes | Where-Object { $_.Name -and ($_.Box.Left -lt $place.X - 1 -or $_.Box.Top -lt $place.Y - 1 -or $_.Box.Right -gt $place.Right + 1 -or $_.Box.Bottom -gt $place.Bottom + 1) })
  $low = ($nodes | Where-Object { $_.Type -eq 'Text' } | ForEach-Object { $_.Box.Bottom } | Measure-Object -Maximum).Maximum; $under = ($place.Bottom - $low) / $scale
  Check "${What}: complete, $([math]::Round($under, 1)) under the last line" ($names -match 'CPU.*RAM.*Red.*Disco.*Encendido' -and !$out.Count -and $under -ge 3 -and $under -le 14)
  if ($out.Count) { "     out: $(($out | ForEach-Object { "$($_.Name) $($_.Box)" }) -join '; ')" }
}
# With the mouse, from its name to a point of a monitor.
function Move-Mini($To, [double] $Across, [double] $Down) {
  $place = Get-Place; $scale = [Small]::GetDpiForWindow((Get-Mini)) / 96
  $from = New-Object Drawing.Point ([int] ($place.X + 40 * $scale)), ([int] ($place.Y + 12 * $scale))
  $end = New-Object Drawing.Point ([int] ($To.X + $To.Width * $Across)), ([int] ($To.Y + $To.Height * $Down))
  $cursor::Position = $from; Start-Sleep -Milliseconds 300
  [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 200
  # Slowly at first, as a hand does: if it leaves the window at once, the drag does not start.
  $side = [math]::Sign($end.X - $from.X)
  foreach ($step in 1..15) { $cursor::Position = New-Object Drawing.Point ($from.X + 2 * $side * $step), $from.Y; Start-Sleep -Milliseconds 30 }
  foreach ($step in 1..50) {
    $cursor::Position = New-Object Drawing.Point ([int] ($from.X + ($end.X - $from.X) * $step / 50)), ([int] ($from.Y + ($end.Y - $from.Y) * $step / 50))
    Start-Sleep -Milliseconds 25
  }
  Start-Sleep -Milliseconds 300
  [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 300
  $script:Dropped = Get-Place
  $cursor::Position = New-Object Drawing.Point 5, 5
  Start-Sleep 6
}
function Test-Move([string] $What, $To, [double] $Across, [double] $Down) {
  Move-Mini $To $Across $Down
  $place = Get-Place; $x = $To.X + $To.Width * $Across; $y = $To.Y + $To.Height * $Down
  Check "${What}: it goes with the mouse ($(Format-Place $Dropped))" ($Dropped.X -lt $x -and $Dropped.Right -gt $x -and $Dropped.Y -le $y -and $Dropped.Y -gt $y - 60)
  Check "${What}: and stays there ($(Format-Place $place))" (Test-Near $place $Dropped)
  Test-Look $What $To
}

try {
  Install-Screens 2
  $main, $right, $left = Get-Screens | ForEach-Object Name
  # One to the left has negative coordinates.
  function Set-Desktop([int] $MainScale, [int] $RightScale, [int] $LeftScale) {
    [Screens]::Put($main, 0, 0, 1920, 1080, $true) + [Screens]::Put($right, 1920, 0, 1920, 1080, $false) + [Screens]::Put($left, -2560, 0, 2560, 1440, $false) + [Screens]::Apply() | ForEach-Object { if ($_) { throw "the monitors are not placed: $_" } }
    Wait-Screens 3
    [Screens]::Zoom($main, $MainScale); [Screens]::Zoom($right, $RightScale); [Screens]::Zoom($left, $LeftScale)
    Start-Sleep 3
  }
  function Reset-Settings { New-Item -ItemType Directory -Force $folder | Out-Null; [IO.File]::WriteAllText("$folder\settings", "mini=on`nmini-hidden=public`n") }

  # Its first time, in the corner, with each scale from the start.
  foreach ($scale in 100, 125, 150) {
    Reset-Settings; Set-Desktop $scale 100 100
    if ($scale -eq 100) { Get-Screens | ForEach-Object { "     $_" } }
    Start-Mini
    $screen = Get-Screen $main; $place = Get-Place
    Test-Look "the main monitor" $screen; Save-Mini "main-$scale"
    Check "in its corner, 16 from the sides ($($screen.WorkRight - $place.Right),$($screen.WorkBottom - $place.Bottom))" ($screen.WorkRight - $place.Right -in 14..18 -and $screen.WorkBottom - $place.Bottom -in 14..18)
    if ($scale -ne 150) { Stop-Mini }
  }
  # The scale changes while it is open.
  foreach ($scale in 125, 100, 150) {
    [Screens]::Zoom($main, $scale); Start-Sleep 6
    $screen = Get-Screen $main; $place = Get-Place
    Test-Look "changed while open" $screen; Save-Mini "changed-$scale"
    Check "still in its corner ($($screen.WorkRight - $place.Right),$($screen.WorkBottom - $place.Bottom))" ($screen.WorkRight - $place.Right -in 14..18 -and $screen.WorkBottom - $place.Bottom -in 14..18)
  }
  Stop-Mini

  foreach ($scales in @(100, 100, 100), @(100, 125, 150), @(150, 100, 125)) {
    "     monitors at $($scales -join ', ') %: main, right, left"
    Reset-Settings; Set-Desktop @scales; Start-Mini
    foreach ($move in @('to the right', $right, 0.5, 0.4), @('to the left', $left, 0.3, 0.6), @('to the main one', $main, 0.4, 0.2)) {
      $what, $name, $across, $down = $move; $screen = Get-Screen $name
      Test-Move $what $screen $across $down
      Save-Mini "$($scales -join '-')-$($what.Split(' ')[-1])"
      $before = Get-Place
      Stop-Mini; Start-Mini
      $after = Get-Place
      Check "${what}: in the same place when it opens again ($(Format-Place $after))" (Test-Near $before $after)
      Test-Look 'opened again' $screen
    }
    Stop-Mini
  }

  "     monitors at 100, 125, 150 %: main, right, left"
  Reset-Settings; Set-Desktop 100 125 150; Start-Mini
  Move-Mini (Get-Screen $left) 0.3 0.6; $before = Get-Place; Stop-Mini
  Check "it is on the left one ($(Format-Place $before))" (Test-Inside $before (Get-Screen $left))
  [Screens]::Remove($left) + [Screens]::Apply() | Out-Null; Wait-Screens 2
  Start-Mini
  $place = Get-Place
  Check "without that monitor, it opens on the first one ($(Format-Place $place))" (Test-Inside $place (Get-Screen $main))
  Test-Look 'without that monitor' (Get-Screen $main); Save-Mini 'removed'
  Stop-Mini; Set-Desktop 100 125 150; Start-Mini
  Check "with it again, it goes back ($(Format-Place (Get-Place)))" (Test-Near (Get-Place) $before)

  # Unplugged for real, with the app open: the device of the monitors goes away.
  Connect-Screens $false; Wait-Screens 1; Start-Sleep 6
  $place = Get-Place
  Check "unplugged while open, it goes to the first one ($(Format-Place $place))" (Test-Inside $place (Get-Screen $main))
  Test-Look 'unplugged while open' (Get-Screen $main); Save-Mini 'unplugged'
  Stop-Mini; Start-Mini
  Check "and opens there ($(Format-Place (Get-Place)))" (Test-Near (Get-Place) $place)
  Connect-Screens $true; Wait-Screens 3
} catch { "FAIL $_ $($_.ScriptStackTrace)"; $failed++; Get-Screens | ForEach-Object { "     $_" } }
finally {
  [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
  if ($App) { Stop-App }
  Remove-Item "$folder\settings" -ErrorAction SilentlyContinue
}
"$failed failed"
exit [int] ($failed -gt 0)

# Drops files on the app with the mouse, as from the Explorer, and reads the screen to see what
# happened. The files come from a small window of this script. Moves the mouse, so do not touch it.
# With administrator rights, it starts itself again without them: with them, Windows does not let
# the Explorer drop files on the app.
# Usage: drag.ps1 -Clip clip.mp4 -Image sample.png [-Program tools-slint.exe] [-Shots folder] [-Out result.txt]
#   The first two are core/data/test/clip.mp4 and core/data/ocr/sample.png.
#   -Shots keeps an image of the screen with the files over the app, and one of each failure.
# Ends with 1 if something failed.
param([Parameter(Mandatory)] [string] $Clip, [Parameter(Mandatory)] [string] $Image, [string] $Program, [string] $Shots, [string] $Out)
. "$PSScriptRoot\driver.ps1"
Add-Type @'
using System; using System.ComponentModel; using System.Runtime.InteropServices; using System.Text;
public class Rights {
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Startup {
    public int size; public string reserved, desktop, title; public int x, y, width, height, columns, rows, fill, flags; public short show, extra; public IntPtr more, input, output, error;
  }
  [StructLayout(LayoutKind.Sequential)] struct Started { public IntPtr process, thread; public int id, threadId; }
  [StructLayout(LayoutKind.Sequential)] struct Label { public IntPtr sid; public uint attributes; }
  [DllImport("advapi32", SetLastError = true)] static extern bool SaferCreateLevel(uint scope, uint level, uint open, out IntPtr handle, IntPtr reserved);
  [DllImport("advapi32", SetLastError = true)] static extern bool SaferComputeTokenFromLevel(IntPtr level, IntPtr from, out IntPtr token, uint flags, IntPtr reserved);
  [DllImport("advapi32", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool ConvertStringSidToSid(string text, out IntPtr sid);
  [DllImport("advapi32", SetLastError = true)] static extern bool SetTokenInformation(IntPtr token, int kind, ref Label value, int size);
  [DllImport("advapi32", SetLastError = true)] static extern bool GetTokenInformation(IntPtr token, int kind, IntPtr value, int size, out int needed);
  [DllImport("advapi32", SetLastError = true)] static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
  [DllImport("advapi32")] static extern IntPtr GetSidSubAuthority(IntPtr sid, uint at);
  [DllImport("advapi32", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool CreateProcessAsUser(IntPtr token, string program, StringBuilder line, IntPtr a, IntPtr b, bool inherit, uint flags, IntPtr environment, string folder, ref Startup startup, out Started started);
  [DllImport("user32")] public static extern bool MoveWindow(IntPtr h, int x, int y, int width, int height, bool paint);
  [DllImport("user32")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32")] static extern bool IsWindow(IntPtr h);
  [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32")] static extern bool GetWindowRect(IntPtr h, int[] r);
  [DllImport("user32")] static extern bool GetCursorPos(int[] r);
  [DllImport("user32")] static extern IntPtr WindowFromPoint(long p);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder t, int n);
  [DllImport("user32")] static extern int GetWindowThreadProcessId(IntPtr h, out int p);
  public static string About(IntPtr h) { var r = new int[4]; GetWindowRect(h, r); var t = new StringBuilder(99); GetClassName(h, t, 99); int p; GetWindowThreadProcessId(h, out p); return h + " " + t + " process " + p + " exists " + IsWindow(h) + " visible " + IsWindowVisible(h) + " at " + string.Join(",", r); }
  public static string UnderMouse() { var r = new int[2]; GetCursorPos(r); return About(WindowFromPoint(((long) r[1] << 32) | (uint) r[0])); }
  static void Need(bool done) { if (!done) throw new Win32Exception(); }
  // Without the group of administrators, and with the integrity that the programs of a user have.
  public static int StartWithout(string line) {
    IntPtr level, token; var label = new Label { attributes = 0x20 };
    Need(SaferCreateLevel(2, 0x20000, 1, out level, IntPtr.Zero));
    Need(SaferComputeTokenFromLevel(level, IntPtr.Zero, out token, 0, IntPtr.Zero));
    Need(ConvertStringSidToSid("S-1-16-8192", out label.sid));
    Need(SetTokenInformation(token, 25, ref label, Marshal.SizeOf(label)));
    var startup = new Startup(); startup.size = Marshal.SizeOf(startup); Started started;
    Need(CreateProcessAsUser(token, null, new StringBuilder(line), IntPtr.Zero, IntPtr.Zero, false, 0x08000000, IntPtr.Zero, null, ref startup, out started));
    return started.id;
  }
  // 0x2000 for the programs of a user, 0x3000 for those of an administrator.
  public static int Integrity(IntPtr process) {
    IntPtr token; int needed; Need(OpenProcessToken(process, 8, out token));
    var value = Marshal.AllocHGlobal(256); Need(GetTokenInformation(token, 25, value, 256, out needed));
    return Marshal.ReadInt32(GetSidSubAuthority(Marshal.ReadIntPtr(value), 0));
  }
}
'@
function Get-Integrity([Diagnostics.Process] $Process) { [Rights]::Integrity($Process.Handle) }

if ((Get-Integrity (Get-Process -Id $PID)) -gt 0x2000) {
  $result = "$env:TEMP\tools-slint-drag.txt"; Remove-Item $result -ErrorAction SilentlyContinue
  $line = "powershell.exe -NoProfile -STA -ExecutionPolicy Bypass -File `"$PSCommandPath`" -Clip `"$(Resolve-Path $Clip)`" -Image `"$(Resolve-Path $Image)`" -Program `"$(Resolve-Path $Program)`" -Out `"$result`""
  if ($Shots) { $line += " -Shots `"$(New-Item -ItemType Directory -Force $Shots)`"" }
  $child = Get-Process -Id ([Rights]::StartWithout($line))
  if (!$child.WaitForExit(300000)) { Stop-Process -Id $child.Id -Force; 'FAIL the test did not end' }
  $lines = @(Get-Content $result -Encoding UTF8 -ErrorAction SilentlyContinue)
  $lines
  if ($Out) { $lines | Set-Content $Out -Encoding UTF8 }
  exit [int] ($lines -notcontains 'done' -or [bool] ($lines -match '^FAIL'))
}

$lines = @(); $work = "$env:TEMP\tools-slint-drag"; $cursor = [Windows.Forms.Cursor]
$screen = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$corner = New-Object Drawing.Point ($screen.Right - 50), ($screen.Top + 100)
function Save-Screen([string] $Name) {
  if (!$Shots) { return }
  $picture = New-Object Drawing.Bitmap $screen.Width, $screen.Height
  [Drawing.Graphics]::FromImage($picture).CopyFromScreen($screen.Left, $screen.Top, 0, 0, $picture.Size)
  $picture.Save("$Shots\$Name.png"); $picture.Dispose()
}
function Check([string] $What, $Value) {
  $script:lines += $(if ($Value) { "ok   $What" } else { "FAIL $What  $(try { Get-Text } catch { '' })"; Save-Screen "fail-$($lines.Count)" })
  # Now, in case the test does not end.
  if ($Out) { $lines | Set-Content $Out -Encoding UTF8 }
}
function Soon([scriptblock] $Condition, [int] $Seconds = 30) {
  $end = (Get-Date).AddSeconds($Seconds)
  do { if (& $Condition) { return $true }; Start-Sleep -Milliseconds 150 } while ((Get-Date) -lt $end)
  $false
}

# The window that has the files. It has its own thread, since dragging keeps it busy until the end.
$sourceBody = {
  param($Files, $Point, $Shared)
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $form = New-Object Windows.Forms.Form -Property @{ FormBorderStyle = 'None'; StartPosition = 'Manual'; TopMost = $true; ShowInTaskbar = $false; BackColor = 'Orange' }
  $form.Bounds = New-Object Drawing.Rectangle ($Point.X - 40), ($Point.Y - 30), 80, 60
  $form.Add_MouseDown({
    $Shared.State = 'dragging'
    $form.DoDragDrop((New-Object Windows.Forms.DataObject ([Windows.Forms.DataFormats]::FileDrop), $Files), 'Copy') | Out-Null
    $Shared.State = 'ended'
  })
  $form.Add_Shown({ $Shared.Window = $form.Handle; $Shared.State = 'ready' })
  [Windows.Forms.Application]::Run($form)
}
function Start-Drag([string[]] $Files) {
  $script:Shared = [hashtable]::Synchronized(@{ State = '' })
  $space = [runspacefactory]::CreateRunspace(); $space.ApartmentState = 'STA'; $space.ThreadOptions = 'ReuseThread'; $space.Open()
  $script:Source = [powershell]::Create(); $Source.Runspace = $space
  $Source.AddScript($sourceBody).AddArgument($Files).AddArgument($corner).AddArgument($Shared) | Out-Null
  $script:Running = $Source.BeginInvoke()
  if (!(Soon { $Shared.State -eq 'ready' } 15)) { throw "no window to drag from: $($Source.Streams.Error)" }
  $cursor::Position = $corner
  Start-Sleep -Milliseconds 200
  [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
  if (!(Soon { $Shared.State -eq 'dragging' } 5)) { throw "the mouse does not start the drag: state '$($Shared.State)', closed $($Running.IsCompleted), mouse at $($cursor::Position), $($Source.Streams.Error.ReadAll()); $([Rights]::About($Shared.Window)); under the mouse: $([Rights]::UnderMouse())" }
}
function Move-Mouse([Drawing.Point] $To) {
  $from = $cursor::Position
  foreach ($step in 1..20) {
    $cursor::Position = New-Object Drawing.Point ([int] ($from.X + ($To.X - $from.X) * $step / 20)), ([int] ($from.Y + ($To.Y - $from.Y) * $step / 20))
    Start-Sleep -Milliseconds 20
  }
  Start-Sleep -Milliseconds 300
}
function Stop-Drag {
  [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
  $ended = Soon { $Shared.State -eq 'ended' } 5
  [Rights]::PostMessage($Shared.Window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
  $Running.AsyncWaitHandle.WaitOne(5000) | Out-Null
  $Source.Runspace.Dispose(); $Source.Dispose()
  if (!$ended) { throw 'the drag does not end' }
}
# The place for files, which says that they can be dropped.
function Get-Zone { (Get-Nodes | Where-Object { $_.Type -eq 'Button' -and $_.Name -match 'su.lta(lo|los|las) aqu' } | Select-Object -First 1).Box }
function Get-Middle { $zone = Get-Zone; New-Object Drawing.Point ([int] ($zone.X + $zone.Width / 2)), ([int] ($zone.Y + $zone.Height / 2)) }
# The background of the place for files, near its corner, where there is no text.
function Get-Color {
  $zone = Get-Zone; $dot = New-Object Drawing.Bitmap 1, 1
  [Drawing.Graphics]::FromImage($dot).CopyFromScreen([int] $zone.X + 14, [int] $zone.Y + 14, 0, 0, $dot.Size)
  $dot.GetPixel(0, 0).Name
}
function Drop-Files([string[]] $Files) { Start-Drag $Files; Move-Mouse (Get-Middle); Stop-Drag }
function Open-App([string] $Tool) {
  Start-App $Tool
  # Leaves room for the window that has the files.
  [Rights]::MoveWindow($Window, $screen.Left, $screen.Top, [math]::Min(1000, $screen.Width - 110), [math]::Min(740, $screen.Height), $true) | Out-Null
  Start-Sleep -Milliseconds 500
}
function Test-Alive { $App.Refresh(); !$App.HasExited }
function Test-Start([string] $Path, [string] $Start) {
  if (!(Soon { (Test-Path -LiteralPath $Path) -and (Get-Item -LiteralPath $Path).Length -gt 0 })) { return $false }
  [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Path)).Substring(0, 200).Contains($Start)
}
function New-Pdf([string] $Path, [int] $Pages) {
  $kids = (1..$Pages | ForEach-Object { "$($_ + 2) 0 R" }) -join ' '
  $objects = @('<< /Type /Catalog /Pages 2 0 R >>', "<< /Type /Pages /Kids [$kids] /Count $Pages >>") + @('<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>') * $Pages
  $text = "%PDF-1.4`n"; $places = ''
  foreach ($at in 1..$objects.Count) { $places += "{0:d10} 00000 n `n" -f $text.Length; $text += "$at 0 obj`n$($objects[$at - 1])`nendobj`n" }
  $size = $objects.Count + 1
  [IO.File]::WriteAllText($Path, "${text}xref`n0 $size`n0000000000 65535 f `n${places}trailer`n<< /Size $size /Root 1 0 R >>`nstartxref`n$($text.Length)`n%%EOF`n", [Text.Encoding]::ASCII)
}

try {
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $work, "$work\Carpeta de fotos" | Out-Null
  $pdfs = 'Año nuevo.pdf', 'informe de gestión.pdf', 'última página.pdf' | ForEach-Object { "$work\$_" }
  foreach ($at in 0..2) { New-Pdf $pdfs[$at] ($at + 1) }
  $photo = "$work\Canción del niño.png"; Copy-Item $Image $photo
  $video = "$work\Vídeo del cumpleaños.mp4"; Copy-Item $Clip $video
  $notes = "$work\notas de la reunión.txt"; Set-Content $notes 'hola' -Encoding UTF8
  $before = Get-FileHash ($pdfs + $photo + $video + $notes) | ForEach-Object Hash

  Open-App 'pdf-merge'
  Check 'the app runs without administrator rights' ((Get-Integrity $App) -eq 0x2000)
  $plain = Get-Color
  Start-Drag $pdfs
  Check 'nothing changes before the files are over the app' ((Get-Color) -eq $plain)
  Move-Mouse (Get-Middle)
  $over = Get-Color
  Save-Screen 'over'
  Check "the place for files is highlighted ($plain, $over)" ($over -ne $plain)
  Move-Mouse $corner
  Check 'and not after leaving' ((Get-Color) -eq $plain)
  Stop-Drag
  Start-Sleep -Milliseconds 500
  Check 'leaving without dropping adds nothing' ((Get-Text) -notmatch '\.pdf')

  Drop-Files $notes
  Check 'a text is not a PDF' (Wait-Text 'notas de la reunión\.txt.*No es un PDF')
  Check 'the place is as before after dropping' ((Get-Color) -eq $plain)
  Press-Node 'Quitar notas de la reunión.txt'
  Drop-Files "$work\Carpeta de fotos"
  Check 'nor is a folder' (Wait-Text '«Carpeta de fotos» es una carpeta')
  Drop-Files $pdfs
  Check 'it goes on: three PDF at once, in order' (Wait-Text 'Año nuevo\.pdf.*informe de gestión\.pdf.*última página\.pdf')
  Check 'with their pages' (Wait-Text 'Unir 6 páginas')
  Press-Node 'Unir 6 páginas'
  Check 'they are merged' ((Wait-Text 'Guardado: documentos unidos\.pdf') -and (Test-Start "$work\documentos unidos.pdf" '%PDF-'))
  Check 'the app is still the same one' (Test-Alive)
  Stop-App

  Open-App 'image-convert'
  Drop-Files $photo
  Check 'an image' (Wait-Text 'Canción del niño\.png')
  Press-Node 'WebP'
  Press-Node 'Convertir'
  Check 'it is converted' ((Wait-Text 'Guardado: Canción del niño\.webp') -and (Test-Start "$work\Canción del niño.webp" 'WEBP'))
  Stop-App

  Open-App 'video-cut'
  Drop-Files $notes
  Check 'a text is not a video' (Wait-Text 'notas de la reunión\.txt.*(no se admite|dañado)')
  Drop-Files $video
  Check 'a video takes its place' ((Wait-Text 'Vídeo del cumpleaños\.mp4.*H\.264 de 120 × 160') -and (Get-Text) -notmatch 'notas de la')
  Set-Field 'Inicio' '2.5'; Set-Field 'Final' '5'
  Press-Node 'Recortar'
  Check 'it is cut' ((Wait-Text 'Guardado: Vídeo del cumpleaños \(recorte\)\.mp4') -and (Test-Start "$work\Vídeo del cumpleaños (recorte).mp4" 'ftyp'))
  Check 'the app is still the same one' (Test-Alive)
  Stop-App
  Check 'the original files are the same' (!(Compare-Object $before (Get-FileHash ($pdfs + $photo + $video + $notes) | ForEach-Object Hash) -SyncWindow 0))
} catch { $lines += "FAIL $_ $($_.ScriptStackTrace)"; Save-Screen 'error' }
finally {
  [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
  if ($App) { Stop-App }
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
$lines
if ($Out) { $lines + 'done' | Set-Content $Out -Encoding UTF8 }
# If something failed in the middle of a drag, its thread would keep a plain exit waiting.
[Environment]::Exit([int] [bool] ($lines -match '^FAIL'))

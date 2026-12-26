whoami /groups | Select-String 'Mandatory|Administrators'
"session $((Get-Process -Id $PID).SessionId), interactive $([Environment]::UserInteractive), sta $([Threading.Thread]::CurrentThread.ApartmentState)"
Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System | Format-List EnableLUA, ConsentPromptBehaviorAdmin, FilterAdministratorToken
Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -or $_.Name -eq 'explorer' } | Format-Table Name, SessionId, MainWindowTitle
. ./scripts/ui-tests/windows/driver.ps1
[Windows.Forms.Screen]::PrimaryScreen.Bounds
$body = {
  param($x, $files, $shared)
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $form = New-Object Windows.Forms.Form -Property @{ FormBorderStyle = 'None'; StartPosition = 'Manual'; Location = "$x, 200"; Size = '150, 100'; TopMost = $true; ShowInTaskbar = $false }
  if ($files) {
    $form.BackColor = 'Orange'
    $form.Add_MouseDown({ $shared.down = $true; $shared.effect = [string] $form.DoDragDrop((New-Object Windows.Forms.DataObject ([Windows.Forms.DataFormats]::FileDrop), ([string[]] $files)), 'Copy') }.GetNewClosure())
  } else {
    $form.AllowDrop = $true
    $form.Add_DragEnter({ $_.Effect = 'Copy'; $shared.enter = $true }.GetNewClosure())
    $form.Add_DragDrop({ $shared.dropped = $_.Data.GetData('FileDrop') -join ';' }.GetNewClosure())
  }
  [Windows.Forms.Application]::Run($form)
}
function Start-Form($x, $files, $shared) {
  $space = [runspacefactory]::CreateRunspace(); $space.ApartmentState = 'STA'; $space.ThreadOptions = 'ReuseThread'; $space.Open()
  $shell = [powershell]::Create(); $shell.Runspace = $space
  $shell.AddScript($body).AddArgument($x).AddArgument($files).AddArgument($shared) | Out-Null
  $shell.BeginInvoke() | Out-Null
  $shell
}
$shared = [hashtable]::Synchronized(@{})
$one = Start-Form 100 @("$env:TEMP\a.txt", "$env:TEMP\b.txt") $shared
$two = Start-Form 600 $null $shared
Start-Sleep 3
$cursor = [Windows.Forms.Cursor]
$cursor::Position = '150, 250'; Start-Sleep -Milliseconds 300
"cursor at $($cursor::Position)"
[Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 300
foreach ($step in 1..20) { $cursor::Position = "$(150 + 25 * $step), 250"; Start-Sleep -Milliseconds 30 }
$image = New-Object Drawing.Bitmap 1024, 768
[Drawing.Graphics]::FromImage($image).CopyFromScreen(0, 0, 0, 0, $image.Size)
$image.Save("$PWD\probe.png")
[Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep 1
$shared
$one.Streams.Error; $two.Streams.Error
exit 0

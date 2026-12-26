# Drives the installed Windows app through UI Automation. Load it with ". driver.ps1", in the
# desktop session of the user: a remote or service session has no windows.
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public class Native {
  [DllImport("user32")] public static extern bool SetProcessDPIAware();
  [DllImport("user32")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  [DllImport("user32")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
}
'@
[Native]::SetProcessDPIAware() | Out-Null
$Automation = [Windows.Automation.AutomationElement]
if (!$Program) { $Program = "$env:LOCALAPPDATA\Programs\Tools Slint\tools-slint.exe" }

function Start-App([string[]] $Arguments) {
  $options = @{ FilePath = $Program; PassThru = $true }
  if ($Arguments) { $options.ArgumentList = $Arguments }
  # A debug build opens a console, which covers other windows.
  if ($NoConsole) { $options.NoNewWindow = $true }
  $script:App = Start-Process @options
  $end = (Get-Date).AddSeconds(20)
  do { Start-Sleep -Milliseconds 50; $script:Window = [Native]::FindWindow('Window Class', 'Tools Slint') } while ($Window -eq 0 -and (Get-Date) -lt $end)
  Start-Sleep 1
  Set-Front
  $script:Root = $Automation::FromHandle($Window)
}
function Stop-App { Stop-Process -Id $App.Id -Force -ErrorAction SilentlyContinue }

# Windows only lets a program take the front after some key.
function Set-Front {
  [Native]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); [Native]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
  [Native]::SetForegroundWindow($Window) | Out-Null
  Start-Sleep -Milliseconds 150
}

# Everything on the screen: type, name, value, element and place.
function Get-Nodes {
  foreach ($element in $Root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)) {
    try { $current = $element.Current } catch { continue }
    $pattern = $null; $value = ''
    if ($element.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref] $pattern)) { $value = $pattern.Current.Value }
    [pscustomobject]@{ Type = $current.ControlType.ProgrammaticName.Split('.')[1]; Name = $current.Name; Value = $value; Element = $element; Box = $current.BoundingRectangle }
  }
}
function Get-Text { (Get-Nodes | ForEach-Object { $_.Name; $_.Value } | Where-Object { $_ }) -join ' | ' }
function Wait-Text([string] $Pattern, [int] $Seconds = 15) {
  $end = (Get-Date).AddSeconds($Seconds)
  while ((Get-Date) -lt $end) { if ((Get-Text) -match $Pattern) { return $true }; Start-Sleep -Milliseconds 250 }
  $false
}
function Find-Node([string] $Name, [int] $Seconds = 4) {
  $end = (Get-Date).AddSeconds($Seconds)
  do {
    $found = @(Get-Nodes | Where-Object { $_.Name -eq $Name -and $_.Type -ne 'Text' })
    if ($found.Count) { return $found[-1] }
    Start-Sleep -Milliseconds 100
  } while ((Get-Date) -lt $end)
  throw "no '$Name' in: $(Get-Text)"
}

# The accessibility action of a control. Expandable rows, such as the categories, expand or collapse.
function Press-Node([string] $Name) {
  $element = (Find-Node $Name).Element
  $pattern = $null
  if ($element.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref] $pattern)) { $pattern.Invoke() }
  elseif ($element.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref] $pattern)) { $pattern.Toggle() }
  elseif ($element.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref] $pattern)) { $pattern.Select() }
  elseif ($element.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern, [ref] $pattern)) {
    if ($pattern.Current.ExpandCollapseState -eq 'Expanded') { $pattern.Collapse() } else { $pattern.Expand() }
  }
  else { throw "no action for '$Name'" }
  Start-Sleep -Milliseconds 250
}
# With the mouse, for what the action does not cover.
function Click-Node([string] $Name) {
  $box = (Find-Node $Name).Box
  [Windows.Forms.Cursor]::Position = New-Object Drawing.Point ([int]($box.X + $box.Width / 2)), ([int]($box.Y + $box.Height / 2))
  Start-Sleep -Milliseconds 150
  [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60; [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
  Start-Sleep -Milliseconds 250
}
function Send-Keys([string] $Keys, [int] $Wait = 150) { [Windows.Forms.SendKeys]::SendWait($Keys); Start-Sleep -Milliseconds $Wait }
# Replaces the text of a field.
function Set-Field([string] $Name, [string] $Text) {
  $pattern = $null
  if (!(Find-Node $Name).Element.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref] $pattern)) { throw "'$Name' has no text" }
  $pattern.SetValue($Text)
  Start-Sleep -Milliseconds 250
}
function Open-Tool([string] $Name) {
  Set-Front
  Send-Keys '^k' 250
  [Windows.Forms.Clipboard]::SetText($Name)
  Send-Keys '^v' 250
  Send-Keys '{ENTER}' 500
}
# Files for a place that asks for them, with the dialog of the system.
function Select-Files([string] $Place, [string[]] $Files) {
  Click-Node $Place
  Start-Sleep 2
  [Windows.Forms.Clipboard]::SetText((($Files | ForEach-Object { "`"$_`"" }) -join ' '))
  Send-Keys '^v' 300
  Send-Keys '{ENTER}' 1500
}

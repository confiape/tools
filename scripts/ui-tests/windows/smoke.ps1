# Opens every tool from the search and checks that it draws its controls.
# Usage: smoke.ps1 -Tools tools.json [-Out result.txt]   The list comes from tools.py.
param([Parameter(Mandatory)] [string] $Tools, [string] $Out)
. "$PSScriptRoot\driver.ps1"
$list = Get-Content $Tools -Raw -Encoding UTF8 | ConvertFrom-Json
$lines = @()
Start-App
foreach ($tool in $list) {
  try {
    Open-Tool $tool.name
    $nodes = @(Get-Nodes)
    $title = @($nodes | Where-Object { $_.Type -eq 'Text' -and $_.Name -eq $tool.name }).Count
    $controls = @($nodes | Where-Object { $_.Type -in 'Button', 'Edit', 'CheckBox', 'RadioButton', 'ComboBox' }).Count
    if (!$title -or $controls -lt 6) { throw "title $title, controls $controls" }
  } catch { $lines += "FAIL $($tool.id): $_" }
}
$memory = [math]::Round((Get-Process -Id $App.Id).PrivateMemorySize64 / 1MB, 1)
$lines += "$($list.Count - $lines.Count) of $($list.Count) tools opened. Private memory: $memory MB"
Stop-App
$lines
if ($Out) { $lines + 'done' | Set-Content $Out -Encoding UTF8 }

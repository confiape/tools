# «Traducir lo que suena» with the real program and models, and a recording that sounds in this computer: it needs an
# output of sound, and nothing else should sound. What is not in the cache is downloaded.
# Usage: listener.ps1 -Speech speech.wav [-Words 'país','pregunta'] [-Program tools-slint.exe] [-Shots folder] [-Out result.txt]
param([Parameter(Mandatory)] [string] $Speech, [string[]] $Words = @(), [string] $Program, [string] $Shots, [string] $Out)
$NoConsole = $true
. "$PSScriptRoot\driver.ps1"
$lines = @(); $failed = 0
function Say([string] $Line) { $script:lines += $Line; Write-Host $Line }
function Check([string] $What, $Value) {
  if ($Value) { Say "ok   $What" } else { $script:failed++; Say "FAIL $What  $(try { Get-Text } catch { '' })" }
}
function Soon([scriptblock] $Condition, [int] $Seconds = 20) {
  $end = (Get-Date).AddSeconds($Seconds)
  do { if (& $Condition) { return $true }; Start-Sleep -Milliseconds 250 } while ((Get-Date) -lt $end)
  $false
}
function Get-Engines { @(Get-Process tools-listener -ErrorAction SilentlyContinue) }
function Save-Shot([string] $Name) {
  if (!$Shots) { return }
  New-Item -ItemType Directory -Force $Shots | Out-Null
  $box = $Root.Current.BoundingRectangle
  $image = New-Object Drawing.Bitmap ([int]$box.Width), ([int]$box.Height)
  [Drawing.Graphics]::FromImage($image).CopyFromScreen([int]$box.X, [int]$box.Y, 0, 0, $image.Size)
  $image.Save((Join-Path (Resolve-Path $Shots) "listener-$Name.png"))
}
function Test-Words { $text = Get-Text; $text -match 'Historial' -and !($Words | Where-Object { $text -notmatch $_ }) }
function Open-Listener { Start-App 'listener'; Check 'it is ready, and does not listen' ((Wait-Text 'Escuchar' 20) -and !(Get-Engines)) }
function Start-Listening { Press-Node 'Escuchar'; Check 'it listens' (Wait-Text 'Escuchando el sonido' 90) }

try {
  Start-App 'listener'
  Start-Sleep 3
  if ((Get-Text) -match 'Descargar el traductor') {
    Check 'explains the download' ((Get-Text) -match 'huggingface.co')
    Save-Shot 'download'
    Press-Node 'Descargar el traductor'
    Check 'it downloads' (Soon { (Get-Text) -match 'Escuchar' } 1500)
  }
  Check 'it is ready, and does not listen' ((Wait-Text 'Escuchar') -and !(Get-Engines))
  Save-Shot 'ready'
  Start-Listening
  $player = New-Object Media.SoundPlayer (Resolve-Path $Speech).Path
  $player.PlaySync()
  Check 'the translation comes' (Soon { Test-Words } 120)
  Say "     engine: $([int]((Get-Engines)[0].WorkingSet64 / 1MB)) MB, window: $([int]((Get-Process -Id $App.Id).WorkingSet64 / 1MB)) MB"
  Save-Shot 'history'
  Press-Node 'Detener'
  Check 'stops listening' (Soon { !(Get-Engines) } 5)
  Check 'what was said stays' (Test-Words)

  Start-Listening
  $App.CloseMainWindow() | Out-Null
  Check 'ends with the window' (Soon { !(Get-Engines) -and !(Get-Process -Id $App.Id -ErrorAction SilentlyContinue) } 10)

  Open-Listener
  Start-Listening
  Stop-App
  Check 'ends if the app is killed' (Soon { !(Get-Engines) } 5)

  Open-Listener
  Start-Listening
  Get-Engines | Stop-Process -Force
  Check 'a crash is explained, and the window stays' (Wait-Text 'de forma inesperada' 5)
  Save-Shot 'crash'
} catch { $failed++; Say "FAIL $_ $($_.ScriptStackTrace)" } finally {
  Stop-App
  Get-Engines | Stop-Process -Force
  if ($Out) { $lines | Set-Content $Out -Encoding UTF8 }
}
exit [int]($failed -gt 0)

# The tools for video, audio and the text of images, with the decoders of Windows. Uses the
# clipboard, and leaves nothing in Downloads unless -Net is given.
# Usage: media.ps1 -Clip clip.mp4 -Image sample.png [-More folder] [-Long long.mp4] [-Net] [-Out result.txt]
#   The first two are core/data/test/clip.mp4 and core/data/ocr/sample.png.
#   -More has other videos (HEVC, AV1, VP9, MOV), and tells what this Windows can decode.
#   -Long is a video of an hour or more, to close and cancel in the middle.
#   -Net downloads two videos of a list.
param([Parameter(Mandatory)] [string] $Clip, [Parameter(Mandatory)] [string] $Image, [string] $More, [string] $Long, [switch] $Net, [string] $Out)
. "$PSScriptRoot\driver.ps1"
$lines = @(); $work = "$env:TEMP\tools-slint-media"; $cache = "$env:LOCALAPPDATA\tools-slint\cache"
function Check([string] $What, $Value) { $script:lines += $(if ($Value) { "ok   $What" } else { "FAIL $What  $(try { $text = Get-Text; $text.Substring([math]::Max(0, $text.Length - 600)) } catch { '' })" }) }
function Soon([scriptblock] $Condition, [int] $Seconds = 30) {
  $end = (Get-Date).AddSeconds($Seconds)
  do { if (& $Condition) { return $true }; Start-Sleep -Milliseconds 250 } while ((Get-Date) -lt $end)
  $false
}
function Reset-Work { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $work | Out-Null }
function Get-Left { @(Get-ChildItem $work -Recurse -Force | ForEach-Object Name | Sort-Object) }
function Get-Workers { @(Get-Process tools-slint -ErrorAction SilentlyContinue | Where-Object Id -ne $App.Id) }
# The place for files has a name that starts with what it asks for.
function Add-File([string] $Path) {
  $place = Get-Nodes | Where-Object { $_.Type -ne 'Text' -and $_.Name -match '^Elige' } | Select-Object -First 1
  Select-Files $place.Name @($Path)
}
function Test-File([string] $Name, [byte[]] $Start) {
  $path = "$work\$Name"
  if (!(Soon { (Test-Path $path) -and (Get-Item $path).Length -gt 1000 })) { return $false }
  $bytes = [IO.File]::ReadAllBytes($path)
  -not (Compare-Object $bytes[0..($Start.Length - 1)] $Start -SyncWindow 0)
}

try {
  Reset-Work
  Copy-Item $Clip "$work\clip.mp4"; Copy-Item $Image "$work\sample.png"
  $hash = (Get-FileHash "$work\clip.mp4").Hash
  Start-App 'video-gif'
  Add-File "$work\clip.mp4"
  Check 'the video is described' (Wait-Text 'H\.264 de 120 × 160')
  Set-Field 'Final' '0:03'
  Check 'the size is estimated' (Wait-Text 'Pesará entre')
  Press-Node 'Crear GIF'
  Check 'GIF' (Test-File 'clip.gif' ([Text.Encoding]::ASCII.GetBytes('GIF89a')))
  Stop-App

  Start-App 'video-cut'
  Add-File "$work\clip.mp4"
  Wait-Text 'H\.264' | Out-Null
  Set-Field 'Inicio' '2.5'; Set-Field 'Final' '5'
  Press-Node 'Recortar'
  Check 'cut' (Soon { Test-Path "$work\clip (recorte).mp4" })
  Check 'the original is the same' ((Get-FileHash "$work\clip.mp4").Hash -eq $hash)
  Stop-App

  Start-App 'audio-extract'
  Add-File "$work\clip.mp4"
  Wait-Text 'H\.264' | Out-Null
  Press-Node 'Guardar audio'
  Check 'MP3' (Soon { (Test-Path "$work\clip.mp3") -and (Get-Item "$work\clip.mp3").Length -gt 50000 })
  Press-Node 'Original'
  Check 'the copy is offered' (Wait-Text 'en M4A')
  Press-Node 'Guardar audio'
  Check 'M4A' (Soon { Test-Path "$work\clip.m4a" })
  Stop-App

  Start-App 'image-text'
  Add-File "$work\sample.png"
  Check 'the text of a file' (Wait-Text 'El niño comió piña en Málaga\.' 30)
  Stop-App
  Start-App 'image-text'
  [Windows.Forms.Clipboard]::SetText('sin imagen')
  Press-Node 'Pegar una imagen'
  Check 'without an image' (Wait-Text 'No hay una imagen copiada')
  $picture = [Drawing.Image]::FromFile("$work\sample.png")
  # As a screenshot is: only the bitmap of Windows.
  [Windows.Forms.Clipboard]::SetImage($picture)
  Press-Node 'Pegar una imagen'
  Check 'the text of the clipboard' (Wait-Text 'let total = 42;' 30)
  $picture.Dispose()
  Stop-App
  Check 'only results are left' (((Get-Left) -join ', ') -eq 'clip (recorte).mp4, clip.gif, clip.m4a, clip.mp3, clip.mp4, sample.png')

  if ($More) {
    foreach ($video in Get-ChildItem $More -File) {
      Reset-Work
      $copy = "$work\$($video.Name)"; Copy-Item $video.FullName $copy
      Start-App 'video-gif'
      Add-File $copy
      Wait-Text 'Pesará entre|dañado|no tiene video' | Out-Null
      try {
        Set-Field 'Final' '0:02'
        Press-Node 'Crear GIF'
        Wait-Text 'Guardado|guardado|no tiene|no puede|No se|dañado' 60 | Out-Null
      } catch { }
      $made = Get-ChildItem $work -Filter *.gif | Select-Object -First 1
      $lines += "     GIF of $($video.Name): $(if ($made) { "$($made.Length) bytes" } else { $text = Get-Text; $text.Substring([math]::Max(0, $text.Length - 300)) })"
      Stop-App
    }
  }

  if ($Long) {
    foreach ($way in 'cancel', 'another tool', 'close') {
      Reset-Work
      New-Item -ItemType HardLink "$work\largo.mp4" -Target $Long -ErrorAction SilentlyContinue | Out-Null
      if (!(Test-Path "$work\largo.mp4")) { Copy-Item $Long "$work\largo.mp4" }
      Start-App 'audio-extract'
      Add-File "$work\largo.mp4"
      Wait-Text 'H\.264' | Out-Null
      Press-Node 'Guardar audio'
      $started = Soon { (Get-Workers).Count -gt 0 } 5
      Start-Sleep 1
      if ($way -eq 'cancel') { Press-Node 'Cancelar' }
      elseif ($way -eq 'another tool') { Open-Tool 'Base64' }
      else { $App.CloseMainWindow() | Out-Null; $App.WaitForExit(10000) | Out-Null }
      Check "$way in the middle: nothing is left" ($started -and (Soon { (Get-Workers).Count -eq 0 } 8) -and (Soon { ((Get-Left) -join ', ') -eq 'largo.mp4' } 8))
      Stop-App
    }
  }

  if ($Net) {
    $downloads = (New-Object -ComObject Shell.Application).NameSpace('shell:Downloads').Self.Path
    $folder = "$downloads\Official Blender Open Movies"
    Start-App 'video-download'
    Set-Field 'Enlace del video o de la lista' 'https://www.youtube.com/playlist?list=PL6B3937A5D230E335'
    Press-Node 'Buscar'
    Check 'a list' (Wait-Text 'Official Blender Open Movies' 90)
    Press-Node 'Desmarcar todos'
    @(Get-Nodes | Where-Object Type -eq 'CheckBox')[-2..-1] | ForEach-Object { Press-Node $_.Name }
    Press-Node 'Solo audio'; Press-Node 'MP3'
    Press-Node 'Descargar 2 videos'
    Check 'the summary' (Wait-Text '2 videos guardados en la carpeta' 240)
    Check 'two MP3 in their folder' (@(Get-ChildItem $folder -Filter *.mp3).Count -eq 2)
    Check 'and nothing in the cache' (@(Get-ChildItem "$cache\media" -Recurse -Force -File -ErrorAction SilentlyContinue).Count -eq 0)
    Press-Node 'Marcar todos'; Press-Node 'Video'
    Press-Node 'Descargar 15 videos'
    Wait-Text 'Descargando 1 de 15' 60 | Out-Null
    Start-Sleep 6
    $App.CloseMainWindow() | Out-Null; $App.WaitForExit(10000) | Out-Null
    Check 'closing in a list leaves nothing half made' ((Get-Workers).Count -eq 0 -and @(Get-ChildItem "$cache\media" -Recurse -Force -File -ErrorAction SilentlyContinue).Count -eq 0)
  }
} catch { $lines += "FAIL $_ $($_.ScriptStackTrace)" }
finally { Stop-App; Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
$lines
if ($Out) { $lines + 'done' | Set-Content $Out -Encoding UTF8 }

# TEMPORARY. Scans the installers with Defender on a disposable runner.
$ErrorActionPreference = 'Continue'
"== System"; (Get-CimInstance Win32_OperatingSystem).Caption
$status = 'AMRunningMode','AMServiceEnabled','AntivirusEnabled','RealTimeProtectionEnabled','BehaviorMonitorEnabled','IoavProtectionEnabled','AMProductVersion','AMEngineVersion','AntivirusSignatureVersion','AntivirusSignatureLastUpdated'
$prefs = 'MAPSReporting','SubmitSamplesConsent','CloudBlockLevel','DisableRealtimeMonitoring','DisableBehaviorMonitoring','DisableIOAVProtection','DisableBlockAtFirstSeen','ExclusionPath'
Get-Service WinDefend | Format-List Name, Status, StartType
"== Before"; Get-MpComputerStatus | Format-List $status; Get-MpPreference | Format-List $prefs
# Nothing is uploaded: only signatures and the cloud's answer about the hash and features.
Set-MpPreference -SubmitSamplesConsent NeverSend
if ((Get-MpPreference).SubmitSamplesConsent -ne 2) { "Samples could be sent: stopping"; exit 1 }
Set-MpPreference -MAPSReporting Advanced
foreach ($path in (Get-MpPreference).ExclusionPath) { Remove-MpPreference -ExclusionPath $path }
Set-MpPreference -DisableRealtimeMonitoring $false -DisableBehaviorMonitoring $false -DisableIOAVProtection $false -DisableBlockAtFirstSeen $false
$tool = Get-ChildItem "$env:ProgramData\Microsoft\Windows Defender\Platform\*\MpCmdRun.exe" -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1 -ExpandProperty FullName
if (!$tool) { $tool = "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" }
"== Update"; $tool
& $tool -SignatureUpdate; "exit $LASTEXITCODE"
"== Cloud"; & $tool -ValidateMapsConnection; "exit $LASTEXITCODE"
Start-Sleep 20
"== After"; Get-MpComputerStatus | Format-List $status; Get-MpPreference | Format-List $prefs

# The same installation as MSI, with the WiX 3 of the runner.
@'
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Product Id="*" Name="Tools Slint" Language="3082" Version="0.1.0" Manufacturer="confiape" UpgradeCode="7E0C2A55-6D0B-4C35-9A0C-0F7C4F1E9B31">
    <Package InstallerVersion="500" Compressed="yes" InstallScope="perUser" Platform="x64" />
    <MediaTemplate EmbedCab="yes" CompressionLevel="high" />
    <Directory Id="TARGETDIR" Name="SourceDir"><Directory Id="LocalAppDataFolder"><Directory Id="Programs" Name="Programs"><Directory Id="INSTALLDIR" Name="Tools Slint">
      <Component Id="Program" Guid="0E7B5A0E-6B8C-4E0B-8D5D-6B3B1C5E7A10" Win64="yes">
        <File Id="exe" Source="files\tools-slint.exe" /><File Id="lic" Source="files\LICENCIAS.txt" />
        <RegistryValue Root="HKCU" Key="Software\tools-slint-msi" Name="installed" Type="integer" Value="1" KeyPath="yes" />
      </Component>
    </Directory></Directory></Directory></Directory>
    <Feature Id="Main"><ComponentRef Id="Program" /></Feature>
  </Product>
</Wix>
'@ | Set-Content test.wxs
"== MSI"
if ($env:WIX) {
  & "$env:WIX\bin\candle.exe" -nologo -arch x64 test.wxs
  & "$env:WIX\bin\light.exe" -nologo -sval -o files\test.msi test.wixobj
} else { "no WiX" }

"== Custom scans (0 clean, 2 detected)"
Get-ChildItem files -File | ForEach-Object {
  "--- $($_.Name) $($_.Length) $((Get-FileHash $_.FullName).Hash)"
  & $tool -Scan -ScanType 3 -File $_.FullName -DisableRemediation; "exit $LASTEXITCODE"
  & $tool -TrustCheck -File $_.FullName; "trust $LASTEXITCODE"
}
"--- control: the harmless EICAR test file"
$control = "$env:RUNNER_TEMP\control.txt"
Set-MpPreference -DisableRealtimeMonitoring $true
[IO.File]::WriteAllText($control, 'X5O!P%@AP[4\PZX54(P^)7CC)7}$EICAR-STANDARD' + '-ANTIVIRUS-TEST-FILE!$H+H*')
& $tool -Scan -ScanType 3 -File $control -DisableRemediation; "exit $LASTEXITCODE"
Remove-Item $control -ErrorAction SilentlyContinue
Set-MpPreference -DisableRealtimeMonitoring $false
Start-Sleep 10

"== Running them with real-time protection, marked as downloaded"
Get-MpComputerStatus | Format-List RealTimeProtectionEnabled, BehaviorMonitorEnabled, IoavProtectionEnabled
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.warren.tools.slint'
foreach ($name in 'main-setup.exe', 'new-setup.exe') {
  "--- $name"
  $file = "$env:USERPROFILE\Downloads\$name"
  New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
  Copy-Item "files\$name" $file
  Set-Content $file -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3"
  $env:SEE_MASK_NOZONECHECKS = 1
  try { $run = Start-Process $file /S -PassThru -Wait; "exit $($run.ExitCode)" } catch { "blocked: $_" }
  Start-Sleep 15
  (Get-Item $file).VersionInfo | Format-List CompanyName, FileDescription, LegalCopyright, OriginalFilename, FileVersion, ProductName
  Get-ItemProperty $key -ErrorAction SilentlyContinue | Format-List Display*, Publisher, URLInfoAbout, HelpLink, *Uninstall*, EstimatedSize
  $folder = "$env:LOCALAPPDATA\Programs\Tools Slint"
  Get-ChildItem $folder | Format-Table Name, Length
  (Get-Item "$folder\tools-slint.exe").VersionInfo | Format-List CompanyName, LegalCopyright, FileDescription
  Start-Process "$folder\uninstall.exe" /S -Wait; Start-Sleep 10
  "left after uninstalling: folder $(Test-Path $folder), entry $(Test-Path $key)"
}
"== Threats"
Get-MpThreatDetection | Format-List ThreatID, Resources, InitialDetectionTime, ActionSuccess
Get-MpThreat | Format-List ThreatName, Resources
exit 0

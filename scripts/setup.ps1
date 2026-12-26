# Checks what a Windows computer needs to work on this project, or installs it. On Linux, it is scripts/setup.sh.
# Usage: powershell -ExecutionPolicy Bypass -File scripts\setup.ps1 check|install [base] [packages]     (both by default)
#   base      compile, test and take tasks
#   packages  the installer and the ZIP, scripts/windows.sh
# `check` changes nothing, and ends with 1 if something is missing. `install` only adds what is missing, with winget.
# Windows asks for permission for some, and it never signs in for you.
param([Parameter(Position = 0)][string]$Action, [Parameter(Position = 1, ValueFromRemainingArguments)][string[]]$Groups)
$ErrorActionPreference = "Stop"
if ($Action -notin "check", "install") { Get-Content $PSCommandPath -TotalCount 7 | ForEach-Object { $_ -replace "^# ", "" }; exit 1 }
if (-not $Groups) { $Groups = "base", "packages" }
foreach ($group in $Groups) { if ($group -notin "base", "packages") { Write-Host "unknown group: $group"; exit 1 } }
Set-Location (Split-Path $PSScriptRoot)

# What was installed after this window opened is not in its PATH yet.
function Update-Path {
    $found = @($env:Path, [Environment]::GetEnvironmentVariable("Path", "Machine"), [Environment]::GetEnvironmentVariable("Path", "User"),
        "$HOME\.cargo\bin", "$env:ProgramFiles\Git\cmd", "$env:ProgramFiles\GitHub CLI", "${env:ProgramFiles(x86)}\NSIS") -join ";"
    $env:Path = ($found -split ";" | Where-Object { $_ } | Select-Object -Unique) -join ";"
}
# Runs a program and says if it went well. In this PowerShell, what it writes as an error would stop the script.
function Test-Run([scriptblock]$Command) {
    $ErrorActionPreference = "Continue"
    $global:LASTEXITCODE = 0
    try { $script:Output = & $Command 2>$null } catch { return $false }
    return $LASTEXITCODE -eq 0
}
function Test-Program($Name) { [bool](Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue) }
function Test-Compiler {
    $where = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    (Test-Path $where) -and [bool](& $where -products * -latest -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
}
function Test-Rust {
    $version = (Select-String -Path rust-toolchain.toml -Pattern '^channel = "(.*)"').Matches[0].Groups[1].Value
    (Test-Program rustup) -and (Test-Run { rustup toolchain list }) -and [bool]($script:Output -match "^$([regex]::Escape($version))-")
}

# The name, how to know if it is there, and what installs it.
$programs = @(
    if ("base" -in $Groups) {
        , @("Git, with Git Bash", { Test-Path "$env:ProgramFiles\Git\bin\bash.exe" }, @("Git.Git"))
        , @("GitHub CLI", { Test-Program gh }, @("GitHub.cli"))
    }
    , @("C++ compiler of Visual Studio", { Test-Compiler }, @("Microsoft.VisualStudio.BuildTools", "--override",
            "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"))
    , @("rustup", { Test-Program rustup }, @("Rustlang.Rustup"))
    if ("packages" -in $Groups) {
        , @("NSIS", { Test-Program makensis }, @("NSIS.NSIS"))
        # The `python` that Windows brings only opens the store.
        , @("Python", { Test-Run { python --version } }, @("Python.Python.3.13"))
    }
)

function Test-All {
    $script:Bad = 0
    function Report($Name, $Right, $Problem) {
        if ($Right) { Write-Host "ok       $Name" } else { Write-Host "MISSING  ${Name}: $Problem"; $script:Bad = 1 }
    }
    foreach ($each in $programs) { Report $each[0] (& $each[1]) "not installed" }
    Report "Rust of rust-toolchain.toml" (Test-Rust) "not installed"
    if ("base" -in $Groups) {
        # These need a person.
        $user = (Test-Program git) -and (Test-Run { git config user.name }) -and (Test-Run { git config user.email })
        Report "git: name and email" $user "git config --global user.name and user.email"
        $push = (Test-Program gh) -and (Test-Run { gh api repos/confiape/tools --jq .permissions.push }) -and ($script:Output -eq "true")
        Report "GitHub: write in the repository" $push "gh auth login with your account, and ask the owner for an invitation"
        $board = (Test-Program gh) -and (Test-Run { gh project view 4 --owner confiape })
        Report "GitHub: the board" $board "gh auth refresh -h github.com -s project, and ask the owner for access"
    }
}

Update-Path
if ($Action -eq "install") {
    foreach ($each in $programs) {
        if (& $each[1]) { continue }
        Write-Host "Installing $($each[0])"
        $arguments = $each[2]
        winget install --exact --source winget --accept-source-agreements --id @arguments
        Update-Path
    }
    if ((Test-Program rustup) -and -not (Test-Rust)) { cmd /c "rustup toolchain install 2>&1" }
    Write-Host ""
}
Test-All
if ($script:Bad -and $Action -eq "check") { Write-Host "Install it with: powershell -ExecutionPolicy Bypass -File scripts\setup.ps1 install $Groups" }
exit $script:Bad

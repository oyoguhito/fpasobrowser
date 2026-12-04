[CmdletBinding()]
param(
    [switch]$BuildOnly,
    [switch]$NoBuild
)

$ErrorActionPreference = "Stop"
$repoDir = $PSScriptRoot

function Test-CommandOrPath {
    param([string]$Command, [string]$Path)
    if ($null -ne (Get-Command $Command -ErrorAction SilentlyContinue)) {
        return $true
    }
    return -not [string]::IsNullOrEmpty($Path) -and
        (Test-Path -LiteralPath $Path -PathType Leaf)
}

function Install-WingetPackage {
    param([string]$Id, [string]$Description, [string[]]$ExtraArguments = @())
    $winget = Get-Command winget.exe -ErrorAction SilentlyContinue
    if (-not $winget) {
        $winget = Get-Command winget -ErrorAction SilentlyContinue
    }
    if (-not $winget) {
        throw "fpasobrowser install: Windows Package Manager (winget) is required to install $Description. Install it, or install the prerequisite manually and rerun .\install.cmd --build-only."
    }
    Write-Host "fpasobrowser install: installing $Description..."
    & $winget.Source install --id $Id --exact --silent --accept-package-agreements --accept-source-agreements @ExtraArguments
    if ($LASTEXITCODE -ne 0) {
        throw "fpasobrowser install: winget could not install $Description (exit code $LASTEXITCODE)."
    }
}

if (-not $BuildOnly) {
    $cargoPath = Join-Path $HOME ".cargo\bin\cargo.exe"
    if (-not (Test-CommandOrPath -Command "cargo" -Path $cargoPath)) {
        Install-WingetPackage -Id "Rustlang.Rustup" -Description "Rust stable"
    }

    if (-not (Test-CommandOrPath -Command "cmake.exe" -Path "")) {
        Install-WingetPackage -Id "Kitware.CMake" -Description "CMake"
    }

    $compiler = (Get-Command cl.exe -ErrorAction SilentlyContinue)
    if (-not $compiler) { $compiler = Get-Command clang-cl.exe -ErrorAction SilentlyContinue }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    $hasVisualCpp = $false
    if (Test-Path -LiteralPath $vswhere -PathType Leaf) {
        $hasVisualCpp = -not [string]::IsNullOrWhiteSpace(
            (& $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
        )
    }
    if (-not $compiler -and -not $hasVisualCpp) {
        Install-WingetPackage -Id "Microsoft.VisualStudio.2022.BuildTools" -Description "Visual Studio Build Tools C++ workload" -ExtraArguments @(
            "--override", "--wait --quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
        )
    }
}

if ($NoBuild) {
    Write-Host "fpasobrowser install: prerequisites are ready; run .\fpasobrowser.cmd --rebuild when ready to compile."
    exit 0
}

# Call the source launcher directly. `fpasobrowser.cmd` also supports a
# release archive, where a root fpasobrowser.exe is correct; an installer in a
# source checkout must not select that stale copy instead of target\debug.
& (Join-Path $repoDir "bin\fpasobrowser.ps1") --rebuild
exit $LASTEXITCODE

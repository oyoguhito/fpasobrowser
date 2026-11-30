# Run fpasobrowser from a Windows source checkout with its matching CEF host.
$ErrorActionPreference = "Stop"

$repoDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$binary = if ($env:FPASOBROWSER_BINARY) { $env:FPASOBROWSER_BINARY } else { Join-Path $repoDir "target\debug\fpasobrowser.exe" }
$cefHost = if ($env:FPASOBROWSER_CEF_HOST) { $env:FPASOBROWSER_CEF_HOST } else { Join-Path $repoDir "target\cef-host\bin\fpasobrowser-cef-host.exe" }

function Resolve-FpasobrowserCommand([string]$Name) {
    $command = Get-Command $Name -ErrorAction SilentlyContinue
    if ($command) { return $command }
    if ($Name -eq "cargo") {
        $cargoFallback = Join-Path $HOME ".cargo\bin\cargo.exe"
        if (Test-Path -LiteralPath $cargoFallback -PathType Leaf) {
            return Get-Item -LiteralPath $cargoFallback
        }
    }
    return $null
}

function Test-FpasobrowserCxxToolchain {
    if ((Resolve-FpasobrowserCommand "cl.exe") -or (Resolve-FpasobrowserCommand "clang-cl.exe")) {
        return $true
    }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) { return $false }
    $installation = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    return -not [string]::IsNullOrWhiteSpace($installation)
}

function Test-FpasobrowserNeedsBuild {
    if (-not (Test-Path -LiteralPath $binary -PathType Leaf) -or -not (Test-Path -LiteralPath $cefHost -PathType Leaf)) {
        return $true
    }
    $outputTimes = @($binary, $cefHost) | ForEach-Object {
        (Get-Item -LiteralPath $_).LastWriteTimeUtc
    }
    $oldestOutput = $outputTimes | Measure-Object -Minimum | Select-Object -ExpandProperty Minimum
    $inputs = @(
        "Cargo.toml", "Cargo.lock", "build.rs", ".cargo\config.toml",
        "scripts\prepare-cef-sdk.ps1", "scripts\stage-cef-runtime.ps1"
    ) | ForEach-Object { Join-Path $repoDir $_ } | Where-Object { Test-Path -LiteralPath $_ }
    foreach ($input in $inputs) {
        if ((Get-Item -LiteralPath $input).LastWriteTimeUtc -gt $oldestOutput) { return $true }
    }
    foreach ($directory in @("src", "engine\cef")) {
        $newer = Get-ChildItem -LiteralPath (Join-Path $repoDir $directory) -File -Recurse |
            Where-Object { $_.LastWriteTimeUtc -gt $oldestOutput } | Select-Object -First 1
        if ($newer) { return $true }
    }
    return $false
}

function Invoke-FpasobrowserDoctor {
    Write-Host "fpasobrowser doctor (Windows Chromium/CEF source checkout)"
    $missing = $false
    foreach ($tool in @("cargo", "cmake", "tar.exe")) {
        $command = Resolve-FpasobrowserCommand $tool
        if ($command) {
            Write-Host "  OK      ${tool}: $($command.Source)"
        } else {
            Write-Host "  MISSING $tool is required to build the Chromium/CEF runtime."
            $missing = $true
        }
    }
    if (Test-FpasobrowserCxxToolchain) {
        Write-Host "  OK      C++ toolchain: Visual Studio Build Tools or clang-cl"
    } else {
        Write-Host "  MISSING Visual Studio Build Tools C++ workload or clang-cl is required for CEF."
        $missing = $true
    }
    $runtimeData = Join-Path (Split-Path -Parent $cefHost) "icudtl.dat"
    if ((Test-Path -LiteralPath $cefHost -PathType Leaf) -and (Test-Path -LiteralPath $runtimeData -PathType Leaf)) {
        Write-Host "  OK      staged CEF runtime: $(Split-Path -Parent $cefHost)"
    } else {
        Write-Host "  INFO    matching CEF runtime will be downloaded and staged on the first source build."
    }
    if ($missing) {
        Write-Host "result: prerequisites are missing. Install the listed items, reopen PowerShell, and run .\fpasobrowser.cmd --doctor again."
        return $false
    }
    Write-Host "result: source-build prerequisites look ready. Start with .\fpasobrowser.cmd --version."
    return $true
}

$needsBuild = Test-FpasobrowserNeedsBuild
if ($args.Count -eq 1 -and $args[0] -eq "--doctor") {
    if (Invoke-FpasobrowserDoctor) { exit 0 }
    exit 1
}

$buildOnly = $args.Count -eq 1 -and ($args[0] -eq "--build" -or $args[0] -eq "--rebuild")
$forceRebuild = $args.Count -eq 1 -and $args[0] -eq "--rebuild"
if ($forceRebuild) { $needsBuild = $true }

if ($needsBuild) {
    $cargo = Resolve-FpasobrowserCommand "cargo"
    $cmake = Resolve-FpasobrowserCommand "cmake"
    $tar = Resolve-FpasobrowserCommand "tar.exe"
    if (-not $cargo -or -not $cmake -or -not $tar -or -not (Test-FpasobrowserCxxToolchain)) {
        throw "Cargo, cmake, and tar.exe are required. Run .\fpasobrowser.cmd --doctor for details."
    }
    if ($forceRebuild) {
        Write-Host "fpasobrowser: refreshing the local Chromium/CEF build..."
    } else {
        Write-Host "fpasobrowser: building the local Chromium/CEF runtime (first build downloads CEF)..."
    }
    Push-Location $repoDir
    try {
        if ($forceRebuild) {
            & $cargo.Source clean -p fpasobrowser
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        }
        & (Join-Path $repoDir "scripts\prepare-cef-sdk.ps1")
        $sdkRoot = (Get-Content -LiteralPath (Join-Path $repoDir "target\cef\SDK_ROOT") -Raw).Trim()
        & $cmake.Source -S engine/cef -B target/cef-host "-DCEF_ROOT=$sdkRoot" -DCMAKE_BUILD_TYPE=Release
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        & $cmake.Source --build target/cef-host --config Release --target fpasobrowser-cef-host --parallel 3
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        & (Join-Path $repoDir "scripts\stage-cef-runtime.ps1") -CefSdkRoot $sdkRoot -RuntimeDirectory (Join-Path $repoDir "target\cef-host\bin")
        & $cargo.Source build --locked --bin fpasobrowser
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
}

if ($buildOnly) {
    Write-Host "fpasobrowser: local Chromium/CEF binary is ready: $binary"
    exit 0
}

$env:FPASOBROWSER_CEF_HOST = $cefHost
& $binary @args
exit $LASTEXITCODE

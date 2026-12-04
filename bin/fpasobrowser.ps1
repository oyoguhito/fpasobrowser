# Run fpasobrowser from a Windows source checkout with its matching CEF host.
$ErrorActionPreference = "Stop"

$repoDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$buildRoot = if ($env:FPASOBROWSER_BUILD_DIR) {
    $configured = $env:FPASOBROWSER_BUILD_DIR
    if (-not [System.IO.Path]::IsPathRooted($configured)) {
        $configured = Join-Path $repoDir $configured
    }
    [System.IO.Path]::GetFullPath($configured)
} else {
    Join-Path $repoDir "target"
}
$cefBuildDirectory = Join-Path $buildRoot "cef-host"
$cefCacheDirectory = Join-Path $buildRoot "cef"
$binary = if ($env:FPASOBROWSER_BINARY) { $env:FPASOBROWSER_BINARY } else { Join-Path $buildRoot "debug\fpasobrowser.exe" }
$cefHost = if ($env:FPASOBROWSER_CEF_HOST) { $env:FPASOBROWSER_CEF_HOST } else { Join-Path $cefBuildDirectory "bin\fpasobrowser-cef-host.exe" }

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

function Reset-FpasobrowserCefBuild {
    # CMake records absolute SDK and compiler paths. A worktree must never
    # reuse that native build directory after a cancelled build or a switch
    # from another worktree. Keep the verified CEF download cache intact: only
    # generated host objects and CMake metadata are discarded.
    if (Test-Path -LiteralPath $cefBuildDirectory -PathType Container) {
        Write-Host "fpasobrowser: removing the local CEF host build cache..."
        Remove-Item -LiteralPath $cefBuildDirectory -Force -Recurse
    }
}

function Invoke-FpasobrowserCefBuild {
    param(
        [Parameter(Mandatory = $true)]$Cmake,
        [Parameter(Mandatory = $true)][string]$SdkRoot,
        [bool]$RetryAfterReset = $true
    )

    & $Cmake.Source -S (Join-Path $repoDir "engine\cef") -B $cefBuildDirectory "-DCEF_ROOT=$SdkRoot" -DCMAKE_BUILD_TYPE=Release
    if ($LASTEXITCODE -eq 0) {
        & $Cmake.Source --build $cefBuildDirectory --config Release --target fpasobrowser-cef-host --parallel 3
    }
    if ($LASTEXITCODE -eq 0) { return }
    if ($RetryAfterReset) {
        Write-Host "fpasobrowser: CEF host build was not reusable; rebuilding its local worktree cache once..."
        Reset-FpasobrowserCefBuild
        Invoke-FpasobrowserCefBuild -Cmake $Cmake -SdkRoot $SdkRoot -RetryAfterReset $false
        return
    }
    throw "fpasobrowser: CEF host build failed after resetting $cefBuildDirectory. Run .\fpasobrowser.cmd --doctor to check the Windows C++ toolchain."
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
    Write-Host "  OK      worktree build directory: $buildRoot"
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
    $hadCargoTargetDirectory = Test-Path Env:CARGO_TARGET_DIR
    $previousCargoTargetDirectory = $env:CARGO_TARGET_DIR
    # A globally configured CARGO_TARGET_DIR commonly points at the primary
    # checkout. Force Cargo and CMake outputs below this worktree instead so a
    # --rebuild cannot link objects generated against another checkout.
    $env:CARGO_TARGET_DIR = $buildRoot
    try {
        if ($forceRebuild) {
            & $cargo.Source clean -p fpasobrowser
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            Reset-FpasobrowserCefBuild
        }
        & (Join-Path $repoDir "scripts\prepare-cef-sdk.ps1") -CacheDirectory $cefCacheDirectory
        $sdkRoot = (Get-Content -LiteralPath (Join-Path $cefCacheDirectory "SDK_ROOT") -Raw).Trim()
        Invoke-FpasobrowserCefBuild -Cmake $cmake -SdkRoot $sdkRoot
        & (Join-Path $repoDir "scripts\stage-cef-runtime.ps1") -CefSdkRoot $sdkRoot -RuntimeDirectory (Join-Path $cefBuildDirectory "bin")
        & $cargo.Source build --locked --bin fpasobrowser
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        if ($hadCargoTargetDirectory) {
            $env:CARGO_TARGET_DIR = $previousCargoTargetDirectory
        } else {
            Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
        }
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

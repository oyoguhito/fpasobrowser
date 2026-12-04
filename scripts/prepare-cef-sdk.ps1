param(
    [string]$CacheDirectory = ""
)

$ErrorActionPreference = "Stop"
$rootDirectory = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if (-not $CacheDirectory) {
    $CacheDirectory = Join-Path $rootDirectory "target\cef"
}

$cefVersion = "154.0.33+ga03e714+chromium-154.0.8037.94"
$platform = if ($env:FPASOBROWSER_CEF_PLATFORM) { $env:FPASOBROWSER_CEF_PLATFORM } else { "windows64" }
$archiveName = "cef_binary_${cefVersion}_${platform}.tar.bz2"
$archiveUrl = "https://cef-builds.spotifycdn.com/$archiveName"
$sdkRoot = Join-Path $CacheDirectory ([System.IO.Path]::GetFileNameWithoutExtension([System.IO.Path]::GetFileNameWithoutExtension($archiveName)))
$provenancePath = Join-Path $CacheDirectory "CEF_PROVENANCE.txt"
$sdkRootPath = Join-Path $CacheDirectory "SDK_ROOT"

New-Item -ItemType Directory -Path $CacheDirectory -Force | Out-Null
if ((Test-Path -LiteralPath $sdkRoot -PathType Container) -and
    (Test-Path -LiteralPath $provenancePath -PathType Leaf) -and
    ((Get-Content -LiteralPath $provenancePath -Raw) -match [regex]::Escape("archive=$archiveName"))) {
    [System.IO.File]::WriteAllText($sdkRootPath, $sdkRoot + [Environment]::NewLine)
    Write-Host "CEF SDK already prepared: $sdkRoot"
    exit 0
}

if (-not (Get-Command tar.exe -ErrorAction SilentlyContinue)) {
    throw "tar.exe is required to unpack the CEF SDK archive. Install the Windows tar feature or use a current Windows 10/11 environment."
}

$temporaryArchive = Join-Path $CacheDirectory ".${archiveName}.$PID.download"
$temporaryChecksum = "$temporaryArchive.sha1"
$temporaryRoot = Join-Path $CacheDirectory ".cef-sdk.$PID"
try {
    Write-Host "downloading CEF SDK $cefVersion ($platform)"
    Invoke-WebRequest -Uri $archiveUrl -OutFile $temporaryArchive
    Invoke-WebRequest -Uri "$archiveUrl.sha1" -OutFile $temporaryChecksum
    $expected = ([regex]::Match((Get-Content -LiteralPath $temporaryChecksum -Raw), "(?i)\b[0-9a-f]{40}\b")).Value.ToLowerInvariant()
    $actual = (Get-FileHash -LiteralPath $temporaryArchive -Algorithm SHA1).Hash.ToLowerInvariant()
    if (-not $expected -or $actual -ne $expected) {
        throw "CEF SDK SHA-1 verification failed for $archiveUrl"
    }
    New-Item -ItemType Directory -Path $temporaryRoot -Force | Out-Null
    & tar.exe -xjf $temporaryArchive -C $temporaryRoot
    if ($LASTEXITCODE -ne 0) { throw "tar could not unpack $archiveName" }
    $extractedRoot = Join-Path $temporaryRoot ([System.IO.Path]::GetFileNameWithoutExtension([System.IO.Path]::GetFileNameWithoutExtension($archiveName)))
    foreach ($required in @("include", "libcef_dll", "Release", "Resources", "LICENSE.txt", "CREDITS.html")) {
        if (-not (Test-Path -LiteralPath (Join-Path $extractedRoot $required))) {
            throw "CEF SDK is missing required path: $required"
        }
    }
    if (Test-Path -LiteralPath $sdkRoot) {
        # CI cache restoration can retain an extracted SDK directory when a
        # prior job was interrupted before writing provenance. Never replace
        # that directory on a developer machine, but on a disposable CI
        # runner remove it and rebuild it from the checksum-verified archive.
        if ($env:CI -eq "true") {
            Write-Host "discarding unverified cached CEF SDK from CI: $sdkRoot"
            Remove-Item -LiteralPath $sdkRoot -Force -Recurse
        } else {
            throw "refusing to replace unverified existing CEF SDK: $sdkRoot"
        }
    }
    Move-Item -LiteralPath $extractedRoot -Destination $sdkRoot
    Move-Item -LiteralPath $temporaryArchive -Destination (Join-Path $CacheDirectory $archiveName)
    [System.IO.File]::WriteAllText($provenancePath, "archive=$archiveName`nurl=$archiveUrl`nsha1=$actual`n")
    [System.IO.File]::WriteAllText($sdkRootPath, $sdkRoot + [Environment]::NewLine)
    Write-Host "prepared verified CEF SDK: $sdkRoot"
} finally {
    Remove-Item -LiteralPath $temporaryArchive, $temporaryChecksum, $temporaryRoot -Force -Recurse -ErrorAction SilentlyContinue
}

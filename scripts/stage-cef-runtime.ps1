param(
    [Parameter(Mandatory = $true)][string]$CefSdkRoot,
    [Parameter(Mandatory = $true)][string]$RuntimeDirectory
)

$ErrorActionPreference = "Stop"
foreach ($required in @("Release", "Resources", "LICENSE.txt", "CREDITS.html")) {
    $path = Join-Path $CefSdkRoot $required
    if (-not (Test-Path -LiteralPath $path)) {
        throw "CEF SDK is missing required distribution material: $path"
    }
}

New-Item -ItemType Directory -Path $RuntimeDirectory -Force | Out-Null
Copy-Item -Path (Join-Path $CefSdkRoot "Release\*") -Destination $RuntimeDirectory -Recurse -Force
Copy-Item -Path (Join-Path $CefSdkRoot "Resources\*") -Destination $RuntimeDirectory -Recurse -Force
Copy-Item -LiteralPath (Join-Path $CefSdkRoot "LICENSE.txt") -Destination (Join-Path $RuntimeDirectory "CEF_LICENSE.txt") -Force
Copy-Item -LiteralPath (Join-Path $CefSdkRoot "CREDITS.html") -Destination (Join-Path $RuntimeDirectory "CEF_CREDITS.html") -Force
foreach ($required in @("CEF_LICENSE.txt", "CEF_CREDITS.html")) {
    $path = Join-Path $RuntimeDirectory $required
    if (-not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-Item -LiteralPath $path).Length -eq 0) {
        throw "staged CEF redistribution material is missing: $path"
    }
}
Write-Host "staged CEF runtime and notices in $RuntimeDirectory"

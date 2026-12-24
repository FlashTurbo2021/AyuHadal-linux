# Windows x64, Rust installed via rustup. No system configuration changes.
[CmdletBinding()]
param([switch]$Offline, [switch]$Test)
$ErrorActionPreference = 'Stop'
$originalPath = $env:PATH
$originalFlags = $env:RUSTFLAGS
Push-Location -LiteralPath $PSScriptRoot
try {
    if (!(Get-Command cargo.exe -ErrorAction SilentlyContinue)) {
        $env:PATH = (Join-Path $HOME '.cargo\bin') + ';' + $env:PATH
    }
    $sysroot = & rustc.exe --print sysroot
    if ($LASTEXITCODE -ne 0) { throw 'No working rustc' }
    $hostTarget = (& rustc.exe -vV | Select-String '^host: ').Line.Substring(6)
    if ($hostTarget -notin @('x86_64-pc-windows-gnu','x86_64-pc-windows-msvc')) {
        throw 'Use an x86_64 Windows Rust toolchain.'
    }
    if ($hostTarget -eq 'x86_64-pc-windows-gnu') {
        $binDir = Join-Path $sysroot "lib\rustlib\$hostTarget\bin\self-contained"
        if (Test-Path -LiteralPath (Join-Path $binDir 'x86_64-w64-mingw32-gcc.exe')) {
            $env:PATH = "$binDir;$env:PATH"
            $env:RUSTFLAGS = "$originalFlags -Clink-self-contained=yes".Trim()
        }
    }
    # Do not publish a local Windows user name in Rust panic locations.
    if ($HOME -notmatch '\s') {
        $env:RUSTFLAGS = "$env:RUSTFLAGS --remap-path-prefix=$HOME=/build".Trim()
    }
    $options = @('--locked','--release')
    if ($Offline) { $options += '--offline' }
    if ($Test) {
        & cargo.exe test @options
        if ($LASTEXITCODE -ne 0) {throw 'Tests failed'}
    }
    & cargo.exe build @options
    if ($LASTEXITCODE -ne 0) {throw 'Build failed'}
    # TGS worker loads only the exact bundled vector decoder.
    $rlottie = Join-Path $PSScriptRoot 'native\rlottie.dll'
    $expected = (Get-Content -LiteralPath 'native\rlottie.sha256' -Raw).Trim()
    if (!(Test-Path -LiteralPath $rlottie -PathType Leaf) -or
        (Get-FileHash -LiteralPath $rlottie -Algorithm SHA256).Hash -ne $expected) {
        throw 'Missing or modified pinned rlottie.dll; use the original native bundle.'
    }
    Copy-Item -LiteralPath $rlottie -Destination 'target\release\rlottie.dll' -Force
    # SDK loader is optional for the main native UI, required for Mini Apps only.
    $loader = Join-Path $PSScriptRoot 'native\WebView2Loader.dll'
    $loaderHash = (Get-Content -LiteralPath 'native\WebView2Loader.sha256' -Raw).Trim()
    if (!(Test-Path -LiteralPath $loader -PathType Leaf) -or
        (Get-FileHash -LiteralPath $loader -Algorithm SHA256).Hash -ne $loaderHash) {
        throw 'Missing or modified pinned WebView2 loader.'
    }
    Copy-Item -LiteralPath $loader -Destination 'target\release\WebView2Loader.dll' -Force
    # Pinned native codec for alpha WebM stickers and optional video copies.
    # This separate GPL helper ships with matching sources in vendor/native-codec-source.
    $codec = @('native\ffmpeg.exe','..\Hadal\ffmpeg.exe') | Where-Object {Test-Path -LiteralPath $_ -PathType Leaf} | Select-Object -First 1
    $codecHash = (Get-Content -LiteralPath 'native\ffmpeg.sha256' -Raw).Trim()
    if (!$codec -or (Get-FileHash -LiteralPath $codec -Algorithm SHA256).Hash -ne $codecHash) {
        throw 'Missing or modified pinned native FFmpeg helper.'
    }
    Copy-Item -LiteralPath $codec -Destination 'target\release\ffmpeg.exe' -Force
    # NTgCalls is a dynamically loaded optional LGPL-3.0 call engine.
    # The full source and relinking instructions are included under vendor/ntgcalls.
    $ntg = Join-Path $PSScriptRoot 'native\ntgcalls.dll'
    $ntgHash = (Get-Content -LiteralPath 'native\ntgcalls.sha256' -Raw).Trim()
    $ntgSize = [long](Get-Content -LiteralPath 'native\ntgcalls.size' -Raw).Trim()
    if (!(Test-Path -LiteralPath $ntg -PathType Leaf) -or
        (Get-Item -LiteralPath $ntg).Length -ne $ntgSize -or
        (Get-FileHash -LiteralPath $ntg -Algorithm SHA256).Hash -ne $ntgHash) {
        throw 'Missing or modified NTgCalls library. See vendor/ntgcalls/NOTICE.md for ABI-compatible rebuild/relink instructions.'
    }
    Copy-Item -LiteralPath $ntg -Destination 'target\release\ntgcalls.dll' -Force
    # Separate ABI-pinned adapter for authenticated standalone E2E conferences.
    $e2e = Join-Path $PSScriptRoot 'native\hadal_e2e.dll'
    $e2eHash = (Get-Content -LiteralPath 'native\hadal_e2e.sha256' -Raw).Trim()
    $e2eSize = [long](Get-Content -LiteralPath 'native\hadal_e2e.size' -Raw).Trim()
    if (!(Test-Path -LiteralPath $e2e -PathType Leaf) -or
        (Get-Item -LiteralPath $e2e).Length -ne $e2eSize -or
        (Get-FileHash -LiteralPath $e2e -Algorithm SHA256).Hash -ne $e2eHash) {
        throw 'Missing or modified standalone E2E conference adapter. See vendor/ntgcalls/tdlib-e2e-adapter.'
    }
    Copy-Item -LiteralPath $e2e -Destination 'target\release\hadal_e2e.dll' -Force
    # Native animated WebP helper, isolated in a bounded Hadal worker process.
    $webp = Join-Path $PSScriptRoot 'native\hadal_webp.dll'
    $webpHash = (Get-Content -LiteralPath 'native\hadal_webp.sha256' -Raw).Trim()
    $webpSize = [long](Get-Content -LiteralPath 'native\hadal_webp.size' -Raw).Trim()
    if (!(Test-Path -LiteralPath $webp -PathType Leaf) -or
        (Get-Item -LiteralPath $webp).Length -ne $webpSize -or
        (Get-FileHash -LiteralPath $webp -Algorithm SHA256).Hash -ne $webpHash) {
        throw 'Missing or modified native animation helper. See vendor/libwebp-anim.'
    }
    Copy-Item -LiteralPath $webp -Destination 'target\release\hadal_webp.dll' -Force
    $runtime = @('tdjson.dll','..\Hadal\tdjson.dll','target\release\tdjson.dll') |
        Where-Object {Test-Path -LiteralPath $_ -PathType Leaf} | Select-Object -First 1
    if ($runtime) {
        $sha = '32A08A95422315259654EF8857C2CEBC419D8AFA3795AF105C84DCF778BF2501'
        if ((Get-FileHash -LiteralPath $runtime -Algorithm SHA256).Hash -ne $sha) {
            throw 'Unexpected tdjson.dll hash. Use the exact runtime distributed with Hadal.'
        }
        if ($runtime -ne 'target\release\tdjson.dll') {
            Copy-Item -LiteralPath $runtime -Destination 'target\release\tdjson.dll' -Force
        }
    } else {
        Write-Warning 'Copy tdjson.dll from the Hadal Windows package into target\release to sign in.'
    }
} finally {
    $env:PATH = $originalPath
    $env:RUSTFLAGS = $originalFlags
    Pop-Location
}

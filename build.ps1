# Windows x64, Rust installed via rustup. No system configuration changes.
[CmdletBinding()]
param([switch]$Offline, [switch]$Test, [switch]$HadalIdentity)
$ErrorActionPreference = 'Stop'
$originalPath = $env:PATH
$originalFlags = $env:RUSTFLAGS
$originalIdentity = $env:HADAL_PACK_APPLICATION

function Get-HadalRuntimeFiles([string]$ReleaseDirectory) {
    $paths = [ordered]@{}
    foreach ($file in 'rlottie.dll','WebView2Loader.dll','ffmpeg.exe','ntgcalls.dll','hadal_e2e.dll','hadal_webp.dll') {
        $stem = [IO.Path]::GetFileNameWithoutExtension($file)
        $source = Join-Path $PSScriptRoot "native\$file"
        if ($file -eq 'ffmpeg.exe' -and !(Test-Path -LiteralPath $source -PathType Leaf)) {
            $source = Join-Path $PSScriptRoot '..\Hadal\ffmpeg.exe'
        }
        $checksum = Join-Path $PSScriptRoot "native\$stem.sha256"
        $size = Join-Path $PSScriptRoot "native\$stem.size"
        if (!(Test-Path -LiteralPath $source -PathType Leaf) -or !(Test-Path -LiteralPath $checksum -PathType Leaf)) {
            throw "Missing $file or checksum. Restore native\ from the matching Hadal source package."
        }
        if ((Test-Path -LiteralPath $size) -and (Get-Item -LiteralPath $source).Length -ne [long](Get-Content -LiteralPath $size -Raw).Trim()) {
            throw "Unexpected size for $file. Check the original native bundle."
        }
        $expected = (Get-Content -LiteralPath $checksum -Raw).Trim()
        if ((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -ne $expected) {
            throw "Unexpected hash for $file. Restore the matching pinned library before building."
        }
        $paths[$file] = (Get-Item -LiteralPath $source).FullName
    }
    $td = @('tdjson.dll','..\Hadal\tdjson.dll',(Join-Path $ReleaseDirectory 'tdjson.dll')) |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    if ($td) {
        $expected = '32A08A95422315259654EF8857C2CEBC419D8AFA3795AF105C84DCF778BF2501'
        if ((Get-FileHash -LiteralPath $td -Algorithm SHA256).Hash -ne $expected) {
            throw 'Unexpected tdjson.dll hash. Use the exact runtime distributed with Hadal.'
        }
        $paths['tdjson.dll'] = (Get-Item -LiteralPath $td).FullName
    } elseif ($HadalIdentity) {
        throw 'Publisher builds require the pinned tdjson.dll next to Cargo.toml.'
    } else {
        Write-Warning 'Missing tdjson.dll. Sign-in requires the pinned runtime in the release directory.'
    }
    return $paths
}

function Assert-HadalLinker([string]$Target, [string[]]$LinkFlags) {
    # Ask rustc to discover Visual Studio itself. link.exe need not be on PATH.
    $probe = Join-Path ([IO.Path]::GetTempPath()) ('hadal-link-' + [guid]::NewGuid().ToString('N') + '.exe')
    try {
        '#[link(name="user32")] extern "system" { fn GetDesktopWindow() -> isize; } fn main() { unsafe { GetDesktopWindow(); } }' |
            & rustc.exe --edition 2021 --crate-name hadal_link --target $Target @LinkFlags -Cdebuginfo=0 -o $probe -
        if ($LASTEXITCODE -ne 0) {
            if ($Target.EndsWith('-msvc')) {
                throw 'Install Visual Studio Build Tools with Desktop development with C++, MSVC x64 and a Windows SDK.'
            }
            throw 'Install the rustup GNU toolchain with rust-mingw, or MinGW-w64 x64 (gcc, ld and dlltool).'
        }
    } finally {
        if (Test-Path -LiteralPath $probe -PathType Leaf) { Remove-Item -LiteralPath $probe -Force }
    }
}

Push-Location -LiteralPath $PSScriptRoot
try {
    if (!(Get-Command cargo.exe -ErrorAction SilentlyContinue)) {
        $env:PATH = (Join-Path $HOME '.cargo\bin') + ';' + $env:PATH
    }
    if (!(Get-Command cargo.exe -ErrorAction SilentlyContinue) -or !(Get-Command rustc.exe -ErrorAction SilentlyContinue)) {
        throw 'Install Rust for Windows x64 with rustup, including cargo and rustc.'
    }
    $sysroot = & rustc.exe --print sysroot
    if ($LASTEXITCODE -ne 0) { throw 'No working rustc. Check rustup show.' }
    $hostTarget = (& rustc.exe -vV | Select-String '^host: ').Line.Substring(6)
    if ($hostTarget -notin @('x86_64-pc-windows-gnu','x86_64-pc-windows-msvc')) {
        throw 'Use an x86_64 Windows Rust toolchain.'
    }
    if ($env:CARGO_BUILD_TARGET -and $env:CARGO_BUILD_TARGET -ne $hostTarget) {
        throw "CARGO_BUILD_TARGET must match the active toolchain $hostTarget."
    }
    $linkFlags = @()
    if ($hostTarget -eq 'x86_64-pc-windows-gnu') {
        $binDir = Join-Path $sysroot "lib\rustlib\$hostTarget\bin\self-contained"
        if (Test-Path -LiteralPath (Join-Path $binDir 'x86_64-w64-mingw32-gcc.exe')) {
            $env:PATH = "$binDir;$env:PATH"
            $linkFlags += '-Clink-self-contained=yes'
            if ($env:RUSTFLAGS -notmatch 'link-self-contained=') {
                $env:RUSTFLAGS = "$originalFlags -Clink-self-contained=yes".Trim()
            }
        }
        foreach ($tool in 'ld.exe','dlltool.exe') {
            if (!(Get-Command $tool -ErrorAction SilentlyContinue)) {
                throw "Missing $tool. Install rust-mingw via rustup or add the MinGW-w64 x64 bin directory to PATH."
            }
        }
    }
    if ($HOME -notmatch '\s' -and $env:RUSTFLAGS -notlike '*--remap-path-prefix*') {
        $env:RUSTFLAGS = "$env:RUSTFLAGS --remap-path-prefix=$HOME=/build".Trim()
    }
    $env:HADAL_PACK_APPLICATION = if ($HadalIdentity) { '1' } else { $null }
    $options = @('--locked')
    if ($Offline) { $options += '--offline' }
    $metadata = & cargo.exe metadata --no-deps --format-version 1 @options
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read Cargo.toml and Cargo.lock.' }
    $target = ($metadata | ConvertFrom-Json).target_directory
    if ($env:CARGO_BUILD_TARGET) { $target = Join-Path $target $hostTarget }
    $release = Join-Path $target 'release'
    $runtime = Get-HadalRuntimeFiles $release
    Assert-HadalLinker $hostTarget $linkFlags
    New-Item -ItemType Directory -Force -Path $release | Out-Null
    foreach ($item in $runtime.GetEnumerator()) {
        $destination = Join-Path $release $item.Key
        if ($item.Value -ne $destination) { Copy-Item -LiteralPath $item.Value -Destination $destination -Force }
    }
    $options += '--release'
    if ($Test) {
        & cargo.exe test @options
        if ($LASTEXITCODE -ne 0) { throw 'Tests failed' }
    }
    & cargo.exe build @options
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
    Write-Output "Hadal release directory: $release"
} finally {
    $env:PATH = $originalPath
    $env:RUSTFLAGS = $originalFlags
    $env:HADAL_PACK_APPLICATION = $originalIdentity
    Pop-Location
}

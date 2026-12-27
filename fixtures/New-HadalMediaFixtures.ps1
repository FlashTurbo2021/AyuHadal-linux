<#
.SYNOPSIS
Creates offline inputs for the hidden Win32 recorder, inline player and gallery tests.
.EXAMPLE
$env:HADAL_TEST_FRAMES = & ./fixtures/New-HadalMediaFixtures.ps1
Requires a development FFmpeg with lavfi and libx264. The bundled decoder is unchanged.
#>
[CmdletBinding()]
param(
    [string]$FFmpeg = 'ffmpeg.exe',
    [string]$Directory = (Join-Path ([IO.Path]::GetTempPath()) ("HadalMedia-" + [guid]::NewGuid()))
)
$ErrorActionPreference = 'Stop'
$encoder = (Get-Command -CommandType Application -Name $FFmpeg -ErrorAction Stop | Select-Object -First 1).Source
$root = [IO.Directory]::CreateDirectory($Directory).FullName
$common = @('-hide_banner', '-nostdin', '-loglevel', 'error', '-n')

foreach ($layout in @('fixture', 'note')) {
    $base = Join-Path $root "gallery-native-$layout"
    $size = if ($layout -eq 'note') { '480x480' } else { '480x270' }
    # Keep a real AAC stream for the transport tests without playing audible sound.
    $video = @(
        '-f', 'lavfi', '-i', "testsrc2=size=$($size):rate=24",
        '-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=mono', '-t', '7',
        '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-threads', '2', '-g', '24', '-bf', '2',
        '-c:a', 'aac', '-movflags', '+faststart'
    )
    & $encoder @common @video "$base.mp4"
    if ($LASTEXITCODE -ne 0) { throw "Cannot create $layout video" }
    # GDI screenshots need the frame separately from the Media Foundation child window.
    & $encoder @common -ss 2 -i "$base.mp4" -frames:v 1 -pix_fmt bgr24 -update 1 "$base.bmp"
    if ($LASTEXITCODE -ne 0) { throw "Cannot extract $layout preview" }
}
$root

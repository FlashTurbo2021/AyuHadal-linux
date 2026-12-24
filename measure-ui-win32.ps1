# Visible synthetic offline app-level latency test (not physical keyboard/display latency).
# Run with identical Windows power plan, window layout/DPI and background load
# for each baseline/candidate. No Telegram profile or clipboard is accessed.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [ValidateRange(3,10)][int]$Repeats=3,
    [ValidateSet('short','long','history','composer-steady','repaint','hidden-idle')][string[]]$Scenarios=@('short','long','history'),
    [ValidateSet('flat','static','motion')][string[]]$Modes=@('flat','static','motion'),
    [ValidateRange(800,1800)][int]$LogicalWidth=1100,
    [ValidateRange(600,1300)][int]$LogicalHeight=725,
    [string]$Workload='idle; no other foreground app',
    [string]$OutputDir=(Join-Path $PWD ('hadal-ui-bench-'+(Get-Date -Format 'yyyyMMdd-HHmmss')))
)
$ErrorActionPreference='Stop'
$Exe=(Resolve-Path -LiteralPath $Exe).Path
if ($Exe -notmatch '^[A-Za-z]:[\\/].+\.exe$') { throw 'Expected an absolute local Hadal.exe path' }
$OutputDir=[IO.Path]::GetFullPath($OutputDir)
if (Test-Path -LiteralPath $OutputDir) { throw 'Output folder must be new (old measurements are never replaced).' }
New-Item -ItemType Directory -Path $OutputDir | Out-Null
$metadata=[ordered]@{
  TimestampUtc=(Get-Date).ToUniversalTime().ToString('o')
  ExeSha256=(Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash
  ExeVersion=(Get-Item -LiteralPath $Exe).VersionInfo.FileVersion
  OS=(Get-CimInstance Win32_OperatingSystem | Select-Object Caption, Version, BuildNumber)
  CPU=(Get-CimInstance Win32_Processor | Select-Object Name, NumberOfCores, NumberOfLogicalProcessors)
  GPU=(Get-CimInstance Win32_VideoController | Select-Object Name, DriverVersion, CurrentHorizontalResolution, CurrentVerticalResolution)
  RAMBytes=(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
  PowerPlan=(powercfg /GETACTIVESCHEME | Out-String).Trim()
  Workload=$Workload
  Repeats=$Repeats
  Note='Fresh process per trial; first input and warm separate. State is synthetic. No timing is fabricated for missing paint.'
}
$metadata | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 (Join-Path $OutputDir 'machine.json')
$results=@()
foreach ($mode in $Modes) {
  foreach ($scenario in $Scenarios) {
    if (($scenario -in @('composer-steady','repaint') -and $mode -eq 'motion') -or ($scenario -eq 'hidden-idle' -and $mode -ne 'motion')) { continue }
    for ($i=1;$i -le $Repeats;$i++) {
      $dest=Join-Path $OutputDir "$scenario-$mode-$i.json"
      $start=Get-Date
      $app=Start-Process -FilePath $Exe -ArgumentList @('--ui-bench',('"' + $dest + '"'),$scenario,$mode,$LogicalWidth,$LogicalHeight) -WorkingDirectory (Split-Path -LiteralPath $Exe) -PassThru
      # Only the newly launched offline benchmark PID is ever terminated if it hangs.
      if (!$app.WaitForExit(300000)) {
        Stop-Process -Id $app.Id -ErrorAction SilentlyContinue
        throw "$scenario/$mode/$i timed out. Restore the original load before retrying."
      }
      if (!(Test-Path -LiteralPath $dest)) { throw "$scenario/$mode/$i created no report (exit $($app.ExitCode))." }
      $r=Get-Content -Raw -LiteralPath $dest | ConvertFrom-Json
      $r | Add-Member NoteProperty Run $i -Force
      $r | Add-Member NoteProperty ExitCode $app.ExitCode -Force
      $r | Add-Member NoteProperty ProcessElapsedSeconds (((Get-Date)-$start).TotalSeconds) -Force
      $results+= $r
      Write-Host "$scenario $mode $i : P95=$($r.warm_p95_ms) ms, timeouts=$($r.timeouts), CPU=$($r.process_cpu_ms) ms"
      $app.Dispose()
      Start-Sleep -Seconds 2
    }
  }
}
$results | ConvertTo-Json -Depth 8 | Set-Content -Encoding UTF8 (Join-Path $OutputDir 'all-runs.json')
$valid=@($results | Where-Object { $_.valid -eq $true -and $_.ExitCode -eq 0 })
$valid | Select-Object scenario,motion,Run,dpi,loaded_rows,first_input_ms,warm_p50_ms,warm_p95_ms,warm_p99_ms,process_cpu_ms,cpu_one_core_percent,native_composer_reads,resize_posts,timeouts,backing_allocations,accessibility_builds,accessibility_unchanged_skips,rich_raster_hits,rich_raster_misses,render_ms_total,accessibility_ms_total,history_ms_total,warm_history_draw_calls,warm_history_paints,warm_msaa_builds,warm_msaa_unchanged_skips,expected_events,composer_geometry_unchanged,scenario_invariant,hidden_history_paints | Export-Csv -Encoding UTF8 -NoTypeInformation (Join-Path $OutputDir 'valid-trials.csv')
if ($valid.Count -ne $results.Count) { throw 'Some trials lack confirmed paints: inspect raw reports; do not compare invalid runs.' }
if (($results | ForEach-Object {$_.dpi.ToString()+':'+($_.window_logical -join 'x')} | Sort-Object -Unique).Count -ne 1) { throw 'DPI/window dimensions differed. Repeat with identical layout.' }
Write-Host "Reports: $OutputDir"

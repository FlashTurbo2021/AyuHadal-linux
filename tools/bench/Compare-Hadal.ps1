#requires -Version 5.1
<#
Dry-run validates exact release/candidate bytes. -Execute is explicit.
No installed client, account, screen capture, OBS/game launch or desktop
switch. Each process receives a fresh profile/temp root on an inactive
private Win32 desktop and an own kill-on-close job.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$Build19RuntimeDirectory,
    [Parameter(Mandatory=$true)][string]$Build19Manifest,
    [Parameter(Mandatory=$true)][string]$CandidateRuntimeDirectory,
    [Parameter(Mandatory=$true)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$CandidateExeSha256,
    [Parameter(Mandatory=$true)][string]$OutputDirectory,
    [ValidateRange(1,10)][int]$Repeats=3,
    [ValidateRange(800,1800)][int]$Width=1100,
    [ValidateRange(600,1300)][int]$Height=725,
    [ValidateRange(20,180)][int]$TimeoutSeconds=45,
    [ValidateSet('short','long','history','composer-steady','repaint','hidden-idle')][string[]]$Scenarios=@('short','long','history','composer-steady','repaint','hidden-idle'),
    [ValidateSet('flat','static','motion')][string[]]$Modes=@('flat','static','motion'),
    [string]$Build18UpdateZip,
    [switch]$IncludeExternalDemo,
    [switch]$ExternalOnly,
    [ValidateRange(1,5)][int]$ExternalRepeats=1,
    [switch]$Execute,
    [switch]$ContinueAfterInvalid
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$files=@('Hadal.exe','tdjson.dll','rlottie.dll','WebView2Loader.dll','ffmpeg.exe','ntgcalls.dll','hadal_e2e.dll','hadal_webp.dll')
$build19Exe='7ffe776fa654b5dd9494d37e82e8f9dbe5f32fbe01e2bd9ae1d44c6f732b380b'
$build19ManifestSha='622396bb9721e8c7709eb7e5b7665f7ad8fe787cbe63e590c9410b22513c07d3'
$build19Commit='336737810158f22c693b40bcb7d1c1e231cf8628'
$build19Zip='6451b40f35d0fde1302e040360a0db5412fccec3eb691346e28c98cad49236b3'
$build18Commit='e6c46f92fb3ea06344efa750b0bbd9ecf3f14c2d'
$build18Sha='04f8412ddab1f77f3f2c86013256d822934edbd867b53f7b2e5f190dace5d4a1'
function FullLocal([string]$p) {
    $abs=[IO.Path]::GetFullPath($p)
    if($abs -notmatch '^[A-Za-z]:\\' -or $abs.Substring(2).Contains(':')) { throw "Local absolute Windows path required: $p" }
    return $abs
}
function Ordinary([string]$p,[bool]$dir) {
    $abs=FullLocal $p
    $item=Get-Item -LiteralPath $abs
    if([bool]$item.PSIsContainer -ne $dir -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Unexpected file type/reparse point: $abs" }
    $parent=$item
    while($null -ne $parent) {
        if(($parent.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw "Reparse-point ancestor: $($parent.FullName)"}
        $parent=if($parent -is [IO.DirectoryInfo]){$parent.Parent}else{$parent.Directory}
    }
    return $abs
}
function Sha([string]$p){(Get-FileHash -LiteralPath (Ordinary $p $false) -Algorithm SHA256).Hash.ToLowerInvariant()}
function Inventory([string]$dir){
    $dir=Ordinary $dir $true
    $out=[ordered]@{}
    foreach($name in $files){
        $path=Ordinary (Join-Path $dir $name) $false
        $out[$name]=[ordered]@{bytes=(Get-Item -LiteralPath $path).Length; sha256=Sha $path}
    }
    return $out
}
function CopyRuntime([string]$source,[string]$target,$inventory){
    New-Item -ItemType Directory -Path $target | Out-Null
    foreach($name in $files){
        Copy-Item -LiteralPath (Join-Path $source $name) -Destination (Join-Path $target $name)
        $copied=Join-Path $target $name
        if((Sha $copied) -ne $inventory[$name].sha256 -or (Get-Item -LiteralPath $copied).Length -ne $inventory[$name].bytes){throw "Staged runtime mismatch: $name"}
    }
}
function WriteJson([string]$p,$value){ConvertTo-Json -InputObject $value -Depth 20 | Set-Content -LiteralPath $p -Encoding UTF8}
function Median($items){
    $arr=@($items | Where-Object {$null -ne $_} | Sort-Object {[double]$_})
    if($arr.Count -eq 0){return $null}
    if($arr.Count % 2 -eq 1){return [double]$arr[[int][math]::Floor($arr.Count/2)]}
    return ([double]$arr[$arr.Count/2-1]+[double]$arr[$arr.Count/2])/2
}
$base=Ordinary $Build19RuntimeDirectory $true
$candidate=Ordinary $CandidateRuntimeDirectory $true
$manifest=Ordinary $Build19Manifest $false
if((Sha $manifest)-ne $build19ManifestSha){throw 'Build19 manifest is not the exact public signed release manifest.'}
$lines=Get-Content -LiteralPath $manifest
foreach($required in @("commit=$build19Commit","package=sha256:$build19Zip",'version=v0.0.1-build.19','repository=kpaakeh/Hadal','target=windows-x86_64')){
    if($lines -cnotcontains $required){throw "Manifest identity mismatch: $required"}
}
$baseInventory=Inventory $base
foreach($name in $files){
    $pattern='^'+[regex]::Escape($name)+'=([0-9]+),sha256:([a-f0-9]{64})$'
    $entry=@($lines | Where-Object {$_ -cmatch $pattern})
    if($entry.Count -ne 1){throw "Missing exact manifest member: $name"}
    $match=[regex]::Match($entry[0],$pattern)
    if(!$match.Success -or $baseInventory[$name].bytes -ne [long]$match.Groups[1].Value -or $baseInventory[$name].sha256 -cne $match.Groups[2].Value){throw "Public Build19 runtime mismatch: $name"}
}
if($baseInventory['Hadal.exe'].sha256 -ne $build19Exe){throw 'Build19 EXE mismatch.'}
$candidateInventory=Inventory $candidate
if($candidateInventory['Hadal.exe'].sha256 -ne $CandidateExeSha256.ToLowerInvariant()){throw 'Candidate EXE mismatch.'}
if($candidateInventory['Hadal.exe'].sha256 -eq $build19Exe){throw 'Candidate is identical to Build19; no comparison.'}
$output=FullLocal $OutputDirectory
if(Test-Path -LiteralPath $output){throw 'Choose a new, empty output-directory path.'}
$null=Ordinary (Split-Path -Parent $output) $true
if($Build18UpdateZip){if((Sha $Build18UpdateZip)-ne $build18Sha){throw 'Build18 archive does not match the published update ZIP.'}}
$cases=@()
foreach($scenario in $Scenarios){foreach($mode in $Modes){
    if(($scenario -in @('composer-steady','repaint') -and $mode -eq 'motion') -or ($scenario -eq 'hidden-idle' -and $mode -ne 'motion')){continue}
    $cases += [pscustomobject]@{scenario=$scenario;mode=$mode}
}}
if($ExternalOnly){$IncludeExternalDemo=$true}
if(!$cases.Count -and !$ExternalOnly){throw 'No compatible Build19/candidate benchmark scenarios selected.'}
$plan=[ordered]@{
    schema=1; baseline='published Build19'; baseline_commit=$build19Commit; baseline_manifest_sha256=$build19ManifestSha;
    baseline_files=$baseInventory; candidate_files=$candidateInventory; requested_logical_size=@($Width,$Height);
    repeats=$Repeats; cases=$cases; external_demo=[bool]$IncludeExternalDemo; external_only=[bool]$ExternalOnly; external_repeats=$ExternalRepeats; intentional_obs_game_load=$false; trial_order='alternating AB/BA per case';
    load_condition='ambient uncontrolled; no foreground interaction or intentionally launched workload';
    isolation='new desktop, never switched to; new process/job/profile/temp for each trial'
}
if(!$Execute){$plan|ConvertTo-Json -Depth 10;return}
New-Item -ItemType Directory -Path $output | Out-Null
if(![Environment]::Is64BitProcess){throw 'Use 64-bit PowerShell for x64 Win32 benchmark.'}
Add-Type -Path @((Join-Path $PSScriptRoot 'PrivateDesktop.cs'),(Join-Path $PSScriptRoot 'ExternalDemo.cs'))
$stage19=Join-Path $output 'runtime-build19'
$stageNext=Join-Path $output 'runtime-candidate'
CopyRuntime $base $stage19 $baseInventory
CopyRuntime $candidate $stageNext $candidateInventory
$hostInfo=[ordered]@{logical_processors=[Environment]::ProcessorCount; os_version=[Environment]::OSVersion.VersionString; is_64bit_process=[Environment]::Is64BitProcess; gpu_process_metrics=$null}
# Query hardware model/size only, never host name, account, BIOS serial or unrelated process inventory.
try {$hostInfo['cpu_models']=@(Get-CimInstance Win32_Processor | ForEach-Object {$_.Name});$hostInfo['memory_bytes']=[uint64](Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory} catch {}
$plan['host']=$hostInfo
WriteJson (Join-Path $output 'plan.json') $plan
$raw=@();$pairRecords=@()
if(!$ExternalOnly){
foreach($case in $cases){for($i=1;$i -le $Repeats;$i++){
    $order=if($i%2 -eq 1){@('build19','candidate')}else{@('candidate','build19')}
    $pair=@{}
    foreach($version in $order){
        $stage=if($version -eq 'build19'){$stage19}else{$stageNext}
        $exe=Join-Path $stage 'Hadal.exe'
        $expected=if($version -eq 'build19'){$build19Exe}else{$CandidateExeSha256.ToLowerInvariant()}
        if((Sha $exe)-ne $expected){throw "Staged EXE changed: $version"}
        $trialName="$($case.scenario)-$($case.mode)-$i-$version"
        $local=Join-Path $output "$trialName-isolated"
        $report=Join-Path $output "$trialName-app.json"
        $result=[HadalBench.PrivateDesktop]::RunUiBench($exe,$report,$case.scenario,$case.mode,$Width,$Height,$local,$TimeoutSeconds*1000)
        $app=$null;if(Test-Path -LiteralPath $report){$app=Get-Content -LiteralPath $report -Raw | ConvertFrom-Json}
        $valid=$null -ne $app -and $result.ExitCode -eq 0 -and !$result.TimedOut -and $result.InputDesktopUnchanged -and $app.valid -eq $true -and $app.text_verified -eq $true -and $app.timeouts -eq 0 -and $app.scenario -eq $case.scenario -and $app.motion -eq $case.mode -and @($app.samples_ms).Count -eq $app.expected_events
        $record=[pscustomobject]@{case=$case.scenario;mode=$case.mode;repeat=$i;version=$version;valid=$valid;resource_sample=$result;resources_available=($result.Samples -gt 0 -and $null -ne $result.CpuMs);app_report_file="$trialName-app.json";app=$app}
        $raw+= $record;$pair[$version]=$record
        ($record|ConvertTo-Json -Depth 20 -Compress) | Add-Content -LiteralPath (Join-Path $output 'runs.ndjson') -Encoding UTF8
        Write-Host "$trialName valid=$valid exit=$($result.ExitCode)"
        if(!$result.InputDesktopUnchanged){throw 'Input desktop changed during measurement or could not be verified; aborting all trials.'}
        Start-Sleep -Milliseconds 350
    }
    $matched=$false;$historyMatch=$false
    if($pair.build19.valid -and $pair.candidate.valid){
        $a=$pair.build19.app;$b=$pair.candidate.app
        $matched=($a.dpi -eq $b.dpi -and ($a.window_logical -join ',') -eq ($b.window_logical -join ',') -and $a.loaded_rows -eq $b.loaded_rows -and $a.draft_utf16 -eq $b.draft_utf16 -and $a.expected_events -eq $b.expected_events -and $a.effective_motion -eq $b.effective_motion)
        $historyMatch=($a.history_physical -join ',') -eq ($b.history_physical -join ',')
    }
    $pairRecords += [pscustomobject]@{case=$case.scenario;mode=$case.mode;repeat=$i;valid_pair=$matched;identical_history_viewport=$historyMatch;build19=$pair.build19;candidate=$pair.candidate}
    WriteJson (Join-Path $output 'pairs.json') $pairRecords
    if(!$matched -and !$ContinueAfterInvalid){throw 'Invalid or unmatched pair; inspect runs.ndjson before attempting more trials.'}
}}
$summary=@()
foreach($case in $cases){
    $selected=@($pairRecords|Where-Object {$_.case -eq $case.scenario -and $_.mode -eq $case.mode -and $_.valid_pair})
    $row=[ordered]@{case=$case.scenario;mode=$case.mode;valid_pairs=$selected.Count;all_history_viewports_identical=($selected.Count -gt 0 -and @($selected|Where-Object {!$_.identical_history_viewport}).Count -eq 0)}
    foreach($version in @('build19','candidate')){
        $sample=@($selected|ForEach-Object {$_.$version})
        $row[$version]=[ordered]@{
            median_warm_p95_ms=(Median @($sample|ForEach-Object {$_.app.warm_p95_ms}))
            median_warm_p99_ms=(Median @($sample|ForEach-Object {$_.app.warm_p99_ms}))
            median_cold_layout_ms=(Median @($sample|ForEach-Object {$_.app.cold_layout_ms}))
            median_workload_cpu_ms=(Median @($sample|ForEach-Object {$_.app.process_cpu_ms}))
            median_one_core_cpu_percent=(Median @($sample|ForEach-Object {$_.app.cpu_one_core_percent}))
            median_full_process_peak_working_set_bytes=(Median @($sample|ForEach-Object {$_.resource_sample.PeakWorkingSetBytes}))
            median_full_process_peak_private_sampled_bytes=(Median @($sample|ForEach-Object {$_.resource_sample.PeakPrivateBytesSampled}))
        }
    }
    $summary+=[pscustomobject]$row
}
WriteJson (Join-Path $output 'summary.json') $summary
}
$legacyDir=$null;$legacyInventory=$null
if($Build18UpdateZip){
    # Separate legacy common idle comparison only. Build18 did not have the
    # native input→paint JSON benchmark. Its demo --bench mode never starts
    # an account or IPC listener; a 5s controlled job stop is expected.
    $legacyDir=Join-Path $output 'runtime-build18'
    Expand-Archive -LiteralPath (Ordinary $Build18UpdateZip $false) -DestinationPath $legacyDir
    $legacyInventory=Inventory $legacyDir
    if(!$ExternalOnly){
    $legacyRows=@()
    foreach($version in @('build18','build19','candidate')){
        $stage=switch($version){'build18'{$legacyDir};'build19'{$stage19};'candidate'{$stageNext}}
        $result=[HadalBench.PrivateDesktop]::RunLegacyIdle((Join-Path $stage 'Hadal.exe'),(Join-Path $output "$version-legacy-idle-isolated"),5000)
        $legacyRows+=[pscustomobject]@{version=$version;controlled_stop_expected=$true;valid_sample=($result.TimedOut -and $result.InputDesktopUnchanged -and $result.Samples -gt 0);resource_sample=$result}
        if(!$result.InputDesktopUnchanged){throw 'Input desktop cannot be verified after legacy idle sample.'}
        Start-Sleep -Milliseconds 350
    }
    WriteJson (Join-Path $output 'legacy-idle.json') ([ordered]@{build18_commit=$build18Commit;build18_zip_sha256=$build18Sha;build18_files=$legacyInventory;duration_ms=5000;latency_comparable_to_ui_bench=$false;samples=$legacyRows})
    }
}
if($IncludeExternalDemo){
    $versions=if($legacyDir){@('build18','build19','candidate')}else{@('build19','candidate')}
    $demo=@()
    for($i=1;$i -le $ExternalRepeats;$i++){
        $order=$versions.Clone();if($i%2 -eq 0){[array]::Reverse($order)}
        foreach($version in $order){
            $stage=switch($version){'build18'{$legacyDir};'build19'{$stage19};'candidate'{$stageNext}}
            $expected=switch($version){'build18'{$legacyInventory['Hadal.exe'].sha256};'build19'{$build19Exe};'candidate'{$CandidateExeSha256.ToLowerInvariant()}}
            $exe=Join-Path $stage 'Hadal.exe';if((Sha $exe)-ne $expected){throw 'External demo EXE changed.'}
            $r=[HadalBench.PrivateDesktop]::RunExternalDemo($exe,(Join-Path $output "$version-demo-$i-isolated"),$Width,$Height,85000)
            $demo+=[pscustomobject]@{version=$version;repeat=$i;external_metric=$r.Metric;report=$r}
            WriteJson (Join-Path $output 'external-demo.json') $demo
            if(!$r.Resource.InputDesktopUnchanged){throw 'Input desktop cannot be verified after external demo.'}
            Write-Host "$version external deep=$($r.DeepValid) composer=$($r.ComposerValid) picker=$($r.PickerValid)"
            Start-Sleep -Milliseconds 350
        }
    }
    # Do not silently aggregate different controls, sizes, DPI or fixture counts.
    $common=@();foreach($trial in (1..$ExternalRepeats)){
        $group=@($demo|Where-Object {$_.repeat -eq $trial});$first=$group[0].report
        $same=$group.Count -eq $versions.Count -and @($group|Where-Object {!$_.report.Completed -or $_.report.Dpi -ne $first.Dpi -or $_.report.ClientWidth -ne $first.ClientWidth -or $_.report.ClientHeight -ne $first.ClientHeight -or $_.report.EditorClass -ne $first.EditorClass -or $_.report.RowsInjected -ne 100 -or $_.report.ShortInputUnits -ne $first.ShortInputUnits -or $_.report.LongInputUnits -ne $first.LongInputUnits}).Count -eq 0
        $common+=[pscustomobject]@{repeat=$trial;matched_fixture=$same;matched_picker=($same -and @($group|Where-Object {!$_.report.PickerValid}).Count -eq 0)}
    }
    function Percentile($samples,[double]$p){$arr=@($samples|Sort-Object {[double]$_});if(!$arr.Count){return $null};return [double]$arr[[math]::Max(0,[math]::Ceiling($arr.Count*$p)-1)]}
    $sums=@();foreach($row in $demo){
        $ok=$common|Where-Object {$_.repeat -eq $row.repeat};$rs=$row.report
        $metrics=[ordered]@{version=$row.version;repeat=$row.repeat;matched_fixture=$ok.matched_fixture;matched_picker=$ok.matched_picker}
        foreach($kind in @('deep_scroll','short_draft','long_draft','picker')){
            $samples=switch($kind){'deep_scroll'{$rs.DeepScrollMs};'short_draft'{$rs.ShortComposerMs};'long_draft'{$rs.LongComposerMs};'picker'{$rs.PickerScrollMs}}
            $valid=if($kind -eq 'picker'){$ok.matched_picker}else{$ok.matched_fixture}
            $metrics["${kind}_p95_ms"]=if($valid){Percentile $samples 0.95}else{$null}
            $metrics["${kind}_p99_ms"]=if($valid){Percentile $samples 0.99}else{$null}
        }
        $sums+=[pscustomobject]$metrics
    }
    WriteJson (Join-Path $output 'external-demo-summary.json') ([ordered]@{metric='external synthetic message + forced memory PrintWindow; distinct from native input→paint';matched_trials=$common;rows=$sums})
}
Write-Host "Comparison files: $output"

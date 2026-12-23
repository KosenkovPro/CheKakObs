[CmdletBinding()]
param(
    [ValidateRange(1,20)][int]$Runs=5,
    [switch]$AfterLoad,
    [switch]$Continuous,
    [ValidateSet('10K','1M','5M','line','mixed','links','table')]
    [string[]]$Documents=@('10K','1M','5M','line','mixed','links','table')
)

$ErrorActionPreference='Stop'
if($Continuous){
    if($PSBoundParameters.ContainsKey('Documents') -and ($Documents.Count -ne 1 -or $Documents[0] -ne '5M')){throw 'Continuous uses only the 5M fixture'}
    $Documents=@('5M')
    $AfterLoad=$true
}
$steps=if($Continuous){160}else{20}
$previous=@{}
foreach($key in 'CK_SECOND','CK_INPUT_BENCH','LOCALAPPDATA'){
    $previous[$key]=[Environment]::GetEnvironmentVariable($key)
}
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if($env:CK_TREE_BENCH -or $env:CK_TEST_BOARD_STAGE -or $env:CK_TABS -or $env:CK_BENCH){throw 'Use a fresh session without other benchmark flags'}
    $out=Join-Path $PWD ("target/checks/editor-"+[guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $out | Out-Null
    Write-Host "Журналы $out"
    $env:CK_SECOND='1'
    Set-Content -LiteralPath (Join-Path $out 'mode.txt') -Value $(if($Continuous){'continuous'}elseif($AfterLoad){'loaded'}else{'immediate'})
    $header='marker','document','step','apply_us','paint_us','frame_us','working_bytes','private_bytes','peak_working_bytes'
    $samples=Join-Path $out 'samples.csv'
    for($run=1;$run -le $Runs;$run++){
        for($i=0;$i -lt $Documents.Count;$i++){
            $doc=$Documents[($run-1+$i)%$Documents.Count]
            $env:CK_INPUT_BENCH=if($Continuous){'continuous-5M'}elseif($AfterLoad){"loaded-$doc"}else{$doc}
            $env:LOCALAPPDATA=Join-Path $out "profile-$run-$doc"
            New-Item -ItemType Directory -Path $env:LOCALAPPDATA | Out-Null
            $log=Join-Path $out "input-$run-$doc.log"
            cargo test --locked --release -p chekakobs-desktop -- --exact smoke::native_editor --ignored --nocapture *> $log
            if($LASTEXITCODE -ne 0 -or !(Select-String -Quiet -LiteralPath $log -SimpleMatch 'test smoke::native_editor ... ok') -or !(Select-String -Quiet -LiteralPath $log -SimpleMatch "input_restored,$doc") -or (Select-String -Quiet -LiteralPath $log -Pattern 'panicked at')){
                throw "Ошибка прогона $log"
            }
            if($Continuous -and !(Select-String -Quiet -LiteralPath $log -SimpleMatch 'input_races,late edit,external conflict,reorder,copy,close OK')){throw "Missing multi-tab verification $log"}
            if($AfterLoad -and $doc -eq '5M'){
                foreach($tag in 'input_autosaved,5M,','input_tail,'){
                    if(!(Select-String -Quiet -LiteralPath $log -SimpleMatch $tag)){throw "Missing $tag in $log"}
                }
            }
            $settled=@(Get-Content -LiteralPath $log | Where-Object {$_ -match '^input_settled,'} | ConvertFrom-Csv -Header marker,document,settled_us,working_bytes,peak_working_bytes)
            if($settled.Count -ne 1 -or $settled[0].document -ne $doc){throw "Нет подтверждения Live Preview и счётчика $log"}
            $settled | Select-Object @{n='run';e={$run}},* -ExcludeProperty marker | Export-Csv (Join-Path $out 'settled.csv') -Append
            $rows=Get-Content -LiteralPath $log | Where-Object {$_ -match '^input_sample,'} | ConvertFrom-Csv -Header $header
            if($rows.Count -ne $steps){throw "Неполный журнал $log"}
            foreach($step in 1..$steps){
                $row=$rows[$step-1]
                if([int]$row.step -ne $step -or $row.document -ne $doc -or [long]$row.apply_us -gt [long]$row.paint_us -or [long]$row.paint_us -gt [long]$row.frame_us){throw "Неверная выборка $log"}
            }
            $rows | Select-Object @{n='run';e={$run}},* -ExcludeProperty marker | Export-Csv -LiteralPath $samples -Append
            Write-Host "$run/$Runs · $doc · $($rows.Count) событий"
        }
    }
    $summary=Import-Csv $samples | Group-Object document | ForEach-Object {
        $group=$_
        $stats=[ordered]@{document=$_.Name;samples=$_.Count}
        foreach($metric in 'apply_us','paint_us','frame_us'){
            $times=@($group.Group | ForEach-Object {[long]$_.$metric} | Sort-Object)
            $n=$times.Count
            $stats["median_$metric"]=($times[[math]::Floor(($n-1)/2)]+$times[[math]::Floor($n/2)])/2
            $stats["p95_$metric"]=$times[[math]::Ceiling($n*0.95)-1]
            $stats["max_$metric"]=$times[-1]
        }
        $stats['peak_mib']=[math]::Round(($group.Group | Measure-Object peak_working_bytes -Maximum).Maximum/1MB,2)
        [pscustomobject]$stats
    }
    $summary | Export-Csv (Join-Path $out 'summary.csv')
    $summary | Format-Table -AutoSize
} finally {
    foreach($key in $previous.Keys){[Environment]::SetEnvironmentVariable($key,$previous[$key])}
    Pop-Location
}

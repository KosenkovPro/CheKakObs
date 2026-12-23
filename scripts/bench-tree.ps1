[CmdletBinding()]
param([ValidateRange(1,20)][int]$Runs=5)

$ErrorActionPreference='Stop'
$previous=@{}
foreach($key in 'CK_SECOND','CK_TREE_BENCH','LOCALAPPDATA'){
    $previous[$key]=[Environment]::GetEnvironmentVariable($key)
}
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if($env:CK_INPUT_BENCH -or $env:CK_TEST_BOARD_STAGE -or $env:CK_TABS -or $env:CK_BENCH){throw 'Use a fresh session without other benchmark flags'}
    $out=Join-Path $PWD ("target/checks/tree-"+[guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $out | Out-Null
    Write-Host "Журналы $out"
    $env:CK_SECOND='1'
    $header='marker','notes','operation','step','us','rows','visible','target','working_bytes','private_bytes','peak_working_bytes'
    $samples=Join-Path $out 'samples.csv'
    $sizes=100,10000,100000
    for($run=1;$run -le $Runs;$run++){
        foreach($i in 0..2){
            $size=$sizes[($run-1+$i)%3]
            $env:CK_TREE_BENCH="$size"
            $env:LOCALAPPDATA=Join-Path $out "profile-$run-$size"
            New-Item -ItemType Directory -Path $env:LOCALAPPDATA | Out-Null
            $log=Join-Path $out "tree-$run-$size.log"
            cargo test --locked --release -p chekakobs-desktop -- --exact smoke::native_editor --ignored --nocapture *> $log
            if($LASTEXITCODE -ne 0 -or !(Select-String -Quiet -LiteralPath $log -SimpleMatch 'test smoke::native_editor ... ok') -or (Select-String -Quiet -LiteralPath $log -Pattern 'panicked at')){
                throw "Ошибка прогона $log"
            }
            $rows=Get-Content -LiteralPath $log | Where-Object {$_ -match '^tree_sample,'} | ConvertFrom-Csv -Header $header
            if($rows.Count -ne 141){throw "Неполный журнал $log"}
            foreach($step in 0..140){
                if([int]$rows[$step].step -ne $step -or [int]$rows[$step].notes -ne $size){throw "Неверная выборка $log"}
            }
            $rows | Select-Object @{n='run';e={$run}},* -ExcludeProperty marker | Export-Csv -LiteralPath $samples -Append
            Write-Host "$run/$Runs · $size · $($rows[0].us) µs"
        }
    }
    $summary=Import-Csv $samples | Group-Object notes,operation | ForEach-Object {
        $times=@($_.Group | ForEach-Object {[long]$_.us} | Sort-Object)
        $n=$times.Count
        [pscustomobject]@{
            notes=$_.Group[0].notes
            operation=$_.Group[0].operation
            samples=$n
            median_us=($times[[math]::Floor(($n-1)/2)]+$times[[math]::Floor($n/2)])/2
            p95_us=$times[[math]::Ceiling($n*0.95)-1]
            max_us=$times[-1]
            max_visible=($_.Group | Measure-Object visible -Maximum).Maximum
            max_working_mib=[math]::Round(($_.Group | Measure-Object working_bytes -Maximum).Maximum/1MB,2)
            max_private_mib=[math]::Round(($_.Group | Measure-Object private_bytes -Maximum).Maximum/1MB,2)
            peak_mib=[math]::Round(($_.Group | Measure-Object peak_working_bytes -Maximum).Maximum/1MB,2)
        }
    }
    $summary | Export-Csv (Join-Path $out 'summary.csv')
    $summary | Format-Table -AutoSize
} finally {
    foreach($key in $previous.Keys){[Environment]::SetEnvironmentVariable($key,$previous[$key])}
    Pop-Location
}

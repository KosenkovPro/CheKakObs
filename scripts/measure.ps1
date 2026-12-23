param([int]$Pairs=20,[int]$First=1)
$ErrorActionPreference='Stop'
$env:CK_BENCH='1'
$env:CK_SECOND='1'
function Get-EditorTree($root) {
 $rows=Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId
 $ids=@($root)
 do {
 $next=@($rows | Where-Object { $_.ParentProcessId -in $ids -and $_.ProcessId -notin $ids } | Select-Object -ExpandProperty ProcessId)
 $ids+=$next
 } while($next.Count)
 Get-Process -Id $ids -ErrorAction SilentlyContinue
}
foreach($i in (@($First..$Pairs)+0)){
 foreach($name in 'tauri','gpui'){
 Get-ChildItem target -File -Filter 'ready-*' | Where-Object { $_.Name -match '^ready-\d+$' -and !$_.Length } | ForEach-Object {Rename-Item -LiteralPath $_.FullName -NewName ("done-"+[guid]::NewGuid())}
 $watch=[Diagnostics.Stopwatch]::StartNew()
 $proc=Start-Process -PassThru -FilePath "$pwd/target/release/$(if($Name -eq "gpui"){"CheKakObs.exe"}else{"tauri-editor.exe"})" -ArgumentList 'fixtures/generated/100'
 try {
 $flag="$pwd/target/ready-$($proc.Id)"
 while(![IO.File]::Exists($flag) -or [IO.File]::GetLastWriteTimeUtc($flag) -lt $proc.StartTime.ToUniversalTime()){
 if($proc.HasExited -or $watch.ElapsedMilliseconds -gt 15000){throw "$name failed"}
 [Threading.Thread]::Sleep(2)
 }
 $ms=$watch.Elapsed.TotalMilliseconds
 if($i -eq 0){Start-Sleep 60}else{Start-Sleep -Milliseconds 500}
 $tree=@(Get-EditorTree $proc.Id)
 $cpu=$null
 if($i -eq 0){
 $t=($tree|Measure-Object CPU -Sum).Sum
 $start=$watch.Elapsed.TotalSeconds
 Start-Sleep 10
 $cpu=100*((Get-EditorTree $proc.Id|Measure-Object CPU -Sum).Sum-$t)/($watch.Elapsed.TotalSeconds-$start)
 }
 $proc.Refresh()
 [pscustomobject]@{app=$name;pair=$i;ms=$ms;root=$proc.WorkingSet64;tree=($tree|Measure-Object WorkingSet64 -Sum).Sum;count=$tree.Count;cpu=$cpu;exe=(Get-Item "target/release/$(if($Name -eq "gpui"){"CheKakObs.exe"}else{"tauri-editor.exe"})").Length}|Export-Csv docs/benchmarks/windows.csv -Append
 }finally{if(!$proc.HasExited){$proc.Kill($true);$proc.WaitForExit()}}
 }
}

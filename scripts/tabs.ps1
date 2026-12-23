param([ValidateSet("gpui","tauri")]$Name)
$env:CK_SECOND='1'
$env:CK_TABS='1'
$proc=Start-Process -PassThru -FilePath "$pwd/target/release/$(if($Name -eq "gpui"){"CheKakObs.exe"}else{"tauri-editor.exe"})" -ArgumentList 'fixtures/generated/100'
$path="target/$Name-tabs.csv"
for($i=0;$i -lt 150;$i++){
 Start-Sleep -Milliseconds 200
 if($proc.HasExited){throw "exit $($proc.ExitCode)"}
 if((Test-Path $path) -and (Get-Item $path).LastWriteTime -ge $proc.StartTime -and (Get-Content $path).Count -eq 100){
 Copy-Item $path docs/benchmarks
 $proc.Refresh()
 $proc|Select-Object Id,WorkingSet64
 return
 }
}
throw 'Tabs timeout'

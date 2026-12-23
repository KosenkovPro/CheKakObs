#Requires -Version 7.0
[CmdletBinding()]
param([ValidateRange(1,20)][int]$Pairs=5,[switch]$Frame,
      [ValidatePattern('^[0-9a-f]{32}$')][string]$LocalInstall)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
if(!([Windows.Forms.Screen]::AllScreens | Where-Object {!$_.Primary})){throw 'Second display required'}
$root=Split-Path -Parent $PSScriptRoot
$exe=Join-Path $root 'target/release/CheKakObs.exe'
if ($LocalInstall) {
    $exe=Join-Path $root "target/checks/clean-$LocalInstall/Приложение CheKakObs/CheKakObs.exe"
}
$run=Join-Path $root ('target/checks/startup-'+[guid]::NewGuid().ToString('N'))
$vault=(New-Item -ItemType Directory -Path (Join-Path $run 'notes')).FullName
Write-Host "Журналы $run"
$expected=@{}
foreach($i in 0..99){
    $name='Note{0:D3}.md' -f $i
    $path=Join-Path $vault $name
    $body="# Заметка $i`n`n"+("Текст с [[Note000]] и #тег для проверки запуска.`n"*120)
    [IO.File]::WriteAllText($path,$body)
    $expected[$name]=(Get-FileHash -LiteralPath $path).Hash
}
function Confirm-StartupFiles {
    $items=@(Get-ChildItem -LiteralPath $vault -Force)
    if($items.Count -ne 100){throw 'Changed fixture count'}
    foreach($item in $items){
        if($item.PSIsContainer -or $item.LinkType -or $expected[$item.Name] -ne (Get-FileHash -LiteralPath $item.FullName).Hash){throw "Changed fixture $item"}
    }
}
$hash=(Get-FileHash -LiteralPath $exe).Hash
foreach($i in 1..$Pairs){
    $profile=(New-Item -ItemType Directory -Path (Join-Path $run "profile-$i")).FullName
    foreach($phase in 'first','repeat'){
        $work=(New-Item -ItemType Directory -Path (Join-Path $run "$i-$phase")).FullName
        $markers=(New-Item -ItemType Directory -Path (Join-Path $work 'target')).FullName
        $launch=[Diagnostics.ProcessStartInfo]::new($exe)
        $launch.UseShellExecute=$false
        $launch.WorkingDirectory=$work
        $launch.ArgumentList.Add($vault)
        foreach($key in @($launch.Environment.Keys | Where-Object {$_ -like 'CK_*'})){$null=$launch.Environment.Remove($key)}
        if($Frame){$launch.Environment['CK_BENCH']='1'}
        $launch.Environment['CK_SECOND']='1'
        $launch.Environment['LOCALAPPDATA']=$profile
        Confirm-StartupFiles
        if((Get-FileHash -LiteralPath $exe).Hash -ne $hash){throw 'Binary changed'}
        $watch=[Diagnostics.Stopwatch]::StartNew()
        $proc=[Diagnostics.Process]::Start($launch)
        try {
            $marker=Join-Path $markers "ready-$($proc.Id)"
            while($true){
                if($Frame){
                    if([IO.File]::Exists($marker)){break}
                } else {
                    $proc.Refresh()
                    if($proc.MainWindowHandle -ne [IntPtr]::Zero){break}
                }
                if($proc.HasExited -or $watch.ElapsedMilliseconds -gt 30000){throw 'Startup timed out'}
                [Threading.Thread]::Sleep(2)
            }
            $elapsed=$watch.Elapsed.TotalMilliseconds
            Start-Sleep -Milliseconds 500
            $proc.Refresh()
            if($proc.HasExited -or $proc.MainWindowHandle -eq [IntPtr]::Zero){throw 'No main window'}
            $screen=[Windows.Forms.Screen]::FromHandle($proc.MainWindowHandle)
            if($screen.Primary){throw 'Wrong display'}
            $memory=$proc.WorkingSet64
            $watch.Restart()
            if(!$proc.CloseMainWindow() -or !$proc.WaitForExit(15000) -or $proc.ExitCode -ne 0){throw 'Unclean exit'}
            $close=$watch.Elapsed.TotalMilliseconds
            Confirm-StartupFiles
            if(!$Frame){
                $files=@(Get-ChildItem -LiteralPath (Join-Path $profile 'CheKakObs/layouts') -Recurse -File -Filter '*.json')
                if($files.Count -ne 1 -or !(Get-Content -LiteralPath $files[0].FullName -Raw | ConvertFrom-Json).last){throw 'Missing session'}
            }
            [pscustomobject]@{
                pair=$i;phase=$phase;mode=$(if($Frame){'frame'}else{'window'});startup_ms=$elapsed;close_ms=$close;working_bytes=$memory
                screen=$screen.DeviceName;sha256=$hash
            } | Export-Csv -LiteralPath (Join-Path $run 'startup.csv') -Append
            Write-Host "$i $phase startup=$elapsed close=$close"
        } finally {
            if(!$proc.HasExited){$proc.Kill($true);$proc.WaitForExit()}
            $proc.Dispose()
        }
    }
}

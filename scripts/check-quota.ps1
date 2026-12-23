#Requires -Version 7.0
#Requires -RunAsAdministrator
#Requires -Modules Hyper-V,Storage
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$id=[guid]::NewGuid().ToString('N')
$run=Join-Path $root "target/checks/$id"
$null=New-Item -ItemType Directory -Path $run
$image=Join-Path $run 'pressure.vhdx'
$oldHome=$env:LOCALAPPDATA
$oldId=$env:CK_PRESSURE_ID
$oldVolume=$env:CK_PRESSURE_VOLUME
$created=$false
$mounted=$false
$linked=$false
$capacity=128MB
$label='CK-'+$id.Substring(0,20)
Write-Host "Pressure test $run"
Push-Location $root
try {
    $build=cargo test --locked --release -p vault --test quota --no-run --message-format=json
    if($LASTEXITCODE){throw 'Cannot compile pressure test'}
    $test=@($build | ConvertFrom-Json | Where-Object {$_.target.name -eq 'quota' -and $_.executable} | ForEach-Object executable)
    if($test.Count -ne 1){throw 'Missing pressure test binary'}
    if ((Get-PSDrive -Name (Get-Item -LiteralPath $run).PSDrive.Name).Free -lt 2GB){throw 'Insufficient space for test image'}
    $vhd=New-VHD -Path $image -Fixed -SizeBytes $capacity
    $created=$true
    if($vhd.Path -ne $image -or $vhd.Size -ne $capacity -or $vhd.Attached){throw 'Unexpected new VHD'}
    $attached=Mount-VHD -Path $image -NoDriveLetter -Passthru
    $mounted=$true
    $disk=$attached | Get-Disk
    if($attached.Path -ne $image -or !$attached.Attached -or $null -eq $attached.DiskNumber -or
       $disk.Number -ne $attached.DiskNumber -or $disk.IsBoot -or $disk.IsSystem -or
       $disk.BusType -ne 'File Backed Virtual' -or $disk.PartitionStyle -ne 'RAW' -or
       $disk.Size -ne $capacity -or $disk.NumberOfPartitions -ne 0){
        throw "Unexpected test disk $($disk.BusType) $($disk.Size) $($disk.PartitionStyle)"
    }
    # Keep the new image's storage objects through the pipeline. No drive letter or existing volume is selected.
    $initialized=$disk | Initialize-Disk -PartitionStyle MBR -PassThru
    $partition=$initialized | New-Partition -UseMaximumSize
    if ($partition.DiskNumber -ne $attached.DiskNumber -or $partition.Size -gt $capacity -or
        $partition.IsBoot -or $partition.IsSystem -or (Get-VHD -Path $image).DiskNumber -ne $partition.DiskNumber){
        throw 'Unexpected partition'
    }
    $vol=Format-Volume -Partition $partition -FileSystem NTFS -NewFileSystemLabel $label -Confirm:$false
    $path=$vol.Path
    if($path -notmatch '^\\\\\?\\Volume\{[0-9a-f-]{36}\}\\$' -or $vol.FileSystemLabel -ne $label -or
       $vol.Size -gt $capacity -or $vol.DriveLetter -or (Get-Volume -Partition $partition).Path -ne $path){
        throw "Unexpected volume $path"
    }
    [IO.File]::WriteAllText(($path+'test-id'),$id)
    $mount=(New-Item -ItemType Directory -Path (Join-Path $run 'volume')).FullName
    Add-PartitionAccessPath -InputObject $partition -AccessPath $mount
    $linked=$true
    $identity=[Security.Principal.WindowsIdentity]::GetCurrent().Name
    $quota=New-Object -ComObject Microsoft.DiskQuota
    $user=$null
    try {
        $quota.Initialize($path,$true)
        $quota.QuotaState=2
        for($i=0;$i -lt 80 -and ($quota.QuotaFileIncomplete -or $quota.QuotaFileRebuilding);$i++){Start-Sleep -Milliseconds 100}
        if($quota.QuotaFileIncomplete -or $quota.QuotaFileRebuilding -or [int]$quota.QuotaState -ne 2){throw 'NTFS quota not ready'}
        $user=$quota.AddUser($identity)
        $user.QuotaThreshold=12MB
        $user.QuotaLimit=16MB
        if($user.QuotaLimit -ne 16MB){throw 'Unexpected quota limit'}
        # Elevated creators can default to Administrators. Charge only this disposable file to the user.
        $probe=Join-Path $mount 'quota-probe'
        [IO.File]::Open($probe,'CreateNew').Dispose()
        $sid=[Security.Principal.WindowsIdentity]::GetCurrent().User
        $acl=Get-Acl -LiteralPath $probe
        $acl.SetOwner($sid)
        Set-Acl -LiteralPath $probe -AclObject $acl
        if((Get-Acl -LiteralPath $probe).GetOwner([Security.Principal.SecurityIdentifier]) -ne $sid){throw 'Unexpected file owner'}
        $stream=[IO.File]::OpenWrite($probe)
        $buffer=[byte[]]::new(256KB)
        $code=0
        try {
            while($stream.Position -lt 24MB){
                try {$stream.Write($buffer)}
                catch [IO.IOException] {$code=$_.Exception.HResult -band 65535;break}
            }
            $length=$stream.Position
        } finally {$stream.Dispose()}
        $remaining=(Get-Volume -Partition $partition).SizeRemaining
        $null=[Runtime.InteropServices.Marshal]::FinalReleaseComObject($user)
        $user=$quota.FindUser($identity)
        $result="NTFS limit=$($user.QuotaLimit) used=$($user.QuotaUsed) written=$length error=$code free=$remaining"
        $result | Tee-Object -FilePath (Join-Path $run 'quota.log')
        if($remaining -lt 64MB -or $code -notin 39,112,1295,1816 -or $user.QuotaUsed -lt 15MB -or $length -gt 16MB){throw 'Expected real quota refusal'}
        Remove-Item -LiteralPath $probe
        # Run the separate disk-full tests independently of default ownership.
        $quota.QuotaState=0
        if([int]$quota.QuotaState -ne 0){throw 'Quota still active'}
    } finally {
        if($user){$null=[Runtime.InteropServices.Marshal]::FinalReleaseComObject($user)}
        $null=[Runtime.InteropServices.Marshal]::FinalReleaseComObject($quota)
    }
    $env:CK_PRESSURE_ID=$id
    $env:CK_PRESSURE_VOLUME=$path
    foreach($case in 'vault','profile'){
        $env:LOCALAPPDATA=if($case -eq 'vault'){(New-Item -ItemType Directory -Path (Join-Path $run 'profile')).FullName}else{$path+'profile'}
        $log=Join-Path $run "$case.log"
        & $test[0] --ignored --exact storage_pressure --nocapture *> $log
        $status=$LASTEXITCODE
        Get-Content -LiteralPath $log
        if($status -or !(Select-String -Quiet -LiteralPath $log -SimpleMatch 'test storage_pressure ... ok')){throw "Failed pressure test $case"}
        $free=(Get-Volume -Partition $partition).SizeRemaining
        Write-Host "After $case free bytes $free"
    }
} finally {
    $env:LOCALAPPDATA=$oldHome
    $env:CK_PRESSURE_ID=$oldId
    $env:CK_PRESSURE_VOLUME=$oldVolume
    Pop-Location
    try {
        if($linked){Remove-PartitionAccessPath -InputObject $partition -AccessPath $mount}
    } finally {
        if($mounted){Dismount-VHD -Path $image}
    }
    if($created -and !(Get-VHD -Path $image).Attached -and (Resolve-Path -LiteralPath $image).Path -eq (Join-Path $root "target/checks/$id/pressure.vhdx").Replace('/','\')){
        Remove-Item -LiteralPath $image
    }
}

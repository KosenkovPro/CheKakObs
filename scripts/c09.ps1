#Requires -Version 7.0
param([ValidatePattern('^[0-9a-f]{32}$')][string]$Verify)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$lab = Join-Path (Split-Path -Parent $root) 'DebugVault'
function Read-C09Manifest([string]$Name) {
    $items = @{}
    foreach ($line in Get-Content -LiteralPath (Join-Path $lab $Name)) {
        if ($line -notmatch '^([A-Fa-f0-9]{64})  \.\\([^:]+)$') { throw "Invalid manifest line $line" }
        $relative = $Matches[2].Replace('\','/')
        if ($relative -match '(^|/)\.|^/|//') { throw "Invalid path $relative" }
        $items.Add($relative,$Matches[1])
    }
    return $items
}
function Test-C09Folder([string]$Folder, [hashtable]$Expected) {
    $pending = [System.Collections.Generic.Stack[string]]::new()
    $pending.Push($Folder)
    $found = @{}
    while ($pending.Count) {
        $current = $pending.Pop()
        if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point $current" }
        foreach ($entry in Get-ChildItem -LiteralPath $current -Force) {
            if ($current -eq $Folder -and $entry.Name -eq '.obsidian' -and $entry.PSIsContainer) { continue }
            if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point $($entry.Name)" }
            if ($entry.PSIsContainer) { $pending.Push($entry.FullName); continue }
            $name = [IO.Path]::GetRelativePath($Folder,$entry.FullName).Replace('\','/')
            $hash = (Get-FileHash -LiteralPath $entry.FullName -Algorithm SHA256).Hash
            $found.Add($name,$hash)
        }
    }
    foreach ($name in @($Expected.Keys) + @($found.Keys) | Sort-Object -Unique) {
        if ($found[$name] -ne $Expected[$name]) { throw "SHA-256 mismatch $Folder/$name expected $($Expected[$name]) actual $($found[$name])" }
    }
    Write-Host "$Folder · SHA-256 OK ($($found.Count))"
    return $found
}
$before = Read-C09Manifest 'Lab-before.sha256'
$after = Read-C09Manifest 'Lab-after.sha256'
if ($before.Count -ne 8 -or $after.Count -ne 11) { throw 'Unexpected reference file count' }
$null = Test-C09Folder (Join-Path $lab 'Originals') $before
# CheKakObs leaves Canvas JSON formatting and the absence of final LF in Bases intact.
$after['Доска.canvas'] = $before['Доска.canvas']
$after['Реестр.base'] = $before['Реестр.base']
$after['Повтор.base'] = $before['Реестр.base']
$id = if ($Verify) { $Verify } else { [guid]::NewGuid().ToString('N') }
$run = Join-Path $root "target/checks/$id"
if (!$Verify) {
    $null = New-Item -ItemType Directory -Path $run
    $oldLocal = $env:LOCALAPPDATA
    $oldRun = $env:CK_C09_RUN
    Push-Location $root
    try {
        $env:CK_C09_RUN = $id
        $env:LOCALAPPDATA = (New-Item -ItemType Directory -Path (Join-Path $run 'profile')).FullName
        cargo test --locked --release -p vault --lib templates::tests::c09_prepare -- --exact --ignored
        if ($LASTEXITCODE) { throw "C09 preparation failed ($LASTEXITCODE)" }
    } finally {
        $env:LOCALAPPDATA = $oldLocal
        $env:CK_C09_RUN = $oldRun
        Pop-Location
    }
}
$control = Test-C09Folder (Join-Path $run 'control') $before
$edited = Test-C09Folder (Join-Path $run 'edited') $after
if (!$Verify) {
    [ordered]@{
        run=$id
        system=[Environment]::OSVersion.VersionString
        culture=[Globalization.CultureInfo]::CurrentCulture.Name
        ui=[Globalization.CultureInfo]::CurrentUICulture.Name
        control=$control
        edited=$edited
    } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $run 'prepared.json') -Encoding utf8NoBOM
}
Write-Host "C09 $id · file comparison only"

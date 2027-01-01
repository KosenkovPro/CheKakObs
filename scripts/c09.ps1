#Requires -Version 7.0
[CmdletBinding(DefaultParameterSetName='C09')]
param(
    [Parameter(ParameterSetName='C09')][ValidatePattern('^[0-9a-f]{32}$')][string]$Verify,
    [Parameter(ParameterSetName='P1', Mandatory)][ValidatePattern('^[0-9a-f]{32}$')][string]$P1Run,
    [Parameter(ParameterSetName='P1')][switch]$AfterOpening
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$lab = Join-Path (Split-Path -Parent $root) 'DebugVault'
$platform = [Runtime.InteropServices.RuntimeInformation]::OSDescription
if ($IsLinux -and (Test-Path -LiteralPath '/etc/os-release')) {
    $platform = (Get-Content -LiteralPath '/etc/os-release' | Where-Object { $_ -cmatch '^(ID|VERSION_ID|PRETTY_NAME)=' }) -join ' '
}
$version = (Select-String -LiteralPath (Join-Path $root 'apps/desktop/Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1)
if (!$version) { throw 'Missing desktop version' }
$version = $version.Matches[0].Groups[1].Value
function Read-C09Manifest([string]$Name) {
    $items = [hashtable]::new([StringComparer]::Ordinal)
    foreach ($line in Get-Content -LiteralPath (Join-Path $lab $Name)) {
        if ($line -notmatch '^([A-Fa-f0-9]{64})  \.\\([^:]+)$') { throw "Invalid manifest line $line" }
        $relative = $Matches[2].Replace('\','/').Normalize([Text.NormalizationForm]::FormC)
        if ($relative -match '(^|/)\.|^/|//') { throw "Invalid path $relative" }
        $items.Add($relative,$Matches[1])
    }
    return $items
}
function Test-C09Folder([string]$Folder, [hashtable]$Expected, [System.Collections.Generic.List[object]]$Differences) {
    $pending = [System.Collections.Generic.Stack[string]]::new()
    $pending.Push($Folder)
    $found = [hashtable]::new([StringComparer]::Ordinal)
    while ($pending.Count) {
        $current = $pending.Pop()
        if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point $current" }
        foreach ($entry in Get-ChildItem -LiteralPath $current -Force) {
            if ($current -eq $Folder -and $entry.Name -ceq '.obsidian' -and $entry.PSIsContainer) { continue }
            if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point $($entry.Name)" }
            if ($entry.PSIsContainer) { $pending.Push($entry.FullName); continue }
            $name = [IO.Path]::GetRelativePath($Folder,$entry.FullName)
            if (!$IsWindows -and $name.Contains('\')) { throw "Ambiguous file name $name" }
            $name = $name.Replace('\','/').Normalize([Text.NormalizationForm]::FormC)
            $hash = (Get-FileHash -LiteralPath $entry.FullName -Algorithm SHA256).Hash
            $found.Add($name,$hash)
        }
    }
    $changes = [System.Collections.Generic.List[object]]::new()
    foreach ($name in $Expected.Keys) {
        if ($found[$name] -eq $Expected[$name]) { continue }
        $kind = if (!$found.ContainsKey($name)) { 'missing' } else { 'changed' }
        $changes.Add([ordered]@{file=$name; kind=$kind; expected=$Expected[$name]; actual=$found[$name]})
    }
    foreach ($name in $found.Keys) {
        if (!$Expected.ContainsKey($name)) {
            $changes.Add([ordered]@{file=$name; kind='unexpected'; actual=$found[$name]})
        }
    }
    if ($changes.Count -gt 0) {
        if ($null -eq $Differences) { throw "File mismatch $Folder $($changes | ConvertTo-Json -Compress)" }
        foreach ($change in $changes) {
            $change['copy'] = Split-Path -Leaf $Folder
            $Differences.Add($change)
        }
    } else {
        Write-Host "$Folder · SHA-256 OK ($($found.Count))"
    }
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
$id = if ($P1Run) { $P1Run } elseif ($Verify) { $Verify } else { [guid]::NewGuid().ToString('N') }
$run = Join-Path $root "target/checks/$id"
$copies = [ordered]@{control=$before}
if ($P1Run) {
    $marker = Join-Path $run 'p1-version'
    foreach ($item in @($run, $marker)) {
        if ((Get-Item -LiteralPath $item -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point $item" }
    }
    if ((Get-Content -LiteralPath $marker -Raw) -cne $version) { throw 'P1 version mismatch' }
    $task = $before.Clone()
    $task['Проекты/А.md'] = $after['Проекты/А.md']
    $copies['keyboard'] = $task
    $copies['click'] = $task
    if ($AfterOpening) { $Verify = $id }
    elseif (Test-Path -LiteralPath (Join-Path $run 'prepared.json')) { throw 'P1 baseline already exists. Use -AfterOpening' }
} else {
    $copies['edited'] = $after
}
if (!$Verify -and !$P1Run) {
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
$changes = [System.Collections.Generic.List[object]]::new()
if ($Verify) {
    $prepared = Join-Path $run 'prepared.json'
    foreach ($item in @($run, $prepared)) {
        if ((Get-Item -LiteralPath $item -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point $item" }
    }
    $baseline = Get-Content -LiteralPath $prepared -Raw | ConvertFrom-Json -AsHashtable
    if ($baseline.run -cne $id -or $baseline.platform -cne $platform -or $baseline.version -cne $version -or
        $baseline.osArchitecture -ne [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -or
        $baseline.system -ne [Environment]::OSVersion.VersionString) { throw 'C09 run or platform mismatch' }
    foreach ($copy in $copies.Keys) {
        $manifest = $copies[$copy]
        if ($baseline[$copy].Count -ne $manifest.Count) { throw "Invalid baseline $copy" }
        foreach ($key in $manifest.Keys) {
            if ($baseline[$copy][$key] -ne $manifest[$key]) { throw "Invalid baseline $copy/$key" }
        }
    }
}
$observed = [ordered]@{}
foreach ($copy in $copies.Keys) {
    $observed[$copy] = Test-C09Folder (Join-Path $run $copy) $copies[$copy] $changes
}
if (!$Verify -and $changes.Count) { throw "Invalid C09 preparation $($changes | ConvertTo-Json -Compress)" }
$report = [ordered]@{
    run=$id
    observedUtc=[DateTime]::UtcNow.ToString('o')
    platform=$platform
    version=$version
    system=[Environment]::OSVersion.VersionString
    osArchitecture=[Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    processArchitecture=[Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()
    culture=[Globalization.CultureInfo]::CurrentCulture.Name
    ui=[Globalization.CultureInfo]::CurrentUICulture.Name
    protocol=$(if ($P1Run) { 'P1' } else { 'C09' })
    differences=$changes.ToArray()
    scope='file-comparison-only'
}
foreach ($copy in $observed.Keys) { $report[$copy] = $observed[$copy] }
$name = if ($Verify) { "comparison-$([guid]::NewGuid().ToString('N')).json" } else { 'prepared.json' }
$output = Join-Path $run $name
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $output -Encoding utf8NoBOM
Write-Host "C09 $id · file comparison only · $output"
if ($changes.Count) { throw "C09 differences requiring review $($changes.Count)" }

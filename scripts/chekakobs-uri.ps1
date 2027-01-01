# Run explicitly from an unpacked CheKakObs Windows distribution.
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)]
    [ValidateSet('Register', 'Unregister', 'Status', 'Doctor', 'Upgrade', 'Rollback')]
    [string]$Action,
    [switch]$Markdown,
    [switch]$Documents,
    [switch]$StartMenu,
    [string]$PreviousDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'CheKakObs.exe'

$switchVersion = $Action -in @('Upgrade', 'Rollback')
if (-not $switchVersion -and $PSBoundParameters.ContainsKey('PreviousDirectory')) {
    throw 'PreviousDirectory is only for Upgrade or Rollback.'
}
if ($StartMenu -and ($Markdown -or $Documents)) { throw 'Use -StartMenu separately from file registration.' }
if ($Markdown -and $Documents) { throw 'Choose either -Markdown or -Documents.' }

# Match installation::check_image without starting the program or loading DLLs.
function Assert-CheKakObsImage {
    param([IO.FileStream]$Stream, [string]$Name)
    $reader = [IO.BinaryReader]::new($Stream, [Text.Encoding]::ASCII, $true)
    try {
        $Stream.Position = 0
        $dos = $reader.ReadBytes(64)
        if ($dos.Length -ne 64 -or [BitConverter]::ToUInt16($dos, 0) -ne 0x5a4d) {
            throw "Invalid executable header: $Name"
        }
        $offset = [BitConverter]::ToUInt32($dos, 60)
        if ($offset -lt 64 -or $offset -gt 65536) { throw "Invalid PE offset: $Name" }
        $Stream.Position = $offset
        $pe = $reader.ReadBytes(94)
        $subsystem = if ($Name -ceq 'CheKakObs.exe') { 2 } else { 3 }
        if ($pe.Length -ne 94 -or [BitConverter]::ToUInt32($pe, 0) -ne 0x4550 -or
            [BitConverter]::ToUInt16($pe, 4) -ne 0x8664 -or
            [BitConverter]::ToUInt16($pe, 20) -lt 70 -or
            ([BitConverter]::ToUInt16($pe, 22) -band 0x2002) -ne 2 -or
            [BitConverter]::ToUInt16($pe, 24) -ne 0x20b -or
            [BitConverter]::ToUInt16($pe, 92) -ne $subsystem) {
            throw "Expected a Windows x64 executable with the correct subsystem: $Name"
        }
    } finally {
        $reader.Dispose()
        $Stream.Position = 0
    }
}

# Keep the inspected programs and manifests open until the caller finishes.
$locked = [Collections.Generic.Dictionary[string,IO.FileStream]]::new([StringComparer]::Ordinal)
function Test-CheKakObsPackage {
    param([string]$Directory = $PSScriptRoot, [switch]$LegacyUri)
    if (-not [Environment]::Is64BitProcess) { throw 'Run this command in 64-bit PowerShell.' }
    $base = Get-Item -LiteralPath $Directory -Force
    if (-not $base.PSIsContainer -or ($base.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Use an ordinary application directory.'
    }

    # Derive paths from actual directory entries only. Never open a path supplied by the manifest.
    $files = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($Directory)
    while ($pending.Count) {
        $folder = $pending.Pop()
        foreach ($item in (Get-ChildItem -LiteralPath $folder -Force)) {
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Unexpected reparse point: $($item.FullName)"
            }
            if ($item.PSIsContainer) {
                $pending.Push($item.FullName)
            } else {
                $relative = $item.FullName.Substring($Directory.TrimEnd('\').Length + 1).Replace('\','/')
                $files.Add($relative, $item.FullName)
            }
        }
    }
    $required = @('SHA256SUMS','CheKakObs.exe','ckobs.exe','chekakobs-mcp.exe',
                  'LICENSE','licenses/dependencies.json','chekakobs-uri.ps1')
    if (-not $LegacyUri) { $required += @('windows-runtime.json','BUILD.txt','START.md','Cargo.lock') }
    foreach ($key in $required) {
        if (-not $files.ContainsKey($key)) { throw "Missing file: $key" }
    }
    foreach ($key in $required) {
        $locked.Add($key, [IO.File]::Open($files[$key], 'Open', 'Read', 'Read'))
    }
    $manifestPath = $files['SHA256SUMS']
    if (-not $LegacyUri) { $runtimePath = $files['windows-runtime.json'] }
    [void]$files.Remove('SHA256SUMS')
    $count = $files.Count
    $programHashes = @{}
    foreach ($line in [IO.File]::ReadLines($manifestPath, [Text.Encoding]::UTF8)) {
        if ($line -cnotmatch '^([0-9a-f]{64})  (.+)$') { throw 'Invalid SHA256SUMS record.' }
        $key = $Matches[2]
        $expected = $Matches[1]
        if (-not $files.ContainsKey($key)) { throw "Missing or duplicate file: $key" }
        $actual = if ($locked.ContainsKey($key)) {
            if ($key.EndsWith('.exe', [StringComparison]::OrdinalIgnoreCase)) {
                Assert-CheKakObsImage -Stream $locked[$key] -Name $key
            }
            (Get-FileHash -InputStream $locked[$key] -Algorithm SHA256).Hash
        } else {
            (Get-FileHash -LiteralPath $files[$key] -Algorithm SHA256).Hash
        }
        if ($actual -ne $expected) { throw "SHA-256 mismatch: $key" }
        if ($key.EndsWith('.exe', [StringComparison]::OrdinalIgnoreCase)) {
            $programHashes[$key] = $actual
        }
        [void]$files.Remove($key)
    }
    if ($files.Count) { throw "Unlisted files: $($files.Keys -join ', ')" }

    if ($LegacyUri) {
        if ($programHashes.Count -ne 3) { throw 'Unexpected legacy Windows program list.' }
        Write-Warning 'Legacy URI rollback: verified file hashes and Windows x64 images. This package has no Windows dependency report.'
        return
    }

    $runtime = Get-Content -LiteralPath $runtimePath -Encoding UTF8 -Raw | ConvertFrom-Json
    foreach ($binary in @('CheKakObs','ckobs','chekakobs-mcp')) {
        $record = $runtime.$binary
        $subsystem = if ($binary -eq 'CheKakObs') { 'gui' } else { 'console' }
        if ($programHashes.Count -ne 3 -or $record.sha256 -ne $programHashes["$binary.exe"] -or
            $record.subsystem -cne $subsystem -or -not $record.dependencies) {
            throw "Inconsistent windows-runtime.json for $binary"
        }
        $unresolved = @()
        $contracts = @()
        foreach ($lib in $record.dependencies) {
            if ($lib -cnotmatch '^[a-z0-9_.+-]+\.dll$') { throw "Invalid DLL name: $lib" }
            if ($lib -match '^(api|ext)-ms-') {
                $contracts += $lib
            } elseif (-not [IO.File]::Exists([IO.Path]::Combine([Environment]::SystemDirectory, $lib))) {
                $unresolved += $lib
            }
        }
        $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($locked["$binary.exe"].Name)
        [pscustomobject]@{
            Program = $binary
            ProductVersion = $info.ProductVersion
            OriginalFilename = $info.OriginalFilename
            Prerelease = $info.IsPreRelease
            VerifiedFilesInPackage = $count
            WindowsX64Image = $true
            Subsystem = $record.subsystem
            NotFoundInSystem32 = $unresolved
            ApiContractsSkipped = $contracts.Count
        }
    }
}

if ($Action -eq 'Doctor') {
    if ($StartMenu -or $Markdown -or $Documents) { throw 'Use Doctor without registration options.' }
    try {
        Test-CheKakObsPackage
    } finally {
        foreach ($stream in $locked.Values) { $stream.Dispose() }
    }
    return
}

# Serialize cooperating installers for this user's HKCU and Start menu,
# including PowerShell processes running in another desktop session.
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$gate = [Threading.Mutex]::new($false, "Global\CheKakObs-Registration-$sid")
$acquired = $false
try {
try {
    $acquired = $gate.WaitOne(0)
} catch [Threading.AbandonedMutexException] {
    # The previous process exited. Re-read all ownership markers below.
    $acquired = $true
}
if (-not $acquired) {
    throw 'Another CheKakObs registration operation is running. Wait for it to finish.'
}
$destination = $PSScriptRoot
$legacy = $false
if ($switchVersion) {
    $newDirectory = Get-Item -LiteralPath $PSScriptRoot -Force
    if ($newDirectory.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Use an ordinary directory for the new installation.'
    }
    if ($PreviousDirectory -notmatch '^[a-zA-Z]:[\\/]' -or $PSScriptRoot -notmatch '^[a-zA-Z]:[\\/]') {
        throw 'Upgrade and Rollback require absolute local paths to the previous and new application folders.'
    }
    $previous = Get-Item -LiteralPath $PreviousDirectory -Force
    if (-not $previous.PSIsContainer -or ($previous.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $previous.FullName.TrimEnd('\') -eq $PSScriptRoot.TrimEnd('\')) {
        throw 'Specify a different, ordinary previous application folder.'
    }
    $oldExe = Join-Path $previous.FullName 'CheKakObs.exe'
    if (-not (Test-Path -LiteralPath $oldExe -PathType Leaf)) { throw 'Previous CheKakObs.exe missing.' }
    # In both directions $exe is the destination and $oldExe is the source.
    # Older packages only supported the URI handler, without a DLL report.
    $destination = $newDirectory.FullName
    if ($Action -eq 'Rollback') {
        $destination = $previous.FullName
        $exe, $oldExe = $oldExe, $exe
        if (-not (Test-Path -LiteralPath (Join-Path $destination 'windows-runtime.json'))) {
            if ($StartMenu -or $Markdown -or $Documents) {
                throw 'Legacy rollback supports only the chekakobs:// handler.'
            }
            $legacy = $true
        }
    }
}

# Initial registration has the same preflight as an upgrade. Status and
# Unregister must remain usable when a package has been damaged or removed.
if ($Action -eq 'Register' -or $switchVersion) {
    $report = @(Test-CheKakObsPackage -Directory $destination -LegacyUri:$legacy)
    foreach ($record in $report) {
        if ($record.NotFoundInSystem32.Count) {
            throw "Check missing Windows dependencies for $($record.Program): $($record.NotFoundInSystem32 -join ', ')"
        }
    }
}

function Get-CheKakObsShortcutState {
    param([string]$File, [object]$Shell, [string]$Target = $exe)
    $working = [IO.Path]::GetDirectoryName($Target)
    $iconPattern = '^' + [regex]::Escape($Target) + ',\s*0$'
    if (-not (Test-Path -LiteralPath $File)) { return 'Absent' }
    $item = Get-Item -LiteralPath $File -Force
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        return 'Different'
    }
    $link = $Shell.CreateShortcut($File)
    try {
        if ($link.TargetPath -ne $Target -or $link.WorkingDirectory -ne $working -or
            $link.Description -cne $description -or $link.Arguments -or $link.Hotkey -or
            $link.WindowStyle -ne 1 -or $link.IconLocation -notmatch $iconPattern) {
            return 'Different'
        }
        return 'Registered'
    } finally {
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($link)
    }
}

if ($StartMenu) {
    $programs = [Environment]::GetFolderPath([Environment+SpecialFolder]::Programs)
    if (-not $programs) { throw 'The current user Programs folder is unavailable.' }
    $shortcut = Join-Path $programs 'CheKakObs.lnk'
    $description = 'CheKakObs (pro.kosenkov.chekakobs)'
    $shell = New-Object -ComObject WScript.Shell
    try {
        $state = Get-CheKakObsShortcutState -File $shortcut -Shell $shell
        if ($Action -eq 'Status') { return $state }
        if ($switchVersion) {
            if ($state -ne 'Different') { return $state }
            if ((Get-CheKakObsShortcutState -File $shortcut -Shell $shell -Target $oldExe) -ne 'Registered') {
                throw 'The Start menu shortcut does not belong to the source installation.'
            }
            $originalHash = (Get-FileHash -LiteralPath $shortcut -Algorithm SHA256).Hash
        } elseif ($state -eq 'Different') {
            throw 'A different or modified Start menu shortcut exists.'
        }
        if ($Action -eq 'Register' -or $switchVersion) {
            if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'CheKakObs.exe missing' }
            if ($state -eq 'Registered') { return $state }
            $operation = if ($switchVersion) { "Switch shortcut from $oldExe to $exe" } else { "Create shortcut to $exe" }
            if ($PSCmdlet.ShouldProcess($shortcut, $operation)) {
                # Save to a unique sibling first. Never edit a live shortcut in place.
                $temp = Join-Path $programs ("CheKakObs-{0}.lnk" -f [guid]::NewGuid().ToString('N'))
                try {
                    $link = $shell.CreateShortcut($temp)
                    try {
                        $link.TargetPath = $exe
                        $link.WorkingDirectory = [IO.Path]::GetDirectoryName($exe)
                        $link.Description = $description
                        $link.IconLocation = "$exe,0"
                        $link.WindowStyle = 1
                        $link.Save()
                    } finally {
                        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($link)
                    }
                    if ((Get-CheKakObsShortcutState -File $temp -Shell $shell) -ne 'Registered') {
                        throw 'Could not verify the generated Start menu shortcut.'
                    }
                    if ($switchVersion) {
                        $newHash = (Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash
                        if ((Get-CheKakObsShortcutState -File $shortcut -Shell $shell -Target $oldExe) -ne 'Registered' -or
                            (Get-FileHash -LiteralPath $shortcut -Algorithm SHA256).Hash -cne $originalHash) {
                            throw 'Shortcut changed. Check its status again.'
                        }
                        $backup = "$temp.bak"
                        try {
                            [IO.File]::Replace($temp, $shortcut, $backup)
                            if ((Get-FileHash -LiteralPath $backup -Algorithm SHA256).Hash -cne $originalHash -or
                                (Get-CheKakObsShortcutState -File $shortcut -Shell $shell) -ne 'Registered') {
                                if ((Get-FileHash -LiteralPath $shortcut -Algorithm SHA256).Hash -ceq $newHash) {
                                    [IO.File]::Replace($backup, $shortcut, [NullString]::Value)
                                }
                                throw 'Shortcut changed during replacement. Check its status again.'
                            }
                            Remove-Item -LiteralPath $backup -Confirm:$false
                        } catch {
                            if ([IO.File]::Exists($backup)) {
                                Write-Warning "Preserved previous shortcut at $backup"
                            }
                            throw
                        }
                    } else {
                        [IO.File]::Move($temp, $shortcut)
                    }
                } finally {
                    if (Test-Path -LiteralPath $temp -PathType Leaf) {
                        Remove-Item -LiteralPath $temp -Confirm:$false
                    }
                }
                Get-CheKakObsShortcutState -File $shortcut -Shell $shell
            }
        } elseif ($state -eq 'Absent') {
            return $state
        } elseif ($PSCmdlet.ShouldProcess($shortcut, "Remove shortcut to $exe")) {
            if ((Get-CheKakObsShortcutState -File $shortcut -Shell $shell) -ne 'Registered') {
                throw 'Shortcut changed. Check its status again.'
            }
            Remove-Item -LiteralPath $shortcut -Confirm:$false
            Get-CheKakObsShortcutState -File $shortcut -Shell $shell
        }
    } finally {
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell)
    }
    return
}

$command = '"{0}" --open-uri "%1"' -f $exe
$path = 'Software\Classes\chekakobs'
$registry = [Microsoft.Win32.Registry]::CurrentUser
$entries = [ordered]@{
    '' = @{ '' = 'URL:CheKakObs'; 'URL Protocol' = ''; 'CheKakObsOwner' = $exe }
    '\DefaultIcon' = @{ '' = ('"{0}",0' -f $exe) }
    '\shell' = @{}
    '\shell\open' = @{}
    '\shell\open\command' = @{ '' = $command }
}

# Optional Open With registration is independent from custom URL handling.
# Do not change the default editor or take ownership of the .md extension.
if ($Markdown -or $Documents) {
    $types = @{ '.md' = '' }
    if ($Documents) {
        $types['.canvas'] = ''
        $types['.base'] = ''
        $types['.pdf'] = ''
        foreach ($extension in @('.png', '.jpg', '.jpeg', '.bmp', '.gif', '.webp', '.svg',
                                  '.wav', '.mp3', '.flac', '.ogg', '.opus', '.m4a', '.webm', '.3gp',
                                  '.mp4', '.mov', '.mkv', '.ogv')) {
            $types[$extension] = ''
        }
    }
    $path = 'Software\Classes\Applications\CheKakObs.exe'
    $entries = [ordered]@{
        '' = @{ 'FriendlyAppName' = 'CheKakObs'; 'CheKakObsOwner' = $exe }
        '\SupportedTypes' = $types
        '\shell' = @{}
        '\shell\open' = @{}
        '\shell\open\command' = @{ '' = ('"{0}" --open-file "%1"' -f $exe) }
    }
}

function Get-CheKakObsUriState {
    param($Expected = $entries)
    foreach ($suffix in $Expected.Keys) {
        $key = $registry.OpenSubKey($path + $suffix)
        if ($null -eq $key) {
            if ($suffix -eq '') { return 'Absent' }
            return 'Different'
        }
        try {
            $values = $Expected[$suffix]
            if ($key.ValueCount -ne $values.Count) { return 'Different' }
            foreach ($name in $values.Keys) {
                if ($key.GetValueNames() -cnotcontains $name -or
                    $key.GetValueKind($name) -ne [Microsoft.Win32.RegistryValueKind]::String) {
                    return 'Different'
                }
                if ($key.GetValue($name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames) -cne $values[$name]) {
                    return 'Different'
                }
            }
            foreach ($child in $key.GetSubKeyNames()) {
                if (-not $Expected.Contains($suffix + '\' + $child)) { return 'Different' }
            }
        } finally {
            $key.Dispose()
        }
    }
    return 'Registered'
}

function Set-CheKakObsOwnedValue {
    param($Expected, $Step, [string]$NewValue)
    if ((Get-CheKakObsUriState -Expected $Expected) -ne 'Registered') {
        throw 'Registration changed. No further changes will be made.'
    }
    # Open only an existing key and compare again on the writable handle.
    $key = $registry.OpenSubKey($path + $Step.Suffix, $true)
    if ($null -eq $key) { throw 'Registration disappeared.' }
    try {
        $current = $key.GetValue($Step.Name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        if ($current -cne $Expected[$Step.Suffix][$Step.Name] -or
            $key.GetValueKind($Step.Name) -ne [Microsoft.Win32.RegistryValueKind]::String) {
            throw 'Registration value changed.'
        }
        $key.SetValue($Step.Name, $NewValue, [Microsoft.Win32.RegistryValueKind]::String)
        $Expected[$Step.Suffix][$Step.Name] = $NewValue
    } finally {
        $key.Dispose()
    }
}

function Remove-CheKakObsOwnedKeys {
    param($Expected)
    $suffixes = @($Expected.Keys)
    [array]::Reverse($suffixes)
    foreach ($suffix in $suffixes) {
        # Verify the remaining tree after each deletion, including all
        # values on the next key. Never recursively delete an unknown child.
        if ((Get-CheKakObsUriState -Expected $Expected) -ne 'Registered') {
            throw 'Registration changed. Remaining registry keys were left in place.'
        }
        $registry.DeleteSubKey($path + $suffix, $true)
        $Expected.Remove($suffix)
    }
}

$state = Get-CheKakObsUriState
if ($Action -eq 'Status') { return $state }
if ($switchVersion) {
    if ($state -ne 'Different') { return $state }
    # The owner is the commit marker. Only accept the old registration or a
    # prefix of this exact switch, including after an interrupted PowerShell.
    $steps = @(
        @{ Suffix = '\shell\open\command'; Name = '' }
        if (-not ($Markdown -or $Documents)) { @{ Suffix = '\DefaultIcon'; Name = '' } }
        @{ Suffix = ''; Name = 'CheKakObsOwner' }
    )
    # Unwind in reverse order. Every interrupted state remains a prefix
    # of the forward operation, so either direction can resume safely.
    if ($Action -eq 'Rollback') { [array]::Reverse($steps) }
    $before = [ordered]@{}
    foreach ($suffix in $entries.Keys) { $before[$suffix] = $entries[$suffix].Clone() }
    foreach ($step in $steps) {
        $step.NewValue = $entries[$step.Suffix][$step.Name]
        $step.OldValue = $step.NewValue.Replace($exe, $oldExe)
        $before[$step.Suffix][$step.Name] = $step.OldValue
    }
    $start = 0
    while ((Get-CheKakObsUriState -Expected $before) -ne 'Registered') {
        if ($start -ge $steps.Count - 1) {
            throw 'This registration does not match the source installation and the selected options.'
        }
        $step = $steps[$start]
        $before[$step.Suffix][$step.Name] = $step.NewValue
        $start++
    }
    if ($PSCmdlet.ShouldProcess("HKCU\$path", "Switch from $oldExe to $exe")) {
        $completed = $start
        try {
            while ($completed -lt $steps.Count) {
                $step = $steps[$completed]
                Set-CheKakObsOwnedValue -Expected $before -Step $step -NewValue $step.NewValue
                $completed++
            }
            if ((Get-CheKakObsUriState) -ne 'Registered') { throw 'Registration changed during the switch.' }
            return 'Registered'
        } catch {
            $failure = $_
            try {
                while ($completed -gt $start) {
                    $completed--
                    $step = $steps[$completed]
                    Set-CheKakObsOwnedValue -Expected $before -Step $step -NewValue $step.OldValue
                }
            } catch {
                Write-Warning "Rollback stopped. Inspect HKCU\$path before retrying. $_"
            }
            throw $failure
        }
    }
    return
}
if ($state -eq 'Different') {
    throw 'Another installation or modified registration owns this registration. No changes made.'
}
if ($Action -eq 'Register') {
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'CheKakObs.exe missing' }
    if ($state -eq 'Registered') { return $state }
    if ($PSCmdlet.ShouldProcess("HKCU\$path", "Register $exe")) {
        if ((Get-CheKakObsUriState) -ne 'Absent') { throw 'Registration appeared. Check Status.' }
        $created = [ordered]@{}
        try {
            foreach ($suffix in $entries.Keys) {
                if ($created.Count -and (Get-CheKakObsUriState -Expected $created) -ne 'Registered') {
                    throw 'Registration changed during creation.'
                }
                $key = $registry.CreateSubKey($path + $suffix)
                try {
                    if ($key.ValueCount -or $key.SubKeyCount) { throw 'Registration key already in use.' }
                    $created[$suffix] = @{}
                    foreach ($name in $entries[$suffix].Keys) {
                        if ($key.GetValueNames() -contains $name) { throw 'Registration value already in use.' }
                        $value = $entries[$suffix][$name]
                        $key.SetValue($name, $value, [Microsoft.Win32.RegistryValueKind]::String)
                        $created[$suffix][$name] = $value
                    }
                } finally {
                    $key.Dispose()
                }
            }
            if ((Get-CheKakObsUriState) -ne 'Registered') { throw 'Registration changed during creation.' }
            return 'Registered'
        } catch {
            $failure = $_
            try {
                Remove-CheKakObsOwnedKeys -Expected $created
            } catch {
                Write-Warning "Cleanup stopped. Inspect HKCU\$path before retrying. $_"
            }
            throw $failure
        }
    }
} elseif ($state -eq 'Registered' -and $PSCmdlet.ShouldProcess("HKCU\$path", "Unregister $exe")) {
    $remaining = [ordered]@{}
    foreach ($suffix in $entries.Keys) { $remaining[$suffix] = $entries[$suffix] }
    Remove-CheKakObsOwnedKeys -Expected $remaining
    Get-CheKakObsUriState
}

} finally {
    try {
        foreach ($stream in $locked.Values) { $stream.Dispose() }
    } finally {
        if ($acquired) { $gate.ReleaseMutex() }
        $gate.Dispose()
    }
}

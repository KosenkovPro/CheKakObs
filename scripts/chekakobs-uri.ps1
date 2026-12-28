# Run explicitly from an unpacked CheKakObs Windows distribution.
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)]
    [ValidateSet('Register', 'Unregister', 'Status')]
    [string]$Action
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'CheKakObs.exe'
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

function Get-CheKakObsUriState {
    foreach ($suffix in $entries.Keys) {
        $key = $registry.OpenSubKey($path + $suffix)
        if ($null -eq $key) {
            if ($suffix -eq '') { return 'Absent' }
            return 'Different'
        }
        try {
            $values = $entries[$suffix]
            if ($key.ValueCount -ne $values.Count) { return 'Different' }
            foreach ($name in $values.Keys) {
                if ($key.GetValue($name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames) -cne $values[$name]) {
                    return 'Different'
                }
            }
            foreach ($child in $key.GetSubKeyNames()) {
                if (-not $entries.Contains($suffix + '\' + $child)) { return 'Different' }
            }
        } finally {
            $key.Dispose()
        }
    }
    return 'Registered'
}

$state = Get-CheKakObsUriState
if ($Action -eq 'Status') { return $state }
if ($state -eq 'Different') {
    throw 'Another installation or modified registration owns this scheme. No changes made.'
}
if ($Action -eq 'Register') {
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'CheKakObs.exe missing' }
    if ($state -eq 'Registered') { return $state }
    if ($PSCmdlet.ShouldProcess("HKCU\$path", "Register $exe")) {
        foreach ($suffix in $entries.Keys) {
            $key = $registry.CreateSubKey($path + $suffix)
            try {
                foreach ($name in $entries[$suffix].Keys) {
                    $key.SetValue($name, $entries[$suffix][$name], [Microsoft.Win32.RegistryValueKind]::String)
                }
            } finally {
                $key.Dispose()
            }
        }
        Get-CheKakObsUriState
    }
} elseif ($state -eq 'Registered' -and $PSCmdlet.ShouldProcess("HKCU\$path", "Unregister $exe")) {
    $suffixes = @($entries.Keys)
    [array]::Reverse($suffixes)
    foreach ($suffix in $suffixes) {
        $registry.DeleteSubKey($path + $suffix, $false)
    }
    Get-CheKakObsUriState
}

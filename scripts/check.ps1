[CmdletBinding()]
param([ValidateRange(1, 100)][int]$NativeRuns = 1, [ValidateRange(1,240)][int]$SessionPairs=1,
      [ValidateRange(1,2000)][int]$EditCycles=1)

$ErrorActionPreference = 'Stop'
$windowsHost = $env:OS -eq 'Windows_NT'
$npm = if ($windowsHost) { 'npm.cmd' } else { 'npm' }
$exe = if ($windowsHost) { '.exe' } else { '' }
$expectedTarget = if ($windowsHost) {
    'x86_64-pc-windows-msvc'
} elseif ($IsLinux) {
    'x86_64-unknown-linux-gnu'
} elseif ($IsMacOS) {
    $translated = & /usr/sbin/sysctl -in sysctl.proc_translated
    if ($LASTEXITCODE -ne 0 -or $translated -eq '1') { throw 'Use native macOS without Rosetta' }
    switch (& /usr/bin/uname -m) {
        'arm64' { 'aarch64-apple-darwin' }
        'x86_64' { 'x86_64-apple-darwin' }
        default { throw 'Unknown macOS architecture' }
    }
} else { throw 'Unsupported native desktop platform' }
$nativeMarker = if ($windowsHost) { 'test smoke::native_editor ... ok' } else { "CheKakObs native-ui passed on $expectedTarget" }
if ((Test-Path Env:CK_HIT_BENCH) -or (Test-Path Env:CK_TREE_BENCH) -or (Test-Path Env:CK_INPUT_BENCH)) {
    throw 'Для полной проверки отключите режимы замеров CK_HIT_BENCH, CK_TREE_BENCH и CK_INPUT_BENCH.'
}
if(($SessionPairs -gt 1 -or $EditCycles -gt 1) -and (!$windowsHost -or $env:CK_SEARCH_BENCH -or $env:CK_TEST_BOARD_STAGE -or $env:CK_BENCH -or $env:CK_TABS)){throw 'Use Windows without other benchmark flags'}
$oldPairs=$env:CK_SESSION_PAIRS
$oldCycles=$env:CK_EDIT_CYCLES
$previousLocal = $env:LOCALAPPDATA
$previousDisplay = $env:CK_SECOND
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if ($SessionPairs -gt 1) {
        Get-Command python -CommandType Application -ErrorAction Stop | Out-Null
    }
    $logs = Join-Path $PWD ("target/checks/" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $logs | Out-Null
    Write-Host "Журналы $logs"
    $rust = & rustc -vV
    if ($LASTEXITCODE -ne 0 -or $rust -notcontains "host: $expectedTarget") {
        throw "Expected a native Rust toolchain for $expectedTarget"
    }
    $rust | Set-Content -LiteralPath (Join-Path $logs 'rustc.log') -Encoding utf8
    $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    $cpu = if ($expectedTarget.StartsWith('aarch64-')) { 'Arm64' } else { 'X64' }
    if ($arch -ne $cpu) { throw "Expected $cpu hardware for $expectedTarget, found $arch" }
    function Invoke-CheKakCheck([string]$Name, [string]$Program, [string[]]$Arguments) {
        $file = Join-Path $logs "$Name.log"
        Write-Host $Name
        & $Program @Arguments *> $file
        $code = $LASTEXITCODE
        if ($code -ne 0 -or (Select-String -LiteralPath $file -Quiet -Pattern 'panicked at|thread caused non-unwinding panic')) {
            Get-Content -LiteralPath $file -Tail 18
            throw "Ошибка $Name (код $code). Журнал $file"
        }
        if ($Name.StartsWith('native-') -and !(Select-String -LiteralPath $file -Quiet -SimpleMatch $nativeMarker)) {
            throw "Не подтверждено выполнение нативного теста. Журнал $file"
        }
        Select-String -LiteralPath $file -Pattern '^test result:' | ForEach-Object { Write-Host $_.Line }
    }

    Invoke-CheKakCheck 'npm-ci' $npm @('--prefix','prototypes/tauri-editor','ci')
    Invoke-CheKakCheck 'npm-build' $npm @('--prefix','prototypes/tauri-editor','run','build')
    Invoke-CheKakCheck 'format' 'cargo' @('fmt','--all','--check')
    # rustfmt does not traverse include! from the two desktop entry points.
    Invoke-CheKakCheck 'format-desktop' 'rustfmt' @('--edition','2024','--check','apps/desktop/src/main.rs')
    Invoke-CheKakCheck 'build' 'cargo' @('build','--locked','--release')
    $release = @("target/release/chekakobs-mcp$exe", "target/release/CheKakObs$exe", "target/release/ckobs$exe")
    $built = Get-FileHash -LiteralPath $release
    Invoke-CheKakCheck 'lint' 'cargo' @('clippy','--locked','--release','--workspace','--all-targets','--','-D','warnings')
    $env:CK_SECOND = '1'
    $env:LOCALAPPDATA = Join-Path $logs 'profile'
    New-Item -ItemType Directory -Path $env:LOCALAPPDATA | Out-Null
    $test = @('test','--locked','--release','-p')
    if ($windowsHost) {
        Invoke-CheKakCheck 'accesskit' 'cargo' ($test + @('accesskit_windows','--lib'))
    }
    Invoke-CheKakCheck 'vault' 'cargo' ($test + 'vault')
    Invoke-CheKakCheck 'mcp' 'cargo' ($test + 'chekakobs-mcp')
    Invoke-CheKakCheck 'desktop' 'cargo' ($test + 'chekakobs-desktop')
    # A package-only integration test can replace release EXEs with a different
    # Cargo feature set. Restore the joint build before testing its workers.
    Invoke-CheKakCheck 'restore-build' 'cargo' @('build','--locked','--release')
    for ($i = 1; $i -le $NativeRuns; $i++) {
        $env:CK_EDIT_CYCLES=if($i -eq 1){"$EditCycles"}else{"1"}
        $env:CK_SESSION_PAIRS=if($i -eq 1){"$SessionPairs"}else{"1"}
        $native = if ($windowsHost) {
            @('chekakobs-desktop','--','--ignored','--nocapture')
        } else {
            @('chekakobs-desktop','--test','native-ui','--','--run-native')
        }
        Invoke-CheKakCheck "native-$i" 'cargo' ($test + $native)
    }
    if ($SessionPairs -gt 1) {
        Invoke-CheKakCheck 'session' 'python' @('scripts/report-session.py', (Split-Path -Leaf $logs), '--pairs', "$SessionPairs")
        Get-Content -LiteralPath (Join-Path $logs 'session.log')
    }
    foreach ($binary in $built) {
        $hash = (Get-FileHash -LiteralPath $binary.Path).Hash
        if ($hash -ne $binary.Hash) { throw "Сборка изменилась во время проверки $($binary.Path)" }
        $hash
    }
} finally {
    $env:CK_EDIT_CYCLES=$oldCycles
    $env:CK_SESSION_PAIRS=$oldPairs
    $env:LOCALAPPDATA = $previousLocal
    $env:CK_SECOND = $previousDisplay
    Pop-Location
}

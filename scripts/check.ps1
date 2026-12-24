[CmdletBinding()]
param([ValidateRange(1, 100)][int]$NativeRuns = 1, [ValidateRange(1,240)][int]$SessionPairs=1,
      [ValidateRange(1,2000)][int]$EditCycles=1)

$ErrorActionPreference = 'Stop'
if ((Test-Path Env:CK_HIT_BENCH) -or (Test-Path Env:CK_TREE_BENCH) -or (Test-Path Env:CK_INPUT_BENCH)) {
    throw 'Для полной проверки отключите режимы замеров CK_HIT_BENCH, CK_TREE_BENCH и CK_INPUT_BENCH.'
}
if(($SessionPairs -gt 1 -or $EditCycles -gt 1) -and (!$IsWindows -or $env:CK_SEARCH_BENCH -or $env:CK_TEST_BOARD_STAGE -or $env:CK_BENCH -or $env:CK_TABS)){throw 'Use Windows without other benchmark flags'}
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
    function Invoke-CheKakCheck([string]$Name, [string]$Program, [string[]]$Arguments) {
        $file = Join-Path $logs "$Name.log"
        Write-Host $Name
        & $Program @Arguments *> $file
        $code = $LASTEXITCODE
        if ($code -ne 0 -or (Select-String -LiteralPath $file -Quiet -Pattern 'panicked at|thread caused non-unwinding panic')) {
            Get-Content -LiteralPath $file -Tail 18
            throw "Ошибка $Name (код $code). Журнал $file"
        }
        if ($Name.StartsWith('native-') -and !(Select-String -LiteralPath $file -Quiet -SimpleMatch 'test smoke::native_editor ... ok')) {
            throw "Не подтверждено выполнение нативного теста. Журнал $file"
        }
        Select-String -LiteralPath $file -Pattern '^test result:' | ForEach-Object { Write-Host $_.Line }
    }

    Invoke-CheKakCheck 'npm-ci' 'npm.cmd' @('--prefix','prototypes/tauri-editor','ci')
    Invoke-CheKakCheck 'npm-build' 'npm.cmd' @('--prefix','prototypes/tauri-editor','run','build')
    Invoke-CheKakCheck 'format' 'cargo' @('fmt','--all','--check')
    Invoke-CheKakCheck 'build' 'cargo' @('build','--locked','--release')
    $release = @('target/release/chekakobs-mcp.exe', 'target/release/CheKakObs.exe', 'target/release/ckobs.exe')
    $built = Get-FileHash -LiteralPath $release
    Invoke-CheKakCheck 'lint' 'cargo' @('clippy','--locked','--release','--workspace','--all-targets','--','-D','warnings')
    $env:CK_SECOND = '1'
    $env:LOCALAPPDATA = Join-Path $logs 'profile'
    New-Item -ItemType Directory -Path $env:LOCALAPPDATA | Out-Null
    $test = @('test','--locked','--release','-p')
    if ($IsWindows) {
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
        Invoke-CheKakCheck "native-$i" 'cargo' ($test + @('chekakobs-desktop','--','--ignored','--nocapture'))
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

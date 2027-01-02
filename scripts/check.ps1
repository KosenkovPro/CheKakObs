[CmdletBinding()]
param([ValidateRange(1, 100)][int]$NativeRuns = 1, [ValidateRange(1,240)][int]$SessionPairs=1,
      [ValidateRange(1,2000)][int]$EditCycles=1, [switch]$P1Copies,
      [ValidatePattern('^[a-fA-F0-9]{40}$')][string]$WindowsSigner,
      [ValidatePattern('^[A-Z0-9]{10}$')][string]$NotarizedTeam,
      [switch]$LocalWindows,
      [ValidatePattern('^[a-fA-F0-9]{64}$')][string]$LocalArchiveSha256,
      [ValidateNotNullOrEmpty()][string]$Archive, [ValidateNotNullOrEmpty()][string]$Candidate)

$ErrorActionPreference = 'Stop'
if ([bool]$Archive -ne [bool]$Candidate) { throw 'Supply both -Archive and -Candidate' }
if (($WindowsSigner -or $NotarizedTeam) -and !$Archive) { throw 'Publisher checks require a packaged candidate' }
if ($Archive) {
    $Archive = (Resolve-Path -LiteralPath $Archive).ProviderPath
    $Candidate = (Resolve-Path -LiteralPath $Candidate).ProviderPath
    if ($env:CK_SEARCH_BENCH -or $env:CK_TEST_BOARD_STAGE -or $env:CK_BENCH -or $env:CK_TABS) {
        throw 'Disable benchmark overrides for candidate regression'
    }
}
$windowsHost = $env:OS -eq 'Windows_NT'
if ([bool]$LocalWindows -ne [bool]$LocalArchiveSha256) {
    throw 'Supply both -LocalWindows and -LocalArchiveSha256 from the packaging output'
}
if ($LocalWindows -and (!$windowsHost -or !$Archive)) {
    throw 'LocalWindows requires Windows x64, -Archive and -Candidate'
}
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
if(($SessionPairs -gt 1 -or $EditCycles -gt 1) -and ($env:CK_SEARCH_BENCH -or $env:CK_TEST_BOARD_STAGE -or $env:CK_BENCH -or $env:CK_TABS)){throw 'Disable unrelated benchmark overrides'}
$oldP1Run=$env:CK_P1_RUN
$previousTemp = $env:TMPDIR
$sessionPython=if ($windowsHost) { 'python' } else { 'python3' }
$oldPairs=$env:CK_SESSION_PAIRS
$oldCycles=$env:CK_EDIT_CYCLES
$previousLocal = $env:LOCALAPPDATA
$previousDisplay = $env:CK_SECOND
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if ($IsMacOS) {
        # The default /var/folders path crosses a symlink. Use its physical
        # directory for isolated vaults without relaxing the vault path checks.
        $tempRoot = & python3 -c 'import os,tempfile; print(os.path.realpath(tempfile.gettempdir(), strict=True))'
        if ($LASTEXITCODE -ne 0 -or !$tempRoot -or !(Test-Path -LiteralPath $tempRoot -PathType Container)) {
            throw 'Cannot resolve the native temporary directory'
        }
        $env:TMPDIR = $tempRoot
    }
    if ($SessionPairs -gt 1) {
        Get-Command $sessionPython -CommandType Application -ErrorAction Stop | Out-Null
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
        $timer = [System.Diagnostics.Stopwatch]::StartNew()
        & $Program @Arguments *> $file
        $code = $LASTEXITCODE
        $timer.Stop()
        $elapsed = $timer.ElapsedMilliseconds
        Write-Host "$Name · $elapsed ms"
        "$Name`t$elapsed" | Add-Content -LiteralPath (Join-Path $logs 'timings-ms.tsv') -Encoding utf8
        if ($code -ne 0 -or (Select-String -LiteralPath $file -Quiet -Pattern 'panicked at|thread caused non-unwinding panic')) {
            Get-Content -LiteralPath $file -Tail 18
            throw "Ошибка $Name (код $code). Журнал $file"
        }
        if ($Name.StartsWith('native-') -and !(Select-String -LiteralPath $file -Quiet -SimpleMatch $nativeMarker)) {
            throw "Не подтверждено выполнение нативного теста. Журнал $file"
        }
        Select-String -LiteralPath $file -Pattern '^test result:' | ForEach-Object { Write-Host $_.Line }
    }

    if ($Archive) {
        function Assert-CheKakReleaseSources {
            $changes = & git status --porcelain --untracked-files=normal -- Cargo.toml Cargo.lock apps crates vendor prototypes scripts examples/extensions
            if ($LASTEXITCODE -ne 0 -or $changes) { throw 'Use a clean release checkout for candidate regression' }
        }
        if (!$LocalWindows) { Assert-CheKakReleaseSources }
        $python = if ($windowsHost) { 'python' } else { 'python3' }
        $receiptName = if ($LocalWindows) { 'local-windows.json' } else { 'candidate.json' }
        $receipt = Join-Path $logs $receiptName
        $candidateArgs = @('-B','scripts/check-candidate.py','--target',$expectedTarget,
            '--archive',$Archive,'--installed',$Candidate,'--report',$receipt)
        if ($LocalWindows) { $candidateArgs += @('--local-windows', $LocalArchiveSha256) }
        if ($WindowsSigner) { $candidateArgs += @('--windows-signer', $WindowsSigner) }
        if ($NotarizedTeam) { $candidateArgs += @('--notarized-team', $NotarizedTeam) }
        Invoke-CheKakCheck 'candidate' $python $candidateArgs
        $package = Get-Content -LiteralPath $receipt -Raw | ConvertFrom-Json
    }
    Invoke-CheKakCheck 'npm-ci' $npm @('--prefix','prototypes/tauri-editor','ci')
    Invoke-CheKakCheck 'npm-build' $npm @('--prefix','prototypes/tauri-editor','run','build')
    Invoke-CheKakCheck 'format' 'cargo' @('fmt','--all','--check')
    # rustfmt does not traverse include! from the two desktop entry points.
    Invoke-CheKakCheck 'format-desktop' 'rustfmt' @('--edition','2024','--check','apps/desktop/src/main.rs')
    $cargoPaths = @()
    $releaseDir = 'target/release'
    # Match the native packaging flags on the same host. For a downloaded
    # candidate keep a warm default target when no packager cache exists.
    $cache = Join-Path $PWD 'target/candidate-build'
    if ($env:CK_CANDIDATE_BUILD_DIR) {
        $cache = $env:CK_CANDIDATE_BUILD_DIR
        if (![IO.Path]::IsPathFullyQualified($cache)) {
            throw 'CK_CANDIDATE_BUILD_DIR must be an absolute path'
        }
    }
    $packagedDeps = Join-Path $cache "$expectedTarget/release/deps"
    if ($env:CK_CANDIDATE_BUILD_DIR -or $LocalWindows -or ($Archive -and (Test-Path -LiteralPath $packagedDeps -PathType Container))) {
        Write-Host "Cargo target directory: $cache ($expectedTarget)"
        $cargoPaths = @('--target', $expectedTarget, '--target-dir', $cache)
        $releaseDir = Join-Path $cache "$expectedTarget/release"
    }
    $jointBuild = @('build','--locked','--release') + $cargoPaths
    Invoke-CheKakCheck 'build' 'cargo' $jointBuild
    $release = @("$releaseDir/chekakobs-mcp$exe", "$releaseDir/CheKakObs$exe", "$releaseDir/ckobs$exe")
    $built = Get-FileHash -LiteralPath $release
    $lint = @('clippy','--locked','--release','--workspace','--all-targets') + $cargoPaths + @('--','-D','warnings')
    Invoke-CheKakCheck 'lint' 'cargo' $lint
    $env:CK_SECOND = '1'
    $env:LOCALAPPDATA = Join-Path $logs 'profile'
    New-Item -ItemType Directory -Path $env:LOCALAPPDATA | Out-Null
    $test = @('test','--locked','--release') + $cargoPaths + @('-p')
    if ($windowsHost) {
        Invoke-CheKakCheck 'accesskit' 'cargo' ($test + @('accesskit_windows','--lib'))
    }
    Invoke-CheKakCheck 'vault' 'cargo' ($test + 'vault')
    Invoke-CheKakCheck 'mcp' 'cargo' ($test + 'chekakobs-mcp')
    Invoke-CheKakCheck 'desktop' 'cargo' ($test + 'chekakobs-desktop')
    # A package-only integration test can replace release EXEs with a different
    # Cargo feature set. Restore the joint build before testing its workers.
    Invoke-CheKakCheck 'restore-build' 'cargo' $jointBuild
    for ($i = 1; $i -le $NativeRuns; $i++) {
        $env:CK_P1_RUN=if ($i -eq 1 -and $P1Copies) { [guid]::NewGuid().ToString('N') } else { $null }
        if ($env:CK_P1_RUN) { Write-Host "P1 copies $env:CK_P1_RUN" }
        $env:CK_EDIT_CYCLES=if($i -eq 1){"$EditCycles"}else{"1"}
        $env:CK_SESSION_PAIRS=if($i -eq 1){"$SessionPairs"}else{"1"}
        $native = if ($windowsHost) {
            @('chekakobs-desktop','--','--ignored','--nocapture')
        } else {
            @('chekakobs-desktop','--test','native-ui','--','--run-native')
        }
        Invoke-CheKakCheck "native-$i" 'cargo' ($test + $native)
        if (!$windowsHost -and $i -eq 1) {
            Invoke-CheKakCheck 'heading' 'cargo' ($test + @('chekakobs-desktop','--test','native-ui','--','--p0-heading'))
            if (!(Select-String -LiteralPath (Join-Path $logs 'heading.log') -Quiet -SimpleMatch "CheKakObs P0 S01 passed on $expectedTarget")) {
                throw 'Missing heading replay result'
            }
        }
        if ($env:CK_P1_RUN) {
            Invoke-CheKakCheck 'p1-before' 'pwsh' @('-NoProfile','-File','scripts/c09.ps1','-P1Run',$env:CK_P1_RUN)
        }
    }
    if ($SessionPairs -gt 1) {
        Invoke-CheKakCheck 'session' $sessionPython @('scripts/report-session.py', (Split-Path -Leaf $logs), '--pairs', "$SessionPairs")
        Get-Content -LiteralPath (Join-Path $logs 'session.log')
    }
    foreach ($binary in $built) {
        $hash = (Get-FileHash -LiteralPath $binary.Path).Hash
        if ($hash -ne $binary.Hash) { throw "Сборка изменилась во время проверки $($binary.Path)" }
        $hash
    }
    if ($Archive) {
        if ($LocalWindows) {
            $source = & $python -B scripts/local_windows.py
            if ($LASTEXITCODE -ne 0 -or $source -cnotmatch '^[a-f0-9]{64}$' -or
                $source -cne $package.localSourceSha256 -or $null -ne $package.commit) {
                throw 'Local Windows source changed during regression'
            }
        } else {
            Assert-CheKakReleaseSources
            $head = & git rev-parse HEAD
            if ($LASTEXITCODE -ne 0 -or $head -ne $package.commit) {
                throw 'Release commit changed during regression'
            }
        }
        if ((Get-FileHash -LiteralPath $Archive).Hash -ne $package.archiveSha256) {
            throw 'Archive changed during regression'
        }
        $digests = [ordered]@{}
        foreach ($file in (Get-ChildItem -LiteralPath $logs -Filter '*.log' -File)) {
            $digests[$file.Name] = (Get-FileHash -LiteralPath $file.FullName).Hash
        }
        $resultName = if ($LocalWindows) { 'local-windows-regression.json' } else { 'native-regression.json' }
        $local = [ordered]@{}
        foreach ($binary in $built) { $local[(Split-Path -Leaf $binary.Path)] = $binary.Hash }
        [ordered]@{
            package = $package
            candidateReportSha256 = (Get-FileHash -LiteralPath $receipt).Hash
            localBuild = $local
            nativeMarker = $nativeMarker
            nativeRuns = $NativeRuns
            logs = $digests
        } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $logs $resultName) -Encoding utf8
    }
} finally {
    if ($IsMacOS) { $env:TMPDIR = $previousTemp }
    $env:CK_P1_RUN=$oldP1Run
    $env:CK_EDIT_CYCLES=$oldCycles
    $env:CK_SESSION_PAIRS=$oldPairs
    $env:LOCALAPPDATA = $previousLocal
    $env:CK_SECOND = $previousDisplay
    Pop-Location
}

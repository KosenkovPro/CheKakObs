#Requires -Version 7.0
# Local measurement only. Never installs into the user's application directories.
[CmdletBinding(DefaultParameterSetName='Build')]
param(
    [Parameter(ParameterSetName='Build')][switch]$BuildOnly,
    [Parameter(ParameterSetName='Verify',Mandatory)][ValidatePattern('^[0-9a-f]{32}$')][string]$Verify
)
$ErrorActionPreference='Stop'
if (!$IsWindows) { throw 'Windows required' }
$id=if ($Verify) { $Verify } else { [guid]::NewGuid().ToString('N') }
$root=Split-Path -Parent $PSScriptRoot
$run=Join-Path $root "target/checks/clean-$id"
$build=Join-Path $run 'out'
$install=Join-Path $run 'Приложение CheKakObs'
$manifest=Join-Path $run 'files.csv'
$files=@('CheKakObs.exe','ckobs.exe','chekakobs-mcp.exe','LICENSE')
function Confirm-LocalInstall {
    $items=@(Get-ChildItem -Force -LiteralPath $install)
    $hashes=@(Import-Csv -LiteralPath $manifest)
    if ($items.Count -ne $files.Count -or $hashes.Count -ne $files.Count) { throw 'Unexpected installation contents' }
    foreach ($name in $files) {
        $item=Get-Item -LiteralPath (Join-Path $install $name)
        $expected=@($hashes | Where-Object name -CEQ $name)
        if ($expected.Count -ne 1 -or $item.LinkType -or $item.PSIsContainer -or
            $item.Length -ne $expected[0].bytes -or (Get-FileHash -LiteralPath $item.FullName).Hash -ne $expected[0].sha256) {
            throw "Unexpected installation file $name"
        }
    }
}
Write-Host "Журналы $run"
Push-Location $root
try {
    if (!$Verify) {
        New-Item -ItemType Directory -Path $run | Out-Null
        if ($env:CARGO_BUILD_BUILD_DIR -or $env:RUSTC_WRAPPER -or $env:RUSTC_WORKSPACE_WRAPPER) {
            throw 'Disable external build directories and compiler wrappers for clean build'
        }
        rustc -Vv > "$run/toolchain.txt"
        cargo -V >> "$run/toolchain.txt"
        $lock=(Get-FileHash -LiteralPath Cargo.lock).Hash
        $watch=[Diagnostics.Stopwatch]::StartNew()
        cargo build --frozen --release --target-dir $build -p chekakobs-desktop -p chekakobs-mcp *> "$run/build.log"
        $code=$LASTEXITCODE
        $watch.Stop()
        if ($code -or $lock -ne (Get-FileHash -LiteralPath Cargo.lock).Hash) {
            Get-Content "$run/build.log" -Tail 10
            throw "Clean build failed $code"
        }
        $elapsed=$watch.Elapsed.TotalSeconds
        $watch.Restart()
        New-Item -ItemType Directory -Path $install | Out-Null
        $rows=foreach ($name in $files) {
            $source=if ($name -eq 'LICENSE') { Join-Path $root $name } else { Join-Path $build "release/$name" }
            Copy-Item -LiteralPath $source -Destination $install
            [pscustomobject]@{ name=$name;bytes=(Get-Item -LiteralPath $source).Length;sha256=(Get-FileHash -LiteralPath $source).Hash }
        }
        $rows | Export-Csv -LiteralPath $manifest
        Confirm-LocalInstall
        $watch.Stop()
        [pscustomobject]@{
            build_s=$elapsed;copy_and_check_ms=$watch.Elapsed.TotalMilliseconds
            bytes=($rows | Measure-Object bytes -Sum).Sum;lock_sha256=$lock
        } | Export-Csv -LiteralPath "$run/measure.csv"
        Get-Content "$run/measure.csv"
        if ($BuildOnly) { return }
    }
    Confirm-LocalInstall
    $folder = Join-Path $run 'Папка для MCP'
    if (!(Test-Path -LiteralPath $folder)) {
        New-Item -ItemType Directory -Path $folder | Out-Null
    }
    $config = & (Join-Path $install 'ckobs.exe') --vault $folder mcp:config
    if ($LASTEXITCODE) { throw 'CLI configuration failed' }
    $server = ($config -join [Environment]::NewLine | ConvertFrom-Json).mcpServers.chekakobs
    if ($server.command -cne (Join-Path $install 'chekakobs-mcp.exe') -or
        $server.args.Count -ne 2 -or $server.args[0] -cne '--vault' -or
        $server.args[1] -cne $folder) { throw 'Unexpected MCP configuration' }
    node scripts/check-mcp.mjs --local-install $id
    if ($LASTEXITCODE) { throw 'MCP check failed' }
    ./scripts/bench-startup.ps1 -LocalInstall $id
    ./scripts/bench-startup.ps1 -LocalInstall $id -Frame
    Confirm-LocalInstall
} finally {
    Pop-Location
}

param(
    [Parameter(Mandatory=$true)][string]$CargoCmd,
    [switch]$PullLock
)
$ErrorActionPreference = "Stop"
$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$tmpTar = Join-Path $env:TEMP "ykztir_sync_$([Guid]::NewGuid().ToString('N')).tar.gz"
Push-Location $root
try {
    & tar -czf $tmpTar Cargo.toml Cargo.lock crates init.sh CONSTRAINTS.md knowledge
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $cargoEnvLines = ""
    if ($CargoCmd -notmatch '(^|\s)--release(\s|$)' -and $CargoCmd -notmatch '(^|\s|;)RUSTFLAGS=') {
        $cargoEnvLines = @"
export CARGO_INCREMENTAL="`${CARGO_INCREMENTAL:-0}"
export RUSTFLAGS="`${RUSTFLAGS:--C debuginfo=0}"
"@
    }
    $remote = @"
set -eo pipefail
cd ~/ykztir-ncx-ai
rm -rf crates Cargo.toml
tar -xzf -
sed -i 's/\r$//' init.sh 2>/dev/null || true
[ -f "`$HOME/.cargo/env" ] && source "`$HOME/.cargo/env"
export PATH="`$HOME/.local/bin:`$PATH"
$cargoEnvLines
$CargoCmd
"@ -replace "`r`n", "`n"
    $b64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($remote))
    cmd /c "ssh -o BatchMode=yes -o ConnectTimeout=20 lightvela-vm `"echo $b64 | base64 -d > /tmp/_cargo.sh && bash /tmp/_cargo.sh`" < `"$tmpTar`""
    $rc = $LASTEXITCODE
    if ($PullLock -and $rc -eq 0) {
        $lockBytes = ssh -o BatchMode=yes lightvela-vm "base64 -w0 ~/ykztir-ncx-ai/Cargo.lock"
        if ($LASTEXITCODE -eq 0 -and $lockBytes) {
            [IO.File]::WriteAllBytes((Join-Path $root "Cargo.lock"), [Convert]::FromBase64String($lockBytes.Trim()))
            Write-Host "[OK] Pulled UTF-8 Cargo.lock"
        }
    }
    exit $rc
} finally {
    Pop-Location
    Remove-Item -Force -ErrorAction SilentlyContinue $tmpTar
}

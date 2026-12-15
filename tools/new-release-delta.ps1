# Run after signing or otherwise finalizing the Windows binary. Include the
# generated delta and the updated checksum file with the same GitHub release.
param([Parameter(Mandatory=$true)][string]$ReleaseDirectory)
$ErrorActionPreference = 'Stop'
$directory = (Resolve-Path -LiteralPath $ReleaseDirectory).Path
$exe = Join-Path $directory 'codex-rs-windows-x64.exe'
$manifest = Join-Path $directory 'SHA256SUMS.txt'
$previous = $env:CODEX_RS_RELEASE_EXE
$env:CODEX_RS_RELEASE_EXE = (Resolve-Path -LiteralPath $exe).Path
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $output = cargo test --release --locked -p codex-rs build_release_delta -- --ignored --nocapture
    if ($LASTEXITCODE -ne 0) { throw 'Could not verify the release delta.' }
    $line = @($output | Select-String '^\d+ -> \d+ \((codex-rs-windows-x64-[a-f0-9]{24}-\d+\.delta)\)$')
    if ($line.Count -ne 1) { throw 'Missing verified delta.' }
    $delta = Join-Path $directory $line[0].Matches[0].Groups[1].Value
    $hashes = @()
    if (Test-Path -LiteralPath $manifest) {
        $hashes = @(Get-Content -LiteralPath $manifest -Encoding utf8 | Where-Object {
            $_ -and $_ -notmatch '  codex-rs-windows-x64(\.exe|-[a-f0-9]{24}-\d+\.delta)$'
        })
    }
    foreach ($file in @($exe,$delta)) {
        $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
        $hashes += "$hash  $([IO.Path]::GetFileName($file))"
    }
    [IO.File]::WriteAllLines($manifest, [string[]]$hashes, [Text.UTF8Encoding]::new($false))
    Write-Output $line[0].Line
} finally {
    Pop-Location
    $env:CODEX_RS_RELEASE_EXE = $previous
}

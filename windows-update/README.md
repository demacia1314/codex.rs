# Windows updates

The desktop client and the one-time offline upgrader use the same CRD1 decoder, Windows file identity checks and installation receipts. The normal updater selects a delta by runtime fingerprint. If a matching delta is missing or unusable, the desktop client can fetch the complete build. The current package includes a portable upgrader for clients that predate that selection logic.

## Use the offline upgrader

1. Finish running tasks and exit codex.rs. Keep the old executable in its current folder.
2. Run `codex-rs-windows-x64-upgrade.exe`. Select the existing program and review the proposed upgrade. Cancel to leave the files unchanged.
3. Start the application at its existing path. When the new Core is ready, the app can reclaim the validated backup. Locked files are retried. Settings and conversation history stay in the existing profile.

The portable helper uses no network connection. It accepts an exact, unmodified base build listed in its package. Keep the full release available for a first installation or an unrecognized base. The application cleans up its own temporary downloads. You may remove a helper you downloaded separately once the upgrade is complete.

## Generate a package

Use a Windows x64 build machine with the dependencies described in [the guide](../GUIDE.md). Prepare the target folder with its full executable, verified CRD1 delta and SHA256SUMS.txt. Use only trusted release folders with their original checksums. Folder names use the form `codex.rs-vX.Y.Z` or `codex.rs-vX.Y.Z-published`.

```powershell
$release = '../codex.rs-v0.9.1'
$bases = @('../codex.rs-v0.8.11-published', '../codex.rs-v0.9.0')
& ./tools/new-release-delta.ps1 -ReleaseDirectory $release
if (-not $?) { throw 'Delta creation failed' }
python tools/package-windows-upgrade.py $release @bases --output target/upgrade-data
if ($LASTEXITCODE) { throw 'Packaging failed' }

$previous = $env:CODEX_RS_UPGRADE_DATA
try {
    $env:CODEX_RS_UPGRADE_DATA = (Resolve-Path -LiteralPath target/upgrade-data).Path
    cargo test --release --locked -p codex-update --features offline
    if ($LASTEXITCODE) { throw 'Tests failed' }
    cargo rustc --release --locked -p codex-update --features offline --bin codex-rs-upgrade -- -C target-feature=+crt-static
    if ($LASTEXITCODE) { throw 'Build failed' }
    $helper = (Resolve-Path -LiteralPath target/release/codex-rs-upgrade.exe).Path
    foreach ($folder in $bases) {
        $source = (Resolve-Path -LiteralPath "$folder/codex-rs-windows-x64.exe").Path
        $run = Start-Process -FilePath $helper -ArgumentList @('--verify', ('"' + $source + '"')) -Wait -PassThru -WindowStyle Hidden
        if ($run.ExitCode) { throw "Verification failed for $folder" }
    }
    Copy-Item -LiteralPath $helper -Destination "$release/codex-rs-windows-x64-upgrade.exe"
} finally {
    $env:CODEX_RS_UPGRADE_DATA = $previous
}
```

The example assumes the default Cargo target folder. Set the two paths accordingly when using CARGO_TARGET_DIR. Add the helper to the final SHA256SUMS.txt after copying. The offline feature can compile without package data for workspace linting. An empty build rejects upgrades and fails verification. Always run the packaged executable's `--verify` against every supported base. This command reconstructs the target into a hash sink and checks the expected length and SHA-256 without writing to the installation. Installation always requires the interactive picker and confirmation.

## Failure cases

The offline helper checks the source size, hash and identity, reconstructs into the installation directory, then reads the staged bytes back for verification. It refuses an in-use image, a linked file, a corrupt package or an existing backup of the same version. Renames cannot replace an unexpected file. A failed swap attempts to restore the original. If the application cannot save its cleanup receipt, the backup stays on disk for manual inspection. Checksums are meaningful only when obtained from a trusted publisher.

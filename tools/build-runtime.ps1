param([string]$Cache = (Join-Path $PSScriptRoot '../target/engine-build'))
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$cacheRoot = (New-Item -ItemType Directory -Force -Path $Cache).FullName
$out = (New-Item -ItemType Directory -Force -Path (Join-Path $root 'target/runtime')).FullName
function Get-PinnedTree([string]$Name, [string]$Url, [string]$Ref, [string]$Commit) {
    $directory = Join-Path $cacheRoot $Name
    if (!(Test-Path -LiteralPath $directory)) {
        git -c core.longpaths=true init -q $directory
        if ($LASTEXITCODE) { throw "Cannot create $Name" }
        git -C $directory fetch --depth 1 $Url $Ref
        if ($LASTEXITCODE) { throw "Cannot fetch $Name" }
        git -C $directory -c core.longpaths=true checkout -q --detach FETCH_HEAD
        if ($LASTEXITCODE) { throw "Cannot check out $Name" }
    }
    if ((git -C $directory rev-parse HEAD) -ne $Commit) { throw "Unexpected revision of $Name" }
    git -C $directory diff --quiet HEAD -- . ':(exclude)codex-rs/Cargo.lock'
    if ($LASTEXITCODE) { throw "Modified source in $directory" }
}
function Get-CheckedAsset([string]$Url, [string]$Hash) {
    $file = Join-Path $cacheRoot ($Url.Split('/')[-1])
    if (!(Test-Path -LiteralPath $file) -or (Get-FileHash -LiteralPath $file).Hash -ne $Hash) {
        curl.exe --retry 3 -fsSL $Url -o $file
        if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $file).Hash -ne $Hash) { throw "Failed checksum for $file" }
    }
    return $file
}
Get-PinnedTree core-0.177.4 https://github.com/openai/codex.git refs/tags/rust-v0.177.4 50c90d2e9294930c2a5ee77eb106498f1e2a096e
Get-PinnedTree v8 https://github.com/openai-oss-forks/rusty_v8.git 90a65f887a0c0f048f3784afbcb320b373c8a2e0 90a65f887a0c0f048f3784afbcb320b373c8a2e0
$base = 'https://github.com/openai/codex/releases/download/rusty-v8-v152.2.0'
$env:RUSTY_V8_ARCHIVE = Get-CheckedAsset "$base/rusty_v8_ptrcomp_sandbox_release_x86_64-pc-windows-msvc.lib.gz" cd829415695b30ad61b306b23a381e11276f14bb0b46815ac5ed8b96711d002d
$env:RUSTY_V8_SRC_BINDING_PATH = Get-CheckedAsset "$base/src_binding_ptrcomp_sandbox_release_x86_64-pc-windows-msvc.rs" 572ed16ff09bb7944f4b35c659ff62dcd3faf43a0351e3f94f011e01b2f92a62
$ripgrep = Get-CheckedAsset 'https://github.com/BurntSushi/ripgrep/releases/download/16.0.0/ripgrep-16.0.0-x86_64-pc-windows-msvc.zip' f418ae83e63046a94a7b5f3a44bf3a169f66e689164856ecee02547131c73931
Expand-Archive -LiteralPath $ripgrep -DestinationPath (Join-Path $cacheRoot 'rg') -Force
$rgRoot = Join-Path $cacheRoot 'rg/ripgrep-16.0.0-x86_64-pc-windows-msvc'
Copy-Item -LiteralPath (Join-Path $rgRoot 'rg.exe') -Destination $out -Force
Copy-Item -LiteralPath (Join-Path $rgRoot 'LICENSE-MIT') -Destination (Join-Path $out 'LICENSE-ripgrep') -Force
Copy-Item -LiteralPath (Join-Path $cacheRoot 'core-0.177.4/LICENSE') -Destination (Join-Path $out 'LICENSE-Codex') -Force
Copy-Item -LiteralPath (Join-Path $cacheRoot 'core-0.177.4/NOTICE') -Destination (Join-Path $out 'NOTICE-Codex') -Force
Copy-Item -LiteralPath (Join-Path $cacheRoot 'v8/LICENSE') -Destination (Join-Path $out 'LICENSE-rusty-v8') -Force
$env:CARGO_NET_GIT_FETCH_WITH_CLI = 'true'
$env:CARGO_PROFILE_RELEASE_LTO = 'false'
$env:CARGO_PROFILE_RELEASE_DEBUG = '0'
$env:CARGO_PROFILE_RELEASE_OPT_LEVEL = '2'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '16'
$env:CARGO_PROFILE_RELEASE_STRIP = 'symbols'
if (!$env:RUSTUP_TOOLCHAIN) { $env:RUSTUP_TOOLCHAIN = (rustup show active-toolchain).Split(' ')[0] }
Push-Location (Join-Path $cacheRoot 'core-0.177.4/codex-rs')
try {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'engine.rs') -Destination 'app-server/src/bin/codex-rs-engine.rs' -Force
    $env:CARGO_TARGET_DIR = Join-Path $PWD.Path 'target'
    $config = Join-Path $cacheRoot 'runtime-cargo.toml'
    $bindingPath = $cacheRoot.Replace('\','/').Replace('"','\"')
    [System.IO.File]::WriteAllText($config, "[patch.crates-io]`nv8 = { path = `"$bindingPath/v8`" }`n")
    cargo build --config $config --release -j 10 -p codex-app-server --bin codex-rs-engine -p codex-windows-sandbox --bin codex-command-runner --bin codex-windows-sandbox-setup
    if ($LASTEXITCODE) { throw 'Engine compilation failed' }
    cargo build --config $config --release -j 10 -p codex-code-mode-host --bin codex-code-mode-host
    if ($LASTEXITCODE) { throw 'Code Mode compilation failed' }
    foreach ($name in 'codex-code-mode-host', 'codex-command-runner', 'codex-windows-sandbox-setup', 'codex-rs-engine') {
        Copy-Item -LiteralPath "target/release/$name.exe" -Destination $out -Force
    }
    (Get-Item -LiteralPath (Join-Path $out 'codex-rs-engine.exe')).LastWriteTimeUtc = [DateTime]::UtcNow
} finally { Pop-Location }

# Compact ARM64 Android Codex CLI. Run in a fresh PowerShell process.
# Defaults match the release. A local Git archive and V8 checkout can avoid
# fetching large repositories again on an offline build machine.
param([string]$Ndk, [string]$Archive, [string]$V8, [string]$Cache, [ValidateRange(1,64)][int]$Jobs=2,
      [switch]$Offline, [switch]$PrepareOnly)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
if (!$Ndk) { $Ndk = "$root/target/android-tools/android-ndk-r28c" }
if (!$Cache) { $Cache = "$root/target/mobile-build" }
$Cache = (New-Item -ItemType Directory -Force -Path $Cache).FullName
$commit = '50c90d2e9294930c2a5ee77eb106498f1e2a096e'
$binding = '90a65f887a0c0f048f3784afbcb320b373c8a2e0'
$source = "$Cache/src-0.177.4"
function Assert-CoreStep([string]$Step) {
    if ($LASTEXITCODE -ne 0) { throw "$Step failed ($LASTEXITCODE)" }
}
function Get-CoreRepository([string]$Dir,[string]$Repo,[string]$Revision) {
    if (!(Test-Path -LiteralPath "$Dir/.git")) {
        if ($Offline) { throw "Missing source cache for $Repo" }
        git -c core.longpaths=true init -q $Dir
        Assert-CoreStep "Init $Repo"
        git -C $Dir fetch --depth 1 "https://github.com/$Repo.git" $Revision
        Assert-CoreStep "Fetch $Repo"
        git -C $Dir -c core.autocrlf=false -c core.longpaths=true checkout -q --detach FETCH_HEAD
        Assert-CoreStep "Checkout $Repo"
    }
    if ((git -C $Dir rev-parse HEAD) -ne $Revision) { throw "Unexpected revision in $Dir" }
    git -C $Dir diff --quiet HEAD
    Assert-CoreStep "Check clean checkout in $Dir"
}
if (!$V8) { $V8 = "$Cache/v8" }
Get-CoreRepository $V8 'openai-oss-forks/rusty_v8' $binding
if (!$Archive) {
    Get-CoreRepository "$Cache/upstream" 'openai/codex' $commit
    $Archive = "$Cache/core.tar"
    git -C "$Cache/upstream" archive --format=tar -o $Archive HEAD
    Assert-CoreStep 'Archive upstream'
} elseif ((Get-FileHash -LiteralPath $Archive).Hash -ne '571b032b66f70773b94f1184e0e403d76cba9173bc10593d50b27d0f3a19cd45') {
    throw 'Expected Git archive of the pinned Codex tag'
}
# Isolate patch paths from the enclosing codex.rs checkout.
git init -q $source
Assert-CoreStep 'Create patch directory'
# Git stores this license as a symlink. Windows builders can use an
# identical regular file without requesting Developer Mode.
tar -xf $Archive --exclude=codex-rs/vendor/bubblewrap/LICENSE -C $source codex-rs .cargo LICENSE NOTICE
Assert-CoreStep 'Unpack Core'
Copy-Item -LiteralPath "$source/codex-rs/vendor/bubblewrap/COPYING" -Destination "$source/codex-rs/vendor/bubblewrap/LICENSE" -Force
foreach ($file in (Get-ChildItem -LiteralPath "$PSScriptRoot/core-patches" -Filter '*.patch' | Sort-Object Name)) {
    git -C $source apply --ignore-space-change $file.FullName
    Assert-CoreStep "Apply $($file.Name)"
}
# Only workspace versions and the local V8 override differ from the tag lock.
$lock = "$source/codex-rs/Cargo.lock"
$text = [IO.File]::ReadAllText($lock).Replace([string][char]13,'').Replace('version = "0.0.0"','version = "0.177.4"')
$text = $text -replace '(?m)^source = "git\+https://github.com/openai-oss-forks/rusty_v8\.git[^\n]*"\n',''
[IO.File]::WriteAllText($lock,$text)
if ((Get-FileHash -LiteralPath $lock).Hash -ne '9f67ccc434bc25a065cf8160ccc22d2db13ff5a30e5f3c460e7d72bfb9788c1d') {
    throw 'Unexpected dependency graph'
}
$path = (Resolve-Path -LiteralPath $V8).Path.Replace('\','/')
[IO.File]::WriteAllLines("$Cache/patch.toml",[string[]]@('[patch.crates-io]',('v8 = { path = "'+$path+'" }')))
$ssl = "$Cache/openssl"
New-Item -ItemType Directory -Path "$ssl/lib","$ssl/include" -Force | Out-Null
$dep = (Get-Content "$PSScriptRoot/core.json" -Raw | ConvertFrom-Json).aarch64 | Where-Object name -eq openssl
$archiveFile = "$root/target/mobile-core/aarch64/openssl.deb"
if (!(Test-Path -LiteralPath $archiveFile)) {
    if ($Offline) { throw 'Missing OpenSSL cache' }
    New-Item -ItemType Directory -Path (Split-Path -Parent $archiveFile) -Force | Out-Null
    curl.exe -fsSL --retry 3 "https://packages.termux.dev/apt/termux-main/$($dep.Filename)" -o $archiveFile
    Assert-CoreStep 'Fetch OpenSSL'
}
if ((Get-FileHash -LiteralPath $archiveFile).Hash -ne $dep.SHA256) { throw 'Unexpected OpenSSL archive' }
tar -xf $archiveFile -C $ssl data.tar.xz
Assert-CoreStep 'Extract OpenSSL'
$prefix = './data/data/com.termux/files/usr'
tar -xf "$ssl/data.tar.xz" -C $ssl "$prefix/include/openssl" "$prefix/lib/libcrypto.so.4" "$prefix/lib/libssl.so.4"
Assert-CoreStep 'Extract OpenSSL headers and libraries'
Copy-Item -LiteralPath "$ssl/$prefix/include/openssl" -Destination "$ssl/include" -Recurse -Force
foreach ($lib in 'crypto','ssl') {
    Copy-Item -LiteralPath "$ssl/$prefix/lib/lib$lib.so.4" -Destination "$ssl/lib/lib$lib.so" -Force
}
$env:ANDROID_NDK_HOME = (Resolve-Path -LiteralPath $Ndk).Path.Replace('\','/')
$env:ANDROID_NDK = $env:ANDROID_NDK_HOME
$bin = "$env:ANDROID_NDK_HOME/toolchains/llvm/prebuilt/windows-x86_64/bin"
$env:CC_aarch64_linux_android = "$bin/aarch64-linux-android26-clang.cmd"
$env:CXX_aarch64_linux_android = "$bin/aarch64-linux-android26-clang++.cmd"
$env:AR_aarch64_linux_android = "$bin/llvm-ar.exe"
$env:RANLIB_aarch64_linux_android = "$bin/llvm-ranlib.exe"
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = $env:CC_aarch64_linux_android
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=/build --remap-path-prefix=$root=/work -C link-arg=-Wl,-z,max-page-size=16384"
$env:CARGO_TARGET_DIR = "$Cache/out"
$env:CARGO_PROFILE_RELEASE_DEBUG = '0'
$env:CARGO_PROFILE_RELEASE_STRIP = 'symbols'
$env:CARGO_PROFILE_RELEASE_OPT_LEVEL = 'z'
$env:CARGO_PROFILE_RELEASE_LTO = 'thin'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '4'
$env:CFLAGS_aarch64_linux_android = '-DCURL_ENABLE_NTLM'
$env:AWS_LC_SYS_CMAKE_BUILDER = '1'
$env:AWS_LC_SYS_CMAKE_GENERATOR = 'Ninja'
$env:CMAKE_GENERATOR_aarch64_linux_android = 'Ninja'
$env:CMAKE_TOOLCHAIN_FILE_aarch64_linux_android = "$Cache/arm.cmake".Replace('\','/')
[IO.File]::WriteAllLines("$Cache/arm.cmake", [string[]]@(
  'set(ANDROID_ABI arm64-v8a)',
  'set(ANDROID_PLATFORM android-26)',
  'set(ANDROID_STL c++_static)',
  'include("$ENV{ANDROID_NDK_HOME}/build/cmake/android.toolchain.cmake")'
))
$env:AWS_LC_SYS_CMAKE_TOOLCHAIN_FILE_aarch64_linux_android = $env:CMAKE_TOOLCHAIN_FILE_aarch64_linux_android
$env:AARCH64_LINUX_ANDROID_OPENSSL_DIR = $ssl
$env:AARCH64_LINUX_ANDROID_OPENSSL_STATIC = '0'
if (!$env:RUSTUP_TOOLCHAIN) { $env:RUSTUP_TOOLCHAIN='stable' }
$env:PATH = "$bin;$env:PATH"
if (!(Get-Command ninja.exe -ErrorAction SilentlyContinue)) {
    $vs = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja'
    $env:PATH = "$vs;$env:PATH"
}
foreach ($tool in @('cmake.exe','ninja.exe',$env:CC_aarch64_linux_android)) {
    Get-Command $tool -ErrorAction Stop | Out-Null
}
if ($PrepareOnly) { return }
$flags = @()
if ($Offline) { $flags += '--offline' }
Push-Location -LiteralPath "$source/codex-rs"
try {
    cargo build --config "$Cache/patch.toml" --release --locked -j $Jobs --target aarch64-linux-android -p codex-cli --bin codex @flags
    Assert-CoreStep 'Compile Android Codex CLI'
    $exe = "$env:CARGO_TARGET_DIR/aarch64-linux-android/release/codex"
    $elf = & "$bin/llvm-readelf.exe" -hld $exe
    Assert-CoreStep 'Validate ARM64 ELF'
    if (!($elf -match 'Machine:.*AArch64') -or !($elf -match 'interpreter: /system/bin/linker64') -or ($elf -match '^\s+LOAD.*\s(?!0x4000$)\S+$')) {
        throw 'Invalid executable or page alignment'
    }
    Get-FileHash -LiteralPath $exe
    Write-Host "Use link/android/build.ps1 -ArmCore $exe with the signing options."
} finally { Pop-Location }

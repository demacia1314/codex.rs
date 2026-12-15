# Standalone native ARM64 build. Use PowerShell 7 with JDK 21.
param([string]$Tools,[string]$Platform,[string]$Ndk,[string]$KeyStore,[string]$ArmCore)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
# Windows PowerShell lacks PSNativeCommandUseErrorActionPreference.
function Assert-AndroidBuildStep([string]$Name) {
    if ($LASTEXITCODE -ne 0) { throw "Android $Name failed with exit code $LASTEXITCODE" }
}
$root = (Resolve-Path "$PSScriptRoot/../..").Path
if (!$Tools) { $Tools = "$root/target/android-tools/android-15" }
if (!$Platform) { $Platform = "$root/target/android-tools/android-35/android.jar" }
if (!$Ndk) { $Ndk = "$root/target/android-tools/android-ndk-r28c" }
if (!$KeyStore -or !$env:CODEX_RS_SIGNING_PASSWORD) { throw 'Supply -KeyStore and CODEX_RS_SIGNING_PASSWORD.' }
$env:ANDROID_NDK_HOME = $Ndk
$bin = "$Ndk/toolchains/llvm/prebuilt/windows-x86_64/bin"
$emulator = $env:CODEX_ANDROID_EMULATOR -eq '1'
$target = if($emulator){'x86_64-linux-android'}else{'aarch64-linux-android'}
$abi = if($emulator){'x86_64'}else{'arm64-v8a'}
$env:CC_x86_64_linux_android = "$bin/x86_64-linux-android26-clang.cmd"
$env:AR_x86_64_linux_android = "$bin/llvm-ar.exe"
$env:CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER = $env:CC_x86_64_linux_android
$env:CC_aarch64_linux_android = "$bin/aarch64-linux-android26-clang.cmd"
$env:AR_aarch64_linux_android = "$bin/llvm-ar.exe"
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = $env:CC_aarch64_linux_android
$env:CARGO_TARGET_DIR = "$root/target/pocket"
$env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=C:\build --remap-path-prefix=$root=codex.rs"
$lifecycle = "$env:CARGO_TARGET_DIR/android-lifecycle-$abi"
& "$PSScriptRoot/lifecycle.ps1" -Target $target -Directory $lifecycle
cargo build --locked --config "$lifecycle/lifecycle.toml" --manifest-path "$PSScriptRoot/../Cargo.toml" --release --target $target -p codex-pocket
Assert-AndroidBuildStep 'native build'
$work = "$root/target/pocket/package-$abi"
$java = "$env:JAVA_HOME/bin"
$apk = "$root/target/codex-rs-android-arm64.apk"
if ($emulator) { $apk = "$root/target/codex-rs-emulator.apk" }
New-Item -ItemType Directory -Force -Path "$work/lib/$abi","$work/classes" | Out-Null
Copy-Item "$root/target/pocket/$target/release/libcodex_pocket.so" "$work/lib/$abi/"
& "$PSScriptRoot/core.ps1" -ArmCore $ArmCore -Emulator:$emulator -OutputFile "$work/lib/$abi/libcodex_core.so"
Push-Location $work
try {
    & "$Tools/aapt2.exe" compile --dir "$PSScriptRoot/res" -o resources.zip
    Assert-AndroidBuildStep 'packaging'
    & "$Tools/aapt2.exe" link -o base.apk --manifest "$PSScriptRoot/AndroidManifest.xml" -I $Platform -A "$PSScriptRoot/licenses" -A "$PSScriptRoot/pack" resources.zip
    Assert-AndroidBuildStep 'packaging'
    # Compile each source revision in isolation. Removed classes cannot leak into the next dex.
    $sources = (Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.java' -File | Sort-Object Name).FullName
    $inputs = (Get-FileHash -LiteralPath $sources).Hash -join ''
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try { $key = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($inputs))).Replace('-','') }
    finally { $sha.Dispose() }
    $classesRoot = Join-Path (Resolve-Path -LiteralPath classes).Path $key
    New-Item -ItemType Directory -Force -Path $classesRoot | Out-Null
    & "$java/javac.exe" -encoding UTF-8 --release 11 -classpath $Platform -d $classesRoot $sources
    Assert-AndroidBuildStep 'packaging'
    $classes = (Get-ChildItem -LiteralPath $classesRoot -File -Filter '*.class' -Recurse).FullName
    & "$java/java.exe" -cp "$Tools/lib/d8.jar" com.android.tools.r8.D8 --min-api 26 --lib $Platform --output . $classes
    Assert-AndroidBuildStep 'packaging'
    & "$java/jar.exe" uf base.apk classes.dex lib/$abi/libcodex_pocket.so lib/$abi/libcodex_core.so lib/$abi/libpocketcrypto.so lib/$abi/libpocketssl.so lib/$abi/libpocketgit.so lib/$abi/libiconv.so lib/$abi/libpcre2-8.so lib/$abi/libpocketz.so
    Assert-AndroidBuildStep 'packaging'
    & "$Tools/zipalign.exe" -f -P 16 4 base.apk aligned.apk
    Assert-AndroidBuildStep 'packaging'
    & "$java/java.exe" -jar "$Tools/lib/apksigner.jar" sign --ks $KeyStore --ks-pass env:CODEX_RS_SIGNING_PASSWORD --out $apk aligned.apk
    Assert-AndroidBuildStep 'signing'
    & "$java/java.exe" -jar "$Tools/lib/apksigner.jar" verify --verbose --print-certs $apk
    Assert-AndroidBuildStep 'packaging'
    & "$Tools/zipalign.exe" -c -P 16 4 $apk
    Assert-AndroidBuildStep 'packaging'
    # Already-installed 0.8 clients reject full APKs above this limit.
    if (!$emulator -and (Get-Item -LiteralPath $apk).Length -gt 96MB) { throw 'Signed APK exceeds the 96 MiB legacy updater budget' }
    Get-FileHash $apk
} finally { Pop-Location }

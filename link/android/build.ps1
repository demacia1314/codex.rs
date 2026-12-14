# Standalone native ARM64 build. Use PowerShell 7 with JDK 21.
param([string]$Tools,[string]$Platform,[string]$Ndk,[string]$KeyStore)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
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
cargo build --locked --manifest-path "$PSScriptRoot/../Cargo.toml" --release --target $target -p codex-pocket
$work = "$root/target/pocket/package-$abi"
$java = "$env:JAVA_HOME/bin"
$apk = "$root/target/codex-rs-android-arm64.apk"
if ($emulator) { $apk = "$root/target/codex-rs-emulator.apk" }
New-Item -ItemType Directory -Force -Path "$work/lib/$abi","$work/classes" | Out-Null
Copy-Item "$root/target/pocket/$target/release/libcodex_pocket.so" "$work/lib/$abi/"
Push-Location $work
try {
    & "$Tools/aapt2.exe" compile --dir "$PSScriptRoot/res" -o resources.zip
    & "$Tools/aapt2.exe" link -o base.apk --manifest "$PSScriptRoot/AndroidManifest.xml" -I $Platform resources.zip
    & "$java/javac.exe" -encoding UTF-8 --release 11 -classpath $Platform -d classes "$PSScriptRoot/LinkActivity.java" "$PSScriptRoot/CaptureBridge.java" "$PSScriptRoot/UpdateInstaller.java"
    $classes = (Get-ChildItem -Path classes -Filter '*.class' -Recurse).FullName
    & "$java/java.exe" -cp "$Tools/lib/d8.jar" com.android.tools.r8.D8 --min-api 26 --lib $Platform --output . $classes
    & "$java/jar.exe" uf base.apk classes.dex lib/$abi/libcodex_pocket.so
    & "$Tools/zipalign.exe" -f -P 16 4 base.apk aligned.apk
    & "$java/java.exe" -jar "$Tools/lib/apksigner.jar" sign --ks $KeyStore --ks-pass env:CODEX_RS_SIGNING_PASSWORD --out $apk aligned.apk
    & "$java/java.exe" -jar "$Tools/lib/apksigner.jar" verify --verbose --print-certs $apk
    & "$Tools/zipalign.exe" -c -P 16 4 $apk
    Get-FileHash $apk
} finally { Pop-Location }

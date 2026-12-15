# Test the exact emulator renderer with the production Java sources in a
# disposable package. No account, microphone, network or service permissions.
param(
    [Parameter(Mandatory)][ValidatePattern('^emulator-[0-9]+$')][string]$Serial,
    [string]$Sdk,
    [string]$Platform,
    [string]$BuildTools,
    [string]$Apk,
    # Test soft keyboard geometry in a separate run. Requires an enabled IME.
    [switch]$Keyboard,
    # Checks real MediaMetadataRetriever behavior. Requires ffmpeg with libx264.
    [switch]$Video,
    # Pause mid-animation. Reject a redraw loop while the app is offscreen.
    [switch]$Idle,
    [switch]$Launcher,
    # Opt in only with an isolated test launcher. Requires Python, OpenCV and numpy.
    [ValidateRange(0,30)][int]$ColdStarts = 0
)
$ErrorActionPreference = 'Stop'
# Windows PowerShell can evaluate default parameter expressions before
# PSScriptRoot is available when started with -File.
if (!$Sdk) { $Sdk = "$PSScriptRoot/../target/android-tools" }
if (!$Platform) { $Platform = "$Sdk/android-35/android.jar" }
if (!$BuildTools) { $BuildTools = "$Sdk/android-15" }
if (!$Apk) { $Apk = "$PSScriptRoot/../target/codex-rs-emulator.apk" }
$adb = (Resolve-Path -LiteralPath "$Sdk/platform-tools/adb.exe").Path
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/..").Path
$java = "$env:JAVA_HOME/bin"
function Invoke-TestDevice {
    $out = & $adb -s $Serial @args
    if ($LASTEXITCODE) { throw "ADB operation failed on $Serial" }
    return $out
}
if ((Invoke-TestDevice shell getprop ro.kernel.qemu) -ne '1' -or
    (Invoke-TestDevice shell getprop ro.product.cpu.abi) -ne 'x86_64' -or
    [int](Invoke-TestDevice shell getprop ro.build.version.sdk) -lt 26) {
    throw 'Select an unlocked x86_64 development emulator with API 26 or later.'
}
$api = [int](Invoke-TestDevice shell getprop ro.build.version.sdk)
if ($api -lt 29 -and !$Keyboard) { throw 'Use -Keyboard for API 26–28. Recreation requires API 29.' }
if ($ColdStarts -gt 0 -and $api -lt 31) {
    throw 'The splash screen check requires API 31 or later.'
}
$sources = (Get-ChildItem -LiteralPath "$root/link/android" -Filter '*.java' -File).FullName
$sources += "$root/link/android/tests/LifecycleCheck.java","$root/link/android/tests/MediaCheck.java"
$hash = ((Get-FileHash -LiteralPath $sources).Hash -join '')
$id = (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($hash)))).Hash.Substring(0,16)
$dir = (New-Item -ItemType Directory -Path "$root/target/lifecycle-check" -Force).FullName
$classes = (New-Item -ItemType Directory -Path "$dir/classes/$id" -Force).FullName
New-Item -ItemType Directory -Path "$dir/lib/x86_64" -Force | Out-Null
$lib = 'lib/x86_64/libcodex_pocket.so'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $Apk).Path)
try {
    [IO.Compression.ZipFileExtensions]::ExtractToFile($archive.GetEntry($lib), "$dir/$lib", $true)
} finally { $archive.Dispose() }
Write-Host "Renderer SHA256 $((Get-FileHash -LiteralPath "$dir/$lib").Hash)"
$package = "icu.demacia1314.codex.lifecycle$([Guid]::NewGuid().ToString('N'))"
$label = "QA" + $package.Substring($package.Length-7)
$manifest = @"
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="$package">
  <uses-sdk android:minSdkVersion="26" android:targetSdkVersion="35"/>
  <application android:label="$label" android:name="icu.demacia1314.codex.LifecycleCheck" android:allowBackup="false"
      android:theme="@style/LinkTheme" android:icon="@drawable/prompt" android:extractNativeLibs="true">
    <activity android:name="icu.demacia1314.codex.LinkActivity" android:exported="true" android:launchMode="singleTask">
      <meta-data android:name="android.app.lib_name" android:value="codex_pocket"/>
      <intent-filter>
        <action android:name="android.intent.action.MAIN"/>
        <category android:name="android.intent.category.LAUNCHER"/>
      </intent-filter>
    </activity>
  </application>
</manifest>
"@
[IO.File]::WriteAllText("$dir/AndroidManifest.xml",$manifest,[Text.UTF8Encoding]::new($false))
& "$java/javac.exe" -encoding UTF-8 --release 11 -classpath $Platform -d $classes $sources
if ($LASTEXITCODE) { throw 'Java compilation failed' }
$files = (Get-ChildItem -LiteralPath $classes -File -Filter '*.class' -Recurse).FullName
& "$java/java.exe" -cp "$BuildTools/lib/d8.jar" com.android.tools.r8.D8 --min-api 26 --lib $Platform --output $dir $files
if ($LASTEXITCODE) { throw 'Dex compilation failed' }
& "$BuildTools/aapt2.exe" compile --dir "$root/link/android/res" -o "$dir/resources.zip"
if ($LASTEXITCODE) { throw 'Test resources failed' }
& "$BuildTools/aapt2.exe" link -o "$dir/test.apk" --manifest "$dir/AndroidManifest.xml" -I $Platform "$dir/resources.zip"
if ($LASTEXITCODE) { throw 'Test manifest failed' }
& "$java/jar.exe" uf "$dir/test.apk" -C $dir classes.dex -C $dir $lib
if ($LASTEXITCODE) { throw 'Test packaging failed' }
if ($Video) {
    New-Item -ItemType Directory -Path "$dir/assets" -Force | Out-Null
    # One keyframe on purpose. A keyframe-only reader would return four red frames.
    $inputs = foreach ($color in 'red','lime','blue','yellow') {
        '-f'; 'lavfi'; '-i'; "color=c=${color}:size=1280x720:rate=12:duration=1"
    }
    & ffmpeg.exe -nostdin -v error -y @inputs -filter_complex '[0:v][1:v][2:v][3:v]concat=n=4:v=1:a=0' -c:v libx264 -pix_fmt yuv420p -g 90 -sc_threshold 0 -bf 0 "$dir/assets/clip.mp4"
    if ($LASTEXITCODE) { throw 'Could not generate the test video' }
    & "$java/jar.exe" uf "$dir/test.apk" -C $dir assets/clip.mp4
    if ($LASTEXITCODE) { throw 'Test video packaging failed' }
}
# A debug key for this isolated test package only. Never use a release key.
if (!(Test-Path -LiteralPath "$dir/check.p12")) {
    & "$java/keytool.exe" -genkeypair -alias check -dname 'CN=Emulator check' -keyalg RSA -keysize 2048 -validity 3650 -keystore "$dir/check.p12" -storepass test-only
    if ($LASTEXITCODE) { throw 'Test key generation failed' }
}
& "$java/java.exe" -jar "$BuildTools/lib/apksigner.jar" sign --ks "$dir/check.p12" --ks-pass pass:test-only "$dir/test.apk"
if ($LASTEXITCODE) { throw 'Test signing failed' }
Invoke-TestDevice install "$dir/test.apk"
try {
    if ($Idle) {
        $activity = "$package/icu.demacia1314.codex.LinkActivity"
        Invoke-TestDevice shell am start -W -n $activity --ez checkIdle true
        Start-Sleep -Milliseconds 850
        $process = Invoke-TestDevice shell pidof $package
        if (!$process) { throw 'The idle test exited prematurely.' }
        Invoke-TestDevice shell input keyevent KEYCODE_HOME
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            Start-Sleep -Milliseconds 250
            $logs = Invoke-TestDevice logcat -d "--pid=$process" -s PocketLifecycle
            if ($timer.Elapsed.TotalSeconds -gt 10) { throw 'Activity did not stop on Home.' }
        } until ($logs -match "idle started $([regex]::Escape($package))")
        Start-Sleep -Milliseconds 4000
        Invoke-TestDevice shell am start -W -n $activity --ez checkIdle true
        $timer.Restart()
        do {
            Start-Sleep -Milliseconds 300
            $log = (Invoke-TestDevice logcat -d "--pid=$process" -s PocketLifecycle) -join [Environment]::NewLine
            if ($timer.Elapsed.TotalSeconds -gt 10) { throw 'Idle test did not regain focus in the same process.' }
        } until ($log -match "idle cpu ([0-9]+) ms in ([0-9]+) ms $([regex]::Escape($package))")
        $cpu = [long]$Matches[1]
        $wall = [long]$Matches[2]
        Write-Host "Idle CPU $cpu ms during $wall ms on Home and focus regained in PID $process."
        if ($wall -lt 3800 -or $cpu * 4 -gt $wall) { throw 'Excess CPU usage while paused.' }
        Invoke-TestDevice shell am force-stop $package
    }
    if ($Video) {
        Invoke-TestDevice shell am start -W -n "$package/icu.demacia1314.codex.LinkActivity" --ez checkVideo true
        $timer = [Diagnostics.Stopwatch]::StartNew()
        $passed = $false
        while ($timer.Elapsed.TotalSeconds -lt 16) {
            $process = Invoke-TestDevice shell pidof $package
            if (!$process) { throw 'The video test exited prematurely.' }
            $logs = Invoke-TestDevice logcat -d "--pid=$process" -s PocketLifecycle AndroidRuntime
            if ($logs -match 'FATAL EXCEPTION|Video test failed') { throw "Video test failed. $logs" }
            if ($logs -match "video ready $([regex]::Escape($package))") {
                Write-Host "Verified four distinct 800 by 450 frames in order on API $api."
                $passed = $true
                break
            }
            Start-Sleep -Milliseconds 250
        }
        if (!$passed) { throw 'Timed out waiting for the video decoder.' }
        Invoke-TestDevice shell am force-stop $package
    }
    if ($Keyboard) {
        Invoke-TestDevice shell am start -W -n "$package/icu.demacia1314.codex.LinkActivity" --ez checkIme true
        $timer = [Diagnostics.Stopwatch]::StartNew()
        $passed = $false
        while ($timer.Elapsed.TotalSeconds -lt 14) {
            $process = Invoke-TestDevice shell pidof $package
            if (!$process) { throw 'The keyboard test exited prematurely.' }
            $logs = Invoke-TestDevice logcat -d "--pid=$process" -s PocketLifecycle RustPanic RustStdoutStderr AndroidRuntime
            if ($logs -match 'FATAL EXCEPTION|panicked at|RustPanic') { throw 'Keyboard test crashed.' }
            if ($logs -match "keyboard ready $([regex]::Escape($package))") {
                Write-Host "Two soft keyboard openings, stable IME insets and focus restoration on API $api."
                $passed = $true
                break
            }
            Start-Sleep -Milliseconds 350
        }
        if (!$passed) { throw 'IME test timed out. Check that the soft keyboard is enabled.' }
        if ($api -lt 29) { return }
        Invoke-TestDevice shell am force-stop $package
    }
    Invoke-TestDevice shell am start -W -n "$package/icu.demacia1314.codex.LinkActivity"
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 24) {
        $process = Invoke-TestDevice shell pidof $package
        if (!$process) { throw 'The test activity exited prematurely.' }
        $logs = Invoke-TestDevice logcat -d "--pid=$process" -s PocketLifecycle RustPanic RustStdoutStderr AndroidRuntime
        if ($logs -match 'FATAL EXCEPTION|panicked at|RustPanic') { throw 'Android or native lifecycle failure.' }
        if ($logs -match "ready 6/5 $([regex]::Escape($package))") {
            Write-Host "Six window creations, five teardowns and a focused activity in PID $process."
            if ($ColdStarts -gt 0) {
                $launchArgs = @()
                if ($Launcher) { $launchArgs += '--launcher' }
                & python "$root/tools/check-android-launch.py" --adb $adb --serial $Serial --package $package --runs $ColdStarts @launchArgs
                if ($LASTEXITCODE) { throw 'Startup frame regression.' }
            }
            return
        }
        Start-Sleep -Milliseconds 450
    }
    throw 'Timed out waiting for Activity recreation and window focus.'
} finally {
    if ($package -cmatch '^icu\.demacia1314\.codex\.lifecycle[a-f0-9]{32}$') {
        Invoke-TestDevice uninstall $package
    }
}

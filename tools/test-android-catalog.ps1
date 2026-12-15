# Run the Android org.json integration checks on a named development AVD.
param(
    [Parameter(Mandatory)][ValidatePattern('^emulator-[0-9]+$')][string]$Serial,
    [string]$Sdk,
    [string]$Platform,
    [string]$BuildTools,
    [string]$Archive,
    [ValidatePattern('^[0-9a-f]{40}([0-9a-f]{24})?$')][string]$Revision
)
$ErrorActionPreference = 'Stop'
# Windows PowerShell can evaluate default parameter expressions before
# PSScriptRoot is available when started with -File.
if (!$Sdk) { $Sdk = "$PSScriptRoot/../target/android-tools" }
if (!$Platform) { $Platform = "$Sdk/android-35/android.jar" }
if (!$BuildTools) { $BuildTools = "$Sdk/android-15" }
$adb = (Resolve-Path -LiteralPath "$Sdk/platform-tools/adb.exe").Path
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/..").Path
if ((& $adb -s $Serial shell getprop ro.kernel.qemu) -ne '1') { throw 'Expected a running emulator' }
$sources = (Get-ChildItem -LiteralPath "$root/link/android" -Filter '*.java' -File).FullName
$sources += "$root/link/android/tests/CatalogCheck.java","$root/link/android/tests/AccountCheck.java","$root/link/android/tests/PhoneCheck.java","$root/link/android/tests/MediaCheck.java","$root/link/android/tests/ProjectImportCheck.java","$root/link/android/tests/ResponsesCheck.java"
$hash = ((Get-FileHash -LiteralPath $sources).Hash -join '')
$id = (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($hash)))).Hash.Substring(0,16)
$work = (New-Item -ItemType Directory -Path "$root/target/catalog-check/$id" -Force).FullName
$classes = (New-Item -ItemType Directory -Path "$work/classes" -Force).FullName
& "$env:JAVA_HOME/bin/javac.exe" -encoding UTF-8 --release 11 -classpath $Platform -d $classes $sources
if ($LASTEXITCODE) { throw 'Java compilation failed' }
$files = (Get-ChildItem -LiteralPath $classes -File -Filter '*.class' -Recurse).FullName
& "$env:JAVA_HOME/bin/java.exe" -cp "$BuildTools/lib/d8.jar" com.android.tools.r8.D8 --min-api 26 --lib $Platform --output "$work/check.jar" $files
if ($LASTEXITCODE) { throw 'Dex compilation failed' }
$remote = "/data/local/tmp/codex-pocket-catalog-$id-$([guid]::NewGuid().ToString('N'))"
& $adb -s $Serial shell mkdir $remote
if ($LASTEXITCODE) { throw 'Could not create the emulator test directory' }
try {
    & $adb -s $Serial push "$work/check.jar" "$remote/check.jar"
    if ($LASTEXITCODE) { throw 'Test transfer failed' }
    & $adb -s $Serial shell chmod 444 "$remote/check.jar"
    if ($LASTEXITCODE) { throw 'Could not make the test jar read-only' }
    $fixture = @()
    if ($Archive) {
        if (!$Revision -or (Get-Item -LiteralPath $Archive).Length -gt 48MB) { throw 'Expected a pinned Git archive up to 48 MiB' }
        & $adb -s $Serial push (Resolve-Path -LiteralPath $Archive).Path "$remote/sample.zip"
        if ($LASTEXITCODE) { throw 'Archive transfer failed' }
        $fixture = @("$remote/sample.zip", $Revision)
    }
    & $adb -s $Serial shell dalvikvm -cp "$remote/check.jar" icu.demacia1314.codex.CatalogCheck @fixture
    if ($LASTEXITCODE) { throw 'Catalog checks failed' }
} finally {
    if ($remote -cnotmatch '^/data/local/tmp/codex-pocket-catalog-[A-F0-9]{16}-[a-f0-9]{32}$') {
        throw 'Unexpected emulator test directory'
    }
    # Older ART releases can create an adjacent oat/<abi> directory even
    # for a non-installed jar. Remove only this test's named artifacts.
    & $adb -s $Serial shell "cd $remote && rm -f check.jar sample.zip oat/*/check.odex oat/*/check.vdex oat/*/check.art && if [ -d oat ]; then rmdir oat/* oat; fi"
    & $adb -s $Serial shell rmdir $remote
    if ($LASTEXITCODE) { Write-Warning "Test directory retained on emulator $Serial at $remote" }
}

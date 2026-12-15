# Android builds of OpenAI Codex, local Git and shared library dependencies.
param([switch]$Emulator, [Parameter(Mandatory)][string]$OutputFile, [string]$ArmCore)
$ErrorActionPreference = 'Stop'
$arch = if ($Emulator) { 'x86_64' } else { 'aarch64' }
$cache = "$PSScriptRoot/../../target/mobile-core/$arch"
New-Item -ItemType Directory -Path $cache -Force | Out-Null
$index = Get-Content "$PSScriptRoot/core.json" -Raw | ConvertFrom-Json
foreach ($package in $index.$arch) {
    $archive = "$cache/$($package.name).deb"
    $tmp = "$cache/$($package.name)-unpack"
    foreach ($file in $package.files) {
        $src = "$cache/$($file.cache)"
        if ($package.release -and $ArmCore) {
            if ($Emulator) { throw 'The local Core override is ARM64 only' }
            Copy-Item -LiteralPath $ArmCore -Destination $OutputFile -Force
            continue
        }
        if ($package.release -and !(Test-Path -LiteralPath $src)) {
            # The official APK is a cache for one executable. Only accept
            # the pinned member. build-core.ps1 can build it from source.
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            $root = "https://ios.codex.rs.demacia1314.icu/downloads"
            $packagePath = "$($package.release)/codex-rs-android-arm64.apk"
            Add-Type -AssemblyName System.Net.Http
            $client = [Net.Http.HttpClient]::new()
            $client.MaxResponseContentBufferSize = 96MB
            $client.Timeout = [TimeSpan]::FromMinutes(6)
            try {
                try { $bytes = $client.GetByteArrayAsync("$root/$packagePath").GetAwaiter().GetResult() }
                catch { $bytes = $client.GetByteArrayAsync("https://github.com/demacia1314/codex.rs/releases/download/$packagePath").GetAwaiter().GetResult() }
                $zip = [IO.Compression.ZipArchive]::new([IO.MemoryStream]::new($bytes,$false))
                try {
                    $entry = $zip.GetEntry($file.src)
                    if (!$entry -or $entry.Length -gt 256MB) { throw 'Missing Android Core' }
                    $member = $entry.Open()
                    try { $hash = (Get-FileHash -InputStream $member -Algorithm SHA256).Hash }
                    finally { $member.Dispose() }
                    if ($hash -ne $file.hash) { throw 'Invalid Core checksum' }
                    [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$src)
                } finally { $zip.Dispose() }
            } finally { $client.Dispose() }
        }
        if (!(Test-Path -LiteralPath $src)) {
            if (!(Test-Path -LiteralPath $archive)) {
                curl.exe -fsSL --retry 3 "https://packages.termux.dev/apt/termux-main/$($package.Filename)" -o "$archive.part"
                if ($LASTEXITCODE -or (Get-FileHash -LiteralPath "$archive.part").Hash -ne $package.SHA256) { throw 'Invalid Android package' }
                Move-Item -LiteralPath "$archive.part" -Destination $archive
            }
            if ((Get-FileHash -LiteralPath $archive).Hash -ne $package.SHA256) { throw 'Invalid Android archive' }
            New-Item -ItemType Directory -Path $tmp -Force | Out-Null
            tar -xf $archive -C $tmp data.tar.xz
            if ($LASTEXITCODE) { throw 'Cannot unpack Debian archive' }
            tar -xf "$tmp/data.tar.xz" -C $tmp $file.src
            if ($LASTEXITCODE) { throw 'Cannot unpack Codex dependency' }
            Move-Item -LiteralPath "$tmp/$($file.src)" -Destination $src
        }
        if ((Get-FileHash -LiteralPath $src).Hash -ne $file.hash) { throw 'Invalid Android binary' }
        Copy-Item -LiteralPath $src -Destination (Join-Path (Split-Path -Parent $OutputFile) $file.out)
    }
}

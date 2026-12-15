# Android builds of OpenAI Codex, local Git and shared library dependencies.
param([switch]$Emulator, [Parameter(Mandatory)][string]$OutputFile)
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

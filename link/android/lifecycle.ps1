# A NativeActivity blocks onDestroy until android_main returns. On Android,
# winit 0.30.13 ignores Destroy, and eframe 0.33.3 assumes a surviving GL window
# at shutdown, even after Suspended dropped that window and unbound the context.
# Keep these source-only overrides private to the APK build and out of Cargo's cache.
param([Parameter(Mandatory)][string]$Target, [Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference = 'Stop'
$lock = [IO.File]::ReadAllText("$PSScriptRoot/../Cargo.lock")
$homeDir = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE/.cargo" }
New-Item -ItemType Directory -Path $Directory -Force | Out-Null
$dir = (Resolve-Path -LiteralPath $Directory).Path
$utf8 = [Text.UTF8Encoding]::new($false)

function Expand-LifecycleSource([string]$Crate, [string]$Version, [string]$Digest) {
    $package = ($lock -split '\[\[package\]\]') | Where-Object { $_.Contains("name = ""$Crate""") }
    if (@($package).Count -ne 1 -or !$package.Contains("version = ""$Version""") -or !$package.Contains($Digest)) {
        throw "Recheck the Android lifecycle fix against the locked $Crate version."
    }
    $file = "$Crate-$Version.crate"
    for ($attempt = 0; $attempt -lt 2; $attempt++) {
        $archive = Get-ChildItem -Path "$homeDir/registry/cache/*/$file" -File -ErrorAction SilentlyContinue |
            Where-Object { (Get-FileHash -LiteralPath $_.FullName).Hash -eq $Digest } | Select-Object -First 1
        if ($archive) {
            tar.exe -xf $archive.FullName -C $dir
            if ($LASTEXITCODE) { throw "Cannot unpack the verified $file" }
            return "$dir/$Crate-$Version"
        }
        if ($attempt -eq 0) {
            cargo fetch --locked --target $Target --manifest-path "$PSScriptRoot/../Cargo.toml"
            if ($LASTEXITCODE) { throw 'Cannot fetch the Android dependency graph' }
        }
    }
    throw "Missing verified $file"
}

function Update-LifecycleSource([string]$Path, [string]$Original, [string]$Replacement) {
    $text = [IO.File]::ReadAllText($Path)
    $original = $Original.Replace([string][char]13,'')
    $replacement = $Replacement.Replace([string][char]13,'')
    if (($text -split [regex]::Escape($original)).Length -ne 2) { throw "Unexpected source in $Path" }
    [IO.File]::WriteAllText($Path, $text.Replace($original,$replacement), $utf8)
}

$winit = Expand-LifecycleSource 'winit' '0.30.13' 'a6755fa58a9f8350bd1e472d4c3fcc25f824ec358933bba33306d0b63df5978d'
$eframe = Expand-LifecycleSource 'eframe' '0.33.3' '457481173e6db5ca9fa2be93a58df8f4c7be639587aeb4853b526c6cf87db4e6'
Update-LifecycleSource "$winit/src/event_loop.rs" '#[cfg(web_platform)]
    pub(crate) fn allow_event_loop_recreation()' '// codex.rs: allow sequential Android event loops.
    #[cfg(any(web_platform, android_platform))]
    pub(crate) fn allow_event_loop_recreation()'
$android = "$winit/src/platform_impl/android/mod.rs"
# eframe can leave Poll or an expired WaitUntil behind when the Activity
# pauses mid-animation. Android defers redraws while paused. Wait for the
# looper (including Resume / Destroy) instead of polling an unpaintable frame.
Update-LifecycleSource $android 'if self.running && (self.pending_redraw || self.user_events_receiver.has_incoming()) {' 'if !self.running {
                timeout
            } else if self.pending_redraw || self.user_events_receiver.has_incoming() {'
Update-LifecycleSource $android 'warn!("TODO: forward onDestroy notification to application");' 'self.window_target.p.exit(); // codex.rs: allow onDestroy to return.'
Update-LifecycleSource $android 'callback(event::Event::LoopExiting, self.window_target());' 'callback(event::Event::LoopExiting, self.window_target());
            // codex.rs: release the guard only after eframe finished teardown.
            event_loop::EventLoopBuilder::<T>::allow_event_loop_recreation();'
Update-LifecycleSource "$eframe/src/native/glow_integration.rs" 'if let Some(mut running) = self.running.take() {' 'if let Some(mut running) = self.running.take() {
            // codex.rs: after Android Suspended there is no current GL context.
            // Its final EGL release reclaims the GL objects. Do not call GL here.
            if running.glutin.borrow().current_gl_context.is_none() {
                running.integration.save(running.app.as_mut(), None);
                running.app.on_exit(None);
                return;
            }'
# Android may deliver scale/focus events before InitWindow. They are
# informational. Calling Exit here would finish the Activity during startup.
Update-LifecycleSource "$eframe/src/native/glow_integration.rs" '            Ok(EventResult::Exit)' '            Ok(EventResult::Wait) // codex.rs: wait for the first Android surface.'
$config = 'paths = ' + (ConvertTo-Json @($winit, $eframe) -Compress)
[IO.File]::WriteAllText("$dir/lifecycle.toml", $config, $utf8)

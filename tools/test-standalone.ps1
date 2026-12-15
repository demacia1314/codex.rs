param([string]$Target = (Join-Path $PSScriptRoot '../target/release'), [string]$ScratchRoot = [IO.Path]::GetTempPath(), [switch]$SmokeOnly)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath (Join-Path $Target 'codex-rs.exe')).Path
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $test = cargo test --locked --release -p codex-rs --no-run --message-format=json | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.reason -eq 'compiler-artifact' -and $_.profile.test -and $_.executable -and $_.target.name -eq 'codex-rs' } | Select-Object -ExpandProperty executable
    if ($LASTEXITCODE -or !$test) { throw 'Could not locate the application test binary' }
} finally { Pop-Location }
$scratch = (New-Item -ItemType Directory -Path (Join-Path $ScratchRoot ('codex-rs-' + [guid]::NewGuid()))).FullName
$external = [IO.Directory]::CreateDirectory((Join-Path $scratch 'other-client')).FullName
function New-IsolatedProcess([string]$File, [string]$Arguments) {
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $File
    $start.Arguments = $Arguments
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WindowStyle = [System.Diagnostics.ProcessWindowStyle]::Hidden
    if ($Arguments) { $start.RedirectStandardOutput = $true }
    $start.WorkingDirectory = $scratch
    foreach ($key in @($start.EnvironmentVariables.Keys)) {
        if ($key -match '^(CODEX_|OPENAI_|CHATGPT_)') { $start.EnvironmentVariables.Remove($key) }
    }
    $start.EnvironmentVariables['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot;$env:SystemRoot\System32\WindowsPowerShell\v1.0"
    foreach ($key in 'LOCALAPPDATA', 'APPDATA', 'USERPROFILE', 'HOME') {
        $folder = [IO.Directory]::CreateDirectory((Join-Path $scratch $key))
        $start.EnvironmentVariables[$key] = $folder.FullName
    }
    if ($Arguments) {
        $start.EnvironmentVariables['CODEX_HOME'] = $external
        $start.EnvironmentVariables['CODEX_SQLITE_HOME'] = $external
        $start.EnvironmentVariables['CODEX_APP_RUNTIME_CLI_PATH'] = Join-Path $external 'missing.exe'
    }
    return [System.Diagnostics.Process]::Start($start)
}
$standalone = Join-Path $scratch 'codex-rs.exe'
Copy-Item -LiteralPath $exe -Destination $standalone
$client = New-IsolatedProcess $standalone ''
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    do {
        if ($client.HasExited) { throw 'Application stopped during startup' }
        $children = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($client.Id)"
        if ($children | Where-Object { $_.Name -in 'codex.exe','CodexDesktop.exe' }) { throw 'External Codex process detected' }
        $hostProcess = $children | Where-Object { $_.Name -eq 'codex-rs.exe' -and $_.CommandLine -match '--session-worker' } | Select-Object -First 1
        if ($hostProcess) {
            $children = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($hostProcess.ProcessId)"
            if ($children | Where-Object { $_.Name -in 'codex.exe','CodexDesktop.exe' }) { throw 'External Codex process detected' }
        }
        $worker = $children | Where-Object Name -eq 'codex-rs-engine.exe' | Select-Object -First 1
        if ($worker) {
            $workerPath = (Get-Process -Id $worker.ProcessId -ErrorAction SilentlyContinue).Path
            if ($workerPath -and (Test-Path -LiteralPath (Join-Path $scratch 'LOCALAPPDATA\codex.rs\home\state_5.sqlite'))) { break }
        }
        Start-Sleep -Milliseconds 200
    } while ([DateTime]::UtcNow -lt $deadline)
    $prefix = Join-Path $scratch 'LOCALAPPDATA\codex.rs\runtime\'
    if (!$worker -or !$workerPath -or !$workerPath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { throw 'Bundled engine did not start' }
    if (!(Test-Path -LiteralPath (Join-Path $scratch 'LOCALAPPDATA\codex.rs\home\state_5.sqlite'))) { throw 'The engine did not initialize the isolated home' }
    $runtime = Split-Path -Parent $workerPath
    foreach ($name in 'codex-rs-engine.exe','codex-code-mode-host.exe','codex-windows-sandbox-setup.exe','codex-command-runner.exe','rg.exe','LICENSE-Codex','NOTICE-Codex','LICENSE-ripgrep','LICENSE-rusty-v8') {
        if (!(Test-Path -LiteralPath (Join-Path $runtime $name) -PathType Leaf)) { throw "Missing $name" }
    }
    Write-Output "Standalone startup passed. Engine PID $($worker.ProcessId)"
} finally {
    if (!$client.HasExited) {
        $client.Refresh()
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $null = $client.CloseMainWindow()
        if (!$client.WaitForExit(5000)) {
            $client.Kill()
            $client.WaitForExit()
            throw 'Frontend did not exit within five seconds'
        }
        if ($client.ExitCode -ne 0) { throw "Frontend exited with $($client.ExitCode)" }
        Write-Output "Frontend exited in $($watch.ElapsedMilliseconds) ms"
    }
}
if (!$hostProcess) { throw 'Session worker did not start' }
$background = Get-Process -Id $hostProcess.ProcessId -ErrorAction SilentlyContinue
if ($background -and !$background.WaitForExit(15000)) { throw 'Idle session worker failed to exit' }
$component = Join-Path $runtime 'rg.exe'
$digest = (Get-FileHash -LiteralPath $component).Hash
[IO.File]::WriteAllBytes($component, [byte[]](1,2,3))
# PATH intentionally omits Git. The two integration tests run in the regular suite.
$arguments = if ($SmokeOnly) {
    '--test-threads=1 delete_live_fork_and_close_temporary_without_archiving'
} else {
    '--test-threads=3 --skip stage_untracked_and_unstage_unborn_as_literal_paths_only --skip rename_inside_subfolder_and_stale_or_wrong_workspace_cannot_change_index'
}
$checks = New-IsolatedProcess $test $arguments
$output = $checks.StandardOutput.ReadToEnd()
$checks.WaitForExit()
Write-Output $output
if ($checks.ExitCode) { throw "Isolated tests failed with exit code $($checks.ExitCode)" }
if ((Get-FileHash -LiteralPath $component).Hash -ne $digest) { throw 'Runtime repair failed' }
if (Get-ChildItem -LiteralPath $external -Force) { throw 'External client data was modified' }
Write-Output 'Cache repair and external home isolation passed.'
Write-Output "Isolated data: $scratch"

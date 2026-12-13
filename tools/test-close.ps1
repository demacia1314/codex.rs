# Exercise only a freshly started, isolated instance. No global mouse or key input.
param(
    [string]$Executable = (Join-Path $PSScriptRoot '../target/release/codex-rs.exe'),
    [int]$Runs = 4,
    [switch]$Smoke
)
$ErrorActionPreference='Stop'
if (-not ('WindowProbe' -as [type])) {
    Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class WindowProbe {
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool GetClientRect(IntPtr hWnd, out Rect r);
    [DllImport("user32.dll")] private static extern uint GetDpiForWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool PostMessageW(IntPtr hWnd,uint msg,IntPtr w,IntPtr l);
    private struct Rect { public int left, top, right, bottom; }
    private delegate bool WindowProc(IntPtr h, IntPtr arg);
    [DllImport("user32.dll")] private static extern bool EnumWindows(WindowProc cb, IntPtr arg);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    public static IntPtr Find(int id) {
        IntPtr answer = IntPtr.Zero;
        EnumWindows((h, arg) => {
            uint pid;
            Rect r;
            GetWindowThreadProcessId(h,out pid);
            if(pid==id && IsWindowVisible(h) && GetClientRect(h,out r) && r.right>=600 && r.bottom>=380) {
                answer=h;
                return false;
            }
            return true;
        },IntPtr.Zero);
        return answer;
    }
    public static bool Close(IntPtr h) {return PostMessageW(h,0x10,IntPtr.Zero,IntPtr.Zero);}
    [DllImport("user32.dll")] private static extern IntPtr SetThreadDpiAwarenessContext(IntPtr ctx);
    public static void ClickClose(IntPtr h) {
        var prev=SetThreadDpiAwarenessContext((IntPtr)(-4));
        try {
        Rect r;
        if(!GetClientRect(h,out r))throw new Exception("Missing test window");
        int n=(int)Math.Round(GetDpiForWindow(h)*17.0/96.0);
        var xy=(IntPtr)((n<<16)|(r.right-n));
        PostMessageW(h,0x200,IntPtr.Zero,xy);
        PostMessageW(h,0x201,(IntPtr)1,xy);
        System.Threading.Thread.Sleep(34);
        PostMessageW(h,0x202,IntPtr.Zero,xy);
        } finally { SetThreadDpiAwarenessContext(prev); }
    }
}
"@
}
$clientExe=(Resolve-Path -LiteralPath $Executable).Path
$root=[IO.Directory]::CreateDirectory((Join-Path $PSScriptRoot ('../target/close-'+[guid]::NewGuid()))).FullName
$start=[Diagnostics.ProcessStartInfo]::new()
$start.FileName=$clientExe
$start.UseShellExecute=$false
$start.CreateNoWindow=$true
$start.WindowStyle=[Diagnostics.ProcessWindowStyle]::Hidden
$start.WorkingDirectory=$root
foreach($key in @($start.EnvironmentVariables.Keys)){
    if($key -match '^(CODEX_|OPENAI_|CHATGPT_)'){ $start.EnvironmentVariables.Remove($key) }
}
foreach($key in 'APPDATA','LOCALAPPDATA','USERPROFILE','HOME'){
    $dir=[IO.Directory]::CreateDirectory((Join-Path $root $key))
    $start.EnvironmentVariables[$key]=$dir.FullName
}
$start.EnvironmentVariables['CAPTURE']=Join-Path $root 'preview.png'
$trace=Join-Path $root 'timing.log'
$start.EnvironmentVariables['CODEX_RS_CLOSE_TRACE']=$trace
Write-Verbose "Probe $root" -Verbose
if ($Smoke) {
    [IO.Directory]::CreateDirectory((Join-Path $root 'Warmpix')) | Out-Null
    foreach($item in 'test.mp4','test.png'){
        $from=Join-Path $PSScriptRoot "../target/visual-test/$item"
        if(Test-Path -LiteralPath $from){Copy-Item -LiteralPath $from -Destination $root}
    }
}
for ($i=0;$i -lt $Runs;$i++) {
    $view=if ($Smoke) {@('thread','media','terminal','download')[$i%4]}else{'production'}
    if($Smoke -and (Test-Path -LiteralPath $trace)){Clear-Content -LiteralPath $trace}
    $start.EnvironmentVariables['VIEW']=$view
    $client=[Diagnostics.Process]::Start($start)
    try {
        $clock=[Diagnostics.Stopwatch]::StartNew()
        do {
            [Threading.Thread]::Sleep(10)
            $client.Refresh()
            $h=[WindowProbe]::Find($client.Id)
        } while ($h -eq [IntPtr]::Zero -and !$client.HasExited -and $clock.ElapsedMilliseconds -lt 10000)
        if($h -eq [IntPtr]::Zero){ throw 'No test window' }
        [Threading.Thread]::Sleep(640)
        $client.Refresh()
        $h=[WindowProbe]::Find($client.Id)
        Write-Verbose "Test window $h $($client.MainWindowTitle)" -Verbose
        if($h -eq [IntPtr]::Zero){throw 'No named window'}
        $button=($i%2 -eq 1)
        if($button){[WindowProbe]::ClickClose($h)}
        elseif(![WindowProbe]::Close($h)){throw 'Close request failed'}
        $clock.Restart()
        while ([WindowProbe]::IsWindowVisible($h) -and $clock.ElapsedMilliseconds -lt 3000){[Threading.Thread]::Sleep(1)}
        $hidden=$clock.ElapsedMilliseconds
        $done=$client.WaitForExit(5000)
        $total=$clock.ElapsedMilliseconds
        [pscustomobject]@{View=$view;Input=if($button){'X'}else{'WM_CLOSE'};HiddenMs=$hidden;ExitedMs=$total;Success=$done -and $client.ExitCode -eq 0}
        if ($Smoke -and (Test-Path -LiteralPath $trace)){ Get-Content -LiteralPath $trace -Tail 6 }
        if($Smoke -and $button -and !(Get-Content -LiteralPath $trace -Tail 6 | Select-String 'close command')) {throw 'Title bar click missed'}
        if(!$done -or $client.ExitCode -ne 0 -or $hidden -ge 3000){ throw 'Window did not close cleanly' }
    } finally {
        if(!$client.HasExited){$client.Kill();$client.WaitForExit()}
        $client.Dispose()
    }
}

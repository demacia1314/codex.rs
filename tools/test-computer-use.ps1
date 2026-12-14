# PowerShell 7 on Windows. All UI, grants and clipboard-free actions are confined
# to two no-activate fixture windows and an isolated copy of LOCALAPPDATA.
param(
    [string]$Executable = (Join-Path $PSScriptRoot '../target/release/codex-rs.exe'),
    [ValidateRange(1,1000)][int]$Samples = 20,
    [switch]$Legacy
)
$ErrorActionPreference='Stop'
$exe=(Resolve-Path -LiteralPath $Executable).Path
if (-not ('WindowFixture' -as [type])) {
    Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Threading;
using System.Text;
public static class WindowFixture {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowEx(int ex, string cls, string caption, uint style, int x, int y, int w, int h, IntPtr owner, IntPtr menu, IntPtr module, IntPtr param);
    [DllImport("user32.dll")] static extern int GetMessage(IntPtr msg, IntPtr h, int lo, int hi);
    [DllImport("user32.dll")] static extern IntPtr DispatchMessageW(IntPtr msg);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h,int n);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x,int y,int w,int hgt, uint flags);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h,StringBuilder title,int n);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool PostThreadMessage(uint id,int msg,IntPtr w,IntPtr l);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    static IntPtr[] handles=new IntPtr[2], fields=new IntPtr[2], checks=new IntPtr[2];
    [DllImport("user32.dll")] static extern IntPtr SendMessageW(IntPtr h,uint msg,IntPtr w,IntPtr l);
    public static int GetState(int n) { return (int)SendMessageW(checks[n],0xf0,IntPtr.Zero,IntPtr.Zero); }
    static uint tid;
    public static string Text(int n) {
        var sb=new StringBuilder(64);
        GetWindowText(fields[n],sb,64);
        return sb.ToString();
    }
    public static IntPtr[] Launch(){
        using(var ready=new ManualResetEventSlim()){
            var t=new Thread(()=>{
                tid=GetCurrentThreadId();
                for (int i=0;i<2;i++) {
                    IntPtr zero=IntPtr.Zero;
                    var h=CreateWindowEx(0x08000080, "STATIC","Sample "+i,0x00cf0000, 64+300*i, 76, 290,260,zero,zero,zero,zero);
                    handles[i]=h;
                    fields[i]=CreateWindowEx(0,"EDIT","",0x50800000,6,6,200,32,h,(IntPtr)101,zero,zero);
                    CreateWindowEx(0,"BUTTON","Apply",0x50000000,6,42,96,28,h,(IntPtr)102,zero,zero);
                    CreateWindowEx(0,"EDIT","",0x50800020,6,78,200,32,h,(IntPtr)103,zero,zero);
                    CreateWindowEx(0,"BUTTON","Repeat",0x50000000,6,116,96,28,h,(IntPtr)104,zero,zero);
                    CreateWindowEx(0,"BUTTON","Repeat",0x50000000,120,116,96,28,h,(IntPtr)105,zero,zero);
                    checks[i]=CreateWindowEx(0,"BUTTON","Active",0x50000003,6,150,96,28,h,(IntPtr)106,zero,zero);
                    ShowWindow(h,4);
                    SetWindowPos(h,(IntPtr)1,0,0,0,0,19);
                }
                IntPtr msg=Marshal.AllocHGlobal(96);
                ready.Set();
                while(GetMessage(msg,IntPtr.Zero,0,0)>0) DispatchMessageW(msg);
                Marshal.FreeHGlobal(msg);
            });
            t.IsBackground=true;
            t.Start();
            if(!ready.Wait(5000)) throw new TimeoutException();
        }
        return handles;
    }
    public static void Stop(){PostThreadMessage(tid,18,IntPtr.Zero,IntPtr.Zero);}
}
"@
}
$profileDir=Join-Path ([IO.Path]::GetTempPath()) ('codex-test-'+[guid]::NewGuid())
$dir=[IO.Directory]::CreateDirectory((Join-Path $profileDir 'codex.rs')).FullName
$file=Join-Path $dir 'uia-target.dpapi'
function Save-FixtureGrant {
    $bytes=[Text.Encoding]::UTF8.GetBytes(($grant|ConvertTo-Json -Depth 4 -Compress))
    [IO.File]::WriteAllBytes($file,[Security.Cryptography.ProtectedData]::Protect($bytes,$null,[Security.Cryptography.DataProtectionScope]::CurrentUser))
}
function Invoke-WindowTool([string]$name, [hashtable]$parameters, [switch]$ExpectFailure){
    $argsText=@{jsonrpc='2.0';id=1;method='tools/call';params=@{name=$name;arguments=$parameters}}|ConvertTo-Json -Depth 8 -Compress
    $clock=[Diagnostics.Stopwatch]::StartNew()
    $hostProcess.StandardInput.WriteLine($argsText)
    $line=$hostProcess.StandardOutput.ReadLineAsync()
    if (!$line.Wait(12000)) {throw 'MCP timeout'}
    $script:ms=$clock.Elapsed.TotalMilliseconds
    $result=($line.Result|ConvertFrom-Json).result
    if (!$result -or $result.isError -ne $ExpectFailure.IsPresent) {throw "Unexpected reply from $name $($line.Result)"}
    if (!$ExpectFailure){$result.content[0].text|ConvertFrom-Json}
}
try{
    $h=[WindowFixture]::Launch()
    $windows=@(foreach($n in 0,1){@{id="win$n";pid=$PID;hwnd=$h[$n].ToInt64();label="Sample $n"}})
    $grant=@{windows=$windows;nonce=[guid]::NewGuid().ToString();until=[DateTimeOffset]::UtcNow.ToUnixTimeSeconds()+240}
    if($Legacy){$grant+=$windows[0]}
    Save-FixtureGrant
    $info=[Diagnostics.ProcessStartInfo]::new($exe,'--control-mcp')
    $info.Environment['LOCALAPPDATA']=$profileDir
    $info.CreateNoWindow=$true
    $info.UseShellExecute=$false
    $info.RedirectStandardInput=$true
    $info.RedirectStandardOutput=$true
    $fg=[WindowFixture]::GetForegroundWindow()
    $hostProcess=[Diagnostics.Process]::Start($info)
    $hostProcess.StandardInput.AutoFlush=$true
    $data=Invoke-WindowTool inspect_window @{window='win0'}
    Write-Output "First inspection inc. process start $([math]::Round($ms,2)) ms"
    if($data.controls.aid -contains '103'){throw 'Password edit exposed'}
    $edit=($data.controls|Where-Object role -eq 50004|Select-Object -First 1)
    if(!$edit){throw 'Missing text field'}
    $stale=$edit.id
    $field=$edit.aid
    if(!$Legacy){
        if((Invoke-WindowTool list_windows @{}).windows.Count -ne 2){throw 'Window count'}
        Invoke-WindowTool act_on_window @{window='win1';steps=@(@{id=$stale;op='set';value='x'})} -ExpectFailure
        Invoke-WindowTool act_on_window @{window='win0';steps=@(@{id=$stale;op='set';value='x'});after=@{window='win1'}} -ExpectFailure
        $filter=Invoke-WindowTool inspect_window @{window='win0';query='ppl'}
        if ($filter.controls.Count -ne 1 -or $filter.controls[0].label -ne 'Apply'){throw 'Failed query'}
        Invoke-WindowTool act_on_window @{window='win0';steps=@(@{id=$stale;op='set';value='x'})} -ExpectFailure
        Invoke-WindowTool act_on_window @{window='win1';steps=@(@{label='Repeat';op='invoke'})} -ExpectFailure
        Invoke-WindowTool act_on_window @{window='win1';steps=@(@{aid='103';op='set';value='x'})} -ExpectFailure
        $batch=Invoke-WindowTool act_on_window @{window='win1';steps=@(@{aid=$field;op='set';value='hello'},@{label='Apply';op='invoke'},@{label='Active';op='toggle'});after=@{query='Active';limit=1}}
        if($batch.completed -ne 3 -or $batch.view.window -ne 'win1' -or $batch.view.controls[0].label -ne 'Active'){throw 'Missing post-action snapshot'}
        for($n=0; $n -lt 15 -and ![WindowFixture]::GetState(1); $n++){Start-Sleep -Milliseconds 10}
        if([WindowFixture]::GetState(1) -ne 1 -or [WindowFixture]::GetState(0) -ne 0){throw 'Wrong toggle state'}
        if([WindowFixture]::Text(1) -ne 'hello' -or [WindowFixture]::Text(0)){throw 'Wrong target'}
    }
    $results=foreach($i in 1..$Samples){
        $tree=Invoke-WindowTool inspect_window @{window='win0'}
        $read=$ms
        $id=($tree.controls|Where-Object role -eq 50004|Select-Object -First 1).id
        $null=Invoke-WindowTool act_on_window @{steps=@(@{op='set';id=$id;value="val$i"})}
        $act=$ms
        if([WindowFixture]::Text(0) -ne "val$i"){throw 'Edit failed'}
        $direct=$null
        if(!$Legacy){
            $null=Invoke-WindowTool act_on_window @{window='win0';steps=@(@{op='set';aid=$field;value="fast$i"})}
            $direct=$ms
            if([WindowFixture]::Text(0) -ne "fast$i"){throw 'Direct action failed'}
        }
        [PSCustomObject]@{read=$read;act=$act;both=$read+$act;direct=$direct}
    }
    foreach($key in 'read','act','both','direct'){
        if ($Legacy -and $key -eq 'direct'){continue}
        $v=@($results.$key | Sort-Object)
        $median=($v[[Math]::Floor(($Samples-1)/2)]+$v[[Math]::Floor($Samples/2)])/2
        Write-Output ("{0} ms n={1} median={2:N2} p95={3:N2}" -f $key,$Samples,$median,$v[[int][Math]::Ceiling($Samples*0.95)-1])
    }
    if(!$Legacy){
        $fresh=Invoke-WindowTool act_on_window @{window='win0';steps=@(@{id=$id;op='set';value='fresh'});after=@{}}
        Invoke-WindowTool act_on_window @{window='win0';steps=@(@{id=$id;op='set';value='stale'})} -ExpectFailure
        $id=($fresh.view.controls|Where-Object role -eq 50004|Select-Object -First 1).id
        $null=Invoke-WindowTool act_on_window @{window='win0';steps=@(@{id=$id;op='set';value='reused'})}
        if([WindowFixture]::Text(0) -ne 'reused'){throw 'Failed to reuse refreshed control'}
        $grant.nonce=[guid]::NewGuid().ToString()
        Save-FixtureGrant
        Invoke-WindowTool act_on_window @{window='win0';steps=@(@{id=$id;op='set';value='x'})} -ExpectFailure
        $grant.until=0
        Save-FixtureGrant
        Invoke-WindowTool inspect_window @{window='win0'} -ExpectFailure
    }
    Remove-Item -LiteralPath $file
    Invoke-WindowTool act_on_window @{steps=@(@{op='set';id=$id;value='x'})} -ExpectFailure
    if([WindowFixture]::GetForegroundWindow() -ne $fg){throw 'Foreground changed during test'}
    Write-Output 'Passed. Grant revoked, foreground unchanged.'
}finally{
    if($hostProcess){
        $hostProcess.StandardInput.Close()
        if(!$hostProcess.WaitForExit(3000)){$hostProcess.Kill()}
        $hostProcess.Dispose()
    }
    [WindowFixture]::Stop()
    if (Test-Path -LiteralPath $file){Remove-Item -LiteralPath $file}
    [IO.Directory]::Delete($dir)
    [IO.Directory]::Delete($profileDir)
}
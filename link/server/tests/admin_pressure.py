"""Stress the same console used at /, with no credentials or outside traffic."""
from pathlib import Path
import json
import os

from playwright.sync_api import sync_playwright
from admin_ui import FIXTURE, HTML


DATA = FIXTURE + r"""
sessionStorage.setItem('signedIn','yes');
const fixtureFetch=window.fetch;
const epoch=Math.floor(Date.now()/1000), GiB=2**30;
const clients=Array.from({length:1000},(_,i)=>({
    user:'sample-'+String(1000+i),id:'qa-device-'+i,label:i%5?'Workstation '+i:'工作设备 · 较长的标签 · '+i,
    online:i%4!==0,working:i%4===1,expires:epoch+3600,grants:0
}));
window.fetch=async (...args)=>{
    const response=await fixtureFetch(...args);
    const op=JSON.parse(args[1].body).op;
    if(!response.ok || (op!=='admin' && op!=='metrics')) return response;
    const data=await response.json();
    if(op==='admin'){
        data.users=clients.map(d=>[d.user,false,1]);
        data.devices=clients;
        Object.assign(data.stats,{users:1000,devices:1000,working:250,online:750});
        data.connections=clients.slice(0,500).map((d,i)=>({
            src:d.id,dst:clients[i+500].id,allowed:i%4!==1,revision:'r-'+i,until:epoch+3600
        }));
        data.logs=Array.from({length:2000},(_,i)=>[epoch-i,clients[i%1000].user,'login',clients[i%1000].id]);
    } else {
        Object.assign(data,{
            host:{cpuModel:'QA · 8 vCPU',system:'Linux',kernel:'6.6',arch:'x86_64',
                  processCount:124,received:25*GiB,sent:11*GiB,binary:3700080,inodes:{total:900000,used:45200}},
            relay:{...data.relay,viewers:18,attachments:{used:30*2**20,total:2*GiB}},
            cores:8,uptime:734023,service:{cpu:4,rss:80000000},cpu:31,
            disk:{total:100*GiB,used:36*GiB,available:64*GiB,read:1e6,write:1e5},
            memory:{total:16*GiB,used:6*GiB},swap:{total:2*GiB,used:0},network:{rx:100000,tx:180000},
            history:Array.from({length:60},(_,i)=>({
                ts:data.ts-(59-i)*5,cpu:24+Math.sin(i*.6)*11+(i%10),mem:36+(i%5),
                rx:1e6+i%6*99999,tx:1e5+i%7*7612,serviceCpu:3+i%5,read:1e5,write:1e4
            }))
        });
    }
    return Response.json(data);
};
"""

PROBE = r"""async () => {
    const frame=()=>new Promise(resolve=>requestAnimationFrame(resolve));
    const at=id=>document.getElementById(id);
    const groups=['overview','devices','accounts','audit','connections','codes'];
    const tap=id=>document.querySelector('[data-tab="'+id+'"]').click();
    const blank=[], wide=[], times=[], frames=[], refresh=[];
    const check=id=>{
        const item=at(id);
        if(item.hidden || item.getBoundingClientRect().height<70 ||
            getComputedStyle(item).opacity<.75 || !at('gate').hidden ||
            groups.filter(g=>!at(g).hidden).length!==1) blank.push(id);
        if(document.documentElement.scrollWidth>innerWidth+1) wide.push(id);
    };
    for(let i=1;i<=60;i++){
        const id=groups[i%groups.length],start=performance.now();
        tap(id); check(id);
        times.push(performance.now()-start);
        await frame();
        check(id);frames.push(performance.now()-start);
    }
    tap('devices');
    const devices=at('devs');
    const before=[...devices.querySelectorAll('.entry')];
    if(before.length!==12)throw Error('Unexpected page size '+before.length);
    for(let i=0;i<10;i++){
        const start=performance.now();
        await load();check('devices');
        refresh.push(performance.now()-start);
        await frame();
    }
    const reused=before.filter(item=>devices.contains(item)).length;
    const firstY=Math.ceil(before[0].getBoundingClientRect().top);
    const last=devices.querySelector('.pager:last-child button:last-child');
    if(!last || last.getBoundingClientRect().height<30)throw Error('Missing bottom pager');
    last.click();await frame();
    if(devices.contains(before[0]))throw Error('Could not change page');
    devices.querySelector('.pager:last-child button:first-of-type').click();await frame();
    if(!devices.textContent.includes('sample-1000'))throw Error('Could not restore first page');
    tap('overview');await frame();
    const p95=values=>Number(values.sort((a,b)=>a-b)[Math.ceil(.95*values.length)-1].toFixed(2));
    return {switch:p95(times),nextFrame:p95(frames),refresh:p95(refresh),
        firstY,retention:reused,blank:[...new Set(blank)],wide:[...new Set(wide)],
        apiErrors:protocolErrors.length,free:at('freeDisk').textContent};
}"""

if __name__ == "__main__":
    url = "https://console.invalid/"
    screenshots = os.environ.get("POCKET_SCREENS")
    with sync_playwright() as pw:
        browser = pw.chromium.launch()
        success = True
        for width,height in [(1440,960), (360,780), (760,360), (568,320)]:
            errors = []
            page = browser.new_page(viewport=dict(width=width, height=height), locale="zh-CN",has_touch=width<800)
            page.on('pageerror', lambda e: errors.append(str(e)))
            page.route("**/*", lambda route: route.fulfill(body=HTML,content_type="text/html; charset=utf-8")
                        if route.request.url == url else route.abort())
            page.add_init_script(DATA)
            page.goto(url)
            page.wait_for_function("document.getElementById('cpuName').textContent.includes('QA')",timeout=7000)
            result = page.evaluate(PROBE)
            print(width, json.dumps(result,ensure_ascii=False),errors,flush=True)
            success &= not (result['blank'] or result['wide'] or result['apiErrors'] or errors)
            success &= result['retention']==12 and '64' in result['free']
            success &= result['firstY'] + 60 <= height
            success &= result['switch']<50 and result['nextFrame']<100 and result['refresh']<100
            if screenshots:
                for tab in ["overview","devices"]:
                    page.locator(f'[data-tab="{tab}"]').evaluate("el=>el.click()")
                    page.wait_for_timeout(330)
                    page.screenshot(path=Path(screenshots) / f"admin-{tab}-{width}.png")
            page.close()
        browser.close()
        if not success:
            raise SystemExit(1)

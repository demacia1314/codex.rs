"""Reproduce standalone safe areas and stale visual viewport after keyboard dismissal.

Usage: python pocket_viewport.py [path/to/previous/pocket]
Height and insets are synthetic. This checks page geometry, not iOS hardware.
"""
import functools
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import sys
import threading

from playwright.sync_api import sync_playwright

APP = Path(sys.argv[1]).resolve() if len(sys.argv)>1 else Path(__file__).resolve().parents[2]/'pocket'
SCREENS = os.getenv("POCKET_SCREENS")


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self,*args):
        pass


def test(engine,url):
    browser=engine.launch()
    faults=[]
    try:
        for w,h,top,bottom,side in [(402,874,62,34,0),(393,852,59,34,0),(320,640,20,0,0),
                                     (874,402,0,21,60),(1024,760,25,20,0)]:
            p=browser.new_page(viewport={"width":w,"height":h},is_mobile=True,has_touch=True,locale="zh-CN",
                               reduced_motion="reduce",service_workers="block")
            p.on("pageerror",lambda error:faults.append(str(error)))
            p.add_init_script("""Object.defineProperty(navigator,'standalone',{value:true});
             const rect=new EventTarget();Object.assign(rect,{height:innerHeight-64,offsetTop:0,scale:1});
             Object.defineProperty(window,'visualViewport',{get:()=>rect});""")
            p.goto(url)
            p.add_style_tag(content=f""":root{{--safe-t:{top}px;--safe-b:{bottom}px}}
                main{{--safe-l:{max(side,18)}px;--safe-r:{max(side//2,18)}px}}""")
            p.evaluate("""()=>{
                session={user:'alex',id:'here',token:'fixture'};connected=true;
                devices=[{id:'pc',user:'alex',online:true,connected:true,label:'Studio PC'},
                  ...Array.from({length:4},(_,i)=>({id:'old'+i,user:'alex',online:false,label:'iPhone'})),
                  {id:'here',user:'alex',label:'iPhone',online:true,connected:true,mobile:true}];
                $('#auth').hidden=$('#register').hidden=$('#authNote').hidden=true;
                home.paint();
                visualViewport.height=innerHeight-64;
                visualViewport.dispatchEvent(new Event('resize'));
            }""")
            p.wait_for_timeout(100)
            def probe():
                return p.evaluate("""()=>{
                   const box=s=>$(s).getBoundingClientRect(),nav=box('#homeTabs'),touch=box('#homeTabs button');
                   return [innerHeight-nav.bottom,innerHeight-touch.bottom,nav.left,innerWidth-nav.right,
                     box('#welcome').bottom-nav.top,box('#install').height,box('main').top,innerWidth,innerHeight,
                     $('#starts').scrollWidth-$('#starts').clientWidth];
                }""")
            before=probe()
            print(engine.name,w,h,"bottom gap, touch clearance, edges, overlap, install, top, size, overflow",before,flush=True)
            if SCREENS and w in (402,874):
                p.screenshot(path=Path(SCREENS)/(engine.name+'-standalone-'+str(w)+'.png'))
            assert all(abs(a-b)<=1 for a,b in zip(before,[0,bottom,0,0,0,0,0,w,h,0])),before
            assert p.locator('#starts .offlineGroup .phone').count()==1
            assert p.evaluate("""([left,right])=>{
                const tabs=Array.from(document.querySelectorAll('#homeTabs button'));
                return tabs.length===4 && tabs[0].getBoundingClientRect().left>=left-1 &&
                    tabs.at(-1).getBoundingClientRect().right<=innerWidth-right+1;
            }""",[max(side,18),max(side//2,18)])
            for tab in ('chats','friends','me','devices'):
                p.tap('#homeTabs [data-tab="'+tab+'"]')
                assert probe()==before,(tab,before,probe())
            assert p.evaluate("""()=>{
                sheet('Test');const field=el('input');$('#contents').append(field);field.focus();
                visualViewport.height=innerHeight-210;visualViewport.offsetTop=30;viewport();
                return $('#shade').getBoundingClientRect().bottom===innerHeight-180
                   && $('main').classList.contains('ime');
            }""")
            # Simulate Safari retaining the keyboard's visual height and offset after blur.
            p.evaluate("""()=>{$('#contents input').blur();closeSheet();window.dispatchEvent(new Event('pageshow'));}""")
            p.wait_for_timeout(420)
            assert probe()==before and not p.evaluate("$('main').classList.contains('ime')")
            p.evaluate("""()=>{document.documentElement.dataset.theme='light';}""")
            assert probe()==before
            if SCREENS and w==402:
                p.screenshot(path=Path(SCREENS)/(engine.name+'-standalone-light.png'))
            p.close()
        assert not faults,faults
    finally:
        browser.close()


if __name__=='__main__':
    handler=functools.partial(Quiet,directory=APP)
    with ThreadingHTTPServer(('127.0.0.1',0),handler) as server, sync_playwright() as pw:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        try:
            for engine in (pw.webkit,pw.chromium):
                test(engine,f'http://127.0.0.1:{server.server_port}/')
        finally:
            server.shutdown()

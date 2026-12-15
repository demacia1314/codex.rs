"""Run with the isolated Link fixture (never a production account)."""
import os
from pathlib import Path
import threading
import http.server
import http.client

# A loopback proxy lets us take the origin offline without disabling
# WebKit's service worker process or interfering with the actual relay.
online = True
class Origin(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if not online:
            try:
                # Consume the request before closing the connection. Otherwise
                # Windows can reset the socket and WebKit reports a CORS failure
                # instead of the intended deterministic HTTP 503.
                self.rfile.read(int(self.headers.get("Content-Length",0)))
                self.send_response(503)
                self.send_header("Content-Length","0")
                self.send_header("Cache-Control","no-store")
                self.end_headers()
            except ConnectionError:
                pass
            return
        conn = http.client.HTTPConnection("127.0.0.1", 29186, timeout=23)
        try:
            conn.request(self.command, self.path, self.rfile.read(int(self.headers.get("Content-Length",0))),
                         {k:self.headers[k] for k in ("Content-Type","Authorization") if k in self.headers})
            response = conn.getresponse()
            self.send_response(response.status)
            for k in ("Content-Type","Content-Security-Policy","Cache-Control"):
                if response.getheader(k):
                    self.send_header(k,response.getheader(k))
            self.end_headers()
            self.wfile.write(response.read())
        except (ConnectionError, TimeoutError):
            pass
        finally:
            conn.close()

    do_POST = do_GET

origin = http.server.ThreadingHTTPServer(("127.0.0.1",0),Origin)
threading.Thread(target=origin.serve_forever,daemon=True).start()
from playwright.sync_api import sync_playwright, expect

out = Path(os.environ.get("POCKET_SCREENS", "target"))
out.mkdir(exist_ok=True)
with sync_playwright() as pw:
    for engine, width, height in [(pw.webkit, 390, 844), (pw.chromium, 320, 640)]:
        b = engine.launch()
        page = b.new_page(viewport={"width": width, "height": height}, locale="zh-CN",
                          is_mobile=True, has_touch=True)
        page.set_default_timeout(6500)
        errors = []
        def failure(e):
            print('Page error',engine.name,'online' if online else 'offline',str(e),str(e.stack)[:300],flush=True)
            errors.append(str(e))
        page.on('pageerror', failure)
        if os.environ.get('POCKET_TRACE'):
            page.on('requestfailed', lambda r: print('failed',r.method,r.url.rsplit('/',1)[-1],r.failure,flush=True))
            page.on('framenavigated', lambda f: print('open',f.url,flush=True))
            page.on('response',lambda r: print('status',r.status,flush=True) if not r.ok else None)
        page.on('console',lambda m: print(m.text[:100]) if m.type=='error' and '503' not in m.text else None)
        def shot(name):
            page.wait_for_timeout(500)
            page.screenshot(path=out / ('pocket-' + engine.name + '-' + name + '.png'))
            assert page.evaluate('document.body.scrollWidth <= innerWidth')
        try:
            page.goto(f'http://127.0.0.1:{origin.server_port}/app/')
            shot("login")
            expect(page.locator('#swapTheme,#chooseFont')).to_have_count(0)
            page.fill('#user','alex')
            page.fill('#pass',os.environ['POCKET_TEST_PASSWORD'])
            page.tap('#login')
            def set_theme(title, mode):
                page.tap('#homeTabs [data-tab="me"]')
                page.locator('#starts .roster').filter(has_text=title).tap()
                expect(page.locator('html')).to_have_attribute("data-theme",mode)
            expect(page.locator('#homeTabs button')).to_have_count(4)
            expect(page.locator('#homeTabs button').first).to_have_attribute('data-tab','chats')
            set_theme('浅色模式','light')
            page.tap('#homeTabs [data-tab="devices"]')
            page.get_by_text('Studio PC',exact=False).first.tap()
            page.wait_for_selector('#prompt:visible')
            assert page.evaluate("document.querySelectorAll('#rows table').length") >= 1
            shot("light")
            page.tap('#back')
            set_theme('深色模式','dark')
            page.tap('#homeTabs [data-tab="chats"]')
            page.get_by_text('Studio PC',exact=False).first.tap()
            page.wait_for_selector('#prompt:visible')
            shot("chat")
            assert page.evaluate("document.querySelector('.toolbar').scrollWidth <= document.querySelector('.toolbar').clientWidth")
            plan = page.locator('#plan')
            old = plan.get_attribute('aria-pressed')
            plan.tap()
            expect(plan).to_have_attribute('aria-pressed','true' if old=='false' else 'false')
            page.tap('#model')
            slider = page.locator('input[type=range]')
            choose = page.locator('.modelPicker select')
            expect(slider).to_have_attribute('aria-valuetext','高')
            slider.press('Home')
            assert page.evaluate("prefs.effort===''")
            choose.select_option('1')
            expect(slider).to_have_attribute('aria-valuetext','持续')
            page.tap('.ticks button[data-effort=auto]')
            expect(slider).to_have_value('0')
            slider.press('ArrowRight')
            assert page.evaluate("prefs.effort==='none'")
            slider.press('End')
            shot("settings-all")
            choose.select_option('2')
            expect(slider).to_be_hidden()
            page.tap('#closeSheet')
            page.tap('#model')
            expect(slider).to_be_disabled()
            page.tap('#closeSheet')
            auto = 'Automatic ' + engine.name
            page.fill('#prompt',auto)
            page.tap('#send')
            page.wait_for_selector('#pending article',state='detached')
            expect(page.locator('#rows')).to_contain_text(auto)
            page.tap('#model')
            choose.select_option('0')
            expect(slider).to_have_attribute('aria-valuetext','高')
            page.tap('.ticks button[data-effort=low]')
            expect(slider).to_have_value('1')
            box=slider.bounding_box()
            x=box['x']+22
            y=box['y']+22
            page.mouse.move(x+(box['width']-44)/4,y)
            page.mouse.down()
            page.mouse.move(box['x']+box['width']-22,y,steps=8)
            page.mouse.up()
            expect(slider).to_have_value('4')
            slider.tap(position={'x':box['width']/2,'y':22})
            expect(slider).to_have_attribute('aria-valuetext','中')
            assert page.evaluate('''() => {
                const rail=document.querySelector('.ticks');
                const marks=[...rail.querySelectorAll('button')].map(b=>b.getBoundingClientRect());
                const {left,width}=rail.getBoundingClientRect();
                return marks.every((r,i)=>r.width>=40 && Math.abs(r.x+r.width/2-left-width*i/4)<=1);
            }''')
            shot("settings")
            page.tap('#closeSheet')
            page.fill('#prompt','Hello ' + engine.name)
            page.tap('#send')
            page.wait_for_selector('#pending article',state='detached')
            expect(page.locator('#rows')).to_contain_text('Hello')
            page.set_input_files('#picker',dict(name="photo.txt",mimeType="text/plain",buffer=b'z'*260001))
            page.tap('#send')
            page.wait_for_selector('#pending article',state='detached',timeout=12000)
            expect(page.locator('#rows')).to_contain_text('photo.txt')
            if engine.name=='chromium':
                # Use an in-memory oscillator, never the tester's microphone.
                page.evaluate('''() => {
                  const context = window.testAudio=new AudioContext();
                  const out=context.createMediaStreamDestination();
                  const osc=context.createOscillator();
                  const gain=context.createGain();
                  gain.gain.value=.002;
                  osc.connect(gain);gain.connect(out);osc.start();
                  Object.defineProperty(navigator.mediaDevices,'getUserMedia',{value:async()=>{
                    await context.resume();
                    return out.stream.clone();
                  }});
                }''')
                page.tap('#voice')
                hold=page.locator('#hold')
                where=hold.bounding_box()
                page.mouse.move(where['x']+where['width']*.5,where['y']+where['height']*.5)
                page.mouse.down()
                page.wait_for_selector('#recordBadge')
                shot('hold')
                page.wait_for_timeout(230)
                page.mouse.up()
                page.wait_for_selector('#listen')
                shot('voice')
                page.tap('#listen')
                page.wait_for_timeout(90)
                assert page.evaluate("sound && !sound.paused")
                page.tap('#send')
                page.wait_for_selector('#pending article',state='detached',timeout=12000)
                expect(page.locator('#rows .attachment').last).to_contain_text('语音')
                page.tap('#rows button.note')
                page.wait_for_timeout(100)
                assert page.evaluate("sound && !sound.paused && clips.size===1")
                page.tap('#rows button.note')
                assert page.evaluate("sound===null && audioURL===null")
                page.evaluate("testAudio.close()")
            shot('sent')
            page.evaluate("timeline.scrollTop=0")
            expect(page.locator("#latest")).to_be_enabled()
            shot('jump')
            page.tap('#latest')
            expect(page.locator("#latest")).to_be_disabled()
            page.wait_for_timeout(240)
            assert page.evaluate("gap()<2")
            page.fill('#prompt','draft')
            page.tap('#nav')
            page.get_by_text('Release notes',exact=False).first.tap()
            expect(page.locator('#title')).to_have_text('Release notes')
            assert page.evaluate("!clips.size && !sound")
            assert not page.input_value('#prompt')
            options = page.locator('#rows .asyncGroup button')
            expect(options).to_have_count(2)
            options.first.tap()
            expect(page.locator('#prompt')).to_have_value('运行结果')
            options.last.tap()
            expect(page.locator('#prompt')).to_have_value('改动记录与下一步建议')
            expect(options.last).to_have_attribute('aria-pressed','true')
            assert page.evaluate("!pending && view.rows.length===2")
            expect(page.locator('#rows .turnNotice')).to_have_text("本轮已结束，未收到最终回复")
            expect(page.locator('#rows article').last.locator('button,.by')).to_have_count(0)
            assert page.evaluate("""() => {
                const node = document.createElement("article");
                for (const [kind, label] of [["failed","本轮执行失败"],["interrupted","本轮已中断"]]) {
                    format({kind,text:"Private diagnostic",turnId:"private"},node);
                    if(node.textContent!==label || node.querySelector("button,.by"))return false;
                }
                format({text:"Next"},node);
                return !node.querySelector(".turnNotice") && !!node.querySelector(".by");
            }""")
            shot('questions')
            page.tap('#nav')
            page.locator('#contents .threadRow[data-thread="session-c"]').tap()
            expect(page.locator('#title')).to_have_text('Build checks')
            expect(page.locator('#queue,#halt')).to_have_count(0)
            expect(page.locator('#send')).to_have_text('停止')
            if engine.name=='webkit':
                choices=page.locator('#quick .asyncGroup button')
                expect(choices).to_have_count(2)
                expect(page.locator('#quick small')).to_have_count(0)
                assert choices.evaluate_all("(buttons)=>buttons.every(b=>b.clientHeight>=44 && b.scrollWidth<=b.clientWidth+1)")
                page.fill('#prompt','继续')
                page.set_input_files('#picker',dict(name="report.txt",mimeType="text/plain",buffer=b'q'*260001))
                shot('pinned')
                choices.first.tap()
                expect(page.locator('#quick')).to_be_hidden()
                expect(page.locator('#rows .asyncGroup')).to_have_count(0)
                expect(page.locator('#prompt')).to_have_value('继续')
                expect(page.locator('#file')).to_be_visible()
            else:
                page.set_input_files('#picker',dict(name="report.txt",mimeType="text/plain",buffer=b'q'*260001))
            page.fill('#prompt','Upload '+engine.name)
            expect(page.locator('#send')).to_have_text('发送')
            shot('busy')
            page.tap('#send')
            expect(page.locator('#rows')).to_contain_text('Upload '+engine.name,timeout=12000)
            expect(page.locator('#send')).to_have_text('停止')
            page.fill('#prompt','Steer '+engine.name)
            page.tap('#send')
            expect(page.locator('#rows')).to_contain_text('Steer '+engine.name)
            page.tap('#nav')
            page.locator('#contents .choice').filter(has_text='Image cache').first.tap()
            expect(page.locator('#prompt')).to_have_value('draft')
            page.locator('#rows .forkTurn').first.tap()
            expect(page.locator('#title')).to_have_text('分支 · Aurora')
            expect(page.locator('#rows article')).to_have_count(2)
            assert not page.input_value('#prompt')
            shot('fork')
            branch_id=page.evaluate("view.thread")
            assert branch_id.startswith('branch-')
            page.fill('#prompt','local before undo')
            page.tap('#nav')
            page.locator('#contents .choice').filter(has_text='撤回上一轮').first.tap()
            expect(page.locator('#title')).to_have_text('编辑 · Aurora')
            expect(page.locator('#rows article')).to_have_count(0)
            expect(page.locator('#prompt')).to_have_value('用勾股定理说明。')
            page.tap('#nav')
            forks=page.locator('#contents .threadRow').filter(has_text='分支 · Aurora')
            labels=forks.all_inner_texts()
            assert len(labels)==len(set(labels))
            if engine.name=='chromium':
                assert len(labels)>=2
                assert forks.first.get_attribute('data-thread')!=branch_id
            origin_row=page.locator('.threadRow[data-thread="'+branch_id+'"]')
            expect(origin_row).to_contain_text('草稿')
            origin_row.tap()
            expect(page.locator('#prompt')).to_have_value('local before undo')
            assert page.evaluate("view.thread")==branch_id
            page.tap('#nav')
            page.locator('#contents .choice').filter(has_text='Image cache').first.tap()
            expect(page.locator('#prompt')).to_have_value('draft')
            expect(page.locator('#rows')).to_contain_text('Hello')
            page.tap('#nav')
            page.locator('#contents .choice').filter(has_text='Release notes').first.tap()
            expect(page.locator('#prompt')).to_have_value('改动记录与下一步建议')
            expect(options.last).to_have_attribute('aria-pressed','true')
            options.first.tap()
            expect(page.locator('#prompt')).to_have_value('运行结果')
            if page.evaluate("'serviceWorker' in navigator"):
                page.evaluate("navigator.serviceWorker.ready.then(() => true)")
                page.reload()
                page.wait_for_selector('#starts button')
                assert page.evaluate("!!navigator.serviceWorker.controller")
                online = False
                page.reload()
                assert page.evaluate("fetch('./').then(r=>r.ok)")
                expect(page.locator('#subtitle')).to_contain_text('重连中')
                online = True
                page.evaluate("window.dispatchEvent(new Event('online'))")
                page.wait_for_selector('#starts button')
                urls=page.evaluate("""async()=> (await Promise.all((await caches.keys()).map(async k=>
                    (await (await caches.open(k)).keys()).map(r=>r.url)))).flat()""")
                assert urls and not any('/api' in url for url in urls)
            assert not errors, errors
            print(engine.name,"passed")
        except Exception:
            print(errors,page.locator('body').inner_text()[:450])
            shot('error')
            raise
        finally:
            b.close()
origin.shutdown()

"""Exercise device, friend and account controls against an isolated relay only."""
from pathlib import Path
import os
from playwright.sync_api import sync_playwright, expect

origin='http://127.0.0.1:29186/app/'
screens=Path(os.environ.get("POCKET_SCREENS","target"))
screens.mkdir(parents=True,exist_ok=True)

def check(engine):
    b=engine.launch()
    errors=[]
    def open_page(user,label,width):
        p=b.new_page(viewport={"width":width,"height":760},locale="zh-CN",
                     is_mobile=True,has_touch=True,service_workers="block")
        p.set_default_timeout(6500)
        p.on("pageerror",lambda e:errors.append(str(e)))
        p.goto(origin)
        p.fill('#user',user)
        p.fill('#pass',os.environ['POCKET_TEST_PASSWORD'])
        p.fill('#deviceName',label)
        p.tap('#login')
        expect(p.locator('#starts')).to_contain_text(label)
        return p
    def tab(p,name):
        p.tap('#homeTabs button[data-tab="'+name+'"]')
    def row(p,label):
        return p.locator('#starts .roster').filter(has_text=label).first
    def sheet(p,label):
        return p.locator('#contents .choice').filter(has_text=label).first
    def submit(p,text):
        p.fill('.homeInput input',text)
        p.tap('.homeInput button')
    def shot(p,name):
        p.wait_for_timeout(260)
        assert p.evaluate("()=>[document.body,...document.querySelectorAll('#homeTabs,#starts,#welcome,.roster')].every(n=>n.scrollWidth<=n.clientWidth+1)")
        p.screenshot(path=screens/f'pocket-{engine.name}-{name}.png')
    def event(p,label):
        print(engine.name,label,flush=True)
    a=None
    try:
        a=open_page('alex','Iris-'+engine.name,390)
        f=open_page('morgan','Solar-'+engine.name,320)
        event(a,"both mobile clients online")
        tab(a,'me')
        row(a,'Iris-'+engine.name).tap()
        sheet(a,'修改设备名').tap()
        submit(a,'Studio iPhone '+engine.name)
        expect(a.locator('#starts')).to_contain_text('Studio iPhone '+engine.name)
        shot(a,'me')
        tab(a,'friends')
        row(a,'添加好友').tap()
        submit(a,'morgan')
        expect(a.locator('#starts')).to_contain_text('已发送申请')
        tab(f,'friends')
        expect(f.locator('#starts')).to_contain_text('请求添加你')
        row(f,'@alex').tap()
        sheet(f,'接受邀请').tap()
        expect(a.locator('#starts')).to_contain_text('未共享本机')
        shot(a,'friends')
        row(f,'@alex').tap()
        sheet(f,'允许申请给本机留言').tap()
        f.tap('#applyAction')
        tab(f,'devices')
        tab(a,'devices')
        solar='Solar-'+engine.name
        expect(row(a,solar)).to_contain_text('申请')
        shot(a,'devices')
        row(a,solar).tap()
        a.tap('#applyAction')
        expect(row(a,solar)).to_contain_text('等待确认')
        # The connection request has the same label as an owned phone,
        # so select it by the review badge, not by ordering.
        row(f,'待确认').tap()
        sheet(f,'允许留言').tap()
        expect(row(a,solar)).to_contain_text('留言')
        event(a,"grant and approval confirmed")
        row(a,solar).tap()
        sheet(a,'发送留言').tap()
        content="plain <i>note</i> "+engine.name
        submit(a,content)
        expect(f.locator('#starts')).to_contain_text(content)
        assert not f.locator('#starts .roster small i').count()
        shot(f,'note')
        tab(f,'friends')
        row(f,'@alex').tap()
        sheet(f,'关闭本机留言').tap()
        f.tap('#applyAction')
        expect(row(a,solar)).to_have_count(0)
        tab(a,'friends')
        row(a,'@morgan').tap()
        sheet(a,'删除好友').tap()
        a.tap('#applyAction')
        expect(row(f,'@alex')).to_have_count(0)
        expect(row(a,'@morgan')).to_have_count(0)
        for p in (a,f):
            tab(p,'me')
            row(p,'退出登录').tap()
            p.tap('#applyAction')
            expect(p.locator('#auth')).to_be_visible()
            assert p.evaluate("!sessionStorage.getItem('pocket') && !document.querySelector('#starts').childElementCount")
        assert not errors,errors
        event(a,"note, revocation, sign-out OK")
    except Exception:
        if a:
            for i,p in enumerate(b.contexts):
                for page in p.pages:page.screenshot(path=screens/f'roster-failed-{i}.png')
        print('UI errors',errors,flush=True)
        raise
    finally:
        b.close()

if __name__=='__main__':
    with sync_playwright() as pw:
        for engine in (pw.webkit,pw.chromium):check(engine)

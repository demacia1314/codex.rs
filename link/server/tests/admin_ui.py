"""Offline UI regression checks. Run with Python 3 and Playwright Chromium."""

from pathlib import Path

from playwright.sync_api import expect, sync_playwright


HTML = Path(__file__).resolve().parents[1].joinpath("admin.html").read_text("utf-8")
URL = "https://console.invalid/codex-link/admin"
FIXTURE = r"""
window.calls = [];
window.fault = Number(sessionStorage.getItem('failOnce'));
sessionStorage.removeItem('failOnce');
window.protocolErrors = [];
window.writes = [];
Object.defineProperty(navigator, 'clipboard', { value: {
    writeText: async s => {
        if (window.blocked) throw Error('Clipboard blocked');
        writes.push(s);
    }
}});
window.fetch = async (url, options) => {
    const endpoint = new URL(url,location);
    const headers = new Headers(options.headers);
    if (endpoint.href !== location.href+'/api' || options.method !== 'POST'
        || options.credentials !== 'same-origin' || headers.has('authorization')
        || headers.get('X-Codex-Admin') !== '1' || headers.get('Content-Type') !== 'application/json') {
        protocolErrors.push(endpoint.href);
    }
    const request = JSON.parse(options.body);
    calls.push(request.op);
    if (fault) return new Response('', {status: fault});
    const now = Math.floor(Date.now() / 1000);
    if (request.op==='login') {
        sessionStorage.setItem('signedIn','yes');
        return Response.json({authenticated:true});
    }
    if (!sessionStorage.getItem('signedIn')) return new Response('',{status:401});
    switch (request.op) {
        case 'logout':
        case 'logout_all':
            sessionStorage.removeItem('signedIn');
            return Response.json({});
        case 'copy_invite':
            if (request.id.length!==64) protocolErrors.push('Short id');
            return Response.json({code:window.badCopy ? request.id : 'ABCD'});
        case 'save_invite':
            if (request.id!=='b'.repeat(64) || request.code!=='ABCD') {
                return new Response('',{status:400});
            }
            window.saved = true;
            return Response.json({});
        case 'metrics': return Response.json({
            ts:now, version:'test', disk:{used:20, total:100, available:80},
            cpu:24,cores:4,load:[1.5,4,5],
            history:[{ts:now-300,cpu:52},{ts:now-295,cpu:38},{ts:now-290,cpu:28}],
            relay:{requests:150,errors:30,pending:1,inflight:2,latencyMs:2.25},
            processes:[{pid:123, name:'fixture', cpu:1, rss:12345}]
        });
        case 'admin': {
            if (window.hold) return new Promise(resolve => {window.late = resolve});
            if(window.emptyData)return Response.json({
                now,stats:{users:0, devices:0, online:0, disabled:0, working:0, registration:false},
                logs:[],users:[],devices:[],connections:[],invites:[]
            });
            return Response.json({
                now, stats:{users:2, devices:2, online:1, disabled:0, working:1, registration:true},
                logs:Array.from({length:2000}, (_,i) => i===1999?[now-i,'user','settings','device0']:[now-i,'user','login','Workstation']),
                users:[['user',false,1],['user2',false,1]],
                devices:['user','user2'].map((user,i) => ({
                    user, id:'device'+i, label:!i?'Workstation':'工作室-'+('LongName'.repeat(7)), online:!i,
                    working:!i, expires:now+300, grants:0
                })),
                connections:[{src:'device0', dst:'device1', allowed:false, until:now+300}],
                inviteHistory:window.paged?{page:request.invitePage||0,size:100,total:201}:undefined,
                invites:window.paged ? [
                    ['b'.repeat(64),null,null,true],
                    ...Array.from({length:request.invitePage===2?1:100},(_,i)=>[
                        String(i+(request.invitePage||0)*100).padEnd(64,'a'),0,null,true
                    ]),
                ]:[
                    ...window.created ? [['a'.repeat(64),null,null,true]] : [],
                    ['b'.repeat(64),null,null,!!window.saved],
                    ['c'.repeat(64),0,null,true],
                    ['d'.repeat(64),now-300,null,true],
                    ['e'.repeat(64),null,'user',true],
                    ['f'.repeat(64),0,null,false]
                ]
            });
        }
        case 'invite':
            if (!request.neverExpires) throw Error('Expected no expiry');
            window.created = true;
            return Response.json({id:'a'.repeat(64), code:'ABCD', expires:null});
        default: throw Error('Unexpected mutation');
    }
};
"""


def checks(page):
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.route(
        "**/*",
        lambda r: r.fulfill(body=HTML, content_type="text/html; charset=utf-8")
        if r.request.url == URL
        else r.abort(),
    )
    page.add_init_script(FIXTURE)
    page.clock.install()
    page.goto(URL)
    find = page.locator

    def ready():
        expect(find("[aria-busy=true]")).to_have_count(0)

    def burst(selector):
        find(selector).evaluate("b => { for(let i=0; i<40; i++) b.click() }")

    def tab(name):
        find(f'[data-tab="{name}"]').evaluate("b => b.click()")

    def login():
        expect(find("#gate")).to_be_visible()
        expect(find("#loginError")).to_be_empty()
        find("#adminPassword").fill("fixture")
        burst("#signIn")
        expect(find("#serverVer")).to_have_text("vtest")
        ready()

    login()
    assert page.evaluate("calls") == ["admin", "login", "admin", "metrics"]
    assert not page.evaluate("protocolErrors")
    page.reload()
    expect(find("#serverVer")).to_have_text("vtest")
    assert page.evaluate("calls") == ["admin", "metrics"]
    expect(find("#processes tbody tr")).to_have_count(0)
    expect(find("#activeWork strong")).to_have_text(["1", "0", "1"])
    expect(find("#pendingCount strong")).to_have_text(["0", "1"])
    expect(find("#inviteTypes strong")).to_have_text(["0", "1"])
    expect(find("#loadAvg strong")).to_have_text(["1.50", "4.00", "5.00"])
    # Inspection should move only the marker. The fixed timeline keeps its
    # origin and midpoint, including when the oldest/newest sample is picked.
    graph = find("#graph")
    midpoint = find("#axisMid").text_content()
    graph.press("Home")
    expect(find("#value0")).to_have_text("52.0%")
    expect(find("#sampleTime")).to_have_text(find("#axisStart").text_content())
    assert find("#axisMid").text_content() == midpoint
    graph.press("End")
    expect(find("#sampleTime")).to_have_text(find("#axisEnd").text_content())
    graph.press("Escape")
    expect(find("#sampleTime")).to_be_hidden()
    expect(find("#value0")).to_have_text("24.0%")
    find('[data-plot="net"]').click()
    expect(find("#plotText")).to_contain_text("暂无")
    find('[data-plot="host"]').click()
    find("#toProcesses").click()
    expect(find("#processSearch")).to_be_focused()
    expect(find("#processes tbody tr")).to_have_count(1)
    expect(find("#requestMix strong")).to_have_text(["120", "30"])
    expect(find("#serviceMetrics")).to_be_hidden()
    find("#diagnostics > summary").click()
    expect(find("#serviceMetrics")).to_be_visible()
    for width in (284, 320, 390, 570, 640, 780, 781, 1140):
        page.set_viewport_size({"width": width, "height": 820})
        for name in ("overview", "accounts", "devices", "connections", "codes", "audit"):
            tab(name)
            assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), (width, name)
            if name == "overview":
                assert page.evaluate("""Array.from(document.querySelectorAll(
                    '.metrics button,.metrics .distribution,#requestStats'
                )).every(n=>n.scrollWidth<=n.clientWidth+1)"""), (width, name)
            if name == "devices":
                assert page.evaluate("""Array.from(document.querySelectorAll('#devs .entry')).every(
                    n=>n.querySelector('.grow').getBoundingClientRect().right <=
                       n.querySelector('button').getBoundingClientRect().left)"""), width

    # Run a burst after a sample is due. Cycling tabs must preserve visible
    # DOM nodes and prevent a fresh metrics request for every tab switch.
    page.clock.fast_forward(5200)
    page.evaluate("""() => {
        window.firstLog = document.querySelector('#logs .entry');
        window.before = calls.length;
        for(let i=0; i<40; i++)
            for(const b of document.querySelectorAll('[data-tab]')) b.click();
    }""")
    assert page.evaluate("firstLog === document.querySelector('#logs .entry')")
    assert page.evaluate("calls.length - before <= 1")
    find("#logState").select_option("remote")
    expect(find("#logs .entry")).to_have_count(1)
    expect(find("#logs .entry")).to_contain_text("调整会话设置")
    expect(find("#logs .entry")).to_contain_text("@user · Workstation")
    find("#logState").select_option("")
    tab("devices")
    filters = find("#deviceMix button")
    expect(filters).to_have_count(3)
    for index, (state, count) in enumerate([("working", 1), ("idle", 0), ("offline", 1)]):
        filters.nth(index).click()
        expect(filters.nth(index)).to_have_attribute("aria-pressed", "true")
        expect(find("#deviceState")).to_have_value(state)
        expect(find("#devs .entry")).to_have_count(count)
    filters.last.click()
    expect(find("#devs .entry")).to_have_count(2)
    page.set_viewport_size({"width": 320, "height": 820})
    title = find("#devs summary")
    closed_height = title.bounding_box()["height"]
    title.click()
    assert title.bounding_box()["height"] > closed_height
    title.click()
    page.set_viewport_size({"width": 1140, "height": 820})
    tab("connections")
    find("#linkFilter").fill("Workstation")
    expect(find("#linkStats")).to_contain_text("匹配 1 / 1")
    tab("accounts")
    find("#users .grow a").first.click()
    expect(find("#devs .entry")).to_have_count(1)
    find("#devs button").first.click()
    find("#decision [value=cancel]").click()
    ready()

    # The old, pre-write refresh arrives late and must not clear the session.
    tab("codes")
    page.evaluate("hold = true")
    burst("#refresh")
    assert page.evaluate("calls.filter(x => x==='admin').length") == 2
    page.evaluate("hold = false")
    find('[data-expiry="0,never"]').click()
    burst("#create")
    expect(find("#out")).to_have_text("ABCD")
    page.evaluate("late(new Response('',{status:401}))")
    ready()
    expect(find("#board")).to_be_visible()
    assert page.evaluate("calls.filter(x => x==='invite').length") == 1

    page.evaluate("fault = 500")
    find("#refresh").click()
    ready()
    expect(find("#updated")).to_have_attribute("data-stale", "true")
    expect(find("#out")).to_have_text("ABCD")
    page.evaluate("fault = 0")
    # The previous client forced a logout after one hour. New sessions survive
    # both that interval and a browser reload, without a JS session secret.
    page.clock.fast_forward(3_700_000)
    ready()
    expect(find("#board")).to_be_visible()
    expect(find("#out")).to_be_empty()
    history = find("#invites .entry")
    expect(history.nth(1)).to_contain_text("未保存原码")
    expect(history.nth(1).locator(".copy-invite")).to_have_count(0)
    history.nth(5).get_by_text("补录原码").click()
    expect(find("#record")).to_be_visible()
    find("#recordCancel").click()
    expect(history.nth(5)).to_contain_text("已撤销")
    for index, state in ((2, "已撤销"), (3, "已过期"), (4, "已使用")):
        burst(f"#invites .entry:nth-child({index+1}) .copy-invite")
        ready()
        expect(history.nth(index)).to_contain_text(state)
    assert page.evaluate("writes") == ["ABCD"] * 3
    assert page.evaluate("calls.filter(x => x === 'copy_invite').length") == 3

    page.evaluate("fault = 409")
    history.first.locator(".copy-invite").click()
    ready()
    expect(find("#msg")).to_contain_text("无法取回")
    page.evaluate("fault = 0; badCopy = true")
    history.first.locator(".copy-invite").click()
    ready()
    expect(find("#msg")).to_contain_text("未取回")
    assert len(page.evaluate("writes")) == 3
    page.evaluate("badCopy = false; blocked = true")
    history.first.locator(".copy-invite").click()
    expect(find("#manualCode")).to_have_value("ABCD")
    expect(find("#manual")).to_be_visible()
    page.clock.fast_forward(31_000)
    expect(find("#manualCode")).to_have_value("")
    expect(find("#manual")).to_be_hidden()
    assert len(page.evaluate("writes")) == 3

    history.nth(1).get_by_text("补录原码").click()
    find("#recordValue").fill("QQQQ")
    find("#recordSubmit").click()
    ready()
    expect(find("#recordError")).to_contain_text("不匹配")
    find("#recordValue").fill(" abcd ")
    burst("#recordSubmit")
    ready()
    expect(find("#record")).to_be_hidden()
    expect(find("#recordValue")).to_have_value("")
    expect(history.nth(1).locator(".copy-invite")).to_be_visible()
    assert not page.evaluate("protocolErrors")

    # Old records are server-paged. An automatic refresh must retain the
    # selected history block while active codes remain available separately.
    page.evaluate("paged = true; blocked = false")
    page.set_viewport_size({"width": 320, "height": 820})
    find("#refresh").click()
    ready()
    expect(find("#historyRange")).to_contain_text("1–100 / 201")
    burst("#older")
    ready()
    expect(find("#historyRange")).to_contain_text("101–200 / 201")
    find("#older").click()
    ready()
    find("#refresh").click()
    ready()
    expect(find("#historyRange")).to_contain_text("201–201 / 201")
    expect(history).to_have_count(1)
    expect(history.first).to_contain_text("200aaaaaaa")
    expect(find("#older")).to_be_disabled()
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    history.first.locator(".copy-invite").click()
    ready()
    assert page.evaluate("writes") == ["ABCD"] * 4
    find("#activeOnly").check()
    expect(history.first).to_contain_text("可用")
    expect(find("#inviteHistory")).to_be_hidden()
    find("#activeOnly").uncheck()
    find("#newest").click()
    ready()
    expect(history.first).to_contain_text("可用")
    page.evaluate("paged = false")
    page.set_viewport_size({"width": 1140, "height": 820})

    # Failed logout must leave the account usable for a retry.
    page.evaluate("fault = 500")
    find("#exit").click()
    ready()
    expect(find("#board")).to_be_visible()
    expect(find("#msg")).to_contain_text("尚未确认退出")
    page.evaluate("fault = 0")
    find("#exit").click()
    ready()
    expect(find("#gate")).to_be_visible()
    page.reload()
    login()
    page.evaluate("sessionStorage.setItem('failOnce','500')")
    page.reload()
    expect(find("#retry")).to_be_visible()
    expect(find("#exit")).to_be_visible()
    page.evaluate("fault = 0")
    find("#retry").click()
    ready()
    expect(find("#board")).to_be_visible()
    tab("audit")
    find("#logoutAll").click()
    find("#decision [value=cancel]").click()
    ready()
    assert "logout_all" not in page.evaluate("calls")
    find("#logoutAll").click()
    find("#approve").click()
    ready()
    assert "logout_all" in page.evaluate("calls")
    expect(find("#gate")).to_be_visible()
    login()
    tab("devices")
    filters.first.click()
    expect(filters.first).to_have_attribute("aria-pressed", "true")
    filters.first.focus()
    page.evaluate("window.previous = document.querySelector('#deviceMix button')")
    page.clock.fast_forward(31_000)
    ready()
    assert page.evaluate("document.activeElement===previous")
    expect(find("#deviceState")).to_have_value("working")
    page.evaluate("emptyData = true")
    find("#refresh").click()
    ready()
    expect(find("#deviceMix strong")).to_have_text(["0", "0", "0"])
    expect(find("#devs .entry")).to_have_count(0)
    tab("overview")
    assert page.evaluate("""Array.from(document.querySelectorAll('.metrics .segments i')).every(
        n=>n.getBoundingClientRect().width===0)""")
    page.evaluate("fault = 401")
    find("#refresh").click()
    ready()
    expect(find("#loginError")).not_to_be_empty()
    for selector in ("#out", "#logs", "#devs", "#deviceMix", "#requestMix", "#processes tbody"):
        expect(find(selector)).to_be_empty()
    assert not errors, errors


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser = pw.chromium.launch()
        try:
            checks(browser.new_page(reduced_motion="reduce", has_touch=True))
        finally:
            browser.close()

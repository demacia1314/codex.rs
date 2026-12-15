"""Exercise native provider transfer and the iOS device picker with temporary users."""
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
from playwright.sync_api import sync_playwright, expect
from pin_latency import rpc, test_binary
from upgrade import boot, HOST, PORT, FLAGS


def browser_transfer(engine, password, pc, phone, proposal):
    browser = engine.launch()
    try:
        page = browser.new_page(viewport={"width": 320, "height": 640}, is_mobile=True,
                                has_touch=True, locale="zh-CN", service_workers="block")
        errors = []
        page.set_default_timeout(9000)
        page.on("pageerror", lambda err: errors.append(str(err)))
        page.goto(f"http://{HOST}:{PORT}/app/")
        page.fill('#user', 'alex')
        page.fill('#pass', password)
        page.tap('#login')
        page.tap('#providerImport')
        form = page.locator('.providerForm')
        choices = form.locator('div button')
        expect(choices.first).to_have_attribute('aria-pressed', 'true')
        expect(choices.last).to_have_attribute('aria-pressed', 'false')
        source, dest = form.locator('select').all()
        source.select_option(pc['id'])
        dest.select_option(phone['id'])
        expect(source).to_have_value(pc['id'])
        assert source.locator('option').count() == 2
        if not proposal:
            choices.last.tap()
            expect(choices.last).to_have_attribute('aria-pressed', 'true')
        assert page.evaluate("""() => [...document.querySelectorAll('#sheet,#contents,.providerForm,label')]
            .filter(n=>n.clientWidth).every(n=>n.scrollWidth<=n.clientWidth+1)""")
        if os.getenv('POCKET_SCREENS'):
            page.wait_for_timeout(270)
            page.screenshot(path=Path(os.environ['POCKET_SCREENS']) / f'provider-{engine.name}.png')
        with page.expect_response(lambda r: r.url.endswith('/api') and
                                  r.request.post_data_json.get('op') == 'providers') as response:
            form.locator('button.primary').tap()
        assert response.value.ok
        req = response.value.request.post_data_json
        assert req['kind'] == 'suggest' and req['replace'] == proposal
        assert 'box' not in req and 'public' not in req and 'document' not in req
        inbox = rpc(phone, 'sync', providerProtocol=1)['actions']
        assert len(inbox) == 1, [a.get('provider', {}).get('kind') for a in inbox]
        message = inbox[0]['provider']
        assert message == dict(kind='suggest', transfer=req['transfer'], peer=pc['id'], replace=proposal)
        assert not rpc(phone, 'sync', providerProtocol=1, ack=[inbox[0]['receipt']])['actions']
        assert not errors, errors
        print(engine.name, "suggestion only, replace =", proposal, flush=True)
    finally:
        browser.close()


if __name__ == '__main__':
    server = Path(sys.argv[1]).resolve()
    cmd = [test_binary(), 'two_native_peers_exchange_providers_over_loopback']
    with socket.socket() as probe:
        probe.bind((HOST, PORT))
    with tempfile.TemporaryDirectory() as folder:
        admin_key, password = secrets.token_hex(20), secrets.token_hex(10)
        subprocess.run([server, 'init-admin'], input=admin_key.encode(),
                       cwd=folder, creationflags=FLAGS, check=True)
        with boot(server, folder):
            admin = rpc(None, 'login', admin=True, user='admin', password=admin_key, label='QA')
            pc = rpc(None, 'register', user='alex', label='Studio Desktop', password=password,
                     invite=rpc(admin, 'invite')['code'])
            phone = rpc(None, 'login', user='alex', label='Android', password=password)
            env = dict(os.environ, LINK_QA_HOST_ID=pc['id'], LINK_QA_PHONE_ID=phone['id'],
                       LINK_QA_HOST_TOKEN=pc['token'], LINK_QA_PHONE_TOKEN=phone['token'])
            trial = subprocess.run(cmd + ['--ignored', '--nocapture'], env=env,
                                   creationflags=FLAGS, timeout=85, stdout=subprocess.PIPE,
                                   stderr=subprocess.STDOUT)
            output = trial.stdout.decode('utf-8', errors='replace')
            print(output, flush=True)
            trial.check_returncode()
            assert output.count('provider exchange replace=') == 2 and '1 passed' in output
            with sync_playwright() as pw:
                for engine in (pw.webkit, pw.chromium):
                    for peer in (pc, phone):
                        # A test peer can finish as soon as it receives "done",
                        # before its next long poll returns the final receipt.
                        prior = rpc(peer, 'sync', providerProtocol=1)['actions']
                        assert all(a.get('provider',{}).get('kind') == 'done' for a in prior)
                        if prior:
                            assert not rpc(peer, 'sync', providerProtocol=1,
                                           ack=[a['receipt'] for a in prior])['actions']
                    browser_transfer(engine, password, pc, phone, engine.name == 'webkit')
        assert (Path(folder)/'link.sqlite3').is_file()
        for path in Path(folder).glob('link.sqlite3*'):
            assert b'never-in-snapshot' not in path.read_bytes()

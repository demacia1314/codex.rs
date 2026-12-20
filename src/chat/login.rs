use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignIn {
    Browser,
    DeviceCode,
    Fallback,
}

impl Chat {
    pub(crate) fn start_login(&mut self, kind: SignIn) {
        if !self.ready
            || self.any_busy()
            || self.login.is_some()
            || !self.account.is_empty()
            || self.external_auth.active().is_some()
            || self.external_auth.pending()
            || self.external_auth.refreshing()
            || self.waiting("account/login/start")
            || self.waiting("account/login/cancel")
            || self.waiting("account/logout")
            || self.waiting("account/read")
        {
            return;
        }
        self.error.clear();
        let method = match kind {
            SignIn::Browser => "chatgpt",
            SignIn::DeviceCode | SignIn::Fallback => "chatgptDeviceCode",
        };
        self.rpc("account/login/start", json!({"type":method}));
        if self.pending.contains_key(&self.serial) {
            self.login_start = Some((self.serial, kind));
        }
    }

    pub(crate) fn requesting_fallback(&self) -> bool {
        matches!(self.login_start, Some((_, SignIn::Fallback)))
    }

    pub(super) fn finish_login_start(&mut self, kind: SignIn, message: &Value) {
        let error = &message["error"];
        if !error.is_null() {
            // Only the matching browser request may start a device flow. A
            // failed device request, cancellation or auth refusal is terminal.
            if kind == SignIn::Browser
                && failure_description(error)
                    .to_ascii_lowercase()
                    .contains("failed to start login server")
            {
                self.start_login(SignIn::Fallback);
                if self.requesting_fallback() {
                    return;
                }
            }
            self.error = if kind == SignIn::Fallback {
                crate::i18n::text("登录回调端口不可用，获取设备码失败。请检查网络和 ChatGPT 的设备码登录设置后重试。").into()
            } else {
                error_message(error)
            };
            return;
        }
        let result = &message["result"];
        if let Some(mut login) = Login::parse(result)
            && login.code.is_some() == (kind != SignIn::Browser)
        {
            login.fallback = kind == SignIn::Fallback;
            self.login = Some(login);
        } else {
            self.error = crate::i18n::text("无法验证登录链接").into();
            if let Some(id) = result["loginId"].as_str().filter(|v| !v.is_empty()) {
                self.rpc("account/login/cancel", json!({"loginId":id}));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Chat, tokio::sync::mpsc::UnboundedReceiver<Value>) {
        let (engine, wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        chat.pending.clear();
        chat.ready = true;
        (chat, wire)
    }

    #[tokio::test]
    async fn isolated_login_handles_reserved_ports_or_cancels_browser_flow() {
        let (mut chat, mut wire) = setup();
        let ctx = Context::default();
        let home = tempfile::tempdir().unwrap();
        let gateway = Gateway::new(Settings::default()).unwrap();
        let mut engine = Engine::launch(ctx.clone(), gateway, Some(home.path().into()));
        // Forward only the browser request to the real Core. A fallback must
        // be observable without contacting the live device-code endpoint.
        chat.start_login(SignIn::Browser);
        let request = wire.try_recv().unwrap();
        let dispatch = async |engine: &mut Engine, request: Value| {
            let id = request["id"].clone();
            assert!(engine.send(request));
            tokio::time::timeout(std::time::Duration::from_secs(30), async {
                loop {
                    let packet = engine.events.recv().await.unwrap();
                    assert_ne!(packet["method"], "client/disconnected");
                    if packet["id"] == id {
                        return packet;
                    }
                }
            })
            .await
            .unwrap()
        };
        let response = dispatch(&mut engine, request).await;
        let failed = !response["error"].is_null();
        chat.receive_packet(&ctx, response);
        assert!(chat.error.is_empty());
        if failed {
            assert!(chat.requesting_fallback());
            assert_eq!(
                wire.try_recv().unwrap()["params"]["type"],
                "chatgptDeviceCode"
            );
        } else {
            let login = chat.login.as_ref().unwrap();
            chat.rpc("account/login/cancel", json!({"loginId":login.id}));
            let reply = dispatch(&mut engine, wire.try_recv().unwrap()).await;
            chat.receive_packet(&ctx, reply);
            assert!(chat.login.is_none() && chat.error.is_empty());
        }
    }

    #[tokio::test]
    async fn reserved_port_retries_once_and_handles_cancel_then_retry() {
        let (mut chat, mut wire) = setup();
        let ctx = Context::default();
        chat.start_login(SignIn::Browser);
        chat.start_login(SignIn::DeviceCode);
        let first = wire.try_recv().unwrap();
        assert_eq!(first["params"]["type"], "chatgpt");
        assert!(wire.try_recv().is_err());
        let failed = json!({"id":first["id"],"error":{"code":-32603,
            "message":"failed to start login server: permission denied (os error 10013)"}});
        chat.receive_packet(&ctx, failed.clone());
        chat.receive_packet(&ctx, failed);
        let second = wire.try_recv().unwrap();
        assert_eq!(second["params"]["type"], "chatgptDeviceCode");
        assert!(chat.requesting_fallback() && chat.error.is_empty() && wire.try_recv().is_err());
        chat.receive_packet(
            &ctx,
            json!({"id":second["id"],"result":{
            "type":"chatgptDeviceCode","loginId":"device","userCode":"TEST-ONLY",
            "verificationUrl":"https://auth.openai.com/codex/device"}}),
        );
        assert!(
            chat.login
                .as_ref()
                .is_some_and(|l| l.fallback && l.code.is_some())
        );
        chat.notify(
            json!({"method":"account/login/completed","params":{"loginId":"old","success":true}}),
        );
        assert!(chat.login.is_some() && wire.try_recv().is_err());
        chat.rpc("account/login/cancel", json!({"loginId":"device"}));
        let cancel = wire.try_recv().unwrap();
        chat.notify(json!({"method":"account/login/completed","params":{"loginId":"device","success":false}}));
        chat.receive_packet(&ctx, json!({"id":cancel["id"],"result":{}}));
        assert!(chat.login.is_none() && chat.error.is_empty());
        chat.start_login(SignIn::Browser);
        let retry = wire.try_recv().unwrap();
        chat.receive_packet(&ctx, json!({"id":retry["id"],"result":{
            "type":"chatgpt","loginId":"retry","authUrl":"https://auth.openai.com/oauth/authorize"}}));
        assert!(
            chat.login
                .as_ref()
                .is_some_and(|l| !l.fallback && l.code.is_none())
        );
        chat.notify(
            json!({"method":"account/login/completed","params":{"loginId":"retry","success":true}}),
        );
        assert!(chat.login.is_none() && chat.waiting("account/read"));
    }

    #[tokio::test]
    async fn errors_never_loop_or_open_an_unverified_url() {
        for (kind, reason) in [
            (SignIn::Browser, "workspace denied"),
            (SignIn::DeviceCode, "failed to start login server"),
            (SignIn::Fallback, "failed to start login server"),
        ] {
            let (mut chat, mut wire) = setup();
            chat.start_login(kind);
            let request = wire.try_recv().unwrap();
            chat.receive_packet(
                &Context::default(),
                json!({"id":request["id"],"error":{"message":reason}}),
            );
            assert!(
                !chat.error.is_empty() && !chat.requesting_fallback() && wire.try_recv().is_err()
            );
        }
        let (mut chat, mut wire) = setup();
        chat.start_login(SignIn::Browser);
        let id = wire.try_recv().unwrap()["id"].clone();
        chat.receive_packet(
            &Context::default(),
            json!({"id":id,"result":{
            "type":"chatgpt","loginId":"bad","authUrl":"https://example.org/"}}),
        );
        assert!(chat.login.is_none());
        assert_eq!(wire.try_recv().unwrap()["method"], "account/login/cancel");
    }
}

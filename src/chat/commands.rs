use super::*;

// For display only. Never parse this representation for execution or approval.
fn word(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    if let Some(q @ ('\'' | '"')) = s.chars().next()
        && let Some((value, rest)) = s[1..].split_once(q)
    {
        return (value, rest.trim_start());
    }
    s.split_once(char::is_whitespace)
        .map_or((s, ""), |(word, tail)| (word, tail.trim_start()))
}

// Only remove the literal setup used by the runner, never an arbitrary
// first statement. Keep the original if setup is the entire command.
fn without_encoding(text: &str) -> &str {
    let first = "[Console]::OutputEncoding = [Text.UTF8Encoding]::new();";
    let second = "$OutputEncoding = [Text.UTF8Encoding]::new();";
    let Some(rest) = text.strip_prefix(first) else {
        return text;
    };
    let rest = rest.trim_start();
    let rest = rest.strip_prefix(second).unwrap_or(rest).trim_start();
    if rest.is_empty() { text } else { rest }
}

pub(crate) fn unwrap_shell(text: &str) -> &str {
    let (exe, mut rest) = word(text);
    let exe = exe
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let shell = exe.strip_suffix(".exe").unwrap_or(&exe);
    let switches: &[&str] = match shell {
        "pwsh" | "powershell" => &["-command", "-c"],
        "cmd" => &["/c"],
        "bash" | "zsh" | "sh" => &["-c", "-lc"],
        _ => return without_encoding(text),
    };
    while !rest.is_empty() {
        let (flag, tail) = word(rest);
        if switches.iter().any(|f| flag.eq_ignore_ascii_case(f)) && !tail.is_empty() {
            let cmd = tail.trim();
            let inner = ['"', '\'']
                .into_iter()
                .find_map(|q| cmd.strip_prefix(q).and_then(|s| s.strip_suffix(q)))
                .unwrap_or(cmd)
                .trim_start();
            return if matches!(shell, "pwsh" | "powershell") {
                without_encoding(inner)
            } else {
                inner
            };
        }
        if !matches!(
            flag.to_ascii_lowercase().as_str(),
            "-noprofile" | "-nologo" | "-noninteractive" | "-nop" | "-nol" | "/d" | "/s"
        ) {
            break;
        }
        rest = tail;
    }
    text
}

pub(super) fn classify(cmd: &str) -> (Activity, Option<Box<str>>) {
    let fallback = (Activity::Command, None);
    let (op, mut tail) = word(unwrap_shell(cmd));
    if !matches!(
        op.to_ascii_lowercase().as_str(),
        "get-content" | "cat" | "type" | "gc" | "bat"
    ) {
        return fallback;
    }
    let path = loop {
        let (token, rest) = word(tail);
        if token.is_empty() {
            return fallback;
        }
        if !token.starts_with('-') {
            if !rest.is_empty() {
                return fallback;
            }
            break token;
        }
        if !matches!(
            token.to_ascii_lowercase().as_str(),
            "-path" | "-literalpath" | "-raw" | "--"
        ) {
            return fallback;
        }
        tail = rest;
    };
    let mut parts = path.rsplit(['\\', '/']);
    let file = parts.next().unwrap_or("");
    let dir = parts.next().filter(|s| !s.is_empty() && *s != ".");
    if file.eq_ignore_ascii_case("skill.md") {
        let title = dir.map_or_else(|| file.to_owned(), |d| format!("${d} · SKILL.md"));
        return (Activity::Skill, Some(title.into()));
    }
    if file.eq_ignore_ascii_case("agents.md") || file.eq_ignore_ascii_case("agents.override.md") {
        let title = dir.map_or_else(|| file.to_owned(), |d| format!("{d} / {file}"));
        return (Activity::Instructions, Some(title.into()));
    }
    fallback
}

#[test]
fn image_previews_do_not_add_placeholder_text_to_user_messages() {
    let path = r"C:\images\有空格 photo.png";
    let mut content = vec![json!({"type":"localImage","path":path})];
    for expected in ["", "Look at this"] {
        if !expected.is_empty() {
            content.push(json!({"type":"text","text":expected}));
        }
        let msg = Entry::parse(&json!({"type":"userMessage","content":content}), "turn").unwrap();
        assert_eq!(msg.body, expected);
        assert_eq!(msg.media, [path]);
    }
}

#[test]
fn instruction_reads_are_distinct_from_shell_writes() {
    let (kind, label) = classify(
        r#"pwsh -NoProfile -Command "Get-Content -Raw -LiteralPath 'C:\User Name\skills\build\SKILL.md'""#,
    );
    assert!(kind == Activity::Skill);
    assert_eq!(label.as_deref(), Some("$build · SKILL.md"));
    assert!(classify("cat AGENTS.md").0 == Activity::Instructions);
    assert!(classify("cat AGENTS.md > backup").0 == Activity::Command);
    assert!(classify("Set-Content AGENTS.md hello").0 == Activity::Command);
    let msg = Entry::parse(
        &json!({"type":"userMessage","content":[
        {"type":"text","text":"[$build](path/SKILL.md) test"},
        {"type":"skill","name":"build","path":"path/SKILL.md"}]}),
        "A",
    )
    .unwrap();
    assert_eq!(msg.body, "$build test");
}

pub(super) fn speed_tier(model: &Value, ultra: bool) -> Option<String> {
    let matches_tier = |s: &str| {
        if ultra {
            s.eq_ignore_ascii_case("ultrafast")
        } else {
            s.eq_ignore_ascii_case("fast") || s.eq_ignore_ascii_case("priority")
        }
    };
    if let Some(choices) = model["serviceTiers"]
        .as_array()
        .filter(|tiers| !tiers.is_empty())
    {
        return choices.iter().find_map(|tier| {
            let id = tier["id"].as_str()?.trim();
            (!id.is_empty()
                && (matches_tier(id) || tier["name"].as_str().is_some_and(matches_tier)))
            .then(|| id.to_owned())
        });
    }
    model["additionalSpeedTiers"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find(|s| matches_tier(s))
        .map(str::to_owned)
}

fn review_target(args: &str) -> Value {
    if args.is_empty() || args == "uncommitted" {
        json!({"type":"uncommittedChanges"})
    } else if let Some(branch) = args.strip_prefix("base ") {
        json!({"type":"baseBranch","branch":branch.trim()})
    } else if let Some(sha) = args.strip_prefix("commit ") {
        json!({"type":"commit","sha":sha.trim()})
    } else {
        json!({"type":"custom","instructions":args.strip_prefix("custom ").unwrap_or(args)})
    }
}

fn attach_mentions(params: &mut Value, prompt: &str) {
    let Some(input) = params["input"].as_array_mut() else {
        return;
    };
    for candidate in prompt.split('[').skip(1) {
        let Some((name, tail)) = candidate.split_once("](") else {
            continue;
        };
        let Some((path, _)) = tail.split_once(')') else {
            continue;
        };
        if (name.starts_with('@') && path.starts_with("plugin://")
            || name.starts_with('$') && path.starts_with("app://"))
            && !input.iter().any(|part| part["path"] == path)
        {
            input.push(json!({"type":"mention","name":&name[1..],"path":path}));
        }
    }
}

pub(super) fn attach_skills(params: &mut Value, prompt: &str, skills: &[(String, String, String)]) {
    let Some(input) = params["input"].as_array_mut() else {
        return;
    };
    for (name, _, path) in skills {
        let link = format!("[${name}]({path})");
        let named = prompt
            .split_whitespace()
            .any(|word| word.strip_prefix('$') == Some(name));
        if !path.is_empty()
            && (prompt.contains(&link)
                || named && skills.iter().filter(|skill| skill.0 == *name).count() == 1)
            && !input
                .iter()
                .any(|part| part["type"] == "skill" && part["path"] == *path)
        {
            input.push(json!({"type":"skill", "name":name, "path":path}));
        }
    }
}

fn goal_command(thread: &str, argument: &str) -> (&'static str, Value) {
    let mut params = json!({"threadId":thread,"origin":"user"});
    match argument {
        "" | "status" => return ("thread/goal/get", json!({"threadId":thread})),
        "clear" => return ("thread/goal/clear", params),
        "pause" => params["status"] = json!("paused"),
        "resume" => params["status"] = json!("active"),
        objective => {
            params["objective"] = json!(objective);
            params["status"] = json!("active");
        }
    }
    ("thread/goal/set", params)
}

impl Chat {
    pub fn effective_model(&self) -> &str {
        if self.model.is_empty() && !self.pool {
            &self.default_model
        } else {
            &self.model
        }
    }

    pub fn levels(&self) -> Vec<String> {
        if self.pool {
            return ["low", "medium", "high", "xhigh"]
                .map(String::from)
                .to_vec();
        }
        self.efforts
            .get(self.effective_model())
            .cloned()
            .unwrap_or_default()
    }

    // Core only replaces an idle transport when the old subscription is gone.
    // Keep the running turn and its follow-ups on their original transport.
    pub fn switch_model(&mut self, pool: bool, model: &str) {
        if !self.adjustable() || self.managing(&self.active.id) {
            return;
        }
        if self.temporary && !self.active.id.is_empty() && pool != self.pool {
            self.error = if crate::i18n::english() {
                "Temporary chats cannot be resumed on another route."
            } else {
                "临时对话无法在其他线路恢复。"
            }
            .into();
            return;
        }
        if !self.active.id.is_empty() && !self.temporary {
            self.route_choices
                .insert(self.active.id.clone(), (pool, model.into()));
        }
        self.use_model(pool, model);
        self.adjust_live();
    }

    pub(super) fn switching_route(&self) -> bool {
        !self.active.id.is_empty()
            && self.route_choices.contains_key(&self.active.id)
            && self.pool != (self.active.provider == POOL)
    }

    pub fn can_rewind(&self) -> bool {
        self.ready
            && !self.temporary
            && !self.busy
            && self.loading.is_none()
            && !self.active.id.is_empty()
            && self.active.accepts_input != Some(false)
            && !self.history_pending()
            && self.queued.is_empty()
            && !self.waiting("thread/queue/add")
            && !self.waiting("thread/queue/start")
            && self.approvals.is_empty()
    }

    pub fn rewind(&mut self, turn: &str) {
        if !self.can_rewind()
            || turn.is_empty()
            || !self.entries.iter().any(|e| e.user && e.turn_id == turn)
        {
            return;
        }
        self.begin_branch(&self.active.id.clone(), None, Some(turn));
    }

    pub fn fork(&mut self, source: &str, temporary: bool) {
        if !temporary {
            self.begin_branch(source, None, None);
            return;
        }
        let mut params = engine::thread_params(
            &self.active.cwd,
            engine::Access::ReadOnly,
            self.pool,
            &self.model,
        );
        params["threadId"] = json!(source);
        params["ephemeral"] = json!(true);
        params["excludeTurns"] = json!(true);
        if !self.active.provider.is_empty() {
            params["modelProvider"] = json!(self.active.provider);
        }
        self.busy = true;
        self.since = Instant::now();
        self.rpc("thread/fork", params);
    }

    pub(super) fn start_input(&mut self, result: &Value) {
        if self.submitted_command {
            if !self.dispatch_thread_command() {
                self.error = "Invalid command".into();
                self.finish();
            }
            return;
        }
        self.hold_media(&self.submitted_images.clone(), &self.prepared.clone());
        let mut params = engine::turn_params(
            &self.active.id,
            &self.model,
            &self.effort,
            &self.submitted,
            &self.prepared,
        );
        attach_skills(&mut params, &self.submitted, &self.skills);
        attach_mentions(&mut params, &self.submitted);
        if !self.model.is_empty() {
            let effort = if self.effort.is_empty() {
                self.default_efforts
                    .get(&self.model)
                    .map(String::as_str)
                    .or_else(|| {
                        result["reasoningEffort"]
                            .as_str()
                            .filter(|s| *s != "persistent")
                    })
                    .unwrap_or_default()
            } else {
                &self.effort
            };
            params["collaborationMode"] =
                engine::collaboration(self.plan_mode, &self.model, effort);
        }
        self.apply_turn_settings(&mut params);
        if let Some((client, _)) = &self.echo {
            params["clientUserMessageId"] = json!(client);
        }
        self.rpc("turn/start", params);
    }

    pub fn goal_action(&mut self, action: &str) {
        if self.active.id.is_empty() || self.goal_pending {
            return;
        }
        if action == "resume" && !self.busy {
            let draft = std::mem::replace(&mut self.draft, "/goal resume".into());
            let images = std::mem::take(&mut self.images);
            self.submit(true);
            self.draft = draft;
            self.images = images;
            return;
        }
        if action == "resume" && self.turn.is_empty() {
            return;
        }
        let (method, params) = goal_command(&self.active.id, action);
        self.goal_pending = true;
        self.rpc(method, params);
    }

    pub(super) fn dispatch_thread_command(&mut self) -> bool {
        let draft = self.submitted.trim();
        let (name, args) = draft.split_once(char::is_whitespace).unwrap_or((draft, ""));
        let args = args.trim();
        let thread = &self.active.id;
        match name {
            "/goal" => {
                let (method, params) = goal_command(thread, args);
                self.goal_pending = true;
                self.rpc(method, params);
            }
            "/compact" if args.is_empty() => {
                self.progress.exclusive_task = true;
                self.rpc("thread/compact/start", json!({"threadId":thread}))
            }
            "/review" => {
                self.progress.exclusive_task = true;
                let target = review_target(args);
                self.rpc(
                    "review/start",
                    json!({"threadId":thread,"target":target,"delivery":"inline"}),
                );
            }
            "/memories" if matches!(args, "on" | "off") => self.rpc(
                "thread/memoryMode/set",
                json!({"threadId":thread,"mode":if args=="on" {"enabled"}else{"disabled"}}),
            ),
            "/memories" => self.rpc("thread/memory/read", json!({"threadId":thread})),
            "/ps" => self.rpc(
                "thread/backgroundTerminals/list",
                json!({"threadId":thread}),
            ),
            "/stop" => self.rpc(
                "thread/backgroundTerminals/clean",
                json!({"threadId":thread}),
            ),
            _ => return false,
        }
        true
    }

    pub(super) fn consume_submission(&mut self) {
        if std::mem::take(&mut self.progress.external_echo) {
            self.echo = None;
            self.progress.choice_in_flight = None;
            return;
        }
        self.refine_from_submission();
        if self.echo.take().is_none() {
            if self.draft == self.submitted {
                self.draft.clear();
            }
            if self.images.starts_with(&self.submitted_images) {
                self.images.drain(..self.submitted_images.len());
            }
        }
        self.submitted.clear();
        self.submitted_command = false;
        self.submitted_images.clear();
    }

    pub fn steer(&mut self) {
        self.follow_up(false);
    }

    pub fn refresh_queue(&mut self) {
        self.pending
            .retain(|_, method| *method != "thread/queue/list");
        self.rpc(
            "thread/queue/list",
            json!({"threadId":self.active.id,"limit":100}),
        );
    }

    pub fn has_input(&self) -> bool {
        !self.images.is_empty() || !self.draft.trim().is_empty()
    }
    pub(super) fn prepare_attachments(&mut self) -> bool {
        // A failed submission can merge its attachments into a newer draft.
        // Preserve both inputs and let the user choose what to remove.
        if self.images.len() > crate::media::MAX_ATTACHMENTS {
            self.error = if crate::i18n::english() {
                "Keep up to 16 attachments per message. Remove extras to send."
            } else {
                "每条消息最多添加 16 个附件，请移除多余附件后发送。"
            }
            .into();
            return false;
        }
        if let Some(files) = self.media.prepare(&self.images) {
            self.prepared = files;
            true
        } else {
            self.error = if crate::i18n::english() {
                "Check the attachments and wait for previews to finish."
            } else {
                "请检查附件并等待预览完成。"
            }
            .into();
            false
        }
    }
    fn can_follow_up(&self) -> bool {
        !self.turn.is_empty()
            && !self.progress.awaiting_start
            && self.progress.pending_stop.is_none()
            && self.loading.is_none()
            && self.approvals.is_empty()
            && !self.pending.values().any(|method| {
                matches!(
                    *method,
                    "turn/start" | "turn/steer" | "turn/interrupt" | "thread/queue/add"
                )
            })
    }

    fn hold_media(&mut self, originals: &[String], prepared: &[String]) {
        if self.pool {
            for name in prepared.iter().filter(|s| crate::media::audio(s)) {
                if let Some(clip) = codex_link::voice::Clip::register(name) {
                    self.live_voice.push_front(clip);
                    self.live_voice.truncate(4);
                }
            }
            for (orig, prep) in originals.iter().zip(prepared.iter()) {
                if crate::media::video(orig)
                    && orig != prep
                    && let Some(clip) = codex_link::video::Clip::register(prep, orig, None)
                {
                    self.live_video.push_front(clip);
                    self.live_video.truncate(4);
                }
            }
        }
    }

    fn follow_up_params(&self, text: &str, files: &[String]) -> Value {
        let mut params = engine::turn_params(&self.active.id, "", "", text, files);
        attach_skills(&mut params, text, &self.skills);
        attach_mentions(&mut params, text);
        params
    }

    pub(crate) fn link_can_follow_up(&self) -> bool {
        self.ready
            && self.busy
            && !self.active.id.is_empty()
            && !self.link_loading
            && !self.progress.exclusive_task
            && self.active.accepts_input != Some(false)
            && self.can_follow_up()
    }

    // A steer is echoed immediately and reconciled by the Core client id.
    // A queue entry is rendered only by the separate queue UI.
    pub(crate) fn link_follow_up(&mut self, text: &str, file: Option<&str>, queue: bool) -> bool {
        if !self.link_can_follow_up()
            || (text.trim().is_empty() && file.is_none())
            || !self.check_send_route()
        {
            return false;
        }
        let files: Vec<String> = file.into_iter().map(str::to_owned).collect();
        let Some(prepared) = self.media.prepare(&files) else {
            return false;
        };
        self.hold_media(&files, &prepared);
        let mut params = self.follow_up_params(text, &prepared);
        if queue {
            params["clientUserMessageId"] = json!(uuid::Uuid::new_v4().to_string());
            self.rpc("thread/queue/add", params);
        } else {
            if self.echo.is_some() {
                return false;
            }
            params["clientUserMessageId"] = json!(self.echo_external(text.to_owned(), files));
            params["expectedTurnId"] = json!(self.turn);
            self.rpc("turn/steer", params);
        }
        self.pending.contains_key(&self.serial)
    }

    pub fn follow_up(&mut self, queue: bool) {
        if !queue && self.progress.exclusive_task {
            self.error = if crate::i18n::english() {
                "Wait for review or compaction to finish. Your draft is saved."
            } else {
                "审查或压缩期间无法追发，草稿已保留。"
            }
            .into();
            return;
        }
        if !self.can_follow_up() || !self.has_input() || !self.check_send_route() {
            return;
        }
        if !self.prepare_attachments() {
            return;
        }
        self.submitted_command = false;
        self.hold_media(&self.images.clone(), &self.prepared.clone());
        let mut params = self.follow_up_params(&self.draft, &self.prepared);
        if queue {
            self.submitted.clone_from(&self.draft);
            self.submitted_images.clone_from(&self.images);
            params["clientUserMessageId"] = json!(uuid::Uuid::new_v4().to_string());
            self.rpc("thread/queue/add", params);
            return;
        }
        self.echo_input();
        params["clientUserMessageId"] = json!(self.echo.as_ref().unwrap().0);
        params["expectedTurnId"] = json!(self.turn);
        self.rpc("turn/steer", params);
    }

    pub fn answer_mcp(&mut self, accept: bool) {
        let Some(request) = self
            .approvals
            .front()
            .filter(|request| request["method"] == "mcpServer/elicitation/request")
        else {
            return;
        };
        let mut result = json!({"action":if accept {"accept"} else {"decline"}});
        if accept && request["params"]["mode"] != "url" {
            let Some(fields) = self.mcp_reply.content(&request["params"]) else {
                return;
            };
            result["content"] = fields;
        }
        self.engine
            .send(json!({"id":request["id"],"result":result}));
        self.approvals.pop_front();
        self.approval_timing();
        self.mcp_reply = Default::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_and_model_options_follow_protocol() {
        assert_eq!(review_target("")["type"], "uncommittedChanges");
        assert_eq!(
            review_target("base main"),
            json!({"type":"baseBranch","branch":"main"})
        );
        assert_eq!(review_target("commit 1abc")["sha"], "1abc");
        assert_eq!(review_target("inspect changes")["type"], "custom");
        assert_eq!(
            speed_tier(
                &json!({"serviceTiers":[{"id":"priority","name":"Fast"}]}),
                false
            )
            .as_deref(),
            Some("priority")
        );
        assert!(speed_tier(&json!({"serviceTiers":[]}), false).is_none());
    }

    #[test]
    fn plugin_and_app_mentions_are_structured_once() {
        let mut params = json!({"input":[]});
        attach_mentions(
            &mut params,
            "[@One](plugin://one@market) [$App](app://abc) [$App](app://abc) [source](https://example.org)",
        );
        assert_eq!(
            params["input"],
            json!([{"type":"mention","name":"One","path":"plugin://one@market"},{"type":"mention","name":"App","path":"app://abc"}])
        );
    }

    #[test]
    fn structured_skill_mentions_prefer_exact_paths() {
        let skills = vec![
            ("build".into(), String::new(), "one/SKILL.md".into()),
            ("build".into(), String::new(), "two/SKILL.md".into()),
        ];
        let mut params = json!({"input":[]});
        attach_skills(&mut params, "$build", &skills);
        assert_eq!(params["input"], json!([]));
        attach_skills(&mut params, "[$build](two/SKILL.md)", &skills);
        assert_eq!(
            params["input"],
            json!([{"type":"skill","name":"build","path":"two/SKILL.md"}])
        );
    }

    #[test]
    fn goal_commands_distinguish_actions_from_objectives() {
        assert_eq!(goal_command("id", "").0, "thread/goal/get");
        assert_eq!(goal_command("id", "clear").0, "thread/goal/clear");
        assert_eq!(goal_command("id", "pause").1["status"], "paused");
        assert_eq!(goal_command("id", "resume").1["status"], "active");
        let (name, params) = goal_command("id", "resume writing docs");
        assert_eq!(name, "thread/goal/set");
        assert_eq!(params["objective"], "resume writing docs");
        assert_eq!(params["origin"], "user");
    }
}

#[tokio::test]
async fn questions_and_streamed_logs_survive_completion() {
    let (engine, _rx) = Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.active.id = "demo".into();
    let item = json!({"type":"agentMessage","id":"ask","delivery":"async","phase":"final_answer",
        "text":"View?\n- Compact\n- Wide","questions":[{"title":"View?","options":["Compact","Wide"]}]});
    for method in ["item/started", "item/completed"] {
        c.notify(json!({"method":method,"params":{"threadId":"demo","turnId":"turn","item":item}}));
        assert_eq!(c.entries.len(), 1);
        assert_eq!(c.entries[0].questions.as_deref(), Some(&item["questions"]));
    }
    c.notify(json!({"method":"item/commandExecution/outputDelta","params":{"threadId":"demo","turnId":"turn","itemId":"cmd","delta":"hello\nworld"}}));
    c.notify(json!({"method":"item/completed","params":{"threadId":"demo","turnId":"turn","item":{"type":"commandExecution","id":"cmd","command":"cargo test","exitCode":0,"status":"completed"}}}));
    let result = c.entries.last().unwrap();
    assert_eq!(result.body, "hello\nworld");
    assert_eq!(result.command.unwrap().lines, 2);
}

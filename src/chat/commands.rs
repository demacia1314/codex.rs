use super::*;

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

    pub fn fork(&mut self, source: &str, temporary: bool) {
        let mut params = engine::thread_params(
            &self.active.cwd,
            engine::Access::ReadOnly,
            self.pool,
            &self.model,
        );
        params["threadId"] = json!(source);
        params["ephemeral"] = json!(temporary);
        if temporary {
            params["excludeTurns"] = json!(true);
        } else {
            params["deferGoalContinuation"] = json!(true);
        }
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
        let mut params = engine::turn_params(
            &self.active.id,
            &self.model,
            &self.effort,
            &self.submitted,
            &self.submitted_images,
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
                self.rpc("thread/compact/start", json!({"threadId":thread}))
            }
            "/review" => {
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
        if self.draft == self.submitted {
            self.draft.clear();
        }
        if self.images.starts_with(&self.submitted_images) {
            self.images.drain(..self.submitted_images.len());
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

    pub fn follow_up(&mut self, queue: bool) {
        if self.turn.is_empty()
            || self.draft.trim().is_empty()
            || !self.approvals.is_empty()
            || self
                .pending
                .values()
                .any(|method| matches!(*method, "turn/start" | "turn/steer" | "thread/queue/add"))
        {
            return;
        }
        self.submitted_command = false;
        self.submitted.clone_from(&self.draft);
        self.submitted_images.clone_from(&self.images);
        let mut params = engine::turn_params(&self.active.id, "", "", &self.draft, &self.images);
        attach_skills(&mut params, &self.draft, &self.skills);
        attach_mentions(&mut params, &self.draft);
        if queue {
            params["clientUserMessageId"] = json!(uuid::Uuid::new_v4().to_string());
            self.rpc("thread/queue/add", params);
            return;
        }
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

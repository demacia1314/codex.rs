use super::*;

mod extensions;
mod history;

fn item(ui: &mut Ui, art: Art, title: &str, subtitle: &str, badge: &str, enabled: bool) -> bool {
    let c = palette(ui);
    let key = ui.next_auto_id();
    let r = space(ui, if subtitle.is_empty() { 52. } else { 64. }).shrink2(vec2(0., 3.));
    if !ui.is_rect_visible(r) {
        return false;
    }
    let (tap, press) = hit(ui, r, (key, title), title, enabled);
    panel(
        ui.painter(),
        r.shrink(press),
        c.face.lerp_to_gamma(c.mint, press * 0.12),
        Stroke::NONE,
    );
    paint(ui, art, r.left_center() + vec2(24., 0.), 25., press);
    let right = if badge.is_empty() {
        24.
    } else {
        (badge.chars().count() as f32 * 8.5 + 22.).clamp(52., 93.)
    };
    let base = r.left_center() + vec2(47., 0.);
    line(
        ui,
        base - vec2(0., if subtitle.is_empty() { 0. } else { 10. }),
        r.width() - 47. - right,
        title,
        15.5,
        if enabled { c.text } else { c.sub },
    );
    if !subtitle.is_empty() {
        line(
            ui,
            base + vec2(0., 11.),
            r.width() - 48. - right,
            subtitle,
            12.5,
            c.sub,
        );
    }
    if !badge.is_empty() {
        let rec = r
            .with_min_x(r.right() - right)
            .with_max_x(r.right() - 9.)
            .shrink2(vec2(0., (r.height() - 23.) / 2.));
        chip(ui, rec, badge, if enabled { c.mint } else { c.sub });
    } else if enabled {
        arrow(ui, r.right_center() - vec2(13., 0.), Vec2::X, c.sub);
    }
    tap
}

impl OnDevice {
    pub(super) fn load_project(&mut self, link: &mut Link) {
        self.open(link, Page::Project);
        self.queue(link, json!({"op":"files"}));
    }

    pub(super) fn workspace_event(&mut self, link: &mut Link, mut event: V, en: bool) {
        let l = |a, b| tr(en, a, b);
        match txt(&event["type"]) {
            "projectError" => link.error(l(
                "操作失败，请检查文件、Git 状态和修改冲突",
                "Check the file, Git status or conflicting edits.",
            )),
            "editor" if self.page == Page::Project => {
                self.file = event;
                self.open(link, Page::File);
            }
            "diff" if self.page == Page::File && event["file"] == self.file["file"] => {
                self.file["diff"] = event["text"].take();
                self.file["staged"] = event["staged"].take();
                self.open(link, Page::Diff);
            }
            "files" => {
                link.error.clear();
                self.work = event;
                if matches!(self.page, Page::File | Page::Folders | Page::Diff) {
                    self.open(link, Page::Project);
                }
            }
            "catalogError" | "catalog" | "catalogPending" | "catalogChanged" | "catalogNotice"
            | "catalogLoading" | "plugin" => {
                self.extension_event(link, event, en);
            }
            _ => {}
        }
    }

    pub(super) fn workspace(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let title = match self.page {
            Page::Menu => l("本机工具", "On-device tools"),
            Page::History => l("历史对话", "Chat history"),
            Page::Project => txt(&link.view["project"]),
            Page::Folders => l("切换项目", "Switch project"),
            Page::File | Page::Diff => txt(&self.file["file"]),
            Page::Extensions => l("扩展与技能", "Extensions"),
            Page::Catalog => match self.catalog_tab.as_str() {
                "skills" => l("技能", "Skills"),
                "plugins" => l("本机插件", "Local plugins"),
                "installed" => l("已安装", "Installed"),
                "market" => l("插件市场", "Marketplace"),
                _ => "MCP",
            },
            Page::Sources => l("插件源", "Marketplaces"),
            _ => txt(&self.detail["name"]),
        };
        let r = space(ui, 57.);
        let back = r.with_max_x(r.left() + 44.);
        arrow(ui, back.center() - vec2(4., 0.), -Vec2::X, palette(ui).mint);
        line(
            ui,
            back.right_center(),
            r.width() - 97.,
            title,
            19.,
            palette(ui).text,
        );
        let chat = r.with_min_x(r.right() - 44.);
        paint(ui, Art::Chat, chat.center(), 24., 0.);
        rule(ui, r.left_bottom(), r.width());
        if hit(ui, back, "back", l("返回", "Back"), true).0 {
            self.back(link, ui.ctx(), en);
            return;
        }
        if hit(ui, chat, "chat", l("对话", "Chat"), true).0 {
            self.open(link, Page::Chat);
            return;
        }
        let fixed_search = self.page == Page::History && ui.available_height() >= 174.;
        if fixed_search {
            ui.add_space(7.);
            self.history_tools(link, ui, en);
        }
        let listing = match self.page {
            Page::History => Some(Id::new((
                &self.directory["project"],
                &self.directory["archived"],
                &self.directory["query"],
                &self.directory["page"],
            ))),
            Page::Catalog => Some(Id::new((
                &self.catalog["query"],
                &self.catalog["range"],
                &self.catalog["page"],
            ))),
            _ => None,
        };
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(("workspace", self.page, &self.catalog_tab, listing))
            .show(ui, |ui| {
                ui.add_space(7.);
                if !link.error.is_empty() {
                    notice(ui, en, &link.error);
                    ui.add_space(8.);
                }
                match self.page {
                    Page::Menu => self.menu(link, ui, en),
                    Page::History => {
                        if !fixed_search {
                            self.history_tools(link, ui, en);
                        }
                        self.history(link, ui, en);
                    }
                    Page::Project | Page::Folders | Page::File | Page::Diff => {
                        self.project(link, ui, en)
                    }
                    _ => self.extensions(link, ui, en),
                }
                ui.add_space(16.);
            });
    }

    fn account_rows(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let ready = self.available(link) && self.profile["phone"] != true && !self.loading;
        let linked = !txt(&self.profile["account"]).is_empty();
        let detail = if self.profile["authPending"] == true {
            l("正在验证…", "Verifying…")
        } else if linked {
            l("已登录 · 仅本次会话", "Signed in · This session")
        } else {
            l("本机对话与插件市场", "Local chats & marketplace")
        };
        if item(
            ui,
            Art::Prompt,
            "ChatGPT",
            detail,
            if linked {
                l("新建", "New")
            } else {
                l("登录", "Sign in")
            },
            ready,
        ) {
            self.account_action(link, en);
        }
        if linked
            && item(
                ui,
                Art::Globe,
                l("退出 ChatGPT", "Sign out of ChatGPT"),
                "",
                "",
                ready,
            )
        {
            self.confirm(
                l("退出 ChatGPT？", "Sign out of ChatGPT?"),
                l(
                    "保留本机记录，退出后隐藏该账号的对话。",
                    "Local history stays on this device. Account chats will be hidden.",
                ),
                json!({"op":"signOut"}),
            );
        }
    }

    fn menu(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let valid = self.available(link);
        let has_key = self.profile["key"] == true;
        let phone = self.profile["phone"] == true;
        let locked = self.account_locked(link);
        let fork = !locked && link.view["forkSupported"] == true;
        let title = txt(&link.view["title"]).to_owned();
        if locked {
            self.account_rows(link, ui, en);
        }
        section(ui, l("工作区", "Workspace"));
        if item(
            ui,
            Art::MintFolder,
            l("项目与文件", "Projects & files"),
            txt(&link.view["project"]),
            "Git",
            valid && !locked,
        ) {
            self.load_project(link);
        }
        if item(
            ui,
            Art::Terminal,
            l("本机终端", "Local terminal"),
            "",
            "sh",
            valid,
        ) {
            self.queue(link, json!({"op":"console"}));
        }
        if item(
            ui,
            Art::Plugin,
            l("扩展与技能", "Extensions"),
            l("插件、技能、MCP", "Plugins, skills, MCP"),
            "",
            valid,
        ) {
            self.open(link, Page::Extensions);
        }
        if item(
            ui,
            Art::Phone,
            "Phone Use",
            l(
                "逐步确认 · 悬浮控制",
                "Review each step · Floating controls",
            ),
            if phone { "ON" } else { "OFF" },
            valid || phone,
        ) {
            self.dispatch(link, json!({"op":"phone"}));
        }
        if let Some(job) = &self.recurring {
            let badge = format!("{}m", job.delay.as_secs() / 60);
            if item(
                ui,
                Art::Clock,
                l("停止周期任务", "Stop recurring prompt"),
                &job.text,
                &badge,
                true,
            ) {
                self.recurring = None;
            }
        } else if item(
            ui,
            Art::Clock,
            l("周期任务", "Recurring prompt"),
            l("仅在当前对话前台空闲时", "Only when idle in this chat"),
            "",
            valid && has_key && !phone,
        ) {
            self.queue(link, json!({"op":"input","kind":"interval"}));
        }
        section(ui, l("对话", "Conversation"));
        if item(ui, Art::Chat, l("历史对话", "Chat history"), "", "", valid) {
            self.open(link, Page::History);
        }
        if fork {
            if item(
                ui,
                Art::Fork,
                l("分支对话", "Fork conversation"),
                "",
                "",
                valid,
            ) {
                self.dispatch(link, json!({"op":"fork"}));
            }
            if item(
                ui,
                Art::Write,
                l("撤回并编辑", "Edit last prompt"),
                l(
                    "保留原对话，在新分支中修改",
                    "Edit in a fork, keeping the original",
                ),
                "",
                valid,
            ) {
                self.confirm(
                    l("撤回并编辑？", "Edit last prompt?"),
                    l(
                        "在上一轮之前创建分支，并将原消息放回输入框。",
                        "Fork before the last turn and restore its prompt to the composer.",
                    ),
                    json!({"op":"rewind"}),
                );
            }
            if item(
                ui,
                Art::Star,
                if link.view["pinned"] == true {
                    l("取消置顶", "Unpin")
                } else {
                    l("置顶对话", "Pin chat")
                },
                "",
                "",
                valid,
            ) {
                self.queue(link, json!({"op":"pin"}));
            }
            if item(ui, Art::Keyboard, l("重命名", "Rename"), &title, "", valid) {
                self.queue(link, json!({"op":"input","kind":"rename","value":title}));
            }
            if item(
                ui,
                Art::Folder,
                l("归档对话", "Archive chat"),
                "",
                "",
                valid,
            ) {
                self.confirm(
                    l("归档当前对话？", "Archive current chat?"),
                    &title,
                    json!({"op":"archive"}),
                );
            }
        }
        section(ui, l("通用", "General"));
        let retry = self.route == CoreRoute::Failed;
        let route_description =
            if self.route == CoreRoute::Ready && !txt(&self.profile["account"]).is_empty() {
                if network::system_proxy() {
                    l("系统 · 切换后可能需重新登录", "System · May need re-login")
                } else {
                    l("直连 · 切换后可能需重新登录", "Direct · May need re-login")
                }
            } else if retry {
                ""
            } else {
                self.route.detail(en)
            };
        proxy_row(ui, en, route_description);
        if item(
            ui,
            Art::Clock,
            l("任务通知", "Task notifications"),
            l("后台传输进度", "Background transfers"),
            if self.profile["notifications"] == true {
                l("开", "On")
            } else {
                l("关", "Off")
            },
            !self.switching,
        ) {
            self.queue(link, json!({"op":"notifications"}));
        }
        if retry
            && item(
                ui,
                Art::Network,
                self.route.detail(en),
                "",
                l("重试", "Retry"),
                true,
            )
        {
            self.queue(link, json!({"op":"retryRoute"}));
        }
        let official = !txt(&link.view["owner"]).is_empty();
        if item(
            ui,
            Art::Network,
            if official {
                l("新建 API 对话", "New API chat")
            } else {
                l("模型服务", "Providers")
            },
            if official {
                l("使用自配服务", "Use an API provider")
            } else {
                txt(&self.profile["service"])
            },
            if official {
                "+"
            } else if self.profile["rotate"] == true {
                l("轮换", "Rotate")
            } else if has_key {
                "ON"
            } else {
                "+"
            },
            valid && !phone,
        ) {
            self.dispatch(link, json!({"op":if official {"newApi"} else {"key"}}));
        }
        if official && !locked {
            let speech = txt(&self.profile["speech"]);
            if item(
                ui,
                Art::Chat,
                l("语音转写", "Voice transcription"),
                if speech.is_empty() {
                    l("仅当前对话", "This chat only")
                } else {
                    speech
                },
                if speech.is_empty() { "+" } else { "ON" },
                valid && !phone && !self.loading,
            ) {
                self.speech_setup(link, en);
            }
        }
        if !locked {
            self.account_rows(link, ui, en);
        }
        let light = ui.visuals().dark_mode;
        if item(
            ui,
            Art::Chip,
            if light {
                l("切换浅色", "Switch to light")
            } else {
                l("切换深色", "Switch to dark")
            },
            "",
            "",
            true,
        ) {
            ui.ctx()
                .data_mut(|d| d.insert_temp(Id::new("light-mode"), light));
        }
        if item(ui, Art::Files, l("界面字体", "Typeface"), "", "Aa", true) {
            ui.ctx()
                .data_mut(|d| d.insert_temp(Id::new("font-selector"), true));
        }
    }

    fn project(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let valid = self.available(link);
        match self.page {
            Page::Folders => {
                if item(
                    ui,
                    Art::MintFolder,
                    l("新建项目", "New project"),
                    "",
                    "+",
                    valid,
                ) {
                    self.queue(link, json!({"op":"input","kind":"project"}));
                }
                for name in array(&self.work["projects"]) {
                    let now = name == &self.work["workspace"];
                    if item(
                        ui,
                        Art::Folder,
                        txt(name),
                        "",
                        if now { l("当前", "Open") } else { "" },
                        valid,
                    ) {
                        if now {
                            self.open(link, Page::Project);
                        } else {
                            self.dispatch(link, json!({"op":"project","name":name}));
                        }
                        return;
                    }
                }
            }
            Page::File => {
                let name = txt(&self.file["file"]).to_owned();
                if item(ui, Art::Write, l("编辑文件", "Edit file"), "", "", valid) {
                    self.queue(link,json!({"op":"input","kind":"fileSave","file":name,"text":self.file["text"],"hash":self.file["hash"]}));
                }
                if self.work["repo"] == true {
                    for (op, label, tag) in [
                        ("gitDiff", l("查看差异", "View diff"), "±"),
                        ("gitStage", l("暂存文件", "Stage file"), "+"),
                        ("gitUnstage", l("取消暂存", "Unstage"), "−"),
                    ] {
                        if item(ui, Art::Fork, label, "", tag, valid) {
                            self.queue(link, json!({"op":op,"file":name}));
                        }
                    }
                }
                section(ui, l("内容", "Contents"));
                snippet::show(ui, txt(&self.file["text"]), snippet::Kind::Output, en, true);
            }
            Page::Diff => {
                for (key, label) in [
                    ("diff", l("未暂存", "Working tree")),
                    ("staged", l("已暂存", "Staged")),
                ] {
                    section(ui, label);
                    let patch = txt(&self.file[key]);
                    if patch.is_empty() {
                        body(ui, l("无修改", "No changes"), 14., palette(ui).sub);
                    } else {
                        snippet::show(ui, patch, snippet::Kind::Diff, en, true);
                    }
                }
            }
            _ => {
                if self.work.is_null() {
                    let at = space(ui, 72.);
                    dots(ui, at.center(), palette(ui).mint);
                    return;
                }
                if item(
                    ui,
                    Art::Folder,
                    l("切换项目", "Switch project"),
                    txt(&self.work["workspace"]),
                    "",
                    valid,
                ) {
                    self.open(link, Page::Folders);
                }
                if item(ui, Art::Write, l("新建文件", "New file"), "", "+", valid) {
                    self.queue(link, json!({"op":"input","kind":"fileSave"}));
                }
                if item(
                    ui,
                    Art::Terminal,
                    l("本机终端", "Local terminal"),
                    "",
                    "sh",
                    valid,
                ) {
                    self.queue(link, json!({"op":"console"}));
                }
                section(ui, "Git");
                if self.work["repo"] != true {
                    if item(
                        ui,
                        Art::Fork,
                        l("初始化 Git", "Initialize Git"),
                        "",
                        "",
                        valid,
                    ) {
                        self.queue(link, json!({"op":"gitInit"}));
                    }
                } else if self.work["gitError"] == true {
                    body(
                        ui,
                        l("无法读取 Git 状态", "Git status unavailable"),
                        14.,
                        palette(ui).rose,
                    );
                } else {
                    let changes = txt(&self.work["changes"]);
                    if changes.is_empty() {
                        body(
                            ui,
                            l("工作区干净", "Working tree clean"),
                            14.,
                            palette(ui).mint,
                        );
                    } else {
                        snippet::show(ui, changes, snippet::Kind::Output, en, true);
                        ui.add_space(7.);
                    }
                    if !txt(&self.work["staged"]).trim().is_empty() {
                        snippet::show(ui, txt(&self.work["staged"]), snippet::Kind::Diff, en, true);
                        ui.add_space(7.);
                        if item(
                            ui,
                            Art::Fork,
                            l("本地提交", "Commit locally"),
                            "Pocket",
                            "",
                            valid,
                        ) {
                            self.queue(
                                link,
                                json!({"op":"input","kind":"gitCommit","tree":self.work["tree"]}),
                            );
                        }
                    }
                }
                section(ui, l("文件", "Files"));
                let files = array(&self.work["files"]);
                if files.is_empty() {
                    body(ui, l("暂无文件", "No files yet"), 14., palette(ui).sub);
                }
                for file in files {
                    let size = file["size"].as_u64().unwrap_or_default().div_ceil(1024);
                    if item(
                        ui,
                        Art::Files,
                        txt(&file["name"]),
                        "",
                        &format!("{size} KB"),
                        valid,
                    ) {
                        self.queue(link, json!({"op":"fileOpen","file":file["name"]}));
                        return;
                    }
                }
            }
        }
    }
}

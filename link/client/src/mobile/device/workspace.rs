use super::*;

mod extensions;
mod history;

use super::super::controls::folder_item as item;

impl OnDevice {
    pub(super) fn choose_project(&mut self, link: &mut Link) {
        self.open(link, Page::NewProject);
        self.work = V::Null;
        self.queue(link, json!({"op":"folders"}));
    }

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
            "folders"
                if matches!(self.page, Page::NewProject | Page::Folders)
                    && link.view["project"] == event["workspace"] =>
            {
                link.error.clear();
                self.work = event;
            }
            "files" => {
                link.error.clear();
                self.work = event;
                if matches!(self.page, Page::File | Page::Diff) {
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
            Page::Settings => l("设置", "Settings"),
            Page::Phone => "Phone Use",
            Page::Menu => l("本机工具", "On-device tools"),
            Page::History => l("历史对话", "Chat history"),
            Page::Project => txt(&link.view["project"]),
            Page::Folders => l("切换项目", "Switch project"),
            Page::NewProject => l("选择项目文件夹", "Choose a project folder"),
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
                    Page::Settings => {
                        if item(
                            ui,
                            Art::Plugin,
                            l("扩展与技能", "Extensions"),
                            l("插件、技能、MCP", "Plugins, skills, MCP"),
                            "",
                            self.available(link),
                        ) {
                            self.open(link, Page::Extensions);
                        }
                        if item(
                            ui,
                            Art::Phone,
                            "Phone Use",
                            l("权限引导与悬浮控制", "Permissions & floating controls"),
                            if self.profile["phone"] == true {
                                "ON"
                            } else {
                                "OFF"
                            },
                            true,
                        ) {
                            self.open(link, Page::Phone);
                            self.queue(link, json!({"op":"phoneCheck"}));
                        }
                        section(ui, l("通用设置", "General"));
                        appearance(ui, en);
                        proxy_row(ui, en, "");
                    }
                    Page::Phone => self.phone_setup(link, ui, en),
                    Page::Menu => self.menu(link, ui, en),
                    Page::History => {
                        if !fixed_search {
                            self.history_tools(link, ui, en);
                        }
                        self.history(link, ui, en);
                    }
                    Page::Project | Page::Folders | Page::NewProject | Page::File | Page::Diff => {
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
                self.available(link) && !self.loading,
            )
        {
            self.confirm(
                l("退出 ChatGPT？", "Sign out of ChatGPT?"),
                l(
                    "停止手机操作并隐藏账号对话，保留本机记录。",
                    "Phone Use will stop. Account chats will be hidden. Local history stays on this device.",
                ),
                json!({"op":"signOut"}),
            );
        }
    }

    fn phone_setup(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let on = self.profile["phone"] == true;
        let status = txt(&self.profile["phoneService"]);
        let overlay_failed = self.profile["phoneStatus"] == "overlay";
        let connected = on || status == "bound";
        section(ui, l("1   开启无障碍服务", "1   Enable accessibility"));
        let hint = match status {
            "missing" => l("系统未列出服务", "Service not listed"),
            "enabled" => l("已开启，等待系统连接", "Enabled · Waiting for Android"),
            "bound" => l("已连接", "Connected"),
            "off" => l("未开启", "Disabled"),
            _ => l("正在检查…", "Checking…"),
        };
        if item(
            ui,
            Art::Phone,
            "Codex Phone Use",
            hint,
            l("打开", "Open"),
            !on,
        ) {
            self.queue(link, json!({"op":"phoneSettings"}));
        }
        if !connected {
            body(
                ui,
                l(
                    "在系统无障碍的「已下载的应用」或「已安装的服务」中，找 Codex Phone Use 或 codex.rs。开启服务本身，快捷方式可不开。",
                    "In Accessibility, open Downloaded apps or Installed services. Find Codex Phone Use or codex.rs and turn on the service. The shortcut is optional.",
                ),
                14.,
                palette(ui).sub,
            );
            ui.add_space(10.);
            body(
                ui,
                l(
                    "找不到或开关变灰时，先查看应用信息。Android 13 及以上若提示受限设置，请确认安装来源可信，再从右上角菜单允许受限设置。工作资料需在同一资料内开启。",
                    "Missing or greyed out? Check App info. If Android 13+ reports restricted settings, verify the installation source before allowing restricted settings in the top-right menu. Use the same Android profile.",
                ),
                14.,
                palette(ui).sub,
            );
            if item(
                ui,
                Art::Shield,
                l("应用信息", "App info"),
                "codex.rs",
                l("查看", "View"),
                true,
            ) {
                self.queue(link, json!({"op":"phoneInfo"}));
            }
            if item(
                ui,
                Art::Terminal,
                l("重新检测", "Check again"),
                "",
                "",
                true,
            ) {
                self.queue(link, json!({"op":"phoneCheck"}));
            }
        }
        section(
            ui,
            l("2   悬浮球与灵动岛", "2   Floating ball & Dynamic Island"),
        );
        let orb_on = self.profile["phoneOrb"] != false;
        let island_on = self.profile["phoneIsland"] != false;
        let island_ready = self.profile["islandReady"] == true;
        let island_promoted = self.profile["islandPromoted"] == true;
        if item(
            ui,
            Art::Prompt,
            l("悬浮球", "Floating ball"),
            l(
                "默认停靠右下顺手位，拖动自动记住位置，可随时开关",
                "Thumb-friendly edge orb, remembers position, toggle anytime",
            ),
            if orb_on { "ON" } else { "OFF" },
            true,
        ) {
            self.queue(link, json!({"op":"phoneOrb"}));
        }
        if item(
            ui,
            Art::Star,
            l("系统灵动岛 / 实况通知", "System Live Island"),
            l(
                "对接 Android 16 实况更新、小米超级岛、流体云、原子岛",
                "Native Android 16 Live Updates · HyperOS · Fluid Cloud · Atomic Island",
            ),
            if island_on { "ON" } else { "OFF" },
            true,
        ) {
            self.queue(link, json!({"op":"phoneIsland"}));
        }
        if island_on
            && item(
                ui,
                Art::Clock,
                l("灵动岛 / 实况窗权限", "Live Island permission"),
                if island_ready && island_promoted {
                    l("系统通知与实况展示已就绪", "System Live Updates ready")
                } else if island_ready {
                    l(
                        "请在系统设置中允许实况通知 / 超级岛展示",
                        "Allow Promoted Live Updates in system settings",
                    )
                } else {
                    l(
                        "请开启通知权限以在状态栏和锁屏显示真灵动岛",
                        "Enable notifications for real system Live Island",
                    )
                },
                if island_ready && island_promoted {
                    l("已就绪", "Ready")
                } else {
                    l("设置", "Setup")
                },
                true,
            )
        {
            self.queue(link, json!({"op":"islandSettings"}));
        }
        body(
            ui,
            l(
                "真灵动岛直接调用系统实况通知接口（非假遮罩悬浮条）：所有本机对话与手机操作都会实时显示在系统灵动岛、状态栏胶囊与锁屏卡片，支持一键返回 Codex 或停止任务；关闭悬浮球不影响手机操作工具。",
                "Uses real OS Live Updates APIs instead of a fake overlay pill: active on-device chats and Phone Use steps appear in the system Dynamic Island, status bar chip and lockscreen card with Return and Stop actions. Hiding the floating ball keeps all Phone Use tools active.",
            ),
            14.,
            palette(ui).sub,
        );
        section(ui, l("3   启用手机操作", "3   Enable Phone Use"));
        body(
            ui,
            l(
                "开启 Full Access 后状态会自动记住。模型可列出并打开非敏感应用、读取界面控件并自动执行点击、长按、滚动、搜索、返回与回桌面。锁屏、支付、密码和系统设置等敏感页面始终禁止访问。",
                "Full Access stays remembered across sessions. The model can list and launch non-sensitive apps, inspect visible controls, and run tap, long press, scroll, search, back and home actions. Lockscreen, payment, password and system settings screens remain blocked.",
            ),
            14.,
            palette(ui).sub,
        );
        if overlay_failed {
            notice(
                ui,
                en,
                l(
                    "部分悬浮控件未能加载，手机操作工具仍可正常使用。",
                    "An overlay could not attach. Phone Use tools remain active.",
                ),
            );
        }
        let r = space(ui, 54.);
        if action(
            ui,
            r,
            "phone-full",
            if on {
                l("关闭手机操作", "Turn off Phone Use")
            } else {
                l("启用 Full Access", "Enable Full Access")
            },
            if on { Tone::Danger } else { Tone::Solid },
            on || connected
                && !self.fatal
                && !self.switching
                && self.profile["authPending"] != true,
        ) {
            self.dispatch(link, json!({"op":"phone"}));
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
                l("切换后可能需重新登录", "May need re-login")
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
        if !locked {
            self.account_rows(link, ui, en);
        }
        appearance(ui, en);
    }

    fn project(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let valid = self.available(link);
        match self.page {
            Page::Folders | Page::NewProject => {
                let creating = self.page == Page::NewProject;
                let current = txt(&link.view["project"]);
                if creating
                    && item(
                        ui,
                        Art::Folder,
                        if current.is_empty() {
                            l("当前项目", "Current project")
                        } else {
                            current
                        },
                        l("在这里新建对话", "Start a chat here"),
                        l("当前", "Current"),
                        valid,
                    )
                {
                    self.dispatch(link, json!({"op":"new"}));
                    return;
                }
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
                if item(
                    ui,
                    Art::Files,
                    l("选择手机文件夹", "Choose device folder"),
                    l(
                        "复制可见内容，保留原件",
                        "Copy visible files · keep originals",
                    ),
                    "",
                    valid && self.profile["phone"] != true,
                ) {
                    self.queue(link, json!({"op":"pickFolder"}));
                }
                if self.work["workspace"] != link.view["project"] {
                    return;
                }
                if !array(&self.work["projects"])
                    .iter()
                    .any(|name| !creating || name != &self.work["workspace"])
                {
                    return;
                }
                section(ui, l("本机项目", "On this device"));
                for name in array(&self.work["projects"]) {
                    let now = name == &self.work["workspace"];
                    if creating && now {
                        continue;
                    }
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
                let text = txt(&self.file["text"]);
                if let Some(line) = self.file["line"].as_u64().filter(|n| *n > 0) {
                    let start = (line as usize).saturating_sub(4);
                    let excerpt = text
                        .lines()
                        .skip(start)
                        .take(7)
                        .enumerate()
                        .map(|(n, s)| {
                            format!(
                                "{} {:>4}  {s}",
                                if n + start + 1 == line as usize {
                                    ">"
                                } else {
                                    " "
                                },
                                n + start + 1
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !excerpt.is_empty() {
                        snippet::show(ui, &excerpt, snippet::Kind::Source, en, true);
                        ui.collapsing(l("完整文件", "Full file"), |ui| {
                            snippet::show(ui, text, snippet::Kind::Source, en, true)
                        });
                    } else {
                        snippet::show(ui, text, snippet::Kind::Source, en, true);
                    }
                } else {
                    snippet::show(ui, text, snippet::Kind::Source, en, true);
                }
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

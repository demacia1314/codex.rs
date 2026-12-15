use super::*;

fn toggle(en: bool, on: bool) -> &'static str {
    if on {
        tr(en, "停用", "Disable")
    } else {
        tr(en, "启用", "Enable")
    }
}

impl OnDevice {
    fn load_catalog(&mut self, link: &mut Link, tab: &str) {
        if self.catalog_tab != tab || self.page == Page::Extensions {
            self.catalog = V::Null;
        }
        self.catalog_tab = tab.into();
        link.error.clear();
        self.open(link, Page::Catalog);
        self.dispatch(link, json!({"op":"catalog","tab":tab}));
    }

    pub(super) fn extension_event(&mut self, link: &mut Link, event: V, en: bool) {
        self.loading = false;
        self.waiting = false;
        if !matches!(
            self.page,
            Page::Catalog | Page::Plugin | Page::Sources | Page::Server
        ) {
            return;
        }
        match txt(&event["type"]) {
            "catalogLoading" => self.loading = true,
            "catalogPending" => self.waiting = true,
            "catalogError" => {
                self.catalog = V::Null;
                link.error(if self.catalog_tab == "market" {
                    tr(
                        en,
                        "在线目录暂不可用，请检查网络或账号权限。",
                        "Marketplace unavailable. Check connection or account access.",
                    )
                } else {
                    tr(
                        en,
                        "未完成，刷新列表后重试。",
                        "Could not complete. Reload and try again.",
                    )
                });
                self.open(link, Page::Catalog);
            }
            "catalogChanged" | "catalogNotice" => {
                let tab = txt(&event["tab"]);
                let tab = if tab.is_empty() { "mcp" } else { tab };
                self.load_catalog(link, tab);
            }
            "plugin" if event["tab"] == self.catalog_tab && self.page == Page::Catalog => {
                self.detail = event;
                self.open(link, Page::Plugin);
            }
            "catalog" if event["tab"] == self.catalog_tab => {
                link.error.clear();
                self.catalog = event;
                self.open(link, Page::Catalog);
            }
            _ => {}
        }
    }

    pub(super) fn extensions(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let valid = self.available(link) && !self.loading;
        if self.waiting {
            empty(
                ui,
                Art::Globe,
                l("等待浏览器授权", "Waiting for sign-in"),
                l("授权完成后返回即可", "Return after authorizing"),
            );
            if item(ui, Art::Clock, l("停止等待", "Stop waiting"), "", "", true) {
                self.queue(link, json!({"op":"stopWaiting"}));
            }
            return;
        }
        if self.loading && (self.page != Page::Catalog || self.catalog.is_null()) {
            let at = space(ui, 64.);
            dots(ui, at.center(), palette(ui).mint);
            return;
        }
        let mut request = None;
        let mut review = None;
        let on = |b: bool| if b { "ON" } else { "OFF" };
        let mut task = |ui: &mut Ui, key: &V, label: &str, detail: &str, why: &str| {
            if key.is_string() && item(ui, Art::Plugin, label, detail, "", valid) {
                request = Some(json!({"op":"catalogAction","key":key}));
                if !why.is_empty() {
                    review = Some((label.to_owned(), why.to_owned()));
                }
            }
        };
        match self.page {
            Page::Extensions => {
                for (tab, art, label) in [
                    ("skills", Art::Star, l("技能", "Skills")),
                    ("plugins", Art::Plugin, l("本机插件", "Local plugins")),
                    ("installed", Art::Files, l("已安装", "Installed")),
                    ("market", Art::Globe, l("插件市场", "Marketplace")),
                    ("mcp", Art::Network, "MCP"),
                ] {
                    if item(ui, art, label, "", "", valid) {
                        self.load_catalog(link, tab);
                    }
                }
                self.account_rows(link, ui, en);
                return;
            }
            Page::Sources => {
                for source in array(&self.catalog["sources"]) {
                    let name = txt(&source["name"]);
                    section(ui, name);
                    if source["github"].is_string()
                        && item(
                            ui,
                            Art::Globe,
                            l("检查更新", "Check for updates"),
                            txt(&source["repo"]),
                            "",
                            valid,
                        )
                    {
                        self.queue(
                            link,
                            json!({"op":"pickMarket","key":source["github"],"github":true}),
                        );
                        return;
                    }
                    task(
                        ui,
                        &source["refresh"],
                        l("更新插件源", "Update marketplace"),
                        name,
                        l("确认更新此插件源？", "Update this marketplace?"),
                    );
                    task(
                        ui,
                        &source["remove"],
                        l("移除插件源", "Remove marketplace"),
                        name,
                        if source["github"].is_string() {
                            l(
                                "移除此来源并清理下载的副本？",
                                "Remove this source and its downloaded copy?",
                            )
                        } else if source["archive"] == true {
                            l(
                                "移除插件源并清理导入副本？原 ZIP 会保留。",
                                "Remove this source and its imported copy? The original ZIP is kept.",
                            )
                        } else {
                            l("确认移除此插件源？", "Remove this marketplace?")
                        },
                    );
                }
            }
            Page::Plugin => {
                let d = &self.detail;
                let label = txt(&d["name"]);
                let subtitle = [txt(&d["source"]), txt(&d["version"])]
                    .into_iter()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("  ·  ");
                if !subtitle.is_empty() {
                    body(ui, &subtitle, 14., palette(ui).mint);
                }
                ui.add_space(9.);
                body(ui, txt(&d["description"]), 15., palette(ui).text);
                ui.add_space(10.);
                for (key, name) in [
                    ("skills", l("技能", "Skills")),
                    ("servers", "MCP"),
                    ("hooks", "Hooks"),
                    ("apps", l("应用", "Apps")),
                    ("scheduled", l("定时任务", "Scheduled tasks")),
                ] {
                    if let Some(count) = d[key].as_u64().filter(|c| *c != 0) {
                        body(ui, &format!("{name}   {count}"), 14., palette(ui).sub);
                    }
                }
                ui.add_space(13.);
                let trust = format!(
                    "{}\n{}\n\n{}",
                    label,
                    txt(&d["source"]),
                    l(
                        "插件可能提供工具、脚本和任务。只启用可信来源。",
                        "Plugins can offer tools, scripts and tasks. Only enable trusted sources."
                    )
                );
                if d["allowed"] == false {
                    body(
                        ui,
                        l(
                            "当前账号或安装策略有限制。",
                            "Account or install policy restricted.",
                        ),
                        14.,
                        palette(ui).gold,
                    );
                }
                task(ui, &d["install"], l("安装", "Install"), label, &trust);
                let enabled = d["on"] == true;
                task(
                    ui,
                    &d["toggle"],
                    toggle(en, enabled),
                    label,
                    if enabled { label } else { &trust },
                );
                task(ui, &d["remove"], l("卸载", "Uninstall"), label, label);
            }
            Page::Server => {
                let d = &self.detail;
                let host = txt(&d["host"]);
                section(ui, host);
                task(ui, &d["login"], l("浏览器授权", "Authorize"), host, "");
                task(
                    ui,
                    &d["logout"],
                    l("退出登录", "Sign out"),
                    host,
                    l("清除本机登录凭据？", "Clear local credentials?"),
                );
                task(ui, &d["toggle"], toggle(en, d["on"] == true), host, host);
                task(
                    ui,
                    &d["remove"],
                    l("移除服务", "Remove service"),
                    host,
                    l(
                        "移除并清除本机凭据？",
                        "Remove this service and clear local credentials?",
                    ),
                );
                section(ui, &format!("{}   {}", l("工具", "Tools"), d["tools"]));
                for tool in array(&d["names"]) {
                    body(ui, txt(tool), 14., palette(ui).sky);
                    ui.add_space(6.);
                }
            }
            _ => {
                let tab = self.catalog_tab.as_str();
                if tab == "mcp"
                    && self.catalog["canAdd"] == true
                    && item(
                        ui,
                        Art::Network,
                        l("添加服务", "Add service"),
                        "HTTPS",
                        "+",
                        valid,
                    )
                {
                    self.queue(link, json!({"op":"addService"}));
                    return;
                }
                if self.catalog["search"].is_string()
                    && item(
                        ui,
                        Art::Search,
                        l("搜索插件", "Search plugins"),
                        txt(&self.catalog["query"]),
                        "",
                        valid,
                    )
                {
                    self.queue(link,json!({"op":"input","kind":"pluginSearch","key":self.catalog["search"],
                        "online":tab=="market","value":self.catalog["query"],"range":self.catalog["range"]}));
                    return;
                }
                if tab == "market"
                    && self.catalog.is_null()
                    && item(
                        ui,
                        Art::Plugin,
                        l("查看本机插件", "Local plugins"),
                        "",
                        "",
                        valid,
                    )
                {
                    self.load_catalog(link, "plugins");
                    return;
                }
                if tab == "plugins" {
                    if self.catalog["github"].is_string()
                        && item(
                            ui,
                            Art::Globe,
                            l("从 GitHub 添加", "Add from GitHub"),
                            l("预览公开仓库", "Preview public repository"),
                            "+",
                            valid,
                        )
                    {
                        self.queue(
                            link,
                            json!({"op":"pickMarket","key":self.catalog["github"],"github":true}),
                        );
                        return;
                    }
                    if self.catalog["archive"].is_string()
                        && item(
                            ui,
                            Art::Files,
                            l("导入插件源", "Import marketplace"),
                            l("本地 ZIP", "Local ZIP"),
                            "+",
                            valid,
                        )
                    {
                        self.queue(
                            link,
                            json!({"op":"pickMarket","key":self.catalog["archive"]}),
                        );
                        return;
                    }
                    task(
                        ui,
                        &self.catalog["pack"],
                        l("添加离线插件源", "Add offline catalog"),
                        l("布局检查和变更审阅", "Layout and change review"),
                        l(
                            "从安装包导入两项本地技能？插件需单独安装。",
                            "Import two local skills from the app? Installation is separate.",
                        ),
                    );
                    task(
                        ui,
                        &self.catalog["add"],
                        l("导入项目插件源", "Add project marketplace"),
                        ".agents/plugins/marketplace.json",
                        l(
                            "确认使用此项目的插件源？",
                            "Trust this project's marketplace?",
                        ),
                    );
                    if !array(&self.catalog["sources"]).is_empty()
                        && item(
                            ui,
                            Art::Folder,
                            l("管理插件源", "Marketplaces"),
                            "",
                            "",
                            valid,
                        )
                    {
                        self.open(link, Page::Sources);
                        return;
                    }
                }
                if item(
                    ui,
                    Art::Clock,
                    if self.loading {
                        l("正在同步", "Syncing…")
                    } else {
                        l("刷新列表", "Reload")
                    },
                    "",
                    "",
                    valid,
                ) {
                    let tab = tab.to_owned();
                    self.load_catalog(link, &tab);
                    return;
                }
                if self.catalog.is_null() {
                    return;
                }
                if self.catalog["partial"] == true {
                    body(
                        ui,
                        l("部分来源未加载", "Some sources did not load"),
                        14.,
                        palette(ui).gold,
                    );
                }
                let previous = &self.catalog["previous"];
                let more = &self.catalog["more"];
                if previous.is_string() || more.is_string() {
                    let row = space(ui, 48.);
                    let [left, right] = pair(row);
                    for (rect, key, title) in [
                        (left, previous, l("上一页", "Previous")),
                        (right, more, l("下一页", "Next")),
                    ] {
                        if action(
                            ui,
                            rect,
                            ("plugin-page", title),
                            title,
                            Tone::Subtle,
                            key.is_string() && valid,
                        ) {
                            request = Some(json!({"op":"catalogAction","key":key}));
                            break;
                        }
                    }
                }
                let heading = if tab == "market" {
                    match txt(&self.catalog["range"]) {
                        "personal" => l("个人", "Personal"),
                        "workspace" => l("工作区", "Workspace"),
                        _ => l("插件市场", "Marketplace"),
                    }
                } else {
                    txt(&link.view["project"])
                };
                section(ui, heading);
                if array(&self.catalog["items"]).is_empty() {
                    body(
                        ui,
                        if !txt(&self.catalog["query"]).is_empty() {
                            l("没有匹配的条目", "No results")
                        } else if tab == "market" {
                            l(
                                "当前账号没有可用的在线插件",
                                "No online plugins for this account",
                            )
                        } else {
                            l("当前项目暂无条目", "No items in this project")
                        },
                        14.,
                        palette(ui).sub,
                    );
                }
                for row in array(&self.catalog["items"]) {
                    let name = txt(&row["name"]);
                    let enabled = row["on"] == true;
                    let (art, desc, badge) = match tab {
                        "skills" => (Art::Star, txt(&row["description"]), on(enabled)),
                        "plugins" | "installed" | "market" => (
                            Art::Plugin,
                            txt(&row["source"]),
                            if row["allowed"] == false {
                                l("受限", "Limited")
                            } else if row["installed"] == true {
                                on(enabled)
                            } else {
                                "+"
                            },
                        ),
                        _ => (
                            Art::Network,
                            txt(&row["host"]),
                            if row["ready"] == true {
                                "ON"
                            } else if enabled {
                                l("查看", "View")
                            } else {
                                "OFF"
                            },
                        ),
                    };
                    if item(ui, art, name, desc, badge, valid) {
                        if tab == "mcp" {
                            self.detail = row.clone();
                            self.open(link, Page::Server);
                            return;
                        }
                        request = Some(json!({"op":"catalogAction","key":row["key"]}));
                        if tab == "skills" {
                            review =
                                Some((format!("{} {name}", toggle(en, enabled)), desc.to_string()));
                        }
                        break;
                    }
                }
            }
        }
        if let Some(req) = request {
            if let Some((title, text)) = review {
                self.confirm(&title, &text, req);
            } else {
                self.dispatch(link, req);
            }
        }
    }
}

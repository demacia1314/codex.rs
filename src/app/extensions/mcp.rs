//! Server summaries are cheap even for large tool schemas. Only materialize
//! the selected tool's schema and parse its input again when the user edits it.
use super::*;
use list::{Card, Server, rows};

type Rpc = (&'static str, Value);

pub(super) struct Inspection {
    tool: usize,
    schema: String,
    arguments: String,
    parsed: Result<serde_json::Map<String, Value>, serde_json::Error>,
}

impl Inspection {
    fn new(tool: usize, schema: &Value) -> Self {
        Self {
            tool,
            schema: serde_json::to_string_pretty(schema).unwrap_or_default(),
            arguments: "{}".into(),
            parsed: Ok(Default::default()),
        }
    }
}

struct Actions<'a> {
    name: &'a str,
    environment: &'a str,
    thread: &'a str,
    can_call: bool,
    anchor: &'a Response,
    rpc: &'a mut Option<Rpc>,
}

impl Actions<'_> {
    fn request(&mut self, method: &'static str, mut params: Value) {
        if !self.can_call || self.rpc.is_some() {
            return;
        }
        params["server"] = json!(self.name);
        params["threadId"] = json!(self.thread);
        if !self.environment.is_empty() {
            params["environmentId"] = json!(self.environment);
        }
        *self.rpc = Some((method, params));
        self.anchor.scroll_to_me(Some(Align::Min));
    }

    fn resources(&mut self, ui: &mut Ui, server: &Value, found: &Server) {
        let n = found.resources.len() + found.templates.len();
        if n == 0 {
            return;
        }
        CollapsingHeader::new(format!(
            "{} · {n}",
            tr("资源与模板", "Resources and templates")
        ))
        .id_salt("resources")
        .default_open(found.tools.is_empty())
        .show(ui, |ui| {
            rows(ui, "resources", n, None, |ui, layout, i, _| {
                let template = i >= found.resources.len();
                let (item, uri, status) = if template {
                    let item =
                        &server["resourceTemplates"][found.templates[i - found.resources.len()]];
                    (item, label(&item["uriTemplate"]), tr("模板", "Template"))
                } else {
                    let item = &server["resources"][found.resources[i]];
                    (item, label(&item["uri"]), tr("资源", "Resource"))
                };
                Card {
                    art: Art::Files,
                    title: label(&item["name"]),
                    status,
                    tint: muted(ui),
                    source: self.name,
                    description: uri,
                }
                .show(ui, layout, |ui| {
                    if !template
                        && ui
                            .add_enabled(
                                self.can_call && !uri.is_empty(),
                                crate::widgets::Button::new(tr("读取资源", "Read resource")),
                            )
                            .clicked()
                    {
                        self.request("mcpServer/resource/read", json!({"uri":uri}));
                    }
                    if ui.pixel_button(tr("复制地址", "Copy URI")).clicked() {
                        ui.ctx().copy_text(uri.to_owned());
                    }
                });
            });
        });
    }

    fn tools(
        &mut self,
        ui: &mut Ui,
        server: &Value,
        found: &Server,
        selected: &mut Option<Inspection>,
    ) {
        if found.tools.is_empty() {
            return;
        }
        let open = selected.as_ref().map(|draft| draft.tool);
        ui.strong(format!("{} · {}", tr("工具", "Tools"), found.tools.len()));
        rows(
            ui,
            "tool",
            found.tools.len(),
            open,
            |ui, layout, i, expanded| {
                let key = &found.tools[i];
                let tool = &server["tools"][key.as_str()];
                let mut inspect = false;
                Card {
                    art: Art::Chip,
                    title: key,
                    status: tr("工具", "Tool"),
                    tint: accent(ui),
                    source: self.name,
                    description: label(&tool["description"]),
                }
                .show(ui, layout, |ui| {
                    inspect = ui
                        .pixel_button(if expanded {
                            tr("收起", "Collapse")
                        } else {
                            tr("查看参数", "Inspect arguments")
                        })
                        .clicked();
                });
                if inspect {
                    *selected = (!expanded).then(|| Inspection::new(i, &tool["inputSchema"]));
                }
                if !expanded {
                    return;
                }
                let Some(draft) = selected.as_mut().filter(|draft| draft.tool == i) else {
                    return;
                };
                let mut close = false;
                crate::widgets::card(ui, |ui| {
                    ui.add(
                        Label::new(label(&tool["description"]))
                            .wrap()
                            .selectable(true),
                    );
                    blocks::limited(ui, &draft.schema, BlockKind::Json, 270.);
                    if ui
                        .add(
                            crate::widgets::TextEdit::multiline(&mut draft.arguments)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY),
                        )
                        .changed()
                    {
                        draft.parsed = serde_json::from_str(&draft.arguments);
                    }
                    ui.label(tr("直接调用可能修改外部数据，使用该服务已授予的权限。","Direct calls use the service’s granted permissions and may change external data."));
                    if let Err(error) = &draft.parsed {
                        ui.colored_label(ui.visuals().error_fg_color, error.to_string());
                    }
                    ui.horizontal_wrapped(|ui| {
                        close = ui.pixel_button(tr("取消", "Cancel")).clicked();
                        if ui
                            .add_enabled(
                                self.can_call && draft.parsed.is_ok(),
                                crate::widgets::Button::new(tr("确认调用", "Confirm call")),
                            )
                            .clicked()
                            && let Ok(args) = &draft.parsed
                        {
                            self.request(
                                "mcpServer/tool/call",
                                json!({"tool":key,"arguments":args}),
                            );
                            close = true;
                        }
                    });
                });
                if close {
                    *selected = None;
                }
            },
        );
    }
}

pub(super) fn show(
    ui: &mut Ui,
    chat: &Chat,
    index: &mut list::Index,
    inspection: &mut Option<Inspection>,
    pending: bool,
    calling: bool,
    anchor: &Response,
) -> Option<Rpc> {
    let mut rpc = None;
    let active = index.expanded.map(|(_, i)| i);
    rows(
        ui,
        "servers",
        index.servers.len(),
        active,
        |ui, layout, i, expanded| {
            let found = &index.servers[i];
            let server = &chat.catalog.servers[found.index];
            let name = label(&server["name"]);
            let environment = label(&server["environmentId"]);
            let error = server["toolsError"].as_str();
            let auth = label(&server["authStatus"]);
            let (status, tint) = if error.is_some() {
                (tr("加载失败", "Load failed"), ui.visuals().error_fg_color)
            } else {
                match auth {
                    "notLoggedIn" => (tr("未授权", "Sign in required"), ui.visuals().warn_fg_color),
                    "bearerToken" => (tr("令牌", "Token"), accent(ui)),
                    "oAuth" | "oauth" => ("OAuth", accent(ui)),
                    _ => ("MCP", muted(ui)),
                }
            };
            let n = found.tools.len();
            let resources = found.resources.len() + found.templates.len();
            let summary = if crate::i18n::english() {
                format!("{n} tools   ·   {resources} resources")
            } else {
                format!("{n} 个工具   ·   {resources} 个资源")
            };
            Card {
                art: Art::Network,
                title: name,
                status,
                tint,
                source: environment,
                description: error.unwrap_or(&summary),
            }
            .show(ui, layout, |ui| {
                if ui
                    .pixel_button(if expanded {
                        tr("收起", "Collapse")
                    } else {
                        tr("查看服务", "View server")
                    })
                    .clicked()
                {
                    index.expanded = (!expanded).then_some((true, i));
                    *inspection = None;
                }
                if auth == "notLoggedIn"
                    && ui
                        .add_enabled(
                            !pending,
                            crate::widgets::Button::new(tr("授权", "Authorize")),
                        )
                        .clicked()
                {
                    rpc = Some(("mcpServer/oauth/login", json!({"name":name})));
                }
            });
            if expanded {
                if let Some(error) = error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                let mut actions = Actions {
                    name,
                    environment,
                    thread: &chat.active.id,
                    can_call: chat.loaded && !chat.busy && !calling,
                    anchor,
                    rpc: &mut rpc,
                };
                ui.indent(("mcp", name, environment), |ui| {
                    actions.resources(ui, server, found);
                    actions.tools(ui, server, found, inspection);
                    if n + resources == 0 && error.is_none() {
                        ui.weak(tr(
                            "此服务未提供工具或资源。",
                            "No tools or resources provided.",
                        ));
                    }
                });
            }
        },
    );
    rpc
}

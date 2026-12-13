use super::*;
use crate::widgets::TextEdit;
use anyhow::{Result, ensure};
use std::{fs, path::Path};

pub(super) fn tab(ui: &mut Ui, key: &str, title: &str, art: Art, active: bool) -> Response {
    let galley =
        ui.painter()
            .layout_no_wrap(title.into(), TextStyle::Button.resolve(ui.style()), ink(ui));
    let (r, res) = ui.allocate_exact_size(vec2(galley.size().x + 47., 36.), Sense::click());
    res.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), active, title)
    });
    let phase = ease(
        ui.ctx()
            .animate_bool(ui.id().with(("extension-tab", key)), active),
    );
    let tint = accent(ui);
    let fill = ink(ui)
        .gamma_multiply(if res.hovered() { 0.115 } else { 0.044 })
        .lerp_to_gamma(tint.gamma_multiply(0.17), phase);
    let stroke = Stroke::new(1_f32, line(ui).color.lerp_to_gamma(tint, phase));
    crate::widgets::panel(ui.painter(), r, fill, stroke);
    pixel::paint(ui, art, r.left_center() + vec2(18., -phase), 21., 0.);
    ui.painter().galley_with_override_text_color(
        r.left_center() + vec2(34., -galley.size().y / 2.),
        galley,
        ink(ui).lerp_to_gamma(tint, phase),
    );
    if phase > 0. {
        ui.painter().rect_filled(
            Rect::from_center_size(
                r.center_bottom() - vec2(0., 1.),
                vec2((r.width() - 14.) * phase, 3.),
            ),
            0,
            tint,
        );
    }
    res.on_hover_cursor(CursorIcon::PointingHand)
}

pub(super) fn card(ui: &mut Ui, art: Art, body: impl FnOnce(&mut Ui)) {
    let slot = ui.painter().add(Shape::Noop);
    let r = Frame::NONE
        .inner_margin(Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (icon, _) = ui.allocate_exact_size(vec2(24., 24.), Sense::hover());
                pixel::paint(ui, art, icon.center(), 22., 0.);
                ui.vertical(body);
            });
        })
        .response
        .rect;
    let tint = if ui.rect_contains_pointer(r) {
        accent(ui)
    } else {
        ink(ui)
    };
    ui.painter()
        .set(slot, Shape::rect_filled(r, 2, tint.gamma_multiply(0.055)));
    ui.painter().vline(
        r.left(),
        r.y_range(),
        Stroke::new(2_f32, tint.gamma_multiply(0.24)),
    );
    ui.add_space(3.);
}

#[derive(Default)]
pub(super) struct Creator {
    skill: [String; 3],
    server: [String; 3],
    http: bool,
    saving: Option<mpsc::Receiver<Result<()>>>,
    adding_server: Option<String>,
    message: Option<Result<String>>,
}

fn valid_name(name: &str) -> bool {
    let s = name.as_bytes();
    (1..=64).contains(&s.len())
        && s[0].is_ascii_alphanumeric()
        && s[s.len() - 1].is_ascii_alphanumeric()
        && s.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && !name.contains("--")
        && !matches!(name, "nul" | "prn" | "aux" | "con")
        && !(s.len() == 4
            && (name.starts_with("com") || name.starts_with("lpt"))
            && s[3].is_ascii_digit())
}

fn create_skill(home: &Path, name: &str, description: &str, instructions: &str) -> Result<()> {
    ensure!(
        valid_name(name) && !description.trim().is_empty() && !instructions.trim().is_empty(),
        "Incomplete skill"
    );
    let base = home.join("skills");
    fs::create_dir_all(&base)?;
    ensure!(
        fs::symlink_metadata(&base)?.file_type().is_dir()
            && base.canonicalize()?.parent() == Some(home.canonicalize()?.as_path()),
        "Invalid skill directory"
    );
    let dir = base.join(name);
    let doc = format!(
        "---\nname: {}\ndescription: {}\n---\n\n{}\n",
        json!(name),
        json!(description.trim()),
        instructions.trim()
    );
    // An existing folder may contain third-party code. Never merge with it.
    fs::create_dir(&dir)?;
    let result = crate::app::instructions::Document::store(&dir.join("SKILL.md"), None, &doc);
    if result.is_err() {
        let _ = fs::remove_dir(&dir);
    }
    result
}

fn mcp_config(http: bool, endpoint: &str, extra: &str) -> Option<Value> {
    let endpoint = endpoint.trim();
    if endpoint.is_empty() || endpoint.chars().any(char::is_control) {
        return None;
    }
    if !http {
        let args: Vec<_> = extra
            .lines()
            .map(str::trim)
            .filter(|arg| !arg.is_empty())
            .collect();
        return Some(json!({"command":endpoint,"args":args}));
    }
    let url = reqwest::Url::parse(endpoint).ok()?;
    let local = matches!(url.host_str()?, "localhost" | "127.0.0.1" | "[::1]");
    if !(url.scheme() == "https" || url.scheme() == "http" && local)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let mut value = json!({"url":endpoint});
    let env = extra.trim();
    if !env.is_empty() {
        if env.as_bytes()[0].is_ascii_digit()
            || !env.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return None;
        }
        value["bearer_token_env_var"] = json!(env);
    }
    Some(value)
}

fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, lines: usize) {
    ui.add_space(3.);
    ui.strong(label);
    let edit = if lines == 1 {
        TextEdit::singleline(value)
    } else {
        TextEdit::multiline(value).desired_rows(lines)
    };
    ui.add(
        edit.hint_text(hint)
            .desired_width(f32::INFINITY)
            .char_limit(if lines > 1 { 65536 } else { 1024 }),
    );
}

impl Creator {
    pub(super) fn poll(&mut self, chat: &mut Chat, open: &mut bool) {
        if let Some(rx) = &self.saving {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(anyhow::anyhow!("Skill writer stopped")),
            };
            self.saving = None;
            if result.is_ok() {
                chat.load_skills(true);
                *open = false;
                self.skill = Default::default();
            }
            self.message = Some(
                result.map(|_| tr("技能已保存，正在刷新", "Skill saved · Refreshing").to_owned()),
            );
        }
        if self.adding_server.is_some()
            && !chat.waiting("config/value/write")
            && !chat.waiting("config/read")
        {
            let name = self.adding_server.take().unwrap();
            if chat.catalog.mcp_names.contains(&name) {
                self.server = Default::default();
                *open = false;
                self.message = Some(Ok(format!(
                    "{name} · {}",
                    tr("配置已保存", "Configuration saved")
                )));
            } else {
                self.message = Some(Err(anyhow::anyhow!(tr(
                    "未确认保存，请刷新后重试。",
                    "Save unconfirmed. Refresh and retry."
                ))));
            }
        }
    }

    pub(super) fn feedback(&self, ui: &mut Ui) {
        match &self.message {
            Some(Ok(ok)) => {
                ui.colored_label(accent(ui), ok);
            }
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, e.to_string());
            }
            _ => {}
        }
    }

    pub(super) fn form(&mut self, ui: &mut Ui, skill: bool, chat: &mut Chat, pending: bool) {
        let writing = self.saving.is_some() || self.adding_server.is_some();
        if writing {
            ui.spinner();
        }
        ui.add_enabled_ui(!writing,|ui|{
            let locked=pending||!chat.ready||chat.waiting("config/read");
            if skill {
                let [name,desc,body]=&mut self.skill;
                field(ui,tr("技能名称","Skill name"),name,"code-review",1);
                field(ui,tr("何时使用","When to use"),desc,tr("说明技能的用途和触发条件","Describe the task and trigger"),1);
                field(ui,tr("技能指令","Instructions"),body,tr("用 Markdown 描述工作步骤","Write the steps in Markdown"),5);
                ui.weak(tr("保存为应用级 skills/<名称>/SKILL.md，所有项目可用。","Saved to skills/<name>/SKILL.md for all projects in this app."));
                let duplicate=chat.skills.iter().chain(&chat.catalog.disabled).any(|s|s.0==*name);
                let valid=validate(ui,name,duplicate);
                ui.add_enabled_ui(valid && !desc.trim().is_empty() && !body.trim().is_empty() && !locked, |ui|{
                    if primary(ui,tr("创建技能","Create skill")).clicked(){
                        let (tx,rx)=mpsc::channel();
                        self.saving=Some(rx);
                        self.message=None;
                        let (name,desc,body)=(name.clone(),desc.clone(),body.clone());
                        let ctx=ui.ctx().clone();
                        tokio::task::spawn_blocking(move||{
                            let _=tx.send(crate::runtime::home().and_then(|home|create_skill(&home,&name,&desc,&body)));
                            ctx.request_repaint();
                        });
                    }
                });
            } else {
                let [name,target,extra]=&mut self.server;
                let old=self.http;
                crate::app::providers::controls::segments(ui,"mcp-transport",&mut self.http,["STDIO","HTTP"],false);
                if old!=self.http {target.clear();extra.clear();}
                field(ui,tr("服务名称","Server name"),name,"project-tools",1);
                if self.http {
                    field(ui,tr("服务地址","Server URL"),target,"https://example.com/mcp",1);
                    field(ui,tr("令牌环境变量（可选）","Token environment variable (optional)"),extra,"MCP_API_TOKEN",1);
                    ui.weak(tr("仅接受 HTTPS 或本机 HTTP。填写变量名，请勿粘贴密钥。","Use HTTPS or localhost HTTP. Enter a variable name. Keep secrets out of the form."));
                } else {
                    field(ui,tr("可执行程序","Executable"),target,"node",1);
                    field(ui,tr("参数 · 每行一个","Arguments · One per line"),extra,r"C:\tools\server.js",3);
                    ui.colored_label(ui.visuals().warn_fg_color,tr("保存并载入后，客户端可运行此程序。请核对来源和参数。","Reloading can start this program. Check the executable and arguments."));
                }
                let duplicate=chat.catalog.mcp_names.contains(name)||chat.catalog.servers.iter().any(|s|s["name"]==name.as_str());
                let valid=validate(ui,name,duplicate);
                let config=mcp_config(self.http,target,extra);
                if config.is_none()&&!target.is_empty(){ui.colored_label(ui.visuals().error_fg_color,tr("请核对地址和环境变量名。","Check the URL and variable name."));}
                ui.add_enabled_ui(valid&&config.is_some()&&!locked,|ui|{
                    if primary(ui,tr("保存并重新载入","Save and reload")).clicked(){
                        self.message=None;
                        self.adding_server=Some(name.clone());
                        chat.error.clear();
                        chat.rpc("config/value/write",json!({"keyPath":format!("mcp_servers.{name}"),"mergeStrategy":"upsert","expectedVersion":chat.catalog.config_version,"value":config}));
                    }
                });
            }
        });
    }
}

fn validate(ui: &mut Ui, name: &str, duplicate: bool) -> bool {
    if duplicate {
        ui.colored_label(
            ui.visuals().error_fg_color,
            tr("名称已使用", "Name already in use"),
        );
    } else if !name.is_empty() && !valid_name(name) {
        ui.weak(tr("请用 1–64 个小写英文字母、数字和单连字符，避开系统保留名。","Use 1–64 lowercase letters and digits separated by single hyphens. Avoid reserved names."));
    }
    !duplicate && valid_name(name)
}

#[test]
fn create_skill_preserves_yaml_and_never_overwrites() {
    let home = tempfile::tempdir().unwrap();
    let save = |name: &str| create_skill(home.path(), name, "if: \"build\" #1", "Check tests.");
    for bad in [
        "..", "aux", "com1", r"sub\x", "-name", "a.b", "foo--bar", "",
    ] {
        assert!(save(bad).is_err());
    }
    save("review-2").unwrap();
    assert!(save("review-2").is_err());
    let text = fs::read_to_string(home.path().join("skills/review-2/SKILL.md")).unwrap();
    assert!(text.contains("description: \"if: \\\"build\\\" #1\""));
}

#[test]
fn server_config_keeps_argument_boundaries_and_secrets_out_of_urls() {
    assert_eq!(
        mcp_config(false, "node", "file name.js\n--flag").unwrap()["args"],
        json!(["file name.js", "--flag"])
    );
    for invalid in [
        "http://remote.test/mcp",
        "https://a:b@host",
        "file:///local",
        "https://api.test/?secret=123",
    ] {
        assert!(mcp_config(true, invalid, "").is_none());
    }
    assert_eq!(
        mcp_config(true, "http://127.0.0.1:3845/mcp", "MY_TOKEN").unwrap()["bearer_token_env_var"],
        "MY_TOKEN"
    );
}

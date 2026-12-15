//! Browse only the folders published by another computer on this account.
//! The local draft and any attachments stay on this computer.
use super::*;

#[derive(Clone, Hash)]
pub(crate) enum ProjectPicker {
    Devices,
    Folders(String),
}

impl Link {
    pub fn browse_projects(&mut self) {
        self.tab = 0;
        self.workspace = Some(ProjectPicker::Devices);
    }

    fn own_computer(&self, d: &V) -> bool {
        self.logged_in()
            && !txt(&self.session["user"]).is_empty()
            && d["user"] == self.session["user"]
            && !txt(&d["id"]).is_empty()
            && d["id"] != self.session["id"]
            && d["mobile"] != true
    }

    fn project_access(&self, d: &V) -> bool {
        self.own_computer(d)
            && self.online
            && d["online"] == true
            && d["connected"] == true
            && d["level"] == 2
            && self.text_receipt.is_none()
            && self.send_pending.is_none()
            && self.branch.is_none()
            && self.confirm.is_none()
    }

    fn open_project(&mut self, ctx: &Context, device: &str, id: &str) {
        if self.target != device
            || self.waiting_for_view()
            || self.binding_pin()
            || self.view["independent"] != true
            || !array(&self.data["devices"])
                .iter()
                .any(|d| d["id"] == device && self.project_access(d))
        {
            return;
        }
        if let Some(pin) = self.project_pin(id) {
            self.select_remote(ctx, &pin, false);
            if self.pin == pin {
                self.workspace = None;
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn workspace_list(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let roster = self.data.clone();
        let devices = array(&roster["devices"]);
        let ctx = ui.ctx().clone();
        match self.workspace.clone() {
            Some(ProjectPicker::Devices) => {
                if skin::button(ui, l("返回", "Back"), false) {
                    self.workspace = None;
                    return;
                }
                skin::heading(ui, l("远程设备", "Remote computers"));
                let mut any = false;
                for d in devices {
                    if !self.own_computer(d) {
                        continue;
                    }
                    any = true;
                    let id = txt(&d["id"]);
                    let active = self.project_access(d);
                    let (state, ink) = presence(
                        ui,
                        en,
                        self.online && d["online"] == true,
                        d["busy"] == true,
                    );
                    let row = Row {
                        art: Art::Monitor,
                        title: txt(&d["label"]),
                        detail: if active {
                            l("选择项目文件夹", "Choose project folder")
                        } else if !self.online || d["online"] != true {
                            l("设备离线", "Computer offline")
                        } else if d["connected"] != true || d["level"] != 2 {
                            l("请先在设备页连接", "Connect in Devices first")
                        } else {
                            l("请先完成当前操作", "Finish the pending action first")
                        },
                        status: state,
                        color: ink,
                        action: active.then_some(l("选择设备", "Select computer")),
                        expanded: false,
                    };
                    if ui.push_id(id, |ui| row.show(ui)).inner && active {
                        if id != self.target {
                            self.watch(&ctx, id);
                        }
                        if self.target == id {
                            self.workspace = Some(ProjectPicker::Folders(id.into()));
                        }
                        return;
                    }
                }
                if !any {
                    empty(
                        ui,
                        Art::Network,
                        l("暂无其他电脑", "No other computers"),
                        l(
                            "在另一台电脑登录同一 codex.rs 账号。",
                            "Use the same codex.rs account on another computer.",
                        ),
                    );
                }
            }
            Some(ProjectPicker::Folders(device)) => {
                let Some(peer) = devices
                    .iter()
                    .find(|d| d["id"] == device && self.target == device && self.project_access(d))
                else {
                    self.workspace = Some(ProjectPicker::Devices);
                    ctx.request_repaint();
                    return;
                };
                if skin::button(ui, l("其他设备", "Other computers"), false) {
                    self.workspace = Some(ProjectPicker::Devices);
                    return;
                }
                skin::heading(ui, txt(&peer["label"]));
                if !self.view.is_object() || self.waiting_for_view() || self.binding_pin() {
                    ui.weak(self.wait_title(en));
                    if self.can_retry_view() && skin::button(ui, l("重新同步", "Retry sync"), true)
                    {
                        self.retry_view(&ctx);
                    }
                    return;
                }
                let projects = array(&self.view["projects"]);
                let mut chosen = None;
                if self.view["independent"] == true {
                    for folder in projects.iter().take(64) {
                        let id = txt(&folder["id"]);
                        if id.len() != 32
                            || !id.bytes().all(|b| b.is_ascii_hexdigit())
                            || txt(&folder["name"]).is_empty()
                        {
                            continue;
                        }
                        let current = self.view["projectId"] == id;
                        let detail = txt(&folder["hint"]);
                        let row = Row {
                            art: if current {
                                Art::MintFolder
                            } else {
                                Art::Folder
                            },
                            title: txt(&folder["name"]),
                            detail: if detail.is_empty() {
                                l("新建远程对话", "Start a remote chat")
                            } else {
                                detail
                            },
                            status: if current { l("当前", "Current") } else { "" },
                            color: tint(ui),
                            action: Some(l("在此新建对话", "Start a chat here")),
                            expanded: current,
                        };
                        if ui.push_id(id, |ui| row.show(ui)).inner {
                            chosen = Some(id.to_owned());
                        }
                    }
                }
                if let Some(id) = chosen {
                    self.open_project(&ctx, &device, &id);
                    return;
                }
                if projects.is_empty() || self.view["independent"] != true {
                    empty(
                        ui,
                        Art::Folder,
                        l("未收到项目列表", "No shared projects"),
                        l(
                            "在远程电脑更新客户端并添加项目。",
                            "Update the remote client and add a project there.",
                        ),
                    );
                }
                if self.view["independent"] == true
                    && skin::button(
                        ui,
                        l("使用远程当前目录", "Use current remote folder"),
                        false,
                    )
                {
                    let previous = self.pin.clone();
                    self.action(&ctx, "new", "");
                    if self.pin != previous {
                        self.workspace = None;
                    }
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_folder_menu_binds_only_the_chosen_computer_and_rechecks_access() {
        let ctx = Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let mut link = Link::new(V::Null, false);
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let (_, events) = std::sync::mpsc::sync_channel(1);
        link.net = Some(Transport { tx, events });
        link.browse_projects();
        link.account(json!({"id":"here","user":"owner","token":"test"}));
        let roster = json!({"devices":[
            {"id":"here","label":"Local","user":"owner","online":true,"connected":true,"level":2},
            {"id":"phone","label":"Phone","user":"owner","mobile":true,"online":true,"connected":true,"level":2},
            {"id":"other","label":"Shared","user":"friend","online":true,"connected":true,"level":2},
            {"id":"remote","label":"Remote PC","user":"owner","online":true,"connected":true,"level":2}
        ]});
        link.update_roster(roster.clone());
        let draw = |app: &mut Link, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(350., 650.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE.inner_margin(16))
                        .show(ctx, |ui| app.show(ui, true));
                },
            )
        };
        let tap = |app: &mut Link, label: &str| {
            draw(app, vec![]);
            let frame = draw(app, vec![]);
            let mut pos = None;
            for s in frame.shapes {
                if let Shape::Text(g) = s.shape {
                    assert!(!matches!(g.galley.text(), "Local" | "Phone" | "Shared"));
                    if g.galley.text() == label {
                        pos = Some(g.visual_bounding_rect().center());
                    }
                }
            }
            let pos = pos.unwrap_or_else(|| panic!("No {label}"));
            for pressed in [true, false] {
                draw(
                    app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        assert!(rx.try_recv().is_err());
        tap(&mut link, "Remote PC");
        assert_eq!(
            rx.try_recv().unwrap(),
            json!({"op":"watch","device":"remote"})
        );
        let id = "ac265ab6c4fa4b139c82a3bf7457dfac";
        link.pin = "currently-open".into();
        link.change_view(json!({"independent":true,"thread":"currently-open","projects":[{"id":id,"name":"Tools"}]}));
        link.inputs[5] = "private draft".into();
        link.open_project(&ctx, "other", id);
        link.open_project(&ctx, "remote", "C:/raw/path");
        let mut stale = roster.clone();
        stale["devices"][3]["level"] = json!(1);
        link.update_roster(stale);
        link.open_project(&ctx, "remote", id);
        assert!(rx.try_recv().is_err());
        link.update_roster(roster);
        tap(&mut link, "Tools");
        let msg = rx.try_recv().unwrap();
        assert_eq!(msg["op"], "watch");
        assert_eq!(msg["device"], "remote");
        assert!(link.pin.starts_with("draft-") && link.pin.ends_with(&format!("_p-{id}")));
        assert_eq!(msg["pin"], link.pin);
        assert!(!msg.to_string().contains("private draft") && link.workspace.is_none());
        assert!(rx.try_recv().is_err());
        link.browse_projects();
        link.account(V::Null);
        assert!(link.workspace.is_none());
    }
}

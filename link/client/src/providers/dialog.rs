use super::*;

fn pick(ui: &mut Ui, label: &str, width: f32, selected: bool, art: Option<Art>) -> bool {
    let (_, r) = ui.allocate_space(vec2(width.max(1.), 46.));
    let res = ui
        .interact(r, ui.id().with(("provider-option", label)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let (hover, down) = skin::hover(ui, &res);
    let accent = tint(ui);
    let ink = if selected {
        accent
    } else {
        ui.visuals().text_color()
    };
    let bg = ui
        .visuals()
        .extreme_bg_color
        .lerp_to_gamma(accent, (if selected { 0.14 } else { 0.03 }) + hover * 0.06);
    let frame = r.shrink2(vec2(down, 2. + down));
    panel(
        ui.painter(),
        frame,
        bg,
        Stroke::new(
            1_f32,
            if selected {
                accent
            } else {
                ui.visuals().widgets.noninteractive.bg_stroke.color
            },
        ),
    );
    let mut body = frame.shrink2(vec2(9., 0.));
    if let Some(art) = art {
        paint(ui, art, body.left_center() + vec2(12., 0.), 24., hover);
        body.min.x += 33.;
    }
    let mut job =
        egui::text::LayoutJob::simple_singleline(label.to_owned(), FontId::proportional(14.), ink);
    job.wrap.max_width = body.width().max(1.);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    let x = if art.is_some() {
        body.left()
    } else {
        body.center().x - galley.size().x * 0.5
    };
    ui.painter().galley(
        pos2(x, body.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    res.clicked()
}

fn label(d: &V) -> String {
    let id = txt(&d["id"]);
    format!(
        "{}   ·   #{}",
        txt(&d["label"]),
        id.get(id.len().saturating_sub(6)..).unwrap_or_default()
    )
}

impl Link {
    pub(crate) fn provider_entry(&self, ui: &mut Ui, en: bool) -> bool {
        let show = array(&self.data["devices"])
            .iter()
            .any(|d| d["user"] == self.session["user"] && d["id"] != self.session["id"]);
        if !show {
            return false;
        }
        let hit = pick(
            ui,
            tr(en, "导入模型服务", "Import providers"),
            ui.available_width(),
            true,
            Some(Art::Chip),
        );
        ui.add_space(5.);
        hit
    }
    pub fn provider_dialog(&mut self, ui: &mut Ui, en: bool) {
        if !self.providers.active() || self.confirm.is_some() || self.edit.is_some() {
            return;
        }
        let ctx = ui.ctx().clone();
        let width = (ui.max_rect().width() - 22.).clamp(196., 425.);
        let height = (ui.max_rect().height() - 148.).max(52.);
        let phase = self
            .providers
            .session
            .as_ref()
            .map(|s| (s.id.clone(), std::mem::discriminant(&s.stage)));
        let l = |z, e| tr(en, z, e);
        let peers = array(&self.data["devices"]);
        let mut cancel = false;
        let mut accept = false;
        let mut begin = None;
        let overlay=Modal::new(Id::new("local-provider-import")).frame(Frame::NONE)
            .backdrop_color(Color32::from_black_alpha(173)).show(&ctx,|ui|{
            desktop::theme(ui);
            ui.set_width(width);
            ui.spacing_mut().item_spacing=vec2(8.,6.);
            ui.push_id(("provider-step",phase), |ui| card(ui,|ui|{
                let mut primary=None;
                let mut can_cancel=true;
                let export=self.providers.session.as_ref().is_some_and(|s|matches!(s.stage,Stage::Consent(_)|Stage::Exporting(_)|Stage::Sent));
                ui.horizontal(|ui|{
                    let (r,_)=ui.allocate_exact_size(vec2(28.,28.),Sense::hover());
                    paint(ui,Art::Shield,r.center(),26.,0.);
                    ui.label(RichText::new(if export{l("发送模型服务","Send providers")}else{l("导入模型服务","Import providers")}).size(18.).strong());
                });
                ScrollArea::vertical().id_salt("provider-exchange").max_height(height).auto_shrink([false,true]).show(ui,|ui|{
                    if let Some((chosen,replace))=&mut self.providers.picker{
                        let mut count=0;
                        for d in peers.iter().filter(|d|peer(&self.session,d)){
                            count+=1;
                            let id=txt(&d["id"]);
                            if chosen.is_empty(){*chosen=id.into()}
                            if ui.push_id(id,|ui|pick(ui,&label(d),ui.available_width(),id==chosen,Some(access::device_art(d)))).inner{*chosen=id.into()}
                        }
                        if count==0{
                            ui.weak(l("请在另一台设备登录同一账号，并打开新版应用。","Open the latest app on another device signed in to this account."));
                            return
                        }
                        ui.horizontal(|ui|{
                            let w=(ui.available_width()-8.)*0.5;
                            if pick(ui,l("覆盖","Replace"),w,*replace,None){*replace=true;}
                            if pick(ui,l("追加","Append"),w,!*replace,None){*replace=false;}
                        });
                        ui.weak(if *replace{l("确认导入后替换本机的供应商。","Replaces local providers after review.")}else{l("保留本机供应商，跳过重复配置。","Keeps local providers and skips duplicates.")});
                        if peers.iter().any(|d|peer(&self.session,d)&&d["id"]==*chosen){primary=Some(l("请求导入","Request import"));}
                    }else if let Some(s)=&self.providers.session{
                        if let Some(d)=peers.iter().find(|d|d["id"]==s.peer){ui.label(label(d));}
                        ui.colored_label(tint(ui),format!("{}   ·   {} s",if s.replace{l("覆盖","Replace")}else{l("追加","Append")},s.until.saturating_duration_since(Instant::now()).as_secs()));
                        match &s.stage{
                            Stage::Connecting(_)=>{ui.weak(l("等待对方设备响应…","Waiting for device…"));}
                            Stage::Consent(channel)|Stage::Waiting(channel)=>{
                                ui.label(RichText::new(&channel.code).monospace().size(25.).color(tint(ui)));
                                if export{
                                    ui.label(l("核对两端数字后，允许发送已配置的服务和 API 密钥。","Match the numbers on both screens before sending providers and API keys."));
                                    primary=Some(l("一致，发送","Match · Send"));
                                }else{
                                    ui.label(l("在来源设备核对数字并确认发送。","Check the code and approve on the source device."));
                                }
                            }
                            Stage::Exporting(_)=>{ui.weak(l("正在加密…","Encrypting…"));}
                            Stage::Applying=>{ui.weak(l("正在应用…","Applying…"));can_cancel=false;}
                            Stage::Sent=>{ui.weak(l("已发送，等待导入确认","Sent. Waiting for confirmation."));}
                            Stage::Review(_,hosts)=>{
                                ui.strong(format!("{} {}",hosts.len(),l("个供应商","providers")));
                                for host in hosts{ui.label(host);}
                                if self.mobile{ui.weak(l("用于本机会话，退出本机核心后清除。","Available until you close on-device Core."));}
                                ui.weak(l("仅导入你信任的服务。","Only import providers you trust."));
                                primary=Some(if s.replace{l("确认覆盖","Replace")}else{l("确认追加","Append")});
                            }
                        }
                    }else if let Some(info)=self.providers.notice{
                        match info{
                            Ok(0)=>{ui.label(l("配置已同步，无需继续操作","Providers are up to date"));}
                            Ok(n)=>{ui.label(format!("{} · {n}",l("导入成功","Imported")));}
                            Err(p)=>{ui.label(p.label(en));}
                        }
                    }
                });
                ui.horizontal(|ui|{
                    let w=if primary.is_some(){(ui.available_width()-8.)*0.39}else{ui.available_width()};
                    let dismiss=if self.providers.notice.is_some(){l("完成","Done")}else{l("取消","Cancel")};
                    if can_cancel && pick(ui,dismiss,w,false,None){cancel=true;}
                    if let Some(text)=primary && ui.push_id(&self.providers.picker,|ui|pick(ui,text,ui.available_width(),true,None)).inner {
                        if let Some(picker)=&self.providers.picker{begin=Some(picker.clone())}else{accept=true}
                    }
                });
            }));
        });
        if cancel || overlay.should_close() {
            self.dismiss_provider(&ctx);
        } else if let Some((from, mode)) = begin {
            self.begin_import(&ctx, from, mode)
        } else if accept {
            self.provider_consent();
        }
        if accept || cancel {
            ctx.request_repaint()
        }
    }
}
impl ProviderProblem {
    fn label(self, en: bool) -> &'static str {
        let l = |z, e| tr(en, z, e);
        match self {
            Self::Empty => l("没有可导入的 API 供应商", "No API providers to import"),
            Self::Busy => l(
                "请在本机任务结束并关闭手机操作后重试",
                "Finish local work and turn off Phone Use first",
            ),
            Self::Storage => l(
                "保存失败，原配置已保留",
                "Could not save. Original providers kept.",
            ),
            Self::Invalid => l(
                "服务配置不兼容或校验失败，原配置已保留",
                "Unsupported or invalid data. Original providers kept.",
            ),
            Self::Capacity => l(
                "超出本机支持的数量或大小，原配置已保留",
                "Too many providers or too much data. Original providers kept.",
            ),
            Self::Offline => l(
                "设备已离线或传输中断",
                "Device offline or transfer interrupted",
            ),
            Self::Declined => l(
                "对方已取消或暂时无法导入",
                "Transfer cancelled or unavailable",
            ),
            Self::Expired => l(
                "请求已过期，请重新导入",
                "Request expired. Please try again.",
            ),
            Self::Unconfirmed => l(
                "未收到完成回执，请先核对接收设备的服务列表",
                "No receipt. Check the receiving device before retrying.",
            ),
            Self::MobileEndpoint => l(
                "安卓仅支持 HTTPS 服务，请先检查来源地址",
                "Android requires HTTPS. Check the source endpoints.",
            ),
            Self::Unsaved => l(
                "请先保存本机的供应商修改",
                "Save your local provider edits first",
            ),
        }
    }
}

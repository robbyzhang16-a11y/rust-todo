//! Global right workspace and application settings. Local Bash is invoked
//! only on explicit user interaction, never exposed to the AI tool bridge.
use crate::{extensions::ExtensionPanel, chat::ChatPanel, terminal::{TerminalPanel,detect_bash}, chip, BLUE, MUTED, RED, TEXT, heading, quiet_button, action_button};
use eframe::egui::{self, Align, Color32, Context, Frame, Layout, RichText, TextEdit};
use serde::{Deserialize,Serialize};
use std::{fs,io::{self,Write},path::{Path,PathBuf}};

#[derive(Clone,Debug,Default,Serialize,Deserialize,PartialEq,Eq)]
#[serde(default)]
struct GeneralSettings {
    /// Empty = auto-discover. Explicit values are executable paths, not shell strings.
    bash_path:String,
}
impl GeneralSettings {
    fn load(path:&Path)->Result<Self,String> {
        match fs::read(path) {
            Ok(bytes)=>serde_json::from_slice(&bytes).map_err(|e|format!("通用配置读取失败：{e}")),
            Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(Self::default()),
            Err(e)=>Err(format!("通用配置读取失败：{e}")),
        }
    }
    fn save(&self,path:&Path)->Result<(),String>{
        let parent=path.parent().ok_or("配置路径无效")?;
        fs::create_dir_all(parent).map_err(|e|e.to_string())?;
        let mut tmp=tempfile::NamedTempFile::new_in(parent).map_err(|e|e.to_string())?;
        serde_json::to_writer_pretty(tmp.as_file_mut(),self).map_err(|e|e.to_string())?;
        tmp.flush().map_err(|e|e.to_string())?;
        tmp.as_file().sync_all().map_err(|e|e.to_string())?;
        tmp.persist(path).map_err(|e|e.to_string())?;Ok(())
    }
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
enum RightTab{#[default] Ai,Bash}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
enum Category{#[default] General,Ai}
#[derive(Default)]
pub struct RightWorkspace{
    tab:RightTab,
    terminal:TerminalPanel,
    settings:GeneralSettings,
    config_path:PathBuf,
    draft:Option<GeneralSettings>,
    settings_visible:bool,
    category:Category,
    error:String,
    detected:String,
    expanded:bool,
    extensions:Option<ExtensionPanel>,
    ai_extensions:bool,
    recovery_written:bool,
}
impl RightWorkspace{
    pub fn load(dir:&Path)->Self{
        let path=dir.join("settings.json");
        let (settings,error)=match GeneralSettings::load(&path){Ok(s)=>(s,String::new()),Err(e)=>(GeneralSettings::default(),e)};
        let draft=crate::model::take_update_draft::<GeneralSettings>(&dir.join("general-update-draft.json"));
        Self{settings,config_path:path,error,detected:detect_bash().unwrap_or_default(),extensions:Some(ExtensionPanel::load(dir.to_path_buf())),settings_visible:draft.is_some(),draft,..Self::default()}
    }
    pub fn open_ai(&mut self,chat:&mut ChatPanel){self.tab=RightTab::Ai;chat.visible=true;}
    pub fn run_selection(&mut self,command:String,chat:&mut ChatPanel,ctx:&Context){
        self.tab=RightTab::Bash;chat.visible=true;
        let path=self.effective_bash();
        self.terminal.execute(&command,&path,ctx);
        ctx.request_repaint();
    }
    fn effective_bash(&self)->String{
        if self.settings.bash_path.trim().is_empty(){self.detected.clone()}else{self.settings.bash_path.trim().to_owned()}
    }
    fn begin_settings(&mut self,chat:&mut ChatPanel,category:Category){
        if !self.settings_visible{
            if self.draft.is_none(){self.draft=Some(self.settings.clone());}
            chat.begin_settings();
        }
        self.category=category;
        if category==Category::Ai{self.ai_extensions=false;}
        self.settings_visible=true;
    }
    pub fn open_settings(&mut self,chat:&mut ChatPanel){if !self.settings_visible{self.begin_settings(chat,Category::General);}}
    pub fn close_settings(&mut self,chat:&mut ChatPanel){
        self.settings_visible=false;self.draft=None;chat.close_settings();
    }
    pub fn settings_is_open(&self)->bool{self.settings_visible}
    pub fn prepare_update_restart(&mut self)->bool{
        if let Some(draft)=self.draft.as_ref().filter(|d|**d!=self.settings){
            let path=self.config_path.with_file_name("general-update-draft.json");
            if let Err(error)=crate::model::save_update_draft(&path,draft){
                self.error=format!("升级前保存设置草稿失败：{error}");return false;
            }
            self.recovery_written=true;
        }
        true
    }
    pub fn cancel_update_restart(&mut self){
        if self.recovery_written{let _=fs::remove_file(self.config_path.with_file_name("general-update-draft.json"));self.recovery_written=false;}
    }
    pub fn stop_for_update(&mut self){self.terminal.stop_for_update();}
    pub fn is_expanded(&self)->bool{self.expanded}
    pub fn show(&mut self,ctx:&Context,chat:&mut ChatPanel){
        self.expanded=false;
        if chat.take_settings_request(){self.begin_settings(chat,Category::Ai);}
        if !chat.visible{return;}
        let w=ctx.available_rect().width().max(1.);
        // Leave only the draggable seam at maximum width so the panel can be restored.
        let max=if self.settings_visible{(w-480.).max(1.)}else{(w-6.).max(1.)};let min=max.min(300.);
        let path=self.effective_bash();
        egui::SidePanel::right("right-workspace")
            .default_width((w*0.36).clamp(310.,470.).min(max))
            .min_width(min).max_width(max).resizable(true)
            .frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(14,10)))
            .show_separator_line(true)
            .show(ctx,|ui|{
                self.expanded = ui.max_rect().width() >= w-28. || w-ui.max_rect().width()<200.;
                ui.horizontal(|ui|{
                    ui.spacing_mut().item_spacing.x=5.;
                    let ai_label=if chat.has_pending_approval(){"AI 待确认"}else{"AI Chat"};
                    if chip(ui,ai_label,86.,self.tab==RightTab::Ai,29.).clicked(){self.tab=RightTab::Ai;}
                    if chip(ui,"Bash",65.,self.tab==RightTab::Bash,29.).clicked(){self.tab=RightTab::Bash;}
                    ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                        if ui.add(quiet_button("×")).on_hover_text("收起右侧面板").clicked(){chat.visible=false;}
                    });
                });
                ui.separator();
                match self.tab{
                    RightTab::Ai=>chat.show_content(ui,ctx),
                    RightTab::Bash=>self.terminal.show(ui,ctx,&path),
                }
            });
    }
    /// Settings occupy the same main content area as Todo / Note / Project.
    pub fn settings_page(&mut self,ctx:&Context,chat:&mut ChatPanel){
        if !self.settings_visible{return;}
        let mut done=false;
        egui::CentralPanel::default().frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(24,20))).show(ctx,|ui|{
                ui.horizontal(|ui|{
                    ui.label(RichText::new("设置").font(heading(22.)).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                        if ui.add(quiet_button("返回")).clicked(){done=true;}
                    });
                });
                ui.add_space(10.);
                ui.horizontal(|ui|{
                    if chip(ui,"通用",88.,self.category==Category::General,30.).clicked(){self.category=Category::General;}
                    if chip(ui,"AI",88.,self.category==Category::Ai,30.).clicked(){self.category=Category::Ai;}
                });
                ui.separator();ui.add_space(12.);
                egui::ScrollArea::vertical().id_salt("main-settings-scroll").show(ui,|ui|match self.category{
                    Category::General=>{
                        ui.label(RichText::new("Bash").font(heading(15.)).color(TEXT));
                        ui.label(RichText::new("可执行文件路径（留空时自动查找）").color(MUTED));
                        let draft=self.draft.get_or_insert_with(||self.settings.clone());
                        ui.add(TextEdit::singleline(&mut draft.bash_path).desired_width(f32::INFINITY).hint_text("自动检测，例如 C:\\Program Files\\Git\\bin\\bash.exe"));
                        ui.horizontal(|ui|{
                            if ui.button("自动查找").clicked(){self.detected=detect_bash().unwrap_or_default();draft.bash_path.clear();}
                            if self.detected.is_empty(){ui.label(RichText::new("未检测到 Bash，请填写路径").size(12.).color(RED));}
                            else{ui.label(RichText::new("已检测到 Bash").size(12.).color(BLUE));}
                        });
                        if !self.detected.is_empty(){ui.label(RichText::new(&self.detected).size(12.).color(MUTED));}
                        ui.label(RichText::new("新路径将在下次打开 Bash 会话时生效；不会自动运行命令。").size(12.).color(MUTED));
                        if !self.error.is_empty(){ui.label(RichText::new(&self.error).color(RED));}
                        ui.add_space(12.);
                        ui.horizontal(|ui|{
                            if ui.button("取消").clicked(){*draft=self.settings.clone();}
                            if ui.add(action_button("保存设置")).clicked(){
                                let mut next=draft.clone();
                                next.bash_path=next.bash_path.trim().to_owned();
                                match next.save(&self.config_path){
                                    Ok(())=>{self.settings=next;*draft=self.settings.clone();self.error.clear();}
                                    Err(e)=>self.error=format!("保存失败：{e}"),
                                }
                            }
                        });
                    }
                    Category::Ai=>{
                        ui.horizontal(|ui|{
                            if chip(ui,"模型与会话",106.,!self.ai_extensions,28.).clicked(){self.ai_extensions=false;}
                            if chip(ui,"MCP / Skill",106.,self.ai_extensions,28.).clicked(){self.ai_extensions=true;}
                        });
                        ui.separator();
                        if self.ai_extensions{
                            if chat.busy(){ui.label(RichText::new("当前 AI 会话使用发送时的 Codex 配置；配置变化会在下次发送生效。").color(MUTED));}
                            ui.add_enabled_ui(!chat.busy(),|ui|{if let Some(extensions)=self.extensions.as_mut(){extensions.show(ui);}});
                        }else{let _=chat.settings_ui(ui);}
                    }
                });
            });
        if done{self.close_settings(chat);}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn right_panel_tabs_and_full_width_drag(){
        let d=tempfile::tempdir().unwrap();
        let mut chat=ChatPanel::load(d.path().to_path_buf());
        let mut workspace=RightWorkspace::load(d.path());
        let ctx=Context::default();crate::configure(&ctx);
        let frame=|workspace:&mut RightWorkspace,chat:&mut ChatPanel,events:Vec<egui::Event>|{
            let input=egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1200.,720.))),events,..Default::default()};
            let _=ctx.run(input,|ctx|{
                workspace.show(ctx,chat);
                egui::CentralPanel::default().show(ctx,|_|{});
            });
        };
        frame(&mut workspace,&mut chat,vec![]);
        frame(&mut workspace,&mut chat,vec![]);
        let panel=egui::containers::panel::PanelState::load(&ctx,egui::Id::new("right-workspace")).expect("initial panel");
        assert!(panel.rect.width()<800.);
        let edge=egui::pos2(panel.rect.left(),280.);
        let press=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        frame(&mut workspace,&mut chat,vec![egui::Event::PointerMoved(edge),press(edge,true)]);
        let target=egui::pos2(8.,280.);
        frame(&mut workspace,&mut chat,vec![egui::Event::PointerMoved(target)]);
        frame(&mut workspace,&mut chat,vec![egui::Event::PointerMoved(target)]);
        frame(&mut workspace,&mut chat,vec![press(target,false)]);
        let panel=egui::containers::panel::PanelState::load(&ctx,egui::Id::new("right-workspace")).expect("expanded panel");
        assert!(panel.rect.width()>1100.,"drag must expand panel width: {:?}",panel.rect);
        assert!(workspace.is_expanded());
    }
    #[test]fn settings_are_main_content_with_chat_visible(){
        let d=tempfile::tempdir().unwrap();let mut chat=ChatPanel::load(d.path().to_path_buf());let mut workspace=RightWorkspace::load(d.path());
        let ctx=Context::default();crate::configure(&ctx);
        chat.visible=true;workspace.open_settings(&mut chat);
        let input=||egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1127.,650.))),..Default::default()};
        let _=ctx.run(input(),|ctx|{
            egui::SidePanel::left("settings-test-nav").exact_width(132.).show(ctx,|ui|{ui.label("Todo");});
            workspace.show(ctx,&mut chat);workspace.settings_page(ctx,&mut chat);
        });
        let out=ctx.run(input(),|ctx|{
            egui::SidePanel::left("settings-test-nav").exact_width(132.).show(ctx,|ui|{ui.label("Todo");});
            workspace.show(ctx,&mut chat);workspace.settings_page(ctx,&mut chat);
        });
        fn contains(s:&egui::Shape,t:&str)->bool{match s{egui::Shape::Text(v)=>v.galley.text()==t,egui::Shape::Vec(v)=>v.iter().any(|s|contains(s,t)),_=>false}}
        for label in ["设置","通用","AI","Bash","AI Chat"]{assert!(out.shapes.iter().any(|s|contains(&s.shape,label)),"missing {label}");}
        assert!(!out.shapes.iter().any(|s|contains(&s.shape,"Project")));
        assert!(ctx.memory(|m|m.area_rect(egui::Id::new("unified-settings"))).is_none());
        assert!(!workspace.is_expanded());assert!(workspace.settings_is_open());
        workspace.draft.as_mut().unwrap().bash_path="unapplied-bash-path".into();
        assert!(workspace.prepare_update_restart());
        let reopened=RightWorkspace::load(d.path());
        assert!(reopened.settings_is_open());assert_eq!(reopened.draft.unwrap().bash_path,"unapplied-bash-path");
        assert!(reopened.settings.bash_path.is_empty(),"draft must not change saved config");
    }
    #[test]fn general_settings_roundtrip_and_default(){
        let d=tempfile::tempdir().unwrap();let p=d.path().join("settings.json");
        assert!(GeneralSettings::load(&p).unwrap().bash_path.is_empty());
        let settings=GeneralSettings{bash_path:r"C:\Program Files\Git\bin\bash.exe".into()};
        settings.save(&p).unwrap();assert_eq!(GeneralSettings::load(&p).unwrap(),settings);
    }
}

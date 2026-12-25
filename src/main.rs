#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod model;
mod updater;
mod notes;
mod chat;
mod terminal;
mod workspace;
mod extensions;
mod project;
use project::ProjectPanel;
use workspace::RightWorkspace;
use chat::{ChatPanel,ToolOp};
use notes::NoteWorkspace;
use model::*;
use chrono::{Local, DateTime, Datelike, NaiveDate, Months};
use eframe::egui::{self, Align, Align2, Color32, ComboBox, Context, FontData, FontFamily, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, TextEdit, Vec2};
use std::{path::PathBuf,sync::Arc,time::{Duration,Instant}};
// Calm warm neutrals, restrained blue action color and soft database tags.
const BLUE:Color32=Color32::from_rgb(45,114,185);
const TEXT:Color32=Color32::from_rgb(55,53,47);
const MUTED:Color32=Color32::from_rgb(120,119,113);
const LINE:Color32=Color32::from_rgb(233,232,229);
const BG:Color32=Color32::from_rgb(247,247,245);
const SELECTED:Color32=Color32::from_rgb(234,233,230);
const HOVER:Color32=Color32::from_rgb(244,244,242);
const SELECT_ROW:Color32=Color32::from_rgb(240,245,250);
const RED:Color32=Color32::from_rgb(174,83,70);
fn color(status:Status)->(Color32,Color32){match status{
 Status::Todo=>(Color32::from_rgb(92,90,84),Color32::from_rgb(237,236,233)),
 Status::Doing=>(Color32::from_rgb(31,100,155),Color32::from_rgb(223,236,249)),
 Status::Blocked=>(Color32::from_rgb(158,75,66),Color32::from_rgb(252,236,233)),
 Status::Done=>(Color32::from_rgb(49,113,77),Color32::from_rgb(221,237,226))
}}
fn priority_color(p:Priority)->(Color32,Color32){match p{
 Priority::High=>(RED,Color32::from_rgb(251,228,228)),
 Priority::Medium=>(Color32::from_rgb(133,104,31),Color32::from_rgb(251,243,219)),
 Priority::Low=>(Color32::from_rgb(101,114,100),Color32::from_rgb(237,239,234))
}}
fn heading(size:f32)->FontId { FontId::new(size,FontFamily::Name("heading".into())) }
fn label(ui:&mut egui::Ui,s:&str){ui.label(RichText::new(s).size(12.).color(MUTED));}
fn action_button(label:&str)->egui::Button<'_>{egui::Button::new(RichText::new(label).color(Color32::WHITE).size(13.)).fill(BLUE).stroke(Stroke::NONE).corner_radius(5)}
fn quiet_button(label:&str)->egui::Button<'_>{egui::Button::new(RichText::new(label).color(MUTED).size(13.)).frame(false)}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum View{All,Today,Overdue,High}
impl View{
 fn label(self)->&'static str{match self{Self::All=>"全部任务",Self::Today=>"今天到期",Self::Overdue=>"已逾期",Self::High=>"高优先级"}}
 fn matches(self,t:&Task,now:DateTime<Local>)->bool{match self{Self::All=>true,Self::Today=>t.due_today(now),Self::Overdue=>t.overdue(now),Self::High=>t.status!=Status::Done&&t.priority==Priority::High}}
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Sort{Due,Priority,Newest}
impl Sort{fn label(self)->&'static str{match self{Self::Due=>"按截止时间",Self::Priority=>"按优先级",Self::Newest=>"按创建时间"}}}
const AUTO_SAVE_DELAY:Duration=Duration::from_millis(400);
#[derive(Clone)]
struct PendingSave { task:Task, due:String, at:Instant, failed:bool }
enum AutoSaveAction { Idle, Wait(Duration), Save }
#[derive(Clone)]
struct Draft { task:Task, original:Task, due:String, original_due:String, calendar_month:NaiveDate, pending:Option<PendingSave> }
impl Draft{
 fn new(task:Task)->Self{let due=task.due.clone().unwrap_or_default();let calendar_month=month_start(due_date(&due).unwrap_or_else(||Local::now().date_naive()));Self{original:task.clone(),task,due:due.clone(),original_due:due,calendar_month,pending:None}}
 fn dirty(&self)->bool{self.task!=self.original||self.due!=self.original_due}
 fn same_pending(&self)->bool{self.pending.as_ref().is_some_and(|p|p.task==self.task&&p.due==self.due)}
 fn save_failed(&self)->bool{self.dirty()&&self.same_pending()&&self.pending.as_ref().is_some_and(|p|p.failed)}
 fn mark_failed(&mut self){self.pending=Some(PendingSave{task:self.task.clone(),due:self.due.clone(),at:Instant::now(),failed:true});}
 fn observe(&mut self,now:Instant)->AutoSaveAction{
    if !self.dirty(){self.pending=None;return AutoSaveAction::Idle;}
    if !self.same_pending(){
        self.pending=Some(PendingSave{task:self.task.clone(),due:self.due.clone(),at:now+AUTO_SAVE_DELAY,failed:false});
    }
    let p=self.pending.as_ref().unwrap();
    if p.failed{return AutoSaveAction::Idle;} // Retain the draft; retry on correction or explicit retry.
    if now>=p.at{AutoSaveAction::Save}else{AutoSaveAction::Wait(p.at-now)}
 }
}
#[derive(serde::Serialize,serde::Deserialize)]
struct TaskDraftRecovery { task:Task, original:Task, due:String, original_due:String }
#[derive(serde::Serialize,serde::Deserialize)]
struct TodoRecovery { draft:Option<TaskDraftRecovery>, quick_add:String, quick_open:bool }
impl TodoRecovery{
 fn restore(self)->(Option<Draft>,String,bool){
    let draft=self.draft.map(|d|{
       let mut next=Draft::new(d.original);
       next.task=d.task;next.due=d.due;next.original_due=d.original_due;
       next.calendar_month=month_start(due_date(&next.due).unwrap_or_else(||Local::now().date_naive()));
       next
    });
    (draft,self.quick_add,self.quick_open)
 }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Module { Todo, Note, Project }
const NAV_WIDTH:f32=132.;
struct TodoApp {
 module:Module, notes:NoteWorkspace, project:ProjectPanel, chat:ChatPanel, right:RightWorkspace,
 db:Database, path:PathBuf, draft:Option<Draft>, view:View, status_filter:StatusFilter, priority_filter:Option<Priority>, sort:Sort, message:String, load_failed:bool, is_error:bool, confirm_delete:bool, preview:bool, quick_add:String, quick_open:bool, font_ok:bool, updates:updater::UpdateUi, task_recovery_written:bool
}
impl TodoApp {
 fn new(cc:&eframe::CreationContext<'_>)->Self{
    let font_ok=configure(&cc.egui_ctx);
    let mut updates=updater::UpdateUi::default();updates.init(&cc.egui_ctx);
    let path=data_path();let (db,message,load_failed)=match Database::load(&path){Ok(db)=>(db,"本地存储 · 已就绪".into(),false),Err(e)=>(Database::default(),e,true)};
    let notes=NoteWorkspace::load(path.with_file_name("notes.json"));
    let chat=ChatPanel::load(path.parent().unwrap_or(std::path::Path::new(".")).to_path_buf());
    let right=RightWorkspace::load(path.parent().unwrap_or(std::path::Path::new(".")));
    let project=ProjectPanel::load(path.parent().unwrap_or(std::path::Path::new(".")).to_path_buf());
    let (draft,quick_add,quick_open)=take_update_draft::<TodoRecovery>(&path.with_file_name("todo-update-draft.json")).map(TodoRecovery::restore).unwrap_or_default();
    let message=if draft.is_some()||!quick_add.is_empty(){"已恢复升级前的任务草稿".into()}else{message};
    let module=if draft.is_none()&&project.has_pending_recovery(){Module::Project}else{Module::Todo};
    Self{module,notes,project,chat,right,db,path,draft,view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,message,load_failed,is_error:load_failed,confirm_delete:false,preview:false,quick_add,quick_open,font_ok,updates,task_recovery_written:false}
 }
 fn error(&mut self,msg:impl Into<String>){self.message=msg.into();self.is_error=true}
 fn okay(&mut self,msg:impl Into<String>){self.message=msg.into();self.is_error=false}
 fn can_switch(&mut self)->bool{self.save_draft()}
 fn switch_module(&mut self,module:Module){
    if self.confirm_delete{return;}
    if module==self.module{if self.right.settings_is_open(){self.right.close_settings(&mut self.chat);}return;}
    let saved=match self.module{Module::Todo=>self.save_draft(),Module::Note=>self.notes.can_leave(),Module::Project=>self.project.can_leave()};
    if saved{self.module=module;if self.right.settings_is_open(){self.right.close_settings(&mut self.chat);}}
 }
 fn navigation(&mut self,ctx:&Context){
    let mut selected=None;
    egui::SidePanel::left("module-nav").exact_width(NAV_WIDTH).resizable(false).show_separator_line(true)
      .frame(Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(10,16))).show(ctx,|ui|{
        for (module,name) in [(Module::Todo,"Todo"),(Module::Note,"Note"),(Module::Project,"Project")]{
          let active=self.module==module&&!self.right.settings_is_open();
          let (r,response)=ui.allocate_exact_size(Vec2::new(ui.available_width(),38.),Sense::click());
          let p=ui.painter();if active||response.hovered(){p.rect_filled(r,5.,if active{Color32::from_rgb(229,239,249)}else{HOVER});}
          let fg=if active{BLUE}else{MUTED};let c=r.left_center()+Vec2::new(17.,0.);
          let stroke=Stroke::new(1.3_f32,fg);
          if module!=Module::Project{p.rect_stroke(Rect::from_center_size(c,Vec2::new(15.,16.)),2.,stroke,egui::StrokeKind::Inside);}
          match module{
             Module::Todo=>{p.line_segment([c+Vec2::new(-4.,0.),c+Vec2::new(-1.,3.)],stroke);p.line_segment([c+Vec2::new(-1.,3.),c+Vec2::new(4.,-3.)],stroke);},
             Module::Note=>{for y in [-4.,0.,4.]{p.line_segment([c+Vec2::new(-4.,y),c+Vec2::new(4.,y)],stroke);}},
             Module::Project=>{p.add(egui::Shape::closed_line([(-8.,-6.),(-2.,-6.),(0.,-3.),(8.,-3.),(8.,7.),(-8.,7.)].into_iter().map(|(x,y)|c+Vec2::new(x,y)).collect(),stroke));},
          }
          p.text(r.left_center()+Vec2::new(35.,0.),Align2::LEFT_CENTER,name,if active{heading(14.)}else{FontId::proportional(14.)},if active{BLUE}else{TEXT});
          if response.clicked(){selected=Some(module);}
        }
        ui.with_layout(Layout::bottom_up(Align::Min),|ui|{
           if chip(ui,"设置",ui.available_width(),self.right.settings_is_open(),34.).clicked(){self.right.open_settings(&mut self.chat);}
           if chip(ui,"AI Chat / Bash",ui.available_width(),self.chat.visible,34.).clicked(){self.chat.visible=!self.chat.visible;}
           if self.module!=Module::Todo||self.right.settings_is_open(){
               ui.horizontal(|ui|{
                   ui.label(RichText::new(format!("v{}",updater::VERSION)).size(11.).color(MUTED));
               });
               let label=if self.updates.error{"更新失败 · 重试"}else if self.updates.busy{"正在更新…"}else{"检查更新"};
               if ui.add_enabled(self.updates.can_check(),quiet_button(label)).on_hover_text(&self.updates.status).clicked(){self.updates.start(ctx);}
           }
        });
      });
    if let Some(module)=selected{self.switch_module(module);}
 }
 fn open(&mut self, id:u64){if self.draft.as_ref().is_some_and(|d|d.task.id==id){return}if self.can_switch(){self.draft=self.db.tasks.iter().find(|t|t.id==id).cloned().map(Draft::new);self.preview=false;self.confirm_delete=false}}
 fn new_task(&mut self){if !self.load_failed&&self.can_switch(){let t=Task::blank(); self.draft=Some(Draft::new(t));self.preview=false;self.confirm_delete=false}}
 fn commit(&mut self,db:Database)->bool{
    if self.load_failed {self.error("数据读取失败，为保护原文件暂时禁止写入。");return false}
    match db.save(&self.path){Ok(())=>{self.db=db;self.okay("本地存储 · 已保存");true},Err(e)=>{self.error(e);false}}
 }
 fn mark_save_failed(&mut self,msg:impl Into<String>){
    self.error(msg);if let Some(d)=self.draft.as_mut(){d.mark_failed()}
 }
 // Flush before navigating or exiting, or after the idle delay. Never discard invalid data.
 fn save_draft(&mut self)->bool{
    let reverted=self.draft.as_ref().is_some_and(|d|!d.dirty()&&d.pending.as_ref().is_some_and(|p|p.failed));
    if reverted{if let Some(d)=self.draft.as_mut(){d.pending=None;}self.okay("本地存储 · 已保存");}
    let Some(d)=self.draft.as_ref().filter(|d|d.dirty()).cloned() else{return true};
    let mut task=d.task.clone();
    match normalize_due(&d.due){Ok(due)=>task.due=due,Err(e)=>{self.mark_save_failed(e);return false}}
    let mut db=self.db.clone();
    let id=match db.upsert(task){Ok(id)=>id,Err(e)=>{self.mark_save_failed(e);return false}};
    if !self.commit(db){if let Some(d)=self.draft.as_mut(){d.mark_failed();}return false}
    // Keep the text and calendar position still being edited. Persist normalized values,
    // update ID/timestamps, and make the raw editor text the clean baseline so no repeat write.
    let mut saved=Draft::new(self.db.tasks.iter().find(|t|t.id==id).expect("saved task").clone());
    saved.task.title=d.task.title;saved.task.assignee=d.task.assignee;saved.original=saved.task.clone();
    saved.due=d.due;saved.original_due=saved.due.clone();saved.calendar_month=d.calendar_month;
    self.draft=Some(saved);self.okay("本地存储 · 已自动保存");true
 }
 /// Flush actual data; preserve invalid edits and unsent quick-add text as
 /// recovery drafts, instead of waiting for an editor to lose focus.
 fn prepare_update_restart(&mut self)->Result<(),String>{
    let saved=self.save_draft();
    let draft=if saved{None}else{self.draft.as_ref().map(|d|TaskDraftRecovery{task:d.task.clone(),original:d.original.clone(),due:d.due.clone(),original_due:d.original_due.clone()})};
    if draft.is_some()||!self.quick_add.is_empty(){
        save_update_draft(&self.path.with_file_name("todo-update-draft.json"),&TodoRecovery{draft,quick_add:self.quick_add.clone(),quick_open:self.quick_open}).map_err(|e|format!("任务草稿保存失败：{e}"))?;
        self.task_recovery_written=true;
    }
    if !self.notes.flush(){return Err("笔记保存失败，请检查本地存储后重试".into());}
    if !self.project.prepare_update_restart(){return Err("项目数据或草稿保存失败，请检查本地存储后重试".into());}
    if !self.right.prepare_update_restart(){return Err("通用设置草稿保存失败，请检查本地存储后重试".into());}
    if !self.chat.prepare_update_restart(){return Err("AI 会话或草稿保存失败，请检查本地存储后重试".into());}
    Ok(())
 }
 fn auto_save_at(&mut self,ctx:&Context,now:Instant){
    let reverted=self.draft.as_ref().is_some_and(|d|!d.dirty()&&d.pending.as_ref().is_some_and(|p|p.failed));
    let action=self.draft.as_mut().map_or(AutoSaveAction::Idle,|d|d.observe(now));
    if reverted{self.okay("本地存储 · 已保存");}
    match action{
        AutoSaveAction::Idle=>{},
        AutoSaveAction::Wait(delay)=>ctx.request_repaint_after(delay),
        AutoSaveAction::Save=>{self.save_draft();ctx.request_repaint();}
    }
 }
 fn toggle(&mut self,id:u64){
    if !self.can_switch(){return}
    let mut db=self.db.clone();
    if let Some(t)=db.tasks.iter_mut().find(|t|t.id==id){t.set_status(if t.status==Status::Done{Status::Todo}else{Status::Done});if self.commit(db)&&self.draft.as_ref().is_some_and(|d|d.task.id==id){self.draft=self.db.tasks.iter().find(|t|t.id==id).cloned().map(Draft::new)}}
 }
 fn delete(&mut self){let Some(id)=self.draft.as_ref().map(|d|d.task.id)else{return};if id==0{self.draft=None;return}let mut db=self.db.clone();db.tasks.retain(|t|t.id!=id);if self.commit(db){self.draft=None}self.confirm_delete=false}
 fn add_quick(&mut self){if self.quick_add.trim().is_empty(){return}if !self.can_switch(){return}let mut t=Task::blank();t.title=self.quick_add.clone();let mut db=self.db.clone();match db.upsert(t){Ok(id)=>{if self.commit(db){self.quick_add.clear();self.quick_open=false;self.open(id)}},Err(e)=>self.error(e)}}
 fn agent_tool(&mut self,op:ToolOp)->Result<serde_json::Value,String>{
    use serde_json::json;
    match op{
       ToolOp::ApproveMcp{..}=>Ok(json!({"approved":true})),
       ToolOp::ListNotes{query}=>self.notes.agent_list(&query),
       ToolOp::ReadNote{id}=>self.notes.agent_read(id),
       ToolOp::WriteNote{id,title,body}=>self.notes.agent_write(id,title,body),
       ToolOp::ListProjects{query}=>self.project.agent_list(&query),
       ToolOp::ReadProject{id}=>self.project.agent_read(id),
       ToolOp::WriteProject{id,parent,title,properties}=>self.project.agent_write(id,parent,title,properties),
       op=>{
          if self.load_failed||self.confirm_delete||!self.save_draft(){return Err("请先完成任务编辑，确保任务数据已保存".into());}
          match op{
             ToolOp::ListTasks{query}=>{
                let q=query.to_lowercase();
                let tasks:Vec<_>=self.db.tasks.iter().filter(|t|q.is_empty()||t.title.to_lowercase().contains(&q)||t.assignee.to_lowercase().contains(&q)||t.description.to_lowercase().contains(&q)).collect();
                let total=tasks.len();let items:Vec<_>=tasks.into_iter().take(150).map(|t|json!({"id":t.id,"title":t.title,"assignee":t.assignee,"status":t.status.label(),"priority":t.priority.label(),"due":t.due,"summary":t.description.chars().take(150).collect::<String>()})).collect();
                Ok(json!({"total":total,"tasks":items}))
             }
             ToolOp::ReadTask{id}=>{
                let t=self.db.tasks.iter().find(|t|t.id==id).ok_or("找不到任务")?;
                Ok(json!({"id":t.id,"title":t.title,"assignee":t.assignee,"description":t.description.chars().take(30000).collect::<String>(),"status":t.status.label(),"priority":t.priority.label(),"due":t.due}))
             }
             ToolOp::CreateTask{title,description,assignee,priority,due}=>{
                let mut task=Task::blank();task.title=title;task.description=description.unwrap_or_default();task.assignee=assignee.unwrap_or_default();
                if let Some(p)=priority{task.priority=parse_priority(&p)?;}if let Some(d)=due{task.due=normalize_due(&d)?;}
                self.agent_commit_task(task)
             }
             ToolOp::UpdateTask{id,title,description,assignee,status,priority,due}=>{
                let mut task=self.db.tasks.iter().find(|t|t.id==id).cloned().ok_or("找不到任务")?;
                if let Some(t)=title{task.title=t;}if let Some(d)=description{task.description=d;}if let Some(a)=assignee{task.assignee=a;}
                if let Some(s)=status{task.status=parse_status(&s)?;}if let Some(p)=priority{task.priority=parse_priority(&p)?;}if let Some(d)=due{task.due=normalize_due(&d)?;}
                self.agent_commit_task(task)
             }
             _=>Err("未知工具".into())
          }
       }
    }
 }
 fn agent_commit_task(&mut self,task:Task)->Result<serde_json::Value,String>{
    if task.description.len()>1024*1024{return Err("任务描述过长".into());}
    let mut db=self.db.clone();let id=db.upsert(task)?;
    if !self.commit(db){return Err(self.message.clone());}
    // Make a fresh draft if the agent changed the open task to prevent later stale autosave.
    if self.draft.as_ref().is_some_and(|d|d.task.id==id){self.draft=self.db.tasks.iter().find(|t|t.id==id).cloned().map(Draft::new);}
    let saved=self.db.tasks.iter().find(|t|t.id==id).ok_or("已保存的任务不存在")?;
    Ok(serde_json::json!({"id":id,"title":saved.title,"status":saved.status.label(),"saved":true}))
 }
 fn detail(&mut self,ctx:&Context)->Option<Rect>{
    if self.draft.is_none(){return None}
    let mut close=false;let mut retry=false;let mut discard=false;let mut delete=false;
    let (initial,min_width,max_width)=detail_widths(ctx.available_rect().width());
    let panel=egui::SidePanel::right("details").default_width(initial)
        .min_width(min_width).max_width(max_width).resizable(true).show_separator_line(true)
        .frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(20,14))).show(ctx,|ui|{
      ui.horizontal(|ui|{
        row_text(ui,"任务详情",110.,28.,FontId::proportional(13.),MUTED);
        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
          if ui.add(quiet_button("×").min_size(Vec2::new(26.,25.))).clicked(){close=true}
        });
      });
      ui.separator();ui.add_space(8.);
      let d=self.draft.as_mut().unwrap();
      let body_height=(ui.available_height()-62.).max(80.);
      egui::ScrollArea::vertical().id_salt("detail-body").auto_shrink([false,false]).max_height(body_height).show(ui,|ui|{
        ui.add_space(10.);
        ui.add(TextEdit::singleline(&mut d.task.title).desired_width(f32::INFINITY).font(heading(23.)).margin(egui::Margin::ZERO).frame(false).hint_text("未命名任务"));
        ui.add_space(10.);
        label(ui,"负责人");ui.add_space(3.);
        ui.add(TextEdit::singleline(&mut d.task.assignee).desired_width(f32::INFINITY).hint_text("填写负责人（可选）").margin(egui::Margin::symmetric(8,6)));
        ui.add_space(12.);
        label(ui,"状态");ui.add_space(3.);
        ui.horizontal(|ui|{
          ui.spacing_mut().item_spacing.x=6.;
          let available=(ui.available_width()-18.).max(150.);
          for (s,ratio) in Status::ALL.into_iter().zip([0.21,0.29,0.21,0.29]){
            let active=d.task.status==s;
            if chip(ui,s.label(),available*ratio,active,32.).clicked(){d.task.status=s}
          }
        });
        ui.add_space(12.);label(ui,"优先级");ui.add_space(3.);
        ui.horizontal(|ui|{
          for p in Priority::ALL{
            if chip(ui,p.label(),64.,d.task.priority==p,32.).clicked(){d.task.priority=p}
          }
        });
        ui.add_space(12.);label(ui,"截止时间");ui.add_space(3.);
        calendar_picker(ui,&mut d.due,&mut d.calendar_month);
        ui.add_space(12.);ui.separator();ui.add_space(4.);
        ui.horizontal(|ui|{
          row_text(ui,"描述",70.,28.,heading(15.),TEXT);
          ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
            if chip(ui,"预览",50.,self.preview,26.).clicked(){self.preview=true;}
            if chip(ui,"编辑",50.,!self.preview,26.).clicked(){self.preview=false;}
          });
        });
        Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1_f32,LINE)).corner_radius(6.).inner_margin(12).show(ui,|ui|{
          ui.set_min_width(ui.available_width());ui.set_min_height(160.);
          if self.preview{markdown(ui,&d.task.description);}
          else{ui.add(TextEdit::multiline(&mut d.task.description).frame(false).margin(egui::Margin::ZERO).desired_width(f32::INFINITY).desired_rows(8).hint_text("输入描述，支持 Markdown…"));}
        });
      });
      ui.separator();
      ui.horizontal(|ui|{
        if d.task.id!=0{delete=ui.add_enabled(!self.load_failed,quiet_button("删除任务").min_size(Vec2::new(70.,34.))).clicked();}
        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
          if d.save_failed(){
            retry=ui.add(quiet_button("重试").min_size(Vec2::new(44.,34.))).on_hover_text("重试自动保存").clicked();
            discard=ui.add(quiet_button("放弃").min_size(Vec2::new(44.,34.))).on_hover_text("仅放弃尚未写入的修改，已保存内容保留").clicked();
            ui.add(egui::Label::new(RichText::new("未保存").size(12.).color(RED))).on_hover_text(&self.message);
          }else{
            let text=if d.task.id==0&&d.task.title.trim().is_empty(){"填写名称后自动保存"}
              else if d.dirty(){"自动保存中…"}else{"已自动保存"};
            ui.add_sized([142.,34.],egui::Label::new(RichText::new(text).size(12.).color(MUTED)));
          }
        });
      });
    });
    if retry{self.save_draft();}
    if discard{self.draft=None;self.confirm_delete=false;self.okay("未保存的修改已放弃")}
    if close&&self.can_switch(){self.draft=None}
    if delete{self.confirm_delete=true}
    Some(panel.response.rect)
 }
 fn filter_sort(&mut self,ui:&mut egui::Ui){
    ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
      ui.spacing_mut().interact_size.y=32.;
          ComboBox::from_id_salt("sort").icon(chevron).width(103.).selected_text(self.sort.label()).show_ui(ui,|ui|{for s in [Sort::Due,Sort::Priority,Sort::Newest]{ui.selectable_value(&mut self.sort,s,s.label());}});
          // Preserve the existing priority and quick-view filters without a permanent sidebar.
          let extra=self.view!=View::All||self.priority_filter.is_some()||self.status_filter!=StatusFilter::default();
          ComboBox::from_id_salt("extra-filter").icon(chevron).width(78.).selected_text(if extra{"筛选 · 已启用"}else{"筛选"}).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show_ui(ui,|ui|{
            label(ui,"状态");let _=status_controls(ui,&mut self.status_filter);
            ui.separator();label(ui,"快捷筛选");
            for v in [View::All,View::Today,View::Overdue,View::High]{ui.selectable_value(&mut self.view,v,v.label());}
            ui.separator();label(ui,"优先级");
            ui.selectable_value(&mut self.priority_filter,None,"全部优先级");
            for p in Priority::ALL{ui.selectable_value(&mut self.priority_filter,Some(p),p.label());}
          });
    });
 }
 fn main_panel(&mut self,ctx:&Context,now:DateTime<Local>){
    egui::CentralPanel::default().frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(28,24))).show(ctx,|ui|{
      let mut rows:Vec<Task>=self.db.tasks.iter().filter(|t|self.view.matches(t,now)&&self.status_filter.matches(t.status)&&self.priority_filter.is_none_or(|p|t.priority==p)).cloned().collect();
      rows.sort_by(|a,b|{let done=(a.status==Status::Done).cmp(&(b.status==Status::Done));if done!=std::cmp::Ordering::Equal {return done}match self.sort{Sort::Due=>a.due.as_deref().unwrap_or("9999").cmp(b.due.as_deref().unwrap_or("9999")).then(a.priority.cmp(&b.priority)),Sort::Priority=>a.priority.cmp(&b.priority).then(a.due.as_deref().unwrap_or("9999").cmp(b.due.as_deref().unwrap_or("9999"))),Sort::Newest=>b.created_at.cmp(&a.created_at)}.then(a.id.cmp(&b.id))});
      let compact=ui.available_width()<485.;
      ui.horizontal(|ui|{
        row_text(ui,"任务列表",77.,32.,heading(18.),TEXT);
        row_text(ui,&format!("{} 项",rows.len()),52.,32.,FontId::proportional(12.),MUTED);
        if ui.add_enabled(!self.load_failed,action_button("＋ 新建任务").min_size(Vec2::new(108.,32.))).clicked(){self.new_task()}
        if !compact{self.filter_sort(ui);}
      });
      if compact{ui.horizontal(|ui|self.filter_sort(ui));}
      ui.separator();
      let w=ui.available_width();let widths=columns(w);
      let (r,_)=ui.allocate_exact_size(Vec2::new(w,31.),Sense::hover());let p=ui.painter();p.line_segment([r.left_bottom(),r.right_bottom()],Stroke::new(1_f32,LINE));
      for (offset,label) in [(32.,"任务名称"),(widths.0,"负责人"),(widths.1,"状态"),(widths.2,"优先级"),(widths.3,"截止时间")]{p.text(r.left_center()+Vec2::new(offset,0.),Align2::LEFT_CENTER,label,FontId::proportional(12.),MUTED);}
      let mut selected=None;let mut toggle=None;
      egui::ScrollArea::vertical().id_salt("tasks").auto_shrink([false,true]).max_height((ui.available_height()-62.).max(100.)).show(ui,|ui|{
        ui.spacing_mut().item_spacing.y=0.;
        if rows.is_empty(){ui.add_space(52.);ui.vertical_centered(|ui|{
          ui.label(RichText::new(if self.db.tasks.is_empty(){"还没有任务"}else{"没有符合条件的任务"}).font(heading(17.)).color(TEXT));
          ui.add_space(5.);if self.db.tasks.is_empty(){ui.label(RichText::new("创建一个任务，记录今天要做的事。").size(13.).color(MUTED));}
        });}
        for task in &rows{
          let width=ui.available_width();let cols=widths;let (r,response)=ui.allocate_exact_size(Vec2::new(width,52.),Sense::click());let active=self.draft.as_ref().is_some_and(|d|d.task.id==task.id);
          let p=ui.painter();if active||response.hovered(){p.rect_filled(r,5.,if active{SELECT_ROW}else{HOVER});}if active{p.rect_filled(Rect::from_min_size(r.min+Vec2::new(0.,6.),Vec2::new(3.,r.height()-12.)),1.,BLUE);}
          
          let cx=r.left_center()+Vec2::new(16.,0.);let checkbox=Rect::from_center_size(cx,Vec2::splat(14.));
          if task.status==Status::Done {p.rect_filled(checkbox,3.,color(Status::Done).0);p.line_segment([cx+Vec2::new(-3.,0.),cx+Vec2::new(-1.,3.)],Stroke::new(1.5_f32,Color32::WHITE));p.line_segment([cx+Vec2::new(-1.,3.),cx+Vec2::new(4.,-3.)],Stroke::new(1.5_f32,Color32::WHITE));}
          else{p.rect_stroke(checkbox,3.,Stroke::new(1.2_f32,Color32::from_rgb(176,175,170)),egui::StrokeKind::Inside);}
          let title_rect=Rect::from_min_max(r.min+Vec2::new(32.,0.),egui::pos2(r.left()+cols.0-8.,r.bottom()));
          let tp=p.with_clip_rect(title_rect);
          tp.text(title_rect.left_center(),Align2::LEFT_CENTER,&task.title,if active{heading(14.)}else{FontId::proportional(14.)},if task.status==Status::Done{MUTED}else{TEXT});
          let owner_rect=Rect::from_min_max(egui::pos2(r.left()+cols.0,r.top()),egui::pos2(r.left()+cols.1-8.,r.bottom()));
          p.with_clip_rect(owner_rect).text(owner_rect.left_center(),Align2::LEFT_CENTER,
            if task.assignee.is_empty(){"—"}else{&task.assignee},FontId::proportional(13.),if task.assignee.is_empty(){MUTED}else{TEXT});
          let (fg,bg)=color(task.status);let badge=Rect::from_min_size(egui::pos2(r.left()+cols.1,r.center().y-12.),Vec2::new((if task.status==Status::Doing||task.status==Status::Done{75_f32}else{58_f32}).min((cols.2-cols.1-4.).max(40.)),24.));p.rect_filled(badge,4.,bg);p.text(badge.center(),Align2::CENTER_CENTER,task.status.label(),FontId::proportional(12.),fg);
          let (fg,bg)=priority_color(task.priority);let tag=Rect::from_min_size(egui::pos2(r.left()+cols.2,r.center().y-12.),Vec2::new(38.,24.));p.rect_filled(tag,4.,bg);p.text(tag.center(),Align2::CENTER_CENTER,task.priority.label(),FontId::proportional(12.),fg);
          let date_rect=Rect::from_min_max(egui::pos2(r.left()+cols.3,r.top()),r.max);
          p.with_clip_rect(date_rect).text(date_rect.left_center(),Align2::LEFT_CENTER,display_due(task),FontId::proportional(12.),if task.overdue(now)||task.due_today(now){RED}else{MUTED});
          p.line_segment([r.left_bottom(),r.right_bottom()],Stroke::new(1_f32,LINE));
          if response.clicked(){if response.interact_pointer_pos().is_some_and(|pos|(pos-cx).length()<13.){toggle=Some(task.id)}else{selected=Some(task.id)}}
          response.on_hover_text(if task.assignee.is_empty(){task.title.clone()}else{format!("{}\n负责人：{}",task.title,task.assignee)});
        }
      });
      if let Some(id)=toggle{self.toggle(id)}else if let Some(id)=selected{self.open(id)}
      if !self.load_failed {
        if self.quick_open{let mut add=false;ui.horizontal(|ui|{let response=ui.add(TextEdit::singleline(&mut self.quick_add).hint_text("输入任务名称，按 Enter 添加").desired_width((ui.available_width()-104.).max(100.)));if response.lost_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter)){add=true}if ui.button("添加").clicked(){add=true}if ui.button("×").clicked(){self.quick_open=false;}});if add{self.add_quick()}}
        else{ui.horizontal(|ui|{if ui.add(egui::Button::new(RichText::new("＋ 新建任务").color(MUTED)).frame(false)).clicked(){self.quick_open=true}ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ui.label(RichText::new("Ctrl + N").size(11.).color(MUTED));});});}
      }
      ui.with_layout(Layout::bottom_up(Align::Min),|ui|{
        ui.horizontal(|ui|{
          ui.label(RichText::new(format!("显示 {} 项任务",rows.len())).size(12.).color(MUTED));
          let update_label=if self.updates.error{"更新失败 · 重试".into()}else if self.updates.busy{"更新中…".into()}else if !self.updates.can_check(){"正在重启升级".into()}else if self.updates.status=="已是最新版"{"检查更新".into()}else{self.updates.status.clone()};
          ui.label(RichText::new(format!("v{}",updater::VERSION)).size(11.).color(MUTED));
          if ui.add_enabled(self.updates.can_check(),quiet_button(&update_label)).on_hover_text(&self.updates.status).clicked(){self.updates.start(ctx);}

          ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
            ui.label(RichText::new(&self.message).size(12.).color(if self.is_error{RED}else{MUTED}));
            if !self.font_ok{ui.label(RichText::new("中文字体未找到").size(12.).color(RED));}
          });
        });
        ui.separator();
      });
    });
 }
}
fn parse_status(s:&str)->Result<Status,String>{match s.trim().to_lowercase().as_str(){"todo"|"待办"=>Ok(Status::Todo),"doing"|"in progress"|"进行中"=>Ok(Status::Doing),"blocked"|"阻塞"=>Ok(Status::Blocked),"done"|"已完成"=>Ok(Status::Done),_=>Err("状态必须为 Todo、Doing、Blocked 或 Done".into())}}
fn parse_priority(s:&str)->Result<Priority,String>{match s.trim().to_lowercase().as_str(){"high"|"高"=>Ok(Priority::High),"medium"|"中"=>Ok(Priority::Medium),"low"|"低"=>Ok(Priority::Low),_=>Err("优先级必须为 High、Medium 或 Low".into())}}
// A 60/40 initial split. Keep enough space for four status chips and
// for the table columns when dragging or resizing the outer window.
fn detail_widths(window:f32)->(f32,f32,f32){
    let min=340_f32.min(window*0.4);
    let max=(window-560.).max(min);
    ((window*0.4).clamp(min,max),min,max)
}
fn columns(w:f32)->(f32,f32,f32,f32){
    if w<450.{
       // Compact table when both the editor and the global AI panel are open.
       let due=w-(w*0.23).clamp(67.,95.);
       let priority=due-(w*0.13).clamp(39.,56.);
       let status=priority-(w*0.18).clamp(53.,80.);
       let owner=(status-(w*0.16).clamp(45.,70.)).max(66.);
       return (owner,status.max(owner+42.),priority.max(status+35.),due);
    }
    // Right-aligned minimum column widths keep the extra field readable even at the narrowest split.
    let due=w-(w*0.20).clamp(100.,160.);
    let priority=due-(w*0.09).clamp(58.,96.);
    let status=priority-(w*0.13).clamp(82.,120.);
    let owner=status-(w*0.18).clamp(80.,180.);
    (owner,status,priority,due)
}
// Compact status choices appear only when the Filters menu is opened.
fn status_controls(ui:&mut egui::Ui,filter:&mut StatusFilter)->Vec<Rect>{
    let mut controls=Vec::with_capacity(5);
    let all=chip(ui,"全部",132.,filter.all(),32.).on_hover_text("查看所有状态");
    controls.push(all.rect);
    if all.clicked(){filter.set_all(true);}
    for status in Status::ALL{
        let selected=filter.matches(status);
        let r=chip(ui,status.label(),132.,selected,32.);
        controls.push(r.rect);
        if r.clicked(){*filter.selected_mut(status)=!selected;}
    }
    controls
}
fn display_due(task:&Task)->String{
    if let Some(due)=&task.due {
        if let Some(date)=due_date(due){return format!("{} 月 {} 日{}",date.month(),date.day(),due.get(10..).unwrap_or(""))}
        return due.clone()
    }
    "无截止日期".into()
}
fn row_text(ui:&mut egui::Ui,text:&str,width:f32,height:f32,font:FontId,color:Color32){
    let (r,_)=ui.allocate_exact_size(Vec2::new(width,height),Sense::hover());
    ui.painter().text(r.left_center(),Align2::LEFT_CENTER,text,font,color);
}
// Centered text and color alone indicate selection; no decorative symbols.
fn chip(ui:&mut egui::Ui,label:&str,width:f32,selected:bool,height:f32)->egui::Response{
    let fg=if selected{Color32::from_rgb(45,99,152)}else{MUTED};
    let bg=if selected{Color32::from_rgb(233,241,250)}else{Color32::WHITE};
    let border=if selected{Color32::from_rgb(197,217,239)}else{LINE};
    let button=egui::Button::new(RichText::new(label).color(Color32::TRANSPARENT).size(12.5))
        .fill(bg).stroke(Stroke::new(1_f32,border)).corner_radius(6.);
    let response=ui.add_sized([width,height],button);
    let painter=ui.painter();
    painter.text(response.rect.center(),Align2::CENTER_CENTER,label,
        if selected{heading(13.)}else{FontId::proportional(13.)},fg);
    response
}
fn due_date(s:&str)->Option<NaiveDate>{s.get(..10).and_then(|d|NaiveDate::parse_from_str(d,"%Y-%m-%d").ok())}
fn month_start(d:NaiveDate)->NaiveDate{d.with_day(1).unwrap_or(d)}
fn choose_date(s:&mut String,date:NaiveDate){
    let time=s.get(10..).filter(|suffix|suffix.starts_with(' ')).unwrap_or("");
    *s=format!("{}{time}",date.format("%Y-%m-%d"));
}
fn days_of_month(month:NaiveDate)->u32{
    (28..=31).rev().find(|d|month.with_day(*d).is_some()).unwrap_or(28)
}
fn chevron(ui:&egui::Ui,rect:Rect,visuals:&egui::style::WidgetVisuals,is_open:bool,_:egui::AboveOrBelow){
    let c=rect.center();let dir=if is_open{-1.}else{1.};let stroke=Stroke::new(1.4_f32,visuals.fg_stroke.color);
    ui.painter().line_segment([c+Vec2::new(-4.,-2.*dir),c+Vec2::new(0.,2.*dir)],stroke);
    ui.painter().line_segment([c+Vec2::new(0.,2.*dir),c+Vec2::new(4.,-2.*dir)],stroke);
}
fn calendar_picker(ui:&mut egui::Ui,due:&mut String,month:&mut NaiveDate){
    let shown=if due.is_empty(){"选择截止时间".to_owned()}else{due.clone()};
    let response=ui.scope(|ui|{ui.spacing_mut().interact_size.y=36.;ComboBox::from_id_salt("due-calendar").icon(chevron).width(ui.available_width()).selected_text(RichText::new(&shown).color(Color32::TRANSPARENT))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show_ui(ui,|ui|{
      ui.set_min_width(245.);ui.spacing_mut().interact_size.y=27.;
      ui.horizontal(|ui|{
        if ui.button("‹").clicked(){if let Some(m)=month.checked_sub_months(Months::new(1)){*month=m;}}
        ui.label(RichText::new(month.format("%Y 年 %m 月").to_string()).strong());
        if ui.button("›").clicked(){if let Some(m)=month.checked_add_months(Months::new(1)){*month=m;}}
      });
      egui::Grid::new("month-grid").spacing(Vec2::new(3.,3.)).show(ui,|ui|{
        for week in ["一","二","三","四","五","六","日"] {ui.add_sized([31.,20.],egui::Label::new(RichText::new(week).size(11.).color(MUTED)));}
        ui.end_row();
        let offset=month.weekday().num_days_from_monday() as i32;
        let last=days_of_month(*month) as i32;
        for slot in 0..42 {
          let day=slot-offset+1;
          if day>0&&day<=last {
            let date=month.with_day(day as u32).unwrap();
            let selected=due_date(due)==Some(date);
            if chip(ui,&day.to_string(),31.,selected,28.).clicked(){choose_date(due,date);}
          }else{ui.allocate_space(Vec2::new(31.,28.));}
          if slot%7==6{ui.end_row();}
        }
      });
      ui.separator();
      ui.horizontal(|ui|{
        if ui.button("今天").clicked(){let today=Local::now().date_naive();*month=month_start(today);choose_date(due,today);}
        if ui.button("清除").clicked(){due.clear();}
        if ui.button("确定").clicked(){ui.close_menu();}
      });
      ui.label(RichText::new("可选日期，或手动填写日期及时间").size(11.).color(MUTED));
      let r=ui.add(TextEdit::singleline(due).hint_text("YYYY-MM-DD HH:MM").desired_width(220.));
      if r.changed(){if let Some(date)=due_date(due){*month=month_start(date);}}
    }).response}).inner;
    let c=response.rect.left_center()+Vec2::new(15.,0.);
    let p=ui.painter();let stroke=Stroke::new(1_f32,MUTED);
    p.rect_stroke(Rect::from_center_size(c,Vec2::new(13.,12.)),2.,stroke,egui::StrokeKind::Inside);
    p.line_segment([c+Vec2::new(-6.,-2.),c+Vec2::new(6.,-2.)],stroke);
    for x in [-3.,3.]{p.line_segment([c+Vec2::new(x,-8.),c+Vec2::new(x,-4.)],stroke);}
    let text_rect=Rect::from_min_max(response.rect.min+Vec2::new(31.,0.),response.rect.max-Vec2::new(30.,0.));
    p.with_clip_rect(text_rect).text(text_rect.left_center(),Align2::LEFT_CENTER,&shown,FontId::proportional(13.5),if due.is_empty(){MUTED}else{TEXT});
}
fn configure(ctx:&Context)->bool {
 let mut style=(*ctx.style()).clone();
 let mut v=egui::Visuals::light();
 v.override_text_color=None;
 v.window_fill=Color32::WHITE;v.panel_fill=Color32::WHITE;v.extreme_bg_color=Color32::WHITE;
 v.faint_bg_color=BG;v.code_bg_color=BG;
 v.selection.bg_fill=SELECT_ROW;v.selection.stroke=Stroke::new(1_f32,BLUE);
 v.window_stroke=Stroke::new(1_f32,LINE);
 for (w,fill,border,fg) in [
   (&mut v.widgets.noninteractive,Color32::WHITE,LINE,TEXT),
   (&mut v.widgets.inactive,Color32::WHITE,LINE,TEXT),
   (&mut v.widgets.hovered,HOVER,Color32::from_rgb(218,217,214),TEXT),
   (&mut v.widgets.active,SELECTED,Color32::from_rgb(205,204,200),TEXT),
   (&mut v.widgets.open,Color32::WHITE,Color32::from_rgb(218,217,214),TEXT)
 ]{
   w.bg_fill=fill;w.weak_bg_fill=fill;w.bg_stroke=Stroke::new(1_f32,border);w.fg_stroke=Stroke::new(1_f32,fg);w.corner_radius=egui::CornerRadius::same(5);w.expansion=0.;
 }
 style.visuals=v;
 style.spacing.item_spacing=Vec2::new(8.,6.);
 style.spacing.interact_size=Vec2::new(38.,28.);
 style.spacing.button_padding=Vec2::new(8.,4.);
 style.text_styles.insert(egui::TextStyle::Body,FontId::proportional(13.5));
 style.text_styles.insert(egui::TextStyle::Button,FontId::proportional(13.));
 style.text_styles.insert(egui::TextStyle::Small,FontId::proportional(11.));
 style.text_styles.insert(egui::TextStyle::Heading,heading(22.));
 ctx.set_theme(egui::Theme::Light);
 ctx.set_style_of(egui::Theme::Light,style.clone());
 ctx.set_style_of(egui::Theme::Dark,style);
 let windows=std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(||PathBuf::from("C:/Windows"));
 let candidates=[(windows.join("Fonts/msyh.ttc"),0),(windows.join("Fonts/simsun.ttc"),0),(PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),2)];
 let mut fonts=egui::FontDefinitions::default();
 let mut cjk_found=false;
 for (p,index) in candidates {
    if let Ok(bytes)=std::fs::read(p){let mut cjk=FontData::from_owned(bytes);cjk.index=index;fonts.font_data.insert("cjk".into(),Arc::new(cjk));for family in [FontFamily::Proportional,FontFamily::Monospace]{fonts.families.entry(family).or_default().push("cjk".into());}cjk_found=true;break}
 }
 if let Ok(bytes)=std::fs::read(windows.join("Fonts/segoeui.ttf")) {fonts.font_data.insert("segoe".into(),Arc::new(FontData::from_owned(bytes)));fonts.families.entry(FontFamily::Proportional).or_default().insert(0,"segoe".into());}
 let mut heading_names=fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
 for (name,path,index) in [
  ("heading-cjk",windows.join("Fonts/msyhbd.ttc"),0),
  ("heading-cjk-linux",PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc"),2),
  ("heading-latin",windows.join("Fonts/seguisb.ttf"),0),
 ]{
   if let Ok(bytes)=std::fs::read(path){let mut font=FontData::from_owned(bytes);font.index=index;fonts.font_data.insert(name.into(),Arc::new(font));heading_names.insert(0,name.into());}
 }
 fonts.families.insert(FontFamily::Name("heading".into()),heading_names);
 ctx.set_fonts(fonts);cjk_found
}
fn markdown(ui:&mut egui::Ui,s:&str){
 use pulldown_cmark::{Parser,Event,Tag,TagEnd,Options};
 let mut job=egui::text::LayoutJob::default();let mut strong=false;let mut italic=false;let mut heading=false;let mut code=false;
 let append=|job:&mut egui::text::LayoutJob,txt:&str,strong:bool,italic:bool,heading:bool,code:bool|{let mut fmt=egui::TextFormat{font_id:FontId::new(if heading{17.}else{14.},if code{FontFamily::Monospace}else{FontFamily::Proportional}),color:TEXT,italics:italic,line_height:Some(if heading{29.}else{24.}),..Default::default()};if strong||heading{fmt.font_id.family=FontFamily::Name("heading".into());fmt.color=TEXT;}if code{fmt.background=BG;}job.append(txt,0.,fmt);};
 let mut events=Parser::new_ext(s,Options::ENABLE_TASKLISTS).peekable();
 while let Some(event)=events.next(){match event{
 Event::Start(Tag::Strong)=>strong=true,Event::End(TagEnd::Strong)=>strong=false,
 Event::Start(Tag::Emphasis)=>italic=true,Event::End(TagEnd::Emphasis)=>italic=false,
 Event::Start(Tag::Heading{..})=>heading=true,Event::End(TagEnd::Heading(_))=>{heading=false;append(&mut job,"\n",false,false,false,false);},
 Event::Start(Tag::CodeBlock(_))=>code=true,Event::End(TagEnd::CodeBlock)=>{code=false;append(&mut job,"\n",false,false,false,false);},
 Event::Start(Tag::Item)=>{if !matches!(events.peek(),Some(Event::TaskListMarker(_))){append(&mut job,"•  ",false,false,false,false)}},
 Event::TaskListMarker(checked)=>append(&mut job,if checked{"☑  "}else{"☐  "},false,false,false,false),
 Event::Code(v)=>append(&mut job,&v,false,false,false,true),Event::Text(v)=>append(&mut job,&v,strong,italic,heading,code),
 Event::SoftBreak|Event::HardBreak|Event::End(TagEnd::Paragraph)|Event::End(TagEnd::Item)=>append(&mut job,"\n",false,false,false,false),_=>{}
 }}ui.label(job);
}
impl eframe::App for TodoApp{
 fn update(&mut self,ctx:&Context,_:&mut eframe::Frame){
   if self.updates.installing{
       ctx.send_viewport_cmd(egui::ViewportCommand::Close);
       return;
   }
   ctx.request_repaint_after(std::time::Duration::from_secs(30));
   let now=Local::now();
   if !self.right.settings_is_open()&&ctx.input(|i|i.key_pressed(egui::Key::N)&&i.modifiers.ctrl){match self.module{Module::Todo=>self.new_task(),Module::Note=>self.notes.new_note(),Module::Project=>self.project.new_project()}}
   if !self.right.settings_is_open()&&ctx.input(|i|i.key_pressed(egui::Key::S)&&i.modifiers.ctrl){match self.module{Module::Todo=>{self.save_draft();},Module::Note=>{self.notes.flush();},Module::Project=>{self.project.flush();}}}
   self.chat.poll();
   self.navigation(ctx);
   self.right.show(ctx,&mut self.chat);
   if let Some(id)=self.chat.take_open_task(){if self.db.tasks.iter().any(|t|t.id==id){self.switch_module(Module::Todo);if self.module==Module::Todo{self.open(id);}}}
   if self.right.settings_is_open(){self.right.settings_page(ctx,&mut self.chat);}
   else if self.right.is_expanded(){egui::CentralPanel::default().show(ctx,|_|{});}
   else {match self.module {
      Module::Todo=>{let _=self.detail(ctx);self.main_panel(ctx,now);},
      Module::Note=>self.notes.show(ctx),
      Module::Project=>{let excerpt=egui::CentralPanel::default().frame(Frame::new().fill(Color32::WHITE)).show(ctx,|ui|self.project.show(ui)).inner;if let Some(excerpt)=excerpt{self.right.open_ai(&mut self.chat);self.chat.add_project_context(excerpt);ctx.request_repaint();}},
   }}
   if let Some(excerpt)=self.notes.take_ai_excerpt(){self.right.open_ai(&mut self.chat);self.chat.add_note_context(excerpt);ctx.request_repaint();}
   if let Some(command)=self.notes.take_bash_command(){self.right.run_selection(command,&mut self.chat,ctx);}
   self.auto_save_at(ctx,Instant::now());
   self.notes.auto_save(ctx,Instant::now());
   self.project.auto_save(ctx,Instant::now());
   self.updates.receive(ctx);
   if self.updates.has_pending(){
       let prepared=self.prepare_update_restart();
       if prepared.is_ok(){self.right.stop_for_update();}
       if self.updates.install_pending(ctx,prepared){return;}
       if self.task_recovery_written{
           let _=std::fs::remove_file(self.path.with_file_name("todo-update-draft.json"));
           self.task_recovery_written=false;
       }
       self.right.cancel_update_restart();
       self.project.cancel_update_restart();
       self.chat.cancel_update_restart();
   }

   for request in self.chat.take_ready(){let result=self.agent_tool(request.op.clone());request.finish(result);}
   if ctx.input(|i|i.viewport().close_requested())&&!(self.can_switch()&&self.notes.flush()&&self.project.flush()&&self.chat.request_close()){
      ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
   }
   if self.confirm_delete {egui::Window::new("确认删除").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER,Vec2::ZERO).show(ctx,|ui|{ui.label("确定删除此任务？此操作不能撤销。");ui.horizontal(|ui|{if ui.button("取消").clicked(){self.confirm_delete=false}if ui.button(RichText::new("删除").color(RED)).clicked(){self.delete()}});});}
 }
}
fn show_startup_error(message:&str){
 #[cfg(windows)]{
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW,MB_OK,MB_ICONINFORMATION};
    let title:Vec<u16>="Rust Todo".encode_utf16().chain(Some(0)).collect();
    let body:Vec<u16>=message.encode_utf16().chain(Some(0)).collect();
    unsafe{MessageBoxW(std::ptr::null_mut(),body.as_ptr(),title.as_ptr(),MB_OK|MB_ICONINFORMATION);}
 }
 #[cfg(not(windows))] eprintln!("{message}");
}
fn window_options()->eframe::NativeOptions{
 let icon=eframe::icon_data::from_png_bytes(include_bytes!("../assets/todo.png")).expect("embedded Todo icon");
 eframe::NativeOptions{viewport:egui::ViewportBuilder::default().with_inner_size([1500.,860.]).with_min_inner_size([1127.,650.]).with_maximized(true).with_icon(icon),persist_window:false,..Default::default()}
}
fn main()->eframe::Result<()>{
 if updater::handle_command_line(){return Ok(())}
 let _instance_lock=match lock_instance(&data_path()){
    Ok(lock)=>lock,Err(error)=>{show_startup_error(&error);return Ok(())}
 };
 eframe::run_native("Rust Todo",window_options(),Box::new(|cc|Ok(Box::new(TodoApp::new(cc)))))
}

#[cfg(test)]
mod icon_tests {
 #[test] fn starts_maximized(){let opts=super::window_options();assert_eq!(opts.viewport.maximized,Some(true));assert!(!opts.persist_window);}
 #[test] fn embedded_icon_decodes(){let icon=eframe::icon_data::from_png_bytes(include_bytes!("../assets/todo.png")).unwrap();assert_eq!((icon.width,icon.height),(256,256));assert_eq!(icon.rgba.len(),256*256*4);assert_eq!(icon.rgba[3],0); }
}

#[cfg(test)]
mod visual_tests {
 use super::*;
 #[test]
 fn split_defaults_to_sixty_forty_and_drag_changes_width(){
   let ctx=Context::default();configure(&ctx);
   let mut db=Database::default();let mut task=Task::blank();task.title="拖拽测试".into();let _=db.upsert(task).unwrap();
   let mut app=TodoApp{module:Module::Todo,notes:NoteWorkspace::empty(PathBuf::from("unused-note-test.json")),project:ProjectPanel::empty(PathBuf::from("unused-project-test")),chat:ChatPanel::load(PathBuf::from("unused-ai-test")),right:Default::default(),draft:Some(Draft::new(db.tasks[0].clone())),db,path:PathBuf::from("unused-test.json"),view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,message:String::new(),load_failed:false,is_error:false,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok:true,updates:updater::UpdateUi::default(),task_recovery_written:false};
   let size=Vec2::new(1440.,900.);
   let mut frame=|events:Vec<egui::Event>|{
       let mut rect=None;
       let _=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),events,..Default::default()},|ctx|{
          rect=app.detail(ctx);app.main_panel(ctx,Local::now());
       });
       rect.expect("details panel")
   };
   frame(vec![]);let initial=frame(vec![]);
   assert!((initial.width()-size.x*0.4).abs()<=3.,"expected 40% right, got {:?}",initial);
   let mut drag=|start:egui::Pos2,end:egui::Pos2|{
       frame(vec![egui::Event::PointerMoved(start)]);
       frame(vec![egui::Event::PointerButton{pos:start,button:egui::PointerButton::Primary,pressed:true,modifiers:egui::Modifiers::NONE}]);
       frame(vec![egui::Event::PointerMoved(end)]);
       frame(vec![egui::Event::PointerButton{pos:end,button:egui::PointerButton::Primary,pressed:false,modifiers:egui::Modifiers::NONE}]);
       frame(vec![])
   };
   let start=egui::pos2(initial.left(),size.y*0.65);
   let wider=drag(start,start-Vec2::new(120.,0.));
   assert!(wider.width()>initial.width()+80.,"drag left should widen panel: {wider:?}");
   let start=egui::pos2(wider.left(),size.y*0.65);
   let narrower=drag(start,start+Vec2::new(200.,0.));
   assert!(narrower.width()<wider.width()-150.,"drag right should narrow panel: {narrower:?}");
   let start=egui::pos2(narrower.left(),size.y*0.65);
   let min=drag(start,egui::pos2(size.x-10.,start.y));
   assert!(min.width()>=339.,"minimum detail width violated");
   assert!(min.width()<=341.,"drag reaches min");
   let start=egui::pos2(min.left(),size.y*0.65);
   let max=drag(start,egui::pos2(10.,start.y));
   assert!(max.width()<=size.x-559.,"minimum main width violated");
   let (initial,min,max)=detail_widths(995.);
   assert!((initial-398.).abs()<1.&&min==340.&&max==435.);
 }
 #[test]
 fn global_chat_and_todo_render_at_minimum_window() {
    let ctx=Context::default();configure(&ctx);
    let mut db=Database::default();let mut task=Task::blank();task.title="任务示例".into();db.upsert(task).unwrap();
    let mut app=TodoApp{module:Module::Todo,notes:NoteWorkspace::empty(PathBuf::from("unused-note-test.json")),project:ProjectPanel::empty(PathBuf::from("unused-project-test")),chat:ChatPanel::load(PathBuf::from("unused-ai-test")),right:Default::default(),draft:Some(Draft::new(db.tasks[0].clone())),db,path:PathBuf::from("unused-test.json"),view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,message:String::new(),load_failed:false,is_error:false,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok:true,updates:updater::UpdateUi::default(),task_recovery_written:false};
    for size in [Vec2::new(1127.,650.),Vec2::new(1500.,860.)]{
       for module in [Module::Todo,Module::Note,Module::Project]{
         app.module=module;
         let output=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()},|ctx|{
            app.navigation(ctx);app.right.show(ctx,&mut app.chat);
            match module{Module::Todo=>{app.detail(ctx);app.main_panel(ctx,Local::now());},Module::Note=>app.notes.show(ctx),Module::Project=>{egui::CentralPanel::default().show(ctx,|ui|app.project.show(ui));}}
         });
         fn found(s:&egui::Shape,t:&str)->bool{match s{egui::Shape::Text(v)=>v.galley.text()==t,egui::Shape::Vec(v)=>v.iter().any(|s|found(s,t)),_=>false}}
         assert!(output.shapes.iter().any(|s|found(&s.shape,"AI Chat")));
         assert!(output.shapes.iter().any(|s|found(&s.shape,match module{Module::Todo=>"任务列表",Module::Note=>"全部笔记",Module::Project=>"项目"})));
         assert!(!ctx.tessellate(output.shapes,output.pixels_per_point).is_empty());
       }
    }
 }
 #[test]
 fn notion_style_layout_at_minimum_and_regular_width() {
   let ctx=Context::default();
   configure(&ctx);
   let mut db=Database::default();
   for status in Status::ALL { let mut t=Task::blank();t.title=format!("{}任务示例",status.label());t.assignee="张三".into();t.description="**描述**".into();t.status=status;db.upsert(t).unwrap(); }
   let draft=Some(Draft::new(db.tasks[2].clone()));
   let mut app=TodoApp{module:Module::Todo,notes:NoteWorkspace::empty(PathBuf::from("unused-note-test.json")),project:ProjectPanel::empty(PathBuf::from("unused-project-test")),chat:ChatPanel::load(PathBuf::from("unused-ai-test")),right:Default::default(),db,path:PathBuf::from("unused-test.json"),draft,view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,message:String::new(),load_failed:false,is_error:false,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok:true,updates:updater::UpdateUi::default(),task_recovery_written:false};
   for (size,dpi) in [(Vec2::new(1127.,650.),1.0),(Vec2::new(1360.,860.),1.25),(Vec2::new(1360.,800.),1.5),(Vec2::new(1360.,860.),2.0)] {
     let mut raw=egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()};
     raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point=Some(dpi);
     raw.system_theme=Some(egui::Theme::Dark);
     let output=ctx.run(raw,|ctx|{assert!(!ctx.style().visuals.dark_mode);assert_eq!(ctx.style().visuals.widgets.inactive.bg_stroke.color,LINE);app.navigation(ctx);let _=app.detail(ctx);app.main_panel(ctx,Local::now());});
     assert!(!output.shapes.is_empty());
     fn visible_text(shape:&egui::Shape,clip:Rect,needle:&str)->bool{
       match shape{
         egui::Shape::Text(t)=>t.galley.text()==needle && clip.contains(t.pos+Vec2::new(2.,2.)),
         egui::Shape::Vec(shapes)=>shapes.iter().any(|s|visible_text(s,clip,needle)),
         _=>false,
       }
     }
     assert!(output.shapes.iter().any(|s|visible_text(&s.shape,s.clip_rect,"任务列表")),"task list header must be visible at {size:?}");
     assert!(!output.shapes.iter().any(|s|visible_text(&s.shape,s.clip_rect,"我的任务")),"redundant top title must be removed");
     fn top_button(s:&egui::Shape)->bool{match s{
       egui::Shape::Text(t)=>t.galley.text()=="＋ 新建任务"&&t.pos.y<85.,
       egui::Shape::Vec(v)=>v.iter().any(top_button),_=>false
     }}
     assert!(output.shapes.iter().any(|s|top_button(&s.shape)),"new task button should be in the list header");

     assert!(output.shapes.iter().any(|s|visible_text(&s.shape,s.clip_rect,"待办任务示例")),"task rows must remain visible at {size:?}");
     assert!(output.shapes.iter().any(|s|visible_text(&s.shape,s.clip_rect,"负责人")),"assignee column must be visible at {size:?}");
     let primitives=ctx.tessellate(output.shapes,output.pixels_per_point);
     assert!(!primitives.is_empty());
     assert_eq!(app.db.tasks.len(),4);
   }
 }
}

#[cfg(test)]
mod screenshot_test {
 use super::*;
 #[test]
 fn optional_ui_snapshot() {
   let Some(dir)=std::env::var_os("TODO_UI_SNAPSHOT").map(PathBuf::from) else {return};
   std::fs::create_dir_all(&dir).unwrap();
   let ctx=Context::default();configure(&ctx);
   let mut db=Database::default();
   for (title,status,priority,due) in [
       ("完善通知服务接口",Status::Doing,Priority::High,None),
       ("整理测试用例文档",Status::Todo,Priority::Medium,Some("2026-12-25")),
       ("确认接口鉴权方案",Status::Blocked,Priority::High,Some("2026-12-26")),
       ("更新 Android 客户端",Status::Doing,Priority::Medium,Some("2026-12-27")),
       ("优化数据库查询",Status::Todo,Priority::Low,Some("2026-12-29")),
       ("编写部署说明",Status::Todo,Priority::Low,None),
       ("提交代码审查",Status::Done,Priority::Medium,Some("2026-12-23")),
       ("确认版本发布",Status::Done,Priority::Low,Some("2026-12-22")),
   ] {let mut t=Task::blank();t.title=title.into();t.assignee=if priority==Priority::High{"张三"}else{"李四"}.into();t.status=status;t.priority=priority;t.due=due.map(str::to_owned);t.description="## 开发事项\n- [x] 定义消息读取接口\n- [ ] 完善认证及异常处理\n- [ ] 编写接口测试\n\n交付前验证接口和手机通知。".into();db.upsert(t).unwrap();}
   let mut app=TodoApp{module:Module::Todo,notes:NoteWorkspace::empty(PathBuf::from("unused-note-test.json")),project:ProjectPanel::empty(PathBuf::from("unused-project-test")),chat:ChatPanel::load(PathBuf::from("unused-ai-test")),right:Default::default(),draft:Some(Draft::new(db.tasks[0].clone())),db,path:PathBuf::from("unused-test.json"),view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,message:"本地存储 · 已保存".into(),load_failed:false,is_error:false,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok:true,updates:updater::UpdateUi::default(),task_recovery_written:false};
   app.draft.as_mut().unwrap().task.description.clear();
   app.draft.as_mut().unwrap().original.description.clear();
   let size=Vec2::new(1360.,860.);let mut updates=vec![];let mut final_meshes=vec![];
   for i in 0..3{
     let mut raw=egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()};
     raw.system_theme=Some(egui::Theme::Dark);
     raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point=Some(1.5);
     let output=ctx.run(raw,|ctx|{
        app.navigation(ctx);let _=app.detail(ctx);app.main_panel(ctx,Local::now());
     });
     for (n,(id,delta)) in output.textures_delta.set.into_iter().enumerate(){
       let size=delta.image.size();let pixels:Vec<u8>=match delta.image {
        egui::ImageData::Color(im)=>im.pixels.iter().flat_map(|p|p.to_array()).collect(),
        egui::ImageData::Font(im)=>im.srgba_pixels(None).flat_map(|p|p.to_array()).collect()
       };
       let file=format!("texture-{i}-{n}.rgba");std::fs::write(dir.join(&file),pixels).unwrap();
       updates.push(serde_json::json!({"id":format!("{id:?}"),"pos":delta.pos,"size":size,"file":file}));
     }
     final_meshes=ctx.tessellate(output.shapes,output.pixels_per_point).into_iter().filter_map(|p|{
       if let egui::epaint::Primitive::Mesh(m)=p.primitive {
        let vertices:Vec<_>=m.vertices.iter().map(|v|serde_json::json!([v.pos.x,v.pos.y,v.uv.x,v.uv.y,v.color.to_array()])).collect();
        Some(serde_json::json!({"clip":[p.clip_rect.min.x,p.clip_rect.min.y,p.clip_rect.max.x,p.clip_rect.max.y],"id":format!("{:?}",m.texture_id),"vertices":vertices,"indices":m.indices}))
       }else{None}
     }).collect();
   }
   std::fs::write(dir.join("scene.json"),serde_json::to_vec(&serde_json::json!({"updates":updates,"meshes":final_meshes,"width":1360,"height":860})).unwrap()).unwrap();
 }
}

#[cfg(test)]
mod picker_tests {
 use super::*;
 #[test] fn status_buttons_use_color_only(){
   let ctx=Context::default();configure(&ctx);
   let mut f=StatusFilter::default();
   let out=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(300.,280.))),..Default::default()},|ctx|{
     egui::CentralPanel::default().show(ctx,|ui|{ui.vertical(|ui|{status_controls(ui,&mut f);});});
   });
   fn decorative(s:&egui::Shape)->bool{match s{
       egui::Shape::Circle(_)|egui::Shape::LineSegment{..}=>true,
       egui::Shape::Vec(v)=>v.iter().any(decorative),_=>false
   }}
   assert!(out.shapes.iter().all(|s|!decorative(&s.shape)),"status choices must not draw decorative marks");
   assert!(f.matches(Status::Todo)&&f.matches(Status::Doing)&&f.matches(Status::Blocked)&&!f.matches(Status::Done));
 }

 #[test] fn click_status_controls(){
   let ctx=Context::default();configure(&ctx);
   let mut filter=StatusFilter::default();
   let mut controls=Vec::new();
   let frame=|events:Vec<egui::Event>,filter:&mut StatusFilter,controls:&mut Vec<Rect>|{
     let _=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(300.,280.))),events,..Default::default()},|ctx|{
       egui::CentralPanel::default().show(ctx,|ui|{ui.vertical(|ui|{*controls=status_controls(ui,filter);});});
     });
   };
   frame(vec![],&mut filter,&mut controls);
   frame(vec![],&mut filter,&mut controls);
   assert!(!filter.matches(Status::Done));
   assert!(controls.iter().all(|r|(r.center().x-controls[0].center().x).abs()<0.1 && (r.height()-32.).abs()<0.1),"status filters must be vertically aligned and equally tall");
   let click=|index:usize,filter:&mut StatusFilter,controls:&mut Vec<Rect>|{
     let pos=controls[index].center();
     for pressed in [true,false]{
       frame(vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}],filter,controls);
     }
   };
   click(2,&mut filter,&mut controls);
   assert!(!filter.matches(Status::Doing));
   assert!(filter.matches(Status::Todo)&&filter.matches(Status::Blocked));
   click(0,&mut filter,&mut controls);
   assert!(filter.all());
   click(4,&mut filter,&mut controls);
   assert!(!filter.matches(Status::Done));
 }
 #[test] fn calendar_leap_year_and_preserved_time(){
   let feb=NaiveDate::from_ymd_opt(2028,2,1).unwrap();
   assert_eq!(days_of_month(feb),29);
   assert_eq!(days_of_month(NaiveDate::from_ymd_opt(2027,2,1).unwrap()),28);
   assert_eq!(month_start(feb.with_day(29).unwrap()),feb);
   let mut due="2026-12-24 18:15".to_owned();
   choose_date(&mut due,feb.with_day(29).unwrap());
   assert_eq!(due,"2028-02-29 18:15");
   due.clear();choose_date(&mut due,feb);
   assert_eq!(due,"2028-02-01");
 }
}

#[cfg(test)]
mod autosave_tests {
 use super::*;

 fn app(path:PathBuf,db:Database)->TodoApp{
   TodoApp{module:Module::Todo,notes:NoteWorkspace::empty(PathBuf::from("unused-note-test.json")),project:ProjectPanel::empty(PathBuf::from("unused-project-test")),chat:ChatPanel::load(PathBuf::from("unused-ai-test")),right:Default::default(),db,path,draft:None,view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,message:String::new(),load_failed:false,is_error:false,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok:true,updates:updater::UpdateUi::default(),task_recovery_written:false}
 }
 #[test]
 fn upgrade_preparation_recovers_invalid_task_and_unsent_quick_add_without_waiting(){
    let dir=tempfile::tempdir().unwrap();let path=dir.path().join("tasks.json");
    let mut db=Database::default();let mut task=Task::blank();task.title="原任务".into();let id=db.upsert(task).unwrap();db.save(&path).unwrap();
    let mut app=app(path.clone(),db);
    app.notes=NoteWorkspace::load(dir.path().join("notes.json"));
    app.project=ProjectPanel::load(dir.path().to_path_buf());
    app.chat=ChatPanel::load(dir.path().to_path_buf());
    app.right=RightWorkspace::load(dir.path());
    app.open(id);let draft=app.draft.as_mut().unwrap();draft.task.description="尚未提交的编辑".into();draft.due="2026-".into();
    app.quick_add="另一个草稿".into();app.quick_open=true;app.confirm_delete=true;
    app.right.open_settings(&mut app.chat);
    assert!(app.prepare_update_restart().is_ok(),"uncommitted edits and open settings do not delay restart");
    let db=Database::load(&path).unwrap();assert_eq!(db.tasks.len(),1);assert!(db.tasks[0].description.is_empty());
    let recovery=take_update_draft::<TodoRecovery>(&path.with_file_name("todo-update-draft.json")).unwrap();
    let (draft,quick,opened)=recovery.restore();let draft=draft.unwrap();
    assert_eq!(draft.task.id,id);assert_eq!(draft.task.description,"尚未提交的编辑");assert_eq!(draft.due,"2026-");assert!(draft.dirty());assert_eq!(quick,"另一个草稿");assert!(opened);
 }
 #[test]
 fn ai_tool_writes_use_current_db_and_preserve_user_edits() {
    let d=tempfile::tempdir().unwrap();let path=d.path().join("tasks.json");let mut app=app(path.clone(),Database::default());
    app.notes=NoteWorkspace::empty(d.path().join("notes.json"));
    let res=app.agent_tool(ToolOp::CreateTask{title:"AI任务".into(),description:None,assignee:Some("张三".into()),priority:Some("High".into()),due:None}).unwrap();
    let id=res["id"].as_u64().unwrap();app.open(id);app.draft.as_mut().unwrap().task.description="手动修改".into();
    app.agent_tool(ToolOp::UpdateTask{id,title:None,description:None,assignee:None,status:Some("Blocked".into()),priority:None,due:None}).unwrap();
    assert_eq!(app.draft.as_ref().unwrap().task.status,Status::Blocked);
    let db=Database::load(&path).unwrap();assert_eq!(db.tasks[0].description,"手动修改");assert_eq!(db.tasks[0].assignee,"张三");
    assert!(app.agent_tool(ToolOp::UpdateTask{id,title:None,description:None,assignee:None,status:Some("invalid".into()),priority:None,due:None}).is_err());
    let note=app.agent_tool(ToolOp::WriteNote{id:None,title:None,body:Some("会议记录".into())}).unwrap();
    let id=note["id"].as_u64().unwrap();assert_eq!(app.agent_tool(ToolOp::ReadNote{id}).unwrap()["body"],"会议记录");
    assert_eq!(Database::load(&path).unwrap().tasks.len(),1);
 }
 #[test]
 fn project_agent_bridge_persists_project_nodes_and_preserves_other_data(){
    let d=tempfile::tempdir().unwrap();let mut app=app(d.path().join("tasks.json"),Database::default());
    app.project=ProjectPanel::load(d.path().to_path_buf());
    let created=app.agent_tool(ToolOp::WriteProject{id:None,parent:None,title:Some("消息平台".into()),properties:Some([("部署目录".into(),"/opt/test".into())].into())}).unwrap();
    let id=created["id"].as_u64().expect("created project ID");
    let child=app.agent_tool(ToolOp::WriteProject{id:None,parent:Some(id),title:Some("测试环境".into()),properties:Some([("数据库".into(),"sandbox".into())].into())}).unwrap()["id"].as_u64().unwrap();
    let read=app.agent_tool(ToolOp::ReadProject{id:child}).unwrap().to_string();
    assert!(read.contains("测试环境")&&read.contains("sandbox")&&read.contains("/opt/test"));
    assert!(app.agent_tool(ToolOp::ListProjects{query:"消息平台".into()}).unwrap().to_string().contains("消息平台"));
    assert!(app.project.flush());let mut reopened=ProjectPanel::load(d.path().to_path_buf());
    let result=reopened.agent_read(child).unwrap().to_string();assert!(result.contains("sandbox"));
    assert!(!d.path().join("tasks.json").exists());
 }
 #[test]
 fn debounce_creates_task_and_saves_all_fields_without_button(){
   let dir=tempfile::tempdir().unwrap();let path=dir.path().join("tasks.json");
   let mut a=app(path.clone(),Database::default());let ctx=Context::default();a.new_task();
   let now=Instant::now();a.auto_save_at(&ctx,now);assert!(!path.exists());
   {let d=a.draft.as_mut().unwrap();d.task.title="  测试任务 ".into();d.task.assignee="  张三 ".into();d.task.description="**测试**".into();d.task.status=Status::Doing;d.task.priority=Priority::High;d.due="2026-12-24 9:30".into();}
   a.auto_save_at(&ctx,now);a.auto_save_at(&ctx,now+Duration::from_millis(399));assert!(!path.exists());
   a.auto_save_at(&ctx,now+AUTO_SAVE_DELAY);
   let db=Database::load(&path).unwrap();assert_eq!(db.tasks.len(),1);
   let t=&db.tasks[0];assert_eq!(t.title,"测试任务");assert_eq!(t.assignee,"张三");assert_eq!(t.description,"**测试**");assert_eq!(t.status,Status::Doing);assert_eq!(t.priority,Priority::High);assert_eq!(t.due.as_deref(),Some("2026-12-24 09:30"));
   let id=t.id;assert!(!a.draft.as_ref().unwrap().dirty());assert_eq!(a.draft.as_ref().unwrap().task.title,"  测试任务 ");assert_eq!(a.draft.as_ref().unwrap().task.assignee,"  张三 ");assert_eq!(a.draft.as_ref().unwrap().due,"2026-12-24 9:30");
   a.auto_save_at(&ctx,now+Duration::from_secs(5));assert_eq!(Database::load(&path).unwrap().tasks[0].updated_at,t.updated_at);
   {let d=a.draft.as_mut().unwrap();d.task.status=Status::Done;d.due.clear();d.task.description.push_str(" 已完成");}
   let n=now+Duration::from_secs(6);a.auto_save_at(&ctx,n);a.auto_save_at(&ctx,n+AUTO_SAVE_DELAY);
   let db=Database::load(&path).unwrap();assert_eq!(db.tasks.len(),1);assert_eq!(db.tasks[0].id,id);assert_eq!(db.tasks[0].status,Status::Done);assert!(db.tasks[0].completed_at.is_some());assert!(db.tasks[0].due.is_none());
 }
 #[test]
 fn switching_flushes_and_invalid_edits_are_not_discarded(){
   let dir=tempfile::tempdir().unwrap();let path=dir.path().join("tasks.json");let mut db=Database::default();
   let mut a=Task::blank();a.title="A".into();let first=db.upsert(a).unwrap();let mut b=Task::blank();b.title="B".into();let second=db.upsert(b).unwrap();db.save(&path).unwrap();
   let mut app=app(path.clone(),db);app.open(first);app.draft.as_mut().unwrap().task.description="新描述".into();
   app.open(second);assert_eq!(app.draft.as_ref().unwrap().task.id,second);assert_eq!(Database::load(&path).unwrap().tasks[0].description,"新描述");
   app.draft.as_mut().unwrap().due="bad-date".into();app.open(first);
   assert_eq!(app.draft.as_ref().unwrap().task.id,second);assert!(app.draft.as_ref().unwrap().save_failed());assert!(Database::load(&path).unwrap().tasks[1].due.is_none());
   app.draft.as_mut().unwrap().due="2026-12-25".into();app.open(first);
   assert_eq!(app.draft.as_ref().unwrap().task.id,first);assert_eq!(Database::load(&path).unwrap().tasks[1].due.as_deref(),Some("2026-12-25"));
 }
 #[test]
 fn failed_write_retains_draft_and_retry_saves(){
   let dir=tempfile::tempdir().unwrap();let bad_parent=dir.path().join("not-a-directory");std::fs::write(&bad_parent,"keep").unwrap();
   let mut a=app(bad_parent.join("tasks.json"),Database::default());a.new_task();a.draft.as_mut().unwrap().task.title="不能丢失".into();
   assert!(!a.can_switch());assert!(a.draft.as_ref().unwrap().dirty());assert!(a.draft.as_ref().unwrap().save_failed());assert_eq!(std::fs::read_to_string(&bad_parent).unwrap(),"keep");
   a.path=dir.path().join("valid.json");assert!(a.save_draft());assert!(!a.draft.as_ref().unwrap().dirty());assert_eq!(Database::load(&a.path).unwrap().tasks[0].title,"不能丢失");
 }
}

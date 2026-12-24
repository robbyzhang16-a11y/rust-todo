#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod model;
use model::*;
use chrono::{Local, DateTime};
use eframe::egui::{self, Align, Align2, Color32, ComboBox, Context, FontData, FontFamily, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, TextEdit, Vec2};
use std::{path::PathBuf,sync::Arc};
// Calm warm neutrals, restrained blue action color and soft database tags.
const BLUE:Color32=Color32::from_rgb(35,131,226);
const TEXT:Color32=Color32::from_rgb(55,53,47);
const MUTED:Color32=Color32::from_rgb(120,119,113);
const LINE:Color32=Color32::from_rgb(233,232,229);
const BG:Color32=Color32::from_rgb(247,247,245);
const SELECTED:Color32=Color32::from_rgb(234,233,230);
const HOVER:Color32=Color32::from_rgb(244,244,242);
const SELECT_ROW:Color32=Color32::from_rgb(238,245,250);
const RED:Color32=Color32::from_rgb(180,55,49);
fn color(status:Status)->(Color32,Color32){match status{
 Status::Todo=>(Color32::from_rgb(92,90,84),Color32::from_rgb(237,236,233)),
 Status::Doing=>(Color32::from_rgb(31,100,155),Color32::from_rgb(223,236,249)),
 Status::Blocked=>(Color32::from_rgb(157,88,31),Color32::from_rgb(250,232,214)),
 Status::Done=>(Color32::from_rgb(49,113,77),Color32::from_rgb(221,237,226))
}}
fn priority_color(p:Priority)->(Color32,Color32){match p{
 Priority::High=>(RED,Color32::from_rgb(251,228,228)),
 Priority::Medium=>(Color32::from_rgb(133,104,31),Color32::from_rgb(251,243,219)),
 Priority::Low=>(Color32::from_rgb(92,90,84),Color32::from_rgb(237,236,233))
}}
fn pcolor(p:Priority)->Color32{priority_color(p).0}
fn heading(size:f32)->FontId { FontId::new(size,FontFamily::Name("heading".into())) }
fn label(ui:&mut egui::Ui,s:&str){ui.label(RichText::new(s).size(12.).color(MUTED));}
fn action_button(label:&str)->egui::Button<'_>{egui::Button::new(RichText::new(label).color(Color32::WHITE).size(13.)).fill(BLUE).stroke(Stroke::NONE).corner_radius(5)}
fn quiet_button(label:&str)->egui::Button<'_>{egui::Button::new(RichText::new(label).color(MUTED).size(13.)).frame(false)}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum View{All,State(Status),Today,Overdue,High}
impl View{
 fn label(self)->&'static str{match self{Self::All=>"全部任务",Self::State(s)=>s.label(),Self::Today=>"今天到期",Self::Overdue=>"已逾期",Self::High=>"高优先级"}}
 fn matches(self,t:&Task,now:DateTime<Local>)->bool{match self{Self::All=>true,Self::State(s)=>t.status==s,Self::Today=>t.due_today(now),Self::Overdue=>t.overdue(now),Self::High=>t.status!=Status::Done&&t.priority==Priority::High}}
 fn accent(self)->Color32{match self{Self::State(s)=>color(s).0,Self::Overdue|Self::High=>RED,_=>BLUE}}
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Sort{Due,Priority,Newest}
impl Sort{fn label(self)->&'static str{match self{Self::Due=>"按截止时间",Self::Priority=>"按优先级",Self::Newest=>"按创建时间"}}}
#[derive(Clone)]
struct Draft { task:Task, original:Task, due:String, original_due:String }
impl Draft{
 fn new(task:Task)->Self{let due=task.due.clone().unwrap_or_default();Self{original:task.clone(),task,due:due.clone(),original_due:due}}
 fn dirty(&self)->bool{self.task!=self.original||self.due!=self.original_due}
}
struct TodoApp {
 db:Database, path:PathBuf, draft:Option<Draft>, view:View, status_filter:StatusFilter, priority_filter:Option<Priority>, sort:Sort, search:String, message:String, load_failed:bool, is_error:bool, confirm_delete:bool, preview:bool, quick_add:String, quick_open:bool, font_ok:bool
}
impl TodoApp {
 fn new(cc:&eframe::CreationContext<'_>)->Self{
    let font_ok=configure(&cc.egui_ctx);
    let path=data_path();let (db,message,load_failed)=match Database::load(&path){Ok(db)=>(db,"本地存储 · 已就绪".into(),false),Err(e)=>(Database::default(),e,true)};
    Self{db,path,draft:None,view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,search:String::new(),message,load_failed,is_error:load_failed,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok}
 }
 fn error(&mut self,msg:impl Into<String>){self.message=msg.into();self.is_error=true}
 fn okay(&mut self,msg:impl Into<String>){self.message=msg.into();self.is_error=false}
 fn can_switch(&mut self)->bool{if self.draft.as_ref().is_some_and(Draft::dirty){self.error("有未保存的修改，请先保存或取消。");false}else{true}}
 fn open(&mut self, id:u64){if self.draft.as_ref().is_some_and(|d|d.task.id==id){return}if self.can_switch(){self.draft=self.db.tasks.iter().find(|t|t.id==id).cloned().map(Draft::new);self.preview=false;self.confirm_delete=false}}
 fn new_task(&mut self){if !self.load_failed&&self.can_switch(){let mut t=Task::blank();if let View::State(s)=self.view {t.status=s} self.draft=Some(Draft::new(t));self.preview=false;self.confirm_delete=false}}
 fn commit(&mut self,db:Database)->bool{
    if self.load_failed {self.error("数据读取失败，为保护原文件暂时禁止写入。");return false}
    match db.save(&self.path){Ok(())=>{self.db=db;self.okay("本地存储 · 已保存");true},Err(e)=>{self.error(e);false}}
 }
 fn save_draft(&mut self){
    let Some(d)=self.draft.clone() else{return};
    let mut task=d.task;
    match normalize_due(&d.due){Ok(due)=>task.due=due,Err(e)=>{self.error(e);return}}
    let mut db=self.db.clone();
    match db.upsert(task){Ok(id)=>{if self.commit(db){self.draft=self.db.tasks.iter().find(|t|t.id==id).cloned().map(Draft::new);}},Err(e)=>self.error(e)}
 }
 fn toggle(&mut self,id:u64){
    if !self.can_switch(){return}
    let mut db=self.db.clone();
    if let Some(t)=db.tasks.iter_mut().find(|t|t.id==id){t.set_status(if t.status==Status::Done{Status::Todo}else{Status::Done});if self.commit(db)&&self.draft.as_ref().is_some_and(|d|d.task.id==id){self.draft=self.db.tasks.iter().find(|t|t.id==id).cloned().map(Draft::new)}}
 }
 fn delete(&mut self){let Some(id)=self.draft.as_ref().map(|d|d.task.id)else{return};if id==0{self.draft=None;return}let mut db=self.db.clone();db.tasks.retain(|t|t.id!=id);if self.commit(db){self.draft=None}self.confirm_delete=false}
 fn add_quick(&mut self){if self.quick_add.trim().is_empty(){return}if !self.can_switch(){return}let mut t=Task::blank();t.title=self.quick_add.clone();if let View::State(s)=self.view {t.status=s}let mut db=self.db.clone();match db.upsert(t){Ok(id)=>{if self.commit(db){self.quick_add.clear();self.quick_open=false;self.open(id)}},Err(e)=>self.error(e)}}
 fn sidebar(&mut self,ctx:&Context,now:DateTime<Local>){
    egui::SidePanel::left("views").exact_width(198.).resizable(false).frame(Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(12,16))).show(ctx,|ui|{
      ui.horizontal(|ui|{
        let (r,_)=ui.allocate_exact_size(Vec2::splat(24.),Sense::hover());
        let p=ui.painter();p.rect_filled(r,6.,BLUE);let c=r.center();
        p.line_segment([c+Vec2::new(-6.,0.),c+Vec2::new(-2.,5.)],Stroke::new(2.5_f32,Color32::WHITE));
        p.line_segment([c+Vec2::new(-2.,5.),c+Vec2::new(7.,-5.)],Stroke::new(2.5_f32,Color32::WHITE));
        ui.label(RichText::new("Todo").font(heading(17.)));
      });ui.add_space(25.);ui.label(RichText::new("任务视图").size(11.).color(MUTED));ui.add_space(5.);
      for v in [View::All,View::State(Status::Todo),View::State(Status::Doing),View::State(Status::Blocked),View::State(Status::Done)] {self.nav(ui,v,now)}
      ui.add_space(20.);ui.label(RichText::new("快捷筛选").size(11.).color(MUTED));ui.add_space(5.);
      for v in [View::Today,View::Overdue,View::High] {self.nav(ui,v,now)}
      ui.with_layout(Layout::bottom_up(Align::Min),|ui|{
        let done=self.db.tasks.iter().filter(|t|t.status==Status::Done).count();let total=self.db.tasks.len();
        ui.add_space(4.);ui.add(egui::ProgressBar::new(if total==0{0.}else{done as f32/total as f32}).fill(Color32::from_rgb(116,153,128)).desired_height(5.));
        ui.horizontal(|ui|{ui.label(RichText::new("完成进度").size(12.).color(MUTED));ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ui.label(format!("{done} / {total}"));});});
        ui.separator();
      });
    });
 }
 fn nav(&mut self,ui:&mut egui::Ui,view:View,now:DateTime<Local>){
    let count=self.db.tasks.iter().filter(|t|view.matches(t,now)).count();
    let (r,response)=ui.allocate_exact_size(Vec2::new(ui.available_width(),30.),Sense::click());
    let p=ui.painter();let active=self.view==view;
    if active||response.hovered(){p.rect_filled(r,5.,if active{SELECTED}else{LINE});}
    let c=r.left_center()+Vec2::new(14.,0.);
    nav_icon(p,c,view);
    p.text(r.left_center()+Vec2::new(28.,0.),Align2::LEFT_CENTER,view.label(),if active{heading(13.5)}else{FontId::proportional(13.5)},TEXT);
    p.text(r.right_center()-Vec2::new(9.,0.),Align2::RIGHT_CENTER,count,FontId::proportional(12.),MUTED);
    if response.clicked(){self.view=view;self.status_filter=StatusFilter::default();self.priority_filter=None;}
 }
 fn detail(&mut self,ctx:&Context){
    if self.draft.is_none(){return}
    let mut close=false;let mut save=false;let mut cancel=false;let mut delete=false;
    egui::SidePanel::right("details").default_width(340.).min_width(290.).max_width(420.).resizable(true).frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::same(18))).show(ctx,|ui|{
      ui.horizontal(|ui|{ui.label(RichText::new("任务详情").size(12.).color(MUTED));ui.with_layout(Layout::right_to_left(Align::Center),|ui|{if ui.add(quiet_button("×")).clicked(){close=true}});});ui.add_space(8.);
      let d=self.draft.as_mut().unwrap();
      label(ui,"任务名称");ui.add(TextEdit::singleline(&mut d.task.title).desired_width(f32::INFINITY).font(heading(18.)).hint_text("未命名任务"));
      ui.add_space(14.);
      ui.columns(2,|cols|{
        label(&mut cols[0],"状态");ComboBox::from_id_salt("edit-status").width(cols[0].available_width()-10.).selected_text(RichText::new(d.task.status.label()).color(color(d.task.status).0)).show_ui(&mut cols[0],|ui|{for s in Status::ALL{ui.selectable_value(&mut d.task.status,s,s.label());}});
        label(&mut cols[1],"优先级");ComboBox::from_id_salt("edit-priority").width(cols[1].available_width()-10.).selected_text(RichText::new(d.task.priority.label()).color(pcolor(d.task.priority))).show_ui(&mut cols[1],|ui|{for p in Priority::ALL{ui.selectable_value(&mut d.task.priority,p,p.label());}});
      });
      ui.add_space(10.);label(ui,"截止时间");ui.horizontal(|ui|{
       ui.add(TextEdit::singleline(&mut d.due).desired_width((ui.available_width()-45.).max(120.)).hint_text("YYYY-MM-DD HH:MM"));
       if ui.add(quiet_button("清除")).clicked(){d.due.clear();}
      });ui.label(RichText::new("可仅填写日期；留空表示无截止时间").size(11.).color(MUTED));
      ui.add_space(10.);ui.horizontal(|ui|{label(ui,"描述");ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ui.selectable_value(&mut self.preview,true,RichText::new("预览").size(12.));ui.selectable_value(&mut self.preview,false,RichText::new("编辑").size(12.));});});
      if self.preview{egui::ScrollArea::vertical().id_salt("mdpreview").max_height(170.).show(ui,|ui|markdown(ui,&d.task.description));}
      else{ui.add(TextEdit::multiline(&mut d.task.description).desired_width(f32::INFINITY).desired_rows(8).hint_text("输入描述，支持 Markdown…"));}
      if d.task.id!=0 {ui.add_space(8.);ui.separator();ui.label(RichText::new(format!("创建于 {}",d.task.created_at.with_timezone(&Local).format("%m-%d %H:%M"))).size(11.).color(MUTED));if let Some(at)=d.task.completed_at{ui.label(RichText::new(format!("完成于 {}",at.with_timezone(&Local).format("%m-%d %H:%M"))).size(11.).color(MUTED));}}
      ui.with_layout(Layout::bottom_up(Align::Min),|ui|{ui.horizontal(|ui|{
        save=ui.add_enabled(!self.load_failed,action_button("保存修改").min_size(Vec2::new(104.,30.))).clicked();
        cancel=ui.add_sized([60.,30.],quiet_button("取消")).clicked();
        if d.task.id!=0 {ui.with_layout(Layout::right_to_left(Align::Center),|ui|{delete=ui.add_enabled(!self.load_failed,egui::Button::new(RichText::new("删除").color(RED)).frame(false)).clicked();});}
      });});
    });
    if save{self.save_draft()}
    if cancel{self.draft=None;self.confirm_delete=false;self.okay("已取消修改")}
    if close&&self.can_switch(){self.draft=None}
    if delete{self.confirm_delete=true}
 }
 fn main_panel(&mut self,ctx:&Context,now:DateTime<Local>){
    egui::CentralPanel::default().frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(22,18))).show(ctx,|ui|{
      ui.horizontal(|ui|{
       ui.vertical(|ui|{ui.label(RichText::new(self.view.label()).font(heading(27.)));let open=self.db.tasks.iter().filter(|t|t.status!=Status::Done).count();let blocked=self.db.tasks.iter().filter(|t|t.status==Status::Blocked).count();ui.label(RichText::new(format!("{open} 项未完成 · {blocked} 项阻塞")).size(12.).color(MUTED));});
       ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
        if ui.add_enabled(!self.load_failed,action_button("＋ 新建").min_size(Vec2::new(86.,30.))).clicked(){self.new_task()}
        ui.add(TextEdit::singleline(&mut self.search).hint_text("搜索任务…").desired_width(130.));
       });
      });ui.add_space(18.);
      ui.horizontal_wrapped(|ui|{
        ComboBox::from_id_salt("status-filter").width(120.).selected_text(self.status_filter.label()).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show_ui(ui,|ui|{let mut all=self.status_filter.all();if ui.checkbox(&mut all,"全部状态").changed(){self.status_filter.set_all(all);}ui.separator();for s in Status::ALL{ui.checkbox(self.status_filter.selected_mut(s),s.label());}});
        ComboBox::from_id_salt("priority-filter").width(100.).selected_text(self.priority_filter.map(Priority::label).unwrap_or("全部优先级")).show_ui(ui,|ui|{ui.selectable_value(&mut self.priority_filter,None,"全部优先级");for p in Priority::ALL{ui.selectable_value(&mut self.priority_filter,Some(p),p.label());}});
        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ComboBox::from_id_salt("sort").width(104.).selected_text(self.sort.label()).show_ui(ui,|ui|{for s in [Sort::Due,Sort::Priority,Sort::Newest]{ui.selectable_value(&mut self.sort,s,s.label());}});});
      });ui.add_space(12.);
      let q=self.search.trim().to_lowercase();let mut rows:Vec<Task>=self.db.tasks.iter().filter(|t|self.view.matches(t,now)&&self.status_filter.matches(t.status)&&self.priority_filter.is_none_or(|p|t.priority==p)&&(q.is_empty()||t.title.to_lowercase().contains(&q)||t.description.to_lowercase().contains(&q))).cloned().collect();
      rows.sort_by(|a,b|{let done=(a.status==Status::Done).cmp(&(b.status==Status::Done));if done!=std::cmp::Ordering::Equal {return done}match self.sort{Sort::Due=>a.due.as_deref().unwrap_or("9999").cmp(b.due.as_deref().unwrap_or("9999")).then(a.priority.cmp(&b.priority)),Sort::Priority=>a.priority.cmp(&b.priority).then(a.due.as_deref().unwrap_or("9999").cmp(b.due.as_deref().unwrap_or("9999"))),Sort::Newest=>b.created_at.cmp(&a.created_at)}.then(a.id.cmp(&b.id))});
      let w=ui.available_width();let widths=columns(w);
      let (r,_)=ui.allocate_exact_size(Vec2::new(w,31.),Sense::hover());let p=ui.painter();p.line_segment([r.left_bottom(),r.right_bottom()],Stroke::new(1_f32,LINE));
      for (offset,label) in [(32.,"任务名称"),(widths.0,"状态"),(widths.1,"优先级"),(widths.2,"截止时间")]{p.text(r.left_center()+Vec2::new(offset,0.),Align2::LEFT_CENTER,label,FontId::proportional(12.),MUTED);}
      let mut selected=None;let mut toggle=None;
      egui::ScrollArea::vertical().id_salt("tasks").auto_shrink([false,false]).max_height((ui.available_height()-48.).max(120.)).show(ui,|ui|{
        ui.spacing_mut().item_spacing.y=0.;
        if rows.is_empty(){ui.add_space(52.);ui.vertical_centered(|ui|{
          ui.label(RichText::new(if self.db.tasks.is_empty(){"还没有任务"}else{"没有符合条件的任务"}).font(heading(17.)).color(TEXT));
          ui.add_space(5.);if self.db.tasks.is_empty(){ui.label(RichText::new("创建一个任务，记录今天要做的事。").size(13.).color(MUTED));}
        });}
        for task in &rows{
          let width=ui.available_width();let cols=columns(width);let (r,response)=ui.allocate_exact_size(Vec2::new(width,39.),Sense::click());let active=self.draft.as_ref().is_some_and(|d|d.task.id==task.id);
          let p=ui.painter();if active||response.hovered(){p.rect_filled(r,3.,if active{SELECT_ROW}else{HOVER});}
          
          let cx=r.left_center()+Vec2::new(16.,0.);let checkbox=Rect::from_center_size(cx,Vec2::splat(14.));
          if task.status==Status::Done {p.rect_filled(checkbox,3.,color(Status::Done).0);p.line_segment([cx+Vec2::new(-3.,0.),cx+Vec2::new(-1.,3.)],Stroke::new(1.5_f32,Color32::WHITE));p.line_segment([cx+Vec2::new(-1.,3.),cx+Vec2::new(4.,-3.)],Stroke::new(1.5_f32,Color32::WHITE));}
          else{p.rect_stroke(checkbox,3.,Stroke::new(1.2_f32,Color32::from_rgb(176,175,170)),egui::StrokeKind::Inside);}
          let title_rect=Rect::from_min_max(r.min+Vec2::new(32.,0.),egui::pos2(r.left()+cols.0-8.,r.bottom()));
          let tp=p.with_clip_rect(title_rect);
          tp.text(title_rect.left_center(),Align2::LEFT_CENTER,&task.title,FontId::proportional(13.5),if task.status==Status::Done{MUTED}else{TEXT});
          let (fg,bg)=color(task.status);let badge=Rect::from_min_size(egui::pos2(r.left()+cols.0,r.center().y-11.),Vec2::new(if task.status==Status::Doing||task.status==Status::Done{68.}else{54.},22.));p.rect_filled(badge,4.,bg);p.circle_filled(badge.left_center()+Vec2::new(9.,0.),3.,fg);p.text(badge.left_center()+Vec2::new(17.,0.),Align2::LEFT_CENTER,task.status.label(),FontId::proportional(12.),fg);
          let (fg,bg)=priority_color(task.priority);let tag=Rect::from_min_size(egui::pos2(r.left()+cols.1,r.center().y-11.),Vec2::new(29.,22.));p.rect_filled(tag,4.,bg);p.text(tag.center(),Align2::CENTER_CENTER,task.priority.label(),FontId::proportional(12.),fg);
          p.text(r.left_center()+Vec2::new(cols.2,0.),Align2::LEFT_CENTER,task.due_label(now),FontId::proportional(12.),if task.overdue(now){RED}else{MUTED});
          p.line_segment([r.left_bottom(),r.right_bottom()],Stroke::new(1_f32,LINE));
          if response.clicked(){if response.interact_pointer_pos().is_some_and(|pos|(pos-cx).length()<13.){toggle=Some(task.id)}else{selected=Some(task.id)}}
          response.on_hover_text(&task.title);
        }
      });
      if let Some(id)=toggle{self.toggle(id)}else if let Some(id)=selected{self.open(id)}
      if !self.load_failed {
        if self.quick_open{let mut add=false;ui.horizontal(|ui|{let response=ui.add(TextEdit::singleline(&mut self.quick_add).hint_text("输入任务名称，按 Enter 添加").desired_width((ui.available_width()-104.).max(100.)));if response.lost_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter)){add=true}if ui.button("添加").clicked(){add=true}if ui.button("×").clicked(){self.quick_open=false;}});if add{self.add_quick()}}
        else{ui.horizontal(|ui|{if ui.add(egui::Button::new(RichText::new("＋ 添加任务").color(MUTED)).frame(false)).clicked(){self.quick_open=true}ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ui.label(RichText::new("Ctrl + N").size(11.).color(MUTED));});});}
      }
    });
 }
}
fn columns(w:f32)->(f32,f32,f32){let due=(w-120.).max(220.);(due-150.,due-70.,due)}
fn nav_icon(p:&egui::Painter,c:egui::Pos2,view:View){
 let ink=if matches!(view,View::State(Status::Blocked)|View::Overdue|View::High){view.accent()}else{MUTED};
 let stroke=Stroke::new(1.4_f32,ink);
 let b=Rect::from_center_size(c,Vec2::splat(13.));
 match view {
  View::All=>{p.rect_stroke(b,2.,stroke,egui::StrokeKind::Inside);for y in [-3.,0.,3.]{p.line_segment([c+Vec2::new(-4.,y),c+Vec2::new(4.,y)],stroke);}}
  View::State(Status::Todo)=>{p.circle_stroke(c,6.,stroke);}
  View::State(Status::Doing)|View::Overdue=>{p.circle_stroke(c,6.,stroke);p.line_segment([c,c+Vec2::new(0.,-4.)],stroke);p.line_segment([c,c+Vec2::new(3.,1.)],stroke);}
  View::State(Status::Blocked)=>{p.rect_stroke(b,3.,stroke,egui::StrokeKind::Inside);p.line_segment([c+Vec2::new(0.,-3.),c+Vec2::new(0.,1.)],stroke);p.circle_filled(c+Vec2::new(0.,3.),0.9,ink);}
  View::State(Status::Done)=>{p.circle_stroke(c,6.,stroke);p.line_segment([c+Vec2::new(-3.,0.),c+Vec2::new(-1.,2.)],stroke);p.line_segment([c+Vec2::new(-1.,2.),c+Vec2::new(3.,-2.)],stroke);}
  View::Today=>{p.rect_stroke(b,2.,stroke,egui::StrokeKind::Inside);p.line_segment([c+Vec2::new(-6.,-2.),c+Vec2::new(6.,-2.)],stroke);p.circle_filled(c+Vec2::new(0.,2.),1.8,ink);}
  View::High=>{p.line_segment([c+Vec2::new(-5.,6.),c+Vec2::new(-5.,-6.)],stroke);p.line_segment([c+Vec2::new(-5.,-6.),c+Vec2::new(5.,-6.)],stroke);p.line_segment([c+Vec2::new(5.,-6.),c+Vec2::new(2.,-1.)],stroke);p.line_segment([c+Vec2::new(2.,-1.),c+Vec2::new(-5.,-1.)],stroke);}
 }
}
fn configure(ctx:&Context)->bool {
 let mut style=(*ctx.style()).clone();
 let mut v=egui::Visuals::light();
 v.override_text_color=Some(TEXT);
 v.window_fill=Color32::WHITE;v.panel_fill=Color32::WHITE;v.extreme_bg_color=Color32::WHITE;
 v.faint_bg_color=BG;v.code_bg_color=BG;
 v.selection.bg_fill=SELECT_ROW;v.selection.stroke=Stroke::new(1_f32,BLUE);
 v.window_stroke=Stroke::new(1_f32,LINE);
 for (w,fill,border,fg) in [
   (&mut v.widgets.noninteractive,Color32::WHITE,LINE,MUTED),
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
 ctx.set_style(style);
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
 use pulldown_cmark::{Parser,Event,Tag,TagEnd};
 let mut job=egui::text::LayoutJob::default();let mut strong=false;let mut italic=false;let mut heading=false;let mut code=false;
 let append=|job:&mut egui::text::LayoutJob,txt:&str,strong:bool,italic:bool,heading:bool,code:bool|{let mut fmt=egui::TextFormat{font_id:FontId::new(if heading{17.}else{14.},if code{FontFamily::Monospace}else{FontFamily::Proportional}),color:TEXT,italics:italic,..Default::default()};if strong||heading{fmt.font_id.family=FontFamily::Name("heading".into());fmt.color=TEXT;}if code{fmt.background=BG;}job.append(txt,0.,fmt);};
 for event in Parser::new(s){match event{
 Event::Start(Tag::Strong)=>strong=true,Event::End(TagEnd::Strong)=>strong=false,
 Event::Start(Tag::Emphasis)=>italic=true,Event::End(TagEnd::Emphasis)=>italic=false,
 Event::Start(Tag::Heading{..})=>heading=true,Event::End(TagEnd::Heading(_))=>{heading=false;append(&mut job,"\n",false,false,false,false);},
 Event::Start(Tag::CodeBlock(_))=>code=true,Event::End(TagEnd::CodeBlock)=>{code=false;append(&mut job,"\n",false,false,false,false);},
 Event::Start(Tag::Item)=>append(&mut job,"•  ",false,false,false,false),
 Event::Code(v)=>append(&mut job,&v,false,false,false,true),Event::Text(v)=>append(&mut job,&v,strong,italic,heading,code),
 Event::SoftBreak|Event::HardBreak|Event::End(TagEnd::Paragraph)|Event::End(TagEnd::Item)=>append(&mut job,"\n",false,false,false,false),_=>{}
 }}ui.label(job);
}
impl eframe::App for TodoApp{
 fn update(&mut self,ctx:&Context,_:&mut eframe::Frame){
   ctx.request_repaint_after(std::time::Duration::from_secs(30));
   let now=Local::now();
   if ctx.input(|i|i.key_pressed(egui::Key::N)&&i.modifiers.ctrl){self.new_task()}
   if ctx.input(|i|i.key_pressed(egui::Key::S)&&i.modifiers.ctrl){self.save_draft()}
   if ctx.input(|i|i.viewport().close_requested())&&self.draft.as_ref().is_some_and(Draft::dirty){ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);self.error("关闭前请保存或取消未保存的修改。")}
   egui::TopBottomPanel::bottom("status").frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(12,5))).show(ctx,|ui|{ui.horizontal(|ui|{ui.label(RichText::new(&self.message).size(12.).color(if self.is_error{RED}else{MUTED}));if !self.font_ok{ui.label("中文字体未找到");}ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ui.label(RichText::new(format!("{} 项任务",self.db.tasks.len())).size(12.).color(MUTED));});});});
   self.sidebar(ctx,now);self.detail(ctx);self.main_panel(ctx,now);
   if self.confirm_delete {egui::Window::new("确认删除").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER,Vec2::ZERO).show(ctx,|ui|{ui.label("确定删除此任务？此操作不能撤销。");ui.horizontal(|ui|{if ui.button("取消").clicked(){self.confirm_delete=false}if ui.button(RichText::new("删除").color(RED)).clicked(){self.delete()}});});}
 }
}
fn main()->eframe::Result<()>{
 let icon=eframe::icon_data::from_png_bytes(include_bytes!("../assets/todo.png")).expect("embedded Todo icon");
 let opts=eframe::NativeOptions{viewport:egui::ViewportBuilder::default().with_inner_size([1260.,750.]).with_min_inner_size([995.,650.]).with_icon(icon),..Default::default()};
 eframe::run_native("Todo · 任务管理",opts,Box::new(|cc|Ok(Box::new(TodoApp::new(cc)))))
}

#[cfg(test)]
mod icon_tests {
 #[test] fn embedded_icon_decodes(){let icon=eframe::icon_data::from_png_bytes(include_bytes!("../assets/todo.png")).unwrap();assert_eq!((icon.width,icon.height),(256,256));assert_eq!(icon.rgba.len(),256*256*4);assert_eq!(icon.rgba[3],0); }
}

#[cfg(test)]
mod visual_tests {
 use super::*;
 #[test]
 fn notion_style_layout_at_minimum_and_regular_width() {
   let ctx=Context::default();
   configure(&ctx);
   let mut db=Database::default();
   for status in Status::ALL { let mut t=Task::blank();t.title=format!("{}任务示例",status.label());t.description="**描述**".into();t.status=status;db.upsert(t).unwrap(); }
   let draft=Some(Draft::new(db.tasks[2].clone()));
   let mut app=TodoApp{db,path:PathBuf::from("unused-test.json"),draft,view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,search:String::new(),message:String::new(),load_failed:false,is_error:false,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok:true};
   for size in [Vec2::new(995.,650.),Vec2::new(1260.,750.)] {
     let raw=egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()};
     let output=ctx.run(raw,|ctx|{app.sidebar(ctx,Local::now());app.detail(ctx);app.main_panel(ctx,Local::now());});
     assert!(!output.shapes.is_empty());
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
       ("检查接口签名错误",Status::Blocked,Priority::High,Some("2026-12-23")),
       ("完成订单查询优化",Status::Doing,Priority::High,Some("2026-12-24 18:00")),
       ("整理本周工作计划",Status::Todo,Priority::Medium,Some("2026-12-24")),
       ("补充接口测试用例",Status::Doing,Priority::Medium,Some("2026-12-25")),
       ("更新项目 README",Status::Todo,Priority::Low,Some("2026-12-26")),
       ("阅读 Rust 文档",Status::Todo,Priority::High,None),
       ("提交代码审查",Status::Done,Priority::Medium,Some("2026-12-23")),
       ("确认版本发布",Status::Done,Priority::Low,Some("2026-12-22")),
   ] {let mut t=Task::blank();t.title=title.into();t.status=status;t.priority=priority;t.due=due.map(str::to_owned);t.description="等待对方提供最新接口签名规则。\n拿到文档后，重新核对请求头及签名计算逻辑。".into();db.upsert(t).unwrap();}
   let mut app=TodoApp{draft:Some(Draft::new(db.tasks[0].clone())),db,path:PathBuf::from("unused-test.json"),view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,search:String::new(),message:"本地存储 · 已保存".into(),load_failed:false,is_error:false,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok:true};
   let size=Vec2::new(1260.,750.);let mut updates=vec![];let mut final_meshes=vec![];
   for i in 0..3{
     let raw=egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()};
     let output=ctx.run(raw,|ctx|{
        egui::TopBottomPanel::bottom("snapshot-footer").frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(12,5))).show(ctx,|ui|{ui.horizontal(|ui|{ui.label(RichText::new(&app.message).size(12.).color(MUTED));ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ui.label(RichText::new("8 项任务").size(12.).color(MUTED));});});});
        app.sidebar(ctx,Local::now());app.detail(ctx);app.main_panel(ctx,Local::now());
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
   std::fs::write(dir.join("scene.json"),serde_json::to_vec(&serde_json::json!({"updates":updates,"meshes":final_meshes,"width":1260,"height":750})).unwrap()).unwrap();
 }
}

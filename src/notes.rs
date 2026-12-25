use super::{action_button, heading, quiet_button, BLUE, BG, HOVER, LINE, MUTED, RED, SELECT_ROW, TEXT, AUTO_SAVE_DELAY};
use chrono::{DateTime, Local, Utc};
use eframe::egui::{self, Align, Align2, Color32, Context, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, TextEdit, Vec2};
use serde::{Deserialize, Serialize};
use std::{collections::{HashSet,BTreeMap}, fs, io::{self, Write}, path::{Path, PathBuf}, time::Instant};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Note {
    id: u64,
    title: String,
    body: String,
    updated_at: DateTime<Utc>,
}
impl Note {
    fn name(&self) -> &str { if self.title.trim().is_empty() { "未命名笔记" } else { &self.title } }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct NoteDb {
    schema_version: u32,
    next_id: u64,
    notes: Vec<Note>,
    #[serde(default)]
    tabs: Vec<u64>,
    #[serde(default)]
    active: Option<u64>,
    #[serde(default)]
    daily_sequences: BTreeMap<String,u64>,
}
impl Default for NoteDb {
    fn default() -> Self { Self { schema_version: 1, next_id: 1, notes: vec![], tabs: vec![], active: None, daily_sequences: BTreeMap::new() } }
}
fn note_matches(note:&Note,query_lower:&str)->bool{
    query_lower.is_empty() || note.name().to_lowercase().contains(query_lower) || note.body.to_lowercase().contains(query_lower)
}
impl NoteDb {
    fn load(path: &Path) -> Result<Self, String> {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("笔记读取失败：{e}")),
        };
        let mut db: Self = serde_json::from_slice(&bytes).map_err(|e| format!("笔记读取失败：{e}"))?;
        let mut ids = HashSet::new();
        if db.schema_version != 1 || db.next_id == 0 || db.notes.iter().any(|n| n.id == 0 || n.id >= db.next_id || !ids.insert(n.id)) {
            return Err("笔记文件版本或 ID 异常，请保留原文件。".into());
        }
        let mut seen = HashSet::new();
        db.tabs.retain(|id| ids.contains(id) && seen.insert(*id));
        if db.active.is_some_and(|id| !db.tabs.contains(&id)) { db.active = None; }
        Ok(db)
    }
    fn next_name(&mut self, date: &str) -> Result<String,String> {
        let counter=self.daily_sequences.entry(date.to_owned()).or_insert(0);
        let prefix=format!("{date}-");
        // Account for old files and manually chosen names, but never reuse an
        // allocated suffix after its note is renamed or deleted.
        for note in &self.notes {
            if let Some(n)=note.title.strip_prefix(&prefix).and_then(|s|s.parse::<u64>().ok()) {*counter=(*counter).max(n);}
        }
        *counter=counter.checked_add(1).ok_or("当天笔记编号已达上限")?;
        Ok(format!("{date}-{counter}"))
    }
    fn add(&mut self,date:&str,title:Option<String>,body:String)->Result<u64,String>{
        let id=self.next_id;let next_id=id.checked_add(1).ok_or("笔记 ID 已达上限")?;
        let generated=self.next_name(date)?;
        let title=title.filter(|t|!t.trim().is_empty()).unwrap_or(generated);
        self.next_id=next_id;
        self.notes.push(Note{id,title,body,updated_at:Utc::now()});
        self.tabs.push(id);self.active=Some(id);Ok(id)
    }
    fn save(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("无效的笔记目录")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(temp.as_file_mut(), self).map_err(|e| e.to_string())?;
        temp.flush().map_err(|e| e.to_string())?;
        temp.as_file().sync_all().map_err(|e| e.to_string())?;
        temp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// A selected range of a logical note, with one-based source (not wrapped-screen) lines.
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub struct NoteExcerpt{
    pub id:u64,pub title:String,pub start_line:usize,pub end_line:usize,pub text:String,
}
fn excerpt_for_selection(id:u64,title:&str,body:&str,start:usize,end:usize)->Option<NoteExcerpt>{
    let (start,end)=(start.min(end),start.max(end));
    if start==end{return None;}
    // egui cursor positions are Unicode character offsets, not byte offsets.
    let mut start_byte=None;let mut end_byte=None;let mut count=0;
    for (byte,_) in body.char_indices(){
        if count==start{start_byte=Some(byte);}
        if count==end{end_byte=Some(byte);break;}
        count+=1;
    }
    let start_byte=start_byte?;let end_byte=end_byte.unwrap_or(body.len());
    if end_byte<=start_byte{return None;}
    let selected=&body[start_byte..end_byte];
    let start_line=body[..start_byte].bytes().filter(|&b|b==b'\n').count()+1;
    let end_line=start_line+selected.strip_suffix('\n').unwrap_or(selected).bytes().filter(|&b|b==b'\n').count();
    Some(NoteExcerpt{id,title:title.to_owned(),start_line,end_line,text:selected.to_owned()})
}

pub struct NoteWorkspace {
    db: NoteDb,
    path: PathBuf,
    next_save: Option<Instant>,
    dirty: bool,
    error: Option<String>,
    load_failed: bool,
    confirm_delete: Option<u64>,
    focus_body: bool,
    rename_tab: Option<u64>,
    rename_focus: bool,
    search: String,
    bash_command: Option<String>,
    ai_excerpt: Option<NoteExcerpt>,
    menu_excerpt:Option<NoteExcerpt>,
}
impl NoteWorkspace {
    pub fn load(path: PathBuf) -> Self {
        match NoteDb::load(&path) {
            Ok(db) => Self { db, path, next_save: None, dirty: false, error: None, load_failed: false, confirm_delete: None, focus_body: false, rename_tab: None, rename_focus: false, search:String::new(), bash_command:None, ai_excerpt:None, menu_excerpt:None },
            Err(e) => Self { db: NoteDb::default(), path, next_save: None, dirty: false, error: Some(e), load_failed: true, confirm_delete: None, focus_body: false, rename_tab: None, rename_focus: false, search:String::new(), bash_command:None, ai_excerpt:None, menu_excerpt:None },
        }
    }
    #[cfg(test)]
    pub fn empty(path: PathBuf) -> Self {
        Self { db: NoteDb::default(), path, next_save: None, dirty: false, error: None, load_failed: false, confirm_delete: None, focus_body: false, rename_tab: None, rename_focus: false, search:String::new(), bash_command:None, ai_excerpt:None, menu_excerpt:None }
    }
    pub fn take_ai_excerpt(&mut self)->Option<NoteExcerpt>{self.ai_excerpt.take()}
    /// Exact original selected text; enqueue only from the user-clicked menu.
    pub fn take_bash_command(&mut self)->Option<String>{self.bash_command.take()}
    fn mark_dirty(&mut self, now: Instant) {
        self.dirty = true;
        self.next_save = Some(now + AUTO_SAVE_DELAY);
        self.error = None;
    }
    pub fn flush(&mut self) -> bool {
        if !self.dirty { return true; }
        if self.load_failed { return false; }
        self.next_save = None;
        match self.db.save(&self.path) {
            Ok(()) => { self.dirty = false; self.error = None; true }
            Err(e) => { self.error = Some(format!("笔记保存失败：{e}")); false }
        }
    }
    pub fn auto_save(&mut self, ctx: &Context, now: Instant) {
        if let Some(at) = self.next_save {
            if now >= at { self.flush(); ctx.request_repaint(); }
            else { ctx.request_repaint_after(at - now); }
        }
    }
    pub fn can_restart(&self) -> bool { !self.dirty && self.confirm_delete.is_none() }
    pub fn can_leave(&mut self) -> bool { self.confirm_delete.is_none() && self.flush() }
    // Save the outgoing editor first. Tab metadata is persisted too, so restart
    // (including in-app upgrades) restores the opened notes and active tab.
    fn navigate(&mut self, id: Option<u64>) {
        if self.confirm_delete.is_some() || !self.flush() || self.db.active == id { return; }
        if let Some(id) = id {
            if !self.db.notes.iter().any(|n| n.id == id) { return; }
            if !self.db.tabs.contains(&id) { self.db.tabs.push(id); }
        }
        self.db.active = id;
        self.focus_body = false;self.rename_tab=None;
        self.mark_dirty(Instant::now());
        self.flush();
    }
    pub fn new_note(&mut self) {
        if self.load_failed || self.confirm_delete.is_some() || !self.flush() { return; }
        let date=Local::now().format("%Y%m%d").to_string();
        if let Err(e)=self.db.add(&date,None,String::new()){self.error=Some(e);return;}
        self.focus_body = true;
        self.rename_tab=None;
        self.mark_dirty(Instant::now());
        self.flush();
    }
    fn remove_tab(db: &mut NoteDb, id: u64) {
        let Some(index) = db.tabs.iter().position(|&t| t == id) else { return; };
        db.tabs.remove(index);
        if db.active == Some(id) {
            db.active = db.tabs.get(index).or_else(|| db.tabs.last()).copied();
        }
    }
    fn close_tab(&mut self, id: u64) {
        if self.confirm_delete.is_some() || !self.flush() { return; }
        if !self.db.tabs.contains(&id) { return; }
        Self::remove_tab(&mut self.db, id);
        self.focus_body = false;self.rename_tab=None;
        self.mark_dirty(Instant::now());
        self.flush();
    }
    fn delete(&mut self, id: u64) {
        if self.load_failed || !self.flush() { return; }
        let mut next = self.db.clone();
        Self::remove_tab(&mut next, id);
        next.notes.retain(|n| n.id != id);
        match next.save(&self.path) {
            Ok(()) => { self.db = next; self.confirm_delete = None; self.error = None;
                if self.rename_tab == Some(id) { self.rename_tab = None; }
                if self.menu_excerpt.as_ref().is_some_and(|e|e.id==id){self.menu_excerpt=None;} }
            Err(e) => { self.error = Some(format!("删除笔记失败：{e}")); self.confirm_delete = None; }
        }
    }
    fn edit_changed(&mut self, id: u64, now: Instant) {
        if let Some(n) = self.db.notes.iter_mut().find(|n| n.id == id) {
            n.updated_at = Utc::now();
            self.mark_dirty(now);
        }
    }

    pub fn agent_list(&mut self,query:&str)->Result<serde_json::Value,String>{
        if self.load_failed || !self.flush(){return Err("笔记尚未成功保存或不能读取".into());}
        let q=query.trim().to_lowercase();let mut notes:Vec<_>=self.db.notes.iter().filter(|n|note_matches(n,&q)).collect();
        notes.sort_by_key(|n|std::cmp::Reverse(n.updated_at));
        let total=notes.len();let items:Vec<_>=notes.into_iter().take(100).map(|n|serde_json::json!({"id":n.id,"title":n.name(),"summary":n.body.chars().take(120).collect::<String>(),"updated_at":n.updated_at})).collect();
        Ok(serde_json::json!({"total":total,"notes":items}))
    }
    pub fn agent_read(&mut self,id:u64)->Result<serde_json::Value,String>{
        if self.load_failed || !self.flush(){return Err("笔记尚未成功保存或不能读取".into());}
        let n=self.db.notes.iter().find(|n|n.id==id).ok_or("找不到笔记")?;
        Ok(serde_json::json!({"id":n.id,"title":n.name(),"body":n.body.chars().take(30000).collect::<String>(),"truncated":n.body.chars().nth(30000).is_some()}))
    }
    pub fn agent_write(&mut self,id:Option<u64>,title:Option<String>,body:Option<String>)->Result<serde_json::Value,String>{
        if self.load_failed || !self.can_leave(){return Err("请先完成正在编辑或删除的笔记".into());}
        if title.as_ref().is_some_and(|s|s.chars().count()>200||s.contains(['\u{0}','\n','\r'])) || body.as_ref().is_some_and(|s|s.len()>1024*1024){return Err("笔记标题或内容超出限制".into());}
        let mut next=self.db.clone();
        let id=if let Some(id)=id{
            let n=next.notes.iter_mut().find(|n|n.id==id).ok_or("找不到笔记")?;
            if let Some(t)=title{n.title=t;}if let Some(b)=body{n.body=b;}n.updated_at=Utc::now();id
        }else{next.add(&Local::now().format("%Y%m%d").to_string(),title,body.unwrap_or_default())?};
        next.save(&self.path)?;
        self.db=next;self.error=None;
        let n=self.db.notes.iter().find(|n|n.id==id).unwrap();
        Ok(serde_json::json!({"id":id,"title":n.name(),"saved":true}))
    }

    pub fn show(&mut self, ctx: &Context) {
        let mut select = None::<Option<u64>>;
        let mut close = None;
        let mut create = false;
        let mut rename = None;let mut rename_changed=None;let mut rename_done=false;
        egui::TopBottomPanel::top("note-tabs")
            .frame(Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(12,8)))
            .show(ctx, |ui| {
                // Wrap the complete tab set into as many rows as needed. Reserve
                // a fixed action column on the right (new note remains accessible).
                // On a very narrow workspace the action joins the wrapping items.
                let content_width=ui.available_width();
                let action_column=content_width>=270.;
                let tabs_width=if action_column{content_width-116.}else{content_width};
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x=8.;
                    ui.allocate_ui_with_layout(Vec2::new(tabs_width,32.),Layout::top_down(Align::Min),|ui|{
                        ui.set_width(tabs_width);
                        ui.horizontal_wrapped(|ui|{
                            ui.spacing_mut().item_spacing=Vec2::new(4.,4.);
                            if tab(ui,"全部笔记",self.db.active.is_none(),106_f32.min(tabs_width),false).0.clicked(){select=Some(None);}
                            let tab_width=168_f32.min(tabs_width);
                            for id in self.db.tabs.iter().copied(){
                                if let Some(n)=self.db.notes.iter_mut().find(|n|n.id==id){
                                    let active=self.db.active==Some(id);
                                    // Each ID scope is a child Ui. Wrap it explicitly before
                                    // constructing the scope, so it starts at the full row's
                                    // left origin instead of overflowing its remaining width.
                                    if ui.available_size_before_wrap().x + 0.5 < tab_width { ui.end_row(); }
                                    ui.push_id(id,|ui|{
                                        if self.rename_tab==Some(id){
                                            let response=ui.add_sized([tab_width,32.],TextEdit::singleline(&mut n.title).id_salt(("rename",id)).hint_text("笔记名称"));
                                            if self.rename_focus{
                                                response.request_focus();self.rename_focus=false;
                                                if let Some(mut state)=TextEdit::load_state(ui.ctx(),response.id){
                                                    let end=egui::text::CCursor::new(n.title.chars().count());
                                                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(end,end)));
                                                    state.store(ui.ctx(),response.id);
                                                }
                                            }
                                            if response.changed(){rename_changed=Some(id);}
                                            if response.lost_focus() || ui.input(|i|i.key_pressed(egui::Key::Enter)){rename_done=true;}
                                        }else{
                                            let (response,x)=tab(ui,n.name(),active,tab_width,true);
                                            if response.double_clicked(){rename=Some(id);}
                                            else if response.clicked(){select=Some(Some(id));}
                                            response.context_menu(|ui|{if ui.button("重命名").clicked(){rename=Some(id);ui.close_menu();}});
                                            if x.is_some_and(|r|r.clicked()){close=Some(id);}
                                        }
                                    });
                                }
                            }
                            if !action_column{
                                create=ui.add_enabled(!self.load_failed,action_button("＋ 新建笔记").min_size(Vec2::new(108_f32.min(tabs_width),32.))).clicked();
                            }
                        });
                    });
                    if action_column{
                        create=ui.add_enabled(!self.load_failed,action_button("＋ 新建笔记").min_size(Vec2::new(108.,32.))).clicked();
                    }
                });
            });
        if let Some(id)=rename_changed{self.edit_changed(id,Instant::now());}
        if rename_done{self.rename_tab=None;self.flush();}
        if let Some(id)=rename{self.navigate(Some(id));if self.db.active==Some(id){self.rename_tab=Some(id);self.rename_focus=true;ctx.request_repaint();}}
        if create { self.new_note(); }
        else if let Some(id) = close { self.close_tab(id); }
        else if let Some(id) = select { self.navigate(id); }

        egui::CentralPanel::default().frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(28,22))).show(ctx, |ui| {
            if self.db.active.is_some() { self.editor(ui); }
            else { self.list(ui); }
        });
        if let Some(id) = self.confirm_delete {
            egui::Window::new("确认删除笔记").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
                ui.label("确定删除这篇笔记？关闭标签页不需要删除笔记。");
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() { self.confirm_delete = None; }
                    if ui.button(RichText::new("删除").color(RED)).clicked() { self.delete(id); }
                });
            });
        }
    }
    fn footer(&mut self, ui: &mut egui::Ui, editing: bool) {
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                if editing {
                    if ui.add_enabled(!self.load_failed, quiet_button("删除笔记")).clicked() { self.confirm_delete = self.db.active; }
                } else {
                    ui.label(RichText::new(format!("{} 篇笔记", self.db.notes.len())).size(12.).color(MUTED));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(error) = &self.error {
                        if self.dirty && ui.add(quiet_button("重试")).clicked() { self.flush(); }
                        else { ui.label(RichText::new(error).size(12.).color(RED)); }
                    } else {
                        ui.label(RichText::new(if self.dirty { "自动保存中…" } else if editing { "已自动保存" } else { "本地存储 · 已就绪" }).size(12.).color(MUTED));
                    }
                });
            });
            ui.separator();
        });
    }
    fn list(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("全部笔记").font(heading(20.)).color(TEXT));
            ui.label(RichText::new(format!("{} 项", self.db.notes.len())).size(12.).color(MUTED));
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                let search_width=ui.available_width().min(300.).max(100.);
                if !self.search.is_empty() && ui.add(quiet_button("清除")).clicked(){self.search.clear();}
                ui.add(TextEdit::singleline(&mut self.search).id_salt("all-notes-search").desired_width(search_width.min(ui.available_width())).hint_text("搜索所有笔记标题或正文…"));
            });
        });
        ui.separator();
        let mut selected=None;
        let mut deleted=None;
        let q=self.search.trim().to_lowercase();
        let mut notes:Vec<_>=self.db.notes.iter().filter(|n|note_matches(n,&q)).collect();
        notes.sort_by(|a,b|b.updated_at.cmp(&a.updated_at).then(b.id.cmp(&a.id)));
        if !q.is_empty(){
            ui.label(RichText::new(format!("找到 {} 篇笔记",notes.len())).size(12.).color(MUTED));
        }
        egui::ScrollArea::vertical().id_salt("all-notes").auto_shrink([false,true]).max_height((ui.available_height()-50.).max(60.)).show(ui, |ui| {
            let width=ui.available_width();
            let delete_x=(width-58.).max(0.);
            let show_date=width>=440.;
            let show_preview=width>=265.;
            let date_x=if show_date {delete_x-126.}else{delete_x};
            let title_width=if show_preview {(width*0.31).min(date_x*0.60).max(0.)}else{date_x};
            let (r,_)=ui.allocate_exact_size(Vec2::new(width,32.),Sense::hover());
            let p=ui.painter();
            let mut columns=vec![(12.,"笔记标题")];
            if show_preview{columns.push((title_width,"内容摘要"));}
            if show_date{columns.push((date_x,"最后编辑"));}
            for (x,label) in columns{
                p.text(r.left_center()+Vec2::new(x,0.),Align2::LEFT_CENTER,label,FontId::proportional(12.),MUTED);
            }
            ui.separator();
            if notes.is_empty() {
                ui.add_space(54.);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(if self.load_failed { "暂时无法读取笔记" } else if !q.is_empty() {"未找到匹配笔记"} else { "还没有笔记" }).font(heading(17.)).color(TEXT));
                    if !self.load_failed && q.is_empty() { ui.label(RichText::new("点击上方新建笔记，开始记录。").color(MUTED)); }
                });
            }
            for note in notes {
                let (r,_) = ui.allocate_exact_size(Vec2::new(width,50.),Sense::hover());
                let content_rect=Rect::from_min_max(r.min,egui::pos2(r.left()+delete_x,r.bottom()));
                let response=ui.interact(content_rect,ui.id().with(("open-note",note.id)),Sense::click());
                let del_rect=Rect::from_min_max(egui::pos2(r.left()+delete_x,r.top()+9.),r.right_bottom()-Vec2::new(5.,9.));
                let delete_response=ui.interact(del_rect,ui.id().with(("delete-note",note.id)),Sense::click()).on_hover_text("永久删除这篇笔记");
                let clicked=delete_response.clicked();
                let p=ui.painter();
                if response.hovered() {p.rect_filled(content_rect,5.,HOVER);}
                if delete_response.hovered(){p.rect_filled(del_rect,5.,HOVER);}
                p.text(del_rect.center(),Align2::CENTER_CENTER,"删除",FontId::proportional(12.),RED);
                p.line_segment([r.left_bottom(),r.right_bottom()],Stroke::new(1_f32,LINE));
                let title_rect=Rect::from_min_max(r.min+Vec2::new(12.,0.),egui::pos2((r.left()+title_width-10.).max(r.left()+12.),r.bottom()));
                p.with_clip_rect(title_rect).text(title_rect.left_center(),Align2::LEFT_CENTER,note.name(),heading(14.),TEXT);
                if show_preview{
                    let preview_rect=Rect::from_min_max(r.min+Vec2::new(title_width,0.),egui::pos2((r.left()+date_x-12.).max(r.left()+title_width),r.bottom()));
                    let preview:String=note.body.chars().take(180).map(|c|if c.is_whitespace(){' '}else{c}).collect();
                    p.with_clip_rect(preview_rect).text(preview_rect.left_center(),Align2::LEFT_CENTER,preview,FontId::proportional(13.),MUTED);
                }
                if show_date{
                    let time=note.updated_at.with_timezone(&Local).format("%m-%d %H:%M").to_string();
                    p.text(r.left_center()+Vec2::new(date_x,0.),Align2::LEFT_CENTER,time,FontId::proportional(12.),MUTED);
                }
                if clicked { deleted=Some(note.id); }
                else if response.clicked() { selected=Some(note.id); }
                response.on_hover_text(note.name());
            }
        });
        // A direct user click deletes the note and closes its tab atomically.
        // A failed save leaves the note and all tab metadata intact.
        if let Some(id)=deleted { self.delete(id); }
        else if let Some(id)=selected { self.navigate(Some(id)); }
        self.footer(ui, false);
    }
    fn editor(&mut self, ui: &mut egui::Ui) {
        let id = self.db.active.unwrap();
        let Some(n) = self.db.notes.iter_mut().find(|n| n.id == id) else { self.db.active = None; return; };
        let width = ui.available_width().min(1040.);
        let space = ((ui.available_width()-width)*0.5).max(0.);
        let height = (ui.available_height()-48.).max(140.);
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.add_space(space);
            ui.allocate_ui_with_layout(Vec2::new(width,height),Layout::top_down(Align::Min),|ui| {
                ui.set_width(width);
                let height = (ui.available_height()-8.).max(90.);
                egui::ScrollArea::vertical().id_salt(("note-body-scroll",id)).auto_shrink([false,false]).max_height(height).show(ui,|ui|{
                    ui.set_min_height(height);
                    ui.horizontal_top(|ui|{
                    ui.spacing_mut().item_spacing.x=10.;
                    let digits=(n.body.bytes().filter(|b|*b==b'\n').count()+1).to_string().len().max(2);
                    let gutter_width=(digits as f32*8.+13.).max(32.);
                    let (gutter,_)=ui.allocate_exact_size(Vec2::new(gutter_width,1.),Sense::hover());
                    let edit_id=ui.make_persistent_id(("note-body",id));
                    // egui TextEdit moves its cursor on any mouse press, including right-click.
                    // Snapshot the selected character range BEFORE that press, then restore it.
                    let right_pressed=ui.input(|i|i.pointer.button_pressed(egui::PointerButton::Secondary));
                    let shortcut=ui.ctx().memory(|m|m.has_focus(edit_id)) &&
                        ui.input_mut(|i|{
                            let mut pressed=false;
                            i.events.retain(|event|{
                                if let egui::Event::Key{key:egui::Key::Q,pressed:true,repeat,modifiers,..}=event{
                                    if modifiers.matches_exact(egui::Modifiers::CTRL){pressed|=!*repeat;return false;}
                                }
                                true
                            });
                            pressed
                        });
                    let selection_before=if right_pressed||shortcut{TextEdit::load_state(ui.ctx(),edit_id).and_then(|st|st.cursor.char_range())}else{None};
                    if shortcut{
                        if let Some(excerpt)=selection_before.and_then(|r|{let [a,b]=r.sorted();excerpt_for_selection(id,n.name(),&n.body,a.index,b.index)}){
                            self.ai_excerpt=Some(excerpt);
                        }
                    }
                    let mut layouter=|ui:&egui::Ui,text:&str,wrap_width:f32|{
                        let mut job=egui::text::LayoutJob::default();job.wrap.max_width=wrap_width;
                        job.append(text,0.,egui::text::TextFormat{font_id:FontId::proportional(15.),color:TEXT,line_height:Some(23.),..Default::default()});
                        ui.fonts(|fonts|fonts.layout_job(job))
                    };
                    let output = TextEdit::multiline(&mut n.body).id(edit_id).layouter(&mut layouter).font(FontId::proportional(15.)).desired_width(ui.available_width()).desired_rows((height/20.).max(4.) as usize).frame(false).margin(egui::Margin::symmetric(3,5)).hint_text("在这里输入笔记…").show(ui);
                    // Align numbered logical lines with the actual laid-out editor galley.
                    // Wrapped visual rows do not increment the source line number.
                    let mut line_number=1;let mut begins_line=true;
                    let clip=ui.clip_rect();let p=ui.painter().with_clip_rect(clip);
                    for row in &output.galley.rows{
                        if begins_line{
                            let y=output.galley_pos.y+row.rect.center().y;
                            if y>=clip.top()-15.&&y<=clip.bottom()+15.{
                                p.text(egui::pos2(gutter.right()-3.,y),Align2::RIGHT_CENTER,format!("{line_number:02}"),FontId::proportional(12.),Color32::from_rgb(160,158,151));
                            }
                        }
                        begins_line=row.ends_with_newline;
                        if begins_line{line_number+=1;}
                    }
                    let body=output.response;
                    if self.focus_body {body.request_focus();self.focus_body=false;}
                    changed |= body.changed();
                    if right_pressed&&body.hovered(){
                        self.menu_excerpt=selection_before.and_then(|r|{let [a,b]=r.sorted();excerpt_for_selection(id,n.name(),&n.body,a.index,b.index)});
                        if self.menu_excerpt.is_some(){if let Some(mut state)=TextEdit::load_state(ui.ctx(),body.id){
                            state.cursor.set_char_range(selection_before);state.store(ui.ctx(),body.id);
                        }}
                    }
                    body.context_menu(|ui|{
                        let excerpt=self.menu_excerpt.as_ref().filter(|r|r.id==id);
                        if ui.add_enabled(excerpt.is_some(),egui::Button::new("添加到 AI").shortcut_text("Ctrl+Q")).clicked(){
                            self.ai_excerpt=excerpt.cloned();ui.close_menu();
                        }
                        if ui.add_enabled(excerpt.is_some(),egui::Button::new("在 Bash 中执行")).clicked(){
                            self.bash_command=excerpt.map(|e|e.text.clone());ui.close_menu();
                        }
                        if let Some(excerpt)=excerpt{
                            ui.label(RichText::new(format!("第 {}-{} 行",excerpt.start_line,excerpt.end_line)).size(11.).color(MUTED));
                        }
                    });
                    });
                });
            });
        });
        if changed { self.edit_changed(id, Instant::now()); }
        self.footer(ui, true);
    }
}

fn tab(ui: &mut egui::Ui, title: &str, active: bool, width: f32, closable: bool) -> (egui::Response, Option<egui::Response>) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(width,32.),Sense::hover());
    let close_width = if closable { 29. } else { 0. };
    let title_rect = Rect::from_min_max(r.min, r.max-Vec2::new(close_width,0.));
    let response = ui.interact(title_rect,ui.id().with(("tab",title)),Sense::click());
    let close = closable.then(|| ui.interact(Rect::from_min_max(title_rect.right_top(),r.max),ui.id().with("close-tab"),Sense::click()));
    let p = ui.painter();
    if active || response.hovered() || close.as_ref().is_some_and(|r|r.hovered()) {
        p.rect_filled(r,5.,if active { SELECT_ROW } else { HOVER });
    }
    if active { p.line_segment([r.left_top()+Vec2::new(5.,1.),r.right_top()+Vec2::new(-5.,1.)],Stroke::new(2_f32,BLUE)); }
    let clip = title_rect.shrink2(Vec2::new(9.,0.));
    p.with_clip_rect(clip).text(clip.left_center(),Align2::LEFT_CENTER,title,if active {heading(13.)} else {FontId::proportional(13.)},if active {BLUE}else{TEXT});
    if let Some(c) = &close {
        let center = c.rect.center();
        let stroke = Stroke::new(1.2_f32, if c.hovered(){TEXT}else{MUTED});
        p.line_segment([center+Vec2::new(-3.,-3.),center+Vec2::new(3.,3.)],stroke);
        p.line_segment([center+Vec2::new(-3.,3.),center+Vec2::new(3.,-3.)],stroke);
    }
    (response.on_hover_text(title),close.map(|r|r.on_hover_text("关闭标签页")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_reference_preserves_unicode_and_logical_lines(){
        let body="第一行\n第二行🙂\n第三行\n";
        let e=excerpt_for_selection(3,"会议记录",body,4,9).unwrap();
        assert_eq!((e.start_line,e.end_line),(2,2));assert_eq!(e.text,"第二行🙂\n");
        let e=excerpt_for_selection(3,"会议记录",body,10,5).unwrap();
        assert_eq!((e.start_line,e.end_line),(2,3));assert_eq!(e.text,"二行🙂\n第");
        assert!(excerpt_for_selection(3,"会议记录",body,2,2).is_none());
        let e=excerpt_for_selection(4,"CRLF","a\r\nb\r\nc",3,6).unwrap();assert_eq!((e.start_line,e.end_line),(2,2));assert_eq!(e.text,"b\r\n");
    }
    #[test]
    fn automatic_names_persist_per_day_after_rename_and_delete(){
        let dir=tempfile::tempdir().unwrap();let p=dir.path().join("notes.json");
        let mut db=NoteDb::default();let id=db.add("20261225",None,String::new()).unwrap();
        assert_eq!(db.notes[0].title,"20261225-1");db.notes[0].title="改名".into();db.add("20261225",None,String::new()).unwrap();
        db.notes.retain(|n|n.id!=id);db.notes.clear();db.save(&p).unwrap();
        let mut db=NoteDb::load(&p).unwrap();db.add("20261225",None,String::new()).unwrap();db.add("20261226",None,String::new()).unwrap();
        assert_eq!(db.notes[0].title,"20261225-3");assert_eq!(db.notes[1].title,"20261226-1");
    }
    #[test]
    fn autosave_plain_text_and_tab_lifecycle() {
        let dir=tempfile::tempdir().unwrap();let path=dir.path().join("notes.json");
        let mut ws=NoteWorkspace::load(path.clone()); let ctx=Context::default();
        ws.new_note();let first=ws.db.active.unwrap();
        ws.db.notes[0].title="接口记录".into();ws.db.notes[0].body="# literal\n  **原文**\n".into();
        let now=Instant::now();ws.edit_changed(first,now);
        ws.auto_save(&ctx,now);assert_eq!(NoteDb::load(&path).unwrap().notes[0].body,"");
        ws.auto_save(&ctx,now+AUTO_SAVE_DELAY);assert_eq!(NoteDb::load(&path).unwrap().notes[0].body,"# literal\n  **原文**\n");
        ws.new_note();let second=ws.db.active.unwrap();assert_ne!(first,second);
        ws.db.notes[1].body="第二篇".into();ws.edit_changed(second,Instant::now());
        ws.navigate(Some(first));assert_eq!(NoteDb::load(&path).unwrap().notes[1].body,"第二篇");
        ws.navigate(Some(second));assert_eq!(ws.db.tabs,vec![first,second]);
        ws.close_tab(second);assert_eq!(NoteDb::load(&path).unwrap().notes.len(),2);
        assert_eq!(ws.db.active,Some(first));
        ws.navigate(None);assert_eq!(ws.db.active,None);
        ws.navigate(Some(second));assert_eq!(ws.db.tabs,vec![first,second]);
        let mut reopened=NoteWorkspace::load(path.clone());assert_eq!(reopened.db.active,Some(second));assert_eq!(reopened.db.tabs,vec![first,second]);
        reopened.delete(second);assert_eq!(NoteDb::load(&path).unwrap().notes.len(),1);
        assert_eq!(reopened.db.active,Some(first));assert!(reopened.can_restart());
    }
    #[test]
    fn failed_write_keeps_editor_and_blocks_exit_until_retry() {
        let dir=tempfile::tempdir().unwrap();let path=dir.path().join("notes.json");
        let mut ws=NoteWorkspace::load(path.clone());ws.new_note();let id=ws.db.active.unwrap();
        ws.db.notes[0].body="不能丢失".into();ws.edit_changed(id,Instant::now());
        let file=dir.path().join("file");fs::write(&file,"keep").unwrap();ws.path=file.join("notes.json");
        ws.close_tab(id);assert_eq!(ws.db.active,Some(id));assert!(!ws.can_restart());assert!(ws.error.is_some());
        ws.path=path.clone();assert!(ws.flush());ws.close_tab(id);assert_eq!(NoteDb::load(&path).unwrap().notes[0].body,"不能丢失");
        assert_eq!(fs::read_to_string(file).unwrap(),"keep");
    }
    #[test]
    fn corrupt_notes_never_overwrite_original_and_task_file_untouched() {
        let dir=tempfile::tempdir().unwrap();let p=dir.path().join("notes.json");let task=dir.path().join("tasks.json");
        fs::write(&p,"bad").unwrap();fs::write(&task,"legacy-task-data").unwrap();let mut ws=NoteWorkspace::load(p.clone());
        assert!(ws.load_failed);ws.new_note();assert!(ws.db.notes.is_empty());assert_eq!(fs::read_to_string(&p).unwrap(),"bad");assert_eq!(fs::read_to_string(task).unwrap(),"legacy-task-data");
    }
    #[test]
    fn ui_click_new_type_title_and_switch_tab() {
        let dir=tempfile::tempdir().unwrap();let path=dir.path().join("notes.json");
        let mut ws=NoteWorkspace::load(path.clone());let ctx=Context::default();
        super::super::configure(&ctx);
        let size=Vec2::new(1200.,760.);
        let frame=|ws:&mut NoteWorkspace,events:Vec<egui::Event>|ctx.run(egui::RawInput{
            screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),events,..Default::default()
        },|ctx|ws.show(ctx));
        fn find(shape:&egui::Shape,needle:&str)->Option<egui::Pos2>{
            match shape{
                egui::Shape::Text(t) if t.galley.text()==needle=>Some(t.pos+t.galley.rect.size()*0.5),
                egui::Shape::Vec(v)=>v.iter().find_map(|s|find(s,needle)),
                _=>None
            }
        }
        let locate=|out:&egui::FullOutput,needle:&str|out.shapes.iter().find_map(|s|find(&s.shape,needle)).unwrap_or_else(||panic!("missing UI text: {needle}"));
        let click=|ws:&mut NoteWorkspace,pos:egui::Pos2|{
            for pressed in [true,false] {
                frame(ws,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
            }
        };
        frame(&mut ws,vec![]);
        let out=frame(&mut ws,vec![]);
        let new=locate(&out,"＋ 新建笔记");click(&mut ws,new);
        let id=ws.db.active.expect("new note opened by click");
        let out=frame(&mut ws,vec![]);
        let automatic=ws.db.notes[0].title.clone();
        assert!(automatic.ends_with("-1"));assert_eq!(automatic.len(),10);
        let tab_pos=out.shapes.iter().filter_map(|s|find(&s.shape,&automatic)).find(|p|p.y<90.).unwrap();
        click(&mut ws,tab_pos);click(&mut ws,tab_pos);
        frame(&mut ws,vec![]);
        assert_eq!(ws.rename_tab,Some(id),"double click starts inline rename");
        frame(&mut ws,vec![egui::Event::Text("中文标题".into())]);
        let renamed=format!("{automatic}中文标题");
        assert_eq!(ws.db.notes[0].title,renamed,"inline rename preserves prior title and appends");
        let out=frame(&mut ws,vec![]);
        let body=locate(&out,"在这里输入笔记…");
        click(&mut ws,body);
        frame(&mut ws,vec![egui::Event::Text("纯文本 **不渲染**".into())]);
        assert_eq!(ws.db.notes[0].body,"纯文本 **不渲染**");
        let out=frame(&mut ws,vec![]);
        let all=locate(&out,"全部笔记");
        let open=out.shapes.iter().filter_map(|s|find(&s.shape,&renamed)).find(|p|p.y<90.).expect("horizontal open tab");
        assert!(open.x>all.x && open.x<new.x,"tab must be between all-notes and new: {all:?} {open:?} {new:?}");
        click(&mut ws,all);
        assert!(ws.db.active.is_none());assert_eq!(NoteDb::load(&path).unwrap().notes[0].title,renamed);
        assert_eq!(NoteDb::load(&path).unwrap().notes[0].body,"纯文本 **不渲染**");
        let out=frame(&mut ws,vec![]);
        // The title appears in both the open tab and the table row; select the row below the tab bar.
        let row=out.shapes.iter().filter_map(|s|find(&s.shape,&renamed)).find(|p|p.y>90.).expect("note table row");
        click(&mut ws,row);assert_eq!(ws.db.active,Some(id));assert_eq!(ws.db.tabs,vec![id]);
    }
    #[test]
    fn note_right_click_adds_only_selected_content_with_line_metadata(){
        let dir=tempfile::tempdir().unwrap();let mut ws=NoteWorkspace::load(dir.path().join("notes.json"));
        ws.new_note();ws.db.notes[0].title="会议记录".into();ws.db.notes[0].body="第一行\n第二行\n第三行".into();
        let ctx=Context::default();super::super::configure(&ctx);
        let size=Vec2::new(1200.,760.);
        let frame=|ws:&mut NoteWorkspace,events:Vec<egui::Event>|ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),events,..Default::default()},|ctx|ws.show(ctx));
        frame(&mut ws,vec![]);frame(&mut ws,vec![]);
        let id=ctx.memory(|m|m.focused()).expect("new note body has focus");
        let mut state=TextEdit::load_state(&ctx,id).unwrap();state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(4),egui::text::CCursor::new(7))));state.store(&ctx,id);
        let out=frame(&mut ws,vec![]);
        fn find(s:&egui::Shape,needle:&str)->Option<egui::Pos2>{match s{egui::Shape::Text(t) if t.galley.text().contains(needle)=>Some(t.pos+Vec2::new(20.,18.)),egui::Shape::Vec(v)=>v.iter().find_map(|x|find(x,needle)),_=>None}}
        let pos=out.shapes.iter().find_map(|s|find(&s.shape,"第一行")).expect("note body text");
        for pressed in [true,false]{frame(&mut ws,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Secondary,pressed,modifiers:egui::Modifiers::NONE}]);}
        let out=frame(&mut ws,vec![]);
        fn menu(s:&egui::Shape)->Option<egui::Pos2>{match s{egui::Shape::Text(t) if t.galley.text()=="添加到 AI"=>Some(t.pos+t.galley.rect.size()*0.5),egui::Shape::Vec(v)=>v.iter().find_map(menu),_=>None}}
        let click=out.shapes.iter().find_map(|s|menu(&s.shape)).expect("add to AI context menu");
        for pressed in [true,false]{frame(&mut ws,vec![egui::Event::PointerMoved(click),egui::Event::PointerButton{pos:click,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);}
        let excerpt=ws.take_ai_excerpt().expect("selected content attached");
        assert_eq!(excerpt.title,"会议记录");assert_eq!((excerpt.start_line,excerpt.end_line),(2,2));assert_eq!(excerpt.text,"第二行");
    }

    fn find_label(shape:&egui::Shape,needle:&str)->Option<egui::Pos2>{
        match shape{
            egui::Shape::Text(t) if t.galley.text()==needle=>Some(t.pos+t.galley.rect.size()*0.5),
            egui::Shape::Vec(v)=>v.iter().find_map(|s|find_label(s,needle)),
            _=>None
        }
    }
    fn label_pos(out:&egui::FullOutput,needle:&str)->egui::Pos2{
        out.shapes.iter().find_map(|s|find_label(&s.shape,needle)).unwrap_or_else(||panic!("missing UI label: {needle}"))
    }

    #[test]
    fn all_open_tabs_wrap_and_keep_new_note_accessible(){
        let dir=tempfile::tempdir().unwrap();let mut ws=NoteWorkspace::load(dir.path().join("notes.json"));
        for i in 0..12{ws.db.add("20261225",Some(format!("Tab {i}")),"body".into()).unwrap();}
        ws.mark_dirty(Instant::now());assert!(ws.flush());
        let ctx=Context::default();super::super::configure(&ctx);
        let size=Vec2::new(610.,720.);
        let draw=|ws:&mut NoteWorkspace|ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()},|ctx|ws.show(ctx));
        draw(&mut ws);let out=draw(&mut ws);
        let new=label_pos(&out,"＋ 新建笔记");
        let all=label_pos(&out,"全部笔记");
        let mut positions=vec![];
        for i in 0..12{
            let title=format!("Tab {i}");
            let (clip,pos)=out.shapes.iter().find_map(|s|find_label(&s.shape,&title).map(|pos|(s.clip_rect,pos))).unwrap_or_else(||panic!("missing wrapped tab {title}"));
            assert!(clip.contains(pos),"tab is clipped: {title} {pos:?} {clip:?}");
            assert!(pos.x>0.&&pos.x<new.x&&pos.y<size.y,"in-bounds tab: {title} {pos:?}");
            positions.push(pos);
        }
        assert!(positions.iter().any(|p|p.y>all.y+25.),"expected multiple rows");
        for (i,a) in positions.iter().enumerate(){
            assert!(positions.iter().skip(i+1).all(|b|(a.y-b.y).abs()>20. || (a.x-b.x).abs()>100.),"tabs overlap");
        }
    }

    #[test]
    fn all_notes_search_and_delete_closes_tab_without_confirmation(){
        let dir=tempfile::tempdir().unwrap();let path=dir.path().join("notes.json");let mut ws=NoteWorkspace::load(path.clone());
        let first=ws.db.add("20261225",Some("Unrelated".into()),"其他内容".into()).unwrap();
        let target=ws.db.add("20261225",Some("Target".into()),"第一行\nAPI_ENDPOINT".into()).unwrap();
        ws.mark_dirty(Instant::now());assert!(ws.flush());ws.navigate(None);
        assert!(note_matches(&ws.db.notes[1],"api_endpoint"));assert!(note_matches(&ws.db.notes[1],"target"));
        assert!(!note_matches(&ws.db.notes[0],"api_endpoint"));
        let ctx=Context::default();super::super::configure(&ctx);
        let size=Vec2::new(900.,690.);
        let frame=|ws:&mut NoteWorkspace,events:Vec<egui::Event>|ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),events,..Default::default()},|ctx|ws.show(ctx));
        frame(&mut ws,vec![]);let out=frame(&mut ws,vec![]);
        let search=label_pos(&out,"搜索所有笔记标题或正文…");
        let click=|ws:&mut NoteWorkspace,pos:egui::Pos2|{for pressed in [true,false]{frame(ws,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);}};
        click(&mut ws,search);
        frame(&mut ws,vec![egui::Event::Text("api_endpoint".into())]);
        assert_eq!(ws.search,"api_endpoint");
        let out=frame(&mut ws,vec![]);
        assert!(out.shapes.iter().any(|s|find_label(&s.shape,"找到 1 篇笔记").is_some()));
        let delete=label_pos(&out,"删除");click(&mut ws,delete);
        assert!(ws.confirm_delete.is_none());assert!(ws.db.active.is_none());
        assert_eq!(ws.db.tabs,vec![first]);assert!(!ws.db.notes.iter().any(|n|n.id==target));
        let disk=NoteDb::load(&path).unwrap();assert_eq!(disk.tabs,vec![first]);assert_eq!(disk.notes.len(),1);
    }

    #[test]
    fn control_q_and_bash_menu_preserve_selected_multiline_text(){
        let dir=tempfile::tempdir().unwrap();let mut ws=NoteWorkspace::load(dir.path().join("notes.json"));
        ws.new_note();ws.db.notes[0].title="脚本".into();
        let selected=concat!("printf '%s' ", "\\", "\n", "  '你好'\n");
        ws.db.notes[0].body=format!("前言\n{selected}后记");
        let ctx=Context::default();super::super::configure(&ctx);
        let size=Vec2::new(1200.,760.);
        let frame=|ws:&mut NoteWorkspace,events:Vec<egui::Event>,modifiers:egui::Modifiers|ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),events,modifiers,..Default::default()},|ctx|ws.show(ctx));
        let none=egui::Modifiers::NONE;let ctrl=egui::Modifiers{ctrl:true,command:true,..Default::default()};
        frame(&mut ws,vec![],none);frame(&mut ws,vec![],none);
        let edit_id=ctx.memory(|m|m.focused()).expect("body focused");
        let select=||{let mut state=TextEdit::load_state(&ctx,edit_id).unwrap();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(3),egui::text::CCursor::new(3+selected.chars().count()))));
            state.store(&ctx,edit_id);
        };
        select();
        frame(&mut ws,vec![egui::Event::Key{key:egui::Key::Q,physical_key:None,pressed:true,repeat:false,modifiers:ctrl}],ctrl);
        let excerpt=ws.take_ai_excerpt().expect("Ctrl+Q attaches selection");
        assert_eq!(excerpt.text,selected);assert_eq!((excerpt.start_line,excerpt.end_line),(2,3));assert!(ws.take_bash_command().is_none());
        frame(&mut ws,vec![egui::Event::Key{key:egui::Key::Q,physical_key:None,pressed:false,repeat:false,modifiers:ctrl}],none);
        select();
        let out=frame(&mut ws,vec![],none);
        let pos=out.shapes.iter().find_map(|s|match &s.shape{egui::Shape::Text(t) if t.galley.text().contains("前言")=>Some(t.pos+Vec2::new(15.,12.)),_=>None}).expect("body text");
        for pressed in [true,false]{frame(&mut ws,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Secondary,pressed,modifiers:none}],none);}
        let out=frame(&mut ws,vec![],none);let bash=label_pos(&out,"在 Bash 中执行");
        assert!(ws.take_bash_command().is_none(),"opening the menu cannot run a command");
        for pressed in [true,false]{frame(&mut ws,vec![egui::Event::PointerMoved(bash),egui::Event::PointerButton{pos:bash,button:egui::PointerButton::Primary,pressed,modifiers:none}],none);}
        assert_eq!(ws.take_bash_command().as_deref(),Some(selected));
        assert!(ws.take_bash_command().is_none());assert!(ws.take_ai_excerpt().is_none());
    }

    #[test]
    fn note_pages_render_at_window_minimum_and_regular_size() {
        let dir=tempfile::tempdir().unwrap();let mut ws=NoteWorkspace::load(dir.path().join("notes.json"));
        ws.new_note();let id=ws.db.active.unwrap();ws.db.notes[0].title="会议记录".into();ws.db.notes[0].body="纯文本 # * **".into();ws.edit_changed(id,Instant::now());ws.flush();
        ws.new_note();ws.navigate(Some(id));
        let ctx=Context::default();super::super::configure(&ctx);
        for size in [Vec2::new(995.,650.),Vec2::new(1360.,860.)] {
            let out=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()},|ctx|ws.show(ctx));
            assert!(!out.shapes.is_empty());assert!(!ctx.tessellate(out.shapes,out.pixels_per_point).is_empty());
        }
        ws.navigate(None);
        let out=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(1360.,860.))),..Default::default()},|ctx|ws.show(ctx));
        assert!(!out.shapes.is_empty());
    }
}

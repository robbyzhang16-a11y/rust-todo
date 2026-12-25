use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::{fs, io::{self, Write}, path::{Path, PathBuf}};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Status { #[default] Todo, Doing, Blocked, Done }
impl Status {
    pub const ALL: [Self;4] = [Self::Todo, Self::Doing, Self::Blocked, Self::Done];
    pub fn label(self)-> &'static str { match self { Self::Todo=>"待办", Self::Doing=>"进行中", Self::Blocked=>"阻塞", Self::Done=>"已完成" } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusFilter { selected: [bool; 4] }
impl Default for StatusFilter { fn default() -> Self { Self { selected: [true, true, true, false] } } }
impl StatusFilter {
    fn index(status: Status) -> usize { match status { Status::Todo=>0, Status::Doing=>1, Status::Blocked=>2, Status::Done=>3 } }
    pub fn matches(self, status: Status) -> bool { self.selected[Self::index(status)] }
    pub fn selected_mut(&mut self, status: Status) -> &mut bool { &mut self.selected[Self::index(status)] }
    pub fn set_all(&mut self, value: bool) { self.selected = [value; 4]; }
    pub fn all(self) -> bool { self.selected.iter().all(|v| *v) }
    pub fn label(self) -> String {
        let labels: Vec<_> = Status::ALL.into_iter().filter(|s|self.matches(*s)).map(Status::label).collect();
        match labels.len() { 0=>"未选状态".into(), 4=>"全部状态".into(), 1|2=>labels.join("、"), n=>format!("已选 {n} 项") }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub enum Priority { High, #[default] Medium, Low }
impl Priority {
    pub const ALL: [Self;3] = [Self::High, Self::Medium, Self::Low];
    pub fn label(self)-> &'static str { match self { Self::High=>"高", Self::Medium=>"中", Self::Low=>"低" } }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: u64, pub title: String,
    #[serde(default)] pub assignee: String,
    pub description: String,
    pub status: Status, pub priority: Priority, pub due: Option<String>,
    pub created_at: DateTime<Utc>, pub updated_at: DateTime<Utc>, pub completed_at: Option<DateTime<Utc>>,
}
impl Task {
    pub fn blank()->Self { let now=Utc::now(); Self{id:0,title:String::new(),assignee:String::new(),description:String::new(),status:Status::Todo,priority:Priority::Medium,due:None,created_at:now,updated_at:now,completed_at:None} }
    pub fn set_status(&mut self,status:Status) {
        self.status=status; self.updated_at=Utc::now();
        if status==Status::Done { if self.completed_at.is_none(){self.completed_at=Some(self.updated_at)} } else { self.completed_at=None; }
    }
    pub fn overdue(&self,now:DateTime<Local>)->bool {
        self.status!=Status::Done && self.due.as_deref().and_then(|s|normalize_due(s).ok().flatten()).map(|s| {
            if s.len()==10 { NaiveDate::parse_from_str(&s,"%Y-%m-%d").unwrap()<now.date_naive() }
            else { NaiveDateTime::parse_from_str(&s,"%Y-%m-%d %H:%M").unwrap()<now.naive_local() }
        }).unwrap_or(false)
    }
    pub fn due_today(&self,now:DateTime<Local>)->bool {
        self.status!=Status::Done && self.due.as_deref().map(|d|d.starts_with(&now.format("%Y-%m-%d").to_string())).unwrap_or(false)
    }

}
pub fn normalize_due(s:&str)->Result<Option<String>,String>{
    let s=s.trim(); if s.is_empty(){return Ok(None)}
    if let Ok(d)=NaiveDate::parse_from_str(s,"%Y-%m-%d"){return Ok(Some(d.format("%Y-%m-%d").to_string()))}
    if let Ok(d)=NaiveDateTime::parse_from_str(s,"%Y-%m-%d %H:%M"){return Ok(Some(d.format("%Y-%m-%d %H:%M").to_string()))}
    Err("截止时间请输入 YYYY-MM-DD 或 YYYY-MM-DD HH:MM".into())
}
#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Database { pub schema_version:u32, pub next_id:u64, pub tasks:Vec<Task> }
impl Default for Database { fn default()->Self { Self{schema_version:1,next_id:1,tasks:vec![]} } }
impl Database {
    pub fn load(path:&Path)->Result<Self,String>{
        match fs::read(path){
            Ok(bytes)=>{
                let db:Self=serde_json::from_slice(&bytes).map_err(|e|format!("数据读取失败：{e}"))?;
                if db.schema_version!=1 {return Err("不支持的数据版本，请保留原文件。".into())}
                let mut ids=std::collections::HashSet::new();
                if db.next_id==0 || db.tasks.iter().any(|t| t.id==0 || t.id>=db.next_id || !ids.insert(t.id)) { return Err("数据 ID 异常，请保留原文件。".into()) }
                Ok(db)
            }
            Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(Self::default()),
            Err(e)=>Err(format!("数据读取失败：{e}"))
        }
    }
    pub fn save(&self,path:&Path)->Result<(),String>{
        let parent=path.parent().ok_or("无效的存储目录")?; fs::create_dir_all(parent).map_err(|e|e.to_string())?;
        let mut tmp=tempfile::NamedTempFile::new_in(parent).map_err(|e|e.to_string())?;
        serde_json::to_writer_pretty(tmp.as_file_mut(),self).map_err(|e|e.to_string())?;
        tmp.flush().map_err(|e|e.to_string())?; tmp.as_file().sync_all().map_err(|e|e.to_string())?;
        tmp.persist(path).map_err(|e|format!("保存失败：{e}"))?;
        Ok(())
    }
    pub fn upsert(&mut self,mut task:Task)->Result<u64,String>{
        task.title=task.title.trim().to_owned(); if task.title.is_empty(){return Err("请填写任务名称".into())}
        if task.title.chars().count()>200 {return Err("任务名称不能超过 200 字".into())}
        task.assignee=task.assignee.trim().to_owned();
        if task.assignee.chars().count()>100{return Err("负责人不能超过 100 字".into());}
        if let Some(d)=&task.due{task.due=normalize_due(d)?;}
        let now=Utc::now();
        if task.id==0 { task.id=self.next_id; self.next_id=self.next_id.checked_add(1).ok_or("任务 ID 已达上限")?; task.created_at=now; }
        task.set_status(task.status);
        let id=task.id;
        if let Some(t)=self.tasks.iter_mut().find(|t|t.id==id){*t=task} else {self.tasks.push(task)}
        Ok(id)
    }
}
/// Atomic local recovery file for editor drafts that cannot be committed yet.
pub fn save_update_draft<T:Serialize>(path:&Path,value:&T)->Result<(),String>{
    let parent=path.parent().ok_or("无效的草稿目录")?;
    fs::create_dir_all(parent).map_err(|e|e.to_string())?;
    let mut tmp=tempfile::NamedTempFile::new_in(parent).map_err(|e|e.to_string())?;
    serde_json::to_writer_pretty(tmp.as_file_mut(),value).map_err(|e|e.to_string())?;
    tmp.flush().map_err(|e|e.to_string())?;
    tmp.as_file().sync_all().map_err(|e|e.to_string())?;
    tmp.persist(path).map_err(|e|e.to_string())?;
    Ok(())
}
/// Consume only successfully decoded recovery data; never remove a corrupt file.
pub fn take_update_draft<T:serde::de::DeserializeOwned>(path:&Path)->Option<T>{
    let data=fs::read(path).ok()?;
    let draft=serde_json::from_slice(&data).ok()?;
    let _=fs::remove_file(path);
    Some(draft)
}
/// Hold this handle for the entire GUI lifetime, before loading the database.
pub fn lock_instance(data_file:&Path)->Result<fs::File,String>{
    let parent=data_file.parent().ok_or("无效的存储目录")?;
    fs::create_dir_all(parent).map_err(|e|format!("无法打开任务目录：{e}"))?;
    let file=fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(parent.join("tasks.lock")).map_err(|e|format!("无法打开任务数据锁：{e}"))?;
    file.try_lock().map_err(|e|format!("Rust Todo 已在运行，或无法锁定任务数据。请关闭其他窗口后重试。\n{e}"))?;
    Ok(file)
}
pub fn data_path()->PathBuf {
    let dir=std::env::var_os("LOCALAPPDATA").map(PathBuf::from).or_else(||std::env::var_os("XDG_DATA_HOME").map(PathBuf::from)).or_else(||std::env::var_os("HOME").map(|h|PathBuf::from(h).join(".local").join("share"))).unwrap_or_else(std::env::temp_dir);
    dir.join("RustTodo").join("tasks.json")
}
#[cfg(test)]
mod tests {
 use super::*;
 #[test] fn save_reload_and_edit(){let d=tempfile::tempdir().unwrap();let p=d.path().join("tasks.json");let mut db=Database::default();let mut t=Task::blank();t.title="  修复接口  ".into();t.description="**测试**".into();t.status=Status::Blocked;t.due=Some("2026-12-24".into());let id=db.upsert(t).unwrap();db.save(&p).unwrap();let mut db=Database::load(&p).unwrap();assert_eq!(db.tasks[0].title,"修复接口");assert_eq!(db.tasks[0].id,id);let mut t=db.tasks[0].clone();t.set_status(Status::Done);db.upsert(t).unwrap();db.save(&p).unwrap();assert!(Database::load(&p).unwrap().tasks[0].completed_at.is_some());db.tasks.clear();db.save(&p).unwrap();assert!(Database::load(&p).unwrap().tasks.is_empty());}
 #[test] fn dates_and_validation(){assert!(normalize_due("2026-02-29").is_err());assert!(normalize_due("2024-02-29").is_ok());assert!(normalize_due("").unwrap().is_none());assert_eq!(normalize_due("2026-12-24 9:30").unwrap(),Some("2026-12-24 09:30".into()));let mut db=Database::default();assert!(db.upsert(Task::blank()).is_err());}
 #[test] fn completion_and_overdue(){let now=Local.with_ymd_and_hms(2026,12,24,12,0,0).single().unwrap();let mut t=Task::blank();t.due=Some("2026-12-24".into());assert!(!t.overdue(now));assert!(t.due_today(now));t.due=Some("2026-12-24 09:00".into());assert!(t.overdue(now));t.set_status(Status::Done);assert!(!t.overdue(now));t.set_status(Status::Blocked);assert!(t.completed_at.is_none());}
 #[test] fn multi_status_filter(){let mut f=StatusFilter::default();assert!(!f.all());assert!(f.matches(Status::Todo)&&f.matches(Status::Doing)&&f.matches(Status::Blocked));assert!(!f.matches(Status::Done));f.set_all(false);assert!(!f.matches(Status::Todo));*f.selected_mut(Status::Doing)=true;*f.selected_mut(Status::Blocked)=true;assert!(f.matches(Status::Doing)&&f.matches(Status::Blocked));assert!(!f.matches(Status::Done));assert_eq!(f.label(),"进行中、阻塞");f.set_all(true);assert!(f.all());assert_eq!(f.label(),"全部状态");}
 #[test] fn corrupt_file_refused(){let d=tempfile::tempdir().unwrap();let p=d.path().join("tasks.json");fs::write(&p,"broken").unwrap();assert!(Database::load(&p).is_err());assert_eq!(fs::read_to_string(&p).unwrap(),"broken");}
}


#[cfg(test)]
mod assignee_tests {
 use super::*;
 #[test] fn legacy_data_defaults_to_empty_assignee_and_roundtrips(){
   let d=tempfile::tempdir().unwrap();let p=d.path().join("tasks.json");
   let mut db=Database::default();let mut task=Task::blank();task.title="原有任务".into();task.description="原描述".into();let id=db.upsert(task).unwrap();
   // A fixture in the old JSON format that never contained an assignee.
   let mut json=serde_json::to_value(&db).unwrap();json["tasks"][0].as_object_mut().unwrap().remove("assignee");
   fs::write(&p,serde_json::to_vec(&json).unwrap()).unwrap();
   let mut loaded=Database::load(&p).unwrap();assert_eq!(loaded.tasks[0].assignee,"");assert_eq!(loaded.tasks[0].id,id);
   let mut t=loaded.tasks[0].clone();t.assignee="  张三  ".into();loaded.upsert(t).unwrap();loaded.save(&p).unwrap();
   let saved=Database::load(&p).unwrap();assert_eq!(saved.tasks[0].assignee,"张三");assert_eq!(saved.tasks[0].title,"原有任务");assert_eq!(saved.tasks[0].description,"原描述");
 }
 #[test] fn instance_lock_excludes_second_writer_and_releases(){
   let d=tempfile::tempdir().unwrap();let p=d.path().join("tasks.json");
   let lock=lock_instance(&p).unwrap();
   assert!(lock_instance(&p).is_err(),"second writer must not load a stale task snapshot");
   let mut db=Database::default();let mut t=Task::blank();t.title="保留此任务".into();t.assignee="李四".into();db.upsert(t).unwrap();db.save(&p).unwrap();
   drop(lock);
   let _next=lock_instance(&p).unwrap();
   assert_eq!(Database::load(&p).unwrap().tasks[0].assignee,"李四");
 }
}

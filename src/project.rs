//! Local hierarchical project configuration. Copy/paste clones local keys and
//! descendants; inherited values resolve from the destination ancestry.
use crate::{action_button, heading, quiet_button, AUTO_SAVE_DELAY, BG, BLUE, HOVER, LINE, MUTED, RED, SELECT_ROW, TEXT};
use eframe::egui::{self, Align, Align2, Color32, Context, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, TextEdit, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, BTreeSet, HashMap, HashSet}, fs, io::{self, Read, Write}, path::{Path, PathBuf}, time::Instant};

const GLOBAL:u64=0;
const MAX_NODES:usize=10_000;
const MAX_DEPTH:usize=128;
const MAX_TITLE:usize=200;
const MAX_KEY:usize=256;
const MAX_VALUE:usize=64*1024;
const MAX_FILE:usize=64*1024*1024;
const CONTEXT_LIMIT:usize=32*1024;
const REDACTED:&str="[敏感值已隐藏]";

#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
struct Node {
    id:u64,
    parent:Option<u64>,
    name:String,
    #[serde(default)]
    properties:BTreeMap<String,String>,
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
struct Template {
    id:u64, // the template's root node id
    nodes:Vec<Node>,
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
#[serde(default)]
struct ProjectDb {
    schema_version:u32,
    next_id:u64,
    global:BTreeMap<String,String>,
    projects:Vec<Node>,
    // Legacy v1.4.0 template data is retained on disk, never displayed or modified.
    templates:Vec<Template>,
    selected:u64,
    expanded:BTreeSet<u64>,
}
impl Default for ProjectDb {
    fn default()->Self{Self{schema_version:1,next_id:1,global:BTreeMap::new(),projects:vec![],templates:vec![],selected:GLOBAL,expanded:BTreeSet::new()}}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash,Serialize,Deserialize)]
#[allow(dead_code)] // Preserve legacy template-address types for old data validation.
enum Area { Projects, Template(u64) }
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash,Serialize,Deserialize)]
struct Target { area:Area, id:u64 }
impl Target { fn project(id:u64)->Self {Self{area:Area::Projects,id}} }
#[derive(Clone,Debug,PartialEq,Eq)]
struct Effective { key:String, value:String, source:u64 }
fn valid_name(s:&str)->Result<String,String>{
    let s=s.trim();
    if s.is_empty()||s.chars().count()>MAX_TITLE||s.contains(['\0','\r','\n']){return Err("请输入有效名称（1–200 个字符，不含换行）。".into());}
    Ok(s.to_owned())
}
fn valid_key(s:&str)->Result<String,String>{
    let s=s.trim();
    if s.is_empty()||s.chars().count()>MAX_KEY||s.contains(['\0','\r','\n']){return Err("请输入有效键名（1–256 个字符，不含换行）。".into());}
    Ok(s.to_owned())
}
fn valid_value(s:&str)->Result<(),String>{
    if s.len()>MAX_VALUE||s.contains('\0'){Err("值不能超过 64 KB 或包含空字符。".into())}else{Ok(())}
}
fn validate_props(props:&BTreeMap<String,String>)->Result<(),String>{
    for (k,v) in props{if valid_key(k)?!=*k{return Err("键名不能有首尾空格。".into());}valid_value(v)?;}Ok(())
}
fn sensitive(key:&str)->bool{
    let k=key.to_lowercase();
    if k.contains("密码")||k.contains("密钥")||k.contains("私钥")||k.contains("令牌"){return true;}
    let k:String=k.chars().filter(|c|c.is_ascii_alphanumeric()).collect();
    ["password","passwd","passphrase","privatekey","apikey","clientsecret","accesskeysecret","authorization","accesstoken","refreshtoken","authtoken","bearertoken","secret","token"].iter().any(|suffix|k.ends_with(suffix))
}
fn ai_value<'a>(key:&str,value:&'a str)->&'a str{if sensitive(key){REDACTED}else{value}}
impl ProjectDb {
    fn load(path:&Path)->Result<Self,String>{
        let mut file=match fs::File::open(path){Ok(f)=>f,Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(Self::default()),Err(e)=>return Err(e.to_string())};
        let mut bytes=Vec::new();
        Read::by_ref(&mut file).take((MAX_FILE+1) as u64).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        if bytes.len()>MAX_FILE{return Err("项目配置文件超过 64 MB。".into());}
        let mut db:Self=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
        db.validate()?;
        if db.selected!=GLOBAL&&!db.projects.iter().any(|n|n.id==db.selected){db.selected=GLOBAL;}
        let ids:HashSet<_>=db.projects.iter().map(|n|n.id).collect();
        db.expanded.retain(|id|ids.contains(id));
        Ok(db)
    }
    fn save(&self,path:&Path)->Result<(),String>{
        self.validate()?;
        let bytes=serde_json::to_vec_pretty(self).map_err(|e|e.to_string())?;
        if bytes.len()>MAX_FILE{return Err("项目配置文件达到大小限制；请减少内容。".into());}
        let parent=path.parent().ok_or("项目文件目录无效")?;
        fs::create_dir_all(parent).map_err(|e|e.to_string())?;
        let mut tmp=tempfile::NamedTempFile::new_in(parent).map_err(|e|e.to_string())?;
        tmp.write_all(&bytes).map_err(|e|e.to_string())?;
        tmp.as_file().sync_all().map_err(|e|e.to_string())?;
        tmp.persist(path).map_err(|e|e.to_string())?;
        Ok(())
    }
    fn validate(&self)->Result<(),String>{
        if self.schema_version!=1||self.next_id==0||self.node_count()>MAX_NODES{return Err("项目文件版本、ID 或节点数量异常，请保留原文件。".into());}
        validate_props(&self.global)?;
        let mut ids=HashSet::new();
        let mut groups:Vec<(&[Node],Option<u64>)>=vec![(&self.projects,None)];
        groups.extend(self.templates.iter().map(|t|(t.nodes.as_slice(),Some(t.id))));
        let mut template_names=HashSet::new();
        for (nodes,template) in groups{
            let map:HashMap<_,_>=nodes.iter().map(|n|(n.id,n)).collect();
            let mut siblings=HashSet::new();
            if let Some(id)=template{
                let Some(root)=map.get(&id)else{return Err("模板根节点缺失。".into())};
                if root.parent.is_some()||nodes.iter().filter(|n|n.parent.is_none()).count()!=1||!template_names.insert(root.name.as_str()){return Err("模板结构或名称无效。".into());}
            }
            for n in nodes{
                if n.id==GLOBAL||n.id>=self.next_id||!ids.insert(n.id)||valid_name(&n.name)?!=n.name||!siblings.insert((n.parent,n.name.as_str())){
                    return Err("节点 ID 或同级名称无效。".into());
                }
                validate_props(&n.properties)?;
                // The flat representation avoids recursive deserialization and
                // allows explicit checks for cycles and excessively deep trees.
                let mut at=n.parent;let mut depth=1;
                while let Some(id)=at{
                    depth+=1;
                    if depth>MAX_DEPTH{return Err("节点层级超过限制或包含循环。".into());}
                    at=map.get(&id).ok_or("节点上级不存在。")?.parent;
                }
            }
        }
        Ok(())
    }
    fn node_count(&self)->usize{self.projects.len()+self.templates.iter().map(|t|t.nodes.len()).sum::<usize>()}
    fn nodes(&self,area:Area)->&[Node]{match area{Area::Projects=>&self.projects,Area::Template(id)=>self.templates.iter().find(|t|t.id==id).map(|t|t.nodes.as_slice()).unwrap_or(&[])}}
    fn nodes_mut(&mut self,area:Area)->Result<&mut Vec<Node>,String>{match area{Area::Projects=>Ok(&mut self.projects),Area::Template(id)=>self.templates.iter_mut().find(|t|t.id==id).map(|t|&mut t.nodes).ok_or("模板不存在。".into())}}
    fn node(&self,target:Target)->Option<&Node>{self.nodes(target.area).iter().find(|n|n.id==target.id)}
    fn is_global(target:Target)->bool{target==Target::project(GLOBAL)}
    fn exists(&self,target:Target)->bool{Self::is_global(target)||self.node(target).is_some()}
    fn props(&self,target:Target)->Option<&BTreeMap<String,String>>{if Self::is_global(target){Some(&self.global)}else{self.node(target).map(|n|&n.properties)}}
    fn props_mut(&mut self,target:Target)->Result<&mut BTreeMap<String,String>,String>{
        if Self::is_global(target){return Ok(&mut self.global);}
        self.nodes_mut(target.area)?.iter_mut().find(|n|n.id==target.id).map(|n|&mut n.properties).ok_or("节点不存在。".into())
    }
    fn title(&self,target:Target)->&str{if Self::is_global(target){"公共配置"}else{self.node(target).map(|n|n.name.as_str()).unwrap_or("未找到节点")}}
    fn depth(&self,target:Target)->usize{
        let mut depth=0;let mut id=Some(target.id);
        while let Some(i)=id{let Some(n)=self.node(Target{area:target.area,id:i})else{break};depth+=1;id=n.parent;if depth>=MAX_DEPTH{break;}}
        depth
    }
    fn path(&self,target:Target)->String{
        if Self::is_global(target){return "公共配置".into();}
        let mut names=vec![];let mut id=Some(target.id);
        while let Some(i)=id{let Some(n)=self.node(Target{area:target.area,id:i})else{break};names.push(n.name.as_str());id=n.parent;if names.len()>=MAX_DEPTH{break;}}
        names.reverse();names.join(" / ")
    }
    fn alloc(&mut self)->Result<u64,String>{let id=self.next_id;self.next_id=id.checked_add(1).ok_or("项目 ID 上限。")?;Ok(id)}
    fn unique(&self,area:Area,parent:Option<u64>,name:&str,exclude:Option<u64>)->bool{
        !self.nodes(area).iter().any(|n|n.parent==parent&&n.name==name&&Some(n.id)!=exclude)
    }
    fn add(&mut self,area:Area,parent:Option<u64>,name:&str,props:BTreeMap<String,String>)->Result<u64,String>{
        let name=valid_name(name)?;validate_props(&props)?;
        if self.node_count()>=MAX_NODES{return Err("节点数量已达上限。".into());}
        if let Some(parent)=parent{
            let t=Target{area,id:parent};
            if self.node(t).is_none(){return Err("上级节点不存在。".into());}
            if self.depth(t)>=MAX_DEPTH{return Err("节点层级已达上限。".into());}
        }else if area!=Area::Projects{return Err("模板只能有一个根节点。".into());}
        if !self.unique(area,parent,&name,None){return Err("同级节点已经存在这个名称。".into());}
        let id=self.alloc()?;
        self.nodes_mut(area)?.push(Node{id,parent,name,properties:props});
        if area==Area::Projects{self.selected=id;if let Some(p)=parent{self.expanded.insert(p);}}
        Ok(id)
    }
    fn rename(&mut self,target:Target,name:&str)->Result<(),String>{
        let name=valid_name(name)?;
        let n=self.node(target).ok_or("不能重命名公共配置或缺失节点。")?;
        if !self.unique(target.area,n.parent,&name,Some(target.id)){return Err("同级节点已经存在这个名称。".into());}
        self.nodes_mut(target.area)?.iter_mut().find(|n|n.id==target.id).unwrap().name=name;
        Ok(())
    }
    fn descendants(&self,target:Target)->Vec<u64>{
        if Self::is_global(target){return vec![GLOBAL];}
        let nodes=self.nodes(target.area);
        let mut children:HashMap<u64,Vec<u64>>=HashMap::new();
        for n in nodes{if let Some(p)=n.parent{children.entry(p).or_default().push(n.id);}}
        let mut result=Vec::new();let mut stack=vec![target.id];
        while let Some(id)=stack.pop(){result.push(id);if let Some(list)=children.get(&id){stack.extend(list.iter().rev().copied());}}
        result
    }
    fn delete(&mut self,target:Target)->Result<(),String>{
        let parent=self.node(target).ok_or("不能删除公共配置或缺失节点。")?.parent;
        if matches!(target.area,Area::Template(id) if id==target.id){return Err("请通过模板管理删除整个模板。".into());}
        let ids:HashSet<_>=self.descendants(target).into_iter().collect();
        self.nodes_mut(target.area)?.retain(|n|!ids.contains(&n.id));
        if target.area==Area::Projects{
            if ids.contains(&self.selected){self.selected=parent.unwrap_or(GLOBAL);}
            self.expanded.retain(|id|!ids.contains(id));
        }
        Ok(())
    }
    fn effective(&self,target:Target,inherited:bool)->Vec<Effective>{
        let mut all:BTreeMap<String,Effective>=BTreeMap::new();
        let Some(props)=self.props(target)else{return vec![]};
        for (k,v) in props{all.insert(k.clone(),Effective{key:k.clone(),value:v.clone(),source:target.id});}
        if inherited&&!Self::is_global(target){
            let mut at=self.node(target).and_then(|n|n.parent);let mut depth=0;
            while let Some(id)=at{
                let Some(n)=self.node(Target{area:target.area,id})else{break};
                for (k,v) in &n.properties{all.entry(k.clone()).or_insert_with(||Effective{key:k.clone(),value:v.clone(),source:id});}
                at=n.parent;depth+=1;if depth>=MAX_DEPTH{break;}
            }
            if target.area==Area::Projects{
                for (k,v) in &self.global{all.entry(k.clone()).or_insert_with(||Effective{key:k.clone(),value:v.clone(),source:GLOBAL});}
            }
        }
        all.into_values().collect()
    }
    fn override_key(&mut self,target:Target,key:&str)->Result<(),String>{
        let e=self.effective(target,true).into_iter().find(|p|p.key==key&&p.source!=target.id).ok_or("没有可覆盖的继承属性。")?;
        self.props_mut(target)?.insert(e.key,e.value);Ok(())
    }
    fn set_prop(&mut self,target:Target,old:Option<&str>,key:&str,value:&str)->Result<(String,String),String>{
        let key=valid_key(key)?;valid_value(value)?;
        let props=self.props_mut(target)?;
        if Some(key.as_str())!=old&&props.contains_key(&key){return Err("当前节点已经存在这个键。".into());}
        if let Some(old)=old{if old!=key{props.remove(old);}}
        props.insert(key.clone(),value.to_owned());Ok((key,value.to_owned()))
    }
    /// A copy is a detached in-memory snapshot, not a reference to the source
    /// or a system clipboard entry. Secret-bearing local values stay local.
    fn copy_subtree(&self,source:Target)->Result<ProjectClip,String>{
        if source.area!=Area::Projects||!self.exists(source){return Err("请选择有效项目节点。".into());}
        if Self::is_global(source){
            return Ok(ProjectClip{nodes:vec![Node{id:GLOBAL,parent:None,name:"公共配置 - 副本".into(),properties:self.global.clone()}]});
        }
        let mut nodes:Vec<_>=self.descendants(source).into_iter().filter_map(|id|self.node(Target::project(id)).cloned()).collect();
        nodes.first_mut().ok_or("找不到复制节点。")?.parent=None;
        Ok(ProjectClip{nodes})
    }
    fn paste_subtree(&mut self,clip:&ProjectClip,parent:Option<u64>)->Result<u64,String>{
        let root=clip.nodes.first().ok_or("没有已复制的节点。")?;
        if self.node_count()+clip.nodes.len()>MAX_NODES{return Err("节点数量已达上限。".into());}
        let base_depth=if let Some(parent)=parent{
            let target=Target::project(parent);
            if self.node(target).is_none(){return Err("粘贴位置不存在。".into());}
            self.depth(target)
        }else{0};
        let mut remap:HashMap<u64,(u64,usize)>=HashMap::new();
        let mut cloned=Vec::with_capacity(clip.nodes.len());
        let mut root_name=root.name.clone();
        if !self.unique(Area::Projects,parent,&root_name,None){
            let mut seq=1;
            loop{
                let suffix=if seq==1{" - 副本".to_owned()}else{format!(" - 副本 {seq}")};
                let base:String=root.name.chars().take(MAX_TITLE.saturating_sub(suffix.chars().count())).collect();
                root_name=format!("{base}{suffix}");
                if self.unique(Area::Projects,parent,&root_name,None){break;}
                seq+=1;
            }
        }
        for (idx,original) in clip.nodes.iter().enumerate(){
            let (new_parent,depth)=if idx==0{(parent,base_depth+1)}else{
                let (id,depth)=original.parent.and_then(|p|remap.get(&p).copied()).ok_or("复制节点的上级无效。")?;
                (Some(id),depth+1)
            };
            if depth>MAX_DEPTH{return Err("粘贴后节点层级超过限制。".into());}
            let id=self.alloc()?;
            remap.insert(original.id,(id,depth));
            cloned.push(Node{id,parent:new_parent,name:if idx==0{root_name.clone()}else{original.name.clone()},properties:original.properties.clone()});
        }
        let new_root=cloned[0].id;
        if let Some(parent)=parent{self.expanded.insert(parent);}
        if cloned.len()>1{self.expanded.insert(new_root);}
        self.projects.extend(cloned);self.selected=new_root;Ok(new_root)
    }
    fn create_project(&mut self,name:&str)->Result<u64,String>{
        self.add(Area::Projects,None,name,BTreeMap::new())
    }

}

#[derive(Clone,Debug)]
struct ProjectClip {nodes:Vec<Node>}

/// The selected project context is an explicit attachment, not an automatic
/// upload. Secrets identifiable from their key names are masked before AI use.
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub struct ProjectExcerpt{pub id:u64,pub title:String,pub path:String,pub text:String}
fn append_bounded(out:&mut String,s:&str)->bool{
    if out.len()+s.len()<=CONTEXT_LIMIT-100{out.push_str(s);return true;}
    let mut end=(CONTEXT_LIMIT-100).saturating_sub(out.len()).min(s.len());
    while end>0&&!s.is_char_boundary(end){end-=1;}
    out.push_str(&s[..end]);out.push_str("\n[内容已截断；可分节点读取]\n");false
}
fn bounded_path(path:&str)->String{
    let max=4096;
    if path.len()<=max{return path.to_owned();}
    let mut end=max-3;while !path.is_char_boundary(end){end-=1;}
    format!("{}…",&path[..end])
}
fn excerpt(db:&ProjectDb,id:u64)->Option<ProjectExcerpt>{
    let target=Target::project(id);if !db.exists(target){return None;}
    let path=db.path(target);let mut text=String::new();
    let title=db.title(target).to_owned();
    if !append_bounded(&mut text,&format!("项目节点 #{}：{}\n继承顺序：当前节点 > 最近上级 > 公共配置。\n明显的密码、密钥、令牌字段值已遮蔽。\n",id,path)){
        return Some(ProjectExcerpt{id,title,path:bounded_path(&path),text});
    }
    'nodes:for node_id in db.descendants(target){
        let t=Target::project(node_id);
        if !append_bounded(&mut text,&format!("\n[{}] #{}\n",db.path(t),node_id)){break;}
        for p in db.effective(t,true){
            let source=if p.source==node_id{"当前节点".into()}else{db.path(Target::project(p.source))};
            if !append_bounded(&mut text,&format!("{} = {} （来源：{}）\n",p.key,ai_value(&p.key,&p.value),source)){break 'nodes;}
        }
    }
    Some(ProjectExcerpt{id,title,path:bounded_path(&path),text})
}
#[derive(Clone,Debug,Serialize,Deserialize)]
struct PropertyDraft{
    target:Target,saved_key:Option<String>,saved_value:String,key:String,value:String,focus:bool,
}
impl PropertyDraft{
    fn new(target:Target,old:Option<(String,String)>)->Self{
        let (saved_key,saved_value)=old.map(|(k,v)|(Some(k),v)).unwrap_or_default();
        let key=saved_key.clone().unwrap_or_default();let value=saved_value.clone();
        Self{target,saved_key,saved_value,key,value,focus:true}
    }
    fn dirty(&self)->bool{self.key!=self.saved_key.as_deref().unwrap_or("")||self.value!=self.saved_value}
}
#[derive(Clone,Debug,Serialize,Deserialize)]
enum Dialog{
    CreateProject{name:String},
    AddNode{parent:Target,name:String},
    Rename{target:Target,name:String},
    Delete{target:Target},
}
impl Dialog{
    fn recoverable(&self)->bool{!matches!(self,Self::Delete{..})}
    fn valid_target(&self,db:&ProjectDb)->bool{
        match self{
            Self::CreateProject{..}=>true,
            Self::AddNode{parent,..}=>parent.area==Area::Projects&&db.node(*parent).is_some(),
            Self::Rename{target,..}=>target.area==Area::Projects&&db.node(*target).is_some(),
            Self::Delete{..}=>false,
        }
    }
}
#[derive(Clone,Debug,Default,Serialize,Deserialize)]
#[serde(default)]
struct Recovery {
    draft:Option<PropertyDraft>,
    dialog:Option<Dialog>,
}
impl Recovery{
    fn is_empty(&self)->bool{self.draft.is_none()&&self.dialog.is_none()}
    fn path(path:&Path)->PathBuf{path.with_file_name("projects-recovery.json")}
    fn load(path:&Path)->Result<Option<Self>,String>{
        let mut file=match fs::File::open(path){Ok(f)=>f,Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),Err(e)=>return Err(e.to_string())};
        let mut bytes=Vec::new();Read::by_ref(&mut file).take((MAX_FILE+1) as u64).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        if bytes.len()>MAX_FILE{return Err("项目恢复文件超出大小限制。".into());}
        serde_json::from_slice(&bytes).map(Some).map_err(|e|e.to_string())
    }
    fn save(&self,path:&Path)->Result<(),String>{
        if self.is_empty(){
            return match fs::remove_file(path){Ok(())=>Ok(()),Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(()),Err(e)=>Err(e.to_string())};
        }
        let bytes=serde_json::to_vec(self).map_err(|e|e.to_string())?;
        if bytes.len()>MAX_FILE{return Err("未保存的内容过大，无法安全恢复。".into());}
        let parent=path.parent().ok_or("恢复目录无效")?;fs::create_dir_all(parent).map_err(|e|e.to_string())?;
        let mut tmp=tempfile::NamedTempFile::new_in(parent).map_err(|e|e.to_string())?;
        tmp.write_all(&bytes).map_err(|e|e.to_string())?;tmp.as_file().sync_all().map_err(|e|e.to_string())?;
        tmp.persist(path).map_err(|e|e.to_string())?;Ok(())
    }
}
enum TreeAction{Select(Target),Toggle(Target),Add(Target),Rename(Target),Delete(Target),Attach(u64),Copy(Target),Paste(Option<u64>)}
enum PropAction{Edit(String,String),Add,Override(String),Delete(String)}

pub struct ProjectPanel{
    db:ProjectDb,path:PathBuf,load_failed:bool,dirty:bool,next_save:Option<Instant>,error:Option<String>,
    show_inherited:bool,clipboard:Option<ProjectClip>,clipboard_notice:String,paste_press_seen:bool,
    recovery_active:bool,recovery_blocked:bool,update_recovery_written:bool,
    draft:Option<PropertyDraft>,dialog:Option<Dialog>,dialog_error:String,
}
impl ProjectPanel{
    pub fn load(dir:PathBuf)->Self{
        let path=dir.join("projects.json");let (db,load_failed,error)=match ProjectDb::load(&path){Ok(db)=>(db,false,None),Err(e)=>(ProjectDb::default(),true,Some(format!("项目读取失败：{e}")))};
        let mut panel=Self{db,path,load_failed,dirty:false,next_save:None,error,show_inherited:true,clipboard:None,clipboard_notice:String::new(),paste_press_seen:false,recovery_active:false,recovery_blocked:false,update_recovery_written:false,draft:None,dialog:None,dialog_error:String::new()};
        match Recovery::load(&Recovery::path(&panel.path)){
            Ok(Some(mut recovery))=>{
                if load_failed||recovery.draft.as_ref().is_some_and(|d|d.target.area!=Area::Projects||!panel.db.exists(d.target))
                    ||recovery.dialog.as_ref().is_some_and(|d|!d.valid_target(&panel.db)){
                    panel.recovery_blocked=true;
                    panel.error=Some("项目恢复文件与现有节点不匹配，已保留原文件，暂不覆盖。".into());
                }else{
                    if let Some(d)=recovery.draft.as_mut(){
                        d.focus=true;panel.db.selected=d.target.id;
                        let mut parent=panel.db.node(d.target).and_then(|n|n.parent);
                        while let Some(id)=parent{panel.db.expanded.insert(id);parent=panel.db.node(Target::project(id)).and_then(|n|n.parent);}
                    }
                    panel.draft=recovery.draft;panel.dialog=recovery.dialog;panel.recovery_active=true;
                    panel.error=Some("已恢复更新前尚未保存的项目编辑。".into());
                }
            }
            Ok(None)=>{},
            Err(e)=>{panel.recovery_blocked=true;panel.error=Some(format!("项目恢复文件读取失败，已保留原文件：{e}"));}
        }
        panel
    }
    #[cfg(test)]
    pub fn empty(dir:PathBuf)->Self{Self::load(dir)}
    fn mark_dirty(&mut self,now:Instant){self.dirty=true;self.next_save=Some(now+AUTO_SAVE_DELAY);self.error=None;}
    fn observe_draft(&mut self){self.next_save=Some(Instant::now()+AUTO_SAVE_DELAY);self.error=None;}
    pub fn flush(&mut self)->bool{
        let draft_dirty=self.draft.as_ref().is_some_and(PropertyDraft::dirty);
        if !self.dirty&&!draft_dirty{return true;}
        if self.load_failed{return false;}
        self.next_save=None;
        let mut next=self.db.clone();let mut saved=None;
        if let Some(d)=self.draft.as_ref().filter(|d|d.dirty()){
            match next.set_prop(d.target,d.saved_key.as_deref(),&d.key,&d.value){
                Ok(pair)=>saved=Some(pair),Err(e)=>{self.error=Some(e);return false;}
            }
        }
        match next.save(&self.path){
            Ok(())=>{self.db=next;self.dirty=false;self.error=None;
                if let (Some(d),Some((key,value)))=(&mut self.draft,saved){d.key=key.clone();d.saved_key=Some(key);d.saved_value=value;}
                if self.recovery_active&&self.dialog.is_none(){self.sync_recovery()}else{true}
            }
            Err(e)=>{self.error=Some(format!("项目保存失败：{e}"));false}
        }
    }
    pub fn auto_save(&mut self,ctx:&Context,now:Instant){
        if let Some(at)=self.next_save{if now>=at{self.flush();ctx.request_repaint();}else{ctx.request_repaint_after(at-now);}}
    }
    pub fn can_leave(&mut self)->bool{self.dialog.is_none()&&self.flush()}
    fn recovery_snapshot(&self)->Recovery{
        Recovery{draft:self.draft.clone().filter(PropertyDraft::dirty),dialog:self.dialog.clone().filter(Dialog::recoverable)}
    }
    fn sync_recovery(&mut self)->bool{
        let snapshot=self.recovery_snapshot();
        if self.recovery_blocked{
            if snapshot.is_empty(){return true;}
            self.error=Some("已有无法读取的项目恢复文件，为避免覆盖，暂不能安全重启。".into());return false;
        }
        if !self.recovery_active&&snapshot.is_empty(){return true;}
        let empty=snapshot.is_empty();
        match snapshot.save(&Recovery::path(&self.path)){
            Ok(())=>{self.recovery_active=!empty;true}
            Err(e)=>{self.error=Some(format!("项目恢复保存失败：{e}"));false}
        }
    }
    pub fn has_pending_recovery(&self)->bool{self.recovery_active}
    /// Flush valid edits; preserve invalid or partially entered text in a local
    /// atomic recovery file. A pending deletion confirmation is always canceled.
    pub fn prepare_update_restart(&mut self)->bool{
        if matches!(self.dialog,Some(Dialog::Delete{..})){self.dialog=None;self.dialog_error.clear();}
        let existed=self.recovery_active;
        let saved=self.flush();
        if !saved&&self.recovery_snapshot().is_empty(){return false;}
        let ok=self.sync_recovery();
        if ok&&!existed&&self.recovery_active{self.update_recovery_written=true;}
        ok
    }
    /// A failed updater launch leaves the existing editor untouched. Remove
    /// only the temporary recovery sidecar produced by this restart attempt;
    /// a sidecar restored from an older run remains protected.
    pub fn cancel_update_restart(&mut self)->bool{
        if !self.update_recovery_written{return true;}
        match Recovery::default().save(&Recovery::path(&self.path)){
            Ok(())=>{self.update_recovery_written=false;self.recovery_active=false;true}
            Err(e)=>{self.error=Some(format!("取消重启后无法清理项目恢复文件：{e}"));false}
        }
    }
    fn commit(&mut self,next:ProjectDb)->Result<(),String>{
        if self.load_failed{return Err("项目文件读取失败，为保护原文件已禁止写入。".into());}
        next.save(&self.path).map_err(|e|format!("项目保存失败：{e}"))?;
        self.db=next;self.dirty=false;self.next_save=None;self.error=None;Ok(())
    }
    fn begin_dialog(&mut self,dialog:Dialog){
        if self.dialog.is_none()&&!self.load_failed&&self.flush(){self.dialog=Some(dialog);self.dialog_error.clear();}
    }
    pub fn new_project(&mut self){self.begin_dialog(Dialog::CreateProject{name:String::new()});}
    fn selected(&self,_area:Area)->Target{Target::project(self.db.selected)}
    fn select(&mut self,target:Target){
        if target.area!=Area::Projects||!self.db.exists(target)||!self.flush(){return;}
        if self.draft.as_ref().is_some_and(|d|d.target!=target){self.draft=None;}
        if self.db.selected!=target.id{self.db.selected=target.id;self.mark_dirty(Instant::now());}
    }
    fn expand(&mut self,t:Target){
        if !self.db.expanded.remove(&t.id){self.db.expanded.insert(t.id);}self.mark_dirty(Instant::now());
    }
    fn copy_node(&mut self,target:Target){
        if !self.flush()||self.load_failed{return;}
        match self.db.copy_subtree(target){
            Ok(clip)=>{self.clipboard_notice=format!("已复制 {} 个节点",clip.nodes.len());self.clipboard=Some(clip);}
            Err(e)=>self.error=Some(e),
        }
    }
    fn paste_node(&mut self,parent:Option<u64>){
        if !self.flush()||self.load_failed{return;}
        let Some(clip)=self.clipboard.as_ref()else{return;};
        let mut next=self.db.clone();
        match next.paste_subtree(clip,parent).and_then(|id|self.commit(next).map(|_|id)){
            Ok(id)=>{self.draft=None;self.clipboard_notice=format!("已粘贴：{}",self.db.title(Target::project(id)));}
            Err(e)=>self.error=Some(e),
        }
    }
    fn tree_action(&mut self,a:TreeAction)->Option<ProjectExcerpt>{
        match a{
            TreeAction::Select(t)=>self.select(t),
            TreeAction::Toggle(t)=>self.expand(t),
            TreeAction::Add(t)=>self.begin_dialog(Dialog::AddNode{parent:t,name:String::new()}),
            TreeAction::Rename(t)=>self.begin_dialog(Dialog::Rename{target:t,name:self.db.title(t).to_owned()}),
            TreeAction::Delete(t)=>self.begin_dialog(Dialog::Delete{target:t}),
            TreeAction::Attach(id)=>{if self.flush(){self.select(Target::project(id));return excerpt(&self.db,id);}}
            TreeAction::Copy(t)=>self.copy_node(t),
            TreeAction::Paste(parent)=>self.paste_node(parent),
        }
        None
    }
    fn prop_action(&mut self,target:Target,a:PropAction){
        if self.load_failed||!self.flush(){return;}
        match a{
            PropAction::Edit(k,v)=>self.draft=Some(PropertyDraft::new(target,Some((k,v)))),
            PropAction::Add=>self.draft=Some(PropertyDraft::new(target,None)),
            PropAction::Override(k)=>{
                let mut next=self.db.clone();
                let res=next.override_key(target,&k).and_then(|_|self.commit(next));
                match res{Ok(())=>{if let Some(v)=self.db.props(target).and_then(|p|p.get(&k)).cloned(){self.draft=Some(PropertyDraft::new(target,Some((k,v))));}},Err(e)=>self.error=Some(e)}
            }
            PropAction::Delete(k)=>{
                let mut next=self.db.clone();
                let res=next.props_mut(target).map(|p|{p.remove(&k);}).and_then(|_|self.commit(next));
                match res{Ok(())=>{if self.draft.as_ref().is_some_and(|d|d.target==target&&d.saved_key.as_deref()==Some(&k)){self.draft=None;}},Err(e)=>self.error=Some(e)}
            }
        }
    }
    pub fn agent_list(&mut self,query:&str)->Result<Value,String>{
        if self.load_failed||!self.flush(){return Err("项目尚未成功保存或无法读取。".into());}
        let query=query.trim().to_lowercase();
        let mut items=vec![];let mut total=0;let mut budget=CONTEXT_LIMIT;
        let mut targets=vec![Target::project(GLOBAL)];
        targets.extend(self.db.projects.iter().map(|n|Target::project(n.id)));
        for t in targets{
            let path=self.db.path(t);let name=self.db.title(t);
            if !query.is_empty()&&!path.to_lowercase().contains(&query){continue;}
            total+=1;
            let item=json!({"id":t.id,"title":name,"path":path,"parent":self.db.node(t).and_then(|n|n.parent)});
            let bytes=item.to_string().len();
            if items.len()<200&&bytes<=budget{items.push(item);budget-=bytes;}
        }
        Ok(json!({"total":total,"truncated":items.len()<total,"projects":items}))
    }
    pub fn agent_read(&mut self,id:u64)->Result<Value,String>{
        if self.load_failed||!self.flush(){return Err("项目尚未成功保存或无法读取。".into());}
        let t=Target::project(id);if !self.db.exists(t){return Err("项目节点不存在。".into());}
        let mut budget=CONTEXT_LIMIT;let mut properties=Vec::new();let mut children=Vec::new();let mut truncated=false;
        for p in self.db.effective(t,true){
            let source=if p.source==id{"当前节点".into()}else{self.db.path(Target::project(p.source))};
            let item=json!({"key":p.key,"value":ai_value(&p.key,&p.value),"source":source,"source_id":p.source,"inherited":p.source!=id,"redacted":sensitive(&p.key)});
            let cost=item.to_string().len();if cost>budget{truncated=true;break;}budget-=cost;properties.push(item);
        }
        if id!=GLOBAL{for n in self.db.projects.iter().filter(|n|n.parent==Some(id)){
            let item=json!({"id":n.id,"title":n.name});let cost=item.to_string().len();if cost>budget||children.len()>=200{truncated=true;break;}budget-=cost;children.push(item);
        }}
        Ok(json!({"id":id,"title":self.db.title(t),"path":bounded_path(&self.db.path(t)),"properties":properties,"children":children,"redaction":"明显的密码、密钥、令牌字段值已遮蔽","truncated":truncated}))
    }
    pub fn agent_write(&mut self,id:Option<u64>,parent:Option<u64>,title:Option<String>,properties:Option<BTreeMap<String,String>>)->Result<Value,String>{
        if self.load_failed||!self.can_leave(){return Err("请先完成项目编辑。".into());}
        let mut next=self.db.clone();let props=properties.unwrap_or_default();
        if props.len()>200{return Err("单次修改最多 200 个键。".into());}
        validate_props(&props)?;
        if props.iter().any(|(k,v)|sensitive(k)&&v==REDACTED){return Err("不能以脱敏占位符替换密钥值。".into());}
        let id=if let Some(id)=id{
            if parent.is_some(){return Err("修改已有节点不支持移动上级。".into());}
            let t=Target::project(id);
            if let Some(name)=title{next.rename(t,&name)?;}
            next.props_mut(t)?.extend(props);id
        }else{
            next.add(Area::Projects,parent,&title.ok_or("创建节点需要名称。")?,props)?
        };
        self.commit(next)?;self.draft=None;
        Ok(json!({"id":id,"title":self.db.title(Target::project(id)),"path":bounded_path(&self.db.path(Target::project(id))),"saved":true}))
    }
    fn status(&self,ui:&mut egui::Ui){
        if let Some(e)=&self.error{ui.label(RichText::new(e).size(12.).color(RED));}
        else{ui.label(RichText::new(if self.dirty||self.draft.as_ref().is_some_and(PropertyDraft::dirty){"自动保存中…"}else{"已自动保存"}).size(12.).color(MUTED));}
    }
    fn draw_tree(&self,ui:&mut egui::Ui,area:Area,max_height:f32)->Option<TreeAction>{
        let mut action=None;let selected=self.selected(area);let expanded=&self.db.expanded;
        let nodes=self.db.nodes(area);
        let mut children:HashMap<Option<u64>,Vec<&Node>>=HashMap::new();
        for n in nodes{children.entry(n.parent).or_default().push(n);}
        let mut stack:Vec<_>=children.get(&None).into_iter().flat_map(|v|v.iter().rev().map(|n|(*n,0_usize))).collect();
        egui::ScrollArea::vertical().id_salt(("project-tree-scroll",area)).auto_shrink([false,true]).max_height(max_height.max(60.)).show(ui,|ui|{
            if area==Area::Projects{
                if let Some(a)=tree_row(ui,Target::project(GLOBAL),"公共配置",0,false,false,selected.id==GLOBAL,self.load_failed,self.clipboard.is_some(),None){action=Some(a);}
            }
            while let Some((n,depth))=stack.pop(){
                let has_children=children.get(&Some(n.id)).is_some_and(|v|!v.is_empty());
                let open=expanded.contains(&n.id);let target=Target{area,id:n.id};
                if let Some(a)=tree_row(ui,target,&n.name,depth,has_children,open,selected==target,self.load_failed,self.clipboard.is_some(),n.parent){action=Some(a);}
                if open{if let Some(v)=children.get(&Some(n.id)){stack.extend(v.iter().rev().map(|n|(*n,depth+1)));}}
            }
        });
        action
    }
    fn project_tree_ui(&mut self,ui:&mut egui::Ui,max_height:f32)->Option<ProjectExcerpt>{
        let mut create=false;let mut paste_root=false;
        ui.horizontal(|ui|{
            ui.label(RichText::new("项目").font(heading(15.)).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                create=ui.add_enabled(!self.load_failed,quiet_button("＋")).on_hover_text("新建项目").clicked();
                if self.clipboard.is_some(){paste_root=ui.add_enabled(!self.load_failed,quiet_button("粘贴")).on_hover_text("粘贴为顶级项目").clicked();}
            });
        });
        ui.separator();
        if create{self.new_project();}
        if paste_root{self.paste_node(None);}
        if !self.clipboard_notice.is_empty(){ui.label(RichText::new(&self.clipboard_notice).size(11.).color(MUTED));}
        let action=self.draw_tree(ui,Area::Projects,max_height-60.);
        action.and_then(|a|self.tree_action(a))
    }
    fn details_ui(&mut self,ui:&mut egui::Ui,target:Target,max_height:f32){
        if !self.db.exists(target){ui.label("请选择项目节点");return;}
        let title=self.db.path(target);
        ui.horizontal_wrapped(|ui|{
            ui.label(RichText::new(title).font(heading(16.)).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|self.status(ui));
        });
        ui.separator();ui.add_space(5.);
        let mut add=false;
        ui.horizontal_wrapped(|ui|{
            add=ui.add_enabled(!self.load_failed,action_button("＋ 新建键值")).clicked();
            if !ProjectDb::is_global(target){ui.checkbox(&mut self.show_inherited,"显示继承属性");}
            if self.error.is_some()&&ui.add(quiet_button("重试保存")).clicked(){self.flush();}
        });
        if add{self.prop_action(target,PropAction::Add);}
        ui.add_space(7.);
        let props=self.db.effective(target,self.show_inherited);
        let editor_open=self.draft.as_ref().is_some_and(|d|d.target==target);
        let table_height=(max_height-95.-if editor_open{185.}else{0.}).clamp(70.,900.);
        if let Some(a)=property_table(ui,&self.db,target,&props,table_height,self.load_failed){self.prop_action(target,a);}
        if self.draft.as_ref().is_some_and(|d|d.target==target){self.draw_draft(ui,target);}
        ui.add_space(7.);
        ui.label(RichText::new(if ProjectDb::is_global(target){"公共配置 · 所有项目默认继承"}else{"当前节点 > 最近上级 > 公共配置"}).size(12.).color(MUTED));
    }
    fn draw_draft(&mut self,ui:&mut egui::Ui,target:Target){
        let mut changed=false;let mut finish=false;let mut discard=false;
        let Some(d)=self.draft.as_mut().filter(|d|d.target==target)else{return;};
        Frame::new().fill(BG).stroke(Stroke::new(1_f32,LINE)).corner_radius(5).inner_margin(egui::Margin::same(9)).show(ui,|ui|{
            ui.horizontal(|ui|{
                ui.label(RichText::new(if d.saved_key.is_some(){"编辑键值"}else{"新建键值"}).font(heading(13.)));
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    finish=ui.add(quiet_button("完成")).clicked();
                    if d.dirty(){discard=ui.add(quiet_button("放弃未保存修改")).clicked();}
                });
            });
            ui.label(RichText::new("名称").size(12.).color(MUTED));
            let response=ui.add(TextEdit::singleline(&mut d.key).id_salt(("project-property-key",target)).desired_width(f32::INFINITY).hint_text("键名"));
            if d.focus{
                if d.saved_key.is_none(){response.request_focus();}
                let mut state=TextEdit::load_state(ui.ctx(),response.id).unwrap_or_default();
                let c=egui::text::CCursor::new(d.key.chars().count());state.cursor.set_char_range(Some(egui::text::CCursorRange::two(c,c)));state.store(ui.ctx(),response.id);
            }
            changed|=response.changed();
            ui.label(RichText::new("值").size(12.).color(MUTED));
            let value=ui.add(TextEdit::multiline(&mut d.value).id_salt(("project-property-value",target)).desired_width(f32::INFINITY).desired_rows(2).hint_text("值"));
            if d.focus&&d.saved_key.is_some(){value.request_focus();}d.focus=false;
            changed|=value.changed();
        });
        if changed{self.observe_draft();}
        if discard{self.draft=None;if self.dirty{self.next_save=Some(Instant::now()+AUTO_SAVE_DELAY);}else{self.next_save=None;}self.error=None;if self.recovery_active{self.sync_recovery();}}
        else if finish&&self.flush(){self.draft=None;if self.recovery_active{self.sync_recovery();}}
    }
    pub fn show(&mut self,ui:&mut egui::Ui)->Option<ProjectExcerpt>{
        let mut attached=None;
        let total=ui.available_size();let width=total.x;let height=total.y;
        if width>=400.{
            let max=(width-230.).min(320.).max(140.);
            egui::SidePanel::left("project-inner-tree").default_width(195_f32.min(max)).min_width(132.).max_width(max).resizable(true)
                .frame(Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(8,9))).show_separator_line(true)
                .show_inside(ui,|ui|{attached=self.project_tree_ui(ui,ui.available_height());});
            Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(13,9)).show(ui,|ui|{
                let t=self.selected(Area::Projects);self.details_ui(ui,t,height);
            });
        }else{
            Frame::new().fill(BG).inner_margin(egui::Margin::same(6)).show(ui,|ui|{attached=self.project_tree_ui(ui,(height*0.32).clamp(110.,190.));});
            ui.separator();
            let t=self.selected(Area::Projects);self.details_ui(ui,t,ui.available_height());
        }
        // Shortcuts belong only to the focused tree row, never a chat composer,
        // property TextEdit, another module, or settings dialog.
        let t=self.selected(Area::Projects);
        let focus=ui.ctx().memory(|m|m.focused());
        // egui-winit returns early on clipboard shortcut presses. Ctrl+V
        // with an empty OS clipboard emits no Paste event, but releases still
        // arrive as Key events. Use that release as fallback, and suppress it
        // if the corresponding press/Paste was already handled.
        let focused=attached.is_none()&&self.dialog.is_none()&&focus==Some(row_id(t));
        let mut seen=self.paste_press_seen;
        let (attach,copy,paste)=ui.input_mut(|i|{
            let mut attach=false;let mut copy=false;let mut paste=false;
            i.events.retain(|ev|{
                if let egui::Event::Key{key:egui::Key::V,pressed:false,modifiers,..}=ev{
                    if focused&&modifiers.matches_exact(egui::Modifiers::CTRL)&&!seen{paste=true;}
                    seen=false;
                    return !focused;
                }
                if !focused{return true;}
                if let egui::Event::Key{key,pressed:true,repeat,modifiers,..}=ev{
                    if modifiers.matches_exact(egui::Modifiers::CTRL){
                        match key{
                            egui::Key::Q=>{attach|=!*repeat;return false;}
                            egui::Key::C=>{copy|=!*repeat;return false;}
                            egui::Key::V=>{paste|=!*repeat;seen=true;return false;}
                            _=>{}
                        }
                    }
                }
                match ev{egui::Event::Copy=>{copy=true;false},egui::Event::Paste(_)=>{paste=true;seen=true;false},_=>true}
            });(attach,copy,paste)
        });
        self.paste_press_seen=seen;
        if attach&&self.flush(){attached=excerpt(&self.db,t.id);}
        if copy{self.copy_node(t);}
        if paste{self.paste_node((t.id!=GLOBAL).then_some(t.id));}
        self.show_dialog(ui.ctx());
        attached
    }
    fn show_dialog(&mut self,ctx:&Context){
        let Some(mut dialog)=self.dialog.take()else{return;};
        let title=match &dialog{
            Dialog::CreateProject{..}=>"新建项目",Dialog::AddNode{..}=>"新建子节点",Dialog::Rename{..}=>"重命名节点",Dialog::Delete{..}=>"删除节点",
        };
        let mut open=true;let mut cancel=false;let mut submit=false;
        egui::Window::new(title).id(egui::Id::new("project-dialog")).open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER,Vec2::ZERO).default_width(400.).show(ctx,|ui|{
            ui.set_min_width(360.);
            match &mut dialog{
                Dialog::CreateProject{name}=>{
                    ui.label("项目名称");ui.add(TextEdit::singleline(name).desired_width(360.).hint_text("例如：订单服务"));
                }
                Dialog::AddNode{parent,name}=>{
                    ui.label(RichText::new(format!("上级：{}",self.db.path(*parent))).size(12.).color(MUTED));
                    ui.label("节点名称");ui.add(TextEdit::singleline(name).desired_width(360.));
                }
                Dialog::Rename{name,..}=>{ui.label("名称");ui.add(TextEdit::singleline(name).desired_width(360.));}
                Dialog::Delete{target}=>{
                    ui.label(format!("永久删除「{}」？",self.db.path(*target)));ui.label(RichText::new(format!("将删除该节点及全部 {} 个节点（含子节点）和本地键值。",self.db.descendants(*target).len())).color(MUTED));
                }
            }
            if !self.dialog_error.is_empty(){ui.label(RichText::new(&self.dialog_error).color(RED));}
            ui.add_space(10.);ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                submit=ui.add(action_button(match &dialog{Dialog::CreateProject{..}=>"创建项目",Dialog::Delete{..}=>"确认删除",Dialog::Rename{..}=>"确定",Dialog::AddNode{..}=>"创建节点"})).clicked();
                cancel=ui.button("取消").clicked();
            });
        });
        if submit&&!self.load_failed{
            // Keep dialog visible to the recovery lifecycle until submission succeeds.
            self.dialog=Some(dialog.clone());
            match self.apply_dialog(&dialog){
                Ok(())=>{self.dialog=None;self.dialog_error.clear();if self.recovery_active{self.sync_recovery();}return;}
                Err(e)=>self.dialog_error=e
            }
        }
        if open&&!cancel{self.dialog=Some(dialog);}else{self.dialog=None;self.dialog_error.clear();if self.recovery_active{self.sync_recovery();}}
    }
    fn apply_dialog(&mut self,dialog:&Dialog)->Result<(),String>{
        if !self.flush(){return Err("请先完成当前键值编辑。".into());}
        let mut next=self.db.clone();
        match dialog{
            Dialog::CreateProject{name}=>{next.create_project(name)?;}
            Dialog::AddNode{parent,name}=>{next.add(parent.area,Some(parent.id),name,BTreeMap::new())?;}
            Dialog::Rename{target,name}=>{next.rename(*target,name)?;}
            Dialog::Delete{target}=>{next.delete(*target)?;}
        }
        self.commit(next)?;self.draft=None;Ok(())
    }

}

fn row_id(t:Target)->egui::Id{egui::Id::new(("project-tree-row",t))}
fn tree_row(ui:&mut egui::Ui,t:Target,title:&str,depth:usize,has_children:bool,open:bool,selected:bool,read_only:bool,has_clip:bool,parent:Option<u64>)->Option<TreeAction>{
    let width=ui.available_width().max(40.);let (r,_)=ui.allocate_exact_size(Vec2::new(width,31.),Sense::hover());
    let indent=(depth as f32*16.).min((width-78.).max(0.));
    let chevron=Rect::from_min_size(r.left_top()+Vec2::new(indent+2.,0.),Vec2::new(17.,31.));
    let content=Rect::from_min_max(egui::pos2(chevron.right(),r.top()),r.right_bottom());
    let response=ui.interact(content,row_id(t),Sense::click());
    let arrow=has_children.then(||ui.interact(chevron,row_id(t).with("expand"),Sense::click()));
    let p=ui.painter();
    if selected||response.hovered()||arrow.as_ref().is_some_and(|a|a.hovered()){
        p.rect_filled(r,5.,if selected{SELECT_ROW}else{HOVER});
    }
    if has_children{
        let c=chevron.center();let stroke=Stroke::new(1.3_f32,TEXT);
        if open{p.line_segment([c+Vec2::new(-4.,-2.),c+Vec2::new(0.,2.)],stroke);p.line_segment([c+Vec2::new(0.,2.),c+Vec2::new(4.,-2.)],stroke);}
        else{p.line_segment([c+Vec2::new(-2.,-4.),c+Vec2::new(2.,0.)],stroke);p.line_segment([c+Vec2::new(2.,0.),c+Vec2::new(-2.,4.)],stroke);}
    }
    let c=content.left_center()+Vec2::new(10.,0.);let stroke=Stroke::new(1.25_f32,Color32::from_rgb(195,137,54));
    // A small vector folder icon rather than depending on emoji/font glyphs.
    p.rect_filled(Rect::from_center_size(c+Vec2::new(0.,1.),Vec2::new(16.,11.)),2.,Color32::from_rgb(255,243,217));
    p.rect_stroke(Rect::from_center_size(c+Vec2::new(0.,1.),Vec2::new(16.,11.)),2.,stroke,egui::StrokeKind::Inside);
    p.line_segment([c+Vec2::new(-7.,-5.),c+Vec2::new(-7.,-7.)],stroke);p.line_segment([c+Vec2::new(-7.,-7.),c+Vec2::new(-1.,-7.)],stroke);p.line_segment([c+Vec2::new(-1.,-7.),c+Vec2::new(1.,-4.)],stroke);
    let title_rect=Rect::from_min_max(content.min+Vec2::new(24.,0.),content.max);
    p.with_clip_rect(title_rect).text(title_rect.left_center(),Align2::LEFT_CENTER,title,if selected{heading(13.)}else{FontId::proportional(13.)},if selected{BLUE}else{TEXT});
    let mut action=None;
    if arrow.as_ref().is_some_and(|a|a.clicked()){action=Some(TreeAction::Toggle(t));}
    else if response.clicked(){response.request_focus();action=Some(TreeAction::Select(t));}
    response.clone().context_menu(|ui|{
        if t.area==Area::Projects&&ui.add(egui::Button::new("添加到 AI").shortcut_text("Ctrl+Q")).clicked(){action=Some(TreeAction::Attach(t.id));ui.close_menu();}
        ui.separator();
        if ui.add_enabled(!read_only,egui::Button::new("复制节点").shortcut_text("Ctrl+C")).clicked(){action=Some(TreeAction::Copy(t));ui.close_menu();}
        let is_global=ProjectDb::is_global(t);
        if ui.add_enabled(!read_only&&has_clip,egui::Button::new(if is_global{"粘贴为顶级项目"}else{"粘贴为子节点"}).shortcut_text("Ctrl+V")).clicked(){action=Some(TreeAction::Paste((!is_global).then_some(t.id)));ui.close_menu();}
        if !is_global&&ui.add_enabled(!read_only&&has_clip,egui::Button::new("粘贴为同级节点")).clicked(){action=Some(TreeAction::Paste(parent));ui.close_menu();}
        ui.separator();
        if !ProjectDb::is_global(t){
            if ui.add_enabled(!read_only,egui::Button::new("新建子节点")).clicked(){action=Some(TreeAction::Add(t));ui.close_menu();}
            if ui.add_enabled(!read_only,egui::Button::new("重命名")).clicked(){action=Some(TreeAction::Rename(t));ui.close_menu();}
            if ui.add_enabled(!read_only,egui::Button::new("删除节点")).clicked(){action=Some(TreeAction::Delete(t));ui.close_menu();}
        }
    });
    response.on_hover_text(title);action
}
fn clipped_text(ui:&egui::Ui,r:Rect,text:&str,color:Color32,font:FontId){
    if r.width()>0.{ui.painter().with_clip_rect(r).text(r.left_center(),Align2::LEFT_CENTER,text,font,color);}
}
fn property_table(ui:&mut egui::Ui,db:&ProjectDb,t:Target,props:&[Effective],max_height:f32,read_only:bool)->Option<PropAction>{
    let mut action=None;
    Frame::new().stroke(Stroke::new(1_f32,LINE)).corner_radius(5).show(ui,|ui|{
        let width=ui.available_width().max(70.);let compact=width<320.;
        let key_w=(width*0.28).max(60.);let value_w=(width*0.42).max(74.);let source_x=(key_w+value_w).min(width-55.);
        if !compact{
            let (r,_)=ui.allocate_exact_size(Vec2::new(width,30.),Sense::hover());let p=ui.painter();
            p.rect_filled(r,3.,BG);
            for (x,name) in [(8.,"名称"),(key_w+6.,"值"),(source_x+4.,"来源")]{
                p.text(r.left_center()+Vec2::new(x,0.),Align2::LEFT_CENTER,name,heading(12.),TEXT);
            }
        }
        egui::ScrollArea::vertical().id_salt(("property-table",t)).max_height(max_height).auto_shrink([false,true]).show(ui,|ui|{
            if props.is_empty(){
                ui.add_space(16.);ui.vertical_centered(|ui|{ui.label(RichText::new("暂无键值，点击上方新建。").color(MUTED).size(13.));});ui.add_space(16.);
            }
            for prop in props{
                let own=prop.source==t.id;let source=if own{"当前节点"}else{db.title(Target{area:t.area,id:prop.source})};
                let row_height=if compact{65.}else{38.};
                let (r,_)=ui.allocate_exact_size(Vec2::new(width,row_height),Sense::hover());
                let act_rect=if compact{Rect::from_min_max(egui::pos2(r.right()-48.,r.bottom()-27.),r.right_bottom()-Vec2::new(3.,3.))}
                    else{Rect::from_min_max(egui::pos2(r.right()-43.,r.top()+4.),r.right_bottom()-Vec2::new(3.,4.))};
                let main_rect=Rect::from_min_max(r.min,egui::pos2(if compact{r.right()}else{act_rect.left()},if compact{act_rect.top()}else{r.bottom()}));
                let response=ui.interact(main_rect,ui.id().with((t,&prop.key,"prop")),if own&&!read_only{Sense::click()}else{Sense::hover()});
                let action_button_response=ui.interact(act_rect,ui.id().with((t,&prop.key,"prop-action")),if read_only{Sense::hover()}else{Sense::click()});
                let p=ui.painter();
                if response.hovered()||action_button_response.hovered(){p.rect_filled(r,0.,HOVER);}
                let key_color=if own{TEXT}else{MUTED};let value_color=if own{TEXT}else{MUTED};
                let display_value=prop.value.replace(['\r','\n']," ");let font=FontId::proportional(13.);
                if compact{
                    let top=Rect::from_min_size(r.min+Vec2::new(8.,4.),Vec2::new(width-16.,20.));
                    clipped_text(ui,top,&prop.key,key_color,heading(13.));
                    clipped_text(ui,top.translate(Vec2::new(0.,20.)),&display_value,value_color,font.clone());
                    let src=Rect::from_min_max(egui::pos2(r.left()+8.,r.bottom()-24.),egui::pos2(act_rect.left()-5.,r.bottom()-3.));
                    clipped_text(ui,src,source,MUTED,FontId::proportional(11.));
                }else{
                    clipped_text(ui,Rect::from_min_max(r.min+Vec2::new(8.,0.),egui::pos2(r.left()+key_w-5.,r.bottom())),&prop.key,key_color,font.clone());
                    clipped_text(ui,Rect::from_min_max(r.min+Vec2::new(key_w+6.,0.),egui::pos2(r.left()+source_x-5.,r.bottom())),&display_value,value_color,font.clone());
                    let src=Rect::from_min_max(egui::pos2(r.left()+source_x+4.,r.top()+9.),egui::pos2(act_rect.left()-3.,r.bottom()-9.));
                    if src.width()>15.{p.rect_filled(src,4.,BG);clipped_text(ui,src.shrink2(Vec2::new(3.,0.)),source,MUTED,FontId::proportional(11.));}
                    p.line_segment([r.left_top()+Vec2::new(key_w,0.),r.left_bottom()+Vec2::new(key_w,0.)],Stroke::new(1_f32,LINE));
                    p.line_segment([r.left_top()+Vec2::new(source_x,0.),r.left_bottom()+Vec2::new(source_x,0.)],Stroke::new(1_f32,LINE));
                }
                if !read_only{
                    p.text(act_rect.center(),Align2::CENTER_CENTER,if own{"删除"}else{"覆盖"},FontId::proportional(12.),if own{RED}else{BLUE});
                    if action_button_response.clicked(){action=Some(if own{PropAction::Delete(prop.key.clone())}else{PropAction::Override(prop.key.clone())});}
                    else if own&&response.clicked(){action=Some(PropAction::Edit(prop.key.clone(),prop.value.clone()));}
                }
                let hint=if own{"点击编辑本地键值".to_owned()}else{format!("继承自：{}；点击覆盖创建本地键值。",db.path(Target{area:t.area,id:prop.source}))};
                response.on_hover_text(hint);
                p.line_segment([r.left_bottom(),r.right_bottom()],Stroke::new(1_f32,LINE));
            }
        });
    });action
}

#[cfg(test)]
mod tests{
    use super::*;
    fn props(pairs:&[(&str,&str)])->BTreeMap<String,String>{pairs.iter().map(|(k,v)|(k.to_string(),v.to_string())).collect()}
    fn key(db:&ProjectDb,t:Target,name:&str)->Effective{db.effective(t,true).into_iter().find(|p|p.key==name).unwrap()}
    #[test]
    fn nearest_inheritance_override_reset_global(){
        let mut db=ProjectDb::default();db.global=props(&[("redis","127.0.0.1"),("timeout","30s"),("region","local")]);
        let p=db.add(Area::Projects,None,"短信平台",props(&[("timeout","60s"),("部署目录","/opt/sms")])).unwrap();
        let env=db.add(Area::Projects,Some(p),"测试环境",props(&[("database","sms_test")])).unwrap();
        let n=db.add(Area::Projects,Some(env),"子系统",props(&[("timeout","10s")])).unwrap();
        let t=Target::project(n);
        assert_eq!(key(&db,t,"timeout").source,n);
        assert_eq!(key(&db,t,"database").source,env);
        assert_eq!(key(&db,t,"部署目录").source,p);
        assert_eq!(key(&db,t,"redis").source,GLOBAL);
        assert_eq!(db.effective(t,false).len(),1);
        db.override_key(t,"redis").unwrap();assert_eq!(key(&db,t,"redis").source,n);
        db.global.insert("redis".into(),"changed".into());assert_eq!(key(&db,t,"redis").value,"127.0.0.1");
        db.props_mut(t).unwrap().remove("redis");assert_eq!(key(&db,t,"redis").value,"changed");
        db.props_mut(t).unwrap().remove("timeout");assert_eq!(key(&db,t,"timeout").value,"60s");
        db.props_mut(Target::project(p)).unwrap().remove("timeout");assert_eq!(key(&db,t,"timeout").value,"30s");
        assert_eq!(db.path(t),"短信平台 / 测试环境 / 子系统");
    }
    #[test]
    fn subtree_copy_paste_independent_and_inherits_destination(){
        let mut db=ProjectDb::default();db.global=props(&[("公共键","默认值")]);
        let p=db.add(Area::Projects,None,"源项目",props(&[("source-only","源")])).unwrap();
        let c=db.add(Area::Projects,Some(p),"一级",props(&[("child","c")])).unwrap();
        let leaf=db.add(Area::Projects,Some(c),"二级",props(&[("leaf","l")])).unwrap();
        let dest=db.add(Area::Projects,None,"目标项目",props(&[("dest-only","目标")])).unwrap();
        let clip=db.copy_subtree(Target::project(c)).unwrap();
        let clone=db.paste_subtree(&clip,Some(dest)).unwrap();
        let cloned=db.descendants(Target::project(clone));
        assert_eq!(cloned.len(),2);assert!(cloned.iter().all(|id|*id!=c&&*id!=leaf));
        let cloned_leaf=Target::project(cloned[1]);assert_eq!(db.path(cloned_leaf),"目标项目 / 一级 / 二级");
        assert_eq!(key(&db,cloned_leaf,"公共键").value,"默认值");assert_eq!(key(&db,cloned_leaf,"dest-only").value,"目标");
        assert!(db.effective(cloned_leaf,true).iter().all(|e|e.key!="source-only"));
        db.props_mut(Target::project(leaf)).unwrap().insert("leaf".into(),"modified".into());
        db.props_mut(cloned_leaf).unwrap().insert("leaf".into(),"clone-only".into());
        assert_eq!(key(&db,Target::project(leaf),"leaf").value,"modified");
        let again=db.paste_subtree(&clip,Some(dest)).unwrap();assert_ne!(again,clone);assert_ne!(db.title(Target::project(again)),"一级");
        assert_eq!(key(&db,Target::project(db.descendants(Target::project(again))[1]),"leaf").value,"l");
        let into_source=db.paste_subtree(&clip,Some(leaf)).unwrap();assert_eq!(db.descendants(Target::project(into_source)).len(),2);
        let root=db.paste_subtree(&clip,None).unwrap();assert_eq!(db.node(Target::project(root)).unwrap().parent,None);
        let global_clip=db.copy_subtree(Target::project(GLOBAL)).unwrap();assert_eq!(global_clip.nodes.len(),1);
        let global_copy=db.paste_subtree(&global_clip,Some(dest)).unwrap();
        db.global.insert("公共键".into(),"新全局值".into());
        assert_eq!(key(&db,Target::project(global_copy),"公共键").value,"默认值");assert_eq!(key(&db,cloned_leaf,"公共键").value,"新全局值");
        db.validate().unwrap();
    }
    #[test]
    fn legacy_templates_retained_through_project_edits(){
        let dir=tempfile::tempdir().unwrap();let path=dir.path().join("projects.json");
        let mut db=ProjectDb::default();let tid=db.alloc().unwrap();let child=db.alloc().unwrap();
        db.templates.push(Template{id:tid,nodes:vec![Node{id:tid,parent:None,name:"旧模板".into(),properties:props(&[("配置","保留")])},Node{id:child,parent:Some(tid),name:"子节点".into(),properties:props(&[("键","值")])}]});
        db.save(&path).unwrap();let legacy=db.templates.clone();
        let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        let p=panel.agent_write(None,None,Some("新项目".into()),None).unwrap()["id"].as_u64().unwrap();assert!(p>child);
        panel.copy_node(Target::project(p));panel.paste_node(None);
        assert_eq!(ProjectDb::load(&path).unwrap().templates,legacy);
        assert_eq!(panel.agent_list("").unwrap()["total"],3);
    }
    #[test]
    fn atomic_autosave_delete_and_invalid_file_protection(){
        let dir=tempfile::tempdir().unwrap();let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        let root=panel.agent_write(None,None,Some("root".into()),None).unwrap()["id"].as_u64().unwrap();
        let child=panel.agent_write(None,Some(root),Some("child".into()),Some(props(&[("K","old")]))).unwrap()["id"].as_u64().unwrap();
        let target=Target::project(child);panel.prop_action(target,PropAction::Edit("K".into(),"old".into()));
        panel.draft.as_mut().unwrap().value="new\n世界".into();panel.observe_draft();
        panel.auto_save(&Context::default(),Instant::now()+AUTO_SAVE_DELAY);
        assert_eq!(ProjectDb::load(&panel.path).unwrap().props(target).unwrap()["K"],"new\n世界");
        panel.draft.as_mut().unwrap().key="".into();panel.observe_draft();
        assert!(!panel.flush());assert_eq!(ProjectDb::load(&panel.path).unwrap().props(target).unwrap()["K"],"new\n世界");
        panel.draft.as_mut().unwrap().key="renamed".into();assert!(panel.flush());panel.draft=None;
        assert!(!panel.db.props(target).unwrap().contains_key("K"));
        panel.apply_dialog(&Dialog::Delete{target:Target::project(root)}).unwrap();
        let disk=ProjectDb::load(&panel.path).unwrap();assert!(disk.projects.is_empty());assert_eq!(disk.selected,GLOBAL);
        fs::write(&panel.path,"invalid json").unwrap();
        let mut protected=ProjectPanel::load(dir.path().to_path_buf());assert!(protected.load_failed);
        assert!(protected.agent_write(None,None,Some("no".into()),None).is_err());assert_eq!(fs::read_to_string(&panel.path).unwrap(),"invalid json");
    }
    #[test]
    fn cycle_and_duplicate_sibling_rejected_and_no_secret_context(){
        let dir=tempfile::tempdir().unwrap();let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        let p=panel.agent_write(None,None,Some("P".into()),Some(props(&[("TA_REDIS_PASSWORD","not-real-secret"),("URL","example.local")]))).unwrap()["id"].as_u64().unwrap();
        assert!(panel.agent_write(None,None,Some("P".into()),None).is_err());
        let c=panel.agent_write(None,Some(p),Some("C".into()),Some(props(&[("note","有效内容")]))).unwrap()["id"].as_u64().unwrap();
        let attached=excerpt(&panel.db,c).unwrap();
        assert!(attached.text.contains("example.local"));assert!(!attached.text.contains("not-real-secret"));assert!(attached.text.contains(REDACTED));
        let data=panel.agent_read(c).unwrap().to_string();assert!(!data.contains("not-real-secret"));assert!(data.contains(REDACTED));
        panel.agent_write(Some(c),None,None,Some(props(&[("new","x")]))).unwrap();assert_eq!(panel.db.props(Target::project(c)).unwrap()["note"],"有效内容");
        let mut corrupt=panel.db.clone();corrupt.projects[0].parent=Some(c);assert!(corrupt.validate().is_err());
    }
    fn find(s:&egui::Shape,text:&str)->Option<egui::Pos2>{match s{
        egui::Shape::Text(t) if t.galley.text()==text=>Some(t.pos+t.galley.rect.size()*0.5),
        egui::Shape::Vec(v)=>v.iter().find_map(|s|find(s,text)),_=>None
    }}
    fn label(out:&egui::FullOutput,text:&str)->egui::Pos2{
        out.shapes.iter().find_map(|s|find(&s.shape,text)).unwrap_or_else(||panic!("missing project label: {text}"))
    }
    #[test]
    fn project_tree_click_ctrl_q_and_inheritance_override_ui(){
        let dir=tempfile::tempdir().unwrap();let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        panel.agent_write(Some(GLOBAL),None,None,Some(props(&[("Redis 地址","127.0.0.1")]))).unwrap();
        let p=panel.agent_write(None,None,Some("短信平台".into()),None).unwrap()["id"].as_u64().unwrap();
        let c=panel.agent_write(None,Some(p),Some("测试环境".into()),None).unwrap()["id"].as_u64().unwrap();
        panel.select(Target::project(GLOBAL));let ctx=Context::default();crate::configure(&ctx);
        let size=Vec2::new(900.,650.);let mut attached=None;
        let frame=|panel:&mut ProjectPanel,events:Vec<egui::Event>,attached:&mut Option<ProjectExcerpt>,modifiers:egui::Modifiers|{
            ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),events,modifiers,..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|{if let Some(e)=panel.show(ui){*attached=Some(e);}});})
        };
        let none=egui::Modifiers::NONE;
        frame(&mut panel,vec![],&mut attached,none);
        let out=frame(&mut panel,vec![],&mut attached,none);
        let pos=label(&out,"测试环境");
        for pressed in [true,false]{frame(&mut panel,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:none}],&mut attached,none);}
        assert_eq!(panel.db.selected,c);
        let ctrl=egui::Modifiers{ctrl:true,command:true,..Default::default()};
        frame(&mut panel,vec![egui::Event::Key{key:egui::Key::Q,physical_key:None,pressed:true,repeat:false,modifiers:ctrl}],&mut attached,ctrl);
        let e=attached.take().expect("selected node attached");assert_eq!(e.id,c);assert!(e.text.contains("Redis 地址"));assert_eq!(e.path,"短信平台 / 测试环境");
        let out=frame(&mut panel,vec![],&mut attached,none);let over=label(&out,"覆盖");
        for pressed in [true,false]{frame(&mut panel,vec![egui::Event::PointerMoved(over),egui::Event::PointerButton{pos:over,button:egui::PointerButton::Primary,pressed,modifiers:none}],&mut attached,none);}
        assert_eq!(key(&panel.db,Target::project(c),"Redis 地址").source,c);
        assert!(panel.draft.is_some());
        // A focused editor cannot attach the tree selection by accident.
        frame(&mut panel,vec![],&mut attached,none);
        frame(&mut panel,vec![egui::Event::Key{key:egui::Key::Q,physical_key:None,pressed:true,repeat:false,modifiers:ctrl}],&mut attached,ctrl);
        assert!(attached.is_none());
    }
    #[test]
    fn project_view_renders_at_narrow_width_and_has_no_template_controls(){
        let dir=tempfile::tempdir().unwrap();let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        panel.agent_write(None,None,Some("项目".into()),Some(props(&[("url","example.local")]))).unwrap();
        let ctx=Context::default();crate::configure(&ctx);
        for size in [Vec2::new(310.,600.),Vec2::new(900.,650.)]{
            let out=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{panel.show(ui);});
            });
            assert!(!ctx.tessellate(out.shapes,out.pixels_per_point).is_empty());
        }
        panel.new_project();assert!(panel.dialog.is_some());
        let draw_dialog=|panel:&mut ProjectPanel|ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(900.,650.))),..Default::default()},|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|panel.show(ui));
        });
        draw_dialog(&mut panel);let out=draw_dialog(&mut panel);
        assert!(out.shapes.iter().any(|s|find(&s.shape,"项目名称").is_some()));
        assert!(!out.shapes.iter().any(|s|find(&s.shape,"项目模板").is_some()));
    }
    #[test]
    fn forced_update_preserves_invalid_draft_and_dialog_cancels_delete(){
        let dir=tempfile::tempdir().unwrap();let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        let p=panel.agent_write(None,None,Some("P".into()),Some(props(&[("existing","saved")]))).unwrap()["id"].as_u64().unwrap();
        let t=Target::project(p);panel.prop_action(t,PropAction::Add);panel.draft.as_mut().unwrap().value="未保存键值".into();panel.observe_draft();
        assert!(!panel.flush());assert!(panel.prepare_update_restart());assert!(Recovery::path(&panel.path).exists());
        let mut loaded=ProjectPanel::load(dir.path().to_path_buf());assert!(loaded.has_pending_recovery());assert_eq!(loaded.draft.as_ref().unwrap().value,"未保存键值");
        loaded.draft.as_mut().unwrap().key="restored".into();
        assert!(loaded.flush());assert!(!Recovery::path(&loaded.path).exists());
        assert_eq!(ProjectDb::load(&loaded.path).unwrap().props(t).unwrap()["restored"],"未保存键值");
        loaded.draft=None;loaded.begin_dialog(Dialog::Rename{target:t,name:"尚未提交".into()});assert!(loaded.prepare_update_restart());
        let mut reopened=ProjectPanel::load(dir.path().to_path_buf());
        assert!(matches!(&reopened.dialog,Some(Dialog::Rename{name,..}) if name=="尚未提交"));
        assert_eq!(reopened.db.title(t),"P");
        reopened.dialog=Some(Dialog::Delete{target:t});assert!(reopened.prepare_update_restart());assert!(reopened.dialog.is_none());
        let again=ProjectPanel::load(dir.path().to_path_buf());assert!(again.dialog.is_none());assert!(again.db.exists(t));
    }
    #[test]
    fn canceled_restart_clears_new_recovery_but_retains_editor(){
        let dir=tempfile::tempdir().unwrap();let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        panel.new_project();if let Some(Dialog::CreateProject{name})=panel.dialog.as_mut(){*name="尚未提交".into();}
        assert!(panel.prepare_update_restart());assert!(Recovery::path(&panel.path).exists());
        assert!(panel.cancel_update_restart());assert!(!Recovery::path(&panel.path).exists());
        assert!(matches!(&panel.dialog,Some(Dialog::CreateProject{name}) if name=="尚未提交"));
        assert!(ProjectPanel::load(dir.path().to_path_buf()).dialog.is_none());
    }
    #[test]
    fn keyboard_copy_paste_tree_only_and_menu_paste(){
        let dir=tempfile::tempdir().unwrap();let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        let src=panel.agent_write(None,None,Some("源项目".into()),Some(props(&[("K","v")]))).unwrap()["id"].as_u64().unwrap();
        let child=panel.agent_write(None,Some(src),Some("复制子节点".into()),None).unwrap()["id"].as_u64().unwrap();
        let dest=panel.agent_write(None,None,Some("目标项目".into()),None).unwrap()["id"].as_u64().unwrap();
        let ctx=Context::default();crate::configure(&ctx);let size=Vec2::new(900.,650.);
        let frame=|panel:&mut ProjectPanel,events:Vec<egui::Event>,modifiers:egui::Modifiers|ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),events,modifiers,..Default::default()},|ctx|{egui::CentralPanel::default().show(ctx,|ui|panel.show(ui));});
        let none=egui::Modifiers::NONE;let ctrl=egui::Modifiers{ctrl:true,command:true,..Default::default()};
        let click=|panel:&mut ProjectPanel,pos:egui::Pos2,button|{for pressed in [true,false]{frame(panel,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button,pressed,modifiers:none}],none);}};
        frame(&mut panel,vec![],none);let out=frame(&mut panel,vec![],none);
        click(&mut panel,label(&out,"源项目"),egui::PointerButton::Primary);
        frame(&mut panel,vec![egui::Event::Key{key:egui::Key::C,physical_key:None,pressed:true,repeat:false,modifiers:ctrl},egui::Event::Copy],ctrl);
        assert_eq!(panel.clipboard.as_ref().unwrap().nodes.len(),2);
        let out=frame(&mut panel,vec![],none);click(&mut panel,label(&out,"目标项目"),egui::PointerButton::Primary);
        frame(&mut panel,vec![egui::Event::Key{key:egui::Key::V,physical_key:None,pressed:true,repeat:false,modifiers:ctrl}],ctrl);
        let pasted=panel.db.selected;assert_ne!(pasted,src);assert_eq!(panel.db.node(Target::project(pasted)).unwrap().parent,Some(dest));
        assert_eq!(panel.db.descendants(Target::project(pasted)).len(),2);
        assert!(panel.db.exists(Target::project(child)));
        // Normal clipboard event + release must not paste twice; an empty
        // system clipboard has only a Ctrl+V release in the winit integration.
        frame(&mut panel,vec![egui::Event::Key{key:egui::Key::V,physical_key:None,pressed:false,repeat:false,modifiers:ctrl}],ctrl);
        let out=frame(&mut panel,vec![],none);click(&mut panel,label(&out,"目标项目"),egui::PointerButton::Primary);
        let count=panel.db.projects.len();
        frame(&mut panel,vec![egui::Event::Key{key:egui::Key::V,physical_key:None,pressed:false,repeat:false,modifiers:ctrl}],ctrl);
        assert_eq!(panel.db.projects.len(),count+2);
        // Text input focus receives Ctrl+V normally; it must not clone any tree nodes.
        let target=Target::project(pasted);panel.prop_action(target,PropAction::Edit("K".into(),"v".into()));
        frame(&mut panel,vec![],none);let before=panel.db.projects.len();
        frame(&mut panel,vec![egui::Event::Paste(" edited".into())],ctrl);assert_eq!(panel.db.projects.len(),before);
        panel.draft=None;
        let out=frame(&mut panel,vec![],none);
        click(&mut panel,label(&out,"公共配置"),egui::PointerButton::Secondary);
        let out=frame(&mut panel,vec![],none);
        click(&mut panel,label(&out,"粘贴为顶级项目"),egui::PointerButton::Primary);
        assert_eq!(panel.db.projects.len(),before+2);assert_eq!(panel.db.node(Target::project(panel.db.selected)).unwrap().parent,None);
    }
    #[test]
    fn optional_project_snapshot(){
        use crate::{TodoApp,Module,NoteWorkspace,ChatPanel,RightWorkspace,Database,View,StatusFilter,Sort,updater};
        let Some(dir)=std::env::var_os("TODO_UI_SNAPSHOT").map(PathBuf::from)else{return;};
        fs::create_dir_all(&dir).unwrap();let sandbox=tempfile::tempdir().unwrap();let ctx=Context::default();crate::configure(&ctx);
        let mut project=ProjectPanel::load(sandbox.path().to_path_buf());
        project.db.global=props(&[("Redis 地址","127.0.0.1:6379"),("超时时间","30s")]);
        let id=project.db.add(Area::Projects,None,"短信平台",props(&[("部署目录","/opt/sms")])).unwrap();
        project.db.add(Area::Projects,Some(id),"基础信息",props(&[("说明","消息平台")])).unwrap();
        project.db.add(Area::Projects,Some(id),"开发环境",props(&[("数据库","sms_dev")])).unwrap();
        let test=project.db.add(Area::Projects,Some(id),"测试环境",props(&[("API 地址","https://test.example.com"),("数据库","sms_test"),("备注","测试环境配置")])).unwrap();
        project.db.add(Area::Projects,Some(id),"生产环境",BTreeMap::new()).unwrap();
        let root=project.db.add(Area::Projects,None,"通知系统",BTreeMap::new()).unwrap();
        project.db.add(Area::Projects,Some(root),"基础信息",BTreeMap::new()).unwrap();project.db.expanded.remove(&root);
        let root=project.db.add(Area::Projects,None,"数据分析",BTreeMap::new()).unwrap();
        project.db.add(Area::Projects,Some(root),"基础信息",BTreeMap::new()).unwrap();project.db.expanded.remove(&root);
        project.db.selected=test;
        let mut chat=ChatPanel::load(sandbox.path().to_path_buf());chat.add_project_context(excerpt(&project.db,test).unwrap());
        let mut app=TodoApp{module:Module::Project,notes:NoteWorkspace::empty(sandbox.path().join("notes.json")),project,chat,right:RightWorkspace::default(),db:Database::default(),path:sandbox.path().join("tasks.json"),draft:None,view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,message:String::new(),load_failed:false,is_error:false,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok:true,updates:updater::UpdateUi::default(),task_recovery_written:false};
        let size=Vec2::new(1450.,820.);let mut updates=vec![];let mut final_meshes=vec![];
        for i in 0..4{
            let mut raw=egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()};
            raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point=Some(1.5);
            let output=ctx.run(raw,|ctx|{
                app.navigation(ctx);app.right.show(ctx,&mut app.chat);
                egui::CentralPanel::default().frame(Frame::new().fill(Color32::WHITE)).show(ctx,|ui|app.project.show(ui));
            });
            for (n,(id,delta)) in output.textures_delta.set.into_iter().enumerate(){
                let size=delta.image.size();let pixels:Vec<u8>=match delta.image{
                    egui::ImageData::Color(im)=>im.pixels.iter().flat_map(|p|p.to_array()).collect(),
                    egui::ImageData::Font(im)=>im.srgba_pixels(None).flat_map(|p|p.to_array()).collect()
                };
                let file=format!("project-texture-{i}-{n}.rgba");fs::write(dir.join(&file),pixels).unwrap();
                updates.push(json!({"id":format!("{id:?}"),"pos":delta.pos,"size":size,"file":file}));
            }
            final_meshes=ctx.tessellate(output.shapes,output.pixels_per_point).into_iter().filter_map(|p|{
                if let egui::epaint::Primitive::Mesh(m)=p.primitive{
                    let vertices:Vec<_>=m.vertices.iter().map(|v|json!([v.pos.x,v.pos.y,v.uv.x,v.uv.y,v.color.to_array()])).collect();
                    Some(json!({"clip":[p.clip_rect.min.x,p.clip_rect.min.y,p.clip_rect.max.x,p.clip_rect.max.y],"id":format!("{:?}",m.texture_id),"vertices":vertices,"indices":m.indices}))
                }else{None}
            }).collect();
        }
        fs::write(dir.join("scene-project.json"),serde_json::to_vec(&json!({"updates":updates,"meshes":final_meshes,"width":1450,"height":820})).unwrap()).unwrap();
    }

}

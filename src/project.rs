//! Local hierarchical project configuration. Templates contain independent copies
//! of local properties; project nodes resolve ancestors first, then the global map.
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
    templates:Vec<Template>,
    selected:u64,
    expanded:BTreeSet<u64>,
}
impl Default for ProjectDb {
    fn default()->Self{Self{schema_version:1,next_id:1,global:BTreeMap::new(),projects:vec![],templates:vec![],selected:GLOBAL,expanded:BTreeSet::new()}}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
enum Area { Projects, Template(u64) }
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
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
    fn template_title(&self,id:u64)->&str{self.title(Target{area:Area::Template(id),id})}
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
        if let Area::Template(id)=target.area{
            if target.id==id&&self.templates.iter().any(|t|t.id!=id&&self.template_title(t.id)==name){return Err("模板名称已存在。".into());}
        }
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
    fn copy_nodes(&mut self,source:Target,name:&str)->Result<Vec<Node>,String>{
        let name=valid_name(name)?;
        if self.node(source).is_none(){return Err("请选择有效的模板或项目节点。".into());}
        let originals:Vec<_>=self.descendants(source).into_iter().filter_map(|id|self.node(Target{area:source.area,id}).cloned()).collect();
        if self.node_count()+originals.len()>MAX_NODES{return Err("节点数量已达上限。".into());}
        let mut remap=HashMap::new();let mut cloned=Vec::with_capacity(originals.len());
        for original in originals{
            let id=self.alloc()?;
            let parent=original.parent.and_then(|p|remap.get(&p).copied());
            let node_name=if original.id==source.id{name.clone()}else{original.name};
            remap.insert(original.id,id);
            cloned.push(Node{id,parent,name:node_name,properties:original.properties});
        }
        Ok(cloned)
    }
    fn create_template(&mut self,name:&str,source:Option<Target>)->Result<u64,String>{
        let name=valid_name(name)?;
        if self.templates.iter().any(|t|self.template_title(t.id)==name){return Err("模板名称已存在。".into());}
        if self.node_count()>=MAX_NODES{return Err("节点数量已达上限。".into());}
        let nodes=if let Some(source)=source{self.copy_nodes(source,&name)?}else{vec![Node{id:self.alloc()?,parent:None,name,properties:BTreeMap::new()}]};
        let id=nodes[0].id;self.templates.push(Template{id,nodes});Ok(id)
    }
    fn create_project(&mut self,name:&str,template:Option<u64>)->Result<u64,String>{
        let name=valid_name(name)?;
        if !self.unique(Area::Projects,None,&name,None){return Err("项目名称已存在。".into());}
        let Some(template)=template else{return self.add(Area::Projects,None,&name,BTreeMap::new());};
        let nodes=self.copy_nodes(Target{area:Area::Template(template),id:template},&name)?;
        let id=nodes[0].id;self.expanded.insert(id);self.projects.extend(nodes);self.selected=id;Ok(id)
    }
}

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
#[derive(Clone,Debug)]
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
#[derive(Clone,Debug)]
enum Dialog{
    CreateProject{name:String,template:Option<u64>},
    AddNode{parent:Target,name:String},
    Rename{target:Target,name:String},
    Delete{target:Target},
    CreateTemplate{name:String,source:Option<u64>,from_project:bool},
    DeleteTemplate{id:u64},
}
impl Dialog{
    fn settings(&self)->bool{match self{Self::CreateTemplate{..}|Self::DeleteTemplate{..}=>true,Self::AddNode{parent,..}=>parent.area!=Area::Projects,Self::Rename{target,..}|Self::Delete{target}=>target.area!=Area::Projects,Self::CreateProject{..}=>false}}
}
enum TreeAction{Select(Target),Toggle(Target),Add(Target),Rename(Target),Delete(Target),Attach(u64)}
enum PropAction{Edit(String,String),Add,Override(String),Delete(String)}

pub struct ProjectPanel{
    db:ProjectDb,path:PathBuf,load_failed:bool,dirty:bool,next_save:Option<Instant>,error:Option<String>,
    show_inherited:bool,template_selected:Option<u64>,template_node:Option<u64>,template_expanded:BTreeSet<u64>,
    draft:Option<PropertyDraft>,dialog:Option<Dialog>,dialog_error:String,
}
impl ProjectPanel{
    pub fn load(dir:PathBuf)->Self{
        let path=dir.join("projects.json");let (db,load_failed,error)=match ProjectDb::load(&path){Ok(db)=>(db,false,None),Err(e)=>(ProjectDb::default(),true,Some(format!("项目读取失败：{e}")))};
        Self{db,path,load_failed,dirty:false,next_save:None,error,show_inherited:true,template_selected:None,template_node:None,template_expanded:BTreeSet::new(),draft:None,dialog:None,dialog_error:String::new()}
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
                true
            }
            Err(e)=>{self.error=Some(format!("项目保存失败：{e}"));false}
        }
    }
    pub fn auto_save(&mut self,ctx:&Context,now:Instant){
        if let Some(at)=self.next_save{if now>=at{self.flush();ctx.request_repaint();}else{ctx.request_repaint_after(at-now);}}
    }
    pub fn can_restart(&self)->bool{!self.dirty&&!self.draft.as_ref().is_some_and(PropertyDraft::dirty)&&self.dialog.is_none()}
    pub fn can_leave(&mut self)->bool{self.dialog.is_none()&&self.flush()}
    pub fn leave_settings(&mut self)->bool{
        if !self.flush(){return false;}
        if self.dialog.as_ref().is_some_and(Dialog::settings){self.dialog=None;self.dialog_error.clear();}
        if self.draft.as_ref().is_some_and(|d|d.target.area!=Area::Projects){self.draft=None;}
        true
    }
    fn commit(&mut self,next:ProjectDb)->Result<(),String>{
        if self.load_failed{return Err("项目文件读取失败，为保护原文件已禁止写入。".into());}
        next.save(&self.path).map_err(|e|format!("项目保存失败：{e}"))?;
        self.db=next;self.dirty=false;self.next_save=None;self.error=None;Ok(())
    }
    fn begin_dialog(&mut self,dialog:Dialog){
        if self.dialog.is_none()&&!self.load_failed&&self.flush(){self.dialog=Some(dialog);self.dialog_error.clear();}
    }
    pub fn new_project(&mut self){self.begin_dialog(Dialog::CreateProject{name:String::new(),template:None});}
    fn selected(&self,area:Area)->Target{
        match area{
            Area::Projects=>Target::project(self.db.selected),
            Area::Template(id)=>{let node=self.template_node.filter(|&n|self.db.exists(Target{area,id:n})).unwrap_or(id);Target{area,id:node}}
        }
    }
    fn select(&mut self,target:Target){
        if !self.db.exists(target)||!self.flush(){return;}
        if self.draft.as_ref().is_some_and(|d|d.target!=target){self.draft=None;}
        match target.area{
            Area::Projects=>{if self.db.selected!=target.id{self.db.selected=target.id;self.mark_dirty(Instant::now());}},
            Area::Template(id)=>{self.template_selected=Some(id);self.template_node=Some(target.id);}
        }
    }
    fn expand(&mut self,t:Target){
        match t.area{
            Area::Projects=>{if !self.db.expanded.remove(&t.id){self.db.expanded.insert(t.id);}self.mark_dirty(Instant::now());}
            Area::Template(_)=>{if !self.template_expanded.remove(&t.id){self.template_expanded.insert(t.id);}}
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
        let mut action=None;let selected=self.selected(area);let expanded=if area==Area::Projects{&self.db.expanded}else{&self.template_expanded};
        let nodes=self.db.nodes(area);
        let mut children:HashMap<Option<u64>,Vec<&Node>>=HashMap::new();
        for n in nodes{children.entry(n.parent).or_default().push(n);}
        let mut stack:Vec<_>=children.get(&None).into_iter().flat_map(|v|v.iter().rev().map(|n|(*n,0_usize))).collect();
        egui::ScrollArea::vertical().id_salt(("project-tree-scroll",area)).auto_shrink([false,true]).max_height(max_height.max(60.)).show(ui,|ui|{
            if area==Area::Projects{
                if let Some(a)=tree_row(ui,Target::project(GLOBAL),"公共配置",0,false,false,selected.id==GLOBAL,self.load_failed){action=Some(a);}
            }
            while let Some((n,depth))=stack.pop(){
                let has_children=children.get(&Some(n.id)).is_some_and(|v|!v.is_empty());
                let open=expanded.contains(&n.id);let target=Target{area,id:n.id};
                if let Some(a)=tree_row(ui,target,&n.name,depth,has_children,open,selected==target,self.load_failed){action=Some(a);}
                if open{if let Some(v)=children.get(&Some(n.id)){stack.extend(v.iter().rev().map(|n|(*n,depth+1)));}}
            }
        });
        action
    }
    fn project_tree_ui(&mut self,ui:&mut egui::Ui,max_height:f32)->Option<ProjectExcerpt>{
        let mut create=false;
        ui.horizontal(|ui|{
            ui.label(RichText::new("项目").font(heading(15.)).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                create=ui.add_enabled(!self.load_failed,quiet_button("＋")).on_hover_text("新建项目").clicked();
            });
        });
        ui.separator();
        if create{self.new_project();}
        let action=self.draw_tree(ui,Area::Projects,max_height-40.);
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
        ui.label(RichText::new(if ProjectDb::is_global(target){"公共配置 · 所有项目默认继承"}else if target.area==Area::Projects{"当前节点 > 最近上级 > 公共配置"}else{"模板仅保存本地键值；克隆项目后独立编辑"}).size(12.).color(MUTED));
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
        if discard{self.draft=None;if self.dirty{self.next_save=Some(Instant::now()+AUTO_SAVE_DELAY);}else{self.next_save=None;}self.error=None;}
        else if finish&&self.flush(){self.draft=None;}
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
        if attached.is_none()&&self.dialog.is_none()&&focus==Some(row_id(t)){
            let hit=ui.input_mut(|i|{
                let mut hit=false;
                i.events.retain(|ev|{
                    if let egui::Event::Key{key:egui::Key::Q,pressed:true,repeat,modifiers,..}=ev{
                        if modifiers.matches_exact(egui::Modifiers::CTRL){hit|=!*repeat;return false;}
                    }true
                });hit
            });
            if hit&&self.flush(){attached=excerpt(&self.db,t.id);}
        }
        self.show_dialog(ui.ctx(),false);
        attached
    }
    pub fn show_settings(&mut self,ui:&mut egui::Ui){
        ui.label(RichText::new("项目模板").font(heading(15.)).color(TEXT));
        ui.label(RichText::new("自定义模板在此维护。新建项目时可复制结构及各节点本地键值。复制后互相独立；项目仍继承公共配置。").size(12.).color(MUTED));
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(!self.load_failed,action_button("＋ 新建模板")).clicked(){self.begin_dialog(Dialog::CreateTemplate{name:String::new(),source:None,from_project:false});}
            if ui.add_enabled(!self.load_failed&&!self.db.projects.is_empty(),egui::Button::new("从项目创建模板")).clicked(){self.begin_dialog(Dialog::CreateTemplate{name:String::new(),source:self.db.projects.iter().find(|n|n.parent.is_none()).map(|n|n.id),from_project:true});}
        });
        let previous=self.template_selected.filter(|id|self.db.templates.iter().any(|t|t.id==*id)).or_else(||self.db.templates.first().map(|t|t.id));
        self.template_selected=previous;let mut chosen=previous;
        ui.horizontal_wrapped(|ui|{
            egui::ComboBox::from_id_salt("project-template-picker").width(205.).selected_text(previous.map(|id|self.db.template_title(id)).unwrap_or("暂无模板")).show_ui(ui,|ui|{
                for t in &self.db.templates{ui.selectable_value(&mut chosen,Some(t.id),self.db.template_title(t.id));}
            });
            if let Some(id)=previous{
                if ui.add_enabled(!self.load_failed,quiet_button("重命名模板")).clicked(){self.begin_dialog(Dialog::Rename{target:Target{area:Area::Template(id),id},name:self.db.template_title(id).to_owned()});}
                if ui.add_enabled(!self.load_failed,quiet_button("删除模板")).clicked(){self.begin_dialog(Dialog::DeleteTemplate{id});}
            }
        });
        if chosen!=previous&&self.flush(){self.template_selected=chosen;self.template_node=chosen;if let Some(id)=chosen{self.template_expanded.insert(id);}self.draft=None;}
        if let Some(id)=self.template_selected{
            if self.template_node.is_none(){self.template_node=Some(id);self.template_expanded.insert(id);}
            ui.separator();
            if ui.add_enabled(!self.load_failed,quiet_button("＋ 新建子节点")).clicked(){let parent=self.selected(Area::Template(id));self.begin_dialog(Dialog::AddNode{parent,name:String::new()});}
            if let Some(a)=self.draw_tree(ui,Area::Template(id),145.){self.tree_action(a);}
            ui.separator();
            let target=self.selected(Area::Template(id));self.details_ui(ui,target,450.);
        }else{self.status(ui);}
        self.show_dialog(ui.ctx(),true);
    }
    fn show_dialog(&mut self,ctx:&Context,settings:bool){
        let Some(mut dialog)=self.dialog.take()else{return;};
        if dialog.settings()!=settings{self.dialog=Some(dialog);return;}
        let title=match &dialog{
            Dialog::CreateProject{..}=>"新建项目",Dialog::AddNode{..}=>"新建子节点",Dialog::Rename{..}=>"重命名节点",
            Dialog::Delete{..}=>"删除节点",Dialog::CreateTemplate{..}=>"新建模板",Dialog::DeleteTemplate{..}=>"删除模板",
        };
        let mut open=true;let mut cancel=false;let mut submit=false;
        egui::Window::new(title).id(egui::Id::new(("project-dialog",settings))).open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER,Vec2::ZERO).default_width(400.).show(ctx,|ui|{
            ui.set_min_width(360.);
            match &mut dialog{
                Dialog::CreateProject{name,template}=>{
                    ui.label("项目名称");ui.add(TextEdit::singleline(name).desired_width(360.).hint_text("例如：订单服务"));
                    ui.label("项目模板");
                    egui::ComboBox::from_id_salt("create-project-template").width(360.).selected_text(template.map(|id|self.db.template_title(id)).unwrap_or("空白项目")).show_ui(ui,|ui|{
                        ui.selectable_value(template,None,"空白项目");
                        for t in &self.db.templates{ui.selectable_value(template,Some(t.id),self.db.template_title(t.id));}
                    });
                    if let Some(id)=*template{
                        ui.add_space(5.);ui.label(RichText::new("模板结构预览").font(heading(13.)));
                        Frame::new().fill(BG).stroke(Stroke::new(1_f32,LINE)).corner_radius(5).inner_margin(egui::Margin::same(8)).show(ui,|ui|{
                            preview_tree(ui,&self.db,Target{area:Area::Template(id),id});
                        });
                    }else{ui.label(RichText::new("创建空白根节点。").size(12.).color(MUTED));}
                    ui.label(RichText::new("复制后独立编辑，公共配置仍然继承。").size(12.).color(MUTED));
                }
                Dialog::AddNode{parent,name}=>{
                    ui.label(RichText::new(format!("上级：{}",self.db.path(*parent))).size(12.).color(MUTED));
                    ui.label("节点名称");ui.add(TextEdit::singleline(name).desired_width(360.));
                }
                Dialog::Rename{name,..}=>{ui.label("名称");ui.add(TextEdit::singleline(name).desired_width(360.));}
                Dialog::Delete{target}=>{
                    ui.label(format!("永久删除「{}」？",self.db.path(*target)));ui.label(RichText::new(format!("将删除该节点及全部 {} 个节点（含子节点）和本地键值。",self.db.descendants(*target).len())).color(MUTED));
                }
                Dialog::CreateTemplate{name,source,from_project}=>{
                    ui.label("模板名称");ui.add(TextEdit::singleline(name).desired_width(360.));
                    if *from_project{
                        ui.label("复制项目");
                        egui::ComboBox::from_id_salt("template-source-project").width(360.).selected_text(source.map(|id|self.db.path(Target::project(id))).unwrap_or("请选择项目".into())).show_ui(ui,|ui|{
                            for n in self.db.projects.iter().filter(|n|n.parent.is_none()){ui.selectable_value(source,Some(n.id),&n.name);}
                        });
                        if let Some(id)=*source{
                            Frame::new().fill(BG).stroke(Stroke::new(1_f32,LINE)).corner_radius(5).inner_margin(egui::Margin::same(8)).show(ui,|ui|preview_tree(ui,&self.db,Target::project(id)));
                        }
                        ui.label(RichText::new("仅复制项目自己的键值及子节点；不复制公共配置。").size(12.).color(MUTED));
                    }
                }
                Dialog::DeleteTemplate{id}=>{ui.label(format!("删除模板「{}」？已创建的项目不会受到影响。",self.db.template_title(*id)));}
            }
            if !self.dialog_error.is_empty(){ui.label(RichText::new(&self.dialog_error).color(RED));}
            ui.add_space(10.);ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                submit=ui.add(action_button(match &dialog{Dialog::CreateProject{..}=>"创建项目",Dialog::CreateTemplate{..}=>"创建模板",Dialog::Delete{..}|Dialog::DeleteTemplate{..}=>"确认删除",Dialog::Rename{..}=>"确定",Dialog::AddNode{..}=>"创建节点"})).clicked();
                cancel=ui.button("取消").clicked();
            });
        });
        if submit&&!self.load_failed{
            match self.apply_dialog(&dialog){Ok(())=>{self.dialog_error.clear();return;},Err(e)=>self.dialog_error=e}
        }
        if open&&!cancel{self.dialog=Some(dialog);}else{self.dialog_error.clear();}
    }
    fn apply_dialog(&mut self,dialog:&Dialog)->Result<(),String>{
        if !self.flush(){return Err("请先完成当前键值编辑。".into());}
        let mut next=self.db.clone();let mut template_selection=None;let mut expanded=None;
        match dialog{
            Dialog::CreateProject{name,template}=>{next.create_project(name,*template)?;}
            Dialog::AddNode{parent,name}=>{
                let id=next.add(parent.area,Some(parent.id),name,BTreeMap::new())?;
                if let Area::Template(tid)=parent.area{template_selection=Some((tid,id));expanded=Some(parent.id);}
            }
            Dialog::Rename{target,name}=>{next.rename(*target,name)?;}
            Dialog::Delete{target}=>{
                let parent=next.node(*target).and_then(|n|n.parent);
                let deletes=next.descendants(*target);
                next.delete(*target)?;
                if let Area::Template(tid)=target.area{
                    if self.template_node.is_some_and(|id|deletes.contains(&id)){template_selection=Some((tid,parent.unwrap_or(tid)));}
                }
            }
            Dialog::CreateTemplate{name,source,from_project}=>{
                let source=if *from_project{Some(Target::project(source.ok_or("请选择复制的项目。")?))}else{None};
                let id=next.create_template(name,source)?;template_selection=Some((id,id));expanded=Some(id);
            }
            Dialog::DeleteTemplate{id}=>{next.templates.retain(|t|t.id!=*id);}
        }
        self.commit(next)?;self.draft=None;
        if let Some((tid,id))=template_selection{self.template_selected=Some(tid);self.template_node=Some(id);}
        if let Some(id)=expanded{self.template_expanded.insert(id);}
        if matches!(dialog,Dialog::DeleteTemplate{..}){self.template_selected=self.db.templates.first().map(|t|t.id);self.template_node=self.template_selected;}
        Ok(())
    }
}

fn row_id(t:Target)->egui::Id{egui::Id::new(("project-tree-row",t))}
fn tree_row(ui:&mut egui::Ui,t:Target,title:&str,depth:usize,has_children:bool,open:bool,selected:bool,read_only:bool)->Option<TreeAction>{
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
        if !ProjectDb::is_global(t){
            if ui.add_enabled(!read_only,egui::Button::new("新建子节点")).clicked(){action=Some(TreeAction::Add(t));ui.close_menu();}
            if ui.add_enabled(!read_only,egui::Button::new("重命名")).clicked(){action=Some(TreeAction::Rename(t));ui.close_menu();}
            if !matches!(t.area,Area::Template(id) if id==t.id)&&ui.add_enabled(!read_only,egui::Button::new("删除节点")).clicked(){action=Some(TreeAction::Delete(t));ui.close_menu();}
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
fn preview_tree(ui:&mut egui::Ui,db:&ProjectDb,target:Target){
    let nodes=db.descendants(target);
    let shown=nodes.len().min(500);
    let root_depth=db.depth(target);
    egui::ScrollArea::vertical().id_salt("project-template-preview").max_height(230.).show(ui,|ui|{
        for id in nodes.into_iter().take(shown){
            let t=Target{area:target.area,id};let indent=(db.depth(t).saturating_sub(root_depth)*15).min(150) as f32;
            ui.horizontal(|ui|{
                ui.add_space(indent);ui.label(RichText::new(db.title(t)).color(TEXT));
                if let Some(props)=db.props(t){if !props.is_empty(){ui.label(RichText::new(format!("{} 个键",props.len())).color(MUTED).size(11.));}}
            });
        }
        if shown==500{ui.label(RichText::new("仅预览前 500 个节点；复制完整结构。").size(11.).color(MUTED));}
    });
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
    fn nested_template_clone_independent_and_global_not_copied(){
        let mut db=ProjectDb::default();db.global=props(&[("公共键","默认值")]);
        let p=db.add(Area::Projects,None,"原始项目",props(&[("root","r")])).unwrap();
        let c=db.add(Area::Projects,Some(p),"一级",props(&[("child","c")])).unwrap();
        let leaf=db.add(Area::Projects,Some(c),"二级",props(&[("leaf","l")])).unwrap();
        let tid=db.create_template("开发模板",Some(Target::project(p))).unwrap();
        let root=Target{area:Area::Template(tid),id:tid};
        assert_eq!(db.descendants(root).len(),3);
        assert!(db.effective(root,true).iter().all(|p|p.key!="公共键"));
        let clone=db.create_project("复制项目",Some(tid)).unwrap();
        let clone_nodes=db.descendants(Target::project(clone));
        assert_eq!(clone_nodes.len(),3);assert!(clone_nodes.iter().all(|id|*id!=p&&*id!=c&&*id!=leaf));
        let cloned_leaf=Target::project(clone_nodes[2]);assert_eq!(key(&db,cloned_leaf,"公共键").value,"默认值");assert_eq!(db.path(cloned_leaf),"复制项目 / 一级 / 二级");
        db.props_mut(Target::project(leaf)).unwrap().insert("leaf".into(),"modified".into());
        db.props_mut(root).unwrap().insert("root".into(),"template-only".into());
        db.props_mut(cloned_leaf).unwrap().insert("leaf".into(),"clone-only".into());
        assert_eq!(key(&db,cloned_leaf,"root").value,"r");assert_eq!(key(&db,Target::project(leaf),"leaf").value,"modified");
        db.templates.clear();assert_eq!(key(&db,cloned_leaf,"leaf").value,"clone-only");
        db.global.insert("公共键".into(),"新全局值".into());assert_eq!(key(&db,cloned_leaf,"公共键").value,"新全局值");
        db.validate().unwrap();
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
    fn template_settings_and_project_view_render_at_narrow_width(){
        let dir=tempfile::tempdir().unwrap();let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        let p=panel.agent_write(None,None,Some("项目".into()),Some(props(&[("url","example.local")]))).unwrap()["id"].as_u64().unwrap();
        panel.apply_dialog(&Dialog::CreateTemplate{name:"模板".into(),source:Some(p),from_project:true}).unwrap();
        let ctx=Context::default();crate::configure(&ctx);
        for size in [Vec2::new(310.,600.),Vec2::new(900.,650.)]{
            let out=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,size)),..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{panel.show(ui);});
            });
            assert!(!ctx.tessellate(out.shapes,out.pixels_per_point).is_empty());
        }
        let out=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(600.,700.))),..Default::default()},|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|panel.show_settings(ui));
        });
        assert!(out.shapes.iter().any(|s|find(&s.shape,"项目模板").is_some()));
    }
    #[test]
    fn closing_settings_clears_unsubmitted_template_dialog_but_retains_failed_edits(){
        let dir=tempfile::tempdir().unwrap();let mut panel=ProjectPanel::load(dir.path().to_path_buf());
        panel.begin_dialog(Dialog::CreateTemplate{name:"草稿模板".into(),source:None,from_project:false});
        assert!(!panel.can_restart());assert!(panel.leave_settings());assert!(panel.dialog.is_none());assert!(panel.db.templates.is_empty());
        panel.apply_dialog(&Dialog::CreateTemplate{name:"模板".into(),source:None,from_project:false}).unwrap();
        let id=panel.template_selected.unwrap();let t=Target{area:Area::Template(id),id};
        panel.prop_action(t,PropAction::Add);panel.draft.as_mut().unwrap().value="未保存".into();panel.observe_draft();
        assert!(!panel.leave_settings());assert!(panel.draft.is_some());
        panel.draft.as_mut().unwrap().key="说明".into();assert!(panel.leave_settings());assert!(panel.draft.is_none());
        assert_eq!(ProjectDb::load(&panel.path).unwrap().props(t).unwrap()["说明"],"未保存");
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
        let mut app=TodoApp{module:Module::Project,notes:NoteWorkspace::empty(sandbox.path().join("notes.json")),project,chat,right:RightWorkspace::default(),db:Database::default(),path:sandbox.path().join("tasks.json"),draft:None,view:View::All,status_filter:StatusFilter::default(),priority_filter:None,sort:Sort::Due,message:String::new(),load_failed:false,is_error:false,confirm_delete:false,preview:false,quick_add:String::new(),quick_open:false,font_ok:true,updates:updater::UpdateUi::default()};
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

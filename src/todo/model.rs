//! Pure task domain model; no filesystem or GUI dependency.
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Status {
    #[default]
    Todo,
    Doing,
    Blocked,
    Done,
}
impl Status {
    pub const ALL: [Self; 4] = [Self::Todo, Self::Doing, Self::Blocked, Self::Done];
    pub fn label(self) -> &'static str {
        match self {
            Self::Todo => "待办",
            Self::Doing => "进行中",
            Self::Blocked => "阻塞",
            Self::Done => "已完成",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusFilter {
    selected: [bool; 4],
}
impl Default for StatusFilter {
    fn default() -> Self {
        Self {
            selected: [true, true, true, false],
        }
    }
}
impl StatusFilter {
    fn index(status: Status) -> usize {
        match status {
            Status::Todo => 0,
            Status::Doing => 1,
            Status::Blocked => 2,
            Status::Done => 3,
        }
    }
    pub fn matches(self, status: Status) -> bool {
        self.selected[Self::index(status)]
    }
    pub fn selected_mut(&mut self, status: Status) -> &mut bool {
        &mut self.selected[Self::index(status)]
    }
    pub fn set_all(&mut self, value: bool) {
        self.selected = [value; 4];
    }
    pub fn all(self) -> bool {
        self.selected.iter().all(|v| *v)
    }
    pub fn label(self) -> String {
        let labels: Vec<_> = Status::ALL
            .into_iter()
            .filter(|s| self.matches(*s))
            .map(Status::label)
            .collect();
        match labels.len() {
            0 => "未选状态".into(),
            4 => "全部状态".into(),
            1 | 2 => labels.join("、"),
            n => format!("已选 {n} 项"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub enum Priority {
    High,
    #[default]
    Medium,
    Low,
}
impl Priority {
    pub const ALL: [Self; 3] = [Self::High, Self::Medium, Self::Low];
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "高",
            Self::Medium => "中",
            Self::Low => "低",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub assignee: String,
    pub description: String,
    pub status: Status,
    pub priority: Priority,
    pub due: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}
impl Task {
    pub fn blank() -> Self {
        let now = Utc::now();
        Self {
            id: 0,
            title: String::new(),
            assignee: String::new(),
            description: String::new(),
            status: Status::Todo,
            priority: Priority::Medium,
            due: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        }
    }
    pub fn set_status(&mut self, status: Status) {
        self.status = status;
        self.updated_at = Utc::now();
        if status == Status::Done {
            if self.completed_at.is_none() {
                self.completed_at = Some(self.updated_at)
            }
        } else {
            self.completed_at = None;
        }
    }
    pub fn overdue(&self, now: DateTime<Local>) -> bool {
        self.status != Status::Done
            && self
                .due
                .as_deref()
                .and_then(|s| normalize_due(s).ok().flatten())
                .map(|s| {
                    if s.len() == 10 {
                        NaiveDate::parse_from_str(&s, "%Y-%m-%d").unwrap() < now.date_naive()
                    } else {
                        NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M").unwrap()
                            < now.naive_local()
                    }
                })
                .unwrap_or(false)
    }
    pub fn due_today(&self, now: DateTime<Local>) -> bool {
        self.status != Status::Done
            && self
                .due
                .as_deref()
                .map(|d| d.starts_with(&now.format("%Y-%m-%d").to_string()))
                .unwrap_or(false)
    }
}
pub fn normalize_due(s: &str) -> Result<Option<String>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(Some(d.format("%Y-%m-%d").to_string()));
    }
    if let Ok(d) = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M") {
        return Ok(Some(d.format("%Y-%m-%d %H:%M").to_string()));
    }
    Err("截止时间请输入 YYYY-MM-DD 或 YYYY-MM-DD HH:MM".into())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Database {
    pub schema_version: u32,
    pub next_id: u64,
    pub tasks: Vec<Task>,
}
impl Default for Database {
    fn default() -> Self {
        Self {
            schema_version: 1,
            next_id: 1,
            tasks: vec![],
        }
    }
}
impl Database {
    pub fn upsert(&mut self, mut task: Task) -> Result<u64, String> {
        task.title = task.title.trim().to_owned();
        if task.title.is_empty() {
            return Err("请填写任务名称".into());
        }
        if task.title.chars().count() > 200 {
            return Err("任务名称不能超过 200 字".into());
        }
        task.assignee = task.assignee.trim().to_owned();
        if task.assignee.chars().count() > 100 {
            return Err("负责人不能超过 100 字".into());
        }
        if let Some(d) = &task.due {
            task.due = normalize_due(d)?;
        }
        let now = Utc::now();
        if task.id == 0 {
            task.id = self.next_id;
            self.next_id = self.next_id.checked_add(1).ok_or("任务 ID 已达上限")?;
            task.created_at = now;
        }
        task.set_status(task.status);
        let id = task.id;
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            *t = task
        } else {
            self.tasks.push(task)
        }
        Ok(id)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum View {
    All,
    Today,
    Overdue,
    High,
}
impl View {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "全部任务",
            Self::Today => "今天到期",
            Self::Overdue => "已逾期",
            Self::High => "高优先级",
        }
    }
    pub(super) fn matches(self, t: &Task, now: DateTime<Local>) -> bool {
        match self {
            Self::All => true,
            Self::Today => t.due_today(now),
            Self::Overdue => t.overdue(now),
            Self::High => t.status != Status::Done && t.priority == Priority::High,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sort {
    Due,
    Priority,
    Newest,
}
impl Sort {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Due => "按截止时间",
            Self::Priority => "按优先级",
            Self::Newest => "按创建时间",
        }
    }
}
pub(super) fn due_date(s: &str) -> Option<NaiveDate> {
    s.get(..10)
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
}
pub(super) fn month_start(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap_or(d)
}
pub(super) fn choose_date(s: &mut String, date: NaiveDate) {
    let time = s
        .get(10..)
        .filter(|suffix| suffix.starts_with(' '))
        .unwrap_or("");
    *s = format!("{}{time}", date.format("%Y-%m-%d"));
}
pub(super) fn days_of_month(month: NaiveDate) -> u32 {
    (28..=31)
        .rev()
        .find(|d| month.with_day(*d).is_some())
        .unwrap_or(28)
}

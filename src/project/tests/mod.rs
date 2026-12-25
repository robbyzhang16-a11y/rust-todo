//! Project regression suite, organized by responsibility.
mod model;
mod snapshot;
mod storage;
mod ui;

use super::model::{Effective, ProjectDb, Target};
use std::collections::BTreeMap;

fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
fn key(db: &ProjectDb, t: Target, name: &str) -> Effective {
    db.effective(t, true)
        .into_iter()
        .find(|p| p.key == name)
        .unwrap()
}

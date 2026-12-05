use std::collections::HashMap;

use crate::{providers::codex::Codex, storage::Entry};

pub const MAX_TEXT: usize = 512 * 1024;

#[derive(Default)]
pub struct Agent {
    pub server: Option<Codex>,
    pub pending: HashMap<u64, Pending>,
    pub replies: HashMap<String, Entry>,
}

impl Agent {
    pub fn busy(&self) -> bool {
        !self.replies.is_empty()
    }
}

pub enum Pending {
    Command,
    ShellInput,
}

pub fn append_bounded(target: &mut String, delta: &str, limit: usize) {
    let available = limit.saturating_sub(target.len());
    if available == 0 {
        return;
    }
    let mut end = available.min(delta.len());
    while !delta.is_char_boundary(end) {
        end -= 1;
    }
    target.push_str(&delta[..end]);
    if end < delta.len() {
        target.push_str("\n[Output limit reached]");
    }
}

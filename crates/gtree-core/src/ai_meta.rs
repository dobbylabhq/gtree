use crate::graph::CommitNode;

#[derive(Debug, Clone)]
pub struct AiMeta {
    pub oid: String,
    pub message: String,
    pub author: String,
    pub files_changed: u32,
    pub modules: Vec<String>,
}

impl AiMeta {
    pub fn from_commit(node: &CommitNode) -> Self {
        Self {
            oid: node.oid.clone(),
            message: node.message.clone(),
            author: node.author.clone(),
            files_changed: node.diff_stat.files_changed,
            modules: node.diff_stat.modules.clone(),
        }
    }
}

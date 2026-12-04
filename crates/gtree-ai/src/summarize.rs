use crate::client::AiClient;
use anyhow::Result;
use gtree_core::AiMeta;

/// 为单个 commit 生成一句话摘要（中文）
pub async fn summarize_commit(client: &AiClient, meta: &AiMeta) -> Result<String> {
    let modules = if meta.modules.is_empty() {
        "未知模块".to_string()
    } else {
        meta.modules.join(", ")
    };

    let prompt = format!(
        "用一句话（不超过30字）总结这个 git commit 的影响，输出中文，不要解释。\n\
         commit message: {}\n\
         作者: {}\n\
         变更: {} 个文件，+{} -{} 行\n\
         影响模块: {}",
        meta.message, meta.author, meta.files_changed, meta.insertions, meta.deletions, modules
    );

    client.complete(&prompt).await
}

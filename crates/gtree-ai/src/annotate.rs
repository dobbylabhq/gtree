use crate::{client::AiClient, summarize::summarize_commit};
use anyhow::Result;
use futures::future::join_all;
use gtree_core::AiMeta;

#[derive(Debug, Clone)]
pub struct Annotation {
    pub oid: String,
    pub text: String,
}

/// 批量标注 commits，最多 CONCURRENCY 个并发请求
pub async fn annotate_commits(
    client: &AiClient,
    metas: &[AiMeta],
) -> Vec<Result<Annotation>> {
    const CONCURRENCY: usize = 5;

    let chunks: Vec<&[AiMeta]> = metas.chunks(CONCURRENCY).collect();
    let mut results = Vec::new();

    for chunk in chunks {
        let tasks = chunk.iter().map(|meta| {
            let client = client.clone();
            let meta = meta.clone();
            async move {
                let text = summarize_commit(&client, &meta).await?;
                Ok::<Annotation, anyhow::Error>(Annotation {
                    oid: meta.oid.clone(),
                    text,
                })
            }
        });

        let chunk_results = join_all(tasks).await;
        results.extend(chunk_results);
    }

    results
}

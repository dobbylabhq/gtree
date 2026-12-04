use anyhow::Result;
use serde::{Deserialize, Serialize};

/// AI 提供商配置，从环境变量读取
#[derive(Debug, Clone)]
pub struct AiClient {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    client: reqwest::Client,
}

impl AiClient {
    pub fn from_env() -> Result<Self> {
        let provider = std::env::var("GTREE_AI_PROVIDER")
            .unwrap_or_else(|_| "anthropic".into());

        let (base_url, default_model) = match provider.as_str() {
            "anthropic" => (
                "https://api.anthropic.com/v1".into(),
                "claude-haiku-4-5-20251001".into(),
            ),
            "openai_compatible" => (
                std::env::var("GTREE_AI_BASE_URL")
                    .unwrap_or_else(|_| "http://localhost:11434/v1".into()),
                "llama3".into(),
            ),
            other => anyhow::bail!("unknown GTREE_AI_PROVIDER: {}", other),
        };

        Ok(Self {
            base_url,
            api_key: std::env::var("GTREE_AI_API_KEY").unwrap_or_default(),
            model: std::env::var("GTREE_AI_MODEL").unwrap_or(default_model),
            client: reqwest::Client::new(),
        })
    }

    pub async fn complete(&self, prompt: &str) -> Result<String> {
        #[derive(Serialize)]
        struct Request<'a> {
            model: &'a str,
            max_tokens: u32,
            messages: Vec<Message<'a>>,
        }

        #[derive(Serialize)]
        struct Message<'a> {
            role: &'a str,
            content: &'a str,
        }

        #[derive(Deserialize)]
        struct Response {
            content: Vec<Content>,
        }

        #[derive(Deserialize)]
        struct Content {
            text: String,
        }

        let body = Request {
            model: &self.model,
            max_tokens: 200,
            messages: vec![Message {
                role: "user",
                content: prompt,
            }],
        };

        let resp = self
            .client
            .post(format!("{}/messages", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await?
            .json::<Response>()
            .await?;

        Ok(resp.content.into_iter().map(|c| c.text).collect::<Vec<_>>().join(""))
    }
}

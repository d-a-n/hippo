//! LLM client: OpenAI-compatible chat/embeddings with optional Anthropic chat adapter.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use memory_core::{Error, LlmConfig, Result};
use serde_json::{json, Value};

pub use memory_core::fence::trust_boundary_preamble;
pub use memory_core::fence_untrusted;

const ANTHROPIC_DEFAULT_URL: &str = "https://api.anthropic.com";
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Pluggable backend; lets tests (and callers) run without network.
#[async_trait]
pub trait MockProvider: Send + Sync {
    async fn chat_json(
        &self,
        system: &str,
        user: &str,
        schema_name: &str,
        schema: &Value,
    ) -> Result<Value>;
    async fn chat_text(&self, system: &str, user: &str) -> Result<String>;
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>>;
}

/// Canned-response provider that needs no network.
#[derive(Debug, Clone)]
pub struct MockLlm {
    pub json: Value,
    pub text: String,
    pub dims: usize,
}

impl Default for MockLlm {
    fn default() -> Self {
        Self {
            json: json!({}),
            text: String::new(),
            dims: 8,
        }
    }
}

impl MockLlm {
    pub fn new(json: Value, text: impl Into<String>, dims: usize) -> Self {
        Self {
            json,
            text: text.into(),
            dims,
        }
    }

    /// Deterministic pseudo-embedding derived from the text bytes.
    fn vec_for(&self, text: &str) -> Vec<f32> {
        let mut v = vec![0f32; self.dims];
        for (i, b) in text.bytes().enumerate() {
            v[i % self.dims.max(1)] += b as f32 / 255.0;
        }
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 0.0 {
            v.iter_mut().for_each(|x| *x /= n);
        }
        v
    }
}

#[async_trait]
impl MockProvider for MockLlm {
    async fn chat_json(&self, _: &str, _: &str, _: &str, _: &Value) -> Result<Value> {
        Ok(self.json.clone())
    }
    async fn chat_text(&self, _: &str, _: &str) -> Result<String> {
        Ok(self.text.clone())
    }
    async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|t| self.vec_for(t)).collect())
    }
}

#[derive(Clone)]
pub struct LlmClient {
    cfg: LlmConfig,
    http: reqwest::Client,
    provider: Option<Arc<dyn MockProvider>>,
}

impl std::fmt::Debug for LlmClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmClient")
            .field("chat_model", &self.cfg.chat_model)
            .field("chat_configured", &self.chat_configured())
            .field("embed_configured", &self.embed_configured())
            .field("mock", &self.provider.is_some())
            .finish()
    }
}

impl LlmClient {
    pub fn from_config(cfg: &LlmConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(cfg.timeout_secs.max(1)))
            .build()
            .map_err(|e| Error::Llm(format!("http client init failed: {e}")))?;
        Ok(Self {
            cfg: cfg.clone(),
            http,
            provider: None,
        })
    }

    /// Client that delegates everything to `provider` (no network).
    pub fn with_provider(provider: Arc<dyn MockProvider>) -> Self {
        let mut c = Self::from_config(&LlmConfig::default()).expect("default http client");
        c.provider = Some(provider);
        c
    }

    pub fn chat_configured(&self) -> bool {
        self.provider.is_some() || self.cfg.chat_configured()
    }

    pub fn embed_configured(&self) -> bool {
        self.provider.is_some() || self.cfg.embed_configured()
    }

    pub async fn chat_json(
        &self,
        system: &str,
        user: &str,
        schema_name: &str,
        schema: &Value,
    ) -> Result<Value> {
        if let Some(p) = &self.provider {
            return p.chat_json(system, user, schema_name, schema).await;
        }
        self.require_chat()?;
        if self.use_anthropic() {
            let sys = format!(
                "{system}\n\nRespond with ONLY a single JSON object matching this JSON schema \
                 (name: {schema_name}), no prose, no code fences:\n{schema}"
            );
            let text = self.anthropic_chat(&sys, user).await?;
            return parse_json_loose(&text);
        }
        let (url, key) = self.openai_endpoint("chat/completions")?;
        let model = &self.cfg.chat_model;
        let messages = json!([{"role":"system","content":system},{"role":"user","content":user}]);
        let structured = json!({
            "model": model, "messages": messages,
            "response_format": {"type":"json_schema","json_schema":{"name":schema_name,"schema":schema,"strict":false}}
        });
        match self.post_openai(&url, key, &structured).await {
            Ok(v) => return parse_json_loose(&openai_content(&v)?),
            Err(OpenAiErr::Status(s, body)) if s == 400 || s == 422 => {
                tracing::debug!(status = s, %body, "json_schema unsupported; falling back to prompt-only JSON");
            }
            Err(e) => return Err(e.into()),
        }
        let fallback_system = format!(
            "{system}\n\nRespond with ONLY a single JSON object matching this JSON schema \
             (name: {schema_name}), no prose, no code fences:\n{schema}"
        );
        let body = json!({
            "model": model,
            "messages": [{"role":"system","content":fallback_system},{"role":"user","content":user}]
        });
        let v = self
            .post_openai(&url, key, &body)
            .await
            .map_err(Error::from)?;
        parse_json_loose(&openai_content(&v)?)
    }

    pub async fn chat_text(&self, system: &str, user: &str) -> Result<String> {
        if let Some(p) = &self.provider {
            return p.chat_text(system, user).await;
        }
        self.require_chat()?;
        if self.use_anthropic() {
            return self.anthropic_chat(system, user).await;
        }
        let (url, key) = self.openai_endpoint("chat/completions")?;
        let body = json!({
            "model": self.cfg.chat_model,
            "messages": [{"role":"system","content":system},{"role":"user","content":user}]
        });
        let v = self
            .post_openai(&url, key, &body)
            .await
            .map_err(Error::from)?;
        openai_content(&v)
    }

    pub async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if let Some(p) = &self.provider {
            return p.embed(texts).await;
        }
        if texts.is_empty() {
            return Ok(vec![]);
        }
        if !self.cfg.embed_configured() {
            return Err(Error::Llm(
                "embeddings not configured: set llm.base_url and llm.api_key (OpenAI-compatible); \
                 Anthropic does not provide embeddings"
                    .into(),
            ));
        }
        let (url, key) = self.openai_endpoint("embeddings")?;
        let body = json!({"model": self.cfg.embed_model, "input": texts});
        let v = self
            .post_openai(&url, key, &body)
            .await
            .map_err(Error::from)?;
        let data = v["data"]
            .as_array()
            .ok_or_else(|| Error::Llm("embeddings response missing `data`".into()))?;
        let mut items: Vec<(usize, Vec<f32>)> = data
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let idx = d["index"].as_u64().map(|x| x as usize).unwrap_or(i);
                let emb = d["embedding"]
                    .as_array()
                    .ok_or_else(|| Error::Llm("embedding item missing `embedding`".into()))?
                    .iter()
                    .map(|x| x.as_f64().unwrap_or(0.0) as f32)
                    .collect::<Vec<_>>();
                Ok((idx, emb))
            })
            .collect::<Result<_>>()?;
        items.sort_by_key(|(i, _)| *i);
        if items.len() != texts.len() {
            return Err(Error::Llm(format!(
                "embeddings returned {} vectors for {} inputs",
                items.len(),
                texts.len()
            )));
        }
        Ok(items.into_iter().map(|(_, e)| e).collect())
    }

    // ---- internals ----

    fn use_anthropic(&self) -> bool {
        self.cfg.anthropic_api_key.is_some()
    }

    fn require_chat(&self) -> Result<()> {
        if self.cfg.chat_configured() {
            Ok(())
        } else {
            Err(Error::Llm(
                "chat not configured: set llm.base_url + llm.api_key (OpenAI-compatible) \
                 or llm.anthropic_api_key"
                    .into(),
            ))
        }
    }

    fn openai_endpoint(&self, path: &str) -> Result<(String, &str)> {
        match (&self.cfg.base_url, &self.cfg.api_key) {
            (Some(b), Some(k)) => Ok((format!("{}/{path}", b.trim_end_matches('/')), k.as_str())),
            _ => Err(Error::Llm(
                "llm.base_url and llm.api_key are required".into(),
            )),
        }
    }

    async fn post_openai(
        &self,
        url: &str,
        key: &str,
        body: &Value,
    ) -> std::result::Result<Value, OpenAiErr> {
        let started = Instant::now();
        let host = url_host(url);
        let op = if url.contains("/embeddings") {
            "embed"
        } else {
            "chat"
        };
        let model = if op == "embed" {
            self.cfg.embed_model.as_str()
        } else {
            self.cfg.chat_model.as_str()
        };
        let resp = self
            .http
            .post(url)
            .bearer_auth(key)
            .json(body)
            .send()
            .await
            .map_err(|e| OpenAiErr::Other(format!("request to {url} failed: {e}")))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| OpenAiErr::Other(format!("read body: {e}")))?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        if !status.is_success() {
            tracing::debug!(
                provider = "openai",
                %op,
                %model,
                host,
                status = status.as_u16(),
                elapsed_ms,
                "llm request failed"
            );
            return Err(OpenAiErr::Status(status.as_u16(), truncate(&text, 500)));
        }
        tracing::debug!(
            provider = "openai",
            %op,
            %model,
            host,
            status = status.as_u16(),
            elapsed_ms,
            "llm request ok"
        );
        serde_json::from_str(&text)
            .map_err(|e| OpenAiErr::Other(format!("invalid JSON response: {e}")))
    }

    async fn anthropic_chat(&self, system: &str, user: &str) -> Result<String> {
        let started = Instant::now();
        let key = self.cfg.anthropic_api_key.as_deref().unwrap_or_default();
        let base = self
            .cfg
            .anthropic_base_url
            .as_deref()
            .unwrap_or(ANTHROPIC_DEFAULT_URL)
            .trim_end_matches('/');
        let base = base.strip_suffix("/v1").unwrap_or(base);
        let url = format!("{base}/v1/messages");
        let host = url_host(&url);
        let model = self.cfg.anthropic_model.as_str();
        let body = json!({
            "model": self.cfg.anthropic_model,
            "max_tokens": 4096,
            "system": system,
            "messages": [{"role":"user","content":user}]
        });
        let resp = self
            .http
            .post(&url)
            .header("x-api-key", key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .json(&body)
            .send()
            .await
            .map_err(|e| Error::Llm(format!("anthropic request failed: {e}")))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| Error::Llm(format!("anthropic read body: {e}")))?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        if !status.is_success() {
            tracing::debug!(
                provider = "anthropic",
                op = "chat",
                %model,
                host,
                status = status.as_u16(),
                elapsed_ms,
                "llm request failed"
            );
            return Err(Error::Llm(format!(
                "anthropic HTTP {}: {}",
                status.as_u16(),
                truncate(&text, 500)
            )));
        }
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| Error::Llm(format!("anthropic invalid JSON: {e}")))?;
        let out: String = v["content"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default();
        if out.is_empty() {
            tracing::debug!(
                provider = "anthropic",
                op = "chat",
                %model,
                host,
                status = status.as_u16(),
                elapsed_ms,
                "llm request failed"
            );
            return Err(Error::Llm("anthropic response had no text content".into()));
        }
        tracing::debug!(
            provider = "anthropic",
            op = "chat",
            %model,
            host,
            status = status.as_u16(),
            elapsed_ms,
            "llm request ok"
        );
        Ok(out)
    }
}

enum OpenAiErr {
    Status(u16, String),
    Other(String),
}

impl From<OpenAiErr> for Error {
    fn from(e: OpenAiErr) -> Self {
        match e {
            OpenAiErr::Status(s, b) => Error::Llm(format!("HTTP {s}: {b}")),
            OpenAiErr::Other(m) => Error::Llm(m),
        }
    }
}

fn openai_content(v: &Value) -> Result<String> {
    v["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::Llm("chat response missing choices[0].message.content".into()))
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Host portion of a URL for logs (no path, query, or credentials).
fn url_host(url: &str) -> &str {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    rest.split('/').next().unwrap_or(rest)
}

/// Parse JSON, tolerating code fences and surrounding prose.
fn parse_json_loose(text: &str) -> Result<Value> {
    let t = text.trim();
    if let Ok(v) = serde_json::from_str(t) {
        return Ok(v);
    }
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```"))
        .unwrap_or(t);
    let t = t.strip_suffix("```").unwrap_or(t).trim();
    if let Ok(v) = serde_json::from_str(t) {
        return Ok(v);
    }
    if let (Some(a), Some(b)) = (t.find('{'), t.rfind('}')) {
        if a < b {
            if let Ok(v) = serde_json::from_str(&t[a..=b]) {
                return Ok(v);
            }
        }
    }
    Err(Error::Llm(format!(
        "model did not return valid JSON: {}",
        truncate(text, 200)
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mock_works() {
        let c = LlmClient::with_provider(Arc::new(MockLlm::new(json!({"ok": true}), "hi", 4)));
        assert_eq!(
            c.chat_json("s", "u", "n", &json!({})).await.unwrap()["ok"],
            true
        );
        assert_eq!(c.chat_text("s", "u").await.unwrap(), "hi");
        let e = c.embed(&["a".into(), "b".into()]).await.unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].len(), 4);
    }

    #[tokio::test]
    async fn unconfigured_errors_clearly() {
        let c = LlmClient::from_config(&LlmConfig::default()).unwrap();
        let err = c.chat_text("s", "u").await.unwrap_err();
        assert!(matches!(err, Error::Llm(ref m) if m.contains("not configured")));
        let err = c.embed(&["x".into()]).await.unwrap_err();
        assert!(matches!(err, Error::Llm(ref m) if m.contains("not configured")));
    }

    #[test]
    fn loose_json_parsing() {
        assert_eq!(parse_json_loose("```json\n{\"a\":1}\n```").unwrap()["a"], 1);
        assert_eq!(parse_json_loose("Sure: {\"a\":2} done").unwrap()["a"], 2);
        assert!(parse_json_loose("nope").is_err());
    }
}

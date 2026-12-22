//! Online chat models (any OpenAI-compatible API: OpenAI, DeepSeek, Moonshot, Qwen, Ollama, …) and the
//! HTTP agent shared with the model downloads.

use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use ureq::config::Config;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::Agent;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiConfig {
    /// which preset the user picked (informational), e.g. "deepseek"
    #[serde(default)]
    pub provider: String,
    /// e.g. `https://api.deepseek.com`; `/chat/completions` is appended
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub key: String,
}

impl ApiConfig {
    pub fn complete(&self) -> bool {
        !self.base_url.trim().is_empty() && !self.model.trim().is_empty()
    }

    /// The host the questions are sent to, for telling the user.
    pub fn host(&self) -> String {
        let u = self.base_url.trim();
        let u = u.split("://").nth(1).unwrap_or(u);
        u.split('/').next().unwrap_or(u).to_string()
    }

    fn url(&self) -> String {
        format!("{}/chat/completions", self.base_url.trim().trim_end_matches('/'))
    }
}

/// An HTTP agent that trusts the operating system's certificates (company proxies re-sign traffic) and
/// follows the proxy settings of the environment.
pub fn agent() -> Agent {
    let config = Config::builder()
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .build();
    Agent::new_with_config(config)
}

/// A short, readable message for a failed response.
pub fn http_error(status: u16, body: &str) -> anyhow::Error {
    let detail: String = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.chars().take(300).collect());
    anyhow!("HTTP {status}: {}", detail.trim())
}

/// Streams the answer to `messages` (role, text) through `on_text`, which returns false to stop.
pub fn chat(api: &ApiConfig, messages: &[(String, String)], max_tokens: usize, cancel: &AtomicBool, on_text: &mut dyn FnMut(&str) -> bool) -> Result<String> {
    if !api.complete() {
        return Err(anyhow!("在线接口还没有配置完整（接口地址和模型名）"));
    }
    let body = serde_json::json!({
        "model": api.model.trim(),
        "messages": messages.iter().map(|(r, c)| serde_json::json!({ "role": r, "content": c })).collect::<Vec<_>>(),
        "stream": true,
        "max_tokens": max_tokens,
        "temperature": 0.2,
    });
    let mut req = agent().post(&api.url()).header("Content-Type", "application/json");
    if !api.key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", api.key.trim()));
    }
    let mut resp = req.send_json(&body).map_err(|e| anyhow!("无法连接 {}：{e}", api.host()))?;
    let status = resp.status().as_u16();
    if status != 200 {
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(http_error(status, &text));
    }
    let mut answer = String::new();
    for line in BufReader::new(resp.body_mut().as_reader()).lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let line = line.map_err(|e| anyhow!("连接中断：{e}"))?;
        let Some(data) = line.strip_prefix("data:") else { continue };
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(data) else { continue };
        if let Some(piece) = v["choices"][0]["delta"]["content"].as_str() {
            if piece.is_empty() {
                continue;
            }
            answer.push_str(piece);
            if !on_text(piece) {
                break;
            }
        }
    }
    Ok(answer)
}

/// Sends one tiny request to check the address, the key and the model name.
pub fn test(api: &ApiConfig) -> Result<String> {
    let cancel = AtomicBool::new(false);
    let mut got = String::new();
    chat(api, &[("user".into(), "Reply with the single word: ok".into())], 8, &cancel, &mut |p| {
        got.push_str(p);
        false
    })?;
    Ok(got.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_is_taken_from_the_base_url() {
        let a = ApiConfig { base_url: "https://api.deepseek.com/v1/".into(), ..Default::default() };
        assert_eq!(a.host(), "api.deepseek.com");
        assert_eq!(a.url(), "https://api.deepseek.com/v1/chat/completions");
    }

    /// Needs the network: one byte of a model file over HTTPS with the system's certificates.
    #[test]
    #[ignore]
    fn the_model_host_is_reachable() {
        let r = agent().get("https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf").header("Range", "bytes=0-0").call().unwrap();
        assert!(r.status().as_u16() == 206 || r.status().as_u16() == 200, "{}", r.status());
    }
}

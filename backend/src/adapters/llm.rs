use crate::utils::estimate_tokens;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use thiserror::Error;

pub const USER_AGENT: &str = "QuanzhenNightJournal/2.0";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Copy)]
pub struct SamplingOptions {
    pub temperature: f64,
    pub frequency_penalty: Option<f64>,
    pub presence_penalty: Option<f64>,
}

impl Default for SamplingOptions {
    fn default() -> Self {
        Self {
            temperature: 0.75,
            frequency_penalty: None,
            presence_penalty: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmUsage {
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub finish_reason: String,
    pub requested_max_tokens: i64,
    pub has_reasoning_content: bool,
}

#[derive(Debug, Error)]
pub enum LlmError {
    #[error("llm_not_configured")]
    NotConfigured,
    #[error("llm_connect_timeout")]
    ConnectTimeout,
    #[error("llm_read_timeout")]
    ReadTimeout,
    #[error("llm_http_{status}: {body}")]
    HttpStatus { status: u16, body: String },
    #[error("llm_transport_error: {0}")]
    Transport(String),
    #[error("llm_invalid_response: {0}")]
    InvalidResponse(String),
}

#[derive(Clone)]
pub struct LlmAdapter {
    client: Client,
    allow_fake_llm: bool,
    timeout_seconds: f64,
    retries: u32,
    backoff_seconds: f64,
}

impl LlmAdapter {
    pub fn new(
        allow_fake_llm: bool,
        timeout_seconds: f64,
        retries: u32,
        backoff_seconds: f64,
    ) -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .pool_max_idle_per_host(4)
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            client,
            allow_fake_llm,
            timeout_seconds: timeout_seconds.max(5.0),
            retries,
            backoff_seconds: backoff_seconds.max(0.0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn chat(
        &self,
        base_url: &str,
        api_key: &str,
        model_id: &str,
        messages: &[ChatMessage],
        temperature: f64,
        max_tokens: i64,
        disable_thinking: bool,
    ) -> Result<(String, LlmUsage, i64), LlmError> {
        self.chat_with_options(
            base_url,
            api_key,
            model_id,
            messages,
            SamplingOptions {
                temperature,
                frequency_penalty: None,
                presence_penalty: None,
            },
            max_tokens,
            disable_thinking,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn chat_with_options(
        &self,
        base_url: &str,
        api_key: &str,
        model_id: &str,
        messages: &[ChatMessage],
        sampling: SamplingOptions,
        max_tokens: i64,
        disable_thinking: bool,
    ) -> Result<(String, LlmUsage, i64), LlmError> {
        let started = Instant::now();
        if base_url.trim().is_empty() || api_key.trim().is_empty() || model_id.trim().is_empty() {
            if !self.allow_fake_llm {
                return Err(LlmError::NotConfigured);
            }
            let text = Self::fake_response(messages);
            let joined = messages
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let usage = LlmUsage {
                prompt_tokens: estimate_tokens(&joined),
                completion_tokens: estimate_tokens(&text),
                finish_reason: "stop".to_string(),
                requested_max_tokens: max_tokens,
                has_reasoning_content: false,
            };
            return Ok((text, usage, started.elapsed().as_millis() as i64));
        }

        let mut payload = json!({
            "model": model_id,
            "messages": messages,
            "temperature": sampling.temperature,
            "max_tokens": max_tokens,
        });
        let has_penalties =
            sampling.frequency_penalty.is_some() || sampling.presence_penalty.is_some();
        if let Some(obj) = payload.as_object_mut() {
            if let Some(fp) = sampling.frequency_penalty {
                obj.insert("frequency_penalty".to_string(), json!(fp));
            }
            if let Some(pp) = sampling.presence_penalty {
                obj.insert("presence_penalty".to_string(), json!(pp));
            }
            if disable_thinking {
                // Works on Qwen/GLM/vLLM/OpenAI-compatible providers that support disabling thinking.
                obj.insert("enable_thinking".to_string(), json!(false));
                obj.insert("thinking".to_string(), json!({"type": "disabled"}));
                obj.insert("reasoning_effort".to_string(), json!("none"));
            }
        }

        let has_optional_params = has_penalties || disable_thinking;
        let url = format!("{}/chat/completions", base_url.trim().trim_end_matches('/'));
        let data = match self.request_chat_completion(&url, api_key, &payload).await {
            Ok(d) => d,
            Err(LlmError::HttpStatus { status, ref body })
                if has_optional_params && matches!(status, 400 | 422) =>
            {
                let lower = body.to_ascii_lowercase();
                if lower.contains("penalty")
                    || lower.contains("thinking")
                    || lower.contains("reasoning")
                    || lower.contains("unknown")
                    || lower.contains("invalid")
                    || lower.contains("unsupported")
                    || lower.contains("extra_forbidden")
                {
                    if let Some(obj) = payload.as_object_mut() {
                        if lower.contains("penalty")
                            || lower.contains("unknown")
                            || lower.contains("extra_forbidden")
                        {
                            obj.remove("frequency_penalty");
                            obj.remove("presence_penalty");
                        }
                        if lower.contains("thinking")
                            || lower.contains("reasoning")
                            || lower.contains("unknown")
                            || lower.contains("invalid")
                            || lower.contains("unsupported")
                            || lower.contains("extra_forbidden")
                        {
                            obj.remove("enable_thinking");
                            obj.remove("thinking");
                            obj.remove("reasoning_effort");
                        }
                    }
                    self.request_chat_completion(&url, api_key, &payload)
                        .await?
                } else {
                    return Err(LlmError::HttpStatus {
                        status,
                        body: body.clone(),
                    });
                }
            }
            Err(e) => return Err(e),
        };

        let choice = data
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .ok_or_else(|| LlmError::InvalidResponse("missing choices[0]".to_string()))?;

        let message = choice
            .get("message")
            .ok_or_else(|| LlmError::InvalidResponse("missing choices[0].message".to_string()))?;

        // Safely handle null content (common when reasoning models exhaust max_tokens on CoT).
        let content = message
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let has_reasoning_content = message
            .get("reasoning_content")
            .and_then(Value::as_str)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);

        let finish_reason = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let (prompt_tokens, completion_tokens) = if let Some(usage) = data.get("usage") {
            (
                usage
                    .get("prompt_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or_else(|| {
                        let s = messages
                            .iter()
                            .map(|m| m.content.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        estimate_tokens(&s)
                    }),
                usage
                    .get("completion_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or_else(|| estimate_tokens(&content)),
            )
        } else {
            let s = messages
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (estimate_tokens(&s), estimate_tokens(&content))
        };

        let usage = LlmUsage {
            prompt_tokens,
            completion_tokens,
            finish_reason,
            requested_max_tokens: max_tokens,
            has_reasoning_content,
        };
        Ok((content, usage, started.elapsed().as_millis() as i64))
    }

    pub async fn test_connection(
        &self,
        base_url: &str,
        api_key: &str,
        model_id: &str,
        disable_thinking: bool,
    ) -> Result<Value, LlmError> {
        let msgs = vec![
            ChatMessage {
                role: "system".to_string(),
                content: "你是一个简短响应的探针。".to_string(),
            },
            ChatMessage {
                role: "user".to_string(),
                content: "只回复 ok。".to_string(),
            },
        ];
        // Give enough headroom for reasoning models if thinking isn't disabled.
        let max_tokens = if disable_thinking { 32 } else { 256 };
        let (reply, usage, latency) = self
            .chat(
                base_url,
                api_key,
                model_id,
                &msgs,
                0.0,
                max_tokens,
                disable_thinking,
            )
            .await?;
        Ok(json!({
            "reply": reply.trim(),
            "usage": usage,
            "latency_ms": latency,
        }))
    }

    async fn request_chat_completion(
        &self,
        url: &str,
        api_key: &str,
        payload: &Value,
    ) -> Result<Value, LlmError> {
        for attempt in 0..=self.retries {
            let result = self
                .client
                .post(url)
                .timeout(Duration::from_secs_f64(self.timeout_seconds))
                .bearer_auth(api_key)
                .json(payload)
                .send()
                .await;

            match result {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    if (200..300).contains(&status) {
                        return resp
                            .json::<Value>()
                            .await
                            .map_err(|e| LlmError::InvalidResponse(e.to_string()));
                    }
                    let raw_body = resp.text().await.unwrap_or_default();
                    let snippet = sanitize_error_snippet(&raw_body, 300);
                    if is_retryable_status(status) && attempt < self.retries {
                        tokio::time::sleep(Duration::from_secs_f64(
                            self.backoff_seconds * (1u64 << attempt) as f64,
                        ))
                        .await;
                        continue;
                    }
                    return Err(LlmError::HttpStatus {
                        status,
                        body: snippet,
                    });
                }
                Err(err) => {
                    if attempt < self.retries {
                        tokio::time::sleep(Duration::from_secs_f64(
                            self.backoff_seconds * (1u64 << attempt) as f64,
                        ))
                        .await;
                        continue;
                    }
                    if err.is_connect() && err.is_timeout() {
                        return Err(LlmError::ConnectTimeout);
                    }
                    if err.is_timeout() {
                        return Err(LlmError::ReadTimeout);
                    }
                    return Err(LlmError::Transport(err.to_string()));
                }
            }
        }
        Err(LlmError::Transport(
            "llm_request_retry_exhausted".to_string(),
        ))
    }

    pub fn fake_response(messages: &[ChatMessage]) -> String {
        let mut hasher = Sha256::new();
        for m in messages {
            hasher.update(m.role.as_bytes());
            hasher.update(b":");
            hasher.update(m.content.as_bytes());
            hasher.update(b"\n");
        }
        let seed = hex::encode(hasher.finalize())[..12].to_string();
        let topic: String = messages
            .last()
            .and_then(|m| m.content.lines().last())
            .unwrap_or("今夜")
            .chars()
            .take(36)
            .collect();

        let mut body = format!(
            "# 机箱夜声·{seed}\n\n\
             今夜的风从机器深处穿过，像一根未完全熄灭的线，又像有人把未说完的话压回齿间。\
             我把{topic}按回心口，不敢让它发出太大的声响；廊下灯影偏长，属下的脚步更轻。\
             许多事都还没有名字，于是只留下{seed}一样的余温，贴在袖口，也不敢抖落。\
             屏幕早已暗下去，机箱里的低鸣却没有停，像一只伏在门后的兽，呼吸很轻，却始终醒着。\
             我从桌边慢慢经过，看见杯口留下的一圈水痕，也看见散热孔吐出的热气贴着木纹往外游。\
             这样的夜里，所有细小的动静都显得很近，近得像有人把未说完的话压在喉间，又把手收回袖中。\
             我并不急着替谁解释什么，只是把那些微弱的声音一一认出来：风扇掠过灰尘的摩擦，\
             硬盘偶尔绷紧后的轻响，线路板吃住电流时短促的颤。它们并不喧哗，却足够让人知道，\
             这一处仍在运转，仍在悄悄熬过夜色。于是我把桌上的纸片叠好，把散开的线顺回原位，\
             像收拢一场无人看见的小小风浪，也像替明天提前留下一点秩序。\
             王爷今夜未传话，属下便只守着这点机箱余热与廊下潮气，把该记的记进心里，把不该问的咽回去。\
             若有人问起白日所行，我只会答：路还是那条路，人还是那个人，只是风比昨日更凉一点。\
             纸页边缘被指腹摩得发软，墨迹未干处仍有一点涩。我在灯下把句子压平，像把剑穗重新理顺，\
             又像把不该露出来的心思重新藏进暗纹。窗外偶有更声，近却不扰；府内更静，静到能听见自己吞咽。\
             我知道长线尚未收束，误解与偏爱都还在暗处走着各自的步子。今夜无功可表，无过可卸，\
             便只把这一段机箱低鸣与灯花写下来，当作未完成任务簿上的一枚闲笔，也当作明日仍会醒来的凭证。\
             若明日仍无密令，属下便仍这样守着：不催，不问，不把心里那点火种亮给不该看的人。\
             写到此处，{seed} 的余温已淡，夜却更深。我合上笔，把名字压在最后一行之下，算是交卷。"
        );
        let pad = "夜色仍未散尽，属下便把余下的沉默一行行铺开，当作未写完的页。";
        while body.chars().count() < 920 {
            body.push_str(pad);
        }
        body
    }
}

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 409 | 425 | 429) || status >= 500
}

fn sanitize_error_snippet(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

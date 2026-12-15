use crate::config::Config;
use crate::media::{self, LoadedImage};
use crate::model::{Message, Role, ToolCall};
use crate::tools;
use crate::update::ReleaseInfo;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum AsyncEvent {
    Stream(StreamEvent),
    ModelsFetched {
        result: Result<Vec<String>, String>,
    },
    ImageLoaded {
        key: String,
        result: Result<LoadedImage, String>,
    },
    ToolFinished {
        topic_id: Uuid,
        tool_call_id: String,
        tool_name: String,
        output: String,
        duration_ms: u64,
        is_error: bool,
    },
    UpdateChecked(Option<ReleaseInfo>),
    UpdateCompleted(Result<String, String>),
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Delta {
        topic_id: Uuid,
        message_id: Uuid,
        content: Option<String>,
        reasoning: Option<String>,
    },
    Done {
        topic_id: Uuid,
        message_id: Uuid,
        tool_calls: Vec<ToolCall>,
    },
    Error {
        topic_id: Uuid,
        message_id: Uuid,
        error: String,
    },
}

#[derive(Debug, Serialize)]
struct ChatRequest {
    model: String,
    messages: Vec<ApiMessage>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<Value>>,
}

#[derive(Debug, Serialize)]
struct ApiMessage {
    role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<ApiContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<ApiToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct ApiToolCall {
    id: String,
    #[serde(rename = "type")]
    kind: &'static str,
    function: ApiFunctionCall,
}

#[derive(Debug, Serialize)]
struct ApiFunctionCall {
    name: String,
    arguments: String,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum ApiContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ContentPart {
    Text { text: String },
    ImageUrl { image_url: ImageUrlObj },
}

#[derive(Debug, Serialize)]
struct ImageUrlObj {
    url: String,
}

#[derive(Debug, Deserialize)]
struct StreamChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
}

#[derive(Debug, Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: Option<StreamDelta>,
    #[serde(default)]
    message: Option<NonStreamMessage>,
}

#[derive(Debug, Deserialize)]
struct StreamDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<StreamToolCallDelta>>,
}

#[derive(Debug, Deserialize)]
struct StreamToolCallDelta {
    #[serde(default)]
    index: usize,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<StreamFunctionDelta>,
}

#[derive(Debug, Deserialize)]
struct StreamFunctionDelta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Debug, Deserialize)]
struct NonStreamMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<NonStreamToolCall>>,
}

#[derive(Debug, Deserialize)]
struct NonStreamToolCall {
    #[serde(default)]
    id: String,
    #[serde(default)]
    function: Option<NonStreamFunction>,
}

#[derive(Debug, Deserialize)]
struct NonStreamFunction {
    #[serde(default)]
    name: String,
    #[serde(default)]
    arguments: String,
}

#[derive(Debug, Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<ModelEntry>,
    #[serde(default)]
    models: Vec<OllamaModelEntry>,
}

#[derive(Debug, Deserialize)]
struct ModelEntry {
    id: String,
}

#[derive(Debug, Deserialize)]
struct OllamaModelEntry {
    #[serde(default)]
    name: String,
    #[serde(default)]
    id: String,
}

pub async fn fetch_models(
    base_url: String,
    api_key: String,
    tx: mpsc::UnboundedSender<AsyncEvent>,
) {
    let result = run_fetch_models(&base_url, &api_key)
        .await
        .map_err(|e| e.to_string());
    let _ = tx.send(AsyncEvent::ModelsFetched { result });
}

async fn run_fetch_models(base_url: &str, api_key: &str) -> anyhow::Result<Vec<String>> {
    if base_url.trim().is_empty() {
        anyhow::bail!("base_url is empty");
    }
    let url = Config::models_url_from_base(base_url);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()?;

    let mut req = client.get(&url).header("Accept", "application/json");
    if !api_key.trim().is_empty() {
        req = req.bearer_auth(api_key.trim());
    }

    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let preview = if body.len() > 240 {
            format!("{}…", &body[..body.floor_char_boundary(240)])
        } else {
            body
        };
        anyhow::bail!("HTTP {} from {}: {}", status.as_u16(), url, preview.trim());
    }

    let body = resp.text().await?;
    let mut ids: Vec<String> = if let Ok(parsed) = serde_json::from_str::<ModelsResponse>(&body) {
        if !parsed.data.is_empty() {
            parsed.data.into_iter().map(|m| m.id).collect()
        } else {
            parsed
                .models
                .into_iter()
                .filter_map(|m| {
                    if !m.id.is_empty() {
                        Some(m.id)
                    } else if !m.name.is_empty() {
                        Some(m.name)
                    } else {
                        None
                    }
                })
                .collect()
        }
    } else if let Ok(list) = serde_json::from_str::<Vec<ModelEntry>>(&body) {
        list.into_iter().map(|m| m.id).collect()
    } else {
        anyhow::bail!("Unexpected /models JSON format from {url}");
    };

    ids.retain(|s| !s.trim().is_empty());
    ids.sort();
    ids.dedup();
    Ok(ids)
}

pub async fn stream_chat(
    config: Config,
    history: Vec<Message>,
    topic_id: Uuid,
    message_id: Uuid,
    allow_tools: bool,
    tx: mpsc::UnboundedSender<AsyncEvent>,
) {
    let result = run_stream(&config, &history, topic_id, message_id, allow_tools, &tx).await;
    match result {
        Ok(tool_calls) => {
            let _ = tx.send(AsyncEvent::Stream(StreamEvent::Done {
                topic_id,
                message_id,
                tool_calls,
            }));
        }
        Err(err) => {
            let _ = tx.send(AsyncEvent::Stream(StreamEvent::Error {
                topic_id,
                message_id,
                error: err.to_string(),
            }));
        }
    }
}

fn build_api_messages(config: &Config, history: &[Message]) -> Vec<ApiMessage> {
    let mut api_messages = Vec::with_capacity(history.len() + 1);
    if !config.system_prompt.trim().is_empty() {
        api_messages.push(ApiMessage {
            role: Role::System.as_api_str().to_string(),
            content: Some(ApiContent::Text(config.system_prompt.clone())),
            tool_calls: None,
            tool_call_id: None,
        });
    }

    for msg in history {
        match msg.role {
            Role::Tool => {
                if let Some(call_id) = &msg.tool_call_id {
                    api_messages.push(ApiMessage {
                        role: Role::Tool.as_api_str().to_string(),
                        content: Some(ApiContent::Text(msg.content.clone())),
                        tool_calls: None,
                        tool_call_id: Some(call_id.clone()),
                    });
                }
            }
            Role::Assistant => {
                if msg.content.trim().is_empty() && msg.tool_calls.is_empty() {
                    continue;
                }
                let tc = if msg.tool_calls.is_empty() {
                    None
                } else {
                    Some(
                        msg.tool_calls
                            .iter()
                            .map(|c| ApiToolCall {
                                id: c.id.clone(),
                                kind: "function",
                                function: ApiFunctionCall {
                                    name: c.name.clone(),
                                    arguments: c.arguments.clone(),
                                },
                            })
                            .collect(),
                    )
                };
                let content = if msg.content.is_empty() && tc.is_some() {
                    None
                } else {
                    Some(ApiContent::Text(msg.content.clone()))
                };
                api_messages.push(ApiMessage {
                    role: Role::Assistant.as_api_str().to_string(),
                    content,
                    tool_calls: tc,
                    tool_call_id: None,
                });
            }
            _ => {
                let content = if msg.attachments.is_empty() {
                    ApiContent::Text(msg.content.clone())
                } else {
                    let mut parts = Vec::with_capacity(msg.attachments.len() + 1);
                    if !msg.content.trim().is_empty() {
                        parts.push(ContentPart::Text {
                            text: msg.content.clone(),
                        });
                    }
                    for att in &msg.attachments {
                        match media::attachment_to_data_url(att) {
                            Ok(url) => parts.push(ContentPart::ImageUrl {
                                image_url: ImageUrlObj { url },
                            }),
                            Err(_) => parts.push(ContentPart::Text {
                                text: format!("[Attached image unavailable: {}]", att.name),
                            }),
                        }
                    }
                    ApiContent::Parts(parts)
                };
                api_messages.push(ApiMessage {
                    role: msg.role.as_api_str().to_string(),
                    content: Some(content),
                    tool_calls: None,
                    tool_call_id: None,
                });
            }
        }
    }

    api_messages
}

async fn run_stream(
    config: &Config,
    history: &[Message],
    topic_id: Uuid,
    message_id: Uuid,
    allow_tools: bool,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
) -> anyhow::Result<Vec<ToolCall>> {
    let url = config.endpoint_url();
    if url.trim().is_empty() {
        anyhow::bail!("base_url is empty. Click [⚙ Config] (or type /config) to configure API settings.");
    }
    if config.model.trim().is_empty() {
        anyhow::bail!("No model selected. Click [▾ Select Model] (or type /model) to fetch & select a model.");
    }

    let send_tools = allow_tools && config.tools_enabled;
    match run_stream_once(config, history, &url, topic_id, message_id, send_tools, tx).await {
        Ok(calls) => Ok(calls),
        Err(err) if send_tools && is_tools_unsupported_error(&err.to_string()) => {
            // Graceful fallback for models/endpoints that reject `tools` parameter
            run_stream_once(config, history, &url, topic_id, message_id, false, tx).await
        }
        Err(err) => Err(err),
    }
}

fn is_tools_unsupported_error(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    lower.contains("http 400")
        && (lower.contains("tool") || lower.contains("function"))
        && (lower.contains("support") || lower.contains("unknown") || lower.contains("invalid"))
}

async fn run_stream_once(
    config: &Config,
    history: &[Message],
    url: &str,
    topic_id: Uuid,
    message_id: Uuid,
    include_tools: bool,
    tx: &mpsc::UnboundedSender<AsyncEvent>,
) -> anyhow::Result<Vec<ToolCall>> {
    let payload = ChatRequest {
        model: config.model.trim().to_string(),
        messages: build_api_messages(config, history),
        stream: true,
        temperature: config.temperature,
        tools: if include_tools {
            Some(tools::openai_tool_definitions())
        } else {
            None
        },
    };

    let client = reqwest::Client::new();
    let mut req = client
        .post(url)
        .header("Accept", "text/event-stream")
        .json(&payload);

    if !config.api_key.trim().is_empty() {
        req = req.bearer_auth(config.api_key.trim());
    }

    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let preview = if body.len() > 400 {
            format!("{}…", &body[..body.floor_char_boundary(400)])
        } else {
            body
        };
        anyhow::bail!("HTTP {} from {}: {}", status.as_u16(), url, preview.trim());
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    // Non-streaming JSON fallback
    if content_type.contains("application/json") {
        let body = resp.text().await?;
        let parsed: StreamChunk = serde_json::from_str(&body)?;
        let mut calls = Vec::new();
        if let Some(choice) = parsed.choices.into_iter().next()
            && let Some(msg) = choice.message
        {
            if msg.content.is_some() || msg.reasoning_content.is_some() {
                let _ = tx.send(AsyncEvent::Stream(StreamEvent::Delta {
                    topic_id,
                    message_id,
                    content: msg.content,
                    reasoning: msg.reasoning_content,
                }));
            }
            if let Some(tcs) = msg.tool_calls {
                for tc in tcs {
                    if let Some(f) = tc.function
                        && !f.name.is_empty()
                    {
                        calls.push(ToolCall {
                            id: if tc.id.is_empty() {
                                format!("call_{}", Uuid::new_v4().simple())
                            } else {
                                tc.id
                            },
                            name: f.name,
                            arguments: f.arguments,
                        });
                    }
                }
            }
        }
        return Ok(calls);
    }

    let mut byte_stream = resp.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut acc_tools: BTreeMap<usize, ToolCall> = BTreeMap::new();

    while let Some(chunk_res) = byte_stream.next().await {
        let chunk = chunk_res?;
        buffer.extend_from_slice(&chunk);

        while let Some(newline_pos) = buffer.iter().position(|&b| b == b'\n') {
            let mut line_bytes: Vec<u8> = buffer.drain(..=newline_pos).collect();
            if line_bytes.ends_with(b"\n") {
                line_bytes.pop();
            }
            if line_bytes.ends_with(b"\r") {
                line_bytes.pop();
            }

            let line = String::from_utf8_lossy(&line_bytes);
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with(':') {
                continue;
            }

            if let Some(data) = trimmed.strip_prefix("data:") {
                let data = data.trim();
                if data == "[DONE]" {
                    return Ok(finalize_tool_calls(acc_tools));
                }
                if let Ok(parsed) = serde_json::from_str::<StreamChunk>(data)
                    && let Some(choice) = parsed.choices.into_iter().next()
                {
                    if let Some(delta) = choice.delta {
                        let reasoning = delta.reasoning_content.or(delta.reasoning);
                        if delta.content.is_some() || reasoning.is_some() {
                            let _ = tx.send(AsyncEvent::Stream(StreamEvent::Delta {
                                topic_id,
                                message_id,
                                content: delta.content,
                                reasoning,
                            }));
                        }
                        if let Some(tc_deltas) = delta.tool_calls {
                            for tcd in tc_deltas {
                                let entry = acc_tools.entry(tcd.index).or_insert_with(|| ToolCall {
                                    id: String::new(),
                                    name: String::new(),
                                    arguments: String::new(),
                                });
                                if let Some(id) = tcd.id
                                    && !id.is_empty()
                                {
                                    entry.id = id;
                                }
                                if let Some(f) = tcd.function {
                                    if let Some(name) = f.name {
                                        entry.name.push_str(&name);
                                    }
                                    if let Some(args) = f.arguments {
                                        entry.arguments.push_str(&args);
                                    }
                                }
                            }
                        }
                    } else if let Some(msg) = choice.message {
                        if msg.content.is_some() || msg.reasoning_content.is_some() {
                            let _ = tx.send(AsyncEvent::Stream(StreamEvent::Delta {
                                topic_id,
                                message_id,
                                content: msg.content,
                                reasoning: msg.reasoning_content,
                            }));
                        }
                        if let Some(tcs) = msg.tool_calls {
                            for (idx, tc) in tcs.into_iter().enumerate() {
                                if let Some(f) = tc.function
                                    && !f.name.is_empty()
                                {
                                    acc_tools.insert(
                                        idx,
                                        ToolCall {
                                            id: tc.id,
                                            name: f.name,
                                            arguments: f.arguments,
                                        },
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(finalize_tool_calls(acc_tools))
}

fn finalize_tool_calls(acc: BTreeMap<usize, ToolCall>) -> Vec<ToolCall> {
    acc.into_values()
        .filter(|tc| !tc.name.trim().is_empty())
        .map(|mut tc| {
            if tc.id.trim().is_empty() {
                tc.id = format!("call_{}", Uuid::new_v4().simple());
            }
            tc
        })
        .collect()
}

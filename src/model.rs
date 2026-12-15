use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthChar;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn as_api_str(&self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub path: String,
    pub mime: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: Uuid,
    pub role: Role,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<ImageAttachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_error: Option<bool>,
    pub created_at: DateTime<Utc>,
}

impl Message {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            role,
            content: content.into(),
            reasoning: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
            tool_duration_ms: None,
            tool_error: None,
            created_at: Utc::now(),
        }
    }

    pub fn with_attachments(
        role: Role,
        content: impl Into<String>,
        attachments: Vec<ImageAttachment>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            role,
            content: content.into(),
            reasoning: None,
            attachments,
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
            tool_duration_ms: None,
            tool_error: None,
            created_at: Utc::now(),
        }
    }

    pub fn tool_result(
        tool_call_id: String,
        tool_name: String,
        content: String,
        duration_ms: u64,
        is_error: bool,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            role: Role::Tool,
            content,
            reasoning: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id),
            tool_name: Some(tool_name),
            tool_duration_ms: Some(duration_ms),
            tool_error: Some(is_error),
            created_at: Utc::now(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Topic {
    pub id: Uuid,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub messages: Vec<Message>,
}

impl Topic {
    pub fn new() -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            title: "New Chat".to_string(),
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
        }
    }

    pub fn is_default_title(&self) -> bool {
        self.title == "New Chat" || self.title.trim().is_empty()
    }

    pub fn auto_title_from(text: &str) -> String {
        let first_line = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("New Chat");

        let mut out = String::new();
        let mut width = 0usize;
        const MAX_WIDTH: usize = 28;

        for ch in first_line.chars() {
            let cw = ch.width().unwrap_or(1);
            if width + cw > MAX_WIDTH {
                out.push('…');
                break;
            }
            out.push(ch);
            width += cw;
        }

        if out.is_empty() {
            "New Chat".to_string()
        } else {
            out
        }
    }
}

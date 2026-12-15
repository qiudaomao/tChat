use anyhow::{Context, Result};
use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::PathBuf;

pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_MODEL: &str = "";
pub const DEFAULT_SYSTEM_PROMPT: &str = "You are a helpful, concise AI assistant. Use available tools when up-to-date information or web content is needed.";
pub const DEFAULT_SEARCH_PROVIDER: &str = "duckduckgo";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_system_prompt")]
    pub system_prompt: String,
    #[serde(default = "default_temperature")]
    pub temperature: Option<f32>,
    #[serde(default = "default_tools_enabled")]
    pub tools_enabled: bool,
    #[serde(default)]
    pub require_tool_approval: bool,
    #[serde(default = "default_search_provider")]
    pub search_provider: String,
    #[serde(default)]
    pub search_api_key: String,
    #[serde(default = "default_theme")]
    pub theme: String,
}

fn default_base_url() -> String {
    DEFAULT_BASE_URL.to_string()
}

fn default_model() -> String {
    DEFAULT_MODEL.to_string()
}

fn default_system_prompt() -> String {
    DEFAULT_SYSTEM_PROMPT.to_string()
}

fn default_temperature() -> Option<f32> {
    Some(0.7)
}

fn default_tools_enabled() -> bool {
    true
}

fn default_search_provider() -> String {
    DEFAULT_SEARCH_PROVIDER.to_string()
}

fn default_theme() -> String {
    "auto".to_string()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            base_url: default_base_url(),
            api_key: String::new(),
            model: default_model(),
            system_prompt: default_system_prompt(),
            temperature: default_temperature(),
            tools_enabled: default_tools_enabled(),
            require_tool_approval: false,
            search_provider: default_search_provider(),
            search_api_key: String::new(),
            theme: default_theme(),
        }
    }
}

impl Config {
    pub fn config_path() -> PathBuf {
        if let Ok(path) = env::var("TCHAT_CONFIG")
            && !path.trim().is_empty()
        {
            return PathBuf::from(path);
        }

        let local = PathBuf::from("config.toml");
        if local.exists() {
            return local;
        }

        if let Some(base) = BaseDirs::new() {
            return base.home_dir().join(".config").join("tchat").join("config.toml");
        }

        PathBuf::from("config.toml")
    }

    pub fn load() -> Result<(Self, PathBuf)> {
        let path = Self::config_path();
        let file_exists = path.exists();

        let mut cfg = if file_exists {
            let raw = fs::read_to_string(&path)
                .with_context(|| format!("Failed to read config file: {}", path.display()))?;
            toml::from_str::<Config>(&raw)
                .with_context(|| format!("Failed to parse TOML config: {}", path.display()))?
        } else {
            Config::default()
        };

        // Explicit TCHAT_* env vars always override
        if let Ok(v) = env::var("TCHAT_BASE_URL")
            && !v.trim().is_empty()
        {
            cfg.base_url = v;
        } else if (!file_exists || cfg.base_url.trim().is_empty())
            && let Ok(v) = env::var("OPENAI_BASE_URL")
            && !v.trim().is_empty()
        {
            cfg.base_url = v;
        }

        if let Ok(v) = env::var("TCHAT_API_KEY")
            && !v.trim().is_empty()
        {
            cfg.api_key = v;
        } else if cfg.api_key.trim().is_empty()
            && let Ok(v) = env::var("OPENAI_API_KEY")
            && !v.trim().is_empty()
        {
            cfg.api_key = v;
        }

        if let Ok(v) = env::var("TCHAT_MODEL")
            && !v.trim().is_empty()
        {
            cfg.model = v;
        } else if (!file_exists || cfg.model.trim().is_empty())
            && let Ok(v) = env::var("OPENAI_MODEL")
            && !v.trim().is_empty()
        {
            cfg.model = v;
        }

        if cfg.search_api_key.trim().is_empty() {
            if let Ok(v) = env::var("TAVILY_API_KEY")
                && !v.trim().is_empty()
            {
                cfg.search_api_key = v;
                if cfg.search_provider == DEFAULT_SEARCH_PROVIDER {
                    cfg.search_provider = "tavily".to_string();
                }
            } else if let Ok(v) = env::var("BRAVE_API_KEY")
                && !v.trim().is_empty()
            {
                cfg.search_api_key = v;
                if cfg.search_provider == DEFAULT_SEARCH_PROVIDER {
                    cfg.search_provider = "brave".to_string();
                }
            }
        }

        if let Ok(v) = env::var("TCHAT_THEME")
            && !v.trim().is_empty()
        {
            cfg.theme = v.trim().to_lowercase();
        }

        Ok((cfg, path))
    }

    pub fn save(&self, path: &PathBuf) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create config dir: {}", parent.display()))?;
        }
        let serialized = toml::to_string_pretty(self).context("Failed to serialize config")?;
        fs::write(path, serialized)
            .with_context(|| format!("Failed to write config file: {}", path.display()))?;
        Ok(())
    }

    pub fn endpoint_url(&self) -> String {
        let base = self.base_url.trim().trim_end_matches('/');
        if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        }
    }

    pub fn models_url_from_base(base_url: &str) -> String {
        let base = base_url.trim().trim_end_matches('/');
        if let Some(prefix) = base.strip_suffix("/chat/completions") {
            format!("{prefix}/models")
        } else if base.ends_with("/models") {
            base.to_string()
        } else {
            format!("{base}/models")
        }
    }

    pub fn masked_api_key(&self) -> String {
        let key = self.api_key.trim();
        if key.is_empty() {
            return "(empty)".to_string();
        }
        let chars: Vec<char> = key.chars().collect();
        if chars.len() <= 8 {
            "*".repeat(chars.len())
        } else {
            let prefix: String = chars[..4].iter().collect();
            let suffix: String = chars[chars.len() - 4..].iter().collect();
            format!("{prefix}••••{suffix}")
        }
    }
}

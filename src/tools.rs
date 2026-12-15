use crate::config::Config;
use crate::llm::AsyncEvent;
use crate::model::ToolCall;
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use uuid::Uuid;

pub const MAX_TOOL_ROUNDS: usize = 6;

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

/// Built-in Phase 3 tools registry.
pub fn builtin_tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "web_search",
            description: "Search the web for up-to-date information, news, documentation, or facts. Returns titles, URLs, and snippets.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "The search query string."
                    },
                    "max_results": {
                        "type": "integer",
                        "description": "Maximum number of results to return (1-10, default 5).",
                        "minimum": 1,
                        "maximum": 10
                    }
                },
                "required": ["query"]
            }),
        },
        ToolSpec {
            name: "fetch_url",
            description: "Fetch the text content of a web page (http/https) and return cleaned readable text.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "The http or https URL to fetch."
                    },
                    "max_chars": {
                        "type": "integer",
                        "description": "Maximum characters to return (default 8000, max 20000).",
                        "minimum": 500,
                        "maximum": 20000
                    }
                },
                "required": ["url"]
            }),
        },
        ToolSpec {
            name: "current_time",
            description: "Get the user's current local date, time, weekday, and UTC time.",
            parameters: json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
        },
    ]
}

/// Return OpenAI-compatible `tools` definitions array.
pub fn openai_tool_definitions() -> Vec<Value> {
    builtin_tool_specs()
        .into_iter()
        .map(|spec| {
            json!({
                "type": "function",
                "function": {
                    "name": spec.name,
                    "description": spec.description,
                    "parameters": spec.parameters,
                }
            })
        })
        .collect()
}

/// Execute a single tool call asynchronously and report via `AsyncEvent::ToolFinished`.
pub async fn execute_tool_async(
    topic_id: Uuid,
    call: ToolCall,
    config: Config,
    tx: mpsc::UnboundedSender<AsyncEvent>,
) {
    let started = Instant::now();
    let res = execute_tool(&call.name, &call.arguments, &config).await;
    let duration_ms = started.elapsed().as_millis() as u64;

    let (output, is_error) = match res {
        Ok(out) => (out, false),
        Err(err) => (format!("Tool error: {err}"), true),
    };

    let _ = tx.send(AsyncEvent::ToolFinished {
        topic_id,
        tool_call_id: call.id,
        tool_name: call.name,
        output,
        duration_ms,
        is_error,
    });
}

pub async fn execute_tool(name: &str, raw_args: &str, config: &Config) -> Result<String> {
    let args: Value = if raw_args.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(raw_args)
            .with_context(|| format!("Invalid JSON arguments for {name}: {raw_args}"))?
    };

    match name {
        "web_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Missing required string parameter `query`")?;
            let max_results = args
                .get("max_results")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 10) as usize;
            run_web_search(query, max_results, config).await
        }
        "fetch_url" => {
            let url = args
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Missing required string parameter `url`")?;
            let max_chars = args
                .get("max_chars")
                .and_then(Value::as_u64)
                .unwrap_or(8000)
                .clamp(500, 20000) as usize;
            run_fetch_url(url, max_chars).await
        }
        "current_time" => Ok(run_current_time()),
        other => anyhow::bail!("Unknown tool: {other}"),
    }
}

fn run_current_time() -> String {
    let now_local = chrono::Local::now();
    let now_utc = chrono::Utc::now();
    format!(
        "Local time: {}\nUTC time: {}\nWeekday: {}",
        now_local.format("%Y-%m-%d %H:%M:%S %:z"),
        now_utc.format("%Y-%m-%d %H:%M:%S UTC"),
        now_local.format("%A")
    )
}

async fn run_web_search(query: &str, max_results: usize, config: &Config) -> Result<String> {
    let provider = config.search_provider.trim().to_lowercase();
    let api_key = config.search_api_key.trim();

    if provider == "tavily" && !api_key.is_empty() {
        search_tavily(query, max_results, api_key).await
    } else if provider == "brave" && !api_key.is_empty() {
        search_brave(query, max_results, api_key).await
    } else if provider == "searxng" && !api_key.is_empty() {
        search_searxng(query, max_results, api_key).await
    } else if provider.starts_with("http://") || provider.starts_with("https://") {
        search_searxng(query, max_results, &provider).await
    } else {
        search_duckduckgo(query, max_results).await
    }
}

#[derive(Debug)]
struct SearchHit {
    title: String,
    url: String,
    snippet: String,
}

fn format_search_hits(query: &str, provider: &str, hits: &[SearchHit]) -> String {
    if hits.is_empty() {
        return format!("No search results found for \"{query}\" via {provider}.");
    }
    let mut out = format!("Search results for \"{query}\" ({provider}):\n\n");
    for (idx, h) in hits.iter().enumerate() {
        out.push_str(&format!("{}. {}\n   URL: {}\n", idx + 1, h.title, h.url));
        if !h.snippet.is_empty() {
            out.push_str(&format!("   {}\n", h.snippet));
        }
        out.push('\n');
    }
    out
}

async fn search_tavily(query: &str, max_results: usize, api_key: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct TavilyResp {
        #[serde(default)]
        answer: Option<String>,
        #[serde(default)]
        results: Vec<TavilyItem>,
    }
    #[derive(Deserialize)]
    struct TavilyItem {
        #[serde(default)]
        title: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        content: String,
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;
    let resp = client
        .post("https://api.tavily.com/search")
        .json(&json!({
            "api_key": api_key,
            "query": query,
            "max_results": max_results,
            "include_answer": true,
        }))
        .send()
        .await?;

    if !resp.status().is_success() {
        anyhow::bail!("Tavily HTTP {}", resp.status().as_u16());
    }
    let parsed: TavilyResp = resp.json().await?;
    let hits: Vec<SearchHit> = parsed
        .results
        .into_iter()
        .take(max_results)
        .map(|r| SearchHit {
            title: r.title,
            url: r.url,
            snippet: r.content,
        })
        .collect();

    let mut out = String::new();
    if let Some(ans) = parsed.answer
        && !ans.trim().is_empty()
    {
        out.push_str(&format!("Summary: {}\n\n", ans.trim()));
    }
    out.push_str(&format_search_hits(query, "Tavily", &hits));
    Ok(out)
}

async fn search_brave(query: &str, max_results: usize, api_key: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct BraveResp {
        #[serde(default)]
        web: Option<BraveWeb>,
    }
    #[derive(Deserialize)]
    struct BraveWeb {
        #[serde(default)]
        results: Vec<BraveItem>,
    }
    #[derive(Deserialize)]
    struct BraveItem {
        #[serde(default)]
        title: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        description: String,
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;
    let resp = client
        .get("https://api.search.brave.com/res/v1/web/search")
        .header("Accept", "application/json")
        .header("X-Subscription-Token", api_key)
        .query(&[("q", query), ("count", &max_results.to_string())])
        .send()
        .await?;

    if !resp.status().is_success() {
        anyhow::bail!("Brave Search HTTP {}", resp.status().as_u16());
    }
    let parsed: BraveResp = resp.json().await?;
    let hits: Vec<SearchHit> = parsed
        .web
        .map(|w| w.results)
        .unwrap_or_default()
        .into_iter()
        .take(max_results)
        .map(|r| SearchHit {
            title: r.title,
            url: r.url,
            snippet: decode_html_entities(&r.description),
        })
        .collect();

    Ok(format_search_hits(query, "Brave", &hits))
}

async fn search_searxng(query: &str, max_results: usize, base_url: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct SearxResp {
        #[serde(default)]
        results: Vec<SearxItem>,
    }
    #[derive(Deserialize)]
    struct SearxItem {
        #[serde(default)]
        title: String,
        #[serde(default)]
        url: String,
        #[serde(default)]
        content: String,
    }

    let endpoint = format!("{}/search", base_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;
    let resp = client
        .get(&endpoint)
        .query(&[("q", query), ("format", "json")])
        .send()
        .await?;

    if !resp.status().is_success() {
        anyhow::bail!("SearXNG HTTP {}", resp.status().as_u16());
    }
    let parsed: SearxResp = resp.json().await?;
    let hits: Vec<SearchHit> = parsed
        .results
        .into_iter()
        .take(max_results)
        .map(|r| SearchHit {
            title: r.title,
            url: r.url,
            snippet: r.content,
        })
        .collect();

    Ok(format_search_hits(query, "SearXNG", &hits))
}

async fn search_duckduckgo(query: &str, max_results: usize) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .build()?;

    let resp = client
        .get("https://html.duckduckgo.com/html/")
        .query(&[("q", query)])
        .send()
        .await?;

    if !resp.status().is_success() {
        anyhow::bail!("DuckDuckGo HTTP {}", resp.status().as_u16());
    }

    let html = resp.text().await?;
    let hits = parse_duckduckgo_html(&html, max_results);
    Ok(format_search_hits(query, "DuckDuckGo", &hits))
}

fn parse_duckduckgo_html(html: &str, max_results: usize) -> Vec<SearchHit> {
    let mut hits = Vec::new();
    let mut cursor = 0usize;

    while hits.len() < max_results {
        let Some(pos) = html[cursor..].find("class=\"result__a\"") else {
            break;
        };
        let tag_start = cursor + pos;
        let line_start = html[..tag_start].rfind('<').unwrap_or(tag_start);
        let Some(tag_end_rel) = html[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + tag_end_rel;
        let anchor_open = &html[line_start..=tag_end];
        let raw_href = extract_attr(anchor_open, "href").unwrap_or_default();
        let url = decode_ddg_url(&raw_href);

        let title_start = tag_end + 1;
        let Some(title_end_rel) = html[title_start..].find("</a>") else {
            break;
        };
        let title = strip_html_tags(&html[title_start..title_start + title_end_rel])
            .trim()
            .to_string();

        let next_search_start = title_start + title_end_rel + 4;
        // Look ahead within next ~2500 bytes for result__snippet
        let lookahead_end = (next_search_start + 2500).min(html.len());
        let snippet_zone = &html[next_search_start..html.floor_char_boundary(lookahead_end)];
        let snippet = if let Some(s_pos) = snippet_zone.find("result__snippet")
            && let Some(gt) = snippet_zone[s_pos..].find('>')
        {
            let content_start = s_pos + gt + 1;
            let end_tag = snippet_zone[content_start..]
                .find("</a>")
                .or_else(|| snippet_zone[content_start..].find("</div>"))
                .unwrap_or(snippet_zone.len().saturating_sub(content_start));
            strip_html_tags(&snippet_zone[content_start..content_start + end_tag])
                .trim()
                .to_string()
        } else {
            String::new()
        };

        if !title.is_empty() && !url.is_empty() {
            hits.push(SearchHit {
                title,
                url,
                snippet,
            });
        }
        cursor = next_search_start;
    }

    hits
}

fn extract_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')?;
    Some(&tag[start..start + end])
}

fn decode_ddg_url(raw: &str) -> String {
    let decoded_amp = decode_html_entities(raw);
    if let Some(idx) = decoded_amp.find("uddg=") {
        let rest = &decoded_amp[idx + 5..];
        let end = rest.find('&').unwrap_or(rest.len());
        return percent_decode(&rest[..end]);
    }
    if decoded_amp.starts_with("//") {
        return format!("https:{decoded_amp}");
    }
    decoded_amp
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

async fn run_fetch_url(url: &str, max_chars: usize) -> Result<String> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        anyhow::bail!("Only http:// and https:// URLs are supported");
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("Mozilla/5.0 (compatible; tChat/0.2; +https://github.com/tchat)")
        .build()?;

    let resp = client.get(url).send().await?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("HTTP {} fetching {url}", status.as_u16());
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    let body = resp.text().await?;
    let cleaned = if content_type.contains("text/html") || body.trim_start().starts_with('<') {
        html_to_readable_text(&body)
    } else {
        body
    };

    let mut out = format!("URL: {url}\n\n");
    if cleaned.chars().count() > max_chars {
        let truncated: String = cleaned.chars().take(max_chars).collect();
        out.push_str(&truncated);
        out.push_str("\n\n… [truncated]");
    } else {
        out.push_str(&cleaned);
    }
    Ok(out)
}

fn html_to_readable_text(html: &str) -> String {
    let mut text = remove_tag_blocks(html, "script");
    text = remove_tag_blocks(&text, "style");
    text = remove_tag_blocks(&text, "noscript");
    text = remove_tag_blocks(&text, "svg");

    // Convert block-level closing tags and <br> into newlines before stripping tags
    let block_replacements = [
        "<br>", "<br/>", "<br />", "</p>", "</div>", "</li>", "</tr>", "</h1>", "</h2>", "</h3>",
        "</h4>", "</h5>", "</h6>", "</pre>", "</blockquote>", "<hr>", "<hr/>",
    ];
    let mut normalized = text;
    for pat in block_replacements {
        normalized = normalized.replace(pat, "\n");
        normalized = normalized.replace(&pat.to_uppercase(), "\n");
    }

    let stripped = strip_html_tags(&normalized);
    let mut lines: Vec<String> = Vec::new();
    let mut blank_run = 0usize;
    for raw in stripped.lines() {
        let trimmed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !lines.is_empty() {
                lines.push(String::new());
            }
        } else {
            blank_run = 0;
            lines.push(trimmed);
        }
    }
    lines.join("\n").trim().to_string()
}

fn remove_tag_blocks(input: &str, tag: &str) -> String {
    let lower = input.to_lowercase();
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;

    while let Some(rel_start) = lower[pos..].find(&open_pat) {
        let start = pos + rel_start;
        out.push_str(&input[pos..start]);
        if let Some(rel_end) = lower[start..].find(&close_pat) {
            pos = start + rel_end + close_pat.len();
        } else {
            return out;
        }
    }
    out.push_str(&input[pos..]);
    out
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_html_entities(&out)
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_ddg_redirect_url() {
        let raw = "//duckduckgo.com/l/?uddg=https%3A%2F%2Fratatui.rs%2Fdocs%2F&amp;rut=abc";
        assert_eq!(decode_ddg_url(raw), "https://ratatui.rs/docs/");
    }

    #[test]
    fn cleans_html_to_readable_text() {
        let html = "<html><head><style>body{color:red}</style><script>alert(1)</script></head>\
                    <body><h1>Hello &amp; Welcome</h1><p>First line<br/>Second line</p></body></html>";
        let txt = html_to_readable_text(html);
        assert!(txt.contains("Hello & Welcome"));
        assert!(txt.contains("First line\nSecond line"));
        assert!(!txt.contains("alert(1)"));
        assert!(!txt.contains("color:red"));
    }

    #[test]
    fn current_time_tool_returns_local_and_utc() {
        let out = run_current_time();
        assert!(out.contains("Local time:"));
        assert!(out.contains("UTC time:"));
    }
}

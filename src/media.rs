use crate::llm::AsyncEvent;
use crate::model::ImageAttachment;
use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use directories::BaseDirs;
use image::ImageFormat;
use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;

const MAX_DISPLAY_EDGE: u32 = 1440;

#[derive(Debug, Clone)]
pub struct LoadedImage {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

fn media_root() -> PathBuf {
    if let Ok(dir) = env::var("TCHAT_DATA_DIR")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Some(base) = BaseDirs::new() {
        return base.home_dir().join(".local").join("share").join("tchat");
    }
    PathBuf::from(".tchat_data")
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    let cleaned = raw
        .trim()
        .trim_matches('\'')
        .trim_matches('"')
        .replace("\\ ", " ");
    if let Some(rest) = cleaned.strip_prefix("~/")
        && let Some(base) = BaseDirs::new()
    {
        return base.home_dir().join(rest);
    }
    PathBuf::from(cleaned)
}

/// Detect whether a pasted/dropped string looks like a local image file path that exists on disk.
pub fn detect_existing_image_path(text: &str) -> Option<PathBuf> {
    let trimmed = text.trim();
    if trimmed.contains('\n') || trimmed.is_empty() {
        return None;
    }
    let path = expand_tilde(trimmed);
    if !path.is_file() {
        return None;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())?;
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp") {
        Some(path)
    } else {
        None
    }
}

/// Copy & normalize a local image into tChat's media directory so attachments survive restarts.
pub fn save_attachment_from_path(raw_path: &str) -> Result<ImageAttachment> {
    let src = expand_tilde(raw_path);
    let raw_bytes = fs::read(&src)
        .with_context(|| format!("Failed to read image file: {}", src.display()))?;
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("image.png")
        .to_string();
    save_attachment_from_bytes(&raw_bytes, &name)
}

/// Decode raw image bytes (PNG/JPEG/GIF/WebP), store as PNG in media dir, and return attachment metadata.
pub fn save_attachment_from_bytes(raw_bytes: &[u8], name: &str) -> Result<ImageAttachment> {
    let (png_bytes, width, height) = normalize_to_png(raw_bytes)?;
    let media_dir = media_root().join("media");
    fs::create_dir_all(&media_dir)?;

    let file_name = format!("{}.png", uuid::Uuid::new_v4());
    let dest = media_dir.join(file_name);
    fs::write(&dest, &png_bytes)?;

    Ok(ImageAttachment {
        path: dest.to_string_lossy().to_string(),
        mime: "image/png".to_string(),
        name: name.to_string(),
        width,
        height,
    })
}

/// Read an attachment file and encode as `data:<mime>;base64,...` for OpenAI-compatible vision payloads.
pub fn attachment_to_data_url(att: &ImageAttachment) -> Result<String> {
    let bytes = fs::read(&att.path)
        .with_context(|| format!("Failed to read attachment: {}", att.path))?;
    let b64 = BASE64.encode(&bytes);
    let mime = if att.mime.trim().is_empty() {
        "image/png"
    } else {
        att.mime.trim()
    };
    Ok(format!("data:{mime};base64,{b64}"))
}

/// Load a local file, HTTP/HTTPS URL, or `data:image/...` URI asynchronously for Kitty rendering.
pub async fn load_image_async(key: String, tx: mpsc::UnboundedSender<AsyncEvent>) {
    let res = load_image_inner(&key).await.map_err(|e| e.to_string());
    let _ = tx.send(AsyncEvent::ImageLoaded { key, result: res });
}

async fn load_image_inner(key: &str) -> Result<LoadedImage> {
    let raw_bytes = if let Some(rest) = key.strip_prefix("data:") {
        let (_, data_part) = rest
            .split_once(",")
            .context("Invalid data URI (missing comma)")?;
        BASE64.decode(data_part.trim())?
    } else if key.starts_with("http://") || key.starts_with("https://") {
        let cache_dir = media_root().join("cache");
        let _ = fs::create_dir_all(&cache_dir);
        let cache_path = cache_dir.join(format!("{:016x}.img", hash_key(key)));
        if let Ok(cached) = fs::read(&cache_path)
            && !cached.is_empty()
        {
            cached
        } else {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()?;
            let resp = client.get(key).send().await?;
            if !resp.status().is_success() {
                anyhow::bail!("HTTP {}", resp.status().as_u16());
            }
            let bytes = resp.bytes().await?.to_vec();
            let _ = fs::write(&cache_path, &bytes);
            bytes
        }
    } else {
        let path = expand_tilde(key);
        tokio::fs::read(&path)
            .await
            .with_context(|| format!("Failed to read {}", path.display()))?
    };

    let (png_bytes, width, height) =
        tokio::task::spawn_blocking(move || normalize_to_png(&raw_bytes)).await??;

    Ok(LoadedImage {
        png_bytes,
        width,
        height,
    })
}

fn normalize_to_png(raw: &[u8]) -> Result<(Vec<u8>, u32, u32)> {
    let mut img = image::load_from_memory(raw).context("Unsupported or corrupt image")?;
    let (w, h) = (img.width(), img.height());
    if w > MAX_DISPLAY_EDGE || h > MAX_DISPLAY_EDGE {
        img = img.thumbnail(MAX_DISPLAY_EDGE, MAX_DISPLAY_EDGE);
    }
    let (final_w, final_h) = (img.width(), img.height());
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)?;
    Ok((out.into_inner(), final_w, final_h))
}

fn hash_key(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

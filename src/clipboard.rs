use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use std::io::Write;
use std::process::{Command, Stdio};

/// Copy text to system clipboard (native OS tool + OSC 52 fallback for terminals/SSH).
pub fn copy_text(text: &str) -> Result<()> {
    let mut os_ok = false;

    #[cfg(target_os = "macos")]
    {
        if pipe_to_cmd("pbcopy", &[], text).is_ok() {
            os_ok = true;
        }
    }

    #[cfg(target_os = "linux")]
    {
        if pipe_to_cmd("wl-copy", &[], text).is_ok()
            || pipe_to_cmd("xclip", &["-selection", "clipboard"], text).is_ok()
            || pipe_to_cmd("xsel", &["--clipboard", "--input"], text).is_ok()
        {
            os_ok = true;
        }
    }

    // Always also emit OSC 52 so Kitty / Ghostty / Retty / SSH sessions get it directly
    let osc_ok = emit_osc52(text).is_ok();

    if os_ok || osc_ok {
        Ok(())
    } else {
        anyhow::bail!("Could not write to clipboard")
    }
}

fn pipe_to_cmd(cmd: &str, args: &[&str], text: &str) -> Result<()> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    let status = child.wait()?;
    if status.success() {
        Ok(())
    } else {
        anyhow::bail!("{cmd} exited with {status}")
    }
}

fn emit_osc52(text: &str) -> Result<()> {
    let encoded = BASE64.encode(text.as_bytes());
    let mut stdout = std::io::stdout();
    write!(stdout, "\x1b]52;c;{encoded}\x07")?;
    stdout.flush()?;
    Ok(())
}

/// Read an image from the system clipboard as PNG bytes.
pub fn read_image_png() -> Result<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        // Fast path if pngpaste is installed
        if let Ok(out) = Command::new("pngpaste").arg("-").output()
            && out.status.success()
            && !out.stdout.is_empty()
        {
            return Ok(out.stdout);
        }

        // Built-in macOS fallback using osascript (zero external dependencies)
        let tmp = std::env::temp_dir().join(format!("tchat-clip-{}.png", uuid::Uuid::new_v4()));
        let tmp_str = tmp.to_string_lossy().replace('"', "\\\"");
        let script = format!(
            "try\n\
             set imgData to the clipboard as «class PNGf»\n\
             set fp to open for access POSIX file \"{tmp_str}\" with write permission\n\
             write imgData to fp\n\
             close access fp\n\
             on error errMsg\n\
             error errMsg\n\
             end try"
        );
        let out = Command::new("osascript")
            .arg("-e")
            .arg(&script)
            .output()
            .context("Failed to run osascript")?;
        if out.status.success() && tmp.exists() {
            let bytes = std::fs::read(&tmp)?;
            let _ = std::fs::remove_file(&tmp);
            if !bytes.is_empty() {
                return Ok(bytes);
            }
        }
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!("No PNG image found in clipboard")
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = Command::new("wl-paste").args(["-t", "image/png"]).output()
            && out.status.success()
            && !out.stdout.is_empty()
        {
            return Ok(out.stdout);
        }
        if let Ok(out) = Command::new("xclip")
            .args(["-selection", "clipboard", "-t", "image/png", "-o"])
            .output()
            && out.status.success()
            && !out.stdout.is_empty()
        {
            return Ok(out.stdout);
        }
        anyhow::bail!("No PNG image found in clipboard (requires wl-paste or xclip)")
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        anyhow::bail!("Clipboard image reading is not supported on this OS")
    }
}

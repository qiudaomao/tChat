use ratatui::style::Color;
use std::io::Write;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeKind {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemePreference {
    Auto,
    Dark,
    Light,
}

impl ThemePreference {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::Auto,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub kind: ThemeKind,
    // Backgrounds
    pub bg_panel: Color,
    pub bg_sidebar: Color,
    pub bg_modal: Color,
    pub bg_delete_modal: Color,
    pub bg_approval_modal: Color,
    pub bg_selected: Color,
    pub bg_code: Color,
    pub bg_inline_code: Color,
    pub bg_selection: Color,
    pub bg_pill: Color,
    pub bg_btn_subtle: Color,
    pub bg_btn_danger_soft: Color,
    pub bg_tools_on: Color,
    pub bg_tools_off: Color,
    pub bg_fetch_btn: Color,
    pub bg_att_chip: Color,
    // Foregrounds
    pub fg_primary: Color,
    pub fg_body: Color,
    pub fg_secondary: Color,
    pub fg_muted: Color,
    pub fg_dim: Color,
    pub fg_on_accent: Color,
    pub fg_selection: Color,
    pub fg_code: Color,
    pub fg_inline_code: Color,
    pub fg_quote: Color,
    pub fg_tool_body: Color,
    pub fg_tool_err: Color,
    // Borders & Scrollbar
    pub border_normal: Color,
    pub border_focused: Color,
    pub border_code: Color,
    pub border_tool: Color,
    pub scroll_track: Color,
    pub scroll_thumb: Color,
    // Semantic Accents
    pub accent: Color,
    pub accent_soft: Color,
    pub accent_green: Color,
    pub accent_yellow: Color,
    pub accent_magenta: Color,
    pub accent_red: Color,
    pub link: Color,
    // Headings
    pub h1: Color,
    pub h2: Color,
    pub h3: Color,
    pub h4: Color,
}

impl Theme {
    pub fn from_kind(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Dark => Self::dark(),
            ThemeKind::Light => Self::light(),
        }
    }

    pub fn dark() -> Self {
        Self {
            kind: ThemeKind::Dark,
            bg_panel: Color::Rgb(18, 21, 28),
            bg_sidebar: Color::Rgb(14, 17, 23),
            bg_modal: Color::Rgb(22, 26, 35),
            bg_delete_modal: Color::Rgb(26, 22, 26),
            bg_approval_modal: Color::Rgb(24, 22, 32),
            bg_selected: Color::Rgb(34, 43, 58),
            bg_code: Color::Rgb(26, 30, 38),
            bg_inline_code: Color::Rgb(40, 44, 54),
            bg_selection: Color::Rgb(52, 92, 148),
            bg_pill: Color::Rgb(30, 38, 52),
            bg_btn_subtle: Color::Rgb(42, 50, 66),
            bg_btn_danger_soft: Color::Rgb(70, 50, 55),
            bg_tools_on: Color::Rgb(28, 48, 42),
            bg_tools_off: Color::Rgb(32, 36, 46),
            bg_fetch_btn: Color::Rgb(28, 42, 58),
            bg_att_chip: Color::Rgb(36, 48, 66),
            fg_primary: Color::Rgb(242, 245, 250),
            fg_body: Color::Rgb(228, 233, 240),
            fg_secondary: Color::Rgb(200, 210, 224),
            fg_muted: Color::Rgb(130, 142, 160),
            fg_dim: Color::Rgb(95, 108, 126),
            fg_on_accent: Color::Rgb(14, 18, 24),
            fg_selection: Color::White,
            fg_code: Color::Rgb(215, 225, 240),
            fg_inline_code: Color::Rgb(245, 200, 120),
            fg_quote: Color::Rgb(170, 185, 200),
            fg_tool_body: Color::Rgb(170, 182, 200),
            fg_tool_err: Color::Rgb(240, 150, 150),
            border_normal: Color::Rgb(55, 65, 82),
            border_focused: Color::Rgb(92, 195, 255),
            border_code: Color::Rgb(90, 110, 140),
            border_tool: Color::Rgb(75, 88, 110),
            scroll_track: Color::Rgb(42, 48, 62),
            scroll_thumb: Color::Rgb(95, 118, 150),
            accent: Color::Rgb(92, 195, 255),
            accent_soft: Color::Rgb(165, 225, 255),
            accent_green: Color::Rgb(120, 220, 175),
            accent_yellow: Color::Rgb(245, 205, 115),
            accent_magenta: Color::Rgb(220, 155, 255),
            accent_red: Color::Rgb(235, 110, 118),
            link: Color::Rgb(110, 190, 255),
            h1: Color::Rgb(120, 210, 255),
            h2: Color::Rgb(135, 225, 195),
            h3: Color::Rgb(245, 210, 125),
            h4: Color::Rgb(200, 180, 255),
        }
    }

    pub fn light() -> Self {
        Self {
            kind: ThemeKind::Light,
            bg_panel: Color::Rgb(250, 251, 253),
            bg_sidebar: Color::Rgb(240, 243, 248),
            bg_modal: Color::Rgb(255, 255, 255),
            bg_delete_modal: Color::Rgb(255, 248, 248),
            bg_approval_modal: Color::Rgb(250, 247, 255),
            bg_selected: Color::Rgb(218, 233, 250),
            bg_code: Color::Rgb(239, 242, 247),
            bg_inline_code: Color::Rgb(231, 236, 243),
            bg_selection: Color::Rgb(176, 212, 252),
            bg_pill: Color::Rgb(228, 237, 248),
            bg_btn_subtle: Color::Rgb(226, 232, 240),
            bg_btn_danger_soft: Color::Rgb(246, 224, 226),
            bg_tools_on: Color::Rgb(218, 243, 230),
            bg_tools_off: Color::Rgb(232, 235, 240),
            bg_fetch_btn: Color::Rgb(224, 238, 252),
            bg_att_chip: Color::Rgb(226, 236, 248),
            fg_primary: Color::Rgb(20, 26, 36),
            fg_body: Color::Rgb(34, 42, 54),
            fg_secondary: Color::Rgb(58, 68, 82),
            fg_muted: Color::Rgb(104, 116, 132),
            fg_dim: Color::Rgb(136, 148, 164),
            fg_on_accent: Color::White,
            fg_selection: Color::Rgb(15, 23, 36),
            fg_code: Color::Rgb(32, 41, 56),
            fg_inline_code: Color::Rgb(168, 66, 20),
            fg_quote: Color::Rgb(84, 96, 114),
            fg_tool_body: Color::Rgb(68, 80, 96),
            fg_tool_err: Color::Rgb(185, 36, 46),
            border_normal: Color::Rgb(204, 212, 224),
            border_focused: Color::Rgb(22, 114, 204),
            border_code: Color::Rgb(166, 178, 196),
            border_tool: Color::Rgb(176, 188, 204),
            scroll_track: Color::Rgb(220, 226, 234),
            scroll_thumb: Color::Rgb(144, 158, 178),
            accent: Color::Rgb(18, 110, 202),
            accent_soft: Color::Rgb(22, 92, 168),
            accent_green: Color::Rgb(18, 134, 82),
            accent_yellow: Color::Rgb(176, 108, 6),
            accent_magenta: Color::Rgb(132, 56, 184),
            accent_red: Color::Rgb(198, 42, 52),
            link: Color::Rgb(14, 104, 198),
            h1: Color::Rgb(14, 98, 188),
            h2: Color::Rgb(16, 128, 86),
            h3: Color::Rgb(168, 102, 8),
            h4: Color::Rgb(122, 58, 174),
        }
    }
}

/// Detect whether the active terminal uses a Light or Dark background.
///
/// Must be called after `enable_raw_mode()` and BEFORE starting crossterm's `EventStream`.
/// Checks in order:
/// 1. `OSC 11` terminal background RGB query (works on Kitty, Ghostty, Retty, WezTerm, iTerm2)
/// 2. `COLORFGBG` environment variable
/// 3. macOS system appearance (`defaults read -g AppleInterfaceStyle`)
/// 4. Defaults to `ThemeKind::Dark`
pub fn detect_terminal_theme() -> ThemeKind {
    if let Some(kind) = query_osc11_theme(Duration::from_millis(75)) {
        return kind;
    }
    if let Some(kind) = detect_from_colorfgbg() {
        return kind;
    }
    if let Some(kind) = detect_macos_appearance() {
        return kind;
    }
    ThemeKind::Dark
}

#[cfg(unix)]
fn query_osc11_theme(timeout: Duration) -> Option<ThemeKind> {
    use std::os::fd::AsRawFd;

    let mut stdout = std::io::stdout();
    // OSC 11 query: ask terminal for its current default background RGB color
    stdout.write_all(b"\x1b]11;?\x1b\\").ok()?;
    stdout.flush().ok()?;

    let stdin_fd = std::io::stdin().as_raw_fd();
    let deadline = Instant::now() + timeout;
    let mut response = Vec::with_capacity(64);
    let mut buf = [0u8; 64];

    while Instant::now() < deadline {
        let remaining_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(50) as i32;

        let mut pfd = libc::pollfd {
            fd: stdin_fd,
            events: libc::POLLIN,
            revents: 0,
        };

        let ready = unsafe { libc::poll(&mut pfd, 1, remaining_ms.max(1)) };
        if ready <= 0 {
            if !response.is_empty() {
                break;
            }
            continue;
        }

        if (pfd.revents & libc::POLLIN) != 0 {
            let n = unsafe {
                libc::read(
                    stdin_fd,
                    buf.as_mut_ptr().cast::<libc::c_void>(),
                    buf.len(),
                )
            };
            if n <= 0 {
                break;
            }
            response.extend_from_slice(&buf[..n as usize]);

            // Stop as soon as ST (\x1b\\) or BEL (\x07) arrives
            if response.contains(&0x07) || response.windows(2).any(|w| w == b"\x1b\\") {
                break;
            }
        }
    }

    let text = String::from_utf8_lossy(&response);
    parse_osc11_response(&text)
}

#[cfg(not(unix))]
fn query_osc11_theme(_timeout: Duration) -> Option<ThemeKind> {
    None
}

fn parse_osc11_response(resp: &str) -> Option<ThemeKind> {
    let rgb_start = resp.find("rgb:")? + 4;
    let rest = &resp[rgb_start..];
    let end = rest
        .find(|c: char| c == '\x07' || c == '\x1b')
        .unwrap_or(rest.len());
    let parts: Vec<&str> = rest[..end].split('/').collect();
    if parts.len() != 3 {
        return None;
    }

    let r = parse_hex_channel(parts[0])?;
    let g = parse_hex_channel(parts[1])?;
    let b = parse_hex_channel(parts[2])?;

    // Standard ITU-R BT.709 relative luminance
    let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luminance >= 0.5 {
        Some(ThemeKind::Light)
    } else {
        Some(ThemeKind::Dark)
    }
}

fn parse_hex_channel(hex: &str) -> Option<f64> {
    let trimmed = hex.trim();
    if trimmed.is_empty() || trimmed.len() > 4 {
        return None;
    }
    let val = u32::from_str_radix(trimmed, 16).ok()?;
    let max = (1u32 << (trimmed.len() * 4)) - 1;
    Some(val as f64 / max as f64)
}

fn detect_from_colorfgbg() -> Option<ThemeKind> {
    let val = std::env::var("COLORFGBG").ok()?;
    let bg = val.rsplit(';').next()?.trim().parse::<u8>().ok()?;
    // ANSI colors 0..6 and 8 are dark; 7 and 9..15 are light
    if matches!(bg, 7 | 9..=15) {
        Some(ThemeKind::Light)
    } else {
        Some(ThemeKind::Dark)
    }
}

#[cfg(target_os = "macos")]
fn detect_macos_appearance() -> Option<ThemeKind> {
    let out = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleInterfaceStyle"])
        .output()
        .ok()?;
    if out.status.success() {
        let s = String::from_utf8_lossy(&out.stdout).to_lowercase();
        if s.contains("dark") {
            return Some(ThemeKind::Dark);
        }
    }
    Some(ThemeKind::Light)
}

#[cfg(not(target_os = "macos"))]
fn detect_macos_appearance() -> Option<ThemeKind> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dark_osc11_response() {
        let resp = "\x1b]11;rgb:1212/1515/1c1c\x1b\\";
        assert_eq!(parse_osc11_response(resp), Some(ThemeKind::Dark));
    }

    #[test]
    fn parses_light_osc11_response() {
        let resp = "\x1b]11;rgb:fafa/fbfb/fdfd\x07";
        assert_eq!(parse_osc11_response(resp), Some(ThemeKind::Light));
    }

    #[test]
    fn parses_short_hex_osc11_response() {
        assert_eq!(parse_osc11_response("\x1b]11;rgb:ff/ff/ff\x1b\\"), Some(ThemeKind::Light));
        assert_eq!(parse_osc11_response("\x1b]11;rgb:00/00/00\x1b\\"), Some(ThemeKind::Dark));
    }
}

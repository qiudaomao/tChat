use crate::clipboard;
use crate::config::Config;
use crate::kitty::{DesiredPlacement, KittyRenderer};
use crate::llm::{self, AsyncEvent, StreamEvent};
use crate::markdown::{ImageRenderMeta, RenderedChat, extract_line_slice};
use crate::media::{self, LoadedImage};
use crate::model::{ImageAttachment, Message, Role, ToolCall, Topic};
use crate::storage::Storage;
use crate::theme::{Theme, ThemeKind, ThemePreference};
use crate::tools::{self, MAX_TOOL_ROUNDS};
use crate::update::{self, ReleaseInfo};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use unicode_width::UnicodeWidthChar;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Chat,
    Input,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatSelection {
    pub anchor_line: usize,
    pub anchor_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub dragging: bool,
}

impl ChatSelection {
    pub fn normalized(&self) -> ((usize, usize), (usize, usize)) {
        let a = (self.anchor_line, self.anchor_col);
        let b = (self.end_line, self.end_col);
        if a <= b { (a, b) } else { (b, a) }
    }

    pub fn is_non_empty(&self) -> bool {
        self.anchor_line != self.end_line || self.anchor_col != self.end_col
    }
}

#[derive(Debug, Clone)]
pub struct TextInput {
    pub text: String,
    pub cursor: usize, // always a valid UTF-8 char boundary in `text`
}

impl TextInput {
    pub fn new(initial: impl Into<String>) -> Self {
        let text = initial.into();
        let cursor = text.len();
        Self { text, cursor }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    pub fn insert_char(&mut self, ch: char) {
        self.text.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    pub fn insert_str(&mut self, s: &str) {
        let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
        self.text.insert_str(self.cursor, &normalized);
        self.cursor += normalized.len();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        if let Some((prev_idx, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.text.drain(prev_idx..self.cursor);
            self.cursor = prev_idx;
        }
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.text.len() {
            return;
        }
        if let Some(ch) = self.text[self.cursor..].chars().next() {
            self.text.drain(self.cursor..self.cursor + ch.len_utf8());
        }
    }

    pub fn move_left(&mut self) {
        if self.cursor == 0 {
            return;
        }
        if let Some((prev_idx, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.cursor = prev_idx;
        }
    }

    pub fn move_right(&mut self) {
        if self.cursor >= self.text.len() {
            return;
        }
        if let Some(ch) = self.text[self.cursor..].chars().next() {
            self.cursor += ch.len_utf8();
        }
    }

    pub fn move_home(&mut self) {
        let before = &self.text[..self.cursor];
        self.cursor = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    }

    pub fn move_end(&mut self) {
        let after = &self.text[self.cursor..];
        if let Some(rel) = after.find('\n') {
            self.cursor += rel;
        } else {
            self.cursor = self.text.len();
        }
    }

    pub fn move_up(&mut self) {
        let before = &self.text[..self.cursor];
        let Some(cur_line_start) = before.rfind('\n').map(|i| i + 1) else {
            self.cursor = 0;
            return;
        };
        if cur_line_start == 0 {
            self.cursor = 0;
            return;
        }
        let col_width: usize = self.text[cur_line_start..self.cursor]
            .chars()
            .map(|c| c.width().unwrap_or(0))
            .sum();

        let prev_line_end = cur_line_start - 1;
        let prev_line_start = self.text[..prev_line_end]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);

        self.cursor = byte_index_at_width(&self.text[prev_line_start..prev_line_end], col_width)
            + prev_line_start;
    }

    pub fn move_down(&mut self) {
        let before = &self.text[..self.cursor];
        let cur_line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
        let col_width: usize = self.text[cur_line_start..self.cursor]
            .chars()
            .map(|c| c.width().unwrap_or(0))
            .sum();

        let after = &self.text[self.cursor..];
        let Some(rel_nl) = after.find('\n') else {
            self.cursor = self.text.len();
            return;
        };
        let next_line_start = self.cursor + rel_nl + 1;
        let next_line_end = self.text[next_line_start..]
            .find('\n')
            .map(|i| next_line_start + i)
            .unwrap_or(self.text.len());

        self.cursor = byte_index_at_width(&self.text[next_line_start..next_line_end], col_width)
            + next_line_start;
    }

    #[cfg(test)]
    pub fn line_count(&self) -> usize {
        self.text.split('\n').count()
    }
}

fn byte_index_at_width(line: &str, target_w: usize) -> usize {
    let mut w = 0usize;
    for (idx, ch) in line.char_indices() {
        let cw = ch.width().unwrap_or(0);
        if w + cw > target_w {
            return idx;
        }
        w += cw;
    }
    line.len()
}

#[derive(Debug, Clone)]
pub struct SettingsForm {
    pub base_url: TextInput,
    pub api_key: TextInput,
    pub model: TextInput,
    pub system_prompt: TextInput,
    pub temperature: TextInput,
    pub search_provider: TextInput,
    pub search_api_key: TextInput,
    pub active_field: usize,
    pub reveal_api_key: bool,
}

impl SettingsForm {
    pub const FIELD_COUNT: usize = 7;

    pub fn from_config(cfg: &Config) -> Self {
        Self {
            base_url: TextInput::new(cfg.base_url.clone()),
            api_key: TextInput::new(cfg.api_key.clone()),
            model: TextInput::new(cfg.model.clone()),
            system_prompt: TextInput::new(cfg.system_prompt.clone()),
            temperature: TextInput::new(
                cfg.temperature
                    .map(|t| format!("{t}"))
                    .unwrap_or_default(),
            ),
            search_provider: TextInput::new(cfg.search_provider.clone()),
            search_api_key: TextInput::new(cfg.search_api_key.clone()),
            active_field: 0,
            reveal_api_key: false,
        }
    }

    pub fn active_input_mut(&mut self) -> &mut TextInput {
        match self.active_field {
            0 => &mut self.base_url,
            1 => &mut self.api_key,
            2 => &mut self.model,
            3 => &mut self.system_prompt,
            4 => &mut self.temperature,
            5 => &mut self.search_provider,
            _ => &mut self.search_api_key,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolApprovalState {
    pub topic_id: Uuid,
    pub round: usize,
    pub calls: Vec<ToolCall>,
}

#[derive(Debug, Clone)]
pub struct ModelPickerState {
    pub filter: TextInput,
    pub selected: usize,
    pub scroll: usize,
    pub base_url: String,
    pub api_key: String,
    pub return_to_settings: Option<SettingsForm>,
}

#[derive(Debug, Clone)]
pub enum Modal {
    None,
    Settings(SettingsForm),
    ModelPicker(ModelPickerState),
    ToolApproval(ToolApprovalState),
    Rename { topic_id: Uuid, input: TextInput },
    ConfirmDelete { topic_id: Uuid, title: String },
    Help,
}

pub struct ActiveStream {
    pub topic_id: Uuid,
    pub message_id: Uuid,
    pub round: usize,
    pub abort_handle: AbortHandle,
}

pub struct ActiveToolBatch {
    pub topic_id: Uuid,
    pub round: usize,
    pub remaining: usize,
    pub running_names: Vec<String>,
    pub abort_handles: Vec<AbortHandle>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct LayoutAreas {
    pub sidebar: Rect,
    pub new_chat_btn: Rect,
    pub sidebar_list: Rect,
    pub header_status_btn: Rect,
    pub header_update_btn: Rect,
    pub header_tools_btn: Rect,
    pub header_model_btn: Rect,
    pub header_copy_btn: Rect,
    pub header_theme_btn: Rect,
    pub header_config_btn: Rect,
    pub header_help_btn: Rect,
    pub chat: Rect,
    pub chat_text: Rect,
    pub input: Rect,
    pub clear_attachments_btn: Rect,
    pub footer_config_btn: Rect,
    pub footer_new_btn: Rect,
    pub footer_paste_img_btn: Rect,
    pub footer_sidebar_btn: Rect,
    pub footer_help_btn: Rect,
    pub footer_quit_btn: Rect,
    pub modal_box: Rect,
    pub settings_fields: [Rect; SettingsForm::FIELD_COUNT],
    pub settings_fetch_models_btn: Rect,
    pub settings_save_btn: Rect,
    pub settings_reveal_btn: Rect,
    pub settings_cancel_btn: Rect,
    pub picker_list: Rect,
    pub picker_refresh_btn: Rect,
    pub picker_close_btn: Rect,
    pub approval_allow_btn: Rect,
    pub approval_deny_btn: Rect,
    pub delete_confirm_btn: Rect,
    pub delete_cancel_btn: Rect,
}

pub struct App {
    pub config: Config,
    pub config_path: PathBuf,
    pub storage: Storage,
    pub topics: Vec<Topic>,
    pub selected_topic: usize,
    pub sidebar_visible: bool,
    pub focus: Focus,
    pub composer: TextInput,
    pub pending_attachments: Vec<ImageAttachment>,
    pub modal: Modal,
    pub chat_scroll: usize,
    pub auto_follow: bool,
    pub last_chat_total_lines: usize,
    pub last_chat_viewport_height: usize,
    pub last_rendered_chat: RenderedChat,
    pub selection: Option<ChatSelection>,
    pub areas: LayoutAreas,
    pub active_stream: Option<ActiveStream>,
    pub active_tools: Option<ActiveToolBatch>,
    pub tools_expanded: bool,
    pub detected_theme: ThemeKind,
    pub theme: Theme,
    pub available_update: Option<ReleaseInfo>,
    pub updating: bool,
    pub async_tx: mpsc::UnboundedSender<AsyncEvent>,
    pub available_models: Vec<String>,
    pub fetching_models: bool,
    pub models_error: Option<String>,
    // Phase 2: Kitty Graphics & media cache
    pub images_enabled: bool,
    pub cell_px: (u16, u16),
    pub loaded_images: HashMap<String, LoadedImage>,
    pub image_meta: HashMap<String, ImageRenderMeta>,
    pub loading_images: HashSet<String>,
    pub desired_kitty_placements: Vec<DesiredPlacement>,
    pub status_notice: Option<(String, Instant)>,
    pub tick_count: usize,
    pub should_quit: bool,
}

impl App {
    pub fn new(
        config: Config,
        config_path: PathBuf,
        storage: Storage,
        async_tx: mpsc::UnboundedSender<AsyncEvent>,
        detected_theme: ThemeKind,
    ) -> Self {
        let mut topics = storage.load_topics().unwrap_or_default();
        if topics.is_empty() {
            let topic = Topic::new();
            let _ = storage.save_topic(&topic);
            topics.push(topic);
        }

        let resolved_kind = match ThemePreference::from_str_lossy(&config.theme) {
            ThemePreference::Auto => detected_theme,
            ThemePreference::Dark => ThemeKind::Dark,
            ThemePreference::Light => ThemeKind::Light,
        };

        let mut app = Self {
            config,
            config_path,
            storage,
            topics,
            selected_topic: 0,
            sidebar_visible: true,
            focus: Focus::Input,
            composer: TextInput::new(""),
            pending_attachments: Vec::new(),
            modal: Modal::None,
            chat_scroll: 0,
            auto_follow: true,
            last_chat_total_lines: 0,
            last_chat_viewport_height: 1,
            last_rendered_chat: RenderedChat::default(),
            selection: None,
            areas: LayoutAreas::default(),
            active_stream: None,
            active_tools: None,
            tools_expanded: false,
            detected_theme,
            theme: Theme::from_kind(resolved_kind),
            available_update: None,
            updating: false,
            async_tx,
            available_models: Vec::new(),
            fetching_models: false,
            models_error: None,
            images_enabled: true,
            cell_px: KittyRenderer::query_cell_px(),
            loaded_images: HashMap::new(),
            image_meta: HashMap::new(),
            loading_images: HashSet::new(),
            desired_kitty_placements: Vec::new(),
            status_notice: None,
            tick_count: 0,
            should_quit: false,
        };

        if app.config.api_key.trim().is_empty()
            && app.config.base_url.contains("api.openai.com")
        {
            app.set_notice("Tip: Click [⚙ Config] (or type /config) to set base_url & api_key");
        } else if !app.config.base_url.trim().is_empty() {
            app.trigger_fetch_models(app.config.base_url.clone(), app.config.api_key.clone());
        }

        // Silent background check for newer GitHub releases
        let upd_tx = app.async_tx.clone();
        tokio::spawn(async move {
            if let Ok(maybe_rel) = update::check_for_update().await {
                let _ = upd_tx.send(AsyncEvent::UpdateChecked(maybe_rel));
            }
        });

        app
    }

    pub fn current_topic(&self) -> Option<&Topic> {
        self.topics.get(self.selected_topic)
    }

    pub fn spinner_char(&self) -> char {
        const FRAMES: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        FRAMES[self.tick_count % FRAMES.len()]
    }

    pub fn set_notice(&mut self, msg: impl Into<String>) {
        self.status_notice = Some((msg.into(), Instant::now()));
    }

    pub fn active_notice(&self) -> Option<&str> {
        if let Some((msg, at)) = &self.status_notice
            && at.elapsed() < Duration::from_secs(5)
        {
            return Some(msg.as_str());
        }
        None
    }

    pub fn on_tick(&mut self) {
        self.tick_count = self.tick_count.wrapping_add(1);
        if let Some((_, at)) = &self.status_notice
            && at.elapsed() >= Duration::from_secs(5)
        {
            self.status_notice = None;
        }
    }

    pub fn is_busy(&self) -> bool {
        self.active_stream.is_some() || self.active_tools.is_some()
    }

    pub fn is_streaming(&self) -> bool {
        self.active_stream.is_some()
    }

    pub fn running_tools_summary(&self) -> Option<String> {
        self.active_tools
            .as_ref()
            .map(|b| b.running_names.join(", "))
    }

    pub fn streaming_message_id_for(&self, topic_id: Uuid) -> Option<Uuid> {
        self.active_stream
            .as_ref()
            .filter(|s| s.topic_id == topic_id)
            .map(|s| s.message_id)
    }

    pub fn request_images(&mut self, keys: Vec<String>) {
        for key in keys {
            if self.image_meta.contains_key(&key) || self.loading_images.contains(&key) {
                continue;
            }
            self.loading_images.insert(key.clone());
            let tx = self.async_tx.clone();
            tokio::spawn(async move {
                media::load_image_async(key, tx).await;
            });
        }
    }

    pub fn handle_terminal_event(&mut self, ev: Event) {
        match ev {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.handle_key(key),
            Event::Paste(text) => self.handle_paste(&text),
            Event::Mouse(mouse) => self.handle_mouse(mouse),
            Event::Resize(_, _) => {
                self.cell_px = KittyRenderer::query_cell_px();
                self.selection = None;
                if self.auto_follow {
                    self.scroll_to_bottom();
                }
            }
            _ => {}
        }
    }

    fn handle_paste(&mut self, text: &str) {
        match &mut self.modal {
            Modal::Settings(form) => {
                let single = text.replace(['\r', '\n'], " ");
                form.active_input_mut().insert_str(&single);
            }
            Modal::ModelPicker(picker) => {
                let single = text.replace(['\r', '\n'], " ");
                picker.filter.insert_str(&single);
                picker.selected = 0;
                picker.scroll = 0;
            }
            Modal::Rename { input, .. } => {
                let single = text.replace(['\r', '\n'], " ");
                input.insert_str(&single);
            }
            Modal::None => {
                // If user dragged/pasted a local image file path (e.g. from Finder), attach it!
                if let Some(img_path) = media::detect_existing_image_path(text) {
                    self.attach_image_path(&img_path.to_string_lossy());
                } else {
                    self.focus = Focus::Input;
                    self.composer.insert_str(text);
                }
            }
            _ => {}
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        let pos = (mouse.column, mouse.row);

        if !matches!(self.modal, Modal::None) {
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => self.handle_modal_click(pos),
                MouseEventKind::ScrollUp => self.handle_modal_scroll(-3),
                MouseEventKind::ScrollDown => self.handle_modal_scroll(3),
                _ => {}
            }
            return;
        }

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                // Header buttons
                if rect_contains(self.areas.header_update_btn, pos) {
                    self.trigger_self_update();
                    return;
                }
                if rect_contains(self.areas.header_tools_btn, pos) {
                    self.toggle_tools_enabled();
                    return;
                }
                if rect_contains(self.areas.header_model_btn, pos) {
                    self.open_model_picker(None);
                    return;
                }
                if rect_contains(self.areas.header_copy_btn, pos) {
                    self.copy_selection_or_last_reply();
                    return;
                }
                if rect_contains(self.areas.header_theme_btn, pos) {
                    self.toggle_theme();
                    return;
                }
                if rect_contains(self.areas.header_config_btn, pos) {
                    self.open_settings();
                    return;
                }
                if rect_contains(self.areas.header_help_btn, pos) {
                    self.modal = Modal::Help;
                    return;
                }
                if rect_contains(self.areas.header_status_btn, pos) {
                    if self.is_busy() {
                        self.cancel_stream(true);
                    } else {
                        self.open_settings();
                    }
                    return;
                }

                // Clear attachments button
                if rect_contains(self.areas.clear_attachments_btn, pos) {
                    self.pending_attachments.clear();
                    self.set_notice("Cleared image attachments");
                    return;
                }

                // Footer buttons
                if rect_contains(self.areas.footer_config_btn, pos) {
                    self.open_settings();
                    return;
                }
                if rect_contains(self.areas.footer_new_btn, pos) {
                    self.create_new_topic();
                    return;
                }
                if rect_contains(self.areas.footer_paste_img_btn, pos) {
                    self.attach_clipboard_image();
                    return;
                }
                if rect_contains(self.areas.footer_sidebar_btn, pos) {
                    self.toggle_sidebar();
                    return;
                }
                if rect_contains(self.areas.footer_help_btn, pos) {
                    self.modal = Modal::Help;
                    return;
                }
                if rect_contains(self.areas.footer_quit_btn, pos) {
                    self.cancel_stream(false);
                    self.should_quit = true;
                    return;
                }

                // Sidebar & main panes
                if self.sidebar_visible && rect_contains(self.areas.sidebar, pos) {
                    self.selection = None;
                    if rect_contains(self.areas.new_chat_btn, pos) {
                        self.create_new_topic();
                        return;
                    }
                    self.focus = Focus::Sidebar;
                    if rect_contains(self.areas.sidebar_list, pos) {
                        let rel_row = (mouse.row - self.areas.sidebar_list.y) as usize;
                        let idx = rel_row / 2;
                        if idx < self.topics.len() {
                            self.select_topic(idx);
                        }
                    }
                } else if rect_contains(self.areas.chat, pos) {
                    self.focus = Focus::Chat;
                    if rect_contains(self.areas.chat_text, pos) && !self.last_rendered_chat.lines.is_empty()
                    {
                        let (line, col) = self.screen_pos_to_chat_doc(pos);
                        self.selection = Some(ChatSelection {
                            anchor_line: line,
                            anchor_col: col,
                            end_line: line,
                            end_col: col,
                            dragging: true,
                        });
                    } else {
                        self.selection = None;
                    }
                } else if rect_contains(self.areas.input, pos) {
                    self.selection = None;
                    self.focus = Focus::Input;
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if self.selection.as_ref().is_some_and(|s| s.dragging) {
                    // Auto-scroll when dragging past top/bottom of chat area
                    if mouse.row < self.areas.chat_text.y {
                        self.scroll_chat_up(1);
                    } else if mouse.row
                        >= self
                            .areas
                            .chat_text
                            .y
                            .saturating_add(self.areas.chat_text.height)
                    {
                        self.scroll_chat_down(1);
                    }
                    let (line, col) = self.screen_pos_to_chat_doc(pos);
                    if let Some(sel) = &mut self.selection {
                        sel.end_line = line;
                        sel.end_col = col;
                    }
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if let Some(mut sel) = self.selection {
                    if sel.dragging {
                        sel.dragging = false;
                        if sel.is_non_empty() {
                            self.selection = Some(sel);
                            self.copy_current_selection();
                        } else {
                            self.selection = None;
                        }
                    }
                }
            }
            MouseEventKind::ScrollUp => {
                if self.sidebar_visible && rect_contains(self.areas.sidebar, pos) {
                    if self.selected_topic > 0 {
                        self.select_topic(self.selected_topic - 1);
                    }
                } else if rect_contains(self.areas.chat, pos) {
                    self.scroll_chat_up(3);
                }
            }
            MouseEventKind::ScrollDown => {
                if self.sidebar_visible && rect_contains(self.areas.sidebar, pos) {
                    if self.selected_topic + 1 < self.topics.len() {
                        self.select_topic(self.selected_topic + 1);
                    }
                } else if rect_contains(self.areas.chat, pos) {
                    self.scroll_chat_down(3);
                }
            }
            _ => {}
        }
    }

    fn screen_pos_to_chat_doc(&self, (col, row): (u16, u16)) -> (usize, usize) {
        let area = self.areas.chat_text;
        let clamped_row = row.clamp(
            area.y,
            area.y.saturating_add(area.height.saturating_sub(1)),
        );
        let clamped_col = col.clamp(
            area.x,
            area.x.saturating_add(area.width),
        );
        let rel_row = clamped_row.saturating_sub(area.y) as usize;
        let rel_col = clamped_col.saturating_sub(area.x) as usize;
        let max_line = self.last_rendered_chat.lines.len().saturating_sub(1);
        let doc_line = (self.chat_scroll + rel_row).min(max_line);
        (doc_line, rel_col)
    }

    pub fn extract_selected_text(&self) -> Option<String> {
        let sel = self.selection?;
        if !sel.is_non_empty() || self.last_rendered_chat.lines.is_empty() {
            return None;
        }

        let ((start_line, start_col), (end_line, end_col)) = sel.normalized();
        let max_idx = self.last_rendered_chat.lines.len() - 1;
        let s_line = start_line.min(max_idx);
        let e_line = end_line.min(max_idx);

        let mut out = String::new();
        for idx in s_line..=e_line {
            let rl = &self.last_rendered_chat.lines[idx];
            let line_w = crate::markdown::display_width(&rl.raw_text());
            let (c0, c1) = if s_line == e_line {
                (start_col, end_col)
            } else if idx == s_line {
                (start_col, line_w)
            } else if idx == e_line {
                // Skip leading UI chrome indent on continuation lines when copying multi-line selection
                let start_c = if rl.soft_wrapped { rl.chrome_cols } else { rl.chrome_cols.min(end_col) };
                (start_c, end_col)
            } else {
                (rl.chrome_cols, line_w)
            };

            let piece = extract_line_slice(rl, c0, c1);
            if idx > s_line && !rl.soft_wrapped {
                out.push('\n');
            }
            out.push_str(&piece);
        }

        if out.is_empty() { None } else { Some(out) }
    }

    pub fn copy_current_selection(&mut self) {
        let Some(text) = self.extract_selected_text() else {
            return;
        };
        let char_count = text.chars().count();
        match clipboard::copy_text(&text) {
            Ok(()) => self.set_notice(format!("Copied {char_count} chars to clipboard")),
            Err(err) => self.set_notice(format!("Copy failed: {err}")),
        }
    }

    pub fn copy_selection_or_last_reply(&mut self) {
        if self.selection.as_ref().is_some_and(|s| s.is_non_empty()) {
            self.copy_current_selection();
            return;
        }
        let text = self.current_topic().and_then(|t| {
            t.messages
                .iter()
                .rev()
                .find(|m| m.role == Role::Assistant && !m.content.trim().is_empty())
                .or_else(|| t.messages.last())
                .map(|m| m.content.clone())
        });

        let Some(text) = text else {
            self.set_notice("Nothing to copy yet");
            return;
        };
        let char_count = text.chars().count();
        match clipboard::copy_text(&text) {
            Ok(()) => self.set_notice(format!("Copied latest message ({char_count} chars)")),
            Err(err) => self.set_notice(format!("Copy failed: {err}")),
        }
    }

    pub fn attach_image_path(&mut self, raw_path: &str) {
        match media::save_attachment_from_path(raw_path) {
            Ok(att) => {
                let name = att.name.clone();
                let (w, h) = (att.width, att.height);
                let key = att.path.clone();
                self.pending_attachments.push(att);
                self.request_images(vec![key]);
                self.set_notice(format!("Attached {name} ({w}×{h})"));
            }
            Err(err) => {
                self.set_notice(format!("Attach failed: {err}"));
            }
        }
    }

    pub fn attach_clipboard_image(&mut self) {
        match clipboard::read_image_png() {
            Ok(bytes) => {
                let name = format!("clipboard-{}.png", chrono::Local::now().format("%H%M%S"));
                match media::save_attachment_from_bytes(&bytes, &name) {
                    Ok(att) => {
                        let (w, h) = (att.width, att.height);
                        let key = att.path.clone();
                        self.pending_attachments.push(att);
                        self.request_images(vec![key]);
                        self.set_notice(format!("Attached clipboard image ({w}×{h})"));
                    }
                    Err(err) => self.set_notice(format!("Failed to decode clipboard image: {err}")),
                }
            }
            Err(err) => self.set_notice(format!("{err}")),
        }
    }

    fn handle_modal_scroll(&mut self, delta: isize) {
        let filtered_len = match &self.modal {
            Modal::ModelPicker(picker) => self.filtered_models(&picker.filter.text).len(),
            _ => return,
        };
        if filtered_len == 0 {
            return;
        }
        if let Modal::ModelPicker(picker) = &mut self.modal {
            let next = (picker.selected as isize + delta)
                .clamp(0, (filtered_len - 1) as isize) as usize;
            picker.selected = next;
        }
    }

    fn handle_modal_click(&mut self, pos: (u16, u16)) {
        if self.areas.modal_box.width > 0 && !rect_contains(self.areas.modal_box, pos) {
            let prev = std::mem::replace(&mut self.modal, Modal::None);
            if let Modal::ModelPicker(picker) = prev
                && let Some(form) = picker.return_to_settings
            {
                self.modal = Modal::Settings(form);
            }
            return;
        }

        let modal = std::mem::replace(&mut self.modal, Modal::None);
        match modal {
            Modal::Settings(mut form) => {
                if rect_contains(self.areas.settings_fetch_models_btn, pos) {
                    self.open_model_picker(Some(form));
                    return;
                }
                if rect_contains(self.areas.settings_save_btn, pos) {
                    self.save_settings_form(&form);
                    self.modal = Modal::None;
                    return;
                }
                if rect_contains(self.areas.settings_cancel_btn, pos) {
                    self.modal = Modal::None;
                    return;
                }
                if rect_contains(self.areas.settings_reveal_btn, pos) {
                    form.reveal_api_key = !form.reveal_api_key;
                    self.modal = Modal::Settings(form);
                    return;
                }
                for (idx, field_rect) in self.areas.settings_fields.iter().enumerate() {
                    if rect_contains(*field_rect, pos) {
                        form.active_field = idx;
                        break;
                    }
                }
                self.modal = Modal::Settings(form);
            }
            Modal::ModelPicker(picker) => {
                if rect_contains(self.areas.picker_close_btn, pos) {
                    if let Some(form) = picker.return_to_settings {
                        self.modal = Modal::Settings(form);
                    }
                    return;
                }
                if rect_contains(self.areas.picker_refresh_btn, pos) {
                    let base = picker.base_url.clone();
                    let key = picker.api_key.clone();
                    self.modal = Modal::ModelPicker(picker);
                    self.trigger_fetch_models(base, key);
                    return;
                }
                if rect_contains(self.areas.picker_list, pos) {
                    let filtered = self.filtered_models(&picker.filter.text);
                    let clicked_idx = picker.scroll + (pos.1 - self.areas.picker_list.y) as usize;
                    if let Some(chosen) = filtered.get(clicked_idx).cloned() {
                        self.apply_picked_model(chosen, picker.return_to_settings);
                        return;
                    } else if filtered.is_empty() && !picker.filter.text.trim().is_empty() {
                        let custom = picker.filter.text.trim().to_string();
                        self.apply_picked_model(custom, picker.return_to_settings);
                        return;
                    }
                }
                self.modal = Modal::ModelPicker(picker);
            }
            Modal::ToolApproval(approval) => {
                if rect_contains(self.areas.approval_allow_btn, pos) {
                    self.execute_tool_batch(approval.topic_id, approval.round, approval.calls);
                    self.modal = Modal::None;
                } else if rect_contains(self.areas.approval_deny_btn, pos) {
                    self.deny_tool_batch(approval.topic_id, approval.calls);
                    self.modal = Modal::None;
                } else {
                    self.modal = Modal::ToolApproval(approval);
                }
            }
            Modal::ConfirmDelete { topic_id, title } => {
                if rect_contains(self.areas.delete_confirm_btn, pos) {
                    self.delete_topic_by_id(topic_id);
                    self.modal = Modal::None;
                } else if rect_contains(self.areas.delete_cancel_btn, pos) {
                    self.modal = Modal::None;
                } else {
                    self.modal = Modal::ConfirmDelete { topic_id, title };
                }
            }
            Modal::Help => {
                self.modal = Modal::None;
            }
            other => {
                self.modal = other;
            }
        }
    }

    pub fn filtered_models(&self, query: &str) -> Vec<String> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return self.available_models.clone();
        }
        let terms: Vec<&str> = q.split_whitespace().collect();
        self.available_models
            .iter()
            .filter(|m| {
                let lower = m.to_lowercase();
                terms.iter().all(|t| lower.contains(t))
            })
            .cloned()
            .collect()
    }

    pub fn trigger_fetch_models(&mut self, base_url: String, api_key: String) {
        self.fetching_models = true;
        self.models_error = None;
        let tx = self.async_tx.clone();
        tokio::spawn(async move {
            llm::fetch_models(base_url, api_key, tx).await;
        });
    }

    pub fn open_model_picker(&mut self, from_settings: Option<SettingsForm>) {
        let (base_url, api_key, current_model) = match &from_settings {
            Some(form) => (
                form.base_url.text.trim().to_string(),
                form.api_key.text.trim().to_string(),
                form.model.text.trim().to_string(),
            ),
            None => (
                self.config.base_url.trim().to_string(),
                self.config.api_key.trim().to_string(),
                self.config.model.trim().to_string(),
            ),
        };

        let should_fetch = self.available_models.is_empty()
            || from_settings.is_some()
            || self.models_error.is_some();

        let selected = self
            .available_models
            .iter()
            .position(|m| m == &current_model)
            .unwrap_or(0);

        self.modal = Modal::ModelPicker(ModelPickerState {
            filter: TextInput::new(""),
            selected,
            scroll: 0,
            base_url: base_url.clone(),
            api_key: api_key.clone(),
            return_to_settings: from_settings,
        });

        if should_fetch && !base_url.is_empty() {
            self.trigger_fetch_models(base_url, api_key);
        }
    }

    fn apply_picked_model(&mut self, model: String, return_to_settings: Option<SettingsForm>) {
        if let Some(mut form) = return_to_settings {
            form.model = TextInput::new(model);
            form.active_field = 2;
            self.modal = Modal::Settings(form);
        } else {
            self.config.model = model.clone();
            match self.config.save(&self.config_path) {
                Ok(()) => self.set_notice(format!("Model set to {model}")),
                Err(err) => self.set_notice(format!("Model set to {model} (save err: {err})")),
            }
            self.modal = Modal::None;
        }
    }

    pub fn open_settings(&mut self) {
        self.modal = Modal::Settings(SettingsForm::from_config(&self.config));
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_visible = !self.sidebar_visible;
        if !self.sidebar_visible && self.focus == Focus::Sidebar {
            self.focus = Focus::Input;
        }
    }

    pub fn toggle_theme(&mut self) {
        let next = match self.theme.kind {
            ThemeKind::Dark => ThemePreference::Light,
            ThemeKind::Light => ThemePreference::Dark,
        };
        self.set_theme_preference(next);
    }

    pub fn set_theme_preference(&mut self, pref: ThemePreference) {
        self.config.theme = pref.as_str().to_string();
        let kind = match pref {
            ThemePreference::Auto => self.detected_theme,
            ThemePreference::Dark => ThemeKind::Dark,
            ThemePreference::Light => ThemeKind::Light,
        };
        self.theme = Theme::from_kind(kind);
        let _ = self.config.save(&self.config_path);
        let kind_label = match kind {
            ThemeKind::Dark => "Dark",
            ThemeKind::Light => "Light",
        };
        match pref {
            ThemePreference::Auto => self.set_notice(format!("Theme: Auto ({kind_label})")),
            _ => self.set_notice(format!("Theme: {kind_label}")),
        }
    }

    pub fn trigger_self_update(&mut self) {
        if self.updating {
            self.set_notice("Update already in progress…");
            return;
        }
        self.updating = true;
        self.set_notice("Checking & downloading latest release from GitHub…");
        let tx = self.async_tx.clone();
        tokio::spawn(async move {
            let res = update::perform_self_update()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(AsyncEvent::UpdateCompleted(res));
        });
    }

    pub fn toggle_tools_enabled(&mut self) {
        self.config.tools_enabled = !self.config.tools_enabled;
        let _ = self.config.save(&self.config_path);
        self.set_notice(if self.config.tools_enabled {
            "Tools enabled (web_search, fetch_url, current_time)"
        } else {
            "Tools disabled (chat only)"
        });
    }

    fn save_settings_form(&mut self, form: &SettingsForm) {
        let endpoint_changed = self.config.base_url.trim() != form.base_url.text.trim()
            || self.config.api_key.trim() != form.api_key.text.trim();

        self.config.base_url = form.base_url.text.trim().to_string();
        self.config.api_key = form.api_key.text.trim().to_string();
        self.config.model = form.model.text.trim().to_string();
        self.config.system_prompt = form.system_prompt.text.trim().to_string();
        let temp_str = form.temperature.text.trim();
        self.config.temperature = if temp_str.is_empty() {
            None
        } else {
            temp_str.parse::<f32>().ok()
        };
        let sp = form.search_provider.text.trim().to_string();
        self.config.search_provider = if sp.is_empty() {
            "duckduckgo".to_string()
        } else {
            sp
        };
        self.config.search_api_key = form.search_api_key.text.trim().to_string();

        match self.config.save(&self.config_path) {
            Ok(()) => {
                self.set_notice(format!(
                    "Settings saved to {}",
                    self.config_path.display()
                ));
            }
            Err(err) => {
                self.set_notice(format!("Failed to save config: {err}"));
            }
        }

        if endpoint_changed && !self.config.base_url.is_empty() {
            self.available_models.clear();
            self.trigger_fetch_models(self.config.base_url.clone(), self.config.api_key.clone());
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        // Global quit
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('q') {
            self.cancel_stream(false);
            self.should_quit = true;
            return;
        }

        // Ctrl+C: copy active selection first -> else cancel active stream/tools -> else quit
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            if self.selection.as_ref().is_some_and(|s| s.is_non_empty()) {
                self.copy_current_selection();
            } else if self.is_busy() {
                self.cancel_stream(true);
            } else {
                self.should_quit = true;
            }
            return;
        }

        if !matches!(self.modal, Modal::None) {
            self.handle_modal_key(key);
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
            self.open_settings();
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('n') {
            self.create_new_topic();
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('b') {
            self.toggle_sidebar();
            return;
        }

        if key.code == KeyCode::Tab {
            self.cycle_focus(false);
            return;
        }

        if key.code == KeyCode::BackTab {
            self.cycle_focus(true);
            return;
        }

        if key.code == KeyCode::Esc {
            if self.selection.is_some() {
                self.selection = None;
            } else if self.is_busy() {
                self.cancel_stream(true);
            } else if self.focus != Focus::Input {
                self.focus = Focus::Input;
            }
            return;
        }

        match self.focus {
            Focus::Sidebar => self.handle_sidebar_key(key),
            Focus::Chat => self.handle_chat_key(key),
            Focus::Input => self.handle_input_key(key),
        }
    }

    fn handle_modal_key(&mut self, key: KeyEvent) {
        let modal = std::mem::replace(&mut self.modal, Modal::None);
        match modal {
            Modal::Help => {
                if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
                    self.modal = Modal::None;
                } else {
                    self.modal = Modal::Help;
                }
            }
            Modal::ToolApproval(approval) => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.execute_tool_batch(approval.topic_id, approval.round, approval.calls);
                    self.modal = Modal::None;
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                    self.deny_tool_batch(approval.topic_id, approval.calls);
                    self.modal = Modal::None;
                }
                _ => {
                    self.modal = Modal::ToolApproval(approval);
                }
            },
            Modal::ConfirmDelete { topic_id, title } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.delete_topic_by_id(topic_id);
                    self.modal = Modal::None;
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                    self.modal = Modal::None;
                }
                _ => {
                    self.modal = Modal::ConfirmDelete { topic_id, title };
                }
            },
            Modal::Rename {
                topic_id,
                mut input,
            } => match key.code {
                KeyCode::Esc => {
                    self.modal = Modal::None;
                }
                KeyCode::Enter => {
                    let new_title = input.text.trim().to_string();
                    if !new_title.is_empty()
                        && let Some(topic) = self.topics.iter_mut().find(|t| t.id == topic_id)
                    {
                        topic.title = new_title;
                        topic.updated_at = chrono::Utc::now();
                        let _ = self.storage.save_topic(topic);
                        self.set_notice("Topic renamed");
                    }
                    self.modal = Modal::None;
                }
                _ => {
                    apply_single_line_edit(&mut input, key);
                    self.modal = Modal::Rename { topic_id, input };
                }
            },
            Modal::ModelPicker(mut picker) => match key.code {
                KeyCode::Esc => {
                    if let Some(form) = picker.return_to_settings {
                        self.modal = Modal::Settings(form);
                    } else {
                        self.modal = Modal::None;
                    }
                }
                KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    let base = picker.base_url.clone();
                    let api_key = picker.api_key.clone();
                    self.modal = Modal::ModelPicker(picker);
                    self.trigger_fetch_models(base, api_key);
                }
                KeyCode::Up => {
                    picker.selected = picker.selected.saturating_sub(1);
                    self.modal = Modal::ModelPicker(picker);
                }
                KeyCode::Down => {
                    let len = self.filtered_models(&picker.filter.text).len();
                    if len > 0 && picker.selected + 1 < len {
                        picker.selected += 1;
                    }
                    self.modal = Modal::ModelPicker(picker);
                }
                KeyCode::PageUp => {
                    picker.selected = picker.selected.saturating_sub(8);
                    self.modal = Modal::ModelPicker(picker);
                }
                KeyCode::PageDown => {
                    let len = self.filtered_models(&picker.filter.text).len();
                    if len > 0 {
                        picker.selected = (picker.selected + 8).min(len - 1);
                    }
                    self.modal = Modal::ModelPicker(picker);
                }
                KeyCode::Enter => {
                    let filtered = self.filtered_models(&picker.filter.text);
                    if let Some(chosen) = filtered.get(picker.selected).cloned() {
                        self.apply_picked_model(chosen, picker.return_to_settings);
                    } else if !picker.filter.text.trim().is_empty() {
                        let custom = picker.filter.text.trim().to_string();
                        self.apply_picked_model(custom, picker.return_to_settings);
                    } else {
                        self.modal = Modal::ModelPicker(picker);
                    }
                }
                _ => {
                    apply_single_line_edit(&mut picker.filter, key);
                    picker.selected = 0;
                    picker.scroll = 0;
                    self.modal = Modal::ModelPicker(picker);
                }
            },
            Modal::Settings(mut form) => match key.code {
                KeyCode::Esc => {
                    self.modal = Modal::None;
                }
                KeyCode::Tab | KeyCode::Down => {
                    form.active_field = (form.active_field + 1) % SettingsForm::FIELD_COUNT;
                    self.modal = Modal::Settings(form);
                }
                KeyCode::BackTab | KeyCode::Up => {
                    form.active_field =
                        (form.active_field + SettingsForm::FIELD_COUNT - 1) % SettingsForm::FIELD_COUNT;
                    self.modal = Modal::Settings(form);
                }
                KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    form.reveal_api_key = !form.reveal_api_key;
                    self.modal = Modal::Settings(form);
                }
                KeyCode::Enter => {
                    self.save_settings_form(&form);
                    self.modal = Modal::None;
                }
                _ => {
                    apply_single_line_edit(form.active_input_mut(), key);
                    self.modal = Modal::Settings(form);
                }
            },
            Modal::None => {}
        }
    }

    fn handle_sidebar_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                if self.selected_topic > 0 {
                    self.select_topic(self.selected_topic - 1);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.selected_topic + 1 < self.topics.len() {
                    self.select_topic(self.selected_topic + 1);
                }
            }
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                self.focus = Focus::Input;
            }
            KeyCode::Char('n') => {
                self.create_new_topic();
            }
            KeyCode::Char('r') => {
                if let Some(topic) = self.current_topic() {
                    self.modal = Modal::Rename {
                        topic_id: topic.id,
                        input: TextInput::new(topic.title.clone()),
                    };
                }
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                if let Some(topic) = self.current_topic() {
                    self.modal = Modal::ConfirmDelete {
                        topic_id: topic.id,
                        title: topic.title.clone(),
                    };
                }
            }
            KeyCode::Char('?') => {
                self.modal = Modal::Help;
            }
            _ => {}
        }
    }

    fn handle_chat_key(&mut self, key: KeyEvent) {
        let page = self.last_chat_viewport_height.saturating_sub(2).max(4);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.scroll_chat_up(1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll_chat_down(1),
            KeyCode::PageUp | KeyCode::Char('u') => self.scroll_chat_up(page),
            KeyCode::PageDown | KeyCode::Char('d') => self.scroll_chat_down(page),
            KeyCode::Home | KeyCode::Char('g') => {
                self.chat_scroll = 0;
                self.auto_follow = false;
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.scroll_to_bottom();
            }
            KeyCode::Char('y') | KeyCode::Char('c') => {
                self.copy_selection_or_last_reply();
            }
            KeyCode::Char('t') => {
                self.tools_expanded = !self.tools_expanded;
                self.set_notice(if self.tools_expanded {
                    "Tool output cards: Expanded"
                } else {
                    "Tool output cards: Compact"
                });
            }
            KeyCode::Char('i') | KeyCode::Enter => {
                self.focus = Focus::Input;
            }
            KeyCode::Left | KeyCode::Char('h') if self.sidebar_visible => {
                self.focus = Focus::Sidebar;
            }
            KeyCode::Char('?') => {
                self.modal = Modal::Help;
            }
            _ => {}
        }
    }

    fn handle_input_key(&mut self, key: KeyEvent) {
        // Shift+Enter (works on Kitty/Ghostty/Retty via Kitty Keyboard Protocol), Alt+Enter, Ctrl+J, or literal '\n' inserts newline
        if (key.code == KeyCode::Enter
            && (key.modifiers.contains(KeyModifiers::ALT)
                || key.modifiers.contains(KeyModifiers::SHIFT)))
            || (key.code == KeyCode::Char('j') && key.modifiers.contains(KeyModifiers::CONTROL))
            || key.code == KeyCode::Char('\n')
        {
            self.composer.insert_char('\n');
            return;
        }

        // Enter: if line ends with '\', treat as newline continuation; otherwise send message
        if key.code == KeyCode::Enter {
            if self.composer.text[..self.composer.cursor].ends_with('\\') {
                self.composer.backspace();
                self.composer.insert_char('\n');
                return;
            }
            self.send_message();
            return;
        }

        // Scroll chat directly from input box via PageUp / PageDown
        if key.code == KeyCode::PageUp {
            let page = self.last_chat_viewport_height.saturating_sub(2).max(4);
            self.scroll_chat_up(page);
            return;
        }
        if key.code == KeyCode::PageDown {
            let page = self.last_chat_viewport_height.saturating_sub(2).max(4);
            self.scroll_chat_down(page);
            return;
        }

        match key.code {
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.composer.clear();
            }
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.composer.move_home();
            }
            KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.composer.move_end();
            }
            KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.attach_clipboard_image();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.composer.insert_char(c);
            }
            KeyCode::Backspace => self.composer.backspace(),
            KeyCode::Delete => self.composer.delete(),
            KeyCode::Left => self.composer.move_left(),
            KeyCode::Right => self.composer.move_right(),
            KeyCode::Up => self.composer.move_up(),
            KeyCode::Down => self.composer.move_down(),
            KeyCode::Home => self.composer.move_home(),
            KeyCode::End => self.composer.move_end(),
            _ => {}
        }
    }

    fn cycle_focus(&mut self, reverse: bool) {
        self.focus = match (self.focus, self.sidebar_visible, reverse) {
            (Focus::Input, true, false) => Focus::Sidebar,
            (Focus::Sidebar, _, false) => Focus::Chat,
            (Focus::Chat, _, false) => Focus::Input,
            (Focus::Input, false, false) => Focus::Chat,

            (Focus::Input, _, true) => Focus::Chat,
            (Focus::Chat, true, true) => Focus::Sidebar,
            (Focus::Chat, false, true) => Focus::Input,
            (Focus::Sidebar, _, true) => Focus::Input,
        };
    }

    pub fn select_topic(&mut self, index: usize) {
        if index < self.topics.len() {
            self.selected_topic = index;
            self.selection = None;
            self.auto_follow = true;
            self.scroll_to_bottom();
        }
    }

    pub fn create_new_topic(&mut self) {
        if let Some(cur) = self.current_topic()
            && cur.messages.is_empty()
            && cur.is_default_title()
        {
            self.focus = Focus::Input;
            self.set_notice("Already in a fresh topic");
            return;
        }

        let topic = Topic::new();
        let _ = self.storage.save_topic(&topic);
        self.topics.insert(0, topic);
        self.selected_topic = 0;
        self.selection = None;
        self.chat_scroll = 0;
        self.auto_follow = true;
        self.focus = Focus::Input;
        self.set_notice("Created new chat topic");
    }

    fn delete_topic_by_id(&mut self, topic_id: Uuid) {
        if self
            .active_stream
            .as_ref()
            .is_some_and(|s| s.topic_id == topic_id)
        {
            self.cancel_stream(false);
        }

        if let Some(pos) = self.topics.iter().position(|t| t.id == topic_id) {
            self.topics.remove(pos);
            let _ = self.storage.delete_topic(topic_id);
        }

        if self.topics.is_empty() {
            let topic = Topic::new();
            let _ = self.storage.save_topic(&topic);
            self.topics.push(topic);
            self.selected_topic = 0;
        } else if self.selected_topic >= self.topics.len() {
            self.selected_topic = self.topics.len() - 1;
        }

        self.selection = None;
        self.auto_follow = true;
        self.scroll_to_bottom();
        self.set_notice("Topic deleted");
    }

    pub fn send_message(&mut self) {
        if self.is_busy() {
            self.set_notice("Wait for current reply/tool or press Esc to stop");
            return;
        }

        let content = self.composer.text.trim().to_string();
        if content.is_empty() && self.pending_attachments.is_empty() {
            return;
        }

        // Built-in slash commands
        if self.pending_attachments.is_empty() {
            if let Some(path) = content
                .strip_prefix("/attach ")
                .or_else(|| content.strip_prefix("/img "))
            {
                self.composer.clear();
                self.attach_image_path(path);
                return;
            }
            if let Some(arg) = content.strip_prefix("/theme ") {
                self.composer.clear();
                let pref = ThemePreference::from_str_lossy(arg);
                self.set_theme_preference(pref);
                return;
            }
            match content.as_str() {
                "/theme" => {
                    self.composer.clear();
                    self.toggle_theme();
                    return;
                }
                "/update" => {
                    self.composer.clear();
                    self.trigger_self_update();
                    return;
                }
                "/version" => {
                    self.composer.clear();
                    self.set_notice(format!(
                        "tChat v{} ({}) · github.com/{}",
                        update::CURRENT_VERSION,
                        update::current_target_triple(),
                        update::GITHUB_REPO
                    ));
                    return;
                }
                "/config" | "/settings" => {
                    self.composer.clear();
                    self.open_settings();
                    return;
                }
                "/model" | "/models" => {
                    self.composer.clear();
                    self.open_model_picker(None);
                    return;
                }
                "/tools" => {
                    self.composer.clear();
                    self.toggle_tools_enabled();
                    return;
                }
                "/tools-expand" => {
                    self.composer.clear();
                    self.tools_expanded = !self.tools_expanded;
                    self.set_notice(if self.tools_expanded {
                        "Tool output cards: Expanded"
                    } else {
                        "Tool output cards: Compact"
                    });
                    return;
                }
                "/approval" => {
                    self.composer.clear();
                    self.config.require_tool_approval = !self.config.require_tool_approval;
                    let _ = self.config.save(&self.config_path);
                    self.set_notice(if self.config.require_tool_approval {
                        "Tool approval prompt: ON (will ask before running tools)"
                    } else {
                        "Tool approval prompt: OFF (auto-run built-in read-only tools)"
                    });
                    return;
                }
                "/paste" => {
                    self.composer.clear();
                    self.attach_clipboard_image();
                    return;
                }
                "/images" => {
                    self.composer.clear();
                    self.images_enabled = !self.images_enabled;
                    self.set_notice(if self.images_enabled {
                        "Inline Kitty images: ON"
                    } else {
                        "Inline Kitty images: OFF"
                    });
                    return;
                }
                "/copy" => {
                    self.composer.clear();
                    self.copy_selection_or_last_reply();
                    return;
                }
                "/help" => {
                    self.composer.clear();
                    self.modal = Modal::Help;
                    return;
                }
                "/new" => {
                    self.composer.clear();
                    self.create_new_topic();
                    return;
                }
                _ => {}
            }
        }

        if self.topics.is_empty() {
            self.create_new_topic();
        }

        self.composer.clear();
        self.selection = None;
        let attachments = std::mem::take(&mut self.pending_attachments);

        let topic_id = {
            let topic = &mut self.topics[self.selected_topic];
            if topic.messages.is_empty() && topic.is_default_title() {
                let title_src = if !content.is_empty() {
                    content.as_str()
                } else {
                    attachments
                        .first()
                        .map(|a| a.name.as_str())
                        .unwrap_or("Image Chat")
                };
                topic.title = Topic::auto_title_from(title_src);
            }
            topic
                .messages
                .push(Message::with_attachments(Role::User, content, attachments));
            topic.updated_at = chrono::Utc::now();
            let _ = self.storage.save_topic(topic);
            topic.id
        };

        if self.selected_topic != 0 {
            let moved = self.topics.remove(self.selected_topic);
            self.topics.insert(0, moved);
            self.selected_topic = 0;
        }

        self.spawn_assistant_stream(topic_id, 0);
    }

    fn spawn_assistant_stream(&mut self, topic_id: Uuid, round: usize) {
        let Some(topic) = self.topics.iter_mut().find(|t| t.id == topic_id) else {
            return;
        };

        let history = topic.messages.clone();
        let assistant_msg = Message::new(Role::Assistant, "");
        let assistant_id = assistant_msg.id;
        topic.messages.push(assistant_msg);

        self.auto_follow = true;
        self.scroll_to_bottom();

        let cfg = self.config.clone();
        let tx = self.async_tx.clone();
        let allow_tools = round < MAX_TOOL_ROUNDS;
        let handle = tokio::spawn(async move {
            llm::stream_chat(cfg, history, topic_id, assistant_id, allow_tools, tx).await;
        });

        self.active_stream = Some(ActiveStream {
            topic_id,
            message_id: assistant_id,
            round,
            abort_handle: handle.abort_handle(),
        });
    }

    fn execute_tool_batch(&mut self, topic_id: Uuid, round: usize, calls: Vec<ToolCall>) {
        if calls.is_empty() {
            return;
        }
        let mut abort_handles = Vec::with_capacity(calls.len());
        let mut running_names = Vec::with_capacity(calls.len());

        for call in calls {
            running_names.push(call.name.clone());
            let cfg = self.config.clone();
            let tx = self.async_tx.clone();
            let handle = tokio::spawn(async move {
                tools::execute_tool_async(topic_id, call, cfg, tx).await;
            });
            abort_handles.push(handle.abort_handle());
        }

        self.set_notice(format!("Running tools: {}", running_names.join(", ")));
        self.active_tools = Some(ActiveToolBatch {
            topic_id,
            round,
            remaining: abort_handles.len(),
            running_names,
            abort_handles,
        });
    }

    fn deny_tool_batch(&mut self, topic_id: Uuid, calls: Vec<ToolCall>) {
        if let Some(topic) = self.topics.iter_mut().find(|t| t.id == topic_id) {
            for call in calls {
                topic.messages.push(Message::tool_result(
                    call.id,
                    call.name,
                    "Tool execution denied by user.".to_string(),
                    0,
                    true,
                ));
            }
            topic.updated_at = chrono::Utc::now();
            let _ = self.storage.save_topic(topic);
        }
        self.set_notice("Tool call denied");
        // Let the model respond cleanly without the tool
        self.spawn_assistant_stream(topic_id, MAX_TOOL_ROUNDS);
    }

    pub fn cancel_stream(&mut self, notify: bool) {
        let mut cancelled = false;

        if let Some(stream) = self.active_stream.take() {
            stream.abort_handle.abort();
            cancelled = true;
            if let Some(topic) = self.topics.iter_mut().find(|t| t.id == stream.topic_id) {
                if let Some(msg) = topic.messages.iter_mut().find(|m| m.id == stream.message_id)
                    && msg.content.is_empty()
                    && msg.tool_calls.is_empty()
                {
                    msg.content = "_(Generation cancelled)_".to_string();
                }
                topic.updated_at = chrono::Utc::now();
                let _ = self.storage.save_topic(topic);
            }
        }

        if let Some(batch) = self.active_tools.take() {
            for h in batch.abort_handles {
                h.abort();
            }
            cancelled = true;
        }

        if cancelled && notify {
            self.set_notice("Stopped");
        }
    }

    pub fn handle_async_event(&mut self, ev: AsyncEvent) {
        match ev {
            AsyncEvent::Stream(sev) => self.handle_stream_event(sev),
            AsyncEvent::ModelsFetched { result } => {
                self.fetching_models = false;
                match result {
                    Ok(models) => {
                        self.models_error = None;
                        let count = models.len();
                        self.available_models = models;
                        if self.config.model.trim().is_empty()
                            && let Some(first) = self.available_models.first().cloned()
                        {
                            self.config.model = first.clone();
                            let _ = self.config.save(&self.config_path);
                            self.set_notice(format!("Fetched {count} models · Auto-selected {first}"));
                        } else {
                            self.set_notice(format!("Fetched {count} models from endpoint"));
                        }

                        if let Modal::ModelPicker(picker) = &mut self.modal {
                            let target = picker
                                .return_to_settings
                                .as_ref()
                                .map(|f| f.model.text.trim().to_string())
                                .unwrap_or_else(|| self.config.model.trim().to_string());
                            picker.selected = self
                                .available_models
                                .iter()
                                .position(|m| m == &target)
                                .unwrap_or(0);
                            picker.scroll = 0;
                        }
                    }
                    Err(err) => {
                        self.models_error = Some(err.clone());
                        if matches!(self.modal, Modal::ModelPicker(_)) {
                            self.set_notice(format!("Fetch models failed: {err}"));
                        }
                    }
                }
            }
            AsyncEvent::ToolFinished {
                topic_id,
                tool_call_id,
                tool_name,
                output,
                duration_ms,
                is_error,
            } => {
                // Ignore results if tool batch was already cancelled
                let Some(batch) = &mut self.active_tools else {
                    return;
                };
                if batch.topic_id != topic_id {
                    return;
                }

                if let Some(topic) = self.topics.iter_mut().find(|t| t.id == topic_id) {
                    topic.messages.push(Message::tool_result(
                        tool_call_id,
                        tool_name,
                        output,
                        duration_ms,
                        is_error,
                    ));
                    topic.updated_at = chrono::Utc::now();
                    let _ = self.storage.save_topic(topic);
                }

                batch.remaining = batch.remaining.saturating_sub(1);
                let finished_round = if batch.remaining == 0 {
                    let round = batch.round;
                    self.active_tools = None;
                    Some(round)
                } else {
                    None
                };

                if self.auto_follow {
                    self.scroll_to_bottom();
                }

                if let Some(round) = finished_round {
                    self.spawn_assistant_stream(topic_id, round + 1);
                }
            }
            AsyncEvent::UpdateChecked(maybe_rel) => {
                if let Some(rel) = maybe_rel {
                    self.set_notice(format!(
                        "New version {} available! Click [⬆ {}] or type /update",
                        rel.tag_name, rel.tag_name
                    ));
                    self.available_update = Some(rel);
                }
            }
            AsyncEvent::UpdateCompleted(res) => {
                self.updating = false;
                match res {
                    Ok(msg) => {
                        self.available_update = None;
                        self.set_notice(msg);
                    }
                    Err(err) => {
                        self.set_notice(format!("Update failed: {err}"));
                    }
                }
            }
            AsyncEvent::ImageLoaded { key, result } => {
                self.loading_images.remove(&key);
                match result {
                    Ok(img) => {
                        self.image_meta.insert(
                            key.clone(),
                            ImageRenderMeta {
                                width: img.width,
                                height: img.height,
                                failed: false,
                            },
                        );
                        self.loaded_images.insert(key, img);
                        if self.auto_follow {
                            self.scroll_to_bottom();
                        }
                    }
                    Err(err) => {
                        self.image_meta.insert(
                            key.clone(),
                            ImageRenderMeta {
                                width: 0,
                                height: 0,
                                failed: true,
                            },
                        );
                        self.set_notice(format!("Image load failed: {err}"));
                    }
                }
            }
        }
    }

    fn handle_stream_event(&mut self, ev: StreamEvent) {
        match ev {
            StreamEvent::Delta {
                topic_id,
                message_id,
                content,
                reasoning,
            } => {
                if let Some(topic) = self.topics.iter_mut().find(|t| t.id == topic_id)
                    && let Some(msg) = topic.messages.iter_mut().find(|m| m.id == message_id)
                {
                    if let Some(r) = reasoning {
                        msg.reasoning.get_or_insert_with(String::new).push_str(&r);
                    }
                    if let Some(c) = content {
                        msg.content.push_str(&c);
                    }
                }
                if self.auto_follow {
                    self.scroll_to_bottom();
                }
            }
            StreamEvent::Done {
                topic_id,
                message_id,
                tool_calls,
            } => {
                let mut completed_round = 0usize;
                if let Some(s) = &self.active_stream
                    && s.topic_id == topic_id
                    && s.message_id == message_id
                {
                    completed_round = s.round;
                    self.active_stream = None;
                }
                if let Some(topic) = self.topics.iter_mut().find(|t| t.id == topic_id) {
                    if !tool_calls.is_empty()
                        && let Some(msg) = topic.messages.iter_mut().find(|m| m.id == message_id)
                    {
                        msg.tool_calls = tool_calls.clone();
                    }
                    topic.updated_at = chrono::Utc::now();
                    let _ = self.storage.save_topic(topic);
                }
                if self.auto_follow {
                    self.scroll_to_bottom();
                }

                if !tool_calls.is_empty() {
                    if completed_round >= MAX_TOOL_ROUNDS {
                        self.set_notice("Reached max tool call rounds");
                    } else if self.config.require_tool_approval {
                        self.modal = Modal::ToolApproval(ToolApprovalState {
                            topic_id,
                            round: completed_round,
                            calls: tool_calls,
                        });
                    } else {
                        self.execute_tool_batch(topic_id, completed_round, tool_calls);
                    }
                }
            }
            StreamEvent::Error {
                topic_id,
                message_id,
                error,
            } => {
                if self
                    .active_stream
                    .as_ref()
                    .is_some_and(|s| s.topic_id == topic_id && s.message_id == message_id)
                {
                    self.active_stream = None;
                }
                if let Some(topic) = self.topics.iter_mut().find(|t| t.id == topic_id) {
                    if let Some(msg) = topic.messages.iter_mut().find(|m| m.id == message_id) {
                        if !msg.content.is_empty() {
                            msg.content.push_str("\n\n");
                        }
                        msg.content.push_str(&format!("**Error:** {error}"));
                    }
                    topic.updated_at = chrono::Utc::now();
                    let _ = self.storage.save_topic(topic);
                }
                self.set_notice(format!("API error: {error}"));
                if self.auto_follow {
                    self.scroll_to_bottom();
                }
            }
        }
    }

    pub fn max_chat_scroll(&self) -> usize {
        self.last_chat_total_lines
            .saturating_sub(self.last_chat_viewport_height)
    }

    pub fn scroll_chat_up(&mut self, lines: usize) {
        self.chat_scroll = self.chat_scroll.saturating_sub(lines);
        self.auto_follow = false;
    }

    pub fn scroll_chat_down(&mut self, lines: usize) {
        let max_s = self.max_chat_scroll();
        self.chat_scroll = (self.chat_scroll + lines).min(max_s);
        if self.chat_scroll >= max_s {
            self.auto_follow = true;
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        self.chat_scroll = self.max_chat_scroll();
        self.auto_follow = true;
    }
}

fn apply_single_line_edit(input: &mut TextInput, key: KeyEvent) {
    match key.code {
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => input.clear(),
        KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => input.move_home(),
        KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => input.move_end(),
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => input.insert_char(c),
        KeyCode::Backspace => input.backspace(),
        KeyCode::Delete => input.delete(),
        KeyCode::Left => input.move_left(),
        KeyCode::Right => input.move_right(),
        KeyCode::Home => input.move_home(),
        KeyCode::End => input.move_end(),
        _ => {}
    }
}

fn rect_contains(rect: Rect, (col, row): (u16, u16)) -> bool {
    rect.width > 0
        && rect.height > 0
        && col >= rect.x
        && col < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_input_handles_cjk_and_multiline_editing() {
        let mut input = TextInput::new("");
        input.insert_str("你好世界");
        assert_eq!(input.text, "你好世界");
        input.move_left();
        input.backspace();
        assert_eq!(input.text, "你好界");
        input.insert_char('\n');
        input.insert_str("第二行");
        assert_eq!(input.line_count(), 2);
        input.move_up();
        assert!(input.cursor <= "你好".len());
    }
}

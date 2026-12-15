use crate::model::{Message, Role};
use crate::theme::Theme;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::HashMap;
use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone)]
pub struct RenderedLine {
    pub line: Line<'static>,
    /// True when this line is a soft-wrap continuation of the previous line (join without '\n' on copy)
    pub soft_wrapped: bool,
    /// Number of leading display columns that are UI chrome/indent (used for clean copy when selecting full lines)
    pub chrome_cols: usize,
}

#[derive(Debug, Clone)]
pub struct ImageSlot {
    pub key: String,
    pub start_line: usize,
    pub rows: usize,
    pub cols: usize,
    pub col_offset: usize,
}

#[derive(Debug, Clone, Default)]
pub struct RenderedChat {
    pub lines: Vec<RenderedLine>,
    pub image_slots: Vec<ImageSlot>,
    pub requested_images: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct ImageRenderMeta {
    pub width: u32,
    pub height: u32,
    pub failed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct RenderContext<'a> {
    pub max_width: usize,
    pub cell_px: (u16, u16),
    pub spinner: char,
    pub images: &'a HashMap<String, ImageRenderMeta>,
    pub images_enabled: bool,
    pub tools_expanded: bool,
    pub theme: &'a Theme,
}

#[derive(Clone)]
struct StyledSpan {
    text: String,
    style: Style,
}

impl RenderedLine {
    fn plain(line: Line<'static>) -> Self {
        Self {
            line,
            soft_wrapped: false,
            chrome_cols: 0,
        }
    }

    fn with_meta(line: Line<'static>, soft_wrapped: bool, chrome_cols: usize) -> Self {
        Self {
            line,
            soft_wrapped,
            chrome_cols,
        }
    }

    pub fn raw_text(&self) -> String {
        let mut s = String::new();
        for sp in &self.line.spans {
            s.push_str(&sp.content);
        }
        s
    }
}

/// Render an entire list of topic messages into display-width-wrapped lines plus inline Kitty image slots.
pub fn render_topic_messages(
    messages: &[Message],
    streaming_msg_id: Option<uuid::Uuid>,
    ctx: &RenderContext<'_>,
) -> RenderedChat {
    let mut doc = RenderedChat::default();
    for msg in messages {
        let is_streaming = streaming_msg_id == Some(msg.id);
        render_message_into(&mut doc, msg, is_streaming, ctx);
    }
    doc
}

fn render_message_into(
    doc: &mut RenderedChat,
    msg: &Message,
    is_streaming: bool,
    ctx: &RenderContext<'_>,
) {
    let width = ctx.max_width.max(12);
    let spinner = ctx.spinner;

    // Dedicated compact card rendering for Role::Tool results
    if msg.role == Role::Tool {
        render_tool_result_card(doc, msg, width, ctx.tools_expanded, ctx.theme);
        return;
    }

    let th = ctx.theme;
    let time_str = msg
        .created_at
        .with_timezone(&chrono::Local)
        .format("%H:%M")
        .to_string();

    let (badge, badge_style, accent) = match msg.role {
        Role::User => (
            " You ",
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent)
                .add_modifier(Modifier::BOLD),
            th.accent,
        ),
        Role::Assistant => (
            " Assistant ",
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_green)
                .add_modifier(Modifier::BOLD),
            th.accent_green,
        ),
        Role::System => (
            " System ",
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_yellow)
                .add_modifier(Modifier::BOLD),
            th.accent_yellow,
        ),
        Role::Tool => (
            " Tool ",
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_magenta)
                .add_modifier(Modifier::BOLD),
            th.accent_magenta,
        ),
    };

    let mut header_spans = vec![
        Span::styled(badge, badge_style),
        Span::raw(" "),
        Span::styled(time_str, Style::default().fg(th.fg_dim)),
    ];
    if is_streaming {
        header_spans.push(Span::raw(" "));
        header_spans.push(Span::styled(
            format!("{spinner} streaming…"),
            Style::default().fg(accent).add_modifier(Modifier::ITALIC),
        ));
    }
    doc.lines.push(RenderedLine::plain(Line::from(header_spans)));

    // Render user-attached images (Phase 2 multimodal)
    for att in &msg.attachments {
        push_image_block(doc, &att.path, &att.name, 2, width.saturating_sub(2), ctx);
    }

    // Optional reasoning / thinking block (DeepSeek-R1, o1/o3 proxies, etc.)
    if let Some(reasoning) = &msg.reasoning
        && !reasoning.trim().is_empty()
    {
        doc.lines.push(RenderedLine::plain(Line::from(vec![Span::styled(
            "╭─ Thinking",
            Style::default()
                .fg(th.fg_dim)
                .add_modifier(Modifier::ITALIC),
        )])));
        let prefix = vec![StyledSpan {
            text: "│ ".to_string(),
            style: Style::default().fg(th.fg_dim),
        }];
        let style = Style::default()
            .fg(th.fg_muted)
            .add_modifier(Modifier::ITALIC);
        for raw_line in reasoning.split('\n') {
            let trimmed_cr = raw_line.trim_end_matches('\r');
            if trimmed_cr.is_empty() {
                doc.lines.push(RenderedLine::with_meta(
                    Line::from(vec![Span::styled("│ ", Style::default().fg(th.fg_dim))]),
                    false,
                    2,
                ));
            } else {
                let wrapped = wrap_styled_spans(
                    &[StyledSpan {
                        text: trimmed_cr.to_string(),
                        style,
                    }],
                    &prefix,
                    &prefix,
                    width,
                    2,
                );
                doc.lines.extend(wrapped);
            }
        }
        doc.lines.push(RenderedLine::plain(Line::from(vec![Span::styled(
            "╰──────────",
            Style::default().fg(th.fg_dim),
        )])));
    }

    if msg.content.is_empty() && msg.tool_calls.is_empty() && is_streaming {
        doc.lines.push(RenderedLine::plain(Line::from(vec![Span::styled(
            format!("  {spinner} Waiting for response…"),
            Style::default()
                .fg(th.fg_dim)
                .add_modifier(Modifier::ITALIC),
        )])));
    } else if msg.role == Role::User {
        let user_style = Style::default().fg(th.fg_primary);
        let indent = vec![StyledSpan {
            text: "  ".to_string(),
            style: Style::default(),
        }];
        for raw_line in msg.content.split('\n') {
            let clean = raw_line.trim_end_matches('\r');
            if clean.is_empty() {
                doc.lines.push(RenderedLine::with_meta(Line::default(), false, 0));
            } else {
                doc.lines.extend(wrap_styled_spans(
                    &[StyledSpan {
                        text: clean.to_string(),
                        style: user_style,
                    }],
                    &indent,
                    &indent,
                    width,
                    2,
                ));
            }
        }
    } else if !msg.content.is_empty() {
        let md_width = width.saturating_sub(2);
        let md_doc = render_markdown_with_images(&msg.content, md_width, 2, ctx);
        let base_line = doc.lines.len();
        for mut rl in md_doc.lines {
            let mut spans = vec![Span::raw("  ")];
            spans.extend(rl.line.spans);
            rl.line = Line::from(spans);
            rl.chrome_cols += 2;
            doc.lines.push(rl);
        }
        for mut slot in md_doc.image_slots {
            slot.start_line += base_line;
            doc.image_slots.push(slot);
        }
        for req in md_doc.requested_images {
            if !doc.requested_images.contains(&req) {
                doc.requested_images.push(req);
            }
        }
    }

    // Render tool call cards invoked by assistant
    for tc in &msg.tool_calls {
        let border = Style::default().fg(th.accent_magenta);
        let bar_w = width.saturating_sub(tc.name.len() + 10).min(48);
        doc.lines.push(RenderedLine::plain(Line::from(vec![
            Span::raw("  "),
            Span::styled("╭─ 🛠 ", border),
            Span::styled(
                tc.name.clone(),
                Style::default()
                    .fg(th.accent_magenta)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" {}", "─".repeat(bar_w)), border),
        ])));

        let args_display = if tc.arguments.trim().is_empty() {
            "{}".to_string()
        } else {
            tc.arguments.trim().to_string()
        };
        let prefix = vec![StyledSpan {
            text: "  │ ".to_string(),
            style: border,
        }];
        let arg_style = Style::default().fg(th.fg_secondary);
        doc.lines.extend(wrap_styled_spans(
            &[StyledSpan {
                text: args_display,
                style: arg_style,
            }],
            &prefix,
            &prefix,
            width,
            4,
        ));

        let bottom_w = width.saturating_sub(4).min(54);
        doc.lines.push(RenderedLine::plain(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("╰{}", "─".repeat(bottom_w)), border),
        ])));
    }

    doc.lines.push(RenderedLine::plain(Line::default()));
}

fn render_tool_result_card(
    doc: &mut RenderedChat,
    msg: &Message,
    width: usize,
    expanded: bool,
    th: &Theme,
) {
    let is_err = msg.tool_error.unwrap_or(false);
    let name = msg.tool_name.as_deref().unwrap_or("tool");
    let dur = msg
        .tool_duration_ms
        .map(|ms| format!(" {ms}ms"))
        .unwrap_or_default();
    let (icon, accent) = if is_err {
        ("✕", th.accent_red)
    } else {
        ("✓", th.accent_green)
    };
    let border = Style::default().fg(th.border_tool);

    doc.lines.push(RenderedLine::plain(Line::from(vec![
        Span::raw("  "),
        Span::styled("╭─ ", border),
        Span::styled(
            format!("{icon} {name}"),
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled(dur, Style::default().fg(th.fg_dim)),
        Span::styled(" ─", border),
    ])));

    let raw_lines: Vec<&str> = msg.content.lines().collect();
    let max_preview = if expanded { raw_lines.len() } else { 4 };
    let shown = raw_lines.len().min(max_preview);
    let prefix = vec![StyledSpan {
        text: "  │ ".to_string(),
        style: border,
    }];
    let body_style = Style::default().fg(if is_err {
        th.fg_tool_err
    } else {
        th.fg_tool_body
    });

    for line in raw_lines.iter().take(shown) {
        if line.is_empty() {
            doc.lines.push(RenderedLine::with_meta(
                Line::from(vec![Span::styled("  │ ", border)]),
                false,
                4,
            ));
        } else {
            doc.lines.extend(wrap_styled_spans(
                &[StyledSpan {
                    text: (*line).to_string(),
                    style: body_style,
                }],
                &prefix,
                &prefix,
                width,
                4,
            ));
        }
    }

    if !expanded && raw_lines.len() > shown {
        let hidden = raw_lines.len() - shown;
        doc.lines.push(RenderedLine::plain(Line::from(vec![
            Span::styled("  │ ", border),
            Span::styled(
                format!("… ({hidden} more lines · press 't' in Chat or /tools-expand)"),
                Style::default()
                    .fg(th.fg_dim)
                    .add_modifier(Modifier::ITALIC),
            ),
        ])));
    }

    let bottom_w = width.saturating_sub(4).min(54);
    doc.lines.push(RenderedLine::plain(Line::from(vec![
        Span::raw("  "),
        Span::styled(format!("╰{}", "─".repeat(bottom_w)), border),
    ])));
    doc.lines.push(RenderedLine::plain(Line::default()));
}

fn push_image_block(
    doc: &mut RenderedChat,
    src: &str,
    alt: &str,
    col_offset: usize,
    avail_width: usize,
    ctx: &RenderContext<'_>,
) {
    let th = ctx.theme;
    let label = if alt.trim().is_empty() { src } else { alt };

    if !ctx.images_enabled {
        doc.lines.push(RenderedLine::plain(Line::from(vec![
            Span::raw(" ".repeat(col_offset)),
            Span::styled(
                format!("[Image (hidden): {label}]"),
                Style::default().fg(th.accent_yellow),
            ),
        ])));
        return;
    }

    if let Some(meta) = ctx.images.get(src) {
        if meta.failed || meta.width == 0 || meta.height == 0 {
            doc.lines.push(RenderedLine::plain(Line::from(vec![
                Span::raw(" ".repeat(col_offset)),
                Span::styled(
                    format!("[Image failed to load: {label}]"),
                    Style::default().fg(th.accent_red),
                ),
            ])));
            return;
        }

        let (cols, rows) = fit_image_cells(
            meta.width,
            meta.height,
            avail_width.min(72).max(8),
            16,
            ctx.cell_px,
        );

        let start_line = doc.lines.len();
        for _ in 0..rows {
            doc.lines.push(RenderedLine::plain(Line::default()));
        }
        doc.image_slots.push(ImageSlot {
            key: src.to_string(),
            start_line,
            rows,
            cols,
            col_offset,
        });
        doc.lines.push(RenderedLine::plain(Line::from(vec![
            Span::raw(" ".repeat(col_offset)),
            Span::styled(
                format!("🖼 {} ({}×{})", label, meta.width, meta.height),
                Style::default()
                    .fg(th.fg_dim)
                    .add_modifier(Modifier::ITALIC),
            ),
        ])));
    } else {
        if !doc.requested_images.iter().any(|s| s == src) {
            doc.requested_images.push(src.to_string());
        }
        doc.lines.push(RenderedLine::plain(Line::from(vec![
            Span::raw(" ".repeat(col_offset)),
            Span::styled(
                format!("[{} Loading image: {label}…]", ctx.spinner),
                Style::default().fg(th.accent).bg(th.bg_pill),
            ),
        ])));
    }
}

pub fn fit_image_cells(
    img_w: u32,
    img_h: u32,
    max_cols: usize,
    max_rows: usize,
    cell_px: (u16, u16),
) -> (usize, usize) {
    let cw = (cell_px.0.max(4)) as f64;
    let ch = (cell_px.1.max(8)) as f64;
    let max_px_w = (max_cols as f64) * cw;
    let max_px_h = (max_rows as f64) * ch;

    let iw = img_w.max(1) as f64;
    let ih = img_h.max(1) as f64;

    let scale = (max_px_w / iw).min(max_px_h / ih).min(1.0);
    let target_w = iw * scale;
    let target_h = ih * scale;

    let cols = ((target_w / cw).ceil() as usize).clamp(2, max_cols.max(2));
    let rows = ((target_h / ch).ceil() as usize).clamp(2, max_rows.max(2));
    (cols, rows)
}

/// Render Markdown text into width-wrapped Ratatui lines + image slots.
pub fn render_markdown_with_images(
    input: &str,
    max_width: usize,
    image_col_offset: usize,
    ctx: &RenderContext<'_>,
) -> RenderedChat {
    let width = max_width.max(12);
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);

    let parser = Parser::new_ext(input, options);
    let mut renderer = MdRenderer::new(width, image_col_offset, ctx);
    for event in parser {
        renderer.handle_event(event);
    }
    renderer.finish()
}

struct MdRenderer<'a> {
    width: usize,
    image_col_offset: usize,
    ctx: &'a RenderContext<'a>,
    doc: RenderedChat,
    current_spans: Vec<StyledSpan>,
    style_stack: Vec<Style>,
    list_stack: Vec<Option<u64>>,
    pending_list_bullet: Option<String>,
    blockquote_depth: usize,
    in_code_block: bool,
    code_lang: String,
    code_buf: String,
    link_dest: Option<String>,
    in_image: bool,
    image_alt: String,
    image_url: String,
    in_table: bool,
    table_rows: Vec<Vec<String>>,
    current_row: Vec<String>,
    current_cell: String,
}

impl<'a> MdRenderer<'a> {
    fn new(width: usize, image_col_offset: usize, ctx: &'a RenderContext<'a>) -> Self {
        Self {
            width,
            image_col_offset,
            ctx,
            doc: RenderedChat::default(),
            current_spans: Vec::new(),
            style_stack: vec![Style::default().fg(ctx.theme.fg_body)],
            list_stack: Vec::new(),
            pending_list_bullet: None,
            blockquote_depth: 0,
            in_code_block: false,
            code_lang: String::new(),
            code_buf: String::new(),
            link_dest: None,
            in_image: false,
            image_alt: String::new(),
            image_url: String::new(),
            in_table: false,
            table_rows: Vec::new(),
            current_row: Vec::new(),
            current_cell: String::new(),
        }
    }

    fn current_style(&self) -> Style {
        let mut s = Style::default();
        for st in &self.style_stack {
            s = s.patch(*st);
        }
        s
    }

    fn prefix_spans(&self, first_line_bullet: Option<String>) -> (Vec<StyledSpan>, Vec<StyledSpan>, usize) {
        let th = self.ctx.theme;
        let mut base = Vec::new();
        let mut chrome = 0usize;
        for _ in 0..self.blockquote_depth {
            base.push(StyledSpan {
                text: "▎ ".to_string(),
                style: Style::default().fg(th.accent),
            });
            chrome += 2;
        }

        let list_depth = self.list_stack.len();
        if list_depth > 1 {
            let indent = "  ".repeat(list_depth - 1);
            chrome += indent.len();
            base.push(StyledSpan {
                text: indent,
                style: Style::default(),
            });
        }

        if let Some(bullet) = first_line_bullet {
            let mut first = base.clone();
            let bullet_w = display_width(&bullet);
            first.push(StyledSpan {
                text: bullet,
                style: Style::default()
                    .fg(th.accent)
                    .add_modifier(Modifier::BOLD),
            });
            let mut cont = base;
            cont.push(StyledSpan {
                text: " ".repeat(bullet_w),
                style: Style::default(),
            });
            (first, cont, chrome)
        } else if !self.list_stack.is_empty() {
            // Subsequent lines inside the same list item align under the bullet
            let mut aligned = base;
            aligned.push(StyledSpan {
                text: "  ".to_string(),
                style: Style::default(),
            });
            (aligned.clone(), aligned, chrome + 2)
        } else {
            (base.clone(), base, chrome)
        }
    }

    fn flush_line(&mut self, add_blank_after: bool) {
        if self.current_spans.is_empty() {
            if add_blank_after {
                self.push_blank_line();
            }
            return;
        }
        let bullet = self.pending_list_bullet.take();
        let spans = std::mem::take(&mut self.current_spans);
        let (first_prefix, cont_prefix, chrome) = self.prefix_spans(bullet);
        let wrapped = wrap_styled_spans(&spans, &first_prefix, &cont_prefix, self.width, chrome);
        self.doc.lines.extend(wrapped);
        if add_blank_after {
            self.push_blank_line();
        }
    }

    fn push_blank_line(&mut self) {
        if self.doc.lines.last().is_some_and(|l| !l.line.spans.is_empty()) {
            self.doc.lines.push(RenderedLine::plain(Line::default()));
        }
    }

    fn handle_event(&mut self, event: Event<'_>) {
        if self.in_code_block {
            match event {
                Event::Text(text) | Event::Code(text) => {
                    self.code_buf.push_str(&text);
                }
                Event::End(TagEnd::CodeBlock) => {
                    self.flush_code_block();
                    self.in_code_block = false;
                }
                _ => {}
            }
            return;
        }

        if self.in_image {
            match event {
                Event::Text(t) | Event::Code(t) => self.image_alt.push_str(&t),
                Event::End(TagEnd::Image) => {
                    self.in_image = false;
                    // Flush any text before image, then insert an inline Kitty image block
                    self.flush_line(false);
                    let src = std::mem::take(&mut self.image_url);
                    let alt = std::mem::take(&mut self.image_alt);
                    push_image_block(
                        &mut self.doc,
                        &src,
                        &alt,
                        self.image_col_offset,
                        self.width,
                        self.ctx,
                    );
                }
                _ => {}
            }
            return;
        }

        if self.in_table {
            match event {
                Event::Start(Tag::TableHead) | Event::Start(Tag::TableRow) => {
                    self.current_row.clear();
                }
                Event::Start(Tag::TableCell) => {
                    self.current_cell.clear();
                }
                Event::Text(t) | Event::Code(t) => {
                    self.current_cell.push_str(&t);
                }
                Event::End(TagEnd::TableCell) => {
                    self.current_row.push(std::mem::take(&mut self.current_cell));
                }
                Event::End(TagEnd::TableHead) | Event::End(TagEnd::TableRow) => {
                    if !self.current_row.is_empty() {
                        self.table_rows.push(std::mem::take(&mut self.current_row));
                    }
                }
                Event::End(TagEnd::Table) => {
                    self.flush_table();
                    self.in_table = false;
                }
                _ => {}
            }
            return;
        }

        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {}
                Tag::Heading { level, .. } => {
                    self.flush_line(false);
                    let th = self.ctx.theme;
                    let style = match level {
                        HeadingLevel::H1 => Style::default()
                            .fg(th.h1)
                            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                        HeadingLevel::H2 => Style::default()
                            .fg(th.h2)
                            .add_modifier(Modifier::BOLD),
                        HeadingLevel::H3 => Style::default()
                            .fg(th.h3)
                            .add_modifier(Modifier::BOLD),
                        _ => Style::default()
                            .fg(th.h4)
                            .add_modifier(Modifier::BOLD),
                    };
                    let hashes = match level {
                        HeadingLevel::H1 => "# ",
                        HeadingLevel::H2 => "## ",
                        HeadingLevel::H3 => "### ",
                        HeadingLevel::H4 => "#### ",
                        HeadingLevel::H5 => "##### ",
                        HeadingLevel::H6 => "###### ",
                    };
                    self.style_stack.push(style);
                    self.current_spans.push(StyledSpan {
                        text: hashes.to_string(),
                        style: style.add_modifier(Modifier::DIM),
                    });
                }
                Tag::BlockQuote(_) => {
                    self.flush_line(false);
                    self.blockquote_depth += 1;
                    self.style_stack.push(
                        Style::default()
                            .fg(self.ctx.theme.fg_quote)
                            .add_modifier(Modifier::ITALIC),
                    );
                }
                Tag::CodeBlock(kind) => {
                    self.flush_line(false);
                    self.in_code_block = true;
                    self.code_buf.clear();
                    self.code_lang = match kind {
                        CodeBlockKind::Fenced(lang) => {
                            lang.split_whitespace().next().unwrap_or("").to_string()
                        }
                        CodeBlockKind::Indented => String::new(),
                    };
                }
                Tag::List(start) => {
                    self.flush_line(false);
                    self.list_stack.push(start);
                }
                Tag::Item => {
                    self.flush_line(false);
                    self.pending_list_bullet = self.next_list_bullet();
                }
                Tag::Emphasis => {
                    self.style_stack
                        .push(Style::default().add_modifier(Modifier::ITALIC));
                }
                Tag::Strong => {
                    self.style_stack.push(
                        Style::default()
                            .fg(self.ctx.theme.fg_primary)
                            .add_modifier(Modifier::BOLD),
                    );
                }
                Tag::Strikethrough => {
                    self.style_stack
                        .push(Style::default().add_modifier(Modifier::CROSSED_OUT));
                }
                Tag::Link { dest_url, .. } => {
                    self.link_dest = Some(dest_url.to_string());
                    self.style_stack.push(
                        Style::default()
                            .fg(self.ctx.theme.link)
                            .add_modifier(Modifier::UNDERLINED),
                    );
                }
                Tag::Image { dest_url, .. } => {
                    self.in_image = true;
                    self.image_alt.clear();
                    self.image_url = dest_url.to_string();
                }
                Tag::Table(_) => {
                    self.flush_line(false);
                    self.in_table = true;
                    self.table_rows.clear();
                }
                _ => {}
            },
            Event::End(tag_end) => match tag_end {
                TagEnd::Paragraph => {
                    let add_blank = self.list_stack.is_empty();
                    self.flush_line(add_blank);
                }
                TagEnd::Heading(_) => {
                    self.flush_line(true);
                    self.style_stack.pop();
                }
                TagEnd::BlockQuote(_) => {
                    self.flush_line(false);
                    self.blockquote_depth = self.blockquote_depth.saturating_sub(1);
                    self.style_stack.pop();
                    if self.blockquote_depth == 0 {
                        self.push_blank_line();
                    }
                }
                TagEnd::List(_) => {
                    self.flush_line(false);
                    self.list_stack.pop();
                    if self.list_stack.is_empty() {
                        self.push_blank_line();
                    }
                }
                TagEnd::Item => {
                    self.flush_line(false);
                    self.pending_list_bullet = None;
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                    self.style_stack.pop();
                }
                TagEnd::Link => {
                    self.style_stack.pop();
                    if let Some(dest) = self.link_dest.take()
                        && !dest.is_empty()
                    {
                        self.current_spans.push(StyledSpan {
                            text: format!(" ({dest})"),
                            style: Style::default().fg(self.ctx.theme.fg_dim),
                        });
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                let style = self.current_style();
                self.current_spans.push(StyledSpan {
                    text: text.to_string(),
                    style,
                });
            }
            Event::Code(code) => {
                let th = self.ctx.theme;
                self.current_spans.push(StyledSpan {
                    text: format!("`{code}`"),
                    style: Style::default().fg(th.fg_inline_code).bg(th.bg_inline_code),
                });
            }
            // In chat UIs (like ChatGPT / GFM breaks:true), single '\n' MUST break the line!
            Event::SoftBreak | Event::HardBreak => {
                self.flush_line(false);
            }
            Event::Rule => {
                self.flush_line(false);
                let rule_w = self.width.min(60);
                self.doc.lines.push(RenderedLine::plain(Line::from(vec![
                    Span::styled("─".repeat(rule_w), Style::default().fg(self.ctx.theme.fg_dim)),
                ])));
                self.push_blank_line();
            }
            Event::TaskListMarker(checked) => {
                let marker = if checked { "[✓] " } else { "[ ] " };
                let color = if checked {
                    self.ctx.theme.accent_green
                } else {
                    self.ctx.theme.accent_yellow
                };
                self.current_spans.push(StyledSpan {
                    text: marker.to_string(),
                    style: Style::default().fg(color).add_modifier(Modifier::BOLD),
                });
            }
            _ => {}
        }
    }

    fn next_list_bullet(&mut self) -> Option<String> {
        if let Some(last) = self.list_stack.last_mut() {
            match last {
                Some(n) => {
                    let b = format!("{n}. ");
                    *n += 1;
                    Some(b)
                }
                None => Some("• ".to_string()),
            }
        } else {
            None
        }
    }

    fn flush_code_block(&mut self) {
        let th = self.ctx.theme;
        let bg = th.bg_code;
        let border_style = Style::default().fg(th.border_code);
        let label = if self.code_lang.is_empty() {
            "code"
        } else {
            self.code_lang.as_str()
        };

        let bar_fill = self.width.saturating_sub(label.len() + 6).min(56);
        self.doc.lines.push(RenderedLine::plain(Line::from(vec![
            Span::styled("╭─ ", border_style),
            Span::styled(
                label.to_string(),
                Style::default()
                    .fg(th.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" {}", "─".repeat(bar_fill)), border_style),
        ])));

        let code_style = Style::default().fg(th.fg_code).bg(bg);
        let prefix = vec![StyledSpan {
            text: "│ ".to_string(),
            style: border_style,
        }];

        let code = self.code_buf.trim_end_matches('\n');
        if code.is_empty() {
            self.doc.lines.push(RenderedLine::with_meta(
                Line::from(vec![Span::styled("│ ", border_style)]),
                false,
                2,
            ));
        } else {
            for raw_line in code.split('\n') {
                let expanded = raw_line.trim_end_matches('\r').replace('\t', "    ");
                if expanded.is_empty() {
                    self.doc.lines.push(RenderedLine::with_meta(
                        Line::from(vec![Span::styled("│ ", border_style)]),
                        false,
                        2,
                    ));
                } else {
                    let wrapped = wrap_styled_spans(
                        &[StyledSpan {
                            text: expanded,
                            style: code_style,
                        }],
                        &prefix,
                        &prefix,
                        self.width,
                        2,
                    );
                    self.doc.lines.extend(wrapped);
                }
            }
        }

        let bottom_fill = self.width.saturating_sub(2).min(60);
        self.doc.lines.push(RenderedLine::plain(Line::from(vec![
            Span::styled(format!("╰{}", "─".repeat(bottom_fill)), border_style),
        ])));
        self.push_blank_line();
        self.code_buf.clear();
        self.code_lang.clear();
    }

    fn flush_table(&mut self) {
        if self.table_rows.is_empty() {
            return;
        }
        let col_count = self.table_rows.iter().map(Vec::len).max().unwrap_or(0);
        if col_count == 0 {
            return;
        }
        let mut col_widths = vec![1usize; col_count];
        for row in &self.table_rows {
            for (i, cell) in row.iter().enumerate() {
                col_widths[i] = col_widths[i].max(display_width(cell.trim()));
            }
        }

        let max_cell_w = ((self.width.saturating_sub(col_count * 3 + 1)) / col_count).max(6);
        for w in &mut col_widths {
            *w = (*w).min(max_cell_w);
        }

        let th = self.ctx.theme;
        let border_style = Style::default().fg(th.border_normal);
        for (row_idx, row) in self.table_rows.iter().enumerate() {
            let mut spans = vec![Span::styled("│ ", border_style)];
            for (col_idx, &col_w) in col_widths.iter().enumerate() {
                let text = row.get(col_idx).map(|s| s.trim()).unwrap_or("");
                let padded = pad_or_truncate(text, col_w);
                let style = if row_idx == 0 {
                    Style::default()
                        .fg(th.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(th.fg_body)
                };
                spans.push(Span::styled(padded, style));
                spans.push(Span::styled(" │ ", border_style));
            }
            self.doc.lines.push(RenderedLine::plain(Line::from(spans)));

            if row_idx == 0 {
                let mut sep = String::from("├─");
                for (i, &w) in col_widths.iter().enumerate() {
                    sep.push_str(&"─".repeat(w));
                    if i + 1 < col_widths.len() {
                        sep.push_str("─┼─");
                    } else {
                        sep.push_str("─┤");
                    }
                }
                self.doc
                    .lines
                    .push(RenderedLine::plain(Line::from(vec![Span::styled(
                        sep,
                        border_style,
                    )])));
            }
        }
        self.push_blank_line();
        self.table_rows.clear();
    }

    fn finish(mut self) -> RenderedChat {
        if self.in_code_block {
            self.flush_code_block();
        }
        self.flush_line(false);

        while self
            .doc
            .lines
            .last()
            .is_some_and(|l| l.line.spans.is_empty())
        {
            self.doc.lines.pop();
        }
        self.doc
    }
}

pub fn display_width(s: &str) -> usize {
    s.chars().map(|c| c.width().unwrap_or(0)).sum()
}

fn pad_or_truncate(s: &str, target_w: usize) -> String {
    let mut out = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw > target_w {
            if target_w >= 1 && w < target_w {
                out.push('…');
                w += 1;
            }
            break;
        }
        out.push(ch);
        w += cw;
    }
    if w < target_w {
        out.push_str(&" ".repeat(target_w - w));
    }
    out
}

/// Tokenize styled spans so English words wrap cleanly on word boundaries while CJK & long tokens wrap by char width.
fn wrap_styled_spans(
    spans: &[StyledSpan],
    first_prefix: &[StyledSpan],
    cont_prefix: &[StyledSpan],
    max_width: usize,
    chrome_cols: usize,
) -> Vec<RenderedLine> {
    let max_width = max_width.max(8);
    let mut result: Vec<RenderedLine> = Vec::new();
    let mut current_line: Vec<Span<'static>> = Vec::new();
    let mut current_w = 0usize;
    let mut line_is_soft_wrap = false;

    let push_prefix = |line: &mut Vec<Span<'static>>, width: &mut usize, prefix: &[StyledSpan]| {
        for p in prefix {
            line.push(Span::styled(p.text.clone(), p.style));
            *width += display_width(&p.text);
        }
    };

    push_prefix(&mut current_line, &mut current_w, first_prefix);
    let prefix_w = current_w;

    for sp in spans {
        for token in split_wrap_tokens(&sp.text) {
            if token == "\n" {
                result.push(RenderedLine::with_meta(
                    Line::from(std::mem::take(&mut current_line)),
                    line_is_soft_wrap,
                    chrome_cols,
                ));
                current_w = 0;
                line_is_soft_wrap = false;
                push_prefix(&mut current_line, &mut current_w, cont_prefix);
                continue;
            }

            let tok_w = display_width(&token);

            // If token fits on current line, append directly
            if current_w + tok_w <= max_width {
                current_line.push(Span::styled(token, sp.style));
                current_w += tok_w;
                continue;
            }

            // If token fits cleanly on a fresh line, soft-wrap before it
            let cont_prefix_w: usize = cont_prefix.iter().map(|p| display_width(&p.text)).sum();
            let avail_fresh = max_width.saturating_sub(cont_prefix_w).max(4);
            if tok_w <= avail_fresh && current_w > prefix_w {
                result.push(RenderedLine::with_meta(
                    Line::from(std::mem::take(&mut current_line)),
                    line_is_soft_wrap,
                    chrome_cols,
                ));
                current_w = 0;
                line_is_soft_wrap = true;
                push_prefix(&mut current_line, &mut current_w, cont_prefix);

                // Avoid leading spaces after soft wrap
                if token.chars().all(|c| c == ' ') {
                    continue;
                }
                current_line.push(Span::styled(token, sp.style));
                current_w += tok_w;
                continue;
            }

            // Otherwise (CJK or very long token/URL), wrap character by character
            let mut buf = String::new();
            for ch in token.chars() {
                let cw = ch.width().unwrap_or(0);
                if current_w + cw > max_width && current_w > cont_prefix_w {
                    if !buf.is_empty() {
                        current_line.push(Span::styled(std::mem::take(&mut buf), sp.style));
                    }
                    result.push(RenderedLine::with_meta(
                        Line::from(std::mem::take(&mut current_line)),
                        line_is_soft_wrap,
                        chrome_cols,
                    ));
                    current_w = 0;
                    line_is_soft_wrap = true;
                    push_prefix(&mut current_line, &mut current_w, cont_prefix);
                    if ch == ' ' {
                        continue;
                    }
                }
                buf.push(ch);
                current_w += cw;
            }
            if !buf.is_empty() {
                current_line.push(Span::styled(buf, sp.style));
            }
        }
    }

    result.push(RenderedLine::with_meta(
        Line::from(current_line),
        line_is_soft_wrap,
        chrome_cols,
    ));
    result
}

/// Splits text into wrap-friendly chunks: newlines, whitespace runs, ASCII words, and individual wide/CJK chars.
fn split_wrap_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut mode = 0u8; // 0=none, 1=word, 2=space

    for ch in text.chars() {
        if ch == '\n' {
            if !buf.is_empty() {
                out.push(std::mem::take(&mut buf));
                mode = 0;
            }
            out.push("\n".to_string());
            continue;
        }
        if ch == ' ' {
            if mode != 2 && !buf.is_empty() {
                out.push(std::mem::take(&mut buf));
            }
            buf.push(ch);
            mode = 2;
        } else if ch.is_ascii() && !ch.is_whitespace() {
            if mode != 1 && !buf.is_empty() {
                out.push(std::mem::take(&mut buf));
            }
            buf.push(ch);
            mode = 1;
        } else {
            // Wide / CJK / Unicode punctuation: emit individually so CJK wraps smoothly anywhere
            if !buf.is_empty() {
                out.push(std::mem::take(&mut buf));
                mode = 0;
            }
            out.push(ch.to_string());
        }
    }

    if !buf.is_empty() {
        out.push(buf);
    }
    out
}

/// Apply selection background highlighting to a single rendered Line over display columns `[start_col..end_col)`.
pub fn highlight_line_range(
    line: &Line<'static>,
    start_col: usize,
    end_col: usize,
    theme: &Theme,
) -> Line<'static> {
    if start_col >= end_col {
        return line.clone();
    }
    let mut out_spans: Vec<Span<'static>> = Vec::new();
    let mut col = 0usize;

    for sp in &line.spans {
        let mut before = String::new();
        let mut selected = String::new();
        let mut after = String::new();

        for ch in sp.content.chars() {
            let cw = ch.width().unwrap_or(0);
            let ch_end = col + cw.max(1);
            if ch_end <= start_col {
                before.push(ch);
            } else if col >= end_col {
                after.push(ch);
            } else {
                selected.push(ch);
            }
            col += cw;
        }

        if !before.is_empty() {
            out_spans.push(Span::styled(before, sp.style));
        }
        if !selected.is_empty() {
            out_spans.push(Span::styled(
                selected,
                sp.style.bg(theme.bg_selection).fg(theme.fg_selection),
            ));
        }
        if !after.is_empty() {
            out_spans.push(Span::styled(after, sp.style));
        }
    }

    Line::from(out_spans)
}

/// Extract display-column slice `[start_col..end_col)` from a RenderedLine.
pub fn extract_line_slice(rl: &RenderedLine, start_col: usize, end_col: usize) -> String {
    if start_col >= end_col {
        return String::new();
    }
    let mut out = String::new();
    let mut col = 0usize;
    for sp in &rl.line.spans {
        for ch in sp.content.chars() {
            let cw = ch.width().unwrap_or(0);
            let ch_end = col + cw.max(1);
            if ch_end > start_col && col < end_col {
                out.push(ch);
            }
            col += cw;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ctx<'a>(images: &'a HashMap<String, ImageRenderMeta>, theme: &'a Theme) -> RenderContext<'a> {
        RenderContext {
            max_width: 32,
            cell_px: (10, 20),
            spinner: '⠋',
            images,
            images_enabled: true,
            tools_expanded: false,
            theme,
        }
    }

    #[test]
    fn soft_breaks_preserve_newlines() {
        let images = HashMap::new();
        let theme = Theme::dark();
        let ctx = test_ctx(&images, &theme);
        let doc = render_markdown_with_images("第一行\n第二行\n第三行", 40, 0, &ctx);
        assert_eq!(doc.lines.len(), 3);
        assert_eq!(doc.lines[0].raw_text(), "第一行");
        assert_eq!(doc.lines[1].raw_text(), "第二行");
        assert_eq!(doc.lines[2].raw_text(), "第三行");
    }

    #[test]
    fn wraps_cjk_and_markdown_cleanly() {
        let images = HashMap::new();
        let theme = Theme::light();
        let ctx = test_ctx(&images, &theme);
        let md = "# 标题测试\n\n这是一段包含 **加粗**、`inline_code` 和中英文混排的测试内容。\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```";
        let doc = render_markdown_with_images(md, 32, 0, &ctx);
        assert!(doc.lines.len() >= 6);
    }

    #[test]
    fn handles_unclosed_streaming_code_block() {
        let images = HashMap::new();
        let theme = Theme::dark();
        let ctx = test_ctx(&images, &theme);
        let md = "Here is code:\n```python\ndef hello():\n    print(1)";
        let doc = render_markdown_with_images(md, 40, 0, &ctx);
        assert!(doc.lines.len() >= 4);
    }

    #[test]
    fn preserves_word_boundaries_for_english() {
        let images = HashMap::new();
        let theme = Theme::light();
        let ctx = test_ctx(&images, &theme);
        let doc = render_markdown_with_images("hello world wonderful", 12, 0, &ctx);
        assert_eq!(doc.lines[0].raw_text().trim(), "hello world");
        assert_eq!(doc.lines[1].raw_text().trim(), "wonderful");
        assert!(doc.lines[1].soft_wrapped);
    }
}

use crate::app::{
    App, Focus, Modal, ModelPickerState, SettingsForm, TextInput, ToolApprovalState,
};
use crate::kitty::DesiredPlacement;
use crate::markdown::{
    RenderContext, display_width, highlight_line_range, render_topic_messages,
};
use crate::theme::{Theme, ThemeKind};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Padding, Paragraph, Scrollbar,
    ScrollbarOrientation, ScrollbarState, Wrap,
};
use unicode_width::UnicodeWidthChar;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let th = app.theme;
    let root = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(th.bg_panel)), root);

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(1)])
        .split(root);

    let main_area = outer[0];
    let footer_area = outer[1];

    // Clear Kitty placements list before frame layout; populated only when no modal is open
    app.desired_kitty_placements.clear();

    if app.sidebar_visible && main_area.width >= 60 {
        let sidebar_w = (main_area.width / 4).clamp(24, 34);
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(sidebar_w), Constraint::Min(30)])
            .split(main_area);

        app.areas.sidebar = cols[0];
        draw_sidebar(frame, app, cols[0]);
        draw_right_pane(frame, app, cols[1]);
    } else {
        app.areas.sidebar = Rect::default();
        app.areas.new_chat_btn = Rect::default();
        app.areas.sidebar_list = Rect::default();
        draw_right_pane(frame, app, main_area);
    }

    draw_footer(frame, app, footer_area);

    // Reset modal hit-areas before drawing any active modal
    app.areas.modal_box = Rect::default();
    app.areas.settings_fields = [Rect::default(); SettingsForm::FIELD_COUNT];
    app.areas.settings_fetch_models_btn = Rect::default();
    app.areas.settings_save_btn = Rect::default();
    app.areas.settings_reveal_btn = Rect::default();
    app.areas.settings_cancel_btn = Rect::default();
    app.areas.picker_list = Rect::default();
    app.areas.picker_refresh_btn = Rect::default();
    app.areas.picker_close_btn = Rect::default();
    app.areas.approval_allow_btn = Rect::default();
    app.areas.approval_deny_btn = Rect::default();
    app.areas.delete_confirm_btn = Rect::default();
    app.areas.delete_cancel_btn = Rect::default();

    // Render modal overlay on top if active
    let modal = app.modal.clone();
    match &modal {
        Modal::None => {}
        Modal::Settings(form) => draw_settings_modal(frame, app, form),
        Modal::ModelPicker(picker) => draw_model_picker_modal(frame, app, picker),
        Modal::ToolApproval(approval) => draw_tool_approval_modal(frame, app, approval),
        Modal::Rename { input, .. } => draw_rename_modal(frame, app, input),
        Modal::ConfirmDelete { title, .. } => draw_delete_modal(frame, app, title),
        Modal::Help => draw_help_modal(frame, app),
    }
}

fn draw_sidebar(frame: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    let focused = app.focus == Focus::Sidebar;
    let border_color = if focused {
        th.border_focused
    } else {
        th.border_normal
    };

    let block = Block::default()
        .title(Line::from(vec![
            Span::styled(
                " ✦ tChat ",
                Style::default()
                    .fg(th.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("({}) ", app.topics.len()),
                Style::default().fg(th.fg_muted),
            ),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .style(Style::default().bg(th.bg_sidebar));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(inner);

    // "+ New Chat" clickable button
    app.areas.new_chat_btn = chunks[0];
    let new_chat = Paragraph::new(Line::from(vec![
        Span::styled(
            " + New Chat ",
            Style::default()
                .fg(th.accent_green)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("Ctrl+N", Style::default().fg(th.fg_muted)),
    ]))
    .block(
        Block::default()
            .borders(Borders::BOTTOM)
            .border_style(Style::default().fg(th.border_normal)),
    );
    frame.render_widget(new_chat, chunks[0]);

    // Topic list
    app.areas.sidebar_list = chunks[1];
    let item_width = chunks[1].width.saturating_sub(3) as usize;
    let items: Vec<ListItem> = app
        .topics
        .iter()
        .enumerate()
        .map(|(idx, topic)| {
            let is_selected = idx == app.selected_topic;
            let marker = if is_selected { "▌ " } else { "  " };
            let title_text = truncate_to_width(&topic.title, item_width.max(6));
            let date_str = topic
                .updated_at
                .with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string();
            let msg_count = topic.messages.len();

            let title_style = if is_selected {
                Style::default()
                    .fg(th.fg_primary)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(th.fg_secondary)
            };

            let marker_style = if is_selected {
                Style::default().fg(th.accent)
            } else {
                Style::default().fg(th.fg_muted)
            };

            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(marker, marker_style),
                    Span::styled(title_text, title_style),
                ]),
                Line::from(vec![Span::styled(
                    format!("  {date_str} · {msg_count} msgs"),
                    Style::default().fg(th.fg_muted),
                )]),
            ])
        })
        .collect();

    let mut list_state = ListState::default();
    if !app.topics.is_empty() {
        list_state.select(Some(app.selected_topic));
    }

    let list = List::new(items)
        .highlight_style(Style::default().bg(th.bg_selected))
        .style(Style::default().bg(th.bg_sidebar));
    frame.render_stateful_widget(list, chunks[1], &mut list_state);

    let hint = if focused {
        "j/k:Move r:Rename d:Del"
    } else {
        "Tab:Focus Sidebar"
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(" {hint}"),
            Style::default().fg(th.fg_muted),
        )),
        chunks[2],
    );
}

fn draw_right_pane(frame: &mut Frame, app: &mut App, area: Rect) {
    // Generous multi-line composer: minimum 3 inner lines (5 rows), auto-growing up to 8 inner lines (10 rows)
    let est_inner_w = area.width.saturating_sub(4).max(12) as usize;
    let (wrapped_input, _, _) =
        layout_input_lines(&app.composer.text, app.composer.cursor, est_inner_w);
    let max_inner_lines = ((area.height as usize).saturating_sub(8)).clamp(3, 8);
    let input_lines = wrapped_input.len().clamp(3, max_inner_lines) as u16;
    let input_height = input_lines + 2;
    let att_height = if app.pending_attachments.is_empty() {
        0
    } else {
        1
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(4),
            Constraint::Length(att_height),
            Constraint::Length(input_height),
        ])
        .split(area);

    draw_header(frame, app, rows[0]);
    app.areas.chat = rows[1];
    draw_chat_history(frame, app, rows[1]);
    if att_height > 0 {
        draw_attachments_bar(frame, app, rows[2]);
    } else {
        app.areas.clear_attachments_btn = Rect::default();
    }
    app.areas.input = rows[3];
    draw_input_box(frame, app, rows[3]);
}

fn draw_header(frame: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    let topic_title = app
        .current_topic()
        .map(|t| t.title.as_str())
        .unwrap_or("New Chat");

    let host = extract_host(&app.config.base_url);
    let model_trimmed = app.config.model.trim();

    let model_span = if app.fetching_models && model_trimmed.is_empty() {
        Span::styled(
            format!(" {} Fetching… ", app.spinner_char()),
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent)
                .add_modifier(Modifier::BOLD),
        )
    } else if model_trimmed.is_empty() {
        Span::styled(
            " ▾ Select Model ",
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_yellow)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            format!(" ▾ {} ", truncate_to_width(model_trimmed, 22)),
            Style::default()
                .fg(th.accent_soft)
                .bg(th.bg_pill)
                .add_modifier(Modifier::BOLD),
        )
    };

    let status_span = if let Some(running) = app.running_tools_summary() {
        Some(Span::styled(
            format!(
                " {} {} (stop) ",
                app.spinner_char(),
                truncate_to_width(&running, 16)
            ),
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_magenta)
                .add_modifier(Modifier::BOLD),
        ))
    } else if app.is_streaming() {
        Some(Span::styled(
            format!(" {} Stop ", app.spinner_char()),
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent)
                .add_modifier(Modifier::BOLD),
        ))
    } else if app.config.api_key.trim().is_empty() && host.contains("api.openai.com") {
        Some(Span::styled(
            " ⚠ API Key ",
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_yellow)
                .add_modifier(Modifier::BOLD),
        ))
    } else {
        None
    };

    let update_span = if app.updating {
        Some(Span::styled(
            format!(" {} Updating… ", app.spinner_char()),
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_green)
                .add_modifier(Modifier::BOLD),
        ))
    } else {
        app.available_update.as_ref().map(|rel| {
            Span::styled(
                format!(" ⬆ {} ", rel.tag_name),
                Style::default()
                    .fg(th.fg_on_accent)
                    .bg(th.accent_green)
                    .add_modifier(Modifier::BOLD),
            )
        })
    };

    let tools_btn_text = if app.config.tools_enabled {
        " 🛠 Tools "
    } else {
        " 🛠 Off "
    };
    let copy_btn_text = if app.selection.as_ref().is_some_and(|s| s.is_non_empty()) {
        " ⧉ Copy Sel "
    } else {
        " ⧉ Copy "
    };
    let theme_btn_text = match th.kind {
        ThemeKind::Dark => " ☾ ",
        ThemeKind::Light => " ☀ ",
    };
    let config_btn_text = " ⚙ Config ";
    let help_btn_text = " ? ";

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(th.border_normal))
        .style(Style::default().bg(th.bg_panel));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let status_w = status_span
        .as_ref()
        .map(|s| display_width(&s.content) as u16)
        .unwrap_or(0);
    let status_gap = if status_w > 0 { 1 } else { 0 };
    let update_w = update_span
        .as_ref()
        .map(|s| display_width(&s.content) as u16)
        .unwrap_or(0);
    let update_gap = if update_w > 0 { 1 } else { 0 };
    let tools_w = display_width(tools_btn_text) as u16;
    let model_w = display_width(&model_span.content) as u16;
    let copy_w = display_width(copy_btn_text) as u16;
    let theme_w = display_width(theme_btn_text) as u16;
    let config_w = display_width(config_btn_text) as u16;
    let help_w = display_width(help_btn_text) as u16;

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(6),
            Constraint::Length(status_w),
            Constraint::Length(status_gap),
            Constraint::Length(update_w),
            Constraint::Length(update_gap),
            Constraint::Length(tools_w),
            Constraint::Length(1),
            Constraint::Length(model_w),
            Constraint::Length(1),
            Constraint::Length(copy_w),
            Constraint::Length(1),
            Constraint::Length(theme_w),
            Constraint::Length(1),
            Constraint::Length(config_w),
            Constraint::Length(1),
            Constraint::Length(help_w),
            Constraint::Length(1),
        ])
        .split(inner);

    let left = Paragraph::new(Line::from(vec![
        Span::raw(" "),
        Span::styled(
            truncate_to_width(topic_title, cols[0].width.saturating_sub(2) as usize),
            Style::default()
                .fg(th.fg_primary)
                .add_modifier(Modifier::BOLD),
        ),
    ]));
    frame.render_widget(left, cols[0]);

    if let Some(span) = status_span {
        app.areas.header_status_btn = cols[1];
        frame.render_widget(Paragraph::new(Line::from(vec![span])), cols[1]);
    } else {
        app.areas.header_status_btn = Rect::default();
    }

    if let Some(span) = update_span {
        app.areas.header_update_btn = cols[3];
        frame.render_widget(Paragraph::new(Line::from(vec![span])), cols[3]);
    } else {
        app.areas.header_update_btn = Rect::default();
    }

    app.areas.header_tools_btn = cols[5];
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            tools_btn_text,
            if app.config.tools_enabled {
                Style::default()
                    .fg(th.accent_green)
                    .bg(th.bg_tools_on)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(th.fg_muted).bg(th.bg_tools_off)
            },
        )])),
        cols[5],
    );

    app.areas.header_model_btn = cols[7];
    frame.render_widget(Paragraph::new(Line::from(vec![model_span])), cols[7]);

    app.areas.header_copy_btn = cols[9];
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            copy_btn_text,
            Style::default().fg(th.fg_secondary).bg(th.bg_btn_subtle),
        )])),
        cols[9],
    );

    app.areas.header_theme_btn = cols[11];
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            theme_btn_text,
            Style::default()
                .fg(th.accent_yellow)
                .bg(th.bg_btn_subtle)
                .add_modifier(Modifier::BOLD),
        )])),
        cols[11],
    );

    app.areas.header_config_btn = cols[13];
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            config_btn_text,
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent)
                .add_modifier(Modifier::BOLD),
        )])),
        cols[13],
    );

    app.areas.header_help_btn = cols[15];
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled(
            help_btn_text,
            Style::default()
                .fg(th.fg_primary)
                .bg(th.bg_btn_subtle)
                .add_modifier(Modifier::BOLD),
        )])),
        cols[15],
    );
}

fn draw_attachments_bar(frame: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    let clear_label = " ✕ Clear ";
    let clear_w = display_width(clear_label) as u16;
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(10), Constraint::Length(clear_w + 1)])
        .split(area);

    let mut spans = vec![Span::styled(
        " 📎 ",
        Style::default()
            .fg(th.accent)
            .add_modifier(Modifier::BOLD),
    )];
    for (i, att) in app.pending_attachments.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            format!(" {} ({}×{}) ", att.name, att.width, att.height),
            Style::default().fg(th.fg_primary).bg(th.bg_att_chip),
        ));
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(th.bg_panel)),
        cols[0],
    );

    let clear_rect = Rect::new(cols[1].x, cols[1].y, clear_w, 1);
    app.areas.clear_attachments_btn = clear_rect;
    frame.render_widget(
        Paragraph::new(Span::styled(
            clear_label,
            Style::default().fg(th.accent_red).bg(th.bg_btn_danger_soft),
        )),
        clear_rect,
    );
}

fn draw_chat_history(frame: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    let focused = app.focus == Focus::Chat;
    let border_color = if focused {
        th.border_focused
    } else {
        th.border_normal
    };

    let title_right =
        if !app.auto_follow && app.last_chat_total_lines > app.last_chat_viewport_height {
            " [Scrolled · G/End to bottom] "
        } else {
            ""
        };

    let block = Block::default()
        .title(Line::from(vec![
            Span::styled(" Conversation ", Style::default().fg(th.fg_muted)),
            Span::styled("(drag to select & copy) ", Style::default().fg(th.fg_dim)),
            Span::styled(title_right, Style::default().fg(th.accent_yellow)),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .padding(Padding::horizontal(1))
        .style(Style::default().bg(th.bg_panel));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 4 || inner.height < 2 {
        app.areas.chat_text = Rect::default();
        return;
    }

    let text_area = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width.saturating_sub(1),
        height: inner.height,
    };
    app.areas.chat_text = text_area;

    let Some(topic) = app.current_topic() else {
        return;
    };

    if topic.messages.is_empty() {
        app.last_chat_total_lines = 0;
        app.last_chat_viewport_height = inner.height as usize;
        app.last_rendered_chat = Default::default();
        app.chat_scroll = 0;
        draw_welcome(frame, app, inner);
        return;
    }

    let content_width = inner.width.saturating_sub(2) as usize;
    let spinner = app.spinner_char();
    let topic_id = topic.id;
    let streaming_id = app.streaming_message_id_for(topic_id);

    let ctx = RenderContext {
        max_width: content_width,
        cell_px: app.cell_px,
        spinner,
        images: &app.image_meta,
        images_enabled: app.images_enabled,
        tools_expanded: app.tools_expanded,
        theme: &th,
    };
    let doc = render_topic_messages(&topic.messages, streaming_id, &ctx);

    if !doc.requested_images.is_empty() {
        app.request_images(doc.requested_images.clone());
    }

    let total_lines = doc.lines.len();
    let viewport_h = inner.height as usize;
    app.last_chat_total_lines = total_lines;
    app.last_chat_viewport_height = viewport_h;

    let max_scroll = total_lines.saturating_sub(viewport_h);
    if app.auto_follow {
        app.chat_scroll = max_scroll;
    } else {
        app.chat_scroll = app.chat_scroll.min(max_scroll);
    }

    let scroll = app.chat_scroll;
    let visible_end = (scroll + viewport_h).min(total_lines);
    let sel_bounds = app
        .selection
        .filter(|s| s.is_non_empty())
        .map(|s| s.normalized());

    let visible_lines: Vec<Line<'static>> = (scroll..visible_end)
        .map(|doc_idx| {
            let rl = &doc.lines[doc_idx];
            if let Some(((s_line, s_col), (e_line, e_col))) = sel_bounds
                && doc_idx >= s_line
                && doc_idx <= e_line
            {
                let line_w = display_width(&rl.raw_text()).max(1);
                let (c0, c1) = if s_line == e_line {
                    (s_col, e_col)
                } else if doc_idx == s_line {
                    (s_col, line_w)
                } else if doc_idx == e_line {
                    (0, e_col)
                } else {
                    (0, line_w)
                };
                highlight_line_range(&rl.line, c0, c1, &th)
            } else {
                rl.line.clone()
            }
        })
        .collect();

    frame.render_widget(Paragraph::new(visible_lines), text_area);

    // Compute Kitty Graphics placements for visible inline images (hidden while any modal is open)
    if matches!(app.modal, Modal::None) && app.images_enabled {
        for (slot_idx, slot) in doc.image_slots.iter().enumerate() {
            let slot_end = slot.start_line + slot.rows;
            if slot_end <= scroll || slot.start_line >= visible_end {
                continue;
            }
            let Some(meta) = app.image_meta.get(&slot.key) else {
                continue;
            };
            if meta.failed || meta.width == 0 || meta.height == 0 || slot.rows == 0 {
                continue;
            }

            let vis_start = slot.start_line.max(scroll);
            let vis_end = slot_end.min(visible_end);
            let vis_rows = vis_end.saturating_sub(vis_start);
            if vis_rows == 0 {
                continue;
            }

            let top_clip_rows = vis_start - slot.start_line;
            let src_y =
                ((top_clip_rows as u64) * (meta.height as u64) / (slot.rows as u64)) as u32;
            let src_h = (((vis_rows as u64) * (meta.height as u64) / (slot.rows as u64)) as u32)
                .max(1)
                .min(meta.height.saturating_sub(src_y));

            let screen_x = text_area.x.saturating_add(slot.col_offset as u16);
            let screen_y = text_area.y.saturating_add((vis_start - scroll) as u16);
            let max_cols = text_area
                .width
                .saturating_sub(slot.col_offset as u16)
                .max(1);
            let cols = (slot.cols as u16).min(max_cols);

            app.desired_kitty_placements.push(DesiredPlacement {
                key: slot.key.clone(),
                placement_id: (slot_idx as u32) + 1,
                screen_x,
                screen_y,
                cols,
                rows: vis_rows as u16,
                src_y,
                src_h,
            });
        }
    }

    app.last_rendered_chat = doc;

    // Scrollbar
    if total_lines > viewport_h {
        let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
            .position(app.chat_scroll)
            .viewport_content_length(viewport_h);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .thumb_symbol("█")
            .track_style(Style::default().fg(th.scroll_track))
            .thumb_style(Style::default().fg(th.scroll_thumb));
        frame.render_stateful_widget(scrollbar, inner, &mut sb_state);
    }
}

fn draw_welcome(frame: &mut Frame, app: &App, area: Rect) {
    let th = app.theme;
    let theme_desc = format!(
        "{} ({})",
        app.config.theme,
        match th.kind {
            ThemeKind::Dark => "Dark",
            ThemeKind::Light => "Light",
        }
    );

    let lines = vec![
        Line::default(),
        Line::from(vec![Span::styled(
            "✦ Welcome to tChat",
            Style::default()
                .fg(th.accent)
                .add_modifier(Modifier::BOLD),
        )]),
        Line::default(),
        Line::from(vec![Span::styled(
            "OpenAI-compatible terminal chat with Markdown, Kitty Graphics & Tool Calling",
            Style::default().fg(th.fg_secondary),
        )]),
        Line::default(),
        Line::from(vec![
            Span::styled("Endpoint : ", Style::default().fg(th.fg_muted)),
            Span::styled(app.config.base_url.clone(), Style::default().fg(th.fg_primary)),
        ]),
        Line::from(vec![
            Span::styled("Model    : ", Style::default().fg(th.fg_muted)),
            Span::styled(
                if app.config.model.trim().is_empty() {
                    "(click [▾ Select Model] to fetch)".to_string()
                } else {
                    app.config.model.clone()
                },
                Style::default().fg(if app.config.model.trim().is_empty() {
                    th.accent_yellow
                } else {
                    th.accent_green
                }),
            ),
        ]),
        Line::from(vec![
            Span::styled("API Key  : ", Style::default().fg(th.fg_muted)),
            Span::styled(
                app.config.masked_api_key(),
                Style::default().fg(if app.config.api_key.trim().is_empty() {
                    th.accent_yellow
                } else {
                    th.accent
                }),
            ),
        ]),
        Line::from(vec![
            Span::styled("Theme    : ", Style::default().fg(th.fg_muted)),
            Span::styled(theme_desc, Style::default().fg(th.fg_secondary)),
        ]),
        Line::default(),
        Line::from(vec![
            Span::styled("Type below & press ", Style::default().fg(th.fg_muted)),
            Span::styled(
                "Enter",
                Style::default()
                    .fg(th.fg_primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" · ", Style::default().fg(th.fg_muted)),
            Span::styled(
                "Shift+Enter",
                Style::default()
                    .fg(th.fg_primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" newline · Click ", Style::default().fg(th.fg_muted)),
            Span::styled(
                "[⚙ Config]",
                Style::default()
                    .fg(th.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" or ", Style::default().fg(th.fg_muted)),
            Span::styled("[☾/☀]", Style::default().fg(th.accent_yellow)),
        ]),
    ];

    let p = Paragraph::new(lines)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: false });
    frame.render_widget(p, area);
}

fn draw_input_box(frame: &mut Frame, app: &App, area: Rect) {
    let th = app.theme;
    let focused = app.focus == Focus::Input && matches!(app.modal, Modal::None);
    let border_color = if focused {
        th.border_focused
    } else {
        th.border_normal
    };

    let title = if app.is_streaming() {
        " Message (streaming… Esc to stop) "
    } else {
        " Message (Enter: Send · Shift+Enter / Ctrl+J: Newline · Drag image or /paste) "
    };

    let block = Block::default()
        .title(Line::from(vec![Span::styled(
            title,
            Style::default().fg(if focused { th.accent } else { th.fg_muted }),
        )]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .padding(Padding::horizontal(1))
        .style(Style::default().bg(th.bg_panel));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    if app.composer.is_empty() {
        let placeholder = Paragraph::new(Span::styled(
            "Ask anything…",
            Style::default()
                .fg(th.fg_muted)
                .add_modifier(Modifier::ITALIC),
        ));
        frame.render_widget(placeholder, inner);
        if focused {
            frame.set_cursor_position(Position::new(inner.x, inner.y));
        }
        return;
    }

    let (visual_lines, cursor_row, cursor_col) =
        layout_input_lines(&app.composer.text, app.composer.cursor, inner.width as usize);

    let view_h = inner.height as usize;
    let scroll_y = if cursor_row >= view_h {
        cursor_row - view_h + 1
    } else {
        0
    };

    let display_lines: Vec<Line> = visual_lines
        .into_iter()
        .skip(scroll_y)
        .take(view_h)
        .map(|s| Line::from(Span::styled(s, Style::default().fg(th.fg_primary))))
        .collect();

    frame.render_widget(Paragraph::new(display_lines), inner);

    if focused {
        let cx = inner.x + (cursor_col as u16).min(inner.width.saturating_sub(1));
        let cy = inner.y
            + (cursor_row.saturating_sub(scroll_y) as u16).min(inner.height.saturating_sub(1));
        frame.set_cursor_position(Position::new(cx, cy));
    }
}

fn draw_footer(frame: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    app.areas.footer_config_btn = Rect::default();
    app.areas.footer_new_btn = Rect::default();
    app.areas.footer_paste_img_btn = Rect::default();
    app.areas.footer_sidebar_btn = Rect::default();
    app.areas.footer_help_btn = Rect::default();
    app.areas.footer_quit_btn = Rect::default();

    if let Some(notice) = app.active_notice() {
        let content = Line::from(vec![
            Span::styled(
                " ● ",
                Style::default()
                    .fg(th.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(notice.to_string(), Style::default().fg(th.fg_primary)),
        ]);
        frame.render_widget(
            Paragraph::new(content).style(Style::default().bg(th.bg_sidebar)),
            area,
        );
        return;
    }

    frame.render_widget(
        Block::default().style(Style::default().bg(th.bg_sidebar)),
        area,
    );

    let items: [(&str, Color); 6] = [
        (" ⚙ Config ", th.accent),
        (" + New ", th.accent_green),
        (" 📎 Paste Img ", th.accent_yellow),
        (" ◧ Sidebar ", th.fg_secondary),
        (" ? Help ", th.fg_secondary),
        (" ✕ Quit ", th.accent_red),
    ];

    let mut x = area.x + 1;
    let mut rects = [Rect::default(); 6];
    for (idx, (label, fg)) in items.iter().enumerate() {
        let w = display_width(label) as u16;
        if x + w > area.x + area.width {
            break;
        }
        let r = Rect::new(x, area.y, w, 1);
        rects[idx] = r;
        frame.render_widget(
            Paragraph::new(Span::styled(
                *label,
                Style::default().fg(*fg).bg(th.bg_btn_subtle),
            )),
            r,
        );
        x = x.saturating_add(w + 1);
    }

    app.areas.footer_config_btn = rects[0];
    app.areas.footer_new_btn = rects[1];
    app.areas.footer_paste_img_btn = rects[2];
    app.areas.footer_sidebar_btn = rects[3];
    app.areas.footer_help_btn = rects[4];
    app.areas.footer_quit_btn = rects[5];

    if x + 12 < area.x + area.width {
        let rem = Rect::new(
            x + 1,
            area.y,
            (area.x + area.width).saturating_sub(x + 1),
            1,
        );
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Drag chat to copy · /theme auto|light|dark · /attach <path>",
                Style::default().fg(th.fg_muted),
            )),
            rem,
        );
    }
}

fn draw_settings_modal(frame: &mut Frame, app: &mut App, form: &SettingsForm) {
    let th = app.theme;
    let area = centered_rect(76, 28, frame.area());
    app.areas.modal_box = area;
    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(Span::styled(
            " OpenAI-Compatible API & Search Settings ",
            Style::default()
                .fg(th.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(th.border_focused))
        .style(Style::default().bg(th.bg_modal));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Length(2),
        ])
        .split(inner);

    let fields: [(&str, &TextInput, bool); SettingsForm::FIELD_COUNT] = [
        ("Base URL (e.g. https://api.openai.com/v1)", &form.base_url, false),
        ("API Key (click [Show/Hide] or Ctrl+R)", &form.api_key, !form.reveal_api_key),
        ("Model (click [▾ Fetch & Pick] or enter ID)", &form.model, false),
        ("System Prompt", &form.system_prompt, false),
        ("Temperature (0.0 - 2.0, empty for default)", &form.temperature, false),
        ("Search Provider (duckduckgo / tavily / brave / searxng)", &form.search_provider, false),
        ("Search API Key / SearXNG URL (optional for duckduckgo)", &form.search_api_key, !form.reveal_api_key),
    ];

    for (idx, (label, input, mask)) in fields.iter().enumerate() {
        let field_rect = if idx == 2 {
            let btn_label = " ▾ Fetch & Pick ";
            let btn_w = display_width(btn_label) as u16;
            let split = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Min(12),
                    Constraint::Length(1),
                    Constraint::Length(btn_w + 2),
                ])
                .split(rows[idx]);

            app.areas.settings_fetch_models_btn = split[2];
            let btn_block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(th.accent))
                .style(Style::default().bg(th.bg_fetch_btn));
            frame.render_widget(
                Paragraph::new(Span::styled(
                    btn_label,
                    Style::default()
                        .fg(th.accent)
                        .add_modifier(Modifier::BOLD),
                ))
                .block(btn_block),
                split[2],
            );
            split[0]
        } else {
            rows[idx]
        };

        app.areas.settings_fields[idx] = field_rect;
        let active = form.active_field == idx;
        let b_color = if active {
            th.border_focused
        } else {
            th.border_normal
        };

        let display_text = if *mask {
            "•".repeat(input.text.chars().count())
        } else {
            input.text.clone()
        };

        let field_block = Block::default()
            .title(Span::styled(
                format!(" {label} "),
                Style::default().fg(if active { th.accent } else { th.fg_muted }),
            ))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(b_color));

        let field_inner = field_block.inner(field_rect);
        let max_w = field_inner.width as usize;

        let cursor_char_w = if *mask {
            input.text[..input.cursor].chars().count()
        } else {
            display_width(&input.text[..input.cursor])
        };

        let (visible, cursor_x) = horizontal_slice(&display_text, cursor_char_w, max_w.max(1));
        let p = Paragraph::new(Span::styled(visible, Style::default().fg(th.fg_primary)))
            .block(field_block);
        frame.render_widget(p, field_rect);

        if active && field_inner.width > 0 {
            frame.set_cursor_position(Position::new(
                field_inner.x + (cursor_x as u16).min(field_inner.width.saturating_sub(1)),
                field_inner.y,
            ));
        }
    }

    let save_label = " ✓ Save (Enter) ";
    let reveal_label = if form.reveal_api_key {
        " Hide Keys "
    } else {
        " Show Keys "
    };
    let cancel_label = " ✕ Cancel (Esc) ";

    let btn_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(display_width(save_label) as u16),
            Constraint::Length(2),
            Constraint::Length(display_width(reveal_label) as u16),
            Constraint::Length(2),
            Constraint::Length(display_width(cancel_label) as u16),
            Constraint::Min(0),
        ])
        .split(rows[7]);

    app.areas.settings_save_btn = btn_cols[0];
    frame.render_widget(
        Paragraph::new(Span::styled(
            save_label,
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_green)
                .add_modifier(Modifier::BOLD),
        )),
        btn_cols[0],
    );

    app.areas.settings_reveal_btn = btn_cols[2];
    frame.render_widget(
        Paragraph::new(Span::styled(
            reveal_label,
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_yellow)
                .add_modifier(Modifier::BOLD),
        )),
        btn_cols[2],
    );

    app.areas.settings_cancel_btn = btn_cols[4];
    frame.render_widget(
        Paragraph::new(Span::styled(
            cancel_label,
            Style::default()
                .fg(th.accent_red)
                .bg(th.bg_btn_danger_soft)
                .add_modifier(Modifier::BOLD),
        )),
        btn_cols[4],
    );

    let path_hint = Paragraph::new(vec![
        Line::default(),
        Line::from(Span::styled(
            format!("Config file: {}", app.config_path.display()),
            Style::default().fg(th.fg_dim),
        )),
    ]);
    frame.render_widget(path_hint, rows[8]);
}

fn draw_tool_approval_modal(frame: &mut Frame, app: &mut App, approval: &ToolApprovalState) {
    let th = app.theme;
    let area = centered_rect(64, 14, frame.area());
    app.areas.modal_box = area;
    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(Span::styled(
            " Approve Tool Execution ",
            Style::default()
                .fg(th.accent_magenta)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(th.accent_magenta))
        .style(Style::default().bg(th.bg_approval_modal));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([Constraint::Min(4), Constraint::Length(1)])
        .split(inner);

    let mut lines = vec![
        Line::from(Span::styled(
            "The model wants to run the following tool(s):",
            Style::default().fg(th.fg_body),
        )),
        Line::default(),
    ];
    for tc in &approval.calls {
        lines.push(Line::from(vec![
            Span::styled(
                format!("• {} ", tc.name),
                Style::default()
                    .fg(th.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                truncate_to_width(&tc.arguments, 44),
                Style::default().fg(th.fg_muted),
            ),
        ]));
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), rows[0]);

    let allow_label = " ✓ Allow (Y / Enter) ";
    let deny_label = " ✕ Deny (N / Esc) ";
    let allow_w = display_width(allow_label) as u16;
    let deny_w = display_width(deny_label) as u16;
    let total_w = allow_w + 3 + deny_w;
    let start_x = rows[1].x + rows[1].width.saturating_sub(total_w) / 2;

    let allow_rect = Rect::new(start_x, rows[1].y, allow_w, 1);
    let deny_rect = Rect::new(start_x + allow_w + 3, rows[1].y, deny_w, 1);
    app.areas.approval_allow_btn = allow_rect;
    app.areas.approval_deny_btn = deny_rect;

    frame.render_widget(
        Paragraph::new(Span::styled(
            allow_label,
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_green)
                .add_modifier(Modifier::BOLD),
        )),
        allow_rect,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            deny_label,
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_red)
                .add_modifier(Modifier::BOLD),
        )),
        deny_rect,
    );
}

fn draw_model_picker_modal(frame: &mut Frame, app: &mut App, picker: &ModelPickerState) {
    let th = app.theme;
    let area = centered_rect(66, 22, frame.area());
    app.areas.modal_box = area;
    frame.render_widget(Clear, area);

    let host = extract_host(&picker.base_url);
    let filtered = app.filtered_models(&picker.filter.text);
    let total = app.available_models.len();

    let title = format!(" Select Model ({}/{}) @ {} ", filtered.len(), total, host);
    let block = Block::default()
        .title(Span::styled(
            title,
            Style::default()
                .fg(th.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(th.border_focused))
        .style(Style::default().bg(th.bg_modal));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .split(inner);

    let refresh_label = if app.fetching_models {
        format!(" {} Fetching ", app.spinner_char())
    } else {
        " ↻ Refresh ".to_string()
    };
    let refresh_w = display_width(&refresh_label) as u16 + 2;

    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(12),
            Constraint::Length(1),
            Constraint::Length(refresh_w),
        ])
        .split(rows[0]);

    let filter_block = Block::default()
        .title(Span::styled(" Filter models ", Style::default().fg(th.accent)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th.border_focused));
    let filter_inner = filter_block.inner(top_cols[0]);
    let cursor_w = display_width(&picker.filter.text[..picker.filter.cursor]);
    let (visible_filter, cx) = horizontal_slice(
        &picker.filter.text,
        cursor_w,
        (filter_inner.width as usize).max(1),
    );
    let filter_widget = if picker.filter.is_empty() {
        Paragraph::new(Span::styled(
            "Type to filter (e.g. gpt, claude, deepseek, qwen)…",
            Style::default()
                .fg(th.fg_muted)
                .add_modifier(Modifier::ITALIC),
        ))
    } else {
        Paragraph::new(Span::styled(
            visible_filter,
            Style::default().fg(th.fg_primary),
        ))
    };
    frame.render_widget(filter_widget.block(filter_block), top_cols[0]);

    if filter_inner.width > 0 {
        frame.set_cursor_position(Position::new(
            filter_inner.x + (cx as u16).min(filter_inner.width.saturating_sub(1)),
            filter_inner.y,
        ));
    }

    app.areas.picker_refresh_btn = top_cols[2];
    frame.render_widget(
        Paragraph::new(Span::styled(
            refresh_label,
            Style::default()
                .fg(th.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(th.border_normal)),
        ),
        top_cols[2],
    );

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th.border_normal));
    let list_inner = list_block.inner(rows[1]);
    frame.render_widget(list_block, rows[1]);
    app.areas.picker_list = list_inner;

    let current_model = picker
        .return_to_settings
        .as_ref()
        .map(|f| f.model.text.trim())
        .unwrap_or_else(|| app.config.model.trim());

    if app.fetching_models && filtered.is_empty() {
        frame.render_widget(
            Paragraph::new(vec![
                Line::default(),
                Line::from(Span::styled(
                    format!("{} Fetching /models from {}…", app.spinner_char(), host),
                    Style::default().fg(th.accent),
                )),
            ])
            .alignment(Alignment::Center),
            list_inner,
        );
    } else if let Some(err) = &app.models_error
        && filtered.is_empty()
    {
        let mut lines = vec![
            Line::from(Span::styled(
                "Could not fetch /models:",
                Style::default()
                    .fg(th.accent_red)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(err.clone(), Style::default().fg(th.accent_yellow))),
            Line::default(),
        ];
        if !picker.filter.text.trim().is_empty() {
            lines.push(Line::from(vec![
                Span::styled(
                    "Press Enter or click to use custom model: ",
                    Style::default().fg(th.fg_muted),
                ),
                Span::styled(
                    picker.filter.text.trim().to_string(),
                    Style::default()
                        .fg(th.accent_green)
                        .add_modifier(Modifier::BOLD),
                ),
            ]));
        } else {
            lines.push(Line::from(Span::styled(
                "Check base_url / api_key, click [↻ Refresh], or type a custom model ID above.",
                Style::default().fg(th.fg_muted),
            )));
        }
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), list_inner);
    } else if filtered.is_empty() {
        let lines = if !picker.filter.text.trim().is_empty() {
            vec![
                Line::default(),
                Line::from(vec![
                    Span::styled(
                        "No match in list · Press Enter to use custom ID: ",
                        Style::default().fg(th.fg_muted),
                    ),
                    Span::styled(
                        picker.filter.text.trim().to_string(),
                        Style::default()
                            .fg(th.accent_green)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
            ]
        } else {
            vec![
                Line::default(),
                Line::from(Span::styled(
                    "No models returned by endpoint. Click [↻ Refresh] or type a model ID.",
                    Style::default().fg(th.fg_muted),
                )),
            ]
        };
        frame.render_widget(
            Paragraph::new(lines)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: false }),
            list_inner,
        );
    } else {
        let view_h = list_inner.height.max(1) as usize;
        let selected = picker.selected.min(filtered.len() - 1);
        let mut scroll = picker.scroll;
        if selected < scroll {
            scroll = selected;
        } else if selected >= scroll + view_h {
            scroll = selected + 1 - view_h;
        }
        if let Modal::ModelPicker(m) = &mut app.modal {
            m.selected = selected;
            m.scroll = scroll;
        }

        let visible_lines: Vec<Line> = filtered
            .iter()
            .enumerate()
            .skip(scroll)
            .take(view_h)
            .map(|(idx, model_id)| {
                let is_sel = idx == selected;
                let is_cur = model_id == current_model;
                let prefix = if is_sel { "▌ " } else { "  " };
                let suffix = if is_cur { " ✓" } else { "" };
                let bg = if is_sel { th.bg_selected } else { th.bg_modal };
                let fg = if is_cur {
                    th.accent_green
                } else if is_sel {
                    th.fg_primary
                } else {
                    th.fg_secondary
                };
                let avail_w = list_inner.width.saturating_sub(4) as usize;
                let text = format!("{}{}", truncate_to_width(model_id, avail_w), suffix);
                Line::from(vec![
                    Span::styled(prefix, Style::default().fg(th.accent).bg(bg)),
                    Span::styled(
                        text,
                        Style::default()
                            .fg(fg)
                            .bg(bg)
                            .add_modifier(if is_sel || is_cur {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ])
            })
            .collect();

        frame.render_widget(Paragraph::new(visible_lines), list_inner);
    }

    let close_label = " ✕ Close (Esc) ";
    let close_w = display_width(close_label) as u16;
    let bottom_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(10), Constraint::Length(close_w)])
        .split(rows[2]);

    frame.render_widget(
        Paragraph::new(Span::styled(
            "Click / Enter: Select · ↑↓/Wheel: Scroll · Ctrl+R: Refresh",
            Style::default().fg(th.fg_muted),
        )),
        bottom_cols[0],
    );

    app.areas.picker_close_btn = bottom_cols[1];
    frame.render_widget(
        Paragraph::new(Span::styled(
            close_label,
            Style::default().fg(th.accent_red).bg(th.bg_btn_danger_soft),
        )),
        bottom_cols[1],
    );
}

fn draw_rename_modal(frame: &mut Frame, app: &mut App, input: &TextInput) {
    let th = app.theme;
    let area = centered_rect(54, 7, frame.area());
    app.areas.modal_box = area;
    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(Span::styled(
            " Rename Topic ",
            Style::default()
                .fg(th.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(th.border_focused))
        .style(Style::default().bg(th.bg_modal));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([Constraint::Length(3), Constraint::Length(1)])
        .split(inner);

    let field = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th.border_focused));
    let field_inner = field.inner(rows[0]);
    let cursor_w = display_width(&input.text[..input.cursor]);
    let (visible, cx) =
        horizontal_slice(&input.text, cursor_w, (field_inner.width as usize).max(1));

    frame.render_widget(
        Paragraph::new(Span::styled(visible, Style::default().fg(th.fg_primary))).block(field),
        rows[0],
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            "Enter: Save · Esc: Cancel",
            Style::default().fg(th.fg_muted),
        )),
        rows[1],
    );

    if field_inner.width > 0 {
        frame.set_cursor_position(Position::new(
            field_inner.x + (cx as u16).min(field_inner.width.saturating_sub(1)),
            field_inner.y,
        ));
    }
}

fn draw_delete_modal(frame: &mut Frame, app: &mut App, title: &str) {
    let th = app.theme;
    let area = centered_rect(52, 8, frame.area());
    app.areas.modal_box = area;
    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(Span::styled(
            " Delete Topic ",
            Style::default()
                .fg(th.accent_red)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(th.accent_red))
        .style(Style::default().bg(th.bg_delete_modal));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([Constraint::Min(2), Constraint::Length(1)])
        .split(inner);

    let p = Paragraph::new(vec![Line::from(vec![
        Span::styled("Delete topic ", Style::default().fg(th.fg_body)),
        Span::styled(
            format!("\"{title}\""),
            Style::default()
                .fg(th.fg_primary)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("?", Style::default().fg(th.fg_body)),
    ])])
    .alignment(Alignment::Center)
    .wrap(Wrap { trim: false });
    frame.render_widget(p, rows[0]);

    let del_label = " Delete (Y) ";
    let cancel_label = " Cancel (N) ";
    let del_w = display_width(del_label) as u16;
    let cancel_w = display_width(cancel_label) as u16;
    let total_w = del_w + 4 + cancel_w;
    let start_x = rows[1].x + rows[1].width.saturating_sub(total_w) / 2;

    let del_rect = Rect::new(start_x, rows[1].y, del_w, 1);
    let cancel_rect = Rect::new(start_x + del_w + 4, rows[1].y, cancel_w, 1);
    app.areas.delete_confirm_btn = del_rect;
    app.areas.delete_cancel_btn = cancel_rect;

    frame.render_widget(
        Paragraph::new(Span::styled(
            del_label,
            Style::default()
                .fg(th.fg_on_accent)
                .bg(th.accent_red)
                .add_modifier(Modifier::BOLD),
        )),
        del_rect,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            cancel_label,
            Style::default().fg(th.fg_primary).bg(th.bg_btn_subtle),
        )),
        cancel_rect,
    );
}

fn draw_help_modal(frame: &mut Frame, app: &mut App) {
    let th = app.theme;
    let area = centered_rect(72, 23, frame.area());
    app.areas.modal_box = area;
    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(Span::styled(
            " tChat Controls & Shortcuts ",
            Style::default()
                .fg(th.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(th.border_focused))
        .padding(Padding::uniform(1))
        .style(Style::default().bg(th.bg_modal));

    let rows = vec![
        help_line("/update & /version", "Self-update from GitHub Releases (or `tchat update`)", &th),
        help_line("Click [☾/☀] / /theme", "Switch theme (auto / light / dark; auto via OSC 11)", &th),
        help_line("Click [🛠 Tools]", "Toggle tool calling (web_search, fetch_url, current_time)", &th),
        help_line("/approval & t", "Toggle tool approval prompt / Expand tool output cards", &th),
        help_line("Drag in Chat", "Select text and auto-copy to clipboard (pbcopy + OSC 52)", &th),
        help_line("Click [⧉ Copy] / y", "Copy active selection or latest reply (or type /copy)", &th),
        help_line("Click [▾ Model]", "Fetch & select model from /models (or type /model)", &th),
        help_line("Click [⚙ Config]", "Open API & Search settings (or Ctrl+P / type /config)", &th),
        help_line("Click [📎 Paste Img]", "Attach image from clipboard (or Ctrl+V / /paste)", &th),
        help_line("/attach <path>", "Attach local image (or drag an image file into terminal)", &th),
        help_line("/images", "Toggle inline Kitty Graphics image display", &th),
        help_line("Shift+Enter / Ctrl+J", "Insert newline in input (also Alt+Enter or \\ + Enter)", &th),
        help_line("Esc / Ctrl+C", "Clear selection / Stop streaming or tools / Quit", &th),
        help_line("Ctrl+N / Ctrl+B", "New chat topic / Toggle left sidebar", &th),
        help_line("Sidebar j,k,r,d", "Navigate, Rename, Delete topics · Chat j/k, PgUp/PgDn", &th),
        help_line("Ctrl+Q", "Quit tChat", &th),
        Line::default(),
        Line::from(Span::styled(
            "Click anywhere or press Esc / Enter to close",
            Style::default().fg(th.fg_muted),
        )),
    ];

    frame.render_widget(Paragraph::new(rows).block(block), area);
}

fn help_line(key: &str, desc: &str, th: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("{key:<22}"),
            Style::default()
                .fg(th.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(desc.to_string(), Style::default().fg(th.fg_body)),
    ])
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let w = width.min(area.width.saturating_sub(2));
    let h = height.min(area.height.saturating_sub(2));
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect::new(x, y, w, h)
}

fn extract_host(url: &str) -> String {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    without_scheme
        .split('/')
        .next()
        .unwrap_or("endpoint")
        .to_string()
}

fn truncate_to_width(s: &str, max_w: usize) -> String {
    let mut out = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw > max_w {
            if max_w >= 1 {
                out.push('…');
            }
            break;
        }
        out.push(ch);
        w += cw;
    }
    out
}

fn horizontal_slice(s: &str, cursor_w: usize, view_w: usize) -> (String, usize) {
    let scroll_w = if cursor_w >= view_w {
        cursor_w - view_w + 1
    } else {
        0
    };
    let mut out = String::new();
    let mut w = 0usize;
    let mut shown_w = 0usize;

    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw <= scroll_w {
            w += cw;
            continue;
        }
        if shown_w + cw > view_w {
            break;
        }
        out.push(ch);
        shown_w += cw;
        w += cw;
    }

    (out, cursor_w.saturating_sub(scroll_w))
}

/// Lay out multi-line input text with display-width wrapping and return visual lines + cursor (row, col).
fn layout_input_lines(
    text: &str,
    cursor_byte: usize,
    max_width: usize,
) -> (Vec<String>, usize, usize) {
    let max_width = max_width.max(4);
    let mut lines: Vec<String> = vec![String::new()];
    let mut cur_w = 0usize;
    let mut cursor_row = 0usize;
    let mut cursor_col = 0usize;
    let mut cursor_set = false;

    for (byte_idx, ch) in text.char_indices() {
        if byte_idx == cursor_byte {
            cursor_row = lines.len() - 1;
            cursor_col = cur_w;
            cursor_set = true;
        }

        if ch == '\n' {
            lines.push(String::new());
            cur_w = 0;
            continue;
        }

        let cw = ch.width().unwrap_or(0);
        if cur_w + cw > max_width && cur_w > 0 {
            lines.push(String::new());
            cur_w = 0;
        }
        if let Some(last) = lines.last_mut() {
            last.push(ch);
        }
        cur_w += cw;
    }

    if !cursor_set {
        cursor_row = lines.len() - 1;
        cursor_col = cur_w;
    }

    (lines, cursor_row, cursor_col)
}

//! Phase 2 — Mode B: Full `ratatui` + `crossterm` Ephemeral Read-Only Multi-Turn TUI.
//!
//! Guarantees:
//! - Strictly Read-Only: never writes to Antigravity transcripts, `brain/`, or workspace files.
//! - Ephemeral: pressing `Esc` or `q` (on empty input) clears all in-memory history, closes any
//!   pre-warmed `agy` worker, and deletes temporary sidekick conversations.
//! - Smooth scrollable viewport, streaming markdown styling, centered Model Picker modal,
//!   `/deep` Read-Only file exploration, `/reload`, and non-TTY piped stdin fallback.

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
    MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{Frame, Terminal};
use serde_json::Value;
use sidekick_core::capsule::builder::count_words;
use sidekick_core::capsule::transcript::discover_latest_transcript;
use sidekick_core::config::{resolve_provider_and_model, save_default_model, SidekickConfig};
use sidekick_core::explain::agy_backend::{list_agy_models, AgyStreamSession};
use sidekick_core::explain::clipboard_mode::{
    load_or_build_capsule, resolve_effective_workspace, run_copy_mode,
};
use sidekick_core::explain::llm::{has_llm_credentials, stream_chat};
use sidekick_core::i18n::{self, Lang};
use sidekick_core::platform::paths::get_meta_path;
use sidekick_core::prompts::{
    build_agy_first_turn_prompt, build_agy_followup_prompt, build_tui_system_prompt,
    initial_tui_user_message, ChatTurn,
};
use sidekick_core::redact::redact_text;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, SystemTime};
use unicode_width::UnicodeWidthStr;

fn api_model_suggestions(provider: &str) -> Vec<(String, String)> {
    match provider {
        "openai" => vec![
            ("gpt-4o-mini".into(), "GPT-4o mini".into()),
            ("gpt-4.1-mini".into(), "GPT-4.1 mini".into()),
            ("qwen2.5:7b".into(), "Ollama local qwen2.5:7b".into()),
        ],
        _ => vec![
            (
                "gemini-2.5-flash-lite".into(),
                "Gemini 2.5 Flash-Lite — fastest/cheapest".into(),
            ),
            (
                "gemini-2.5-flash".into(),
                "Gemini 2.5 Flash — balanced".into(),
            ),
            (
                "gemini-2.5-pro".into(),
                "Gemini 2.5 Pro — deep reasoning".into(),
            ),
        ],
    }
}

fn read_meta_preview(capsule_path: &Path) -> (String, String) {
    let meta_path = get_meta_path(capsule_path);
    if !meta_path.is_file() {
        return (String::new(), String::new());
    }
    let Ok(raw) = std::fs::read_to_string(&meta_path) else {
        return (String::new(), String::new());
    };
    let Ok(meta) = serde_json::from_str::<Value>(&raw) else {
        return (String::new(), String::new());
    };
    let ws_name = meta
        .get("workspace_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let q_preview = meta
        .get("question_preview")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    (ws_name, q_preview)
}

fn capsule_is_stale(capsule_path: &Path, workspace: &Path) -> bool {
    if !capsule_path.is_file() {
        return true;
    }
    let Ok(cap_mtime) = capsule_path.metadata().and_then(|m| m.modified()) else {
        return true;
    };
    let Some(tr) = discover_latest_transcript(Some(workspace), 25, false) else {
        return false;
    };
    let Ok(tr_mtime) = tr.metadata().and_then(|m| m.modified()) else {
        return false;
    };
    let cap_plus = cap_mtime
        .checked_add(Duration::from_millis(200))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    tr_mtime > cap_plus
}

enum StreamMsg {
    Chunk(String),
    Status(String),
    Done,
    Err(String),
}

enum DisplayEntry {
    User(String),
    Assistant(String),
    Info(String),
    Warn(String),
    Error(String),
}

struct TerminalGuard;
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
    }
}

fn style_markdown_lines(text: &str, base_color: Color) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut in_code_block = false;
    for raw in text.lines() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") {
            in_code_block = !in_code_block;
            lines.push(Line::from(Span::styled(
                raw.to_string(),
                Style::default().fg(Color::DarkGray),
            )));
            continue;
        }
        if in_code_block {
            lines.push(Line::from(Span::styled(
                raw.to_string(),
                Style::default().fg(Color::Yellow),
            )));
            continue;
        }
        if trimmed.starts_with("### ") || trimmed.starts_with("## ") || trimmed.starts_with("# ") {
            lines.push(Line::from(Span::styled(
                raw.to_string(),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )));
            continue;
        }
        // Inline bold (`**...**`) & inline code (`` `...` ``) simple parser
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut rest = raw;
        while !rest.is_empty() {
            let next_bold = rest.find("**");
            let next_code = rest.find('`');
            let bold_first = match (next_bold, next_code) {
                (Some(b), Some(c)) => b < c,
                (Some(_), None) => true,
                _ => false,
            };
            if bold_first {
                let b = next_bold.unwrap();
                if b > 0 {
                    spans.push(Span::styled(
                        rest[..b].to_string(),
                        Style::default().fg(base_color),
                    ));
                }
                let after = &rest[b + 2..];
                if let Some(end_b) = after.find("**") {
                    spans.push(Span::styled(
                        after[..end_b].to_string(),
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    ));
                    rest = &after[end_b + 2..];
                } else {
                    spans.push(Span::styled(
                        rest[b..].to_string(),
                        Style::default().fg(base_color),
                    ));
                    break;
                }
            } else if let Some(c) = next_code {
                if c > 0 {
                    spans.push(Span::styled(
                        rest[..c].to_string(),
                        Style::default().fg(base_color),
                    ));
                }
                let after = &rest[c + 1..];
                if let Some(end_c) = after.find('`') {
                    spans.push(Span::styled(
                        after[..end_c].to_string(),
                        Style::default().fg(Color::LightYellow),
                    ));
                    rest = &after[end_c + 1..];
                } else {
                    spans.push(Span::styled(
                        rest[c..].to_string(),
                        Style::default().fg(base_color),
                    ));
                    break;
                }
            } else {
                spans.push(Span::styled(
                    rest.to_string(),
                    Style::default().fg(base_color),
                ));
                break;
            }
        }
        if spans.is_empty() {
            lines.push(Line::from(""));
        } else {
            lines.push(Line::from(spans));
        }
    }
    lines
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let v = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(v[1])[1]
}

struct TuiState {
    provider: String,
    active_model: String,
    active_deep_model: String,
    ws_name: String,
    q_preview: String,
    capsule_words: usize,
    safe_capsule: String,
    system_prompt: String,
    history: Vec<ChatTurn>,
    entries: Vec<DisplayEntry>,
    input: String,
    scroll: u16,
    auto_scroll: bool,
    streaming: bool,
    stream_buf: String,
    stream_status: String,
    cancel_flag: Arc<AtomicBool>,
    stream_rx: Option<mpsc::Receiver<StreamMsg>>,
    // Model Picker modal state
    picker_open: bool,
    picker_models: Vec<(String, String)>,
    picker_state: ListState,
    lang: Lang,
}

impl TuiState {
    fn start_turn(
        &mut self,
        user_msg: &str,
        deep: bool,
        cfg: &SidekickConfig,
        agy_session: Option<&AgyStreamSession>,
    ) {
        let ui = i18n::strings(self.lang);
        let (safe_user, _) = redact_text(user_msg);
        let prior_snapshot = self.history.clone();
        self.history.push(ChatTurn {
            role: "user".to_string(),
            content: safe_user.clone(),
        });
        let label = if deep {
            format!("/deep {safe_user}")
        } else {
            safe_user.clone()
        };
        self.entries.push(DisplayEntry::User(label));
        if deep {
            let target_model = self.active_deep_model.clone();
            self.entries.push(DisplayEntry::Info(format!(
                "[deep read-only · {target_model}] {}",
                ui.deep_mode_notice
            )));
        }

        self.streaming = true;
        self.stream_buf.clear();
        self.stream_status = ui.thinking.to_string();
        self.auto_scroll = true;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel_flag);
        let (tx, rx) = mpsc::channel::<StreamMsg>();
        self.stream_rx = Some(rx);

        if self.provider == "agy" {
            if let Some(session) = agy_session.cloned() {
                let target_model = if deep {
                    self.active_deep_model.clone()
                } else {
                    self.active_model.clone()
                };
                let safe_capsule = self.safe_capsule.clone();
                let lang = self.lang;
                std::thread::spawn(move || {
                    session.switch(Some(&target_model), Some(deep), false);
                    let prompt = if session.turns_sent() == 0 {
                        build_agy_first_turn_prompt(
                            &safe_capsule,
                            &safe_user,
                            lang,
                            deep,
                            &prior_snapshot,
                        )
                    } else {
                        build_agy_followup_prompt(&safe_user, lang, deep)
                    };
                    let res = session.send_turn(
                        &prompt,
                        &cancel,
                        |chunk| {
                            let _ = tx.send(StreamMsg::Chunk(chunk.to_string()));
                        },
                        |status| {
                            let _ = tx.send(StreamMsg::Status(status.to_string()));
                        },
                    );
                    match res {
                        Ok(()) => {
                            let _ = tx.send(StreamMsg::Done);
                        }
                        Err(e) => {
                            let _ = tx.send(StreamMsg::Err(e.0));
                        }
                    }
                });
                return;
            }
        }

        let mut cfg_clone = cfg.clone();
        cfg_clone.model = self.active_model.clone();
        let history_clone = self.history.clone();
        let sys_clone = self.system_prompt.clone();
        std::thread::spawn(move || {
            let res = stream_chat(&history_clone, &sys_clone, &cfg_clone, &cancel, |chunk| {
                let _ = tx.send(StreamMsg::Chunk(chunk.to_string()));
            });
            match res {
                Ok(()) => {
                    let _ = tx.send(StreamMsg::Done);
                }
                Err(e) => {
                    let _ = tx.send(StreamMsg::Err(e.0));
                }
            }
        });
    }

    fn poll_stream(&mut self) {
        let mut finished = false;
        let mut err_msg: Option<String> = None;

        if let Some(ref rx) = self.stream_rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    StreamMsg::Chunk(c) => {
                        self.stream_buf.push_str(&c);
                        self.stream_status.clear();
                    }
                    StreamMsg::Status(s) => {
                        self.stream_status = s;
                    }
                    StreamMsg::Done => {
                        finished = true;
                        break;
                    }
                    StreamMsg::Err(e) => {
                        err_msg = Some(e);
                        finished = true;
                        break;
                    }
                }
            }
        }

        if finished {
            self.streaming = false;
            self.stream_rx = None;
            let reply = std::mem::take(&mut self.stream_buf);
            self.stream_status.clear();
            if let Some(e) = err_msg {
                if self.cancel_flag.load(Ordering::Relaxed) {
                    self.history.pop();
                    self.entries
                        .push(DisplayEntry::Warn(i18n::strings(self.lang).stream_interrupted.to_string()));
                } else {
                    self.history.pop();
                    self.entries.push(DisplayEntry::Error(format!("Error: {e}")));
                }
            } else if !reply.is_empty() {
                self.history.push(ChatTurn {
                    role: "assistant".to_string(),
                    content: reply.clone(),
                });
                self.entries.push(DisplayEntry::Assistant(reply));
            }
        }
    }

    fn open_model_picker(&mut self) {
        if self.picker_models.is_empty() {
            self.picker_models = if self.provider == "agy" {
                list_agy_models()
            } else {
                api_model_suggestions(&self.provider)
            };
        }
        let selected = self
            .picker_models
            .iter()
            .position(|(m, _)| m == &self.active_model)
            .unwrap_or(0);
        self.picker_state.select(Some(selected));
        self.picker_open = true;
    }

    fn draw(&mut self, f: &mut Frame<'_>) {
        let ui = i18n::strings(self.lang);
        let area = f.area();

        let header_height = if self.q_preview.is_empty() { 3 } else { 4 };
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(header_height),
                Constraint::Min(5),
                Constraint::Length(3),
                Constraint::Length(1),
            ])
            .split(area);

        // Header
        let mut header_lines = vec![Line::from(vec![
            Span::styled(
                "Workspace: ",
                Style::default().fg(Color::DarkGray),
            ),
            Span::styled(
                self.ws_name.clone(),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  |  Capsule: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                format!("{}w", self.capsule_words),
                Style::default().fg(Color::Green),
            ),
            Span::styled("  |  Deep: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                self.active_deep_model.clone(),
                Style::default().fg(Color::Yellow),
            ),
        ])];
        if !self.q_preview.is_empty() {
            header_lines.push(Line::from(vec![
                Span::styled("Question: ", Style::default().fg(Color::Cyan)),
                Span::styled(self.q_preview.clone(), Style::default().fg(Color::Gray)),
            ]));
        }
        let header = Paragraph::new(header_lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(Span::styled(
                    format!(
                        " ag-sidekick · Read-Only ({}/{}) ",
                        self.provider, self.active_model
                    ),
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )),
        );
        f.render_widget(header, chunks[0]);

        // Chat viewport
        let mut chat_lines: Vec<Line<'static>> = Vec::new();
        if self.entries.is_empty() && !self.streaming {
            chat_lines.push(Line::from(""));
            chat_lines.push(Line::from(Span::styled(
                ui.empty_chat_hint.to_string(),
                Style::default().fg(Color::DarkGray),
            )));
        } else {
            for entry in &self.entries {
                match entry {
                    DisplayEntry::User(text) => {
                        chat_lines.push(Line::from(vec![
                            Span::styled(
                                "You> ",
                                Style::default()
                                    .fg(Color::Cyan)
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(text.clone(), Style::default().fg(Color::White)),
                        ]));
                        chat_lines.push(Line::from(""));
                    }
                    DisplayEntry::Assistant(text) => {
                        chat_lines.push(Line::from(Span::styled(
                            "Sidekick>",
                            Style::default()
                                .fg(Color::Green)
                                .add_modifier(Modifier::BOLD),
                        )));
                        chat_lines.extend(style_markdown_lines(text, Color::Gray));
                        chat_lines.push(Line::from(""));
                    }
                    DisplayEntry::Info(text) => {
                        chat_lines.push(Line::from(Span::styled(
                            text.clone(),
                            Style::default().fg(Color::DarkGray),
                        )));
                    }
                    DisplayEntry::Warn(text) => {
                        for ln in text.lines() {
                            chat_lines.push(Line::from(Span::styled(
                                ln.to_string(),
                                Style::default().fg(Color::Yellow),
                            )));
                        }
                    }
                    DisplayEntry::Error(text) => {
                        chat_lines.push(Line::from(Span::styled(
                            text.clone(),
                            Style::default()
                                .fg(Color::Red)
                                .add_modifier(Modifier::BOLD),
                        )));
                    }
                }
            }

            if self.streaming {
                chat_lines.push(Line::from(Span::styled(
                    "Sidekick>",
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                )));
                if !self.stream_buf.is_empty() {
                    chat_lines.extend(style_markdown_lines(&self.stream_buf, Color::Gray));
                }
                if !self.stream_status.is_empty() {
                    chat_lines.push(Line::from(Span::styled(
                        format!("  {}", self.stream_status),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::ITALIC),
                    )));
                }
            }
        }

        let inner_width = chunks[1].width.saturating_sub(2).max(1) as usize;
        let inner_height = chunks[1].height.saturating_sub(2) as usize;
        let total_wrapped: usize = chat_lines
            .iter()
            .map(|ln| {
                let w = ln.width();
                if w == 0 {
                    1
                } else {
                    w.div_ceil(inner_width)
                }
            })
            .sum();
        let max_scroll = total_wrapped.saturating_sub(inner_height) as u16;
        if self.auto_scroll || self.scroll > max_scroll {
            self.scroll = max_scroll;
        }

        let chat = Paragraph::new(chat_lines)
            .wrap(Wrap { trim: false })
            .scroll((self.scroll, 0))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::DarkGray)),
            );
        f.render_widget(chat, chunks[1]);

        // Input box
        let input_display = if self.input.is_empty() {
            Line::from(Span::styled(
                ui.input_placeholder.to_string(),
                Style::default().fg(Color::DarkGray),
            ))
        } else {
            Line::from(Span::styled(
                self.input.clone(),
                Style::default().fg(Color::White),
            ))
        };
        let input_title = format!(" Ask ({}) ", self.active_model);
        let input_box = Paragraph::new(input_display).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(if self.streaming {
                    Color::Yellow
                } else {
                    Color::Cyan
                }))
                .title(input_title),
        );
        f.render_widget(input_box, chunks[2]);

        if !self.picker_open {
            let cursor_x = chunks[2].x + 1 + UnicodeWidthStr::width(self.input.as_str()) as u16;
            let cursor_y = chunks[2].y + 1;
            if cursor_x < chunks[2].x + chunks[2].width.saturating_sub(1) {
                f.set_cursor_position((cursor_x, cursor_y));
            }
        }

        // Footer keybinds
        let footer = Paragraph::new(Line::from(Span::styled(
            ui.keybinds_bar.to_string(),
            Style::default().fg(Color::DarkGray),
        )));
        f.render_widget(footer, chunks[3]);

        // Model Picker Modal
        if self.picker_open {
            let popup_area = centered_rect(76, 62, area);
            f.render_widget(Clear, popup_area);
            let modal_chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(4), Constraint::Length(1)])
                .margin(1)
                .split(popup_area);

            let modal_block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(Span::styled(
                    format!(" {} ", ui.model_picker_title),
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                ));
            f.render_widget(modal_block, popup_area);

            let items: Vec<ListItem<'static>> = self
                .picker_models
                .iter()
                .enumerate()
                .map(|(idx, (mid, label))| {
                    let mark = if mid == &self.active_model { "*" } else { " " };
                    ListItem::new(format!(" {mark} {:>2}. {mid}  ({label})", idx + 1))
                })
                .collect();
            let list = List::new(items)
                .highlight_style(
                    Style::default()
                        .bg(Color::Cyan)
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("▶ ");
            f.render_stateful_widget(list, modal_chunks[0], &mut self.picker_state);

            let hint = Paragraph::new(Line::from(Span::styled(
                ui.model_picker_hint.to_string(),
                Style::default().fg(Color::DarkGray),
            )));
            f.render_widget(hint, modal_chunks[1]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_piped_turn(
    user_msg: &str,
    deep: bool,
    provider: &str,
    active_model: &str,
    active_deep_model: &str,
    safe_capsule: &str,
    system_prompt: &str,
    history: &mut Vec<ChatTurn>,
    cfg: &mut SidekickConfig,
    agy_session: Option<&AgyStreamSession>,
    cancel: &AtomicBool,
) {
    let (safe_user, _) = redact_text(user_msg);
    let prior = history.clone();
    history.push(ChatTurn {
        role: "user".to_string(),
        content: safe_user.clone(),
    });
    let mut reply = String::new();
    let res = if provider == "agy" {
        if let Some(session) = agy_session {
            let target_model = if deep {
                active_deep_model
            } else {
                active_model
            };
            session.switch(Some(target_model), Some(deep), false);
            let prompt = if session.turns_sent() == 0 {
                build_agy_first_turn_prompt(safe_capsule, &safe_user, cfg.lang, deep, &prior)
            } else {
                build_agy_followup_prompt(&safe_user, cfg.lang, deep)
            };
            session.send_turn(
                &prompt,
                cancel,
                |c| {
                    reply.push_str(c);
                    print!("{c}");
                    let _ = io::stdout().flush();
                },
                |_| {},
            )
        } else {
            Ok(())
        }
    } else {
        cfg.model = active_model.to_string();
        stream_chat(history, system_prompt, cfg, cancel, |c| {
            reply.push_str(c);
            print!("{c}");
            let _ = io::stdout().flush();
        })
    };
    match res {
        Ok(()) => {
            println!();
            if !reply.is_empty() {
                history.push(ChatTurn {
                    role: "assistant".to_string(),
                    content: reply,
                });
            }
        }
        Err(e) => {
            history.pop();
            eprintln!("Error: {e}");
        }
    }
}

/// Non-TTY fallback loop for piped stdin / automated tests.
fn run_piped_tui(
    cfg: &mut SidekickConfig,
    ws: &Path,
    initial_question: &str,
    auto_explain: bool,
    safe_capsule_init: String,
    agy_session: Option<AgyStreamSession>,
) -> i32 {
    let ui = i18n::strings(cfg.lang);
    let (provider, mut active_model, _) = resolve_provider_and_model(cfg);
    let active_deep_model = if provider == "agy" {
        cfg.agy_deep_model.clone()
    } else {
        active_model.clone()
    };
    let mut safe_capsule = safe_capsule_init;
    let mut system_prompt = build_tui_system_prompt(&safe_capsule, cfg.lang);
    let mut history: Vec<ChatTurn> = Vec::new();
    let cancel = AtomicBool::new(false);

    let (creds_ok, _) = has_llm_credentials(cfg);
    if !creds_ok {
        eprintln!("{}", ui.missing_creds_warning);
    } else if !initial_question.is_empty() {
        execute_piped_turn(
            initial_question,
            false,
            &provider,
            &active_model,
            &active_deep_model,
            &safe_capsule,
            &system_prompt,
            &mut history,
            cfg,
            agy_session.as_ref(),
            &cancel,
        );
    } else if auto_explain {
        execute_piped_turn(
            initial_tui_user_message(cfg.lang),
            false,
            &provider,
            &active_model,
            &active_deep_model,
            &safe_capsule,
            &system_prompt,
            &mut history,
            cfg,
            agy_session.as_ref(),
            &cancel,
        );
    }

    let stdin = io::stdin();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if matches!(trimmed, "q" | "Q" | "/q" | "/quit" | "/exit") {
            break;
        }
        if trimmed.is_empty() {
            execute_piped_turn(
                initial_tui_user_message(cfg.lang),
                false,
                &provider,
                &active_model,
                &active_deep_model,
                &safe_capsule,
                &system_prompt,
                &mut history,
                cfg,
                agy_session.as_ref(),
                &cancel,
            );
            continue;
        }
        if trimmed == "c" || trimmed == "/copy" {
            run_copy_mode(cfg, false, false, true, Some(ws));
            continue;
        }
        if trimmed == "r" || trimmed == "/reload" {
            if let Ok((cap_md, _)) = load_or_build_capsule(cfg, true, Some(ws)) {
                let (sc, _) = redact_text(&cap_md);
                safe_capsule = sc;
                system_prompt = build_tui_system_prompt(&safe_capsule, cfg.lang);
                history.clear();
                if let Some(ref s) = agy_session {
                    s.switch(Some(&active_model), Some(false), true);
                    s.start_async();
                }
                println!("{} ({}w).", ui.reloaded_capsule, count_words(&safe_capsule));
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("/deep") {
            let q = rest.trim();
            let q_eff = if q.is_empty() {
                initial_tui_user_message(cfg.lang)
            } else {
                q
            };
            execute_piped_turn(
                q_eff,
                true,
                &provider,
                &active_model,
                &active_deep_model,
                &safe_capsule,
                &system_prompt,
                &mut history,
                cfg,
                agy_session.as_ref(),
                &cancel,
            );
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("/model") {
            let arg = rest.trim();
            if arg == "save" {
                match save_default_model(&active_model, false, &provider, None) {
                    Ok(p) => println!("{} `{active_model}` -> {}", ui.saved_default_model, p.display()),
                    Err(e) => eprintln!("{} {e}", ui.save_model_failed),
                }
            } else if let Some(to_save) = arg.strip_prefix("save ") {
                let m = to_save.trim();
                if !m.is_empty() {
                    active_model = m.to_string();
                    cfg.model = active_model.clone();
                    if let Some(ref s) = agy_session {
                        s.switch(Some(&active_model), Some(false), false);
                        s.start_async();
                    }
                    match save_default_model(&active_model, false, &provider, None) {
                        Ok(p) => println!("{} `{active_model}` -> {}", ui.switched_and_saved, p.display()),
                        Err(e) => eprintln!("{} {e}", ui.switched_save_failed),
                    }
                }
            } else if !arg.is_empty() {
                active_model = arg.to_string();
                cfg.model = active_model.clone();
                if let Some(ref s) = agy_session {
                    s.switch(Some(&active_model), Some(false), false);
                    s.start_async();
                }
                println!("{} `{active_model}`", ui.switched_model);
            }
            continue;
        }
        execute_piped_turn(
            trimmed,
            false,
            &provider,
            &active_model,
            &active_deep_model,
            &safe_capsule,
            &system_prompt,
            &mut history,
            cfg,
            agy_session.as_ref(),
            &cancel,
        );
    }

    history.clear();
    if let Some(s) = agy_session {
        s.close(true, true);
    }
    println!("{}", ui.session_closed);
    0
}

/// Run the strictly read-only, ephemeral multi-turn side-channel TUI.
pub fn run_ask_tui(
    cfg: &mut SidekickConfig,
    initial_question: &str,
    refresh: bool,
    auto_explain: bool,
    workspace: Option<&Path>,
) -> i32 {
    let (ws, _) = resolve_effective_workspace(&cfg.capsule_path, workspace);
    let should_refresh = refresh || capsule_is_stale(&cfg.capsule_path, &ws);
    let capsule_md = match load_or_build_capsule(cfg, should_refresh, Some(&ws)) {
        Ok((md, _)) => md,
        Err(e) => {
            eprintln!("[ag-sidekick] failed to load/build capsule: {e}");
            return 1;
        }
    };
    let (safe_capsule, _) = redact_text(&capsule_md);
    let (provider, active_model, _) = resolve_provider_and_model(cfg);

    let agy_session = if provider == "agy" {
        let s = AgyStreamSession::new(
            ws.clone(),
            active_model.clone(),
            false,
            cfg.timeout_seconds,
            None,
        );
        s.start_async();
        Some(s)
    } else {
        None
    };

    if !crossterm::tty::IsTty::is_tty(&io::stdin()) || !crossterm::tty::IsTty::is_tty(&io::stdout())
    {
        return run_piped_tui(cfg, &ws, initial_question, auto_explain, safe_capsule, agy_session);
    }

    let ui = i18n::strings(cfg.lang);
    let (ws_meta_name, q_preview) = read_meta_preview(&cfg.capsule_path);
    let ws_name = if !ws_meta_name.is_empty() {
        ws_meta_name
    } else {
        ws.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("workspace")
            .to_string()
    };
    let active_deep_model = if provider == "agy" {
        cfg.agy_deep_model.clone()
    } else {
        active_model.clone()
    };

    let mut state = TuiState {
        provider: provider.clone(),
        active_model,
        active_deep_model,
        ws_name,
        q_preview,
        capsule_words: count_words(&safe_capsule),
        system_prompt: build_tui_system_prompt(&safe_capsule, cfg.lang),
        safe_capsule,
        history: Vec::new(),
        entries: Vec::new(),
        input: String::new(),
        scroll: 0,
        auto_scroll: true,
        streaming: false,
        stream_buf: String::new(),
        stream_status: String::new(),
        cancel_flag: Arc::new(AtomicBool::new(false)),
        stream_rx: None,
        picker_open: false,
        picker_models: Vec::new(),
        picker_state: ListState::default(),
        lang: cfg.lang,
    };

    let (creds_ok, _) = has_llm_credentials(cfg);
    if !creds_ok {
        state
            .entries
            .push(DisplayEntry::Warn(ui.missing_creds_warning.to_string()));
    } else if !initial_question.is_empty() {
        state.start_turn(initial_question, false, cfg, agy_session.as_ref());
    } else if auto_explain {
        state.start_turn(
            initial_tui_user_message(cfg.lang),
            false,
            cfg,
            agy_session.as_ref(),
        );
    }

    if enable_raw_mode().is_err() {
        return run_piped_tui(
            cfg,
            &ws,
            initial_question,
            auto_explain,
            state.safe_capsule,
            agy_session,
        );
    }
    let mut stdout = io::stdout();
    if execute!(stdout, EnterAlternateScreen, EnableMouseCapture).is_err() {
        let _ = disable_raw_mode();
        return 1;
    }
    let _term_guard = TerminalGuard;

    let backend = CrosstermBackend::new(stdout);
    let Ok(mut terminal) = Terminal::new(backend) else {
        return 1;
    };

    'main_loop: loop {
        state.poll_stream();
        if terminal.draw(|f| state.draw(f)).is_err() {
            break;
        }

        if !event::poll(Duration::from_millis(33)).unwrap_or(false) {
            continue;
        }

        let Ok(ev) = event::read() else {
            continue;
        };

        match ev {
            Event::Mouse(m) => match m.kind {
                MouseEventKind::ScrollUp => {
                    state.auto_scroll = false;
                    state.scroll = state.scroll.saturating_sub(3);
                }
                MouseEventKind::ScrollDown => {
                    state.scroll = state.scroll.saturating_add(3);
                }
                _ => {}
            },
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                // Global Ctrl+C / Ctrl+D
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('d'))
                {
                    if state.streaming {
                        state.cancel_flag.store(true, Ordering::Relaxed);
                    } else {
                        break 'main_loop;
                    }
                    continue;
                }

                // Model Picker Modal key handling
                if state.picker_open {
                    match key.code {
                        KeyCode::Esc | KeyCode::Char('q') => {
                            state.picker_open = false;
                        }
                        KeyCode::Up | KeyCode::Char('k') => {
                            let len = state.picker_models.len();
                            if len > 0 {
                                let cur = state.picker_state.selected().unwrap_or(0);
                                state.picker_state.select(Some(if cur == 0 { len - 1 } else { cur - 1 }));
                            }
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            let len = state.picker_models.len();
                            if len > 0 {
                                let cur = state.picker_state.selected().unwrap_or(0);
                                state.picker_state.select(Some((cur + 1) % len));
                            }
                        }
                        KeyCode::Enter | KeyCode::Char('s') => {
                            let save = key.code == KeyCode::Char('s');
                            if let Some(idx) = state.picker_state.selected() {
                                if let Some((chosen, _)) = state.picker_models.get(idx).cloned() {
                                    state.active_model = chosen.clone();
                                    cfg.model = chosen.clone();
                                    if let Some(ref s) = agy_session {
                                        s.switch(Some(&chosen), Some(false), false);
                                        s.start_async();
                                    }
                                    if save {
                                        match save_default_model(&chosen, false, &state.provider, None) {
                                            Ok(p) => state.entries.push(DisplayEntry::Info(format!(
                                                "{} `{chosen}` -> {}",
                                                ui.switched_and_saved,
                                                p.display()
                                            ))),
                                            Err(e) => state.entries.push(DisplayEntry::Error(format!(
                                                "{} {e}",
                                                ui.switched_save_failed
                                            ))),
                                        }
                                    } else {
                                        state.entries.push(DisplayEntry::Info(format!(
                                            "{} `{chosen}`",
                                            ui.switched_model
                                        )));
                                    }
                                }
                            }
                            state.picker_open = false;
                        }
                        _ => {}
                    }
                    continue;
                }

                // Normal mode key handling
                match key.code {
                    KeyCode::Esc => {
                        if state.streaming {
                            state.cancel_flag.store(true, Ordering::Relaxed);
                        } else {
                            break 'main_loop;
                        }
                    }
                    KeyCode::PageUp => {
                        state.auto_scroll = false;
                        state.scroll = state.scroll.saturating_sub(8);
                    }
                    KeyCode::PageDown => {
                        state.scroll = state.scroll.saturating_add(8);
                    }
                    KeyCode::Up => {
                        state.auto_scroll = false;
                        state.scroll = state.scroll.saturating_sub(1);
                    }
                    KeyCode::Down => {
                        state.scroll = state.scroll.saturating_add(1);
                    }
                    KeyCode::Backspace => {
                        state.input.pop();
                    }
                    KeyCode::Enter => {
                        if state.streaming {
                            continue;
                        }
                        let submitted = std::mem::take(&mut state.input);
                        let trimmed = submitted.trim();
                        if trimmed.is_empty() {
                            state.start_turn(
                                initial_tui_user_message(cfg.lang),
                                false,
                                cfg,
                                agy_session.as_ref(),
                            );
                        } else if matches!(trimmed, "q" | "Q" | "/q" | "/quit" | "/exit") {
                            break 'main_loop;
                        } else if trimmed == "/copy" {
                            run_copy_mode(cfg, false, false, true, Some(&ws));
                            state
                                .entries
                                .push(DisplayEntry::Info(ui.copied_status.to_string()));
                        } else if trimmed == "/reload" {
                            if let Ok((cap_md, _)) = load_or_build_capsule(cfg, true, Some(&ws)) {
                                let (sc, _) = redact_text(&cap_md);
                                state.capsule_words = count_words(&sc);
                                state.system_prompt = build_tui_system_prompt(&sc, cfg.lang);
                                state.safe_capsule = sc;
                                state.history.clear();
                                let (_, qp) = read_meta_preview(&cfg.capsule_path);
                                state.q_preview = qp;
                                if let Some(ref s) = agy_session {
                                    s.switch(Some(&state.active_model), Some(false), true);
                                    s.start_async();
                                }
                                state.entries.push(DisplayEntry::Info(format!(
                                    "{} ({}w).",
                                    ui.reloaded_capsule, state.capsule_words
                                )));
                            }
                        } else if let Some(rest) = trimmed.strip_prefix("/deep") {
                            let q = rest.trim();
                            let q_eff = if q.is_empty() {
                                initial_tui_user_message(cfg.lang)
                            } else {
                                q
                            };
                            state.start_turn(q_eff, true, cfg, agy_session.as_ref());
                        } else if trimmed == "/model" || trimmed.starts_with("/model ") {
                            let arg = trimmed.strip_prefix("/model").unwrap_or("").trim();
                            if arg.is_empty() {
                                state.open_model_picker();
                            } else if arg == "save" {
                                match save_default_model(
                                    &state.active_model,
                                    false,
                                    &state.provider,
                                    None,
                                ) {
                                    Ok(p) => state.entries.push(DisplayEntry::Info(format!(
                                        "{} `{}` -> {}",
                                        ui.saved_default_model,
                                        state.active_model,
                                        p.display()
                                    ))),
                                    Err(e) => state.entries.push(DisplayEntry::Error(format!(
                                        "{} {e}",
                                        ui.save_model_failed
                                    ))),
                                }
                            } else if let Some(to_save) = arg.strip_prefix("save ") {
                                let m = to_save.trim();
                                if !m.is_empty() {
                                    state.active_model = m.to_string();
                                    cfg.model = m.to_string();
                                    if let Some(ref s) = agy_session {
                                        s.switch(Some(m), Some(false), false);
                                        s.start_async();
                                    }
                                    match save_default_model(m, false, &state.provider, None) {
                                        Ok(p) => state.entries.push(DisplayEntry::Info(format!(
                                            "{} `{m}` -> {}",
                                            ui.switched_and_saved,
                                            p.display()
                                        ))),
                                        Err(e) => state.entries.push(DisplayEntry::Error(format!(
                                            "{} {e}",
                                            ui.switched_save_failed
                                        ))),
                                    }
                                }
                            } else {
                                state.active_model = arg.to_string();
                                cfg.model = arg.to_string();
                                if let Some(ref s) = agy_session {
                                    s.switch(Some(arg), Some(false), false);
                                    s.start_async();
                                }
                                state.entries.push(DisplayEntry::Info(format!(
                                    "{} `{arg}`",
                                    ui.switched_model
                                )));
                            }
                        } else {
                            state.start_turn(trimmed, false, cfg, agy_session.as_ref());
                        }
                    }
                    KeyCode::Char(ch) => {
                        if state.input.is_empty() && !state.streaming {
                            match ch {
                                'q' | 'Q' => break 'main_loop,
                                'm' => {
                                    state.open_model_picker();
                                    continue;
                                }
                                'c' => {
                                    run_copy_mode(cfg, false, false, true, Some(&ws));
                                    state
                                        .entries
                                        .push(DisplayEntry::Info(ui.copied_status.to_string()));
                                    continue;
                                }
                                'r' => {
                                    if let Ok((cap_md, _)) =
                                        load_or_build_capsule(cfg, true, Some(&ws))
                                    {
                                        let (sc, _) = redact_text(&cap_md);
                                        state.capsule_words = count_words(&sc);
                                        state.system_prompt =
                                            build_tui_system_prompt(&sc, cfg.lang);
                                        state.safe_capsule = sc;
                                        state.history.clear();
                                        let (_, qp) = read_meta_preview(&cfg.capsule_path);
                                        state.q_preview = qp;
                                        if let Some(ref s) = agy_session {
                                            s.switch(
                                                Some(&state.active_model),
                                                Some(false),
                                                true,
                                            );
                                            s.start_async();
                                        }
                                        state.entries.push(DisplayEntry::Info(format!(
                                            "{} ({}w).",
                                            ui.reloaded_capsule, state.capsule_words
                                        )));
                                    }
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        state.input.push(ch);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    drop(_term_guard);
    state.history.clear();
    state.entries.clear();
    if let Some(s) = agy_session {
        s.close(true, true);
    }
    println!("{}", ui.session_closed);
    0
}

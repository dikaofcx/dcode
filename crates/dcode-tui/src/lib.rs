use anyhow::Result;
use async_trait::async_trait;
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use crossterm::event::{EventStream, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use dcode_core::{AgentEvent, Approval, Approver, Usage};
use futures_util::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::prelude::Stylize;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Wrap};
use ratatui::Terminal;
use std::io::Stdout;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::{watch, Mutex};

mod markdown;
mod mascot;

const COMMANDS: &[(&str, &str)] = &[
    ("/help", "show this list"),
    ("/model <id>", "switch model"),
    ("/models", "list models"),
    ("/sessions", "list sessions"),
    ("/resume <file>", "load session"),
    ("/rename <name>", "rename session"),
    ("/fork <name>", "fork session"),
    ("/rmsession <name>", "delete session"),
    ("/tools", "list tools"),
    ("/todos", "workspace todos"),
    ("/diff", "git diff"),
    ("/status", "git status"),
    ("/search", "search workspace"),
    ("/review", "review diff"),
    ("/test", "run tests"),
    ("/config", "resolved endpoint"),
    ("/clear", "clear context"),
    ("/compact", "shrink context"),
    ("/yes [on|off]", "toggle approvals"),
    ("/deny <tool>", "block tool"),
    ("/allow <tool>", "unblock tool"),
    ("/undo", "restore last snapshot"),
    ("/export [file]", "export transcript"),
    ("/stats", "usage stats"),
    ("/retry", "rerun last prompt"),
    ("/context", "context size"),
    ("/plan [task]", "plan before acting"),
    ("/mcp", "MCP servers"),
    ("/lsp", "LSP servers"),
    ("/plugins", "plugin manifests"),
    ("/skills", "list workflows"),
    ("/skill", "load workflow"),
    ("/memory", "project memory"),
    ("/image", "attach @path.png"),
    ("/web", "web tools"),
    ("/permissions", "permission rules"),
    ("/hooks", "shell hooks"),
    ("/protocol", "protocol/endpoint"),
    ("/cancel", "abort request"),
    ("/saveprompt <n> <text>", "save prompt"),
    ("/prompt <name>", "run saved prompt"),
    ("/harness [file]", "run evals"),
    ("/theme <name>", "dark | mint | rose"),
    ("/quit", "leave"),
];

#[derive(Clone, Copy)]
struct Palette {
    accent: Color,
    user: Color,
    tool: Color,
    error: Color,
    bg: Color,
}

fn palette(name: &str) -> Palette {
    match name.to_ascii_lowercase().as_str() {
        "mint" => Palette {
            accent: Color::LightGreen,
            user: Color::Green,
            tool: Color::Cyan,
            error: Color::Red,
            bg: Color::Rgb(16, 26, 22),
        },
        "rose" => Palette {
            accent: Color::LightMagenta,
            user: Color::Magenta,
            tool: Color::Yellow,
            error: Color::LightRed,
            bg: Color::Rgb(28, 18, 26),
        },
        _ => Palette {
            accent: Color::Rgb(99, 161, 255),
            user: Color::Rgb(112, 205, 255),
            tool: Color::Rgb(104, 226, 190),
            error: Color::Rgb(255, 112, 112),
            bg: Color::Rgb(12, 17, 28),
        },
    }
}

fn normalize_theme_name(name: &str) -> &'static str {
    match name.trim().to_ascii_lowercase().as_str() {
        "mint" => "mint",
        "rose" => "rose",
        _ => "dark",
    }
}

/// Routes approval requests to the UI and waits for the y/n answer.
pub struct TuiApprover {
    events: UnboundedSender<AgentEvent>,
    answers: Mutex<UnboundedReceiver<Approval>>,
}

impl TuiApprover {
    pub fn new(events: UnboundedSender<AgentEvent>, answers: UnboundedReceiver<Approval>) -> Self {
        Self {
            events,
            answers: Mutex::new(answers),
        }
    }
}

#[async_trait]
impl Approver for TuiApprover {
    async fn approve(&self, description: &str) -> bool {
        self.approve_command(description, None).await == Approval::Once
    }

    async fn approve_command(&self, description: &str, key: Option<&str>) -> Approval {
        let _ = self.events.send(AgentEvent::ApprovalRequired {
            description: description.to_string(),
            key: key.map(str::to_string),
        });
        self.answers
            .lock()
            .await
            .recv()
            .await
            .unwrap_or(Approval::Deny)
    }
}

struct App {
    transcript: Vec<Line<'static>>,
    input: String,
    input_cursor: usize,
    history: Vec<String>,
    history_index: usize,
    pending: String,
    pending_lines: Vec<Line<'static>>,
    status: String,
    usage: Usage,
    scroll: usize,
    waiting: Option<String>,
    approval_key: Option<String>,
    busy: bool,
    help: bool,
    quit: bool,
    model: String,
    sessions: Vec<String>,
    workspace: String,
    theme_name: String,
    show_sidebar: bool,
    welcome: bool,
    active_tool: Option<String>,
    animation_frame: usize,
}

enum Trigger {
    Input(Option<Result<crossterm::event::Event, std::io::Error>>),
    Agent(Option<AgentEvent>),
    Tick,
}

const ACTIVITY_FRAMES: [&str; 4] = ["◐", "◓", "◑", "◒"];

fn activity_frame(index: usize) -> &'static str {
    ACTIVITY_FRAMES[index % ACTIVITY_FRAMES.len()]
}

#[allow(clippy::too_many_arguments)]
pub async fn run(
    mut events: UnboundedReceiver<AgentEvent>,
    commands: UnboundedSender<String>,
    approvals: UnboundedSender<Approval>,
    cancel: watch::Sender<bool>,
    model: String,
    sessions: Vec<String>,
    workspace: String,
    theme: String,
) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    if let Err(error) = execute!(stdout, EnterAlternateScreen, EnableBracketedPaste) {
        let _ = execute!(stdout, DisableBracketedPaste, LeaveAlternateScreen);
        let _ = disable_raw_mode();
        return Err(error.into());
    }
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = match Terminal::new(backend) {
        Ok(terminal) => terminal,
        Err(error) => {
            let mut stdout = std::io::stdout();
            let _ = execute!(stdout, DisableBracketedPaste, LeaveAlternateScreen);
            let _ = disable_raw_mode();
            return Err(error.into());
        }
    };
    let result = ui_loop(
        &mut terminal,
        &mut events,
        commands,
        approvals,
        cancel,
        model,
        sessions,
        workspace,
        theme,
    )
    .await;

    let raw_mode = disable_raw_mode().map_err(anyhow::Error::from);
    let paste_mode =
        execute!(terminal.backend_mut(), DisableBracketedPaste).map_err(anyhow::Error::from);
    let alternate_screen =
        execute!(terminal.backend_mut(), LeaveAlternateScreen).map_err(anyhow::Error::from);
    let cursor = terminal.show_cursor().map_err(anyhow::Error::from);
    let restore = raw_mode.and(paste_mode).and(alternate_screen).and(cursor);
    result.and(restore)
}

#[allow(clippy::too_many_arguments)]
async fn ui_loop(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    events: &mut UnboundedReceiver<AgentEvent>,
    commands: UnboundedSender<String>,
    approvals: UnboundedSender<Approval>,
    cancel: watch::Sender<bool>,
    model: String,
    sessions: Vec<String>,
    workspace: String,
    theme: String,
) -> Result<()> {
    let mut welcome = mascot::lines();
    welcome.push(styled(
        "dcode · / commands · F1 help",
        Color::DarkGray,
        Modifier::empty(),
    ));
    let mut app = App {
        transcript: welcome,
        input: String::new(),
        input_cursor: 0,
        history: Vec::new(),
        history_index: 0,
        pending: String::new(),
        pending_lines: Vec::new(),
        status: "ready".into(),
        usage: Usage::default(),
        scroll: 0,
        waiting: None,
        approval_key: None,
        busy: false,
        help: false,
        quit: false,
        model,
        sessions,
        workspace,
        theme_name: normalize_theme_name(&theme).into(),
        show_sidebar: false,
        welcome: true,
        active_tool: None,
        animation_frame: 0,
    };
    let mut input_events = EventStream::new();
    let mut animation = tokio::time::interval(std::time::Duration::from_millis(140));
    animation.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let reduced_motion = std::env::var_os("DCODE_REDUCE_MOTION").is_some();

    while !app.quit {
        terminal.draw(|frame| view(&mut app, frame))?;
        let animating = app.busy && !reduced_motion;
        let trigger = tokio::select! {
            event = input_events.next() => Trigger::Input(event),
            event = events.recv() => Trigger::Agent(event),
            _ = async {
                if animating {
                    animation.tick().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => Trigger::Tick,
        };
        match trigger {
            Trigger::Input(Some(Ok(crossterm::event::Event::Key(key)))) => {
                if key.kind != KeyEventKind::Release {
                    handle_key(&mut app, key, &commands, &approvals, &cancel);
                }
            }
            Trigger::Input(Some(Ok(crossterm::event::Event::Paste(text)))) => {
                handle_paste(&mut app, &text);
            }
            Trigger::Input(Some(Ok(_))) => {}
            Trigger::Input(Some(Err(_))) => break,
            Trigger::Input(None) => break,
            Trigger::Agent(Some(event)) => {
                handle_agent_event(&mut app, event);
                // Coalesce burst deltas into one frame.
                while let Ok(event) = events.try_recv() {
                    handle_agent_event(&mut app, event);
                }
            }
            Trigger::Agent(None) => break,
            Trigger::Tick => app.animation_frame = app.animation_frame.wrapping_add(1),
        }
    }
    Ok(())
}

fn view(app: &mut App, frame: &mut ratatui::Frame) {
    let theme = palette(&app.theme_name);
    let composer_height = if app.waiting.is_some() {
        3
    } else {
        (app.input.matches('\n').count() as u16 + 2).min(5)
    };
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(composer_height),
        Constraint::Length(1),
    ])
    .split(frame.area());

    // Keep project, model, context, and run state visible without opening the sidebar.
    let short_model = shorten_model(&app.model);
    let pct = context_pct(&app.usage);
    let project = app
        .workspace
        .trim_end_matches(std::path::MAIN_SEPARATOR)
        .rsplit(std::path::MAIN_SEPARATOR)
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("workspace");
    let state = if app.busy {
        format!("{} {}", activity_frame(app.animation_frame), app.status)
    } else {
        "ready".to_string()
    };
    let header = vec![
        Span::styled(" D ", Style::new().fg(theme.accent).bold()),
        Span::styled(
            format!("{project} · {short_model}"),
            Style::new().fg(Color::Gray),
        ),
        Span::styled(format!(" · ctx {pct}%"), Style::new().fg(Color::DarkGray)),
        Span::styled(
            format!(" · {state} "),
            Style::new().fg(if app.busy { Color::Yellow } else { theme.tool }),
        ),
    ];
    frame.render_widget(Paragraph::new(Line::from(header)), rows[0]);

    let show_sidebar = app.show_sidebar && frame.area().width >= 72;
    let body_chunks = if show_sidebar {
        Layout::horizontal([Constraint::Length(26), Constraint::Min(1)]).split(rows[1])
    } else {
        Layout::horizontal([Constraint::Length(0), Constraint::Min(1)]).split(rows[1])
    };

    if show_sidebar {
        render_sidebar(app, frame, body_chunks[0], theme);
    }

    let mut lines = app.transcript.clone();
    if app.busy && app.pending_lines.is_empty() {
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {} ", activity_frame(app.animation_frame)),
                Style::new().fg(theme.accent).bold(),
            ),
            Span::styled(app.status.clone(), Style::new().fg(Color::Gray)),
        ]));
    }
    if !app.pending_lines.is_empty() {
        lines.extend(app.pending_lines.iter().cloned());
    }
    let transcript_area = centered_rect(body_chunks[1], 112);
    let text_width = transcript_area.width.saturating_sub(2).max(1) as usize;
    let total_rows: usize = lines
        .iter()
        .map(|line| line.width().max(1).div_ceil(text_width))
        .sum();
    let scroll = scroll_offset(total_rows, transcript_area.height, app.scroll);
    let body = Paragraph::new(lines)
        .block(Block::new().padding(Padding::new(1, 1, 0, 0)))
        .wrap(Wrap { trim: false })
        .scroll((scroll, 0));
    frame.render_widget(body, transcript_area);

    if app.input.starts_with('/') && !app.input.contains(char::is_whitespace) {
        render_suggestions(app, frame, transcript_area, theme);
    }
    if app.help {
        render_help(frame, transcript_area, theme);
    }

    let composer_area = centered_rect(rows[2], 112);
    let (composer_lines, composer_label, composer_color) = match &app.waiting {
        Some(description) => (
            vec![
                Line::from(Span::styled(
                    "  y allow once  ·  a always  ·  n deny",
                    Style::new().fg(Color::Yellow).bold(),
                )),
                Line::from(Span::styled(
                    truncate(description, composer_area.width.saturating_sub(4) as usize),
                    Style::new().fg(Color::Gray),
                )),
            ],
            " APPROVAL REQUIRED ".to_string(),
            Color::Yellow,
        ),
        None => (
            render_input(app, theme),
            if app.busy {
                format!(
                    " {} {} · Enter waits · Ctrl+C cancels ",
                    activity_frame(app.animation_frame),
                    truncate(&app.status, 28)
                )
            } else {
                " MESSAGE · Enter send · Shift+Enter newline · / commands ".to_string()
            },
            theme.accent,
        ),
    };
    let composer = Paragraph::new(composer_lines)
        .block(
            Block::default()
                .borders(Borders::TOP)
                .border_style(Style::new().fg(composer_color))
                .title(Span::styled(
                    composer_label,
                    Style::new().fg(composer_color).bold(),
                ))
                .padding(Padding::new(1, 1, 0, 0)),
        )
        .wrap(Wrap { trim: false });
    frame.render_widget(composer, composer_area);

    let mut footer = vec![
        Span::styled(
            format!(" {} ", app.status),
            Style::new().fg(theme.accent).bold(),
        ),
        Span::styled(
            format!(
                "{} · calls {} · {} · {} ",
                app.usage.total_tokens(),
                app.usage.calls,
                if app.scroll == 0 {
                    "live"
                } else {
                    "scrollback"
                },
                app.theme_name,
            ),
            Style::new().fg(Color::DarkGray),
        ),
    ];
    if let Some(tool) = &app.active_tool {
        footer.push(Span::styled(
            format!(" · {tool}"),
            Style::new().fg(theme.tool),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(footer)), rows[3]);
}

fn centered_rect(area: Rect, max_width: u16) -> Rect {
    let width = area.width.min(max_width);
    Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y,
        width,
        height: area.height,
    }
}

fn render_input(app: &App, theme: Palette) -> Vec<Line<'static>> {
    let cursor_prefix = &app.input[..app.input_cursor.min(app.input.len())];
    let cursor_line = cursor_prefix.matches('\n').count();
    let cursor_column = cursor_prefix
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .chars()
        .count();
    let input_lines: Vec<&str> = app.input.split('\n').collect();
    let first_visible = cursor_line.saturating_sub(3);
    let last_visible = (first_visible + 4).min(input_lines.len());
    app.input
        .split('\n')
        .enumerate()
        .skip(first_visible)
        .take(last_visible - first_visible)
        .map(|(line_index, text)| {
            let mut spans = vec![Span::styled(
                if line_index == 0 {
                    "❯ "
                } else if line_index == first_visible && first_visible > 0 {
                    "⋯ "
                } else {
                    "  "
                },
                Style::new()
                    .fg(if line_index == first_visible && first_visible > 0 {
                        Color::DarkGray
                    } else {
                        theme.accent
                    })
                    .bold(),
            )];
            for (column, ch) in text.chars().enumerate() {
                if line_index == cursor_line && column == cursor_column {
                    spans.push(Span::styled(" ", Style::new().bg(theme.accent)));
                }
                spans.push(Span::styled(ch.to_string(), Style::new().fg(Color::White)));
            }
            if line_index == cursor_line && cursor_column >= text.chars().count() {
                spans.push(Span::styled(" ", Style::new().bg(theme.accent)));
            }
            Line::from(spans)
        })
        .collect()
}

fn render_sidebar(app: &App, frame: &mut ratatui::Frame, area: Rect, theme: Palette) {
    let mut lines = vec![
        Line::from(Span::styled(
            " workspace ",
            Style::new().fg(Color::Black).bg(theme.accent).bold(),
        )),
        styled(
            &truncate(&app.workspace, 26),
            Color::Gray,
            Modifier::empty(),
        ),
        Line::from(""),
        styled(" sessions ", theme.accent, Modifier::BOLD),
    ];
    if app.sessions.is_empty() {
        lines.push(styled("  none yet", Color::DarkGray, Modifier::empty()));
    } else {
        for session in app.sessions.iter().take(6) {
            lines.push(styled(
                &format!("  · {}", short_session(session)),
                Color::Gray,
                Modifier::empty(),
            ));
        }
    }
    lines.push(Line::from(""));
    lines.push(styled(" tools  57 ", theme.accent, Modifier::BOLD));
    lines.push(styled(
        &format!(" model  {}", truncate(&shorten_model(&app.model), 24)),
        Color::Gray,
        Modifier::empty(),
    ));
    lines.push(styled(
        &format!(
            " usage  {} tok · {} calls",
            app.usage.total_tokens(),
            app.usage.calls
        ),
        Color::Gray,
        Modifier::empty(),
    ));
    lines.push(styled(
        &format!(" theme  {}", app.theme_name),
        Color::Gray,
        Modifier::empty(),
    ));
    lines.push(Line::from(""));
    lines.push(styled(" keys ", theme.accent, Modifier::BOLD));
    lines.push(styled(
        "  ⏎ send   y/n allow",
        Color::DarkGray,
        Modifier::empty(),
    ));
    lines.push(styled(
        "  ↑↓ history · PgUp scroll",
        Color::DarkGray,
        Modifier::empty(),
    ));
    lines.push(styled(
        "  Ctrl+C cancel/quit",
        Color::DarkGray,
        Modifier::empty(),
    ));
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::new().bg(theme.bg))
            .block(
                ratatui::widgets::Block::new()
                    .borders(ratatui::widgets::Borders::RIGHT)
                    .border_style(Style::new().fg(Color::DarkGray)),
            ),
        area,
    );
}

fn render_suggestions(app: &App, frame: &mut ratatui::Frame, area: Rect, theme: Palette) {
    let matches = matching_commands(&app.input);
    if matches.is_empty() {
        return;
    }
    let height = matches.len() as u16 + 1;
    let top = area.bottom().saturating_sub(height);
    let popup = Rect {
        x: area.x,
        y: top,
        width: area.width,
        height,
    };
    let mut lines = vec![styled(
        " slash commands · Tab completes ",
        theme.accent,
        Modifier::BOLD,
    )];
    for (name, hint) in matches {
        lines.push(Line::from(vec![
            Span::styled(format!("  {name:<18}"), Style::new().fg(theme.tool)),
            Span::styled(*hint, Style::new().fg(Color::Gray)),
        ]));
    }
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(Color::Rgb(24, 24, 30))),
        popup,
    );
}

fn matching_commands(input: &str) -> Vec<&'static (&'static str, &'static str)> {
    COMMANDS
        .iter()
        .filter(|(name, _)| name.starts_with(input))
        .take(4)
        .collect()
}

fn render_help(frame: &mut ratatui::Frame, area: Rect, theme: Palette) {
    let mut lines = vec![styled(" dcode help ", theme.accent, Modifier::BOLD)];
    let half = COMMANDS.len().div_ceil(2);
    for (i, (name, hint)) in COMMANDS.iter().take(half).enumerate() {
        let mut spans = vec![
            Span::styled(format!("  {name:<18}"), Style::new().fg(theme.tool)),
            Span::styled(format!("{hint:<20}"), Style::new().fg(Color::Gray)),
        ];
        if let Some((rname, rhint)) = COMMANDS.get(i + half) {
            spans.push(Span::styled(
                format!(" {rname:<18}"),
                Style::new().fg(theme.tool),
            ));
            spans.push(Span::styled(*rhint, Style::new().fg(Color::Gray)));
        }
        lines.push(Line::from(spans));
    }
    lines.push(styled(
        "  Enter send · Shift+Enter newline · ↑↓ history · PgUp/Dn scroll · Tab complete/sidebar",
        Color::DarkGray,
        Modifier::empty(),
    ));
    let height = (lines.len() as u16 + 2).min(area.height);
    let popup = Rect {
        x: area.x,
        y: area.y,
        width: area.width.min(88),
        height,
    };
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::new().bg(Color::Rgb(24, 24, 30)))
            .wrap(Wrap { trim: false }),
        popup,
    );
}

fn previous_char_boundary(text: &str, cursor: usize) -> usize {
    text[..cursor.min(text.len())]
        .char_indices()
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0)
}

fn next_char_boundary(text: &str, cursor: usize) -> usize {
    let cursor = cursor.min(text.len());
    if cursor == text.len() {
        return cursor;
    }
    cursor + text[cursor..].chars().next().map_or(0, char::len_utf8)
}

fn scroll_offset(total_rows: usize, viewport_height: u16, from_bottom: usize) -> u16 {
    total_rows
        .saturating_sub(viewport_height as usize)
        .saturating_sub(from_bottom)
        .min(u16::MAX as usize) as u16
}

fn handle_key(
    app: &mut App,
    key: crossterm::event::KeyEvent,
    commands: &UnboundedSender<String>,
    approvals: &UnboundedSender<Approval>,
    cancel: &watch::Sender<bool>,
) {
    if key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('d'))
    {
        if app.busy {
            let _ = cancel.send(true);
            app.status = "cancelling…".into();
        } else {
            app.quit = true;
        }
        return;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('l') {
        app.transcript.clear();
        app.welcome = false;
        return;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char('a') => {
                app.input_cursor = 0;
                return;
            }
            KeyCode::Char('e') => {
                app.input_cursor = app.input.len();
                return;
            }
            KeyCode::Char('u') => {
                app.input.clear();
                app.input_cursor = 0;
                return;
            }
            _ => {}
        }
    }
    match key.code {
        KeyCode::Esc => {
            if app.help {
                app.help = false;
            } else if app.busy {
                let _ = cancel.send(true);
                app.status = "cancelling…".into();
            } else if !app.input.is_empty() {
                app.input.clear();
                app.input_cursor = 0;
            } else {
                app.quit = true;
            }
        }
        KeyCode::F(1) => app.help = !app.help,
        KeyCode::Tab => {
            if app.input.starts_with('/') && !app.input.contains(char::is_whitespace) {
                if let Some((name, _)) = matching_commands(&app.input).first() {
                    app.input = format!("{name} ");
                    app.input_cursor = app.input.len();
                } else {
                    app.show_sidebar = !app.show_sidebar;
                }
            } else {
                app.show_sidebar = !app.show_sidebar;
            }
        }
        KeyCode::Up if key.modifiers.contains(KeyModifiers::SHIFT) => {
            app.scroll = app.scroll.saturating_add(12);
        }
        KeyCode::Down if key.modifiers.contains(KeyModifiers::SHIFT) => {
            app.scroll = app.scroll.saturating_sub(12);
        }
        KeyCode::PageUp => app.scroll = app.scroll.saturating_add(12),
        KeyCode::PageDown => app.scroll = app.scroll.saturating_sub(12),
        KeyCode::Up
            if app.history_index > 0
                && (app.input.is_empty() || app.history_index < app.history.len()) =>
        {
            app.history_index -= 1;
            app.input = app.history[app.history_index].clone();
            app.input_cursor = app.input.len();
        }
        KeyCode::Up => app.scroll = app.scroll.saturating_add(3),
        KeyCode::Down if app.history_index < app.history.len() => {
            app.history_index += 1;
            app.input = app
                .history
                .get(app.history_index)
                .cloned()
                .unwrap_or_default();
            app.input_cursor = app.input.len();
        }
        KeyCode::Down => app.scroll = app.scroll.saturating_sub(3),
        KeyCode::Left => app.input_cursor = previous_char_boundary(&app.input, app.input_cursor),
        KeyCode::Right => app.input_cursor = next_char_boundary(&app.input, app.input_cursor),
        KeyCode::Home => {
            app.input_cursor = app.input[..app.input_cursor]
                .rfind('\n')
                .map_or(0, |index| index + 1);
        }
        KeyCode::End => {
            let rest = &app.input[app.input_cursor..];
            app.input_cursor += rest.find('\n').unwrap_or(rest.len());
        }
        KeyCode::Enter => {
            if key.modifiers.contains(KeyModifiers::SHIFT)
                || key.modifiers.contains(KeyModifiers::ALT)
            {
                if app.waiting.is_none() {
                    insert_input(app, "\n");
                }
                return;
            }
            if app.waiting.is_some() || app.busy || app.input.trim().is_empty() {
                return;
            }
            let prompt = app.input.clone();
            if matches!(prompt.trim(), "/quit" | "/exit") {
                app.quit = true;
                return;
            }
            if prompt.trim() == "/clear" {
                app.transcript.clear();
                app.welcome = false;
            }
            if app.welcome {
                app.transcript.clear();
                app.welcome = false;
            }
            if app.history.last() != Some(&prompt) {
                app.history.push(prompt.clone());
            }
            app.history_index = app.history.len();
            let theme = palette(&app.theme_name);
            app.transcript.extend(render_user_message(&prompt, theme));
            app.input.clear();
            app.input_cursor = 0;
            app.scroll = 0;
            app.busy = true;
            app.status = "working".into();
            if commands.send(prompt).is_err() {
                app.busy = false;
                app.status = "command channel closed".into();
            }
        }
        KeyCode::Backspace => {
            let previous = previous_char_boundary(&app.input, app.input_cursor);
            if previous < app.input_cursor {
                app.input.replace_range(previous..app.input_cursor, "");
                app.input_cursor = previous;
            }
        }
        KeyCode::Delete => {
            let next = next_char_boundary(&app.input, app.input_cursor);
            if next > app.input_cursor {
                app.input.replace_range(app.input_cursor..next, "");
            }
        }
        KeyCode::Char('y' | 'Y') if app.waiting.is_some() => {
            let _ = approvals.send(Approval::Once);
            app.waiting = None;
            app.approval_key = None;
        }
        KeyCode::Char('a' | 'A') if app.waiting.is_some() => {
            let key = app.approval_key.clone().unwrap_or_else(|| "*".into());
            let _ = approvals.send(Approval::Always(key));
            app.waiting = None;
            app.approval_key = None;
        }
        KeyCode::Char('n' | 'N') if app.waiting.is_some() => {
            let _ = approvals.send(Approval::Deny);
            app.waiting = None;
            app.approval_key = None;
        }
        KeyCode::Char(c)
            if !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT)
                && app.waiting.is_none() =>
        {
            insert_input(app, &c.to_string());
        }
        _ => {}
    }
}

const MAX_PASTE_BYTES: usize = 1_048_576;

fn insert_input(app: &mut App, text: &str) {
    if app.input.len().saturating_add(text.len()) > MAX_PASTE_BYTES {
        app.status = "input limit reached · 1 MiB".into();
        return;
    }
    app.input.insert_str(app.input_cursor, text);
    app.input_cursor += text.len();
}

fn normalize_paste(text: &str) -> (String, bool) {
    let mut normalized = String::with_capacity(text.len().min(MAX_PASTE_BYTES));
    let mut chars = text.chars().peekable();
    let mut truncated = false;
    while let Some(ch) = chars.next() {
        let segment = match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                "\n"
            }
            '\n' => "\n",
            '\t' => "    ",
            control if control.is_control() => continue,
            printable => {
                let mut encoded = [0; 4];
                let segment = printable.encode_utf8(&mut encoded);
                if normalized.len() + segment.len() > MAX_PASTE_BYTES {
                    truncated = true;
                    break;
                }
                normalized.push_str(segment);
                continue;
            }
        };
        if normalized.len() + segment.len() > MAX_PASTE_BYTES {
            truncated = true;
            break;
        }
        normalized.push_str(segment);
    }
    (normalized, truncated)
}

fn handle_paste(app: &mut App, text: &str) {
    if app.waiting.is_some() {
        return;
    }
    let (mut paste, mut truncated) = normalize_paste(text);
    let available = MAX_PASTE_BYTES.saturating_sub(app.input.len());
    let mut accepted = 0;
    for (offset, ch) in paste.char_indices() {
        let end = offset + ch.len_utf8();
        if end > available {
            break;
        }
        accepted = end;
    }
    if accepted < paste.len() {
        paste.truncate(accepted);
        truncated = true;
    }
    app.input.insert_str(app.input_cursor, &paste);
    app.input_cursor += paste.len();
    if truncated {
        app.status = "paste capped · 1 MiB total input".into();
    }
}

fn handle_agent_event(app: &mut App, event: AgentEvent) {
    let theme = palette(&app.theme_name);
    match event {
        AgentEvent::Delta(text) => {
            app.pending.push_str(&text);
            app.pending_lines = render_assistant(&app.pending, theme);
        }
        AgentEvent::Step(step) => app.status = format!("step {step}"),
        AgentEvent::ToolStart { name, args: _ } => {
            flush_pending(app);
            app.active_tool = Some(name.clone());
            app.status = format!("running {name}");
            app.transcript.push(Line::from(vec![
                Span::styled("  ◇ ", Style::new().fg(theme.accent).bold()),
                Span::styled("running ", Style::new().fg(Color::DarkGray)),
                Span::styled(name, Style::new().fg(theme.tool).bold()),
            ]));
        }
        AgentEvent::ToolEnd { name, output, ok } => {
            app.active_tool = None;
            let color = if ok { theme.accent } else { theme.error };
            let glyph = if ok { "✓" } else { "✗" };
            app.status = if ok {
                format!("{name} done")
            } else {
                format!("{name} failed")
            };
            app.transcript.push(styled(
                &format!("    {glyph} {name}"),
                color,
                Modifier::BOLD,
            ));
            let output = output.trim();
            let output_lines: Vec<&str> = output.lines().collect();
            for line in output_lines.iter().take(3) {
                app.transcript.push(styled(
                    &format!("      │ {}", truncate(line, 120)),
                    if ok { Color::Gray } else { theme.error },
                    Modifier::empty(),
                ));
            }
            if output_lines.len() > 3 || output_lines.iter().any(|line| line.chars().count() > 120)
            {
                app.transcript.push(styled(
                    &format!(
                        "      … preview clipped · {} chars total",
                        output.chars().count()
                    ),
                    Color::DarkGray,
                    Modifier::empty(),
                ));
            }
        }
        AgentEvent::ApprovalRequired { description, key } => {
            app.waiting = Some(description);
            app.approval_key = key;
            app.status = "approval needed · y/n/a".into();
        }
        AgentEvent::Usage(usage) => app.usage = usage,
        AgentEvent::Notice(message) => {
            flush_pending(app);
            for line in markdown::render(&message) {
                app.transcript.push(line);
            }
            if !app.busy {
                app.status = "ready".into();
            }
        }
        AgentEvent::ModelChanged(model) => {
            app.model = model;
            app.status = "model switched".into();
        }
        AgentEvent::Theme(name) => {
            app.theme_name = name;
            app.status = "theme switched".into();
        }
        AgentEvent::Done(_) => {
            app.busy = false;
            app.active_tool = None;
            flush_pending(app);
            app.status = "ready".into();
        }
        AgentEvent::Error(message) => {
            app.busy = false;
            app.active_tool = None;
            flush_pending(app);
            app.transcript.push(styled(
                &format!("error: {message}"),
                theme.error,
                Modifier::empty(),
            ));
            app.status = "error".into();
        }
    }
    if app.transcript.len() > 800 {
        let excess = app.transcript.len() - 800;
        app.transcript.drain(..excess);
    }
}

fn flush_pending(app: &mut App) {
    if !app.pending.is_empty() {
        app.pending.clear();
        app.transcript.append(&mut app.pending_lines);
    }
}

fn render_assistant(text: &str, theme: Palette) -> Vec<Line<'static>> {
    let mut out = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  DCODE ", Style::new().fg(theme.accent).bold()),
            Span::styled("· response", Style::new().fg(Color::DarkGray)),
        ]),
    ];
    for line in markdown::render(text) {
        let mut spans = vec![Span::styled("  │ ", Style::new().fg(Color::DarkGray))];
        spans.extend(line.spans);
        out.push(Line::from(spans));
    }
    out
}

fn render_user_message(prompt: &str, theme: Palette) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  YOU ", Style::new().fg(theme.user).bold()),
            Span::styled("· request", Style::new().fg(Color::DarkGray)),
        ]),
    ];
    for text in prompt.split('\n') {
        lines.push(Line::from(vec![
            Span::styled("  │ ", Style::new().fg(theme.user)),
            Span::styled(text.to_string(), Style::new().fg(Color::Rgb(222, 231, 244))),
        ]));
    }
    lines
}

fn styled(text: &str, color: Color, modifier: Modifier) -> Line<'static> {
    Line::from(Span::styled(
        text.to_string(),
        Style::new().fg(color).add_modifier(modifier),
    ))
}

fn shorten_model(model: &str) -> String {
    let mut parts: Vec<&str> = model.split('/').collect();
    if parts.len() > 2 {
        parts = parts[parts.len() - 2..].to_vec();
    }
    parts.join("/")
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{head}…")
}

fn short_session(name: &str) -> String {
    let stem = name.trim_end_matches(".json");
    if stem.chars().count() <= 10 {
        return stem.to_string();
    }
    format!("{}…", stem.chars().take(8).collect::<String>())
}

fn context_pct(usage: &Usage) -> u16 {
    let total = usage.total_tokens();
    ((total as f64 / 128_000.0) * 100.0).clamp(0.0, 100.0) as u16
}

#[cfg(test)]
mod tests {
    use super::{
        activity_frame, context_pct, handle_agent_event, handle_key, handle_paste,
        matching_commands, next_char_boundary, normalize_theme_name, previous_char_boundary,
        scroll_offset, short_session, view, App, MAX_PASTE_BYTES,
    };
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use dcode_core::{AgentEvent, Usage};
    use ratatui::backend::TestBackend;
    use ratatui::text::Line;
    use ratatui::Terminal;
    use tokio::sync::{mpsc, watch};

    fn sample_app() -> App {
        App {
            transcript: vec![Line::from("dcode terminal render smoke test")],
            input: "review this change\nand run the relevant tests".into(),
            input_cursor: 45,
            history: vec!["first prompt".into()],
            history_index: 1,
            pending: String::new(),
            pending_lines: Vec::new(),
            status: "working".into(),
            usage: Usage::default(),
            scroll: 0,
            waiting: None,
            approval_key: None,
            busy: true,
            help: false,
            quit: false,
            model: "openai/gpt-4o-mini".into(),
            sessions: vec!["recent-session.json".into()],
            workspace: "/workspace/dcode".into(),
            theme_name: "dark".into(),
            show_sidebar: true,
            welcome: false,
            active_tool: Some("run_tests".into()),
            animation_frame: 0,
        }
    }

    #[test]
    fn cursor_moves_by_unicode_character_not_byte() {
        let text = "a🌱b";
        assert_eq!(previous_char_boundary(text, 5), 1);
        assert_eq!(next_char_boundary(text, 1), 5);
        assert_eq!(next_char_boundary(text, 5), 6);
    }

    #[test]
    fn activity_indicator_has_multiple_frames_for_live_state() {
        assert_ne!(activity_frame(0), activity_frame(1));
        assert_eq!(activity_frame(0), activity_frame(4));
    }

    #[test]
    fn configured_theme_is_normalized_and_unknown_values_fall_back_to_dark() {
        assert_eq!(normalize_theme_name("mint"), "mint");
        assert_eq!(normalize_theme_name(" ROSE "), "rose");
        assert_eq!(normalize_theme_name("unknown"), "dark");
    }

    #[test]
    fn bracketed_paste_normalizes_newlines_and_inserts_unicode_at_cursor() {
        let mut app = sample_app();
        app.input = "leftRIGHT".into();
        app.input_cursor = 4;
        handle_paste(&mut app, "café\r\n漢\rX\u{1b}Y");

        assert_eq!(app.input, "leftcafé\n漢\nXYRIGHT");
        assert_eq!(app.input_cursor, "leftcafé\n漢\nXY".len());
    }

    #[test]
    fn long_unicode_paste_is_preserved_without_truncation() {
        let mut app = sample_app();
        app.input.clear();
        app.input_cursor = 0;
        let pasted = "界🌱café".repeat(2_000);
        handle_paste(&mut app, &pasted);

        assert_eq!(app.input, pasted);
        assert_eq!(app.input_cursor, app.input.len());
        assert_eq!(app.status, "working");
    }

    #[test]
    fn paste_limit_applies_to_total_draft_and_preserves_utf8_boundaries() {
        let mut app = sample_app();
        app.input = "x".repeat(MAX_PASTE_BYTES - 1);
        app.input_cursor = app.input.len();
        handle_paste(&mut app, "🌱");
        assert_eq!(app.input.len(), MAX_PASTE_BYTES - 1);
        assert_eq!(app.input_cursor, app.input.len());
        assert!(app.input.is_char_boundary(app.input_cursor));
        assert!(app.status.contains("1 MiB total input"));

        app.input.clear();
        app.input_cursor = 0;
        handle_paste(&mut app, &"a".repeat(MAX_PASTE_BYTES + 1));
        assert_eq!(app.input.len(), MAX_PASTE_BYTES);
        assert!(app.status.contains("1 MiB total input"));
    }

    #[test]
    fn session_labels_truncate_without_splitting_unicode() {
        assert_eq!(short_session("短い-session.json"), "短い-session");
        assert_eq!(
            short_session("にほんごのながい-session.json"),
            "にほんごのながい…"
        );
    }

    #[test]
    fn context_percent_handles_saturated_usage_totals() {
        let usage = Usage {
            prompt_tokens: u64::MAX,
            completion_tokens: u64::MAX,
            ..Usage::default()
        };
        assert_eq!(context_pct(&usage), 100);
    }

    #[test]
    fn transcript_follows_bottom_and_clamps_scrollback() {
        assert_eq!(scroll_offset(100, 20, 0), 80);
        assert_eq!(scroll_offset(100, 20, 3), 77);
        assert_eq!(scroll_offset(100, 20, usize::MAX), 0);
        assert_eq!(scroll_offset(8, 20, 0), 0);
    }

    #[test]
    fn view_renders_at_narrow_normal_and_wide_terminal_sizes() {
        let mut app = sample_app();
        for (width, height) in [(44, 14), (80, 24), (144, 40)] {
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal.draw(|frame| view(&mut app, frame)).unwrap();
        }
        app.waiting = Some("run a command that edits files?".into());
        let mut terminal = Terminal::new(TestBackend::new(48, 14)).unwrap();
        terminal.draw(|frame| view(&mut app, frame)).unwrap();
    }

    #[test]
    fn notice_does_not_mark_an_active_run_as_ready() {
        let mut app = sample_app();
        handle_agent_event(&mut app, AgentEvent::Notice("still working".into()));
        assert!(app.busy);
        assert_eq!(app.active_tool.as_deref(), Some("run_tests"));
        assert_eq!(app.status, "working");
    }

    #[test]
    fn slash_completion_matches_the_typed_prefix_including_slash() {
        assert_eq!(matching_commands("/mod")[0].0, "/model <id>");
        assert!(matching_commands("/zz").is_empty());
        assert!(matching_commands("/mod x").is_empty());
    }

    #[test]
    fn escape_cancels_active_generation_before_clearing_draft() {
        let mut app = sample_app();
        app.input = "keep this draft".into();
        let (commands, _command_rx) = mpsc::unbounded_channel();
        let (approvals, _approval_rx) = mpsc::unbounded_channel();
        let (cancel, cancel_rx) = watch::channel(false);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &commands,
            &approvals,
            &cancel,
        );
        assert!(*cancel_rx.borrow());
        assert_eq!(app.input, "keep this draft");
        assert!(app.busy);

        app.busy = false;
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &commands,
            &approvals,
            &cancel,
        );
        assert!(app.input.is_empty());
        assert!(!app.quit);
    }

    #[test]
    fn typed_input_cannot_exceed_the_one_mib_draft_limit() {
        let mut app = sample_app();
        app.input = "x".repeat(MAX_PASTE_BYTES);
        app.input_cursor = app.input.len();
        let (commands, _command_rx) = mpsc::unbounded_channel();
        let (approvals, _approval_rx) = mpsc::unbounded_channel();
        let (cancel, _cancel_rx) = watch::channel(false);
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
            &commands,
            &approvals,
            &cancel,
        );
        assert_eq!(app.input.len(), MAX_PASTE_BYTES);
        assert!(app.status.contains("input limit"));
    }
}

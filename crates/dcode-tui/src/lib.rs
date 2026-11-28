use anyhow::Result;
use async_trait::async_trait;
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
use ratatui::widgets::{Block, Clear, Padding, Paragraph, Wrap};
use ratatui::Terminal;
use std::io::Stdout;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::{watch, Mutex};

mod markdown;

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
            accent: Color::LightCyan,
            user: Color::Green,
            tool: Color::Blue,
            error: Color::Red,
            bg: Color::Rgb(20, 20, 26),
        },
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
}

enum Trigger {
    Input(Option<Result<crossterm::event::Event, std::io::Error>>),
    Agent(Option<AgentEvent>),
}

pub async fn run(
    mut events: UnboundedReceiver<AgentEvent>,
    commands: UnboundedSender<String>,
    approvals: UnboundedSender<Approval>,
    cancel: watch::Sender<bool>,
    model: String,
    sessions: Vec<String>,
    workspace: String,
) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    let result = ui_loop(
        &mut terminal,
        &mut events,
        commands,
        approvals,
        cancel,
        model,
        sessions,
        workspace,
    )
    .await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    result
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
) -> Result<()> {
    let mut app = App {
        transcript: vec![styled(
            "dcode · / commands · F1 help",
            Color::DarkGray,
            Modifier::empty(),
        )],
        input: String::new(),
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
        theme_name: "dark".into(),
        show_sidebar: false,
    };
    let mut input_events = EventStream::new();

    while !app.quit {
        terminal.draw(|frame| view(&app, frame))?;
        let trigger = tokio::select! {
            event = input_events.next() => Trigger::Input(event),
            event = events.recv() => Trigger::Agent(event),
        };
        match trigger {
            Trigger::Input(Some(Ok(crossterm::event::Event::Key(key)))) => {
                if key.kind != KeyEventKind::Release {
                    handle_key(&mut app, key, &commands, &approvals, &cancel);
                }
            }
            Trigger::Input(Some(Ok(_))) => {}
            Trigger::Input(Some(Err(_))) => app.status = "input error".into(),
            Trigger::Input(None) => break,
            Trigger::Agent(Some(event)) => {
                handle_agent_event(&mut app, event);
                // Coalesce burst deltas into one frame.
                while let Ok(event) = events.try_recv() {
                    handle_agent_event(&mut app, event);
                }
            }
            Trigger::Agent(None) => app.status = "agent stopped".into(),
        }
    }
    Ok(())
}

fn view(app: &App, frame: &mut ratatui::Frame) {
    let theme = palette(&app.theme_name);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(frame.area());

    // Powerline-ish header: no boxes, just colored segments.
    let short_model = shorten_model(&app.model);
    let pct = context_pct(&app.usage);
    let header = Paragraph::new(Line::from(vec![
        segment(" dcode ", Color::Cyan),
        segment(&format!(" {short_model} "), Color::Blue),
        segment(&format!(" ctx {pct}% "), Color::Green),
    ]));
    frame.render_widget(header, rows[0]);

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
    if !app.pending_lines.is_empty() {
        lines.extend(app.pending_lines.iter().cloned());
    }
    let transcript_area = body_chunks[1];
    let body = Paragraph::new(lines)
        .block(Block::new().padding(Padding::new(1, 1, 0, 0)))
        .wrap(Wrap { trim: false })
        .scroll((app.scroll as u16, 0));
    frame.render_widget(body, transcript_area);

    if app.input.starts_with('/') {
        render_suggestions(app, frame, transcript_area, theme);
    }
    if app.help {
        render_help(frame, transcript_area, theme);
    }

    frame.render_widget(
        Paragraph::new(Span::styled(
            "─".repeat(frame.area().width as usize),
            Style::new().fg(Color::DarkGray),
        )),
        rows[2],
    );

    let input_line = match &app.waiting {
        Some(description) => Line::from(vec![
            Span::styled("allow? [y/N/a] ", Style::new().fg(Color::Yellow).bold()),
            Span::styled(description.clone(), Style::new().fg(Color::Gray)),
        ]),
        None => Line::from(vec![
            Span::styled("❯ ", Style::new().fg(theme.accent).bold()),
            Span::styled(app.input.clone(), Style::new().fg(Color::White)),
        ]),
    };
    frame.render_widget(Paragraph::new(input_line), rows[3]);

    let footer = Line::from(vec![
        Span::styled(
            format!(" {} ", app.status),
            Style::new().fg(theme.accent).bold(),
        ),
        Span::styled(
            format!(
                "tokens {}/{} · {} ",
                app.usage.prompt_tokens, app.usage.completion_tokens, app.theme_name
            ),
            Style::new().fg(Color::DarkGray),
        ),
    ]);
    frame.render_widget(Paragraph::new(footer), rows[4]);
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
    lines.push(styled(" tools  46 ", theme.accent, Modifier::BOLD));
    lines.push(styled(
        &format!(" model  {}", truncate(&shorten_model(&app.model), 24)),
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
        "  ↑↓ scroll  F1 help",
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
    let prefix = app.input.trim_start_matches('/');
    let matches: Vec<&(&str, &str)> = COMMANDS
        .iter()
        .filter(|(name, _)| name.starts_with(prefix))
        .take(4)
        .collect();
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
    let mut lines = vec![styled(" commands ", theme.accent, Modifier::BOLD)];
    for (name, _) in matches {
        lines.push(Span::styled(format!("  {name}"), Style::new().fg(theme.tool)).into());
    }
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).style(Style::new().bg(Color::Rgb(24, 24, 30))),
        popup,
    );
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
        "  Enter send · ↑↓ scroll · Tab sidebar · Ctrl+L clear · Ctrl+C cancel/quit",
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
        return;
    }
    match key.code {
        KeyCode::Esc => {
            if app.busy {
                let _ = cancel.send(true);
                app.status = "cancelling…".into();
            } else {
                app.quit = true;
            }
        }
        KeyCode::F(1) => app.help = !app.help,
        KeyCode::Tab => app.show_sidebar = !app.show_sidebar,
        KeyCode::Up => app.scroll = app.scroll.saturating_sub(3),
        KeyCode::Down => app.scroll = app.scroll.saturating_add(3),
        KeyCode::Enter => {
            if app.waiting.is_some() || app.input.trim().is_empty() {
                return;
            }
            let prompt = app.input.clone();
            app.history.push(prompt.clone());
            app.history_index = app.history.len();
            let theme = palette(&app.theme_name);
            app.transcript
                .push(styled(&format!("❯ {prompt}"), theme.user, Modifier::BOLD));
            app.input.clear();
            app.scroll = 0;
            app.busy = true;
            app.status = "working".into();
            let _ = commands.send(prompt);
        }
        KeyCode::Backspace => {
            app.input.pop();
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
            app.input.push(c);
        }
        _ => {}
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
            app.transcript.push(styled(
                &format!("  · {name}"),
                theme.tool,
                Modifier::empty(),
            ));
        }
        AgentEvent::ToolEnd {
            name: _,
            output,
            ok,
        } => {
            let color = if ok { Color::DarkGray } else { theme.error };
            let first = output.lines().next().unwrap_or("");
            let first: String = first.chars().take(48).collect();
            let glyph = if ok { "✓" } else { "✗" };
            app.transcript.push(styled(
                &format!("    {glyph} {first}"),
                color,
                Modifier::empty(),
            ));
        }
        AgentEvent::ApprovalRequired { description, key } => {
            app.waiting = Some(description);
            app.approval_key = key;
            app.status = "approval needed · y/n/a".into();
        }
        AgentEvent::Usage(usage) => app.usage = usage,
        AgentEvent::Notice(message) => {
            app.busy = false;
            flush_pending(app);
            for line in markdown::render(&message) {
                app.transcript.push(line);
            }
            app.status = "ready".into();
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
            flush_pending(app);
            app.status = "ready".into();
        }
        AgentEvent::Error(message) => {
            app.busy = false;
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
    let mut out = vec![Line::from("")];
    for (index, line) in markdown::render(text).into_iter().enumerate() {
        let mut spans = if index == 0 {
            vec![
                Span::styled("dcode ", Style::new().fg(theme.accent).bold()),
                Span::styled("│ ", Style::new().fg(Color::DarkGray)),
            ]
        } else {
            vec![Span::styled("  │ ", Style::new().fg(Color::DarkGray))]
        };
        spans.extend(line.spans);
        out.push(Line::from(spans));
    }
    out
}

fn styled(text: &str, color: Color, modifier: Modifier) -> Line<'static> {
    Line::from(Span::styled(
        text.to_string(),
        Style::new().fg(color).add_modifier(modifier),
    ))
}

fn segment(text: &str, bg: Color) -> Span<'static> {
    Span::styled(
        text.to_string(),
        Style::new().bg(bg).fg(Color::Black).bold(),
    )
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
    if stem.len() <= 10 {
        return stem.to_string();
    }
    format!("{}…", &stem[..8])
}

fn context_pct(usage: &Usage) -> u16 {
    let total = usage.prompt_tokens + usage.completion_tokens;
    ((total as f64 / 128_000.0) * 100.0).clamp(0.0, 100.0) as u16
}

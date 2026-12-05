use std::{path::Path, sync::OnceLock, time::Instant};

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    core::{App, Confirm, Focus, Modal, View},
    providers::Backend,
    themes::Theme,
};

use super::input::{commands, position};

#[derive(Default)]
pub struct Hit {
    pub tabs: Vec<(Rect, &'static str)>,
    pub work: Rect,
    pub input: Rect,
    pub projects: Rect,
    pub sessions: Rect,
    pub files: Rect,
    pub project_start: usize,
    pub session_start: usize,
    pub file_start: usize,
}

pub fn draw(frame: &mut Frame<'_>, app: &App, cursor: usize) -> Hit {
    let area = frame.area();
    let theme = app.theme;
    let mut hit = Hit::default();
    frame.render_widget(
        Block::default().style(Style::new().fg(theme.text).bg(theme.background)),
        area,
    );
    if area.width < 34 || area.height < 12 {
        frame.render_widget(
            Paragraph::new("Resize terminal to at least 34 × 12 cells"),
            area,
        );
        return hit;
    }

    let [header, tabs, content, status, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(7),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    draw_header(frame, header, app);
    draw_tabs(frame, tabs, app, &mut hit);
    let wide = area.width >= 112;
    let show_nav = !app.compact
        && (area.width >= 72 || matches!(app.focus, Focus::Projects | Focus::Sessions));
    let show_work = !app.compact && (wide || app.focus == Focus::Workbench);
    let show_journal = !show_work || wide;
    let (main, work) = if show_work && show_journal {
        let [main, gap, work] = Layout::horizontal([
            Constraint::Fill(5),
            Constraint::Length(1),
            Constraint::Fill(3),
        ])
        .areas(content);
        let _ = gap;
        (main, Some(work))
    } else if show_work {
        (Rect::default(), Some(content))
    } else {
        (content, None)
    };

    if main.width > 0 {
        let main = if show_nav {
            let nav_width = (area.width / 5).clamp(16, 29);
            let [nav, _, main] = Layout::horizontal([
                Constraint::Length(nav_width),
                Constraint::Length(1),
                Constraint::Min(1),
            ])
            .areas(main);
            draw_nav(frame, nav, app, &mut hit);
            main
        } else {
            main
        };
        let composer = main.height.clamp(5, 24) / 4 + 2;
        let [journal, input] =
            Layout::vertical([Constraint::Min(3), Constraint::Length(composer)]).areas(main);
        draw_journal(frame, journal, app);
        hit.input = input;
        let heading = if app.recorder.is_some() {
            format!("● Recording  {} stop", app.key("voice", "F7"))
        } else if app.voice_busy() {
            "Whisper is transcribing".into()
        } else {
            "Task draft".into()
        };
        let body = section(frame, input, &heading, app.focus == Focus::Input, theme);
        draw_editor(
            frame,
            body,
            &app.draft,
            "Describe a task or dictate with Whisper",
            cursor,
            app.focus == Focus::Input && app.modal.is_none(),
            theme,
        );
    } else if show_nav && matches!(app.focus, Focus::Projects | Focus::Sessions) {
        draw_nav(frame, content, app, &mut hit);
    }
    if let Some(work) = work {
        hit.work = work;
        draw_workbench(frame, work, app, cursor, &mut hit);
    }

    let mode = if app.compact { "Compact" } else { "Workbench" };
    let status_text = shorten(&format!(" {}  │  {}", mode, app.status), status.width);
    frame.render_widget(
        Paragraph::new(status_text).style(Style::new().fg(theme.muted)),
        status,
    );
    let shortcuts = format!(
        " {} Commands   {} OpenCode   {} Whisper   F11 Provider   F12 Model   Alt+Enter New line",
        app.key("palette", "F1"),
        app.key("opencode-login", "F3"),
        app.key("voice", "F7")
    );
    frame.render_widget(
        Paragraph::new(shorten(&shortcuts, footer.width))
            .style(Style::new().bg(theme.panel).fg(theme.muted)),
        footer,
    );
    if let Some(modal) = &app.modal {
        draw_modal(frame, app, modal, area);
    }
    hit
}

fn draw_header(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let theme = app.theme;
    let width = area.width;
    let activity = if app.agent.busy() {
        activity(app.theme.motion)
    } else {
        "   "
    };
    let model = format!("{} / {}", app.backend.label(), app.model_label());
    let project_width = if width >= 70 {
        width / 3
    } else {
        width.saturating_sub(14)
    };
    let root = file_label(&app.root);
    let provider_width = width.saturating_sub(project_width).saturating_sub(16);
    let line = Line::from(vec![
        Span::styled(
            " AgentDeck ",
            Style::new()
                .fg(theme.background)
                .bg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            shorten(root, project_width),
            Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  {activity} "), Style::new().fg(theme.accent)),
        Span::styled(
            shorten(&model, provider_width),
            Style::new().fg(theme.muted),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(line).style(Style::new().bg(theme.panel)),
        area,
    );
}

fn activity(motion: bool) -> &'static str {
    const FRAMES: &[&str] = &[".::", ":+*", "+*=", "*=:", "=::", "::."];
    static START: OnceLock<Instant> = OnceLock::new();
    if !motion {
        return ":::";
    }
    let index = (START.get_or_init(Instant::now).elapsed().as_millis() / 160) as usize;
    FRAMES[index % FRAMES.len()]
}

fn draw_tabs(frame: &mut Frame<'_>, area: Rect, app: &App, hit: &mut Hit) {
    let theme = app.theme;
    let tabs = [
        ("files", "Files", "F4", View::Files),
        ("diff", "Diff", "F5", View::Changes),
        ("terminal", "Terminal", "F6", View::Terminal),
        ("jarvis", "Jarvis", "F10", View::Jarvis),
    ];
    let mut x = area.x;
    for (action, label, default, view) in tabs {
        let label = if area.width < 63 {
            format!(" {label} ")
        } else {
            format!(" {label} {} ", app.key(action, default))
        };
        let width = (label.width() as u16).min(area.right().saturating_sub(x));
        if width == 0 {
            break;
        }
        let tab = Rect::new(x, area.y, width, 1);
        let selected = !app.compact && app.view == view;
        let style = if selected {
            Style::new()
                .fg(theme.accent)
                .bg(theme.panel)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(theme.muted)
        };
        frame.render_widget(Paragraph::new(label).style(style), tab);
        hit.tabs.push((tab, action));
        x += width;
    }
}

fn section(frame: &mut Frame<'_>, area: Rect, title: &str, focused: bool, theme: Theme) -> Rect {
    if area.height == 0 || area.width < 2 {
        return Rect::default();
    }
    let color = if focused { theme.accent } else { theme.muted };
    let header = Rect::new(area.x, area.y, area.width, 1);
    let style = Style::new()
        .fg(color)
        .bg(theme.panel)
        .add_modifier(Modifier::BOLD);
    frame.render_widget(
        Paragraph::new(shorten(&format!(" {title} "), area.width)).style(style),
        header,
    );
    Rect::new(
        area.x.saturating_add(1),
        area.y.saturating_add(1),
        area.width.saturating_sub(2),
        area.height.saturating_sub(1),
    )
}

fn draw_nav(frame: &mut Frame<'_>, area: Rect, app: &App, hit: &mut Hit) {
    let theme = app.theme;
    let projects_height = (app.projects.len() as u16)
        .saturating_add(1)
        .min((area.height / 3).max(2));
    let [projects, _, sessions] = Layout::vertical([
        Constraint::Length(projects_height),
        Constraint::Length(1),
        Constraint::Min(2),
    ])
    .areas(area);
    hit.projects = section(
        frame,
        projects,
        "Projects",
        app.focus == Focus::Projects,
        theme,
    );
    hit.sessions = section(
        frame,
        sessions,
        "Sessions",
        app.focus == Focus::Sessions,
        theme,
    );
    let active_project = app
        .projects
        .iter()
        .position(|root| root == &app.root)
        .unwrap_or_default();
    let active_session = app
        .sessions
        .iter()
        .position(|session| session.id == app.session.id)
        .unwrap_or_default();
    hit.project_start = list_start(active_project, hit.projects.height);
    hit.session_start = list_start(active_session, hit.sessions.height);
    let projects = app
        .projects
        .iter()
        .enumerate()
        .skip(hit.project_start)
        .take(hit.projects.height as usize)
        .map(|(index, path)| {
            entry_line(
                file_label(path),
                index == active_project,
                hit.projects.width,
                theme,
            )
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(projects), hit.projects);
    let sessions = app
        .sessions
        .iter()
        .enumerate()
        .skip(hit.session_start)
        .take(hit.sessions.height as usize)
        .map(|(index, session)| {
            let label = if app.agent.replies.contains_key(&session.id) {
                format!("* {}", session.title)
            } else {
                session.title.clone()
            };
            entry_line(&label, index == active_session, hit.sessions.width, theme)
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(sessions), hit.sessions);
}

fn draw_journal(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let theme = app.theme;
    let page = if app.history_offset > 0 || app.has_older {
        "  [ older / End latest"
    } else {
        ""
    };
    let body = section(
        frame,
        area,
        &format!("Journal{page}"),
        app.focus == Focus::Journal,
        theme,
    );
    let reply = app.agent.replies.get(&app.session.id);
    if app.history.is_empty() && reply.is_none() {
        let lines = vec![
            Line::raw(""),
            Line::styled(
                "Choose a model to start a conversation.",
                Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
            ),
            Line::styled(
                "F11 provider    F12 models    F3 OpenCode Zen login",
                Style::new().fg(theme.muted),
            ),
        ];
        frame.render_widget(
            Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }),
            body,
        );
        return;
    }
    let mut entries = Vec::new();
    let mut skip = app.history_offset;
    let history = app.history.iter().rev();
    let active = reply.into_iter();
    let shown = body.height as usize;
    for entry in active.chain(history) {
        let color = match entry.kind.as_str() {
            "user" => theme.text,
            "assistant" => theme.accent,
            "tool" | "plan" => theme.amber,
            _ => theme.muted,
        };
        let show_body = entry.kind != "tool" || app.expand_tools;
        if show_body {
            for line in entry.body.lines().rev() {
                if entries.len() == shown {
                    break;
                }
                for piece in textwrap::wrap(&clean(line), body.width.max(1) as usize)
                    .into_iter()
                    .rev()
                {
                    if skip > 0 {
                        skip -= 1;
                    } else if entries.len() < shown {
                        entries.push(Line::styled(
                            piece.into_owned(),
                            Style::new().fg(theme.text),
                        ));
                    }
                }
            }
        }
        if entries.len() == shown {
            break;
        }
        if skip > 0 {
            skip -= 1;
        } else {
            let title = if !show_body {
                format!("+ {}  [{}]", entry.title, app.key("tools", "F9"))
            } else {
                entry.title.clone()
            };
            entries.push(Line::styled(
                shorten(&title, body.width),
                Style::new().fg(color).add_modifier(Modifier::BOLD),
            ));
        }
        if entries.len() == shown {
            break;
        }
        if skip > 0 {
            skip -= 1;
        } else {
            entries.push(Line::raw(""));
        }
    }
    entries.reverse();
    frame.render_widget(Paragraph::new(entries), body);
}

fn draw_workbench(frame: &mut Frame<'_>, area: Rect, app: &App, cursor: usize, hit: &mut Hit) {
    let theme = app.theme;
    let focused = app.focus == Focus::Workbench;
    match app.view {
        View::Files => {
            if let Some((path, preview)) = &app.preview {
                let area = section(
                    frame,
                    area,
                    &format!("{}  ·  Esc back", file_label(path)),
                    focused,
                    theme,
                );
                let lines = preview
                    .lines()
                    .skip(app.work_scroll)
                    .take(area.height as usize)
                    .map(|line| {
                        syntax(
                            line,
                            path.extension().and_then(|ext| ext.to_str()).unwrap_or(""),
                            area.width,
                            theme,
                        )
                    })
                    .collect::<Vec<_>>();
                frame.render_widget(Paragraph::new(lines), area);
                return;
            }
            hit.files = section(
                frame,
                area,
                if app.searching {
                    "Search results"
                } else {
                    "Project files"
                },
                focused,
                theme,
            );
            hit.file_start = list_start(app.file_cursor, hit.files.height);
            let files = app
                .files
                .iter()
                .enumerate()
                .skip(hit.file_start)
                .take(hit.files.height as usize)
                .map(|(idx, file)| {
                    let marker = if file.directory {
                        if app.expanded.contains(&file.path) {
                            "-"
                        } else {
                            "+"
                        }
                    } else {
                        " "
                    };
                    let label = if app.searching {
                        file.path.to_string_lossy().into_owned()
                    } else {
                        file_label(&file.path).into()
                    };
                    let text = format!("{}{} {label}", "  ".repeat(file.depth), marker);
                    entry_line(&text, idx == app.file_cursor, hit.files.width, theme)
                })
                .collect::<Vec<_>>();
            if files.is_empty() {
                frame.render_widget(
                    Paragraph::new("No files to display").style(Style::new().fg(theme.muted)),
                    hit.files,
                );
            } else {
                frame.render_widget(Paragraph::new(files), hit.files);
            }
        }
        View::Changes => {
            let body = section(frame, area, "Changes", focused, theme);
            let patch = &app.diff;
            let lines = patch
                .lines()
                .skip(app.work_scroll)
                .take(body.height as usize)
                .map(|line| {
                    let color = match line.chars().next() {
                        Some('+') => Color::Rgb(155, 219, 167),
                        Some('-') => Color::Rgb(246, 157, 151),
                        Some('@') => theme.accent,
                        _ => theme.text,
                    };
                    Line::styled(shorten(line, body.width), Style::new().fg(color))
                })
                .collect::<Vec<_>>();
            frame.render_widget(Paragraph::new(lines), body);
        }
        View::Terminal => {
            let body = section(frame, area, "Terminal  ·  project sandbox", focused, theme);
            let [output, prompt] =
                Layout::vertical([Constraint::Min(1), Constraint::Length(2)]).areas(body);
            let lines = tail(&app.terminal.output, app.terminal.scroll, output);
            frame.render_widget(
                Paragraph::new(lines).style(Style::new().fg(theme.muted)),
                output,
            );
            let placeholder = if app.terminal.process.is_some() {
                "Command stdin"
            } else {
                "Command and arguments"
            };
            draw_editor(
                frame,
                prompt,
                &app.terminal.draft,
                placeholder,
                cursor,
                focused && app.modal.is_none(),
                theme,
            );
        }
        View::Jarvis => {
            let body = section(frame, area, "Jarvis  ·  system", focused, theme);
            let lines = app.metrics.lines().map(Line::raw).collect::<Vec<_>>();
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(ratatui::widgets::Wrap { trim: false })
                    .scroll((app.work_scroll.min(u16::MAX as usize) as u16, 0)),
                body,
            );
        }
    }
}

fn draw_editor(
    frame: &mut Frame<'_>,
    area: Rect,
    value: &str,
    placeholder: &str,
    cursor: usize,
    focused: bool,
    theme: Theme,
) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let width = area.width.max(1) as usize;
    let at = position(value, cursor);
    let mut y: usize = 0;
    let mut x: usize = 0;
    let mut caret = (0, 0);
    let mut current = String::new();
    let mut rows = Vec::new();
    for (index, ch) in value.char_indices() {
        let ch = if ch == '\t' { ' ' } else { ch };
        let size = ch.width().unwrap_or(0);
        if ch != '\n' && x + size > width {
            rows.push(std::mem::take(&mut current));
            y += 1;
            x = 0;
        }
        if index == at {
            caret = (x, y);
        }
        if ch == '\n' {
            rows.push(std::mem::take(&mut current));
            x = 0;
            y += 1;
        } else if !ch.is_control() {
            current.push(ch);
            x += size;
        }
    }
    if at == value.len() {
        caret = (x, y);
    }
    rows.push(current);
    let first = caret
        .1
        .saturating_sub(area.height.saturating_sub(1) as usize);
    if value.is_empty() {
        frame.render_widget(
            Paragraph::new(shorten(placeholder, area.width)).style(Style::new().fg(theme.muted)),
            area,
        );
    } else {
        let visible = rows
            .into_iter()
            .skip(first)
            .take(area.height as usize)
            .map(Line::raw)
            .collect::<Vec<_>>();
        frame.render_widget(
            Paragraph::new(visible).style(Style::new().fg(theme.text)),
            area,
        );
    }
    if focused {
        frame.set_cursor_position((
            area.x + caret.0.min(width - 1) as u16,
            area.y + caret.1.saturating_sub(first) as u16,
        ));
    }
}

fn draw_modal(frame: &mut Frame<'_>, app: &App, modal: &Modal, area: Rect) {
    let theme = app.theme;
    let width = area.width.saturating_sub(4).min(76);
    let height = area.height.saturating_sub(4).min(21);
    let x = area.x + (area.width - width) / 2;
    let y = area.y + (area.height - height) / 2;
    let overlay = Rect::new(x, y, width, height);
    frame.render_widget(Clear, overlay);
    frame.render_widget(
        Block::default().style(Style::new().bg(theme.panel).fg(theme.text)),
        overlay,
    );
    let inside = Rect::new(
        x + 2,
        y + 1,
        width.saturating_sub(4),
        height.saturating_sub(2),
    );
    let [heading, content, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(inside);
    let (title, hint) = match modal {
        Modal::Palette { .. } => ("Command palette", "↑↓ Navigate   Enter Run   Esc Close"),
        Modal::Providers { .. } => ("AI providers", "↑↓ Navigate   Enter Select   Esc Close"),
        Modal::Models { .. } => ("Models", "↑↓ Navigate   Enter Select   Esc Close"),
        Modal::Input(input) => (input.title, "Enter Apply   Esc Cancel"),
        Modal::Confirm(_) => ("Confirm action", "Y Confirm   N / Esc Cancel   ↑↓ Scroll"),
    };
    frame.render_widget(
        Paragraph::new(title).style(Style::new().fg(theme.accent).add_modifier(Modifier::BOLD)),
        heading,
    );
    frame.render_widget(
        Paragraph::new(shorten(hint, footer.width)).style(Style::new().fg(theme.muted)),
        footer,
    );
    match modal {
        Modal::Palette { query, selected } => {
            let [search, entries] =
                Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).areas(content);
            frame.render_widget(
                Paragraph::new(shorten(&format!("> {query}"), search.width)),
                search,
            );
            let choices = commands(app, query).into_iter().map(|(_, label, key)| {
                if key.is_empty() {
                    label
                } else {
                    format!("{label}  [{key}]")
                }
            });
            modal_list(frame, entries, choices, *selected, theme);
        }
        Modal::Providers { selected } => {
            modal_list(
                frame,
                content,
                Backend::ALL
                    .into_iter()
                    .map(|backend| backend.label().into()),
                *selected,
                theme,
            );
        }
        Modal::Models { selected } => modal_list(
            frame,
            content,
            app.models.iter().map(|model| model.name.clone()),
            *selected,
            theme,
        ),
        Modal::Input(input) => frame.render_widget(
            Paragraph::new(shorten(&format!("> {}", input.value), content.width)),
            content,
        ),
        Modal::Confirm(confirm) => {
            let details = match confirm {
                Confirm::Send { .. } => "Send this draft to the selected OpenCode Zen model? OpenCode will use earlier messages from this session.".into(),
                Confirm::Command(argv) => format!(
                    "Run this command inside the project sandbox?\n\n{}\n\n{}",
                    app.root.display(),
                    shell_words::join(argv)
                ),
                Confirm::Quit => "Stop active operations and quit AgentDeck?".into(),
            };
            let lines = wrap_lines(&clean_multiline(&details), content.width);
            let first = app
                .modal_scroll
                .min(lines.len().saturating_sub(content.height as usize));
            let visible = lines
                .into_iter()
                .skip(first)
                .take(content.height as usize)
                .map(Line::raw)
                .collect::<Vec<_>>();
            frame.render_widget(Paragraph::new(visible), content);
        }
    }
}

fn modal_list(
    frame: &mut Frame<'_>,
    area: Rect,
    values: impl Iterator<Item = String>,
    selected: usize,
    theme: Theme,
) {
    let start = list_start(selected, area.height);
    let rows = values
        .enumerate()
        .skip(start)
        .take(area.height as usize)
        .map(|(index, name)| entry_line(&name, index == selected, area.width, theme))
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(rows), area);
}

fn entry_line(label: &str, active: bool, width: u16, theme: Theme) -> Line<'static> {
    let marker = if active { "▸ " } else { "  " };
    let style = if active {
        Style::new().fg(theme.accent).bg(theme.panel)
    } else {
        Style::new().fg(theme.muted)
    };
    Line::styled(shorten(&format!("{marker}{label}"), width), style)
}

fn list_start(selected: usize, height: u16) -> usize {
    selected.saturating_sub(height.saturating_sub(1) as usize)
}

fn file_label(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .or_else(|| path.to_str())
        .unwrap_or("(path)")
}

fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|ch| {
            *ch == '\t'
                || (!ch.is_control()
                    && !matches!(*ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .collect::<String>()
        .replace('\t', "    ")
}

fn clean_multiline(value: &str) -> String {
    value.lines().map(clean).collect::<Vec<_>>().join("\n")
}

fn shorten(value: &str, width: u16) -> String {
    let value = clean(value);
    let width = width as usize;
    if value.width() <= width {
        return value;
    }
    if width == 0 {
        return String::new();
    }
    let mut available = width - 1;
    let mut output = String::new();
    for ch in value.chars() {
        let size = ch.width().unwrap_or(0);
        if size > available {
            break;
        }
        available -= size;
        output.push(ch);
    }
    output.push('…');
    output
}

fn wrap_lines(value: &str, width: u16) -> Vec<String> {
    value
        .lines()
        .flat_map(|line| {
            textwrap::wrap(line, width.max(1) as usize)
                .into_iter()
                .map(|part| part.into_owned())
        })
        .collect()
}

fn tail(value: &str, offset: usize, area: Rect) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    let mut skip = offset;
    for line in value.lines().rev() {
        for part in textwrap::wrap(&clean(line), area.width.max(1) as usize)
            .into_iter()
            .rev()
        {
            if skip > 0 {
                skip -= 1;
            } else if rows.len() < area.height as usize {
                rows.push(Line::raw(part.into_owned()));
            }
        }
        if rows.len() >= area.height as usize {
            break;
        }
    }
    rows.reverse();
    rows
}

fn syntax(line: &str, ext: &str, width: u16, theme: Theme) -> Line<'static> {
    let line = shorten(line, width);
    let comment = match ext {
        "rs" | "js" | "ts" | "jsx" | "tsx" | "c" | "cpp" | "go" | "java" | "cs" => "//",
        "toml" | "yaml" | "yml" | "py" | "sh" | "ps1" => "#",
        _ => return Line::raw(line),
    };
    let mut spans = Vec::new();
    let mut chars = line.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        let mut color = theme.text;
        if line[start..].starts_with(comment) {
            spans.push(Span::styled(
                line[start..].to_owned(),
                Style::new().fg(theme.muted),
            ));
            break;
        }
        if matches!(ch, '\'' | '"') {
            color = theme.amber;
            let mut escaped = false;
            for (_, next) in chars.by_ref() {
                if next == ch && !escaped {
                    break;
                }
                escaped = next == '\\' && !escaped;
            }
        } else if ch.is_alphabetic() || ch == '_' {
            while chars
                .peek()
                .is_some_and(|(_, next)| next.is_alphanumeric() || *next == '_')
            {
                chars.next();
            }
            let end = chars.peek().map_or(line.len(), |(index, _)| *index);
            if matches!(
                &line[start..end],
                "fn" | "let"
                    | "mut"
                    | "pub"
                    | "struct"
                    | "enum"
                    | "impl"
                    | "mod"
                    | "use"
                    | "match"
                    | "async"
                    | "await"
                    | "return"
                    | "import"
                    | "export"
                    | "from"
                    | "def"
                    | "class"
                    | "const"
                    | "function"
                    | "if"
                    | "else"
                    | "true"
                    | "false"
                    | "None"
                    | "null"
                    | "self"
                    | "for"
                    | "while"
            ) {
                color = theme.accent;
            }
        }
        let end = chars.peek().map_or(line.len(), |(index, _)| *index);
        spans.push(Span::styled(
            line[start..end].to_owned(),
            Style::new().fg(color),
        ));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Config,
        core::{App, Job},
        storage::Entry,
    };
    use ratatui::{Terminal, backend::TestBackend};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn draw_adaptive_workbench_and_modal() -> anyhow::Result<()> {
        let data = tempfile::tempdir()?;
        let project = tempfile::tempdir()?;
        let (sender, _receiver) = mpsc::channel::<Job>(8);
        let mut app = App::new(
            dunce::canonicalize(data.path())?,
            Some(project.path().into()),
            Config::default(),
            sender,
        )?;
        app.history.push_back(Entry::new(
            "assistant",
            "Codex",
            "A test response with Cyrillic: готово",
        ));
        app.draft = "first line\nвторая строка".into();
        for (columns, rows) in [(140, 38), (80, 24), (40, 14)] {
            let mut terminal = Terminal::new(TestBackend::new(columns, rows))?;
            terminal.draw(|frame| {
                draw(frame, &app, 0);
            })?;
            let buffer = terminal.backend().buffer();
            let full = buffer
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(full.contains("AgentDeck"));
            assert!(full.contains("Journal"));
            assert!(full.contains("вторая строка"));
            assert_eq!(full.contains("Project files"), columns >= 112);
            app.modal = Some(Modal::Providers { selected: 0 });
            terminal.draw(|frame| {
                draw(frame, &app, 0);
            })?;
            let full = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(full.contains("OpenCode Zen"));
            app.modal = None;
        }
        Ok(())
    }
}

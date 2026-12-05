use anyhow::Result;
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::{
    core::{App, Focus, InputAction, Modal, View},
    providers::Backend,
};

use super::render::Hit;

#[derive(Default)]
pub struct InputState {
    pub cursor: usize,
}

#[derive(Clone, Copy)]
pub struct Shortcut {
    pub action: &'static str,
    pub key: &'static str,
    pub label: &'static str,
}

pub const SHORTCUTS: &[Shortcut] = &[
    Shortcut {
        action: "palette",
        key: "F1",
        label: "Commands",
    },
    Shortcut {
        action: "new",
        key: "F2",
        label: "New task",
    },
    Shortcut {
        action: "opencode-login",
        key: "F3",
        label: "Sign in to OpenCode Zen",
    },
    Shortcut {
        action: "files",
        key: "F4",
        label: "Files",
    },
    Shortcut {
        action: "diff",
        key: "F5",
        label: "Changes",
    },
    Shortcut {
        action: "terminal",
        key: "F6",
        label: "Terminal",
    },
    Shortcut {
        action: "voice",
        key: "F7",
        label: "Whisper dictation",
    },
    Shortcut {
        action: "compact",
        key: "F8",
        label: "Toggle compact view",
    },
    Shortcut {
        action: "tools",
        key: "F9",
        label: "Expand or collapse tool calls",
    },
    Shortcut {
        action: "jarvis",
        key: "F10",
        label: "Jarvis",
    },
    Shortcut {
        action: "providers",
        key: "F11",
        label: "Choose AI provider",
    },
    Shortcut {
        action: "refresh-models",
        key: "",
        label: "Refresh model catalog",
    },
    Shortcut {
        action: "models",
        key: "F12",
        label: "Choose model",
    },
    Shortcut {
        action: "project",
        key: "",
        label: "Open project folder",
    },
    Shortcut {
        action: "search",
        key: "",
        label: "Find files by name",
    },
    Shortcut {
        action: "reveal",
        key: "",
        label: "Open project in file manager",
    },
    Shortcut {
        action: "interrupt",
        key: "",
        label: "Interrupt current turn",
    },
    Shortcut {
        action: "stop-command",
        key: "",
        label: "Stop terminal command",
    },
    Shortcut {
        action: "cancel-voice",
        key: "",
        label: "Cancel dictation",
    },
    Shortcut {
        action: "speak",
        key: "",
        label: "Read last response aloud",
    },
    Shortcut {
        action: "older",
        key: "",
        label: "Load older history",
    },
    Shortcut {
        action: "latest",
        key: "",
        label: "Return to latest history",
    },
    Shortcut {
        action: "quit",
        key: "Ctrl+Q",
        label: "Quit",
    },
];

pub fn commands(app: &App, query: &str) -> Vec<(String, String, String)> {
    let query = query.to_lowercase();
    SHORTCUTS
        .iter()
        .map(|command| {
            (
                command.action.into(),
                command.label.into(),
                app.key(command.action, command.key),
            )
        })
        .chain(
            app.custom_commands()
                .map(|name| (format!("custom:{name}"), name.into(), String::new())),
        )
        .filter(|(action, label, _): &(String, String, String)| {
            label.to_lowercase().contains(&query) || action.to_lowercase().contains(&query)
        })
        .collect()
}

fn invoke(app: &mut App, action: &str) -> Result<()> {
    match action {
        "palette" => {
            app.modal = Some(Modal::Palette {
                query: String::new(),
                selected: 0,
            })
        }
        "opencode-login" => app.open_code_login()?,
        "providers" => {
            app.modal = Some(Modal::Providers {
                selected: Backend::ALL
                    .iter()
                    .position(|choice| *choice == app.backend)
                    .unwrap_or_default(),
            })
        }
        "refresh-models" => app.load_models()?,
        "new" => app.new_session()?,
        "files" => app.set_view(View::Files),
        "diff" => app.set_view(View::Changes),
        "terminal" => app.set_view(View::Terminal),
        "jarvis" => app.set_view(View::Jarvis),
        "compact" => {
            app.compact = !app.compact;
            app.focus = Focus::Input;
        }
        "tools" => app.expand_tools = !app.expand_tools,
        "voice" => app.voice()?,
        "cancel-voice" => app.cancel_voice(),
        "models" => {
            if app.models.is_empty() {
                app.load_models()?;
            } else {
                app.modal = Some(Modal::Models {
                    selected: app.model,
                });
            }
        }
        "project" => app.edit_project(),
        "search" => app.search(),
        "reveal" => app.reveal_project(),
        "interrupt" => app.interrupt()?,
        "stop-command" => app.terminate_command()?,
        "speak" => app.speak()?,
        "older" => app.page(1)?,
        "latest" => app.page(0)?,
        "quit" => app.quit(),
        _ => {
            if let Some(name) = action.strip_prefix("custom:") {
                app.custom_command(name)?;
            }
        }
    }
    Ok(())
}

impl InputState {
    pub fn event(&mut self, app: &mut App, hit: &Hit, event: Event) -> Result<()> {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(app, key),
            Event::Mouse(mouse) => self.mouse(app, hit, mouse),
            Event::Paste(text) => {
                let pasted: String = text
                    .replace("\r\n", "\n")
                    .chars()
                    .filter(|ch| *ch == '\n' || *ch == '\t' || !ch.is_control())
                    .take(32_768)
                    .collect();
                if let Some(Modal::Input(field)) = &mut app.modal {
                    field.value.push_str(&pasted.replace('\n', " "));
                } else if app.modal.is_none() && app.focus == Focus::Input {
                    insert(&mut app.draft, &mut self.cursor, &pasted);
                } else if app.modal.is_none()
                    && app.focus == Focus::Workbench
                    && app.view == View::Terminal
                {
                    insert(
                        &mut app.terminal.draft,
                        &mut self.cursor,
                        &pasted.replace('\n', " "),
                    );
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn key(&mut self, app: &mut App, key: KeyEvent) -> Result<()> {
        if app.modal.is_some() {
            self.cursor = 0;
            return self.modal(app, key);
        }
        let name = key_name(key);
        if let Some(shortcut) = SHORTCUTS.iter().find(|shortcut| {
            !name.is_empty()
                && app
                    .key(shortcut.action, shortcut.key)
                    .eq_ignore_ascii_case(&name)
        }) {
            self.cursor = 0;
            return invoke(app, shortcut.action);
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if app.focus == Focus::Workbench
                && app.view == View::Terminal
                && app.terminal.process.is_some()
            {
                return app.terminate_command();
            }
            if app.recorder.is_some() || app.voice_busy() {
                app.cancel_voice();
                return Ok(());
            }
            if app.agent.replies.contains_key(&app.session.id) {
                return app.interrupt();
            }
            app.quit();
            return Ok(());
        }
        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
                self.cursor = 0;
                let focus = [
                    Focus::Input,
                    Focus::Projects,
                    Focus::Sessions,
                    Focus::Journal,
                    Focus::Workbench,
                ];
                let index = focus
                    .iter()
                    .position(|target| *target == app.focus)
                    .unwrap_or_default();
                let offset = if key.code == KeyCode::BackTab {
                    focus.len() - 1
                } else {
                    1
                };
                app.focus = focus[(index + offset) % focus.len()];
                if matches!(app.focus, Focus::Projects | Focus::Sessions) {
                    app.compact = false;
                }
                return Ok(());
            }
            KeyCode::Esc => {
                self.cursor = 0;
                if app.preview.take().is_none() {
                    app.focus = Focus::Input;
                }
                return Ok(());
            }
            KeyCode::PageUp | KeyCode::PageDown => {
                let offset = if key.code == KeyCode::PageUp { 10 } else { -10 };
                return scroll(app, app.focus, offset);
            }
            _ => {}
        }
        match app.focus {
            Focus::Input => {
                if key.code == KeyCode::Enter
                    && key
                        .modifiers
                        .intersects(KeyModifiers::ALT | KeyModifiers::SHIFT)
                {
                    insert(&mut app.draft, &mut self.cursor, "\n");
                } else if key.code == KeyCode::Enter {
                    self.cursor = 0;
                    app.submit()?;
                } else {
                    edit(&mut app.draft, &mut self.cursor, key);
                }
            }
            Focus::Projects => {
                if let Some(index) = app.projects.iter().position(|path| path == &app.root)
                    && let Some(path) = adjacent(index, app.projects.len(), key.code)
                        .and_then(|i| app.projects.get(i))
                        .cloned()
                {
                    app.pick_project(&path)?;
                }
            }
            Focus::Sessions => {
                if let Some(index) = app
                    .sessions
                    .iter()
                    .position(|session| session.id == app.session.id)
                    && let Some(session) = adjacent(index, app.sessions.len(), key.code)
                        .and_then(|i| app.sessions.get(i))
                        .cloned()
                {
                    app.switch_session(session)?;
                }
            }
            Focus::Journal => match key.code {
                KeyCode::Up => scroll(app, Focus::Journal, 1)?,
                KeyCode::Down => scroll(app, Focus::Journal, -1)?,
                KeyCode::End => app.page(0)?,
                KeyCode::Char('[') => app.page(1)?,
                _ => {}
            },
            Focus::Workbench if app.view == View::Terminal => {
                if key.code == KeyCode::Enter {
                    self.cursor = 0;
                    app.terminal_enter()?;
                } else {
                    edit(&mut app.terminal.draft, &mut self.cursor, key);
                }
            }
            Focus::Workbench if app.view == View::Files && app.preview.is_none() => {
                if key.code == KeyCode::Enter {
                    app.open_file();
                }
                if let Some(index) = adjacent(app.file_cursor, app.files.len(), key.code) {
                    app.file_cursor = index;
                }
            }
            Focus::Workbench => match key.code {
                KeyCode::Up => scroll(app, Focus::Workbench, 1)?,
                KeyCode::Down => scroll(app, Focus::Workbench, -1)?,
                _ => {}
            },
        }
        Ok(())
    }

    fn modal(&mut self, app: &mut App, key: KeyEvent) -> Result<()> {
        let Some(mut modal) = app.modal.take() else {
            return Ok(());
        };
        if key.code == KeyCode::Esc {
            app.modal_scroll = 0;
            return Ok(());
        }
        match &mut modal {
            Modal::Confirm(_) => {
                if matches!(key.code, KeyCode::Char('y' | 'Y'))
                    && let Modal::Confirm(confirm) = modal
                {
                    app.modal_scroll = 0;
                    return app.confirm(confirm);
                }
                if matches!(key.code, KeyCode::Char('n' | 'N')) {
                    app.modal_scroll = 0;
                    return Ok(());
                }
                match key.code {
                    KeyCode::Down | KeyCode::PageDown => {
                        app.modal_scroll = app.modal_scroll.saturating_add(5)
                    }
                    KeyCode::Up | KeyCode::PageUp => {
                        app.modal_scroll = app.modal_scroll.saturating_sub(5)
                    }
                    _ => {}
                }
            }
            Modal::Input(input) => {
                if key.code == KeyCode::Enter {
                    let value = input.value.trim().trim_matches('"');
                    if !value.is_empty() {
                        match input.action {
                            InputAction::Project => {
                                app.pick_project(std::path::Path::new(value))?
                            }
                            InputAction::Search => {
                                app.set_view(View::Files);
                                app.preview = None;
                                app.refresh_tree(Some(value.into()));
                            }
                        }
                    }
                    return Ok(());
                }
                edit(&mut input.value, &mut 0, key);
            }
            Modal::Palette { query, selected } => {
                let list = commands(app, query);
                if key.code == KeyCode::Enter {
                    if let Some((action, _, _)) = list.get(*selected) {
                        invoke(app, action)?;
                    }
                    return Ok(());
                }
                if let Some(index) = adjacent(*selected, list.len(), key.code) {
                    *selected = index;
                } else {
                    edit(query, &mut 0, key);
                    *selected = 0;
                }
            }
            Modal::Providers { selected } => {
                if key.code == KeyCode::Enter
                    && let Some(provider) = Backend::ALL.get(*selected)
                {
                    return app.choose_backend(*provider);
                }
                if let Some(index) = adjacent(*selected, Backend::ALL.len(), key.code) {
                    *selected = index;
                }
            }
            Modal::Models { selected } => {
                if key.code == KeyCode::Enter {
                    return app.pick_model(*selected);
                }
                if let Some(index) = adjacent(*selected, app.models.len(), key.code) {
                    *selected = index;
                }
            }
        }
        app.modal = Some(modal);
        Ok(())
    }

    fn mouse(&mut self, app: &mut App, hit: &Hit, event: MouseEvent) -> Result<()> {
        let point = ratatui::layout::Position::new(event.column, event.row);
        if app.modal.is_some() {
            if let MouseEventKind::ScrollDown | MouseEventKind::ScrollUp = event.kind {
                let amount = if event.kind == MouseEventKind::ScrollDown {
                    4
                } else {
                    -4
                };
                app.modal_scroll = app.modal_scroll.saturating_add_signed(amount);
            }
            return Ok(());
        }
        let focus = if hit.input.contains(point) {
            Focus::Input
        } else if hit.projects.contains(point) {
            Focus::Projects
        } else if hit.sessions.contains(point) {
            Focus::Sessions
        } else if hit.work.contains(point) {
            Focus::Workbench
        } else {
            Focus::Journal
        };
        match event.kind {
            MouseEventKind::ScrollDown => scroll(app, focus, -3)?,
            MouseEventKind::ScrollUp => scroll(app, focus, 3)?,
            MouseEventKind::Down(MouseButton::Left) => {
                self.cursor = 0;
                app.focus = focus;
                if let Some((_, action)) = hit.tabs.iter().find(|(area, _)| area.contains(point)) {
                    return invoke(app, action);
                }
                if focus == Focus::Projects {
                    let row = hit.project_start + usize::from(event.row - hit.projects.y);
                    if let Some(root) = app.projects.get(row).cloned() {
                        app.pick_project(&root)?;
                    }
                }
                if focus == Focus::Sessions {
                    let row = hit.session_start + usize::from(event.row - hit.sessions.y);
                    if let Some(session) = app.sessions.get(row).cloned() {
                        app.switch_session(session)?;
                    }
                }
                if focus == Focus::Workbench
                    && app.view == View::Files
                    && app.preview.is_none()
                    && hit.files.contains(point)
                {
                    let row = hit.file_start + usize::from(event.row - hit.files.y);
                    if row < app.files.len() {
                        app.file_cursor = row;
                        app.open_file();
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn scroll(app: &mut App, focus: Focus, lines: isize) -> Result<()> {
    match focus {
        Focus::Workbench if app.view == View::Terminal => {
            app.terminal.scroll = app
                .terminal
                .scroll
                .saturating_add_signed(lines)
                .min(app.terminal.output.lines().count())
        }
        Focus::Workbench if app.view == View::Files && app.preview.is_none() => {
            app.file_cursor = app
                .file_cursor
                .saturating_add_signed(-lines)
                .min(app.files.len().saturating_sub(1))
        }
        Focus::Workbench => {
            app.work_scroll = app.work_scroll.saturating_add_signed(-lines).min(20_000)
        }
        _ => app.history_offset = app.history_offset.saturating_add_signed(lines).min(32_000),
    }
    Ok(())
}

fn adjacent(index: usize, len: usize, key: KeyCode) -> Option<usize> {
    match key {
        KeyCode::Up => Some(index.saturating_sub(1)),
        KeyCode::Down => Some((index + 1).min(len.saturating_sub(1))),
        _ => None,
    }
}

pub fn key_name(key: KeyEvent) -> String {
    let value = match key.code {
        KeyCode::F(number) => format!("F{number}"),
        KeyCode::Char(ch)
            if key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            ch.to_ascii_uppercase().to_string()
        }
        _ => return String::new(),
    };
    let ctrl = if key.modifiers.contains(KeyModifiers::CONTROL) {
        "Ctrl+"
    } else {
        ""
    };
    let alt = if key.modifiers.contains(KeyModifiers::ALT) {
        "Alt+"
    } else {
        ""
    };
    let shift = if key.modifiers.contains(KeyModifiers::SHIFT) {
        "Shift+"
    } else {
        ""
    };
    format!("{ctrl}{alt}{shift}{value}")
}

pub fn position(text: &str, from_end: usize) -> usize {
    let mut at = text.len().saturating_sub(from_end);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn insert(text: &mut String, from_end: &mut usize, value: &str) {
    if text.len() + value.len() > 64 * 1024 {
        return;
    }
    let at = position(text, *from_end);
    *from_end = text.len() - at;
    text.insert_str(at, value);
}

fn edit(text: &mut String, from_end: &mut usize, key: KeyEvent) {
    let at = position(text, *from_end);
    let before = text[..at]
        .char_indices()
        .next_back()
        .map(|(index, _)| index);
    let after = text[at..].chars().next().map(|ch| at + ch.len_utf8());
    *from_end = text.len() - at;
    match key.code {
        KeyCode::Char(ch)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            insert(text, from_end, ch.encode_utf8(&mut [0; 4]));
        }
        KeyCode::Left => {
            if let Some(before) = before {
                *from_end = text.len() - before;
            }
        }
        KeyCode::Right => {
            if let Some(after) = after {
                *from_end = text.len() - after;
            }
        }
        KeyCode::Home => {
            *from_end = text.len() - text[..at].rfind('\n').map_or(0, |index| index + 1)
        }
        KeyCode::End => {
            *from_end = text.len() - text[at..].find('\n').map_or(text.len(), |index| at + index)
        }
        KeyCode::Backspace => {
            if let Some(before) = before {
                text.drain(before..at);
            }
        }
        KeyCode::Delete => {
            if let Some(after) = after {
                text.drain(at..after);
                *from_end = text.len() - at;
            }
        }
        _ => {}
    }
}

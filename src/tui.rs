mod input;
mod render;

use std::{
    future::pending,
    io::{self, Stdout},
    time::Duration,
};

use anyhow::Result;
use crossterm::{
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        EventStream,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use futures_util::StreamExt;
use ratatui::{Terminal, backend::CrosstermBackend};
use tokio::sync::mpsc;

use crate::{
    core::{App, Job},
    providers::{AgentProvider, Event},
};

type Screen = Terminal<CrosstermBackend<Stdout>>;

struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        restore();
    }
}

fn restore() {
    let _ = disable_raw_mode();
    let _ = execute!(
        io::stdout(),
        DisableMouseCapture,
        DisableBracketedPaste,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    );
}

pub async fn run(mut app: App, mut jobs: mpsc::Receiver<Job>) -> Result<()> {
    let _restore = Restore;
    let panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        panic(info);
    }));
    let result = async {
        while !app.exit {
            enable_raw_mode()?;
            execute!(
                io::stdout(),
                EnterAlternateScreen,
                EnableMouseCapture,
                EnableBracketedPaste
            )?;
            let mut screen = Terminal::new(CrosstermBackend::new(io::stdout()))?;
            let cycle = run_loop(&mut app, &mut jobs, &mut screen).await;
            drop(screen);
            restore();
            cycle?;
            let Some(provider) = app.login.take() else {
                break;
            };
            // The provider owns the account flow in the normal terminal.
            // No credential input passes through AgentDeck's event stream.
            match provider.login().status().await {
                Ok(status) => {
                    if let Err(error) = app.login_finished(status.success()) {
                        app.error(error);
                    }
                }
                Err(error) => app.error(anyhow::anyhow!(
                    "Could not open OpenCode Zen login: {error}"
                )),
            }
        }
        Ok(())
    }
    .await;
    app.shutdown().await;
    result
}

async fn run_loop(
    app: &mut App,
    jobs: &mut mpsc::Receiver<Job>,
    screen: &mut Screen,
) -> Result<()> {
    let mut ui = input::InputState::default();
    let mut hit = render::Hit::default();
    let mut events = EventStream::new();
    let mut frames = tokio::time::interval(Duration::from_millis(32));
    let mut ticks = tokio::time::interval(Duration::from_millis(160));
    frames.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut dirty = true;
    while !app.exit && app.login.is_none() {
        tokio::select! {
            event = events.next() => {
                let Some(event) = event else { break };
                let result = ui.event(app, &hit, event?);
                if let Err(error) = result { app.error(error); }
                dirty = true;
            }
            Some(job) = jobs.recv() => {
                if let Err(error) = app.job(job) { app.error(error); }
                dirty = true;
            }
            event = async {
                match &mut app.agent.server {
                    Some(provider) => provider.recv().await.unwrap_or(Event::Disconnected),
                    None => pending().await,
                }
            } => {
                if let Err(error) = app.event(event) { app.error(error); }
                dirty = true;
            }
            _ = ticks.tick() => { dirty |= app.tick(); }
            _ = frames.tick(), if dirty => {
                screen.draw(|frame| { hit = render::draw(frame, app, ui.cursor); })?;
                dirty = false;
            }
        }
    }
    Ok(())
}

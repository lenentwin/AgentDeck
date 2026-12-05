use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::{
    agent::Pending,
    platform,
    providers::{
        AgentProvider,
        codex::{Codex, PERMISSIONS},
    },
    terminal::TerminalPanel,
    voice::{self, Recorder},
    workspace,
};

use super::{App, Confirm, Focus, Input, InputAction, Job, Modal, View};

impl App {
    pub fn edit_project(&mut self) {
        self.modal = Some(Modal::Input(Input {
            title: "Open project folder",
            value: String::new(),
            action: InputAction::Project,
        }));
    }

    pub fn search(&mut self) {
        self.modal = Some(Modal::Input(Input {
            title: "Find files by name",
            value: String::new(),
            action: InputAction::Search,
        }));
    }

    pub fn refresh_tree(&mut self, query: Option<String>) {
        self.tree_generation += 1;
        let generation = self.tree_generation;
        let (root, expanded, tx) = (self.root.clone(), self.expanded.clone(), self.tx.clone());
        self.searching = query.is_some();
        tokio::spawn(async move {
            let source = root.clone();
            let result = tokio::task::spawn_blocking(move || match query {
                Some(query) => workspace::find(&source, &query),
                None => workspace::tree(&source, &expanded),
            })
            .await
            .unwrap_or_else(|error| Err(error.into()));
            let _ = tx.send(Job::Tree(root, generation, result)).await;
        });
    }

    pub fn open_file(&mut self) {
        let Some(row) = self.files.get(self.file_cursor).cloned() else {
            return;
        };
        if row.directory {
            self.preview = None;
            if !self.expanded.remove(&row.path) {
                self.expanded.insert(row.path);
            }
            self.refresh_tree(None);
        } else {
            let (root, tx) = (self.root.clone(), self.tx.clone());
            tokio::spawn(async move {
                let (source, path) = (root.clone(), row.path.clone());
                let result =
                    tokio::task::spawn_blocking(move || workspace::preview(&source, &path))
                        .await
                        .unwrap_or_else(|error| Err(error.into()));
                let _ = tx.send(Job::Preview(root, row.path, result)).await;
            });
        }
    }

    pub fn refresh_diff(&mut self) {
        let (root, tx) = (self.root.clone(), self.tx.clone());
        tokio::spawn(async move {
            let result = workspace::diff(&root).await;
            let _ = tx.send(Job::Diff(root, result)).await;
        });
    }

    pub fn reveal_project(&mut self) {
        let path = self.root.clone();
        let _task = tokio::task::spawn_blocking(move || open::that(path));
        self.status = "Opening project in the system file manager".into();
    }

    fn start_engine(&mut self) -> Result<()> {
        ensure!(
            self.engine_job.is_none(),
            "The local command runner is already starting"
        );
        let (tx, config, home) = (self.tx.clone(), self.config.clone(), self.home.clone());
        self.status = "Starting local command runner…".into();
        self.engine_job = Some(tokio::spawn(async move {
            let result = Codex::start(&config, &home).await;
            let _ = tx.send(Job::Engine(result)).await;
        }));
        Ok(())
    }

    pub fn confirm(&mut self, confirm: Confirm) -> Result<()> {
        match confirm {
            Confirm::Send { session, prompt } => {
                self.consent.insert(session.clone());
                self.send(session, prompt)?;
            }
            Confirm::Command(argv) => self.run_command(argv)?,
            Confirm::Quit => self.exit = true,
        }
        Ok(())
    }

    pub fn terminal_enter(&mut self) -> Result<()> {
        if let Some(input) = self.terminal.input() {
            self.request("command/exec/write", input, Pending::ShellInput)?;
        } else {
            let cmd = TerminalPanel::command(&self.terminal.draft)?;
            self.modal = Some(Modal::Confirm(Confirm::Command(cmd)));
        }
        Ok(())
    }

    pub fn custom_commands(&self) -> impl Iterator<Item = &str> {
        self.config.commands.keys().map(String::as_str)
    }

    pub fn custom_command(&mut self, name: &str) -> Result<()> {
        let argv = self
            .config
            .commands
            .get(name)
            .context("Unknown local command")?
            .clone();
        self.set_view(View::Terminal);
        self.modal = Some(Modal::Confirm(Confirm::Command(argv)));
        Ok(())
    }

    pub(super) fn run_command(&mut self, argv: Vec<String>) -> Result<()> {
        ensure!(
            self.terminal.process.is_none(),
            "A terminal command is already running"
        );
        if self.agent.server.is_none() {
            self.start_engine()?;
            self.queued_command = Some(argv);
            return Ok(());
        }
        let process = self.terminal.begin(&argv);
        let result = self.request(
            "command/exec",
            json!({
                "command": argv, "cwd": self.root, "permissionProfile": PERMISSIONS,
                "processId": process, "streamStdoutStderr": true, "streamStdin": true,
                "timeoutMs": 300_000, "outputBytesCap": 192 * 1024,
            }),
            Pending::Command,
        );
        if let Err(error) = result {
            self.terminal.finish("Command could not start");
            return Err(error);
        }
        self.terminal.draft.clear();
        self.focus = Focus::Workbench;
        Ok(())
    }

    pub fn terminate_command(&mut self) -> Result<()> {
        let process = self
            .terminal
            .process
            .as_ref()
            .context("No terminal command running")?;
        self.request(
            "command/exec/terminate",
            json!({"processId":process}),
            Pending::ShellInput,
        )
    }

    pub(super) fn request(
        &mut self,
        method: &'static str,
        params: Value,
        pending: Pending,
    ) -> Result<()> {
        let id = self
            .agent
            .server
            .as_mut()
            .context("Codex is disconnected")?
            .request(method, params)?;
        self.agent.pending.insert(id, pending);
        Ok(())
    }

    pub fn voice(&mut self) -> Result<()> {
        if self.recorder.is_some() {
            return self.finish_recording();
        }
        ensure!(
            !self.voice_busy(),
            "Whisper is processing the previous recording"
        );
        self.config.voice.resolve()?;
        self.recorder = Some(Recorder::start()?);
        self.voice_session = Some(self.session.id.clone());
        self.status = "Recording for local Whisper".into();
        Ok(())
    }

    fn finish_recording(&mut self) -> Result<()> {
        let recorder = self.recorder.take().context("No active recording")?;
        let (samples, rate) = recorder.stop()?;
        let whisper = self.config.voice.resolve()?;
        let (tx, session) = (
            self.tx.clone(),
            self.voice_session
                .take()
                .context("Missing dictation session")?,
        );
        self.voice_job = Some(tokio::spawn(async move {
            let result = async {
                let work = tempfile::tempdir()?;
                let wav = work.path().join("dictation.wav");
                let target = wav.clone();
                tokio::task::spawn_blocking(move || voice::write_pcm(&target, &samples, rate))
                    .await??;
                whisper.transcribe(&wav, work.path()).await
            }
            .await;
            let _ = tx.send(Job::Voice(session, result)).await;
        }));
        self.status = "Whisper is transcribing locally…".into();
        Ok(())
    }

    pub fn cancel_voice(&mut self) {
        self.recorder = None;
        self.voice_session = None;
        if let Some(task) = self.voice_job.take() {
            task.abort();
        }
        self.status = "Voice input cancelled".into();
    }

    pub fn speak(&mut self) -> Result<()> {
        ensure!(
            self.speech_job.is_none(),
            "Speech playback is already active"
        );
        let entry = self
            .history
            .iter()
            .rev()
            .find(|entry| entry.kind == "assistant")
            .context("There is no assistant reply on this page")?;
        let text: String = entry.body.chars().take(5000).collect();
        let tx = self.tx.clone();
        self.speech_job = Some(tokio::spawn(async move {
            let _ = tx.send(Job::Speak(platform::speak(text).await)).await;
        }));
        self.status = "Reading the latest response…".into();
        Ok(())
    }

    pub fn tick(&mut self) -> bool {
        let animated =
            self.theme.motion && (self.agent.busy() || self.loading() || self.voice_busy());
        if self
            .recorder
            .as_ref()
            .is_some_and(|recorder| recorder.started.elapsed() >= voice::MAX_RECORDING)
            && let Err(error) = self.finish_recording()
        {
            self.error(error);
        }
        if self.view == View::Jarvis
            && self.last_monitor.elapsed() >= Duration::from_secs(2)
            && let Some(mut monitor) = self.monitor.take()
        {
            self.last_monitor = Instant::now();
            let (root, tx) = (self.root.clone(), self.tx.clone());
            tokio::task::spawn_blocking(move || {
                let snapshot = monitor.snapshot(&root);
                let _ = tx.blocking_send(Job::Monitor(monitor, snapshot));
            });
        }
        animated || self.recorder.is_some()
    }

    pub fn quit(&mut self) {
        if self.agent.busy()
            || self.terminal.process.is_some()
            || self.loading()
            || self.voice_busy()
            || self.recorder.is_some()
        {
            self.modal = Some(Modal::Confirm(Confirm::Quit));
        } else {
            self.exit = true;
        }
    }

    pub async fn shutdown(&mut self) {
        self.recorder = None;
        if let Some((_, _, task)) = self.reply_job.take() {
            task.abort();
            let _ = task.await;
        }
        for task in [
            &mut self.models_job,
            &mut self.voice_job,
            &mut self.engine_job,
            &mut self.speech_job,
        ]
        .into_iter()
        .filter_map(Option::take)
        {
            task.abort();
            let _ = task.await;
        }
        if self.terminal.process.is_some() {
            let _ = self.terminate_command();
        }
        if let Some(server) = self.agent.server.take() {
            server.shutdown().await;
        }
    }
}

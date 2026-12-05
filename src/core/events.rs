use anyhow::{Context, Result};

use crate::{
    agent::Pending,
    providers::{AgentProvider, Event},
};

use super::{App, Job, Modal, View};

impl App {
    pub fn job(&mut self, job: Job) -> Result<()> {
        match job {
            Job::Engine(result) => {
                self.engine_job = None;
                let queued_command = self.queued_command.take();
                self.agent.server = Some(result?);
                self.status = "Local command runner ready".into();
                if let Some(command) = queued_command {
                    self.run_command(command)?;
                }
            }
            Job::Models(generation, backend, result)
                if backend == self.backend && generation == self.models_generation =>
            {
                self.models_job = None;
                self.models = result?;
                self.model = 0;
                if self.models.is_empty() {
                    self.status = format!("{} has no installed text models", backend.label());
                } else {
                    let saved = self.storage.setting(&format!("model:{}", backend.key()))?;
                    self.model = self
                        .models
                        .iter()
                        .position(|model| Some(&model.id) == saved.as_ref())
                        .unwrap_or_default();
                    if self.modal.is_none() {
                        self.modal = Some(Modal::Models {
                            selected: self.model,
                        });
                    }
                    self.status = format!("{} model catalog loaded", backend.label());
                }
            }
            Job::ModelSession(generation, session, id) if generation == self.reply_generation => {
                self.model_session(&session, id)?
            }
            Job::ModelText(generation, session, text) if generation == self.reply_generation => {
                self.model_text(&session, &text)
            }
            Job::ModelDone(generation, session, result) if generation == self.reply_generation => {
                self.model_done(&session, result)?
            }
            Job::Diff(root, result) if root == self.root => {
                self.diff = result.unwrap_or_else(|error| error.to_string());
            }
            Job::Tree(root, generation, result)
                if root == self.root && generation == self.tree_generation =>
            {
                self.files = result?;
                self.file_cursor = self.file_cursor.min(self.files.len().saturating_sub(1));
            }
            Job::Preview(root, path, result)
                if root == self.root
                    && self
                        .files
                        .get(self.file_cursor)
                        .is_some_and(|file| file.path == path) =>
            {
                self.preview = Some((path, result.unwrap_or_else(|error| error.to_string())));
                self.work_scroll = 0;
            }
            Job::Voice(session, result) => {
                if self.voice_job.take().is_none() {
                    return Ok(());
                }
                let target = if self.session.id == session {
                    &mut self.draft
                } else {
                    self.drafts.entry(session).or_default()
                };
                let transcript = result?;
                if !target.is_empty() && !target.ends_with(char::is_whitespace) {
                    target.push(' ');
                }
                target.push_str(&transcript);
                self.status = "Whisper added text to the draft".into();
            }
            Job::Speak(result) => {
                self.speech_job = None;
                result?;
                self.status = "Speech playback finished".into();
            }
            Job::Monitor(monitor, text) => {
                self.monitor = Some(monitor);
                self.metrics = text;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn event(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Response { id, result } => {
                let Some(pending) = self.agent.pending.remove(&id) else {
                    return Ok(());
                };
                match (pending, result) {
                    (Pending::Command, Ok(response)) => {
                        let label = response["exitCode"].as_i64().map_or_else(
                            || "Command finished".into(),
                            |code| format!("Exit {code}"),
                        );
                        self.terminal.finish(&label);
                        self.refresh_tree(None);
                        if self.view == View::Changes {
                            self.refresh_diff();
                        }
                    }
                    (Pending::Command, Err(error)) => self.terminal.finish(&error),
                    (_, Err(error)) => anyhow::bail!("{error}"),
                    (_, Ok(_)) => {}
                }
            }
            Event::Notification { method, params } if method == "command/exec/outputDelta" => {
                self.terminal.delta(&params)
            }
            Event::Request { id, .. } => self
                .agent
                .server
                .as_mut()
                .context("Command runner disconnected")?
                .reject(id)?,
            Event::Disconnected => {
                if let Some(server) = self.agent.server.take() {
                    tokio::spawn(server.shutdown());
                }
                self.agent.pending.clear();
                if self.terminal.process.is_some() {
                    self.terminal.finish("Command runner disconnected");
                }
                self.status = "Command runner disconnected".into();
            }
            _ => {}
        }
        Ok(())
    }
}

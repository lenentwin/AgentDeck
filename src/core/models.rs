use anyhow::{Context, Result, ensure};

use crate::{
    agent::{MAX_TEXT, append_bounded},
    providers::{
        Backend,
        local::{Local, Message},
        opencode::{OpenCode, Update},
    },
    storage::Entry,
};

use super::{App, Confirm, Focus, Job, Modal};

impl App {
    pub fn choose_backend(&mut self, backend: Backend) -> Result<()> {
        ensure!(
            self.reply_job.is_none(),
            "Finish or cancel the current reply before changing providers"
        );
        if let Some(task) = self.models_job.take() {
            task.abort();
        }
        self.storage.set("backend", backend.key())?;
        self.backend = backend;
        self.models.clear();
        self.model = 0;
        self.load_models()
    }

    pub fn load_models(&mut self) -> Result<()> {
        ensure!(
            self.models_job.is_none(),
            "The model catalog is already loading"
        );
        let (backend, config, home, tx) = (
            self.backend,
            self.config.clone(),
            self.home.clone(),
            self.tx.clone(),
        );
        self.status = format!("Loading {} models…", backend.label());
        self.models_generation += 1;
        let generation = self.models_generation;
        self.models_job = Some(tokio::spawn(async move {
            let result = async {
                if let Some(server) = backend.local() {
                    Local::new(&config.local, server)?.models().await
                } else {
                    OpenCode::new(config.opencode.as_deref(), &home)?
                        .models()
                        .await
                }
            }
            .await;
            let _ = tx.send(Job::Models(generation, backend, result)).await;
        }));
        Ok(())
    }

    pub fn pick_model(&mut self, index: usize) -> Result<()> {
        let model = self.models.get(index).context("No model selected")?;
        self.storage
            .set(&format!("model:{}", self.backend.key()), &model.id)?;
        self.model = index;
        self.status = format!("Selected {}", model.name);
        self.focus = Focus::Input;
        Ok(())
    }

    pub fn open_code_login(&mut self) -> Result<()> {
        ensure!(
            self.reply_job.is_none() && self.terminal.process.is_none() && !self.loading(),
            "Finish active operations before opening OpenCode login"
        );
        self.login = Some(OpenCode::new(self.config.opencode.as_deref(), &self.home)?);
        Ok(())
    }

    pub fn login_finished(&mut self, success: bool) -> Result<()> {
        self.consent.clear();
        if success {
            self.choose_backend(Backend::OpenCode)
        } else {
            self.status = "OpenCode Zen login did not complete".into();
            Ok(())
        }
    }

    pub fn submit(&mut self) -> Result<()> {
        let prompt = self.draft.trim();
        if prompt.is_empty() {
            return Ok(());
        }
        ensure!(prompt.len() <= 64 * 1024, "Keep each prompt below 64 KiB");
        ensure!(
            self.reply_job.is_none(),
            "Finish or cancel the current reply first"
        );
        ensure!(
            !self.models.is_empty(),
            "Press F12 to load models for the selected provider"
        );
        ensure!(
            self.session
                .account
                .as_deref()
                .is_none_or(|key| key == self.backend.key()),
            "This session belongs to another provider. Press F2 to start a new one."
        );
        let session = self.session.id.clone();
        let prompt = prompt.to_owned();
        if self.backend == Backend::OpenCode && !self.consent.contains(&session) {
            self.modal = Some(Modal::Confirm(Confirm::Send { session, prompt }));
            return Ok(());
        }
        self.send(session, prompt)
    }

    pub(super) fn send(&mut self, session: String, prompt: String) -> Result<()> {
        ensure!(
            session == self.session.id,
            "Return to the original session to send the draft"
        );
        let model = self
            .models
            .get(self.model)
            .context("Choose a model with F12")?
            .id
            .clone();
        let backend = self.backend;
        let native_session = self.session.thread.clone();
        // Local servers take the conversation with each request. Bound the text
        // context and keep chronological order. OpenCode resumes its own session.
        let mut history = Vec::new();
        if backend.local().is_some() {
            let mut size = 0;
            for (_, entry) in self.storage.page(&session, i64::MAX)?.into_iter().rev() {
                if !matches!(entry.kind.as_str(), "user" | "assistant") {
                    continue;
                }
                size += entry.body.len();
                if size > 24 * 1024 {
                    break;
                }
                history.push(entry);
            }
            history.reverse();
        }
        self.storage
            .bind(&session, native_session.as_deref(), backend.key())?;
        self.session.account = Some(backend.key().into());
        self.record(&session, Entry::new("user", "You", &prompt))?;
        self.refresh_lists()?;
        self.draft.clear();
        self.focus = Focus::Input;
        self.status = format!("Waiting for {}…", backend.label());
        self.agent.replies.insert(
            session.clone(),
            Entry::new("assistant", backend.label(), ""),
        );
        let (config, home, tx) = (self.config.clone(), self.home.clone(), self.tx.clone());
        self.reply_generation += 1;
        let generation = self.reply_generation;
        let task_session = session.clone();
        let task = tokio::spawn(async move {
            let result = async {
                if let Some(server) = backend.local() {
                    let mut messages: Vec<_> = history
                        .iter()
                        .map(|entry| Message {
                            role: if entry.kind == "user" {
                                "user"
                            } else {
                                "assistant"
                            },
                            content: &entry.body,
                        })
                        .collect();
                    messages.push(Message {
                        role: "user",
                        content: &prompt,
                    });
                    Local::new(&config.local, server)?
                        .chat(&model, &messages, |text| {
                            let (tx, session) = (tx.clone(), task_session.clone());
                            async move {
                                tx.send(Job::ModelText(generation, session, text)).await?;
                                Ok(())
                            }
                        })
                        .await
                } else {
                    OpenCode::new(config.opencode.as_deref(), &home)?
                        .chat(native_session.as_deref(), &model, &prompt, |update| {
                            let (tx, session) = (tx.clone(), task_session.clone());
                            async move {
                                let event = match update {
                                    Update::Session(id) => {
                                        Job::ModelSession(generation, session, id)
                                    }
                                    Update::Text(text) => Job::ModelText(generation, session, text),
                                };
                                tx.send(event).await?;
                                Ok(())
                            }
                        })
                        .await
                }
            }
            .await;
            let _ = tx
                .send(Job::ModelDone(generation, task_session, result))
                .await;
        });
        self.reply_job = Some((generation, session, task));
        Ok(())
    }

    pub fn interrupt(&mut self) -> Result<()> {
        let session = self
            .reply_job
            .as_ref()
            .map(|(_, session, _)| session.as_str())
            .context("No model reply is active")?;
        ensure!(
            session == self.session.id,
            "Switch to the running session before cancelling its reply"
        );
        let (_, session, task) = self.reply_job.take().context("No active reply")?;
        task.abort();
        self.save_reply(&session)?;
        self.status = "Reply cancelled".into();
        Ok(())
    }

    pub(super) fn model_session(&mut self, session: &str, native: String) -> Result<()> {
        if self
            .reply_job
            .as_ref()
            .is_some_and(|(_, active, _)| active == session)
        {
            self.storage
                .bind(session, Some(&native), Backend::OpenCode.key())?;
            if self.session.id == session {
                self.session.thread = Some(native);
            }
            self.refresh_lists()?;
        }
        Ok(())
    }

    pub(super) fn model_text(&mut self, session: &str, text: &str) {
        if let Some(reply) = self.agent.replies.get_mut(session) {
            append_bounded(&mut reply.body, text, MAX_TEXT);
        }
    }

    pub(super) fn model_done(&mut self, session: &str, result: Result<()>) -> Result<()> {
        if self
            .reply_job
            .as_ref()
            .is_none_or(|(_, active, _)| active != session)
        {
            return Ok(());
        }
        self.reply_job = None;
        self.save_reply(session)?;
        if let Err(error) = result {
            self.record(
                session,
                Entry::new("notice", "Provider error", format!("{error:#}")),
            )?;
            return Err(error);
        }
        self.status = format!("{} finished", self.backend.label());
        Ok(())
    }

    fn save_reply(&mut self, session: &str) -> Result<()> {
        if let Some(reply) = self.agent.replies.remove(session)
            && !reply.body.trim().is_empty()
        {
            self.record(session, reply)?;
        }
        Ok(())
    }
}

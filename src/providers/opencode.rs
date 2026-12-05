use std::{
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use tokio::process::Command;

use super::{Event, Model, rpc::Rpc};

pub struct OpenCode {
    executable: PathBuf,
    directory: PathBuf,
}

impl OpenCode {
    pub fn new(configured: Option<&Path>, data: &Path) -> Result<Self> {
        let executable = locate(configured)?;
        let directory = data.join("opencode-chat");
        std::fs::create_dir_all(&directory)?;
        Ok(Self {
            executable,
            directory,
        })
    }

    pub fn login(&self) -> Command {
        let mut command = Command::new(&self.executable);
        command
            .args(["--standalone", "auth", "login", "opencode"])
            .current_dir(&self.directory)
            .kill_on_drop(true);
        command
    }

    async fn start(&self) -> Result<Rpc> {
        let mut command = Command::new(&self.executable);
        command
            .arg("acp")
            .current_dir(&self.directory)
            .env(
                "OPENCODE_CONFIG_CONTENT",
                json!({
                    "permissions": [{"action":"*","resource":"*","effect":"deny"}],
                    "policies": [{"action":"tool.use","resource":"*","effect":"deny"}],
                })
                .to_string(),
            )
            .env("OPENCODE_DISABLE_PROJECT_CONFIG", "1")
            .env("OPENCODE_DISABLE_AUTOUPDATE", "1");
        let mut rpc = Rpc::spawn(command, true)?;
        let result = query(&mut rpc, "initialize", json!({
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": {"name":"AgentDeck","title":"AgentDeck","version":env!("CARGO_PKG_VERSION")}
        })).await;
        match result {
            Ok(value) if value["protocolVersion"] == 1 => Ok(rpc),
            other => {
                rpc.shutdown().await;
                other?;
                bail!("OpenCode does not support ACP version 1");
            }
        }
    }

    pub async fn models(&self) -> Result<Vec<Model>> {
        let mut rpc = self.start().await?;
        let result = async {
            let session = self.open_session(&mut rpc, None).await?;
            let models = zen_models(&session);
            if let Some(id) = session["sessionId"].as_str() {
                // This empty catalog session is created here and never stored in AgentDeck.
                let _ = query(&mut rpc, "session/delete", json!({"sessionId":id})).await;
            }
            models
        }
        .await;
        rpc.shutdown().await;
        result
    }

    async fn open_session(&self, rpc: &mut Rpc, existing: Option<&str>) -> Result<Value> {
        let mut params = json!({"cwd":self.directory,"mcpServers":[]});
        if let Some(id) = existing {
            params["sessionId"] = json!(id);
            query(rpc, "session/load", params).await
        } else {
            query(rpc, "session/new", params).await
        }
    }

    pub async fn chat<F, Fut>(
        &self,
        existing: Option<&str>,
        model: &str,
        prompt: &str,
        mut publish: F,
    ) -> Result<()>
    where
        F: FnMut(Update) -> Fut,
        Fut: Future<Output = Result<()>>,
    {
        ensure!(
            model.starts_with("opencode/"),
            "Choose a model from OpenCode Zen"
        );
        ensure!(
            !prompt.trim_start().starts_with('/'),
            "OpenCode slash commands are available in its own terminal interface"
        );
        let mut rpc = self.start().await?;
        let outcome = async {
            let session = self.open_session(&mut rpc, existing).await?;
            let id = existing
                .or_else(|| session["sessionId"].as_str())
                .context("OpenCode did not return a session ID")?;
            let choices = zen_models(&session)?;
            ensure!(
                choices.iter().any(|entry| entry.id == model),
                "The selected OpenCode Zen model is no longer available. Refresh the list with F12."
            );
            query(
                &mut rpc,
                "session/set_config_option",
                json!({"sessionId":id,"configId":"model","value":model}),
            )
            .await?;
            publish(Update::Session(id.into())).await?;
            let request = rpc.request(
                "session/prompt",
                json!({"sessionId":id,"prompt":[{"type":"text","text":prompt}]}),
            )?;
            tokio::time::timeout(Duration::from_secs(300), async {
                let mut got_text = false;
                loop {
                    match rpc.recv().await {
                        Some(Event::Response { id: reply, result }) if reply == request => {
                            let reply = result.map_err(anyhow::Error::msg)?;
                            ensure!(
                                got_text,
                                "OpenCode finished without a text reply ({})",
                                reply["stopReason"].as_str().unwrap_or("unknown")
                            );
                            return Ok(());
                        }
                        Some(Event::Notification { method, params })
                            if method == "session/update" && params["sessionId"] == id =>
                        {
                            let update = &params["update"];
                            if update["sessionUpdate"] == "agent_message_chunk"
                                && let Some(text) = update["content"]["text"]
                                    .as_str()
                                    .filter(|text| !text.is_empty())
                            {
                                got_text = true;
                                publish(Update::Text(text.into())).await?;
                            }
                        }
                        Some(Event::Request { id, method, params }) => {
                            reject_request(&mut rpc, id, &method, &params)?
                        }
                        Some(Event::Disconnected) | None => {
                            bail!("OpenCode exited while generating a reply")
                        }
                        _ => {}
                    }
                }
            })
            .await
            .context("The OpenCode reply timed out")?
        }
        .await;
        rpc.shutdown().await;
        outcome
    }
}

pub enum Update {
    Session(String),
    Text(String),
}

async fn query(rpc: &mut Rpc, method: &str, params: Value) -> Result<Value> {
    let request = rpc.request(method, params)?;
    tokio::time::timeout(Duration::from_secs(35), async {
        loop {
            match rpc.recv().await {
                Some(Event::Response { id, result }) if id == request => {
                    return result.map_err(anyhow::Error::msg);
                }
                Some(Event::Request { id, method, params }) => {
                    reject_request(rpc, id, &method, &params)?
                }
                Some(Event::Disconnected) | None => bail!("OpenCode exited during {method}"),
                _ => {}
            }
        }
    })
    .await
    .with_context(|| format!("OpenCode did not respond to {method}"))?
}

fn reject_request(rpc: &mut Rpc, id: Value, method: &str, params: &Value) -> Result<()> {
    if method == "session/request_permission" {
        let rejection = params["options"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|option| option["kind"] == "reject_once")
            .and_then(|option| option["optionId"].as_str());
        let outcome = rejection.map_or_else(
            || json!({"outcome":"cancelled"}),
            |id| json!({"outcome":"selected","optionId":id}),
        );
        return rpc.push(json!({"id":id,"result":{"outcome":outcome}}));
    }
    rpc.push(
        json!({"id":id,"error":{"code":-32601,"message":"This AgentDeck mode supports text only"}}),
    )
}

fn zen_models(session: &Value) -> Result<Vec<Model>> {
    let options = session["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|option| option["id"] == "model")
        .context("OpenCode did not publish its model catalog. Use OpenCode 2.x.")?;
    let choices = options["options"]
        .as_array()
        .context("Invalid OpenCode model choices")?;
    let mut models = Vec::new();
    for row in choices.iter().flat_map(|row| {
        row["options"]
            .as_array()
            .map_or_else(|| std::slice::from_ref(row), Vec::as_slice)
    }) {
        if let Some(id) = row["value"]
            .as_str()
            .filter(|value| value.starts_with("opencode/"))
        {
            models.push(Model {
                id: id.into(),
                name: row["name"].as_str().unwrap_or(id).into(),
            });
        }
    }
    ensure!(
        !models.is_empty(),
        "No OpenCode Zen models available. Use F3 to connect OpenCode Zen first."
    );
    Ok(models)
}

fn locate(configured: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = configured {
        return dunce::canonicalize(path)
            .context("The configured OpenCode executable could not be found");
    }
    #[cfg(windows)]
    {
        if let Ok(path) = which::which("opencode.exe") {
            return Ok(path);
        }
        if let Ok(wrapper) = which::which("opencode.cmd")
            && let Some(parent) = wrapper.parent()
        {
            for entry in [
                "@opencode/cli/bin/opencode.exe",
                "opencode-ai/bin/opencode.exe",
            ] {
                let executable = parent.join("node_modules").join(entry);
                if executable.is_file() {
                    return Ok(executable);
                }
            }
        }
    }
    #[cfg(not(windows))]
    if let Ok(path) = which::which("opencode") {
        return Ok(path);
    }
    bail!("Install OpenCode 2.x and put it on PATH, or set opencode in config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_exposes_zen_models_from_flat_and_grouped_choices() -> Result<()> {
        let result = zen_models(&json!({"configOptions":[{"id":"model","options":[
            {"value":"openai/not-zen","name":"OpenAI"},
            {"value":"opencode/first","name":"First"},
            {"group":"Zen","options":[{"value":"opencode/second","name":"Second"}]}
        ]}]}))?;
        assert_eq!(
            result
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            ["opencode/first", "opencode/second"]
        );
        Ok(())
    }
}

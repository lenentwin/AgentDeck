use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use tokio::process::Command;

use crate::config::Config;

use super::{AgentProvider, Event, rpc::Rpc};

pub const PERMISSIONS: &str = "agentdeck-project";

pub struct Codex(Rpc);

impl Codex {
    pub async fn start(settings: &Config, data: &Path) -> Result<Self> {
        let executable = locate(settings.codex.as_deref())?;
        let home = data.join("codex");
        std::fs::create_dir_all(&home)?;
        let mut command = Command::new(executable);
        command
            .args(["app-server", "--listen", "stdio://"])
            .current_dir(data)
            .env("CODEX_HOME", &home)
            .env("RUST_LOG", "off")
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY")
            .env_remove("CODEX_ACCESS_TOKEN")
            .env_remove("OPENAI_BASE_URL")
            .env_remove("CHATGPT_BASE_URL")
            .env_remove("ACCESS_TOKEN");

        for value in [
            "analytics.enabled=false",
            "feedback.enabled=false",
            "check_for_update_on_startup=false",
            "web_search=\"disabled\"",
            "allow_login_shell=false",
            "approval_policy=\"on-request\"",
            "approvals_reviewer=\"user\"",
            "shell_environment_policy.inherit=\"core\"",
            "shell_environment_policy.exclude=[\"ACCESS_TOKEN\",\"*TOKEN*\",\"*SECRET*\",\"*PASSWORD*\",\"*API_KEY*\",\"*CREDENTIAL*\",\"CODEX_HOME\"]",
            "features.hooks=false",
            "features.apps=false",
            "features.plugins=false",
            "features.use_legacy_landlock=false",
            "default_permissions=\"agentdeck-project\"",
            "permissions.agentdeck-project={extends=\":workspace\",filesystem={\":root\"=\"deny\",\":minimal\"=\"read\",\":tmpdir\"=\"deny\",\":slash_tmp\"=\"deny\"},network={enabled=false}}",
        ] {
            command.args(["-c", value]);
        }
        #[cfg(windows)]
        command.args(["-c", "windows.sandbox=\"elevated\""]);

        let mut rpc = Rpc::spawn(command, false)?;
        if let Err(error) = rpc.initialize().await {
            rpc.shutdown().await;
            return Err(error);
        }
        Ok(Self(rpc))
    }

    pub async fn probe(settings: &Config, home: &Path, root: &Path) -> Result<()> {
        let mut provider = Self::start(settings, home).await?;
        let outcome = async {
            let id = provider.request("permissionProfile/list", json!({"cwd":root}))?;
            let response = provider.wait_response(id).await?;
            let list = response["data"]
                .as_array()
                .context("Codex did not return permission profiles")?;
            ensure!(
                list.iter()
                    .any(|entry| entry["id"] == PERMISSIONS && entry["allowed"] == true),
                "The AgentDeck project profile is unavailable or blocked by Codex requirements"
            );
            println!("Codex App Server initialized. AgentDeck project profile available.");
            #[cfg(windows)]
            {
                let id = provider.request("windowsSandbox/readiness", Value::Null)?;
                let result = provider.wait_response(id).await?;
                let status = result["status"].as_str().unwrap_or("unknown");
                println!("Windows sandbox: {status}");
                if status == "updateRequired" {
                    println!("Run agentdeck --setup-sandbox to start the official Codex setup.");
                }
            }
            Ok(())
        }
        .await;
        provider.shutdown().await;
        outcome
    }

    #[cfg(windows)]
    pub async fn setup_windows(settings: &Config, data: &Path) -> Result<()> {
        let mut provider = Self::start(settings, data).await?;
        let outcome = async {
            let id = provider.request("windowsSandbox/readiness", Value::Null)?;
            let result = provider.wait_response(id).await?;
            if result["status"] == "ready" {
                println!("The Codex Windows sandbox is ready.");
                return Ok(());
            }
            ensure!(
                result["status"] == "updateRequired",
                "Windows sandbox setup is unavailable"
            );
            let id = provider.request("windowsSandbox/setupStart", json!({"mode":"elevated"}))?;
            println!("Waiting for Codex Windows sandbox setup. Windows may show a UAC prompt.");
            tokio::time::timeout(Duration::from_secs(240), async {
                loop {
                    match provider.recv().await {
                        Some(Event::Response {
                            id: other,
                            result: Err(error),
                        }) if other == id => bail!("{error}"),
                        Some(Event::Notification { method, params })
                            if method == "windowsSandbox/setupCompleted" =>
                        {
                            ensure!(
                                params["success"] == true,
                                "Sandbox setup failed: {}",
                                params["error"].as_str().unwrap_or("unknown error")
                            );
                            println!("The Codex Windows sandbox is ready.");
                            return Ok(());
                        }
                        Some(Event::Disconnected) | None => {
                            bail!("Codex disconnected during sandbox setup")
                        }
                        _ => {}
                    }
                }
            })
            .await
            .context("Windows sandbox setup timed out")?
        }
        .await;
        provider.shutdown().await;
        outcome
    }

    async fn wait_response(&mut self, id: u64) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                match self.recv().await {
                    Some(Event::Response { id: other, result }) if other == id => {
                        return result.map_err(anyhow::Error::msg);
                    }
                    Some(Event::Disconnected) | None => bail!("Codex disconnected"),
                    _ => {}
                }
            }
        })
        .await
        .context("Codex probe timed out")?
    }
}

impl AgentProvider for Codex {
    fn request(&mut self, method: &'static str, params: Value) -> Result<u64> {
        self.0.request(method, params)
    }
    fn reject(&mut self, id: Value) -> Result<()> {
        self.0
            .push(json!({"id": id, "error":{"code":-32601,"message":"Unsupported client request"}}))
    }
    async fn recv(&mut self) -> Option<Event> {
        self.0.recv().await
    }
    async fn shutdown(self) {
        self.0.shutdown().await;
    }
}

fn locate(configured: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = configured {
        ensure!(path.is_file(), "Configured Codex executable does not exist");
        return Ok(path.to_owned());
    }
    #[cfg(windows)]
    {
        if let Ok(path) = which::which("codex.exe") {
            return Ok(path);
        }
        // npm's .cmd shim cannot be spawned as a native executable. Locate the
        // same vendor binary the official npm package would launch.
        if let Ok(wrapper) = which::which("codex.cmd") {
            let arch = if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x64"
            };
            let target = if cfg!(target_arch = "aarch64") {
                "aarch64"
            } else {
                "x86_64"
            };
            let vendor =
                format!("@openai/codex-win32-{arch}/vendor/{target}-pc-windows-msvc/bin/codex.exe");
            if let Some(parent) = wrapper.parent() {
                let package = parent.join("node_modules");
                for directory in [package.join("@openai/codex/node_modules"), package] {
                    let executable = directory.join(&vendor);
                    if executable.is_file() {
                        return Ok(executable);
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    if let Ok(path) = which::which("codex") {
        return Ok(path);
    }
    bail!("Install Codex CLI or set the native executable path with codex = \"…\" in config.toml")
}

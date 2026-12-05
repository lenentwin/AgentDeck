use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::{providers::local, themes, voice};

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub codex: Option<PathBuf>,
    pub opencode: Option<PathBuf>,
    pub local: local::Settings,
    pub voice: voice::Config,
    pub theme: themes::ThemeConfig,
    pub keys: BTreeMap<String, String>,
    pub commands: BTreeMap<String, Vec<String>>,
    pub mcp_servers: BTreeMap<String, toml::Value>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let directory = path.parent().context("Missing settings directory")?;
        let contents = match std::fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        let mut config: Self = toml::from_str(&contents).map_err(|error| {
            anyhow::anyhow!("Invalid AgentDeck configuration: {}", error.message())
        })?;
        for value in [
            &mut config.codex,
            &mut config.opencode,
            &mut config.voice.model,
            &mut config.voice.executable,
        ]
        .into_iter()
        .flatten()
        {
            if value.is_relative() {
                *value = directory.join(&*value);
            }
        }
        for (name, argv) in &config.commands {
            ensure!(
                !argv.is_empty() && Path::new(&argv[0]).is_absolute(),
                "Command {name} requires an absolute executable path"
            );
        }
        let paths = [
            Some(directory.join("voice")),
            std::env::current_exe()
                .ok()
                .and_then(|path| path.parent().map(|directory| directory.join("voice"))),
        ];
        if config.voice.executable.is_none() {
            let name = if cfg!(windows) {
                "whisper-cli.exe"
            } else {
                "whisper-cli"
            };
            config.voice.executable = paths
                .iter()
                .flatten()
                .map(|root| root.join("Release").join(name))
                .find(|path| path.is_file());
        }
        if config.voice.model.is_none() && std::env::var_os("AGENTDECK_WHISPER_MODEL").is_none() {
            config.voice.model = paths
                .iter()
                .flatten()
                .map(|root| root.join("ggml-base.bin"))
                .find(|path| path.is_file());
        }
        for (name, server) in &config.mcp_servers {
            ensure!(
                name.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
                "Invalid MCP server name"
            );
            let table = server
                .as_table()
                .context("Each MCP entry must be a table")?;
            ensure!(
                !table.contains_key("env") && !table.contains_key("http_headers"),
                "MCP server {name} contains inline credentials. Use the provider's OAuth or environment references."
            );
        }
        Ok(config)
    }
}

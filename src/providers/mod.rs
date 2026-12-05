pub mod codex;
pub mod local;
pub mod opencode;
mod rpc;

use anyhow::Result;
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Model {
    pub id: String,
    pub name: String,
}

pub trait AgentProvider {
    fn request(&mut self, method: &'static str, params: Value) -> Result<u64>;
    fn reject(&mut self, id: Value) -> Result<()>;
    async fn recv(&mut self) -> Option<Event>;
    async fn shutdown(self);
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Backend {
    OpenCode,
    #[default]
    Ollama,
    LmStudio,
}

impl Backend {
    pub const ALL: [Self; 3] = [Self::Ollama, Self::LmStudio, Self::OpenCode];

    pub fn key(self) -> &'static str {
        match self {
            Self::OpenCode => "opencode",
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenCode => "OpenCode Zen",
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio / local API",
        }
    }

    pub fn local(self) -> Option<local::Server> {
        match self {
            Self::OpenCode => None,
            Self::Ollama => Some(local::Server::Ollama),
            Self::LmStudio => Some(local::Server::LmStudio),
        }
    }
}

#[derive(Debug)]
pub enum Event {
    Response {
        id: u64,
        result: Result<Value, String>,
    },
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Disconnected,
}

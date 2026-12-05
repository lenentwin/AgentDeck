use std::{process::Stdio, time::Duration};

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc,
    task::JoinHandle,
};
use tokio_util::codec::{FramedRead, LinesCodec};

use super::Event;

pub struct Rpc {
    standard_jsonrpc: bool,
    next: u64,
    to_server: mpsc::Sender<Value>,
    from_server: mpsc::Receiver<Event>,
    worker: JoinHandle<()>,
}

impl Rpc {
    pub fn spawn(mut command: Command, standard_jsonrpc: bool) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("Could not start the provider process")?;
        let mut stdin = child.stdin.take().context("Missing app-server stdin")?;
        let stdout = child.stdout.take().context("Missing app-server stdout")?;
        let mut lines = FramedRead::new(
            BufReader::new(stdout),
            LinesCodec::new_with_max_length(16 << 20),
        );
        let (to_server, mut outgoing) = mpsc::channel::<Value>(64);
        let (incoming, from_server) = mpsc::channel(128);
        let worker = tokio::spawn(async move {
            loop {
                tokio::select! {
                    message = outgoing.recv() => {
                        let Some(message) = message else { break };
                        let mut bytes = message.to_string().into_bytes();
                        bytes.push(b'\n');
                        if stdin.write_all(&bytes).await.is_err() { break; }
                    }
                    line = lines.next() => {
                        let Some(Ok(line)) = line else { break };
                        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
                        if let Some(event) = decode(message)
                            && incoming.send(event).await.is_err() {
                            break;
                        }
                    }
                }
            }
            drop(stdin);
            if tokio::time::timeout(Duration::from_secs(2), child.wait())
                .await
                .is_err()
            {
                let _ = child.kill().await;
            }
            let _ = incoming.try_send(Event::Disconnected);
        });
        Ok(Self {
            standard_jsonrpc,
            next: 1,
            to_server,
            from_server,
            worker,
        })
    }

    pub fn request(&mut self, method: &str, params: Value) -> Result<u64> {
        let id = self.next;
        self.push(json!({"id": id, "method": method, "params": params}))?;
        self.next += 1;
        Ok(id)
    }

    pub fn push(&mut self, mut message: Value) -> Result<()> {
        if self.standard_jsonrpc {
            message["jsonrpc"] = json!("2.0");
        }
        // Never include a rejected message in an error string.
        self.to_server.try_send(message).map_err(|error| {
            if matches!(error, mpsc::error::TrySendError::Full(_)) {
                anyhow::anyhow!("Provider request queue is full")
            } else {
                anyhow::anyhow!("Provider process disconnected")
            }
        })
    }

    pub async fn recv(&mut self) -> Option<Event> {
        self.from_server.recv().await
    }

    pub async fn shutdown(self) {
        drop(self.to_server);
        let mut worker = self.worker;
        let mut from_server = self.from_server;
        let done = tokio::time::timeout(Duration::from_secs(3), async {
            while from_server.recv().await.is_some() {}
            let _ = (&mut worker).await;
        })
        .await;
        if done.is_err() {
            worker.abort();
            let _ = worker.await;
        }
    }

    pub async fn initialize(&mut self) -> Result<()> {
        let id = self.request("initialize", json!({
            "clientInfo": {"name": "AgentDeck", "title": "AgentDeck", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": true}
        }))?;
        let result = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                match self.recv().await {
                    Some(Event::Response {
                        id: response,
                        result,
                    }) if response == id => break result.map_err(anyhow::Error::msg),
                    Some(Event::Disconnected) | None => {
                        bail!("Codex App Server closed before initialize")
                    }
                    _ => {}
                }
            }
        })
        .await
        .context("Codex initialization timed out")?;
        result?;
        self.push(json!({"method":"initialized"}))
    }
}

fn decode(mut value: Value) -> Option<Event> {
    let id = value["id"].take();
    if let Some(method) = value["method"].as_str().map(str::to_owned) {
        let params = value["params"].take();
        return Some(if id.is_null() {
            Event::Notification { method, params }
        } else {
            Event::Request { id, method, params }
        });
    }
    let id = id.as_u64()?;
    let result = if value.get("error").is_some() {
        Err(value["error"]["message"]
            .as_str()
            .unwrap_or("Codex request failed")
            .to_owned())
    } else {
        Ok(value["result"].take())
    };
    Some(Event::Response { id, result })
}

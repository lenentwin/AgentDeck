use std::{future::Future, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::{Host, Url};

use super::Model;

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub ollama: String,
    pub lm_studio: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ollama: "http://127.0.0.1:11434".into(),
            lm_studio: "http://127.0.0.1:1234".into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Server {
    Ollama,
    LmStudio,
}

#[derive(Serialize)]
pub struct Message<'a> {
    pub role: &'static str,
    pub content: &'a str,
}

pub struct Local {
    http: Client,
    base: Url,
    server: Server,
}

impl Local {
    pub fn new(settings: &Settings, server: Server) -> Result<Self> {
        let address = match server {
            Server::Ollama => &settings.ollama,
            Server::LmStudio => &settings.lm_studio,
        };
        let base = Url::parse(address).context("Invalid local model server address")?;
        let loopback = match base.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        ensure!(
            base.scheme() == "http" && loopback,
            "Use a loopback address such as http://127.0.0.1:11434 for local models"
        );
        ensure!(
            base.username().is_empty()
                && base.password().is_none()
                && base.path() == "/"
                && base.query().is_none()
                && base.fragment().is_none(),
            "Enter a local server origin without credentials or a path"
        );
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(300))
            .build()?;
        Ok(Self { http, base, server })
    }

    pub async fn models(&self) -> Result<Vec<Model>> {
        let route = match self.server {
            Server::Ollama => "api/tags",
            Server::LmStudio => "v1/models",
        };
        let response = self
            .http
            .get(self.base.join(route)?)
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .context("Could not reach the local model server. Start it and refresh the models.")?;
        let catalog: Value = checked(response)
            .await?
            .json()
            .await
            .context("Invalid local model catalog")?;
        catalog_models(&catalog, self.server)
    }

    pub async fn chat<F, Fut>(
        &self,
        model: &str,
        messages: &[Message<'_>],
        mut on_text: F,
    ) -> Result<()>
    where
        F: FnMut(String) -> Fut,
        Fut: Future<Output = Result<()>>,
    {
        let mut response = checked(
            self.http
                .post(self.base.join("v1/chat/completions")?)
                .json(&json!({"model":model, "messages":messages, "stream":true}))
                .send()
                .await
                .context("The local model server did not start a reply")?,
        )
        .await?;
        let mut buffer = Vec::new();
        let mut got_text = false;
        let mut finished = false;
        while let Some(bytes) = response
            .chunk()
            .await
            .context("The local reply was interrupted")?
        {
            buffer.extend_from_slice(&bytes);
            let mut used = 0;
            while let Some(end) = buffer[used..].iter().position(|byte| *byte == b'\n') {
                let line = &buffer[used..used + end];
                used += end + 1;
                let Some(data) = line.strip_prefix(b"data:") else {
                    continue;
                };
                let data = std::str::from_utf8(data)?.trim();
                if data == "[DONE]" {
                    ensure!(got_text, "The local model returned no text");
                    return Ok(());
                }
                let chunk: Value =
                    serde_json::from_str(data).context("Invalid response from the local model")?;
                ensure!(
                    chunk["error"].is_null(),
                    "The local model reported an error while replying"
                );
                let choice = &chunk["choices"][0];
                if let Some(text) = choice["delta"]["content"]
                    .as_str()
                    .filter(|text| !text.is_empty())
                {
                    got_text = true;
                    on_text(text.into()).await?;
                }
                finished |= choice["finish_reason"].is_string();
            }
            buffer.drain(..used);
            ensure!(
                buffer.len() <= 1024 * 1024,
                "A local streaming event exceeded 1 MiB"
            );
        }
        ensure!(
            got_text && finished,
            "The local model closed its stream before finishing"
        );
        Ok(())
    }
}

fn catalog_models(result: &Value, server: Server) -> Result<Vec<Model>> {
    let rows = match server {
        Server::Ollama => &result["models"],
        Server::LmStudio => &result["data"],
    };
    let rows = rows
        .as_array()
        .context("The local server returned an invalid list of models")?;
    let mut models = Vec::new();
    for row in rows.iter().take(1000) {
        let id = match server {
            Server::Ollama => {
                if !row["remote_host"].is_null() || !row["remote_model"].is_null() {
                    continue;
                }
                row["name"].as_str().or_else(|| row["model"].as_str())
            }
            Server::LmStudio => row["id"].as_str(),
        };
        let Some(id) = id.filter(|id| {
            !id.is_empty()
                && id.len() <= 512
                && !id.chars().any(char::is_control)
                && !id.ends_with(":cloud")
                && !id.ends_with("-cloud")
        }) else {
            continue;
        };
        models.push(Model {
            id: id.into(),
            name: id.into(),
        });
    }
    models.sort_by(|first, second| first.name.cmp(&second.name));
    models.dedup_by(|first, second| first.id == second.id);
    Ok(models)
}

async fn checked(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    bail!(
        "The local model server returned HTTP {status}. Check the selected model and the server status."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_local_addresses_and_omits_cloud_models() {
        for endpoint in [
            "https://example.com",
            "http://localhost.example.com",
            "http://127.0.0.1@8.8.8.8",
            "http://user:pass@127.0.0.1",
        ] {
            assert!(
                Local::new(
                    &Settings {
                        ollama: endpoint.into(),
                        ..Settings::default()
                    },
                    Server::Ollama
                )
                .is_err()
            );
        }
        let result = catalog_models(&json!({"models":[
            {"name":"demo:latest"},{"name":"remote:cloud"},{"name":"remote:latest","remote_host":"https://example.com"}
        ]}), Server::Ollama).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].id, "demo:latest");
    }
}

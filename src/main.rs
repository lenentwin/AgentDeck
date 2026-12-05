mod agent;
mod config;
mod core;
mod platform;
mod providers;
mod storage;
mod terminal;
mod themes;
mod tui;
mod voice;
mod workspace;

use std::{fs::OpenOptions, io::IsTerminal, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};
use config::Config;
use directories::ProjectDirs;
use providers::{Backend, codex::Codex, local::Local, opencode::OpenCode};

const HELP: &str = "AgentDeck — a terminal workbench for OpenCode, local models and Whisper

  agentdeck [project-folder]      Open the terminal interface
  agentdeck --doctor [folder]    Check the optional Codex terminal sandbox
  agentdeck --models PROVIDER    List models from ollama, lmstudio or opencode
  agentdeck --transcribe FILE    Transcribe a WAV with local Whisper
  agentdeck --setup-sandbox      Initialize the Codex sandbox on Windows
  agentdeck --paths              Show the AgentDeck data and settings paths
  agentdeck --version            Show the version

Press F1 in the interface to find commands.";

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("AgentDeck: {error:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let option = args.first().and_then(|arg| arg.to_str());
    match option {
        Some("--help" | "-h") => {
            println!("{HELP}");
            return Ok(());
        }
        Some("--version" | "-V") => {
            println!("agentdeck {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }
    let data = std::env::var_os("AGENTDECK_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            ProjectDirs::from("", "", "AgentDeck").map(|dirs| dirs.data_local_dir().to_owned())
        })
        .context("No application data directory. Set AGENTDECK_HOME.")?;
    let settings = data.join("config.toml");
    if option == Some("--paths") {
        println!(
            "Data      {}\nSettings  {}",
            data.display(),
            settings.display()
        );
        return Ok(());
    }
    std::fs::create_dir_all(&data)?;
    let data = dunce::canonicalize(data)?;
    let config = Config::load(&data.join("config.toml"))?;
    if option == Some("--models") {
        let provider = args.get(1).and_then(|value| value.to_str());
        let backend = Backend::ALL
            .into_iter()
            .find(|backend| Some(backend.key()) == provider)
            .filter(|_| args.len() == 2)
            .context("Usage: agentdeck --models ollama|lmstudio|opencode")?;
        let models = if let Some(server) = backend.local() {
            Local::new(&config.local, server)?.models().await?
        } else {
            OpenCode::new(config.opencode.as_deref(), &data)?
                .models()
                .await?
        };
        for model in models {
            println!("{}", model.id);
        }
        return Ok(());
    }
    if option == Some("--transcribe") {
        ensure!(args.len() == 2, "Usage: agentdeck --transcribe FILE");
        let wav = dunce::canonicalize(PathBuf::from(&args[1])).context("Audio file is missing")?;
        let work = tempfile::tempdir()?;
        println!(
            "{}",
            config
                .voice
                .resolve()?
                .transcribe(&wav, work.path())
                .await?
        );
        return Ok(());
    }
    if option == Some("--doctor") {
        ensure!(args.len() <= 2, "Usage: agentdeck --doctor [folder]");
        let root = match args.get(1) {
            Some(path) => PathBuf::from(path),
            None => std::env::current_dir()?,
        };
        let root = workspace::project(&root)?;
        Codex::probe(&config, &data, &root).await?;
        println!(
            "Whisper: {}",
            match config.voice.resolve() {
                Ok(_) => "configured".into(),
                Err(error) => error.to_string(),
            }
        );
        return Ok(());
    }
    if option == Some("--setup-sandbox") {
        ensure!(args.len() == 1, "Usage: agentdeck --setup-sandbox");
        #[cfg(windows)]
        return Codex::setup_windows(&config, &data).await;
        #[cfg(not(windows))]
        bail!("Sandbox setup is handled by Codex on this operating system");
    }
    if args.len() > 1 || option.is_some_and(|argument| argument.starts_with('-')) {
        bail!("Unknown arguments. Run agentdeck --help.");
    }
    ensure!(
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
        "Run AgentDeck in an interactive terminal"
    );
    let lock = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(data.join("agentdeck.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .context("Another AgentDeck process is using this data directory")?;
    let (tx, rx) = tokio::sync::mpsc::channel(24);
    let root = args.first().map(PathBuf::from);
    tui::run(core::App::new(data, root, config, tx)?, rx).await
}

mod actions;
mod events;
mod models;

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Result, ensure};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::{
    agent::Agent,
    config::Config,
    platform::Monitor,
    providers::{Backend, Model, codex::Codex, opencode},
    storage::{Entry, Session, Storage},
    terminal::TerminalPanel,
    themes::Theme,
    voice::Recorder,
    workspace::{self, FileRow},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Files,
    Changes,
    Terminal,
    Jarvis,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Input,
    Projects,
    Sessions,
    Workbench,
    Journal,
}

pub struct Input {
    pub title: &'static str,
    pub value: String,
    pub action: InputAction,
}

#[derive(Clone, Copy)]
pub enum InputAction {
    Project,
    Search,
}

pub enum Confirm {
    Send { session: String, prompt: String },
    Command(Vec<String>),
    Quit,
}

pub enum Modal {
    Palette { query: String, selected: usize },
    Providers { selected: usize },
    Models { selected: usize },
    Confirm(Confirm),
    Input(Input),
}

pub enum Job {
    Engine(Result<Codex>),
    Models(u64, Backend, Result<Vec<Model>>),
    ModelSession(u64, String, String),
    ModelText(u64, String, String),
    ModelDone(u64, String, Result<()>),
    Diff(PathBuf, Result<String>),
    Tree(PathBuf, u64, Result<Vec<FileRow>>),
    Preview(PathBuf, PathBuf, Result<String>),
    Voice(String, Result<String>),
    Speak(Result<()>),
    Monitor(Box<Monitor>, String),
}

pub struct App {
    home: PathBuf,
    storage: Storage,
    config: Config,
    pub theme: Theme,
    pub backend: Backend,
    pub models: Vec<Model>,
    pub model: usize,
    pub status: String,
    pub agent: Agent,
    pub projects: Vec<PathBuf>,
    pub sessions: Vec<Session>,
    pub root: PathBuf,
    pub session: Session,
    pub history: VecDeque<Entry>,
    pub history_offset: usize,
    before: i64,
    pub has_older: bool,
    drafts: HashMap<String, String>,
    pub draft: String,
    pub focus: Focus,
    pub view: View,
    pub compact: bool,
    pub expand_tools: bool,
    pub modal: Option<Modal>,
    pub modal_scroll: usize,
    pub files: Vec<FileRow>,
    pub file_cursor: usize,
    pub expanded: BTreeSet<PathBuf>,
    pub searching: bool,
    tree_generation: u64,
    pub preview: Option<(PathBuf, String)>,
    pub work_scroll: usize,
    pub diff: String,
    pub metrics: String,
    monitor: Option<Box<Monitor>>,
    last_monitor: Instant,
    pub terminal: TerminalPanel,
    pub recorder: Option<Recorder>,
    voice_session: Option<String>,
    voice_job: Option<JoinHandle<()>>,
    models_job: Option<JoinHandle<()>>,
    models_generation: u64,
    reply_job: Option<(u64, String, JoinHandle<()>)>,
    reply_generation: u64,
    pub login: Option<opencode::OpenCode>,
    engine_job: Option<JoinHandle<()>>,
    speech_job: Option<JoinHandle<()>>,
    queued_command: Option<Vec<String>>,
    consent: BTreeSet<String>,
    pub exit: bool,
    tx: mpsc::Sender<Job>,
}

impl App {
    pub fn new(
        home: PathBuf,
        requested_root: Option<PathBuf>,
        config: Config,
        tx: mpsc::Sender<Job>,
    ) -> Result<Self> {
        let theme = Theme::new(&config.theme)?;
        let storage = Storage::open(&home.join("history.sqlite3"))?;
        let saved_backend = storage.setting("backend")?;
        let backend = Backend::ALL
            .into_iter()
            .find(|backend| Some(backend.key()) == saved_backend.as_deref())
            .unwrap_or_default();
        let projects = storage.projects()?;
        let last = storage
            .setting("last_project")?
            .map(PathBuf::from)
            .filter(|path| path.is_dir());
        let root =
            workspace::project(&requested_root.or(last).unwrap_or(std::env::current_dir()?))?;
        ensure!(
            root != home && !root.starts_with(&home) && !home.starts_with(&root),
            "Choose a project separate from AgentDeck's data folder"
        );
        storage.add_project(&root)?;
        storage.set("last_project", root.to_string_lossy().as_ref())?;
        let session = match storage.sessions(&root)?.into_iter().next() {
            Some(session) => session,
            None => storage.create_session(&root)?,
        };
        let mut app = Self {
            home,
            storage,
            config,
            theme,
            backend,
            models: Vec::new(),
            model: 0,
            status: "F11 provider · F12 models · F3 OpenCode login".into(),
            agent: Agent::default(),
            projects,
            sessions: Vec::new(),
            root,
            session,
            history: VecDeque::new(),
            history_offset: 0,
            before: i64::MAX,
            has_older: false,
            drafts: HashMap::new(),
            draft: String::new(),
            focus: Focus::Input,
            view: View::Files,
            compact: false,
            expand_tools: false,
            modal: None,
            modal_scroll: 0,
            files: Vec::new(),
            file_cursor: 0,
            expanded: BTreeSet::new(),
            searching: false,
            tree_generation: 0,
            preview: None,
            work_scroll: 0,
            diff: String::new(),
            metrics: "Sampling…".into(),
            monitor: Some(Box::default()),
            last_monitor: Instant::now(),
            terminal: TerminalPanel::default(),
            recorder: None,
            voice_session: None,
            voice_job: None,
            models_job: None,
            models_generation: 0,
            reply_job: None,
            reply_generation: 0,
            login: None,
            engine_job: None,
            speech_job: None,
            queued_command: None,
            consent: BTreeSet::new(),
            exit: false,
            tx,
        };
        app.refresh_lists()?;
        app.load_page(i64::MAX)?;
        app.refresh_tree(None);
        Ok(app)
    }

    fn refresh_lists(&mut self) -> Result<()> {
        self.projects = self.storage.projects()?;
        self.sessions = self.storage.sessions(&self.root)?;
        Ok(())
    }

    fn load_page(&mut self, before: i64) -> Result<()> {
        let page = self.storage.page(&self.session.id, before)?;
        self.before = page.first().map_or(before, |entry| entry.0);
        self.has_older = page.len() == crate::storage::PAGE;
        if !page.is_empty() || before == i64::MAX {
            self.history = page.into_iter().map(|(_, item)| item).collect();
            self.history_offset = 0;
        }
        Ok(())
    }

    fn record(&mut self, session: &str, item: Entry) -> Result<()> {
        self.storage.add(session, &item)?;
        if session == self.session.id && self.history_offset == 0 {
            self.load_page(i64::MAX)?;
        }
        Ok(())
    }

    pub fn page(&mut self, direction: i32) -> Result<()> {
        if direction == 0 {
            return self.load_page(i64::MAX);
        }
        if self.has_older {
            self.load_page(self.before)?;
        }
        Ok(())
    }

    pub fn pick_project(&mut self, path: &Path) -> Result<()> {
        let path = workspace::project(path)?;
        ensure!(
            path != self.home && !path.starts_with(&self.home) && !self.home.starts_with(&path),
            "Choose a project separate from AgentDeck's data folder"
        );
        ensure!(
            self.terminal.process.is_none(),
            "Stop the terminal command before switching projects"
        );
        self.storage.add_project(&path)?;
        self.storage
            .set("last_project", path.to_string_lossy().as_ref())?;
        let session = match self.storage.sessions(&path)?.into_iter().next() {
            Some(session) => session,
            None => self.storage.create_session(&path)?,
        };
        self.root = path;
        self.expanded.clear();
        self.preview = None;
        self.terminal = TerminalPanel::default();
        self.diff.clear();
        self.refresh_tree(None);
        self.switch_session(session)?;
        if self.view == View::Changes {
            self.refresh_diff();
        }
        Ok(())
    }

    pub fn switch_session(&mut self, session: Session) -> Result<()> {
        self.drafts
            .insert(self.session.id.clone(), std::mem::take(&mut self.draft));
        self.session = session;
        self.draft = self.drafts.remove(&self.session.id).unwrap_or_default();
        self.refresh_lists()?;
        self.load_page(i64::MAX)?;
        Ok(())
    }

    pub fn new_session(&mut self) -> Result<()> {
        let session = self.storage.create_session(&self.root)?;
        self.switch_session(session)?;
        self.focus = Focus::Input;
        Ok(())
    }

    pub fn key(&self, action: &str, default: &str) -> String {
        self.config
            .keys
            .get(action)
            .cloned()
            .unwrap_or_else(|| default.to_owned())
    }

    pub fn model_label(&self) -> &str {
        self.models
            .get(self.model)
            .map_or("Choose model", |model| model.name.as_str())
    }

    pub fn voice_busy(&self) -> bool {
        self.voice_job.is_some()
    }
    pub fn loading(&self) -> bool {
        self.models_job.is_some() || self.engine_job.is_some()
    }

    pub fn set_view(&mut self, view: View) {
        self.view = view;
        self.focus = Focus::Workbench;
        self.work_scroll = 0;
        self.compact = false;
        if view == View::Changes {
            self.refresh_diff();
        }
    }

    pub fn error(&mut self, error: anyhow::Error) {
        self.status = format!("{error:#}");
    }
}

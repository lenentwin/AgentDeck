use std::{
    collections::{BTreeSet, VecDeque},
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use tokio::{
    io::{AsyncReadExt, BufReader},
    process::Command,
};

const FILE_LIMIT: u64 = 128 * 1024;
const SCAN_LIMIT: usize = 12_000;

#[derive(Clone)]
pub struct FileRow {
    pub path: PathBuf,
    pub directory: bool,
    pub depth: usize,
}

pub fn project(path: &Path) -> Result<PathBuf> {
    let path =
        dunce::canonicalize(path).with_context(|| format!("Cannot open {}", path.display()))?;
    ensure!(path.is_dir(), "A project must be a directory");
    ensure!(path.parent().is_some(), "Choose a project folder");
    Ok(path)
}

pub fn scoped(root: &Path, path: &Path) -> Result<PathBuf> {
    let path = dunce::canonicalize(root.join(path))?;
    ensure!(path.starts_with(root), "Path resolves outside the project");
    Ok(path)
}

pub fn tree(root: &Path, expanded: &BTreeSet<PathBuf>) -> Result<Vec<FileRow>> {
    fn visit(
        root: &Path,
        directory: &Path,
        expanded: &BTreeSet<PathBuf>,
        depth: usize,
        rows: &mut Vec<FileRow>,
    ) -> Result<()> {
        if depth >= 20 || rows.len() >= 2400 {
            return Ok(());
        }
        for (path, directory) in children(root, directory)? {
            if rows.len() >= 2400 {
                break;
            }
            rows.push(FileRow {
                path: path.clone(),
                directory,
                depth,
            });
            if directory && expanded.contains(&path) {
                visit(root, &path, expanded, depth + 1, rows)?;
            }
        }
        Ok(())
    }
    let mut rows = Vec::new();
    visit(root, Path::new(""), expanded, 0, &mut rows)?;
    Ok(rows)
}

fn children(root: &Path, directory: &Path) -> Result<Vec<(PathBuf, bool)>> {
    let directory = scoped(root, directory)?;
    let mut entries: Vec<(PathBuf, bool)> = Vec::new();
    for entry in std::fs::read_dir(directory)?.take(SCAN_LIMIT).flatten() {
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !(kind.is_dir() || kind.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Ok(relative) = path.strip_prefix(root) {
            entries.push((relative.into(), kind.is_dir()));
        }
    }
    entries.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(entries)
}

pub fn find(root: &Path, query: &str) -> Result<Vec<FileRow>> {
    let query = query.to_lowercase();
    let mut pending = VecDeque::from([PathBuf::new()]);
    let mut matches = Vec::new();
    let mut visited = 0;
    while let Some(directory) = pending.pop_front() {
        let Ok(children) = children(root, &directory) else {
            continue;
        };
        for (path, directory) in children {
            visited += 1;
            if path.to_string_lossy().to_lowercase().contains(&query) {
                matches.push(FileRow {
                    path: path.clone(),
                    directory,
                    depth: 0,
                });
            }
            if visited >= SCAN_LIMIT || matches.len() >= 250 {
                return Ok(matches);
            }
            if directory
                && !path.file_name().is_some_and(|name| {
                    matches!(
                        name.to_str(),
                        Some("node_modules" | "target" | ".venv" | ".build")
                    )
                })
            {
                pending.push_back(path);
            }
        }
    }
    Ok(matches)
}

pub fn preview(root: &Path, path: &Path) -> Result<String> {
    let path = scoped(root, path)?;
    ensure!(path.is_file(), "Choose a regular file");
    let mut reader = std::fs::File::open(path)?.take(FILE_LIMIT + 1);
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes)?;
    ensure!(!bytes.contains(&0), "Binary file");
    let truncated = bytes.len() as u64 > FILE_LIMIT;
    bytes.truncate(FILE_LIMIT as usize);
    let text = String::from_utf8_lossy(&bytes);
    Ok(if truncated {
        format!("{text}\n[Preview limited to 128 KiB]")
    } else {
        text.into_owned()
    })
}

pub async fn diff(root: &Path) -> Result<String> {
    let head = git(
        root,
        &["diff", "--no-ext-diff", "--no-textconv", "HEAD", "--", "."],
    )
    .await?;
    let patch = if head.0 {
        head.1
    } else {
        let staged = git(
            root,
            &[
                "diff",
                "--cached",
                "--no-ext-diff",
                "--no-textconv",
                "--",
                ".",
            ],
        )
        .await?;
        let work = git(root, &["diff", "--no-ext-diff", "--no-textconv", "--", "."]).await?;
        ensure!(
            staged.0 && work.0,
            "Diff unavailable. Check that the project belongs to a Git repository."
        );
        format!("{}{}", staged.1, work.1)
    };
    let untracked = git(
        root,
        &["ls-files", "--others", "--exclude-standard", "--", "."],
    )
    .await?;
    Ok(if untracked.0 && !untracked.1.trim().is_empty() {
        format!("{patch}\nUntracked files\n{}", untracked.1)
    } else if patch.trim().is_empty() {
        "No pending Git changes.".into()
    } else {
        patch
    })
}

async fn git(root: &Path, args: &[&str]) -> Result<(bool, String)> {
    let mut child = Command::new("git")
        .current_dir(root)
        .args([
            "--no-pager",
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.quotePath=false",
            "-c",
            "color.ui=false",
        ])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("Git is unavailable")?;
    let stdout = child.stdout.take().context("Missing Git stdout")?;
    let (success, bytes) = tokio::time::timeout(Duration::from_secs(8), async {
        let mut reader = BufReader::new(stdout).take(512 * 1024 + 1);
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        if reader.limit() == 0 {
            child.kill().await?;
            bytes.extend_from_slice(b"\n[Git output limited to 512 KiB]");
            return Ok::<_, std::io::Error>((true, bytes));
        }
        Ok((child.wait().await?.success(), bytes))
    })
    .await
    .context("Git timed out")??;
    Ok((success, String::from_utf8_lossy(&bytes).into_owned()))
}

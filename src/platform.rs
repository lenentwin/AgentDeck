use std::{path::Path, process::Stdio, time::Duration};

use anyhow::{Context, Result, ensure};
use sysinfo::{Disks, Networks, System};
use tokio::{io::AsyncWriteExt, process::Command};

pub struct Monitor {
    system: System,
    disks: Disks,
    networks: Networks,
    last: std::time::Instant,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            system: System::new(),
            disks: Disks::new(),
            networks: Networks::new(),
            last: std::time::Instant::now(),
        }
    }
}

impl Monitor {
    pub fn snapshot(&mut self, workspace: &Path) -> String {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.disks.refresh(true);
        self.networks.refresh(true);
        let elapsed = self.last.elapsed().as_secs_f64().max(0.1);
        self.last = std::time::Instant::now();
        let volume = self
            .disks
            .list()
            .iter()
            .filter(|disk| workspace.starts_with(disk.mount_point()))
            .max_by_key(|disk| disk.mount_point().as_os_str().len());
        let (rx, tx) = self
            .networks
            .values()
            .map(|nic| (nic.received(), nic.transmitted()))
            .fold((0u64, 0u64), |(rx, tx), (incoming, outgoing)| {
                (rx.saturating_add(incoming), tx.saturating_add(outgoing))
            });
        let disk = volume.map_or_else(
            || "Unavailable".into(),
            |disk| format!("{:.1} GiB free", gib(disk.available_space())),
        );
        format!(
            "CPU    {:>5.1}%\nRAM    {:.1} / {:.1} GiB\nDisk   {disk}\nNet    {:.1} KiB/s down  {:.1} KiB/s up",
            self.system.global_cpu_usage(),
            gib(self.system.used_memory()),
            gib(self.system.total_memory()),
            rx as f64 / (elapsed * 1024.0),
            tx as f64 / (elapsed * 1024.0)
        )
    }
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / (1 << 30) as f64
}

pub async fn speak(text: String) -> Result<()> {
    #[cfg(windows)]
    let (program, args): (&str, &[&str]) = (
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$ErrorActionPreference = 'Stop'; Add-Type -AssemblyName System.Speech; [Console]::InputEncoding = [Text.Encoding]::UTF8; $voice = New-Object System.Speech.Synthesis.SpeechSynthesizer; try { $voice.Speak([Console]::In.ReadToEnd()) } finally { $voice.Dispose() }",
        ],
    );
    #[cfg(target_os = "macos")]
    let (program, args): (&str, &[&str]) = ("/usr/bin/say", &["-f", "-"]);
    #[cfg(target_os = "linux")]
    let (program, args): (&str, &[&str]) = ("espeak-ng", &["--stdin"]);
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("System speech synthesis is unavailable")?;
    let status = tokio::time::timeout(Duration::from_secs(120), async {
        let mut input = child.stdin.take().context("Missing speech input")?;
        input.write_all(text.as_bytes()).await?;
        drop(input);
        Ok::<_, anyhow::Error>(child.wait().await?)
    })
    .await
    .context("Speech playback timed out")??;
    ensure!(status.success(), "System speech synthesis failed");
    Ok(())
}

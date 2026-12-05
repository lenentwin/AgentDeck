use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use cpal::{
    FromSample, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use serde::Deserialize;
use tokio::process::Command;

pub const MAX_RECORDING: Duration = Duration::from_secs(60);
const RATE: u32 = 16_000;

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub executable: Option<PathBuf>,
    pub model: Option<PathBuf>,
    pub language: Option<String>,
}

impl Config {
    pub fn resolve(&self) -> Result<Whisper> {
        let executable = which::which(
            self.executable
                .as_deref()
                .unwrap_or(Path::new("whisper-cli")),
        )
        .context("Install whisper-cli and configure [voice].executable or add it to PATH")?;
        let model = self
            .model
            .clone()
            .or_else(|| std::env::var_os("AGENTDECK_WHISPER_MODEL").map(PathBuf::from))
            .context(
                "Set [voice].model or AGENTDECK_WHISPER_MODEL to a multilingual Whisper .bin model",
            )?;
        ensure!(
            model.is_file(),
            "Whisper model file is missing: {}",
            model.display()
        );
        Ok(Whisper {
            executable,
            model,
            language: self.language.clone().unwrap_or_else(|| "auto".into()),
        })
    }
}

pub struct Whisper {
    executable: PathBuf,
    model: PathBuf,
    language: String,
}

impl Whisper {
    pub async fn transcribe(&self, wav: &Path, work: &Path) -> Result<String> {
        let output = work.join("transcript.txt");
        let model = whisper_path(&self.model, work, "model.bin").await?;
        let input = whisper_path(wav, work, "speech.wav").await?;
        let mut command = Command::new(&self.executable);
        command
            .current_dir(work)
            .arg("-m")
            .arg(model)
            .arg("-f")
            .arg(input)
            .args([
                "-l",
                &self.language,
                "-otxt",
                "-nt",
                "-ng",
                "-of",
                "transcript",
            ])
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        let finished = tokio::time::timeout(Duration::from_secs(240), command.output())
            .await
            .context("Whisper timed out")?
            .context("Could not run whisper-cli")?;
        if !finished.status.success() {
            let stderr: String = String::from_utf8_lossy(&finished.stderr)
                .chars()
                .take(1200)
                .collect();
            bail!("Whisper exited with {}: {}", finished.status, stderr.trim());
        }
        let text =
            std::fs::read_to_string(output).context("Whisper produced no transcript file")?;
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        ensure!(!text.is_empty(), "Whisper did not detect speech");
        Ok(text)
    }
}

async fn whisper_path(path: &Path, work: &Path, name: &str) -> Result<PathBuf> {
    let path = dunce::canonicalize(path)?;
    if !cfg!(windows) || path.to_str().is_some_and(str::is_ascii) {
        return Ok(path);
    }
    // Some upstream Windows builds open filenames through the local code page.
    // A relative ASCII filename works even if the user's folder name uses Unicode.
    let target = work.join(name);
    tokio::task::spawn_blocking(move || {
        if std::fs::hard_link(&path, &target).is_err() {
            std::fs::copy(&path, &target)
                .context("Could not stage a Whisper input with a portable filename")?;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    Ok(PathBuf::from(name))
}

pub struct Recorder {
    stream: cpal::Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    error: Arc<Mutex<Option<String>>>,
    rate: u32,
    pub started: std::time::Instant,
}

fn input<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Arc<Mutex<Vec<f32>>>,
    error: Arc<Mutex<Option<String>>>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let limit = config.sample_rate as usize * MAX_RECORDING.as_secs() as usize;
    Ok(device.build_input_stream(
        config,
        move |frames: &[T], _| {
            if let Ok(mut buffer) = samples.try_lock() {
                let remaining = limit.saturating_sub(buffer.len());
                buffer.extend(frames.chunks_exact(channels).take(remaining).map(|frame| {
                    frame
                        .iter()
                        .map(|sample| sample.to_sample::<f32>())
                        .sum::<f32>()
                        / channels as f32
                }));
            }
        },
        move |failure| {
            if let Ok(mut message) = error.lock() {
                *message = Some(failure.to_string());
            }
        },
        None,
    )?)
}

impl Recorder {
    pub fn start() -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .context("No default microphone found")?;
        let format = device
            .default_input_config()
            .context("Could not read the microphone format")?;
        let config = format.config();
        ensure!(
            config.channels > 0 && config.sample_rate > 0,
            "Invalid microphone format"
        );
        let samples = Arc::new(Mutex::new(Vec::with_capacity(
            config.sample_rate as usize * 60,
        )));
        let error = Arc::new(Mutex::new(None));
        let stream = match format.sample_format() {
            cpal::SampleFormat::F32 => {
                input::<f32>(&device, &config, samples.clone(), error.clone())
            }
            cpal::SampleFormat::F64 => {
                input::<f64>(&device, &config, samples.clone(), error.clone())
            }
            cpal::SampleFormat::I16 => {
                input::<i16>(&device, &config, samples.clone(), error.clone())
            }
            cpal::SampleFormat::I32 => {
                input::<i32>(&device, &config, samples.clone(), error.clone())
            }
            cpal::SampleFormat::U16 => {
                input::<u16>(&device, &config, samples.clone(), error.clone())
            }
            other => bail!("Unsupported microphone sample format: {other}"),
        }
        .context("Could not open the microphone")?;
        stream.play().context("Could not start the microphone")?;
        Ok(Self {
            stream,
            samples,
            error,
            rate: config.sample_rate,
            started: std::time::Instant::now(),
        })
    }

    pub fn stop(self) -> Result<(Vec<f32>, u32)> {
        drop(self.stream);
        if let Some(error) = self.error.lock().ok().and_then(|mut slot| slot.take()) {
            bail!("Microphone error: {error}");
        }
        let samples = std::mem::take(
            &mut *self
                .samples
                .lock()
                .map_err(|_| anyhow::anyhow!("Microphone buffer unavailable"))?,
        );
        ensure!(
            samples.len() >= (self.rate / 4) as usize,
            "Record at least a quarter second"
        );
        Ok((samples, self.rate))
    }
}

pub fn write_pcm(path: &Path, samples: &[f32], source_rate: u32) -> Result<()> {
    ensure!(source_rate > 0, "Invalid source audio sample rate");
    let mut wav = hound::WavWriter::create(
        path,
        hound::WavSpec {
            channels: 1,
            sample_rate: RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    let ratio = f64::from(source_rate) / f64::from(RATE);
    for index in 0..(samples.len() as f64 / ratio) as usize {
        let position = index as f64 * ratio;
        let left = position as usize;
        let right = ((index + 1) as f64 * ratio) as usize;
        let value = if right > left + 1 {
            let window = &samples[left..right.min(samples.len())];
            window.iter().sum::<f32>() / window.len() as f32
        } else {
            let fraction = position.fract() as f32;
            samples[left] * (1.0 - fraction) + samples[(left + 1).min(samples.len() - 1)] * fraction
        };
        wav.write_sample((value.clamp(-1.0, 1.0) * 32767.0) as i16)?;
    }
    wav.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_is_converted_to_16_khz_mono_pcm() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let wav = folder.path().join("voice.wav");
        let samples = vec![0.5; 48_000];
        write_pcm(&wav, &samples, 48_000)?;
        let mut reader = hound::WavReader::open(wav)?;
        assert_eq!(reader.spec().sample_rate, 16_000);
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.spec().bits_per_sample, 16);
        assert_eq!(reader.duration(), 16_000);
        assert_eq!(reader.samples::<i16>().next().transpose()?, Some(16383));
        Ok(())
    }
}

use anyhow::{Result, ensure};
use ratatui::style::Color;
use serde::Deserialize;

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeConfig {
    pub background: String,
    pub panel: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub amber: String,
    pub motion: bool,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            background: "#111820".into(),
            panel: "#1d2834".into(),
            text: "#e5edf6".into(),
            muted: "#a1b2c5".into(),
            accent: "#8ed4f3".into(),
            amber: "#f5c087".into(),
            motion: true,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub background: Color,
    pub panel: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub amber: Color,
    pub motion: bool,
}

impl Theme {
    pub fn new(source: &ThemeConfig) -> Result<Self> {
        fn rgb(input: &str) -> Result<Color> {
            let hex = input.strip_prefix('#').unwrap_or(input);
            ensure!(
                hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "Use #RRGGBB for theme colors"
            );
            let value = u32::from_str_radix(hex, 16)?;
            Ok(Color::Rgb(
                (value >> 16) as u8,
                (value >> 8) as u8,
                value as u8,
            ))
        }
        Ok(Self {
            background: rgb(&source.background)?,
            panel: rgb(&source.panel)?,
            text: rgb(&source.text)?,
            muted: rgb(&source.muted)?,
            accent: rgb(&source.accent)?,
            amber: rgb(&source.amber)?,
            motion: source.motion,
        })
    }
}

use anyhow::{Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

const BUFFER_LIMIT: usize = 96 * 1024;
const MAX_COMMAND: usize = 4096;

#[derive(Default)]
pub struct TerminalPanel {
    pub draft: String,
    pub output: String,
    pub process: Option<String>,
    pub scroll: usize,
    tail: Vec<u8>,
    ansi: Ansi,
}

#[derive(Default)]
enum Ansi {
    #[default]
    Text,
    Escape,
    Csi,
    String,
    StringEscape,
}

impl TerminalPanel {
    pub fn command(line: &str) -> Result<Vec<String>> {
        ensure!(line.len() <= MAX_COMMAND, "Command is too long");
        let arguments = shell_words::split(line)?;
        ensure!(!arguments.is_empty(), "Enter a command");
        Ok(arguments)
    }

    pub fn begin(&mut self, command: &[String]) -> String {
        self.push(&format!("\n$ {}\n", shell_words::join(command)));
        let id = uuid::Uuid::new_v4().to_string();
        self.process = Some(id.clone());
        id
    }

    pub fn input(&mut self) -> Option<Value> {
        let id = self.process.as_ref()?;
        let mut line = std::mem::take(&mut self.draft);
        line.push('\n');
        Some(json!({"processId":id,"deltaBase64":STANDARD.encode(line)}))
    }

    pub fn delta(&mut self, params: &Value) {
        if self.process.as_deref() != params["processId"].as_str() {
            return;
        }
        let Some(data) = params["deltaBase64"].as_str() else {
            return;
        };
        let Ok(bytes) = STANDARD.decode(data) else {
            return;
        };
        // RPC chunks can split a UTF-8 character.
        self.tail.extend(bytes);
        let mut text = String::new();
        let mut consumed = 0;
        while consumed < self.tail.len() {
            let remainder = &self.tail[consumed..];
            match std::str::from_utf8(remainder) {
                Ok(valid) => {
                    text.push_str(valid);
                    consumed = self.tail.len();
                }
                Err(error) => {
                    if let Ok(prefix) = std::str::from_utf8(&remainder[..error.valid_up_to()]) {
                        text.push_str(prefix);
                    }
                    consumed += error.valid_up_to();
                    let Some(invalid) = error.error_len() else {
                        break;
                    };
                    text.push('�');
                    consumed += invalid;
                }
            }
        }
        self.tail.drain(..consumed);
        self.push(&text);
        if params["capReached"] == true {
            self.push("\n[Command output limit reached]\n");
        }
    }

    pub fn finish(&mut self, text: &str) {
        self.tail.clear();
        self.ansi = Ansi::Text;
        self.push(&format!("\n[{text}]\n"));
        self.process = None;
    }

    pub fn push(&mut self, text: &str) {
        for ch in text.chars() {
            self.ansi = match self.ansi {
                Ansi::Text if ch == '\x1b' => Ansi::Escape,
                Ansi::Text => {
                    if ch == '\n' || ch == '\t' || !ch.is_control() {
                        self.output.push(ch);
                    }
                    Ansi::Text
                }
                Ansi::Escape if ch == '[' => Ansi::Csi,
                Ansi::Escape if matches!(ch, ']' | 'P' | '^' | '_') => Ansi::String,
                Ansi::Escape => Ansi::Text,
                Ansi::Csi if ('@'..='~').contains(&ch) => Ansi::Text,
                Ansi::Csi => Ansi::Csi,
                Ansi::String if ch == '\x07' => Ansi::Text,
                Ansi::String if ch == '\x1b' => Ansi::StringEscape,
                Ansi::StringEscape if ch == '\\' => Ansi::Text,
                Ansi::String | Ansi::StringEscape => Ansi::String,
            };
        }
        if self.output.len() > BUFFER_LIMIT {
            let mut start = self.output.len() - BUFFER_LIMIT;
            while !self.output.is_char_boundary(start) {
                start += 1;
            }
            self.output.drain(..start);
        }
        self.scroll = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_utf8_and_terminal_control_sequences() {
        let mut panel = TerminalPanel::default();
        let process = panel.begin(&["echo".into()]);
        let text = "\x1b[31mПривет\x1b[0m\x1b]0;title\\hidden\x1b\\";
        for byte in text.as_bytes() {
            panel.delta(&json!({"processId":process,"deltaBase64":STANDARD.encode([*byte])}));
        }
        assert!(panel.output.ends_with("Привет"), "{}", panel.output);
        assert!(!panel.output.contains('\x1b'));
    }
}

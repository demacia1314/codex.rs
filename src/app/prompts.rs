use std::{
    fs,
    sync::mpsc,
    time::{Duration, Instant},
};

// Keep using the last good list while a slow home directory is being read.
// Rapidly creating chats never queues work or blocks the UI thread.
#[derive(Default)]
pub(super) struct Refresh {
    pending: Option<mpsc::Receiver<Vec<Prompt>>>,
    last: Option<Instant>,
}

impl Refresh {
    pub fn start(ctx: &eframe::egui::Context) -> Self {
        let mut refresh = Self::default();
        refresh.request(ctx);
        refresh
    }

    pub fn request(&mut self, ctx: &eframe::egui::Context) {
        if self.pending.is_some()
            || self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        if std::thread::Builder::new()
            .name("prompts".into())
            .spawn(move || {
                let _ = tx.send(load());
                ctx.request_repaint();
            })
            .is_ok()
        {
            self.pending = Some(rx);
            self.last = Some(Instant::now());
        }
    }

    pub fn poll(&mut self, prompts: &mut Vec<Prompt>) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Ok(items) => *prompts = items,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
        self.pending = None;
    }
}

pub(super) struct Prompt {
    pub command: String,
    pub description: String,
    body: String,
}

pub(super) fn load() -> Vec<Prompt> {
    let Ok(home) = crate::runtime::home() else {
        return vec![];
    };
    let Ok(files) = fs::read_dir(home.join("prompts")) else {
        return vec![];
    };
    let mut prompts = files
        .flatten()
        .filter_map(|file| {
            let path = file.path();
            if !file.file_type().ok()?.is_file()
                || path.extension()? != "md"
                || file.metadata().ok()?.len() > 1024 * 1024
            {
                return None;
            }
            let name = path.file_stem()?.to_str()?;
            if name.contains(char::is_whitespace) {
                return None;
            }
            Some(Prompt::parse(
                name,
                &fs::read_to_string(path.as_path()).ok()?,
            ))
        })
        .collect::<Vec<_>>();
    prompts.sort_by(|left, right| left.command.cmp(&right.command));
    prompts
}

impl Prompt {
    fn parse(name: &str, source: &str) -> Self {
        let normalized = source.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let (header, body) = normalized
            .strip_prefix("---\n")
            .and_then(|content| content.split_once("\n---\n"))
            .unwrap_or(("", &normalized));
        let description = header
            .lines()
            .filter_map(|line| {
                line.strip_prefix("description:")
                    .or_else(|| line.strip_prefix("argument-hint:"))
            })
            .map(|value| value.trim().trim_matches('"'))
            .collect::<Vec<_>>()
            .join(" · ");
        Self {
            command: format!("/prompts:{name}"),
            description,
            body: body.trim().into(),
        }
    }

    pub fn expand(&self, args: &str) -> Result<String, String> {
        let mut words = Vec::new();
        let mut word = String::new();
        let mut quote = None;
        for ch in args.chars() {
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() && matches!(ch, '\'' | '"') {
                quote = Some(ch);
            } else if quote.is_none() && ch.is_whitespace() {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            } else {
                word.push(ch);
            }
        }
        if let Some(ch) = quote {
            return Err(format!(
                "{} {ch}",
                super::tr("引号未闭合", "Unclosed quote")
            ));
        }
        if !word.is_empty() {
            words.push(word);
        }
        let mut result = String::new();
        let mut chars = self.body.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '$' {
                result.push(ch);
                continue;
            }
            match chars.peek() {
                Some('$') => {
                    chars.next();
                    result.push('$');
                }
                Some('1'..='9') => {
                    let index = chars.next().unwrap() as usize - '1' as usize;
                    if let Some(value) = words.get(index) {
                        result.push_str(value);
                    }
                }
                Some('A'..='Z') => {
                    let mut key = String::new();
                    while chars.peek().is_some_and(|next| {
                        next.is_ascii_uppercase() || next.is_ascii_digit() || *next == '_'
                    }) {
                        key.push(chars.next().unwrap());
                    }
                    if key == "ARGUMENTS" {
                        result.push_str(&words.join(" "));
                    } else if let Some(value) = words
                        .iter()
                        .filter_map(|word| word.split_once('='))
                        .find(|(name, _)| *name == key)
                        .map(|(_, value)| value)
                    {
                        result.push_str(value);
                    } else {
                        return Err(format!(
                            "{} {key}=…",
                            super::tr("缺少参数", "Missing argument")
                        ));
                    }
                }
                _ => result.push('$'),
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn template_arguments_are_expanded_once() {
        let prompt = Prompt::parse(
            "demo",
            "---\r\ndescription: Example\r\n---\r\n$1 · $TITLE · $$HOME · $ARGUMENTS",
        );
        assert_eq!(prompt.description, "Example");
        assert_eq!(
            prompt.expand(r#"one TITLE="a $1""#).unwrap(),
            "one · a $1 · $HOME · one TITLE=a $1"
        );
        assert!(prompt.expand("one").is_err());
        assert!(prompt.expand("TITLE=\"unfinished").is_err());
    }
}

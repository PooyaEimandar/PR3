//! Rules for files that are left alone. The README holds how they work.

mod pattern;

/// The rules of one file, in their order.
#[derive(Debug, Default)]
pub struct Rules {
    rules: Vec<Rule>,
}

#[derive(Debug)]
struct Rule {
    pattern: String,
    ignore: bool,
    folders_only: bool,
    whole_path: bool,
}

impl Rules {
    pub fn parse(text: &str) -> Self {
        let mut rules = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (ignore, line) = match line.strip_prefix('!') {
                Some(rest) => (false, rest),
                None => (true, line),
            };
            let whole_path = line.contains('/');
            let folders_only = line.ends_with('/');
            rules.push(Rule {
                pattern: line.trim_matches('/').to_string(),
                ignore,
                folders_only,
                whole_path,
            });
        }
        Self { rules }
    }

    /// Whether `path` is left alone.
    pub fn ignores(&self, path: &str, folder: bool) -> bool {
        for rule in &self.rules {
            if rule.folders_only && !folder {
                continue;
            }
            let name = path.rsplit('/').next().unwrap_or(path);
            let compared = if rule.whole_path { path } else { name };
            if pattern::fits(&rule.pattern, compared) {
                return rule.ignore;
            }
        }
        false
    }
}

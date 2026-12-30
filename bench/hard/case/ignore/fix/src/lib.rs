//! Rules for files that are left alone. The README holds how they work.

mod pattern;

use pattern::Pattern;

/// The rules of one file, in their order.
#[derive(Debug, Default)]
pub struct Rules {
    rules: Vec<Rule>,
}

#[derive(Debug)]
struct Rule {
    pattern: Pattern,
    ignore: bool,
    folders_only: bool,
    whole_path: bool,
}

impl Rules {
    pub fn parse(text: &str) -> Self {
        let mut rules = Vec::new();
        for line in text.lines() {
            let line = line.trim_end_matches(' ');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (ignore, line) = match line.strip_prefix('!') {
                Some(rest) => (false, rest),
                None => (true, line),
            };
            let (folders_only, line) = match line.strip_suffix('/') {
                Some(rest) => (true, rest),
                None => (false, line),
            };
            let whole_path = line.contains('/');
            if let Some(pattern) = Pattern::read(line.strip_prefix('/').unwrap_or(line)) {
                rules.push(Rule {
                    pattern,
                    ignore,
                    folders_only,
                    whole_path,
                });
            }
        }
        Self { rules }
    }

    /// Whether `path` is left alone.
    pub fn ignores(&self, path: &str, folder: bool) -> bool {
        let outer = path.match_indices('/').map(|(at, _)| (&path[..at], true));
        let mut last = false;
        for (part, folder) in outer.chain([(path, folder)]) {
            last = self.decides(part, folder);
            if last {
                break;
            }
        }
        last
    }

    fn decides(&self, path: &str, folder: bool) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        self.rules
            .iter()
            .rev()
            .filter(|rule| folder || !rule.folders_only)
            .find(|rule| rule.pattern.fits(if rule.whole_path { path } else { name }))
            .is_some_and(|rule| rule.ignore)
    }
}

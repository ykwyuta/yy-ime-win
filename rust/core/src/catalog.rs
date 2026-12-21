use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Entry {
    pub label: String,
    pub description: String,
    edit: Option<(Range<usize>, String)>,
}

impl Entry {
    pub fn explanation(label: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: description.into(),
            edit: None,
        }
    }

    fn edit(label: impl Into<String>, desc: &str, range: Range<usize>, text: String) -> Self {
        Self {
            label: label.into(),
            description: desc.to_owned(),
            edit: Some((range, text)),
        }
    }

    pub fn is_completion(&self) -> bool {
        self.edit.is_some()
    }

    pub fn complete(&self, buffer: &str) -> Option<String> {
        let (range, replacement) = self.edit.as_ref()?;
        let before = buffer.get(..range.start)?;
        let after = buffer.get(range.end..)?;
        Some(format!("{before}{replacement}{after}"))
    }
}

pub struct Catalog {
    specs: Vec<Spec>,
    linux: bool,
}

#[derive(Default)]
struct Spec {
    names: Vec<&'static str>,
    desc: &'static str,
    sub: Vec<Spec>,
    options: Vec<Flag>,
    examples: Vec<(&'static str, &'static str)>,
}

struct Flag {
    names: Vec<&'static str>,
    desc: &'static str,
    value: Option<&'static str>,
}

impl Flag {
    fn label(&self, names: &[&str]) -> String {
        let mut label = names.join(", ");
        if let Some(value) = self.value {
            label.push_str(&format!(" <{value}>"));
        }
        label
    }
}

#[derive(Clone, Copy)]
struct Word<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

impl Word<'_> {
    fn span(&self) -> Range<usize> {
        self.start..self.end
    }
}

static PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:PS [^>\r\n]*> ?|\S+@\S+?[:~ ][^$#%\r\n]*[$#%] |[$#%] )").unwrap()
});

static ASSIGNMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*=").unwrap());

impl Catalog {
    pub fn bundled(linux: bool) -> Self {
        let data = if linux {
            include_str!("../../../assets/commands/linux.txt")
        } else {
            include_str!("../../../assets/commands/powershell.txt")
        };
        let mut specs: Vec<Spec> = Vec::new();
        for line in data
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let (line, desc) = line
                .rsplit_once(" | ")
                .expect("bundled command description");
            let names = line[2..].trim();
            let kind = line.as_bytes()[0];
            if kind == b'@' {
                specs.push(Spec {
                    names: names.split(", ").collect(),
                    desc,
                    ..Spec::default()
                });
                continue;
            }
            let root = specs.last_mut().expect("command before options");
            if kind == b'>' {
                root.sub.push(Spec {
                    names: names.split(", ").collect(),
                    desc,
                    ..Spec::default()
                });
                continue;
            }
            let spec = if root.sub.is_empty() {
                root
            } else {
                root.sub.last_mut().unwrap()
            };
            match kind {
                b'!' => spec.examples.push((names, desc)),
                b'-' => {
                    let (names, value) = names
                        .split_once('<')
                        .map_or((names, None), |(n, v)| (n.trim_end(), v.strip_suffix('>')));
                    spec.options.push(Flag {
                        names: names.split(", ").collect(),
                        desc,
                        value,
                    });
                }
                _ => unreachable!("unknown bundled command record"),
            }
        }
        Self { specs, linux }
    }

    fn prefix(&self, full: &str, part: &str) -> bool {
        full.get(..part.len())
            .is_some_and(|prefix| self.equal(prefix, part))
    }

    fn equal(&self, left: &str, right: &str) -> bool {
        if self.linux {
            left == right
        } else {
            left.eq_ignore_ascii_case(right)
        }
    }

    fn find<'a>(&self, specs: &'a [Spec], key: &str) -> Option<&'a Spec> {
        specs
            .iter()
            .find(|s| s.names.iter().any(|name| self.equal(name, key)))
    }

    fn flag<'a>(&self, flags: &[&'a Flag], key: &str) -> Option<&'a Flag> {
        let name = key.split(self.separator()).next().unwrap_or("");
        let direct = flags
            .iter()
            .copied()
            .find(|f| f.names.iter().any(|n| self.equal(n, name)));
        if direct.is_some() || !self.linux || name.starts_with("--") || name.len() < 3 {
            return direct;
        }
        let mut letters = name.strip_prefix('-')?.chars().peekable();
        while let Some(letter) = letters.next() {
            let key = format!("-{letter}");
            let flag = flags
                .iter()
                .copied()
                .find(|f| f.names.contains(&key.as_str()))?;
            if letters.peek().is_none() {
                return Some(flag);
            }
            flag.value.is_none().then_some(())?;
        }
        None
    }

    fn separator(&self) -> char {
        if self.linux { '=' } else { ':' }
    }

    pub fn explain(&self, query: &str) -> Vec<Entry> {
        let words = tokens(query, self.linux);
        let end = query.len();
        let mut typing = words
            .last()
            .copied()
            .filter(|w| w.end == end)
            .unwrap_or(Word {
                text: "",
                start: end,
                end,
            });
        let suggest_names = || {
            self.specs
                .iter()
                .flat_map(|s| {
                    s.names
                        .iter()
                        .filter(|&&name| {
                            self.prefix(name, typing.text)
                                && (!typing.text.is_empty() || name == s.names[0])
                        })
                        .map(|&name| Entry::edit(name, s.desc, typing.span(), format!("{name} ")))
                })
                .collect::<Vec<_>>()
        };

        let mut i = 0;
        while self.linux && words.get(i).is_some_and(|w| ASSIGNMENT.is_match(w.text)) {
            i += 1;
        }
        let Some(mut command) = words.get(i).copied() else {
            return suggest_names();
        };
        let Some(mut spec) = self.find(&self.specs, command.text) else {
            return if command.start == typing.start {
                suggest_names()
            } else {
                Vec::new()
            };
        };
        while self.linux
            && ["sudo", "env", "nohup", "time", "watch", "xargs"].contains(&command.text)
        {
            let flags: Vec<_> = spec.options.iter().collect();
            let mut next = i + 1;
            while let Some(word) = words.get(next) {
                if ASSIGNMENT.is_match(word.text) {
                    next += 1;
                    continue;
                }
                if !word.text.starts_with('-') {
                    break;
                }
                if word.start == typing.start {
                    break;
                }
                let takes_value = self
                    .flag(&flags, word.text)
                    .is_some_and(|f| f.value.is_some())
                    && !word.text.contains('=');
                if takes_value && next + 1 >= words.len() {
                    break;
                }
                next += if takes_value { 2 } else { 1 };
            }
            let Some(candidate) = words.get(next).copied() else {
                if command.start != typing.start {
                    return suggest_names();
                }
                break;
            };
            if candidate.text.starts_with('-') {
                break;
            }
            let Some(nested) = self.find(&self.specs, candidate.text) else {
                return if candidate.start == typing.start {
                    suggest_names()
                } else {
                    Vec::new()
                };
            };
            i = next;
            command = candidate;
            spec = nested;
        }

        let mut results = vec![Entry::explanation(spec.names.join(", "), spec.desc)];
        let mut flags: Vec<_> = spec.options.iter().collect();
        let mut active = spec;
        let mut waiting = None;
        let mut positional = false;
        let mut end_flags = false;
        let mut used = Vec::new();
        for word in words.iter().skip(i + 1) {
            if waiting.is_some() {
                if word.start == typing.start {
                    break;
                }
                waiting = None;
                continue;
            }
            if self.linux && word.text == "--" && word.start != typing.start {
                end_flags = true;
                break;
            }
            if let Some(flag) = self.flag(&flags, word.text) {
                let flag_name = word.text.split(self.separator()).next().unwrap_or("");
                if flag.names.iter().any(|name| self.equal(name, flag_name)) {
                    results.push(Entry::explanation(flag.label(&flag.names), flag.desc));
                } else {
                    for c in flag_name.trim_start_matches('-').chars() {
                        let short = format!("-{c}");
                        if let Some(member) = self.flag(&flags, &short) {
                            results
                                .push(Entry::explanation(member.label(&member.names), member.desc));
                            if word.start != typing.start {
                                used.push(member);
                            }
                        }
                    }
                }
                if word.start != typing.start {
                    used.push(flag);
                    if !word.text.contains(self.separator()) && flag.value.is_some() {
                        waiting = Some(flag);
                    }
                }
                continue;
            }
            if !positional && let Some(sub) = self.find(&spec.sub, word.text) {
                active = sub;
                flags.splice(..0, sub.options.iter());
                results.push(Entry::explanation(sub.names.join(", "), sub.desc));
                positional = true;
            } else if word.start != typing.start && !word.text.starts_with('-') {
                positional = true;
            }
        }

        if !end_flags {
            let bare = typing.start == command.start;
            if bare {
                typing = Word {
                    text: "",
                    start: end,
                    end,
                };
            }
            let padding = if bare { " " } else { "" };
            if let Some((name, value)) = typing.text.split_once(self.separator())
                && let Some(flag) = self.flag(&flags, name)
            {
                waiting = Some(flag);
                typing = Word {
                    text: value,
                    start: typing.start + name.len() + 1,
                    end,
                };
            }
            if let Some(value) = waiting.and_then(|f| f.value) {
                let desc = waiting.unwrap().desc;
                if value.contains(',') {
                    for v in value.split(',').filter(|v| self.prefix(v, typing.text)) {
                        results.push(Entry::edit(v, desc, typing.span(), format!("{v} ")));
                    }
                } else {
                    results.push(Entry::explanation(format!("<{value}>"), desc));
                }
            } else {
                if !positional {
                    for sub in &spec.sub {
                        for &name in sub.names.iter().filter(|n| self.prefix(n, typing.text)) {
                            results.push(Entry::edit(
                                name,
                                sub.desc,
                                typing.span(),
                                format!("{padding}{name} "),
                            ));
                        }
                    }
                }
                flags.retain(|f| !used.iter().any(|&u| std::ptr::eq(u, *f)));
                if self.linux
                    && typing.text.starts_with('-')
                    && !typing.text.starts_with("--")
                    && typing.text.len() >= 2
                    && typing.text[1..].chars().all(|c| {
                        let key = format!("-{c}");
                        self.flag(&flags, &key).is_some_and(|f| f.value.is_none())
                    })
                {
                    for flag in &flags {
                        if let Some(short) = flag
                            .names
                            .iter()
                            .find(|n| n.len() == 2 && n.starts_with('-'))
                            && !typing.text[1..].contains(&short[1..])
                        {
                            let label = format!("{}{}", typing.text, &short[1..]);
                            let tail = if flag.value.is_some() { " " } else { "" };
                            results.push(Entry::edit(
                                &label,
                                flag.desc,
                                typing.span(),
                                format!("{label}{tail}"),
                            ));
                        }
                    }
                }
                for flag in flags {
                    let parts: Vec<_> = flag
                        .names
                        .iter()
                        .copied()
                        .filter(|n| self.prefix(n, typing.text))
                        .collect();
                    if let Some(name) = parts
                        .iter()
                        .find(|n| self.equal(n, typing.text))
                        .or(parts.first())
                    {
                        results.push(Entry::edit(
                            flag.label(&parts),
                            flag.desc,
                            typing.span(),
                            format!("{padding}{name} "),
                        ));
                    }
                }
            }
        }
        for (example, desc) in &active.examples {
            results.push(Entry::edit(
                *example,
                desc,
                command.start..end,
                (*example).to_owned(),
            ));
        }
        let mut seen = std::collections::HashSet::new();
        results.retain(|entry| seen.insert(entry.clone()));
        results
    }
}

fn tokens(text: &str, linux: bool) -> Vec<Word<'_>> {
    let mut result = Vec::new();
    let mut start = None;
    let mut quote = None;
    let begin = PROMPT.find(text).map_or(0, |m| m.end());
    let mut chars = text[begin..].char_indices().peekable();
    while let Some((offset, c)) = chars.next() {
        let i = begin + offset;
        if c == if linux { '\\' } else { '\u{0060}' } && quote != Some('\'') {
            start.get_or_insert(i);
            chars.next();
        } else if let Some(q) = quote {
            if q == c {
                quote = None;
            }
        } else if matches!(c, '\'' | '"') {
            start.get_or_insert(i);
            quote = Some(c);
        } else if matches!(c, '|' | ';' | '\r' | '\n' | '(' | '{')
            || (c == '&'
                && text.as_bytes().get(i.wrapping_sub(1)) != Some(&b'>')
                && text.as_bytes().get(i + 1) != Some(&b'>'))
        {
            result.clear();
            start = None;
        } else if c.is_whitespace() {
            if let Some(at) = start.take() {
                result.push(Word {
                    text: &text[at..i],
                    start: at,
                    end: i,
                });
            }
        } else {
            start.get_or_insert(i);
        }
    }
    if let Some(at) = start {
        result.push(Word {
            text: &text[at..],
            start: at,
            end: text.len(),
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_completion() {
        for (linux, input, label, expected) in [
            (true, "sudo syst", "systemctl", "sudo systemctl "),
            (true, "LANG=C l", "ls", "LANG=C ls "),
            (true, "cat a | so", "sort", "cat a | sort "),
            (
                true,
                "grep \"a|b\" --rec",
                "--recursive",
                "grep \"a|b\" --recursive ",
            ),
            (true, "ls -l", "-la", "ls -la"),
            (true, "ls --sort=t", "time", "ls --sort=time "),
            (true, "find . -type ", "f", "find . -type f "),
            (
                true,
                "sudo tar ",
                "tar -xzvf archive.tar.gz",
                "sudo tar -xzvf archive.tar.gz",
            ),
            (
                false,
                "PS C:\\> gci -rec",
                "-Recurse",
                "PS C:\\> gci -Recurse ",
            ),
            (
                false,
                "Get-Process | get-ch",
                "Get-ChildItem",
                "Get-Process | Get-ChildItem ",
            ),
            (
                false,
                "Set-ExecutionPolicy -Scope cur",
                "CurrentUser",
                "Set-ExecutionPolicy -Scope CurrentUser ",
            ),
        ] {
            assert_eq!(
                Catalog::bundled(linux)
                    .explain(input)
                    .iter()
                    .find(|e| e.label == label && e.is_completion())
                    .and_then(|e| e.complete(input))
                    .as_deref(),
                Some(expected),
                "{input}"
            );
        }
    }
}

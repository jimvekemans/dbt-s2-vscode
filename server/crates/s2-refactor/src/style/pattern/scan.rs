//! The lexical pre-scan of a pattern or a replacement: where `$x`, `$...xs` and `$_`
//! stand. It reads text, not a tree, so that the SQL parser sees ordinary words: a
//! placeholder is written as an atom word (`__s2ph_3`) before the parse. A `$` inside a
//! string, a quoted name or a comment is no placeholder.

/// What every atom word starts with.
pub(super) const ATOM_PREFIX: &str = "__s2ph_";

/// How a variable stands in a pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VariableKind {
    /// `$x`: one expression.
    Named,
    /// `$...xs`: the rest of a list of arguments, none or more.
    Variadic,
    /// `$_`: anything, not kept.
    Anonymous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Variable {
    pub name: String,
    pub kind: VariableKind,
}

/// A piece of the scanned text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Part {
    Text(String),
    /// The placeholder at this place of the text; see [`Scanned::occurrences`].
    Occurrence(usize),
}

/// Which text is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reading {
    /// SQL: strings, quoted names and comments hide a `$`.
    Sql,
    /// What is inside `{{ … }}`: a string holds the SQL that a macro takes.
    Jinja,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Scanned {
    pub parts: Vec<Part>,
    pub variables: Vec<Variable>,
    /// The variable of each placeholder, in the order of the text.
    pub occurrences: Vec<usize>,
    /// Variables written both as `$x` and as `$...x`.
    pub conflicts: Vec<String>,
}

impl Scanned {
    /// The text with each placeholder written as its atom word.
    pub fn skeleton(&self) -> String {
        let mut text = String::new();
        for part in &self.parts {
            match part {
                Part::Text(written) => text.push_str(written),
                Part::Occurrence(at) => {
                    text.push_str(ATOM_PREFIX);
                    text.push_str(&at.to_string());
                }
            }
        }
        text
    }

    /// The occurrence an atom word stands for.
    pub fn read_atom(&self, word: &str) -> Option<usize> {
        let at: usize = word.strip_prefix(ATOM_PREFIX)?.parse().ok()?;
        (at < self.occurrences.len()).then_some(at)
    }

    pub fn variable_of(&self, occurrence: usize) -> Option<&Variable> {
        self.variables.get(*self.occurrences.get(occurrence)?)
    }

    pub fn find_variable(&self, name: &str) -> Option<usize> {
        self.variables.iter().position(|variable| {
            variable.kind != VariableKind::Anonymous && variable.name == name
        })
    }
}

pub(super) fn scan(text: &str, reading: Reading) -> Scanned {
    let bytes = text.as_bytes();
    let mut scanned = Scanned::default();
    let (mut kept_from, mut at) = (0, 0);
    while at < bytes.len() {
        let next = bytes.get(at + 1).copied();
        let sql = reading == Reading::Sql;
        match bytes[at] {
            b'\'' | b'"' | b'`' if sql => at = skip_quoted(bytes, at),
            b'-' if sql && next == Some(b'-') && starts_dash_comment(bytes, at) => {
                at = skip_line(bytes, at);
            }
            b'#' if sql => at = skip_line(bytes, at),
            b'/' if sql && next == Some(b'*') => at = skip_block_comment(bytes, at),
            b'$' if !follows_a_word(bytes, at) => match read_placeholder(bytes, at) {
                Some(found) => {
                    scanned
                        .parts
                        .push(Part::Text(text[kept_from..at].to_string()));
                    let occurrence = scanned.occurrences.len();
                    let variable = scanned.register(found.name, found.kind);
                    scanned.occurrences.push(variable);
                    scanned.parts.push(Part::Occurrence(occurrence));
                    at += found.length;
                    kept_from = at;
                }
                None => at += 1,
            },
            _ => at += 1,
        }
    }
    scanned
        .parts
        .push(Part::Text(text[kept_from..].to_string()));
    scanned
}

impl Scanned {
    fn register(&mut self, name: &str, kind: VariableKind) -> usize {
        if kind == VariableKind::Anonymous {
            self.variables.push(Variable {
                name: name.to_string(),
                kind,
            });
            return self.variables.len() - 1;
        }
        match self.find_variable(name) {
            Some(known) => {
                if self.variables[known].kind != kind
                    && !self.conflicts.iter().any(|seen| seen == name)
                {
                    self.conflicts.push(name.to_string());
                }
                known
            }
            None => {
                self.variables.push(Variable {
                    name: name.to_string(),
                    kind,
                });
                self.variables.len() - 1
            }
        }
    }
}

struct Found<'t> {
    name: &'t str,
    kind: VariableKind,
    /// Bytes from the `$` to the end of the placeholder.
    length: usize,
}

fn read_placeholder(bytes: &[u8], at: usize) -> Option<Found<'_>> {
    let mut from = at + 1;
    let variadic = bytes.get(from..from + 3) == Some(b"...");
    if variadic {
        from += 3;
    }
    let first = *bytes.get(from)?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut to = from + 1;
    while bytes.get(to).is_some_and(|byte| is_word_byte(*byte)) {
        to += 1;
    }
    let name = std::str::from_utf8(&bytes[from..to]).ok()?;
    let kind = match (variadic, name) {
        (true, "_") => return None,
        (true, _) => VariableKind::Variadic,
        (false, "_") => VariableKind::Anonymous,
        (false, _) => VariableKind::Named,
    };
    Some(Found {
        name,
        kind,
        length: to - at,
    })
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `a$b` is one name.
fn follows_a_word(bytes: &[u8], at: usize) -> bool {
    at > 0
        && (is_word_byte(bytes[at - 1])
            || bytes[at - 1] == b'$'
            || bytes[at - 1] >= 0x80)
}

/// After the quote at `at`, the byte after its closing quote.
fn skip_quoted(bytes: &[u8], at: usize) -> usize {
    let quote = bytes[at];
    let mut next = at + 1;
    while next < bytes.len() {
        match bytes[next] {
            b'\\' if quote != b'`' => next += 2,
            byte if byte == quote && bytes.get(next + 1) == Some(&quote) => next += 2,
            byte if byte == quote => return next + 1,
            _ => next += 1,
        }
    }
    bytes.len()
}

/// `--` starts a comment only before white space or the end, as in MySQL.
fn starts_dash_comment(bytes: &[u8], at: usize) -> bool {
    bytes
        .get(at + 2)
        .is_none_or(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
}

fn skip_line(bytes: &[u8], at: usize) -> usize {
    bytes[at..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(bytes.len(), |end| at + end + 1)
}

fn skip_block_comment(bytes: &[u8], at: usize) -> usize {
    bytes[at + 2..]
        .windows(2)
        .position(|pair| pair == b"*/")
        .map_or(bytes.len(), |end| at + 2 + end + 2)
}

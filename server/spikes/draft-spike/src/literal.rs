//! The template's literal text: what lies outside `{{ }}`, `{% %}` and `{# #}`, found
//! with a delimiter scan that skips quoted strings inside tags.

use s2_sourcemap::TextSpan;

/// Where literal text sits among the block tags around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Enclosure {
    TopLevel,
    /// Inside `if` or `for`: rendered zero, one or more times.
    Conditional,
    /// Inside `macro`, `call`, `filter`, a block `set` and the like: the tag renders it.
    TagBody,
}

#[derive(Debug, Clone, Copy)]
pub struct LiteralRegion {
    pub span: TextSpan,
    pub enclosure: Enclosure,
}

const CONDITIONAL_TAGS: [&str; 2] = ["if", "for"];
const BODY_TAGS: [&str; 7] = [
    "macro",
    "call",
    "filter",
    "raw",
    "block",
    "with",
    "autoescape",
];

pub fn gather_literal_regions(template: &str) -> Vec<LiteralRegion> {
    let bytes = template.as_bytes();
    let mut regions = Vec::new();
    let mut open: Vec<Enclosure> = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at + 1 < bytes.len() {
        let opener = (bytes[at], bytes[at + 1]);
        let closer = match opener {
            (b'{', b'{') => "}}",
            (b'{', b'%') => "%}",
            (b'{', b'#') => "#}",
            _ => {
                at += 1;
                continue;
            }
        };
        let enclosure = open.iter().copied().max().unwrap_or(Enclosure::TopLevel);
        if at > start {
            regions.push(LiteralRegion {
                span: TextSpan::new(start, at),
                enclosure,
            });
        }
        let quoted = closer != "#}";
        let Some(end) = find_close(template, at + 2, closer, quoted) else {
            return regions;
        };
        if closer == "%}" {
            update_open_tags(&template[at + 2..end - 2], &mut open);
        }
        start = end;
        at = end;
    }
    if start < bytes.len() {
        let enclosure = open.iter().copied().max().unwrap_or(Enclosure::TopLevel);
        regions.push(LiteralRegion {
            span: TextSpan::new(start, bytes.len()),
            enclosure,
        });
    }
    regions
}

/// Whitespace-separated runs of literal text.
pub fn gather_literal_words(
    template: &str,
    regions: &[LiteralRegion],
) -> Vec<LiteralRegion> {
    let mut words = Vec::new();
    for region in regions {
        let text = &template[region.span.start..region.span.end];
        let mut word_start = None;
        for (offset, character) in text.char_indices().chain([(text.len(), ' ')]) {
            match (character.is_whitespace(), word_start) {
                (false, None) => word_start = Some(offset),
                (true, Some(begin)) => {
                    words.push(LiteralRegion {
                        span: TextSpan::new(
                            region.span.start + begin,
                            region.span.start + offset,
                        ),
                        enclosure: region.enclosure,
                    });
                    word_start = None;
                }
                _ => {}
            }
        }
    }
    words
}

/// The offset just past `closer`.
fn find_close(
    template: &str,
    from: usize,
    closer: &str,
    quoted: bool,
) -> Option<usize> {
    let bytes = template.as_bytes();
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            quote @ (b'\'' | b'"') if quoted => {
                at += 1;
                while at < bytes.len() && bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
            }
            _ if bytes[at..].starts_with(closer.as_bytes()) => {
                return Some(at + closer.len());
            }
            _ => at += 1,
        }
    }
    None
}

fn update_open_tags(body: &str, open: &mut Vec<Enclosure>) {
    let body = body.trim_matches(|c: char| c == '-' || c == '+' || c.is_whitespace());
    let name = body
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    match name {
        name if name.starts_with("end") => {
            open.pop();
        }
        name if CONDITIONAL_TAGS.contains(&name) => open.push(Enclosure::Conditional),
        name if BODY_TAGS.contains(&name) => open.push(Enclosure::TagBody),
        "set" if !body.contains('=') => open.push(Enclosure::TagBody),
        _ => {}
    }
}

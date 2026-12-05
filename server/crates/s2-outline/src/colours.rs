//! What each name is, in VS Code's standard semantic token kinds.

use s2_sql::SqlText;

use crate::{Colour, Marks, NameKind, NameRole, TokenKind};

/// The legend the server advertises, in the order of [`TokenKind`].
pub const TOKEN_KINDS: &[&str] = &[
    "class",
    "property",
    "function",
    "macro",
    "variable",
    "parameter",
    "type",
];

/// The legend's modifiers, bit `n` for entry `n`.
pub const TOKEN_MARKS: &[&str] = &["declaration", "defaultLibrary"];

pub fn gather_jinja_colours(
    template: &str,
    project_macros: &dyn Fn(&str) -> bool,
) -> Vec<Colour> {
    let _ = (template, project_macros);
    Vec::new()
}

pub fn gather_call_colours(sql: &str, builtin: &dyn Fn(&str) -> bool) -> Vec<Colour> {
    let _ = (sql, builtin);
    Vec::new()
}

pub fn colour_of_name(kind: NameKind, role: NameRole) -> (TokenKind, Marks) {
    let _ = (kind, role);
    (TokenKind::Class, Marks::NONE)
}

pub fn encode_colours(colours: &[Colour], text: &SqlText) -> Vec<u32> {
    let _ = (colours, text);
    Vec::new()
}

//! The names dbt gives every model inside Jinja.

#[derive(Debug, PartialEq, Eq)]
pub struct Builtin {
    pub name: &'static str,
    /// `None` for a name that is not called.
    pub parameters: Option<&'static [&'static str]>,
    pub kind: BuiltinKind,
    pub says: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinKind {
    Macro,
    Variable,
}

pub const BUILTINS: &[Builtin] = &[];

pub fn find_builtin(name: &str) -> Option<&'static Builtin> {
    let _ = name;
    None
}

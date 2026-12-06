//! The card under the mouse: facts in, the markdown of a hover card out (pure: no
//! project, no engine, no clock). Goldens: `fixtures/edit/goldens/hovers.md`.

mod builtins;
mod cards;
mod facts;
mod markdown;
mod settings;
mod words;

#[cfg(test)]
mod tests;

pub use builtins::{BUILTINS, Builtin, BuiltinKind, find_builtin};
pub use facts::*;
pub use markdown::strip_link_targets;
pub use settings::{SETTINGS, Setting, SettingKind, Takes, find_setting};
pub use words::{WORDS, Word, find_word};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Card {
    Column(ColumnFacts),
    UnknownName(UnknownNameFacts),
    Star(StarFacts),
    Cte(CteFacts),
    Alias(AliasFacts),
    Table(Box<TableFacts>),
    Function(FunctionFacts),
    Type(TypeFacts),
    Word(WordFacts),
    Macro(MacroFacts),
    Variable(VariableFacts),
    EnvVar(EnvVarFacts),
    Setting(SettingFacts),
}

/// Why a card was answered from before the last change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stale {
    JinjaIncomplete,
    SqlIncomplete,
    ProjectReading,
}

/// Markdown, links as `[text](target)`; every line ends with a newline.
pub fn render_card(card: &Card) -> String {
    match card {
        Card::Column(facts) => cards::render_column(facts),
        Card::UnknownName(facts) => cards::render_unknown_name(facts),
        Card::Star(facts) => cards::render_star(facts),
        Card::Cte(facts) => cards::render_cte(facts),
        Card::Alias(facts) => cards::render_alias(facts),
        Card::Table(facts) => cards::render_table(facts),
        Card::Function(facts) => cards::render_function(facts),
        Card::Type(facts) => cards::render_type(facts),
        Card::Word(facts) => cards::render_word(facts),
        Card::Macro(facts) => cards::render_macro(facts),
        Card::Variable(facts) => cards::render_variable(facts),
        Card::EnvVar(facts) => cards::render_env_var(facts),
        Card::Setting(facts) => cards::render_setting(facts),
    }
}

pub fn add_stale_line(card: &str, why: Stale) -> String {
    let _ = why;
    card.to_string()
}

//! Where a render first reads the environment.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use dbt_jinja_utils::listener::DefaultRenderingEventListener;
use minijinja::listener::RenderingEventListener;
use minijinja::machinery::Span;
use minijinja::{CodeLocation, OutputTrackerLocation, Value};

use s2_sourcemap::EnvironmentRead;

const ENV_VAR: &str = "env_var";

/// Whether the Jinja of `text` names `env_var`: in a tag, but not in a comment or a raw
/// block, and not in a string unless it is called there (`render("{{ env_var('A') }}")`).
pub(crate) fn mentions_env_var(text: &str) -> bool {
    text.contains(ENV_VAR) && any_tag_body(text, names_env_var)
}

/// Whether a tag of `text` calls one of `macros` by name, or dispatches to it
/// (`adapter.dispatch('name')`).
pub(crate) fn calls_macro(text: &str, macros: &BTreeSet<String>) -> bool {
    !macros.is_empty() && any_tag_body(text, |body| body_calls_macro(body, macros))
}

/// Whether `found` holds for the body of a tag of `text`, comments and raw blocks aside.
fn any_tag_body(text: &str, found: impl Fn(&str) -> bool) -> bool {
    let mut at = 0;
    while let Some(start) = text[at..].find('{').map(|offset| at + offset) {
        let kind = text[start..].get(..2);
        let close = match kind {
            Some("{#") => {
                at = text[start..]
                    .find("#}")
                    .map_or(text.len(), |end| start + end + 2);
                continue;
            }
            Some("{{") => "}}",
            Some("{%") => "%}",
            _ => {
                at = start + 1;
                continue;
            }
        };
        let (body_end, next) = find_tag_end(text, start + 2, close);
        let body = &text[start + 2..body_end];
        if kind == Some("{%") && opens_raw_block(body) {
            at = text[next..]
                .find("endraw")
                .and_then(|end| {
                    text[next + end..]
                        .find("%}")
                        .map(|close| next + end + close + 2)
                })
                .unwrap_or(text.len());
            continue;
        }
        if found(body) {
            return true;
        }
        at = next;
    }
    false
}

/// Whether a tag body calls a macro of `macros` outside any string.
fn body_calls_macro(body: &str, macros: &BTreeSet<String>) -> bool {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut word_start: Option<usize> = None;
    let characters: Vec<(usize, char)> = body.char_indices().collect();
    for (index, (at, character)) in characters.iter().copied().enumerate() {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if character == '\\' => escaped = true,
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if matches!(character, '\'' | '"') => quote = Some(character),
            None if character.is_alphanumeric() || character == '_' => {
                word_start.get_or_insert(at);
            }
            None => {
                if let Some(start) = word_start.take()
                    && is_called(&body[start..at], &body[at..], macros)
                {
                    return true;
                }
            }
        }
        if index + 1 == characters.len()
            && quote.is_none()
            && let Some(start) = word_start
            && is_called(&body[start..], "", macros)
        {
            return true;
        }
    }
    false
}

/// Whether `word`, followed by `rest`, is a call of one of `macros`.
fn is_called(word: &str, rest: &str, macros: &BTreeSet<String>) -> bool {
    let Some(arguments) = rest.trim_start().strip_prefix('(') else {
        return false;
    };
    if word == "dispatch" {
        let arguments = arguments.trim_start();
        return arguments
            .chars()
            .next()
            .filter(|quote| matches!(quote, '\'' | '"'))
            .and_then(|quote| arguments[1..].split(quote).next())
            .is_some_and(|name| macros.contains(name));
    }
    macros.contains(word)
}

fn opens_raw_block(body: &str) -> bool {
    let word = body.trim_start_matches(['-', '+']).trim_start();
    word.strip_prefix("raw").is_some_and(|rest| {
        !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
    })
}

/// Where the body of a tag ends (`close` outside any string) and where the text goes on.
fn find_tag_end(text: &str, from: usize, close: &str) -> (usize, usize) {
    let mut quote: Option<char> = None;
    for (offset, character) in text[from..].char_indices() {
        match (quote, character) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, _) if text[from + offset..].starts_with(close) => {
                return (from + offset, from + offset + close.len());
            }
            _ => {}
        }
    }
    (text.len(), text.len())
}

/// Whether a text of Jinja outside any tag, or the body of one, names `env_var` outside a
/// string, or inside one where it is called.
pub(crate) fn names_env_var(body: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (at, character) in body.char_indices() {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if character == '\\' => escaped = true,
            Some(open) if character == open => quote = None,
            None if matches!(character, '\'' | '"') => quote = Some(character),
            _ => {}
        }
        if body[at..].starts_with(ENV_VAR) {
            let called = body[at + ENV_VAR.len()..].trim_start().starts_with('(');
            if quote.is_none() || called {
                return true;
            }
        }
    }
    false
}

/// What in the project reads the environment where the fork's call hooks cannot see it.
#[derive(Debug, Default)]
pub(crate) struct EnvironmentSources {
    /// The `vars:` of dbt_project.yml whose definition mentions `env_var`.
    pub variables: BTreeSet<String>,
    /// `package.macro` of each macro whose text mentions `env_var`.
    pub macros: BTreeSet<String>,
    /// The names of the macros that read the environment, directly or through macros they
    /// call; an implementation `default__x` stands for `x`.
    pub reaching_macros: BTreeSet<String>,
    /// The file of each ephemeral model, by unique id: its SQL is injected into the
    /// models that read it.
    pub ephemerals: BTreeMap<String, PathBuf>,
}

/// The default listener and ours, counting the output the same way. `source` is the text
/// being rendered, when known.
pub(crate) fn prepare_listeners(
    quiet: bool,
    sources: Arc<EnvironmentSources>,
    source: &str,
) -> Vec<Rc<dyn RenderingEventListener>> {
    let location = Rc::new(OutputTrackerLocation::default());
    let default = Rc::new(DefaultRenderingEventListener::with_tracker(
        quiet,
        location.clone(),
    ));
    let reads = Rc::new(EnvironmentReadListener {
        location,
        sources,
        source: mentions_env_var(source).then(|| source.to_string()),
        calls: default.clone(),
        first: RefCell::new(None),
        called: Cell::new(false),
        ephemerals: RefCell::new(Vec::new()),
    });
    vec![reads, default]
}

/// What a render saw of the environment.
pub(crate) struct RenderReads {
    pub read: EnvironmentRead,
    /// The files of the ephemeral models it reads.
    pub ephemerals: Vec<PathBuf>,
}

impl RenderReads {
    /// The SQL of an ephemeral model is injected into the models that read it: when
    /// that model's render read the environment, or is not known, this render counts
    /// as read from its start.
    pub fn include_ephemerals(
        self,
        reads_environment: impl Fn(&Path) -> bool,
    ) -> EnvironmentRead {
        match self.ephemerals.iter().any(|file| reads_environment(file)) {
            true => EnvironmentRead::Unknown,
            false => self.read,
        }
    }
}

/// What `listener` saw, when it is ours.
pub(crate) fn find_environment_read(
    listener: &Rc<dyn RenderingEventListener>,
) -> Option<RenderReads> {
    let reads = listener
        .as_any()
        .downcast_ref::<EnvironmentReadListener>()?;
    Some(RenderReads {
        read: reads.describe_read(),
        ephemerals: reads.ephemerals.borrow().clone(),
    })
}

#[derive(Debug)]
struct FirstRead {
    offset: u32,
    variable: Option<String>,
}

/// Notes the length of the output when the environment is first read: by a call of
/// `env_var` or of a `var` defined from it, or by a macro whose text mentions `env_var`
/// starting to run. A call through another name, or in a string a function renders, does
/// not reach `on_function_call_start`: the tags of the template that mention `env_var`
/// count too.
#[derive(Debug)]
struct EnvironmentReadListener {
    location: Rc<OutputTrackerLocation>,
    sources: Arc<EnvironmentSources>,
    /// The template, when it mentions `env_var`.
    source: Option<String>,
    /// Holds the top-level tags the render has written.
    calls: Rc<DefaultRenderingEventListener>,
    first: RefCell<Option<FirstRead>>,
    /// A call of `env_var` or of such a `var` has been seen: nothing later counts.
    called: Cell<bool>,
    ephemerals: RefCell<Vec<PathBuf>>,
}

impl EnvironmentReadListener {
    /// A macro whose text mentions `env_var` starts: the read is at or after this.
    fn note_macro_start(&self) {
        let mut first = self.first.borrow_mut();
        if first.is_none() {
            *first = Some(FirstRead {
                offset: self.location.index(),
                variable: None,
            });
        }
    }

    fn note_call(&self, variable: Option<String>) {
        self.called.set(true);
        let offset = self.location.index();
        let mut first = self.first.borrow_mut();
        match &mut *first {
            None => *first = Some(FirstRead { offset, variable }),
            Some(read) if read.offset == offset && read.variable.is_none() => {
                read.variable = variable;
            }
            Some(_) => {}
        }
    }

    fn describe_read(&self) -> EnvironmentRead {
        let macro_spans = self.calls.macro_spans.borrow();
        let calls = &macro_spans.items;
        let mentioned_at = self.source.as_deref().and_then(|source| {
            calls.iter().find_map(|(tag, output)| {
                let text =
                    source.get(tag.start_offset as usize..tag.end_offset as usize)?;
                mentions_env_var(text).then_some(output.start_offset)
            })
        });
        let first = self.first.borrow();
        let (offset, variable) = match (&*first, mentioned_at) {
            (None, None) => return EnvironmentRead::Never,
            (None, Some(mentioned)) => (mentioned, None),
            (Some(read), Some(mentioned)) if mentioned < read.offset => {
                (mentioned, None)
            }
            (Some(read), _) => (read.offset, read.variable.clone()),
        };
        let offset = offset as usize;
        let calls_before = find_calls_before(calls, offset);
        let ended = calls_before
            .checked_sub(1)
            .map_or(0, |previous| calls[previous].1.end_offset as usize);
        EnvironmentRead::At {
            offset,
            calls_before,
            calls: calls.len(),
            after_previous: offset.saturating_sub(ended),
            variable,
        }
    }
}

/// How many tags had written all they write before `offset`.
fn find_calls_before(calls: &[(Span, Span)], offset: usize) -> usize {
    calls
        .iter()
        .position(|(_, output)| output.end_offset as usize > offset)
        .unwrap_or(calls.len())
}

impl RenderingEventListener for EnvironmentReadListener {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn name(&self) -> &str {
        "EnvironmentReadListener"
    }

    fn on_macro_start(&self, _: Option<&Path>, _: &u32, _: &u32, _: &u32) {}

    fn on_macro_stop(&self, _: Option<&Path>, _: &u32, _: &u32, _: &u32) {}

    fn on_malicious_return(&self, _: &CodeLocation) {}

    fn on_function_start(&self) {}

    fn on_function_end(&self) {}

    fn on_macro_execute_start(
        &self,
        name: &str,
        _call_site: Option<(&Path, &Span)>,
        _def_path: &Path,
        _def_span: &Span,
    ) {
        if self.first.borrow().is_none() && self.sources.macros.contains(name) {
            self.note_macro_start();
        }
    }

    fn on_ref_or_source_resolved(&self, unique_id: &str) {
        if let Some(file) = self.sources.ephemerals.get(unique_id) {
            let mut ephemerals = self.ephemerals.borrow_mut();
            if !ephemerals.contains(file) {
                ephemerals.push(file.clone());
            }
        }
    }

    fn on_function_call_start(&self, name: &str, args: &[Value]) {
        if self.called.get() {
            return;
        }
        let asked = args.first().and_then(|asked| asked.as_str());
        match (name, asked) {
            (ENV_VAR, asked) => self.note_call(asked.map(str::to_string)),
            ("var", Some(asked)) if self.sources.variables.contains(asked) => {
                self.note_call(None)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jinja_comment_that_names_env_var_is_no_mention() {
        assert!(mentions_env_var("select {{ env_var('A') }}"));
        assert!(!mentions_env_var("{# env_var is not used #}select 1"));
        assert!(mentions_env_var("{# a #}select {{ env_var('A') }}{# b #}"));
        assert!(!mentions_env_var("select env_var {# a #}"), "outside a tag");
        assert!(
            !mentions_env_var("{{ \"env_var\" }}"),
            "a string nothing calls"
        );
        assert!(mentions_env_var("{{ render(\"{{ env_var('A') }}\") }}"));
        assert!(mentions_env_var("{% set f = env_var %}"));
        assert!(!mentions_env_var(
            "{% raw %}{{ env_var('A') }}{% endraw %}select 1"
        ));
        assert!(mentions_env_var("{% raw %}x{% endraw %}{{ env_var('A') }}"));
        assert!(!mentions_env_var("select 'don''t' -- env_var"));
        assert!(!mentions_env_var("{# unclosed env_var"));
        assert!(!mentions_env_var("select 1"));
    }

    #[test]
    fn a_tag_that_calls_a_macro_or_dispatches_to_it_calls_it() {
        let macros: BTreeSet<String> = ["cfg".to_string()].into();
        assert!(calls_macro("{{ cfg() }}", &macros));
        assert!(calls_macro("{% if x %}{{ cfg ( 1) }}{% endif %}", &macros));
        assert!(calls_macro("{{ adapter.dispatch('cfg')() }}", &macros));
        assert!(
            !calls_macro("{{ 'cfg()' }}", &macros),
            "a string nothing calls"
        );
        assert!(!calls_macro("{{ cfg }}", &macros), "named, not called");
        assert!(!calls_macro("cfg()", &macros), "outside a tag");
        assert!(!calls_macro("{# cfg() #}", &macros));
    }
}

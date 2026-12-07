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

/// Whether `text` mentions `env_var` outside its Jinja comments.
pub(crate) fn mentions_env_var(text: &str) -> bool {
    let mut rest = text;
    while let Some(start) = rest.find("{#") {
        if rest[..start].contains(ENV_VAR) {
            return true;
        }
        rest = match rest[start..].find("#}") {
            Some(end) => &rest[start + end + 2..],
            None => "",
        };
    }
    rest.contains(ENV_VAR)
}

/// What in the project reads the environment where the fork's call hooks cannot see it.
#[derive(Debug, Default)]
pub(crate) struct EnvironmentSources {
    /// The `vars:` of dbt_project.yml whose definition mentions `env_var`.
    pub variables: BTreeSet<String>,
    /// `package.macro` of each macro whose text mentions `env_var`.
    pub macros: BTreeSet<String>,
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
        assert!(mentions_env_var("select env_var {# a #}"));
        assert!(!mentions_env_var("{# unclosed env_var"));
        assert!(!mentions_env_var("select 1"));
    }
}

//! Where a render first reads the environment.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use dbt_jinja_utils::listener::DefaultRenderingEventListener;
use minijinja::listener::RenderingEventListener;
use minijinja::machinery::Span;
use minijinja::{CodeLocation, OutputTrackerLocation, Value};

use s2_sourcemap::EnvironmentRead;

use crate::environment::{NamedVariables, calls_variable};

const ENV_VAR: &str = "env_var";

/// Whether the Jinja of `text` names `env_var`: in a tag, but not in a comment or a raw
/// block, and not in a string unless it is called there (`render("{{ env_var('A') }}")`).
pub(crate) fn mentions_env_var(text: &str) -> bool {
    text.contains(ENV_VAR) && any_tag_body(text, names_env_var)
}

/// Whether a tag of `text` reads what the node holds: `model`, `node`, `graph` or `config`
/// other than called. What YAML wrote from the environment reaches the SQL through these,
/// not through `env_var`.
pub(crate) fn mentions_node_attribute(text: &str) -> bool {
    any_tag_body(text, names_node_attribute)
}

fn names_node_attribute(body: &str) -> bool {
    find_words(body).into_iter().any(|word| {
        let attribute = body[..word.start].trim_end().ends_with('.');
        let rest = body[word.end..].trim_start();
        match &body[word] {
            "model" | "node" | "graph" => !attribute,
            "config" => !attribute && !rest.starts_with('('),
            _ => false,
        }
    })
}

/// Whether a tag of `text` can read the environment by name, or what the node holds when
/// some YAML of the project reads it.
pub(crate) fn mentions_environment(text: &str, sources: &EnvironmentSources) -> bool {
    mentions_env_var(text) || (sources.properties_read && mentions_node_attribute(text))
}

/// The macros that reach the environment, by `package.name`: a call is placed as dbt
/// places it, in the root project and the calling package, or in the package it names.
#[derive(Debug, Default, Clone)]
pub(crate) struct ReachingMacros {
    root: String,
    /// Every macro, and the `x` that each `adapter__x` implements.
    defined: BTreeSet<String>,
    reaching: BTreeSet<String>,
    names: BTreeSet<String>,
    packages: BTreeSet<String>,
}

impl ReachingMacros {
    pub fn new(root: &str, defined: BTreeSet<String>) -> ReachingMacros {
        let packages = defined
            .iter()
            .filter_map(|id| id.split_once('.').map(|(package, _)| package.to_string()))
            .collect();
        ReachingMacros {
            root: root.to_string(),
            packages,
            defined,
            reaching: BTreeSet::new(),
            names: BTreeSet::new(),
        }
    }

    pub fn add(&mut self, id: String) {
        if let Some((_, name)) = id.split_once('.') {
            self.names.insert(name.to_string());
        }
        self.reaching.insert(id);
    }

    pub fn contains(&self, id: &str) -> bool {
        self.reaching.contains(id)
    }

    pub fn len(&self) -> usize {
        self.reaching.len()
    }

    pub fn is_empty(&self) -> bool {
        self.reaching.is_empty()
    }

    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.reaching.iter()
    }

    fn has_name(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// Whether a call of `name` that dbt looks up in `packages` reaches the environment;
    /// when none of them has the macro, one of that name in any package does.
    fn reaches(&self, packages: &[&str], name: &str) -> bool {
        if !self.has_name(name) {
            return false;
        }
        let found: Vec<String> = packages
            .iter()
            .map(|package| format!("{package}.{name}"))
            .filter(|id| self.defined.contains(id))
            .collect();
        found.is_empty() || found.iter().any(|id| self.reaching.contains(id))
    }
}

/// Whether a tag of `text`, written in `package`, can read the environment: it names
/// `env_var` or a macro of `macros` (called or not: an alias is one `set` away),
/// dispatches to one, or calls `var` for one of `variables`; and, when there are any, a
/// `var` whose name is not a plain string, or a lookup of a macro by a name the tag
/// computes.
pub(crate) fn reaches_environment(
    text: &str,
    variables: &BTreeSet<String>,
    macros: &ReachingMacros,
    package: &str,
) -> bool {
    any_tag_body(text, |body| {
        names_env_var(body)
            || calls_variable(body, variables)
            || find_words(body)
                .into_iter()
                .any(|word| reaches_by_word(body, word, variables, macros, package))
    })
}

fn reaches_by_word(
    body: &str,
    word: Range<usize>,
    variables: &BTreeSet<String>,
    macros: &ReachingMacros,
    package: &str,
) -> bool {
    let name = &body[word.clone()];
    let rest = body[word.end..].trim_start();
    let attribute = body[..word.start].trim_end().ends_with('.');
    let reaches = match find_qualifier(body, word.start) {
        Qualifier::None => macros.reaches(&[macros.root.as_str(), package], name),
        Qualifier::Package(qualifier) => macros.reaches(&[qualifier], name),
        Qualifier::Unknown => macros.has_name(name),
    };
    if reaches {
        return true;
    }
    match (name, rest.strip_prefix('(')) {
        ("var", None) if !attribute => !variables.is_empty(),
        ("var", Some(arguments)) if !attribute => {
            !variables.is_empty() && plain_first_argument(arguments).is_none()
        }
        ("dispatch", Some(arguments)) => match plain_first_argument(arguments) {
            Some((asked, after)) => match after.strip_prefix(',') {
                None => macros.reaches(&[macros.root.as_str(), package], asked),
                Some(next) => match plain_first_argument(next) {
                    Some((namespace, _)) => {
                        macros.reaches(&[macros.root.as_str(), namespace], asked)
                    }
                    None => macros.has_name(asked),
                },
            },
            None => !macros.is_empty(),
        },
        ("context", _) if !attribute => !macros.is_empty(),
        (package, _) if !attribute && macros.packages.contains(package) => {
            !macros.is_empty() && is_looked_up_in(rest)
        }
        _ => false,
    }
}

/// Whether `rest`, what follows a package's name, looks a macro up in it by a name: `[…]`
/// or `.get(…)`.
fn is_looked_up_in(rest: &str) -> bool {
    rest.starts_with('[')
        || rest
            .strip_prefix('.')
            .and_then(|after| after.trim_start().strip_prefix("get"))
            .is_some_and(|after| after.trim_start().starts_with('('))
}

/// What the word of a call is written after: nothing, a package, or something else.
enum Qualifier<'a> {
    None,
    Package(&'a str),
    Unknown,
}

fn find_qualifier(body: &str, at: usize) -> Qualifier<'_> {
    let Some(before) = body[..at].trim_end().strip_suffix('.') else {
        return Qualifier::None;
    };
    let before = before.trim_end();
    let start = before
        .char_indices()
        .rev()
        .find(|(_, character)| !(character.is_alphanumeric() || *character == '_'))
        .map_or(0, |(index, character)| index + character.len_utf8());
    match &before[start..] {
        "" => Qualifier::Unknown,
        package => Qualifier::Package(package),
    }
}

/// The text of the string that is the whole first argument of a call, `arguments` being
/// what follows its `(`, and what comes after that string.
pub(crate) fn plain_first_argument(arguments: &str) -> Option<(&str, &str)> {
    let arguments = arguments.trim_start();
    let quote = arguments
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"'))?;
    let (asked, after) = arguments[1..].split_once(quote)?;
    let after = after.trim_start();
    (!asked.contains('\\') && after.starts_with([',', ')'])).then_some((asked, after))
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

/// Where the identifiers of a tag body are, outside any string.
fn find_words(body: &str) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start: Option<usize> = None;
    for (at, character) in body.char_indices() {
        if let Some(open) = quote {
            match character {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                _ if character == open => quote = None,
                _ => {}
            }
            continue;
        }
        if character.is_alphanumeric() || character == '_' {
            start.get_or_insert(at);
            continue;
        }
        words.extend(start.take().map(|start| start..at));
        if matches!(character, '\'' | '"') {
            quote = Some(character);
        }
    }
    if quote.is_none() {
        words.extend(start.map(|start| start..body.len()));
    }
    words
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
    /// The macros that read the environment, directly or through macros they call; an
    /// implementation `default__x` stands for `x`.
    pub reaching_macros: ReachingMacros,
    /// What `target.*` shows: dbt S2 shows it too.
    pub target_names: BTreeSet<String>,
    /// The file of each ephemeral model, by unique id: its SQL is injected into the
    /// models that read it.
    pub ephemerals: BTreeMap<String, PathBuf>,
    /// Whether any YAML of the project or its packages reads the environment.
    pub properties_read: bool,
    /// `package.macro` of each macro whose text reads what the node holds.
    pub attribute_macros: BTreeSet<String>,
    /// The variables the project names.
    pub named: NamedVariables,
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
    let mentioned = mentions_environment(source, &sources);
    let reads = Rc::new(EnvironmentReadListener {
        location,
        sources,
        source: mentioned.then(|| source.to_string()),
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
    /// The template, when it mentions the environment (see `mentions_environment`).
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
                mentions_environment(text, &self.sources).then_some(output.start_offset)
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
        let reads = self.sources.macros.contains(name)
            || (self.sources.properties_read
                && self.sources.attribute_macros.contains(name));
        if self.first.borrow().is_none() && reads {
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

    fn names(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    /// The project `shop`'s macros: `defined` and, of those, the `reaching` ones.
    fn macros(defined: &[&str], reaching: &[&str]) -> ReachingMacros {
        let mut macros = ReachingMacros::new("shop", names(defined));
        reaching.iter().for_each(|id| macros.add(id.to_string()));
        macros
    }

    #[test]
    fn a_tag_that_names_a_macro_calls_dispatches_to_or_looks_it_up_reaches_it() {
        let none = names(&[]);
        let reaching = macros(&["shop.cfg", "pkg.other"], &["shop.cfg"]);
        for text in [
            "{{ cfg() }}",
            "{% if x %}{{ cfg ( 1) }}{% endif %}",
            "{{ adapter.dispatch('cfg')() }}",
            "{% set f = cfg %}",
            "{{ run(cfg) }}",
            "{% set d = {'k': cfg} %}",
            "{{ pkg.cfg() }}",
            "{{ adapter.dispatch(name)() }}",
            "{{ context[name]() }}",
            "{{ context.get(name)() }}",
            "{% set c = context %}",
            "{{ pkg['x']() }}",
            "{{ pkg [name]() }}",
            "{{ pkg.get('x')() }}",
            "{{ pkg . get (name)() }}",
        ] {
            assert!(
                reaches_environment(text, &none, &reaching, "shop"),
                "{text}"
            );
        }
        for text in [
            "{{ 'cfg()' }}",
            "cfg()",
            "{# cfg() #}",
            "{{ adapter.dispatch('other')() }}",
            "{{ x.context }}",
            "{{ pkg }}",
            "{{ pkg.getter }}",
            "{{ x.pkg['k'] }}",
            "{{ cfg_other() }}",
            "{% raw %}{{ cfg() }}{% endraw %}",
        ] {
            assert!(
                !reaches_environment(text, &none, &reaching, "shop"),
                "{text}"
            );
        }
        let nothing = macros(&[], &[]);
        for text in ["{{ context[name]() }}", "{{ adapter.dispatch(n)() }}"] {
            assert!(
                !reaches_environment(text, &none, &nothing, "shop"),
                "no macro reaches the environment: {text}"
            );
        }
    }

    #[test]
    fn a_call_is_placed_in_the_packages_dbt_looks_in() {
        let none = names(&[]);
        let reaching = macros(
            &[
                "shop.same",
                "pkg.same",
                "pkg.only",
                "shop.x",
                "pkg.x",
                "pkg.default__x",
            ],
            &["pkg.same", "pkg.only", "pkg.x", "pkg.default__x"],
        );
        let reads = |text: &str, package: &str| {
            reaches_environment(text, &none, &reaching, package)
        };
        assert!(
            !reads("{{ same() }}", "shop"),
            "the root's own macro reads nothing"
        );
        assert!(!reads("{{ x() }}", "shop"), "nor does the root's x");
        assert!(!reads("{{ adapter.dispatch('x')() }}", "shop"));
        assert!(reads("{{ pkg.same() }}", "shop"), "the package's is named");
        assert!(
            reads("{{ same() }}", "pkg"),
            "a package's own macro, inside it"
        );
        assert!(
            reads("{{ only() }}", "shop"),
            "no macro of the name here: any package's"
        );
        assert!(reads("{{ adapter.dispatch('x', 'pkg')() }}", "shop"));
        assert!(reads("{{ adapter.dispatch('x', ns)() }}", "shop"));
    }

    #[test]
    fn a_tag_that_calls_var_reaches_the_environment_by_a_name_it_cannot_be_sure_of() {
        let none = names(&[]);
        let nothing = macros(&[], &[]);
        let variables = names(&["from_env"]);
        for text in [
            "{% set t = var('from_env') %}",
            "{{ config(tags=[var( \"from_env\", 1)]) }}",
            "{{ var(name) }}",
            "{{ var('a' ~ b) }}",
            "{{ var('a' if x else 'b') }}",
            "{% set v = var %}",
            "{{ var() }}",
        ] {
            assert!(
                reaches_environment(text, &variables, &nothing, "shop"),
                "{text}"
            );
        }
        for text in [
            "{{ var('plain') }}",
            "{{ var('plain', 'default') }}",
            "{{ x.var(name) }}",
            "{{ my_var(name) }}",
            "{# var(name) #}",
            "{{ 'var(name)' }}",
        ] {
            assert!(
                !reaches_environment(text, &variables, &nothing, "shop"),
                "{text}"
            );
        }
        assert!(
            !reaches_environment("{{ var(name) }}", &none, &nothing, "shop"),
            "no variable is defined from the environment: any name is safe"
        );
    }

    #[test]
    fn a_tag_that_reads_what_the_node_holds_can_print_what_yaml_wrote_from_the_environment()
     {
        for text in [
            "{{ model.config.docs.node_color }}",
            "{{ model['tags'] | join(',') }}",
            "{% set m = model %}",
            "{{ config.get('tags') }}",
            "{{ config . require ('x') }}",
            "{{ config.meta_get('owner') }}",
            "{% set c = config %}",
            "{{ graph.nodes | length }}",
            "{{ node.config.meta }}",
            "{% if model.description %}x{% endif %}",
        ] {
            assert!(mentions_node_attribute(text), "{text}");
        }
        for text in [
            "{{ config(materialized='view') }}",
            "{{ config (tags=['a']) }}",
            "{{ x.model }}",
            "{{ x.config.get('a') }}",
            "{{ models }}",
            "{{ my_model }}",
            "{{ 'model.config' }}",
            "{# model.config #}",
            "{% raw %}{{ model }}{% endraw %}",
            "model.config.get('a')",
            "{{ docs }}",
            "select 1",
        ] {
            assert!(!mentions_node_attribute(text), "{text}");
        }
    }

    #[test]
    fn the_node_counts_as_a_read_only_where_yaml_reads_the_environment() {
        let reads = |text: &str, properties_read: bool| {
            let sources = EnvironmentSources {
                properties_read,
                ..EnvironmentSources::default()
            };
            mentions_environment(text, &sources)
        };
        assert!(reads("{{ model.config.docs.node_color }}", true));
        assert!(!reads("{{ model.config.docs.node_color }}", false));
        assert!(
            reads("{{ env_var('A') }}", false),
            "env_var is a read anyway"
        );
        assert!(!reads("{{ config(materialized='view') }}", true));
    }
}

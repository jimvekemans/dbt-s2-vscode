//! The rules a project defines itself: each entry of `style.custom_rules` and each
//! shorthand of `style.function_renames` and `style.type_renames` becomes a compiled
//! pattern with an id, a mode and the texts the editor shows for it.

use super::candidates::{Candidate, Find, FixOffer, Rewrite};
use super::messages::plain_line;
use super::options::{
    CustomRuleMode, CustomRuleSpec, FunctionRename, PatternSource, ReplacementTemplate,
    TypeRename,
};
use super::pattern::{CompiledPattern, PatternCompiler, PatternError, ReplacementKind};
use super::project_file::StyleSettings;
use super::rules::CustomRuleId;
use crate::project_rules::RuleState;

/// A custom rule whose pattern compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledCustomRule {
    spec: CustomRuleSpec,
    pattern: CompiledPattern,
}

/// A rule of the project that could not be compiled, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomRuleProblem {
    /// The entry as the project wrote it: the id of a rule, or what a shorthand renames.
    pub entry: String,
    pub error: PatternError,
}

/// What `style.function_renames`, `style.type_renames` and `style.custom_rules` make.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompiledRules {
    /// In the order the project wrote them: the shorthands, then the rules.
    pub rules: Vec<CompiledCustomRule>,
    pub problems: Vec<CustomRuleProblem>,
    /// How many rules came after the `MOST_RULES`th and were not compiled.
    pub left_out: usize,
}

/// The most rules a project defines, the two shorthands included: each rule is proven on
/// the whole model in every round it makes, so the time of *Refactor File* grows with it.
pub const MOST_RULES: usize = 256;

/// The names that the SQL parser reads as syntax with words of its own (`cast(x as t)`,
/// `extract(part from x)`, `position(a in b)`): a rename of them would match nothing.
const SYNTAX_OF_ITS_OWN: [&str; 15] = [
    "array",
    "case",
    "cast",
    "convert",
    "exists",
    "extract",
    "interval",
    "map",
    "match",
    "not",
    "overlay",
    "position",
    "safe_cast",
    "try_cast",
    "try_convert",
];

/// Compiles the rules the settings define; an entry that does not compile is a problem
/// of its own and the others are still compiled.
pub fn compile_custom_rules(settings: &StyleSettings) -> CompiledRules {
    let mut compiled = CompiledRules::default();
    for rename in &settings.function_renames {
        let entry = format!("{} -> {}", rename.from, rename.to);
        match CompiledCustomRule::lower_function_rename(rename) {
            Ok(rule) => compiled.rules.push(rule),
            Err(error) => compiled.problems.push(CustomRuleProblem { entry, error }),
        }
    }
    for rename in &settings.type_renames {
        let entry = format!("{} -> {}", rename.from, rename.to);
        match CompiledCustomRule::lower_type_rename(rename) {
            Ok(rules) => compiled.rules.extend(rules),
            Err(error) => compiled.problems.push(CustomRuleProblem { entry, error }),
        }
    }
    for spec in &settings.custom_rules {
        match CompiledCustomRule::compile(spec) {
            Ok(rule) => compiled.rules.push(rule),
            Err(error) => compiled.problems.push(CustomRuleProblem {
                entry: spec.id.to_string(),
                error,
            }),
        }
    }
    compiled.left_out = compiled.rules.len().saturating_sub(MOST_RULES);
    compiled.rules.truncate(MOST_RULES);
    compiled
}

impl CompiledCustomRule {
    /// Compiles the entry's pattern, replacement and guards.
    pub fn compile(spec: &CustomRuleSpec) -> Result<CompiledCustomRule, PatternError> {
        let mut builder = PatternCompiler::match_sql(spec.pattern.as_str());
        if let Some(replacement) = &spec.replacement {
            builder = builder.replace_with(replacement.as_str());
        }
        for (variable, guard) in &spec.guards {
            builder = builder.guard(variable, *guard);
        }
        Ok(CompiledCustomRule {
            spec: spec.clone(),
            pattern: builder.compile()?,
        })
    }

    /// `style.function_renames`: `from(…)` is written `to(…)`, with `arity` arguments
    /// when it says.
    pub fn lower_function_rename(
        rename: &FunctionRename,
    ) -> Result<CompiledCustomRule, PatternError> {
        let (from, to) = (rename.from.trim(), rename.to.trim());
        for name in [from, to] {
            if !is_a_name(name) {
                return Err(PatternError::BadName {
                    name: name.to_string(),
                });
            }
        }
        let arguments = match rename.arity {
            Some(arity) if arity > 8 => {
                return Err(PatternError::TooManyArguments {
                    name: format!("{from} with {arity} arguments"),
                    most: 8,
                });
            }
            Some(arity) => (1..=arity)
                .map(|at| format!("$a{at}"))
                .collect::<Vec<String>>()
                .join(", "),
            None => "$...arguments".to_string(),
        };
        let spec = CustomRuleSpec {
            id: rename_id("function-rename", from, to, rename.arity)?,
            summary: format!("call `{to}` instead of `{from}`"),
            pattern: PatternSource::new(&format!("{from}({arguments})")),
            replacement: Some(ReplacementTemplate::new(&format!("{to}({arguments})"))),
            because: rename.because.clone(),
            mode: rename.mode,
            guards: Vec::new(),
        };
        // Syntax with words of its own is no call, whatever its name looks like.
        let refused = || PatternError::SyntaxOfItsOwn {
            name: from.to_string(),
        };
        if SYNTAX_OF_ITS_OWN
            .iter()
            .any(|word| word.eq_ignore_ascii_case(from))
        {
            return Err(refused());
        }
        let rule = CompiledCustomRule::compile(&spec).map_err(|error| match error {
            PatternError::NotSql { .. } => refused(),
            other => other,
        })?;
        match rule.pattern.is_a_plain_call() {
            true => Ok(rule),
            false => Err(refused()),
        }
    }

    /// `style.type_renames`: a type is written as another, in a `cast(x as t)` and
    /// after `:>`.
    pub fn lower_type_rename(
        rename: &TypeRename,
    ) -> Result<Vec<CompiledCustomRule>, PatternError> {
        let (from, to) = (rename.from.trim(), rename.to.trim());
        for name in [from, to] {
            if !is_a_type(name) {
                return Err(PatternError::BadName {
                    name: name.to_string(),
                });
            }
        }
        let id = rename_id("type-rename", from, to, None)?;
        let forms = [
            (
                id.to_string(),
                format!("cast($x as {from})"),
                format!("cast($x as {to})"),
            ),
            (
                format!("{id}-operator"),
                format!("$x :> {from}"),
                format!("$x :> {to}"),
            ),
        ];
        forms
            .into_iter()
            .map(|(id, pattern, replacement)| {
                CompiledCustomRule::compile(&CustomRuleSpec {
                    id: CustomRuleId::parse(&id)
                        .map_err(|_| PatternError::IdTooLong { id: id.clone() })?,
                    summary: format!("write the type `{to}` instead of `{from}`"),
                    pattern: PatternSource::new(&pattern),
                    replacement: Some(ReplacementTemplate::new(&replacement)),
                    because: None,
                    mode: CustomRuleMode::Fix,
                    guards: Vec::new(),
                })
            })
            .collect()
    }

    pub fn id(&self) -> &CustomRuleId {
        &self.spec.id
    }

    pub fn mode(&self) -> CustomRuleMode {
        self.spec.mode
    }

    pub fn summary(&self) -> &str {
        &self.spec.summary
    }

    pub fn spec(&self) -> &CustomRuleSpec {
        &self.spec
    }

    pub fn pattern(&self) -> &CompiledPattern {
        &self.pattern
    }

    /// Whether *Refactor File* makes the rule's rewrite in the state the rule is in:
    /// it has a replacement, and is set to `fix` or is `on` with the mode `fix`.
    pub fn makes_changes(&self, state: RuleState) -> bool {
        let rewrites = self.pattern.replacement_kind().is_some();
        rewrites
            && match state {
                RuleState::Off => false,
                RuleState::Fix => true,
                RuleState::On => self.spec.mode == CustomRuleMode::Fix,
            }
    }

    /// The macro a replacement in Jinja calls: `safe_divide` in `{{ safe_divide(…) }}`.
    pub(crate) fn macro_name(&self) -> Option<String> {
        let replacement = self.spec.replacement.as_ref()?;
        let inner = replacement.as_str().trim().strip_prefix("{{")?;
        let name: String = inner
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.')
            .collect();
        (!name.is_empty()).then_some(name)
    }

    /// The places of the compiled SQL where the rule applies, as candidates. A place
    /// whose text is not written in the file is a candidate with the reason it is left.
    pub(crate) fn find_candidates(&self, find: &Find) -> Vec<Candidate> {
        let compiled = find.compiled;
        let sql_text = &compiled.parsed.text;
        self.pattern
            .find_matches_in(&compiled.sql, &compiled.parsed)
            .into_iter()
            .map(|matched| {
                let old = sql_text.slice(matched.span).to_string();
                let written = self.pattern.replacement().map(|_| {
                    self.pattern.render_replacement(
                        &matched,
                        |span| {
                            find.is_written_in_the_file(span)
                                .then(|| sql_text.slice(span).to_string())
                        },
                        find.words,
                    )
                });
                let (fixes, change, refused) = match written {
                    None => (Vec::new(), None, None),
                    Some(Some(new)) => (
                        vec![FixOffer {
                            title: plain_line(&self.spec.summary),
                            edits: vec![Rewrite::replace(matched.span, new.clone())],
                        }],
                        // What Jinja writes can come from the environment: never quoted.
                        find.is_written_in_the_file(matched.span)
                            .then(|| (plain_line(&old), plain_line(&new))),
                        None,
                    ),
                    Some(None) => (
                        Vec::new(),
                        None,
                        Some(
                            "what it would write holds text that Jinja writes: dbt S2 cannot copy it"
                                .to_string(),
                        ),
                    ),
                };
                Candidate {
                    rule: self.spec.id.clone().into(),
                    shown_at: matched.span,
                    what: plain_line(&self.spec.summary),
                    fixes,
                    change,
                    refused,
                    needs_engine: None,
                }
            })
            .collect()
    }

    /// What *Explain Rule* shows: the project's own words and the pattern.
    pub fn explain(&self) -> String {
        let spec = &self.spec;
        let id = plain_line(spec.id.as_str());
        let because = spec
            .because
            .as_deref()
            .map(plain_line)
            .filter(|text| !text.is_empty());
        let finds = format!("It finds `{}`.", plain_line(spec.pattern.as_str()));
        let writes = match (&spec.replacement, self.pattern.replacement_kind()) {
            (Some(replacement), _) => {
                format!("It writes `{}`.", plain_line(replacement.as_str()))
            }
            (None, _) => "It only finds: there is no edit.".to_string(),
        };
        let mode = match spec.mode {
            CustomRuleMode::Fix => {
                "Refactor File makes the change, proven; a change that is not proven is not made and the report says why."
            }
            CustomRuleMode::Decide => {
                "Refactor File never makes it: the finding offers the change, and you decide."
            }
        };
        let proof = match self.pattern.replacement_kind() {
            Some(ReplacementKind::Sql) => {
                "How it is proven: the compiled SQL before and after must be one tree once what the pattern finds is written as the replacement on both sides, the model must return the same columns from the same inputs, and, when dbt S2 is live, SingleStore must give each column the type it had."
            }
            Some(ReplacementKind::JinjaMacro) => {
                "How it is proven: the model is rendered again with the macro call, and must return the same columns from the same inputs; when dbt S2 is live, SingleStore must give each column the type it had. That proves the columns and their types, not the rows: nothing here sees whether the macro returns the same values."
            }
            None => "There is nothing to prove: the rule only finds.",
        };
        let guards = match spec.guards.is_empty() {
            true => String::new(),
            false => {
                let listed: Vec<String> = spec
                    .guards
                    .iter()
                    .map(|(variable, guard)| {
                        format!(
                            "`${}` is {}",
                            plain_line(variable),
                            describe_guard(*guard)
                        )
                    })
                    .collect();
                format!("\n\nOnly where {}.", listed.join(" and "))
            }
        };
        let why = because
            .map(|text| format!("\n\nWhy: {text}"))
            .unwrap_or_default();
        format!(
            "{id} (rule of this project)\n\n{}\n\n{finds} {writes}{guards}{why}\n\n{mode} {proof}\n\nTo switch it off: `{id}: off` under `rules:` in dbt_s2.yml, \"{id}\": \"off\" in the setting `dbtS2.rules`, or `meta: {{dbt_s2: {{allow: [{id}]}}}}` on one model.",
            plain_line(&spec.summary)
        )
    }
}

fn describe_guard(guard: super::options::CaptureGuard) -> &'static str {
    use super::options::CaptureGuard;
    match guard {
        CaptureGuard::Literal => "a literal",
        CaptureGuard::NonNullLiteral => "a literal other than null",
        CaptureGuard::Identifier => "a name",
        CaptureGuard::NotLiteral => "not a literal",
    }
}

/// A function name: letters, digits and `_`, not starting with a digit.
fn is_a_name(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 40
}

/// A type: names and a size, such as `int4` or `decimal(10, 2)`.
fn is_a_type(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && name.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | ',' | '(' | ')')
        })
        && name.len() <= 40
}

/// The id of a rule a shorthand makes: `function-rename-substr-to-substring`.
fn rename_id(
    prefix: &str,
    from: &str,
    to: &str,
    arity: Option<usize>,
) -> Result<CustomRuleId, PatternError> {
    let words = |text: &str| {
        text.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect::<Vec<&str>>()
            .join("-")
    };
    let mut id = format!("{prefix}-{}-to-{}", words(from), words(to));
    if let Some(arity) = arity {
        id.push_str(&format!("-{arity}"));
    }
    CustomRuleId::parse(&id).map_err(|_| PatternError::IdTooLong { id })
}

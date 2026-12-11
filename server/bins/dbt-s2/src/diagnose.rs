//! `dbt-s2 diagnose`: what the editor would underline for a file's text, without
//! saving it; with `--all`, every model's saved text read as if typed and compared
//! with the saved file.

use crate::exit::Exit;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString};
use miette::{IntoDiagnostic, miette};
use s2_engine::EngineProject;
use s2_graph::index_project;
use s2_lsp::diagnose::{Blocked, Diagnoser, StepTimes, Typed, TypedOutcome};
use s2_project::SourceColumns;
use s2_refactor::{PlaceKind, PlaceRules};

use crate::cli::{Cli, DiagnoseArgs, EngineArgs, WarehouseColumnsArg};
use crate::rules::read_rules;
use crate::source::{
    apply_kept_columns, engine_messages, find_cache_dir, prepare_engine_options,
};

const LARGEST_TEMPLATES: usize = 10;

pub fn run_diagnose(cli: &Cli, args: &DiagnoseArgs) -> miette::Result<Exit> {
    let read = read_rules(
        Some(&args.project),
        args.settings.settings.as_ref(),
        &PlaceRules::of(PlaceKind::CommandLine),
    )?;
    let mut opened = open_project(cli, args)?;
    let skipped = read.in_force.checks_off();
    if !skipped.is_empty() {
        opened.diagnoser = opened.diagnoser.skipping(skipped);
    }
    match args.all {
        true => compare_every_model(&mut opened, args.details.as_deref()),
        false => diagnose_files(&mut opened, args),
    }
}

fn open_project(cli: &Cli, args: &DiagnoseArgs) -> miette::Result<Opened> {
    let engine = &args.engine;
    let columns = args.warehouse_columns;
    open_project_of(cli, engine, &args.project, columns, args.all)
}

/// The project as the language server reads it; `brief` says less about kept columns.
pub fn open_project_of(
    cli: &Cli,
    engine_args: &EngineArgs,
    project: &Path,
    warehouse_columns: WarehouseColumnsArg,
    brief: bool,
) -> miette::Result<Opened> {
    let options =
        prepare_engine_options(engine_args, project).messages(engine_messages(cli));
    let mut engine = EngineProject::open(options).into_diagnostic()?;
    let mut indexed =
        index_project(&mut engine, SourceColumns::Auto).into_diagnostic()?;
    if warehouse_columns == WarehouseColumnsArg::Kept {
        let cache_dir = find_cache_dir(engine_args, project);
        let note = apply_kept_columns(&mut indexed, &mut engine, &cache_dir)?;
        match (note, brief) {
            (Some(_), true) => eprintln!("Kept warehouse columns are used."),
            (Some(note), false) => eprintln!("{note}"),
            (None, _) => {}
        }
    }
    let root = engine.project_dir().to_path_buf();
    Ok(Opened {
        diagnoser: Diagnoser::new(engine, indexed, root.clone()),
        root,
    })
}

pub struct Opened {
    pub diagnoser: Diagnoser,
    pub root: PathBuf,
}

fn diagnose_files(opened: &mut Opened, args: &DiagnoseArgs) -> miette::Result<Exit> {
    if args.stdin && args.files.len() != 1 {
        return Err(miette!(
            "--stdin reads the text of one file; name exactly one"
        ));
    }
    let mut lines = Vec::new();
    let mut counts = SeverityCounts::default();
    for file in &args.files {
        let relative = find_relative_path(&opened.root, file)?;
        let text = match args.stdin {
            true => read_stdin()?,
            false => std::fs::read_to_string(opened.root.join(&relative))
                .map_err(|error| miette!("cannot read {}: {error}", file.display()))?,
        };
        let typed = opened.diagnoser.diagnose_text(&relative, &text);
        for diagnostic in &typed.diagnostics {
            counts.add(diagnostic);
            lines.push(describe_diagnostic(&relative, &text, diagnostic));
        }
    }
    lines.sort();
    for line in &lines {
        sayln!("{line}");
    }
    sayln!("{}", counts.describe());
    match counts.errors {
        0 => Ok(Exit::Done),
        _ => Ok(Exit::NotDone),
    }
}

/// From the current folder first, then from the project.
pub fn find_relative_path(root: &Path, file: &Path) -> miette::Result<PathBuf> {
    if let Ok(absolute) = file.canonicalize()
        && let Ok(relative) = absolute.strip_prefix(root)
    {
        return Ok(relative.to_path_buf());
    }
    if root.join(file).is_file() {
        return Ok(file.to_path_buf());
    }
    Err(miette!(
        "{} is not a file of the project in {}",
        file.display(),
        root.display()
    ))
}

pub fn read_stdin() -> miette::Result<String> {
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .into_diagnostic()?;
    match text.is_empty() {
        true => Err(miette!(
            "Standard input was empty: --stdin reads the text of the file from it."
        )),
        false => Ok(text),
    }
}

/// `path:line:col-line:col severity code message`, from 1, the end exclusive.
fn describe_diagnostic(relative: &Path, text: &str, diagnostic: &Diagnostic) -> String {
    let at = |position: lsp_types::Position| {
        let line = text.lines().nth(position.line as usize).unwrap_or_default();
        let column = count_characters(line, position.character);
        format!("{}:{}", position.line + 1, column + 1)
    };
    format!(
        "{}:{}-{} {} {} {}",
        relative.display(),
        at(diagnostic.range.start),
        at(diagnostic.range.end),
        severity_name(diagnostic.severity),
        code_of(diagnostic),
        diagnostic.message.replace('\n', " ")
    )
}

/// Characters before a UTF-16 column.
fn count_characters(line: &str, utf16: u32) -> usize {
    let mut units = 0;
    let mut characters = 0;
    for character in line.chars() {
        if units >= utf16 as usize {
            break;
        }
        units += character.len_utf16();
        characters += 1;
    }
    characters + (utf16 as usize).saturating_sub(units)
}

fn severity_name(severity: Option<DiagnosticSeverity>) -> &'static str {
    match severity {
        Some(DiagnosticSeverity::ERROR) => "error",
        Some(DiagnosticSeverity::WARNING) => "warning",
        Some(DiagnosticSeverity::INFORMATION) => "information",
        _ => "hint",
    }
}

fn code_of(diagnostic: &Diagnostic) -> String {
    match &diagnostic.code {
        Some(NumberOrString::String(code)) => code.clone(),
        Some(NumberOrString::Number(code)) => code.to_string(),
        None => "-".to_string(),
    }
}

#[derive(Default)]
struct SeverityCounts {
    errors: usize,
    warnings: usize,
    information: usize,
    hints: usize,
}

impl SeverityCounts {
    fn add(&mut self, diagnostic: &Diagnostic) {
        match diagnostic.severity {
            Some(DiagnosticSeverity::ERROR) => self.errors += 1,
            Some(DiagnosticSeverity::WARNING) => self.warnings += 1,
            Some(DiagnosticSeverity::INFORMATION) => self.information += 1,
            _ => self.hints += 1,
        }
    }

    fn describe(&self) -> String {
        let total = self.errors + self.warnings + self.information + self.hints;
        if total == 0 {
            return "no problems".to_string();
        }
        let counted = |count: usize, one: &str, many: &str| match count {
            1 => format!("1 {one}"),
            count => format!("{count} {many}"),
        };
        format!(
            "{}: {}, {}, {} information, {}",
            counted(total, "problem", "problems"),
            counted(self.errors, "error", "errors"),
            counted(self.warnings, "warning", "warnings"),
            self.information,
            counted(self.hints, "hint", "hints"),
        )
    }
}

/// How the problems of the text read as typed differ from those of the saved file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Comparison {
    Equal,
    OnlyTyped,
    OnlySaved,
    OtherPlace,
    OtherText,
}

impl Comparison {
    fn label(self) -> &'static str {
        match self {
            Comparison::Equal => "equal",
            Comparison::OnlyTyped => "only typed",
            Comparison::OnlySaved => "only saved",
            Comparison::OtherPlace => "other place",
            Comparison::OtherText => "other text",
        }
    }
}

/// Start line and character, end line and character, severity, code, message.
type DiagnosticKey = (u32, u32, u32, u32, &'static str, String, String);

fn compare_diagnostics(typed: &[Diagnostic], saved: &[Diagnostic]) -> Comparison {
    let key = |diagnostic: &Diagnostic| -> DiagnosticKey {
        (
            diagnostic.range.start.line,
            diagnostic.range.start.character,
            diagnostic.range.end.line,
            diagnostic.range.end.character,
            severity_name(diagnostic.severity),
            code_of(diagnostic),
            diagnostic.message.clone(),
        )
    };
    let mut typed_keys: Vec<_> = typed.iter().map(key).collect();
    let mut saved_keys: Vec<_> = saved.iter().map(key).collect();
    typed_keys.sort();
    saved_keys.sort();
    if typed_keys == saved_keys {
        return Comparison::Equal;
    }
    let contains =
        |outer: &[_], inner: &[_]| inner.iter().all(|item| outer.contains(item));
    if contains(&typed_keys, &saved_keys) {
        return Comparison::OnlyTyped;
    }
    if contains(&saved_keys, &typed_keys) {
        return Comparison::OnlySaved;
    }
    let without_place = |keys: &[DiagnosticKey]| {
        let mut rest: Vec<(&'static str, String, String)> = keys
            .iter()
            .map(|(.., severity, code, message)| {
                (*severity, code.clone(), message.clone())
            })
            .collect();
        rest.sort();
        rest
    };
    match without_place(&typed_keys) == without_place(&saved_keys) {
        true => Comparison::OtherPlace,
        false => Comparison::OtherText,
    }
}

/// One model of `--all`.
#[derive(Clone, Copy)]
struct Measured {
    size: usize,
    total: Duration,
    times: StepTimes,
    parse: Duration,
}

#[derive(Default)]
struct Summary {
    comparisons: BTreeMap<Comparison, usize>,
    outcomes: BTreeMap<&'static str, usize>,
    by_code: BTreeMap<(String, &'static str), usize>,
    fixes: usize,
    measured: Vec<Measured>,
}

fn compare_every_model(
    opened: &mut Opened,
    details_path: Option<&Path>,
) -> miette::Result<Exit> {
    let mut details = match details_path {
        Some(path) => Some(std::fs::File::create(path).into_diagnostic()?),
        None => None,
    };
    let mut summary = Summary::default();
    for relative in opened.diagnoser.model_files() {
        let Some(text) = opened.diagnoser.saved_text(&relative).map(str::to_string)
        else {
            continue;
        };
        let started = Instant::now();
        let typed = opened.diagnoser.diagnose_text(&relative, &text);
        let total = started.elapsed();
        let saved = opened.diagnoser.saved_diagnostics(&relative);
        let comparison = compare_diagnostics(&typed.diagnostics, &saved);
        record_model(&mut summary, &typed, comparison, text.len(), total);
        if let Some(file) = details.as_mut() {
            write_details(file, &relative, &text, &typed, &saved, comparison, total)?;
        }
    }
    print_summary(&summary);
    let differing = summary.measured.len()
        - summary
            .comparisons
            .get(&Comparison::Equal)
            .copied()
            .unwrap_or(0);
    match differing {
        0 => Ok(Exit::Done),
        _ => Ok(Exit::NotDone),
    }
}

fn record_model(
    summary: &mut Summary,
    typed: &Typed,
    comparison: Comparison,
    size: usize,
    total: Duration,
) {
    *summary.comparisons.entry(comparison).or_default() += 1;
    *summary
        .outcomes
        .entry(describe_outcome(&typed.outcome))
        .or_default() += 1;
    for diagnostic in &typed.diagnostics {
        let key = (code_of(diagnostic), severity_name(diagnostic.severity));
        *summary.by_code.entry(key).or_default() += 1;
        summary.fixes += count_fixes(diagnostic);
    }
    summary.measured.push(Measured {
        size,
        total,
        times: typed.times,
        parse: typed.parse,
    });
}

/// Fixes the editor offers as quick fixes for the problem.
fn count_fixes(diagnostic: &Diagnostic) -> usize {
    diagnostic
        .data
        .as_ref()
        .and_then(|data| data["fixes"].as_array())
        .map_or(0, Vec::len)
}

fn describe_outcome(outcome: &TypedOutcome) -> &'static str {
    match outcome {
        TypedOutcome::Analysed => "read",
        TypedOutcome::NotAnalysed(Blocked::Jinja { .. } | Blocked::JinjaText(_)) => {
            "not read: Jinja error"
        }
        TypedOutcome::NotAnalysed(Blocked::TookTooLong) => {
            "not read: Jinja did not finish in time"
        }
        TypedOutcome::NotAnalysed(Blocked::Failed { .. }) => "not read: dbt S2 failed",
        TypedOutcome::NotInProject => "not read: no model of the project",
    }
}

fn write_details(
    file: &mut std::fs::File,
    relative: &Path,
    text: &str,
    typed: &Typed,
    saved: &[Diagnostic],
    comparison: Comparison,
    total: Duration,
) -> miette::Result<()> {
    let times = &typed.times;
    writeln!(
        file,
        "{}\t{}\t{}\ttotal {:.1} ms\tjinja {:.1}\tparse {:.1}\ttrace {:.1}\tlint {:.1}\tindex {:.1}",
        relative.display(),
        comparison.label(),
        describe_outcome(&typed.outcome),
        milliseconds(total),
        milliseconds(times.render),
        milliseconds(typed.parse),
        milliseconds(times.trace.saturating_sub(typed.parse)),
        milliseconds(times.lint),
        milliseconds(times.index),
    )
    .into_diagnostic()?;
    if comparison == Comparison::Equal {
        return Ok(());
    }
    for (side, diagnostics) in
        [("typed", &typed.diagnostics), ("saved", &saved.to_vec())]
    {
        for diagnostic in diagnostics {
            let line = describe_diagnostic(relative, text, diagnostic);
            writeln!(file, "\t{side}\t{line}").into_diagnostic()?;
        }
    }
    Ok(())
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn print_summary(summary: &Summary) {
    let models = summary.measured.len();
    let count = |comparison: Comparison| {
        summary.comparisons.get(&comparison).copied().unwrap_or(0)
    };
    sayln!("dbt-s2 diagnose --all: each model's saved text, read as if typed");
    sayln!("  models read                 {models:>7}");
    sayln!(
        "  problems equal to saved     {:>7}",
        count(Comparison::Equal)
    );
    sayln!(
        "  differ                      {:>7}",
        models - count(Comparison::Equal)
    );
    for comparison in [
        Comparison::OnlyTyped,
        Comparison::OnlySaved,
        Comparison::OtherPlace,
        Comparison::OtherText,
    ] {
        sayln!("    {:<25} {:>7}", comparison.label(), count(comparison));
    }
    sayln!();
    sayln!("  how the texts were read");
    for (outcome, count) in &summary.outcomes {
        sayln!("    {outcome:<40} {count:>7}");
    }
    sayln!();
    sayln!("  problems of the typed texts, by code and severity");
    if summary.by_code.is_empty() {
        sayln!("    none");
    }
    for ((code, severity), count) in &summary.by_code {
        sayln!("    {code:<20} {severity:<12} {count:>7}");
    }
    sayln!("  fixes offered               {:>7}", summary.fixes);
    sayln!();
    print_times("time per model", &summary.measured);
    let mut largest: Vec<&Measured> = summary.measured.iter().collect();
    largest.sort_by_key(|measured| std::cmp::Reverse(measured.size));
    largest.truncate(LARGEST_TEMPLATES);
    let largest: Vec<Measured> = largest.into_iter().copied().collect();
    sayln!();
    print_times(
        &format!("time per model, the {} largest templates", largest.len()),
        &largest,
    );
}

/// One step's time of a model.
type StepOf = fn(&Measured) -> Duration;

fn print_times(title: &str, measured: &[Measured]) {
    sayln!("  {title} (ms)");
    sayln!("    {:<28} {:>8}  {:>8}  {:>8}", "", "p50", "p95", "max");
    let steps: [(&str, StepOf); 6] = [
        ("total", |measured| measured.total),
        ("jinja", |measured| measured.times.render),
        ("parse", |measured| measured.parse),
        ("trace", |measured| {
            measured.times.trace.saturating_sub(measured.parse)
        }),
        ("lint", |measured| measured.times.lint),
        ("index", |measured| measured.times.index),
    ];
    for (name, step) in steps {
        let mut times: Vec<Duration> = measured.iter().map(step).collect();
        times.sort();
        sayln!(
            "    {name:<28} {:>8.1}  {:>8.1}  {:>8.1}",
            milliseconds(percentile(&times, 50)),
            milliseconds(percentile(&times, 95)),
            milliseconds(times.last().copied().unwrap_or_default()),
        );
    }
}

/// Nearest rank of sorted times.
fn percentile(sorted: &[Duration], percent: usize) -> Duration {
    if sorted.is_empty() {
        return Duration::ZERO;
    }
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted[rank - 1]
}

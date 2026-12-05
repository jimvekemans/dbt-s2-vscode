//! Measurements A (re-render of the saved text), B (re-render after an edit) and C
//! (transfer draft against that re-render), and their summary.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use s2_engine::EngineProject;
use s2_project::{CompiledRender, ProjectNode, RenderVariant};
use s2_sourcemap::{SourceMap, TemplateLocation, TextSpan};
use s2_sql::locate_tokens;
use s2_sql::sqlparser::tokenizer::Token;

use crate::literal::{
    Enclosure, LiteralRegion, gather_literal_regions, gather_literal_words,
};
use crate::read_resident_kib;

const PROBES_PER_MODEL: usize = 3;
const LARGEST_TEMPLATES: usize = 10;
const BROKEN_REF: &str = "{{ ref('";
const BROKEN_MACRO: &str = "{{ s2_no_such_macro() }}";

pub struct Model<'a> {
    pub node: &'a ProjectNode,
    pub template: String,
    pub render: &'a CompiledRender,
}

/// The `--details` file: the only place names may go.
pub struct Details {
    file: Option<BufWriter<File>>,
}

impl Details {
    pub fn open(path: Option<&Path>) -> Details {
        let file = path.map(|path| {
            BufWriter::new(File::create(path).unwrap_or_else(|_| {
                eprintln!("cannot create the --details file");
                std::process::exit(1);
            }))
        });
        Details { file }
    }

    pub fn write(&mut self, line: &str) {
        if let Some(file) = &mut self.file {
            let _ = writeln!(file, "{}", line.replace('\n', "\\n"));
        }
    }

    pub fn finish(&mut self) {
        if let Some(file) = &mut self.file {
            let _ = file.flush();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Comparison {
    IdenticalBytes,
    IdenticalTokens,
    Different,
    Untokenizable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ProbeCount {
    Zero,
    One,
    More,
    RenderError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Transfer {
    Same,
    Different,
    NotComparable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unmapped {
    BlockRenderedZeroTimes,
    /// The block rendered once, but the source map has no Exact pair for it.
    BlockRenderedNotAnchored,
    RenderedMoreThanOnce,
    InsideTagRendering,
    Other,
}

#[derive(Default)]
struct Broken {
    errors: usize,
    accepted: usize,
    classes: BTreeMap<&'static str, usize>,
    times: Vec<Duration>,
}

#[derive(Default)]
pub struct Summary {
    models: usize,
    saved: BTreeMap<Comparison, usize>,
    saved_errors: usize,
    saved_error_classes: BTreeMap<&'static str, usize>,
    saved_times: Vec<Duration>,
    largest_times: Vec<Duration>,
    rss_before: u64,
    rss_after: u64,
    probes: BTreeMap<ProbeCount, usize>,
    probe_error_classes: BTreeMap<&'static str, usize>,
    probe_times: Vec<Duration>,
    models_without_probe_position: usize,
    broken_ref: Broken,
    broken_macro: Broken,
    transfer: BTreeMap<Transfer, usize>,
    models_fully_mapped: usize,
    models_partly_mapped: usize,
    models_without_literal_text: usize,
    literal_words: usize,
    literal_words_exact: usize,
    /// In a loop body: maps to every rendering, the first first.
    literal_words_each_rendering: usize,
    unmapped: BTreeMap<Unmapped, usize>,
}

pub fn measure_models(
    engine: &EngineProject,
    models: &[Model],
    seed: u64,
    details: &mut Details,
) -> Summary {
    let mut summary = Summary {
        models: models.len(),
        rss_before: read_resident_kib(),
        ..Summary::default()
    };
    let mut by_size: Vec<&str> = models
        .iter()
        .map(|model| model.node.id.0.as_str())
        .collect();
    by_size.sort_by_key(|id| {
        let model = models.iter().find(|model| model.node.id.0 == *id).unwrap();
        std::cmp::Reverse(model.template.len())
    });
    by_size.truncate(LARGEST_TEMPLATES);

    for model in models {
        let started = Instant::now();
        let result = engine.render_buffer(
            &model.node.id,
            RenderVariant::Normal,
            &model.template,
        );
        let elapsed = started.elapsed();
        summary.saved_times.push(elapsed);
        if by_size.contains(&model.node.id.0.as_str()) {
            summary.largest_times.push(elapsed);
        }
        match result {
            Ok(unsaved) => {
                let comparison = compare_sql(&unsaved.sql, &model.render.sql);
                *summary.saved.entry(comparison).or_default() += 1;
                details.write(&format!(
                    "A\t{}\t{comparison:?}\t{:.1} ms",
                    model.node.id.0,
                    elapsed.as_secs_f64() * 1000.0
                ));
                if unsaved.sql != model.render.sql {
                    details.write(&describe_first_difference(
                        &unsaved.sql,
                        &model.render.sql,
                    ));
                }
            }
            Err(error) => {
                summary.saved_errors += 1;
                let message = error.to_string();
                *summary
                    .saved_error_classes
                    .entry(classify_error(&message))
                    .or_default() += 1;
                details.write(&format!("A\t{}\terror\t{message}", model.node.id.0));
            }
        }
    }

    for (index, model) in models.iter().enumerate() {
        measure_probes(engine, model, seed ^ index as u64, &mut summary, details);
        for (suffix, broken) in [(BROKEN_REF, 0), (BROKEN_MACRO, 1)] {
            let text = format!("{}{suffix}", model.template);
            let started = Instant::now();
            let result =
                engine.render_buffer(&model.node.id, RenderVariant::Normal, &text);
            let tally = match broken {
                0 => &mut summary.broken_ref,
                _ => &mut summary.broken_macro,
            };
            tally.times.push(started.elapsed());
            match result {
                Ok(_) => {
                    tally.accepted += 1;
                    details.write(&format!(
                        "B-broken\t{}\t{suffix}\taccepted",
                        model.node.id.0
                    ));
                }
                Err(error) => {
                    tally.errors += 1;
                    let message = error.to_string();
                    *tally.classes.entry(classify_error(&message)).or_default() += 1;
                    details.write(&format!(
                        "B-broken\t{}\t{suffix}\terror\t{message}",
                        model.node.id.0
                    ));
                }
            }
        }
        measure_literal_share(engine, model, &mut summary, details);
    }
    summary.rss_after = read_resident_kib();
    summary
}

fn measure_probes(
    engine: &EngineProject,
    model: &Model,
    seed: u64,
    summary: &mut Summary,
    details: &mut Details,
) {
    let Some(source_map) = &model.render.source_map else {
        summary.models_without_probe_position += 1;
        return;
    };
    let candidates = gather_probe_positions(model, source_map);
    if candidates.is_empty() {
        summary.models_without_probe_position += 1;
        return;
    }
    let mut random = SplitMix(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1));
    let mut picked: Vec<(usize, usize)> = Vec::new();
    while picked.len() < PROBES_PER_MODEL.min(candidates.len()) {
        let candidate = candidates[(random.next() % candidates.len() as u64) as usize];
        if !picked.contains(&candidate) {
            picked.push(candidate);
        }
    }
    for (k, (template_at, compiled_at)) in picked.into_iter().enumerate() {
        let probe = format!("s2_probe_{k}");
        let inserted = format!(" {probe} ");
        let mut text = model.template.clone();
        text.insert_str(template_at, &inserted);
        let mut draft = model.render.sql.clone();
        draft.insert_str(compiled_at, &inserted);

        let started = Instant::now();
        let result = engine.render_buffer(&model.node.id, RenderVariant::Normal, &text);
        summary.probe_times.push(started.elapsed());
        let (count, transfer) = match &result {
            Ok(unsaved) => {
                let count = match unsaved.sql.matches(probe.as_str()).count() {
                    0 => ProbeCount::Zero,
                    1 => ProbeCount::One,
                    _ => ProbeCount::More,
                };
                let transfer = match compare_sql(&draft, &unsaved.sql) {
                    Comparison::IdenticalBytes | Comparison::IdenticalTokens => {
                        Transfer::Same
                    }
                    Comparison::Different | Comparison::Untokenizable => {
                        Transfer::Different
                    }
                };
                (count, transfer)
            }
            Err(error) => {
                *summary
                    .probe_error_classes
                    .entry(classify_error(&error.to_string()))
                    .or_default() += 1;
                (ProbeCount::RenderError, Transfer::NotComparable)
            }
        };
        *summary.probes.entry(count).or_default() += 1;
        *summary.transfer.entry(transfer).or_default() += 1;
        details.write(&format!(
            "B\t{}\tprobe {k} at template {template_at}, compiled {compiled_at}\t{count:?}\t{transfer:?}",
            model.node.id.0
        ));
    }
}

/// Starts of compiled tokens whose text the source map places `Exact` in literal
/// template text: (template offset, compiled offset).
fn gather_probe_positions(
    model: &Model,
    source_map: &SourceMap,
) -> Vec<(usize, usize)> {
    let regions = gather_literal_regions(&model.template);
    let Some(tokens) = locate_tokens(&model.render.sql) else {
        return Vec::new();
    };
    let mut positions: Vec<(usize, usize)> = tokens
        .iter()
        .filter(|token| !matches!(token.token, Token::Whitespace(_)))
        .filter_map(|token| match source_map.locate_in_template(token.span) {
            TemplateLocation::Exact(template)
                if is_inside_literal(&regions, template) =>
            {
                Some((template.start, token.span.start))
            }
            _ => None,
        })
        .collect();
    positions.sort();
    positions.dedup_by_key(|(template, _)| *template);
    positions
}

fn is_inside_literal(regions: &[LiteralRegion], span: TextSpan) -> bool {
    regions
        .iter()
        .any(|region| region.span.start <= span.start && span.end <= region.span.end)
}

fn measure_literal_share(
    engine: &EngineProject,
    model: &Model,
    summary: &mut Summary,
    details: &mut Details,
) {
    let regions = gather_literal_regions(&model.template);
    let words = gather_literal_words(&model.template, &regions);
    if words.is_empty() {
        summary.models_without_literal_text += 1;
        return;
    }
    let mut exact = 0;
    let mut times_rendered: BTreeMap<usize, Option<usize>> = BTreeMap::new();
    for word in &words {
        let text = &model.template[word.span.start..word.span.end];
        // Exact copies only: where no copy exists the map falls back to whole calls.
        let copies = match &model.render.source_map {
            Some(source_map) => source_map
                .locate_in_compiled(word.span)
                .into_iter()
                .filter(|span| model.render.sql.get(span.start..span.end) == Some(text))
                .count(),
            None => 0,
        };
        let reason = match (copies, word.enclosure) {
            (1, _) => {
                exact += 1;
                continue;
            }
            (2.., Enclosure::Conditional) => {
                summary.literal_words_each_rendering += 1;
                continue;
            }
            (_, Enclosure::TagBody) => Unmapped::InsideTagRendering,
            (0, Enclosure::Conditional) => {
                let region = regions
                    .iter()
                    .position(|region| region.span.contains(word.span))
                    .unwrap_or(0);
                let rendered = *times_rendered
                    .entry(region)
                    .or_insert_with(|| count_renders(engine, model, word.span.start));
                match rendered {
                    Some(0) => Unmapped::BlockRenderedZeroTimes,
                    Some(1) => Unmapped::BlockRenderedNotAnchored,
                    Some(_) => Unmapped::RenderedMoreThanOnce,
                    None => Unmapped::Other,
                }
            }
            (0, Enclosure::TopLevel) => Unmapped::Other,
            _ => Unmapped::RenderedMoreThanOnce,
        };
        *summary.unmapped.entry(reason).or_default() += 1;
        details.write(&format!(
            "C-unmapped\t{}\t{text:?} at {}\t{copies} copies\t{reason:?}",
            model.node.id.0, word.span.start
        ));
    }
    summary.literal_words += words.len();
    summary.literal_words_exact += exact;
    match exact == words.len() {
        true => summary.models_fully_mapped += 1,
        false => summary.models_partly_mapped += 1,
    }
    details.write(&format!(
        "C-literal\t{}\t{exact}/{}",
        model.node.id.0,
        words.len()
    ));
}

/// How often the literal text at `at` renders: a marker put there, counted in the
/// re-render. `None` when that render fails.
fn count_renders(engine: &EngineProject, model: &Model, at: usize) -> Option<usize> {
    let marker = "s2_region_marker";
    let mut text = model.template.clone();
    text.insert_str(at, &format!("{marker} "));
    let unsaved = engine
        .render_buffer(&model.node.id, RenderVariant::Normal, &text)
        .ok()?;
    Some(unsaved.sql.matches(marker).count())
}

/// Tokens compared by kind and text, whitespace and comments left out.
fn compare_sql(left: &str, right: &str) -> Comparison {
    if left == right {
        return Comparison::IdenticalBytes;
    }
    match (significant_tokens(left), significant_tokens(right)) {
        (Some(left), Some(right)) if left == right => Comparison::IdenticalTokens,
        (Some(_), Some(_)) => Comparison::Different,
        _ => Comparison::Untokenizable,
    }
}

fn significant_tokens(sql: &str) -> Option<Vec<Token>> {
    let tokens = locate_tokens(sql)?;
    Some(
        tokens
            .into_iter()
            .map(|located| located.token)
            .filter(|token| !matches!(token, Token::Whitespace(_)))
            .collect(),
    )
}

/// Both texts around the first byte that differs; for the details file only.
fn describe_first_difference(unsaved: &str, stored: &str) -> String {
    let at = unsaved
        .bytes()
        .zip(stored.bytes())
        .position(|(left, right)| left != right)
        .unwrap_or(unsaved.len().min(stored.len()));
    let around = |text: &str| {
        let from = (at.saturating_sub(80)..=at)
            .find(|&index| text.is_char_boundary(index))
            .unwrap_or(0);
        let to = (at.saturating_add(80).min(text.len())..=text.len())
            .find(|&index| text.is_char_boundary(index))
            .unwrap_or(text.len());
        text[from..to].to_string()
    };
    format!(
        "A-diff\tat byte {at} of {} unsaved, {} stored\t{}\t{}",
        unsaved.len(),
        stored.len(),
        around(unsaved),
        around(stored)
    )
}

/// A short generic class; never a name from the message.
fn classify_error(message: &str) -> &'static str {
    let message = message.to_lowercase();
    match message {
        m if m.contains("render pass to render in") => "no render context",
        m if m.contains("not a model") || m.contains("no model of the project") => {
            "not a model"
        }
        m if m.contains("did not finish in time") => "took too long",
        m if m.contains("stopped unexpectedly") => "engine crashed",
        m if m.contains("unknown function") || m.contains("undefined") => {
            "undefined macro or name"
        }
        m if m.contains("syntax error") || m.contains("unexpected") => "jinja syntax",
        m if m.contains("not found") || m.contains("depends on") => {
            "unresolved ref or source"
        }
        _ => "other",
    }
}

struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

fn describe_times(times: &[Duration]) -> String {
    if times.is_empty() {
        return "        -".to_string();
    }
    let mut sorted = times.to_vec();
    sorted.sort();
    let at =
        |share: usize| sorted[(sorted.len() - 1) * share / 100].as_secs_f64() * 1000.0;
    format!(
        "p50 {:>8.1} ms   p95 {:>8.1} ms   max {:>8.1} ms   (n={})",
        at(50),
        at(95),
        at(100),
        sorted.len()
    )
}

fn print_classes(classes: &BTreeMap<&'static str, usize>) {
    for (class, count) in classes {
        println!("      {count:>6}  {class}");
    }
}

pub fn print_summary(summary: &Summary) {
    let saved = |comparison| summary.saved.get(&comparison).copied().unwrap_or(0);
    println!();
    println!("A. re-render of the saved text ({} models)", summary.models);
    println!(
        "  identical bytes         {:>6}",
        saved(Comparison::IdenticalBytes)
    );
    println!(
        "  identical tokens only   {:>6}",
        saved(Comparison::IdenticalTokens)
    );
    println!(
        "  different               {:>6}",
        saved(Comparison::Different)
    );
    println!(
        "  different (untokenizable){:>5}",
        saved(Comparison::Untokenizable)
    );
    println!("  error                   {:>6}", summary.saved_errors);
    print_classes(&summary.saved_error_classes);
    println!(
        "  time, all models        {}",
        describe_times(&summary.saved_times)
    );
    println!(
        "  time, 10 largest        {}",
        describe_times(&summary.largest_times)
    );
    println!(
        "  memory                  VmRSS {} KiB before the first call, {} KiB after the last",
        summary.rss_before, summary.rss_after
    );

    let probes = |count| summary.probes.get(&count).copied().unwrap_or(0);
    let total: usize = summary.probes.values().sum();
    println!();
    println!(
        "B. re-render after an edit ({total} probe edits, up to {PROBES_PER_MODEL} per model)"
    );
    println!("  probe word 0 times      {:>6}", probes(ProbeCount::Zero));
    println!("  probe word once         {:>6}", probes(ProbeCount::One));
    println!("  probe word more often   {:>6}", probes(ProbeCount::More));
    println!(
        "  render error            {:>6}",
        probes(ProbeCount::RenderError)
    );
    print_classes(&summary.probe_error_classes);
    println!(
        "  models without a literal Exact position {:>6}",
        summary.models_without_probe_position
    );
    println!(
        "  time, probe edits       {}",
        describe_times(&summary.probe_times)
    );
    for (name, broken) in [
        ("`{{ ref('` appended", &summary.broken_ref),
        ("unknown macro appended", &summary.broken_macro),
    ] {
        println!(
            "  {name:<24}error {:>6}, accepted {:>6}",
            broken.errors, broken.accepted
        );
        print_classes(&broken.classes);
        println!(
            "    time                  {}",
            describe_times(&broken.times)
        );
    }

    let transfer = |kind| summary.transfer.get(&kind).copied().unwrap_or(0);
    let unmapped = |reason| summary.unmapped.get(&reason).copied().unwrap_or(0);
    let share = match summary.literal_words {
        0 => 0.0,
        words => summary.literal_words_exact as f64 * 100.0 / words as f64,
    };
    println!();
    println!("C. transfer draft against the re-render of B");
    println!("  same tokens             {:>6}", transfer(Transfer::Same));
    println!(
        "  different               {:>6}",
        transfer(Transfer::Different)
    );
    println!(
        "  not comparable          {:>6}",
        transfer(Transfer::NotComparable)
    );
    println!(
        "  literal words (whitespace-separated runs outside tags) mapping Exact once:"
    );
    println!(
        "  models at 100%          {:>6}",
        summary.models_fully_mapped
    );
    println!(
        "  models below            {:>6}",
        summary.models_partly_mapped
    );
    println!(
        "  models without literals {:>6}",
        summary.models_without_literal_text
    );
    println!(
        "  overall                 {:>6} of {} ({share:.1}%)",
        summary.literal_words_exact, summary.literal_words
    );
    println!(
        "  in a loop body, mapping Exact to each rendering {:>6}",
        summary.literal_words_each_rendering
    );
    println!("  not mapping, by reason:");
    println!(
        "      {:>6}  inside a block that rendered zero times",
        unmapped(Unmapped::BlockRenderedZeroTimes)
    );
    println!(
        "      {:>6}  inside a block that rendered once, not anchored",
        unmapped(Unmapped::BlockRenderedNotAnchored)
    );
    println!(
        "      {:>6}  rendered more than once",
        unmapped(Unmapped::RenderedMoreThanOnce)
    );
    println!(
        "      {:>6}  inside a tag's rendering",
        unmapped(Unmapped::InsideTagRendering)
    );
    println!("      {:>6}  other (top level)", unmapped(Unmapped::Other));
}

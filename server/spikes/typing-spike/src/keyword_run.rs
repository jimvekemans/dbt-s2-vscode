//! `keywords`: the cost of asking the parser which keywords fit at a cursor, four ways.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

use s2_graph::IndexedProject;
use s2_project::RenderVariant;
use s2_sql::sqlparser::dialect::SingleStoreDialect;
use s2_sql::sqlparser::tokenizer::{Token, Tokenizer};
use s2_sql::{Statement, locate_tokens};

use crate::keywords::{
    PrefixReduction, gather_accepted_after, gather_accepted_keywords,
    gather_all_keywords, gather_curated_keywords, tokenize_statement_prefix,
};
use crate::load::gather_models;
use crate::skeleton::{CursorContext, prepare_skeleton};
use crate::stats::{
    DetailsFile, SeededRandom, describe_times, find_percentile, prepare_context,
};

/// What way 4 is compared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Reference {
    /// Whole prefix, all keywords, restricted to the curated list (slow on big models).
    Way1,
    /// Enclosing query, curated list.
    Way3,
}

pub struct KeywordOptions<'a> {
    pub positions: usize,
    pub seed: u64,
    pub details: Option<&'a Path>,
    pub reference: Reference,
}

struct Way {
    label: &'static str,
    times: Vec<Duration>,
    accepted: Vec<usize>,
}

impl Way {
    fn new(label: &'static str) -> Way {
        Way {
            label,
            times: Vec::new(),
            accepted: Vec::new(),
        }
    }

    fn record<'k>(&mut self, started: Instant, accepted: Vec<&'k str>) -> Vec<&'k str> {
        self.times.push(started.elapsed());
        self.accepted.push(accepted.len());
        accepted
    }
}

/// The id and SQL of the model with the most tokens.
pub fn find_model_sql(indexed: &IndexedProject) -> Result<(String, String), String> {
    gather_models(indexed)
        .into_iter()
        .filter_map(|node| Some((node, node.find_render(RenderVariant::Normal)?)))
        // By tokens: the largest by bytes can be one long literal.
        .max_by_key(|(_, render)| {
            Tokenizer::new(&SingleStoreDialect {}, &render.sql)
                .tokenize()
                .map(|tokens| tokens.len())
                .unwrap_or_default()
        })
        .map(|(node, render)| (node.id.0.clone(), render.sql.clone()))
        .ok_or_else(|| "no model has compiled SQL".to_string())
}

/// `name` goes to the details file only.
pub fn run_keywords(
    sql: &str,
    name: &str,
    options: &KeywordOptions,
) -> Result<(), String> {
    let mut details =
        DetailsFile::open(options.details).map_err(|error| error.to_string())?;
    details.write_line(&format!("model={name}"));

    let started = Instant::now();
    let tokenized =
        Tokenizer::new(&SingleStoreDialect {}, sql).tokenize_with_location();
    let tokenize_time = started.elapsed();
    let started = Instant::now();
    let parsed = s2_sql::parse_statements(sql);
    let parse_time = started.elapsed();
    let token_count = tokenized.map(|tokens| tokens.len()).unwrap_or_default();

    let statement = parsed
        .statements
        .iter()
        .rev()
        .find(|statement| matches!(statement.statement, Statement::Query(_)))
        .ok_or("the model has no query statement that parses")?;
    let mut boundaries: Vec<usize> = locate_tokens(sql)
        .unwrap_or_default()
        .into_iter()
        .filter(|located| !matches!(located.token, Token::Whitespace(_) | Token::EOF))
        .map(|located| located.span.start)
        .filter(|&start| start > statement.span.start && start <= statement.span.end)
        .collect();
    let mut random = SeededRandom::new(options.seed);
    random.shuffle(&mut boundaries);
    boundaries.truncate(options.positions);
    boundaries.sort();

    let all_keywords = gather_all_keywords();
    let all: Vec<&str> = all_keywords.iter().map(String::as_str).collect();
    let curated = gather_curated_keywords();
    println!(
        "keywords: model {} bytes, {} tokens; tokenise once {:.2} ms, parse once {:.2} ms",
        sql.len(),
        token_count,
        tokenize_time.as_secs_f64() * 1000.0,
        parse_time.as_secs_f64() * 1000.0
    );
    println!(
        "  {} positions (seed {}), candidates: all {} keywords, curated {}; reference for way 4: {}",
        boundaries.len(),
        options.seed,
        all.len(),
        curated.len(),
        match options.reference {
            Reference::Way1 => "way 1 restricted to the curated list",
            Reference::Way3 => "way 3",
        }
    );

    let mut way1 = Way::new("1 whole prefix, all keywords");
    let mut way2 = Way::new("2 enclosing query, all keywords");
    let mut way3 = Way::new("3 enclosing query, curated");
    let mut way4 = Way::new("4 skeleton, curated");
    let mut tokenizing = Vec::new();
    let mut probing = Vec::new();
    let mut skeleton_sizes = Vec::new();
    let (mut way2_same, mut way3_same, mut way4_same) = (0, 0, 0);
    let mut contexts: BTreeMap<CursorContext, (usize, usize)> = BTreeMap::new();
    for &boundary in &boundaries {
        let prefix = &sql[..boundary];
        let reference: BTreeSet<&str> = match options.reference {
            Reference::Way1 => {
                let started = Instant::now();
                let whole = way1.record(
                    started,
                    gather_accepted_keywords(prefix, PrefixReduction::Whole, &all),
                );
                let started = Instant::now();
                let reduced = way2.record(
                    started,
                    gather_accepted_keywords(
                        prefix,
                        PrefixReduction::EnclosingQuery,
                        &all,
                    ),
                );
                way2_same += usize::from(whole == reduced);
                if whole != reduced {
                    details.write_line(&format!(
                        "way 2 differs at {boundary}: whole={whole:?} reduced={reduced:?}\n    {}",
                        prepare_context(sql, boundary, boundary, 160)
                    ));
                }
                let curated_of_whole: BTreeSet<&str> = whole
                    .into_iter()
                    .filter(|keyword| curated.contains(keyword))
                    .collect();
                let started = Instant::now();
                let third = way3.record(
                    started,
                    gather_accepted_keywords(
                        prefix,
                        PrefixReduction::EnclosingQuery,
                        &curated,
                    ),
                );
                way3_same +=
                    usize::from(curated_of_whole == third.into_iter().collect());
                curated_of_whole
            }
            Reference::Way3 => {
                let started = Instant::now();
                let third = way3.record(
                    started,
                    gather_accepted_keywords(
                        prefix,
                        PrefixReduction::EnclosingQuery,
                        &curated,
                    ),
                );
                third.into_iter().collect()
            }
        };

        let started = Instant::now();
        let tokens = tokenize_statement_prefix(prefix).unwrap_or_default();
        let tokenized_at = Instant::now();
        let skeleton = prepare_skeleton(&tokens);
        let accepted = gather_accepted_after(&skeleton.tokens, &curated);
        tokenizing.push(tokenized_at - started);
        probing.push(tokenized_at.elapsed());
        skeleton_sizes.push(skeleton.tokens.len());
        let accepted: BTreeSet<&str> =
            way4.record(started, accepted).into_iter().collect();
        let counts = contexts.entry(skeleton.context).or_default();
        counts.0 += 1;
        if accepted == reference {
            way4_same += 1;
            continue;
        }
        counts.1 += 1;
        let shown: Vec<String> = skeleton
            .tokens
            .iter()
            .map(|token| token.token.to_string())
            .collect();
        details.write_line(&format!(
            "way 4 differs at {boundary} ({:?}): only reference={:?} only way4={:?}\n    {}\n    skeleton: {}",
            skeleton.context,
            reference.difference(&accepted).collect::<Vec<_>>(),
            accepted.difference(&reference).collect::<Vec<_>>(),
            prepare_context(sql, boundary, boundary, 160),
            shown.join(" ")
        ));
    }

    println!(
        "  {:<34} {:>32} {:>12} {:>12}",
        "way", "time per position", "accepted p50", "accepted max"
    );
    for way in [&way1, &way2, &way3, &way4] {
        if way.times.is_empty() {
            continue;
        }
        println!(
            "  {:<34} {:>32} {:>12} {:>12}",
            way.label,
            describe_times(&way.times),
            find_percentile(&way.accepted, 50),
            way.accepted.iter().max().copied().unwrap_or_default()
        );
    }
    let count = boundaries.len();
    if options.reference == Reference::Way1 {
        println!(
            "  way 2 accepts the same set as way 1 at {way2_same} of {count} positions"
        );
        println!(
            "  way 3 equals way 1 restricted to the curated list at {way3_same} of {count} positions"
        );
    }
    println!(
        "  way 4, of which tokenising the prefix: {}",
        describe_times(&tokenizing)
    );
    println!(
        "  way 4, of which skeleton and probes:   {}",
        describe_times(&probing)
    );
    println!(
        "  way 4 skeleton size in tokens: p50 {}, p95 {}, max {}",
        find_percentile(&skeleton_sizes, 50),
        find_percentile(&skeleton_sizes, 95),
        skeleton_sizes.iter().max().copied().unwrap_or_default()
    );
    println!(
        "  way 4 accepts the same set as the reference at {way4_same} of {count} positions"
    );
    println!("  way 4 by cursor context: positions / differing");
    for (context, (positions, differing)) in &contexts {
        println!(
            "    {:<16} {positions:>6} / {differing}",
            format!("{context:?}")
        );
    }
    Ok(())
}

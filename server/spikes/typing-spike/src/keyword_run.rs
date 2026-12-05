//! `keywords`: the cost of asking the parser which keywords fit at a cursor, three ways.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use s2_graph::IndexedProject;
use s2_project::RenderVariant;
use s2_sql::sqlparser::dialect::SingleStoreDialect;
use s2_sql::sqlparser::tokenizer::{Token, Tokenizer};
use s2_sql::{Statement, locate_tokens};

use crate::keywords::{
    PrefixReduction, gather_accepted_keywords, gather_all_keywords,
    gather_curated_keywords,
};
use crate::load::gather_models;
use crate::stats::{
    DetailsFile, SeededRandom, describe_times, find_percentile, prepare_context,
};

pub struct KeywordOptions<'a> {
    pub positions: usize,
    pub seed: u64,
    pub details: Option<&'a Path>,
}

struct Way {
    label: &'static str,
    reduction: PrefixReduction,
    times: Vec<Duration>,
    accepted: Vec<usize>,
}

pub fn run_keywords(
    indexed: &IndexedProject,
    options: &KeywordOptions,
) -> Result<(), String> {
    let mut details =
        DetailsFile::open(options.details).map_err(|error| error.to_string())?;
    let largest = gather_models(indexed)
        .into_iter()
        .filter_map(|node| Some((node, node.find_render(RenderVariant::Normal)?)))
        // By tokens: the largest by bytes can be one long literal.
        .max_by_key(|(_, render)| {
            Tokenizer::new(&SingleStoreDialect {}, &render.sql)
                .tokenize()
                .map(|tokens| tokens.len())
                .unwrap_or_default()
        })
        .ok_or("no model has compiled SQL")?;
    let (node, render) = largest;
    let sql = render.sql.as_str();
    details.write_line(&format!("model={}", node.id.0));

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
        .ok_or("the largest model has no query statement that parses")?;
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
        "keywords: largest model {} bytes, {} tokens; tokenise once {:.2} ms, parse once {:.2} ms",
        sql.len(),
        token_count,
        tokenize_time.as_secs_f64() * 1000.0,
        parse_time.as_secs_f64() * 1000.0
    );
    println!(
        "  {} positions (seed {}), candidates: all {} keywords, curated {}",
        boundaries.len(),
        options.seed,
        all.len(),
        curated.len()
    );

    let mut ways = [
        Way::new("1 whole prefix, all keywords", PrefixReduction::Whole),
        Way::new(
            "2 enclosing query, all keywords",
            PrefixReduction::EnclosingQuery,
        ),
        Way::new(
            "3 enclosing query, curated",
            PrefixReduction::EnclosingQuery,
        ),
    ];
    let mut same_answer = 0;
    let mut curated_covers = 0;
    for &boundary in &boundaries {
        let prefix = &sql[..boundary];
        let mut answers = Vec::new();
        for (index, way) in ways.iter_mut().enumerate() {
            let candidates = match index {
                2 => curated.as_slice(),
                _ => all.as_slice(),
            };
            let started = Instant::now();
            let accepted = gather_accepted_keywords(prefix, way.reduction, candidates);
            way.times.push(started.elapsed());
            way.accepted.push(accepted.len());
            answers.push(accepted);
        }
        if answers[0] == answers[1] {
            same_answer += 1;
        } else {
            details.write_line(&format!(
                "differs at {boundary}: whole={:?} reduced={:?}\n    {}",
                answers[0],
                answers[1],
                prepare_context(sql, boundary, boundary, 160)
            ));
        }
        let curated_of_whole: BTreeSet<&str> = answers[0]
            .iter()
            .copied()
            .filter(|keyword| curated.contains(keyword))
            .collect();
        if curated_of_whole == answers[2].iter().copied().collect() {
            curated_covers += 1;
        }
    }
    println!(
        "  {:<34} {:>32} {:>12} {:>12}",
        "way", "time per position", "accepted p50", "accepted max"
    );
    for way in &ways {
        println!(
            "  {:<34} {:>32} {:>12} {:>12}",
            way.label,
            describe_times(&way.times),
            find_percentile(&way.accepted, 50),
            way.accepted.iter().max().copied().unwrap_or_default()
        );
    }
    println!(
        "  way 2 accepts the same set as way 1 at {same_answer} of {} positions",
        boundaries.len()
    );
    println!(
        "  way 3 equals way 1 restricted to the curated list at {curated_covers} of {} positions",
        boundaries.len()
    );
    Ok(())
}

impl Way {
    fn new(label: &'static str, reduction: PrefixReduction) -> Way {
        Way {
            label,
            reduction,
            times: Vec::new(),
            accepted: Vec::new(),
        }
    }
}

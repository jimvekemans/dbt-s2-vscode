//! `keyword-gate`: over every model, the keywords `s2-sql` offers from the skeleton
//! against those the whole prefix accepts, at sampled places where a next word starts.
//! Stdout carries counts and timings; the model and place of a difference go to
//! `--details`.

use std::path::Path;
use std::time::{Duration, Instant};

use s2_project::RenderVariant;
use s2_sql::sqlparser::dialect::SingleStoreDialect;
use s2_sql::sqlparser::tokenizer::{Token, Tokenizer, Whitespace};
use s2_sql::{
    LineColumn, SqlText, gather_following_keywords, gather_following_keywords_unreduced,
};

use crate::load::{gather_models, load_artifacts, run_with_large_stack};
use crate::stats::{DetailsFile, SeededRandom, describe_times, prepare_context};

pub struct GateOptions<'a> {
    pub artifacts: &'a Path,
    pub project: Option<&'a Path>,
    pub places_per_model: usize,
    pub seed: u64,
    pub details: Option<&'a Path>,
}

#[derive(Debug, Default)]
struct GateCount {
    models: usize,
    places: usize,
    same: usize,
    differ: usize,
    skeleton_times: Vec<Duration>,
    whole_times: Vec<Duration>,
}

pub fn run_keyword_gate(options: &GateOptions) -> Result<(), String> {
    let started = Instant::now();
    let indexed = load_artifacts(options.artifacts, options.project)?;
    let mut details =
        DetailsFile::open(options.details).map_err(|error| error.to_string())?;
    let mut random = SeededRandom::new(options.seed);
    let mut count = GateCount::default();
    for node in gather_models(&indexed) {
        let Some(render) = node.find_render(RenderVariant::Normal) else {
            continue;
        };
        let sql = render.sql.as_str();
        let mut places = gather_word_starts(sql);
        random.shuffle(&mut places);
        places.truncate(options.places_per_model);
        places.sort_unstable();
        count.models += 1;
        for at in places {
            let prefix = &sql[..at];
            let (skeleton, skeleton_time) =
                time(|| run_with_large_stack(|| gather_following_keywords(prefix)));
            let (whole, whole_time) = time(|| {
                run_with_large_stack(|| gather_following_keywords_unreduced(prefix))
            });
            count.skeleton_times.push(skeleton_time);
            count.whole_times.push(whole_time);
            count.places += 1;
            let only_skeleton = subtract(&skeleton, &whole);
            let only_whole = subtract(&whole, &skeleton);
            match only_skeleton.is_empty() && only_whole.is_empty() {
                true => count.same += 1,
                false => {
                    count.differ += 1;
                    details.write_line(&format!(
                        "{} at byte {at}: only skeleton {only_skeleton:?} only whole {only_whole:?}\n    {}",
                        node.id.0,
                        prepare_context(sql, at, at, 80)
                    ));
                }
            }
        }
    }
    println!(
        "keyword-gate: {} models, {} places ({} per model at most, seed {})",
        count.models, count.places, options.places_per_model, options.seed
    );
    println!(
        "  same keywords as the whole prefix: {} of {}; different: {}",
        count.same, count.places, count.differ
    );
    println!("  skeleton      {}", describe_times(&count.skeleton_times));
    println!("  whole prefix  {}", describe_times(&count.whole_times));
    println!("  total {} s", started.elapsed().as_secs());
    Ok(())
}

/// Byte offsets right after a token that a space or line break follows: where the next
/// word of a statement starts.
fn gather_word_starts(sql: &str) -> Vec<usize> {
    let Ok(tokens) =
        Tokenizer::new(&SingleStoreDialect {}, sql).tokenize_with_location()
    else {
        return Vec::new();
    };
    let text = SqlText::new(sql);
    tokens
        .windows(2)
        .filter(|pair| !matches!(pair[0].token, Token::Whitespace(_)))
        .filter(|pair| {
            matches!(
                pair[1].token,
                Token::Whitespace(
                    Whitespace::Space | Whitespace::Newline | Whitespace::Tab
                )
            )
        })
        .filter_map(|pair| {
            let end = pair[0].span.end;
            text.byte_offset(LineColumn {
                line: end.line,
                column: end.column,
            })
        })
        .collect()
}

fn time<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let started = Instant::now();
    let answer = work();
    (answer, started.elapsed())
}

fn subtract<'a>(left: &[&'a str], right: &[&'a str]) -> Vec<&'a str> {
    left.iter()
        .filter(|word| !right.contains(word))
        .copied()
        .collect()
}

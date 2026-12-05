//! `tokens` (self-checks of the template tokeniser on a project's templates) and
//! `compare` (two trees of the same templates, e.g. before and after a formatter).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::stats::{DetailsFile, SeededRandom, describe_times, prepare_context};
use crate::template::{
    RefusalReason, TemplateToken, TokenComparison, TokenKind, check_same_tokens,
    split_template_tokens,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mutation {
    Removed,
    Duplicated,
    Changed,
}

#[derive(Default)]
struct CheckCounts {
    passed: usize,
    failed: usize,
    copy_refused: usize,
}

impl CheckCounts {
    fn describe(&self) -> String {
        format!(
            "{} as expected, {} not, {} copies refused",
            self.passed, self.failed, self.copy_refused
        )
    }
}

pub fn run_tokens(
    project: &Path,
    seed: u64,
    details: Option<&Path>,
) -> Result<(), String> {
    let mut details = DetailsFile::open(details).map_err(|error| error.to_string())?;
    let mut files = Vec::new();
    for folder in read_template_folders(project) {
        gather_sql_files(&project.join(folder), &mut files);
    }
    files.sort();
    let mut random = SeededRandom::new(seed);
    let mut refused: BTreeMap<RefusalReason, usize> = BTreeMap::new();
    let mut unreadable = 0;
    let mut times = Vec::new();
    let mut checks = [
        CheckCounts::default(),
        CheckCounts::default(),
        CheckCounts::default(),
    ];
    let mut mutations: BTreeMap<String, usize> = BTreeMap::new();
    for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            unreadable += 1;
            continue;
        };
        let started = Instant::now();
        let split = split_template_tokens(&text);
        times.push(started.elapsed());
        let tokens = match split {
            Ok(tokens) => tokens,
            Err(reason) => {
                *refused.entry(reason).or_default() += 1;
                details.write_line(&format!("refused {reason:?}: {}", file.display()));
                continue;
            }
        };
        let restyled = prepare_restyled_copy(&text, &tokens);
        let mutated = match tokens.is_empty() {
            true => None,
            false => Some(prepare_mutated_copy(&text, &tokens, &mut random)),
        };
        let copies = [
            ("itself", Some(text.clone()), TokenComparison::Same),
            ("restyled", Some(restyled), TokenComparison::Same),
            (
                "mutated",
                mutated.as_ref().map(|(copy, _)| copy.clone()),
                TokenComparison::Different { at: 0 },
            ),
        ];
        for (index, (label, copy, expected)) in copies.into_iter().enumerate() {
            let Some(copy) = copy else {
                continue;
            };
            let Ok(copy_tokens) = split_template_tokens(&copy) else {
                checks[index].copy_refused += 1;
                details
                    .write_line(&format!("{label} copy refused: {}", file.display()));
                continue;
            };
            let outcome = check_same_tokens(&tokens, &copy_tokens);
            let as_expected = matches!(
                (expected, outcome),
                (TokenComparison::Same, TokenComparison::Same)
                    | (
                        TokenComparison::Different { .. },
                        TokenComparison::Different { .. }
                    )
            );
            match as_expected {
                true => checks[index].passed += 1,
                false => {
                    checks[index].failed += 1;
                    details.write_line(&format!(
                        "{label} check failed ({outcome:?}): {}",
                        file.display()
                    ));
                }
            }
        }
        if let Some((_, (mutation, kind))) = &mutated {
            *mutations
                .entry(format!("{mutation:?} {kind:?}"))
                .or_default() += 1;
        }
    }
    let tokenised = times.len() - refused.values().sum::<usize>();
    println!(
        "tokens: {} templates found, {} unreadable, {} tokenised, {} refused",
        files.len(),
        unreadable,
        tokenised,
        refused.values().sum::<usize>()
    );
    for (reason, count) in &refused {
        println!("  refused {reason:?}: {count}");
    }
    println!("  against itself (must be same): {}", checks[0].describe());
    println!(
        "  whitespace changed, keywords upper-cased (must be same): {}",
        checks[1].describe()
    );
    println!(
        "  one token removed, duplicated or changed (must differ): {}",
        checks[2].describe()
    );
    let mutation_mix: Vec<String> = mutations
        .iter()
        .map(|(mutation, count)| format!("{mutation} {count}"))
        .collect();
    println!("  mutations: {}", mutation_mix.join(", "));
    println!("  time per template: {}", describe_times(&times));
    Ok(())
}

pub fn run_compare(
    before: &Path,
    after: &Path,
    details: Option<&Path>,
) -> Result<(), String> {
    let mut details = DetailsFile::open(details).map_err(|error| error.to_string())?;
    let mut files = Vec::new();
    gather_sql_files(before, &mut files);
    files.sort();
    let (mut identical, mut same, mut different, mut unreadable) = (0, 0, 0, 0);
    for file in &files {
        let relative = file.strip_prefix(before).unwrap_or(file);
        let texts = (
            std::fs::read_to_string(file),
            std::fs::read_to_string(after.join(relative)),
        );
        let (Ok(left), Ok(right)) = texts else {
            unreadable += 1;
            details.write_line(&format!("unreadable: {}", relative.display()));
            continue;
        };
        if left == right {
            identical += 1;
            continue;
        }
        let (Ok(left_tokens), Ok(right_tokens)) =
            (split_template_tokens(&left), split_template_tokens(&right))
        else {
            unreadable += 1;
            details.write_line(&format!("refused: {}", relative.display()));
            continue;
        };
        match check_same_tokens(&left_tokens, &right_tokens) {
            TokenComparison::Same => same += 1,
            TokenComparison::Different { at } => {
                different += 1;
                let describe =
                    |tokens: &[TemplateToken], text: &str| match tokens.get(at) {
                        Some(token) => {
                            prepare_context(text, token.span.start, token.span.end, 80)
                        }
                        None => "(end of file)".to_string(),
                    };
                details.write_line(&format!(
                    "different at token {at}: {}\n    before: {}\n    after:  {}",
                    relative.display(),
                    describe(&left_tokens, &left),
                    describe(&right_tokens, &right)
                ));
            }
        }
    }
    println!(
        "compare: {} files; {} byte-identical, {} same tokens, {} different tokens, {} unreadable",
        files.len(),
        identical,
        same,
        different,
        unreadable
    );
    Ok(())
}

/// Whitespace runs changed (line breaks kept, so a `--` comment still ends) and SQL
/// keywords upper-cased; whitespace runs inside Jinja tags doubled.
fn prepare_restyled_copy(text: &str, tokens: &[TemplateToken]) -> String {
    let mut copy = String::with_capacity(text.len() * 2);
    let mut previous_end = 0;
    for token in tokens {
        copy.push_str(&restyle_gap(&text[previous_end..token.span.start]));
        match token.kind {
            TokenKind::Keyword => copy.push_str(&token.text.to_uppercase()),
            TokenKind::Jinja => copy.push_str(&double_whitespace_runs(&token.text)),
            _ => copy.push_str(&token.text),
        }
        previous_end = token.span.end;
    }
    copy.push_str(&restyle_gap(&text[previous_end..]));
    copy
}

fn restyle_gap(gap: &str) -> String {
    match (gap.is_empty(), gap.contains('\n')) {
        (true, _) => String::new(),
        (false, true) => format!("  {gap}\n"),
        (false, false) => "\n    ".to_string(),
    }
}

fn double_whitespace_runs(text: &str) -> String {
    let mut doubled = String::with_capacity(text.len() * 2);
    for character in text.chars() {
        doubled.push(character);
        if character.is_whitespace() {
            doubled.push(' ');
        }
    }
    doubled
}

fn prepare_mutated_copy(
    text: &str,
    tokens: &[TemplateToken],
    random: &mut SeededRandom,
) -> (String, (Mutation, TokenKind)) {
    let token = &tokens[random.below(tokens.len())];
    let mutation =
        [Mutation::Removed, Mutation::Duplicated, Mutation::Changed][random.below(3)];
    let replacement = match mutation {
        Mutation::Removed => String::new(),
        Mutation::Duplicated if token.kind == TokenKind::Comment => {
            format!("{}\n{}", token.text, token.text)
        }
        Mutation::Duplicated => format!("{} {}", token.text, token.text),
        Mutation::Changed => change_token(token),
    };
    let copy = format!(
        "{}{}{}",
        &text[..token.span.start],
        replacement,
        &text[token.span.end..]
    );
    (copy, (mutation, token.kind))
}

fn change_token(token: &TemplateToken) -> String {
    let text = &token.text;
    let insert_at = |at: usize| format!("{}x{}", &text[..at], &text[at..]);
    match token.kind {
        TokenKind::Keyword | TokenKind::Name | TokenKind::Glued => format!("{text}x"),
        TokenKind::QuotedName | TokenKind::Literal if text.len() >= 2 => insert_at(1),
        TokenKind::Literal => format!("{text}1"),
        TokenKind::Comment | TokenKind::Jinja => insert_at(text.len().min(2)),
        TokenKind::Symbol if text == "+" => "-".to_string(),
        _ => "+".to_string(),
    }
}

/// `model-paths`, `macro-paths` and `test-paths` of dbt_project.yml, or dbt's defaults.
fn read_template_folders(project: &Path) -> Vec<String> {
    let yaml =
        std::fs::read_to_string(project.join("dbt_project.yml")).unwrap_or_default();
    let mut folders = Vec::new();
    for (key, default) in [
        ("model-paths", "models"),
        ("macro-paths", "macros"),
        ("test-paths", "tests"),
    ] {
        let listed = read_yaml_list(&yaml, key);
        match listed.is_empty() {
            true => folders.push(default.to_string()),
            false => folders.extend(listed),
        }
    }
    folders
}

/// `key: ["a", "b"]` or a block list under `key:`.
fn read_yaml_list(yaml: &str, key: &str) -> Vec<String> {
    let unquote = |item: &str| item.trim().trim_matches(['"', '\'']).to_string();
    let mut lines = yaml.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line
            .strip_prefix(key)
            .and_then(|rest| rest.strip_prefix(':'))
        else {
            continue;
        };
        let rest = rest.split(" #").next().unwrap_or_default().trim();
        if let Some(inline) = rest
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            return inline
                .split(',')
                .map(unquote)
                .filter(|item| !item.is_empty())
                .collect();
        }
        return lines
            .map(str::trim)
            .take_while(|line| line.starts_with('-'))
            .map(|line| unquote(&line[1..]))
            .collect();
    }
    Vec::new()
}

fn gather_sql_files(folder: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => gather_sql_files(&path, files),
            Ok(kind)
                if kind.is_file()
                    && path.extension().is_some_and(|ext| ext == "sql") =>
            {
                files.push(path)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restyled_copy_has_the_same_tokens() {
        let text = "select a, -- note\n  b\nfrom {{ ref('t') }}";
        let tokens = split_template_tokens(text).unwrap();
        let copy = prepare_restyled_copy(text, &tokens);
        assert!(copy.contains("SELECT"));
        let copy_tokens = split_template_tokens(&copy).unwrap();
        assert_eq!(
            check_same_tokens(&tokens, &copy_tokens),
            TokenComparison::Same
        );
    }

    #[test]
    fn every_mutation_makes_the_tokens_differ() {
        let text = "select `q`, 'l', 1 + a -- c\nfrom {{ ref('t') }} {# x #} where stg_{{ v }}";
        let tokens = split_template_tokens(text).unwrap();
        let mut random = SeededRandom::new(3);
        for _ in 0..200 {
            let (copy, mutation) = prepare_mutated_copy(text, &tokens, &mut random);
            let copy_tokens = split_template_tokens(&copy).unwrap();
            assert_ne!(
                check_same_tokens(&tokens, &copy_tokens),
                TokenComparison::Same,
                "{mutation:?}: {copy}"
            );
        }
    }

    #[test]
    fn yaml_lists_inline_and_as_blocks() {
        let yaml =
            "model-paths: [\"models\", 'more']\nmacro-paths:\n  - macros\n  - shared\n";
        assert_eq!(read_yaml_list(yaml, "model-paths"), vec!["models", "more"]);
        assert_eq!(
            read_yaml_list(yaml, "macro-paths"),
            vec!["macros", "shared"]
        );
        assert!(read_yaml_list(yaml, "test-paths").is_empty());
    }
}

use super::*;

/// `first-last`, 1-based as in the golden.
fn describe_folds(folds: &[Fold]) -> Vec<String> {
    folds
        .iter()
        .map(|fold| format!("{}-{}", fold.first_line + 1, fold.last_line + 1))
        .collect()
}

/// The first column of a golden fold list.
fn golden_lines(block: &str) -> Vec<String> {
    block
        .lines()
        .map(|line| line.split_whitespace().next().unwrap().to_string())
        .collect()
}

#[test]
fn folds_of_the_model_are_the_goldens() {
    let blocks = golden_blocks("folding");
    assert_eq!(
        describe_folds(&gather_folds(&customer_orders())),
        golden_lines(&blocks[0])
    );
}

#[test]
fn folds_of_the_format_fixture_are_the_goldens() {
    let blocks = golden_blocks("folding");
    let folds = gather_folds(&read_fixture("edit/format/before.sql"));
    assert_eq!(describe_folds(&folds), golden_lines(&blocks[1]));
}

#[test]
fn a_clause_that_hides_one_line_does_not_fold() {
    assert_eq!(
        describe_folds(&gather_folds("select a,\n  b\nfrom t")),
        Vec::<String>::new()
    );
    assert_eq!(
        describe_folds(&gather_folds(
            "select\n  a,\n  b\nfrom t\nwhere x\n  and y\n  and z"
        )),
        ["1-3", "5-7"]
    );
}

#[test]
fn a_case_folds_up_to_its_end() {
    let sql = "select\n  case\n    when a then 1\n    else 0\n  end as b,\n  c\nfrom t";
    assert_eq!(describe_folds(&gather_folds(sql)), ["1-6", "2-4"]);
}

#[test]
fn elif_and_else_split_a_block() {
    let template = "{% if a %}\nx\n{% elif b %}\ny\n{% else %}\nz\n{% endif %}";
    assert_eq!(
        describe_folds(&gather_folds(template)),
        ["1-2", "3-4", "5-6"]
    );
}

#[test]
fn comments_fold_with_the_comment_kind() {
    let template = "-- one\n-- two\nselect 1\n/* a\n b\n*/\n{# c\n d #}\n-- alone";
    let folds = gather_folds(template);
    assert_eq!(describe_folds(&folds), ["1-2", "4-5", "7-8"]);
    assert!(folds.iter().all(|fold| fold.kind == FoldKind::Comment));
}

#[test]
fn each_statement_of_a_file_with_more_than_one_folds() {
    let sql = "create table t (\n  a int\n);\ninsert into t\nselect 1;\n";
    assert_eq!(describe_folds(&gather_folds(sql)), ["1-3", "4-5"]);
}

#[test]
fn an_unclosed_bracket_keeps_the_folds_before_it() {
    let complete = customer_orders();
    let lines: Vec<&str> = complete.lines().collect();
    let half_typed = format!(
        "{}\n    max(case when\n        order_rank = 1\n",
        lines[..44].join("\n")
    );
    let before: Vec<Fold> = gather_folds(&complete)
        .into_iter()
        .filter(|fold| fold.last_line < 43)
        .collect();
    let folds = gather_folds(&half_typed);
    for fold in &before {
        assert!(folds.contains(fold), "lost {fold:?}: {folds:?}");
    }
    let unclosed_line = 44;
    assert!(
        folds.iter().all(|fold| fold.first_line != unclosed_line),
        "{folds:?}"
    );
}

/// The sweep below is quadratic in a file's length, and one fixture is a 96 KB log.
const SWEPT_BYTES: usize = 8_000;

#[test]
fn every_prefix_of_every_fixture_model_folds_without_panic() {
    for (path, text) in fixture_sql_files() {
        let mut swept = text.len().min(SWEPT_BYTES);
        while !text.is_char_boundary(swept) {
            swept -= 1;
        }
        let text = &text[..swept];
        let boundaries = text.char_indices().map(|(offset, _)| offset);
        for end in boundaries.chain(std::iter::once(text.len())) {
            let prefix = &text[..end];
            let folds = gather_folds(prefix);
            let line_count = prefix.lines().count().max(1) as u32;
            for fold in folds {
                assert!(
                    fold.first_line < fold.last_line && fold.last_line < line_count,
                    "{path} up to {end}: {fold:?}"
                );
            }
            gather_jinja_colours(prefix, &|_| false);
            gather_call_colours(prefix, &|_| false);
            gather_link_candidates(prefix);
            gather_enclosing_spans_by_brackets(prefix, end / 2);
        }
    }
}

/// VS Code's folds by indentation (tab size 4): a line followed by more deeply indented
/// ones, without the blank lines at the end.
fn gather_indentation_folds(text: &str) -> Vec<(u32, u32)> {
    let indents: Vec<Option<usize>> = text
        .lines()
        .map(|line| {
            let content = line.trim_start();
            (!content.is_empty()).then(|| {
                line[..line.len() - content.len()]
                    .chars()
                    .map(|character| if character == '\t' { 4 } else { 1 })
                    .sum()
            })
        })
        .collect();
    let mut folds = Vec::new();
    for (first, indent) in indents.iter().enumerate() {
        let Some(indent) = indent else { continue };
        let mut last = first;
        for (line, deeper) in indents.iter().enumerate().skip(first + 1) {
            match deeper {
                None => continue,
                Some(deeper) if deeper > indent => last = line,
                Some(_) => break,
            }
        }
        if last > first {
            folds.push((first as u32, last as u32));
        }
    }
    folds
}

#[test]
fn no_fold_of_indentation_is_lost() {
    // Folds of indentation no rule of the golden gives, with the reason.
    let not_covered: &[(&str, u32, &str)] = &[(
        "mini_vault/models/marts/customer_profile.sql",
        5,
        "an `endfor` at column 1 above an indented select item: folding there would hide \
         a line of the select that is not part of the loop",
    )];
    let mut lost = Vec::new();
    for (path, text) in fixture_sql_files() {
        if !(path.starts_with("lint_vault/models/")
            || path.starts_with("mini_vault/models/"))
        {
            continue;
        }
        let folds = gather_folds(&text);
        for (first, last) in gather_indentation_folds(&text) {
            let covered = folds
                .iter()
                .any(|fold| fold.first_line == first && fold.last_line >= last);
            let explained = not_covered
                .iter()
                .any(|(file, line, _)| *file == path && *line == first + 1);
            if !covered && !explained {
                lost.push(format!("{path}:{}-{}", first + 1, last + 1));
            }
        }
    }
    assert_eq!(lost, Vec::<String>::new());
}

#[test]
fn two_dashes_before_a_digit_are_no_comment_and_the_next_statement_folds() {
    let text = "select 2,\n  3 --1;\nselect 78,\n  79";
    assert_eq!(describe_folds(&gather_folds(text)), ["1-2", "3-4"]);
    let comment = "select 2,\n  3 -- 1;\nselect 78,\n  79";
    assert_eq!(describe_folds(&gather_folds(comment)), Vec::<String>::new());
    let wide = "select 2,\n  3 --\u{a0}1;\nselect 78,\n  79";
    assert_eq!(describe_folds(&gather_folds(wide)), ["1-2", "3-4"]);
    let control = "select 2,\n  3 --\u{1}1;\nselect 78,\n  79";
    assert_eq!(describe_folds(&gather_folds(control)), Vec::<String>::new());
}

//! Smoke test: trace every `.sql` file under a folder with an empty catalog (every
//! relation open) and count the results.
//!
//! cargo run --release -p s2-lineage --example trace_corpus -- <compiled-folder> [--show <IssueKind>]

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Instant;

use s2_catalog::{Catalog, DatabaseName};
use s2_lineage::{IssueKind, LineageContext, trace_query};

fn main() {
    let Some(folder) = std::env::args().nth(1) else {
        eprintln!("usage: trace_corpus <folder-with-compiled-sql>");
        std::process::exit(2);
    };
    let show: Option<String> =
        std::env::args().skip_while(|arg| arg != "--show").nth(1);
    let mut files = Vec::new();
    gather_sql_files(Path::new(&folder), &mut files);
    files.sort();

    let catalog = Catalog::new();
    let context = LineageContext {
        schemas: &catalog,
        default_database: DatabaseName("smoke".to_string()),
        model: None,
        injected_models: &[],
    };
    let started = Instant::now();
    let mut traced = 0;
    let mut without_query = 0;
    let mut panics = 0;
    let mut output_columns = 0;
    let mut issues_by_kind: BTreeMap<IssueKind, usize> = BTreeMap::new();
    let mut unsupported: BTreeMap<String, usize> = BTreeMap::new();
    for file in &files {
        let Ok(sql) = std::fs::read_to_string(file) else {
            eprintln!("unreadable: {}", file.display());
            continue;
        };
        let parsed = s2_sql::parse_statements(&sql);
        let Some(query) = s2_sql::find_model_query(&parsed) else {
            without_query += 1;
            continue;
        };
        match catch_unwind(AssertUnwindSafe(|| {
            trace_query(query, &parsed.text, &context)
        })) {
            Ok(lineage) => {
                traced += 1;
                output_columns += lineage.outputs.len();
                for issue in lineage.issues {
                    if show.as_deref() == Some(format!("{:?}", issue.kind).as_str()) {
                        let at = issue.at.start;
                        let place =
                            format!("{}:{}:{}", file.display(), at.line, at.column);
                        println!("{place}: {}", issue.message);
                    }
                    *issues_by_kind.entry(issue.kind).or_default() += 1;
                    if issue.kind == IssueKind::UnsupportedSyntax {
                        *unsupported.entry(issue.message).or_default() += 1;
                    }
                }
            }
            Err(_) => {
                panics += 1;
                eprintln!("panic: {}", file.display());
            }
        }
    }
    let elapsed = started.elapsed();

    println!("files:            {}", files.len());
    println!("traced:           {traced}");
    println!("without query:    {without_query}");
    println!("panics caught:    {panics}");
    println!("output columns:   {output_columns}");
    for (kind, count) in &issues_by_kind {
        println!("issues {kind:?}: {count}");
    }
    for (message, count) in &unsupported {
        println!("  unsupported ({count}): {message}");
    }
    println!("elapsed:          {elapsed:.2?}");
}

fn gather_sql_files(folder: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        eprintln!("unreadable folder: {}", folder.display());
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            gather_sql_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "sql") {
            files.push(path);
        }
    }
}

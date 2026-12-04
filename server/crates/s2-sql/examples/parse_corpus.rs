//! Smoke test: parse every `.sql` file under a folder and count the results.
//!
//! cargo run --release -p s2-sql --example parse_corpus -- <compiled-folder>

use std::path::{Path, PathBuf};
use std::time::Instant;

fn main() {
    let Some(folder) = std::env::args().nth(1) else {
        eprintln!("usage: parse_corpus <folder-with-compiled-sql>");
        std::process::exit(2);
    };
    let mut files = Vec::new();
    gather_sql_files(Path::new(&folder), &mut files);
    files.sort();

    let started = Instant::now();
    let mut parsed_cleanly = 0;
    let mut with_model_query = 0;
    let mut problems = Vec::new();
    for file in &files {
        let Ok(sql) = std::fs::read_to_string(file) else {
            eprintln!("unreadable: {}", file.display());
            continue;
        };
        let parsed = s2_sql::parse_statements(&sql);
        if parsed.problems.is_empty() {
            parsed_cleanly += 1;
        }
        if s2_sql::find_model_query(&parsed).is_some() {
            with_model_query += 1;
        }
        for problem in parsed.problems {
            problems.push((file.clone(), problem.message));
        }
    }
    let elapsed = started.elapsed();

    for (file, message) in problems.iter().take(20) {
        println!("problem: {}: {message}", file.display());
    }
    println!("files:            {}", files.len());
    println!("parsed cleanly:   {parsed_cleanly}");
    println!("with model query: {with_model_query}");
    println!("problems:         {}", problems.len());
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

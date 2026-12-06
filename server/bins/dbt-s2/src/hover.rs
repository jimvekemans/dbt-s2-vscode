//! `dbt-s2 hover`: the card the editor shows under the mouse, for a place of a file.

use std::collections::BTreeSet;
use std::io::Write;
use std::process::ExitCode;

use miette::miette;
use s2_lsp::diagnose::HoverEnvironment;

use crate::cli::{Cli, HoverArgs};
use crate::diagnose::{find_relative_path, open_project_of, read_stdin};
use crate::source::PreparedEnvironment;

pub fn run_hover(
    cli: &Cli,
    args: &HoverArgs,
    environment: &PreparedEnvironment,
) -> miette::Result<ExitCode> {
    let mut opened = open_project_of(
        cli,
        &args.engine,
        &args.project,
        args.warehouse_columns,
        false,
    )?;
    let relative = find_relative_path(&opened.root, &args.file)?;
    let text = match args.stdin {
        true => read_stdin()?,
        false => std::fs::read_to_string(opened.root.join(&relative))
            .map_err(|error| miette!("cannot read {}: {error}", args.file.display()))?,
    };
    let at = find_utf16_place(&text, args.at.line, args.at.column)?;
    let environment = HoverEnvironment {
        vars: args.engine.vars.clone(),
        placeholders: environment
            .placeholders
            .iter()
            .map(|placeholder| placeholder.name.clone())
            .collect::<BTreeSet<String>>(),
    };
    match opened
        .diagnoser
        .hover_text(&relative, &text, at, &environment)
    {
        Some(card) => {
            let _ = std::io::stdout().write_all(card.as_bytes());
            Ok(ExitCode::SUCCESS)
        }
        None => Ok(ExitCode::from(1)),
    }
}

/// A line and a column in characters, both from 1, as a line and a character in
/// UTF-16 units from 0.
pub fn find_utf16_place(
    text: &str,
    line: u32,
    column: u32,
) -> miette::Result<(u32, u32)> {
    let text_line = text
        .lines()
        .nth(line as usize - 1)
        .ok_or_else(|| miette!("the file has no line {line}"))?;
    let characters = column as usize - 1;
    if characters > text_line.chars().count() {
        return Err(miette!("line {line} has no column {column}"));
    }
    let units: usize = text_line
        .chars()
        .take(characters)
        .map(char::len_utf16)
        .sum();
    Ok((line - 1, units as u32))
}

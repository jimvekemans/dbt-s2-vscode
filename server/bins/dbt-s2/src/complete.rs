//! `dbt-s2 complete` and `dbt-s2 functions`: the lists and cards of the editor, for the
//! command line.

use std::io::Write;
use std::process::ExitCode;

use miette::miette;
use s2_functions::{
    Availability, Function, describe_how_many, describe_kind, find_function,
    list_functions,
};
use s2_lsp::describe_function_card;

use crate::cli::{Cli, FunctionsArgs, HoverArgs};
use crate::diagnose::{find_relative_path, open_project_of, read_stdin};

pub fn run_complete(cli: &Cli, args: &HoverArgs) -> miette::Result<ExitCode> {
    let opened = open_project_of(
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
    let at = crate::hover::find_utf16_place(&text, args.at.line, args.at.column)?;
    match opened.diagnoser.complete_text(&relative, &text, at) {
        Ok(lines) => {
            let mut out = std::io::stdout().lock();
            for line in lines {
                let _ = writeln!(out, "{line}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(reason) => {
            eprintln!("{reason}");
            Ok(ExitCode::from(1))
        }
    }
}

pub fn run_functions(args: &FunctionsArgs) -> miette::Result<ExitCode> {
    let Some(name) = &args.name else {
        let mut out = std::io::stdout().lock();
        for function in list_functions() {
            let _ = writeln!(out, "{}", describe_function_line(function));
        }
        return Ok(ExitCode::SUCCESS);
    };
    match find_function(name)
        .and_then(|function| describe_function_card(&function.name))
    {
        Some(card) => {
            print!("{card}");
            Ok(ExitCode::SUCCESS)
        }
        None => {
            eprintln!("SingleStore has no function `{name}` in this catalogue.");
            Ok(ExitCode::from(1))
        }
    }
}

/// `name | kind | how many arguments | where it may be used`
fn describe_function_line(function: &Function) -> String {
    let how_many = match describe_how_many(function).as_str() {
        "" => "not measured".to_string(),
        text => text.to_string(),
    };
    let place = match function.availability {
        Availability::Anywhere => "in a query",
        Availability::ProceduresOnly => "only inside a stored procedure",
        Availability::NotSupported => "nowhere: SingleStore refuses it",
    };
    format!(
        "{} | {} | {how_many} | {place}",
        function.name,
        describe_kind(function)
    )
}

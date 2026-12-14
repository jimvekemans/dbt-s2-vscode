//! The command line: what each flag does and what a wrong one says.

use std::path::PathBuf;

use crate::cli::{Command, Mode, Options, OutputFormat, parse_args};
use crate::errors::UsageError;

fn parse(args: &[&str]) -> Result<Command, UsageError> {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    parse_args(&args)
}

fn options(args: &[&str]) -> Options {
    match parse(args).expect("the arguments are fine") {
        Command::Run(options) => options,
        Command::Help => panic!("asked for help"),
    }
}

#[test]
fn with_no_arguments_it_verifies_the_current_folder_against_its_own_baseline_as_text() {
    let defaults = options(&[]);
    assert_eq!(defaults.root, PathBuf::from("."));
    assert_eq!(defaults.baseline, None);
    assert_eq!(
        (defaults.format, defaults.mode),
        (OutputFormat::Text, Mode::Verify)
    );
}

#[test]
fn root_and_baseline_take_a_value_after_a_space_or_an_equals_sign() {
    let spaced = options(&["--root", "server", "--baseline", "b.txt"]);
    let joined = options(&["--root=server", "--baseline=b.txt"]);
    assert_eq!(spaced, joined);
    assert_eq!(
        (spaced.root, spaced.baseline),
        (PathBuf::from("server"), Some(PathBuf::from("b.txt")))
    );
}

#[test]
fn format_json_and_update_baseline_are_read() {
    let given = options(&["--format", "json", "--update-baseline"]);
    assert_eq!(
        (given.format, given.mode),
        (OutputFormat::Json, Mode::UpdateBaseline)
    );
    assert_eq!(options(&["--format=text"]).format, OutputFormat::Text);
}

#[test]
fn help_wins_over_everything_else() {
    assert_eq!(parse(&["--help"]), Ok(Command::Help));
    assert_eq!(parse(&["-h"]), Ok(Command::Help));
    assert_eq!(parse(&["--root", "x", "--help"]), Ok(Command::Help));
}

#[test]
fn an_unknown_argument_is_refused_and_points_to_help() {
    let error = parse(&["--fast"]).expect_err("no such flag");
    assert_eq!(
        error,
        UsageError::UnknownArgument {
            argument: "--fast".into()
        }
    );
    assert!(error.to_string().contains("Try: quality-gate --help"));
    assert!(parse(&["stray"]).is_err());
}

#[test]
fn a_flag_without_its_value_is_refused() {
    assert_eq!(
        parse(&["--root"]),
        Err(UsageError::MissingValue {
            flag: "--root".into()
        })
    );
    assert_eq!(
        parse(&["--baseline", "--format"]),
        Err(UsageError::MissingValue {
            flag: "--baseline".into()
        })
    );
}

#[test]
fn a_format_that_is_neither_text_nor_json_is_refused() {
    assert_eq!(
        parse(&["--format", "xml"]),
        Err(UsageError::UnknownFormat {
            given: "xml".into()
        })
    );
}

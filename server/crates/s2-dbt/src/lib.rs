//! Running dbt from the editor, as facts and texts (pure: files in, facts out).
//!
//! [`compose_arguments`] gives the command line of a [`DbtCommand`] and
//! [`show_command_line`] the way it is shown. [`read_run`] reads what a finished run
//! left in its target folder (`run_results.json`, `manifest.json`) into a [`DbtRun`]:
//! an outcome per model and the problems to publish, placed in the project's files.
//! The texts the user reads come from [`write_lens`], [`write_end_message`] and the
//! rows of [`RunEntry`].

mod cleanup;
mod command;
mod files;
mod message;
mod outcome;
mod runs;
mod task;
mod text;
mod yaml_place;

pub use cleanup::{
    Cleanup, CleanupRefusal, DEFAULT_CLEANUP_MACRO, DEFAULT_GRACE_DAYS,
    GRACE_PARAMETER, MOST_GRACE_DAYS, check_cleanup_macro, compose_cleanup_operation,
    read_cleanup, write_cleanup_macro, write_cleanup_offer, write_cleanup_question,
    write_cleanup_refusal,
};
pub use command::{
    DbtCommand, MOST_NAMED_NODES, ModifiedScope, ModifiedStep, ModifiedVerb,
    ProjectSettings, Refresh, RunChoice, SelectionFlags, StateFlags, StateMode,
    compose_arguments, compose_selection_arguments, find_default_target,
    plan_modified_steps, quote_shown, show_command_line, show_profiles_dir,
};
pub use outcome::{
    DbtRun, ModelOutcome, ModelState, NameLocator, Place, Point, Problem, ProblemCode,
    RunEnd, RunStop, Severity, SkipCause, TestCounts, read_run,
};
pub use runs::{
    KEPT_RUNS, KeptModel, OUTCOMES_FILE, RUNS_FILE, RunEntry, keep_run, read_outcomes,
    read_runs, write_kept_command_line, write_modified_command_line, write_outcomes,
    write_runs, write_runs_rows,
};
pub use task::{
    CleanTargets, DOCS_HOST, DocsPort, ProjectTask, TaskRequest,
    compose_task_arguments, read_clean_targets, write_clean_question, write_docs_url,
};
pub use text::{
    EndMessage, EndSeverity, Since, write_build_project_question, write_duration,
    write_end_message, write_lens, write_place, write_run_summary, write_time_of_day,
};

#[cfg(test)]
mod tests;

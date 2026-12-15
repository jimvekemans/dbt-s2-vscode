//! Clean Up Warehouse: the project's own macro, run by dbt, drops what you built in the
//! warehouse and keeps what is younger than the grace period. dbt S2 drops nothing itself.

/// The macro run when `dbtS2.cleanup.macro` names none.
pub const DEFAULT_CLEANUP_MACRO: &str = "cleanup_user_models";

/// The days kept when `dbtS2.cleanup.graceDays` says none.
pub const DEFAULT_GRACE_DAYS: u32 = 7;

/// The parameter of the macro that takes the grace period, in days.
pub const GRACE_PARAMETER: &str = "keep_younger_than_days";

/// The longest grace period the setting takes: ten years.
pub const MOST_GRACE_DAYS: u32 = 3650;

const MOST_MACRO_NAME_BYTES: usize = 200;

/// What Clean Up Warehouse runs: a macro of the project, and the days it keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cleanup {
    pub macro_name: String,
    pub grace_days: u32,
}

impl Default for Cleanup {
    fn default() -> Cleanup {
        Cleanup {
            macro_name: DEFAULT_CLEANUP_MACRO.to_string(),
            grace_days: DEFAULT_GRACE_DAYS,
        }
    }
}

/// Why Clean Up Warehouse does not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupRefusal {
    /// `dbtS2.cleanup.macro` is no plain macro name.
    NotAMacroName,
    /// The project is not read yet: dbt S2 cannot see its macros.
    NotRead,
    NoSuchMacro,
    /// The macro takes no `keep_younger_than_days`.
    NoGraceParameter,
}

/// The macro and the days as the settings give them: no name is the default macro, a
/// period past ten years is ten years. A name that is not plain is refused, since it
/// is given to dbt as it is.
pub fn read_cleanup(
    macro_name: Option<&str>,
    grace_days: Option<u32>,
) -> Result<Cleanup, CleanupRefusal> {
    let name = macro_name.map(str::trim).filter(|name| !name.is_empty());
    let name = name.unwrap_or(DEFAULT_CLEANUP_MACRO);
    if !is_macro_name(name) {
        return Err(CleanupRefusal::NotAMacroName);
    }
    Ok(Cleanup {
        macro_name: name.to_string(),
        grace_days: grace_days
            .unwrap_or(DEFAULT_GRACE_DAYS)
            .min(MOST_GRACE_DAYS),
    })
}

/// Letters, digits and `_`, not starting with a digit: a name dbt calls, and one that
/// cannot be read as a flag.
fn is_macro_name(name: &str) -> bool {
    let mut chars = name.chars();
    let starts_well = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    starts_well
        && name.len() <= MOST_MACRO_NAME_BYTES
        && chars.all(|found| found.is_ascii_alphanumeric() || found == '_')
}

/// Whether the parameters of the macro, as its header writes them (`dry_run=false`,
/// `keep_younger_than_days=0`), take the grace period. `None`: the project has no such
/// macro.
pub fn check_cleanup_macro(
    parameters: Option<&[String]>,
) -> Result<(), CleanupRefusal> {
    let parameters = parameters.ok_or(CleanupRefusal::NoSuchMacro)?;
    let takes_grace = parameters.iter().any(|parameter| {
        let name = parameter.split('=').next().unwrap_or_default();
        name.trim().eq_ignore_ascii_case(GRACE_PARAMETER)
    });
    match takes_grace {
        true => Ok(()),
        false => Err(CleanupRefusal::NoGraceParameter),
    }
}

/// After `run-operation`: the macro and its one argument, the grace period. Nothing
/// else is passed, so a macro's other parameters keep their defaults.
pub fn compose_cleanup_operation(cleanup: &Cleanup) -> Vec<String> {
    vec![
        cleanup.macro_name.clone(),
        "--args".to_string(),
        format!("{{{GRACE_PARAMETER}: {}}}", cleanup.grace_days),
    ]
}

/// The question before the run, and the line under it.
pub fn write_cleanup_question(
    project: &str,
    target: Option<&str>,
    cleanup: &Cleanup,
) -> (String, String) {
    let place = match target {
        Some(target) => format!("on target {target}"),
        None => "on the default target of the profile".to_string(),
    };
    let name = &cleanup.macro_name;
    let days = cleanup.grace_days;
    let kept = write_grace_clause(days);
    let question = format!("Run {name} of {project} {place}?");
    let detail = format!(
        "It is the macro of the project that drops the tables and views you built. \
         dbt S2 passes it {GRACE_PARAMETER}: {days}, so {kept}. dbt runs it with the \
         rights of your profile; dbt S2 cannot list what it drops before it runs, \
         and the terminal shows each one."
    );
    (question, detail)
}

/// What the grace period keeps, as a clause: `what was built in the last 7 days stays`.
fn write_grace_clause(days: u32) -> String {
    match days {
        0 => "nothing stays for being recent".to_string(),
        1 => "what was built in the last day stays".to_string(),
        _ => format!("what was built in the last {days} days stays"),
    }
}

/// The macro dbt S2 offers to write when the project has none, as dbt S2 ships it:
/// named `cleanup_user_models`, with `keep_younger_than_days` and `dry_run`.
const CLEANUP_MACRO: &str = include_str!("cleanup_user_models.sql");

/// The macro dbt S2 writes, under the name asked: every `cleanup_user_models` of the
/// text, its header and the lines that say how to run it, takes that name.
pub fn write_cleanup_macro(macro_name: &str) -> String {
    CLEANUP_MACRO.replace(DEFAULT_CLEANUP_MACRO, macro_name)
}

/// The question before the macro file is written, and the line under it. `shown` is the
/// file from the project folder.
pub fn write_cleanup_offer(
    project: &str,
    cleanup: &Cleanup,
    shown: &str,
) -> (String, String) {
    let name = &cleanup.macro_name;
    let kept = write_grace_clause(cleanup.grace_days);
    let question = format!("{project} defines no macro {name}. Create it in {shown}?");
    let detail = format!(
        "The macro dbt S2 writes drops the tables and views that your account created \
         and whose name starts with your target's schema and _ (jim_ for schema jim), in \
         the databases the project builds in; {kept}. dbt S2 opens it for you to read \
         and runs nothing: run Clean Up Warehouse again once you have read it."
    );
    (question, detail)
}

/// Said instead of running.
pub fn write_cleanup_refusal(
    project: &str,
    macro_name: &str,
    refusal: &CleanupRefusal,
) -> String {
    match refusal {
        CleanupRefusal::NotAMacroName => "dbtS2.cleanup.macro holds no macro name: \
             letters, digits and _, not starting with a digit."
            .to_string(),
        CleanupRefusal::NotRead => format!(
            "dbt S2 is still reading {project}. Run Clean Up Warehouse again once it \
             is read."
        ),
        CleanupRefusal::NoSuchMacro => format!(
            "{project} defines no macro {macro_name}. Clean Up Warehouse runs that \
             macro of the project with dbt; dbtS2.cleanup.macro names another."
        ),
        CleanupRefusal::NoGraceParameter => format!(
            "{macro_name} of {project} takes no {GRACE_PARAMETER}, so dbt S2 cannot \
             pass it the grace period of dbtS2.cleanup.graceDays."
        ),
    }
}

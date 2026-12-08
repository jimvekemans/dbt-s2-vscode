//! The dbt v2 fork in-process: offline compile, incremental recompile, project
//! snapshots.
//!
//! One project per process: the fork keeps per-project state in process globals
//! (dispatch config, tracing), so a second project opened in the same process may see
//! the first one's settings. Open one [`EngineProject`] and keep it.

mod buffer;
mod client;
mod connection;
mod driver;
mod environment;
mod locks;
mod notes;
mod options;
mod packages;
mod project;
mod reads;
mod reported;
mod runtime;
mod settings;
mod snapshot;
mod spans;

use std::path::PathBuf;

pub use connection::ConnectionStatus;
pub use environment::{
    EXPERIMENTAL_ADAPTERS_VARIABLE, EnvPlaceholder, gather_missing_env_vars,
    gather_offline_environment, gather_profile_variables, read_environment_variables,
    reads_environment,
};
pub use notes::{COLUMNS_UNKNOWN_CODE, EngineNote, NoteLevel, take_engine_notes};
pub use options::{
    EngineMessages, EngineOptions, PackageInstall, prepare_default_cache_dir,
};
pub use project::{EngineProject, EngineStats, MacroFact, MacroFactKind};

/// Where each model lives under one target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationNames {
    pub target: String,
    pub relations:
        std::collections::BTreeMap<s2_project::NodeId, s2_catalog::RelationKey>,
}

/// The SQL the text on screen renders to, with the spans of that render.
#[derive(Debug, Clone)]
pub struct BufferRender {
    pub sql: String,
    pub spans: s2_sourcemap::RenderSpans,
    /// Where `sql` holds the value of a variable the project names.
    pub held: Vec<s2_sourcemap::TextSpan>,
}

/// The folders of the root project, project-relative.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectFolders {
    pub models: Vec<PathBuf>,
    pub macros: Vec<PathBuf>,
    pub tests: Vec<PathBuf>,
    pub snapshots: Vec<PathBuf>,
    pub analyses: Vec<PathBuf>,
    /// Where packages are installed.
    pub packages: PathBuf,
}

/// Where the engine places a Jinja error: 1-based, project-relative when the file is
/// in the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplatePlace {
    pub file: PathBuf,
    pub line: u32,
    pub column: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum CannotRender {
    /// Incomplete or failing Jinja, in the engine's words.
    #[error("{message}")]
    Jinja {
        message: String,
        at: Option<TemplatePlace>,
    },
    #[error("no model of the project is defined by this file")]
    NotInProject,
    #[error("the Jinja of this file did not finish in time")]
    TookTooLong,
    #[error(transparent)]
    Engine(EngineError),
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("{path} is not a dbt project: there is no dbt_project.yml")]
    NotAProject { path: PathBuf },
    #[error("cannot read {path}: {reason}")]
    Read { path: PathBuf, reason: String },
    #[error(
        "environment variable {name} is not set; {needed_by} needs it \
         (set it, or let dbt-s2 put an offline placeholder in place)"
    )]
    MissingEnvVar { name: String, needed_by: String },
    #[error(
        "{project} declares packages that are not installed in {install_path}: {}; \
         install them (dbt deps) or allow the engine to install them",
        missing.join(", ")
    )]
    PackagesMissing {
        project: PathBuf,
        install_path: PathBuf,
        missing: Vec<String>,
    },
    #[error(
        "{path} cannot be changed ({reason}), and dbt adds the line \
         `dbt_internal_packages/` to it before it compiles; add that line yourself"
    )]
    GitignoreNotWritable { path: PathBuf, reason: String },
    #[error("cannot use the cache directory {path}: {reason}")]
    CacheDirectory { path: PathBuf, reason: String },
    #[error("dbt could not compile {project}: {message}")]
    Compile { project: PathBuf, message: String },
    /// The fork stopped after reporting errors against files.
    #[error(
        "dbt could not compile {project}: {message} (after errors in {})",
        list_files(problems)
    )]
    Reported {
        project: PathBuf,
        message: String,
        problems: Vec<s2_project::LoadProblem>,
    },
    #[error("the dbt engine stopped unexpectedly while {step}: {message}")]
    Crashed { step: String, message: String },
}

fn list_files(problems: &[s2_project::LoadProblem]) -> String {
    let files: std::collections::BTreeSet<String> = problems
        .iter()
        .map(|problem| problem.file.display().to_string())
        .collect();
    files.into_iter().collect::<Vec<_>>().join(", ")
}

impl From<EngineError> for s2_project::ProjectError {
    fn from(error: EngineError) -> Self {
        s2_project::ProjectError::Source(Box::new(error))
    }
}

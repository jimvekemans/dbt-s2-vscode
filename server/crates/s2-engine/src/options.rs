//! What to compile and where the engine may write.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

/// Whether the engine may install missing packages (network, writes `dbt_packages/`
/// and `package-lock.yml` in the project).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PackageInstall {
    /// Fail with `PackagesMissing` instead.
    #[default]
    Never,
    WhenMissing,
}

#[derive(Debug, Clone)]
pub struct EngineOptions {
    pub(crate) project_dir: PathBuf,
    pub(crate) profiles_dir: Option<PathBuf>,
    pub(crate) target: Option<String>,
    pub(crate) vars: Option<String>,
    pub(crate) cache_dir: Option<PathBuf>,
    pub(crate) package_install: PackageInstall,
    pub(crate) messages: EngineMessages,
    pub(crate) environment_names: Option<BTreeSet<String>>,
}

/// Whether the engine's own warnings and errors reach the terminal. They name
/// relations and files of the project; with `Hidden` they still go to its log file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineMessages {
    Shown,
    Hidden,
}

impl EngineOptions {
    pub fn for_project(project_dir: &Path) -> EngineOptions {
        EngineOptions {
            project_dir: project_dir.to_path_buf(),
            profiles_dir: None,
            target: None,
            vars: None,
            cache_dir: None,
            package_install: PackageInstall::Never,
            messages: EngineMessages::Shown,
            environment_names: None,
        }
    }

    /// Applies to the first project a process opens: the engine's output is set up
    /// once per process.
    pub fn messages(mut self, messages: EngineMessages) -> Self {
        self.messages = messages;
        self
    }

    /// Default: the project directory.
    pub fn profiles_in(mut self, profiles_dir: &Path) -> Self {
        self.profiles_dir = Some(profiles_dir.to_path_buf());
        self
    }

    pub fn target(mut self, target: &str) -> Self {
        self.target = Some(target.to_string());
        self
    }

    /// As `dbt --vars`: a YAML mapping.
    pub fn vars(mut self, vars_yaml: &str) -> Self {
        self.vars = Some(vars_yaml.to_string());
        self
    }

    /// Target and log directories go here; required by `EngineProject::open`.
    pub fn cache_in(mut self, cache_dir: &Path) -> Self {
        self.cache_dir = Some(cache_dir.to_path_buf());
        self
    }

    /// The variables the caller set from files and settings, as the project's values are
    /// told apart from the rest of the environment's. When a project names a variable by a
    /// computed name, its values are those of these variables, of the ones it names by a
    /// literal and of those whose name says they hold a secret. Without this, every
    /// variable counts.
    pub fn environment_names(
        mut self,
        names: impl IntoIterator<Item = String>,
    ) -> Self {
        self.environment_names = Some(names.into_iter().collect());
        self
    }

    pub fn install_packages(mut self, package_install: PackageInstall) -> Self {
        self.package_install = package_install;
        self
    }

    pub fn given_environment_names(&self) -> Option<&BTreeSet<String>> {
        self.environment_names.as_ref()
    }

    pub fn project_dir(&self) -> &Path {
        &self.project_dir
    }

    pub fn profiles_dir(&self) -> &Path {
        self.profiles_dir.as_deref().unwrap_or(&self.project_dir)
    }
}

/// `~/.cache/dbt-s2/projects/<folder>-<hash of the full path>`.
pub fn prepare_default_cache_dir(project: &Path) -> PathBuf {
    let full_path = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let mut hasher = DefaultHasher::new();
    full_path.hash(&mut hasher);
    let folder = full_path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "project".to_string());
    let cache_root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache"))
        })
        .unwrap_or_else(std::env::temp_dir);
    cache_root
        .join("dbt-s2/projects")
        .join(format!("{folder}-{:016x}", hasher.finish()))
}

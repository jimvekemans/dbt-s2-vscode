//! What to compile and where the engine may write.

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
        }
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

    pub fn install_packages(mut self, package_install: PackageInstall) -> Self {
        self.package_install = package_install;
        self
    }

    pub fn project_dir(&self) -> &Path {
        &self.project_dir
    }

    pub fn profiles_dir(&self) -> &Path {
        self.profiles_dir.as_deref().unwrap_or(&self.project_dir)
    }
}

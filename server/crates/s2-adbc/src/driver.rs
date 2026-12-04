//! Finding the driver file and loading it once per process.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dbt_adbc::{Backend, Driver, LoadStrategy};

use s2_warehouse::WarehouseError;

use crate::errors::strip_prefixes;

pub const DRIVER_FILE_NAME: &str = "libadbc_driver_singlestore.so";
const SYSTEM_DRIVER_DIR: &str = "/usr/local/lib/dbt";

/// The fork caches its first load per process, failures included, and ignores the
/// path after that: whichever path loads first is the only one.
static FIRST_LOAD: Mutex<Option<PathBuf>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverLocation {
    pub path: PathBuf,
    /// Every path checked, the found one last.
    pub tried: Vec<PathBuf>,
}

/// The first absolute path that is a file, of: the setting, `<executable's
/// folder>/../lib/dbt/`, `/usr/local/lib/dbt/`. A bare name is never searched for:
/// the system loader could find another copy.
pub fn locate_driver(
    setting: Option<&Path>,
    executable: &Path,
) -> Result<DriverLocation, WarehouseError> {
    locate_driver_in(setting, executable, Path::new(SYSTEM_DRIVER_DIR))
}

pub(crate) fn locate_driver_in(
    setting: Option<&Path>,
    executable: &Path,
    system_dir: &Path,
) -> Result<DriverLocation, WarehouseError> {
    let mut candidates: Vec<PathBuf> =
        setting.map(Path::to_path_buf).into_iter().collect();
    if let Some(install_dir) = executable.parent().and_then(Path::parent) {
        candidates.push(install_dir.join("lib/dbt").join(DRIVER_FILE_NAME));
    }
    candidates.push(system_dir.join(DRIVER_FILE_NAME));
    for (index, candidate) in candidates.iter().enumerate() {
        if candidate.is_absolute() && candidate.is_file() {
            return Ok(DriverLocation {
                path: candidate.clone(),
                tried: candidates[..=index].to_vec(),
            });
        }
    }
    Err(WarehouseError::DriverNotFound { tried: candidates })
}

pub(crate) fn load_driver(
    location: &DriverLocation,
) -> Result<Box<dyn Driver>, WarehouseError> {
    let mut first = FIRST_LOAD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    remember_first_load(&mut first, &location.path)?;
    let unusable = |reason: String| WarehouseError::DriverUnusable {
        path: location.path.clone(),
        reason,
    };
    let path = location
        .path
        .to_str()
        .ok_or_else(|| unusable("the path is not UTF-8".to_string()))?;
    dbt_adbc::driver::Builder::new(
        Backend::SingleStore,
        LoadStrategy::System(Some(path.to_string())),
    )
    .try_load()
    .map_err(|error| unusable(strip_prefixes(&error.message).to_string()))
}

/// Records the first path; any other path afterwards is refused.
pub(crate) fn remember_first_load(
    first: &mut Option<PathBuf>,
    requested: &Path,
) -> Result<(), WarehouseError> {
    match first {
        Some(loaded) if loaded != requested => {
            Err(WarehouseError::DriverAlreadyLoaded {
                loaded: loaded.clone(),
                requested: requested.to_path_buf(),
            })
        }
        Some(_) => Ok(()),
        None => {
            *first = Some(requested.to_path_buf());
            Ok(())
        }
    }
}

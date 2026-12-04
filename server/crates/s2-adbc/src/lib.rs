//! The read-only port over the fork's ADBC layer and the SingleStore driver.

mod driver;
mod errors;
mod uri;
mod warehouse;

pub use driver::{DRIVER_FILE_NAME, DriverLocation, locate_driver};
pub use s2_warehouse::WarehouseIdentity;
pub use uri::{ConnectionPlan, prepare_connection};
pub use warehouse::{AdbcWarehouse, ConnectTimings};

#[cfg(test)]
mod tests;

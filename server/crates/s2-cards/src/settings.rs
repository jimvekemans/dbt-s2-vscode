//! The settings of a model that dbt S2 has words for, checked against the adapter in
//! the dbt fork.

#[derive(Debug, PartialEq, Eq)]
pub struct Setting {
    pub key: &'static str,
    pub kind: SettingKind,
    /// One line of one or two sentences.
    pub says: &'static str,
    pub takes: Takes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    /// Goes into SingleStore's `create table`.
    Table,
    /// How this dbt rebuilds a model.
    Rebuild,
    Dbt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    Columns,
    OneOf(&'static [&'static str]),
    Other,
}

pub const SETTINGS: &[Setting] = &[];

pub fn find_setting(key: &str) -> Option<&'static Setting> {
    let _ = key;
    None
}

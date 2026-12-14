//! Sources: the tables a project reads that no YAML declares, and the YAML that
//! declares them, by text splicing so that nothing else in a file moves.

mod find;
mod plan;
mod words;
mod write;

pub use find::{find_missing_sources, find_new_sources_file, find_source_files};
pub(crate) use plan::is_one_plain_line;
pub use plan::plan_add_sources;
pub use words::{
    MissingKind, MissingSource, NameOf, ReadPlace, SourceFile, SourceToAdd,
    SourcesRefusal,
};

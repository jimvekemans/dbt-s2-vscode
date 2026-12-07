//! `dbt-s2 sweep`: every request the editor sends, at places spread over a project,
//! answered by the language server inside this process. Prints counts and times only,
//! never a name of the project.
#![allow(dead_code)]

mod report;
mod sample;
mod tally;

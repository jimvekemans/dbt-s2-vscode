//! The project file under its four names: the first that is there is read, and each
//! other one gets a problem on its first line.

use std::path::Path;

use s2_sql::TextSpan;

use super::model::{Place, ProjectFileName, RulesProblem};
use crate::style::{ProjectFile, ProjectFileProblem, read_project_file_named};

/// The project file of a folder as it is on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFileRead {
    /// The name of the file read; `None` when the folder has none.
    pub name: Option<ProjectFileName>,
    pub text: String,
    pub file: ProjectFile,
    /// The other names that are there too, each with its one problem.
    pub not_read: Vec<NotRead>,
}

/// A second project file, which is not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotRead {
    pub name: ProjectFileName,
    pub problem: ProjectFileProblem,
}

impl ProjectFileRead {
    /// The name texts give the project file: the one read, else `dbt_s2.yml`.
    pub fn name_or_default(&self) -> ProjectFileName {
        self.name.unwrap_or(ProjectFileName::DbtS2Yml)
    }
}

/// The names of the project file that are there, in the order they are looked for.
pub fn find_project_files(dir: &Path) -> Vec<ProjectFileName> {
    ProjectFileName::ALL
        .into_iter()
        .filter(|name| dir.join(name.as_str()).is_file())
        .collect()
}

/// The project file of `dir`: no file names nothing; a file that cannot be read is a
/// problem on its first line, and names nothing.
pub fn read_project_file_in(dir: &Path) -> ProjectFileRead {
    let found = find_project_files(dir);
    let Some((first, others)) = found.split_first() else {
        return ProjectFileRead {
            name: None,
            text: String::new(),
            file: ProjectFile::default(),
            not_read: Vec::new(),
        };
    };
    let (text, mut file) = match std::fs::read_to_string(dir.join(first.as_str())) {
        Ok(text) => {
            let file = read_project_file_named(*first, &text);
            (text, file)
        }
        Err(error) => {
            let message = format!("cannot read {}: {error}", first.as_str());
            (String::new(), file_with_one_problem(*first, message))
        }
    };
    let not_read = describe_not_read(dir, *first, others);
    file.rules
        .problems
        .extend(not_read.iter().map(|other| RulesProblem {
            place: Place::ProjectFile {
                file: other.name,
                line: 1,
            },
            message: other.problem.message.clone(),
        }));
    ProjectFileRead {
        name: Some(*first),
        text,
        file,
        not_read,
    }
}

fn file_with_one_problem(name: ProjectFileName, message: String) -> ProjectFile {
    let mut file = read_project_file_named(name, "");
    file.rules.problems.push(RulesProblem {
        place: Place::ProjectFile {
            file: name,
            line: 1,
        },
        message: message.clone(),
    });
    file.problems.push(ProjectFileProblem {
        span: TextSpan::new(0, 0),
        message,
    });
    file
}

fn describe_not_read(
    dir: &Path,
    read: ProjectFileName,
    others: &[ProjectFileName],
) -> Vec<NotRead> {
    let first_line_of = |name: ProjectFileName| {
        let text = std::fs::read_to_string(dir.join(name.as_str())).unwrap_or_default();
        text.lines().next().map_or(0, str::len)
    };
    others
        .iter()
        .map(|other| NotRead {
            name: *other,
            problem: ProjectFileProblem {
                span: TextSpan::new(0, first_line_of(*other)),
                message: format!(
                    "not read: dbt S2 reads `{}` of this folder",
                    read.as_str()
                ),
            },
        })
        .collect()
}

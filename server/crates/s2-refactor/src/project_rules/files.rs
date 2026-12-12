//! The project file under its four names: the first that is there is read, and each
//! other one gets a problem on its first line.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use s2_sql::TextSpan;

use super::extends::{NotReadBecause, find_repository_boundary, read_file_inside};
use super::layers::ExtendsRoot;
use super::model::{Place, ProjectFileName, RulesProblem};
use crate::style::{
    MAX_FILE_BYTES, ProjectFile, ProjectFileProblem, is_too_big_or_deep,
    read_project_file_extending, read_project_file_named, too_big,
};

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

impl Default for ProjectFileRead {
    /// No project file.
    fn default() -> ProjectFileRead {
        ProjectFileRead {
            name: None,
            text: String::new(),
            file: ProjectFile::default(),
            not_read: Vec::new(),
        }
    }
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
        return ProjectFileRead::default();
    };
    // The file is read as `extends:` reads a file: where its links lead must be inside
    // the repository, and no more than a project file is read from it.
    let boundary = find_repository_boundary(dir);
    let read =
        read_file_inside(&boundary, dir, Path::new(first.as_str()), MAX_FILE_BYTES);
    let (text, mut file) = match read {
        Ok(text) => {
            let root = ExtendsRoot::of_project(dir);
            let file = read_project_file_extending(*first, &text, &root);
            (text, file)
        }
        Err(NotReadBecause::TooBig(path)) => {
            let size = std::fs::metadata(path)
                .map_or(MAX_FILE_BYTES as u64 + 1, |found| found.len());
            let message = too_big(first.as_str(), size as usize, MAX_FILE_BYTES);
            (String::new(), file_with_one_problem(*first, message))
        }
        Err(NotReadBecause::Leaves) => {
            let message = format!(
                "{} leaves the repository (it is a link to a file outside it), so it is not read",
                first.as_str()
            );
            (String::new(), file_with_one_problem(*first, message))
        }
        Err(NotReadBecause::Unreadable(reason)) => {
            let message = format!("cannot read {}: {reason}", first.as_str());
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
    // Only the first line is needed, and a file may be anything: read a bounded part.
    let first_line_of = |name: ProjectFileName| {
        let Ok(file) = std::fs::File::open(dir.join(name.as_str())) else {
            return 0;
        };
        let mut line = String::new();
        let mut start = BufReader::new(file.take(MAX_FILE_BYTES as u64));
        let _ = start.read_line(&mut line);
        line.trim_end_matches(['\n', '\r']).len()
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

/// The project's `name` in `dbt_project.yml` when it is a plain name, else the folder's
/// name: what the texts call the project.
pub fn read_project_name(dir: &Path) -> String {
    // Read as the project file is: inside the repository, no more than a project file, and
    // not a text whose anchors and aliases would be copied many times over.
    let boundary = find_repository_boundary(dir);
    let text =
        read_file_inside(&boundary, dir, Path::new("dbt_project.yml"), MAX_FILE_BYTES)
            .ok()
            .filter(|text| !is_too_big_or_deep(ProjectFileName::DbtS2Yml, text));
    let named = text
        .and_then(|text| dbt_yaml::from_str::<dbt_yaml::Value>(&text).ok())
        .and_then(|value| match value.get("name") {
            Some(dbt_yaml::Value::String(name, _)) => Some(name.clone()),
            _ => None,
        })
        .filter(|name| crate::names::is_plain_name(name));
    named.unwrap_or_else(|| {
        dir.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "this project".to_string())
    })
}

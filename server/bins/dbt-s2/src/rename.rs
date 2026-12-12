//! `dbt-s2 rename`: the report of a rename, proven as in the editor, and the files it
//! writes.

use crate::exit::Exit;
use std::path::{Path, PathBuf};

use miette::{IntoDiagnostic, miette};
use s2_engine::EngineProject;
use s2_graph::index_project;
use s2_lsp::refactor::{EditorFiles, EngineRenderer};
use s2_project::SourceColumns;
use s2_refactor::{
    ChangeSet, ProjectFiles, Refusal, Thing, World, apply_edits, describe_change_set,
    describe_refusal, find_column, find_thing, plan_rename,
};
use s2_sql::{LineColumn, SqlText};

use crate::atomic::write_atomically;
use crate::cli::{Cli, RenameArgs, WarehouseColumnsArg};
use crate::diagnose::find_relative_path;
use crate::source::{
    apply_kept_columns, engine_messages, find_cache_dir, prepare_engine_options,
};

pub fn run_rename(cli: &Cli, args: &RenameArgs) -> miette::Result<Exit> {
    let options = prepare_engine_options(&args.engine, &args.project)
        .messages(engine_messages(cli));
    let mut engine = EngineProject::open(options).into_diagnostic()?;
    let mut indexed =
        index_project(&mut engine, SourceColumns::Auto).into_diagnostic()?;
    if args.warehouse_columns == WarehouseColumnsArg::Kept {
        let cache_dir = find_cache_dir(&args.engine, &args.project);
        if let Some(note) = apply_kept_columns(&mut indexed, &mut engine, &cache_dir)? {
            eprintln!("{note}");
        }
    }
    let root = engine.project_dir().to_path_buf();
    let files =
        EditorFiles::new(&root, Vec::new(), engine.gather_project_folders().as_ref());
    let renderer = EngineRenderer {
        engine: &engine,
        project: &indexed,
        cancel: None,
    };
    let world = World {
        project: &indexed,
        files: &files,
        render: &renderer,
        open: None,
        unsaved: &[],
    };
    let started = std::time::Instant::now();
    let planned = find_target(&world, &root, args)?
        .and_then(|thing| plan_rename(&world, &thing, &args.new_name));
    kit_log::debug(
        "rename planned",
        &[("milliseconds", &started.elapsed().as_millis())],
    );
    let changes = match planned {
        Ok(changes) => changes,
        Err(refusal) => {
            eprintln!("{}", describe_refusal(&refusal));
            return Ok(Exit::NotDone);
        }
    };
    if !args.dry_run {
        write_changes(&files, &root, &changes)?;
    }
    sayln!("{}", describe_change_set(&changes));
    Ok(Exit::Done)
}

/// The column `<node>.<column>`, or with `--at` what stands at that place of the file.
fn find_target(
    world: &World,
    root: &Path,
    args: &RenameArgs,
) -> miette::Result<Result<Thing, Refusal>> {
    let Some(at) = args.at else {
        let Some((node, column)) = args.target.rsplit_once('.') else {
            return Err(miette!(
                "{} is no <model>.<column>; to rename what stands in a file, add --at",
                args.target
            ));
        };
        return Ok(find_column(world, node, column));
    };
    let relative = find_relative_path(root, Path::new(&args.target))?;
    let text = world
        .files
        .read_file(&relative)
        .ok_or_else(|| miette!("cannot read {}", args.target))?;
    let place = LineColumn {
        line: u64::from(at.line),
        column: u64::from(at.column),
    };
    let offset = SqlText::new(&text).byte_offset(place).ok_or_else(|| {
        miette!("{} has no place {}:{}", args.target, at.line, at.column)
    })?;
    Ok(find_thing(world, &relative, offset).map(|found| found.thing))
}

/// The edits into the files as they were read, then the new files, then the renamed
/// ones. Every file is checked before the first is written; when a write fails, what
/// was written is put back.
fn write_changes(
    files: &EditorFiles,
    root: &Path,
    changes: &ChangeSet,
) -> miette::Result<()> {
    let mut texts: Vec<(PathBuf, String, String)> = Vec::new();
    for file in changes.gather_edited_files() {
        let text = files
            .read_file(file)
            .ok_or_else(|| miette!("cannot read {}", file.display()))?;
        let edits: Vec<_> = changes
            .edits
            .iter()
            .filter(|edit| &edit.file == file)
            .cloned()
            .collect();
        let written = apply_edits(&text, &edits);
        texts.push((file.clone(), text, written));
    }
    check_targets(root, changes, &texts)?;
    let mut done = Written::default();
    for (file, text, written) in &texts {
        if let Err(error) = write_atomically(&root.join(file), written) {
            let cause = format!("cannot write {}: {error}", file.display());
            return Err(done.put_back(root, cause));
        }
        done.edited.push((file.clone(), text.clone()));
    }
    for new_file in &changes.new_files {
        if let Err(error) = write_atomically(&root.join(&new_file.path), &new_file.text)
        {
            let cause = format!("cannot write {}: {error}", new_file.path.display());
            return Err(done.put_back(root, cause));
        }
        done.created.push(new_file.path.clone());
    }
    for rename in &changes.renamed_files {
        if let Err(error) =
            std::fs::rename(root.join(&rename.from), root.join(&rename.to))
        {
            let cause = format!(
                "cannot rename {} to {}: {error}",
                rename.from.display(),
                rename.to.display()
            );
            return Err(done.put_back(root, cause));
        }
        done.renamed.push((rename.from.clone(), rename.to.clone()));
    }
    Ok(())
}

/// Every file the change writes can be written, and nothing stands where a file is
/// created or renamed to.
fn check_targets(
    root: &Path,
    changes: &ChangeSet,
    texts: &[(PathBuf, String, String)],
) -> miette::Result<()> {
    let nothing = "Nothing was written.";
    for (file, _, _) in texts {
        let opened = std::fs::OpenOptions::new()
            .append(true)
            .open(root.join(file));
        if let Err(error) = opened {
            return Err(miette!(
                "cannot write {}: {error}. {nothing}",
                file.display()
            ));
        }
    }
    let created = changes.new_files.iter().map(|new_file| &new_file.path);
    let renamed = changes.renamed_files.iter().map(|rename| &rename.to);
    for target in created.chain(renamed) {
        if std::fs::symlink_metadata(root.join(target)).is_ok() {
            return Err(miette!("{} exists already. {nothing}", target.display()));
        }
    }
    Ok(())
}

/// What a change wrote so far: edited files with the text they held, new files,
/// renames.
#[derive(Default)]
struct Written {
    edited: Vec<(PathBuf, String)>,
    created: Vec<PathBuf>,
    renamed: Vec<(PathBuf, PathBuf)>,
}

impl Written {
    /// Undoes what was written, last first, and says what could not be undone.
    fn put_back(self, root: &Path, cause: String) -> miette::Report {
        let mut kept: Vec<PathBuf> = Vec::new();
        for (from, to) in self.renamed.into_iter().rev() {
            if std::fs::rename(root.join(&to), root.join(&from)).is_err() {
                kept.push(to);
            }
        }
        for path in self.created.into_iter().rev() {
            if std::fs::remove_file(root.join(&path)).is_err() {
                kept.push(path);
            }
        }
        for (file, text) in self.edited.into_iter().rev() {
            if write_atomically(&root.join(&file), &text).is_err() {
                kept.push(file);
            }
        }
        match kept.is_empty() {
            true => miette!(
                "{cause}. What was written before was put back: nothing is changed."
            ),
            false => {
                let files: Vec<String> =
                    kept.iter().map(|file| file.display().to_string()).collect();
                miette!(
                    "{cause}. These files could not be put back and hold the new text: {}",
                    files.join(", ")
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_puts_back_what_was_written_or_names_what_holds_the_new_text() {
        let root = std::env::temp_dir()
            .join(format!("dbt-s2-put-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("models")).unwrap();
        std::fs::write(root.join("models/a.sql"), "new a").unwrap();
        std::fs::write(root.join("models/b.yml"), "new b").unwrap();
        let written = Written {
            edited: vec![
                ("models/a.sql".into(), "old a".to_string()),
                ("models/b.yml".into(), "old b".to_string()),
            ],
            ..Written::default()
        };
        let said = written.put_back(&root, "cannot write models/c.sql: no".to_string());
        assert_eq!(
            said.to_string(),
            "cannot write models/c.sql: no. What was written before was put back: nothing \
             is changed."
        );
        let read = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
        assert_eq!(
            (read("models/a.sql"), read("models/b.yml")),
            ("old a".into(), "old b".into())
        );

        // A file that is a folder now cannot be put back.
        std::fs::create_dir_all(root.join("models/gone.sql")).unwrap();
        let written = Written {
            edited: vec![
                ("models/a.sql".into(), "older a".to_string()),
                ("models/gone.sql".into(), "old gone".to_string()),
            ],
            ..Written::default()
        };
        let said = written.put_back(&root, "cannot write models/c.sql: no".to_string());
        assert_eq!(
            said.to_string(),
            "cannot write models/c.sql: no. These files could not be put back and hold the \
             new text: models/gone.sql"
        );
        assert_eq!(read("models/a.sql"), "older a");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_written_keeps_its_text_and_the_one_written_before_is_put_back()
     {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir()
            .join(format!("dbt-s2-rename-fails-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("models")).unwrap();
        std::fs::create_dir_all(root.join("closed")).unwrap();
        std::fs::write(root.join("models/a.sql"), "select 1\n").unwrap();
        std::fs::write(root.join("closed/b.sql"), "select 2\n").unwrap();
        let mut changes =
            ChangeSet::new("a rename".to_string(), s2_refactor::Proof::SameResult);
        for (file, old) in [("models/a.sql", "1"), ("closed/b.sql", "2")] {
            changes.edits.push(s2_refactor::Edit {
                file: PathBuf::from(file),
                span: s2_sql::TextSpan::new(7, 8),
                at: LineColumn { line: 1, column: 8 },
                old: old.to_string(),
                text: "3".to_string(),
                reason: None,
            });
        }
        // The file can be opened for writing, but the folder takes no new file.
        std::fs::set_permissions(
            root.join("closed"),
            std::fs::Permissions::from_mode(0o555),
        )
        .unwrap();
        let binds_this_user = std::fs::write(root.join("closed/probe"), "").is_err();
        let files = EditorFiles::new(&root, Vec::new(), None);
        let outcome = write_changes(&files, &root, &changes);
        std::fs::set_permissions(
            root.join("closed"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let read = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
        if !binds_this_user {
            return;
        }
        let said = outcome.unwrap_err().to_string();
        assert!(said.contains("nothing is changed"), "{said}");
        assert_eq!(
            read("models/a.sql"),
            "select 1\n",
            "the first file was put back"
        );
        assert_eq!(
            read("closed/b.sql"),
            "select 2\n",
            "the second was never changed"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

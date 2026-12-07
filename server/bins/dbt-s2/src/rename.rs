//! `dbt-s2 rename`: the report of a rename, proven as in the editor, and the files it
//! writes.

use std::path::Path;
use std::process::ExitCode;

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

use crate::cli::{Cli, RenameArgs, WarehouseColumnsArg};
use crate::diagnose::find_relative_path;
use crate::source::{
    apply_kept_columns, engine_messages, find_cache_dir, prepare_engine_options,
};

pub fn run_rename(cli: &Cli, args: &RenameArgs) -> miette::Result<ExitCode> {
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
            return Ok(ExitCode::from(1));
        }
    };
    if !args.dry_run {
        write_changes(&files, &root, &changes)?;
    }
    println!("{}", describe_change_set(&changes));
    Ok(ExitCode::SUCCESS)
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
/// ones.
fn write_changes(
    files: &EditorFiles,
    root: &Path,
    changes: &ChangeSet,
) -> miette::Result<()> {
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
        std::fs::write(root.join(file), apply_edits(&text, &edits))
            .map_err(|error| miette!("cannot write {}: {error}", file.display()))?;
    }
    for new_file in &changes.new_files {
        let path = root.join(&new_file.path);
        if path.exists() {
            return Err(miette!("{} exists already", new_file.path.display()));
        }
        std::fs::write(&path, &new_file.text).map_err(|error| {
            miette!("cannot write {}: {error}", new_file.path.display())
        })?;
    }
    for rename in &changes.renamed_files {
        std::fs::rename(root.join(&rename.from), root.join(&rename.to)).map_err(
            |error| {
                miette!(
                    "cannot rename {} to {}: {error}",
                    rename.from.display(),
                    rename.to.display()
                )
            },
        )?;
    }
    Ok(())
}

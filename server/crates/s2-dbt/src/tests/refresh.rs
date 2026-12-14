//! A full refresh: its command line, its title and its place in the list of runs.

use super::*;

#[test]
fn a_full_refresh_comes_last_once_and_is_said_in_the_title() {
    let full = |command| RunChoice {
        command,
        refresh: Refresh::Full,
    };
    let golden_lines = golden("commands", 1);
    let commands = [DbtCommand::BuildModel, DbtCommand::BuildWithDownstream];
    for (command, line) in commands.into_iter().zip(golden_lines.lines()) {
        let (title, shown) = line.split_once("  ").unwrap();
        assert_eq!(full(command).write_title(Some("stg_orders")), title);
        let arguments = compose_arguments(
            full(command),
            Some("stg_orders"),
            &ProjectSettings::default(),
            &[],
        )
        .unwrap();
        assert_eq!(show_command_line("dbt", &arguments), shown.trim());
    }
    let run = compose_arguments(
        full(DbtCommand::RunModel),
        Some("stg_orders"),
        &settings(),
        &strings(&["--target", "dev"]),
    )
    .unwrap();
    assert_eq!(
        show_command_line("dbt", &run),
        "dbt run --select stg_orders --profiles-dir profiles --vars '{run_date: 2024-01-01}' \
         --target dev --full-refresh"
    );
    for asked in ["-f", "--full-refresh"] {
        let arguments = compose_arguments(
            full(DbtCommand::BuildModel),
            Some("stg_orders"),
            &ProjectSettings::default(),
            &strings(&[asked]),
        )
        .unwrap();
        assert_eq!(
            arguments,
            strings(&["build", "--select", "stg_orders", asked])
        );
    }
    let refused = compose_arguments(
        full(DbtCommand::TestModel),
        Some("stg_orders"),
        &ProjectSettings::default(),
        &[],
    );
    assert_eq!(refused.unwrap_err(), golden("commands", 2));
    assert_eq!(
        RunChoice::from(DbtCommand::BuildModel).write_title(Some("stg_orders")),
        "Build Model stg_orders"
    );
    assert_eq!(
        full(DbtCommand::BuildProject).write_title(None),
        "Build Project (full refresh)"
    );
}

#[test]
fn the_list_of_runs_keeps_a_full_refresh_and_runs_it_again() {
    let folder =
        std::env::temp_dir().join(format!("s2-dbt-refresh-{}", std::process::id()));
    let path = folder.join(RUNS_FILE);
    let ended = time("2026-12-06T14:02:00+01:00");
    let full = RunEntry::new(
        RunChoice {
            command: DbtCommand::BuildWithDownstream,
            refresh: Refresh::Full,
        },
        Some("stg_orders".to_string()),
        None,
        "built".to_string(),
        ended,
    );
    let normal = RunEntry::new(
        DbtCommand::RunModel,
        Some("stg_orders".to_string()),
        None,
        "built".to_string(),
        ended,
    );
    assert_eq!(
        full.label(),
        "Build with Downstream stg_orders (full refresh)"
    );
    assert_eq!(
        full.command_line,
        "dbt build --select stg_orders+ --full-refresh"
    );
    write_runs(&path, &[full.clone(), normal.clone()]).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    let runs = read_runs(&path);
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(written.matches("\"refresh\"").count(), 1, "{written}");
    assert_eq!(runs, [full, normal]);
    assert_eq!(runs[0].choice().refresh, Refresh::Full);
    assert_eq!(runs[1].choice().refresh, Refresh::Normal);
}

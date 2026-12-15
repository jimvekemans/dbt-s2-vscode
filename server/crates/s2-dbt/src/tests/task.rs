//! The command lines of the project tasks (clean, the docs site, the warehouse cleanup),
//! the targets a clean removes, and what the cleanup asks and refuses.

use super::*;

fn compose_task(task: ProjectTask, settings: &ProjectSettings) -> String {
    compose_cleanup(task, settings, &Cleanup::default())
}

fn compose_cleanup(
    task: ProjectTask,
    settings: &ProjectSettings,
    cleanup: &Cleanup,
) -> String {
    let request = TaskRequest {
        task,
        settings,
        docs_port: DocsPort::default(),
        cleanup,
    };
    show_command_line("dbt", &compose_task_arguments(&request))
}

#[test]
fn every_project_command_line_is_the_golden() {
    let golden_lines = golden("project commands", 0);
    let lines: Vec<&str> = golden_lines.lines().collect();
    assert_eq!(lines.len(), ProjectTask::ALL.len());
    for (task, line) in ProjectTask::ALL.into_iter().zip(lines) {
        let (title, shown) = line.split_once("  ").unwrap();
        assert_eq!(task.title(), title);
        assert_eq!(
            compose_task(task, &ProjectSettings::default()),
            shown.trim()
        );
    }
}

#[test]
fn a_project_command_takes_the_settings_after_its_words() {
    assert_eq!(
        compose_task(ProjectTask::DocsGenerate, &settings()),
        golden("project commands", 1)
    );
}

#[test]
fn the_docs_server_listens_on_the_port_asked_on_this_machine_only() {
    let request = TaskRequest {
        task: ProjectTask::DocsServe,
        settings: &ProjectSettings::default(),
        docs_port: DocsPort(9001),
        cleanup: &Cleanup::default(),
    };
    assert_eq!(
        compose_task_arguments(&request),
        strings(&[
            "docs",
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            "9001",
            "--no-open"
        ])
    );
    assert_eq!(write_docs_url(DocsPort(9001)), "http://127.0.0.1:9001/");
}

#[test]
fn clean_targets_are_read_as_a_block_and_in_brackets() {
    let named = |names: &[&str]| CleanTargets::Named(strings(names));
    let block = "name: shop\nclean-targets:\n  - \"target\"\n  - dbt_packages # ours\n\nmodel-paths: [models]\n";
    assert_eq!(
        read_clean_targets(block),
        named(&["target", "dbt_packages"])
    );
    let brackets = "clean-targets: ['target', \"dbt_packages\"]  # both\n";
    assert_eq!(
        read_clean_targets(brackets),
        named(&["target", "dbt_packages"])
    );
    let dash_at_the_key = "clean-targets:\n- target\nname: shop\n";
    assert_eq!(read_clean_targets(dash_at_the_key), named(&["target"]));
}

#[test]
fn clean_targets_dbt_alone_can_read_are_not_guessed() {
    for text in [
        "name: shop\n",
        "clean-targets: []\n",
        "clean-targets:\nname: shop\n",
        "clean-targets:\n  - \"{{ env_var('OUT') }}\"\n",
        "clean-targets: \"{{ var('folders') }}\"\n",
        "models:\n  clean-targets:\n    - target\n",
        "clean-targets:\n  - \"tar\u{1b}[31mget\"\n",
    ] {
        assert_eq!(read_clean_targets(text), CleanTargets::Unread, "{text:?}");
    }
}

#[test]
fn the_clean_question_names_what_goes() {
    let named = |names: &[&str]| CleanTargets::Named(strings(names));
    let two = write_clean_question("shop", &named(&["target", "dbt_packages"]));
    assert_eq!(two, golden("project commands", 2));
    let counted = golden("project commands", 3);
    let mut counted = counted.lines();
    assert_eq!(
        write_clean_question("shop", &named(&["target"])),
        counted.next().unwrap()
    );
    assert_eq!(
        write_clean_question("shop", &named(&["a", "b", "c", "d", "e", "f"])),
        counted.next().unwrap()
    );
    for unread in [CleanTargets::Unread, named(&[])] {
        assert_eq!(
            write_clean_question("shop", &unread),
            golden("project commands", 4)
        );
    }
}

#[test]
fn the_cleanup_passes_the_macro_the_grace_period_and_the_settings() {
    let cleanup = Cleanup {
        macro_name: "drop_my_tables".to_string(),
        grace_days: 0,
    };
    let lines = golden("warehouse cleanup", 0);
    let mut lines = lines.lines();
    assert_eq!(
        compose_cleanup(ProjectTask::CleanUpWarehouse, &settings(), &cleanup),
        lines.next().unwrap()
    );
    let request = TaskRequest {
        task: ProjectTask::CleanUpWarehouse,
        settings: &ProjectSettings::default(),
        docs_port: DocsPort::default(),
        cleanup: &Cleanup::default(),
    };
    assert_eq!(
        compose_task_arguments(&request),
        strings(&[
            "run-operation",
            "cleanup_user_models",
            "--args",
            "{keep_younger_than_days: 7}"
        ]),
        "the period is one argument, and the macro's other parameters keep their defaults"
    );
    assert_eq!(lines.next(), None);
}

#[test]
fn the_cleanup_settings_are_read_with_their_defaults_and_limits() {
    assert_eq!(read_cleanup(None, None), Ok(Cleanup::default()));
    assert_eq!(read_cleanup(Some("  "), Some(30)).unwrap().grace_days, 30);
    assert_eq!(
        read_cleanup(Some(" _drop2 "), Some(u32::MAX)),
        Ok(Cleanup {
            macro_name: "_drop2".to_string(),
            grace_days: MOST_GRACE_DAYS,
        })
    );
    for name in [
        "--help",
        "2drop",
        "pkg.drop",
        "drop me",
        "drop;x",
        "dröp",
        &"a".repeat(201),
    ] {
        assert_eq!(
            read_cleanup(Some(name), None),
            Err(CleanupRefusal::NotAMacroName),
            "{name}"
        );
    }
}

#[test]
fn the_cleanup_macro_must_take_the_grace_period() {
    let header = strings(&["dry_run=false", " keep_younger_than_days = 0"]);
    assert_eq!(check_cleanup_macro(Some(&header)), Ok(()));
    assert_eq!(
        check_cleanup_macro(Some(&strings(&["KEEP_YOUNGER_THAN_DAYS"]))),
        Ok(())
    );
    assert_eq!(
        check_cleanup_macro(Some(&strings(&["days=7"]))),
        Err(CleanupRefusal::NoGraceParameter)
    );
    assert_eq!(
        check_cleanup_macro(Some(&[])),
        Err(CleanupRefusal::NoGraceParameter)
    );
    assert_eq!(check_cleanup_macro(None), Err(CleanupRefusal::NoSuchMacro));
}

#[test]
fn the_cleanup_question_names_the_macro_the_target_and_the_days() {
    let blocks = golden_blocks("warehouse cleanup");
    let ask = |target: Option<&str>, days: u32| {
        let cleanup = Cleanup {
            grace_days: days,
            ..Cleanup::default()
        };
        let (question, detail) = write_cleanup_question("shop", target, &cleanup);
        format!("{question}\n{detail}")
    };
    assert_eq!(ask(Some("dev"), 7), blocks[1]);
    let mut kept = blocks[2].lines();
    for (target, days) in [(None, 1), (Some("dev"), 0)] {
        let (question, detail) = ask(target, days).split_once('\n').map_or_else(
            || panic!("two lines"),
            |(question, detail)| (question.to_string(), detail.to_string()),
        );
        assert_eq!(question, kept.next().unwrap());
        let clause = kept.next().unwrap();
        assert!(detail.contains(clause), "{detail} lacks {clause}");
    }
}

#[test]
fn the_cleanup_says_why_it_does_not_run() {
    let refusals = golden("warehouse cleanup", 3);
    let said: Vec<String> = [
        CleanupRefusal::NoSuchMacro,
        CleanupRefusal::NoGraceParameter,
        CleanupRefusal::NotRead,
        CleanupRefusal::NotAMacroName,
    ]
    .iter()
    .map(|refusal| write_cleanup_refusal("shop", "cleanup_user_models", refusal))
    .collect();
    assert_eq!(said.join("\n"), refusals);
}

#[test]
fn the_macro_dbt_s2_writes_drops_only_what_the_account_made_under_a_prefix() {
    let text = write_cleanup_macro("drop_my_tables");
    for guard in [
        // The creator: the session's account, never another one's table with the prefix.
        "and create_user = '",
        "locate('@', reverse(current_user()))",
        // The prefix, compared whole: `like` would read its `_` as any character.
        "and left(table_name, {{ mine | length }}) = '{{ mine }}'",
        // `schema: none` is empty under dbt Fusion and the word under dbt-core.
        r#"set prefix = "" if written | lower in ["none", "null"] else written"#,
        "{% macro drop_my_tables(keep_younger_than_days=7, dry_run=false) %}",
    ] {
        assert!(text.contains(guard), "the macro lacks {guard}");
    }
    assert!(!text.contains(" like "), "no pattern match on names");
}

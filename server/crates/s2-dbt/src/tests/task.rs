//! The command lines of the project tasks (clean, the docs site), and the targets a clean
//! removes.

use super::*;

fn compose_task(task: ProjectTask, settings: &ProjectSettings) -> String {
    let request = TaskRequest {
        task,
        settings,
        docs_port: DocsPort::default(),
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

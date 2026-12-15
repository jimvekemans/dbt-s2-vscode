//! The command lines, the outcomes and the kept runs of `dbt_runs`.

use super::*;
use crate::protocol::InitializationOptions;
use crate::protocol::{ProjectTaskKind, ProjectTaskLine, ProjectTaskParams};

#[test]
fn while_the_project_is_read_only_a_sql_file_is_named_by_its_stem() {
    let named = |uri: &str| name_model_of(None, uri);
    assert_eq!(
        named("file:///shop/models/orders.sql"),
        Ok("orders".to_string())
    );
    for uri in [
        "file:///shop/models/schema.yml",
        "file:///shop/docs/readme.md",
        "file:///shop/macros/Makefile",
    ] {
        assert_eq!(named(uri), Err(DbtRunError::NotAModel), "{uri}");
    }
}

fn running() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/edit/running")
}

fn make_state(cache: &Path) -> DbtRunState {
    let shop = running().join("shop").canonicalize().unwrap();
    let options = ServerOptions::from_initialization(InitializationOptions {
        project_dir: shop.display().to_string(),
        ..InitializationOptions::default()
    });
    let mut state = DbtRunState::new(&options, shop, cache);
    state.environment = DbtEnvironment::default();
    state
}

fn make_cache(name: &str) -> PathBuf {
    let cache =
        std::env::temp_dir().join(format!("s2-lsp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    std::fs::create_dir_all(&cache).unwrap();
    cache
}

fn end_params(command: DbtCommandKind, case: &str) -> DbtRunEndedParams {
    DbtRunEndedParams {
        command,
        model: None,
        selection: None,
        refresh: None,
        target_path: running().join(case).display().to_string(),
        started: "2026-12-06T11:00:00Z".to_string(),
        ended: "2026-12-06T13:02:00Z".to_string(),
        exit_code: 1,
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn a_flag_value_is_found_apart_attached_and_after_a_short_flag() {
    let find =
        |arguments: &[&str]| find_flag_value(&strings(arguments), &["--target", "-t"]);
    assert_eq!(find(&["-t", "a"]).as_deref(), Some("a"));
    assert_eq!(find(&["--target=b"]).as_deref(), Some("b"));
    assert_eq!(find(&["-tc"]).as_deref(), Some("c"));
    assert_eq!(find(&["-t", "a", "-td"]).as_deref(), Some("d"));
    assert_eq!(find(&["--target-path", "x", "--threads", "4"]), None);
}

fn ask_question(
    state: &DbtRunState,
    profile_target: Option<&str>,
    build_args: &[&str],
) -> String {
    let params = DbtCommandParams {
        command: DbtCommandKind::BuildProject,
        uri: None,
        model: None,
        build_args: strings(build_args),
        refresh: None,
    };
    let line = state
        .compose(None, profile_target.map(str::to_string), params)
        .unwrap();
    line.question.unwrap()
}

fn make_profiles(cache: &Path, folder: &str, target: &str) -> PathBuf {
    let dir = cache.join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!("live_shop:\n  target: {target}\n  outputs: {{}}\n");
    std::fs::write(dir.join("profiles.yml"), text).unwrap();
    dir
}

#[test]
fn the_target_path_of_the_project_file_is_where_run_results_are_read() {
    let cache = make_cache("target-path");
    let mut state = make_state(&cache);
    state.root = cache.clone();
    let find = |state: &DbtRunState, arguments: &[&str]| {
        let arguments: Vec<String> = arguments
            .iter()
            .map(|argument| argument.to_string())
            .collect();
        state.find_target_path(&arguments)
    };
    let under = |name: &str| cache.join(name).display().to_string();
    assert_eq!(find(&state, &[]), under("target"), "no project file");
    std::fs::write(
        cache.join("dbt_project.yml"),
        "name: shop\ntarget-path: \"build\"  # where dbt writes\n",
    )
    .unwrap();
    assert_eq!(find(&state, &[]), under("build"));
    // The flag, then the variable, win over the file, as in dbt.
    state.environment.target_path = Some("from_env".to_string());
    assert_eq!(find(&state, &[]), under("from_env"));
    assert_eq!(find(&state, &["--target-path", "flag"]), under("flag"));
    // What only Jinja can say is left to dbt: the default stays.
    state.environment.target_path = None;
    std::fs::write(
        cache.join("dbt_project.yml"),
        "target-path: \"{{ env_var('X') }}\"\n",
    )
    .unwrap();
    assert_eq!(find(&state, &[]), under("target"));
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn the_question_names_the_target_the_build_uses() {
    let cache = make_cache("question-target");
    let mut state = make_state(&cache);
    let ask = |state: &DbtRunState, live: Option<&str>, args: &[&str]| {
        ask_question(state, live, args)
    };
    let named =
        |target: &str| format!("Build every model of shop with target {target}?");
    assert_eq!(ask(&state, None, &[]), named("default"));
    assert_eq!(ask(&state, Some("live"), &[]), named("live"));
    state.environment.target = Some("from_env".to_string());
    assert_eq!(ask(&state, Some("live"), &[]), named("from_env"));
    assert_eq!(ask(&state, None, &["-tdev"]), named("dev"));
    assert_eq!(
        ask(&state, None, &["--target", "flagged"]),
        named("flagged")
    );
    state.target = Some("setting".to_string());
    assert_eq!(ask(&state, None, &[]), named("setting"));
    let _ = std::fs::remove_dir_all(&cache);
}

fn compose_task(state: &DbtRunState, task: ProjectTaskKind) -> ProjectTaskLine {
    let params = ProjectTaskParams {
        task,
        docs_port: Some(9001),
        cleanup_macro: None,
        grace_days: None,
    };
    state.compose_task(None, None, params)
}

/// The cleanup's line, as the project's macros say: `parameters` of the macro, `None`
/// for none, and no lookup at all while the project is not read.
fn compose_cleanup(
    state: &DbtRunState,
    lookup: Option<tasks::MacroLookup>,
    macro_name: Option<&str>,
) -> ProjectTaskLine {
    let params = ProjectTaskParams {
        task: ProjectTaskKind::CleanUpWarehouse,
        docs_port: None,
        cleanup_macro: macro_name.map(str::to_string),
        grace_days: Some(14),
    };
    let mut line = state.compose_task(None, None, params.clone());
    let ask = tasks::CleanupAsk {
        lookup,
        profile_target: Some("live".to_string()),
        cleanup: s2_dbt::read_cleanup(
            params.cleanup_macro.as_deref(),
            params.grace_days,
        ),
    };
    line.question = None;
    line.refusal = None;
    state.prepare_cleanup(&mut line, ask);
    line
}

fn lookup(parameters: Option<&[&str]>) -> tasks::MacroLookup {
    tasks::MacroLookup {
        parameters: parameters.map(strings),
        folder: PathBuf::from("macros"),
    }
}

#[test]
fn the_cleanup_asks_with_the_target_the_macro_and_the_days() {
    let cache = make_cache("task-cleanup");
    let mut state = make_state(&cache);
    state.target = Some("dev".to_string());
    let header = ["keep_younger_than_days=0", "dry_run=false"];
    let line = compose_cleanup(&state, Some(lookup(Some(&header))), None);
    assert_eq!(line.title, "Clean Up Warehouse");
    assert_eq!(
        line.command_line,
        "dbt run-operation cleanup_user_models --args '{keep_younger_than_days: 14}' --target dev"
    );
    assert_eq!(
        line.question.as_deref(),
        Some("Run cleanup_user_models of shop on target dev?")
    );
    let detail = line.detail.expect("a detail under the question");
    assert!(detail.contains("keep_younger_than_days: 14"), "{detail}");
    assert_eq!((line.refusal, line.new_macro), (None, None));
    // Without a target setting the question names the one live mode found.
    state.target = None;
    let line = compose_cleanup(&state, Some(lookup(Some(&header))), None);
    assert_eq!(
        line.question.as_deref(),
        Some("Run cleanup_user_models of shop on target live?")
    );
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn the_cleanup_refuses_what_it_cannot_pass_or_see() {
    let cache = make_cache("task-cleanup-refused");
    let state = make_state(&cache);
    let refused = |line: ProjectTaskLine| {
        assert_eq!((&line.question, &line.new_macro), (&None, &None));
        line.refusal.expect("a refusal")
    };
    let not_read = refused(compose_cleanup(&state, None, None));
    assert!(
        not_read.starts_with("dbt S2 is still reading shop."),
        "{not_read}"
    );
    let no_days = refused(compose_cleanup(&state, Some(lookup(Some(&["days"]))), None));
    assert!(
        no_days
            .starts_with("cleanup_user_models of shop takes no keep_younger_than_days"),
        "{no_days}"
    );
    let flag = refused(compose_cleanup(&state, Some(lookup(None)), Some("--help")));
    assert!(
        flag.starts_with("dbtS2.cleanup.macro holds no macro name"),
        "{flag}"
    );
    // The command line never takes a name that is not plain.
    let line = compose_cleanup(&state, Some(lookup(None)), Some("--help"));
    assert!(!line.arguments.iter().any(|argument| argument == "--help"));
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn a_project_without_the_macro_is_offered_a_new_file_under_its_macro_folder() {
    let cache = make_cache("task-cleanup-offer");
    let state = make_state(&cache);
    let mut found = lookup(None);
    found.folder = PathBuf::from("dbt_macros");
    let line = compose_cleanup(&state, Some(found), Some("drop_my_tables"));
    assert_eq!((line.question, line.refusal), (None, None));
    let offer = line.new_macro.expect("an offer");
    assert_eq!(offer.shown, "dbt_macros/utils/drop_my_tables.sql");
    assert_eq!(
        Path::new(&offer.path),
        state.root.join("dbt_macros/utils/drop_my_tables.sql")
    );
    assert_eq!(
        offer.question,
        "shop defines no macro drop_my_tables. Create it in dbt_macros/utils/drop_my_tables.sql?"
    );
    assert!(
        offer
            .detail
            .contains("; what was built in the last 14 days stays."),
        "{}",
        offer.detail
    );
    assert!(offer.text.contains(
        "{% macro drop_my_tables(keep_younger_than_days=7, dry_run=false) %}"
    ));
    assert!(!offer.text.contains("cleanup_user_models"));
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn a_clean_asks_first_and_the_other_project_commands_do_not() {
    let cache = make_cache("task-clean");
    let mut state = make_state(&cache);
    state.target = Some("dev".to_string());
    let clean = compose_task(&state, ProjectTaskKind::CleanProject);
    assert_eq!(clean.title, "Clean Project");
    assert_eq!(clean.command_line, "dbt clean --target dev");
    assert_eq!(clean.project, "shop");
    let question = clean.question.expect("a clean asks");
    assert!(question.starts_with("Run dbt clean on shop?"), "{question}");
    assert_eq!(clean.url, None);
    let generate = compose_task(&state, ProjectTaskKind::GenerateDocs);
    assert_eq!(generate.command_line, "dbt docs generate --target dev");
    assert_eq!(generate.question, None);
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn open_docs_says_where_the_site_answers_and_whether_it_was_generated() {
    let cache = make_cache("task-docs");
    let state = make_state(&cache);
    let serve = compose_task(&state, ProjectTaskKind::OpenDocs);
    assert_eq!(
        serve.arguments,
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
    assert_eq!(serve.url.as_deref(), Some("http://127.0.0.1:9001/"));
    assert_eq!(serve.question, None);
    assert!(!serve.docs_generated, "the fixture holds no docs index");
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn the_question_reads_the_profile_where_dbt_does() {
    let cache = make_cache("question-profile");
    let from_env = make_profiles(&cache, "env", "env_default");
    let from_flag = make_profiles(&cache, "flag", "flag_default");
    let mut state = make_state(&cache);
    let named =
        |target: &str| format!("Build every model of shop with target {target}?");
    state.environment.profiles_dir = Some(from_env.clone());
    assert_eq!(
        ask_question(&state, Some("live"), &[]),
        named("env_default")
    );
    let flag = ["--profiles-dir", from_flag.to_str().unwrap()];
    assert_eq!(
        ask_question(&state, Some("live"), &flag),
        named("flag_default")
    );
    state.environment.target = Some("from_env".to_string());
    assert_eq!(ask_question(&state, None, &[]), named("from_env"));
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn a_run_whose_files_cannot_be_kept_still_gives_its_message_and_problems() {
    let cache = make_cache("unkept");
    for file in [s2_dbt::RUNS_FILE, s2_dbt::OUTCOMES_FILE] {
        std::fs::create_dir_all(cache.join(file)).unwrap();
    }
    let mut state = make_state(&cache);
    let ended = state
        .end_run(None, end_params(DbtCommandKind::RunModel, "refused"))
        .unwrap();
    assert_eq!(
        ended.ended.message.as_deref(),
        Some("dbt run: 1 model failed, 1 skipped. See Problems.")
    );
    assert_eq!(ended.unkept.len(), 2, "{:?}", ended.unkept);
    assert_eq!(ended.touched.len(), 1);
    let uri = ended.touched.first().unwrap();
    assert_eq!(state.problems_of(uri).len(), 1);
    let _ = std::fs::remove_dir_all(&cache);
}
#[test]
fn a_kept_run_holds_no_vars_and_no_build_arguments() {
    let cache = make_cache("kept-line");
    let mut state = make_state(&cache);
    // What an older extension sends along: the whole line, with what must not be kept.
    let params: DbtRunEndedParams = serde_json::from_value(serde_json::json!({
        "command": "runModel",
        "model": "broken_orders",
        "commandLine": "dbt run --select broken_orders --target prod --vars '{\"token\": \"s3cret\"}' --defer --state /home/me/prod",
        "targetPath": running().join("refused").display().to_string(),
        "started": "2026-12-06T11:00:00Z",
        "ended": "2026-12-06T13:02:00Z",
        "exitCode": 1,
    }))
    .unwrap();
    state.end_run(None, params).unwrap();
    let kept = std::fs::read_to_string(cache.join(s2_dbt::RUNS_FILE)).unwrap();
    for left_out in [
        "s3cret", "--vars", "--target", "prod", "--defer", "/home/me",
    ] {
        assert!(!kept.contains(left_out), "{left_out} in {kept}");
    }
    let rows = state.list_runs().runs;
    assert_eq!(rows[0].detail, "dbt run --select broken_orders");
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn an_older_list_is_shown_reduced_and_rewritten_without_its_full_lines() {
    let cache = make_cache("older-list");
    let older = r#"[{"command": "buildWithUpstream", "model": "stg_orders",
        "commandLine": "dbt build --select +stg_orders --vars '{\"token\": \"s3cret\"}'",
        "summary": "built", "ended": "2026-12-06T13:00:00+00:00"}]"#;
    std::fs::write(cache.join(s2_dbt::RUNS_FILE), older).unwrap();
    let mut state = make_state(&cache);
    assert_eq!(
        state.list_runs().runs[0].detail,
        "dbt build --select +stg_orders"
    );
    let mut params = end_params(DbtCommandKind::RunModel, "refused");
    params.model = Some("broken_orders".to_string());
    state.end_run(None, params).unwrap();
    let kept = std::fs::read_to_string(cache.join(s2_dbt::RUNS_FILE)).unwrap();
    assert!(
        !kept.contains("s3cret") && !kept.contains("--vars"),
        "{kept}"
    );
    let rows = state.list_runs().runs;
    let details: Vec<&str> = rows.iter().map(|row| row.detail.as_str()).collect();
    assert_eq!(
        details,
        [
            "dbt run --select broken_orders",
            "dbt build --select +stg_orders"
        ]
    );
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn a_full_refresh_is_composed_titled_and_kept_for_run_again() {
    let cache = make_cache("full-refresh");
    let mut state = make_state(&cache);
    let params = DbtCommandParams {
        command: DbtCommandKind::BuildWithDownstream,
        uri: None,
        model: Some("stg_orders".to_string()),
        build_args: Vec::new(),
        refresh: Some(DbtRefresh::Full),
    };
    let line = state.compose(None, None, params.clone()).unwrap();
    assert_eq!(
        line.title,
        "Build with Downstream stg_orders (full refresh)"
    );
    assert_eq!(
        line.arguments.last().map(String::as_str),
        Some("--full-refresh")
    );
    let test = DbtCommandParams {
        command: DbtCommandKind::TestModel,
        ..params
    };
    assert!(state.compose(None, None, test).is_err());
    let mut ended = end_params(DbtCommandKind::BuildWithDownstream, "refused");
    ended.model = Some("stg_orders".to_string());
    ended.refresh = Some(DbtRefresh::Full);
    state.end_run(None, ended).unwrap();
    let mut normal = end_params(DbtCommandKind::RunModel, "refused");
    normal.model = Some("broken_orders".to_string());
    state.end_run(None, normal).unwrap();
    let rows = state.list_runs().runs;
    let refreshes: Vec<DbtRefresh> = rows.iter().map(|row| row.refresh).collect();
    assert_eq!(refreshes, [DbtRefresh::Normal, DbtRefresh::Full]);
    assert_eq!(
        rows[1].label,
        "Build with Downstream stg_orders (full refresh)"
    );
    assert_eq!(
        rows[1].detail,
        "dbt build --select stg_orders+ --full-refresh"
    );
    let _ = std::fs::remove_dir_all(&cache);
}

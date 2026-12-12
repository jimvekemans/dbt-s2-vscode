//! The house style beyond the four values: the presets, and `extends:` with its limits.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json, json};

use crate::project_rules::{
    ExtendsError, ExtendsOrigin, Place, PlaceKind, PresetName, ProjectFileName,
    ProjectRule, RuleState, RulesInForce, read_project_file_in, resolve_extends,
};
use crate::style::{
    CastPreference, CommaPreference, CustomRuleId, NotEqualSpelling, read_project_file,
};
use crate::{StyleRule, UnionPreference};

pub(super) fn style(rule: StyleRule) -> ProjectRule {
    ProjectRule::Style(rule)
}

pub(super) fn id(name: &str) -> CustomRuleId {
    CustomRuleId::parse(name).unwrap()
}

pub(super) fn object(value: Json) -> Map<String, Json> {
    match value {
        Json::Object(map) => map,
        _ => Map::new(),
    }
}

/// A folder of its own under the system's temporary folder, empty.
pub(super) fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("s2-refactor-house-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(&dir).unwrap()
}

pub(super) fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A repository with a project in its `project` folder; the folder is returned.
pub(super) fn repository(name: &str) -> (PathBuf, PathBuf) {
    let root = scratch(name);
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let project = repo.join("project");
    std::fs::create_dir_all(&project).unwrap();
    (root, project)
}

#[test]
fn each_builtin_preset_produces_valid_rules_and_settings() {
    for preset in PresetName::ALL {
        let rules = preset.rules();
        assert_eq!(rules.problems, [], "{}", preset.id());
        assert_eq!(rules.kind, PlaceKind::Preset(preset));
        // The same text, read as a project file, says the same.
        let as_file = read_project_file(&preset.text());
        assert_eq!(as_file.problems, [], "{}", preset.id());
        assert_eq!(as_file.rules.states.len(), rules.states.len());
    }
    let built_in = RulesInForce::built_in();
    let with = |preset: PresetName| built_in.clone().then(&preset.rules()).finalize();

    let singlestore = with(PresetName::SingleStore);
    assert_eq!(
        singlestore.settings(),
        built_in.settings(),
        "today's defaults"
    );
    for rule in ProjectRule::all() {
        assert_eq!(
            singlestore.state_of(rule),
            built_in.state_of(rule),
            "{}",
            rule.id()
        );
    }

    let dbt_labs = with(PresetName::DbtLabs);
    assert_eq!(dbt_labs.style_state(StyleRule::KeywordCase), RuleState::On);
    assert_eq!(
        dbt_labs.settings().sql_case.keywords,
        crate::CasePreference::Lower
    );
    assert_eq!(dbt_labs.settings().layout.commas, CommaPreference::Trailing);
    assert_eq!(
        dbt_labs.settings().union_distinct,
        Some(UnionPreference::All)
    );
    assert_eq!(dbt_labs.settings().final_cte, "final");

    let ansi = with(PresetName::AnsiSql);
    assert_eq!(ansi.settings().not_equal, NotEqualSpelling::AngleBrackets);
    assert_eq!(ansi.settings().cast_style, CastPreference::Function);

    let minimal = with(PresetName::Minimal);
    for rule in StyleRule::ALL {
        let wording = rule.kind() == crate::RuleKind::Wording;
        assert_eq!(
            minimal.style_state(rule) == RuleState::Off,
            wording,
            "{}",
            rule.id()
        );
    }
    assert_eq!(minimal.style_state(StyleRule::ImportsFirst), RuleState::On);
}

#[test]
fn extends_layers_presets_and_relative_files_before_project_file() {
    let (root, project) = repository("layers");
    write(
        &project,
        "dbt_s2.yml",
        "extends:\n  - dbt-labs\n  - ./config/team.yml\nrules:\n  keyword-case: off\nstyle:\n  not_equal: \"<>\"\n",
    );
    write(
        &project,
        "config/team.yml",
        "extends: [./base.yml]\nrules:\n  alias-as: off\n  order-direction: on\nstyle:\n  final_cte: team_final\n  count_star: one\n  layout:\n    commas: leading\n",
    );
    write(
        &project,
        "config/base.yml",
        "style:\n  final_cte: base_final\n  coalesce: ifnull\n",
    );
    let read = read_project_file_in(&project);
    assert_eq!(read.file.problems, []);
    let in_force = RulesInForce::built_in().then(&read.file.rules).finalize();
    assert_eq!(in_force.problems(), []);

    // The project file wins over a preset, a later entry over an earlier one, a file
    // over the file it extends.
    assert_eq!(in_force.style_state(StyleRule::KeywordCase), RuleState::Off);
    assert_eq!(
        in_force.rule(style(StyleRule::KeywordCase)).place(),
        Place::ProjectFile {
            file: ProjectFileName::DbtS2Yml,
            line: 5
        }
    );
    assert_eq!(in_force.style_state(StyleRule::AliasAs), RuleState::Off);
    assert_eq!(
        in_force.rule(style(StyleRule::AliasAs)).place(),
        Place::Extended { file: 2, line: 3 },
        "base.yml is the first file that was read, team.yml the second"
    );
    assert_eq!(
        in_force.style_state(StyleRule::OrderDirection),
        RuleState::On
    );
    let settings = in_force.settings();
    assert_eq!(
        settings.sql_case.keywords,
        crate::CasePreference::Lower,
        "the preset"
    );
    assert_eq!(
        settings.layout.commas,
        CommaPreference::Leading,
        "the file over the preset"
    );
    assert_eq!(settings.final_cte, "team_final");
    assert_eq!(settings.coalesce, crate::NullDefaultFunction::Ifnull);
    assert_eq!(settings.not_equal, NotEqualSpelling::AngleBrackets);
    assert_eq!(settings.count_star, crate::CountStarStyle::One);
    assert_eq!(
        in_force
            .rule(style(StyleRule::KeywordCase))
            .overruled()
            .iter()
            .map(|said| said.place)
            .collect::<Vec<_>>(),
        [],
        "what a file overrules within its own chain is not listed as another place"
    );

    // Every file that was read is watched; so is one that is not there yet.
    let watched = in_force.watched_files();
    assert!(
        watched.contains(&project.join("config/team.yml")),
        "{watched:?}"
    );
    assert!(
        watched.contains(&project.join("config/base.yml")),
        "{watched:?}"
    );
    let named: Vec<String> = in_force
        .extended()
        .iter()
        .map(|by| by.entry.clone())
        .collect();
    assert_eq!(named, ["dbt-labs", "./base.yml", "./config/team.yml"]);

    // The user's settings may name an absolute path, and the project's folder is
    // where a relative one is read from.
    write(&root, "mine.yml", "style:\n  join_type: implicit\n");
    let user = object(json!({
        "dbtS2.style.extends": [root.join("mine.yml").to_string_lossy(), "minimal"]
    }));
    let place = crate::read_settings_scope_in(
        &user,
        PlaceKind::UserSettings,
        &crate::ExtendsRoot::of_project(&project),
    );
    assert_eq!(place.problems, []);
    let user_only = RulesInForce::built_in().then(&place).finalize();
    assert_eq!(
        user_only.settings().join_type,
        crate::JoinKeywordStyle::Implicit
    );
    assert_eq!(
        user_only.style_state(StyleRule::AliasAs),
        RuleState::Off,
        "minimal"
    );
    // A file in the repository cannot do the same: it is a project file's `extends`.
    write(
        &project,
        "dbt_s2.yml",
        &format!("extends: ['{}']\n", root.join("mine.yml").display()),
    );
    let refused = read_project_file_in(&project);
    assert_eq!(
        refused.file.problems.len(),
        1,
        "{:?}",
        refused.file.problems
    );
    assert!(refused.file.problems[0].message.contains("absolute path"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn extends_rejects_absolute_path_boundary_escape_cycle_and_excessive_depth() {
    let (root, project) = repository("rejects");
    write(&root, "outside/secret.yml", "style:\n  final_cte: leaked\n");
    write(&project, "ok.yml", "style:\n  final_cte: kept\n");
    write(&project, "a.yml", "extends: [./b.yml]\n");
    write(&project, "b.yml", "extends: [./a.yml]\n");
    for number in 1..=10 {
        let next = format!("extends: [./d{}.yml]\n", number + 1);
        write(&project, &format!("d{number}.yml"), &next);
    }
    for number in 0..17 {
        write(&project, &format!("f{number}.yml"), "rules: {}\n");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("outside"), project.join("link")).unwrap();
    let boundary = root.join("repo");
    let resolve = |entries: &[&str]| {
        let entries: Vec<String> = entries.iter().map(|e| e.to_string()).collect();
        resolve_extends(&entries, &project, &boundary, ExtendsOrigin::ProjectFile)
    };
    let error_of = |entry: &str| {
        let resolved = resolve(&[entry]);
        assert!(resolved.layers.is_empty(), "{entry}: {:?}", resolved.layers);
        resolved
            .problems
            .into_iter()
            .next()
            .map(|problem| problem.error)
    };

    for entry in [
        "/etc/hosts.yml",
        "~/style.yml",
        "https://example.com/style.yml",
    ] {
        assert!(
            matches!(error_of(entry), Some(ExtendsError::AbsolutePath { .. })),
            "{entry}"
        );
    }
    assert!(matches!(
        error_of("./style.txt"),
        Some(ExtendsError::UnknownEntry { .. })
    ));
    assert!(matches!(
        error_of("../../outside/secret.yml"),
        Some(ExtendsError::LeavesRepository { .. })
    ));
    assert!(matches!(
        error_of("./sub/../../../outside/secret.yml"),
        Some(ExtendsError::LeavesRepository { .. })
    ));
    #[cfg(unix)]
    assert!(matches!(
        error_of("./link/secret.yml"),
        Some(ExtendsError::LeavesRepository { .. })
    ));
    assert!(matches!(
        error_of("./nothing.yml"),
        Some(ExtendsError::Unreadable { .. })
    ));

    let cycle = resolve(&["./a.yml"]);
    assert!(
        cycle
            .problems
            .iter()
            .any(|problem| matches!(problem.error, ExtendsError::Cycle { .. })),
        "{:?}",
        cycle.problems
    );
    let deep = resolve(&["./d1.yml"]);
    assert!(
        deep.problems
            .iter()
            .any(|problem| matches!(problem.error, ExtendsError::TooDeep { .. })),
        "{:?}",
        deep.problems
    );
    assert_eq!(deep.layers.len(), crate::MOST_DEPTH, "eight files are read");
    let files: Vec<String> = (0..17).map(|number| format!("./f{number}.yml")).collect();
    let many = resolve(&files.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(many.layers.len(), crate::MOST_FILES);
    assert!(matches!(
        many.problems.as_slice(),
        [problem] if matches!(problem.error, ExtendsError::TooManyFiles { .. })
    ));

    // In the project file each refusal is a problem on the line of its entry, and an
    // entry that is right is still read.
    write(
        &project,
        "dbt_s2.yml",
        "extends:\n  - /etc/hosts.yml\n  - ../../outside/secret.yml\n  - ./a.yml\n  - ./ok.yml\n",
    );
    let read = read_project_file_in(&project);
    let lines: Vec<(usize, String)> = read
        .file
        .problems
        .iter()
        .map(|problem| {
            let text = std::fs::read_to_string(project.join("dbt_s2.yml")).unwrap();
            let line = text[..problem.span.start].matches('\n').count() + 1;
            (line, problem.message.clone())
        })
        .collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0].0, 2);
    assert!(lines[0].1.contains("absolute path"), "{lines:?}");
    assert_eq!(lines[1].0, 3);
    assert!(lines[1].1.contains("leaves the repository"), "{lines:?}");
    assert_eq!(lines[2].0, 4);
    assert!(lines[2].1.contains("extends itself"), "{lines:?}");
    let rules = RulesInForce::built_in().then(&read.file.rules).finalize();
    assert_eq!(
        rules.settings().final_cte,
        "kept",
        "the entry that is right applies"
    );
    assert!(!format!("{:?}", rules.watched_files()).contains("secret"));

    // The user's settings may name an absolute path; a relative one still stays inside.
    let absolute = vec![
        root.join("outside/secret.yml")
            .to_string_lossy()
            .into_owned(),
    ];
    let user =
        resolve_extends(&absolute, &project, &boundary, ExtendsOrigin::UserSettings);
    assert_eq!(
        (user.layers.len(), user.problems.len()),
        (1, 0),
        "{:?}",
        user.problems
    );
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn a_project_file_that_is_a_link_out_of_the_repository_is_not_read() {
    let (root, project) = repository("project-link");
    write(
        &root,
        "outside/secret.yml",
        "style:\n  final_cte: leaked\nnot_a_key: 1\n",
    );
    write(
        &project,
        "inside/shared.yml",
        "style:\n  final_cte: shared\n",
    );
    std::os::unix::fs::symlink(
        root.join("outside/secret.yml"),
        project.join("dbt_s2.yml"),
    )
    .unwrap();
    let read = read_project_file_in(&project);
    let said: Vec<&str> = read
        .file
        .problems
        .iter()
        .map(|problem| problem.message.as_str())
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("leaves the repository"), "{said:?}");
    assert!(
        !said[0].contains("not_a_key"),
        "none of the text reaches a message"
    );
    assert_eq!(read.text, "", "the text is not read");
    assert_eq!(read.file.problems[0].span.start, 0, "on its first line");
    let rules = RulesInForce::built_in().then(&read.file.rules).finalize();
    assert_ne!(rules.settings().final_cte, "leaked");

    // A link that stays inside the repository is read like the file it points to.
    std::fs::remove_file(project.join("dbt_s2.yml")).unwrap();
    std::os::unix::fs::symlink("inside/shared.yml", project.join("dbt_s2.yml"))
        .unwrap();
    let read = read_project_file_in(&project);
    assert_eq!(read.file.problems, []);
    let rules = RulesInForce::built_in().then(&read.file.rules).finalize();
    assert_eq!(rules.settings().final_cte, "shared");
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn a_settings_file_that_is_a_link_out_of_the_repository_is_not_read() {
    let (root, project) = repository("settings-link");
    write(
        &root,
        "outside/settings.json",
        "{\"dbtS2.style.finalCte\": \"leaked\"}",
    );
    std::fs::create_dir_all(project.join(".vscode")).unwrap();
    let path = project.join(".vscode/settings.json");
    std::os::unix::fs::symlink(root.join("outside/settings.json"), &path).unwrap();
    let error = crate::project_rules::read_settings_json(&path).unwrap_err();
    assert!(
        matches!(&error, crate::project_rules::SettingsFileError::Unreadable { reason, .. }
            if reason.contains("leaves the repository")),
        "{error:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_entry_is_read_as_written_and_only_shown_as_one_plain_line() {
    let (root, project) = repository("entry-as-written");
    // Two spaces in a name are two spaces: the plain text that is shown folds them.
    write(&project, "a  b.yml", "style:\n  final_cte: two_spaces\n");
    write(&project, "a b.yml", "style:\n  final_cte: one_space\n");
    let long = format!("{}.yml", "x".repeat(150));
    write(&project, &long, "style:\n  final_cte: long_name\n");
    let boundary = root.join("repo");
    let resolve = |entry: &str| {
        resolve_extends(
            &[entry.to_string()],
            &project,
            &boundary,
            ExtendsOrigin::ProjectFile,
        )
    };
    for (entry, wanted) in [
        ("./a  b.yml", "two_spaces"),
        ("./a b.yml", "one_space"),
        (long.as_str(), "long_name"),
    ] {
        let resolved = resolve(entry);
        assert_eq!(resolved.problems, [], "{entry}");
        match &resolved.layers[0].source {
            crate::project_rules::LayerSource::File { text, .. } => {
                assert!(text.contains(wanted), "{entry}: {text}")
            }
            other => panic!("{other:?}"),
        }
    }
    // A name that is not there is shown plain, on one line and cut.
    let missing = resolve(&format!("./{}\n.yml", "y".repeat(300)));
    let shown = &missing.problems[0].entry;
    assert!(
        !shown.contains('\n') && shown.chars().count() < 140,
        "{shown}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_summaries_of_not_equal_and_cast_operator_follow_the_option_in_force() {
    let built_in = RulesInForce::built_in();
    let ansi = built_in
        .clone()
        .then(&PresetName::AnsiSql.rules())
        .finalize();
    let shown = crate::describe_show_rules(&ansi, "shop");
    let written = crate::write_project_file(&ansi);
    for text in [&shown, &written] {
        assert!(text.contains("`!=` is written `<>`"), "{text}");
        assert!(
            text.contains("`x :> t` is written `cast(x as t)`"),
            "{text}"
        );
        assert!(!text.contains("`<>` is written `!=`"), "{text}");
        assert!(!text.contains("is written `x :> t`"), "{text}");
    }
    let plain = crate::describe_show_rules(&built_in.finalize(), "shop");
    assert!(plain.contains("`<>` is written `!=`"), "{plain}");
    assert!(plain.contains("are written `x :> t`"), "{plain}");
}

#[cfg(unix)]
#[test]
fn a_chain_of_links_that_walks_through_thousands_of_parts_is_stopped() {
    let (root, project) = repository("many-parts");
    std::fs::create_dir_all(project.join("d")).unwrap();
    write(&project, "end.yml", "style:\n  final_cte: reached\n");
    // Each link leads through 1600 parts (`d/../` 800 times) to the next link.
    let long = "d/../".repeat(800);
    for number in 0..5 {
        let target = match number {
            4 => format!("{long}end.yml"),
            _ => format!("{long}l{}.yml", number + 1),
        };
        std::os::unix::fs::symlink(target, project.join(format!("l{number}.yml")))
            .unwrap();
    }
    let resolved = resolve_extends(
        &["./l0.yml".to_string()],
        &project,
        &root.join("repo"),
        ExtendsOrigin::ProjectFile,
    );
    assert_eq!(resolved.layers.len(), 0);
    assert!(
        matches!(
            resolved.problems.as_slice(),
            [problem] if matches!(&problem.error, ExtendsError::Unreadable { reason, .. } if reason.contains("too long"))
        ),
        "{:?}",
        resolved.problems
    );
    // A shorter walk is read.
    std::fs::remove_file(project.join("l3.yml")).unwrap();
    std::os::unix::fs::symlink("end.yml", project.join("l3.yml")).unwrap();
    let resolved = resolve_extends(
        &["./l3.yml".to_string()],
        &project,
        &root.join("repo"),
        ExtendsOrigin::ProjectFile,
    );
    assert_eq!(resolved.problems, []);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn more_than_32_entries_are_named_as_entries_and_not_as_files() {
    let (root, project) = repository("many-entries");
    write(&project, "ok.yml", "rules: {}\n");
    let entries: Vec<String> = (0..40).map(|_| "./ok.yml".to_string()).collect();
    let resolved = resolve_extends(
        &entries,
        &project,
        &root.join("repo"),
        ExtendsOrigin::ProjectFile,
    );
    let last = resolved.problems.last().expect("a problem");
    assert!(
        matches!(last.error, ExtendsError::TooManyEntries { .. }),
        "{last:?}"
    );
    let said = last.error.to_string();
    assert!(said.contains("more than 32 entries"), "{said}");
    assert!(said.contains("after the first 32"), "{said}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_file_name_with_a_colon_is_a_relative_path_on_linux() {
    let (root, project) = repository("colon-name");
    write(&project, "a:b.yml", "style:\n  final_cte: colon\n");
    let resolved = resolve_extends(
        &["./a:b.yml".to_string(), "a:b.yml".to_string()],
        &project,
        &root.join("repo"),
        ExtendsOrigin::ProjectFile,
    );
    #[cfg(unix)]
    assert_eq!(resolved.problems, []);
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn a_link_is_watched_where_it_stands_and_where_it_leads() {
    let (root, project) = repository("watch-link");
    write(&project, "shared/a.yml", "rules: {}\n");
    std::os::unix::fs::symlink("shared/a.yml", project.join("team.yml")).unwrap();
    let resolved = resolve_extends(
        &["./team.yml".to_string()],
        &project,
        &root.join("repo"),
        ExtendsOrigin::ProjectFile,
    );
    assert_eq!(resolved.problems, []);
    assert!(
        resolved.watched_files.contains(&project.join("team.yml")),
        "{:?}",
        resolved.watched_files
    );
    assert!(
        resolved
            .watched_files
            .contains(&project.join("shared/a.yml"))
    );
    let _ = std::fs::remove_dir_all(root);
}

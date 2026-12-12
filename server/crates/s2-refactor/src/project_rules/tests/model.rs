//! The model alone: places named by hand.

use s2_lint::Rule;

use crate::StyleRule;
use crate::project_rules::{
    Place, PlaceKind, PlaceRules, ProjectFileName, ProjectRule, RuleState,
    RulesInForce, Said,
};

const FILE: ProjectFileName = ProjectFileName::DbtS2Yml;

fn style(rule: StyleRule) -> ProjectRule {
    ProjectRule::Style(rule)
}

fn check(rule: Rule) -> ProjectRule {
    ProjectRule::Check(rule)
}

fn user() -> PlaceRules {
    PlaceRules::of(PlaceKind::UserSettings)
}

fn workspace() -> PlaceRules {
    PlaceRules::of(PlaceKind::WorkspaceSettings)
}

fn folder() -> PlaceRules {
    PlaceRules::of(PlaceKind::FolderSettings)
}

/// The project file naming each rule on its line.
fn file_says(states: &[(ProjectRule, RuleState, u32)]) -> PlaceRules {
    let mut file = PlaceRules::of(PlaceKind::ProjectFile(FILE));
    for (rule, state, line) in states {
        let place = Place::ProjectFile {
            file: FILE,
            line: *line,
        };
        file.states.insert(
            *rule,
            Said {
                value: *state,
                place,
            },
        );
    }
    file
}

fn line(line: u32) -> Place {
    Place::ProjectFile { file: FILE, line }
}

#[test]
fn a_rule_takes_its_state_from_the_most_specific_place_that_names_it() {
    let join_type = style(StyleRule::JoinType);
    let in_force = RulesInForce::built_in()
        .then(&user().name(join_type, RuleState::Off))
        .then(&file_says(&[(join_type, RuleState::On, 3)]))
        .then(&workspace())
        .then(&folder().name(join_type, RuleState::Off));
    assert_eq!(in_force.state_of(join_type), RuleState::Off);
    assert_eq!(in_force.rule(join_type).place(), Place::FolderSettings);

    let in_force = RulesInForce::built_in()
        .then(&user().name(join_type, RuleState::Off))
        .then(&file_says(&[(join_type, RuleState::On, 3)]))
        .then(&workspace())
        .then(&folder());
    assert_eq!(in_force.state_of(join_type), RuleState::On);
    assert_eq!(in_force.rule(join_type).place(), line(3));
}

#[test]
fn user_settings_lose_to_the_project_file_and_workspace_settings_win_over_it() {
    let select_star = check(Rule::SelectStar);
    let alias_as = style(StyleRule::AliasAs);
    let in_force = RulesInForce::built_in()
        .then(&user().name(select_star, RuleState::Off))
        .then(&file_says(&[
            (alias_as, RuleState::On, 4),
            (select_star, RuleState::On, 7),
        ]))
        .then(&workspace().name(alias_as, RuleState::Off));
    assert_eq!(in_force.state_of(select_star), RuleState::On);
    assert_eq!(in_force.rule(select_star).place(), line(7));
    assert_eq!(in_force.state_of(alias_as), RuleState::Off);
    assert_eq!(in_force.rule(alias_as).place(), Place::WorkspaceSettings);
    assert!(in_force.checks_off().is_empty());
}

#[test]
fn a_rule_no_place_names_keeps_its_built_in_state() {
    let in_force = RulesInForce::built_in()
        .then(&user().name(style(StyleRule::Coalesce), RuleState::Off))
        .then(&file_says(&[]))
        .then(&workspace());
    for rule in ProjectRule::all().filter(|rule| *rule != style(StyleRule::Coalesce)) {
        assert_eq!(
            in_force.state_of(rule),
            rule.default_state(),
            "{}",
            rule.id()
        );
        assert_eq!(in_force.rule(rule).place(), Place::BuiltIn, "{}", rule.id());
        assert!(in_force.rule(rule).overruled().is_empty(), "{}", rule.id());
    }
    assert_eq!(ProjectRule::all().count(), 40);
}

#[test]
fn a_value_is_taken_whole_from_one_place() {
    let mut user_place = user();
    user_place.remove_comments_starting_with = Some(Said {
        value: vec!["Migrated from:".to_string(), "Old:".to_string()],
        place: Place::UserSettings,
    });
    user_place.final_cte = Some(Said {
        value: "last".to_string(),
        place: Place::UserSettings,
    });
    let mut file = file_says(&[]);
    file.remove_comments_starting_with = Some(Said {
        value: vec!["Generated:".to_string()],
        place: line(25),
    });
    let in_force = RulesInForce::built_in()
        .then(&user_place)
        .then(&file)
        .then(&workspace());
    let settings = in_force.settings();
    assert_eq!(settings.remove_comments_starting_with, ["Generated:"]);
    assert_eq!(settings.final_cte, "last");
    assert_eq!(in_force.remove_comments_starting_with().place(), line(25));
    assert_eq!(in_force.final_cte().place(), Place::UserSettings);
    assert_eq!(in_force.imports().place(), Place::BuiltIn);
    assert_eq!(settings.imports, crate::StyleSettings::default().imports);
}

#[test]
fn a_state_in_force_knows_its_place_and_what_less_specific_places_said() {
    let select_star = check(Rule::SelectStar);
    let join_type = style(StyleRule::JoinType);
    let in_force = RulesInForce::built_in()
        .then(
            &user()
                .name(select_star, RuleState::Off)
                .name(join_type, RuleState::Off),
        )
        .then(&file_says(&[
            (select_star, RuleState::Off, 7),
            (join_type, RuleState::Off, 3),
        ]))
        .then(&workspace().name(select_star, RuleState::On));
    let star = in_force.rule(select_star);
    assert_eq!(*star.value(), RuleState::On);
    assert_eq!(star.place(), Place::WorkspaceSettings);
    let said: Vec<(Place, RuleState)> = star
        .overruled()
        .iter()
        .map(|said| (said.place, said.value))
        .collect();
    assert_eq!(
        said,
        [
            (Place::UserSettings, RuleState::Off),
            (line(7), RuleState::Off)
        ]
    );
    let join = in_force.rule(join_type);
    assert_eq!(join.place(), line(3));
    assert!(join.overruled().is_empty(), "the user said the same");
    assert_eq!(
        star.overruled()[1]
            .place
            .describe_saying(star.overruled()[1].value.id()),
        "dbt_s2.yml, line 7, says off."
    );
    assert_eq!(
        Place::UserSettings.describe_saying("off"),
        "Your user settings say off."
    );
}

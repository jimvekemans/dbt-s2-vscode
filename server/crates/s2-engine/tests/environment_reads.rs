//! Where a render first reads the environment, on a project of one model per shape.
//!
//! A plain `main`, as in `mini_vault.rs`: the values are set before any thread exists,
//! and the fork allows one project per process, so the tests run one after another.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use s2_engine::{EngineOptions, EngineProject};
use s2_project::{NodeId, ProjectSnapshot, ProjectSource, RenderVariant};
use s2_sourcemap::{EnvironmentRead, TextSpan};

/// Made up; set in this process only.
const TOKEN: &str = "tok-4711-made-up";
const SHORT: &str = "abc";
const PASSWORD: &str = "pw-0815-made-up";

/// A model, and where its render first read the environment: the length of the output
/// by then, the tags that had ended, the tags there are, the output since the last of
/// those, the variable asked for.
struct Shape {
    name: &'static str,
    text: &'static str,
    read: Option<(usize, usize, usize, usize, Option<&'static str>)>,
    /// What a card shows of the compiled SQL.
    shown: &'static str,
}

const SHAPES: &[Shape] = &[
    Shape {
        name: "direct",
        text: "select '{{ env_var(\"S2_READS_TOKEN\") }}' as t\n",
        read: Some((8, 0, 1, 8, Some("S2_READS_TOKEN"))),
        shown: "select '{{ env_var(\"S2_READS_TOKEN\") }}' as t",
    },
    Shape {
        name: "joined",
        text: "select '{{ env_var(\"S2_READS_TOKEN\") }}_suffix' as t\n",
        read: Some((8, 0, 1, 8, Some("S2_READS_TOKEN"))),
        shown: "select '{{ env_var(\"S2_READS_TOKEN\") }}_suffix' as t",
    },
    Shape {
        name: "upper",
        text: "select '{{ env_var(\"S2_READS_TOKEN\") | upper }}' as t\n",
        read: Some((8, 0, 1, 8, Some("S2_READS_TOKEN"))),
        shown: "select '{{ env_var(\"S2_READS_TOKEN\") | upper }}' as t",
    },
    Shape {
        name: "short",
        text: "select '{{ env_var(\"S2_READS_SHORT\") }}' as t\n",
        read: Some((8, 0, 1, 8, Some("S2_READS_SHORT"))),
        shown: "select '{{ env_var(\"S2_READS_SHORT\") }}' as t",
    },
    Shape {
        name: "built",
        text: "select '{{ env_var(\"S2_READS_\" ~ \"TOKEN\") }}' as t\n",
        read: Some((8, 0, 1, 8, Some("S2_READS_TOKEN"))),
        shown: "select '{{ env_var(\"S2_READS_\" ~ \"TOKEN\") }}' as t",
    },
    Shape {
        name: "wrapper",
        text: "select '{{ get_env(\"S2_READS_TOKEN\") }}' as t\n",
        read: Some((8, 0, 1, 8, Some("S2_READS_TOKEN"))),
        shown: "select '{{ get_env(\"S2_READS_TOKEN\") }}' as t",
    },
    Shape {
        name: "kept",
        text: "{% set t = env_var(\"S2_READS_TOKEN\") %}select 1 as a, '{{ t }}' as t\n",
        read: Some((0, 1, 2, 0, Some("S2_READS_TOKEN"))),
        shown: "select 1 as a, '{{ t }}' as t",
    },
    Shape {
        name: "only_if",
        text: "select 1 as a {% if env_var(\"S2_READS_TOKEN\") == 'x' %}, 2 as b{% endif %}\n",
        read: Some((14, 1, 1, 0, Some("S2_READS_TOKEN"))),
        shown: "select 1 as a",
    },
    Shape {
        name: "project_variable",
        text: "select '{{ var(\"token_var\") }}' as t\n",
        read: Some((8, 0, 1, 8, None)),
        shown: "select '{{ var(\"token_var\") }}' as t",
    },
    Shape {
        name: "plain_variable",
        text: "select '{{ var(\"plain_var\") }}' as t\n",
        read: None,
        shown: "select 'plain' as t",
    },
    Shape {
        name: "none",
        text: "select 1 as a\n",
        read: None,
        shown: "select 1 as a",
    },
    Shape {
        name: "after_a_ref",
        text: "select a from {{ ref('none') }} where t = '{{ env_var(\"S2_READS_TOKEN\") }}'\n",
        read: Some((44, 1, 2, 12, Some("S2_READS_TOKEN"))),
        shown: "select a from `analytics`.`none` where t = '{{ env_var(\"S2_READS_TOKEN\") }}'",
    },
    // A Jinja comment that names env_var reads nothing.
    Shape {
        name: "comment_in_the_template",
        text: "{# env_var is not used here #}\nselect 1 as a\n",
        read: None,
        shown: "\nselect 1 as a",
    },
    Shape {
        name: "comment_in_a_macro",
        text: "select {{ commented() }} as a\n",
        read: None,
        shown: "select 1 as a",
    },
    // A call or filter block is no call of its own in the fork's spans.
    Shape {
        name: "call_block",
        text: "select 1 as a, {% call wrapper_call() %}'{{ env_var(\"S2_READS_TOKEN\") }}'{% endcall %} as tok\n",
        read: Some((15, 1, 1, 0, Some("S2_READS_TOKEN"))),
        shown: "select 1 as a, {{ … }} as tok",
    },
    Shape {
        name: "call_block_then_macro",
        text: "select 1 as a, {% call wrapper_call() %}'{{ env_var(\"S2_READS_TOKEN\") }}'{% endcall %} as tok, {{ plain_col('one') }} as p\n",
        read: Some((15, 1, 2, 0, Some("S2_READS_TOKEN"))),
        shown: "select 1 as a, {{ … }} as tok, {{ plain_col('one') }} as p",
    },
    Shape {
        name: "filter_block",
        text: "select 1 as a, '{% filter upper %}{{ env_var(\"S2_READS_TOKEN\") }}{% endfilter %}' as tok\n",
        read: Some((16, 1, 1, 0, Some("S2_READS_TOKEN"))),
        shown: "select 1 as a, '{{ … }}' as tok",
    },
    Shape {
        name: "filter_block_then_macro",
        text: "select 1 as a, '{% filter upper %}{{ env_var(\"S2_READS_TOKEN\") }}{% endfilter %}' as tok, {{ plain_col('one') }} as p\n",
        read: Some((16, 1, 2, 0, Some("S2_READS_TOKEN"))),
        shown: "select 1 as a, '{{ … }}' as tok, {{ plain_col('one') }} as p",
    },
    // The fork does not report these calls by the name `env_var`.
    Shape {
        name: "in_a_string",
        text: "select '{{ render(\"{{ env_var('S2_READS_TOKEN') }}\") }}' as t\n",
        read: Some((8, 0, 1, 8, None)),
        shown: "select '{{ render(\"{{ env_var('S2_READS_TOKEN') }}\") }}' as t",
    },
    Shape {
        name: "in_a_dict",
        text: "{% set d = {'k': env_var} %}select '{{ d.k(\"S2_READS_TOKEN\") }}' as t\n",
        read: Some((0, 1, 2, 0, None)),
        shown: "select '{{ d.k(\"S2_READS_TOKEN\") }}' as t",
    },
    Shape {
        name: "as_an_argument",
        text: "select '{{ apply(env_var, \"S2_READS_TOKEN\") }}' as t\n",
        read: Some((8, 0, 1, 8, None)),
        shown: "select '{{ apply(env_var, \"S2_READS_TOKEN\") }}' as t",
    },
    Shape {
        name: "aliased_in_a_macro",
        text: "select '{{ alias_read(\"S2_READS_TOKEN\") }}' as t\n",
        read: Some((8, 0, 1, 8, None)),
        shown: "select '{{ alias_read(\"S2_READS_TOKEN\") }}' as t",
    },
    Shape {
        name: "unseen_before_seen",
        text: "select '{{ render(\"{{ env_var('S2_READS_TOKEN') }}\") }}', '{{ env_var(\"S2_READS_SHORT\") }}'\n",
        read: Some((8, 0, 2, 8, None)),
        shown: "select '{{ render(\"{{ env_var('S2_READS_TOKEN') }}\") }}', '{{ env_var(\"S2_READS_SHORT\") }}'",
    },
];

/// Ephemeral models, and models that read them.
const EPHEMERAL_MODELS: &[(&str, &str)] = &[
    (
        "eph_reading",
        "{{ config(materialized='ephemeral') }}\nselect '{{ env_var(\"S2_READS_TOKEN\") }}' as c\n",
    ),
    (
        "eph_outer",
        "{{ config(materialized='ephemeral') }}\nselect c from {{ ref('eph_reading') }}\n",
    ),
    (
        "eph_plain",
        "{{ config(materialized='ephemeral') }}\nselect 1 as c\n",
    ),
    ("down_direct", "select c from {{ ref('eph_reading') }}\n"),
    ("down_chain", "select c from {{ ref('eph_outer') }}\n"),
    ("down_plain", "select c from {{ ref('eph_plain') }}\n"),
];

type Test = (&'static str, fn());

const TESTS: &[Test] = &[
    (
        "every_shape_records_where_the_environment_was_first_read",
        every_shape_records_where_the_environment_was_first_read,
    ),
    (
        "every_shape_is_shown_as_its_tags_from_the_first_read_on",
        every_shape_is_shown_as_its_tags_from_the_first_read_on,
    ),
    (
        "a_render_with_the_sql_of_an_ephemeral_model_that_read_the_environment_counts_as_read_from_its_start",
        a_render_with_the_sql_of_an_ephemeral_model_that_read_the_environment_counts_as_read_from_its_start,
    ),
    ("target_holds_no_password", target_holds_no_password),
    (
        "a_render_keeps_its_read_and_its_literal_runs_together",
        a_render_keeps_its_read_and_its_literal_runs_together,
    ),
];

fn main() {
    for (name, value) in [
        ("S2_READS_TOKEN", TOKEN),
        ("S2_READS_SHORT", SHORT),
        ("S2_READS_PASSWORD", PASSWORD),
        ("DBT_ALLOW_EXPERIMENTAL_ADAPTERS", "true"),
    ] {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    let filter = std::env::args()
        .skip(1)
        .find(|argument| !argument.starts_with('-'));
    let selected: Vec<&Test> = TESTS
        .iter()
        .filter(|(name, _)| {
            filter
                .as_ref()
                .is_none_or(|filter| name.contains(filter.as_str()))
        })
        .collect();
    println!("\nrunning {} tests", selected.len());
    let mut failed = Vec::new();
    for (name, test) in &selected {
        let outcome = catch_unwind(AssertUnwindSafe(test));
        println!(
            "test {name} ... {}",
            if outcome.is_ok() { "ok" } else { "FAILED" }
        );
        if outcome.is_err() {
            failed.push(*name);
        }
    }
    let _ = std::fs::remove_dir_all(scratch_root());
    let passed = selected.len() - failed.len();
    let verdict = if failed.is_empty() { "ok" } else { "FAILED" };
    println!(
        "\ntest result: {verdict}. {passed} passed; {} failed\n",
        failed.len()
    );
    if !failed.is_empty() {
        println!("failures: {failed:?}");
        std::process::exit(101);
    }
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("dbt-s2-engine-reads-{}", std::process::id()))
}

fn prepare_project(root: &Path) {
    let write = |relative: &str, text: &str| {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "dbt_project.yml",
        "name: env_reads\nversion: '1.0.0'\nconfig-version: 2\nprofile: env_reads\n\
         model-paths: ['models']\nmacro-paths: ['macros']\nvars:\n  \
         token_var: \"{{ env_var('S2_READS_TOKEN') }}\"\n  plain_var: plain\n",
    );
    write(
        "profiles.yml",
        "env_reads:\n  target: dev\n  outputs:\n    dev:\n      type: singlestore\n      \
         host: 127.0.0.1\n      port: 3306\n      user: dbt_s2_dev\n      \
         password: \"{{ env_var('S2_READS_PASSWORD') }}\"\n      database: analytics\n      \
         schema: analytics\n      threads: 2\n",
    );
    write(
        ".gitignore",
        "target/\nlogs/\ndbt_packages/\ndbt_internal_packages/\n",
    );
    write(
        "macros/env_macros.sql",
        "{% macro get_env(name) %}{{ env_var(name) }}{% endmacro %}\n\
         {% macro apply(f, name) %}{{ f(name) }}{% endmacro %}\n\
         {% macro alias_read(name) %}{% set f = env_var %}{{ f(name) }}{% endmacro %}\n\
         {% macro commented() %}{# env_var is not used here #}1{% endmacro %}\n\
         {% macro wrapper_call() %}wrap({{ caller() }}){% endmacro %}\n\
         {% macro plain_col(name) %}coalesce({{ name }}, 0){% endmacro %}\n",
    );
    for shape in SHAPES {
        write(&format!("models/{}.sql", shape.name), shape.text);
    }
    for (name, text) in EPHEMERAL_MODELS {
        write(&format!("models/{name}.sql"), text);
    }
}

fn load(name: &str) -> (EngineProject, ProjectSnapshot, PathBuf) {
    let root = scratch_root().join(name);
    let _ = std::fs::remove_dir_all(&root);
    let project = root.join("project");
    prepare_project(&project);
    let options = EngineOptions::for_project(&project).cache_in(&root.join("cache"));
    let mut engine = EngineProject::open(options).expect("open");
    let snapshot = engine.load_project().expect("load");
    (engine, snapshot, project)
}

fn model_id(name: &str) -> NodeId {
    NodeId(format!("model.env_reads.{name}"))
}

fn describe_read(
    read: Option<(usize, usize, usize, usize, Option<&str>)>,
) -> EnvironmentRead {
    match read {
        None => EnvironmentRead::Never,
        Some((offset, calls_before, calls, after_previous, variable)) => {
            EnvironmentRead::At {
                offset,
                calls_before,
                calls,
                after_previous,
                variable: variable.map(str::to_string),
            }
        }
    }
}

/// What a card shows of the whole compiled SQL of `name`.
fn show_render(snapshot: &ProjectSnapshot, project: &Path, name: &str) -> String {
    let node = &snapshot.nodes[&model_id(name)];
    let render = node.find_render(RenderVariant::Normal).expect("a render");
    let map = render.source_map.as_ref().expect("a source map");
    let template =
        std::fs::read_to_string(project.join(format!("models/{name}.sql"))).unwrap();
    let whole = TextSpan::new(0, render.sql.len());
    map.show_compiled(&template, &render.sql, whole)
        .trim_end()
        .to_string()
}

fn every_shape_records_where_the_environment_was_first_read() {
    let (engine, _, _) = load("recorded");
    for shape in SHAPES {
        let buffer = engine
            .render_buffer(&model_id(shape.name), RenderVariant::Normal, shape.text)
            .unwrap_or_else(|error| panic!("{}: {error:?}", shape.name));
        assert_eq!(
            buffer.spans.environment,
            describe_read(shape.read),
            "{}: {}",
            shape.name,
            buffer.sql
        );
    }
}

fn every_shape_is_shown_as_its_tags_from_the_first_read_on() {
    let (_, snapshot, project) = load("shown");
    for shape in SHAPES {
        let shown = show_render(&snapshot, &project, shape.name);
        assert_eq!(shown, shape.shown, "{}", shape.name);
        for value in [TOKEN, SHORT] {
            assert!(!shown.contains(value), "{}: {shown}", shape.name);
        }
    }
}

fn target_holds_no_password() {
    let (engine, _, _) = load("target");
    let text = "select '{{ target.password }}' as p, '{{ target.pass }}' as q, '{{ target }}' as t\n";
    let buffer = engine
        .render_buffer(&model_id("none"), RenderVariant::Normal, text)
        .unwrap();
    assert!(!buffer.sql.contains(PASSWORD), "{}", buffer.sql);
    assert!(
        buffer.sql.contains("dbt_s2_dev"),
        "the user is a name: {}",
        buffer.sql
    );
    assert_eq!(buffer.spans.environment, EnvironmentRead::Never);
}

/// Bumps the modification time: the fork detects changes by it.
fn write_later(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(2))
        .unwrap();
}

fn a_render_keeps_its_read_and_its_literal_runs_together() {
    let (mut engine, _, project) = load("together");
    let path = project.join("models/direct.sql");
    write_later(&path, "select a from {{ ref('none') }}\n");
    let update = engine
        .refresh_changed_files(std::slice::from_ref(&path))
        .unwrap();
    assert_eq!(
        show_render(&update.snapshot, &project, "direct"),
        "select a from `analytics`.`none`",
        "the edit read nothing, so nothing is hidden"
    );
    assert_eq!(
        show_render(&update.snapshot, &project, "joined"),
        "select '{{ env_var(\"S2_READS_TOKEN\") }}_suffix' as t",
        "a model the pass did not render again keeps what its render recorded"
    );
    write_later(
        &path,
        "select '{{ env_var(\"S2_READS_SHORT\") }}' as t, 2 as b\n",
    );
    let update = engine
        .refresh_changed_files(std::slice::from_ref(&path))
        .unwrap();
    assert_eq!(
        show_render(&update.snapshot, &project, "direct"),
        "select '{{ env_var(\"S2_READS_SHORT\") }}' as t, 2 as b"
    );
}

fn a_render_with_the_sql_of_an_ephemeral_model_that_read_the_environment_counts_as_read_from_its_start()
 {
    let (engine, snapshot, project) = load("ephemeral");
    for name in ["down_direct", "down_chain"] {
        let text = EPHEMERAL_MODELS
            .iter()
            .find(|(model, _)| *model == name)
            .unwrap()
            .1;
        let buffer = engine
            .render_buffer(&model_id(name), RenderVariant::Normal, text)
            .unwrap();
        assert!(
            buffer.sql.contains(TOKEN),
            "the SQL is injected: {}",
            buffer.sql
        );
        assert_eq!(buffer.spans.environment, EnvironmentRead::Unknown, "{name}");
        let shown = show_render(&snapshot, &project, name);
        assert!(!shown.contains(TOKEN), "{name}: {shown}");
        assert!(shown.starts_with("{{ … }}"), "{name}: {shown}");
        assert!(
            shown.contains("select c from {{ ref('eph_"),
            "{name}: {shown}"
        );
    }
    let plain = EPHEMERAL_MODELS
        .iter()
        .find(|(model, _)| *model == "down_plain")
        .unwrap()
        .1;
    let buffer = engine
        .render_buffer(&model_id("down_plain"), RenderVariant::Normal, plain)
        .unwrap();
    assert_eq!(buffer.spans.environment, EnvironmentRead::Never);
    let shown = show_render(&snapshot, &project, "down_plain");
    assert!(
        shown.contains("select 1 as c"),
        "an ephemeral model that read nothing is shown: {shown}"
    );
}

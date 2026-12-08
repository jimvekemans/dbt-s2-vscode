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
const LENGTH: &str = "48611";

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
    // A name inside a string that nothing calls, and a raw block, read nothing.
    Shape {
        name: "name_in_a_string",
        text: "select '{{ \"env_var\" }}' as s, {{ plain_col('one') }} as c\n",
        read: None,
        shown: "select 'env_var' as s, coalesce(one, 0) as c",
    },
    Shape {
        name: "name_in_a_raw_block",
        text: "{% raw %}-- env_var{% endraw %}\nselect {{ plain_col('one') }} as c\n",
        read: None,
        shown: "-- env_var\nselect coalesce(one, 0) as c",
    },
    Shape {
        name: "name_in_a_string_of_a_macro",
        text: "select {{ named_only() }} as c\n",
        read: None,
        shown: "select 'env_var' as c",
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
    // What YAML wrote from the environment reaches the SQL through the node, not through
    // `env_var`.
    Shape {
        name: "prints_node_color",
        text: "select '{{ model.config.docs.node_color }}' as t\n",
        read: Some((8, 0, 1, 8, None)),
        shown: "select '{{ model.config.docs.node_color }}' as t",
    },
    Shape {
        name: "prints_config_get",
        text: "select '{{ config.get(\"tags\") | join(\",\") }}' as t\n",
        read: Some((8, 0, 1, 8, None)),
        shown: "select '{{ config.get(\"tags\") | join(\",\") }}' as t",
    },
    Shape {
        name: "prints_model_tags",
        text: "select '{{ model['tags'] | join(\",\") }}' as t\n",
        read: Some((8, 0, 1, 8, None)),
        shown: "select '{{ model['tags'] | join(\",\") }}' as t",
    },
    Shape {
        name: "prints_in_a_macro",
        text: "select '{{ print_color() }}' as t\n",
        read: Some((8, 0, 1, 8, None)),
        shown: "select '{{ print_color() }}' as t",
    },
    // Setting is not reading.
    Shape {
        name: "sets_config_only",
        text: "{{ config(materialized='view') }}select 1 as a\n",
        read: None,
        shown: "select 1 as a",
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

/// Models, a seed and a snapshot whose settings are set in some way that reads the
/// environment, or in none.
const SETTING_MODELS: &[(&str, &str)] = &[
    (
        "set_var",
        "{% set t = env_var(\"S2_READS_TOKEN\") %}\n{{ config(materialized='table', tags=[t], shard_key=[t], primary_key=[t], unique_key=t) }}\nselect 1 as a\n",
    ),
    (
        "macro_arg",
        "{{ config(materialized='table', shard_key=[get_env(\"S2_READS_TOKEN\")]) }}\nselect 1 as a\n",
    ),
    (
        "config_direct",
        "{{ config(materialized='table', tags=[env_var(\"S2_READS_TOKEN\")]) }}\nselect 1 as a\n",
    ),
    (
        "dict_splat",
        "{% set d = {'shard_key': [env_var(\"S2_READS_TOKEN\")]} %}\n{{ config(materialized='table', **d) }}\nselect 1 as a\n",
    ),
    ("in_macro", "{{ cfg_in_macro() }}\nselect 1 as a\n"),
    (
        "literal_in_a_tainted_render",
        "{{ config(materialized='table', shard_key=['a']) }}\nselect '{{ env_var(\"S2_READS_TOKEN\") }}' as a\n",
    ),
    (
        "splat_literal",
        "{% set extra = {} %}\n{{ config(materialized='table', tags=[env_var(\"S2_READS_TOKEN\")], **extra) }}\nselect 1 as a\n",
    ),
    (
        "parse_only",
        "{% if not execute %}{{ config(materialized='table', shard_key=[env_var(\"S2_READS_TOKEN\")]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "parse_only_macro",
        "{% if not execute %}{{ cfg_in_macro() }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "parse_only_chain",
        "{% if not execute %}{{ cfg_wrapper() }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "parse_only_dispatch",
        "{% if not execute %}{{ cfg_dispatched() }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "parse_only_alias",
        "{% set f = cfg_reach %}{% if not execute %}{{ config(materialized='table', shard_key=[f()]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "parse_only_var",
        "{% if not execute %}{% set t = var('token_var') %}{{ config(materialized='table', shard_key=[t]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "parse_only_var_by_name",
        "{% set n = 'token_' ~ 'var' %}{% if not execute %}{% set t = var(n) %}{{ config(materialized='table', shard_key=[t]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "parse_only_context",
        "{% set n = 'cfg_' ~ 'reach' %}{% if not execute %}{{ config(materialized='table', shard_key=[context[n]()]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "parse_only_dispatch_by_name",
        "{% set n = 'cfg_' ~ 'dispatched' %}{% if not execute %}{{ adapter.dispatch(n)() }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "parse_only_macro_var",
        "{% if not execute %}{{ config(materialized='table', shard_key=[cfg_var()]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "indexes_env",
        "{{ config(materialized='table', shard_key=['a'], indexes=[{'columns': [env_var(\"S2_READS_TOKEN\")], 'unique': True}]) }}\nselect 1 as a\n",
    ),
    (
        "indexes_literal",
        "{{ config(materialized='table', shard_key=['a'], indexes=[{'columns': ['a'], 'unique': True}]) }}\nselect '{{ env_var(\"S2_READS_TOKEN\") }}' as a\n",
    ),
    (
        "net_context_alias",
        "{% set c = context %}{% if not execute %}{% set t = c['cfg_reach']() %}{{ config(materialized='table', shard_key=[t]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "net_pkg_subscript",
        "{% if not execute %}{% set t = pkg_env['same_name']() %}{{ config(materialized='table', shard_key=[t]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "net_plain",
        "{% set k = 'shard_by_' ~ 'customer' %}{{ config(materialized='table', shard_key=[k]) }}\nselect 1 as a\n",
    ),
    ("holds_value", "select {{ var('via_var') }} 1 from x\n"),
    ("given_chain", "select 1 as a\n"),
    ("alone_chain", "select 1 as a\n"),
    ("secret_chain", "select 1 as a\n"),
    ("home_chain", "select 1 as a\n"),
    ("color_env", "select 1 as a\n"),
    ("color_plain", "select 1 as a\n"),
    ("chained", "select 1 as a\n"),
    (
        "same_name_root",
        "{% if not execute %}{{ config(materialized='table', shard_key=[same_name()]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "same_name_package",
        "{% if not execute %}{{ config(materialized='table', shard_key=[pkg_env.same_name()]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "same_dispatch_root",
        "{% if not execute %}{{ config(materialized='table', shard_key=[same_dispatch()]) }}{% endif %}\nselect 1 as a\n",
    ),
    (
        "plain_alias",
        "{% set f = plain_col %}{% set k = var('plain_var') %}{{ config(materialized='table', shard_key=[k]) }}\nselect 1 as a\n",
    ),
    (
        "name_in_a_string_only",
        "{{ config(materialized='table', shard_key=[var('plain_var')]) }}\nselect '{{ \"env_var\" }}' as s\n",
    ),
    (
        "storage_default",
        "{{ config(materialized='table', storage_type=env_var(\"S2_READS_STORAGE_DEFAULT\")) }}\nselect 1 as a\n",
    ),
    (
        "storage_other",
        "{{ config(materialized='table', storage_type=env_var(\"S2_READS_STORAGE_OTHER\")) }}\nselect 1 as a\n",
    ),
    (
        "mat_ephemeral_by_variable",
        "{% set mat = 'ephemeral' %}\n{{ config(materialized=mat) }}\nselect '{{ env_var(\"S2_READS_TOKEN\") }}' as t\n",
    ),
    (
        "mat_from_the_environment",
        "{{ config(materialized=env_var(\"S2_READS_MATERIALIZED\"), chunks=4) }}\nselect 1 as a\n",
    ),
    ("folder_proj/in_folder", "select 1 as a\n"),
    ("props_env", "select 1 as a\n"),
    (
        "untouched",
        "{{ config(materialized='table', shard_key=['a'], tags=['x']) }}\nselect 1 as a\n",
    ),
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
    (
        "a_data_type_that_reads_the_environment_is_not_a_declared_type",
        a_data_type_that_reads_the_environment_is_not_a_declared_type,
    ),
    (
        "a_setting_that_something_reading_the_environment_set_is_not_kept",
        a_setting_that_something_reading_the_environment_set_is_not_kept,
    ),
    (
        "a_type_that_holds_a_value_is_netted_by_the_variables_the_client_named",
        a_type_that_holds_a_value_is_netted_by_the_variables_the_client_named,
    ),
    (
        "what_jinja_wrote_that_holds_a_named_value_is_noted_though_no_read_was",
        what_jinja_wrote_that_holds_a_named_value_is_noted_though_no_read_was,
    ),
    (
        "a_secret_set_only_in_the_shell_is_netted_when_the_client_named_variables",
        a_secret_set_only_in_the_shell_is_netted_when_the_client_named_variables,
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
        ("S2_READS_LENGTH", LENGTH),
        ("S2_READS_GIVEN", "48621"),
        ("S2_READS_ALONE", "48622"),
        ("S2_READS_SHELL_PASSWORD", "48633"),
        ("S2_READS_MATERIALIZED", "table"),
        ("S2_READS_STORAGE_DEFAULT", "columnstore"),
        ("S2_READS_STORAGE_OTHER", "rowstore"),
        ("DBT_ALLOW_EXPERIMENTAL_ADAPTERS", "true"),
    ] {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    if std::env::var_os("HOME").is_none() {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("HOME", "/home/made-up")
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
         model-paths: ['models']\nmacro-paths: ['macros']\nseed-paths: ['seeds']\n\
         snapshot-paths: ['snapshots']\nvars:\n  \
         token_var: \"{{ env_var('S2_READS_TOKEN') }}\"\n  plain_var: plain\n  \
         token_len: \"{{ env_var('S2_READS_LENGTH') }}\"\n  via_var: \"{{ var('token_len') }}\"\n  \
         given_len: \"{{ env_var('S2_READS_' ~ 'GIVEN') }}\"\n  given_via: \"{{ var('given_len') }}\"\n  \
         alone_len: \"{{ env_var('S2_READS_' ~ 'ALONE') }}\"\n  alone_via: \"{{ var('alone_len') }}\"\n  \
         secret_len: \"{{ env_var('S2_READS_' ~ 'SHELL_PASSWORD') }}\"\n  secret_via: \"{{ var('secret_len') }}\"\n  \
         home_len: \"{{ env_var('HO' ~ 'ME') }}\"\n  home_via: \"{{ var('home_len') }}\"\n\
         models:\n  env_reads:\n    folder_proj:\n      +sort_key: [\"{{ env_var('S2_READS_TOKEN') }}\"]\n",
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
         {% macro cfg_in_macro() %}{{ config(materialized='table', shard_key=[env_var('S2_READS_TOKEN')]) }}{% endmacro %}\n\
         {% macro cfg_reach() %}{{ env_var('S2_READS_TOKEN') }}{% endmacro %}\n\
         {% macro cfg_var() %}{{ var('token_var') }}{% endmacro %}\n\
         {% macro same_name() %}plain{% endmacro %}\n\
         {% macro same_dispatch() %}{{ adapter.dispatch('same_dispatch')() }}{% endmacro %}\n\
         {% macro default__same_dispatch() %}plain{% endmacro %}\n\
         {% macro named_only() %}{{ \"'env_var'\" }}{% endmacro %}\n\
         {% macro cfg_wrapper() %}{{ cfg_in_macro() }}{% endmacro %}\n\
         {% macro cfg_dispatched() %}{{ adapter.dispatch('cfg_dispatched')() }}{% endmacro %}\n\
         {% macro default__cfg_dispatched() %}{{ config(materialized='table', shard_key=[env_var('S2_READS_TOKEN')]) }}{% endmacro %}\n\
         {% macro commented() %}{# env_var is not used here #}1{% endmacro %}\n\
         {% macro wrapper_call() %}wrap({{ caller() }}){% endmacro %}\n\
         {% macro plain_col(name) %}coalesce({{ name }}, 0){% endmacro %}\n\
         {% macro print_color() %}{{ model.config.docs.node_color }}{% endmacro %}\n",
    );
    for shape in SHAPES {
        write(&format!("models/{}.sql", shape.name), shape.text);
    }
    for (name, text) in EPHEMERAL_MODELS {
        write(&format!("models/{name}.sql"), text);
    }
    for (name, text) in SETTING_MODELS {
        write(&format!("models/{name}.sql"), text);
    }
    write(
        "models/settings.yml",
        "version: 2\n\nmodels:\n  - name: dict_splat\n    config:\n      sort_key: [a]\n  - name: props_env\n    config:\n      tags: [\"{{ env_var('S2_READS_TOKEN') }}\"]\n  - name: splat_literal\n    config:\n      sort_key: [a]\n      primary_key: [a]\n  - name: color_env\n    config:\n      docs:\n        node_color: \"{{ env_var('S2_READS_TOKEN') }}\"\n      meta:\n        dbt_s2:\n          allow: [\"{{ env_var('S2_READS_TOKEN') }}\"]\n  - name: color_plain\n    config:\n      docs:\n        node_color: red\n      meta:\n        dbt_s2:\n          allow: [table-keys]\n  - name: prints_node_color\n    config:\n      docs:\n        node_color: \"{{ env_var('S2_READS_TOKEN') }}\"\n  - name: prints_config_get\n    config:\n      tags: [\"{{ env_var('S2_READS_TOKEN') }}\"]\n  - name: prints_model_tags\n    config:\n      tags: [\"{{ env_var('S2_READS_TOKEN') }}\"]\n  - name: prints_in_a_macro\n    config:\n      docs:\n        node_color: \"{{ env_var('S2_READS_TOKEN') }}\"\n",
    );
    write(
        "dbt_packages/pkg_env/dbt_project.yml",
        "name: pkg_env\nversion: '1.0.0'\nconfig-version: 2\nprofile: env_reads\nmodel-paths: ['models']\nmodels:\n  pkg_env:\n    +tags: [\"{{ env_var('S2_READS_TOKEN') }}\"]\n",
    );
    write(
        "dbt_packages/pkg_env/macros/pkg_macros.sql",
        "{% macro same_name() %}{{ env_var('S2_READS_TOKEN') }}{% endmacro %}\n{% macro default__same_dispatch() %}{{ env_var('S2_READS_TOKEN') }}{% endmacro %}\n",
    );
    write(
        "dbt_packages/pkg_env/models/pkg_model.sql",
        "select 1 as a\n",
    );
    write("seeds/seed_env.csv", "id\n1\n");
    write("seeds/seed_plain.csv", "id\n1\n");
    for (name, description) in [
        ("bom_read", "{{ env_var('S2_READS_TOKEN') }} as a seed"),
        ("bom_plain", "a plain seed"),
    ] {
        write(&format!("seeds/{name}.csv"), "id\n1\n");
        write(
            &format!("seeds/{name}.yml"),
            &format!(
                "\u{feff}version: 2\r\n\r\nseeds:\r\n  - name: {name}\r\n    description: \"{description}\"\r\n    config:\r\n      tags: [kept]\r\n    columns:\r\n      - name: id\r\n        data_type: varchar(100)\r\n"
            ),
        );
    }
    write(
        "seeds/seeds.yml",
        "version: 2\n\nseeds:\n  - name: seed_env\n    config:\n      tags: [\"{{ env_var('S2_READS_TOKEN') }}\"]\n  - name: seed_plain\n    config:\n      tags: [plain]\n",
    );
    write(
        "snapshots/snap_env.sql",
        "{% snapshot snap_env %}\n{{ config(target_schema='snaps', unique_key='id', strategy='check', check_cols='all', tags=[env_var(\"S2_READS_TOKEN\")]) }}\nselect 1 as id\n{% endsnapshot %}\n",
    );
    write(
        "models/typed.yml",
        "version: 2\n\nsources:\n  - name: raw\n    config:\n      tags: [\"{{ env_var('S2_READS_TOKEN') }}\"]\n    tables:\n      - name: items\n        columns:\n          - name: a\n            data_type: \"varchar({{ env_var('S2_READS_LENGTH') }})\"\n          - name: b\n            data_type: char(32)\n\nmodels:\n  - name: none\n    columns:\n      - name: a\n        data_type: \"varchar({{ env_var('S2_READS_LENGTH') }})\"\n  - name: chained\n    columns:\n      - name: a\n        data_type: \"varchar({{ var('via_var') }})\"\n  - name: given_chain\n    columns:\n      - name: a\n        data_type: \"varchar({{ var('given_via') }})\"\n  - name: alone_chain\n    columns:\n      - name: a\n        data_type: \"varchar({{ var('alone_via') }})\"\n  - name: secret_chain\n    columns:\n      - name: a\n        data_type: \"varchar({{ var('secret_via') }})\"\n  - name: home_chain\n    columns:\n      - name: a\n        data_type: \"varchar({{ var('home_via') }})\"\n",
    );
}

fn load(name: &str) -> (EngineProject, ProjectSnapshot, PathBuf) {
    load_naming(name, None)
}

/// `names` are the variables the client says it gave the server; none: it does not say.
fn load_naming(
    name: &str,
    names: Option<&[&str]>,
) -> (EngineProject, ProjectSnapshot, PathBuf) {
    let root = scratch_root().join(name);
    let _ = std::fs::remove_dir_all(&root);
    let project = root.join("project");
    prepare_project(&project);
    let mut options =
        EngineOptions::for_project(&project).cache_in(&root.join("cache"));
    if let Some(names) = names {
        options = options.environment_names(names.iter().map(|name| name.to_string()));
    }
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

/// Types written in YAML enter the catalog; one that reads the environment does not.
fn a_data_type_that_reads_the_environment_is_not_a_declared_type() {
    let (_, snapshot, _) = load("types");
    let declared = |node: &str, column: &str| {
        let node = &snapshot.nodes[&NodeId(node.to_string())];
        node.declared_columns
            .iter()
            .find(|declared| declared.name == column)
            .unwrap_or_else(|| panic!("{node:?} declares {column}"))
            .data_type
            .clone()
    };
    assert_eq!(
        declared("source.env_reads.raw.items", "b").as_deref(),
        Some("char(32)")
    );
    for seed in ["bom_read", "bom_plain"] {
        assert_eq!(
            declared(&format!("seed.env_reads.{seed}"), "id").as_deref(),
            Some("varchar(100)"),
            "{seed}: a file with a byte order mark and CRLF line ends"
        );
    }
    assert_eq!(declared("source.env_reads.raw.items", "a"), None);
    assert_eq!(declared("model.env_reads.none", "a"), None);
    assert_eq!(
        declared("model.env_reads.chained", "a"),
        None,
        "a variable defined from another variable that reads the environment"
    );
}

/// A project that names a variable by a computed name has its values taken as read from the
/// environment: without the names the client gave, all of the environment's; with them, those
/// and the variables named by a literal.
fn a_type_that_holds_a_value_is_netted_by_the_variables_the_client_named() {
    let declared = |snapshot: &ProjectSnapshot, model: &str| {
        snapshot.nodes[&model_id(model)]
            .declared_columns
            .iter()
            .find(|declared| declared.name == "a")
            .unwrap_or_else(|| panic!("{model} declares a"))
            .data_type
            .clone()
    };
    let (_, everything, _) = load("names-none");
    assert_eq!(declared(&everything, "given_chain"), None);
    assert_eq!(declared(&everything, "alone_chain"), None);
    assert_eq!(declared(&everything, "chained"), None);
    let (_, named, _) = load_naming("names-given", Some(&["S2_READS_GIVEN"]));
    assert_eq!(
        declared(&named, "given_chain"),
        None,
        "a name the client gave"
    );
    assert_eq!(
        declared(&named, "alone_chain").as_deref(),
        Some("varchar(48622)"),
        "a variable nobody named"
    );
    assert_eq!(
        declared(&named, "chained"),
        None,
        "a name the project wrote"
    );
    let (_, none_given, _) = load_naming("names-empty", Some(&[]));
    assert_eq!(
        declared(&none_given, "given_chain").as_deref(),
        Some("varchar(48621)")
    );
    assert_eq!(
        declared(&none_given, "chained"),
        None,
        "a name the project wrote"
    );
}

/// What Jinja wrote that holds the value of a variable the project names is hidden from a
/// problem, though nothing the rules know read the environment: in the saved file and in
/// the text on screen.
fn what_jinja_wrote_that_holds_a_named_value_is_noted_though_no_read_was() {
    let (engine, snapshot, project) = load("held");
    let node = &snapshot.nodes[&model_id("holds_value")];
    let render = node.find_render(RenderVariant::Normal).expect("a render");
    let map = render.source_map.as_ref().expect("a source map");
    assert!(!map.reads_environment(), "{}", render.sql);
    let template =
        std::fs::read_to_string(project.join("models/holds_value.sql")).unwrap();
    let texts = |hidden: Vec<(TextSpan, String)>, sql: &str| -> Vec<String> {
        hidden
            .into_iter()
            .map(|(span, written)| {
                format!("{} by {written}", &sql[span.start..span.end])
            })
            .collect()
    };
    assert_eq!(
        texts(map.gather_hidden(&template, render.sql.len()), &render.sql),
        ["48611 by {{ var('via_var') }}"]
    );
    let buffer = engine
        .render_buffer(&model_id("holds_value"), RenderVariant::Normal, &template)
        .unwrap();
    let held: Vec<&str> = buffer
        .held
        .iter()
        .map(|span| &buffer.sql[span.start..span.end])
        .collect();
    assert_eq!(held, ["48611"]);
    let plain = engine
        .render_buffer(&model_id("none"), RenderVariant::Normal, "select 1 as a\n")
        .unwrap();
    assert!(plain.held.is_empty());
}

/// Whatever the client named, a variable of the shell whose name says it holds a secret is
/// netted too when the project names a variable by a computed name; an ordinary one is not.
fn a_secret_set_only_in_the_shell_is_netted_when_the_client_named_variables() {
    let declared = |snapshot: &ProjectSnapshot, model: &str| {
        snapshot.nodes[&model_id(model)]
            .declared_columns
            .iter()
            .find(|declared| declared.name == "a")
            .unwrap_or_else(|| panic!("{model} declares a"))
            .data_type
            .clone()
    };
    let home = std::env::var("HOME").unwrap();
    let (_, named, _) = load_naming("secret-named", Some(&["S2_READS_GIVEN"]));
    assert_eq!(
        declared(&named, "secret_chain"),
        None,
        "a name with PASS in it"
    );
    assert_eq!(
        declared(&named, "home_chain"),
        Some(format!("varchar({home})")),
        "HOME is no secret"
    );
    assert_eq!(
        declared(&named, "alone_chain").as_deref(),
        Some("varchar(48622)"),
        "nor is a variable nobody named"
    );
    let (_, none_given, _) = load_naming("secret-none", Some(&[]));
    assert_eq!(declared(&none_given, "secret_chain"), None);
    let (_, everything, _) = load("secret-all");
    assert_eq!(declared(&everything, "secret_chain"), None);
    assert_eq!(
        declared(&everything, "home_chain"),
        None,
        "without names every variable of the environment counts"
    );
}

/// The settings of a node whose settings something reading the environment set are not in
/// the snapshot, with the text that set them where it is at hand.
fn a_setting_that_something_reading_the_environment_set_is_not_kept() {
    let (_, snapshot, _) = load("settings");
    let config = |id: &str| snapshot.nodes[&NodeId(id.to_string())].config.clone();
    let written = |config: &s2_project::NodeConfig, key: &str| {
        config.from_environment.get(key).cloned()
    };
    let set_var = config("model.env_reads.set_var");
    assert!(set_var.tags.is_empty() && set_var.shard_key.is_empty());
    assert!(set_var.primary_key.is_empty() && set_var.unique_key.is_empty());
    assert_eq!(written(&set_var, "tags"), Some(Some("[t]".to_string())));
    assert_eq!(written(&set_var, "unique_key"), Some(Some("t".to_string())));
    assert_eq!(set_var.materialization, s2_project::Materialization::Table);
    let macro_arg = config("model.env_reads.macro_arg");
    assert!(macro_arg.shard_key.is_empty());
    assert_eq!(
        written(&macro_arg, "shard_key"),
        Some(Some("[get_env(\"S2_READS_TOKEN\")]".to_string()))
    );
    let direct = config("model.env_reads.config_direct");
    assert!(direct.tags.is_empty());
    assert_eq!(
        written(&direct, "tags"),
        Some(Some("[env_var(\"S2_READS_TOKEN\")]".to_string()))
    );
    let splat = config("model.env_reads.dict_splat");
    assert!(splat.shard_key.is_empty());
    assert_eq!(written(&splat, "shard_key"), Some(None));
    assert_eq!(splat.sort_key, ["a"], "a literal of the repository is kept");
    assert_eq!(written(&splat, "sort_key"), None);
    let in_macro = config("model.env_reads.in_macro");
    assert!(in_macro.shard_key.is_empty());
    assert_eq!(written(&in_macro, "shard_key"), Some(None));
    let literal = config("model.env_reads.literal_in_a_tainted_render");
    assert_eq!(literal.shard_key, ["a"]);
    assert!(literal.from_environment.is_empty());
    let kept = config("model.env_reads.splat_literal");
    assert_eq!(kept.sort_key, ["a"], "a literal of the repository is kept");
    assert_eq!(kept.primary_key, ["a"]);
    assert!(kept.tags.is_empty() && kept.from_environment.contains_key("tags"));
    assert!(!kept.from_environment.contains_key("sort_key"));
    let mut kept: Vec<String> = Vec::new();
    for model in [
        "parse_only",
        "parse_only_macro",
        "parse_only_chain",
        "parse_only_dispatch",
        "parse_only_alias",
        "parse_only_var",
        "parse_only_var_by_name",
        "parse_only_context",
        "parse_only_dispatch_by_name",
        "parse_only_macro_var",
        "net_context_alias",
        "net_pkg_subscript",
    ] {
        let parsed = config(&format!("model.env_reads.{model}"));
        if !parsed.shard_key.is_empty()
            || !parsed.from_environment.contains_key("shard_key")
        {
            kept.push(format!("{model}: {:?}", parsed.shard_key));
        }
    }
    assert!(kept.is_empty(), "set while dbt parses, and kept: {kept:?}");
    let net = config("model.env_reads.net_plain");
    assert_eq!(
        net.shard_key,
        ["shard_by_customer"],
        "no value of a variable the project names is part of it"
    );
    let indexes = config("model.env_reads.indexes_env");
    assert!(indexes.indexes.is_empty(), "{indexes:?}");
    assert!(indexes.from_environment.contains_key("indexes"));
    assert_eq!(indexes.shard_key, ["a"], "a literal beside it is kept");
    let literal_indexes = config("model.env_reads.indexes_literal");
    assert_eq!(
        literal_indexes.indexes.len(),
        1,
        "a literal of the repository"
    );
    let colored = config("model.env_reads.color_env");
    assert_eq!(colored.node_color, None);
    assert!(colored.allowed_rules.is_empty(), "{colored:?}");
    assert!(colored.from_environment.contains_key("node_color"));
    assert!(colored.from_environment.contains_key("allowed_rules"));
    let plain_colored = config("model.env_reads.color_plain");
    assert_eq!(plain_colored.node_color.as_deref(), Some("red"));
    assert_eq!(plain_colored.allowed_rules, ["table-keys"]);
    let plain = config("model.env_reads.plain_alias");
    assert_eq!(
        plain.shard_key,
        ["plain"],
        "a macro named and a variable called that read nothing"
    );
    // Macros of the same name in another package: the root project's own decides.
    for model in ["same_name_root", "same_dispatch_root"] {
        let own = config(&format!("model.env_reads.{model}"));
        assert_eq!(
            own.shard_key,
            ["plain"],
            "{model}: the root's macro reads nothing"
        );
    }
    let packaged_macro = config("model.env_reads.same_name_package");
    assert!(packaged_macro.shard_key.is_empty());
    assert!(packaged_macro.from_environment.contains_key("shard_key"));
    let named = config("model.env_reads.name_in_a_string_only");
    assert_eq!(
        named.shard_key,
        ["plain"],
        "a name in a string reads nothing"
    );
    // A default tells the reader the variable's value when the variable sets it.
    for model in ["storage_default", "storage_other"] {
        let stored = config(&format!("model.env_reads.{model}"));
        assert!(
            stored.from_environment.contains_key("storage_type"),
            "{model}"
        );
    }
    let untouched_storage = config("model.env_reads.untouched");
    assert!(
        !untouched_storage
            .from_environment
            .contains_key("storage_type")
    );
    let table = config("source.env_reads.raw.items");
    assert!(
        table.tags.is_empty(),
        "the parent source's config: {table:?}"
    );
    assert!(table.from_environment.contains_key("tags"));
    let packaged = config("model.pkg_env.pkg_model");
    assert!(
        packaged.tags.is_empty(),
        "the package's own dbt_project.yml: {packaged:?}"
    );
    assert!(packaged.from_environment.contains_key("tags"));
    // What a model is built as is one of a closed list of words: it is never dropped.
    let ephemeral = config("model.env_reads.mat_ephemeral_by_variable");
    assert_eq!(
        ephemeral.materialization,
        s2_project::Materialization::Ephemeral
    );
    assert!(!ephemeral.from_environment.contains_key("materialized"));
    let known = config("model.env_reads.mat_from_the_environment");
    assert_eq!(known.materialization, s2_project::Materialization::Table);
    assert_eq!(known.chunks, Some(4), "a literal beside it is kept");
    let folder = config("model.env_reads.in_folder");
    assert!(folder.sort_key.is_empty());
    assert_eq!(
        written(&folder, "sort_key"),
        Some(Some("{{ env_var('S2_READS_TOKEN') }}".to_string()))
    );
    let properties = config("model.env_reads.props_env");
    assert!(properties.tags.is_empty());
    assert_eq!(
        written(&properties, "tags"),
        Some(Some("{{ env_var('S2_READS_TOKEN') }}".to_string()))
    );
    for seed in ["bom_read", "bom_plain"] {
        let kept = config(&format!("seed.env_reads.{seed}"));
        assert_eq!(kept.tags, ["kept"], "{seed}: a file with a byte order mark");
        assert!(kept.from_environment.is_empty(), "{seed}");
    }
    let seed = config("seed.env_reads.seed_env");
    assert!(seed.tags.is_empty() && seed.from_environment.contains_key("tags"));
    assert_eq!(config("seed.env_reads.seed_plain").tags, ["plain"]);
    let snap = config("snapshot.env_reads.snap_env");
    assert!(snap.tags.is_empty() && snap.from_environment.contains_key("tags"));
    let untouched = config("model.env_reads.untouched");
    assert_eq!(
        (untouched.shard_key, untouched.tags),
        (vec!["a".to_string()], vec!["x".to_string()])
    );
}

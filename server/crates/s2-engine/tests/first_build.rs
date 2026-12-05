//! The second render of an incremental model is its first build: its own table does
//! not exist yet, whatever `full_refresh` says. On a copy of `fixtures/live_shop` with
//! two models that opt out of full refreshes.
//!
//! A plain `main`: the environment is set before any thread exists, and the fork
//! allows one project per process.

use std::path::{Path, PathBuf};

use s2_engine::{EngineMessages, EngineOptions, EngineProject};
use s2_project::{NodeId, ProjectSnapshot, ProjectSource, RenderVariant};

const OPTED_OUT: &str = "{{ config(materialized='incremental', full_refresh=false) }}

select order_id, ordered_at
from {{ ref('stg_orders') }}
{% if is_incremental() %}
where ordered_at > (select max(ordered_at) from {{ this }})
{% endif %}
";

const OPTED_OUT_IN_YAML: &str = "{{ config(materialized='incremental') }}

select order_id, ordered_at
from {{ ref('stg_orders') }}
{% if is_incremental() %}
where ordered_at > (select max(ordered_at) from {{ this }})
{% endif %}
";

const PROPERTIES: &str = "version: 2

models:
  - name: opted_out_in_yaml
    config:
      full_refresh: false
";

fn main() {
    for (name, value) in [
        ("SINGLESTORE_HOST", "127.0.0.1"),
        ("SINGLESTORE_USER", "dbt_s2_dev"),
        ("SINGLESTORE_PASS", "not-used"),
        ("SINGLESTORE_DB", "dbt_s2_fixture"),
        ("DBT_ALLOW_EXPERIMENTAL_ADAPTERS", "true"),
    ] {
        // SAFETY: no other thread exists yet.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var(name, value)
        };
    }
    println!("\nrunning 2 tests");
    let scratch = std::env::temp_dir()
        .join(format!("dbt-s2-engine-first-build-{}", std::process::id()));
    let project = prepare_project(&scratch.join("project"));
    let options = EngineOptions::for_project(&project)
        .cache_in(&scratch.join("cache"))
        .messages(EngineMessages::Hidden);
    let mut engine = EngineProject::open(options).expect("open");
    let snapshot = engine.load_project().expect("load");
    a_model_that_opts_out_of_full_refresh_still_has_a_first_build_render(&snapshot);
    println!(
        "test a_model_that_opts_out_of_full_refresh_still_has_a_first_build_render ... ok"
    );
    the_second_render_of_other_incremental_models_is_unchanged(&snapshot);
    println!("test the_second_render_of_other_incremental_models_is_unchanged ... ok");
    println!("\ntest result: ok. 2 passed; 0 failed\n");
    let _ = std::fs::remove_dir_all(&scratch);
}

fn render(snapshot: &ProjectSnapshot, model: &str, variant: RenderVariant) -> String {
    let id = NodeId(format!("model.live_shop.{model}"));
    snapshot.nodes[&id]
        .find_render(variant)
        .unwrap_or_else(|| panic!("{model} has no {variant:?} render"))
        .sql
        .clone()
}

fn a_model_that_opts_out_of_full_refresh_still_has_a_first_build_render(
    snapshot: &ProjectSnapshot,
) {
    for model in ["opted_out", "opted_out_in_yaml"] {
        let own = format!("`dbt_s2_fixture`.`{model}`");
        let normal = render(snapshot, model, RenderVariant::Normal);
        assert!(
            normal.contains(&own),
            "{model}: the run reads its table\n{normal}"
        );
        let first_build = render(snapshot, model, RenderVariant::FullRefresh);
        assert!(
            !first_build.contains(&own),
            "{model}: the first build reads its own table\n{first_build}"
        );
        assert!(
            first_build.contains("`dbt_s2_fixture`.`stg_orders`"),
            "{first_build}"
        );
    }
}

fn the_second_render_of_other_incremental_models_is_unchanged(
    snapshot: &ProjectSnapshot,
) {
    let expected = "\n\nselect\n    order_id,\n    customer_id,\n    amount,\n    \
                    status,\n    ordered_at\nfrom `dbt_s2_fixture`.`stg_orders`\n";
    let first_build =
        render(snapshot, "orders_incremental", RenderVariant::FullRefresh);
    assert_eq!(first_build.trim_end(), expected.trim_end());
    let normal = render(snapshot, "orders_incremental", RenderVariant::Normal);
    assert!(
        normal.contains("from `dbt_s2_fixture`.`orders_incremental`"),
        "{normal}"
    );
}

fn prepare_project(to: &Path) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/live_shop");
    copy_directory(&from, to);
    let marts = to.join("models/marts");
    std::fs::write(marts.join("opted_out.sql"), OPTED_OUT).unwrap();
    std::fs::write(marts.join("opted_out_in_yaml.sql"), OPTED_OUT_IN_YAML).unwrap();
    std::fs::write(marts.join("opted_out.yml"), PROPERTIES).unwrap();
    to.to_path_buf()
}

fn copy_directory(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_directory(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

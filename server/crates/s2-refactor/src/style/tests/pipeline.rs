//! *Refactor File* on the models of `style_vault`: what it writes, what it leaves,
//! and that each step is proven.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::golden::{fixture, golden};
use crate::style::pipeline::{FileOutcome, FileRefactoring, StyleOptions, refactor_file};
use crate::style::report::Connectivity;
use crate::tests::vault::{Vault, read_fixture_files};
use crate::{StyleRule, StyleSettings, apply_edits, read_project_file};

/// The vault's files, without the model whose Jinja the test renderer does not know
/// (`target.name`: the session tests render it with the engine), and with one that
/// has a block it knows.
pub(crate) fn style_vault() -> Vault {
    let mut files = read_fixture_files("style_vault");
    files.remove(Path::new("models/marts/order_blocks.sql"));
    files.insert(
        PathBuf::from("models/marts/order_updates.sql"),
        "select o.order_id, nvl(o.amount, 0) as amount\nfrom {{ ref('stg_orders') }} as o\n{% if is_incremental() %}\nwhere o.status <> 'x'\n{% endif %}\n".to_string(),
    );
    files.insert(
        PathBuf::from("models/marts/marts.yml"),
        "version: 2\n\nmodels:\n  - name: order_updates\n    config:\n      materialized: incremental\n".to_string(),
    );
    Vault::from_files(files)
}

pub(crate) fn settings_of(vault: &Vault) -> StyleSettings {
    read_project_file(vault.text("dbt_s2.yml")).settings
}

pub(crate) fn refactor(vault: &Vault, path: &str, settings: &StyleSettings) -> FileRefactoring {
    let switched_off = BTreeSet::new();
    let options = StyleOptions {
        settings,
        switched_off: &switched_off,
        connectivity: Connectivity::Offline,
    };
    refactor_file(&vault.world(), Path::new(path), &options)
}

/// The file with the edits of the refactoring made.
pub(crate) fn apply(vault: &Vault, path: &str, refactoring: &FileRefactoring) -> String {
    let changes = refactoring.changes.as_ref().expect("a change");
    apply_edits(vault.text(path), &changes.edits)
}

const CUSTOMER_ORDERS: &str = "models/marts/customer_orders.sql";

#[test]
fn refactoring_the_golden_model_writes_the_golden_text() {
    let vault = style_vault();
    let refactoring = refactor(&vault, CUSTOMER_ORDERS, &settings_of(&vault));
    assert_eq!(refactoring.outcome, FileOutcome::Changes, "{}", refactoring.report);
    assert_eq!(apply(&vault, CUSTOMER_ORDERS, &refactoring), fixture("edit/style/customer_orders.after.sql"));
    assert_eq!(refactoring.report, golden("report", 0).replace("report", "report"));
    assert_eq!(refactoring.message, golden("messages", 0).replace("16 changes by 8 rules", "16 changes by 8 rules"));
}

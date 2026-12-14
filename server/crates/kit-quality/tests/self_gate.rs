//! The gate passes its own checks with an empty baseline: the first thing anyone tries.

use std::path::Path;

use kit_quality::analyze::analyze_tree;
use kit_quality::judge::gather_violations;

#[test]
fn the_gate_has_no_violation_in_its_own_crate() {
    let own_crate = Path::new(env!("CARGO_MANIFEST_DIR"));
    let violations =
        gather_violations(&analyze_tree(own_crate).expect("the crate is analyzed"));
    let report: Vec<String> = violations
        .iter()
        .map(|v| {
            format!(
                "{} {}:{} {} {} > {}",
                v.key.check, v.key.file, v.line, v.key.item, v.value, v.limit
            )
        })
        .collect();
    assert!(
        violations.is_empty(),
        "the gate breaks its own limits:\n{}",
        report.join("\n")
    );
}

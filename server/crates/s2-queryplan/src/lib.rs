//! SingleStore's plans as a tree: `EXPLAIN JSON`, and `SHOW PROFILE JSON` with the
//! rows and time each step took. Steps that move rows between leaves are flagged with
//! one plain sentence. Pure: nothing here connects.

use serde::Deserialize;
use serde_json::{Map, Value};

/// The deepest plan read, in steps. Reading it takes a deep stack: callers run on
/// `s2_sql::WORK_STACK_BYTES`.
pub const MAX_PLAN_DEPTH: usize = 1_000;
/// The deepest nesting of brackets read, whatever they hold: two levels of JSON per
/// step, and a few more for the list and a step's own values.
const MAX_PLAN_NESTING: usize = 2 * MAX_PLAN_DEPTH + 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanTree {
    pub roots: Vec<PlanNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanNode {
    /// The engine's name of the step, as it gives it: `ColumnStoreScan`, `HashJoin`.
    pub operator: String,
    /// What the step works on, in the engine's words: a table, a join condition.
    pub detail: Option<String>,
    pub estimated_rows: Option<u64>,
    /// From a profile.
    pub actual_rows: Option<u64>,
    pub actual_millis: Option<u64>,
    pub scan: Option<ScannedTable>,
    pub flag: Option<PlanFlag>,
    /// The engine's cost of a step that moves rows.
    pub estimated_cost: Option<u64>,
    /// From a profile: what the step sent over the network.
    pub network_bytes: Option<u64>,
    /// Every value the engine gave for the step but its inputs, by name.
    pub fields: Vec<PlanField>,
    pub children: Vec<PlanNode>,
}

/// One value of a step, in text: `est_table_rows` `400000`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanField {
    pub name: String,
    pub value: String,
}

/// The table a scan reads; a scan of a step's own result (`TableScan r2`) has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedTable {
    pub database: Option<String>,
    pub table: String,
    pub alias: Option<String>,
    pub estimated_table_rows: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanFlag {
    /// Rows are sent between leaves, regrouped on other columns.
    Repartition,
    /// One side is copied to every leaf.
    Broadcast,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFinding {
    /// Child indexes from a root: `[0, 0, 3]`.
    pub path: Vec<usize>,
    pub flag: PlanFlag,
    pub sentence: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    #[error("the plan is not JSON ({0})")]
    NotJson(String),
    #[error("the plan has no `{0}` list of steps")]
    NoSteps(&'static str),
    #[error("the plan is more than 1,000 steps deep, the most dbt S2 reads")]
    TooDeep,
    #[error("the plan nests more than 2,008 levels of brackets, the most dbt S2 reads")]
    TooNested,
}

pub fn read_explain_json(json: &str) -> Result<PlanTree, PlanError> {
    read_steps(json, "explain")
}

/// The same tree with what each step did: rows and milliseconds.
pub fn read_profile_json(json: &str) -> Result<PlanTree, PlanError> {
    read_steps(json, "profile")
}

fn read_steps(json: &str, key: &'static str) -> Result<PlanTree, PlanError> {
    if measure_nesting(json) > MAX_PLAN_NESTING {
        return Err(PlanError::TooNested);
    }
    let not_json = |error: serde_json::Error| PlanError::NotJson(error.to_string());
    let mut deserializer = serde_json::Deserializer::from_str(json);
    deserializer.disable_recursion_limit();
    let value = Value::deserialize(&mut deserializer).map_err(not_json)?;
    deserializer.end().map_err(not_json)?;
    let steps = value
        .get(key)
        .and_then(Value::as_array)
        .ok_or(PlanError::NoSteps(key))?;
    let tree = PlanTree {
        roots: steps
            .iter()
            .filter_map(Value::as_object)
            .map(read_node)
            .collect(),
    };
    match tree.roots.iter().map(measure_depth).max().unwrap_or(0) > MAX_PLAN_DEPTH {
        true => Err(PlanError::TooDeep),
        false => Ok(tree),
    }
}

/// The deepest nesting of brackets outside strings.
fn measure_nesting(json: &str) -> usize {
    let (mut depth, mut deepest, mut in_string, mut escaped) =
        (0usize, 0, false, false);
    for byte in json.bytes() {
        match (in_string, byte) {
            (true, _) if escaped => escaped = false,
            (true, b'\\') => escaped = true,
            (true, b'"') | (false, b'"') => in_string = !in_string,
            (false, b'{' | b'[') => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            (false, b'}' | b']') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

fn measure_depth(node: &PlanNode) -> usize {
    1 + node.children.iter().map(measure_depth).max().unwrap_or(0)
}

fn read_node(step: &Map<String, Value>) -> PlanNode {
    let operator =
        text(step, "executor").unwrap_or_else(|| "(unnamed step)".to_string());
    let children = step
        .get("inputs")
        .and_then(Value::as_array)
        .map(|inputs| {
            inputs
                .iter()
                .filter_map(Value::as_object)
                .map(read_node)
                .collect()
        })
        .unwrap_or_default();
    let scan = text(step, "table")
        .zip(text(step, "db"))
        .filter(|_| operator.ends_with("Scan"))
        .map(|(table, database)| ScannedTable {
            database: Some(database),
            table,
            alias: text(step, "alias"),
            estimated_table_rows: number(step.get("est_table_rows")),
        });
    let flag = match operator.as_str() {
        "Repartition" => Some(PlanFlag::Repartition),
        "Broadcast" => Some(PlanFlag::Broadcast),
        _ => None,
    };
    PlanNode {
        detail: describe_detail(step, scan.as_ref()),
        estimated_rows: number(step.get("est_rows")),
        actual_rows: step
            .get("actual_row_count")
            .and_then(|count| number(count.get("value"))),
        actual_millis: step
            .get("actual_total_time")
            .and_then(|time| number(time.get("value"))),
        estimated_cost: number(step.get("est_select_cost")),
        network_bytes: step
            .get("network_traffic")
            .and_then(|traffic| number(traffic.get("value"))),
        fields: read_fields(step),
        operator,
        scan,
        flag,
        children,
    }
}

/// `dbt_s2_fixture.orders AS o`, `r1.customer_id = o.customer_id`, `shard key region`.
fn describe_detail(
    step: &Map<String, Value>,
    scan: Option<&ScannedTable>,
) -> Option<String> {
    if let Some(scan) = scan {
        let name = match &scan.database {
            Some(database) => format!("{database}.{}", scan.table),
            None => scan.table.clone(),
        };
        return Some(match &scan.alias {
            Some(alias) if *alias != scan.table => format!("{name} AS {alias}"),
            _ => name,
        });
    }
    let mut parts = Vec::new();
    if let Some(condition) = texts(step, "condition") {
        parts.push(condition.join(" and "));
    }
    if let Some(groups) = texts(step, "groups") {
        parts.push(format!("by {}", groups.join(", ")));
    }
    if let Some(keys) = texts(step, "shard_key") {
        parts.push(format!("shard key {}", keys.join(", ")));
    }
    if let (Some(alias), true) = (text(step, "alias"), parts.is_empty()) {
        parts.push(format!("AS {alias}"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// What a field is counted in. The engine's own text profile shows these units
/// (`exec_time: 5ms`, `network_traffic: 999.744995 KB` for a value of 999745).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Plain,
    Milliseconds,
    Bytes,
}

impl Unit {
    fn of_field(name: &str) -> Unit {
        match name {
            "actual_total_time" | "network_time" | "start_time" | "end_time" => {
                Unit::Milliseconds
            }
            "network_traffic" | "memory_usage" => Unit::Bytes,
            _ => Unit::Plain,
        }
    }

    fn follow(self, quantity: String) -> String {
        match self {
            Unit::Plain => quantity,
            Unit::Milliseconds => format!("{quantity} ms"),
            Unit::Bytes => format!("{quantity} bytes"),
        }
    }
}

/// Each value of a step but its inputs, by name; a value of nothing is none.
fn read_fields(step: &Map<String, Value>) -> Vec<PlanField> {
    step.iter()
        .filter(|(name, _)| name.as_str() != "inputs")
        .filter_map(|(name, value)| {
            let described = match name.as_str() {
                "out" => describe_outputs(value),
                _ => describe_value(value, Unit::of_field(name)),
            };
            described.map(|value| PlanField {
                name: name.clone(),
                value,
            })
        })
        .collect()
}

fn describe_value(value: &Value, unit: Unit) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(yes) => Some(if *yes { "yes" } else { "no" }.to_string()),
        Value::Number(number) => Some(unit.follow(format_number(number))),
        Value::String(text) => (!text.is_empty()).then(|| text.clone()),
        Value::Array(items) => describe_list(items, unit),
        Value::Object(object) if object.contains_key("value") => {
            describe_spread(object, unit)
        }
        Value::Object(object) => describe_pairs(object, unit),
    }
}

fn describe_list(items: &[Value], unit: Unit) -> Option<String> {
    let separator = match items.iter().any(Value::is_object) {
        true => "; ",
        false => ", ",
    };
    let described: Vec<String> = items
        .iter()
        .filter_map(|item| describe_value(item, unit))
        .collect();
    (!described.is_empty()).then(|| described.join(separator))
}

fn describe_pairs(object: &Map<String, Value>, unit: Unit) -> Option<String> {
    let pairs: Vec<String> = object
        .iter()
        .filter_map(|(key, value)| {
            describe_value(value, unit).map(|text| format!("{key} {text}"))
        })
        .collect();
    (!pairs.is_empty()).then(|| pairs.join(", "))
}

/// A step's `out` list: `SUM(o.amount) AS amount`, `c.region`.
fn describe_outputs(outputs: &Value) -> Option<String> {
    let columns: Vec<String> = outputs
        .as_array()?
        .iter()
        .filter_map(describe_output)
        .collect();
    (!columns.is_empty()).then(|| columns.join(", "))
}

fn describe_output(output: &Value) -> Option<String> {
    let projection = output
        .get("projection")?
        .as_str()
        .filter(|projection| !projection.is_empty())?;
    Some(match output.get("alias").and_then(Value::as_str) {
        Some(alias) if !alias.is_empty() && alias != projection => {
            format!("{projection} AS {alias}")
        }
        _ => projection.to_string(),
    })
}

/// `50,000 (avg 6,250, max 50,000 at partition 7, std dev 16,535.95)`: a total, then
/// how the partitions shared it.
fn describe_spread(spread: &Map<String, Value>, unit: Unit) -> Option<String> {
    let quantity = |key: &str| describe_value(spread.get(key)?, unit);
    let busiest = |max: String| match spread.get("maxPartition") {
        Some(Value::Number(partition)) => {
            format!("max {max} at partition {}", format_number(partition))
        }
        _ => format!("max {max}"),
    };
    let mut parts = Vec::new();
    parts.extend(quantity("avg").map(|avg| format!("avg {avg}")));
    parts.extend(quantity("max").map(busiest));
    parts.extend(quantity("stddev").map(|spread| format!("std dev {spread}")));
    let total = quantity("value")?;
    Some(match parts.is_empty() {
        true => total,
        false => format!("{total} ({})", parts.join(", ")),
    })
}

/// `1,200`, `-3`, `0.5`: at most two decimals.
fn format_number(number: &serde_json::Number) -> String {
    if let Some(whole) = number.as_u64() {
        return group_thousands(whole);
    }
    let rounded = format!("{:.2}", number.as_f64().unwrap_or_default());
    let (whole, fraction) = rounded.split_once('.').unwrap_or((&rounded, ""));
    let (sign, digits) = whole
        .strip_prefix('-')
        .map_or(("", whole), |rest| ("-", rest));
    let digits = digits.parse().map_or(digits.to_string(), group_thousands);
    match fraction.trim_end_matches('0') {
        "" => format!("{sign}{digits}"),
        fraction => format!("{sign}{digits}.{fraction}"),
    }
}

fn text(step: &Map<String, Value>, key: &str) -> Option<String> {
    step.get(key).and_then(Value::as_str).map(str::to_string)
}

fn texts(step: &Map<String, Value>, key: &str) -> Option<Vec<String>> {
    let list: Vec<String> = step
        .get(key)?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    (!list.is_empty()).then_some(list)
}

/// The engine writes most numbers as text.
fn number(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => number
            .as_u64()
            .or_else(|| number.as_f64().map(|n| n as u64)),
        Value::String(text) => text.replace(',', "").parse().ok(),
        _ => None,
    }
}

/// Every flagged step, depth first, with its sentence.
pub fn gather_plan_findings(tree: &PlanTree) -> Vec<PlanFinding> {
    let mut findings = Vec::new();
    for (index, root) in tree.roots.iter().enumerate() {
        gather_findings_under(root, vec![index], &mut findings);
    }
    findings
}

fn gather_findings_under(
    node: &PlanNode,
    path: Vec<usize>,
    findings: &mut Vec<PlanFinding>,
) {
    if let Some(flag) = node.flag {
        findings.push(PlanFinding {
            path: path.clone(),
            flag,
            sentence: describe_flag(node, flag),
        });
    }
    for (index, child) in node.children.iter().enumerate() {
        let mut below = path.clone();
        below.push(index);
        gather_findings_under(child, below, findings);
    }
}

/// The sentence a flagged step carries.
pub fn describe_flag(node: &PlanNode, flag: PlanFlag) -> String {
    match flag {
        PlanFlag::Repartition => {
            let keys = node
                .detail
                .as_deref()
                .and_then(|detail| {
                    detail
                        .split(" · ")
                        .find_map(|part| part.strip_prefix("shard key "))
                })
                .map(|keys| format!(" on {keys}"))
                .unwrap_or_default();
            format!(
                "Rows are sent between leaves to be regrouped{keys}: the tables are not \
                 sharded on the columns this step joins or groups on."
            )
        }
        PlanFlag::Broadcast => {
            let what = find_first_scan(node)
                .map(|scan| scan.table.clone())
                .unwrap_or_else(|| "this side".to_string());
            format!(
                "Every row of {what} is copied to every leaf, so that the join can run \
                 beside the other table's rows."
            )
        }
    }
}

fn find_first_scan(node: &PlanNode) -> Option<&ScannedTable> {
    node.scan
        .as_ref()
        .or_else(|| node.children.iter().find_map(find_first_scan))
}

/// The plan's estimate of the rows its scans read, summed.
pub fn estimate_rows_read(tree: &PlanTree) -> u64 {
    fn under(node: &PlanNode) -> u64 {
        let own = node
            .scan
            .as_ref()
            .and_then(|scan| scan.estimated_table_rows)
            .unwrap_or_default();
        node.children
            .iter()
            .map(under)
            .fold(own, u64::saturating_add)
    }
    tree.roots.iter().map(under).fold(0, u64::saturating_add)
}

#[cfg(test)]
mod tests;

/// One line per step, indented by depth: operator, detail, estimated and actual rows,
/// time; a flagged step's sentence on the line below it.
pub fn render_plan_text(tree: &PlanTree) -> String {
    fn render(node: &PlanNode, depth: usize, text: &mut String) {
        let indent = "  ".repeat(depth);
        let mut parts = vec![node.operator.clone()];
        parts.extend(node.detail.clone());
        if let Some(rows) = node.estimated_rows {
            parts.push(format!("est {}", group_thousands(rows)));
        }
        if let Some(rows) = node.actual_rows {
            parts.push(format!("{} rows", group_thousands(rows)));
        }
        if let Some(millis) = node.actual_millis {
            parts.push(format!("{millis} ms"));
        }
        text.push_str(&format!("{indent}{}\n", parts.join("  ")));
        if let Some(flag) = node.flag {
            text.push_str(&format!("{indent}  ! {}\n", describe_flag(node, flag)));
        }
        for child in &node.children {
            render(child, depth + 1, text);
        }
    }
    let mut text = String::new();
    for root in &tree.roots {
        render(root, 0, &mut text);
    }
    text
}

/// `400,000`.
pub fn group_thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

//! The outline of a file that creates procedures, functions and pipelines, in plain
//! words. Goldens: `fixtures/edit/goldens/procedures.md`, section `outline`.

use s2_sql::{
    Created, Declared, DeclaredRole, Pipeline, PipelineOptionKind, Routine,
    RoutineFile, RoutineKind, Step, StepKind, TargetKind, TextSpan,
};

/// What an outline item is, so the editor can choose an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineKind {
    Routine,
    Pipeline,
    /// The source, an option or the target of a pipeline.
    PipelinePart,
    Parameter,
    Variable,
    /// A block, a loop, a branch.
    Structure,
    Statement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub name: String,
    pub detail: Option<String>,
    pub kind: OutlineKind,
    /// The whole of it.
    pub range: TextSpan,
    /// What the editor selects when the item is chosen.
    pub selection: TextSpan,
    pub children: Vec<OutlineItem>,
}

/// The longest piece of the file's own words an item shows.
const MOST_CHARACTERS: usize = 40;

/// Each procedure, function and pipeline of the file with what is in it.
pub fn describe_routine_outline(text: &str, file: &RoutineFile) -> Vec<OutlineItem> {
    file.created
        .iter()
        .map(|created| match created {
            Created::Routine(routine) => describe_routine(text, routine),
            Created::Pipeline(pipeline) => describe_pipeline(pipeline),
        })
        .collect()
}

fn describe_pipeline(pipeline: &Pipeline) -> OutlineItem {
    let part = |name: &str, detail: String, range: TextSpan| OutlineItem {
        name: name.to_string(),
        detail: Some(detail),
        kind: OutlineKind::PipelinePart,
        range,
        selection: range,
        children: Vec::new(),
    };
    let mut children = Vec::new();
    if let Some(source) = &pipeline.source {
        children.push(part(
            "source",
            format!("{} {}", source.kind, source.location),
            source.span,
        ));
    }
    for option in &pipeline.options {
        let value = option.value.clone();
        let (name, detail) = match option.kind {
            PipelineOptionKind::BatchInterval => {
                ("batch interval", format!("{value} milliseconds"))
            }
            PipelineOptionKind::MaxPartitionsPerBatch => {
                ("most partitions per batch", value)
            }
            PipelineOptionKind::MaxRetriesPerBatchPartition => {
                ("most retries per partition", value)
            }
            PipelineOptionKind::MaxOffsetsPerBatchPartition => {
                ("most offsets per partition", value)
            }
            PipelineOptionKind::ResourcePool => ("resource pool", value),
            PipelineOptionKind::OutOfOrderOptimization => {
                ("out-of-order optimization", value)
            }
            PipelineOptionKind::Transform => ("transform", value),
        };
        children.push(part(name, detail, option.span));
    }
    if let Some(target) = &pipeline.target {
        let kind = match target.kind {
            TargetKind::Table => "table",
            TargetKind::Procedure => "procedure",
        };
        children.push(part(
            "target",
            format!("{kind} {}", target.name),
            target.span,
        ));
    }
    children.sort_by_key(|item| item.range.start);
    OutlineItem {
        name: pipeline.name.clone(),
        detail: Some("pipeline".to_string()),
        kind: OutlineKind::Pipeline,
        range: pipeline.span,
        selection: pipeline.name_at,
        children,
    }
}

fn describe_routine(text: &str, routine: &Routine) -> OutlineItem {
    let kind = match routine.kind {
        RoutineKind::Procedure => "procedure".to_string(),
        RoutineKind::Function => match &routine.returns {
            Some(returns) => format!("function · returns {returns}"),
            None => "function".to_string(),
        },
    };
    let mut children: Vec<OutlineItem> =
        routine.parameters.iter().map(describe_declared).collect();
    if let Some(body) = &routine.body {
        children.extend(describe_contents(text, body));
    }
    children.sort_by_key(|item| item.range.start);
    OutlineItem {
        name: routine.name.clone(),
        detail: Some(kind),
        kind: OutlineKind::Routine,
        range: routine.span,
        selection: routine.name_at,
        children,
    }
}

fn describe_declared(declared: &Declared) -> OutlineItem {
    let role = match declared.role {
        DeclaredRole::Parameter => "parameter",
        DeclaredRole::Variable => "variable",
        DeclaredRole::LoopVariable => "loop variable",
    };
    let detail = match &declared.data_type {
        Some(data_type) => format!("{role} · {data_type}"),
        None => role.to_string(),
    };
    OutlineItem {
        name: declared.name.clone(),
        detail: Some(detail),
        kind: match declared.role {
            DeclaredRole::Parameter => OutlineKind::Parameter,
            _ => OutlineKind::Variable,
        },
        range: declared.span,
        selection: declared.at,
        children: Vec::new(),
    }
}

/// The variables of a block and its steps; a block of the routine itself adds no level.
fn describe_contents(text: &str, block: &Step) -> Vec<OutlineItem> {
    let declares = matches!(block.kind, StepKind::Block { .. });
    let mut items: Vec<OutlineItem> = match declares {
        true => block.declared.iter().map(describe_declared).collect(),
        false => Vec::new(),
    };
    items.extend(block.children.iter().map(|step| describe_step(text, step)));
    items
}

fn describe_step(text: &str, step: &Step) -> OutlineItem {
    let written = |span: TextSpan| {
        text.get(span.start..span.end)
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let head = written(step.head);
    let (name, detail, kind) = match &step.kind {
        StepKind::Set { target } => {
            (format!("set {target}"), Some(head), OutlineKind::Statement)
        }
        StepKind::Insert { table } => {
            (format!("insert into {table}"), None, OutlineKind::Statement)
        }
        StepKind::Update { table } => {
            (format!("update {table}"), None, OutlineKind::Statement)
        }
        StepKind::Delete { table } => {
            (format!("delete from {table}"), None, OutlineKind::Statement)
        }
        StepKind::Query => (
            "run a query".to_string(),
            Some(head),
            OutlineKind::Statement,
        ),
        StepKind::SendRows => (
            "send rows to the caller".to_string(),
            Some(head),
            OutlineKind::Statement,
        ),
        StepKind::Call { name } => {
            (format!("call {name}"), None, OutlineKind::Statement)
        }
        StepKind::If { condition } => {
            (format!("if {condition}"), None, OutlineKind::Structure)
        }
        StepKind::ElseIf { condition } => {
            (format!("else if {condition}"), None, OutlineKind::Structure)
        }
        StepKind::Else => ("else".to_string(), None, OutlineKind::Structure),
        StepKind::Repeat => ("repeat".to_string(), None, OutlineKind::Structure),
        StepKind::RepeatWhile { condition } => (
            format!("repeat while {condition}"),
            None,
            OutlineKind::Structure,
        ),
        StepKind::ForEach { variable } => (
            format!("for each {variable}"),
            Some(head),
            OutlineKind::Structure,
        ),
        StepKind::Case { operand } => (
            format!("case {operand}").trim_end().to_string(),
            None,
            OutlineKind::Structure,
        ),
        StepKind::When { value } => {
            (format!("when {value}"), None, OutlineKind::Structure)
        }
        StepKind::Block { label } => (
            match label {
                Some(label) => format!("block {label}"),
                None => "block".to_string(),
            },
            None,
            OutlineKind::Structure,
        ),
        StepKind::OnError { conditions } => (
            format!("on error {conditions}"),
            None,
            OutlineKind::Structure,
        ),
        StepKind::Return { value } => (
            format!("return {value}").trim_end().to_string(),
            None,
            OutlineKind::Statement,
        ),
        StepKind::Leave => (
            "leave the loop".to_string(),
            Some(head),
            OutlineKind::Statement,
        ),
        StepKind::Next => (
            "go to the next round".to_string(),
            Some(head),
            OutlineKind::Statement,
        ),
        StepKind::Raise => (
            "raise an error".to_string(),
            Some(head),
            OutlineKind::Statement,
        ),
        StepKind::Other { word } => (word.clone(), Some(head), OutlineKind::Statement),
    };
    let name = cut(&name);
    let detail = detail
        .map(|detail| cut(&detail))
        .filter(|detail| !detail.eq_ignore_ascii_case(&name));
    OutlineItem {
        name,
        detail,
        kind,
        range: step.span,
        selection: step.head,
        children: describe_contents(text, step),
    }
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(MOST_CHARACTERS) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

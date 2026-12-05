//! The rules, their names, severities and explanations.

use crate::explanations::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rule {
    ChunkJoin,
    ChunkRepeat,
    ChunkGroup,
    ChunkWindow,
    ChunkLimit,
    ChunkNoKey,
    ChunkOutput,
    KeyColumn,
    TableKeys,
    ShardKey,
    YamlColumn,
    ContractColumn,
    SelectStar,
}

/// Ordered from most to least serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
    Hint,
}

impl Severity {
    pub fn id(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Hint => "hint",
        }
    }
}

impl Rule {
    /// In the order of the rules table.
    pub const ALL: [Rule; 13] = [
        Rule::ChunkJoin,
        Rule::ChunkRepeat,
        Rule::ChunkGroup,
        Rule::ChunkWindow,
        Rule::ChunkLimit,
        Rule::ChunkNoKey,
        Rule::ChunkOutput,
        Rule::KeyColumn,
        Rule::TableKeys,
        Rule::ShardKey,
        Rule::YamlColumn,
        Rule::ContractColumn,
        Rule::SelectStar,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Rule::ChunkJoin => "chunk-join",
            Rule::ChunkRepeat => "chunk-repeat",
            Rule::ChunkGroup => "chunk-group",
            Rule::ChunkWindow => "chunk-window",
            Rule::ChunkLimit => "chunk-limit",
            Rule::ChunkNoKey => "chunk-no-key",
            Rule::ChunkOutput => "chunk-output",
            Rule::KeyColumn => "key-column",
            Rule::TableKeys => "table-keys",
            Rule::ShardKey => "shard-key",
            Rule::YamlColumn => "yaml-column",
            Rule::ContractColumn => "contract-column",
            Rule::SelectStar => "select-star",
        }
    }

    /// By its name, without case.
    pub fn parse(name: &str) -> Option<Rule> {
        Rule::ALL
            .into_iter()
            .find(|rule| rule.id().eq_ignore_ascii_case(name.trim()))
    }

    pub fn severity(self) -> Severity {
        match self {
            Rule::ChunkNoKey
            | Rule::KeyColumn
            | Rule::TableKeys
            | Rule::ContractColumn => Severity::Error,
            Rule::ShardKey | Rule::SelectStar => Severity::Hint,
            _ => Severity::Warning,
        }
    }

    /// One line of the rules table.
    pub fn summary(self) -> &'static str {
        match self {
            Rule::ChunkJoin => {
                "a join between two chunk-filtered inputs that does not match their \
                 filter columns"
            }
            Rule::ChunkRepeat => "rows that every chunk of a rebuild returns again",
            Rule::ChunkGroup => {
                "a GROUP BY, DISTINCT or aggregate that leaves out the chunk key"
            }
            Rule::ChunkWindow => "a window that is not partitioned by the chunk key",
            Rule::ChunkLimit => "a LIMIT in a chunked rebuild",
            Rule::ChunkNoKey => "chunks with nothing to split on",
            Rule::ChunkOutput => "chunks that split the result instead of the inputs",
            Rule::KeyColumn => {
                "a key setting that names a column the model does not return"
            }
            Rule::TableKeys => "key settings that SingleStore refuses together",
            Rule::ShardKey => "a shard key that the joins on the table do not use",
            Rule::YamlColumn => "a column the YAML lists and the SQL does not return",
            Rule::ContractColumn => {
                "an enforced contract whose columns differ from the SQL"
            }
            Rule::SelectStar => "a star over a table whose columns are not known",
        }
    }

    /// The rules table: name, severity, summary.
    pub fn describe_table() -> String {
        Rule::ALL
            .iter()
            .map(|rule| {
                format!(
                    "{:<17}{:<9}{}",
                    rule.id(),
                    rule.severity().id(),
                    rule.summary()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The title of the editor's action that opens the rule's explanation.
pub fn describe_explain_action(rule: Rule) -> String {
    format!("Explain {}", rule.id())
}

/// What the rule finds, why it matters, what to do, and when it is wrong.
pub fn explain_rule(rule: Rule) -> &'static str {
    match rule {
        Rule::ChunkJoin => EXPLAIN_CHUNK_JOIN,
        Rule::ChunkRepeat => EXPLAIN_CHUNK_REPEAT,
        Rule::ChunkGroup => EXPLAIN_CHUNK_GROUP,
        Rule::ChunkWindow => EXPLAIN_CHUNK_WINDOW,
        Rule::ChunkLimit => EXPLAIN_CHUNK_LIMIT,
        Rule::ChunkNoKey => EXPLAIN_CHUNK_NO_KEY,
        Rule::ChunkOutput => EXPLAIN_CHUNK_OUTPUT,
        Rule::KeyColumn => EXPLAIN_KEY_COLUMN,
        Rule::TableKeys => EXPLAIN_TABLE_KEYS,
        Rule::ShardKey => EXPLAIN_SHARD_KEY,
        Rule::YamlColumn => EXPLAIN_YAML_COLUMN,
        Rule::ContractColumn => EXPLAIN_CONTRACT_COLUMN,
        Rule::SelectStar => EXPLAIN_SELECT_STAR,
    }
}

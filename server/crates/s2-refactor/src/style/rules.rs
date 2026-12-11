//! The style rules: ids, kinds, one-line summaries and the order they run in.

/// How a rule's rewrite is proven, or that it is not rewritten at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RuleKind {
    /// Two spellings of one thing: proven on the tree of the compiled SQL.
    Wording,
    /// The shape of the query changes: proven by rendering and tracing the model again.
    Structure,
    /// The other spelling may mean something else: found, never rewritten by
    /// *Refactor File*.
    Decide,
}

impl RuleKind {
    pub fn id(self) -> &'static str {
        match self {
            RuleKind::Wording => "wording",
            RuleKind::Structure => "structure",
            RuleKind::Decide => "decide",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StyleRule {
    NotEqual,
    AliasAs,
    JoinType,
    CastOperator,
    Coalesce,
    FunctionNames,
    TypeNames,
    CommentRemove,
    ImportsFirst,
    SubqueryToCte,
    FinalCte,
    QualifyColumns,
    CaseOverIf,
    CaseOverDecode,
    LengthBytes,
    PipesConcat,
    JoinUsing,
    CommaJoin,
    UnionDistinct,
    AvoidFunction,
    CastFunction,
}

impl StyleRule {
    /// In the order of the rules table.
    pub const ALL: [StyleRule; 21] = [
        StyleRule::NotEqual,
        StyleRule::AliasAs,
        StyleRule::JoinType,
        StyleRule::CastOperator,
        StyleRule::Coalesce,
        StyleRule::FunctionNames,
        StyleRule::TypeNames,
        StyleRule::CommentRemove,
        StyleRule::ImportsFirst,
        StyleRule::SubqueryToCte,
        StyleRule::FinalCte,
        StyleRule::QualifyColumns,
        StyleRule::CaseOverIf,
        StyleRule::CaseOverDecode,
        StyleRule::CastFunction,
        StyleRule::LengthBytes,
        StyleRule::PipesConcat,
        StyleRule::JoinUsing,
        StyleRule::CommaJoin,
        StyleRule::UnionDistinct,
        StyleRule::AvoidFunction,
    ];

    /// The order *Refactor File* applies them in: the structure rules, then the wording
    /// rules, then `comment-remove`.
    pub const PIPELINE: [StyleRule; 14] = [
        StyleRule::ImportsFirst,
        StyleRule::SubqueryToCte,
        StyleRule::FinalCte,
        StyleRule::QualifyColumns,
        StyleRule::CaseOverIf,
        StyleRule::CaseOverDecode,
        StyleRule::NotEqual,
        StyleRule::AliasAs,
        StyleRule::JoinType,
        StyleRule::CastOperator,
        StyleRule::Coalesce,
        StyleRule::FunctionNames,
        StyleRule::TypeNames,
        StyleRule::CommentRemove,
    ];

    pub fn id(self) -> &'static str {
        match self {
            StyleRule::NotEqual => "not-equal",
            StyleRule::AliasAs => "alias-as",
            StyleRule::JoinType => "join-type",
            StyleRule::CastOperator => "cast-operator",
            StyleRule::Coalesce => "coalesce",
            StyleRule::FunctionNames => "function-names",
            StyleRule::TypeNames => "type-names",
            StyleRule::CommentRemove => "comment-remove",
            StyleRule::ImportsFirst => "imports-first",
            StyleRule::SubqueryToCte => "subquery-to-cte",
            StyleRule::FinalCte => "final-cte",
            StyleRule::QualifyColumns => "qualify-columns",
            StyleRule::CaseOverIf => "case-over-if",
            StyleRule::CaseOverDecode => "case-over-decode",
            StyleRule::LengthBytes => "length-bytes",
            StyleRule::PipesConcat => "pipes-concat",
            StyleRule::JoinUsing => "join-using",
            StyleRule::CommaJoin => "comma-join",
            StyleRule::UnionDistinct => "union-distinct",
            StyleRule::AvoidFunction => "avoid-function",
            StyleRule::CastFunction => "cast-function",
        }
    }

    /// By its name, without case.
    pub fn parse(name: &str) -> Option<StyleRule> {
        StyleRule::ALL
            .into_iter()
            .find(|rule| rule.id().eq_ignore_ascii_case(name.trim()))
    }

    pub fn kind(self) -> RuleKind {
        match self {
            StyleRule::NotEqual
            | StyleRule::AliasAs
            | StyleRule::JoinType
            | StyleRule::CastOperator
            | StyleRule::Coalesce
            | StyleRule::FunctionNames
            | StyleRule::TypeNames
            | StyleRule::CommentRemove => RuleKind::Wording,
            StyleRule::ImportsFirst
            | StyleRule::SubqueryToCte
            | StyleRule::FinalCte
            | StyleRule::QualifyColumns
            | StyleRule::CaseOverIf
            | StyleRule::CaseOverDecode => RuleKind::Structure,
            StyleRule::CastFunction
            | StyleRule::LengthBytes
            | StyleRule::PipesConcat
            | StyleRule::JoinUsing
            | StyleRule::CommaJoin
            | StyleRule::UnionDistinct
            | StyleRule::AvoidFunction => RuleKind::Decide,
        }
    }

    /// The rules to decide that have one fix, which a project may decide for its models
    /// (`fix` under `rules:`).
    pub const DECIDABLE: [StyleRule; 5] = [
        StyleRule::CastFunction,
        StyleRule::LengthBytes,
        StyleRule::PipesConcat,
        StyleRule::JoinUsing,
        StyleRule::CommaJoin,
    ];

    /// What changes in meaning when a decided rule's fix is made, for the report.
    pub fn describe_decided_case(self) -> &'static str {
        match self {
            StyleRule::LengthBytes => "counts characters, not bytes",
            StyleRule::PipesConcat => {
                "joins text also where `sql_mode` lacks `PIPES_AS_CONCAT`"
            }
            StyleRule::JoinUsing => "`on` names the joined column of both sides",
            StyleRule::CommaJoin => {
                "the same rows: no right, full or natural join, and no `using`, \
                 follows the comma"
            }
            _ => "",
        }
    }

    /// Whether this version of dbt S2 finds and rewrites it.
    pub fn is_built(self) -> bool {
        true
    }

    /// One line of the rules table.
    pub fn summary(self) -> &'static str {
        match self {
            StyleRule::NotEqual => "`<>` is written `!=`",
            StyleRule::AliasAs => "an alias is introduced with `as`",
            StyleRule::JoinType => "`join` is written `inner join`",
            StyleRule::CastOperator => {
                "`cast(x as t)` and `convert(x, t)` are written `x :> t` where `t` is \
                 `date`, `datetime` or `time`, from conversion level 7.0 (a `time`: \
                 8.0) and for a value whose type is known and is no decimal with a \
                 fraction, float, double or bit, and `x :> varchar(n)` where `t` is \
                 `char(n)` and `x` is known to be no float or double"
            }
            StyleRule::Coalesce => "`nvl` and `ifnull` are written `coalesce`",
            StyleRule::FunctionNames => {
                "`lcase`, `ucase`, `character_length`, `now()`, `curdate()` and \
                 `curtime()` are written `lower`, `upper`, `char_length`, \
                 `current_timestamp()`, `current_date()` and `current_time()`"
            }
            StyleRule::TypeNames => {
                "`dec`, `fixed`, `numeric` and `real` in a cast are written `decimal` \
                 and `double`"
            }
            StyleRule::CommentRemove => {
                "comments that the project asks to remove are removed"
            }
            StyleRule::ImportsFirst => {
                "every `ref` and `source` is read in an import at the top"
            }
            StyleRule::SubqueryToCte => "a subquery in `from` or `join` becomes a CTE",
            StyleRule::FinalCte => "the model ends in `select * from final`",
            StyleRule::QualifyColumns => {
                "the columns of a select that reads several inputs carry the name of \
                 their input"
            }
            StyleRule::CaseOverIf => {
                "`if(c, a, b)` is written `case when c then a else b end`"
            }
            StyleRule::CaseOverDecode => {
                "`decode(x, s1, r1, …)` is written `case x when s1 then r1 … end`"
            }
            StyleRule::LengthBytes => {
                "`length(x)` counts bytes, where `char_length(x)` counts characters"
            }
            StyleRule::PipesConcat => {
                "`a || b` joins text only under `PIPES_AS_CONCAT`, and is OR otherwise"
            }
            StyleRule::JoinUsing => {
                "`using (…)` returns the joined columns once, where `on` keeps both"
            }
            StyleRule::CommaJoin => "tables separated by a comma",
            StyleRule::UnionDistinct => "`union` with neither `all` nor `distinct`",
            StyleRule::AvoidFunction => "a function that the project asks to avoid",
            StyleRule::CastFunction => {
                "`cast(x as t)` and `convert(x, t)` for which no type after `:>` returns \
                 the same"
            }
        }
    }

    /// The rules table: id, kind, summary.
    pub fn describe_table() -> String {
        StyleRule::ALL
            .iter()
            .map(|rule| {
                format!(
                    "{:<18}{:<11}{}",
                    rule.id(),
                    rule.kind().id(),
                    rule.summary()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The title of the editor's action that opens the rule's explanation.
    pub fn describe_explain_action(self) -> String {
        format!("Explain {}", self.id())
    }

    /// The title of the action that fixes the rule everywhere in the file.
    pub fn describe_fix_all_action(self) -> String {
        format!("Fix all {} in this file", self.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_has_a_unique_id_that_parses_back() {
        let ids: Vec<&str> = StyleRule::ALL.iter().map(|rule| rule.id()).collect();
        for rule in StyleRule::ALL {
            assert_eq!(StyleRule::parse(rule.id()), Some(rule));
            assert_eq!(ids.iter().filter(|id| **id == rule.id()).count(), 1);
        }
        assert_eq!(StyleRule::parse(" NOT-EQUAL "), Some(StyleRule::NotEqual));
        assert_eq!(StyleRule::parse("chunk-join"), None);
    }

    #[test]
    fn the_pipeline_runs_structure_rules_then_wording_rules_then_comment_remove() {
        let kinds: Vec<RuleKind> =
            StyleRule::PIPELINE.iter().map(|rule| rule.kind()).collect();
        let first_wording = kinds.iter().position(|kind| *kind == RuleKind::Wording);
        assert!(
            kinds[..first_wording.unwrap()]
                .iter()
                .all(|kind| *kind == RuleKind::Structure)
        );
        assert_eq!(StyleRule::PIPELINE.last(), Some(&StyleRule::CommentRemove));
        for rule in StyleRule::ALL {
            let runs = StyleRule::PIPELINE.contains(&rule);
            assert_eq!(runs, rule.kind() != RuleKind::Decide, "{}", rule.id());
        }
    }
}

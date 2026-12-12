//! What each rule means, as `Explain <rule>` shows it: what it does, why, what to do,
//! and when it leaves a place.

use super::StyleRule;

/// What the rule finds, why it matters, what to do, and when it leaves a place.
pub fn explain_style_rule(rule: StyleRule) -> String {
    let (what, why, how, leaves) = match rule {
        StyleRule::NotEqual => NOT_EQUAL,
        StyleRule::AliasAs => ALIAS_AS,
        StyleRule::JoinType => JOIN_TYPE,
        StyleRule::CastOperator => CAST_OPERATOR,
        StyleRule::Coalesce => COALESCE,
        StyleRule::FunctionNames => FUNCTION_NAMES,
        StyleRule::TypeNames => TYPE_NAMES,
        StyleRule::CommentRemove => COMMENT_REMOVE,
        StyleRule::ImportsFirst => IMPORTS_FIRST,
        StyleRule::SubqueryToCte => SUBQUERY_TO_CTE,
        StyleRule::FinalCte => FINAL_CTE,
        StyleRule::QualifyColumns => QUALIFY_COLUMNS,
        StyleRule::CaseOverIf => CASE_OVER_IF,
        StyleRule::CaseOverDecode => CASE_OVER_DECODE,
        StyleRule::LengthBytes => LENGTH_BYTES,
        StyleRule::PipesConcat => PIPES_CONCAT,
        StyleRule::JoinUsing => JOIN_USING,
        StyleRule::CommaJoin => COMMA_JOIN,
        StyleRule::UnionDistinct => UNION_DISTINCT,
        StyleRule::AvoidFunction => AVOID_FUNCTION,
        StyleRule::CastFunction => CAST_FUNCTION,
        StyleRule::OuterJoin => OUTER_JOIN,
        StyleRule::RedundantElseNull => REDUNDANT_ELSE_NULL,
        StyleRule::OrderDirection => ORDER_DIRECTION,
        StyleRule::CountStar => COUNT_STAR,
        StyleRule::KeywordCase => KEYWORD_CASE,
        StyleRule::IsNullOperator => IS_NULL_OPERATOR,
    };
    let proof = match rule.kind() {
        super::RuleKind::Structure if has_tree_proof(rule) => {
            "How it is proven: first on the tree, the compiled SQL after the change with \
             what it introduced undone (an import read as its relation again, a CTE as the \
             subquery it was, `final` unwrapped, a qualifier taken off) must be the query \
             it was, so a lost `where`, `distinct` or `limit` or another join is caught; then \
             the model is rendered and traced again and must return the same columns, in \
             the same order, each read from the same columns of the same inputs. Types are \
             checked against SingleStore only when dbt S2 is live."
        }
        super::RuleKind::Wording => {
            "How it is proven: the compiled SQL before and after is read as the same query \
             once both spellings are written one way. A change that differs in anything \
             else is not made, and the report names it."
        }
        super::RuleKind::Structure => {
            "How it is proven: first on the tree, the compiled SQL before and after must be \
             the same query once the call is written as its `case`, so swapped results, a \
             lost pair or another condition is caught; then the model is rendered and traced \
             again and must return the same columns, in the same order, each read from the \
             same columns of the same inputs. Its result type must stay: offline when the \
             type of every result is known and of a type SingleStore was asked about; live, \
             SingleStore gives the types of the model before and after."
        }
        super::RuleKind::Decide if StyleRule::can_be_decided(rule) => &format!(
            "Refactor File changes it only when the project has decided so: `{}: fix` \
             under `rules:` in dbt_s2.yml, or in the setting `dbtS2.rules`. It then makes \
             the fix as a step of its own. How it is proven: as the light bulb's fix is \
             (the same query once both spellings are written one way, then the same \
             columns from the same inputs), and \
             the report lists it apart, with the case in which it changes what the model \
             returns. Otherwise the finding says what differs, and the light bulb offers \
             the edit with a title that says what changes.",
            rule.id()
        ),
        super::RuleKind::Decide => {
            "Refactor File never changes it: the other spelling may mean something else, \
             so the finding says what differs, and the light bulb offers the edit with a \
             title that says what changes."
        }
    };
    let switch = format!(
        "To switch it off: `{}: off` under `rules:` in dbt_s2.yml for the project, \
         `\"{}\": \"off\"` in the setting `dbtS2.rules` for your editor, or \
         `meta: {{dbt_s2: {{allow: [{}]}}}}` on one model.",
        rule.id(),
        rule.id(),
        rule.id()
    );
    format!(
        "{} ({})\n\n{what}\n\nWhy it matters: {why}\n\nWhat to do: {how}\n\n{proof}\n\n\
         When it leaves a place: {leaves}\n\n{switch}",
        rule.id(),
        rule.kind().id()
    )
}

/// What the rule does, why it matters, what to do, when it leaves a place.
type Parts = (&'static str, &'static str, &'static str, &'static str);

const NOT_EQUAL: Parts = (
    "`<>` is written `!=`.",
    "Two spellings of one operator in a model make a reader wonder if they differ. They do not.",
    "Write `!=`. Refactor File does it for the whole file.",
    "never, apart from a place that Jinja or a macro writes.",
);

const ALIAS_AS: Parts = (
    "An alias of a column or a table is introduced with `as`: `c.name as customer_name`, `from orders as o`.",
    "Without `as`, a missing comma turns the next column into an alias of the one before it, and nothing fails.",
    "Write `as` before the alias.",
    "never, apart from a place that Jinja or a macro writes.",
);

const JOIN_TYPE: Parts = (
    "`join` is written `inner join`.",
    "A bare `join` hides which kind of join the model means next to its `left join` and `cross join`.",
    "Write `inner join`.",
    "`left join`, `right join`, `full outer join`, `cross join` and the other kinds are not touched.",
);

const CAST_OPERATOR: Parts = (
    "`cast(x as t)` and `convert(x, t)` are written with SingleStore's operator `:>`, with parentheses around `x` unless it is a name, a literal, a call or already in parentheses. Only the pairs for which SingleStore returns the same type and the same value: `date`, `datetime` (with or without a fraction) and `time` become `x :> date`, `x :> datetime`, `x :> time` from conversion level 7.0 (a `time`: 8.0) and for a value whose type is known and is no decimal with a fraction, float, double or bit; `select @@data_conversion_compatibility_level` shows the level, and dbt S2 reads it when it is live. `char(n)` (up to 8192) becomes `x :> varchar(n)` when dbt S2 knows the type of `x` offline and it is no float or double, which the two write as different texts.",
    "SingleStore's own cast operator reads from left to right and needs no closing parenthesis.",
    "Write `x :> t`. Every other cast is the rule `cast-function`'s: no type after `:>` returns what the cast returns, or it is not known to.",
    "any other type, `convert(x using charset)`, a `char(n)` of a value whose type is not known offline or is a float or a double, and a `date`, `datetime` or `time` below its conversion level or of a value that is not of a measured type (`cast-function` names those); a type that was not measured is left with that reason. Also a place that Jinja or a macro writes.",
);

const COALESCE: Parts = (
    "`nvl(a, b)` and `ifnull(a, b)` are written `coalesce(a, b)`.",
    "Three names for one function make a project harder to search, and `coalesce` is the one other databases read too.",
    "Write `coalesce`.",
    "never, apart from a place that Jinja or a macro writes. SingleStore gives the same type and the same value for all three, for every pair of types measured.",
);

const FUNCTION_NAMES: Parts = (
    "`lcase` and `ucase` are written `lower` and `upper`, `character_length` is written `char_length`, `now()`, `curdate()` and `curtime()` are written `current_timestamp()`, `current_date()` and `current_time()` (an argument is kept: `now(6)`), and a bare `current_timestamp`, `current_date` or `current_time` gets its `()`.",
    "One name for one function keeps the model searchable, and the standard names work wherever the model runs.",
    "Write the name the rule gives.",
    "never, apart from a place that Jinja or a macro writes. SingleStore gives the same type for each pair.",
);

const TYPE_NAMES: Parts = (
    "In a cast, `dec` is written `decimal` and `real` is written `double`; after `:>`, `numeric` and `fixed` are written `decimal` too.",
    "One name for one type keeps the model searchable.",
    "Write `decimal` or `double`.",
    "`numeric` and `fixed` inside `cast` or `convert`: SingleStore refuses them there, so they are no spelling of `decimal` and the model does not run as it is. Write `decimal` by hand.",
);

const COMMENT_REMOVE: Parts = (
    "A comment that starts with a text the project lists under `remove_comments_starting_with`, in SQL (`--`, `/* */`) or in Jinja (`{# #}`), is removed, with its line when nothing else is on it.",
    "Some comments only say where a model came from, and are no use once it is moved.",
    "List the texts in dbt_s2.yml. Without a text, nothing is removed.",
    "a comment that a macro writes.",
);

const IMPORTS_FIRST: Parts = (
    "Every `ref` and `source` is read in an import at the top, and the body reads the import's name. In the macro style, an import CTE written by hand (`o as (select * from {{ ref('stg_orders') }})`, and nothing else in it) becomes an entry of the project's call; its reads keep its name as their alias (`from stg_orders as o`). The import CTEs of the macro may carry `with (materialize = off)` after `select`, and dbt S2 still takes them for `select * from` their relation.",
    "The inputs of a model are then listed in one place.",
    "Run Refactor File.",
    "a `ref` inside a Jinja block or inside the SQL of a macro call; a `ref` with a package or a version; two inputs that would get one name, or a name that another CTE or table has; `{{ this }}`, which is the model itself. In the macro style, a call of the project's macro that is not a list written out, that something stands before, that neither `,` nor `select` follows, that trims white space or that the model has twice is left alone, and so are that model's `ref`s. An import CTE written by hand stays, in the macro style, when the name the call would give it is taken, when it holds a comment (it would be lost), when its `select` has an option other than `with (materialize = off)` (the call cannot write it), or when Jinja writes part of it.",
);

const SUBQUERY_TO_CTE: Parts = (
    "A subquery in `from` or `join` that reads nothing from outside itself becomes a CTE named as its alias.",
    "A CTE has a name, and the model reads from top to bottom.",
    "Run Refactor File.",
    "a subquery that reads from outside itself (also `lateral`), one without an alias or whose alias names its columns, a name that is taken, SQL that a macro call writes, or a subquery inside a Jinja block.",
);

const FINAL_CTE: Parts = (
    "The last select becomes the CTE `final` (the project may name it) and the model ends in `select * from final`; a model that ends in `select * from <another CTE>` gets that CTE renamed.",
    "Every model then ends the same way, and any CTE can be previewed.",
    "Run Refactor File.",
    "an `order by` without `limit` on the last select (the order would no longer be promised), a name that is taken, SQL that one macro call writes, or a last select that starts or ends inside a Jinja block.",
);

const QUALIFY_COLUMNS: Parts = (
    "In a select that reads more than one input, every column carries the name or alias of its input.",
    "A reader sees where each column comes from, and a column added to one input cannot make another ambiguous.",
    "Run Refactor File.",
    "a column whose input is not known for certain; a name beside an input whose columns are not all known (a source without declared columns), or read in a subquery where it may belong to the query around it; a name in `group by` or `having` that is also an alias of the select; a column inside a Jinja block, or one that a macro call writes. Names in `order by` are not qualified, unless `style.qualify_columns.order_by` is `qualify`; a select that reads one input is left, unless `style.qualify_columns.scope` is `always`.",
);

const CASE_OVER_IF: Parts = (
    "`if(c, a, b)` is written `case when c then a else b end`.",
    "`case` is the form every database reads, and `if` is not.",
    "Write `case`.",
    "a `decimal` beside an integer in the two branches: SingleStore gives the decimal of `case` another precision. Branches whose types dbt S2 does not know offline, unless it is live: SingleStore then checks the types of the model before and after, and a step that changes one is not made. Also a place that Jinja or a macro writes.",
);

const CASE_OVER_DECODE: Parts = (
    "`decode(x, s1, r1, …[, d])` is written `case x when s1 then r1 … [else d] end`, when every search value is a literal other than NULL.",
    "`case` is the form every database reads.",
    "Run Refactor File.",
    "a search value that is no literal other than NULL: `decode(null, null, …)` matches where `case null when null` does not. Results whose types dbt S2 does not know offline, unless it is live: SingleStore then checks the types of the model before and after. Also a place that Jinja or a macro writes. For every pair of the types measured, SingleStore returns the same type and value from `decode` and from `case`.",
);

const LENGTH_BYTES: Parts = (
    "`length(x)` counts bytes, and `char_length(x)` counts characters.",
    "On text with accents or other characters of more than one byte the two return different numbers, and the author usually means characters.",
    "If characters are meant, write `char_length`. The light bulb offers it.",
    "this rule only finds; it never changes anything by itself.",
);

const PIPES_CONCAT: Parts = (
    "`a || b` joins text only when the session's `sql_mode` holds `PIPES_AS_CONCAT`; otherwise it is OR.",
    "The same model returns text or true/false depending on a setting of the session.",
    "Write `concat(a, b)`. The light bulb offers it.",
    "this rule only finds; the fix is offered where both sides are a name, a literal, a call or a parenthesis.",
);

const JOIN_USING: Parts = (
    "`using (…)` returns the joined columns once, and `select *` shows them once; `on` keeps one from each table.",
    "A model that changes from `using` to `on` can return other columns.",
    "Write `on` where that is what you mean. The light bulb offers it when the model still returns the same columns.",
    "this rule only finds; the fix is offered when one join stands between two named inputs.",
);

const COMMA_JOIN: Parts = (
    "Tables separated by a comma are a cross join that the `where` narrows down.",
    "A forgotten condition returns every row of one table against every row of the other, and a comma binds looser than `join`.",
    "Write `cross join`, or join the tables with `on`. The fix is offered where the rows stay the same: no `right join`, `full join`, `natural join` or join with `using` follows a comma of the `from`, because `cross join` would group the tables another way there.",
    "this rule only finds; it never changes anything by itself.",
);

const UNION_DISTINCT: Parts = (
    "`union` with neither `all` nor `distinct` removes duplicate rows.",
    "The price of removing them is paid without being asked for, and a reader cannot tell whether it was meant.",
    "Write `union all` to keep the duplicates, or `union distinct` to say that they go. The light bulb offers both.",
    "this rule only finds, and a project that wants plain `union` switches it off in dbt_s2.yml; a project that has said which one it wants (`style.union_distinct: all` or `distinct`) can decide `union-distinct: fix`, and Refactor File then writes that one. Writing `union all` where `union` was keeps the duplicate rows `union` removed, so it can return more rows: nothing proves that the rows stay the same, and the project takes that decision.",
);

const AVOID_FUNCTION: Parts = (
    "A function that the project lists under `avoid_functions`, with the project's own reason and replacement.",
    "The project's style says not to use it.",
    "Use what the project names instead.",
    "this rule only finds; there is no edit.",
);

/// The structure rules whose steps say what they introduce.
fn has_tree_proof(rule: StyleRule) -> bool {
    matches!(
        rule,
        StyleRule::ImportsFirst
            | StyleRule::SubqueryToCte
            | StyleRule::FinalCte
            | StyleRule::QualifyColumns
    )
}

const CAST_FUNCTION: Parts = (
    "a `cast(x as t)` or `convert(x, t)` for which no type after `:>` returns the same type and the same value. The finding says what differs: `cast(x as char(10))` and `x :> varchar(10)` return the same but for a float or a double, which the operator writes as another text (when the type of `x` is known offline and is neither, the cast is `cast-operator`'s); `signed` wraps a value that does not fit around where `bigint` stops at the largest value; `decimal(p, s)` keeps the largest value that fits where `:>` does the same below conversion level 8.0 and is an error from 8.0 on; `unsigned` wraps a negative number around and cuts a float or a double of 2^63 or more off at 2^63 - 1, where `bigint unsigned` gives 0 and keeps it; `date`, `datetime` and `time` read a value that is no date or time as `:>` does only from conversion level 7.0 (a `time`: 8.0) and for a value whose type is known and is no decimal with a fraction, float, double or bit (`select @@data_conversion_compatibility_level` shows the level; dbt S2 reads it when it is live), so a cast below that level, or of another value, is found here; `binary(n)` is padded to n bytes; `char` and `binary` without a length return a longtext and a longblob. SingleStore refuses the other types in a cast (`double`, `float`, `json`, `int`, `varchar(n)`, `numeric`, …), so a model that has them does not run.",
    "The two spellings can return another value for the same input, and a model that moves to the operator changes without anyone having decided it.",
    "Write `x :> t'` where the finding offers it and the difference does not matter for your data, or leave the cast. A project that has decided to accept the difference writes `cast-function: fix` under `rules:` in dbt_s2.yml, and Refactor File then writes it.",
    "this rule only finds; where no type after `:>` is worth offering, the finding says why and there is no edit.",
);

const OUTER_JOIN: Parts = (
    "`left`, `right` and `full` joins are written as the project spells them: `left join`, or `left outer join` when `style.outer_join` is `explicit`.",
    "One spelling of an outer join keeps the models alike, and `outer` is noise to some readers and a help to others.",
    "Write the spelling the project chose. Refactor File does it for the whole file.",
    "never, apart from a place that Jinja or a macro writes.",
);

const REDUNDANT_ELSE_NULL: Parts = (
    "`else null` at the end of a `case` is left out: a `case` with no `else` returns null already.",
    "The branch says nothing the `case` does not say, and it hides the branches that matter.",
    "Leave `else null` out, or write it when `style.else_null` is `explicit`.",
    "never, apart from a place that Jinja or a macro writes.",
);

const ORDER_DIRECTION: Parts = (
    "`asc` in an `order by` is left out, or written, as `style.order_direction` says. `desc` is never touched.",
    "`asc` is the direction an `order by` has when none is written, so one spelling keeps the models alike.",
    "Write the direction as the project chose.",
    "never, apart from a place that Jinja or a macro writes.",
);

const COUNT_STAR: Parts = (
    "`count(1)` and `count(*)` are written as `style.count_star` says.",
    "The two count the same rows; one spelling keeps the models alike.",
    "Write the spelling the project chose.",
    "`count(x)` of a column, which skips nulls, and `count(distinct …)` are never touched.",
);

const KEYWORD_CASE: Parts = (
    "SQL keywords are written in the case that `style.sql_case.keywords` names.",
    "A model whose keywords are of one case is easier to read.",
    "Write the keywords in the case the project chose.",
    "never, apart from text in a string or a comment, and a place that Jinja or a macro writes.",
);

const IS_NULL_OPERATOR: Parts = (
    "`x = null` and `x != null` are never true, whatever `x` is.",
    "The author means `is null` or `is not null`, and the model returns no row where it should.",
    "Write `is null` or `is not null`. The light bulb offers it.",
    "a `null` on the left (`null = x`), which is found and has no edit, and a place that Jinja or a macro writes. This rule only finds, unless the project has decided `is-null-operator: fix`.",
);

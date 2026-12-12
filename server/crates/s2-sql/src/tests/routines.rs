use super::*;

/// The file `path` of `procedures.md`: the block after its heading.
pub(crate) fn golden_file(path: &str) -> String {
    let golden = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/edit/goldens/procedures.md"),
    )
    .unwrap();
    let after = golden
        .split(&format!("### `{path}`\n"))
        .nth(1)
        .unwrap_or_else(|| panic!("no file {path}"));
    let block = after.split("```sql\n").nth(1).unwrap();
    block.split("\n```\n").next().unwrap().to_string() + "\n"
}

fn slice(text: &str, span: TextSpan) -> &str {
    &text[span.start..span.end]
}

fn routines(text: &str) -> Vec<Routine> {
    read_routine_file(text).routines().cloned().collect()
}

#[test]
fn a_procedure_and_a_function_of_a_file_cut_at_the_delimiter_are_read_whole() {
    let text = golden_file("procedures/load_orders.sql");
    let found = routines(&text);
    let names: Vec<(&str, RoutineKind)> = found
        .iter()
        .map(|routine| (routine.name.as_str(), routine.kind))
        .collect();
    assert_eq!(
        names,
        [
            ("load_orders", RoutineKind::Procedure),
            ("fee", RoutineKind::Function)
        ]
    );
    let procedure = &found[0];
    assert!(slice(&text, procedure.span).starts_with("CREATE OR REPLACE PROCEDURE"));
    assert!(slice(&text, procedure.span).ends_with("\nEND"));
    let parameters: Vec<(&str, &str)> = procedure
        .parameters
        .iter()
        .map(|parameter| {
            (
                parameter.name.as_str(),
                parameter.data_type.as_deref().unwrap(),
            )
        })
        .collect();
    assert_eq!(parameters, [("batch_id", "bigint")]);
    assert_eq!(found[1].returns.as_deref(), Some("decimal(18,2)"));
}

#[test]
fn the_body_of_a_procedure_is_its_variables_and_steps() {
    let text = golden_file("procedures/load_orders.sql");
    let found = routines(&text);
    let body = found[0].body.as_ref().unwrap();
    let variables: Vec<(&str, &str, Option<&str>)> = body
        .declared
        .iter()
        .map(|variable| {
            (
                variable.name.as_str(),
                variable.data_type.as_deref().unwrap(),
                variable.value.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        variables,
        [
            ("total", "decimal(18,2)", Some("0")),
            ("n", "int", Some("0")),
            (
                "q",
                "query(amount decimal(18,2))",
                Some("SELECT amount FROM analytics.sat_order")
            ),
        ]
    );
    let kinds: Vec<&StepKind> = body.children.iter().map(|step| &step.kind).collect();
    assert_eq!(
        kinds,
        [
            &StepKind::ForEach {
                variable: "r".to_string()
            },
            &StepKind::If {
                condition: "n > 0".to_string()
            },
            &StepKind::SendRows,
        ]
    );
    let looped = &body.children[0];
    assert_eq!(looped.declared[0].role, DeclaredRole::LoopVariable);
    assert_eq!(looped.declared[0].value.as_deref(), Some("COLLECT(q)"));
    let inside: Vec<&StepKind> =
        looped.children.iter().map(|step| &step.kind).collect();
    assert_eq!(
        inside,
        [
            &StepKind::Set {
                target: "total".to_string()
            },
            &StepKind::Set {
                target: "n".to_string()
            }
        ]
    );
    assert_eq!(
        body.children[1].children[0].kind,
        StepKind::Insert {
            table: "audit".to_string()
        }
    );
}

#[test]
fn a_broken_body_hides_no_other_procedure() {
    let text = golden_file("procedures/reload_orders.sql");
    let found = routines(&text);
    let names: Vec<&str> = found.iter().map(|routine| routine.name.as_str()).collect();
    assert_eq!(names, ["reload_orders", "clean_orders"]);
    let body = found[0].body.as_ref().unwrap();
    let kinds: Vec<&StepKind> = body.children.iter().map(|step| &step.kind).collect();
    assert_eq!(
        kinds,
        [
            &StepKind::ForEach {
                variable: "r".to_string()
            },
            &StepKind::SendRows
        ]
    );
    let second = found[1].body.as_ref().unwrap();
    assert_eq!(
        second.children[0].kind,
        StepKind::Delete {
            table: "audit".to_string()
        }
    );
}

#[test]
fn the_semicolons_of_a_body_cut_nothing_without_a_delimiter_line() {
    let text = "create procedure a() as begin insert into t values (1); if x then y = 1; else y = 2; end if; end;\ncreate procedure b() as begin end;";
    let found = routines(text);
    let names: Vec<&str> = found.iter().map(|routine| routine.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    let kinds: Vec<&StepKind> = found[0]
        .body
        .as_ref()
        .unwrap()
        .children
        .iter()
        .map(|step| &step.kind)
        .collect();
    assert_eq!(kinds.len(), 2, "{kinds:?}");
}

#[test]
fn nested_constructs_read_to_their_own_ends() {
    let text = "create procedure p(x int) as
declare
    a int = case when x > 1 then 1 else 0 end;
begin
    <<outer>> loop
        exit when a > 1;
        case a
            when 1 then a += 1;
            else a = 0;
        end case;
        begin
            raise 'x';
        exception
            when ER_DUP_ENTRY or OTHERS then
                a = 2;
        end;
    end loop;
    call q(1);
    update t set c = 1;
    commit;
end";
    let found = routines(text);
    let body = found[0].body.as_ref().unwrap();
    assert_eq!(
        body.declared[0].value.as_deref(),
        Some("case when x > 1 then 1 else 0 end")
    );
    let kinds: Vec<&StepKind> = body.children.iter().map(|step| &step.kind).collect();
    assert_eq!(
        kinds,
        [
            &StepKind::Repeat,
            &StepKind::Call {
                name: "q".to_string()
            },
            &StepKind::Update {
                table: "t".to_string()
            },
            &StepKind::Other {
                word: "commit".to_string()
            },
        ]
    );
    let inside: Vec<&StepKind> = body.children[0]
        .children
        .iter()
        .map(|step| &step.kind)
        .collect();
    assert!(matches!(inside[0], StepKind::Leave), "{inside:?}");
    assert!(matches!(inside[1], StepKind::Case { .. }), "{inside:?}");
    assert!(matches!(inside[2], StepKind::Block { .. }), "{inside:?}");
    let block = &body.children[0].children[2];
    let handler = block.children.last().unwrap();
    assert_eq!(
        handler.kind,
        StepKind::OnError {
            conditions: "ER_DUP_ENTRY or OTHERS".to_string()
        }
    );
}

#[test]
fn a_function_that_returns_a_query_has_its_return_as_a_step() {
    let text = "create function top_orders(n int) returns table(id bigint) as return select id from orders limit n";
    let found = routines(text);
    assert_eq!(found[0].returns.as_deref(), Some("table(id bigint)"));
    let body = found[0].body.as_ref().unwrap();
    assert_eq!(body.children.len(), 1);
    assert!(matches!(body.children[0].kind, StepKind::Return { .. }));
}

#[test]
fn statements_that_create_nothing_of_the_kind_are_left_out() {
    let text = "select 1; create table t (a int); create aggregate g(int) returns int with state int initialize with i iterate with it merge with m;";
    assert!(read_routine_file(text).is_empty());
}

#[test]
fn a_pipeline_has_its_source_target_and_options_and_no_secret() {
    let text = "create or replace pipeline feed as
load data kafka '127.0.0.1:9/orders'
config '{\"sasl.username\": \"x\"}'
credentials '{\"sasl.password\": \"hunter2\"}'
batch_interval 2500
max_partitions_per_batch 4
resource pool fast
enable out_of_order optimization
with transform ('http://h/x.tar.gz', 'step.py', '')
into table analytics.sat_order
format json
(a <- a, b <- b);";
    let file = read_routine_file(text);
    let pipeline = file.pipelines().next().unwrap();
    assert_eq!(pipeline.name, "feed");
    let source = pipeline.source.as_ref().unwrap();
    assert_eq!(
        (source.kind.as_str(), source.location.as_str()),
        ("kafka", "127.0.0.1:9/orders")
    );
    assert_eq!(slice(text, source.span), "kafka '127.0.0.1:9/orders'");
    let options: Vec<(PipelineOptionKind, &str)> = pipeline
        .options
        .iter()
        .map(|option| (option.kind, option.value.as_str()))
        .collect();
    assert_eq!(
        options,
        [
            (PipelineOptionKind::BatchInterval, "2500"),
            (PipelineOptionKind::MaxPartitionsPerBatch, "4"),
            (PipelineOptionKind::ResourcePool, "fast"),
            (PipelineOptionKind::OutOfOrderOptimization, "on"),
            (PipelineOptionKind::Transform, "step.py"),
        ]
    );
    let target = pipeline.target.as_ref().unwrap();
    assert_eq!(target.kind, TargetKind::Table);
    assert_eq!(target.name, "analytics.sat_order");
    assert_eq!(slice(text, target.span), "into table analytics.sat_order");
    let shown = format!("{pipeline:?}");
    assert!(
        !shown.contains("hunter2") && !shown.contains("sasl"),
        "{shown}"
    );
}

#[test]
fn the_parser_reads_a_procedure_file_whole_and_blames_only_the_broken_body() {
    let whole = golden_file("procedures/load_orders.sql");
    let outcomes = parse_statements_tolerantly(&whole);
    assert_eq!(outcomes.len(), 2);
    assert!(
        outcomes
            .iter()
            .all(|outcome| matches!(outcome, StatementOutcome::Parsed { .. })),
        "{outcomes:?}"
    );
    let broken = golden_file("procedures/reload_orders.sql");
    let outcomes = parse_statements_tolerantly(&broken);
    let found: Vec<(bool, &str)> = outcomes
        .iter()
        .map(|outcome| {
            (
                matches!(outcome, StatementOutcome::Broken { .. }),
                slice(&broken, outcome.span())
                    .split_whitespace()
                    .nth(4)
                    .unwrap(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [(true, "reload_orders(batch_id"), (false, "clean_orders()")]
    );
}

fn scope_names(routine: &Routine, offset: usize) -> Vec<String> {
    routine
        .find_place(offset)
        .unwrap()
        .scope
        .iter()
        .map(|declared| declared.name.clone())
        .collect()
}

#[test]
fn the_names_in_scope_are_the_nearest_first() {
    let text = golden_file("procedures/load_orders.sql");
    let found = routines(&text);
    let procedure = &found[0];
    let in_insert = text.find("batch_id, ': '").unwrap();
    assert_eq!(
        scope_names(procedure, in_insert),
        ["total", "n", "q", "batch_id"]
    );
    let in_loop = text.find("total + r.amount").unwrap();
    assert_eq!(
        scope_names(procedure, in_loop),
        ["r", "total", "n", "q", "batch_id"]
    );
    let in_head = text.find("COLLECT(q)").unwrap();
    assert_eq!(
        scope_names(procedure, in_head),
        ["total", "n", "q", "batch_id"]
    );
    let in_declare = text.find("n INT = 0").unwrap() + "n INT = 0".len();
    assert_eq!(scope_names(procedure, in_declare), ["total", "batch_id"]);
    assert_eq!(procedure.find_place(text.find("DELIMITER").unwrap()), None);
}

#[test]
fn the_query_of_a_place_runs_from_its_select_to_the_end_of_its_statement() {
    let text = "create procedure p(x int) as
begin
    echo select amount from t where amount > 
end //";
    let found = routines(text);
    let offset = text.find("> \n").unwrap() + 2;
    let place = found[0].find_place(offset).unwrap();
    let query = place.query.unwrap();
    assert!(slice(text, query).starts_with("select amount from t where"));
    assert_eq!(query.end, text.find("end //").unwrap());
    let between = "create procedure p(x int) as begin x = 1;  \n y = 2; end";
    let found = routines(between);
    let place = found[0]
        .find_place(between.find(";  ").unwrap() + 2)
        .unwrap();
    assert_eq!(place.query, None, "between statements");
    let typed = "create procedure p(x int) as declare q query(a int) = select a from t where a > ";
    let found = routines(typed);
    let place = found[0].find_place(typed.len()).unwrap();
    assert!(
        place.query.is_some(),
        "the value of a declaration is a query"
    );
}

#[test]
fn the_head_of_an_elsif_or_a_when_is_a_statement_up_to_its_then() {
    let text = "create procedure p(x int) as
begin
    if x > 0 then
        x = 1;
    elsif x > 5 then
        x = 2;
    end if;
    case x
        when 1 then
            x = 3;
    end case;
end";
    let found = routines(text);
    let procedure = &found[0];
    for (head, written, then) in [("elsif ", "x > 5 ", "then"), ("when ", "1 ", "then")]
    {
        let from = text.find(&format!("{head}{written}{then}")).unwrap() + head.len();
        let to = from + written.len();
        let place = procedure.find_place(to).unwrap();
        let statement = place.statement.unwrap_or_else(|| panic!("no head {head}"));
        assert_eq!(slice(text, statement), written, "{head}");
        assert!(place.names_allowed, "{head}");
        let in_body = procedure.find_place(to + then.len() + 1).unwrap();
        assert_eq!(in_body.statement, None, "after the {then} of {head}");
    }
}

#[test]
fn a_name_is_found_where_it_is_declared() {
    let text = golden_file("procedures/load_orders.sql");
    let found = routines(&text);
    let at = |needle: &str, shift: usize| text.find(needle).unwrap() + shift;
    let parameter = found[0].find_declared_at(at("batch_id BIGINT", 2)).unwrap();
    assert_eq!(parameter.role, DeclaredRole::Parameter);
    let variable = found[0].find_declared_at(at("total DECIMAL", 1)).unwrap();
    assert_eq!(variable.role, DeclaredRole::Variable);
    let looped = found[0].find_declared_at(at("r IN COLLECT", 0)).unwrap();
    assert_eq!(looped.role, DeclaredRole::LoopVariable);
    assert_eq!(found[0].find_declared_at(at("amount FROM", 1)), None);
}

#[test]
fn the_secret_clauses_of_a_pipeline_run_to_the_next_clause() {
    let text = "create pipeline p as load data s3 'b/o' config '{\"r\": 1}'
    credentials '{\"k\": \"S3CR3T\"}' 'more' batch_interval 5
    into table credentials (a <- b);
alter pipeline p set credentials S3CR3T-never;
create function credentials() returns int as begin return 1; end;
select credentials from t;";
    let found: Vec<(&str, &str)> = find_pipeline_secrets(text)
        .iter()
        .map(|clause| (clause.word, slice(text, clause.span)))
        .collect();
    assert_eq!(
        found,
        [
            ("CONFIG", "config '{\"r\": 1}'"),
            ("CREDENTIALS", "credentials '{\"k\": \"S3CR3T\"}' 'more'"),
            ("CREDENTIALS", "credentials S3CR3T-never"),
        ],
        "not the table that is called so, not a function, not a query"
    );
}

fn pipeline_place(text_with_cursor: &str) -> Option<PipelinePlace> {
    let offset = text_with_cursor.find('▮').unwrap();
    let text = text_with_cursor.replacen('▮', "", 1);
    let file = read_routine_file(&text);
    let pipeline = file.pipelines().next()?;
    pipeline.find_place(&text, offset)
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| word.to_string()).collect()
}

#[test]
fn a_place_in_a_pipeline_is_told_by_the_words_before_it() {
    let head = "create pipeline p as load data kafka 'h:9/t' batch_interval 5 ";
    let options = Some(PipelinePlace::Options {
        written: words(&["KAFKA", "BATCH_INTERVAL"]),
    });
    assert_eq!(pipeline_place(&format!("{head}▮")), options);
    assert_eq!(pipeline_place(&format!("{head}max_par▮")), options);
    let target = format!("{head}into table analytics.t ");
    assert_eq!(
        pipeline_place(&format!("{target}▮")),
        Some(PipelinePlace::AfterTarget {
            written: Vec::new()
        })
    );
    assert_eq!(
        pipeline_place(&format!("{target}format json ▮")),
        Some(PipelinePlace::AfterTarget {
            written: words(&["FORMAT", "JSON"])
        })
    );
    let in_list = |list: &str| pipeline_place(&format!("{target}format json ({list}"));
    assert_eq!(
        in_list("▮"),
        Some(PipelinePlace::Column {
            written: Vec::new()
        })
    );
    assert_eq!(
        in_list("a <- a, b <- b.c, ▮"),
        Some(PipelinePlace::Column {
            written: words(&["a", "b"])
        })
    );
    assert_eq!(in_list("a <- ▮"), None, "after the arrow");
    assert_eq!(
        in_list("a <- a)  ▮"),
        Some(PipelinePlace::AfterTarget {
            written: words(&["FORMAT", "JSON"])
        }),
        "after the list"
    );
    assert_eq!(
        pipeline_place(&format!("{target}(a) set ▮")),
        Some(PipelinePlace::Column {
            written: Vec::new()
        })
    );
    assert_eq!(pipeline_place(&format!("{target}(a) set b = ▮")), None);
}

#[test]
fn no_place_is_given_inside_a_text_or_where_a_name_is_written() {
    for text in [
        "create pipeline p as load data kafka 'h:9/▮'",
        "create pipeline p as load data ▮",
        "create pipeline p as load data kafka ▮",
        "create pipeline p as load data kafka 'h:9/t' into table ▮",
        "create pipeline p as load data kafka 'h:9/t' into table a.▮",
        "create pipeline p as load data kafka 'h:9/t' into table t (a <- '▮'",
    ] {
        assert_eq!(pipeline_place(text), None, "{text}");
    }
}

#[test]
fn the_pipeline_file_of_the_golden_is_read_by_the_parser_and_by_the_reader() {
    let text = golden_file("pipelines/orders_feed.sql");
    let outcomes = parse_statements_tolerantly(&text);
    assert!(
        matches!(outcomes.as_slice(), [StatementOutcome::Parsed { .. }]),
        "{outcomes:?}"
    );
    let file = read_routine_file(&text);
    let pipeline = file.pipelines().next().unwrap();
    assert_eq!(pipeline.name, "orders_feed");
    assert_eq!(pipeline.options.len(), 3);
    assert_eq!(
        slice(&text, pipeline.target.as_ref().unwrap().span),
        "INTO TABLE analytics.sat_order"
    );
}

/// `line:column-line:column`, 1-based, end exclusive.
fn place_of(text: &str, span: TextSpan) -> String {
    let sql = SqlText::new(text);
    let (start, end) = (sql.line_column(span.start), sql.line_column(span.end));
    format!(
        "{}:{}-{}:{}",
        start.line, start.column, end.line, end.column
    )
}

fn places_of(text: &str, uses: &NameUses) -> Vec<String> {
    uses.uses
        .iter()
        .map(|found| place_of(text, found.at))
        .collect()
}

/// The uses of the name `name` declared in the routine `routine` of the file.
fn uses_of(text: &str, routine: &str, name: &str) -> NameUses {
    let file = read_routine_file(text);
    let routine = file.routines().find(|found| found.name == routine).unwrap();
    let mut declared: Vec<&Declared> = routine.parameters.iter().collect();
    fn walk<'a>(step: &'a Step, found: &mut Vec<&'a Declared>) {
        found.extend(&step.declared);
        step.children.iter().for_each(|child| walk(child, found));
    }
    if let Some(body) = &routine.body {
        walk(body, &mut declared);
    }
    let declared = declared
        .into_iter()
        .find(|found| found.name == name)
        .unwrap();
    find_declared_uses(text, routine, declared)
}

#[test]
fn a_declared_name_is_used_where_the_routine_reads_it_and_nowhere_else() {
    let text = golden_file("procedures/load_orders.sql");
    let cases: [(&str, &str, &[&str]); 6] = [
        (
            "load_orders",
            "total",
            &[
                "5:5-5:10",
                "10:9-10:14",
                "10:17-10:22",
                "14:92-14:97",
                "16:30-16:35",
            ],
        ),
        (
            "load_orders",
            "n",
            &[
                "6:5-6:6",
                "11:9-11:10",
                "13:8-13:9",
                "14:76-14:77",
                "16:17-16:18",
            ],
        ),
        ("load_orders", "batch_id", &["3:41-3:49", "14:60-14:68"]),
        ("load_orders", "r", &["9:9-9:10", "10:25-10:26"]),
        ("load_orders", "q", &["7:5-7:6", "9:22-9:23"]),
        ("fee", "amount", &["19:32-19:38", "21:12-21:18"]),
    ];
    for (routine, name, expected) in cases {
        let found = uses_of(&text, routine, name);
        assert_eq!(places_of(&text, &found), expected, "{routine}.{name}");
        assert!(found.in_texts.is_empty() && found.in_quotes.is_empty());
        assert!(!found.unread);
    }
}

#[test]
fn a_use_says_what_it_stands_in() {
    let text = golden_file("procedures/load_orders.sql");
    let found = uses_of(&text, "load_orders", "batch_id");
    assert_eq!(found.uses[0].context, UseContext::Declaration);
    assert_eq!(
        found.uses[1].context,
        UseContext::Plain,
        "the values of an insert read no column"
    );
    let found = uses_of(&text, "load_orders", "n");
    let contexts: Vec<&UseContext> =
        found.uses.iter().map(|found| &found.context).collect();
    assert!(
        contexts[1..]
            .iter()
            .all(|context| **context == UseContext::Plain),
        "{contexts:?}"
    );

    let trim = golden_file("procedures/trim_audit.sql");
    let found = uses_of(&trim, "trim_audit", "n");
    assert_eq!(
        found.uses[1].context,
        UseContext::InQuery {
            relations: vec!["audit".to_string()],
            opaque: false
        }
    );

    let report = golden_file("procedures/lot_report.sql");
    let found = uses_of(&report, "lot_report", "n");
    assert_eq!(found.uses[1].context, UseContext::Returned);
    let found = uses_of(&report, "lot_report", "lot");
    assert_eq!(places_of(&report, &found), ["1:40-1:43", "5:20-5:23"]);
    assert_eq!(found.uses[1].context, UseContext::Plain, "it has an alias");
}

#[test]
fn a_word_after_a_dot_or_as_or_before_a_bracket_is_no_use() {
    let text = "create procedure p(x int) as declare t int = 0; begin \
        t = x; echo select t.x, f(x) as x, cast(t as x), x.y from t; end";
    let found = uses_of(text, "p", "x");
    let at: Vec<&str> = found
        .uses
        .iter()
        .map(|found| &text[found.at.start..found.at.end])
        .collect();
    assert_eq!(at, ["x", "x", "x", "x"], "{found:?}");
    let starts: Vec<usize> = found.uses.iter().map(|found| found.at.start).collect();
    // The parameter, `t = x`, the argument of `f(x)`, and `x.y`: not `t.x`, not `f(`,
    // not the alias `as x`, not the type `as x`.
    assert_eq!(starts.len(), 4);
}

#[test]
fn a_name_inside_a_text_is_listed_when_it_is_in_scope() {
    let text = golden_file("procedures/run_dynamic.sql");
    let found = uses_of(&text, "run_dynamic", "n");
    assert_eq!(
        found
            .in_texts
            .iter()
            .map(|span| place_of(&text, *span))
            .collect::<Vec<_>>(),
        ["5:66-5:67"]
    );
    assert!(found.builds_sql);
    let found = uses_of(&text, "run_dynamic", "t");
    assert!(found.in_texts.is_empty(), "no whole word `t` in a text");
    let label = golden_file("procedures/load_orders.sql");
    assert!(!uses_of(&label, "load_orders", "n").builds_sql);
}

fn references(text: &str, name: &str) -> Vec<(String, RoutineReferenceKind)> {
    find_routine_references(text, name)
        .places
        .iter()
        .map(|found| (place_of(text, found.at), found.kind))
        .collect()
}

#[test]
fn a_routine_is_named_where_it_is_created_called_or_targeted() {
    use RoutineReferenceKind::{Call, Definition, Named};
    let load = golden_file("procedures/load_orders.sql");
    assert_eq!(
        references(&load, "load_orders"),
        [("3:29-3:40".to_string(), Definition)]
    );
    assert_eq!(
        references(&load, "FEE"),
        [("19:28-19:31".to_string(), Definition)]
    );
    let month = golden_file("procedures/month_end.sql");
    assert_eq!(
        references(&month, "load_orders"),
        [("7:10-7:21".to_string(), Call)]
    );
    assert_eq!(
        references(&month, "fee"),
        [("5:25-5:28".to_string(), Call)],
        "`AS fee` is an alias"
    );
    let feed = golden_file("pipelines/orders_proc.sql");
    assert_eq!(
        references(&feed, "load_orders"),
        [("3:16-3:27".to_string(), Named)]
    );
    let dropped = "drop procedure if exists db.p; drop function q; call db.p(); select p, q from p";
    assert_eq!(
        references(dropped, "p").len(),
        2,
        "the drop and the call, not the column or the table"
    );
    assert_eq!(references(dropped, "q").len(), 1);
}

#[test]
fn a_text_that_calls_the_routine_is_listed_and_a_label_is_not() {
    let note = golden_file("procedures/audit_note.sql");
    let found = find_routine_references(&note, "audit_note");
    assert_eq!(
        found
            .in_texts
            .iter()
            .map(|span| place_of(&note, *span))
            .collect::<Vec<_>>(),
        ["3:52-3:62"]
    );
    let load = golden_file("procedures/load_orders.sql");
    assert!(
        find_routine_references(&load, "load_orders")
            .in_texts
            .is_empty()
    );
    assert_eq!(
        find_called_texts("a fee(1) and CALL fee and fee", "fee").len(),
        2
    );
    assert_eq!(find_called_texts("a fee and a feed(1)", "fee").len(), 0);
}

#[test]
fn the_name_at_a_place_is_what_it_reads() {
    let text = golden_file("procedures/load_orders.sql");
    let file = read_routine_file(&text);
    let at = |needle: &str, shift: usize| text.find(needle).unwrap() + shift;
    let name = |offset: usize| match find_name_at(&text, &file, offset) {
        Some(NameAt::Declared { declared, .. }) => Some(format!(
            "{} {}",
            declared.name,
            place_of(&text, declared.at)
        )),
        Some(NameAt::Routine { name, .. }) => Some(format!("routine {name}")),
        None => None,
    };
    assert_eq!(
        name(at("batch_id, ': '", 2)).as_deref(),
        Some("batch_id 3:41-3:49")
    );
    assert_eq!(
        name(at("total = total", 8)).as_deref(),
        Some("total 5:5-5:10")
    );
    assert_eq!(name(at("r.amount", 0)).as_deref(), Some("r 9:9-9:10"));
    assert_eq!(name(at("r.amount", 3)), None, "a field");
    assert_eq!(name(at("SELECT amount FROM", 8)), None, "a column");
    assert_eq!(name(at("'batch '", 2)), None, "a text");
    assert_eq!(
        name(at("PROCEDURE load_orders", 12)).as_deref(),
        Some("routine load_orders")
    );
    assert_eq!(name(at("FUNCTION fee", 10)).as_deref(), Some("routine fee"));
    assert_eq!(
        name(at("RETURN amount", 8)).as_deref(),
        Some("amount 19:32-19:38")
    );
    let month = golden_file("procedures/month_end.sql");
    let file = read_routine_file(&month);
    let found =
        find_name_at(&month, &file, month.find("CALL load_orders").unwrap() + 6);
    assert!(
        matches!(found, Some(NameAt::Routine { name, .. }) if name == "load_orders")
    );
    let alias = find_name_at(&month, &file, month.find("AS fee").unwrap() + 4);
    assert_eq!(alias, None);
}

/// A problem of the golden's section `problems`: `severity place message`, then the
/// related places.
#[derive(Debug, PartialEq, Eq)]
struct GoldenProblem {
    file: String,
    severity: String,
    place: String,
    message: String,
    related: Vec<(String, String)>,
}

fn golden_problems() -> Vec<GoldenProblem> {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/edit/goldens/procedures.md"),
    )
    .unwrap();
    let section = text.split("\n## problems\n").nth(1).unwrap();
    section
        .split("```\n")
        .skip(1)
        .step_by(2)
        .filter(|block| {
            block.starts_with("procedures/") || block.starts_with("pipelines/")
        })
        .map(|block| {
            let mut lines = block.lines();
            let file = lines.next().unwrap().to_string();
            let problem = lines.next().unwrap();
            let (severity, rest) = problem.split_once(' ').unwrap();
            let (place, message) = rest.split_once(' ').unwrap();
            let related = lines
                .filter_map(|line| line.trim().strip_prefix("related "))
                .map(|rest| {
                    let (place, message) = rest.split_once(' ').unwrap();
                    (place.to_string(), message.to_string())
                })
                .collect();
            GoldenProblem {
                file,
                severity: severity.to_string(),
                place: place.to_string(),
                message: message.to_string(),
                related,
            }
        })
        .collect()
}

/// What the reader says of a file: the broken statements of `parse_statements_tolerantly`
/// as errors, and an unclosed `DELIMITER` as a warning.
fn read_problems(file: &str, text: &str) -> Vec<GoldenProblem> {
    let describe = |severity: &str, problem: &SyntaxProblem| GoldenProblem {
        file: file.to_string(),
        severity: severity.to_string(),
        place: place_of(text, problem.at),
        message: problem.message.clone(),
        related: problem
            .related
            .iter()
            .map(|(span, message)| (place_of(text, *span), message.clone()))
            .collect(),
    };
    let mut found: Vec<GoldenProblem> = parse_statements_tolerantly(text)
        .iter()
        .filter_map(|outcome| match outcome {
            StatementOutcome::Broken { problem, .. } => {
                Some(describe("error", problem))
            }
            StatementOutcome::Parsed { .. } => None,
        })
        .collect();
    found.extend(
        find_unclosed_delimiter(text).map(|problem| describe("warning", &problem)),
    );
    found
}

#[test]
fn a_broken_file_is_told_in_the_words_of_the_golden() {
    let golden = golden_problems();
    assert_eq!(golden.len(), 8);
    for expected in golden {
        let text = golden_file(&expected.file);
        assert_eq!(read_problems(&expected.file, &text), [expected]);
    }
}

#[test]
fn the_other_files_of_the_golden_have_no_problem() {
    for file in [
        "procedures/load_orders.sql",
        "procedures/month_end.sql",
        "pipelines/orders_feed.sql",
        "pipelines/orders_proc.sql",
        "procedures/lot_report.sql",
        "procedures/big_orders.sql",
    ] {
        let text = golden_file(file);
        assert_eq!(read_problems(file, &text), [], "{file}");
    }
}

#[test]
fn a_break_in_a_statement_that_is_no_routine_keeps_the_parsers_words() {
    for (text, words) in [
        (
            "select 'abc",
            "SQL syntax error: Unterminated string literal",
        ),
        (
            "select 1 select 2",
            "SQL syntax error: expected end of statement, found `select`",
        ),
    ] {
        let found = read_problems("scratch.sql", text);
        assert_eq!(found.len(), 1, "{text}");
        assert_eq!(found[0].message, words, "{text}");
    }
}

#[test]
fn a_delimiter_that_is_set_back_or_never_set_is_no_problem() {
    for text in [
        "CREATE PROCEDURE p() AS BEGIN ECHO SELECT 1; END",
        "DELIMITER //\nCREATE PROCEDURE p() AS BEGIN ECHO SELECT 1; END //\nDELIMITER ;\nSELECT 1",
        "DELIMITER //\nCREATE PROCEDURE p() AS BEGIN ECHO SELECT 1; END //\n",
        "DELIMITER //\n",
    ] {
        assert_eq!(read_problems("a.sql", text), [], "{text}");
    }
}

#[test]
fn the_closing_a_body_wants_is_written_in_the_case_of_its_opener() {
    for (text, message) in [
        (
            "create procedure p() as begin echo select 1;",
            "Expected `end` at the end: the `begin` on line 1 is not closed.",
        ),
        (
            "CREATE PROCEDURE p() AS BEGIN WHILE 1 = 1 LOOP ECHO SELECT 1; END;",
            "Expected `END LOOP` at the end: the `LOOP` on line 1 is not closed.",
        ),
        (
            "CREATE PROCEDURE p(x INT) AS BEGIN CASE x WHEN 1 THEN ECHO SELECT 1;",
            "Expected `END` at the end: the `CASE` on line 1 is not closed.",
        ),
        // The function `IF(a, b, c)` opens no block, though a `THEN` follows in the statement.
        (
            "CREATE PROCEDURE p() AS BEGIN SELECT IF(a,1,2), CASE WHEN x THEN 1 END FROM t;",
            "Expected `END` at the end: the `BEGIN` on line 1 is not closed.",
        ),
        // An `IF` at the start of a statement still does, after each place one can start.
        (
            "CREATE PROCEDURE p() AS BEGIN IF a THEN ECHO SELECT 1;",
            "Expected `END IF` at the end: the `IF` on line 1 is not closed.",
        ),
        (
            "CREATE PROCEDURE p() AS BEGIN IF a THEN IF b THEN ECHO SELECT 1; END IF;",
            "Expected `END IF` at the end: the `IF` on line 1 is not closed.",
        ),
        (
            "CREATE PROCEDURE p() AS BEGIN IF a THEN ECHO SELECT 1; ELSE IF b THEN ECHO SELECT 2; END IF;",
            "Expected `END IF` at the end: the `IF` on line 1 is not closed.",
        ),
    ] {
        let found = read_problems("a.sql", text);
        assert_eq!(found.len(), 1, "{text}");
        assert_eq!(found[0].message, message, "{text}");
    }
}

#[test]
fn a_word_that_names_an_object_is_no_use_of_a_name() {
    let text = golden_file("procedures/object_names.sql");
    let cases: [(&str, &str, &[&str]); 4] = [
        ("names_a", "tmp", &["1:37-1:40", "5:29-5:32", "7:17-7:20"]),
        ("names_b", "tmp", &["11:37-11:40", "16:17-16:20"]),
        ("names_c", "tmp", &["19:37-19:40", "24:17-24:20"]),
        ("names_c", "helper", &["19:46-19:52", "24:27-24:33"]),
    ];
    for (routine, name, expected) in cases {
        let found = uses_of(&text, routine, name);
        assert_eq!(places_of(&text, &found), expected, "{routine}.{name}");
    }
    let file = read_routine_file(&text);
    for (marker, shift) in [
        ("TABLE IF EXISTS tmp", 16),
        ("TEMPORARY TABLE tmp (", 16),
        ("TEMPORARY TABLE tmp (tmp", 21),
        ("INSERT INTO tmp", 12),
        ("FROM tmp;", 5),
        ("sat_order tmp", 10),
        ("ADD COLUMN tmp", 11),
        ("FUNCTION IF EXISTS tmp", 19),
        ("PROCEDURE tmp;", 10),
        ("PROCEDURE IF EXISTS helper", 20),
    ] {
        let offset = text.find(marker).unwrap_or_else(|| panic!("{marker}")) + shift;
        // A routine of that name, never the parameter.
        assert!(
            !matches!(
                find_name_at(&text, &file, offset),
                Some(NameAt::Declared { .. })
            ),
            "{marker}"
        );
    }
}

#[test]
fn the_name_of_a_cte_and_the_table_after_a_call_are_no_use() {
    let text = "CREATE PROCEDURE p(tmp INT) AS DECLARE q QUERY(a INT) = WITH tmp AS (SELECT 1 AS a) \
                SELECT a FROM tmp; BEGIN CALL tmp; USE tmp; ECHO SELECT tmp AS t; END";
    let found = uses_of(text, "p", "tmp");
    let at: Vec<&str> = found
        .uses
        .iter()
        .map(|used| &text[used.at.start..used.at.end])
        .collect();
    assert_eq!(at, ["tmp", "tmp"], "{found:?}");
    assert_eq!(found.uses[1].at.start, text.rfind("tmp AS t").unwrap());
}

#[test]
fn the_bare_alias_of_a_select_list_is_no_use_and_is_told() {
    let text = golden_file("procedures/alias_names.sql");
    let found = uses_of(&text, "alias_a", "tmp");
    assert_eq!(places_of(&text, &found), ["1:37-1:40", "4:17-4:20"]);
    let aliases = |routine: &str, name: &str| -> Vec<String> {
        uses_of(&text, routine, name)
            .in_aliases
            .iter()
            .map(|span| place_of(&text, *span))
            .collect()
    };
    assert_eq!(aliases("alias_a", "tmp"), ["3:43-3:46"]);
    assert_eq!(aliases("alias_b", "tmp"), ["9:19-9:22"]);
    assert_eq!(
        aliases("alias_c", "tmp"),
        ["14:31-14:34", "16:55-16:58", "17:38-17:41"]
    );
    assert_eq!(aliases("alias_d", "tmp"), ["22:32-22:35", "23:19-23:22"]);
    let file = read_routine_file(&text);
    for (marker, shift) in [("SELECT 1 tmp;\n    ECHO", 9), ("SELECT a tmp", 9)] {
        let offset = text.find(marker).unwrap() + shift;
        assert_eq!(find_name_at(&text, &file, offset), None, "{marker}");
    }
    for text in [
        "CREATE PROCEDURE p(tmp INT) AS BEGIN ECHO SELECT tmp, tmp + 1 AS a, DISTINCT tmp; END",
        "CREATE PROCEDURE p(tmp INT) AS BEGIN ECHO SELECT 1 AS tmp, 2 AS \
         x FROM t WHERE c = tmp; END",
    ] {
        assert!(uses_of(text, "p", "tmp").in_aliases.is_empty(), "{text}");
    }
}

#[test]
fn the_object_names_of_a_long_routine_are_found_in_time_that_grows_with_its_length() {
    let statements = 6000;
    let mut text = String::from("CREATE PROCEDURE p() AS\nBEGIN\n");
    for index in 0..statements {
        text.push_str(&format!("  INSERT INTO t{index} VALUES (1, 2);\n"));
    }
    text.push_str("END;\n");
    let file = read_routine_file(&text);
    let routine = file.routines().next().expect("the procedure is read");
    let started = std::time::Instant::now();
    let names = find_object_names(&text, routine);
    let took = started.elapsed();
    assert_eq!(names.len(), statements, "the table of each insert");
    assert!(took < std::time::Duration::from_secs(2), "took {took:?}");
}

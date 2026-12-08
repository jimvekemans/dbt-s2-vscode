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

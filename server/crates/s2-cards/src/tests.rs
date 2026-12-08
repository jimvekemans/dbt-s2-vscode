use std::path::Path;

use super::*;

fn link(text: &str) -> Linked {
    Linked::new(text, format!("file:///project/{}", text.replace(' ', "_")))
}

fn links(texts: &[&str]) -> Vec<Linked> {
    texts.iter().map(|text| link(text)).collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

fn typed(columns: &[(&str, &str)]) -> Vec<TypedColumn> {
    columns
        .iter()
        .map(|(name, data_type)| TypedColumn {
            name: name.to_string(),
            data_type: Some(data_type.to_string()),
        })
        .collect()
}

/// The card as the golden shows it.
fn plain(card: &Card) -> String {
    strip_link_targets(&render_card(card))
        .trim_end()
        .to_string()
}

fn word(sign: &str) -> &'static Word {
    find_word(sign).unwrap_or_else(|| panic!("no word {sign}"))
}

fn setting(key: &str) -> &'static Setting {
    find_setting(key).unwrap_or_else(|| panic!("no setting {key}"))
}

/// `(section, block)`: a block is the text between two lines of four backticks.
fn golden_blocks() -> Vec<(String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/edit/goldens/hovers.md");
    let text = std::fs::read_to_string(path).unwrap();
    let mut blocks = Vec::new();
    let mut section = String::new();
    let mut block: Option<Vec<&str>> = None;
    for line in text.lines() {
        match (&mut block, line) {
            (None, "````") => block = Some(Vec::new()),
            (Some(lines), "````") => {
                blocks.push((section.clone(), lines.join("\n")));
                block = None;
            }
            (Some(lines), _) => lines.push(line),
            (None, _) => {
                if let Some(name) = line.strip_prefix("## ") {
                    section = name.to_string();
                }
            }
        }
    }
    blocks
}

enum Expected {
    Whole(Card),
    /// The block is one line of the card.
    LineOf(Card),
    StaleLine(Stale),
}

fn hub_customer() -> TableFacts {
    TableFacts {
        name: link("hub_customer"),
        built: Built::Table,
        database: Some("analytics".to_string()),
        description: None,
        columns: TableColumns::Known(typed(&[
            ("hub_customer_hkey", "char(32)"),
            ("customer_bk", "varchar(40)"),
            ("dv_load_ts", "datetime(6)"),
        ])),
        keys: TableKeys {
            shard_key: strings(&["hub_customer_hkey"]),
            primary_key: strings(&["hub_customer_hkey"]),
            ..TableKeys::default()
        },
        warehouse: None,
        read_by: Some(6),
        defined_in: Some(link("models/raw_vault/hub_customer.sql")),
    }
}

fn customer_orders() -> TableFacts {
    TableFacts {
        name: link("customer_orders"),
        built: Built::Table,
        database: Some("analytics".to_string()),
        description: None,
        columns: TableColumns::Known(typed(&[
            ("hub_customer_hkey", "char(32)"),
            ("customer_bk", "varchar(40)"),
            ("customer_name", "varchar(120)"),
            ("country_name", "varchar(80)"),
            ("order_count", "bigint"),
            ("total_amount", "decimal(40,2)"),
            ("last_order_ts", "datetime(6)"),
        ])),
        keys: TableKeys {
            shard_key: strings(&["hub_customer_hkey"]),
            rebuild: Some(Rebuild {
                strategy: RefreshStrategy::Swap,
                chunks: 4,
            }),
            ..TableKeys::default()
        },
        warehouse: None,
        read_by: Some(0),
        defined_in: Some(link("models/marts/customer_orders.sql")),
    }
}

fn source_table(name: &str, columns: TableColumns) -> TableFacts {
    TableFacts {
        name: link(name),
        built: Built::Source,
        database: Some("raw_vault".to_string()),
        description: None,
        columns,
        keys: TableKeys::default(),
        warehouse: None,
        read_by: None,
        defined_in: None,
    }
}

fn function(name: &str, kind: FunctionKind, parameters: &[&str]) -> FunctionFacts {
    FunctionFacts {
        name: name.to_string(),
        kind,
        parameters: Parameters::Named(strings(parameters)),
        about: None,
        returns: None,
        docs: None,
    }
}

fn defined_macro(name: &str, parameters: &[&str], origin: MacroOrigin) -> DefinedMacro {
    DefinedMacro {
        name: name.to_string(),
        parameters: Some(strings(parameters)),
        origin,
        description: None,
        rendered: None,
    }
}

fn table(facts: TableFacts) -> Card {
    Card::Table(Box::new(facts))
}

/// The cards of `hovers.md`, in its order, from facts written here.
fn golden_cards() -> Vec<(&'static str, Expected)> {
    use Expected::*;
    let sat_order = source_table(
        "raw.sat_order",
        TableColumns::Known(typed(&[
            ("hub_order_hkey", "char(32)"),
            ("amount", "decimal(18,2)"),
            ("order_ts", "datetime(6)"),
        ])),
    );
    let orders_stream = source_table(
        "raw.orders_stream",
        TableColumns::NotDeclared {
            declare_in: link("models/sources.yml"),
        },
    );
    vec![
        (
            "column",
            Whole(Card::Column(ColumnFacts {
                name: "total_amount".to_string(),
                made: Some(Made::Aggregated),
                data_type: Some("decimal(40,2)".to_string()),
                expression: Some("sum(amount)".to_string()),
                comes_from: links(&["raw.sat_order.amount"]),
                feeds: Some(Feeds::default()),
                ..ColumnFacts::default()
            })),
        ),
        (
            "column",
            Whole(Card::Column(ColumnFacts {
                name: "amount".to_string(),
                made: Some(Made::Copied),
                data_type: Some("decimal(18,2)".to_string()),
                read_from: Some(ReadFrom {
                    input: link("orders"),
                    column: link("sat_order.amount"),
                }),
                comes_from: links(&["raw.sat_order.amount"]),
                ..ColumnFacts::default()
            })),
        ),
        (
            "column",
            Whole(Card::Column(ColumnFacts {
                name: "last_order_ts".to_string(),
                made: Some(Made::Aggregated),
                data_type: Some("datetime(6)".to_string()),
                expression: Some(
                    "max(case when order_rank = 1 then order_ts end)".to_string(),
                ),
                comes_from: links(&["raw.sat_order.order_ts"]),
                feeds: Some(Feeds::default()),
                ..ColumnFacts::default()
            })),
        ),
        (
            "column",
            Whole(Card::Column(ColumnFacts {
                name: "order_rank".to_string(),
                made: Some(Made::Window),
                expression: Some(
                    "row_number() over (\n            partition by customers.hub_customer_hkey\n            order by orders.order_ts desc\n        )"
                        .to_string(),
                ),
                ..ColumnFacts::default()
            })),
        ),
        (
            "column",
            Whole(Card::UnknownName(UnknownNameFacts {
                sentence: "`orders` has no column `amont`. Did you mean `amount`?"
                    .to_string(),
            })),
        ),
        (
            "star",
            Whole(Card::Star(StarFacts {
                inputs: links(&["hub_customer"]),
                columns: StarColumns::Known(strings(&[
                    "hub_customer_hkey",
                    "customer_bk",
                    "dv_load_ts",
                ])),
            })),
        ),
        (
            "star",
            Whole(Card::Star(StarFacts {
                inputs: links(&["raw.orders_stream"]),
                columns: StarColumns::NotDeclared {
                    declare_in: link("models/sources.yml"),
                },
            })),
        ),
        (
            "cte",
            Whole(Card::Cte(CteFacts {
                name: "links".to_string(),
                columns: Some(strings(&[
                    "link_customer_order_hkey",
                    "hub_customer_hkey",
                    "hub_order_hkey",
                    "dv_load_ts",
                ])),
                reads: links(&["link_customer_order"]),
                read_by: vec![CteReader::Cte(link("joined"))],
            })),
        ),
        (
            "cte",
            Whole(Card::Cte(CteFacts {
                name: "joined".to_string(),
                columns: Some(strings(&[
                    "hub_customer_hkey",
                    "customer_bk",
                    "customer_name",
                    "country_name",
                    "amount",
                    "order_ts",
                    "order_rank",
                ])),
                reads: links(&["customers", "details", "links", "orders", "countries"]),
                read_by: vec![CteReader::FinalSelect],
            })),
        ),
        (
            "alias",
            Whole(Card::Alias(AliasFacts {
                name: "customers".to_string(),
                stands_for: AliasTarget::Table(Box::new(hub_customer())),
            })),
        ),
        ("model", Whole(table(hub_customer()))),
        ("model", Whole(table(customer_orders()))),
        (
            "model",
            LineOf(table(TableFacts {
                warehouse: Some(WarehouseReading {
                    rows: 12_400,
                    read_when: "today at 09:12".to_string(),
                }),
                ..customer_orders()
            })),
        ),
        (
            "source",
            Whole(table(TableFacts {
                read_by: Some(1),
                defined_in: Some(link("models/sources.yml")),
                ..sat_order
            })),
        ),
        (
            "source",
            Whole(table(TableFacts {
                read_by: Some(1),
                defined_in: Some(link("models/sources.yml")),
                ..orders_stream
            })),
        ),
        (
            "function",
            Whole(Card::Function(FunctionFacts {
                about: Some(FunctionAbout::Description(
                    "Adds up the values of each group. NULL when no value of the group is set."
                        .to_string(),
                )),
                returns: Some(Returns::Here("decimal(40,2)".to_string())),
                docs: Some(link("SingleStore: SUM")),
                ..function("sum", FunctionKind::Aggregate, &["value"])
            })),
        ),
        (
            "function",
            Whole(Card::Function(FunctionFacts {
                about: Some(FunctionAbout::Description(
                    "Numbers the rows of each partition 1, 2, 3 in the order given."
                        .to_string(),
                )),
                returns: Some(Returns::Always("bigint".to_string())),
                docs: Some(link("SingleStore: ROW_NUMBER")),
                ..function("row_number", FunctionKind::Window, &[])
            })),
        ),
        (
            "function",
            Whole(Card::Function(FunctionFacts {
                parameters: Parameters::Measured {
                    count: 2,
                    engine: "SingleStore 10.10".to_string(),
                },
                ..function("nullif", FunctionKind::Scalar, &[])
            })),
        ),
        (
            "type",
            Whole(Card::Type(TypeFacts {
                written: "decimal(18,2)".to_string(),
                shape: TypeShape::Decimal {
                    digits: 18,
                    after_point: 2,
                },
            })),
        ),
        (
            "type",
            Whole(Card::Type(TypeFacts {
                written: "datetime(6)".to_string(),
                shape: TypeShape::DateTime { fraction_digits: 6 },
            })),
        ),
        (
            "type",
            Whole(Card::Type(TypeFacts {
                written: "char(32)".to_string(),
                shape: TypeShape::Char { length: 32 },
            })),
        ),
        (
            "singlestore-words",
            Whole(Card::Word(WordFacts {
                written: ":>".to_string(),
                word: word(":>"),
                docs: Some(link("SingleStore: CAST or CONVERT")),
            })),
        ),
        (
            "singlestore-words",
            Whole(Card::Word(WordFacts {
                written: "::$".to_string(),
                word: word("::$"),
                docs: Some(link("SingleStore: JSON_EXTRACT_<type>")),
            })),
        ),
        (
            "macro",
            Whole(Card::Macro(MacroFacts::Defined(DefinedMacro {
                rendered: Some(Rendered::Text("{rendered}".to_string())),
                ..defined_macro("chunk_where", &["column"], MacroOrigin::Adapter)
            }))),
        ),
        (
            "macro",
            Whole(Card::Macro(MacroFacts::Defined(DefinedMacro {
                description: Some(
                    "An import CTE with a chunk filter, the way a project wraps the chunk macros."
                        .to_string(),
                ),
                rendered: Some(Rendered::Text(
                    "sat_order as (\n    select * from `analytics`.`sat_order`\n    {rendered}\n)"
                        .to_string(),
                )),
                ..defined_macro(
                    "import_chunked",
                    &["model_name", "chunk_key"],
                    MacroOrigin::Project {
                        file: link("macros/import_chunked.sql"),
                    },
                )
            }))),
        ),
        (
            "macro",
            Whole(Card::Macro(MacroFacts::Defined(DefinedMacro {
                rendered: Some(Rendered::NotShown { variable: None }),
                ..defined_macro(
                    "pick_column",
                    &["name"],
                    MacroOrigin::Project {
                        file: link("macros/pick_column.sql"),
                    },
                )
            }))),
        ),
        (
            "macro",
            Whole(Card::Macro(MacroFacts::Defined(DefinedMacro {
                rendered: Some(Rendered::NotShown {
                    variable: Some("S2_TOKEN".to_string()),
                }),
                ..defined_macro(
                    "get_env",
                    &["name"],
                    MacroOrigin::Project {
                        file: link("macros/get_env.sql"),
                    },
                )
            }))),
        ),
        (
            "variable",
            Whole(Card::Variable(VariableFacts {
                name: "first_day".to_string(),
                state: VariableState::Set {
                    value: "'2020-01-01'".to_string(),
                    set_in: link("dbt_project.yml"),
                },
            })),
        ),
        (
            "variable",
            Whole(Card::Variable(VariableFacts {
                name: "first_day".to_string(),
                state: VariableState::Defaulted {
                    default: "'2020-01-01'".to_string(),
                    project_file: link("dbt_project.yml"),
                },
            })),
        ),
        (
            "variable",
            Whole(Card::Variable(VariableFacts {
                name: "first_day".to_string(),
                state: VariableState::Missing,
            })),
        ),
        (
            "setting",
            Whole(Card::Setting(SettingFacts {
                setting: setting("shard_key"),
                value: Some(Here::Value("hub_customer_hkey".to_string())),
                link: None,
            })),
        ),
        (
            "setting",
            Whole(Card::Setting(SettingFacts {
                setting: setting("chunks"),
                value: Some(Here::Value("4".to_string())),
                link: Some(link("Show Chunk Plan")),
            })),
        ),
        (
            "setting",
            Whole(Card::Setting(SettingFacts {
                setting: setting("full_refresh_strategy"),
                value: Some(Here::Value("swap".to_string())),
                link: None,
            })),
        ),
        (
            "setting",
            Whole(Card::Setting(SettingFacts {
                setting: setting("tags"),
                value: Some(Here::Written("{{ env_var('S2_TAG') }}".to_string())),
                link: None,
            })),
        ),
        (
            "setting",
            Whole(Card::Setting(SettingFacts {
                setting: setting("tags"),
                value: Some(Here::Withheld),
                link: None,
            })),
        ),
        (
            "described",
            Whole(table(TableFacts {
                name: link("dim_customer"),
                built: Built::Table,
                database: Some("analytics".to_string()),
                description: Some(
                    "One row per customer, with the name and segment as they are today."
                        .to_string(),
                ),
                columns: TableColumns::Known(typed(&[
                    ("hub_customer_hkey", "char(32)"),
                    ("customer_name", "varchar(120)"),
                    ("segment", "varchar(20)"),
                ])),
                keys: TableKeys::default(),
                warehouse: None,
                read_by: Some(2),
                defined_in: Some(link("models/marts/dim_customer.sql")),
            })),
        ),
        (
            "described",
            Whole(Card::Column(ColumnFacts {
                name: "segment".to_string(),
                made: Some(Made::Copied),
                data_type: Some("varchar(20)".to_string()),
                description: Some(
                    "The market segment sales assigned; empty for customers older than 2019."
                        .to_string(),
                ),
                read_from: Some(ReadFrom {
                    input: link("details"),
                    column: link("sat_customer.segment"),
                }),
                comes_from: links(&["raw.sat_customer.segment"]),
                ..ColumnFacts::default()
            })),
        ),
        (
            "described",
            Whole(Card::EnvVar(EnvVarFacts {
                name: "S2_HOST".to_string(),
                state: EnvVarState::Set,
            })),
        ),
        (
            "described",
            Whole(Card::EnvVar(EnvVarFacts {
                name: "S2_HOST".to_string(),
                state: EnvVarState::Missing,
            })),
        ),
        ("long lists", Whole(table(wide_table(14)))),
        (
            "long lists",
            Whole(Card::Column(ColumnFacts {
                name: "full_key".to_string(),
                made: Some(Made::Computed),
                data_type: Some("varchar(70)".to_string()),
                expression: Some("concat(a, b, c, d, e, f, g)".to_string()),
                comes_from: links(&[
                    "raw.wide.a",
                    "raw.wide.b",
                    "raw.wide.c",
                    "raw.wide.d",
                    "raw.wide.e",
                    "raw.wide.f",
                    "raw.wide.g",
                ]),
                feeds: Some(Feeds::default()),
                ..ColumnFacts::default()
            })),
        ),
        ("while typing", StaleLine(Stale::JinjaIncomplete)),
        ("while typing", StaleLine(Stale::SqlIncomplete)),
        ("while typing", StaleLine(Stale::ProjectReading)),
    ]
}

fn wide_table(columns: usize) -> TableFacts {
    TableFacts {
        name: link("sat_wide"),
        built: Built::Table,
        database: Some("analytics".to_string()),
        description: None,
        columns: TableColumns::Known(
            (1..=columns)
                .map(|index| TypedColumn {
                    name: format!("c{index:02}"),
                    data_type: Some("int".to_string()),
                })
                .collect(),
        ),
        keys: TableKeys::default(),
        warehouse: None,
        read_by: Some(0),
        defined_in: Some(link("models/raw_vault/sat_wide.sql")),
    }
}

#[test]
fn every_card_of_the_golden_is_rendered_word_for_word() {
    let blocks = golden_blocks();
    let cards = golden_cards();
    assert_eq!(blocks.len(), 44, "blocks in hovers.md");
    assert_eq!(cards.len(), blocks.len(), "a card for every block");
    for ((section, block), (card_section, expected)) in blocks.iter().zip(&cards) {
        assert_eq!(section, card_section, "{block}");
        match expected {
            Expected::Whole(card) => assert_eq!(&plain(card), block, "in {section}"),
            Expected::LineOf(card) => {
                let text = plain(card);
                assert!(
                    text.lines().any(|line| line == block),
                    "in {section}: {block:?} is no line of\n{text}"
                );
            }
            Expected::StaleLine(why) => {
                let card = render_card(&Card::Type(TypeFacts {
                    written: "char(32)".to_string(),
                    shape: TypeShape::Char { length: 32 },
                }));
                let text = add_stale_line(&card, *why);
                assert!(text.starts_with(&card), "{text}");
                assert!(text.ends_with(&format!("\n\n{block}\n")), "{text}");
            }
        }
    }
}

#[test]
fn the_live_line_is_under_the_keys() {
    let card = plain(&table(TableFacts {
        warehouse: Some(WarehouseReading {
            rows: 1,
            read_when: "yesterday at 17:40".to_string(),
        }),
        ..customer_orders()
    }));
    let lines: Vec<&str> = card.lines().collect();
    let keys = lines.iter().position(|line| line.starts_with("Shard key"));
    let live = lines
        .iter()
        .position(|line| line.starts_with("In the warehouse"));
    assert_eq!(live, keys.map(|keys| keys + 1), "{card}");
    assert!(card.contains("In the warehouse: about 1 row · read yesterday at 17:40"));
}

fn minimal_cards() -> Vec<Card> {
    let bare_table = TableFacts {
        name: link("t"),
        built: Built::Table,
        database: None,
        description: None,
        columns: TableColumns::NotKnown,
        keys: TableKeys::default(),
        warehouse: None,
        read_by: None,
        defined_in: None,
    };
    vec![
        Card::Column(ColumnFacts {
            name: "c".to_string(),
            ..ColumnFacts::default()
        }),
        Card::Column(ColumnFacts {
            name: "c".to_string(),
            feeds: Some(Feeds::default()),
            ..ColumnFacts::default()
        }),
        Card::Star(StarFacts {
            inputs: Vec::new(),
            columns: StarColumns::NotKnown,
        }),
        Card::Star(StarFacts {
            inputs: Vec::new(),
            columns: StarColumns::Known(Vec::new()),
        }),
        Card::Cte(CteFacts {
            name: "x".to_string(),
            columns: None,
            reads: Vec::new(),
            read_by: Vec::new(),
        }),
        Card::Cte(CteFacts {
            name: "x".to_string(),
            columns: Some(Vec::new()),
            reads: Vec::new(),
            read_by: Vec::new(),
        }),
        Card::Alias(AliasFacts {
            name: "a".to_string(),
            stands_for: AliasTarget::Subquery { columns: None },
        }),
        Card::Alias(AliasFacts {
            name: "a".to_string(),
            stands_for: AliasTarget::Cte {
                cte: link("x"),
                columns: None,
            },
        }),
        Card::Alias(AliasFacts {
            name: "a".to_string(),
            stands_for: AliasTarget::Table(Box::new(bare_table.clone())),
        }),
        table(bare_table.clone()),
        table(TableFacts {
            columns: TableColumns::Known(Vec::new()),
            ..bare_table.clone()
        }),
        table(TableFacts {
            built: Built::Ephemeral,
            ..bare_table.clone()
        }),
        table(TableFacts {
            columns: TableColumns::Known(vec![TypedColumn {
                name: "c".to_string(),
                data_type: None,
            }]),
            keys: TableKeys {
                rebuild: Some(Rebuild {
                    strategy: RefreshStrategy::InPlace,
                    chunks: 1,
                }),
                ..TableKeys::default()
            },
            ..bare_table
        }),
        Card::Function(function("f", FunctionKind::Scalar, &[])),
        Card::Function(function("w", FunctionKind::Window, &[])),
        Card::Type(TypeFacts {
            written: "decimal(5,0)".to_string(),
            shape: TypeShape::Decimal {
                digits: 5,
                after_point: 0,
            },
        }),
        Card::Word(WordFacts {
            written: "div".to_string(),
            word: word("div"),
            docs: None,
        }),
        Card::Macro(MacroFacts::Defined(defined_macro(
            "m",
            &[],
            MacroOrigin::Dbt,
        ))),
        Card::Macro(MacroFacts::Builtin(find_builtin("this").unwrap())),
        Card::Variable(VariableFacts {
            name: "v".to_string(),
            state: VariableState::Missing,
        }),
        Card::EnvVar(EnvVarFacts {
            name: "E".to_string(),
            state: EnvVarState::Missing,
        }),
        Card::Setting(SettingFacts {
            setting: setting("chunks"),
            value: None,
            link: None,
        }),
    ]
}

#[test]
fn a_fact_that_is_not_known_leaves_no_trace() {
    for card in minimal_cards() {
        let text = render_card(&card);
        assert!(!text.trim().is_empty(), "{card:?}");
        for trace in [
            "unknown",
            "Unknown",
            "None",
            "Some(",
            "?",
            "[]",
            "[](",
            "· ·",
            " ·  ",
            "  ·",
            " 0 ",
            "0 columns",
            "0 chunks",
            "in \n",
        ] {
            assert!(!text.contains(trace), "{trace:?} in\n{text}");
        }
        for line in text.lines() {
            assert!(!line.ends_with(" ·") && !line.ends_with(' '), "{line:?}");
            assert!(
                !line.starts_with(" ·") && !line.starts_with('·'),
                "{line:?}"
            );
        }
        assert!(!text.contains("\n\n\n"), "{text}");
    }
}

fn names(count: usize) -> Vec<String> {
    (1..=count).map(|index| format!("c{index:02}")).collect()
}

#[test]
fn a_list_of_columns_stops_at_twelve() {
    let wide = plain(&table(wide_table(13)));
    assert!(wide.contains("13 columns"), "{wide}");
    assert!(wide.contains("c12 int, +1 more\n"), "{wide}");
    assert!(!wide.contains("c13"), "{wide}");
    let twelve = plain(&table(wide_table(12)));
    assert!(twelve.contains("c11 int, c12 int\n"), "{twelve}");
    assert!(!twelve.contains("more"), "{twelve}");

    let cte = plain(&Card::Cte(CteFacts {
        name: "wide".to_string(),
        columns: Some(names(15)),
        reads: Vec::new(),
        read_by: vec![CteReader::FinalSelect],
    }));
    assert!(cte.contains("15 columns"), "{cte}");
    assert!(cte.contains("c11, c12, +3 more\n"), "{cte}");

    let star = plain(&Card::Star(StarFacts {
        inputs: links(&["wide"]),
        columns: StarColumns::Known(names(13)),
    }));
    assert!(star.contains("13 columns of [wide]"), "{star}");
    assert!(star.ends_with("c11, c12, +1 more"), "{star}");

    let alias = plain(&Card::Alias(AliasFacts {
        name: "w".to_string(),
        stands_for: AliasTarget::Subquery {
            columns: Some(names(12)),
        },
    }));
    assert!(alias.ends_with("c11, c12"), "{alias}");
}

#[test]
fn every_other_list_stops_at_five() {
    let column = plain(&Card::Column(ColumnFacts {
        name: "k".to_string(),
        comes_from: links(&["a", "b", "c", "d", "e", "f"]),
        ..ColumnFacts::default()
    }));
    assert!(column.contains("- [e]\n- +1 more"), "{column}");
    assert!(!column.contains("[f]"), "{column}");

    let cte = plain(&Card::Cte(CteFacts {
        name: "x".to_string(),
        columns: None,
        reads: links(&["a", "b", "c", "d", "e", "f", "g"]),
        read_by: ["p", "q", "r", "s", "t", "u"]
            .iter()
            .map(|name| CteReader::Cte(link(name)))
            .collect(),
    }));
    assert!(
        cte.contains("Reads [a], [b], [c], [d], [e], +2 more · read by [p], [q], [r], [s], [t], +1 more"),
        "{cte}"
    );

    let ambiguous = plain(&Card::Column(ColumnFacts {
        name: "k".to_string(),
        data_type: Some("int".to_string()),
        caveats: vec![Caveat::Ambiguous(links(&["a", "b", "c", "d", "e", "f"]))],
        ..ColumnFacts::default()
    }));
    assert!(ambiguous.contains("[e], +1 more"), "{ambiguous}");
}

#[test]
fn code_stops_at_three_lines() {
    let expression = "coalesce(\n    a,\n    b,\n    c\n)";
    let column = plain(&Card::Column(ColumnFacts {
        name: "k".to_string(),
        data_type: Some("int".to_string()),
        expression: Some(expression.to_string()),
        ..ColumnFacts::default()
    }));
    assert!(
        column.contains("```sql\ncoalesce(\n    a,\n    b, …\n```"),
        "{column}"
    );

    let three = plain(&Card::Column(ColumnFacts {
        name: "k".to_string(),
        data_type: Some("int".to_string()),
        expression: Some("a\n+ b\n+ c".to_string()),
        ..ColumnFacts::default()
    }));
    assert!(three.contains("```sql\na\n+ b\n+ c\n```"), "{three}");

    let rendered = plain(&Card::Macro(MacroFacts::Defined(DefinedMacro {
        rendered: Some(Rendered::Text("one\ntwo\nthree\nfour\nfive".to_string())),
        ..defined_macro("m", &[], MacroOrigin::Dbt)
    })));
    assert!(rendered.contains("one\ntwo\nthree …\n```"), "{rendered}");

    let fenced = render_card(&Card::Column(ColumnFacts {
        name: "k".to_string(),
        expression: Some("'```'".to_string()),
        ..ColumnFacts::default()
    }));
    assert!(fenced.contains("````sql\n'```'\n````"), "{fenced}");
}

fn counted_lines(card: &str) -> usize {
    card.lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with("```"))
        .count()
}

fn fullest_cards() -> Vec<Card> {
    let long = "word ".repeat(80);
    let expression = "a\n+ b\n+ c\n+ d";
    let column = ColumnFacts {
        name: "k".to_string(),
        made: Some(Made::Computed),
        data_type: None,
        description: Some(long.clone()),
        expression: Some(expression.to_string()),
        read_from: Some(ReadFrom {
            input: link("i"),
            column: link("m.k"),
        }),
        comes_from: links(&["a", "b", "c", "d", "e", "f", "g"]),
        feeds: Some(Feeds {
            columns: 3,
            models: 2,
            row_use_models: 1,
        }),
        caveats: vec![
            Caveat::ThroughUnknownColumns,
            Caveat::Ambiguous(links(&["a", "b"])),
            Caveat::NotTraced {
                reason: "the model did not compile".to_string(),
                fix: "fix the error shown in Problems for this model".to_string(),
            },
        ],
    };
    let full_table = TableFacts {
        description: Some(long.clone()),
        keys: TableKeys {
            shard_key: strings(&["a"]),
            sort_key: strings(&["b"]),
            primary_key: strings(&["a"]),
            rebuild: Some(Rebuild {
                strategy: RefreshStrategy::Swap,
                chunks: 8,
            }),
        },
        warehouse: Some(WarehouseReading {
            rows: 5,
            read_when: "today at 09:12".to_string(),
        }),
        ..wide_table(40)
    };
    vec![
        Card::Column(column),
        table(full_table.clone()),
        Card::Alias(AliasFacts {
            name: "w".to_string(),
            stands_for: AliasTarget::Table(Box::new(full_table)),
        }),
        Card::Cte(CteFacts {
            name: "x".to_string(),
            columns: Some(names(30)),
            reads: links(&["a", "b", "c", "d", "e", "f"]),
            read_by: vec![CteReader::Cte(link("y")), CteReader::FinalSelect],
        }),
        Card::Star(StarFacts {
            inputs: links(&["a", "b", "c", "d"]),
            columns: StarColumns::NotDeclared {
                declare_in: link("models/sources.yml"),
            },
        }),
        Card::Function(FunctionFacts {
            about: Some(FunctionAbout::Description(long.clone())),
            returns: Some(Returns::Here("bigint".to_string())),
            docs: Some(link("SingleStore: F")),
            parameters: Parameters::Measured {
                count: 3,
                engine: "SingleStore 10.10".to_string(),
            },
            ..function("f", FunctionKind::Window, &[])
        }),
        Card::Macro(MacroFacts::Defined(DefinedMacro {
            description: Some(long.clone()),
            rendered: Some(Rendered::Text(expression.to_string())),
            ..defined_macro(
                "m",
                &["a", "b"],
                MacroOrigin::Package {
                    name: "dbt_utils".to_string(),
                },
            )
        })),
        Card::Setting(SettingFacts {
            setting: setting("chunks"),
            value: Some(Here::Value("8".to_string())),
            link: Some(link("Show Chunk Plan")),
        }),
    ]
}

#[test]
fn no_card_is_longer_than_twelve_lines() {
    let mut cards = fullest_cards();
    cards.extend(golden_cards().into_iter().filter_map(
        |(_, expected)| match expected {
            Expected::Whole(card) | Expected::LineOf(card) => Some(card),
            Expected::StaleLine(_) => None,
        },
    ));
    cards.extend(
        BUILTINS
            .iter()
            .map(|builtin| Card::Macro(MacroFacts::Builtin(builtin))),
    );
    cards.extend(SETTINGS.iter().map(|setting| {
        Card::Setting(SettingFacts {
            setting,
            value: Some(Here::Value("x".to_string())),
            link: None,
        })
    }));
    cards.extend(WORDS.iter().map(|word| {
        Card::Word(WordFacts {
            written: word.signs[0].to_string(),
            word,
            docs: Some(link("SingleStore: X")),
        })
    }));
    for card in cards {
        let text = render_card(&card);
        assert!(
            counted_lines(&text) <= 12,
            "{} lines:\n{text}",
            counted_lines(&text)
        );
    }
}

#[test]
fn a_description_is_cut_at_a_word() {
    let description = format!(
        "{}\nstill the first paragraph\n\nA second paragraph.",
        "The orders of a customer, counted per day and per country of delivery. "
            .repeat(3)
    );
    let card = plain(&table(TableFacts {
        description: Some(description.clone()),
        ..hub_customer()
    }));
    let paragraph = card.split("\n\n").nth(1).unwrap();
    assert!(paragraph.chars().count() <= 160, "{paragraph}");
    let kept = paragraph.strip_suffix(" …").expect("ends with …");
    let flat = description.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.starts_with(kept), "{kept}");
    assert_eq!(
        flat.as_bytes()[kept.len()],
        b' ',
        "cut inside a word: {kept}"
    );
    assert!(!card.contains("second paragraph"), "{card}");

    let short = plain(&table(TableFacts {
        description: Some("One row\nper customer.\n\nMore.".to_string()),
        ..hub_customer()
    }));
    assert_eq!(short.split("\n\n").nth(1), Some("One row per customer."));

    let one_word = "x".repeat(200);
    let card = plain(&table(TableFacts {
        description: Some(one_word),
        ..hub_customer()
    }));
    let paragraph = card.split("\n\n").nth(1).unwrap();
    assert!(paragraph.chars().count() <= 160 && paragraph.ends_with(" …"));
}

#[test]
fn an_environment_variable_never_shows_its_value() {
    // EnvVarFacts has no field for the value: a value cannot be passed at all.
    let set = plain(&Card::EnvVar(EnvVarFacts {
        name: "S2_PASSWORD".to_string(),
        state: EnvVarState::Set,
    }));
    assert_eq!(set, "**S2_PASSWORD** · environment variable · set");
    let defaulted = plain(&Card::EnvVar(EnvVarFacts {
        name: "S2_PORT".to_string(),
        state: EnvVarState::Defaulted {
            default: "'3306'".to_string(),
        },
    }));
    assert_eq!(
        defaulted,
        "**S2_PORT** · environment variable · not set, so '3306'\n\nThe default of this call is used."
    );
}

#[test]
fn one_and_many_are_spelled_right() {
    let one = plain(&table(TableFacts {
        columns: TableColumns::Known(typed(&[("a", "int")])),
        read_by: Some(1),
        ..hub_customer()
    }));
    assert!(one.contains("· 1 column\n"), "{one}");
    assert!(one.contains("Read by 1 model ·"), "{one}");

    let star = plain(&Card::Star(StarFacts {
        inputs: links(&["a"]),
        columns: StarColumns::Known(strings(&["x"])),
    }));
    assert!(star.starts_with("**\\*** · 1 column of [a]"), "{star}");

    let feeds = plain(&Card::Column(ColumnFacts {
        name: "k".to_string(),
        data_type: Some("int".to_string()),
        feeds: Some(Feeds {
            columns: 1,
            models: 1,
            row_use_models: 1,
        }),
        ..ColumnFacts::default()
    }));
    assert!(
        feeds
            .ends_with("Feeds 1 column in 1 model · used to filter or join in 1 model"),
        "{feeds}"
    );

    let measured = plain(&Card::Function(FunctionFacts {
        parameters: Parameters::Measured {
            count: 1,
            engine: "SingleStore 10.10".to_string(),
        },
        ..function("f", FunctionKind::Scalar, &[])
    }));
    assert_eq!(
        measured,
        "**f**(value) · function\n\nTakes 1 argument (measured on SingleStore 10.10)."
    );

    let rows = plain(&table(TableFacts {
        warehouse: Some(WarehouseReading {
            rows: 1_234_567,
            read_when: "today at 09:12".to_string(),
        }),
        ..hub_customer()
    }));
    assert!(rows.contains("about 1,234,567 rows"), "{rows}");
}

#[test]
fn a_star_names_up_to_three_inputs() {
    let first_line = |inputs: &[&str]| {
        let card = plain(&Card::Star(StarFacts {
            inputs: links(inputs),
            columns: StarColumns::Known(strings(&["x", "y"])),
        }));
        card.lines().next().unwrap().to_string()
    };
    assert_eq!(
        first_line(&["a", "b"]),
        "**\\*** · 2 columns of [a] and [b]"
    );
    assert_eq!(
        first_line(&["a", "b", "c"]),
        "**\\*** · 2 columns of [a], [b] and [c]"
    );
    assert_eq!(
        first_line(&["a", "b", "c", "d"]),
        "**\\*** · 2 columns of 4 inputs"
    );
    let unknown = plain(&Card::Star(StarFacts {
        inputs: links(&["a", "b"]),
        columns: StarColumns::NotKnown,
    }));
    assert!(
        unknown.starts_with("**\\*** · every column of [a] and [b]\n"),
        "{unknown}"
    );
}

#[test]
fn a_cte_nobody_reads_says_so() {
    let card = |reads: &[&str]| {
        plain(&Card::Cte(CteFacts {
            name: "x".to_string(),
            columns: None,
            reads: links(reads),
            read_by: Vec::new(),
        }))
    };
    assert_eq!(
        card(&["a"]),
        "**x** · CTE\n\nReads [a] · not read in this file"
    );
    assert_eq!(card(&[]), "**x** · CTE\n\nNot read in this file");
    let both = plain(&Card::Cte(CteFacts {
        name: "x".to_string(),
        columns: None,
        reads: Vec::new(),
        read_by: vec![
            CteReader::Cte(link("y")),
            CteReader::Cte(link("z")),
            CteReader::FinalSelect,
        ],
    }));
    assert_eq!(both, "**x** · CTE\n\nRead by [y], [z] and the final select");
}

#[test]
fn every_kind_of_table_says_how_it_is_built() {
    let first_line = |built: Built| {
        let card = plain(&table(TableFacts {
            built,
            ..hub_customer()
        }));
        card.lines().next().unwrap().to_string()
    };
    for (built, words) in [
        (Built::Table, "table in analytics"),
        (Built::View, "view in analytics"),
        (Built::Incremental, "incremental table in analytics"),
        (Built::Reference, "reference table in analytics"),
        (Built::Seed, "seed table in analytics"),
        (Built::Snapshot, "snapshot table in analytics"),
        (Built::Source, "source table in analytics"),
    ] {
        assert_eq!(
            first_line(built),
            format!("**hub_customer** · {words} · 3 columns")
        );
    }
}

#[test]
fn an_ephemeral_model_is_no_table() {
    let card = plain(&table(TableFacts {
        built: Built::Ephemeral,
        keys: TableKeys::default(),
        ..hub_customer()
    }));
    let first = card.lines().next().unwrap();
    assert!(first.contains("ephemeral"), "{first}");
    assert!(
        !first.contains("analytics") && !first.contains("table"),
        "{first}"
    );
}

#[test]
fn an_alias_says_what_it_stands_for_first() {
    let cte = plain(&Card::Alias(AliasFacts {
        name: "c".to_string(),
        stands_for: AliasTarget::Cte {
            cte: link("customers"),
            columns: Some(strings(&["a", "b"])),
        },
    }));
    assert_eq!(cte, "**c** · stands for [customers] · CTE\n\na, b");
    let subquery = plain(&Card::Alias(AliasFacts {
        name: "s".to_string(),
        stands_for: AliasTarget::Subquery {
            columns: Some(strings(&["a", "b", "c"])),
        },
    }));
    assert_eq!(
        subquery,
        "**s** · stands for a subquery · 3 columns\n\na, b, c"
    );
}

#[test]
fn a_refused_function_says_why() {
    let sentence = "SingleStore does not support the window function `cume_dist`.";
    let card = plain(&Card::Function(FunctionFacts {
        about: Some(FunctionAbout::Refused(sentence.to_string())),
        ..function("cume_dist", FunctionKind::Window, &[])
    }));
    assert_eq!(
        card,
        format!("**cume_dist**() over (…) · window function\n\n{sentence}")
    );
}

#[test]
fn a_macro_says_where_it_comes_from() {
    let first_line = |origin: MacroOrigin| {
        let card = plain(&Card::Macro(MacroFacts::Defined(defined_macro(
            "m",
            &["a"],
            origin,
        ))));
        card.lines().next().unwrap().to_string()
    };
    assert_eq!(first_line(MacroOrigin::Dbt), "**m**(a) · macro · dbt");
    assert_eq!(
        first_line(MacroOrigin::Adapter),
        "**m**(a) · macro · dbt (SingleStore)"
    );
    assert_eq!(
        first_line(MacroOrigin::Package {
            name: "dbt_utils".to_string()
        }),
        "**m**(a) · macro · package dbt_utils"
    );
    let builtin = plain(&Card::Macro(MacroFacts::Builtin(
        find_builtin("is_incremental").unwrap(),
    )));
    assert!(
        builtin.starts_with("**is_incremental**() · macro · dbt\n\n"),
        "{builtin}"
    );
    assert!(!builtin.contains("Renders to"), "{builtin}");
}

#[test]
fn every_builtin_has_a_card() {
    for name in [
        "ref",
        "source",
        "config",
        "var",
        "env_var",
        "this",
        "is_incremental",
        "target",
        "doc",
    ] {
        let builtin = find_builtin(name).unwrap_or_else(|| panic!("no builtin {name}"));
        assert!(!builtin.says.is_empty(), "{name}");
        assert!(
            builtin.says.iter().all(|line| line.ends_with('.')),
            "{name}"
        );
    }
    assert_eq!(BUILTINS.len(), 9);
    assert_eq!(find_builtin("chunk_where"), None);
}

const SETTING_KEYS: [&str; 26] = [
    "materialized",
    "shard_key",
    "sort_key",
    "primary_key",
    "unique_table_key",
    "full_refresh_strategy",
    "chunks",
    "chunk_output_by",
    "unique_key",
    "incremental_strategy",
    "charset",
    "chunk_verification",
    "collation",
    "contract",
    "fulltext_key",
    "grants",
    "incremental_predicates",
    "on_schema_change",
    "reference",
    "sql_header",
    "storage_type",
    "enabled",
    "tags",
    "alias",
    "schema",
    "database",
];

#[test]
fn every_setting_has_a_kind_and_a_sentence() {
    for key in SETTING_KEYS {
        let found = setting(key);
        assert_eq!(found.key, key);
        assert!(
            found.says.ends_with('.') && !found.says.contains('\n'),
            "{key}"
        );
        let card = plain(&Card::Setting(SettingFacts {
            setting: found,
            value: None,
            link: None,
        }));
        let first = card.lines().next().unwrap();
        assert!(
            first.ends_with("· SingleStore")
                || first.ends_with("· this dbt")
                || first.ends_with("· dbt"),
            "{first}"
        );
    }
    assert_eq!(SETTINGS.len(), SETTING_KEYS.len());
    assert_eq!(find_setting("cluster_by"), None);
    let columns: Vec<&str> = SETTINGS
        .iter()
        .filter(|setting| setting.takes == Takes::Columns)
        .map(|setting| setting.key)
        .collect();
    assert_eq!(
        columns,
        [
            "shard_key",
            "sort_key",
            "primary_key",
            "unique_table_key",
            "chunk_output_by",
            "unique_key",
            "fulltext_key"
        ]
    );
    assert_eq!(
        setting("full_refresh_strategy").takes,
        Takes::OneOf(&["in_place", "swap"])
    );
}

#[test]
fn every_word_has_a_first_line_and_a_body() {
    for sign in [
        ":>", "!:>", "::", "::$", "::%", "<=>", "||", "<*>", "<->", "rlike", "regexp",
        "div",
    ] {
        let found = word(sign);
        assert!(!found.what.is_empty() && !found.body.is_empty(), "{sign}");
        let card = plain(&Card::Word(WordFacts {
            written: sign.to_string(),
            word: found,
            docs: None,
        }));
        assert!(card.starts_with("**"), "{card}");
    }
    assert_eq!(word("RLIKE").docs_label, Some("RLIKE and REGEXP"));
    assert_eq!(word(":>").docs_label, Some("CAST or CONVERT"));
    assert_eq!(word("!:>").docs_label, Some("CAST or CONVERT"));
    assert_eq!(find_word("select"), None);
    assert_eq!(find_word("and"), None);
    let star = plain(&Card::Word(WordFacts {
        written: "<*>".to_string(),
        word: word("<*>"),
        docs: None,
    }));
    assert!(star.starts_with("**\\<\\*>** · dot product"), "{star}");
}

#[test]
fn the_stale_line_ends_the_card() {
    let card = "**a** · CTE\n";
    assert_eq!(
        add_stale_line(card, Stale::SqlIncomplete),
        "**a** · CTE\n\n_From before your last change: the SQL of this file is not complete._\n"
    );
}

#[test]
fn link_targets_are_stripped_and_text_kept() {
    assert_eq!(
        strip_link_targets("Read by 2 models · [a.sql](file:///p/a.sql#L3,5)\n"),
        "Read by 2 models · [a.sql]\n"
    );
    assert_eq!(
        strip_link_targets("[a](x) and [b](command:s2.show?%5B1%5D)"),
        "[a] and [b]"
    );
    assert_eq!(strip_link_targets("\\[x\\](y)"), "\\[x\\](y)");
    assert_eq!(
        strip_link_targets("```sql\nselect a[1](x)\n```\n[b](c)"),
        "```sql\nselect a[1](x)\n```\n[b]"
    );
    let card = render_card(&table(hub_customer()));
    assert!(
        card.contains("[models/raw_vault/hub_customer.sql](file:///"),
        "{card}"
    );
}

#[test]
fn markdown_in_a_name_is_escaped() {
    let card = render_card(&Card::Column(ColumnFacts {
        name: "a*b".to_string(),
        data_type: Some("int".to_string()),
        description: Some(
            "# Owned by [us](command:workbench.action.reloadWindow) <b>x</b> and *bold* `code`"
                .to_string(),
        ),
        comes_from: vec![Linked::new("m.a]b", "file:///p/m sql (1).sql")],
        ..ColumnFacts::default()
    }));
    assert!(card.starts_with("**a\\*b** · int\n"), "{card}");
    assert!(card.contains("\\# Owned by \\[us\\](command:"), "{card}");
    assert!(card.contains("\\<b>x\\</b>"), "{card}");
    assert!(card.contains("\\*bold\\* \\`code\\`"), "{card}");
    assert!(
        card.contains("- [m.a\\]b](file:///p/m%20sql%20%281%29.sql)"),
        "{card}"
    );
    let stripped = strip_link_targets(&card);
    assert!(stripped.contains("\\[us\\](command:"), "{stripped}");
    assert!(!stripped.contains("[us]("), "{stripped}");
    let name = render_card(&Card::Cte(CteFacts {
        name: "_x_".to_string(),
        columns: None,
        reads: Vec::new(),
        read_by: Vec::new(),
    }));
    assert!(name.starts_with("**\\_x\\_** · CTE"), "{name}");
}

#[test]
fn a_macro_whose_parameters_are_not_known_has_no_parentheses() {
    let card = plain(&Card::Macro(MacroFacts::Defined(DefinedMacro {
        parameters: None,
        rendered: Some(Rendered::Text("where 1 = 1".to_string())),
        ..defined_macro("chunk_where", &[], MacroOrigin::Adapter)
    })));
    assert_eq!(
        card,
        "**chunk_where** · macro · dbt (SingleStore)\n\nRenders to\n\n```sql\nwhere 1 = 1\n```"
    );
    let none = plain(&Card::Macro(MacroFacts::Defined(defined_macro(
        "is_incremental",
        &[],
        MacroOrigin::Dbt,
    ))));
    assert!(
        none.starts_with("**is_incremental**() · macro · dbt"),
        "{none}"
    );
}

#[test]
fn a_description_that_starts_like_a_list_item_keeps_its_digits() {
    for (written, shown) in [
        (
            "1. Orders placed by customers",
            "1\\. Orders placed by customers",
        ),
        ("2019. First year", "2019\\. First year"),
        ("3) steps", "3\\) steps"),
        ("# heading", "\\# heading"),
        ("- dash", "\\- dash"),
        ("1 order per line", "1 order per line"),
        ("1.5 is a ratio", "1\\.5 is a ratio"),
    ] {
        assert_eq!(markdown::cut_description(written).as_deref(), Some(shown));
    }
}

#[test]
fn the_name_of_a_column_cannot_make_a_link_in_the_sentence_of_a_problem() {
    let card = |sentence: &str| {
        render_card(&Card::UnknownName(UnknownNameFacts {
            sentence: sentence.to_string(),
        }))
    };
    assert_eq!(
        card(
            "`orders` has no column `a`[x](https://evil.example)`b`. Did you mean `amount`?"
        ),
        "`orders` has no column `a`\\[x\\](https://evil.example)`b`. Did you mean `amount`?\n"
    );
    assert_eq!(
        card("`orders` has no column `amont`. Did you mean `amount`?"),
        "`orders` has no column `amont`. Did you mean `amount`?\n"
    );
    assert_eq!(
        card("`t` has no column `x`\n\n# <b>big</b> *bold*"),
        "`t` has no column `x` # \\<b>big\\</b> \\*bold\\*\n"
    );
}

#[test]
fn the_engines_words_of_a_caveat_stay_in_one_paragraph_without_markup() {
    let card = render_card(&Card::Column(ColumnFacts {
        name: "total".to_string(),
        made: Some(Made::Computed),
        caveats: vec![Caveat::NotTraced {
            reason: "the engine said:\n\n# [x](https://evil.example) `code` <i>"
                .to_string(),
            fix: "fix the error shown in Problems for this model".to_string(),
        }],
        ..ColumnFacts::default()
    }));
    assert!(
        card.contains(
            "\nNot traced: the engine said: # \\[x\\](https://evil.example) \\`code\\` \\<i>. To fix: fix the error shown in Problems for this model.\n"
        ),
        "{card}"
    );
}

#[test]
fn a_macro_call_after_a_read_of_the_environment_says_why_it_shows_no_output() {
    let card = |variable: Option<&str>| {
        plain(&Card::Macro(MacroFacts::Defined(DefinedMacro {
            rendered: Some(Rendered::NotShown {
                variable: variable.map(str::to_string),
            }),
            ..defined_macro("get_token", &["name"], MacroOrigin::Dbt)
        })))
    };
    assert_eq!(
        card(None),
        "**get_token**(name) · macro · dbt\n\nWhat it renders to is not shown: the environment is read here or earlier in this file."
    );
    assert_eq!(
        card(Some("S2_TOKEN")),
        "**get_token**(name) · macro · dbt\n\nWhat it renders to is not shown: the environment variable `S2_TOKEN` is read here or earlier in this file."
    );
}

#[test]
fn a_setting_set_from_the_environment_shows_the_text_that_set_it_or_says_so() {
    let card = |value: Here| {
        plain(&Card::Setting(SettingFacts {
            setting: find_setting("tags").unwrap(),
            value: Some(value),
            link: None,
        }))
    };
    let written = card(Here::Written("[env_var('S2_TAG'), 'a']".to_string()));
    assert!(
        written.ends_with("\nHere, as written: \\[env_var('S2_TAG'), 'a'\\]"),
        "{written}"
    );
    let unknown = card(Here::Withheld);
    assert!(
        unknown.ends_with(
            "\nHere: not shown. This file reads the environment, and the value may come from it."
        ),
        "{unknown}"
    );
}

fn declared(kind: DeclaredKind, data_type: Option<&str>, value: Option<&str>) -> Card {
    Card::Declared(DeclaredFacts {
        name: "total".to_string(),
        kind,
        routine: "load_orders".to_string(),
        data_type: data_type.map(str::to_string),
        value: value.map(str::to_string),
        declared: link("line 5"),
    })
}

#[test]
fn a_variable_says_its_type_what_it_starts_as_and_where_it_is_declared() {
    let card = declared(DeclaredKind::Variable, Some("decimal(18,2)"), Some("0"));
    assert_eq!(
        plain(&card),
        "**total** · variable in load_orders · decimal(18,2)\n\nStarts as `0`\n\nDeclared on [line 5]"
    );
}

#[test]
fn a_parameter_with_a_default_and_a_loop_variable_say_so() {
    let parameter = declared(DeclaredKind::Parameter, Some("int"), Some("5"));
    assert_eq!(
        plain(&parameter),
        "**total** · parameter of load_orders · int\n\nWithout a value in the call it is `5`\n\nDeclared on [line 5]"
    );
    let looped = declared(DeclaredKind::LoopVariable, None, Some("COLLECT(q)"));
    assert_eq!(
        plain(&looped),
        "**total** · loop variable in load_orders\n\nTakes each value of `COLLECT(q)`\n\nDeclared on [line 5]"
    );
}

#[test]
fn a_value_written_in_the_file_is_one_line_cut_and_cannot_close_its_code() {
    let long = "select aaaaaaaaaa, bbbbbbbbbb, cccccccccc, dddddddddd, eeeeeeeeee, ffffffffff\nfrom t";
    let card = plain(&declared(DeclaredKind::Variable, Some("int"), Some(long)));
    assert!(
        card.contains(
            "Starts as `select aaaaaaaaaa, bbbbbbbbbb, cccccccccc, dddddddddd, eeeee …`"
        ),
        "{card}"
    );
    let tricky = plain(&declared(DeclaredKind::Variable, None, Some("`a`")));
    assert!(tricky.contains("Starts as `` `a` ``"), "{tricky}");
}

#[test]
fn a_routine_says_its_signature_its_kind_and_its_file() {
    let procedure = Card::Routine(RoutineFacts {
        name: "load_orders".to_string(),
        is_function: false,
        parameters: strings(&["batch_id bigint"]),
        returns: None,
        homes: vec![link("procedures/load_orders.sql")],
    });
    assert_eq!(
        plain(&procedure),
        "**load_orders**(batch_id bigint) · procedure · [procedures/load_orders.sql]"
    );
    let function = Card::Routine(RoutineFacts {
        name: "fee".to_string(),
        is_function: true,
        parameters: strings(&["amount decimal(18,2)"]),
        returns: Some("decimal(18,2)".to_string()),
        homes: links(&["a.sql", "b.sql"]),
    });
    assert_eq!(
        plain(&function),
        "**fee**(amount decimal(18,2)) · function · 2 files\n\nReturns decimal(18,2).\n\nCreated in\n- [a.sql]\n- [b.sql]"
    );
}

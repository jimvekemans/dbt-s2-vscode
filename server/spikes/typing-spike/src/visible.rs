//! What a traced marker statement makes visible at the marker: the inputs of the
//! innermost select around it (and of the selects it is a subquery of), and the CTEs.

use std::ops::ControlFlow;

use s2_catalog::{Completeness, RelationKey, SchemaLookup};
use s2_lineage::{Block, BlockId, BlockOutput, InputSource, QueryLineage, QueryShape};
use s2_sql::sqlparser::ast::{Query, SetExpr, Spanned, Visit, Visitor};
use s2_sql::{SqlText, TextSpan, find_model_query, locate_span};

use crate::marker::MarkedStatement;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KnownColumns {
    Closed(Vec<String>),
    /// The relation may have more columns than these.
    Open(Vec<String>),
    Unknown,
}

impl KnownColumns {
    pub fn listed(&self) -> &[String] {
        match self {
            KnownColumns::Closed(names) | KnownColumns::Open(names) => names,
            KnownColumns::Unknown => &[],
        }
    }

    pub fn is_closed(&self) -> bool {
        matches!(self, KnownColumns::Closed(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleInput {
    /// The alias, else the name as written.
    pub name: String,
    pub relation: Option<RelationKey>,
    pub columns: KnownColumns,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VisibleNames {
    /// Innermost select first, then the selects it is a subquery of.
    pub inputs: Vec<VisibleInput>,
    /// Inputs of the innermost select alone.
    pub innermost_inputs: usize,
    pub ctes: Vec<String>,
    /// A select contains the marker.
    pub inside_select: bool,
}

pub fn gather_visible_names(
    statement: &MarkedStatement,
    lineage: &QueryLineage,
    schemas: &dyn SchemaLookup,
) -> VisibleNames {
    let Some(query) = find_model_query(&statement.parsed) else {
        return VisibleNames::default();
    };
    let text = &statement.parsed.text;
    let marker = statement.marker;
    let extents = gather_select_extents(query, text);
    let shape = &lineage.shape;

    let innermost = shape
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| match block {
            Block::Select(select) => {
                let at = locate_span(text, select.at)?;
                let extent = extents.iter().find(|(start, _)| *start == at.start)?.1;
                extent.contains(marker).then_some((BlockId(index), extent))
            }
            _ => None,
        })
        .min_by_key(|(_, extent)| extent.len())
        .map(|(id, _)| id);
    let Some(innermost) = innermost else {
        return VisibleNames {
            ctes: gather_ctes_in_scope(query, text, marker),
            ..VisibleNames::default()
        };
    };

    let mut inputs = Vec::new();
    let mut innermost_inputs = 0;
    let mut current = Some(innermost);
    let mut hops = 0;
    while let Some(id) = current
        && hops < 64
    {
        if let Some(Block::Select(select)) = shape.block(id) {
            for input in &select.inputs {
                inputs.push(VisibleInput {
                    name: input.name.clone(),
                    relation: match &input.source {
                        InputSource::Relation(key) => Some(key.clone()),
                        _ => None,
                    },
                    columns: gather_input_columns(shape, &input.source, schemas, 0),
                });
            }
        }
        if id == innermost {
            innermost_inputs = inputs.len();
        }
        current = find_enclosing_select(shape, id);
        hops += 1;
    }
    VisibleNames {
        inputs,
        innermost_inputs,
        ctes: gather_ctes_in_scope(query, text, marker),
        inside_select: true,
    }
}

/// The select that has `id` as an IN, EXISTS or scalar subquery, through set operations.
fn find_enclosing_select(shape: &QueryShape, id: BlockId) -> Option<BlockId> {
    for (index, block) in shape.blocks.iter().enumerate() {
        match block {
            Block::Select(select)
                if select
                    .subqueries
                    .iter()
                    .any(|subquery| subquery.block == id) =>
            {
                return Some(BlockId(index));
            }
            Block::SetOperation(operation) if operation.branches.contains(&id) => {
                return find_enclosing_select(shape, BlockId(index));
            }
            _ => {}
        }
    }
    None
}

fn gather_input_columns(
    shape: &QueryShape,
    source: &InputSource,
    schemas: &dyn SchemaLookup,
    depth: usize,
) -> KnownColumns {
    match source {
        InputSource::Relation(key) => match schemas.find_relation(key) {
            Some((_, schema)) => {
                let names = schema.columns.iter().map(|c| c.name.clone()).collect();
                match schema.completeness {
                    Completeness::Closed => KnownColumns::Closed(names),
                    Completeness::Open => KnownColumns::Open(names),
                }
            }
            None => KnownColumns::Unknown,
        },
        InputSource::Block(id) => gather_block_columns(shape, *id, schemas, depth + 1),
        InputSource::Opaque => KnownColumns::Unknown,
    }
}

fn gather_block_columns(
    shape: &QueryShape,
    id: BlockId,
    schemas: &dyn SchemaLookup,
    depth: usize,
) -> KnownColumns {
    if depth > 32 {
        return KnownColumns::Unknown;
    }
    match shape.block(id) {
        Some(Block::Select(select)) => {
            let mut names = Vec::new();
            let mut closed = true;
            for output in &select.outputs {
                match output {
                    BlockOutput::Column { name, .. } => names.push(name.clone()),
                    BlockOutput::Star { input, .. } => {
                        let source =
                            select.inputs.get(*input).map(|input| &input.source);
                        let columns = match source {
                            Some(source) => {
                                gather_input_columns(shape, source, schemas, depth)
                            }
                            None => KnownColumns::Unknown,
                        };
                        closed &= columns.is_closed();
                        names.extend(columns.listed().iter().cloned());
                    }
                }
            }
            match closed {
                true => KnownColumns::Closed(names),
                false => KnownColumns::Open(names),
            }
        }
        Some(Block::SetOperation(operation)) => match operation.branches.first() {
            Some(first) => gather_block_columns(shape, *first, schemas, depth + 1),
            None => KnownColumns::Unknown,
        },
        Some(Block::Opaque { .. }) | None => KnownColumns::Unknown,
    }
}

/// Each select's `select` keyword start and its extent; a query's ORDER BY and LIMIT
/// belong to its select when the query is one select.
fn gather_select_extents(query: &Query, text: &SqlText) -> Vec<(usize, TextSpan)> {
    struct Extents<'t> {
        text: &'t SqlText,
        found: Vec<(usize, TextSpan)>,
    }
    impl Visitor for Extents<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
            let query_end = locate_span(self.text, query.span()).map(|span| span.end);
            gather_body_selects(&query.body, self.text, query_end, &mut self.found);
            ControlFlow::Continue(())
        }
    }
    let mut extents = Extents {
        text,
        found: Vec::new(),
    };
    let _ = query.visit(&mut extents);
    extents.found
}

fn gather_body_selects(
    body: &SetExpr,
    text: &SqlText,
    query_end: Option<usize>,
    found: &mut Vec<(usize, TextSpan)>,
) {
    match body {
        SetExpr::Select(select) => {
            let at = locate_span(text, select.select_token.0.span);
            let extent = locate_span(text, select.span());
            if let (Some(at), Some(mut extent)) = (at, extent) {
                if let Some(end) = query_end {
                    extent.end = extent.end.max(end);
                }
                found.push((at.start, extent));
            }
        }
        SetExpr::SetOperation { left, right, .. } => {
            gather_body_selects(left, text, None, found);
            gather_body_selects(right, text, None, found);
        }
        _ => {}
    }
}

/// CTEs of the queries around the marker whose definition ends before it.
fn gather_ctes_in_scope(
    query: &Query,
    text: &SqlText,
    marker: TextSpan,
) -> Vec<String> {
    struct Ctes<'t> {
        text: &'t SqlText,
        marker: TextSpan,
        found: Vec<String>,
    }
    impl Visitor for Ctes<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
            let around = locate_span(self.text, query.span())
                .is_some_and(|extent| extent.contains(self.marker));
            if let (true, Some(with)) = (around, &query.with) {
                for cte in &with.cte_tables {
                    let before = locate_span(self.text, cte.span())
                        .is_some_and(|extent| extent.end <= self.marker.start);
                    if before {
                        self.found.push(cte.alias.name.value.clone());
                    }
                }
            }
            ControlFlow::Continue(())
        }
    }
    let mut ctes = Ctes {
        text,
        marker,
        found: Vec::new(),
    };
    let _ = query.visit(&mut ctes);
    ctes.found
}

#[cfg(test)]
mod tests {
    use s2_catalog::{Catalog, Column, DatabaseName, RelationSchema};
    use s2_lineage::{LineageContext, trace_query};

    use super::*;
    use crate::marker::{MarkerOutcome, Remainder, parse_with_cursor_marker};

    fn prepare_catalog() -> Catalog {
        let mut catalog = Catalog::new();
        let columns =
            |names: &[&str]| names.iter().map(|name| Column::named(name)).collect();
        catalog.update_or_create_relation(
            RelationKey::new("db", "orders"),
            RelationSchema::declared(columns(&["order_id", "amount"])),
        );
        catalog.update_or_create_relation(
            RelationKey::new("db", "customers"),
            RelationSchema::declared(columns(&["customer_id", "name"])),
        );
        catalog
    }

    fn gather_at(before: &str, remainder: Remainder) -> VisibleNames {
        let catalog = prepare_catalog();
        let MarkerOutcome::Parsed { statement, .. } =
            parse_with_cursor_marker(before, remainder)
        else {
            panic!("did not parse");
        };
        let context = LineageContext {
            schemas: &catalog,
            default_database: DatabaseName("db".into()),
            model: None,
            injected_models: &[],
        };
        let query = find_model_query(&statement.parsed).unwrap();
        let lineage = trace_query(query, &statement.parsed.text, &context);
        gather_visible_names(&statement, &lineage, &catalog)
    }

    fn input_names(visible: &VisibleNames) -> Vec<&str> {
        visible
            .inputs
            .iter()
            .map(|input| input.name.as_str())
            .collect()
    }

    #[test]
    fn where_sees_the_joined_inputs_and_their_columns() {
        let visible = gather_at(
            "select 1 from orders as o join customers as c on c.customer_id = o.order_id where ",
            Remainder::Absent,
        );
        assert_eq!(input_names(&visible), vec!["o", "c"]);
        assert_eq!(visible.inputs[0].columns.listed(), ["order_id", "amount"]);
    }

    #[test]
    fn a_cte_input_offers_its_output_names() {
        let visible = gather_at(
            "with x as (select order_id as id, * from orders) select ",
            Remainder::Present(" from x"),
        );
        assert_eq!(visible.ctes, vec!["x"]);
        assert_eq!(
            visible.inputs[0].columns,
            KnownColumns::Closed(vec!["id".into(), "order_id".into(), "amount".into()])
        );
    }

    #[test]
    fn a_scalar_subquery_also_sees_the_outer_select() {
        let visible = gather_at(
            "select (select max(name) from customers where customer_id = ",
            Remainder::Present(") from orders"),
        );
        assert_eq!(visible.innermost_inputs, 1);
        assert_eq!(input_names(&visible), vec!["customers", "orders"]);
    }

    #[test]
    fn order_by_belongs_to_the_select() {
        let visible =
            gather_at("select amount from orders order by ", Remainder::Absent);
        assert_eq!(input_names(&visible), vec!["orders"]);
    }

    #[test]
    fn a_derived_table_does_not_see_the_outer_select() {
        let visible = gather_at(
            "select * from customers, (select ",
            Remainder::Present(" from orders) as d"),
        );
        assert_eq!(input_names(&visible), vec!["orders"]);
    }

    #[test]
    fn an_unknown_relation_has_unknown_columns() {
        let visible = gather_at("select ", Remainder::Present(" from nowhere"));
        assert_eq!(visible.inputs[0].columns, KnownColumns::Unknown);
    }
}

//! SQL types as SingleStore spells them, and the static type of an expression, with
//! rules proven against the engine's answers in `fixtures/result-types.json`.

mod cards;
mod infer;
mod rules;
mod types;

#[cfg(test)]
mod tests;

pub use cards::{TypeCard, describe_type};
pub use infer::{ColumnTypes, TypeAnswer, WhyNot, infer_expression_type};
pub use types::{
    Fraction, IntegerSize, Sign, SqlType, read_column_type, read_wire_type,
};

//! Signature help: the parameters of the call around the cursor, the one being
//! written marked.

use s2_sql::TextSpan;

use crate::jinja::{describe_home, write_macro_signature};
use crate::{Cursor, JinjaPlace, SignatureHelp, SqlCursor, World};

pub(crate) fn prepare_signature_help(
    cursor: &Cursor,
    world: &World,
) -> Option<SignatureHelp> {
    match cursor {
        Cursor::Sql(cursor) => prepare_sql_help(cursor, world),
        Cursor::Routine(cursor) => prepare_sql_help(cursor.query.as_ref()?, world),
        Cursor::Pipeline(_) => None,
        Cursor::Jinja(cursor) => {
            let JinjaPlace::Argument { name, argument } = &cursor.place else {
                return None;
            };
            let info = world.macros.iter().find(|info| info.name == *name)?;
            let label = write_macro_signature(info);
            let parameters = locate_parameters(&label, &info.parameters);
            Some(SignatureHelp {
                active: choose_active(*argument, &parameters),
                parameters,
                purpose: info.comment.clone(),
                home: Some(describe_home(&info.home).to_string()),
                label,
            })
        }
    }
}

fn prepare_sql_help(cursor: &SqlCursor, world: &World) -> Option<SignatureHelp> {
    let call = cursor.call.as_ref()?;
    let catalogue = world.functions;
    let name = catalogue.find_function(&call.name)?;
    let label = catalogue.describe_signature(name);
    let parameters = locate_parameters(&label, &catalogue.list_parameters(name));
    Some(SignatureHelp {
        active: choose_active(call.argument, &parameters),
        parameters,
        purpose: catalogue.describe_purpose(name),
        home: None,
        label,
    })
}

/// Past the last parameter, the last stays active: it takes any number more.
fn choose_active(argument: usize, parameters: &[TextSpan]) -> usize {
    argument.min(parameters.len().saturating_sub(1))
}

/// Each parameter in the label, searched after the previous one.
fn locate_parameters(label: &str, parameters: &[String]) -> Vec<TextSpan> {
    let mut from = label.find('(').map_or(0, |at| at + 1);
    let mut found = Vec::new();
    for parameter in parameters {
        let Some(at) = label[from..].find(parameter.as_str()) else {
            break;
        };
        let start = from + at;
        found.push(TextSpan::new(start, start + parameter.len()));
        from = start + parameter.len();
    }
    found
}

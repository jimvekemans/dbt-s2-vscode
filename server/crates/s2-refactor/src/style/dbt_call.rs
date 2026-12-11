//! A `{{ ref('model') }}` or `{{ source('source', 'table') }}` as the file writes it.

/// What a `ref` or a `source` reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Input {
    Ref(String),
    Source { source: String, table: String },
}

impl Input {
    /// The name an import of it has.
    pub fn name(&self) -> &str {
        match self {
            Input::Ref(model) => model,
            Input::Source { table, .. } => table,
        }
    }

    /// The name of the call.
    pub fn function(&self) -> &'static str {
        match self {
            Input::Ref(_) => "ref",
            Input::Source { .. } => "source",
        }
    }

    /// As the file writes it, for the sentences of the report.
    pub fn describe(&self) -> String {
        match self {
            Input::Ref(model) => format!("ref('{model}')"),
            Input::Source { source, table } => format!("source('{source}', '{table}')"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DbtCall {
    Plain(Input),
    /// `ref('package', 'model')`, `ref('model', v=2)`: more than the model's name.
    PackageOrVersion,
    /// A name that is not written out as a text.
    NotWritten,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DbtTag {
    pub call: DbtCall,
    /// `{{-` or `-}}`: the tag trims the white space around it.
    pub trims: bool,
}

/// The `{{ … }}` tag, when it is one call of `ref` or `source` and nothing else.
pub(crate) fn read_dbt_tag(tag: &str) -> Option<DbtTag> {
    let inner = tag.strip_prefix("{{")?.strip_suffix("}}")?;
    let trims = inner.starts_with(['-', '+']) || inner.ends_with(['-', '+']);
    let inner = inner.trim_matches(['-', '+']).trim();
    let (name, rest) = inner.split_once('(')?;
    let name = name.trim();
    if name != "ref" && name != "source" {
        return None;
    }
    let arguments = rest.trim_end().strip_suffix(')')?;
    let arguments = split_arguments(arguments)?;
    let call = match (name, read_texts(&arguments).as_deref()) {
        ("ref", Some([model])) => DbtCall::Plain(Input::Ref(model.clone())),
        ("source", Some([source, table])) => DbtCall::Plain(Input::Source {
            source: source.clone(),
            table: table.clone(),
        }),
        ("ref", Some([_, _])) => DbtCall::PackageOrVersion,
        ("ref", _) if has_version(&arguments) => DbtCall::PackageOrVersion,
        _ => DbtCall::NotWritten,
    };
    Some(DbtTag { call, trims })
}

/// The arguments as plain texts, when every one is a text in quotes.
fn read_texts(arguments: &[String]) -> Option<Vec<String>> {
    arguments
        .iter()
        .map(|argument| read_text(argument))
        .collect()
}

fn read_text(argument: &str) -> Option<String> {
    for quote in ['\'', '"'] {
        let inner = argument
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote));
        if let Some(inner) = inner
            && !inner.contains(quote)
            && !inner.contains('\\')
        {
            return Some(inner.to_string());
        }
    }
    None
}

/// `ref('model', v=2)` or `version=2`.
fn has_version(arguments: &[String]) -> bool {
    arguments.len() == 2
        && read_text(&arguments[0]).is_some()
        && ["v", "version"].iter().any(|key| {
            arguments[1]
                .split_once('=')
                .is_some_and(|(name, _)| name.trim() == *key)
        })
}

/// The arguments of a call, cut at the commas outside quotes and brackets.
fn split_arguments(text: &str) -> Option<Vec<String>> {
    let mut arguments = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for character in text.chars() {
        match (quote, character) {
            (Some(open), found) if found == open => {
                quote = None;
                current.push(found);
            }
            (Some(_), found) => current.push(found),
            (None, '\'' | '"') => {
                quote = Some(character);
                current.push(character);
            }
            (None, '(' | '[' | '{') => {
                depth += 1;
                current.push(character);
            }
            (None, ')' | ']' | '}') => {
                depth = depth.checked_sub(1)?;
                current.push(character);
            }
            (None, ',') if depth == 0 => {
                arguments.push(current.trim().to_string());
                current.clear();
            }
            (None, found) => current.push(found),
        }
    }
    if quote.is_some() || depth != 0 {
        return None;
    }
    if !current.trim().is_empty() {
        arguments.push(current.trim().to_string());
    }
    Some(arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(model: &str) -> DbtCall {
        DbtCall::Plain(Input::Ref(model.to_string()))
    }

    #[test]
    fn a_ref_and_a_source_are_read_as_the_file_writes_them() {
        let tag = read_dbt_tag("{{ ref('stg_orders') }}").unwrap();
        assert_eq!((tag.call, tag.trims), (plain("stg_orders"), false));
        let tag = read_dbt_tag("{{ ref(\"stg_orders\") }}").unwrap();
        assert_eq!(tag.call, plain("stg_orders"));
        let tag = read_dbt_tag("{{source('shop', 'orders')}}").unwrap();
        assert_eq!(
            tag.call,
            DbtCall::Plain(Input::Source {
                source: "shop".to_string(),
                table: "orders".to_string()
            })
        );
    }

    #[test]
    fn a_package_or_a_version_is_more_than_the_name_of_a_model() {
        for text in [
            "{{ ref('shop', 'orders') }}",
            "{{ ref('orders', v=2) }}",
            "{{ ref('orders', version=2) }}",
        ] {
            assert_eq!(
                read_dbt_tag(text).unwrap().call,
                DbtCall::PackageOrVersion,
                "{text}"
            );
        }
    }

    #[test]
    fn a_name_that_is_not_a_text_is_not_written_out() {
        for text in [
            "{{ ref(var('model')) }}",
            "{{ ref('a' ~ b) }}",
            "{{ source(a, b) }}",
        ] {
            assert_eq!(
                read_dbt_tag(text).unwrap().call,
                DbtCall::NotWritten,
                "{text}"
            );
        }
    }

    #[test]
    fn a_tag_that_is_no_ref_is_not_read_and_a_trim_sign_is_noted() {
        assert_eq!(read_dbt_tag("{{ config(materialized='table') }}"), None);
        assert_eq!(read_dbt_tag("{{ this }}"), None);
        assert_eq!(read_dbt_tag("{{ my_ref('a') }}"), None);
        assert!(read_dbt_tag("{{- ref('a') -}}").unwrap().trims);
    }
}

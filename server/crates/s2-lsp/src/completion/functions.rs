//! The functions of SingleStore as completion reads them: the catalogue of
//! `s2-functions`, with its words.

use s2_complete::FunctionCatalogue;
use s2_functions::{
    describe_kind, describe_signature, find_function, list_offered_functions,
    prepare_snippet,
};

pub struct Functions;

impl FunctionCatalogue for Functions {
    fn find_function(&self, name: &str) -> Option<&str> {
        find_function(name).map(|function| function.name.as_str())
    }

    fn list_functions(&self) -> Vec<&str> {
        list_offered_functions()
            .iter()
            .map(|function| function.name.as_str())
            .collect()
    }

    fn describe_signature(&self, name: &str) -> String {
        find_function(name)
            .map(describe_signature)
            .unwrap_or_default()
    }

    fn prepare_snippet(&self, name: &str) -> String {
        find_function(name).map(prepare_snippet).unwrap_or_default()
    }

    fn describe_kind(&self, name: &str) -> String {
        find_function(name)
            .map(|function| describe_kind(function).to_string())
            .unwrap_or_default()
    }

    /// The names inside the parentheses of the signature, `…` included.
    fn list_parameters(&self, name: &str) -> Vec<String> {
        let Some(function) = find_function(name) else {
            return Vec::new();
        };
        let label = describe_signature(function);
        let Some(open) = label.find('(') else {
            return Vec::new();
        };
        let mut depth = 0;
        let mut inside = String::new();
        for character in label[open + 1..].chars() {
            match character {
                '(' => depth += 1,
                ')' if depth == 0 => break,
                ')' => depth -= 1,
                _ => {}
            }
            inside.push(character);
        }
        inside
            .split(',')
            .map(|part| part.trim().trim_matches(['[', ']']).trim().to_string())
            .filter(|part| !part.is_empty())
            .collect()
    }

    fn describe_purpose(&self, name: &str) -> Option<String> {
        find_function(name)?.sentence.clone()
    }
}

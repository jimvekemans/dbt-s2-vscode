//! How the types and paths of a signature are written in an item path.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;
use syn::ItemImpl;

/// The tokens written without the spaces of `to_string`, except between two words:
/// `& 'a mut Foo < T >` becomes `&'a mut Foo<T>`.
pub fn compact(tokens: TokenStream) -> String {
    let mut text = String::new();
    let mut after_word = false;
    for tree in tokens {
        let (piece, is_word) = match tree {
            TokenTree::Group(group) => {
                (wrap(group.delimiter(), compact(group.stream())), false)
            }
            TokenTree::Ident(name) => (name.to_string(), true),
            TokenTree::Literal(literal) => (literal.to_string(), true),
            TokenTree::Punct(punct) => (punct.as_char().to_string(), false),
        };
        if after_word && is_word {
            text.push(' ');
        }
        text.push_str(&piece);
        after_word = is_word;
    }
    text
}

fn wrap(delimiter: Delimiter, inside: String) -> String {
    match delimiter {
        Delimiter::Parenthesis => format!("({inside})"),
        Delimiter::Brace => format!("{{{inside}}}"),
        Delimiter::Bracket => format!("[{inside}]"),
        Delimiter::None => inside,
    }
}

/// `impl Foo`, or `impl Display for Foo`.
pub fn impl_label(node: &ItemImpl) -> String {
    let self_type = compact(node.self_ty.to_token_stream());
    match &node.trait_ {
        Some((path, _)) => {
            format!("impl {} for {self_type}", compact(path.to_token_stream()))
        }
        None => format!("impl {self_type}"),
    }
}

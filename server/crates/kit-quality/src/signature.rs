//! What a function signature says: how many parameters, which are bool, whether it
//! returns a `Result` with a `String` error.

use syn::{FnArg, GenericArgument, PathArguments, ReturnType, Signature, Type};

/// The parameters other than `self`.
pub fn count_parameters(signature: &Signature) -> u32 {
    let typed = signature
        .inputs
        .iter()
        .filter(|input| matches!(input, FnArg::Typed(_)));
    typed.count() as u32
}

/// The parameters whose type is exactly `bool`.
pub fn count_bool_parameters(signature: &Signature) -> u32 {
    let types = signature.inputs.iter().filter_map(|input| match input {
        FnArg::Typed(typed) => Some(&*typed.ty),
        FnArg::Receiver(_) => None,
    });
    types.filter(|ty| is_plain(ty, "bool")).count() as u32
}

/// 1 when the function returns `Result<_, String>`, whatever the path of `Result`.
pub fn count_string_errors(signature: &Signature) -> u32 {
    let ReturnType::Type(_, returned) = &signature.output else {
        return 0;
    };
    u32::from(error_type_of(returned).is_some_and(|error| is_plain(error, "String")))
}

/// The second type argument of a `Result<_, _>` written with two.
fn error_type_of(ty: &Type) -> Option<&Type> {
    let Type::Path(path) = ty else {
        return None;
    };
    let last = path
        .path
        .segments
        .last()
        .filter(|segment| segment.ident == "Result")?;
    let PathArguments::AngleBracketed(arguments) = &last.arguments else {
        return None;
    };
    let mut types = arguments.args.iter().filter_map(|argument| match argument {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    });
    let (_, error) = (types.next()?, types.next()?);
    types.next().is_none().then_some(error)
}

/// A path type with no qualified self whose last segment is `name` and has no arguments.
fn is_plain(ty: &Type, name: &str) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    let last = path.path.segments.last();
    path.qself.is_none()
        && last.is_some_and(|segment| {
            segment.ident == name && segment.arguments.is_empty()
        })
}

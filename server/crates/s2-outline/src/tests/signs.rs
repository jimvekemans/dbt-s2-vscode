use super::*;

fn sign_at(template: &str, marker: &str, shift: usize) -> Option<String> {
    let offset = template.find(marker).unwrap() + shift;
    find_sign_at(template, offset).map(|at| template[at.start..at.end].to_string())
}

#[test]
fn a_sign_is_found_by_its_whole_length() {
    let sql = "select amount :> decimal(18,2), b !:> int, p::customer::$name, c::%n";
    assert_eq!(sign_at(sql, ":> decimal", 0).as_deref(), Some(":>"));
    assert_eq!(sign_at(sql, ":> decimal", 1).as_deref(), Some(":>"));
    assert_eq!(sign_at(sql, "!:> int", 1).as_deref(), Some("!:>"));
    assert_eq!(sign_at(sql, "::$name", 2).as_deref(), Some("::$"));
    assert_eq!(sign_at(sql, "::customer", 0).as_deref(), Some("::"));
    assert_eq!(sign_at(sql, "::%n", 1).as_deref(), Some("::%"));
}

#[test]
fn words_of_singlestore_are_found_in_any_case() {
    let sql = "select a from t where name RLIKE 'x' and b div 2 = 1 or c || d";
    assert_eq!(sign_at(sql, "RLIKE", 1).as_deref(), Some("RLIKE"));
    assert_eq!(sign_at(sql, "div", 1).as_deref(), Some("div"));
    assert_eq!(sign_at(sql, "||", 0).as_deref(), Some("||"));
}

#[test]
fn nothing_inside_a_string_a_comment_or_a_tag() {
    let sql =
        "select ':>' as a, '||' as b -- :> here\n, {{ x :> y }} as c, 1 /* <=> */";
    for marker in [":>'", "||", ":> here", ":> y", "<=>"] {
        assert_eq!(sign_at(sql, marker, 0), None, "{marker}");
    }
}

#[test]
fn a_plain_word_or_operator_is_no_sign() {
    let sql = "select a + b, c > d, e = f from t";
    for marker in ["+", ">", "=", "select"] {
        assert_eq!(sign_at(sql, marker, 0), None, "{marker}");
    }
}

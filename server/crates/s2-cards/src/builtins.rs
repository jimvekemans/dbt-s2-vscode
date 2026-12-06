//! The names dbt gives every model inside Jinja.

#[derive(Debug, PartialEq, Eq)]
pub struct Builtin {
    pub name: &'static str,
    /// `None` for a name that is not called.
    pub parameters: Option<&'static [&'static str]>,
    pub kind: BuiltinKind,
    pub says: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinKind {
    Macro,
    Variable,
}

pub const BUILTINS: &[Builtin] = &[
    Builtin {
        name: "ref",
        parameters: Some(&["model_name"]),
        kind: BuiltinKind::Macro,
        says: &[
            "The table or view of another model; dbt builds that model before this one.",
        ],
    },
    Builtin {
        name: "source",
        parameters: Some(&["source_name", "table_name"]),
        kind: BuiltinKind::Macro,
        says: &["A table of a source declared in YAML, by its name in the warehouse."],
    },
    Builtin {
        name: "config",
        parameters: Some(&["setting=value", "…"]),
        kind: BuiltinKind::Macro,
        says: &[
            "Sets settings of this model from its SQL; settings in YAML say the same.",
        ],
    },
    Builtin {
        name: "var",
        parameters: Some(&["name", "default"]),
        kind: BuiltinKind::Macro,
        says: &[
            "The value of a project variable, set under `vars:` in dbt_project.yml or with `--vars`.",
            "The default is used when it is not set.",
        ],
    },
    Builtin {
        name: "env_var",
        parameters: Some(&["name", "default"]),
        kind: BuiltinKind::Macro,
        says: &[
            "The value of an environment variable where dbt runs.",
            "The default is used when it is not set; without one, dbt stops with an error.",
        ],
    },
    Builtin {
        name: "this",
        parameters: None,
        kind: BuiltinKind::Variable,
        says: &["The table this model builds."],
    },
    Builtin {
        name: "is_incremental",
        parameters: Some(&[]),
        kind: BuiltinKind::Macro,
        says: &[
            "True when the model is incremental, its table exists and the run is no full refresh.",
        ],
    },
    Builtin {
        name: "target",
        parameters: None,
        kind: BuiltinKind::Variable,
        says: &[
            "The connection in use, from profiles.yml: `target.name` is its name, such as `dev`.",
        ],
    },
    Builtin {
        name: "doc",
        parameters: Some(&["name"]),
        kind: BuiltinKind::Macro,
        says: &["The text of a `{% docs %}` block, for a description in YAML."],
    },
];

pub fn find_builtin(name: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|builtin| builtin.name == name)
}

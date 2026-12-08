//! What the server knows about the thing under the mouse, one struct per card. A fact
//! that is not known is `None` or an empty list: the card then leaves its words out.

use crate::{Builtin, Setting, Word};

/// A name and where a click on it leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linked {
    pub text: String,
    pub target: Option<String>,
}

impl Linked {
    pub fn new(text: impl Into<String>, target: impl Into<String>) -> Linked {
        Linked {
            text: text.into(),
            target: Some(target.into()),
        }
    }

    pub fn plain(text: impl Into<String>) -> Linked {
        Linked {
            text: text.into(),
            target: None,
        }
    }
}

/// A column of a model, a CTE or a source, on its definition or a use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnFacts {
    pub name: String,
    pub made: Option<Made>,
    pub data_type: Option<String>,
    /// As written in the YAML.
    pub description: Option<String>,
    /// The select item without its alias.
    pub expression: Option<String>,
    pub read_from: Option<ReadFrom>,
    pub comes_from: Vec<Linked>,
    pub feeds: Option<Feeds>,
    pub caveats: Vec<Caveat>,
}

/// How a column came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    Constant,
    Copied,
    Renamed,
    Cast,
    Computed,
    Aggregated,
    Window,
    SourceColumn,
    SeedColumn,
}

/// `orders.amount`: the input `orders`, and the column it takes `amount` from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadFrom {
    pub input: Linked,
    pub column: Linked,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Feeds {
    pub columns: usize,
    pub models: usize,
    pub row_use_models: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caveat {
    ThroughUnknownColumns,
    /// The columns it may be.
    Ambiguous(Vec<Linked>),
    NotTraced {
        reason: String,
        fix: String,
    },
}

/// A name no input has: the diagnostic's own sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownNameFacts {
    pub sentence: String,
}

/// The `*` of a select.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarFacts {
    pub inputs: Vec<Linked>,
    pub columns: StarColumns,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StarColumns {
    Known(Vec<String>),
    /// An input is a source without declared columns.
    NotDeclared {
        declare_in: Linked,
    },
    NotKnown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CteFacts {
    pub name: String,
    /// `None` when not known.
    pub columns: Option<Vec<String>>,
    pub reads: Vec<Linked>,
    pub read_by: Vec<CteReader>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CteReader {
    Cte(Linked),
    FinalSelect,
}

/// A name given with `as`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasFacts {
    pub name: String,
    pub stands_for: AliasTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AliasTarget {
    Table(Box<TableFacts>),
    Cte {
        cte: Linked,
        columns: Option<Vec<String>>,
    },
    Subquery {
        columns: Option<Vec<String>>,
    },
}

/// A model, seed, snapshot or source table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableFacts {
    pub name: Linked,
    pub built: Built,
    pub database: Option<String>,
    pub description: Option<String>,
    pub columns: TableColumns,
    pub keys: TableKeys,
    pub warehouse: Option<WarehouseReading>,
    /// How many models read it.
    pub read_by: Option<usize>,
    /// The file that defines it: its SQL, or the YAML of a source.
    pub defined_in: Option<Linked>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Built {
    /// Built as a kind dbt S2 does not know by name: nothing is said of where it lives.
    Model,
    Table,
    View,
    Incremental,
    Reference,
    Seed,
    Snapshot,
    Source,
    Ephemeral,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableColumns {
    Known(Vec<TypedColumn>),
    /// A source whose YAML lists no columns.
    NotDeclared {
        declare_in: Linked,
    },
    NotKnown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedColumn {
    pub name: String,
    pub data_type: Option<String>,
}

/// The keys a model's settings give its table; empty lists are keys not set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableKeys {
    pub shard_key: Vec<String>,
    pub sort_key: Vec<String>,
    pub primary_key: Vec<String>,
    pub rebuild: Option<Rebuild>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rebuild {
    pub strategy: RefreshStrategy,
    pub chunks: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshStrategy {
    InPlace,
    Swap,
}

/// Read from the warehouse after a sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarehouseReading {
    /// The warehouse's estimate.
    pub rows: u64,
    /// When it was read, as the server words it: `today at 09:12`.
    pub read_when: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionFacts {
    pub name: String,
    pub kind: FunctionKind,
    pub parameters: Parameters,
    pub about: Option<FunctionAbout>,
    pub returns: Option<Returns>,
    pub docs: Option<Linked>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionKind {
    Scalar,
    Aggregate,
    Window,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parameters {
    Named(Vec<String>),
    /// Nobody named them yet; only the count was measured on the engine.
    Measured {
        count: usize,
        engine: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FunctionAbout {
    Description(String),
    /// The engine's refusal, in the server's words.
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Returns {
    /// The type at this call.
    Here(String),
    /// The type of every call.
    Always(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeFacts {
    /// As written: `decimal(18,2)`.
    pub written: String,
    pub shape: TypeShape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeShape {
    Decimal { digits: u32, after_point: u32 },
    Integer { size: IntegerSize, sign: Sign },
    Float,
    Double,
    DateTime { fraction_digits: u32 },
    Date,
    Char { length: u32 },
    Varchar { length: u32 },
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegerSize {
    TinyInt,
    SmallInt,
    MediumInt,
    Int,
    BigInt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Signed,
    Unsigned,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordFacts {
    /// As written in the text: `RLIKE`, `:>`.
    pub written: String,
    pub word: &'static Word,
    pub docs: Option<Linked>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroFacts {
    Defined(DefinedMacro),
    /// A name dbt gives every model.
    Builtin(&'static Builtin),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedMacro {
    pub name: String,
    /// `None` when only the name is known: a macro the fork ships inside itself.
    pub parameters: Option<Vec<String>>,
    pub origin: MacroOrigin,
    /// Its leading comment.
    pub description: Option<String>,
    /// What the call renders to here, from the compile.
    pub rendered: Option<Rendered>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rendered {
    Text(String),
    /// The environment was read here or earlier in the file: what Jinja wrote could
    /// hold what it read, so it is not quoted.
    NotShown {
        /// The one the call names.
        variable: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroOrigin {
    Project { file: Linked },
    Dbt,
    Adapter,
    Package { name: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableFacts {
    pub name: String,
    pub state: VariableState,
}

/// Values as written in YAML or in the call: `'2020-01-01'`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VariableState {
    Set {
        value: String,
        set_in: Linked,
    },
    /// Not set, and the call gives a default.
    Defaulted {
        default: String,
        project_file: Linked,
    },
    Missing,
}

/// An environment variable; its value is never a fact, it may be a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvVarFacts {
    pub name: String,
    pub state: EnvVarState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvVarState {
    Set,
    /// Not set, and the call gives a default (the call's text, no secret).
    Defaulted {
        default: String,
    },
    Missing,
}

/// The value of a setting here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Here {
    Value(String),
    /// The text that set it, which reads the environment: what it gave is not shown.
    Written(String),
    /// Something that reads the environment set it, and the text that did is not at hand.
    Withheld,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingFacts {
    pub setting: &'static Setting,
    pub value: Option<Here>,
    /// A command or page that shows more.
    pub link: Option<Linked>,
}

/// What a name inside a procedure or function is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclaredKind {
    Parameter,
    Variable,
    /// The `r` of `FOR r IN ... LOOP`.
    LoopVariable,
}

/// A parameter, a variable or a loop variable of a procedure or function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredFacts {
    pub name: String,
    pub kind: DeclaredKind,
    /// The procedure or function it belongs to.
    pub routine: String,
    /// As written in the file; a loop variable has none.
    pub data_type: Option<String>,
    /// What it starts as, as written; for a loop variable what it takes each value of.
    pub value: Option<String>,
    /// Where it is declared, a link to the line.
    pub declared: Linked,
}

/// A procedure or function that a file of the workspace creates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineFacts {
    pub name: String,
    pub is_function: bool,
    /// Each as written: `batch_id bigint`.
    pub parameters: Vec<String>,
    pub returns: Option<String>,
    /// The files that create it.
    pub homes: Vec<Linked>,
}

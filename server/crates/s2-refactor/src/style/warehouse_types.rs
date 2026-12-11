//! The type check on the warehouse: SingleStore's names and types of the columns the
//! model returns before and after the refactor, asked through the check dbt S2 already
//! sends (a guarded SELECT of the compiled model) and nothing else.

use s2_project::{CompiledRender, NodeId};

/// What *Refactor File* asks when dbt S2 is live; the server's connection answers.
pub trait ResultTypes {
    /// The columns of the model rendered as `renders`, in order, or why they were not
    /// asked.
    fn ask_result_types(
        &self,
        model: &NodeId,
        renders: &[CompiledRender],
    ) -> Result<Vec<ResultColumn>, TypesNotChecked>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultColumn {
    pub name: String,
    pub type_name: String,
}

/// Why the types were not asked, as the report says it after `Types were not checked:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypesNotChecked(pub String);

/// What the report says of the types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TypesChecked {
    Offline,
    Same,
    NotChecked(String),
}

/// The first column whose type is not the one it had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangedType {
    pub column: String,
    pub before: String,
    pub after: String,
}

impl ChangedType {
    pub fn describe(&self) -> String {
        format!(
            "SingleStore gives the column `{}` the type `{}` where it gave `{}`",
            self.column, self.after, self.before
        )
    }
}

/// Columns by position: the column proof already holds the names and their order.
pub(crate) fn find_changed_type(
    before: &[ResultColumn],
    after: &[ResultColumn],
) -> Option<ChangedType> {
    if before.len() != after.len() {
        return Some(ChangedType {
            column: "(the number of columns)".to_string(),
            before: before.len().to_string(),
            after: after.len().to_string(),
        });
    }
    before
        .iter()
        .zip(after)
        .find(|(old, new)| old.type_name != new.type_name)
        .map(|(old, new)| ChangedType {
            column: old.name.clone(),
            before: old.type_name.clone(),
            after: new.type_name.clone(),
        })
}

/// Asks once for the model as it is, and again for each text after.
pub(crate) struct Asker<'a> {
    pub warehouse: Option<&'a dyn ResultTypes>,
    pub model: &'a NodeId,
    pub before_renders: &'a [CompiledRender],
    before: Option<Vec<ResultColumn>>,
    /// Once the check could not run, it is not asked again in this refactor.
    failed: Option<String>,
}

/// Why nothing was asked when dbt S2 is live without a connection to ask.
const NO_CONNECTION: &str = "dbt S2 has no open connection to ask";

impl<'a> Asker<'a> {
    pub fn new(
        warehouse: Option<&'a dyn ResultTypes>,
        model: &'a NodeId,
        before_renders: &'a [CompiledRender],
    ) -> Asker<'a> {
        Asker {
            warehouse,
            model,
            before_renders,
            before: None,
            failed: None,
        }
    }

    /// The first column whose type the text after changes, or why it was not asked.
    pub fn compare(
        &mut self,
        after: &[CompiledRender],
    ) -> Result<Option<ChangedType>, String> {
        if let Some(why) = &self.failed {
            return Err(why.clone());
        }
        let answers = self.ask_before().and_then(|before| {
            let after = self.ask(after)?;
            Ok(find_changed_type(&before, &after))
        });
        if let Err(why) = &answers {
            self.failed = Some(why.clone());
        }
        answers
    }

    fn ask_before(&mut self) -> Result<Vec<ResultColumn>, String> {
        if let Some(before) = &self.before {
            return Ok(before.clone());
        }
        let before = self.ask(self.before_renders)?;
        self.before = Some(before.clone());
        Ok(before)
    }

    fn ask(&self, renders: &[CompiledRender]) -> Result<Vec<ResultColumn>, String> {
        let warehouse = self.warehouse.ok_or_else(|| NO_CONNECTION.to_string())?;
        warehouse
            .ask_result_types(self.model, renders)
            .map_err(|TypesNotChecked(why)| why)
    }
}

//! Walks the items of a parsed file and records the facts of every function and type.

use std::collections::HashMap;

use syn::visit::{self, Visit};
use syn::{
    AttrStyle, Attribute, Block, Ident, ImplItemFn, ItemEnum, ItemFn, ItemImpl,
    ItemMod, ItemStruct, ItemTrait, ItemType, ItemUnion, Signature, TraitItemFn,
};

use crate::attrs::{is_cfg_test, is_test_function};
use crate::complexity::{BodyMetrics, measure_body};
use crate::facts::{
    FileFacts, FunctionFacts, ManagerFacts, ModuleDeclaration, SignatureOrigin,
};
use crate::lines::CodeLines;
use crate::model::{ItemPath, Scope};
use crate::names::impl_label;
use crate::signature::{count_bool_parameters, count_parameters, count_string_errors};

pub fn walk_file(file: &syn::File, lines: &CodeLines, line_count: u32) -> FileFacts {
    let mut walker = Walker {
        lines,
        path: Vec::new(),
        modules: Vec::new(),
        test_depth: 0,
        origin: SignatureOrigin::Own,
        facts: FileFacts::default(),
    };
    walker.visit_file(file);
    let mut facts = walker.facts;
    facts.lines = line_count;
    facts.has_header = file.attrs.iter().any(is_inner_doc);
    number_duplicates(&mut facts);
    facts
}

fn scope_of_attributes(attributes: &[Attribute]) -> Scope {
    if attributes
        .iter()
        .any(|a| is_cfg_test(a) || is_test_function(a))
    {
        Scope::Test
    } else {
        Scope::Production
    }
}

fn is_inner_doc(attribute: &Attribute) -> bool {
    matches!(attribute.style, AttrStyle::Inner(_)) && attribute.path().is_ident("doc")
}

/// What the walk is inside of.
struct Walker<'a> {
    lines: &'a CodeLines,
    /// The segments of the item path: `mod a`, `impl Foo`, `fn bar`.
    path: Vec<String>,
    /// The inline modules around the walk, for a `mod x;` it meets.
    modules: Vec<String>,
    /// More than 0 inside a `#[cfg(test)]` item or a `#[test]` function.
    test_depth: u32,
    origin: SignatureOrigin,
    facts: FileFacts,
}

impl Walker<'_> {
    /// Call before walking into an item; hand the answer to `leave_test_gate`. `Test`
    /// when the attributes of the item make it test code.
    fn enter_test_gate(&mut self, attributes: &[Attribute]) -> Scope {
        let gate = scope_of_attributes(attributes);
        self.test_depth += u32::from(gate == Scope::Test);
        gate
    }

    fn leave_test_gate(&mut self, gate: Scope) {
        self.test_depth -= u32::from(gate == Scope::Test);
    }

    /// The scope of an item that has these attributes, inside what the walk is in.
    fn scope_with(&self, attributes: &[Attribute]) -> Scope {
        let own = if attributes.iter().any(is_cfg_test) {
            Scope::Test
        } else {
            Scope::Production
        };
        own.within(self.scope())
    }

    fn scope(&self) -> Scope {
        if self.test_depth > 0 {
            Scope::Test
        } else {
            Scope::Production
        }
    }

    fn item_path(&self, last: String) -> ItemPath {
        let mut segments = self.path.clone();
        segments.push(last);
        ItemPath::new(segments.join("::"))
    }

    fn record_function(
        &mut self,
        attributes: &[Attribute],
        signature: &Signature,
        body: Option<&Block>,
    ) {
        let metrics = body.map(measure_body).unwrap_or(NO_BODY);
        let function = FunctionFacts {
            item: self.item_path(format!("fn {}", signature.ident)),
            line: signature.ident.span().start().line as u32,
            body_lines: body.map_or(0, |block| self.lines_between_braces(block)),
            complexity: metrics.complexity,
            nesting: metrics.nesting,
            parameters: count_parameters(signature),
            bool_parameters: count_bool_parameters(signature),
            string_errors: count_string_errors(signature),
            unwraps: metrics.unwraps,
            signature: self.origin,
            scope: self.scope_with(attributes),
        };
        self.facts.functions.push(function);
    }

    fn lines_between_braces(&self, block: &Block) -> u32 {
        let open = block.brace_token.span.open().start().line;
        let close = block.brace_token.span.close().start().line;
        self.lines.between(open, close)
    }

    fn record_type(&mut self, kind: &str, name: &Ident, attributes: &[Attribute]) {
        if !name.to_string().ends_with("Manager") {
            return;
        }
        self.facts.managers.push(ManagerFacts {
            item: self.item_path(format!("{kind} {name}")),
            line: name.span().start().line as u32,
            scope: self.scope_with(attributes),
        });
    }

    /// Walks the body of a function for the functions and types nested in it.
    fn walk_inside(&mut self, label: String, walk: impl FnOnce(&mut Self)) {
        self.path.push(label);
        walk(self);
        self.path.pop();
    }
}

const NO_BODY: BodyMetrics = BodyMetrics {
    complexity: 0,
    nesting: 0,
    unwraps: 0,
};

impl<'ast> Visit<'ast> for Walker<'_> {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        let gate = self.enter_test_gate(&node.attrs);
        if node.content.is_none() {
            let mut path = self.modules.clone();
            path.push(node.ident.to_string());
            let scope = self.scope();
            self.facts
                .declared_modules
                .push(ModuleDeclaration { path, scope });
        } else {
            self.modules.push(node.ident.to_string());
            self.walk_inside(format!("mod {}", node.ident), |me| {
                visit::visit_item_mod(me, node)
            });
            self.modules.pop();
        }
        self.leave_test_gate(gate);
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        let gate = self.enter_test_gate(&node.attrs);
        let outer = std::mem::replace(&mut self.origin, SignatureOrigin::Own);
        self.record_function(&node.attrs, &node.sig, Some(&node.block));
        self.walk_inside(format!("fn {}", node.sig.ident), |me| {
            visit::visit_item_fn(me, node)
        });
        self.origin = outer;
        self.leave_test_gate(gate);
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        let gate = self.enter_test_gate(&node.attrs);
        let origin = match node.trait_ {
            Some(_) => SignatureOrigin::FixedByTrait,
            None => SignatureOrigin::Own,
        };
        let outer = std::mem::replace(&mut self.origin, origin);
        self.walk_inside(impl_label(node), |me| visit::visit_item_impl(me, node));
        self.origin = outer;
        self.leave_test_gate(gate);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        let gate = self.enter_test_gate(&node.attrs);
        self.record_function(&node.attrs, &node.sig, Some(&node.block));
        let outer = std::mem::replace(&mut self.origin, SignatureOrigin::Own);
        self.walk_inside(format!("fn {}", node.sig.ident), |me| {
            visit::visit_impl_item_fn(me, node)
        });
        self.origin = outer;
        self.leave_test_gate(gate);
    }

    fn visit_item_trait(&mut self, node: &'ast ItemTrait) {
        let gate = self.enter_test_gate(&node.attrs);
        self.record_type("trait", &node.ident, &node.attrs);
        let outer = std::mem::replace(&mut self.origin, SignatureOrigin::Own);
        self.walk_inside(format!("trait {}", node.ident), |me| {
            visit::visit_item_trait(me, node)
        });
        self.origin = outer;
        self.leave_test_gate(gate);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
        let gate = self.enter_test_gate(&node.attrs);
        self.record_function(&node.attrs, &node.sig, node.default.as_ref());
        self.walk_inside(format!("fn {}", node.sig.ident), |me| {
            visit::visit_trait_item_fn(me, node)
        });
        self.leave_test_gate(gate);
    }

    fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
        self.record_type("struct", &node.ident, &node.attrs);
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast ItemEnum) {
        self.record_type("enum", &node.ident, &node.attrs);
        visit::visit_item_enum(self, node);
    }

    fn visit_item_union(&mut self, node: &'ast ItemUnion) {
        self.record_type("union", &node.ident, &node.attrs);
        visit::visit_item_union(self, node);
    }

    fn visit_item_type(&mut self, node: &'ast ItemType) {
        self.record_type("type", &node.ident, &node.attrs);
        visit::visit_item_type(self, node);
    }
}

/// A second function of one path in a file is `... #2`, the third `... #3`: in the order
/// of the source, so that an edit elsewhere does not move them.
fn number_duplicates(facts: &mut FileFacts) {
    let mut seen: HashMap<String, u32> = HashMap::new();
    let paths = facts
        .functions
        .iter_mut()
        .map(|function| &mut function.item)
        .chain(facts.managers.iter_mut().map(|manager| &mut manager.item));
    for item in paths {
        let count = seen.entry(item.to_string()).or_insert(0);
        *count += 1;
        if *count > 1 {
            *item = ItemPath::new(format!("{item} #{count}"));
        }
    }
}

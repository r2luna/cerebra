//! `McCabe` complexity over the `syn` AST (docs/crap.md, "Complexity").
//!
//! A unit is a free function, an impl or trait method with a body, or a function in a module
//! (inline modules included). It starts at 1 and adds one for each:
//!
//! - `if` and `if let` (so each `else if`), and `let .. else`;
//! - `match` arm after the first;
//! - `while`, `while let`, `for` and `loop`;
//! - `&&` and `||`;
//! - `?`.
//!
//! Closures, async blocks and nested blocks fold into their function; a function item nested
//! in another is a unit of its own. Test code (`#[test]` functions and `#[cfg(test)]` modules)
//! isn't scored. Macro bodies are opaque to `syn` and count nothing.

use syn::visit::{self, Visit};
use syn::{Attribute, BinOp, Block, ExprBinary, ExprForLoop, ExprIf, ExprLoop, ExprMatch, ExprTry, ExprWhile, Local};

/// One scored function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// Its path within the file, such as `Scan::find` or `tests::helper`.
    pub name: String,
    /// Its first and last line, 1-based.
    pub start: usize,
    pub end: usize,
    pub complexity: u32,
}

/// The units of a Rust file.
///
/// # Errors
///
/// The file doesn't parse.
pub fn units(source: &str) -> Result<Vec<Unit>, String> {
    let file = syn::parse_file(source).map_err(|error| error.to_string())?;
    let mut collector = Collector::default();
    collector.visit_file(&file);
    Ok(collector.units)
}

/// The complexity of one function body.
#[must_use]
pub fn of_block(block: &Block) -> u32 {
    let mut counter = Counter { complexity: 1 };
    counter.visit_block(block);
    counter.complexity
}

/// Whether `attributes` mark test code.
fn is_test(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        let path = attribute.path();
        path.is_ident("test")
            || path.segments.last().is_some_and(|segment| segment.ident == "test")
            || (path.is_ident("cfg")
                && attribute
                    .parse_args::<syn::Meta>()
                    .is_ok_and(|meta| meta.path().is_ident("test")))
    })
}

/// Finds the units, keeping the path of modules and impls they are in.
#[derive(Default)]
struct Collector {
    scope: Vec<String>,
    units: Vec<Unit>,
}

impl Collector {
    fn unit(&mut self, name: &str, span: proc_macro2::Span, block: &Block) {
        let name = self
            .scope
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(name))
            .collect::<Vec<_>>()
            .join("::");
        self.units.push(Unit {
            name,
            start: span.start().line,
            end: span.end().line,
            complexity: of_block(block),
        });
        // Function items nested in the body are units of their own.
        let mut nested = Collector {
            scope: vec![self.units.last().map(|unit| unit.name.clone()).unwrap_or_default()],
            units: Vec::new(),
        };
        nested.visit_block(block);
        self.units.extend(nested.units);
    }

    fn scoped(&mut self, scope: String, visit: impl FnOnce(&mut Self)) {
        self.scope.push(scope);
        visit(self);
        self.scope.pop();
    }
}

impl<'ast> Visit<'ast> for Collector {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !is_test(&item.attrs) {
            self.unit(
                &item.sig.ident.to_string(),
                syn::spanned::Spanned::span(item),
                &item.block,
            );
        }
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !is_test(&item.attrs) {
            self.scoped(item.ident.to_string(), |this| visit::visit_item_mod(this, item));
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if is_test(&item.attrs) {
            return;
        }
        let ty = &item.self_ty;
        let name = quote_type(ty);
        self.scoped(name, |this| visit::visit_item_impl(this, item));
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if !is_test(&item.attrs) {
            self.unit(
                &item.sig.ident.to_string(),
                syn::spanned::Spanned::span(item),
                &item.block,
            );
        }
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        self.scoped(item.ident.to_string(), |this| visit::visit_item_trait(this, item));
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if let Some(block) = &item.default {
            self.unit(&item.sig.ident.to_string(), syn::spanned::Spanned::span(item), block);
        }
    }

    // A function body is scored as a whole by `unit`: its nested items are found there.
    fn visit_block(&mut self, block: &'ast Block) {
        for statement in &block.stmts {
            match statement {
                syn::Stmt::Item(item) => self.visit_item(item),
                _ => visit::visit_stmt(self, statement),
            }
        }
    }

    fn visit_expr_closure(&mut self, _closure: &'ast syn::ExprClosure) {}
}

/// A type as a short name for a unit's path: `Scan`, `Walker`, `Option<T>`.
fn quote_type(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(path) => path
            .path
            .segments
            .last()
            .map_or_else(String::new, |segment| segment.ident.to_string()),
        _ => "impl".to_owned(),
    }
}

/// Counts the decisions of one body.
struct Counter {
    complexity: u32,
}

impl<'ast> Visit<'ast> for Counter {
    fn visit_expr_if(&mut self, expr: &'ast ExprIf) {
        self.complexity += 1;
        visit::visit_expr_if(self, expr);
    }

    fn visit_expr_match(&mut self, expr: &'ast ExprMatch) {
        let arms = u32::try_from(expr.arms.len()).unwrap_or(u32::MAX);
        self.complexity += arms.saturating_sub(1);
        visit::visit_expr_match(self, expr);
    }

    fn visit_expr_while(&mut self, expr: &'ast ExprWhile) {
        self.complexity += 1;
        visit::visit_expr_while(self, expr);
    }

    fn visit_expr_for_loop(&mut self, expr: &'ast ExprForLoop) {
        self.complexity += 1;
        visit::visit_expr_for_loop(self, expr);
    }

    fn visit_expr_loop(&mut self, expr: &'ast ExprLoop) {
        self.complexity += 1;
        visit::visit_expr_loop(self, expr);
    }

    fn visit_expr_binary(&mut self, expr: &'ast ExprBinary) {
        if matches!(expr.op, BinOp::And(_) | BinOp::Or(_)) {
            self.complexity += 1;
        }
        visit::visit_expr_binary(self, expr);
    }

    fn visit_expr_try(&mut self, expr: &'ast ExprTry) {
        self.complexity += 1;
        visit::visit_expr_try(self, expr);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if local.init.as_ref().is_some_and(|init| init.diverge.is_some()) {
            self.complexity += 1;
        }
        visit::visit_local(self, local);
    }

    // A nested function item is a unit of its own, not part of this one.
    fn visit_item(&mut self, _item: &'ast syn::Item) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The complexity of the single function in `source`.
    fn complexity(source: &str) -> u32 {
        let units = units(source).expect("parses");
        assert_eq!(units.len(), 1, "{units:?}");
        units[0].complexity
    }

    #[test]
    fn a_straight_function_is_one() {
        assert_eq!(complexity("fn f() { let x = 1; g(x); }"), 1);
    }

    #[test]
    fn each_if_counts() {
        assert_eq!(complexity("fn f(a: bool) { if a { g(); } }"), 2);
        assert_eq!(complexity("fn f(a: bool) { if a { g(); } else { h(); } }"), 2);
        assert_eq!(
            complexity("fn f(a: u8) { if a == 1 { } else if a == 2 { } else { } }"),
            3
        );
        assert_eq!(complexity("fn f(a: Option<u8>) { if let Some(b) = a { g(b); } }"), 2);
    }

    #[test]
    fn match_arms_after_the_first_count() {
        assert_eq!(complexity("fn f(a: u8) { match a { _ => {} } }"), 1);
        assert_eq!(complexity("fn f(a: u8) { match a { 1 => {} 2 => {} _ => {} } }"), 3);
    }

    #[test]
    fn loops_count() {
        assert_eq!(complexity("fn f() { while g() {} }"), 2);
        assert_eq!(complexity("fn f(a: Vec<u8>) { for b in a { g(b); } }"), 2);
        assert_eq!(complexity("fn f() { loop { break; } }"), 2);
        assert_eq!(
            complexity("fn f(mut a: Option<u8>) { while let Some(b) = a { a = h(b); } }"),
            2
        );
    }

    #[test]
    fn short_circuits_count() {
        assert_eq!(complexity("fn f(a: bool, b: bool) -> bool { a && b }"), 2);
        assert_eq!(complexity("fn f(a: bool, b: bool, c: bool) -> bool { a || b && c }"), 3);
        assert_eq!(complexity("fn f(a: u8, b: u8) -> u8 { a + b * 2 }"), 1);
    }

    #[test]
    fn question_marks_count() {
        assert_eq!(complexity("fn f() -> Result<(), E> { g()?; h()?.i()?; Ok(()) }"), 4);
    }

    #[test]
    fn let_else_counts() {
        assert_eq!(
            complexity("fn f(a: Option<u8>) { let Some(b) = a else { return; }; g(b); }"),
            2
        );
    }

    #[test]
    fn closures_and_blocks_fold_into_their_function() {
        assert_eq!(
            complexity("fn f(a: Vec<u8>) { a.iter().filter(|b| **b > 1 && **b < 9).count(); }"),
            2
        );
        assert_eq!(complexity("fn f(a: bool) { { if a { g(); } } }"), 2);
        assert_eq!(
            complexity("async fn f(a: bool) { async { if a { g().await; } }.await; }"),
            2
        );
    }

    #[test]
    fn macro_bodies_are_opaque() {
        assert_eq!(complexity("fn f(a: u8) { assert!(a > 1 && a < 9); }"), 1);
    }

    #[test]
    fn units_are_functions_methods_and_module_functions() {
        let source = "
            fn free() {}
            struct S;
            impl S {
                fn method(&self) -> bool { true && false }
                const C: u8 = 1;
            }
            trait T {
                fn required(&self);
                fn provided(&self) { if true {} }
            }
            mod inner {
                fn helper() {
                    fn nested(a: bool) { if a {} }
                }
            }
            #[cfg(test)]
            mod tests { fn ignored() { if true {} } }
            #[test]
            fn also_ignored() {}
        ";
        let units = units(source).unwrap();
        let named: Vec<(&str, u32)> = units.iter().map(|unit| (unit.name.as_str(), unit.complexity)).collect();
        assert_eq!(
            named,
            [
                ("free", 1),
                ("S::method", 2),
                ("T::provided", 2),
                ("inner::helper", 1),
                ("inner::helper::nested", 2),
            ]
        );
        assert_eq!((units[0].start, units[0].end), (2, 2));
        assert_eq!((units[1].start, units[1].end), (5, 5));
    }

    #[test]
    fn a_file_that_doesn_t_parse_is_an_error() {
        assert!(units("fn (").is_err());
    }
}

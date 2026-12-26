//! Moves geometry into the last instruction that uses it instead of copying it.
//!
//! Every geometry register is an `Arc<GeoData>`. An instruction that edits geometry is emitted as
//! `(*reg_N).clone().edit(..)`, which copies every buffer of the mesh. This pass finds the
//! statement with the last use of each register and there replaces
//!
//! - `(*reg_N).clone()` with `Arc::unwrap_or_clone(reg_N)`, which copies only when something else,
//!   such as the component of a region, still holds the geometry, and
//! - `Arc::clone(&reg_N)` with `reg_N`, so that the next register is the only holder.
//!
//! A use counts whether it names the register or a variable that borrows from it, such as a field
//! closure or a field context. When the pass cannot tell how long a borrow lives, it keeps the
//! copy. A wrong move would not compile, so it cannot change results.

use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use syn::visit_mut::{self, VisitMut};

/// Moves the geometry of every function in `file` at its last use.
pub(super) fn move_last_uses(file: &mut syn::File) {
    struct Blocks;
    impl VisitMut for Blocks {
        fn visit_block_mut(&mut self, block: &mut syn::Block) {
            visit_mut::visit_block_mut(self, block);
            move_in_block(block);
        }
    }
    Blocks.visit_file_mut(file);
}

/// The variables of a block that a name keeps in use: itself, or what it borrows from.
type Reach = Rc<BTreeSet<String>>;

/// How long the value of a `let` may borrow from what its initializer names.
#[derive(Clone, Copy, PartialEq)]
enum Borrow {
    /// It holds its own data.
    No,
    /// Until its last mention, as it has no destructor.
    UntilLastUse,
    /// Possibly until the end of the block.
    UntilDropped,
}

struct LastUse {
    statement: usize,
    /// Names in that statement that keep the variable in use.
    mentions: usize,
}

/// Moves the `Arc` variables that `block` itself declares.
fn move_in_block(block: &mut syn::Block) {
    let mut reach: HashMap<String, Reach> = HashMap::new();
    let mut shared: HashSet<String> = HashSet::new();
    let mut kept: HashSet<String> = HashSet::new();
    let mut last: HashMap<String, LastUse> = HashMap::new();
    for (statement, stmt) in block.stmts.iter().enumerate() {
        let mut mentions: HashMap<String, usize> = HashMap::new();
        for name in idents(stmt.to_token_stream()) {
            for variable in reach.get(&name).iter().flat_map(|r| r.iter()) {
                *mentions.entry(variable.clone()).or_default() += 1;
            }
        }
        let syn::Stmt::Local(local) = stmt else {
            record(&mut last, statement, mentions);
            continue;
        };
        let borrow = borrow_of(local);
        let used: BTreeSet<String> = mentions.keys().cloned().collect();
        if borrow == Borrow::UntilDropped {
            kept.extend(used.iter().cloned());
        }
        record(&mut last, statement, mentions);
        let used = Rc::new(used);
        let is_shared = is_shared(local, &shared);
        for name in idents(local.pat.to_token_stream()) {
            if shared.contains(&name) {
                // Uses of the old and the new variable cannot be told apart.
                kept.insert(name.clone());
            }
            if is_shared {
                shared.insert(name.clone());
                reach.insert(name.clone(), Rc::new(BTreeSet::from([name])));
            } else if borrow == Borrow::No {
                reach.remove(&name);
            } else {
                reach.insert(name, Rc::clone(&used));
            }
        }
    }
    for (name, last) in last {
        if last.mentions == 1 && shared.contains(&name) && !kept.contains(&name) {
            MoveOut { name }.visit_stmt_mut(&mut block.stmts[last.statement]);
        }
    }
}

fn record(last: &mut HashMap<String, LastUse>, statement: usize, mentions: HashMap<String, usize>) {
    for (name, mentions) in mentions {
        last.insert(
            name,
            LastUse {
                statement,
                mentions,
            },
        );
    }
}

/// Every identifier in `tokens`, including those in macro arguments.
fn idents(tokens: TokenStream) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![tokens];
    while let Some(tokens) = pending.pop() {
        for token in tokens {
            match token {
                TokenTree::Ident(ident) => found.push(ident.to_string()),
                TokenTree::Group(group) => pending.push(group.stream()),
                _ => {}
            }
        }
    }
    found
}

fn declared_type(pat: &syn::Pat) -> Option<&syn::Type> {
    match pat {
        syn::Pat::Type(typed) => Some(&typed.ty),
        _ => None,
    }
}

fn is_path_call(expr: &syn::Expr, path: [&str; 2]) -> bool {
    let syn::Expr::Call(call) = expr else {
        return false;
    };
    matches!(&*call.func, syn::Expr::Path(p)
        if p.path.segments.iter().map(|s| s.ident.to_string()).eq(path))
}

/// Whether `local` declares one variable that holds an `Arc`.
fn is_shared(local: &syn::Local, shared: &HashSet<String>) -> bool {
    let pat = match &local.pat {
        syn::Pat::Type(typed) => &*typed.pat,
        pat => pat,
    };
    if !matches!(pat, syn::Pat::Ident(_)) {
        return false;
    }
    if let Some(ty) = declared_type(&local.pat) {
        return matches!(ty, syn::Type::Path(p)
            if p.path.segments.last().is_some_and(|s| s.ident == "Arc"));
    }
    local.init.as_ref().is_some_and(|init| {
        is_path_call(&init.expr, ["Arc", "clone"])
            || is_path_call(&init.expr, ["Arc", "new"])
            || matches!(&*init.expr, syn::Expr::Path(p)
                if p.path.get_ident().is_some_and(|i| shared.contains(&i.to_string())))
    })
}

fn borrow_of(local: &syn::Local) -> Borrow {
    if let Some(ty) = declared_type(&local.pat)
        && !may_borrow(ty.to_token_stream())
    {
        return Borrow::No;
    }
    let Some(init) = &local.init else {
        return Borrow::UntilDropped;
    };
    let expr = match &*init.expr {
        syn::Expr::Reference(r) => &*r.expr,
        expr => expr,
    };
    match expr {
        // Closures that capture by reference, and field contexts, have no destructor.
        syn::Expr::Closure(closure) if closure.capture.is_none() => Borrow::UntilLastUse,
        syn::Expr::MethodCall(call) if call.method == "fields" => Borrow::UntilLastUse,
        syn::Expr::Call(_) if is_path_call(expr, ["Arc", "clone"]) => Borrow::No,
        _ => Borrow::UntilDropped,
    }
}

/// Whether a value of the type written as `tokens` could hold a reference.
fn may_borrow(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(ident) => {
            ident == "dyn" || ident == "impl" || ident == "FieldCtx" || ident == "_"
        }
        TokenTree::Punct(punct) => matches!(punct.as_char(), '&' | '\''),
        TokenTree::Group(group) => may_borrow(group.stream()),
        TokenTree::Literal(_) => false,
    })
}

/// Replaces the copy of `name` in one statement, unless a closure or loop may run it repeatedly.
struct MoveOut {
    name: String,
}

impl MoveOut {
    fn is_variable(&self, expr: &syn::Expr) -> bool {
        matches!(expr, syn::Expr::Path(p) if p.path.is_ident(&self.name))
    }

    /// Whether `expr` is `(*name).clone()`.
    fn is_copy(&self, expr: &syn::Expr) -> bool {
        let syn::Expr::MethodCall(call) = expr else {
            return false;
        };
        let syn::Expr::Paren(receiver) = &*call.receiver else {
            return false;
        };
        call.method == "clone"
            && matches!(&*receiver.expr, syn::Expr::Unary(deref)
                if matches!(deref.op, syn::UnOp::Deref(_)) && self.is_variable(&deref.expr))
    }

    /// Whether `expr` is `Arc::clone(&name)`.
    fn is_share(&self, expr: &syn::Expr) -> bool {
        let syn::Expr::Call(call) = expr else {
            return false;
        };
        is_path_call(expr, ["Arc", "clone"])
            && matches!(call.args.first(), Some(syn::Expr::Reference(r)) if self.is_variable(&r.expr))
    }
}

impl VisitMut for MoveOut {
    fn visit_expr_mut(&mut self, expr: &mut syn::Expr) {
        let name = quote::format_ident!("{}", self.name);
        if self.is_copy(expr) {
            *expr = syn::parse_quote!(Arc::unwrap_or_clone(#name));
        } else if self.is_share(expr) {
            *expr = syn::parse_quote!(#name);
        } else {
            visit_mut::visit_expr_mut(self, expr);
        }
    }

    fn visit_expr_closure_mut(&mut self, _: &mut syn::ExprClosure) {}

    fn visit_expr_for_loop_mut(&mut self, for_loop: &mut syn::ExprForLoop) {
        self.visit_expr_mut(&mut for_loop.expr);
    }

    fn visit_expr_while_mut(&mut self, _: &mut syn::ExprWhile) {}

    fn visit_expr_loop_mut(&mut self, _: &mut syn::ExprLoop) {}
}

#[cfg(test)]
mod tests {
    use super::move_last_uses;

    fn moved(body: &str) -> String {
        let Ok(mut file) = syn::parse_file(&format!("fn f() {{ {body} }}")) else {
            panic!("the test source parses: {body}");
        };
        move_last_uses(&mut file);
        prettyplease::unparse(&file)
            .split_whitespace()
            .collect::<String>()
    }

    #[test]
    fn only_the_last_use_moves() {
        let out = moved(
            "let reg_1: Arc<GeoData> = Arc::new(a());
             let reg_2: Arc<GeoData> = Arc::new((*reg_1).clone().b());
             let reg_3: Arc<GeoData> = Arc::new((*reg_1).clone().c());
             d(&reg_2, (*reg_3).clone())",
        );
        assert!(
            out.contains("reg_2:Arc<GeoData>=Arc::new((*reg_1).clone().b())"),
            "{out}"
        );
        assert!(
            out.contains("reg_3:Arc<GeoData>=Arc::new(Arc::unwrap_or_clone(reg_1).c())"),
            "{out}"
        );
        assert!(
            out.contains("d(&reg_2,Arc::unwrap_or_clone(reg_3))"),
            "{out}"
        );
    }

    #[test]
    fn a_later_use_through_a_field_keeps_the_copy() {
        let fields = "let reg_1: Arc<GeoData> = Arc::new(a());
             let reg_1_fields = reg_1.fields();
             let reg_2 = |g: &FieldCtx<'_>, i: usize| -> f32 { reg_1_fields.at(i) };
             let reg_3 = |g: &FieldCtx<'_>, i: usize| -> f32 { reg_2(g, i) };";
        let edit = "let reg_4: Arc<GeoData> = Arc::new((*reg_1).clone().b());";
        let used = moved(&format!("{fields} {edit} c(|i| reg_3(&reg_4, i))"));
        assert!(used.contains("(*reg_1).clone()"), "{used}");
        let same_statement = moved(&format!(
            "{fields} let reg_4: Arc<GeoData> = Arc::new((*reg_1).clone().b(|g, i| reg_3(g, i)));"
        ));
        assert!(
            same_statement.contains("(*reg_1).clone()"),
            "{same_statement}"
        );
        let unused = moved(&format!("{fields} {edit} c(&reg_4)"));
        assert!(
            unused.contains("Arc::unwrap_or_clone(reg_1).b()"),
            "{unused}"
        );
    }

    #[test]
    fn values_that_may_borrow_keep_the_copy() {
        let tail = "b((*reg_1).clone())";
        let out = moved(&format!(
            "let reg_1: Arc<GeoData> = Arc::new(a()); let views = vec![&*reg_1]; {tail}"
        ));
        assert!(out.contains("(*reg_1).clone()"), "{out}");
        let out = moved(&format!(
            "let reg_1: Arc<GeoData> = Arc::new(a()); let n: Vec<f32> = c(&reg_1); {tail}"
        ));
        assert!(out.contains("Arc::unwrap_or_clone(reg_1)"), "{out}");
    }

    #[test]
    fn closures_and_loops_keep_the_copy() {
        let out = moved(
            "let reg_1: Arc<GeoData> = Arc::new(a());
             let reg_2: Arc<GeoData> = Arc::new(b());
             for i in 0..2 { c((*reg_1).clone()); }
             (0..2).map(|_| (*reg_2).clone())",
        );
        assert!(!out.contains("unwrap_or_clone"), "{out}");
        let out = moved(
            "for i in 0..2 { let reg_1: Arc<GeoData> = cur; cur = Arc::new((*reg_1).clone().b()); }",
        );
        assert!(out.contains("Arc::unwrap_or_clone(reg_1)"), "{out}");
    }

    #[test]
    fn branches_hand_their_geometry_on() {
        let out = moved(
            "let reg_1: Arc<GeoData> = Arc::new(a());
             let reg_2: Arc<GeoData> = Arc::new(b());
             let reg_3: Arc<GeoData> = if c { Arc::clone(&reg_1) } else { Arc::clone(&reg_2) };",
        );
        assert!(out.contains("ifc{reg_1}else{reg_2}"), "{out}");
        let out = moved(
            "let reg_1: Arc<GeoData> = Arc::new(a());
             let reg_2: Arc<GeoData> = if c { Arc::new((*reg_1).clone().b()) } else { Arc::clone(&reg_1) };",
        );
        assert!(!out.contains("unwrap_or_clone"), "{out}");
    }

    #[test]
    fn a_shadowed_variable_is_left_alone() {
        let out = moved(
            "let snap = Arc::clone(&a.b); c(&snap); let snap = Arc::clone(&a.d); e((*snap).clone())",
        );
        assert!(!out.contains("unwrap_or_clone"), "{out}");
    }
}

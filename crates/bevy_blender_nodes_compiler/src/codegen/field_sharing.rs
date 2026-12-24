//! Evaluates each generated field once per element instead of once per use.
//!
//! A field is a `let reg_N = |g: &FieldCtx<'_>, dom: AttrDomainIr, i: usize| -> T { .. };` closure
//! that calls the closures of its operands. Without sharing, a field with two uses is evaluated
//! twice, its operands four times, and so on down the graph. This pass
//!
//! 1. gives the last value of every such field a [`FieldMemo`](bevy_blender_nodes_core::FieldMemo)
//!    declared next to the closure, unless evaluating the field is cheaper than looking it up, and
//! 2. wraps the geometry that instructions pass to fields in one
//!    [`FieldCtx`](bevy_blender_nodes_core::FieldCtx) per binding. The emitters write
//!    `reg_N(&snap, dom, k)`; the pass declares `let snap_fields = snap.fields();` where
//!    `snap` is bound and passes that, so all elements share the context.

use std::collections::HashMap;
use syn::visit::Visit;
use syn::visit_mut::{self, VisitMut};

/// Fields estimated to cost less than this are evaluated again rather than remembered.
const MIN_SHARED_COST: u64 = 8;
/// Estimated cost of a call into the geometry kernel, and of any other call.
const GEOMETRY_CALL_COST: u64 = 8;
const CALL_COST: u64 = 2;

/// Shares the fields of every function in `file`.
pub(super) fn share_fields(file: &mut syn::File) {
    struct Functions;
    impl VisitMut for Functions {
        fn visit_block_mut(&mut self, body: &mut syn::Block) {
            let mut uses = Uses::default();
            uses.visit_block(body);
            Sharer {
                uses: uses.0,
                ..Sharer::default()
            }
            .visit_block_mut(body);
        }
    }
    Functions.visit_file_mut(file);
}

/// The arguments of a `vec![a, b]` or `vec![a; n]`, whose tokens `syn` leaves unparsed.
fn vec_items(mac: &syn::Macro) -> Option<Vec<syn::Expr>> {
    use syn::{Token, punctuated::Punctuated};
    if !mac.path.is_ident("vec") {
        return None;
    }
    mac.parse_body_with(Punctuated::<syn::Expr, Token![,]>::parse_terminated)
        .ok()
        .map(|items| items.into_iter().collect())
}

/// `reg_N` when `expr` names a register.
fn register(expr: &syn::Expr) -> Option<String> {
    let syn::Expr::Path(path) = expr else {
        return None;
    };
    let name = path.path.get_ident()?.to_string();
    is_register(&name).then_some(name)
}

fn is_register(name: &str) -> bool {
    name.strip_prefix("reg_")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// How often each field is called.
#[derive(Default)]
struct Uses(HashMap<String, usize>);

impl<'ast> Visit<'ast> for Uses {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Some(name) = register(&call.func) {
            *self.0.entry(name).or_default() += 1;
        }
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        for item in vec_items(mac).iter().flatten() {
            // The parsed items do not live as long as the file, so count them separately.
            let mut nested = Uses::default();
            nested.visit_expr(item);
            for (name, n) in nested.0 {
                *self.0.entry(name).or_default() += n;
            }
        }
    }
}

/// Rough cost of evaluating a field body, counting shared operands as already known.
struct Cost<'a> {
    fields: &'a HashMap<String, u64>,
    total: u64,
}

impl<'ast> Visit<'ast> for Cost<'_> {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        let cost = register(&call.func)
            .and_then(|name| self.fields.get(&name).copied())
            .unwrap_or(CALL_COST);
        self.total = self.total.saturating_add(cost);
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let on_geometry = matches!(&*call.receiver, syn::Expr::Path(p) if p.path.is_ident("g"));
        let cost = if on_geometry { GEOMETRY_CALL_COST } else { 1 };
        self.total = self.total.saturating_add(cost);
        syn::visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_binary(&mut self, binary: &'ast syn::ExprBinary) {
        self.total = self.total.saturating_add(1);
        syn::visit::visit_expr_binary(self, binary);
    }
}

/// What a name in scope holds.
#[derive(Clone, Copy, PartialEq)]
enum Binding {
    /// A `FieldCtx`, which fields take as is.
    Context,
    /// Something else, possibly geometry, that one context can wrap for its whole scope.
    Stable,
    /// A variable that may change, or a pattern without a place for a declaration.
    Unstable,
}

#[derive(Default)]
struct Scope {
    names: HashMap<String, Binding>,
    /// Names of this scope that need a context.
    wrapped: Vec<String>,
}

#[derive(Default)]
struct Sharer {
    uses: HashMap<String, usize>,
    costs: HashMap<String, u64>,
    scopes: Vec<Scope>,
}

fn is_context_type(ty: &syn::Type) -> bool {
    match ty {
        syn::Type::Reference(r) => is_context_type(&r.elem),
        syn::Type::Path(p) => p
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident == "FieldCtx"),
        _ => false,
    }
}

/// Whether `expr` is `FieldCtx::new(..)`.
fn is_context(expr: &syn::Expr) -> bool {
    let syn::Expr::Call(call) = expr else {
        return false;
    };
    matches!(&*call.func, syn::Expr::Path(p)
        if p.path.segments.first().is_some_and(|s| s.ident == "FieldCtx"))
}

/// The names bound by `pat`.
fn bind(pat: &syn::Pat, stable: Binding, names: &mut HashMap<String, Binding>) {
    struct Names<'a>(&'a mut HashMap<String, Binding>, Binding);
    impl<'ast> Visit<'ast> for Names<'_> {
        fn visit_pat_ident(&mut self, ident: &'ast syn::PatIdent) {
            let binding = if ident.mutability.is_some() {
                Binding::Unstable
            } else {
                self.1
            };
            self.0.insert(ident.ident.to_string(), binding);
        }
    }
    match pat {
        syn::Pat::Type(typed) if is_context_type(&typed.ty) => {
            Names(names, Binding::Context).visit_pat(&typed.pat);
        }
        syn::Pat::Type(typed) => Names(names, stable).visit_pat(&typed.pat),
        _ => Names(names, stable).visit_pat(pat),
    }
}

/// The variable behind `x`, `&x` or `(x)`.
fn variable(expr: &syn::Expr) -> Option<&syn::Ident> {
    match expr {
        syn::Expr::Path(p) => p.path.get_ident(),
        syn::Expr::Reference(r) if r.mutability.is_none() => variable(&r.expr),
        syn::Expr::Paren(p) => variable(&p.expr),
        _ => None,
    }
}

fn context_name(name: &str) -> syn::Ident {
    quote::format_ident!("{name}_fields")
}

fn context_declaration(name: &str) -> syn::Stmt {
    let (context, geo) = (context_name(name), quote::format_ident!("{name}"));
    syn::parse_quote!(let #context = #geo.fields();)
}

impl Sharer {
    /// The context to pass instead of geometry `arg`.
    fn context_for(&mut self, arg: &syn::Expr) -> Option<syn::Expr> {
        if let Some(ident) = variable(arg) {
            let name = ident.to_string();
            let scope = self
                .scopes
                .iter_mut()
                .rev()
                .find(|s| s.names.contains_key(&name));
            match scope.map(|s| (s.names[&name], s)) {
                Some((Binding::Context, _)) => return None,
                Some((Binding::Stable, scope)) => {
                    if !scope.wrapped.contains(&name) {
                        scope.wrapped.push(name.clone());
                    }
                    let context = context_name(&name);
                    return Some(syn::parse_quote!(&#context));
                }
                _ => {}
            }
        }
        let geo = match arg {
            syn::Expr::Reference(r) => &*r.expr,
            _ => arg,
        };
        Some(syn::parse_quote!(&#geo.fields()))
    }

    /// Declares a memo for field `name` and reads the field through it.
    fn share(&mut self, name: &str, local: &mut syn::Local) -> Option<syn::Stmt> {
        let syn::Expr::Closure(closure) = local.init.as_mut()?.expr.as_mut() else {
            return None;
        };
        if closure.capture.is_some() || !closure.inputs.first().is_some_and(is_field_parameter) {
            return None;
        }
        let mut cost = Cost {
            fields: &self.costs,
            total: 0,
        };
        cost.visit_expr(&closure.body);
        let total = cost.total;
        let shared = total >= MIN_SHARED_COST && self.uses.get(name).is_some_and(|&n| n > 1);
        self.costs
            .insert(name.to_owned(), if shared { CALL_COST } else { total });
        if !shared {
            return None;
        }
        let mut names = closure.inputs.iter().map(|input| match input {
            syn::Pat::Type(typed) => Some(&*typed.pat),
            _ => None,
        });
        let (g, dom, i) = (names.next()??, names.next()??, names.next()??);
        let memo = quote::format_ident!("memo_{}", name.trim_start_matches("reg_"));
        let (output, body) = (&closure.output, &closure.body);
        *closure.body = syn::parse_quote!({ #memo.get(#g, #dom, #i, || #output #body) });
        Some(syn::parse_quote!(let #memo = FieldMemo::default();))
    }

    fn pop_scope(&mut self) -> Vec<String> {
        self.scopes.pop().unwrap_or_default().wrapped
    }
}

fn is_field_parameter(input: &syn::Pat) -> bool {
    matches!(input, syn::Pat::Type(typed) if is_context_type(&typed.ty))
}

impl VisitMut for Sharer {
    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        self.scopes.push(Scope::default());
        let mut out: Vec<syn::Stmt> = Vec::with_capacity(block.stmts.len());
        // Where each name of this block was declared, to put its context right after it.
        let mut declared: Vec<(usize, HashMap<String, Binding>)> = Vec::new();
        let mut contexts: Vec<(usize, String)> = Vec::new();
        for mut stmt in std::mem::take(&mut block.stmts) {
            self.visit_stmt_mut(&mut stmt);
            if let syn::Stmt::Local(local) = &mut stmt {
                let mut names = HashMap::new();
                let context = local.init.as_ref().is_some_and(|i| is_context(&i.expr));
                let binding = if context {
                    Binding::Context
                } else {
                    Binding::Stable
                };
                bind(&local.pat, binding, &mut names);
                let register = names.keys().find(|n| is_register(n)).cloned();
                if let Some(memo) = register.and_then(|name| self.share(&name, local)) {
                    out.push(memo);
                }
                self.settle(&names, &declared, &mut contexts);
                if let Some(scope) = self.scopes.last_mut() {
                    scope.names.extend(names.clone());
                }
                declared.push((out.len(), names));
            }
            out.push(stmt);
        }
        let last = self.pop_scope();
        for name in last {
            if let Some((at, _)) = declared.iter().rev().find(|(_, n)| n.contains_key(&name)) {
                contexts.push((*at, name));
            }
        }
        contexts.sort();
        for (at, name) in contexts.into_iter().rev() {
            out.insert(at + 1, context_declaration(&name));
        }
        block.stmts = out;
    }

    fn visit_expr_closure_mut(&mut self, closure: &mut syn::ExprClosure) {
        let mut scope = Scope::default();
        for input in &closure.inputs {
            bind(input, Binding::Stable, &mut scope.names);
        }
        self.scopes.push(scope);
        self.visit_expr_mut(&mut closure.body);
        let contexts: Vec<_> = self
            .pop_scope()
            .iter()
            .map(|n| context_declaration(n))
            .collect();
        if !contexts.is_empty() {
            let body = &closure.body;
            *closure.body = syn::parse_quote!({ #(#contexts)* #body });
        }
    }

    fn visit_expr_for_loop_mut(&mut self, for_loop: &mut syn::ExprForLoop) {
        self.visit_expr_mut(&mut for_loop.expr);
        let mut scope = Scope::default();
        bind(&for_loop.pat, Binding::Unstable, &mut scope.names);
        self.scopes.push(scope);
        self.visit_block_mut(&mut for_loop.body);
        self.pop_scope();
    }

    fn visit_arm_mut(&mut self, arm: &mut syn::Arm) {
        let mut scope = Scope::default();
        bind(&arm.pat, Binding::Unstable, &mut scope.names);
        self.scopes.push(scope);
        visit_mut::visit_arm_mut(self, arm);
        self.pop_scope();
    }

    fn visit_expr_call_mut(&mut self, call: &mut syn::ExprCall) {
        visit_mut::visit_expr_call_mut(self, call);
        if register(&call.func).is_none() || call.args.len() != 3 {
            return;
        }
        if let Some(arg) = call.args.first_mut()
            && let Some(context) = self.context_for(arg)
        {
            *arg = context;
        }
    }

    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        if let Some(mut items) = vec_items(mac) {
            for item in &mut items {
                self.visit_expr_mut(item);
            }
            mac.tokens = quote::quote!(#(#items),*);
        }
    }
}

impl Sharer {
    /// Records the contexts of names that a new declaration is about to shadow.
    fn settle(
        &mut self,
        names: &HashMap<String, Binding>,
        declared: &[(usize, HashMap<String, Binding>)],
        contexts: &mut Vec<(usize, String)>,
    ) {
        let Some(scope) = self.scopes.last_mut() else {
            return;
        };
        scope.wrapped.retain(|name| {
            let shadowed = names.contains_key(name);
            if shadowed
                && let Some((at, _)) = declared.iter().rev().find(|(_, n)| n.contains_key(name))
            {
                contexts.push((*at, name.clone()));
            }
            !shadowed
        });
    }
}

#[cfg(test)]
mod tests {
    use super::share_fields;

    const FIELD: &str = "g: &FieldCtx<'_>, dom: AttrDomainIr, i: usize";

    fn shared(body: &str) -> String {
        let source = format!("fn f() {{ {} }}", body.replace("FIELD", FIELD));
        let Ok(mut file) = syn::parse_file(&source) else {
            panic!("the test source parses: {source}");
        };
        share_fields(&mut file);
        prettyplease::unparse(&file)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn only_costly_fields_with_several_uses_get_a_memo() {
        let out = shared(
            "let reg_0 = |FIELD| -> f32 { g.attr(dom, i) };
             let reg_1 = |FIELD| -> f32 { 1.0 };
             let reg_2 = |FIELD| -> f32 { reg_0(g, dom, i) * reg_0(g, dom, i) + reg_1(g, dom, i) + reg_1(g, dom, i) };
             let reg_3 = |FIELD| -> f32 { g.attr(dom, i) + reg_2(g, dom, i) };",
        );
        assert!(out.contains("let memo_0 = FieldMemo::default(); let reg_0 ="));
        assert!(
            out.contains("memo_0.get(g, dom, i, || -> f32 { g.attr(dom, i) })"),
            "{out}"
        );
        assert_eq!(out.matches("FieldMemo").count(), 1, "{out}");
        assert!(out.contains("reg_0(g, dom, i) * reg_0(g, dom, i)"));
    }

    #[test]
    fn a_geometry_gets_one_context_where_it_is_bound() {
        let out = shared(
            "let reg_9 = Arc::new(geo.map(|base| { let n = 4; let col = (0..n).map(|k| reg_1(&base, d, k) + reg_2(&base, d, k)).collect(); base.store(col) }));
             let snap = 1; (0..n).map(|k| reg_1(&snap, d, k));",
        );
        assert_eq!(
            out.matches("let base_fields = base.fields();").count(),
            1,
            "{out}"
        );
        assert!(out.contains("|base| { let base_fields"), "{out}");
        assert!(out.contains("reg_1(&base_fields, d, k) + reg_2(&base_fields, d, k)"));
        assert!(
            out.contains("let snap = 1; let snap_fields = snap.fields();"),
            "{out}"
        );
    }

    #[test]
    fn a_shadowed_name_keeps_its_own_context() {
        let out = shared("let a = 1; reg_1(&a, d, 0); let a = 2; reg_1(&a, d, 0);");
        assert_eq!(
            out.matches("let a_fields = a.fields();").count(),
            2,
            "{out}"
        );
        assert!(out.contains("let a = 1; let a_fields"), "{out}");
        assert!(out.contains("let a = 2; let a_fields"), "{out}");
    }

    #[test]
    fn changing_or_unnamed_geometry_is_wrapped_at_the_call() {
        let out =
            shared("let mut a = 1; reg_1(&a, d, 0); reg_2(&b.c, d, 0); vec![reg_3(&a, d, 0)];");
        assert!(out.contains("reg_1(&a.fields(), d, 0)"), "{out}");
        assert!(out.contains("reg_2(&b.c.fields(), d, 0)"), "{out}");
        assert!(
            out.replace(' ', "")
                .contains("vec![reg_3(&a.fields(),d,0)]"),
            "{out}"
        );
    }

    #[test]
    fn contexts_are_passed_through() {
        let out = shared(
            "let e = FieldCtx::new(&x); reg_1(&e, d, 0); let reg_2 = |FIELD| -> f32 { reg_1(g, dom, i) };",
        );
        assert!(!out.contains(".fields()"), "{out}");
    }
}

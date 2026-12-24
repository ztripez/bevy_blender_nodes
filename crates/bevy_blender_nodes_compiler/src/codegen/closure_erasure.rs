//! Erases field closures that capture many others to `&dyn Fn`.
//!
//! A generated field is a `let reg_N = |g: &FieldCtx<'_>, dom: AttrDomainIr, i: usize| -> T { .. };`
//! closure that calls the closures of its operands, so its type nests theirs. When fields share
//! operands, as in `x * x + x` chains, rustc walks these nested types as trees, and type checking
//! grows exponentially with the depth of the graph. A closure whose type would nest more than
//! [`MAX_WEIGHT`] closures is stored as `&dyn Fn(..) -> T` instead, which hides its captures.

use std::collections::{HashMap, HashSet};
use syn::visit::Visit;
use syn::visit_mut::VisitMut;

/// The most closures one closure's type may nest before it is erased.
const MAX_WEIGHT: u64 = 32;

/// Erases the field closures of `file` whose types would nest too many others.
pub(super) fn erase_deep_closures(file: &mut syn::File) {
    Eraser::default().visit_file_mut(file);
}

#[derive(Default)]
struct Eraser {
    /// Closures nested in the type of each `reg_N` closure seen so far, itself included.
    weights: HashMap<String, u64>,
}

/// The known closures named in a closure body.
struct Captures<'a> {
    weights: &'a HashMap<String, u64>,
    names: HashSet<String>,
}

impl<'ast> Visit<'ast> for Captures<'_> {
    fn visit_ident(&mut self, ident: &'ast syn::Ident) {
        let name = ident.to_string();
        if self.weights.contains_key(&name) {
            self.names.insert(name);
        }
    }
}

/// The name of a `reg_N` binding.
fn register_name(pat: &syn::Pat) -> Option<String> {
    let syn::Pat::Ident(ident) = pat else {
        return None;
    };
    let name = ident.ident.to_string();
    name.strip_prefix("reg_")
        .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        .then_some(name)
}

/// `&dyn Fn(..) -> T` for a closure whose inputs and output are all typed.
fn erased_type(closure: &syn::ExprClosure) -> Option<syn::Type> {
    let syn::ReturnType::Type(_, output) = &closure.output else {
        return None;
    };
    let inputs = closure
        .inputs
        .iter()
        .map(|input| match input {
            syn::Pat::Type(typed) => Some((*typed.ty).clone()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(syn::parse_quote!(&dyn Fn(#(#inputs),*) -> #output))
}

impl VisitMut for Eraser {
    fn visit_local_mut(&mut self, local: &mut syn::Local) {
        syn::visit_mut::visit_local_mut(self, local);
        let Some(name) = register_name(&local.pat) else {
            return;
        };
        let Some(init) = &mut local.init else {
            return;
        };
        let syn::Expr::Closure(closure) = init.expr.as_ref() else {
            return;
        };
        let mut captures = Captures {
            weights: &self.weights,
            names: HashSet::new(),
        };
        captures.visit_expr(&closure.body);
        let weight = 1 + captures.names.iter().map(|n| self.weights[n]).sum::<u64>();
        let erased = (weight > MAX_WEIGHT)
            .then(|| erased_type(closure))
            .flatten();
        let is_erased = erased.is_some();
        if let Some(ty) = erased {
            let closure = closure.clone();
            *init.expr = syn::parse_quote!(&#closure);
            local.pat = syn::Pat::Type(syn::PatType {
                attrs: Vec::new(),
                pat: Box::new(local.pat.clone()),
                colon_token: syn::token::Colon::default(),
                ty: Box::new(ty),
            });
        }
        self.weights
            .insert(name, if is_erased { 1 } else { weight });
    }
}

#[cfg(test)]
mod tests {
    use super::erase_deep_closures;
    use std::fmt::Write as _;

    /// A chain of `n` closures where each calls the two before it.
    fn chain(n: usize) -> String {
        let mut body = String::from(
            "let reg_0 = |g: &FieldCtx<'_>, dom: AttrDomainIr, i: usize| -> f32 { 1.0 };\n\
             let reg_1 = |g: &FieldCtx<'_>, dom: AttrDomainIr, i: usize| -> f32 { 2.0 };\n",
        );
        for k in 2..n {
            let _ = writeln!(
                body,
                "let reg_{k} = |g: &FieldCtx<'_>, dom: AttrDomainIr, i: usize| -> f32 \
                 {{ reg_{}(g, dom, i) * reg_{}(g, dom, i) }};",
                k - 1,
                k - 2
            );
        }
        format!("fn f() {{ {body} }}")
    }

    fn erased(source: &str) -> Vec<String> {
        let Ok(mut file) = syn::parse_file(source) else {
            panic!("the test source parses");
        };
        erase_deep_closures(&mut file);
        prettyplease::unparse(&file)
            .lines()
            .filter(|l| l.contains("&dyn Fn"))
            .map(|l| l.trim().split(':').next().unwrap_or("").to_owned())
            .collect()
    }

    #[test]
    fn only_closures_nesting_many_others_are_erased() {
        assert!(erased(&chain(6)).is_empty());
        let deep = erased(&chain(30));
        // `reg_7` would nest 41 closures; after it, about every third one is erased.
        assert_eq!(deep.first().map(String::as_str), Some("let reg_7"));
        assert!(deep.len() < 10, "{deep:?}");
    }
}

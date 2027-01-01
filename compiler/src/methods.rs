//! The methods of built-in types that `methods.ostrin` has. The checker takes their types from there, native programs get
//! the functions they need (`native_forms.rs`), and the interpreter runs the same functions.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use crate::ast::{Expr, FunctionDecl, Item, Type};
use crate::ast_scan::block_any;
use crate::typeck::type_from_ty;
use crate::types::Ty;

/// The built-in types that have methods there, as `of_type` takes them.
pub const TYPES: &[&str] = &[
    "Int", "Float", "String", "Char", "List", "Map", "Set", "Option", "Result",
];

/// What errors give as the file of these functions.
const FILE: &str = "<methods>";

thread_local! {
    static FUNCTIONS: &'static HashMap<String, Rc<FunctionDecl>> = Box::leak(Box::new(parse()));
    /// The names of the functions by type and method, which the interpreter looks up in every call.
    static BY_TYPE: HashMap<&'static str, HashMap<String, &'static Rc<FunctionDecl>>> = by_type();
}

fn by_type() -> HashMap<&'static str, HashMap<String, &'static Rc<FunctionDecl>>> {
    let functions = FUNCTIONS.with(|functions| *functions);
    TYPES
        .iter()
        .map(|type_name| {
            let prefix = format!("ostrin_{}_", type_name.to_lowercase());
            let methods = functions
                .iter()
                .filter(|(name, _)| *name != "ostrin_string_fill")
                .filter_map(|(name, f)| Some((name.strip_prefix(&prefix)?.to_string(), f)))
                .collect();
            (*type_name, methods)
        })
        .collect()
}

fn parse() -> HashMap<String, Rc<FunctionDecl>> {
    let tokens = crate::lexer::Lexer::new(include_str!("methods.ostrin"))
        .tokenize()
        .expect("methods.ostrin has no lexical errors");
    let (items, errors) = crate::parser::Parser::new(tokens).parse_program();
    assert!(errors.is_empty(), "methods.ostrin has errors: {errors:?}");
    items
        .into_iter()
        .filter_map(|item| match item {
            Item::Function(mut f) => {
                f.source_file = Some(FILE.to_string());
                Some((f.name.clone(), Rc::new(f)))
            }
            _ => None,
        })
        .collect()
}

pub fn function(name: &str) -> Option<&'static Rc<FunctionDecl>> {
    if !name.starts_with("ostrin_") {
        return None;
    }
    FUNCTIONS.with(|functions| functions.get(name))
}

/// The function for `method` of the built-in type called `type_name`.
pub fn of_type(type_name: &str, method: &str) -> Option<&'static Rc<FunctionDecl>> {
    // Native programs rename the identifiers that C reserves, such as `union`.
    let method = match method.strip_prefix("K_") {
        Some(plain) if crate::lexer::c_identifier(plain.to_string()) == method => plain,
        _ => method,
    };
    BY_TYPE.with(|types| types.get(type_name)?.get(method).copied())
}

/// The types that the type parameters of `f` have when its receiver is of type `receiver`, or `None` when it cannot be.
pub fn receiver_types(f: &FunctionDecl, receiver: &Ty) -> Option<HashMap<String, Ty>> {
    fn matches(pattern: &Type, ty: &Ty, f: &FunctionDecl, found: &mut HashMap<String, Ty>) -> bool {
        let Type::Named(name, args) = pattern else {
            return false;
        };
        if f.generics.iter().any(|generic| generic.name == *name) {
            if !crate::types::ty_contains_unknown(ty) {
                found.insert(name.clone(), ty.clone());
            }
            return true;
        }
        let parts: Vec<&Ty> = match ty {
            Ty::Unknown => return true,
            Ty::List(part) if name == "List" => vec![part],
            Ty::Set(part) if name == "Set" => vec![part],
            Ty::Map(key, value) if name == "Map" => vec![key, value],
            Ty::Applied(applied, parts) if applied == name => parts.iter().collect(),
            _ => return args.is_empty() && type_from_ty(ty) == *pattern,
        };
        parts.len() == args.len()
            && args
                .iter()
                .zip(parts)
                .all(|(pattern, part)| matches(pattern, part, f, found))
    }
    let mut found = HashMap::new();
    matches(&f.params.first()?.ty, receiver, f, &mut found).then_some(found)
}

/// The function that `method` of a value of type `receiver` runs.
pub fn of_receiver(receiver: &Ty, method: &str) -> Option<&'static Rc<FunctionDecl>> {
    let type_name = match receiver {
        Ty::Int => "Int",
        Ty::Float => "Float",
        Ty::String => "String",
        Ty::Char => "Char",
        Ty::List(_) => "List",
        Ty::Map(..) => "Map",
        Ty::Set(_) => "Set",
        Ty::Applied(name, _) if name == "Option" || name == "Result" => name,
        _ => return None,
    };
    let f = of_type(type_name, method)?;
    receiver_types(f, receiver).map(|_| f)
}

/// The names of the methods that a value of the built-in type called `type_name` gets from here.
pub fn names(type_name: &str) -> Vec<String> {
    let mut names: Vec<String> = BY_TYPE.with(|types| {
        types
            .get(type_name)
            .map(|methods| methods.keys().cloned().collect())
            .unwrap_or_default()
    });
    names.sort();
    names
}

/// Whether the function called `name` changes its receiver.
pub fn changes_receiver(name: &str) -> bool {
    matches!(
        name,
        "ostrin_map_clear" | "ostrin_map_update" | "ostrin_set_clear" | "ostrin_list_extend"
    )
}

/// `names` and the functions that they call.
pub fn with_their_calls(names: &BTreeSet<String>) -> Vec<&'static Rc<FunctionDecl>> {
    let mut all: BTreeSet<&'static str> = BTreeSet::new();
    let mut pending: Vec<&'static Rc<FunctionDecl>> =
        names.iter().filter_map(|name| function(name)).collect();
    while let Some(f) = pending.pop() {
        if !all.insert(&f.name) {
            continue;
        }
        let calls = std::cell::RefCell::new(Vec::new());
        block_any(&f.body, &|e| {
            if let Expr::Call(callee, _) = e.unlocated() {
                if let Expr::Ident(name) = callee.unlocated() {
                    calls.borrow_mut().extend(function(name));
                }
            }
            false
        });
        pending.append(&mut calls.into_inner());
    }
    all.into_iter().filter_map(function).collect()
}

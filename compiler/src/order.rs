//! Evaluation order in the C that the emitters write from expression trees. Ostrin evaluates operands and arguments
//! from left to right; C leaves the order open. These functions find the expressions where the difference shows.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use crate::ast::{Arg, BinOp, Block, Expr, Stmt};
use crate::ast_scan::{block_any, expr_any};
use crate::hir::{HirArg, HirBlock, HirExpr, HirKind, HirProgram, HirStmt};
use crate::hir_c::{hir_block_any, hir_expr_any};
use crate::types::Ty;

/// Built-in functions of numbers: calling them changes nothing, so their order does not matter.
fn is_pure_builtin(name: &str) -> bool {
    matches!(
        name,
        "sqrt"
            | "abs"
            | "exp"
            | "log"
            | "sin"
            | "cos"
            | "tan"
            | "floor"
            | "ceil"
            | "round"
            | "pow"
            | "atan2"
            | "pi"
            | "is_finite"
    )
}

/// The operands of `e` that are always evaluated, in source order. Expressions that evaluate them one by one in the
/// generated C already (record literals) or only when needed (`and`, `or`, `if`) have none.
pub fn operands(e: &Expr) -> Vec<&Expr> {
    match e.unlocated() {
        Expr::Binary(BinOp::And | BinOp::Or, _, _) => Vec::new(),
        Expr::Binary(_, a, b) | Expr::Index(a, b) | Expr::Within(a, b) => vec![a, b],
        Expr::Unary(_, a) => vec![a],
        Expr::Approximately(a, b, c) => vec![a, b, c],
        Expr::Range(a, _, b, step) => {
            let mut all: Vec<&Expr> = vec![a, b];
            all.extend(step.as_deref());
            all
        }
        Expr::Call(callee, _) if matches!(callee.unlocated(), Expr::FieldAccess(_, method) if is_lazy(method)) => {
            Vec::new()
        }
        Expr::Call(callee, args) | Expr::GenericCall(callee, _, args) => {
            let receiver = match callee.unlocated() {
                Expr::Ident(_) => None,
                Expr::FieldAccess(object, _) => Some(object.as_ref()),
                _ => Some(callee.as_ref()),
            };
            receiver
                .into_iter()
                .chain(args.iter().map(|arg| match arg {
                    Arg::Positional(e) | Arg::Named(_, e) => e,
                }))
                .collect()
        }
        Expr::ListLiteral(items) | Expr::SetLiteral(items) => items.iter().collect(),
        Expr::MapLiteral(pairs) => pairs.iter().flat_map(|(k, v)| [k, v]).collect(),
        _ => Vec::new(),
    }
}

/// Whether evaluating `e` earlier or later gives the same value: a literal, a local or a function.
pub fn is_constant(e: &Expr) -> bool {
    match e.unlocated() {
        Expr::IntLiteral(_)
        | Expr::SizedIntLiteral(..)
        | Expr::FloatLiteral(_)
        | Expr::Float32Literal(_)
        | Expr::StringLiteral(_)
        | Expr::CharLiteral(_)
        | Expr::BoolLiteral(_)
        | Expr::Ident(_)
        | Expr::Lambda(..)
        | Expr::EmptyCollection(..) => true,
        Expr::UnitLiteral(inner, _) | Expr::Unary(_, inner) => is_constant(inner),
        Expr::ListLiteral(items) | Expr::SetLiteral(items) => items.iter().all(is_constant),
        _ => false,
    }
}

/// Whether evaluating `e` can print, change a value or leave the function.
fn has_effect(e: &Expr) -> bool {
    expr_any(e, &|inner| match inner {
        Expr::Call(callee, _) => {
            !matches!(callee.unlocated(), Expr::Ident(name) if is_pure_builtin(name))
        }
        Expr::GenericCall(..)
        | Expr::Try(..)
        | Expr::Block(_)
        | Expr::Loop(_)
        | Expr::Spawn(_)
        | Expr::SpawnScope(_)
        | Expr::Channel(..) => true,
        Expr::If(_, then, otherwise) => {
            !then.stmts.is_empty() || otherwise.as_ref().is_some_and(|b| !b.stmts.is_empty())
        }
        Expr::Match(_, arms) => arms.iter().any(|arm| !arm.body.stmts.is_empty()),
        _ => false,
    })
}

/// The operands of `e` that must be evaluated one after the other, or none when the order cannot be noticed.
pub fn ordered_operands(e: &Expr) -> Vec<&Expr> {
    let mut all = operands(e);
    all.retain(|operand| !is_constant(operand));
    if all.len() < 2 || !all.iter().any(|operand| has_effect(operand)) {
        return Vec::new();
    }
    all
}

/// What running some code can do to a list that a loop goes over.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum ListEffect {
    /// Nothing.
    None,
    /// Add elements at its end: the loop only has to fix how many it visits.
    Append,
    /// Replace a text in a record, which a loop over a list does not notice.
    Replace,
    /// Change or release elements, or the list itself: the loop needs its own copy.
    Change,
}

/// The effects of the functions and methods of the program that is being compiled.
#[derive(Default)]
struct Effects {
    functions: HashMap<String, ListEffect>,
    /// By method name: the worst of every implementation.
    methods: HashMap<String, ListEffect>,
    /// Names of functions that some code also uses for a local closure.
    shadowed: HashSet<String>,
    /// Functions have their own names. Later, an unknown name can be one of their instances.
    declared: bool,
}

thread_local! {
    static EFFECTS: RefCell<Effects> = RefCell::new(Effects::default());
}

/// The methods behind operators, comparisons and printing.
const OPERATOR_METHODS: [&str; 10] = [
    "add",
    "sub",
    "mul",
    "div",
    "rem",
    "neg",
    "eq",
    "compare",
    "to_string",
    "show",
];

/// Works out what each function of `program` can do to a list. Functions start as harmless and only get worse, so
/// recursive ones settle too.
pub fn record_effects(program: Option<&HirProgram>) {
    let mut effects = Effects {
        declared: true,
        ..Effects::default()
    };
    let Some(program) = program else {
        EFFECTS.with(|cell| *cell.borrow_mut() = effects);
        return;
    };
    for (_, variant) in program.enum_variants.keys() {
        effects.functions.insert(variant.clone(), ListEffect::None);
    }
    for function in &program.functions {
        effects
            .functions
            .insert(function.name.clone(), ListEffect::None);
        if let Some((_, method)) = function.name.rsplit_once('.') {
            effects.methods.insert(method.to_string(), ListEffect::None);
        }
        let shadowed = RefCell::new(HashSet::new());
        hir_block_any(&function.body, &|e| {
            if let HirKind::Call { callee, .. } = &e.kind {
                if let HirKind::Local(name) = &callee.kind {
                    shadowed.borrow_mut().insert(name.clone());
                }
            }
            false
        });
        effects.shadowed.extend(shadowed.into_inner());
    }
    loop {
        let mut changed = false;
        for function in &program.functions {
            let effect = block_effect(&function.body, &effects);
            let known = effects.functions[&function.name];
            if effect > known {
                changed = true;
                effects.functions.insert(function.name.clone(), effect);
            }
            if let Some((_, method)) = function.name.rsplit_once('.') {
                let known = effects.methods[method];
                if effect > known {
                    changed = true;
                    effects.methods.insert(method.to_string(), effect);
                }
            }
        }
        if !changed {
            break;
        }
    }
    EFFECTS.with(|cell| *cell.borrow_mut() = effects);
}

/// From now on the names of functions can be the ones of their generated instances.
pub fn names_are_generated() {
    EFFECTS.with(|cell| cell.borrow_mut().declared = false);
}

/// Built-in methods that only read, whatever they are called on.
fn only_reads(method: &str) -> bool {
    matches!(
        method,
        "length" | "count" | "size" | "get" | "contains" | "is_empty" | "to_string" | "join"
    )
}

fn operators(effects: &Effects) -> ListEffect {
    OPERATOR_METHODS
        .iter()
        .filter_map(|name| effects.methods.get(*name).copied())
        .max()
        .unwrap_or(ListEffect::None)
}

/// The worst effect of the expressions in a block, by `of`.
fn worst<'a, E>(
    any: impl FnOnce(&dyn Fn(&E) -> bool),
    of: &'a dyn Fn(&E) -> ListEffect,
) -> ListEffect {
    let found = Cell::new(ListEffect::None);
    any(&|e| {
        found.set(found.get().max(of(e)));
        found.get() == ListEffect::Change
    });
    found.get()
}

fn block_effect(block: &HirBlock, effects: &Effects) -> ListEffect {
    assigned_fields(block).max(worst(
        |pred| {
            hir_block_any(block, pred);
        },
        &|e: &HirExpr| hir_effect(e, effects),
    ))
}

/// Whether a value of type `ty` cannot hold a list.
fn holds_no_list(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int
            | Ty::Float
            | Ty::Float32
            | Ty::Sized(_)
            | Ty::Bool
            | Ty::String
            | Ty::Char
            | Ty::Quantity(_)
    )
}

fn replaced(ty: &Ty) -> ListEffect {
    match ty {
        Ty::String => ListEffect::Replace,
        ty if holds_no_list(ty) => ListEffect::None,
        _ => ListEffect::Change,
    }
}

/// The effect of the fields that the statements of `block` replace.
fn assigned_fields(block: &HirBlock) -> ListEffect {
    block
        .stmts
        .iter()
        .map(|stmt| match stmt {
            HirStmt::FieldAssign { target, .. } => replaced(&target.ty),
            HirStmt::While { body, .. } | HirStmt::For { body, .. } => assigned_fields(body),
            _ => ListEffect::None,
        })
        .max()
        .unwrap_or(ListEffect::None)
}

/// The effect of a method of a value of type `receiver`, when the type is known. `passed` is the worst effect of the
/// functions among its arguments.
fn method_effect(
    receiver: Option<&Ty>,
    method: &str,
    passed: ListEffect,
    effects: &Effects,
) -> ListEffect {
    let own = effects.methods.get(method).copied();
    let changes = matches!(method, "set" | "add" | "remove" | "remove_at");
    let built_in = match receiver {
        Some(Ty::List(_)) if method == "push" => ListEffect::Append,
        Some(Ty::List(_) | Ty::Map(..) | Ty::Set(_)) if changes => ListEffect::Change,
        Some(Ty::Applied(name, _)) if !matches!(name.as_str(), "Option" | "Result") => {
            own.unwrap_or(ListEffect::Change)
        }
        // The functions they receive are the only thing that these methods can run.
        Some(Ty::List(_) | Ty::Map(..) | Ty::Set(_) | Ty::Applied(..)) => passed,
        Some(ty) if holds_no_list(ty) => passed,
        None if method == "push" => ListEffect::Append,
        None if changes => ListEffect::Change,
        _ if only_reads(method) => ListEffect::None,
        _ => own.unwrap_or(ListEffect::Change).max(passed),
    };
    built_in.max(own.unwrap_or(ListEffect::None))
}

/// The effect of a call to the function `name`, given the worst of the functions among its arguments.
fn call_effect(name: &str, passed: ListEffect, effects: &Effects) -> ListEffect {
    if name == "print" {
        operators(effects)
    } else if effects.declared && !effects.functions.contains_key(name) {
        passed
    } else {
        function_effect(name, effects)
    }
}

/// What `e` itself does, without the expressions inside it.
fn hir_effect(e: &HirExpr, effects: &Effects) -> ListEffect {
    let passed = |args: &[HirArg]| {
        args.iter()
            .map(|arg| match (&arg.value.kind, &arg.value.ty) {
                (HirKind::Lambda(_), _) => ListEffect::None,
                (HirKind::Global(name), _) => function_effect(name, effects),
                (_, Ty::Fn(..) | Ty::Unknown) => ListEffect::Change,
                _ => ListEffect::None,
            })
            .max()
            .unwrap_or(ListEffect::None)
    };
    match &e.kind {
        HirKind::Call { callee, args, .. } => match &callee.kind {
            HirKind::Global(name) => call_effect(name, passed(args), effects),
            _ => ListEffect::Change,
        },
        HirKind::MethodCall {
            recv, method, args, ..
        } => method_effect(Some(&recv.ty), method, passed(args), effects),
        HirKind::Binary(_, left, right)
            if !holds_no_list(&left.ty) || !holds_no_list(&right.ty) =>
        {
            operators(effects)
        }
        HirKind::Unary(_, inner) if !holds_no_list(&inner.ty) => operators(effects),
        HirKind::Spawn(_) | HirKind::SpawnScope(_) => ListEffect::Change,
        HirKind::Lambda(lambda) => assigned_fields(&lambda.body),
        HirKind::Block(block) | HirKind::Loop(block) => assigned_fields(block),
        HirKind::If(_, then, otherwise) => {
            assigned_fields(then).max(otherwise.as_ref().map_or(ListEffect::None, assigned_fields))
        }
        HirKind::Match(_, arms) => arms
            .iter()
            .map(|arm| assigned_fields(&arm.body))
            .max()
            .unwrap_or(ListEffect::None),
        _ => ListEffect::None,
    }
}

fn function_effect(name: &str, effects: &Effects) -> ListEffect {
    if let Some(effect) = effects.functions.get(name) {
        return *effect;
    }
    if is_pure_builtin(name) || matches!(name, "Some" | "None" | "Ok" | "Err") {
        ListEffect::None
    } else {
        ListEffect::Change
    }
}

/// The variable that a path such as `a.b.c` starts from.
fn hir_root(e: &HirExpr) -> Option<&str> {
    match &e.kind {
        HirKind::Local(name) => Some(name),
        HirKind::Field(inner, _) | HirKind::Index(inner, _) => hir_root(inner),
        _ => None,
    }
}

/// What `body` can do to the list `iter` while a loop goes over it. The loop visits the elements that the list had
/// when it started.
pub fn hir_loop_effect(iter: &HirExpr, body: &HirBlock) -> ListEffect {
    if matches!(iter.kind, HirKind::List(_)) {
        return ListEffect::None;
    }
    // `for x in xs { xs = other }` releases the list, and `for x in b.items { b = other }` does with its owner.
    if hir_root(iter).is_some_and(|root| hir_assigns(body, root)) {
        return ListEffect::Change;
    }
    EFFECTS.with(|effects| block_effect(body, &effects.borrow()))
}

fn hir_assigns(block: &HirBlock, variable: &str) -> bool {
    let direct = |block: &HirBlock| hir_assigns_here(block, variable);
    direct(block)
        || hir_block_any(block, &|e| match &e.kind {
            HirKind::Lambda(lambda) => direct(&lambda.body),
            HirKind::Block(b) | HirKind::Loop(b) | HirKind::Spawn(b) | HirKind::SpawnScope(b) => {
                direct(b)
            }
            HirKind::If(_, then, otherwise) => {
                direct(then) || otherwise.as_ref().is_some_and(direct)
            }
            HirKind::Match(_, arms) => arms.iter().any(|arm| direct(&arm.body)),
            _ => false,
        })
}

fn hir_assigns_here(block: &HirBlock, variable: &str) -> bool {
    block.stmts.iter().any(|stmt| match stmt {
        HirStmt::Assign { name, .. } => name == variable,
        HirStmt::While { body, .. } | HirStmt::For { body, .. } => hir_assigns_here(body, variable),
        _ => false,
    })
}

/// The types that the checker gave to expressions, for the tree that does not hold them.
type Types<'a> = &'a dyn Fn(&Expr) -> Option<Ty>;

/// The same as `hir_loop_effect` for the tree without types, which has to assume more.
pub fn loop_effect(iter: &Expr, body: &Block) -> ListEffect {
    if matches!(iter.unlocated(), Expr::ListLiteral(_)) {
        return ListEffect::None;
    }
    if root(iter).is_some_and(|variable| assigns(body, variable)) {
        return ListEffect::Change;
    }
    typed_block_effect(body, &|_| None)
}

/// What running `block` can do.
pub fn typed_block_effect(block: &Block, types: Types) -> ListEffect {
    let inside = EFFECTS.with(|effects| {
        let effects = &*effects.borrow();
        worst(
            |pred| {
                block_any(block, pred);
            },
            &|e: &Expr| ast_effect(e, types, effects),
        )
    });
    inside.max(ast_assigned_fields(block, types))
}

fn value_of(arg: &Arg) -> &Expr {
    match arg {
        Arg::Positional(value) | Arg::Named(_, value) => value,
    }
}

/// What evaluating `e` can do.
pub fn expr_effect(e: &Expr, types: Types) -> ListEffect {
    EFFECTS.with(|effects| {
        let effects = &*effects.borrow();
        worst(
            |pred| {
                expr_any(e, pred);
            },
            &|e: &Expr| ast_effect(e, types, effects),
        )
    })
}

/// What `e` does once it has its operands: the function that it calls, or the ones that it passes to it.
pub fn own_effect(e: &Expr, types: Types) -> ListEffect {
    let lambdas = match e.unlocated() {
        Expr::Call(_, args) | Expr::GenericCall(_, _, args) => args
            .iter()
            .map(|arg| {
                let value = value_of(arg);
                match value.unlocated() {
                    Expr::Lambda(_, body) => typed_block_effect(body, types),
                    _ => ListEffect::None,
                }
            })
            .max()
            .unwrap_or(ListEffect::None),
        _ => ListEffect::None,
    };
    lambdas.max(EFFECTS.with(|effects| ast_effect(e, types, &effects.borrow())))
}

/// What `e` itself does, without the expressions inside it.
fn ast_effect(e: &Expr, types: Types, effects: &Effects) -> ListEffect {
    let fields = |block: &Block| ast_assigned_fields(block, types);
    let passed = |args: &[Arg]| {
        args.iter()
            .map(|arg| {
                let value = value_of(arg);
                match value.unlocated() {
                    Expr::Lambda(..) => ListEffect::None,
                    Expr::Ident(name) if effects.functions.contains_key(name) => {
                        function_effect(name, effects)
                    }
                    _ => match types(value) {
                        None | Some(Ty::Fn(..) | Ty::Unknown) => ListEffect::Change,
                        Some(_) => ListEffect::None,
                    },
                }
            })
            .max()
            .unwrap_or(ListEffect::None)
    };
    let plain = |e: &Expr| types(e).is_some_and(|ty| holds_no_list(&ty));
    match e {
        Expr::Call(callee, args) | Expr::GenericCall(callee, _, args) => match callee.unlocated() {
            Expr::Ident(name) if effects.shadowed.contains(name) => ListEffect::Change,
            Expr::Ident(name) => call_effect(name, passed(args), effects),
            Expr::FieldAccess(receiver, method) => {
                method_effect(types(receiver).as_ref(), method, passed(args), effects)
            }
            _ => ListEffect::Change,
        },
        Expr::Binary(_, a, b) if !plain(a) || !plain(b) => operators(effects),
        Expr::Unary(_, a) if !plain(a) => operators(effects),
        Expr::Spawn(_) | Expr::SpawnScope(_) => ListEffect::Change,
        Expr::Lambda(_, b) | Expr::Block(b) | Expr::Loop(b) => fields(b),
        Expr::If(_, then, otherwise) => {
            fields(then).max(otherwise.as_ref().map_or(ListEffect::None, fields))
        }
        Expr::Match(_, arms) => arms
            .iter()
            .map(|arm| fields(&arm.body))
            .max()
            .unwrap_or(ListEffect::None),
        _ => ListEffect::None,
    }
}

fn ast_assigned_fields(block: &Block, types: Types) -> ListEffect {
    block
        .stmts
        .iter()
        .map(|stmt| match &stmt.stmt {
            Stmt::FieldAssign { target, .. } => {
                types(target).map_or(ListEffect::Change, |ty| replaced(&ty))
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } => ast_assigned_fields(body, types),
            _ => ListEffect::None,
        })
        .max()
        .unwrap_or(ListEffect::None)
}

/// Whether `block` gives the variable `variable` another value.
pub fn assigns(block: &Block, variable: &str) -> bool {
    any_assigned(block, &|name| name == variable)
}

/// The variables that functions inside `block` give another value, whenever they run.
pub fn assigned_by_lambdas(block: &Block) -> HashSet<String> {
    let names = RefCell::new(HashSet::new());
    block_any(block, &|e| {
        if let Expr::Lambda(_, body) = e {
            any_assigned(body, &|name| {
                names.borrow_mut().insert(name.to_string());
                false
            });
        }
        false
    });
    names.into_inner()
}

fn any_assigned(block: &Block, pred: &dyn Fn(&str) -> bool) -> bool {
    let direct = |block: &Block| assigned_here(block, pred);
    direct(block)
        || block_any(block, &|e| match e {
            Expr::Lambda(_, b)
            | Expr::Block(b)
            | Expr::Loop(b)
            | Expr::Spawn(b)
            | Expr::SpawnScope(b) => direct(b),
            Expr::If(_, then, otherwise) => direct(then) || otherwise.as_ref().is_some_and(direct),
            Expr::Match(_, arms) => arms.iter().any(|arm| direct(&arm.body)),
            _ => false,
        })
}

fn root(e: &Expr) -> Option<&str> {
    match e.unlocated() {
        Expr::Ident(name) => Some(name),
        Expr::FieldAccess(inner, _) | Expr::Index(inner, _) => root(inner),
        _ => None,
    }
}

fn assigned_here(block: &Block, pred: &dyn Fn(&str) -> bool) -> bool {
    block.stmts.iter().any(|stmt| match &stmt.stmt {
        Stmt::Assign { name, .. } => pred(name),
        Stmt::While { body, .. } | Stmt::For { body, .. } => assigned_here(body, pred),
        _ => false,
    })
}

fn is_lazy(method: &str) -> bool {
    matches!(method, "unwrap_or" | "ok_or")
}

/// Whether `method` of an `Option` or a `Result` evaluates its argument only when there is no value.
pub fn is_lazy_method(receiver: &Ty, method: &str) -> bool {
    is_lazy(method)
        && matches!(receiver, Ty::Applied(name, _) if matches!(name.as_str(), "Option" | "Result"))
}

/// The same as `ordered_operands` for the typed tree.
pub fn ordered_hir_operands(e: &HirExpr) -> Vec<&HirExpr> {
    let mut all: Vec<&HirExpr> = match &e.kind {
        HirKind::Binary(BinOp::And | BinOp::Or, _, _) => Vec::new(),
        HirKind::Binary(_, a, b) | HirKind::Index(a, b) | HirKind::Within(a, b) => vec![a, b],
        HirKind::Approximately(a, b, c) => vec![a, b, c],
        HirKind::Range(a, _, b, step) => {
            let mut all: Vec<&HirExpr> = vec![a, b];
            all.extend(step.as_deref());
            all
        }
        HirKind::Call { callee, args, .. } => std::iter::once(callee.as_ref())
            .chain(args.iter().map(|arg| &arg.value))
            .collect(),
        // These evaluate their argument only when they need it.
        HirKind::MethodCall { recv, method, .. } if is_lazy_method(&recv.ty, method) => Vec::new(),
        HirKind::MethodCall { recv, args, .. } => std::iter::once(recv.as_ref())
            .chain(args.iter().map(|arg| &arg.value))
            .collect(),
        HirKind::List(items) | HirKind::Set(items) => items.iter().collect(),
        HirKind::Map(pairs) => pairs.iter().flat_map(|(k, v)| [k, v]).collect(),
        _ => Vec::new(),
    };
    all.retain(|operand| !is_hir_constant(operand));
    if all.len() < 2 || !all.iter().any(|operand| hir_has_effect(operand)) {
        return Vec::new();
    }
    all
}

/// Whether evaluating `e` earlier or later gives the same value and cannot fail.
pub fn is_hir_constant(e: &HirExpr) -> bool {
    match &e.kind {
        HirKind::Int(_)
        | HirKind::Sized(..)
        | HirKind::Float(_)
        | HirKind::Float32(_)
        | HirKind::Str(_)
        | HirKind::Char(_)
        | HirKind::Bool(_)
        | HirKind::Local(_)
        | HirKind::Global(_)
        | HirKind::Lambda(_)
        | HirKind::EmptyCollection(..) => true,
        HirKind::Unit(inner, _) | HirKind::Unary(_, inner) => is_hir_constant(inner),
        HirKind::List(items) | HirKind::Set(items) => items.iter().all(is_hir_constant),
        _ => false,
    }
}

fn hir_has_effect(e: &HirExpr) -> bool {
    let changes = |block: &HirBlock| !block.stmts.is_empty();
    hir_expr_any(e, &|inner| match &inner.kind {
        HirKind::Call { callee, .. } => {
            !matches!(&callee.kind, HirKind::Global(name) if is_pure_builtin(name))
        }
        HirKind::MethodCall { .. }
        | HirKind::Try(..)
        | HirKind::Block(_)
        | HirKind::Loop(_)
        | HirKind::Spawn(_)
        | HirKind::SpawnScope(_)
        | HirKind::Channel(..) => true,
        HirKind::If(_, then, otherwise) => changes(then) || otherwise.as_ref().is_some_and(changes),
        HirKind::Match(_, arms) => arms.iter().any(|arm| changes(&arm.body)),
        _ => false,
    })
}

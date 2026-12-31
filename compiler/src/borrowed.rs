//! Native-only rewrite that gives a borrowed value a name while its owner can change.
//!
//! Native code reads `b.items` without counting a reference: the record keeps the list alive. That is wrong when the
//! code that uses the value can replace the field, as in `show(b.items, b)` when `show` assigns `b.items`, in
//! `b.name + rename(b)`, or in `match h { Full(xs) => { h = Empty  print(xs) } }`. A variable has a reference of its
//! own, so this pass turns those into `{ held = b.items  show(held, b) }`. The interpreter has no such problem.
//!
//! The emitters that take the functions that the IR rejects lose some temporary values: the receiver of a method, or an
//! element of a Map or Set literal. In those functions each such value gets a name too, and is released with it.
//!
//! `order::record_effects` must have seen the program: it knows which functions can replace something.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use crate::ast::{Block, Expr, FunctionDecl, Item, LocatedStmt, MatchArm, Span, Stmt};
use crate::ast_scan::{block_any, expr_any};
use crate::order::{self, ListEffect};
use crate::rewrite::Rewrite;
use crate::typeck::TypedProgram;
use crate::types::Ty;

/// Functions, by file and position.
pub type Bodies = HashSet<(Option<String>, Span)>;

struct Pass<'a> {
    typed: &'a TypedProgram,
    /// Whether the temporary values of the current function need a name.
    in_lossy: Cell<bool>,
    /// The number of the last name given, to make each one unique.
    count: Cell<usize>,
    /// The largest number of a name of this kind that the program itself has.
    taken: Cell<usize>,
    /// The name of each operand that has one, by its address.
    held: RefCell<HashMap<usize, String>>,
    /// The variables that a lambda of the current function gives another value.
    assigned_by_lambdas: RefCell<HashSet<String>>,
}

const PREFIX: &str = "ostrin_held_";

/// How the names of the masks in `a[mask]` start: the AST emitter knows by them that the index gives a new array.
pub const MASK_PREFIX: &str = "ostrin_held_mask_";

/// The program with names for its borrowed values, or `None` when it needs none.
pub fn name_borrowed_values(
    items: &[Item],
    typed: &TypedProgram,
    lossy: &Bodies,
) -> Option<Vec<Item>> {
    let (named, taken) = name_from(0, items, typed, lossy);
    if named.is_none() || taken == 0 {
        return named;
    }
    // The program has names like these: go on after them.
    name_from(taken, items, typed, lossy).0
}

/// Whether a function of `bodies` has a temporary value that would be lost.
pub fn loses_values(items: &[Item], typed: &TypedProgram, bodies: &Bodies) -> bool {
    if bodies.is_empty() {
        return false;
    }
    let pass = Pass::new(0, typed);
    let loses = |f: &FunctionDecl| {
        bodies.contains(&(f.source_file.clone(), f.span))
            && block_any(&f.body, &|e| {
                order::operands(e)
                    .into_iter()
                    .enumerate()
                    .any(|(index, operand)| pass.is_lost(e, index, operand))
            })
    };
    items.iter().any(|item| match item {
        Item::Function(f) => loses(f),
        Item::Impl(im) => im.methods.iter().any(loses),
        _ => false,
    })
}

/// Gives names numbered after `first`, and tells the largest number that the names of the program use.
fn name_from(
    first: usize,
    items: &[Item],
    typed: &TypedProgram,
    lossy: &Bodies,
) -> (Option<Vec<Item>>, usize) {
    let pass = Pass::new(first, typed);
    let function = |f: &FunctionDecl| {
        f.params.iter().for_each(|param| pass.sees(&param.name));
        pass.in_lossy
            .set(lossy.contains(&(f.source_file.clone(), f.span)));
        FunctionDecl {
            body: pass.body(&f.body),
            ..f.clone()
        }
    };
    let items = items
        .iter()
        .map(|item| match item {
            Item::Function(f) => Item::Function(function(f)),
            Item::Impl(im) => Item::Impl(crate::ast::ImplDecl {
                methods: im.methods.iter().map(function).collect(),
                ..im.clone()
            }),
            Item::Trait(t) => {
                let mut copy = t.clone();
                pass.in_lossy.set(false);
                for (new, old) in copy.methods.iter_mut().zip(&t.methods) {
                    old.params.iter().for_each(|param| pass.sees(&param.name));
                    new.default_body = old.default_body.as_ref().map(|body| pass.body(body));
                }
                Item::Trait(copy)
            }
            other => other.clone(),
        })
        .collect();
    (
        (pass.count.get() > first).then_some(items),
        pass.taken.get(),
    )
}

fn address(e: &Expr) -> usize {
    e.unlocated() as *const Expr as usize
}

/// Whether `e` makes a value, and does not only read one that something else has.
fn is_new(e: &Expr) -> bool {
    match e.unlocated() {
        Expr::Call(..)
        | Expr::GenericCall(..)
        | Expr::Binary(..)
        | Expr::Unary(..)
        | Expr::ListLiteral(_)
        | Expr::SetLiteral(_)
        | Expr::MapLiteral(_)
        | Expr::EmptyCollection(..)
        | Expr::RecordLiteral(..)
        | Expr::GenericRecordLiteral(..)
        | Expr::If(..)
        | Expr::Match(..)
        | Expr::Block(_) => true,
        Expr::FieldAccess(inner, _) | Expr::Index(inner, _) => is_new(inner),
        _ => false,
    }
}

/// The variable that owns what `e` borrows: `b` in `b.items[0]`.
fn owner(e: &Expr) -> Option<&str> {
    match e.unlocated() {
        Expr::FieldAccess(inner, _) | Expr::Index(inner, _) | Expr::Try(inner, _) => {
            match inner.unlocated() {
                Expr::Ident(name) => Some(name),
                _ => owner(inner),
            }
        }
        _ => None,
    }
}

impl<'a> Pass<'a> {
    fn new(first: usize, typed: &'a TypedProgram) -> Self {
        Pass {
            typed,
            in_lossy: Cell::new(false),
            count: Cell::new(first),
            taken: Cell::new(0),
            held: RefCell::new(HashMap::new()),
            assigned_by_lambdas: RefCell::new(HashSet::new()),
        }
    }

    /// Whether `operand`, the one with that `index` in `e`, is a new value that only `e` has and does not release.
    fn is_lost(&self, e: &Expr, index: usize, operand: &Expr) -> bool {
        let of_literal = matches!(e, Expr::MapLiteral(_) | Expr::SetLiteral(_));
        let receives = index == 0
            && matches!(e, Expr::Call(callee, _) | Expr::GenericCall(callee, _, _)
                if matches!(callee.unlocated(), Expr::FieldAccess(..)));
        let masks = matches!(e, Expr::Index(..));
        // A method that is called through a `dyn` value, and any call with a `dyn` argument.
        let through_dyn = matches!(e, Expr::Call(..) | Expr::GenericCall(..))
            && matches!(self.ty(operand), Some(Ty::Dyn(_)))
            || index > 0
                && matches!(e, Expr::Call(callee, _)
                    if matches!(callee.unlocated(), Expr::FieldAccess(object, _)
                        if matches!(self.ty(object), Some(Ty::Dyn(_)))));
        // The operator of a record, and `-` or `not` of an array.
        let is_array = matches!(self.ty(operand), Some(Ty::Applied(name, _)) if name == "Array");
        let operates = matches!(e, Expr::Unary(..))
            || matches!(e, Expr::Binary(..))
                && !is_array
                && matches!(self.ty(operand), Some(Ty::Named(_) | Ty::Applied(..)));
        if !(of_literal || receives || masks || through_dyn || operates) || !is_new(operand) {
            return false;
        }
        match self.ty(operand) {
            Some(Ty::String) => of_literal || through_dyn,
            Some(Ty::Applied(name, _)) if through_dyn => name != "Task",
            Some(Ty::Applied(name, _)) => !matches!(name.as_str(), "Option" | "Result" | "Task"),
            Some(Ty::Named(name)) => !masks && name != "Rng",
            Some(Ty::List(_) | Ty::Map(..) | Ty::Set(_) | Ty::Dyn(_)) => true,
            _ => false,
        }
    }

    fn body(&self, body: &Block) -> Block {
        *self.assigned_by_lambdas.borrow_mut() = order::assigned_by_lambdas(body);
        self.block(body)
    }

    fn ty(&self, e: &Expr) -> Option<Ty> {
        self.typed
            .node_types
            .get(&(e as *const Expr as usize))
            .or_else(|| self.typed.node_types.get(&address(e)))
            .cloned()
    }

    /// Whether `e` reads, without a reference of its own, a value that can be freed.
    fn borrows(&self, e: &Expr) -> bool {
        owner(e).is_some() && self.can_be_freed(e)
    }

    fn can_be_freed(&self, e: &Expr) -> bool {
        self.ty(e).is_some_and(|ty| {
            !matches!(
                ty,
                Ty::Int
                    | Ty::Float
                    | Ty::Float32
                    | Ty::Sized(_)
                    | Ty::Bool
                    | Ty::Quantity(_)
                    | Ty::Void
                    | Ty::Unknown
            )
        })
    }

    fn name(&self) -> String {
        self.count.set(self.count.get() + 1);
        format!("{PREFIX}{}", self.count.get())
    }

    /// Notes a name of the program.
    fn sees(&self, name: &str) {
        let number = name
            .strip_prefix(MASK_PREFIX)
            .or_else(|| name.strip_prefix(PREFIX))
            .and_then(|n| n.parse::<u32>().ok());
        if let Some(number) = number {
            self.taken.set(self.taken.get().max(number as usize));
        }
    }

    fn bind(&self, name: &str, value: Expr) -> LocatedStmt {
        LocatedStmt {
            stmt: Stmt::Binding {
                mut_: true,
                name: name.to_string(),
                ty: None,
                value,
            },
            span: Span::default(),
        }
    }

    /// The operands of `e` that need a name, in order, or none.
    fn operands_to_hold<'e>(&self, e: &'e Expr) -> Vec<&'e Expr> {
        let types = |e: &Expr| self.ty(e);
        let operands = order::operands(e);
        let lost = operands
            .iter()
            .enumerate()
            .rposition(|(index, operand)| self.in_lossy.get() && self.is_lost(e, index, operand));
        if lost.is_none() && !operands.iter().any(|operand| self.borrows(operand)) {
            return Vec::new();
        }
        let mut later = order::own_effect(e, &types);
        let mut last = None;
        for (index, operand) in operands.iter().enumerate().rev() {
            if later >= ListEffect::Replace && self.borrows(operand) {
                last = last.or(Some(index));
            }
            later = later.max(order::expr_effect(operand, &types));
        }
        let Some(last) = last.max(lost) else {
            return Vec::new();
        };
        // What comes before keeps its turn.
        operands[..=last]
            .iter()
            .copied()
            .enumerate()
            .filter(|(index, operand)| {
                (!order::is_constant(operand) || lost.is_some() && self.is_lost(e, *index, operand))
                    && (lost.is_some() || expr_any(operand, &|e| matches!(e, Expr::Ident(_))))
                    && self
                        .ty(operand)
                        .is_some_and(|ty| !crate::types::ty_contains_unknown(&ty))
            })
            .map(|(_, operand)| operand)
            .collect()
    }

    fn match_needs_name(&self, scrutinee: &Expr, arms: &[MatchArm]) -> bool {
        if !self.can_be_freed(scrutinee) {
            return false;
        }
        // A variable holds what it has until it gets another value. A field can also change through its record.
        let (variable, lasts) = match (scrutinee.unlocated(), owner(scrutinee)) {
            (Expr::Ident(name), _) => (
                name.as_str(),
                !self.assigned_by_lambdas.borrow().contains(name),
            ),
            (_, Some(owner)) => (owner, false),
            _ => return false,
        };
        let types = |e: &Expr| self.ty(e);
        arms.iter().any(|arm| {
            order::assigns(&arm.body, variable)
                || !lasts
                    && (order::typed_block_effect(&arm.body, &types) >= ListEffect::Replace
                        || arm.guard.as_ref().is_some_and(|guard| {
                            order::expr_effect(guard, &types) >= ListEffect::Replace
                        }))
        })
    }

    /// `e` with its parts rewritten.
    fn node(&self, e: &Expr) -> Expr {
        match e {
            Expr::Ident(name) => self.sees(name),
            Expr::Lambda(params, _) => params.iter().for_each(|name| self.sees(name)),
            _ => {}
        }
        self.expr_parts(e)
    }
}

impl Rewrite for Pass<'_> {
    fn expr(&self, e: &Expr) -> Expr {
        if let Some(name) = self.held.borrow().get(&address(e)) {
            let name = Expr::Ident(name.clone());
            return match e {
                Expr::Located(_, range) => Expr::Located(Box::new(name), *range),
                _ => name,
            };
        }
        let relocate = |new: Expr| match e {
            Expr::Located(_, range) => Expr::Located(Box::new(new), *range),
            _ => new,
        };
        let inner = e.unlocated();
        let holds: Vec<&Expr> = match inner {
            Expr::Match(scrutinee, arms) if self.match_needs_name(scrutinee, arms) => {
                vec![scrutinee]
            }
            _ => self.operands_to_hold(inner),
        };
        if holds.is_empty() {
            return relocate(self.node(inner));
        }
        let mut stmts = Vec::new();
        let mut names = Vec::new();
        for operand in holds {
            let is_mask = matches!(inner, Expr::Index(..))
                && matches!(self.ty(operand), Some(Ty::Applied(name, _)) if name == "Array")
                && !std::ptr::eq(operand, order::operands(inner)[0]);
            let name = match is_mask {
                true => self.name().replacen(PREFIX, MASK_PREFIX, 1),
                false => self.name(),
            };
            stmts.push(self.bind(&name, self.expr(operand)));
            names.push((address(operand), name));
        }
        self.held.borrow_mut().extend(names);
        let tail = relocate(self.node(inner));
        relocate(Expr::Block(Block {
            stmts,
            tail: Some(Box::new(tail)),
        }))
    }

    fn stmt(&self, s: &Stmt) -> Stmt {
        if let Stmt::Binding { name, .. }
        | Stmt::Assign { name, .. }
        | Stmt::For { pattern: name, .. } = s
        {
            self.sees(name);
        }
        self.stmt_parts(s)
    }
}

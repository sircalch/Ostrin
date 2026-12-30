//! Native-only rewrite that gives a borrowed value a name while its owner can change.
//!
//! Native code reads `b.items` without counting a reference: the record keeps the list alive. That is wrong when the
//! code that uses the value can replace the field, as in `show(b.items, b)` when `show` assigns `b.items`, in
//! `b.name + rename(b)`, or in `match h { Full(xs) => { h = Empty  print(xs) } }`. A variable has a reference of its
//! own, so this pass turns those into `{ held = b.items  show(held, b) }`. The interpreter has no such problem.
//!
//! `order::record_effects` must have seen the program: it knows which functions can replace something.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use crate::ast::{Arg, Block, Expr, FunctionDecl, Item, LocatedStmt, MatchArm, Span, Stmt};
use crate::ast_scan::expr_any;
use crate::order::{self, ListEffect};
use crate::typeck::TypedProgram;
use crate::types::Ty;

struct Pass<'a> {
    typed: &'a TypedProgram,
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

/// The program with names for its borrowed values, or `None` when it needs none.
pub fn name_borrowed_values(items: &[Item], typed: &TypedProgram) -> Option<Vec<Item>> {
    let (named, taken) = name_from(0, items, typed);
    if named.is_none() || taken == 0 {
        return named;
    }
    // The program has names like these: go on after them.
    name_from(taken, items, typed).0
}

/// Gives names numbered after `first`, and tells the largest number that the names of the program use.
fn name_from(first: usize, items: &[Item], typed: &TypedProgram) -> (Option<Vec<Item>>, usize) {
    let pass = Pass {
        typed,
        count: Cell::new(first),
        taken: Cell::new(0),
        held: RefCell::new(HashMap::new()),
        assigned_by_lambdas: RefCell::new(HashSet::new()),
    };
    let function = |f: &FunctionDecl| {
        f.params.iter().for_each(|param| pass.sees(&param.name));
        FunctionDecl {
            body: pass.function(&f.body),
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
                for (new, old) in copy.methods.iter_mut().zip(&t.methods) {
                    old.params.iter().for_each(|param| pass.sees(&param.name));
                    new.default_body = old.default_body.as_ref().map(|body| pass.function(body));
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

impl Pass<'_> {
    fn function(&self, body: &Block) -> Block {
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
            .strip_prefix(PREFIX)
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
        if !operands.iter().any(|operand| self.borrows(operand)) {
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
        let Some(last) = last else {
            return Vec::new();
        };
        // What comes before keeps its turn.
        operands[..=last]
            .iter()
            .copied()
            .filter(|operand| {
                !order::is_constant(operand)
                    && expr_any(operand, &|e| matches!(e, Expr::Ident(_)))
                    && self
                        .ty(operand)
                        .is_some_and(|ty| !crate::types::ty_contains_unknown(&ty))
            })
            .collect()
    }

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
            let name = self.name();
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

    fn boxed(&self, e: &Expr) -> Box<Expr> {
        Box::new(self.expr(e))
    }

    fn all(&self, items: &[Expr]) -> Vec<Expr> {
        items.iter().map(|e| self.expr(e)).collect()
    }

    fn args(&self, args: &[Arg]) -> Vec<Arg> {
        args.iter()
            .map(|arg| match arg {
                Arg::Positional(e) => Arg::Positional(self.expr(e)),
                Arg::Named(name, e) => Arg::Named(name.clone(), self.expr(e)),
            })
            .collect()
    }

    fn fields(&self, fields: &[(String, Expr)]) -> Vec<(String, Expr)> {
        fields
            .iter()
            .map(|(name, e)| (name.clone(), self.expr(e)))
            .collect()
    }

    fn block(&self, block: &Block) -> Block {
        Block {
            stmts: block
                .stmts
                .iter()
                .map(|s| LocatedStmt {
                    stmt: self.stmt(&s.stmt),
                    span: s.span,
                })
                .collect(),
            tail: block.tail.as_deref().map(|e| self.boxed(e)),
        }
    }

    fn stmt(&self, s: &Stmt) -> Stmt {
        if let Stmt::Binding { name, .. }
        | Stmt::Assign { name, .. }
        | Stmt::For { pattern: name, .. } = s
        {
            self.sees(name);
        }
        match s {
            Stmt::Binding {
                mut_,
                name,
                ty,
                value,
            } => Stmt::Binding {
                mut_: *mut_,
                name: name.clone(),
                ty: ty.clone(),
                value: self.expr(value),
            },
            Stmt::Assign { name, value } => Stmt::Assign {
                name: name.clone(),
                value: self.expr(value),
            },
            Stmt::Return(value) => Stmt::Return(value.as_ref().map(|e| self.expr(e))),
            Stmt::Break(value) => Stmt::Break(value.as_ref().map(|e| self.expr(e))),
            Stmt::Continue => Stmt::Continue,
            Stmt::For {
                pattern,
                iter,
                body,
            } => Stmt::For {
                pattern: pattern.clone(),
                iter: self.expr(iter),
                body: self.block(body),
            },
            Stmt::While { cond, body } => Stmt::While {
                cond: self.expr(cond),
                body: self.block(body),
            },
            Stmt::FieldAssign { target, value } => Stmt::FieldAssign {
                target: self.expr(target),
                value: self.expr(value),
            },
            Stmt::Expr(e) => Stmt::Expr(self.expr(e)),
        }
    }

    /// `e` with its parts rewritten.
    fn node(&self, e: &Expr) -> Expr {
        match e {
            Expr::Ident(name) => self.sees(name),
            Expr::Lambda(params, _) => params.iter().for_each(|name| self.sees(name)),
            _ => {}
        }
        match e {
            Expr::Located(inner, range) => Expr::Located(self.boxed(inner), *range),
            Expr::UnitLiteral(inner, unit) => Expr::UnitLiteral(self.boxed(inner), unit.clone()),
            Expr::Unary(op, inner) => Expr::Unary(*op, self.boxed(inner)),
            Expr::Binary(op, a, b) => Expr::Binary(*op, self.boxed(a), self.boxed(b)),
            Expr::Range(a, kind, b, step) => Expr::Range(
                self.boxed(a),
                *kind,
                self.boxed(b),
                step.as_deref().map(|e| self.boxed(e)),
            ),
            Expr::Call(callee, args) => Expr::Call(self.boxed(callee), self.args(args)),
            Expr::GenericCall(callee, types, args) => {
                Expr::GenericCall(self.boxed(callee), types.clone(), self.args(args))
            }
            Expr::FieldAccess(inner, field) => Expr::FieldAccess(self.boxed(inner), field.clone()),
            Expr::Index(a, b) => Expr::Index(self.boxed(a), self.boxed(b)),
            Expr::If(cond, then, otherwise) => Expr::If(
                self.boxed(cond),
                self.block(then),
                otherwise.as_ref().map(|b| self.block(b)),
            ),
            Expr::Block(b) => Expr::Block(self.block(b)),
            Expr::Loop(b) => Expr::Loop(self.block(b)),
            Expr::Spawn(b) => Expr::Spawn(self.block(b)),
            Expr::SpawnScope(b) => Expr::SpawnScope(self.block(b)),
            Expr::Lambda(params, body) => Expr::Lambda(params.clone(), self.block(body)),
            Expr::ListLiteral(items) => Expr::ListLiteral(self.all(items)),
            Expr::SetLiteral(items) => Expr::SetLiteral(self.all(items)),
            Expr::MapLiteral(pairs) => Expr::MapLiteral(
                pairs
                    .iter()
                    .map(|(k, v)| (self.expr(k), self.expr(v)))
                    .collect(),
            ),
            Expr::Try(inner, handler) => {
                Expr::Try(self.boxed(inner), handler.as_deref().map(|e| self.boxed(e)))
            }
            Expr::Within(a, b) => Expr::Within(self.boxed(a), self.boxed(b)),
            Expr::Approximately(a, b, c) => {
                Expr::Approximately(self.boxed(a), self.boxed(b), self.boxed(c))
            }
            Expr::As(a, b) => Expr::As(self.boxed(a), b.clone()),
            Expr::RecordLiteral(name, fields) => {
                Expr::RecordLiteral(name.clone(), self.fields(fields))
            }
            Expr::GenericRecordLiteral(name, types, fields) => {
                Expr::GenericRecordLiteral(name.clone(), types.clone(), self.fields(fields))
            }
            Expr::Match(scrutinee, arms) => Expr::Match(
                self.boxed(scrutinee),
                arms.iter()
                    .map(|arm| MatchArm {
                        pattern: arm.pattern.clone(),
                        guard: arm.guard.as_ref().map(|e| self.expr(e)),
                        body: self.block(&arm.body),
                    })
                    .collect(),
            ),
            Expr::Channel(ty, capacity) => {
                Expr::Channel(ty.clone(), capacity.as_deref().map(|e| self.boxed(e)))
            }
            Expr::IntLiteral(_)
            | Expr::SizedIntLiteral(..)
            | Expr::FloatLiteral(_)
            | Expr::Float32Literal(_)
            | Expr::StringLiteral(_)
            | Expr::CharLiteral(_)
            | Expr::BoolLiteral(_)
            | Expr::Ident(_)
            | Expr::EmptyCollection(..) => e.clone(),
        }
    }
}

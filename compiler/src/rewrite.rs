//! Copies of a tree with some of its parts replaced. A pass overrides `expr`, `stmt` or `block` for what it changes and
//! calls the matching `..._parts` for the rest.

use crate::ast::{Arg, Block, Expr, FunctionDecl, ImplDecl, Item, LocatedStmt, MatchArm, Stmt};

pub trait Rewrite {
    fn expr(&self, e: &Expr) -> Expr {
        self.expr_parts(e)
    }

    fn stmt(&self, s: &Stmt) -> Stmt {
        self.stmt_parts(s)
    }

    fn function(&self, f: &FunctionDecl) -> FunctionDecl {
        FunctionDecl {
            body: self.block(&f.body),
            ..f.clone()
        }
    }

    /// The program with the body of every function, method and default method rewritten.
    fn items(&self, items: &[Item]) -> Vec<Item> {
        items
            .iter()
            .map(|item| match item {
                Item::Function(f) => Item::Function(self.function(f)),
                Item::Impl(im) => Item::Impl(ImplDecl {
                    methods: im.methods.iter().map(|m| self.function(m)).collect(),
                    ..im.clone()
                }),
                Item::Trait(t) => {
                    let mut copy = t.clone();
                    for (new, old) in copy.methods.iter_mut().zip(&t.methods) {
                        new.default_body = old.default_body.as_ref().map(|body| self.block(body));
                    }
                    Item::Trait(copy)
                }
                other => other.clone(),
            })
            .collect()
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
        self.block_parts(block)
    }

    fn block_parts(&self, block: &Block) -> Block {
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

    /// `s` with its parts rewritten.
    fn stmt_parts(&self, s: &Stmt) -> Stmt {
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
    fn expr_parts(&self, e: &Expr) -> Expr {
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

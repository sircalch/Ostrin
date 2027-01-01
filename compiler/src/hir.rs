//! HIR: a typed tree, one per function, built from the AST plus what the type
//! checker learned (`TypedProgram`). Every node carries its type. It is the
//! first stage of the migration described in `docs/design/20-hir-y-ir.md`:
//! backends will consume this instead of re-inferring types from the AST.
//!
//! This module currently *builds*, *verifies* and *prints* the HIR
//! (`ostrinc --hir`); the native backend is being moved onto it in steps.
//! Fields no consumer reads yet are part of the contract, hence `dead_code` is allowed.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use crate::ast::*;
use crate::effects::{EffectKind, EffectSignature, EffectVariableSubstitution};
use crate::typeck::{CallSubst, ExprKey, TypedProgram};
use crate::types::{dim_mul, dim_pow, Dimension, Ty};

#[derive(Debug, Clone)]
pub struct HirProgram {
    pub functions: Vec<HirFunction>,
    /// Parameter count of every user function and every enum variant constructor: after
    /// lowering, a call to one of these carries exactly this many positional arguments.
    pub arities: std::collections::HashMap<String, usize>,
    /// Receiver pattern and element type for each user-defined `Iterator<T>` impl.
    /// Generic receiver patterns are specialized at the IR boundary.
    pub iterator_items: HashMap<String, IteratorInfo>,
    /// Source record declarations, retained for IR pattern lowering. Field
    /// types use `Ty::Named` for generic parameters and are instantiated when
    /// the IR sees a concrete `Record<Args>` type.
    pub record_fields: HashMap<String, Vec<(String, Ty)>>,
    pub type_generics: HashMap<String, Vec<String>>,
    /// Fields of each source enum variant in declaration order.  The IR keeps
    /// positional enum bindings indexed by constructor and field position so
    /// the C emitter can map them to its `f0`, `f1`, ... union members while
    /// retaining their checker types.
    pub enum_variants: HashMap<(String, String), Vec<(Option<String>, Ty)>>,
}

#[derive(Debug, Clone)]
pub struct IteratorInfo {
    pub receiver_args: Vec<Ty>,
    pub element: Ty,
}

#[derive(Debug, Clone)]
pub struct HirFunction {
    /// `name`, or `Type.name` for a method (`Trait.name` for a trait's default body).
    pub name: String,
    pub generics: Vec<String>,
    pub params: Vec<(String, Ty)>,
    pub ret: Ty,
    pub body: HirBlock,
    pub source_file: Option<String>,
    /// Name used by the source inventory (short method name for impl methods).
    pub effect_source_key: String,
    /// First-class internal effect-bearing signature, including symbolic variables.
    pub effect_signature: EffectSignature,
    /// Proven local substitutions from callee callback variables to caller variables.
    pub effect_variable_substitutions: BTreeSet<EffectVariableSubstitution>,
    /// Calls resolved to local functions during conservative effect analysis.
    /// Kept separately from the row so the HIR verifier can check propagation.
    pub effect_calls: BTreeSet<String>,
    /// Calls through function-valued parameters/local bindings. Current function
    /// types have no effect row, so a caller cannot claim these are closed.
    pub indirect_effect_calls: BTreeSet<String>,
    /// Resolved callback parameters at local callsites, keyed by callee effect
    /// source key. Their open callback markers are substituted by the caller's
    /// actual function value and must not be blindly inherited.
    pub closed_callback_calls: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Clone)]
pub struct HirLambda {
    pub params: Vec<String>,
    /// Parameter and captured-variable types used to validate the lambda's
    /// symbolic effect variables at the HIR boundary.
    pub effect_params: Vec<(String, Ty)>,
    pub body: HirBlock,
    pub effect_source_key: String,
    pub effect_signature: EffectSignature,
    pub effect_variable_substitutions: BTreeSet<EffectVariableSubstitution>,
    pub effect_calls: BTreeSet<String>,
    pub indirect_effect_calls: BTreeSet<String>,
    pub closed_callback_calls: BTreeMap<String, BTreeSet<String>>,
}

/// Gives impl methods a collision-free HIR name when a generic record/enum
/// has more than one concrete or trait implementation with the same method
/// spelling. Plain non-generic impls retain the historical `Type.method`
/// name used by editor output and the native backend.
pub fn impl_method_name(im: &ImplDecl, method: &str) -> String {
    if im.generics.is_empty() && im.type_args.is_empty() {
        format!("{}.{}", im.type_name, method)
    } else {
        format!(
            "{}::{}::{}@{}:{}",
            im.type_name,
            im.trait_name.as_deref().unwrap_or("inherent"),
            method,
            im.span.line,
            im.span.col
        )
    }
}

/// Resolve a declaration type after replacing the trait/inherent-method
/// placeholder `Self` with the concrete implementation owner. Type checking
/// already performs this substitution on its checked copy; HIR must repeat it
/// because it lowers the original AST declaration so node identities remain
/// stable for diagnostics and differential checks.
fn resolve_declared_type(ty: &Type, owner: Option<&Type>) -> Ty {
    let Some(owner) = owner else {
        return crate::typeck::resolve_type(ty);
    };
    let mut rewritten = ty.clone();
    replace_self_type(&mut rewritten, owner);
    crate::typeck::resolve_type(&rewritten)
}

fn replace_self_type(ty: &mut Type, owner: &Type) {
    match ty {
        Type::Named(name, args) if name == "Self" && args.is_empty() => {
            *ty = owner.clone();
        }
        Type::Named(_, args) => {
            for arg in args {
                replace_self_type(arg, owner);
            }
        }
        Type::Mul(left, right) | Type::Div(left, right) => {
            replace_self_type(left, owner);
            replace_self_type(right, owner);
        }
        Type::Pow(base, _) => replace_self_type(base, owner),
        Type::Fn(params, ret) => {
            for param in params {
                replace_self_type(param, owner);
            }
            replace_self_type(ret, owner);
        }
        Type::Dyn(_) => {}
    }
}

#[derive(Debug, Clone)]
pub struct HirBlock {
    pub stmts: Vec<HirStmt>,
    pub tail: Option<Box<HirExpr>>,
}

#[derive(Debug, Clone)]
pub enum HirStmt {
    Let {
        name: String,
        mutable: bool,
        declared: Option<Type>,
        value: HirExpr,
    },
    Assign {
        name: String,
        value: HirExpr,
    },
    FieldAssign {
        target: HirExpr,
        value: HirExpr,
    },
    Return(Option<HirExpr>),
    Break(Option<HirExpr>),
    Continue,
    While {
        cond: HirExpr,
        body: HirBlock,
    },
    For {
        var: String,
        iter: HirExpr,
        body: HirBlock,
    },
    Expr(HirExpr),
}

#[derive(Debug, Clone)]
pub struct HirExpr {
    pub ty: Ty,
    pub kind: HirKind,
}

#[derive(Debug, Clone)]
pub struct HirArg {
    pub name: Option<String>,
    pub value: HirExpr,
}

#[derive(Debug, Clone)]
pub struct HirArm {
    pub pattern: Pattern,
    pub guard: Option<HirExpr>,
    pub body: HirBlock,
}

#[derive(Debug, Clone)]
pub enum HirKind {
    Int(i64),
    Sized(i128, IntKind),
    Float(f64),
    Float32(f32),
    Str(String),
    Char(char),
    Bool(bool),
    Unit(Box<HirExpr>, String),
    Local(String),
    Global(String),
    Unary(UnaryOp, Box<HirExpr>),
    Binary(BinOp, Box<HirExpr>, Box<HirExpr>),
    Range(Box<HirExpr>, RangeKind, Box<HirExpr>, Option<Box<HirExpr>>),
    Call {
        callee: Box<HirExpr>,
        args: Vec<HirArg>,
        type_args: Vec<Type>,
        subst: Option<CallSubst>,
    },
    /// `recv.method(args)`: resolved to a concrete impl/vtable slot by later stages.
    MethodCall {
        recv: Box<HirExpr>,
        method: String,
        args: Vec<HirArg>,
        type_args: Vec<Type>,
        subst: Option<CallSubst>,
    },
    Field(Box<HirExpr>, String),
    Index(Box<HirExpr>, Box<HirExpr>),
    If(Box<HirExpr>, HirBlock, Option<HirBlock>),
    Block(HirBlock),
    Lambda(HirLambda),
    List(Vec<HirExpr>),
    Set(Vec<HirExpr>),
    Map(Vec<(HirExpr, HirExpr)>),
    EmptyCollection(String, Vec<Type>),
    Try(Box<HirExpr>, Option<Box<HirExpr>>),
    Within(Box<HirExpr>, Box<HirExpr>),
    Approximately(Box<HirExpr>, Box<HirExpr>, Box<HirExpr>),
    As(Box<HirExpr>, String),
    /// A checker-approved concrete-to-dyn conversion. Keeping the target
    /// trait explicit prevents native backends from guessing coercions.
    DynCoerce(Box<HirExpr>),
    Loop(HirBlock),
    Record {
        name: String,
        type_args: Vec<Type>,
        fields: Vec<(String, HirExpr)>,
    },
    Match(Box<HirExpr>, Vec<HirArm>),
    Spawn(HirBlock),
    SpawnScope(HirBlock),
    Channel(Type, Option<Box<HirExpr>>),
}

/// The declarations calls are resolved against (to normalize named/default arguments).
struct Signatures<'a> {
    functions: std::collections::HashMap<&'a str, &'a FunctionDecl>,
    methods: std::collections::HashMap<(&'a str, &'a str), &'a FunctionDecl>,
    /// Variant name -> its field names, in declaration order.
    variants: std::collections::HashMap<&'a str, Vec<Option<String>>>,
}

struct Lowerer<'a, 'e> {
    typed: &'a TypedProgram,
    signatures: &'a Signatures<'a>,
    effect_report: &'e crate::effects::EffectReport,
    effect_source_key: String,
    file: Option<String>,
    /// Innermost-last stack of local names, to tell `Local` from `Global`.
    scopes: Vec<HashSet<String>>,
    /// Known types of locals (parameters, bindings), used when the checker recorded none for a use.
    local_types: std::collections::HashMap<String, Ty>,
}

impl<'a, 'e> Lowerer<'a, 'e> {
    fn ty_of(&self, expr: &Expr) -> Ty {
        self.typed
            .node_types
            .get(&(expr as *const Expr as usize))
            .cloned()
            .unwrap_or(Ty::Unknown)
    }

    fn argument_expr(&mut self, expr: &Expr) -> HirExpr {
        let value = self.expr(expr);
        let expected = std::iter::successors(Some(expr), |node| match node {
            Expr::Located(inner, _) => Some(inner.as_ref()),
            _ => None,
        })
        .find_map(|node| {
            self.typed
                .expected_types_by_node
                .get(&(node as *const Expr as usize))
        });
        match expected {
            Some(target @ Ty::Dyn(_)) => Self::coerce_dyn(value, target.clone()),
            _ => value,
        }
    }

    fn coerce_dyn(value: HirExpr, target: Ty) -> HirExpr {
        if value.ty == target {
            value
        } else {
            HirExpr {
                ty: target,
                kind: HirKind::DynCoerce(Box::new(value)),
            }
        }
    }

    fn declare(&mut self, name: &str) {
        self.scopes
            .last_mut()
            .expect("a scope is always open")
            .insert(name.to_string());
    }

    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.contains(name))
    }

    fn block(&mut self, block: &Block) -> HirBlock {
        self.scopes.push(HashSet::new());
        let stmts = block.stmts.iter().map(|s| self.stmt(&s.stmt)).collect();
        let tail = block.tail.as_ref().map(|e| Box::new(self.expr(e)));
        self.scopes.pop();
        HirBlock { stmts, tail }
    }

    fn stmt(&mut self, stmt: &Stmt) -> HirStmt {
        match stmt {
            Stmt::Binding {
                mut_,
                name,
                ty,
                value,
            } => {
                let value = self.expr(value);
                self.declare(name);
                let bound = match ty {
                    Some(declared) => crate::typeck::resolve_type(declared),
                    None => value.ty.clone(),
                };
                self.local_types.insert(name.clone(), bound);
                let value = match ty {
                    Some(declared) => {
                        let expected = crate::typeck::resolve_type(declared);
                        if matches!(expected, Ty::Dyn(_)) {
                            Self::coerce_dyn(value, expected)
                        } else {
                            value
                        }
                    }
                    None => value,
                };
                HirStmt::Let {
                    name: name.clone(),
                    mutable: *mut_,
                    declared: ty.clone(),
                    value,
                }
            }
            Stmt::Assign { name, value } => {
                let value = self.expr(value);
                // `x = v` without a prior binding introduces one (there is no `let`).
                if !self.is_local(name) {
                    self.declare(name);
                    self.local_types.insert(name.clone(), value.ty.clone());
                }
                HirStmt::Assign {
                    name: name.clone(),
                    value,
                }
            }
            Stmt::FieldAssign { target, value } => {
                let target = self.expr(target);
                let value = self.expr(value);
                let value = if matches!(target.ty, Ty::Dyn(_)) {
                    Self::coerce_dyn(value, target.ty.clone())
                } else {
                    value
                };
                HirStmt::FieldAssign { target, value }
            }
            Stmt::Return(value) => HirStmt::Return(value.as_ref().map(|e| self.expr(e))),
            Stmt::Break(value) => HirStmt::Break(value.as_ref().map(|e| self.expr(e))),
            Stmt::Continue => HirStmt::Continue,
            Stmt::While { cond, body } => HirStmt::While {
                cond: self.expr(cond),
                body: self.block(body),
            },
            Stmt::For {
                pattern,
                iter,
                body,
            } => {
                let iter = self.expr(iter);
                self.scopes.push(HashSet::new());
                self.declare(pattern);
                let body = self.block(body);
                self.scopes.pop();
                HirStmt::For {
                    var: pattern.clone(),
                    iter,
                    body,
                }
            }
            Stmt::Expr(e) => HirStmt::Expr(self.expr(e)),
        }
    }

    fn args(&mut self, args: &[Arg]) -> Vec<HirArg> {
        args.iter()
            .map(|a| match a {
                Arg::Positional(e) => HirArg {
                    name: None,
                    value: self.argument_expr(e),
                },
                Arg::Named(n, e) => HirArg {
                    name: Some(n.clone()),
                    value: self.argument_expr(e),
                },
            })
            .collect()
    }

    fn bind_pattern(&mut self, pattern: &Pattern) {
        match pattern {
            // `Leaf => ...` tests for a variant: inside the arm, `Leaf` is still the variant.
            Pattern::Ident(name)
                if name == "None"
                    || self
                        .signatures
                        .variants
                        .get(name.as_str())
                        .is_some_and(Vec::is_empty) => {}
            Pattern::Ident(name) => self.declare(name),
            Pattern::Variant(_, fields) => {
                for (_, sub) in fields {
                    self.bind_pattern(sub);
                }
            }
            Pattern::Wildcard | Pattern::Literal(_) | Pattern::Range(..) => {}
        }
    }

    fn expr(&mut self, expr: &Expr) -> HirExpr {
        self.expr_keyed(expr, None)
    }

    /// `key` is the source key of the nearest enclosing `Located`, used to find
    /// a call's resolved generic arguments.
    fn expr_keyed(&mut self, expr: &Expr, key: Option<ExprKey>) -> HirExpr {
        let ty = self.ty_of(expr);
        let kind = match expr {
            Expr::Located(inner, range) => {
                let key = ExprKey {
                    file: self.file.clone(),
                    start: range.start,
                    end: range.end,
                };
                let mut lowered = self.expr_keyed(inner, Some(key));
                // The wrapper's own recorded type wins when the inner node has none.
                if lowered.ty == Ty::Unknown {
                    lowered.ty = ty;
                }
                return lowered;
            }
            Expr::IntLiteral(n) => HirKind::Int(*n),
            Expr::SizedIntLiteral(n, k) => HirKind::Sized(*n, *k),
            Expr::FloatLiteral(f) => HirKind::Float(*f),
            Expr::Float32Literal(f) => HirKind::Float32(*f),
            Expr::StringLiteral(s) => HirKind::Str(s.clone()),
            Expr::CharLiteral(c) => HirKind::Char(*c),
            Expr::BoolLiteral(b) => HirKind::Bool(*b),
            Expr::UnitLiteral(n, u) => HirKind::Unit(Box::new(self.expr(n)), u.clone()),
            Expr::Ident(name) => {
                if self.is_local(name) {
                    // The checker sometimes records nothing for a use (`self`); fall back to the binding's type.
                    if ty == Ty::Unknown {
                        if let Some(known) = self.local_types.get(name) {
                            return HirExpr {
                                ty: known.clone(),
                                kind: HirKind::Local(name.clone()),
                            };
                        }
                    }
                    HirKind::Local(name.clone())
                } else {
                    HirKind::Global(name.clone())
                }
            }
            Expr::Unary(op, e) => HirKind::Unary(*op, Box::new(self.expr(e))),
            Expr::Binary(op, l, r) => {
                HirKind::Binary(*op, Box::new(self.expr(l)), Box::new(self.expr(r)))
            }
            Expr::Range(a, kind, b, step) => HirKind::Range(
                Box::new(self.expr(a)),
                *kind,
                Box::new(self.expr(b)),
                step.as_ref().map(|s| Box::new(self.expr(s))),
            ),
            Expr::Call(callee, args) => {
                self.call(callee, &[], args, key, &ty, expr as *const Expr as usize)
            }
            Expr::GenericCall(callee, type_args, args) => self.call(
                callee,
                type_args,
                args,
                key,
                &ty,
                expr as *const Expr as usize,
            ),
            Expr::FieldAccess(obj, field) => {
                HirKind::Field(Box::new(self.expr(obj)), field.clone())
            }
            Expr::Index(obj, idx) => {
                HirKind::Index(Box::new(self.expr(obj)), Box::new(self.expr(idx)))
            }
            Expr::If(cond, then_b, else_b) => HirKind::If(
                Box::new(self.expr(cond)),
                self.block(then_b),
                else_b.as_ref().map(|b| self.block(b)),
            ),
            Expr::Block(b) => HirKind::Block(self.block(b)),
            Expr::Lambda(params, body) => {
                let position = key.as_ref().map(|key| key.start);
                let effect_source_key = format!(
                    "{}::<lambda@{}:{}>",
                    self.effect_source_key,
                    position.map_or(0, |position| position.line),
                    position.map_or(0, |position| position.col)
                );
                let previous_source_key =
                    std::mem::replace(&mut self.effect_source_key, effect_source_key.clone());
                self.scopes.push(params.iter().cloned().collect());
                let body = self.block(body);
                self.scopes.pop();
                self.effect_source_key = previous_source_key;
                let effect_report = self.effect_report;
                let effect_signature = effect_report
                    .function_effect_signatures
                    .get(&effect_source_key)
                    .cloned()
                    .unwrap_or_default();
                let mut effect_params = match &ty {
                    Ty::Fn(param_types, _) => params
                        .iter()
                        .cloned()
                        .zip(param_types.iter().cloned())
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                };
                for variable in &effect_signature.variables {
                    if effect_params.iter().any(|(name, _)| name == variable) {
                        continue;
                    }
                    if let Some(ty @ Ty::Fn(..)) = self.local_types.get(variable) {
                        effect_params.push((variable.clone(), ty.clone()));
                    }
                }
                HirKind::Lambda(HirLambda {
                    params: params.clone(),
                    effect_params,
                    body,
                    effect_source_key: effect_source_key.clone(),
                    effect_signature,
                    effect_variable_substitutions: effect_report
                        .effect_variable_substitutions
                        .get(&effect_source_key)
                        .cloned()
                        .unwrap_or_default(),
                    effect_calls: effect_report
                        .resolved_function_calls
                        .get(&effect_source_key)
                        .cloned()
                        .unwrap_or_default(),
                    indirect_effect_calls: effect_report
                        .indirect_calls
                        .get(&effect_source_key)
                        .cloned()
                        .unwrap_or_default(),
                    closed_callback_calls: effect_report
                        .closed_callback_parameters
                        .get(&effect_source_key)
                        .cloned()
                        .unwrap_or_default(),
                })
            }
            Expr::ListLiteral(items) => HirKind::List(items.iter().map(|e| self.expr(e)).collect()),
            Expr::SetLiteral(items) => HirKind::Set(items.iter().map(|e| self.expr(e)).collect()),
            Expr::MapLiteral(pairs) => HirKind::Map(
                pairs
                    .iter()
                    .map(|(k, v)| (self.expr(k), self.expr(v)))
                    .collect(),
            ),
            Expr::EmptyCollection(name, types) => {
                HirKind::EmptyCollection(name.clone(), types.clone())
            }
            Expr::Try(e, handler) => HirKind::Try(
                Box::new(self.expr(e)),
                handler.as_ref().map(|h| Box::new(self.expr(h))),
            ),
            Expr::Within(a, b) => HirKind::Within(Box::new(self.expr(a)), Box::new(self.expr(b))),
            Expr::Approximately(a, b, t) => HirKind::Approximately(
                Box::new(self.expr(a)),
                Box::new(self.expr(b)),
                Box::new(self.expr(t)),
            ),
            Expr::As(e, target) => {
                let name = match target.unlocated() {
                    Expr::Ident(n) => n.clone(),
                    _ => "?".to_string(),
                };
                HirKind::As(Box::new(self.expr(e)), name)
            }
            Expr::Loop(b) => HirKind::Loop(self.block(b)),
            Expr::RecordLiteral(name, fields) => HirKind::Record {
                name: name.clone(),
                type_args: Vec::new(),
                fields: fields
                    .iter()
                    .map(|(n, e)| (n.clone(), self.argument_expr(e)))
                    .collect(),
            },
            Expr::GenericRecordLiteral(name, type_args, fields) => HirKind::Record {
                name: name.clone(),
                type_args: type_args.clone(),
                fields: fields
                    .iter()
                    .map(|(n, e)| (n.clone(), self.argument_expr(e)))
                    .collect(),
            },
            Expr::Match(scrutinee, arms) => {
                let scrutinee = Box::new(self.expr(scrutinee));
                let arms = arms
                    .iter()
                    .map(|arm| {
                        self.scopes.push(HashSet::new());
                        self.bind_pattern(&arm.pattern);
                        let guard = arm.guard.as_ref().map(|g| self.expr(g));
                        let body = self.block(&arm.body);
                        self.scopes.pop();
                        HirArm {
                            pattern: arm.pattern.clone(),
                            guard,
                            body,
                        }
                    })
                    .collect();
                HirKind::Match(scrutinee, arms)
            }
            Expr::Spawn(b) => HirKind::Spawn(self.block(b)),
            Expr::SpawnScope(b) => HirKind::SpawnScope(self.block(b)),
            Expr::Channel(ty, cap) => {
                HirKind::Channel(ty.clone(), cap.as_ref().map(|c| Box::new(self.expr(c))))
            }
        };
        HirExpr { ty, kind }
    }

    /// Reorders `args` into `params` order, filling omitted ones from their defaults (lowered here,
    /// at the call site, like the interpreter evaluates them). Leaves the call untouched when an
    /// argument can't be matched, so the verifier reports it.
    fn normalize(&mut self, params: &[Param], args: Vec<HirArg>) -> Vec<HirArg> {
        let original = args.clone();
        let named: Vec<(Option<String>, HirExpr)> =
            args.into_iter().map(|a| (a.name, a.value)).collect();
        // A default is typed where it is declared; when that node's type isn't
        // recorded (a method checked through a copy of its declaration), the
        // parameter's declared type stands in.
        match arrange_arguments(params, named, |p| {
            let mut lowered =
                self.expr(p.default.as_ref().expect("called for defaulted parameters"));
            if lowered.ty == Ty::Unknown {
                let declared = crate::typeck::resolve_type(&p.ty);
                if !crate::types::ty_contains_unknown(&declared)
                    && !matches!(declared, Ty::Generic(_) | Ty::Named(_))
                {
                    lowered.ty = declared;
                }
            }
            lowered
        }) {
            Ok(list) => list
                .into_iter()
                .map(|value| HirArg { name: None, value })
                .collect(),
            Err(_) => original,
        }
    }

    fn call(
        &mut self,
        callee: &Expr,
        type_args: &[Type],
        args: &[Arg],
        key: Option<ExprKey>,
        result: &Ty,
        node: usize,
    ) -> HirKind {
        let subst = self
            .typed
            .call_substs_by_node
            .get(&node)
            .cloned()
            .or_else(|| key.and_then(|k| self.typed.call_substs.get(&k).cloned()));
        let type_args = type_args.to_vec();
        // `recv.method(args)` is a method call, not a call of a field value.
        if let Expr::FieldAccess(recv, method) = callee.unlocated() {
            let recv = self.expr(recv);
            let mut args = self.args(args);
            let owner = crate::typeck::type_parts_for_impl_matching(&recv.ty).map(|(n, _)| n);
            if let Some(decl) = owner.and_then(|n| {
                self.signatures
                    .methods
                    .get(&(n.as_str(), method.as_str()))
                    .copied()
            }) {
                let without_self = if decl.params.first().is_some_and(|p| p.name == "self") {
                    &decl.params[1..]
                } else {
                    &decl.params[..]
                };
                args = self.normalize(without_self, args);
            }
            return HirKind::MethodCall {
                recv: Box::new(recv),
                method: method.clone(),
                args,
                type_args,
                subst,
            };
        }
        let mut args = self.args(args);
        // Named and defaulted arguments become plain positional ones, in parameter order.
        if let Expr::Ident(name) = callee.unlocated() {
            if let Some(decl) = self.signatures.functions.get(name.as_str()).copied() {
                args = self.normalize(&decl.params, args);
            } else if let Some(fields) = self.signatures.variants.get(name.as_str()) {
                args = normalize_variant(fields, args);
            }
        }
        let mut callee = self.expr(callee);
        // The callee itself is rarely typed by the checker (builtins, constructors);
        // its type follows from the arguments and the call's result.
        if callee.ty == Ty::Unknown {
            callee.ty = Ty::Fn(
                args.iter().map(|a| a.value.ty.clone()).collect(),
                Box::new(result.clone()),
            );
        }
        HirKind::Call {
            callee: Box::new(callee),
            args,
            type_args,
            subst,
        }
    }
}

/// Orders a variant constructor's arguments by field name.
fn normalize_variant(fields: &[Option<String>], args: Vec<HirArg>) -> Vec<HirArg> {
    if args.iter().all(|a| a.name.is_none()) {
        return args;
    }
    let original = args.clone();
    let mut slots: Vec<Option<HirExpr>> = (0..fields.len()).map(|_| None).collect();
    let mut next = 0usize;
    for arg in args {
        match arg.name {
            None => {
                if next >= slots.len() {
                    return original;
                }
                slots[next] = Some(arg.value);
                next += 1;
            }
            Some(name) => match fields
                .iter()
                .position(|f| f.as_deref() == Some(name.as_str()))
            {
                Some(index) => slots[index] = Some(arg.value),
                None => return original,
            },
        }
    }
    if slots.iter().any(Option::is_none) {
        return original;
    }
    slots
        .into_iter()
        .map(|s| HirArg {
            name: None,
            value: s.expect("checked above"),
        })
        .collect()
}

/// Builds the HIR of every function, method and trait default body.
pub fn lower<'a>(items: &'a [Item], typed: &'a TypedProgram) -> HirProgram {
    let effect_report = crate::effects::analyze_with_types(items, typed);
    let mut signatures = Signatures {
        functions: Default::default(),
        methods: Default::default(),
        variants: Default::default(),
    };
    let mut arities = std::collections::HashMap::new();
    let mut record_fields = HashMap::new();
    let mut type_generics = HashMap::new();
    let mut enum_variants = HashMap::new();
    for item in items {
        match item {
            Item::Function(f) => {
                signatures.functions.insert(f.name.as_str(), f);
                arities.insert(f.name.clone(), f.params.len());
            }
            Item::Impl(im) => {
                for m in &im.methods {
                    signatures
                        .methods
                        .insert((im.type_name.as_str(), m.name.as_str()), m);
                    let skip = usize::from(m.params.first().is_some_and(|p| p.name == "self"));
                    arities.insert(
                        format!("{}.{}", im.type_name, m.name),
                        m.params.len() - skip,
                    );
                }
            }
            Item::Enum(e) => {
                if !e.generics.is_empty() {
                    let names = e.generics.iter().map(|g| g.name.clone()).collect();
                    type_generics.insert(e.name.clone(), names);
                }
                for v in &e.variants {
                    signatures.variants.insert(
                        v.name.as_str(),
                        v.fields.iter().map(|f| f.name.clone()).collect(),
                    );
                    arities.insert(v.name.clone(), v.fields.len());
                    enum_variants.insert(
                        (e.name.clone(), v.name.clone()),
                        v.fields
                            .iter()
                            .map(|field| {
                                (field.name.clone(), crate::typeck::resolve_type(&field.ty))
                            })
                            .collect(),
                    );
                }
            }
            Item::Record(record) => {
                record_fields.insert(
                    record.name.clone(),
                    record
                        .fields
                        .iter()
                        .map(|field| (field.name.clone(), crate::typeck::resolve_type(&field.ty)))
                        .collect(),
                );
                type_generics.insert(
                    record.name.clone(),
                    record
                        .generics
                        .iter()
                        .map(|generic| generic.name.clone())
                        .collect(),
                );
            }
            _ => {}
        }
    }
    let signatures = &signatures;
    let mut functions = Vec::new();
    let lower_fn = |name: String,
                    effect_source_key: String,
                    params: &[Param],
                    generics: &[GenericParam],
                    return_type: &Type,
                    body: &Block,
                    source_file: Option<String>,
                    self_ty: Ty,
                    owner_type: Option<&Type>| {
        let mut lowerer = Lowerer {
            typed,
            signatures,
            effect_report: &effect_report,
            effect_source_key: effect_source_key.clone(),
            file: source_file.clone(),
            scopes: vec![HashSet::new()],
            local_types: Default::default(),
        };
        for p in params {
            lowerer.declare(&p.name);
            let ty = if p.name == "self" {
                self_ty.clone()
            } else {
                resolve_declared_type(&p.ty, owner_type)
            };
            lowerer.local_types.insert(p.name.clone(), ty);
        }
        let body = lowerer.block(body);
        let effect_signature = effect_report
            .function_effect_signatures
            .get(&effect_source_key)
            .cloned()
            .unwrap_or_default();
        let effect_calls = effect_report
            .resolved_function_calls
            .get(&effect_source_key)
            .into_iter()
            .flat_map(|calls| calls.iter().cloned())
            .collect();
        let effect_variable_substitutions = effect_report
            .effect_variable_substitutions
            .get(&effect_source_key)
            .cloned()
            .unwrap_or_default();
        let indirect_effect_calls = effect_report
            .indirect_calls
            .get(&effect_source_key)
            .cloned()
            .unwrap_or_default();
        let closed_callback_calls = effect_report
            .closed_callback_parameters
            .get(&effect_source_key)
            .cloned()
            .unwrap_or_default();
        HirFunction {
            name,
            effect_source_key,
            generics: generics.iter().map(|g| g.name.clone()).collect(),
            params: params
                .iter()
                .map(|p| {
                    (
                        p.name.clone(),
                        if p.name == "self" {
                            self_ty.clone()
                        } else {
                            resolve_declared_type(&p.ty, owner_type)
                        },
                    )
                })
                .collect(),
            ret: resolve_declared_type(return_type, owner_type),
            body,
            source_file,
            effect_signature,
            effect_variable_substitutions,
            effect_calls,
            indirect_effect_calls,
            closed_callback_calls,
        }
    };
    for item in items {
        match item {
            Item::Function(f) => functions.push(lower_fn(
                f.name.clone(),
                f.name.clone(),
                &f.params,
                &f.generics,
                &f.return_type,
                &f.body,
                f.source_file.clone(),
                Ty::Unknown,
                None,
            )),
            Item::Impl(im) => {
                let owner_type = Type::Named(im.type_name.clone(), im.type_args.clone());
                let self_ty = if im.type_args.is_empty() {
                    Ty::Named(im.type_name.clone())
                } else if im.type_name == "Quantity" && im.type_args.len() == 1 {
                    // `Quantity<D>` has a dedicated scalar representation in
                    // the typed HIR. Keeping an impl receiver as the generic
                    // `Applied("Quantity", ..)` spelling would make the IR
                    // emitter reject an otherwise concrete quantity method,
                    // even though the native ABI already uses `Qty`.
                    crate::typeck::resolve_type(&owner_type)
                } else {
                    Ty::Applied(
                        im.type_name.clone(),
                        im.type_args
                            .iter()
                            .map(crate::typeck::resolve_type)
                            .collect(),
                    )
                };
                for m in &im.methods {
                    let generics = im
                        .generics
                        .iter()
                        .chain(&m.generics)
                        .cloned()
                        .collect::<Vec<_>>();
                    functions.push(lower_fn(
                        impl_method_name(im, &m.name),
                        crate::effects::impl_method_key(&im.type_name, &m.name),
                        &m.params,
                        &generics,
                        &m.return_type,
                        &m.body,
                        m.source_file.clone(),
                        self_ty.clone(),
                        Some(&owner_type),
                    ));
                }

                // Trait default bodies are compiled once per concrete impl,
                // just like the native backend's synthesized declarations.
                // Borrow the original body so the checker node-type table
                // remains keyed by the same AST nodes it validated.
                if let Some(trait_name) = &im.trait_name {
                    if let Some(Item::Trait(trait_decl)) = items
                        .iter()
                        .find(|item| matches!(item, Item::Trait(decl) if &decl.name == trait_name))
                    {
                        for method in &trait_decl.methods {
                            let Some(body) = method.default_body.as_ref() else {
                                continue;
                            };
                            if im.methods.iter().any(|decl| decl.name == method.name) {
                                continue;
                            }
                            let generics = trait_decl
                                .generics
                                .iter()
                                .chain(&im.generics)
                                .chain(&method.generics)
                                .cloned()
                                .collect::<Vec<_>>();
                            functions.push(lower_fn(
                                impl_method_name(im, &method.name),
                                crate::effects::impl_method_key(&im.type_name, &method.name),
                                &method.params,
                                &generics,
                                &method.return_type,
                                body,
                                trait_decl.source_file.clone(),
                                self_ty.clone(),
                                Some(&owner_type),
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let iterator_items = items
        .iter()
        .filter_map(|item| match item {
            Item::Impl(im) if im.trait_name.as_deref() == Some("Iterator") => {
                im.trait_args.first().map(|element| {
                    let generic_names: HashSet<String> = im
                        .generics
                        .iter()
                        .map(|generic| generic.name.clone())
                        .collect();
                    (
                        im.type_name.clone(),
                        IteratorInfo {
                            receiver_args: im
                                .type_args
                                .iter()
                                .map(|ty| iterator_type(ty, &generic_names))
                                .collect(),
                            element: iterator_type(element, &generic_names),
                        },
                    )
                })
            }
            _ => None,
        })
        .collect();
    HirProgram {
        functions,
        arities,
        iterator_items,
        record_fields,
        type_generics,
        enum_variants,
    }
}

fn iterator_type(ty: &Type, generic_names: &HashSet<String>) -> Ty {
    fn replace(ty: Ty, generic_names: &HashSet<String>) -> Ty {
        match ty {
            Ty::Named(name) if generic_names.contains(&name) => Ty::Generic(name),
            Ty::List(inner) => Ty::List(Box::new(replace(*inner, generic_names))),
            Ty::Set(inner) => Ty::Set(Box::new(replace(*inner, generic_names))),
            Ty::Map(key, value) => Ty::Map(
                Box::new(replace(*key, generic_names)),
                Box::new(replace(*value, generic_names)),
            ),
            Ty::Applied(name, args) => Ty::Applied(
                name,
                args.into_iter()
                    .map(|arg| replace(arg, generic_names))
                    .collect(),
            ),
            Ty::Fn(params, ret) => Ty::Fn(
                params
                    .into_iter()
                    .map(|param| replace(param, generic_names))
                    .collect(),
                Box::new(replace(*ret, generic_names)),
            ),
            other => other,
        }
    }
    replace(crate::typeck::resolve_type(ty), generic_names)
}

/// Creates the concrete HIR body of one monomorphized generic function.
///
/// Generic functions are lowered once, with `Ty::Generic` nodes, because the
/// checker validates their body independently of every call site. The native
/// backend, however, emits one C function per concrete instantiation. This
/// pass specializes the already-validated HIR just before that C body is
/// emitted; it deliberately does not re-check the AST or infer anything.
pub fn specialize_function(function: &HirFunction, subst: &HashMap<String, Ty>) -> HirFunction {
    HirFunction {
        name: function.name.clone(),
        effect_source_key: function.effect_source_key.clone(),
        generics: Vec::new(),
        params: function
            .params
            .iter()
            .map(|(name, ty)| (name.clone(), specialize_ty(ty, subst)))
            .collect(),
        ret: specialize_ty(&function.ret, subst),
        body: specialize_block(&function.body, subst),
        source_file: function.source_file.clone(),
        effect_signature: function.effect_signature.clone(),
        effect_variable_substitutions: function.effect_variable_substitutions.clone(),
        effect_calls: function.effect_calls.clone(),
        indirect_effect_calls: function.indirect_effect_calls.clone(),
        closed_callback_calls: function.closed_callback_calls.clone(),
    }
}

fn specialize_dimension(dimension: &Dimension, subst: &HashMap<String, Ty>) -> Dimension {
    let mut result = Dimension::new();
    for (name, exponent) in dimension {
        if let Some(Ty::Quantity(bound)) = subst.get(name) {
            result = dim_mul(&result, &dim_pow(bound, *exponent));
        } else {
            result = dim_mul(&result, &HashMap::from([(name.clone(), *exponent)]));
        }
    }
    result
}

fn specialize_ty(ty: &Ty, subst: &HashMap<String, Ty>) -> Ty {
    match ty {
        Ty::Generic(name) => subst.get(name).cloned().unwrap_or_else(|| ty.clone()),
        // Function and method signatures are lowered from their source
        // `Type`, so a generic parameter there arrives as `Ty::Named("T")`
        // while expression nodes normally carry `Ty::Generic("T")`.
        Ty::Named(name) if subst.contains_key(name) => subst[name].clone(),
        Ty::Quantity(dimension) => Ty::Quantity(specialize_dimension(dimension, subst)),
        Ty::List(inner) => Ty::List(Box::new(specialize_ty(inner, subst))),
        Ty::Map(key, value) => Ty::Map(
            Box::new(specialize_ty(key, subst)),
            Box::new(specialize_ty(value, subst)),
        ),
        Ty::Set(inner) => Ty::Set(Box::new(specialize_ty(inner, subst))),
        Ty::Applied(name, args) => Ty::Applied(
            name.clone(),
            args.iter().map(|arg| specialize_ty(arg, subst)).collect(),
        ),
        Ty::Fn(params, ret) => Ty::Fn(
            params
                .iter()
                .map(|param| specialize_ty(param, subst))
                .collect(),
            Box::new(specialize_ty(ret, subst)),
        ),
        _ => ty.clone(),
    }
}

fn specialize_subst(call: &Option<CallSubst>, subst: &HashMap<String, Ty>) -> Option<CallSubst> {
    call.as_ref().map(|call| CallSubst {
        types: call
            .types
            .iter()
            .map(|(name, ty)| (name.clone(), specialize_ty(ty, subst)))
            .collect(),
        dims: call
            .dims
            .iter()
            .map(|(name, dimension)| (name.clone(), specialize_dimension(dimension, subst)))
            .collect(),
    })
}

fn specialize_block(block: &HirBlock, subst: &HashMap<String, Ty>) -> HirBlock {
    HirBlock {
        stmts: block
            .stmts
            .iter()
            .map(|stmt| specialize_stmt(stmt, subst))
            .collect(),
        tail: block
            .tail
            .as_ref()
            .map(|expr| Box::new(specialize_expr(expr, subst))),
    }
}

fn specialize_stmt(stmt: &HirStmt, subst: &HashMap<String, Ty>) -> HirStmt {
    match stmt {
        HirStmt::Let {
            name,
            mutable,
            value,
            ..
        } => HirStmt::Let {
            name: name.clone(),
            mutable: *mutable,
            // The HIR expression type is authoritative after specialization;
            // retaining the source Type<T> annotation would make the emitter
            // compare it against an already-concrete Ty and reject valid code.
            declared: None,
            value: specialize_expr(value, subst),
        },
        HirStmt::Assign { name, value } => HirStmt::Assign {
            name: name.clone(),
            value: specialize_expr(value, subst),
        },
        HirStmt::FieldAssign { target, value } => HirStmt::FieldAssign {
            target: specialize_expr(target, subst),
            value: specialize_expr(value, subst),
        },
        HirStmt::Return(value) => {
            HirStmt::Return(value.as_ref().map(|value| specialize_expr(value, subst)))
        }
        HirStmt::Break(value) => {
            HirStmt::Break(value.as_ref().map(|value| specialize_expr(value, subst)))
        }
        HirStmt::Continue => HirStmt::Continue,
        HirStmt::While { cond, body } => HirStmt::While {
            cond: specialize_expr(cond, subst),
            body: specialize_block(body, subst),
        },
        HirStmt::For { var, iter, body } => HirStmt::For {
            var: var.clone(),
            iter: specialize_expr(iter, subst),
            body: specialize_block(body, subst),
        },
        HirStmt::Expr(expr) => HirStmt::Expr(specialize_expr(expr, subst)),
    }
}

fn specialize_arg(arg: &HirArg, subst: &HashMap<String, Ty>) -> HirArg {
    HirArg {
        name: arg.name.clone(),
        value: specialize_expr(&arg.value, subst),
    }
}

fn specialize_arm(arm: &HirArm, subst: &HashMap<String, Ty>) -> HirArm {
    HirArm {
        pattern: arm.pattern.clone(),
        guard: arm
            .guard
            .as_ref()
            .map(|guard| specialize_expr(guard, subst)),
        body: specialize_block(&arm.body, subst),
    }
}

fn specialize_expr(expr: &HirExpr, subst: &HashMap<String, Ty>) -> HirExpr {
    let kind = match &expr.kind {
        HirKind::Int(value) => HirKind::Int(*value),
        HirKind::Sized(value, kind) => HirKind::Sized(*value, *kind),
        HirKind::Float(value) => HirKind::Float(*value),
        HirKind::Float32(value) => HirKind::Float32(*value),
        HirKind::Str(value) => HirKind::Str(value.clone()),
        HirKind::Char(value) => HirKind::Char(*value),
        HirKind::Bool(value) => HirKind::Bool(*value),
        HirKind::Unit(value, unit) => {
            HirKind::Unit(Box::new(specialize_expr(value, subst)), unit.clone())
        }
        HirKind::Local(name) => HirKind::Local(name.clone()),
        HirKind::Global(name) => HirKind::Global(name.clone()),
        HirKind::Unary(op, value) => HirKind::Unary(*op, Box::new(specialize_expr(value, subst))),
        HirKind::Binary(op, left, right) => HirKind::Binary(
            *op,
            Box::new(specialize_expr(left, subst)),
            Box::new(specialize_expr(right, subst)),
        ),
        HirKind::Range(start, kind, end, step) => HirKind::Range(
            Box::new(specialize_expr(start, subst)),
            *kind,
            Box::new(specialize_expr(end, subst)),
            step.as_ref()
                .map(|step| Box::new(specialize_expr(step, subst))),
        ),
        HirKind::Call {
            callee,
            args,
            type_args,
            subst: call,
        } => HirKind::Call {
            callee: Box::new(specialize_expr(callee, subst)),
            args: args.iter().map(|arg| specialize_arg(arg, subst)).collect(),
            type_args: type_args.clone(),
            subst: specialize_subst(call, subst),
        },
        HirKind::MethodCall {
            recv,
            method,
            args,
            type_args,
            subst: call,
        } => HirKind::MethodCall {
            recv: Box::new(specialize_expr(recv, subst)),
            method: method.clone(),
            args: args.iter().map(|arg| specialize_arg(arg, subst)).collect(),
            type_args: type_args.clone(),
            subst: specialize_subst(call, subst),
        },
        HirKind::Field(value, field) => {
            HirKind::Field(Box::new(specialize_expr(value, subst)), field.clone())
        }
        HirKind::Index(value, index) => HirKind::Index(
            Box::new(specialize_expr(value, subst)),
            Box::new(specialize_expr(index, subst)),
        ),
        HirKind::If(cond, then_block, else_block) => HirKind::If(
            Box::new(specialize_expr(cond, subst)),
            specialize_block(then_block, subst),
            else_block
                .as_ref()
                .map(|block| specialize_block(block, subst)),
        ),
        HirKind::Block(block) => HirKind::Block(specialize_block(block, subst)),
        HirKind::Lambda(lambda) => HirKind::Lambda(HirLambda {
            params: lambda.params.clone(),
            effect_params: lambda.effect_params.clone(),
            body: specialize_block(&lambda.body, subst),
            effect_source_key: lambda.effect_source_key.clone(),
            effect_signature: lambda.effect_signature.clone(),
            effect_variable_substitutions: lambda.effect_variable_substitutions.clone(),
            effect_calls: lambda.effect_calls.clone(),
            indirect_effect_calls: lambda.indirect_effect_calls.clone(),
            closed_callback_calls: lambda.closed_callback_calls.clone(),
        }),
        HirKind::List(values) => HirKind::List(
            values
                .iter()
                .map(|value| specialize_expr(value, subst))
                .collect(),
        ),
        HirKind::Set(values) => HirKind::Set(
            values
                .iter()
                .map(|value| specialize_expr(value, subst))
                .collect(),
        ),
        HirKind::Map(values) => HirKind::Map(
            values
                .iter()
                .map(|(key, value)| (specialize_expr(key, subst), specialize_expr(value, subst)))
                .collect(),
        ),
        HirKind::EmptyCollection(name, type_args) => {
            HirKind::EmptyCollection(name.clone(), type_args.clone())
        }
        HirKind::Try(value, handler) => HirKind::Try(
            Box::new(specialize_expr(value, subst)),
            handler
                .as_ref()
                .map(|handler| Box::new(specialize_expr(handler, subst))),
        ),
        HirKind::Within(left, right) => HirKind::Within(
            Box::new(specialize_expr(left, subst)),
            Box::new(specialize_expr(right, subst)),
        ),
        HirKind::Approximately(value, target, tolerance) => HirKind::Approximately(
            Box::new(specialize_expr(value, subst)),
            Box::new(specialize_expr(target, subst)),
            Box::new(specialize_expr(tolerance, subst)),
        ),
        HirKind::As(value, target) => {
            HirKind::As(Box::new(specialize_expr(value, subst)), target.clone())
        }
        HirKind::DynCoerce(value) => HirKind::DynCoerce(Box::new(specialize_expr(value, subst))),
        HirKind::Loop(block) => HirKind::Loop(specialize_block(block, subst)),
        HirKind::Record {
            name,
            type_args,
            fields,
        } => HirKind::Record {
            name: name.clone(),
            type_args: type_args.clone(),
            fields: fields
                .iter()
                .map(|(name, value)| (name.clone(), specialize_expr(value, subst)))
                .collect(),
        },
        HirKind::Match(scrutinee, arms) => HirKind::Match(
            Box::new(specialize_expr(scrutinee, subst)),
            arms.iter().map(|arm| specialize_arm(arm, subst)).collect(),
        ),
        HirKind::Spawn(block) => HirKind::Spawn(specialize_block(block, subst)),
        HirKind::SpawnScope(block) => HirKind::SpawnScope(specialize_block(block, subst)),
        HirKind::Channel(ty, capacity) => HirKind::Channel(
            ty.clone(),
            capacity
                .as_ref()
                .map(|capacity| Box::new(specialize_expr(capacity, subst))),
        ),
    };
    HirExpr {
        ty: specialize_ty(&expr.ty, subst),
        kind,
    }
}

/// Resolves generic calls inside an already-specialized function. The
/// callback belongs to the backend because only it knows the concrete C
/// mangling and can queue a missing monomorphized body. Keeping this as a
/// separate pass means specialization stays a pure HIR transformation.
pub enum GenericCall<'a> {
    Function {
        name: &'a str,
        subst: &'a CallSubst,
    },
    Method {
        receiver: &'a Ty,
        name: &'a str,
        subst: &'a CallSubst,
    },
}

pub fn resolve_generic_calls<F>(function: &mut HirFunction, resolver: &mut F)
where
    F: FnMut(GenericCall<'_>) -> Option<String>,
{
    resolve_block_calls(&mut function.body, resolver);
}

fn resolve_block_calls<F>(block: &mut HirBlock, resolver: &mut F)
where
    F: FnMut(GenericCall<'_>) -> Option<String>,
{
    for stmt in &mut block.stmts {
        resolve_stmt_calls(stmt, resolver);
    }
    if let Some(tail) = &mut block.tail {
        resolve_expr_calls(tail, resolver);
    }
}

fn resolve_stmt_calls<F>(stmt: &mut HirStmt, resolver: &mut F)
where
    F: FnMut(GenericCall<'_>) -> Option<String>,
{
    match stmt {
        HirStmt::Let { value, .. } | HirStmt::Assign { value, .. } => {
            resolve_expr_calls(value, resolver)
        }
        HirStmt::FieldAssign { target, value } => {
            resolve_expr_calls(target, resolver);
            resolve_expr_calls(value, resolver);
        }
        HirStmt::Return(value) | HirStmt::Break(value) => {
            if let Some(value) = value {
                resolve_expr_calls(value, resolver);
            }
        }
        HirStmt::Continue => {}
        HirStmt::While { cond, body } => {
            resolve_expr_calls(cond, resolver);
            resolve_block_calls(body, resolver);
        }
        HirStmt::For { iter, body, .. } => {
            resolve_expr_calls(iter, resolver);
            resolve_block_calls(body, resolver);
        }
        HirStmt::Expr(expr) => resolve_expr_calls(expr, resolver),
    }
}

fn resolve_expr_calls<F>(expr: &mut HirExpr, resolver: &mut F)
where
    F: FnMut(GenericCall<'_>) -> Option<String>,
{
    match &mut expr.kind {
        HirKind::Unit(value, _)
        | HirKind::Unary(_, value)
        | HirKind::Field(value, _)
        | HirKind::As(value, _)
        | HirKind::DynCoerce(value) => resolve_expr_calls(value, resolver),
        HirKind::Binary(_, left, right)
        | HirKind::Index(left, right)
        | HirKind::Within(left, right) => {
            resolve_expr_calls(left, resolver);
            resolve_expr_calls(right, resolver);
        }
        HirKind::Approximately(value, target, tolerance) => {
            resolve_expr_calls(value, resolver);
            resolve_expr_calls(target, resolver);
            resolve_expr_calls(tolerance, resolver);
        }
        HirKind::Range(start, _, end, step) => {
            resolve_expr_calls(start, resolver);
            resolve_expr_calls(end, resolver);
            if let Some(step) = step {
                resolve_expr_calls(step, resolver);
            }
        }
        HirKind::Call {
            callee,
            args,
            type_args,
            subst,
        } => {
            resolve_expr_calls(callee, resolver);
            for arg in args {
                resolve_expr_calls(&mut arg.value, resolver);
            }
            let target = if let HirKind::Global(name) = &callee.kind {
                subst
                    .as_ref()
                    .and_then(|call| resolver(GenericCall::Function { name, subst: call }))
            } else {
                None
            };
            if let Some(target) = target {
                callee.kind = HirKind::Global(target);
                *subst = None;
                type_args.clear();
            }
        }
        HirKind::MethodCall {
            recv,
            method,
            args,
            type_args,
            subst,
        } => {
            resolve_expr_calls(recv, resolver);
            for arg in args {
                resolve_expr_calls(&mut arg.value, resolver);
            }
            let target = subst.as_ref().and_then(|call| {
                resolver(GenericCall::Method {
                    receiver: &recv.ty,
                    name: method,
                    subst: call,
                })
            });
            if let Some(target) = target {
                *method = target;
                *subst = None;
                type_args.clear();
            }
        }
        HirKind::If(cond, then_block, else_block) => {
            resolve_expr_calls(cond, resolver);
            resolve_block_calls(then_block, resolver);
            if let Some(else_block) = else_block {
                resolve_block_calls(else_block, resolver);
            }
        }
        HirKind::Block(block)
        | HirKind::Loop(block)
        | HirKind::Spawn(block)
        | HirKind::SpawnScope(block) => resolve_block_calls(block, resolver),
        HirKind::Lambda(lambda) => resolve_block_calls(&mut lambda.body, resolver),
        HirKind::List(values) | HirKind::Set(values) => {
            for value in values {
                resolve_expr_calls(value, resolver);
            }
        }
        HirKind::Map(values) => {
            for (key, value) in values {
                resolve_expr_calls(key, resolver);
                resolve_expr_calls(value, resolver);
            }
        }
        HirKind::Try(value, handler) => {
            resolve_expr_calls(value, resolver);
            if let Some(handler) = handler {
                resolve_expr_calls(handler, resolver);
            }
        }
        HirKind::Record { fields, .. } => {
            for (_, value) in fields {
                resolve_expr_calls(value, resolver);
            }
        }
        HirKind::Match(scrutinee, arms) => {
            resolve_expr_calls(scrutinee, resolver);
            for arm in arms {
                if let Some(guard) = &mut arm.guard {
                    resolve_expr_calls(guard, resolver);
                }
                resolve_block_calls(&mut arm.body, resolver);
            }
        }
        HirKind::Channel(_, capacity) => {
            if let Some(capacity) = capacity {
                resolve_expr_calls(capacity, resolver);
            }
        }
        HirKind::Int(_)
        | HirKind::Sized(..)
        | HirKind::Float(_)
        | HirKind::Float32(_)
        | HirKind::Str(_)
        | HirKind::Char(_)
        | HirKind::Bool(_)
        | HirKind::Local(_)
        | HirKind::Global(_)
        | HirKind::EmptyCollection(..) => {}
    }
}

/// A HIR invariant that does not hold.
#[derive(Debug)]
pub struct Violation {
    pub function: String,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct VerifyReport {
    pub nodes: usize,
    pub unknown: usize,
    pub violations: Vec<Violation>,
    /// Number of local effect-call edges checked against their caller row.
    pub effect_edges: usize,
    /// Calls whose effects remain outside the conservative local inventory.
    pub unresolved_effect_calls: usize,
    /// Function-valued calls whose effects are absent from function types.
    pub indirect_effect_calls: usize,
}

/// Checks the invariants: every node has a known type, and every call of a
/// generic function carries its resolved type arguments.
pub fn verify(program: &HirProgram, generic_functions: &HashSet<String>) -> VerifyReport {
    let mut report = VerifyReport::default();
    let mut lambdas = Vec::new();
    for function in &program.functions {
        collect_hir_lambdas(&function.body, &mut lambdas);
    }
    for f in &program.functions {
        report.unresolved_effect_calls += f.effect_signature.open_calls.len();
        report.indirect_effect_calls += f.indirect_effect_calls.len();
        for variable in &f.effect_signature.variables {
            if !f
                .params
                .iter()
                .any(|(name, ty)| name == variable && matches!(ty, Ty::Fn(..)))
            {
                report.violations.push(Violation {
                    function: f.name.clone(),
                    message: format!(
                        "effect variable ε_{variable} does not refer to a function-valued parameter"
                    ),
                });
            }
        }
        for substitution in &f.effect_variable_substitutions {
            let caller_is_variable = f
                .effect_signature
                .variables
                .contains(&substitution.caller_parameter)
                && f.params.iter().any(|(name, ty)| {
                    name == &substitution.caller_parameter && matches!(ty, Ty::Fn(..))
                });
            let callee_is_variable = program.functions.iter().any(|target| {
                target.effect_source_key == substitution.callee
                    && target
                        .effect_signature
                        .variables
                        .contains(&substitution.callee_parameter)
                    && target.params.iter().any(|(name, ty)| {
                        name == &substitution.callee_parameter && matches!(ty, Ty::Fn(..))
                    })
            }) || lambdas.iter().any(|target| {
                target.effect_source_key == substitution.callee
                    && target
                        .effect_signature
                        .variables
                        .contains(&substitution.callee_parameter)
                    && target.effect_params.iter().any(|(name, ty)| {
                        name == &substitution.callee_parameter && matches!(ty, Ty::Fn(..))
                    })
            });
            if !caller_is_variable || !callee_is_variable {
                report.violations.push(Violation {
                    function: f.name.clone(),
                    message: format!(
                        "effect substitution ε_{} <- ε_{} via '{}' does not resolve to callback variables",
                        substitution.callee_parameter,
                        substitution.caller_parameter,
                        substitution.callee
                    ),
                });
            }
        }
        for callee in &f.effect_calls {
            let targets: Vec<_> = program
                .functions
                .iter()
                .filter(|candidate| candidate.effect_source_key == *callee)
                .collect();
            let lambda_targets: Vec<_> = lambdas
                .iter()
                .copied()
                .filter(|candidate| candidate.effect_source_key == *callee)
                .collect();
            if targets.is_empty() && lambda_targets.is_empty() {
                report.violations.push(Violation {
                    function: f.name.clone(),
                    message: format!(
                        "local effect call '{callee}' has no corresponding HIR function"
                    ),
                });
                continue;
            }
            report.effect_edges += 1;
            for target in targets {
                verify_effect_target(
                    &f.name,
                    &f.effect_signature,
                    &f.effect_variable_substitutions,
                    &f.closed_callback_calls,
                    target.effect_source_key.as_str(),
                    target.name.as_str(),
                    &target.effect_signature,
                    &mut report,
                );
            }
            for target in lambda_targets {
                verify_effect_target(
                    &f.name,
                    &f.effect_signature,
                    &f.effect_variable_substitutions,
                    &f.closed_callback_calls,
                    target.effect_source_key.as_str(),
                    target.effect_source_key.as_str(),
                    &target.effect_signature,
                    &mut report,
                );
            }
        }
        for call in &f.indirect_effect_calls {
            let symbolic = f
                .effect_signature
                .variables
                .iter()
                .any(|variable| call == variable || call.ends_with(&format!(".{variable}")));
            if !f.effect_signature.open_calls.contains(call) && !symbolic {
                report.violations.push(Violation {
                    function: f.name.clone(),
                    message: format!(
                        "indirect function call '{call}' is missing its open effect marker"
                    ),
                });
            }
        }
        let mut ctx = (f.name.clone(), &mut report, &program.arities);
        verify_block(&f.body, generic_functions, &mut ctx);
    }
    report
}

fn verify_effect_target(
    caller_name: &str,
    caller_signature: &EffectSignature,
    substitutions: &BTreeSet<EffectVariableSubstitution>,
    closed_callback_calls: &BTreeMap<String, BTreeSet<String>>,
    source_key: &str,
    display_name: &str,
    target_signature: &EffectSignature,
    report: &mut VerifyReport,
) {
    for variable in &target_signature.variables {
        let closed = closed_callback_calls
            .get(source_key)
            .is_some_and(|parameters| parameters.contains(variable));
        let substituted = substitutions.iter().any(|mapping| {
            mapping.callee == source_key
                && mapping.callee_parameter == *variable
                && caller_signature
                    .variables
                    .contains(&mapping.caller_parameter)
        });
        let remains_open = caller_signature
            .open_calls
            .iter()
            .any(|call| call == variable || call.ends_with(&format!(".{variable}")));
        if !closed && !substituted && !remains_open {
            report.violations.push(Violation {
                function: caller_name.to_owned(),
                message: format!("effect variable ε_{variable} from local call '{display_name}' was neither substituted nor kept open"),
            });
        }
    }
    for effect in &target_signature.effects {
        if !caller_signature.effects.contains(effect) {
            report.violations.push(Violation {
                function: caller_name.to_owned(),
                message: format!(
                    "effect row is missing '{}' propagated from local call '{display_name}'",
                    effect.label()
                ),
            });
        }
    }
    for call in &target_signature.open_calls {
        let substituted = closed_callback_calls
            .get(source_key)
            .is_some_and(|parameters| parameters.contains(call));
        if !substituted && !caller_signature.open_calls.contains(call) {
            report.violations.push(Violation {
                function: caller_name.to_owned(),
                message: format!(
                    "open effect call '{call}' was not propagated from local call '{display_name}'"
                ),
            });
        }
    }
}

fn collect_hir_lambdas<'a>(block: &'a HirBlock, out: &mut Vec<&'a HirLambda>) {
    fn expr<'a>(value: &'a HirExpr, out: &mut Vec<&'a HirLambda>) {
        match &value.kind {
            HirKind::Lambda(lambda) => {
                out.push(lambda);
                collect_hir_lambdas(&lambda.body, out);
            }
            HirKind::Call { callee, args, .. } => {
                expr(callee, out);
                for arg in args {
                    expr(&arg.value, out);
                }
            }
            HirKind::MethodCall { recv, args, .. } => {
                expr(recv, out);
                for arg in args {
                    expr(&arg.value, out);
                }
            }
            HirKind::Field(base, _)
            | HirKind::Unary(_, base)
            | HirKind::As(base, _)
            | HirKind::DynCoerce(base) => expr(base, out),
            HirKind::Binary(_, left, right) | HirKind::Index(left, right) => {
                expr(left, out);
                expr(right, out);
            }
            HirKind::Approximately(a, b, c) => {
                expr(a, out);
                expr(b, out);
                expr(c, out);
            }
            HirKind::If(cond, then_block, else_block) => {
                expr(cond, out);
                collect_hir_lambdas(then_block, out);
                if let Some(other) = else_block {
                    collect_hir_lambdas(other, out);
                }
            }
            HirKind::Block(nested) => collect_hir_lambdas(nested, out),
            HirKind::List(items) | HirKind::Set(items) => {
                for item in items {
                    expr(item, out);
                }
            }
            HirKind::Map(items) => {
                for (key, value) in items {
                    expr(key, out);
                    expr(value, out);
                }
            }
            HirKind::Try(body, catch) => {
                expr(body, out);
                if let Some(catch) = catch {
                    expr(catch, out);
                }
            }
            HirKind::Within(a, b) => {
                expr(a, out);
                expr(b, out);
            }
            HirKind::Loop(body) | HirKind::SpawnScope(body) | HirKind::Spawn(body) => {
                collect_hir_lambdas(body, out)
            }
            HirKind::Range(start, _, end, step) => {
                expr(start, out);
                expr(end, out);
                if let Some(step) = step {
                    expr(step, out);
                }
            }
            HirKind::Record { fields, .. } => {
                for (_, value) in fields {
                    expr(value, out);
                }
            }
            HirKind::Match(value, arms) => {
                expr(value, out);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        expr(guard, out);
                    }
                    collect_hir_lambdas(&arm.body, out);
                }
            }
            HirKind::Channel(_, capacity) => {
                if let Some(capacity) = capacity {
                    expr(capacity, out);
                }
            }
            HirKind::Unit(inner, _) => expr(inner, out),
            HirKind::Int(_)
            | HirKind::Sized(_, _)
            | HirKind::Float(_)
            | HirKind::Float32(_)
            | HirKind::Str(_)
            | HirKind::Char(_)
            | HirKind::Bool(_)
            | HirKind::Local(_)
            | HirKind::Global(_)
            | HirKind::EmptyCollection(_, _) => {}
        }
    }
    for statement in &block.stmts {
        match statement {
            HirStmt::Let { value, .. } | HirStmt::Assign { value, .. } | HirStmt::Expr(value) => {
                expr(value, out)
            }
            HirStmt::FieldAssign { target, value } => {
                expr(target, out);
                expr(value, out);
            }
            HirStmt::Return(value) | HirStmt::Break(value) => {
                if let Some(value) = value {
                    expr(value, out);
                }
            }
            HirStmt::While { cond, body } => {
                expr(cond, out);
                collect_hir_lambdas(body, out);
            }
            HirStmt::For { iter, body, .. } => {
                expr(iter, out);
                collect_hir_lambdas(body, out);
            }
            HirStmt::Continue => {}
        }
    }
    if let Some(tail) = &block.tail {
        expr(tail, out);
    }
}

type Ctx<'r> = (
    String,
    &'r mut VerifyReport,
    &'r std::collections::HashMap<String, usize>,
);

fn verify_block(block: &HirBlock, generics: &HashSet<String>, ctx: &mut Ctx) {
    for s in &block.stmts {
        match s {
            HirStmt::Let { value, .. } | HirStmt::Assign { value, .. } => {
                verify_expr(value, generics, ctx)
            }
            HirStmt::FieldAssign { target, value } => {
                verify_expr(target, generics, ctx);
                verify_expr(value, generics, ctx);
            }
            HirStmt::Return(v) | HirStmt::Break(v) => {
                if let Some(v) = v {
                    verify_expr(v, generics, ctx);
                }
            }
            HirStmt::Continue => {}
            HirStmt::While { cond, body } => {
                verify_expr(cond, generics, ctx);
                verify_block(body, generics, ctx);
            }
            HirStmt::For { iter, body, .. } => {
                verify_expr(iter, generics, ctx);
                verify_block(body, generics, ctx);
            }
            HirStmt::Expr(e) => verify_expr(e, generics, ctx),
        }
    }
    if let Some(t) = &block.tail {
        verify_expr(t, generics, ctx);
    }
}

fn verify_expr(e: &HirExpr, generics: &HashSet<String>, ctx: &mut Ctx) {
    ctx.1.nodes += 1;
    if crate::types::ty_contains_unknown(&e.ty) {
        ctx.1.unknown += 1;
    }
    let go = |x: &HirExpr, ctx: &mut Ctx| verify_expr(x, generics, ctx);
    match &e.kind {
        HirKind::Unit(a, _)
        | HirKind::Unary(_, a)
        | HirKind::Field(a, _)
        | HirKind::As(a, _)
        | HirKind::DynCoerce(a) => go(a, ctx),
        HirKind::Binary(_, a, b) | HirKind::Index(a, b) | HirKind::Within(a, b) => {
            go(a, ctx);
            go(b, ctx);
        }
        HirKind::Approximately(a, b, c) => {
            go(a, ctx);
            go(b, ctx);
            go(c, ctx);
        }
        HirKind::Range(a, _, b, step) => {
            go(a, ctx);
            go(b, ctx);
            if let Some(s) = step {
                go(s, ctx);
            }
        }
        HirKind::MethodCall {
            recv, method, args, ..
        } => {
            if args.iter().any(|a| a.name.is_some()) {
                let function = ctx.0.clone();
                ctx.1.violations.push(Violation {
                    function,
                    message: format!("method call '.{method}' still has named arguments"),
                });
            }
            go(recv, ctx);
            for a in args {
                go(&a.value, ctx);
            }
        }
        HirKind::Call {
            callee,
            args,
            subst,
            ..
        } => {
            if let HirKind::Global(name) = &callee.kind {
                if generics.contains(name) && subst.is_none() {
                    let function = ctx.0.clone();
                    ctx.1.violations.push(Violation {
                        function,
                        message: format!(
                            "call to generic function '{name}' has no resolved type arguments"
                        ),
                    });
                }
            }
            if let HirKind::Global(name) = &callee.kind {
                if let Some(&arity) = ctx.2.get(name) {
                    if args.len() != arity || args.iter().any(|a| a.name.is_some()) {
                        let function = ctx.0.clone();
                        ctx.1.violations.push(Violation { function, message: format!("call to '{name}' has unresolved named/default arguments ({} given, {arity} expected)", args.len()) });
                    }
                }
            }
            go(callee, ctx);
            for a in args {
                go(&a.value, ctx);
            }
        }
        HirKind::If(c, t, f) => {
            go(c, ctx);
            verify_block(t, generics, ctx);
            if let Some(f) = f {
                verify_block(f, generics, ctx);
            }
        }
        HirKind::Block(b) | HirKind::Loop(b) | HirKind::Spawn(b) | HirKind::SpawnScope(b) => {
            verify_block(b, generics, ctx)
        }
        HirKind::Lambda(lambda) => verify_block(&lambda.body, generics, ctx),
        HirKind::List(v) | HirKind::Set(v) => {
            for x in v {
                go(x, ctx);
            }
        }
        HirKind::Map(v) => {
            for (k, x) in v {
                go(k, ctx);
                go(x, ctx);
            }
        }
        HirKind::Try(a, h) => {
            go(a, ctx);
            if let Some(h) = h {
                go(h, ctx);
            }
        }
        HirKind::Record { fields, .. } => {
            for (_, x) in fields {
                go(x, ctx);
            }
        }
        HirKind::Match(s, arms) => {
            go(s, ctx);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    go(g, ctx);
                }
                verify_block(&arm.body, generics, ctx);
            }
        }
        HirKind::Channel(_, cap) => {
            if let Some(c) = cap {
                go(c, ctx);
            }
        }
        HirKind::Int(_)
        | HirKind::Sized(..)
        | HirKind::Float(_)
        | HirKind::Float32(_)
        | HirKind::Str(_)
        | HirKind::Char(_)
        | HirKind::Bool(_)
        | HirKind::Local(_)
        | HirKind::Global(_)
        | HirKind::EmptyCollection(..) => {}
    }
}

/// A compact, indented rendering of the HIR (`ostrinc --hir`).
pub fn dump(program: &HirProgram) -> String {
    let mut out = String::new();
    for f in &program.functions {
        let generics = if f.generics.is_empty() {
            String::new()
        } else {
            format!("<{}>", f.generics.join(", "))
        };
        let params: Vec<String> = f
            .params
            .iter()
            .map(|(n, t)| format!("{n}: {}", t.describe()))
            .collect();
        let _ = writeln!(
            out,
            "fn {}{}({}) -> {}",
            f.name,
            generics,
            params.join(", "),
            f.ret.describe()
        );
        if !f.effect_signature.effects.is_empty() {
            let _ = writeln!(
                out,
                "  effects: {}",
                f.effect_signature
                    .effects
                    .iter()
                    .map(EffectKind::label)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !f.effect_signature.variables.is_empty() {
            let variables = f
                .effect_signature
                .variables
                .iter()
                .map(|name| format!("ε_{name}"))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out, "  effect variables: {variables}");
        }
        for substitution in &f.effect_variable_substitutions {
            let _ = writeln!(
                out,
                "  effect substitution: ε_{} <- ε_{} via {}",
                substitution.callee_parameter, substitution.caller_parameter, substitution.callee
            );
        }
        if !f.effect_signature.open_calls.is_empty() {
            let calls = f
                .effect_signature
                .open_calls
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out, "  unresolved effect calls: {calls}");
        }
        dump_block(&f.body, 1, &mut out);
        out.push('\n');
    }
    out
}

fn pad(depth: usize) -> String {
    "  ".repeat(depth)
}

fn dump_block(b: &HirBlock, depth: usize, out: &mut String) {
    for s in &b.stmts {
        match s {
            HirStmt::Let {
                name,
                mutable,
                value,
                ..
            } => {
                let _ = writeln!(
                    out,
                    "{}{} {name} = {}",
                    pad(depth),
                    if *mutable { "let mut" } else { "let" },
                    one_line(value)
                );
            }
            HirStmt::Assign { name, value } => {
                let _ = writeln!(out, "{}{name} := {}", pad(depth), one_line(value));
            }
            HirStmt::FieldAssign { target, value } => {
                let _ = writeln!(
                    out,
                    "{}{} := {}",
                    pad(depth),
                    one_line(target),
                    one_line(value)
                );
            }
            HirStmt::Return(v) => {
                let _ = writeln!(
                    out,
                    "{}return {}",
                    pad(depth),
                    v.as_ref().map(one_line).unwrap_or_default()
                );
            }
            HirStmt::Break(_) => {
                let _ = writeln!(out, "{}break", pad(depth));
            }
            HirStmt::Continue => {
                let _ = writeln!(out, "{}continue", pad(depth));
            }
            HirStmt::While { cond, body } => {
                let _ = writeln!(out, "{}while {}", pad(depth), one_line(cond));
                dump_block(body, depth + 1, out);
            }
            HirStmt::For { var, iter, body } => {
                let _ = writeln!(out, "{}for {var} in {}", pad(depth), one_line(iter));
                dump_block(body, depth + 1, out);
            }
            HirStmt::Expr(e) => {
                let _ = writeln!(out, "{}{}", pad(depth), one_line(e));
            }
        }
    }
    if let Some(t) = &b.tail {
        let _ = writeln!(out, "{}=> {}", pad(depth), one_line(t));
    }
}

/// One-line form of an expression; nested blocks are elided as `{…}`.
fn one_line(e: &HirExpr) -> String {
    let inner = match &e.kind {
        HirKind::Int(n) => n.to_string(),
        HirKind::Sized(n, k) => format!("{n}{}", k.name()),
        HirKind::Float(f) => format!("{f:?}"),
        HirKind::Float32(f) => format!("{f:?}f32"),
        HirKind::Str(s) => format!("{s:?}"),
        HirKind::Char(c) => format!("{c:?}"),
        HirKind::Bool(b) => b.to_string(),
        HirKind::Unit(n, u) => format!("{} {u}", one_line(n)),
        HirKind::Local(n) => n.clone(),
        HirKind::Global(n) => format!("@{n}"),
        HirKind::Unary(op, a) => format!("({op:?} {})", one_line(a)),
        HirKind::Binary(op, a, b) => format!("({} {op:?} {})", one_line(a), one_line(b)),
        HirKind::Range(a, k, b, _) => format!("({} {k:?} {})", one_line(a), one_line(b)),
        HirKind::Call {
            callee,
            args,
            subst,
            ..
        } => {
            let args: Vec<String> = args.iter().map(|a| one_line(&a.value)).collect();
            let subst = match subst {
                Some(s) if !s.types.is_empty() || !s.dims.is_empty() => {
                    let mut parts: Vec<String> = s
                        .types
                        .iter()
                        .map(|(k, v)| format!("{k}={}", v.describe()))
                        .collect();
                    parts.sort();
                    format!("<{}>", parts.join(", "))
                }
                _ => String::new(),
            };
            format!("{}{subst}({})", one_line(callee), args.join(", "))
        }
        HirKind::MethodCall {
            recv, method, args, ..
        } => {
            format!(
                "{}.{method}({})",
                one_line(recv),
                args.iter()
                    .map(|a| one_line(&a.value))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        HirKind::Field(a, f) => format!("{}.{f}", one_line(a)),
        HirKind::Index(a, i) => format!("{}[{}]", one_line(a), one_line(i)),
        HirKind::If(c, ..) => format!("if {} {{…}}", one_line(c)),
        HirKind::Block(_) => "{…}".to_string(),
        HirKind::Lambda(lambda) => {
            let mut effects = Vec::new();
            if !lambda.effect_signature.effects.is_empty() {
                effects.push(format!(
                    "effects: {}",
                    lambda
                        .effect_signature
                        .effects
                        .iter()
                        .map(EffectKind::label)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if !lambda.effect_signature.variables.is_empty() {
                effects.push(format!(
                    "effect variables: {}",
                    lambda
                        .effect_signature
                        .variables
                        .iter()
                        .map(|name| format!("ε_{name}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if !lambda.effect_signature.open_calls.is_empty() {
                effects.push(format!(
                    "open calls: {}",
                    lambda
                        .effect_signature
                        .open_calls
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let suffix = if effects.is_empty() {
                String::new()
            } else {
                format!(" [{}]", effects.join("; "))
            };
            format!("fn({}) {{…}}{suffix}", lambda.params.join(", "))
        }
        HirKind::List(v) => format!(
            "[{}]",
            v.iter().map(one_line).collect::<Vec<_>>().join(", ")
        ),
        HirKind::Set(v) => format!(
            "{{{}}}",
            v.iter().map(one_line).collect::<Vec<_>>().join(", ")
        ),
        HirKind::Map(v) => format!(
            "[{}]",
            v.iter()
                .map(|(k, x)| format!("{}: {}", one_line(k), one_line(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        HirKind::EmptyCollection(n, _) => format!("{n}()"),
        HirKind::Try(a, _) => format!("try {}", one_line(a)),
        HirKind::Within(a, b) => format!("({} within {})", one_line(a), one_line(b)),
        HirKind::Approximately(a, b, t) => {
            format!("({} ≈ {} ± {})", one_line(a), one_line(b), one_line(t))
        }
        HirKind::As(a, t) => format!("({} as {t})", one_line(a)),
        HirKind::DynCoerce(value) => format!("dyn<{}>({})", e.ty.describe(), one_line(value)),
        HirKind::Loop(_) => "loop {…}".to_string(),
        HirKind::Record { name, fields, .. } => {
            format!(
                "{name} {{ {} }}",
                fields
                    .iter()
                    .map(|(n, x)| format!("{n}: {}", one_line(x)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        HirKind::Match(s, arms) => format!("match {} {{ {} arm(s) }}", one_line(s), arms.len()),
        HirKind::Spawn(_) => "spawn {…}".to_string(),
        HirKind::SpawnScope(_) => "spawn_scope {…}".to_string(),
        HirKind::Channel(t, _) => format!("channel<{}>()", crate::symbols::type_to_string(t)),
    };
    format!("{inner}:{}", e.ty.describe())
}

/// Reorders call arguments into parameter order and fills omitted ones from their defaults
/// (lowered by `lower_default`). The single implementation shared by the HIR and the native
/// backend, so both agree on what a call with named/default arguments means.
pub fn arrange_arguments<T>(
    params: &[Param],
    args: Vec<(Option<String>, T)>,
    mut lower_default: impl FnMut(&Param) -> T,
) -> Result<Vec<T>, String> {
    let mut slots: Vec<Option<T>> = (0..params.len()).map(|_| None).collect();
    let mut next = 0usize;
    for (name, value) in args {
        match name {
            None => {
                if next >= slots.len() {
                    return Err("too many arguments in call".to_string());
                }
                slots[next] = Some(value);
                next += 1;
            }
            Some(name) => match params.iter().position(|p| p.name == name) {
                Some(index) => slots[index] = Some(value),
                None => return Err(format!("no parameter named '{name}'")),
            },
        }
    }
    slots
        .into_iter()
        .zip(params)
        .map(|(slot, param)| match slot {
            Some(value) => Ok(value),
            None => match &param.default {
                Some(_) => Ok(lower_default(param)),
                None => Err(format!("missing argument for parameter '{}'", param.name)),
            },
        })
        .collect()
}

#[cfg(test)]
mod effect_verifier_tests {
    use super::{verify, HirBlock, HirFunction, HirProgram};
    use crate::effects::{EffectSignature, EffectVariableSubstitution};
    use std::collections::{BTreeSet, HashMap, HashSet};

    fn function(name: &str, effects: &[&str], effect_calls: &[&str]) -> HirFunction {
        let effects: BTreeSet<_> = effects
            .iter()
            .map(|effect| crate::effects::EffectKind::parse(effect))
            .collect();
        HirFunction {
            name: name.to_string(),
            effect_source_key: name.to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            ret: crate::types::Ty::Unknown,
            body: HirBlock {
                stmts: Vec::new(),
                tail: None,
            },
            source_file: None,
            effect_signature: EffectSignature {
                effects,
                ..EffectSignature::default()
            },
            effect_variable_substitutions: Default::default(),
            effect_calls: effect_calls
                .iter()
                .map(|callee| (*callee).to_string())
                .collect(),
            indirect_effect_calls: BTreeSet::new(),
            closed_callback_calls: Default::default(),
        }
    }

    #[test]
    fn verifier_rejects_a_local_call_with_a_missing_effect_row_entry() {
        let program = HirProgram {
            functions: vec![
                function("caller", &[], &["callee"]),
                function("callee", &["io"], &[]),
            ],
            arities: HashMap::new(),
            iterator_items: HashMap::new(),
            record_fields: HashMap::new(),
            type_generics: HashMap::new(),
            enum_variants: HashMap::new(),
        };

        let report = verify(&program, &HashSet::new());
        assert_eq!(report.effect_edges, 1);
        assert_eq!(report.violations.len(), 1);
        assert!(report.violations[0].message.contains("missing 'io'"));
    }

    #[test]
    fn verifier_rejects_a_local_call_with_a_missing_open_effect() {
        let mut caller = function("caller", &[], &["callee"]);
        let mut callee = function("callee", &[], &[]);
        callee
            .effect_signature
            .open_calls
            .insert("dynamic.emit".to_string());
        let program = HirProgram {
            functions: vec![caller.clone(), callee],
            arities: HashMap::new(),
            iterator_items: HashMap::new(),
            record_fields: HashMap::new(),
            type_generics: HashMap::new(),
            enum_variants: HashMap::new(),
        };

        let report = verify(&program, &HashSet::new());
        assert_eq!(report.violations.len(), 1);
        assert!(report.violations[0].message.contains("open effect call"));

        caller
            .effect_signature
            .open_calls
            .insert("dynamic.emit".to_string());
        let closed_program = HirProgram {
            functions: vec![caller, program.functions[1].clone()],
            arities: HashMap::new(),
            iterator_items: HashMap::new(),
            record_fields: HashMap::new(),
            type_generics: HashMap::new(),
            enum_variants: HashMap::new(),
        };
        let report = verify(&closed_program, &HashSet::new());
        assert!(report.violations.is_empty(), "{:?}", report.violations);
    }

    #[test]
    fn verifier_rejects_an_unresolved_effect_variable_substitution() {
        let mut caller = function("caller", &[], &[]);
        caller
            .effect_signature
            .variables
            .insert("action".to_string());
        caller
            .effect_variable_substitutions
            .insert(EffectVariableSubstitution {
                callee: "callee".to_string(),
                callee_parameter: "callback".to_string(),
                caller_parameter: "action".to_string(),
            });
        let program = HirProgram {
            functions: vec![caller, function("callee", &[], &[])],
            arities: HashMap::new(),
            iterator_items: HashMap::new(),
            record_fields: HashMap::new(),
            type_generics: HashMap::new(),
            enum_variants: HashMap::new(),
        };

        let report = verify(&program, &HashSet::new());
        assert!(report
            .violations
            .iter()
            .any(|violation| violation.message.contains("effect substitution")));
    }

    #[test]
    fn verifier_requires_forwarded_effect_variables_to_be_substituted_or_open() {
        let mut caller = function("caller", &[], &["callee"]);
        caller.params.push((
            "action".to_string(),
            crate::types::Ty::Fn(Vec::new(), Box::new(crate::types::Ty::Void)),
        ));
        caller
            .effect_signature
            .variables
            .insert("action".to_string());
        let mut callee = function("callee", &[], &[]);
        callee.params.push((
            "callback".to_string(),
            crate::types::Ty::Fn(Vec::new(), Box::new(crate::types::Ty::Void)),
        ));
        callee
            .effect_signature
            .variables
            .insert("callback".to_string());
        let program = HirProgram {
            functions: vec![caller, callee],
            arities: HashMap::new(),
            iterator_items: HashMap::new(),
            record_fields: HashMap::new(),
            type_generics: HashMap::new(),
            enum_variants: HashMap::new(),
        };

        let report = verify(&program, &HashSet::new());
        assert!(report.violations.iter().any(|violation| violation
            .message
            .contains("neither substituted nor kept open")));
    }
}

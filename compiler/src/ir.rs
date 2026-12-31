//! A small, explicit control-flow IR sitting between HIR and the native backend.
//!
//! This is deliberately an additive stage at first: --ir exposes the lowering
//! and the C backend consumes the verified IR where the representation is
//! complete, with HIR/AST fallback for unfinished families. Every expression gets a temporary
//! value, control flow gets basic blocks, and constructs not yet ready for a
//! semantic lowering are represented as named Opaque instructions instead of
//! disappearing. That makes the boundary measurable and gives the future
//! retain/release and last-use passes a stable place to work.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use crate::ast::{BinOp, Expr, RangeKind, UnaryOp};
use crate::effects::{EffectKind, EffectSignature, EffectVariableSubstitution};
use crate::hir::{
    HirBlock, HirExpr, HirFunction, HirKind, HirLambda, HirProgram, HirStmt, IteratorInfo,
};
use crate::types::Ty;

pub type ValueId = usize;
pub type BlockId = usize;

/// Scalar values captured from a checked enum pattern.  Keeping the value
/// typed in IR lets the C backend emit the same comparison without parsing a
/// `Debug` string or re-running expression inference.
#[derive(Debug, Clone)]
pub enum IrScalarValue {
    Int(i64),
    Sized(i128, crate::ast::IntKind),
    Float(f64),
    Float32(f32),
    Bool(bool),
    Str(String),
}

/// The method of a list, not writable in a program, that copies it for a loop whose body may change it.
pub const LIST_COPY: &str = "copy for loop";

#[derive(Debug, Clone)]
pub enum IrScalarPattern {
    Literal {
        path: Vec<(String, usize)>,
        value: IrScalarValue,
        ty: Ty,
    },
    Range {
        path: Vec<(String, usize)>,
        kind: RangeKind,
        start: IrScalarValue,
        end: IrScalarValue,
        ty: Ty,
    },
}

#[derive(Debug, Clone)]
pub struct IrProgram {
    pub functions: Vec<IrFunction>,
}

#[derive(Debug, Clone)]
pub struct IrFunction {
    pub name: String,
    pub effect_source_key: String,
    pub params: Vec<(String, Ty)>,
    pub ret: Ty,
    pub entry: BlockId,
    pub blocks: Vec<IrBlock>,
    /// Functions synthesized for closures created inside this function. They
    /// stay attached to their owner so a closure's capture ValueIds keep the
    /// same SSA namespace as the `ClosureMake` instruction that creates it.
    pub closures: Vec<IrClosure>,
    /// First-class internal effect-bearing signature carried from HIR.
    pub effect_signature: EffectSignature,
    /// Proven local substitutions from callee callback variables to caller variables.
    pub effect_variable_substitutions: std::collections::BTreeSet<EffectVariableSubstitution>,
    /// Local calls used to validate conservative effect propagation.
    pub effect_calls: std::collections::BTreeSet<String>,
    /// Function-valued calls left open because callable types do not carry rows.
    pub indirect_effect_calls: std::collections::BTreeSet<String>,
    /// Callback parameters whose effects were substituted at this function's
    /// known callsites, grouped by local callee effect source key.
    pub closed_callback_calls:
        std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
}

#[derive(Debug, Clone)]
pub struct IrClosure {
    pub name: String,
    /// The first parameters are the captured bindings, followed by the
    /// lambda's source parameters. The body therefore remains an ordinary IR
    /// function and can be emitted by the same CFG backend.
    pub params: Vec<(String, Ty)>,
    pub ret: Ty,
    pub captures: Vec<(String, Ty)>,
    pub body: IrFunction,
}

#[derive(Debug, Clone)]
pub struct IrBlock {
    pub id: BlockId,
    pub instructions: Vec<IrInstr>,
    pub terminator: Option<IrTerminator>,
}

#[derive(Debug, Clone)]
pub enum IrInstr {
    Param {
        dst: ValueId,
        index: usize,
        name: String,
        ty: Ty,
    },
    Const {
        dst: ValueId,
        value: String,
        ty: Ty,
    },
    Global {
        dst: ValueId,
        name: String,
        ty: Ty,
    },
    Move {
        dst: ValueId,
        source: ValueId,
        ty: Ty,
    },
    /// A typed concrete-to-trait-object conversion. The output remains one
    /// `Ty::Dyn` value; the C emitter may reject it until the selected vtable
    /// and lifecycle ABI are available.
    DynBox {
        dst: ValueId,
        source: ValueId,
        source_ty: Ty,
        ty: Ty,
    },
    StoreLocal {
        name: String,
        value: ValueId,
    },
    Unary {
        dst: ValueId,
        op: UnaryOp,
        operand: ValueId,
        ty: Ty,
    },
    Binary {
        dst: ValueId,
        op: BinOp,
        left: ValueId,
        right: ValueId,
        ty: Ty,
    },
    Call {
        dst: Option<ValueId>,
        callee: String,
        args: Vec<ValueId>,
        ty: Ty,
    },
    /// Calls a function value through the closure ABI. Named functions use a
    /// null environment; captured lambdas use the ref-counted environment
    /// synthesized by `ClosureMake`.
    ClosureCall {
        dst: Option<ValueId>,
        callee: ValueId,
        args: Vec<ValueId>,
        ty: Ty,
    },
    /// Builds a closure object for a synthesized IR function. `captures` are
    /// copied into a ref-counted environment; the helper's `captures` metadata
    /// lives on `IrFunction::closures[closure]`.
    ClosureMake {
        dst: ValueId,
        closure: usize,
        captures: Vec<ValueId>,
        ty: Ty,
    },
    MethodCall {
        dst: Option<ValueId>,
        method: String,
        receiver: ValueId,
        args: Vec<ValueId>,
        ty: Ty,
    },
    /// Dispatches through a method slot on one `dyn Trait` value.
    DynCall {
        dst: Option<ValueId>,
        trait_name: String,
        method: String,
        receiver: ValueId,
        args: Vec<ValueId>,
        ty: Ty,
    },
    Field {
        dst: ValueId,
        object: ValueId,
        field: String,
        ty: Ty,
    },
    FieldStore {
        object: ValueId,
        field: String,
        value: ValueId,
    },
    Index {
        dst: ValueId,
        object: ValueId,
        index: ValueId,
        ty: Ty,
    },
    Aggregate {
        dst: ValueId,
        kind: String,
        fields: Vec<ValueId>,
        field_names: Vec<String>,
        ty: Ty,
    },
    IterInit {
        dst: ValueId,
        source: ValueId,
        ty: Ty,
    },
    IterHasNext {
        dst: ValueId,
        iter: ValueId,
    },
    IterNext {
        dst: ValueId,
        iter: ValueId,
        ty: Ty,
    },
    PatternTest {
        dst: ValueId,
        subject: ValueId,
        pattern: String,
        /// Plain enum discriminants required by this pattern.  Each entry is
        /// `(parent_variant_path, variant_name)`, where a path segment is
        /// `(parent_variant, field_index)`.  Keeping this semantic metadata
        /// beside the debug pattern lets the C backend lower nested by-value
        /// enums without parsing a `Debug` string or guessing field names.
        enum_tests: Vec<(Vec<(String, usize)>, String)>,
        /// Scalar payload predicates required by this pattern.  These are
        /// intentionally limited to copyable scalar payloads; managed and
        /// generic values continue through the established fallback.
        scalar_tests: Vec<IrScalarPattern>,
    },
    PatternBind {
        dst: ValueId,
        subject: ValueId,
        name: String,
        path: Vec<String>,
        ty: Ty,
    },
    TryCheck {
        dst: ValueId,
        value: ValueId,
    },
    TryValue {
        dst: ValueId,
        value: ValueId,
        ty: Ty,
    },
    TryError {
        dst: ValueId,
        value: ValueId,
        ty: Ty,
    },
    TryErrorValue {
        dst: ValueId,
        value: ValueId,
        ty: Ty,
    },
    Spawn {
        dst: ValueId,
        region: BlockId,
        scoped: bool,
        ty: Ty,
    },
    ChannelNew {
        dst: ValueId,
        capacity: Option<ValueId>,
        ty: Ty,
    },
    ChannelSend {
        channel: ValueId,
        value: ValueId,
    },
    ChannelReceive {
        dst: ValueId,
        channel: ValueId,
        ty: Ty,
    },
    ChannelClose {
        channel: ValueId,
    },
    TaskJoin {
        dst: ValueId,
        task: ValueId,
        ty: Ty,
    },
    Phi {
        dst: ValueId,
        incoming: Vec<(BlockId, ValueId)>,
        ty: Ty,
    },
    Opaque {
        dst: Option<ValueId>,
        op: String,
        inputs: Vec<ValueId>,
        ty: Ty,
    },
    /// Reads a variable of the function, made by `scalar_records` for a field of a local record.
    LocalGet {
        dst: ValueId,
        slot: usize,
        ty: Ty,
    },
    LocalSet {
        slot: usize,
        value: ValueId,
        ty: Ty,
    },
    Retain {
        value: ValueId,
    },
    Release {
        value: ValueId,
    },
}

#[derive(Debug, Clone)]
pub enum IrTerminator {
    Goto(BlockId),
    Branch {
        condition: ValueId,
        then_block: BlockId,
        else_block: BlockId,
    },
    Return(Option<ValueId>),
    RegionReturn(Option<ValueId>),
    Unreachable,
}

#[derive(Debug, Default, Clone)]
pub struct VerifyReport {
    pub blocks: usize,
    pub instructions: usize,
    pub opaque: usize,
    pub unterminated: usize,
    pub effect_edges: usize,
    pub unresolved_effect_calls: usize,
    pub indirect_effect_calls: usize,
    pub violations: Vec<String>,
}

#[derive(Default)]
struct LoopEdges {
    breaks: Vec<(BlockId, HashMap<String, ValueId>)>,
    continues: Vec<(BlockId, HashMap<String, ValueId>)>,
    /// How many local scopes were open when the loop started. A `break` or `continue` records the values of the bindings
    /// of those scopes only: scopes opened inside the loop (its body, a nested block) end before the loop does.
    depth: usize,
}

struct Builder {
    function: IrFunction,
    current: BlockId,
    next_value: ValueId,
    locals: Vec<HashMap<String, ValueId>>,
    iterator_items: HashMap<String, IteratorInfo>,
    record_fields: HashMap<String, Vec<(String, Ty)>>,
    type_generics: HashMap<String, Vec<String>>,
    enum_variants: HashMap<(String, String), Vec<(Option<String>, Ty)>>,
    function_globals: HashMap<ValueId, String>,
    break_targets: Vec<(BlockId, BlockId, usize)>,
    loop_edges: Vec<LoopEdges>,
    region_depth: usize,
    next_scope: usize,
    active_scopes: Vec<usize>,
    closure_counter: usize,
}

impl Builder {
    fn new(
        function: &HirFunction,
        iterator_items: &HashMap<String, IteratorInfo>,
        record_fields: &HashMap<String, Vec<(String, Ty)>>,
        type_generics: &HashMap<String, Vec<String>>,
        enum_variants: &HashMap<(String, String), Vec<(Option<String>, Ty)>>,
    ) -> Self {
        let entry = IrBlock {
            id: 0,
            instructions: Vec::new(),
            terminator: None,
        };
        Self {
            function: IrFunction {
                name: function.name.clone(),
                effect_source_key: function.effect_source_key.clone(),
                params: function.params.clone(),
                ret: function.ret.clone(),
                entry: 0,
                blocks: vec![entry],
                closures: Vec::new(),
                effect_signature: function.effect_signature.clone(),
                effect_variable_substitutions: function.effect_variable_substitutions.clone(),
                effect_calls: function.effect_calls.clone(),
                indirect_effect_calls: function.indirect_effect_calls.clone(),
                closed_callback_calls: function.closed_callback_calls.clone(),
            },
            current: 0,
            next_value: 0,
            locals: vec![HashMap::new()],
            iterator_items: iterator_items.clone(),
            record_fields: record_fields.clone(),
            type_generics: type_generics.clone(),
            enum_variants: enum_variants.clone(),
            function_globals: HashMap::new(),
            break_targets: Vec::new(),
            loop_edges: Vec::new(),
            region_depth: 0,
            next_scope: 0,
            active_scopes: Vec::new(),
            closure_counter: 0,
        }
    }

    fn block(&mut self, id: BlockId) -> &mut IrBlock {
        &mut self.function.blocks[id]
    }

    fn new_block(&mut self) -> BlockId {
        let id = self.function.blocks.len();
        self.function.blocks.push(IrBlock {
            id,
            instructions: Vec::new(),
            terminator: None,
        });
        id
    }

    fn fresh(&mut self) -> ValueId {
        let id = self.next_value;
        self.next_value += 1;
        id
    }

    fn terminated(&self) -> bool {
        self.function.blocks[self.current].terminator.is_some()
    }

    fn ensure_open(&mut self) {
        if self.terminated() {
            self.current = self.new_block();
        }
    }

    fn emit(&mut self, instruction: IrInstr) {
        self.ensure_open();
        self.block(self.current).instructions.push(instruction);
    }

    fn terminate(&mut self, terminator: IrTerminator) {
        if self.function.blocks[self.current].terminator.is_none() {
            self.function.blocks[self.current].terminator = Some(terminator);
        }
    }

    fn const_value(&mut self, value: impl Into<String>, ty: Ty) -> ValueId {
        let dst = self.fresh();
        self.emit(IrInstr::Const {
            dst,
            value: value.into(),
            ty,
        });
        dst
    }

    /// Lower a collection element with the element type already established
    /// by the checked collection expression.  The checker keeps the source
    /// literal's scalar type (`Float`) even when an explicitly typed
    /// `List<Float32>` asks for the native single-precision representation;
    /// the legacy emitter performs that numeric coercion while building the
    /// C array literal. Preserve the same boundary in IR so the aggregate
    /// remains type-correct without widening the general coercion rules.
    fn coerce_numeric_value(&mut self, source: ValueId, source_ty: &Ty, expected: &Ty) -> ValueId {
        if source_ty == expected {
            return source;
        }
        let target = match expected {
            Ty::Float => "Float",
            Ty::Float32 => "Float32",
            _ => return source,
        };
        if !matches!(
            (source_ty, expected),
            (Ty::Float, Ty::Float32) | (Ty::Float32, Ty::Float)
        ) {
            return source;
        }
        let dst = self.fresh();
        self.emit(IrInstr::Opaque {
            dst: Some(dst),
            op: format!("as<{target}>"),
            inputs: vec![source],
            ty: expected.clone(),
        });
        dst
    }

    fn lower_collection_element(&mut self, value: &HirExpr, expected: &Ty) -> ValueId {
        self.lower_expr_expected(value, expected)
    }

    /// Lower an expression in its destination type when the source spelling
    /// has no payload type of its own.  In particular, `None` is initially
    /// represented as `Option<?>` by the HIR checker in assignment contexts;
    /// keeping that unknown type in IR loses the concrete Option ABI and can
    /// make subsequent ownership operations unresolved.
    fn lower_expr_expected(&mut self, expression: &HirExpr, expected: &Ty) -> ValueId {
        if matches!(&expression.kind, HirKind::Global(name) if name == "None")
            && matches!(expected, Ty::Applied(name, args) if name == "Option" && args.len() == 1)
        {
            let dst = self.fresh();
            self.emit(IrInstr::Global {
                dst,
                name: "None".to_string(),
                ty: expected.clone(),
            });
            return dst;
        }
        let value = self.lower_expr(expression);
        self.coerce_numeric_value(value, &expression.ty, expected)
    }

    fn unit(&mut self) -> ValueId {
        self.const_value("unit", Ty::Void)
    }

    fn fresh_scope(&mut self) -> usize {
        let scope = self.next_scope;
        self.next_scope += 1;
        scope
    }

    fn emit_scope_end(&mut self, scope: usize) {
        self.emit(IrInstr::Opaque {
            dst: None,
            op: format!("scope_end<{scope}>"),
            inputs: Vec::new(),
            ty: Ty::Void,
        });
    }

    fn close_scopes_to(&mut self, depth: usize) {
        let scopes: Vec<_> = self.active_scopes[depth.min(self.active_scopes.len())..]
            .iter()
            .rev()
            .copied()
            .collect();
        for scope in scopes {
            self.emit_scope_end(scope);
        }
    }

    fn close_active_scopes(&mut self) {
        self.close_scopes_to(0);
    }

    fn lower_lambda(&mut self, expression: &HirExpr, lambda: &HirLambda) -> ValueId {
        let params = &lambda.params;
        let body = &lambda.body;
        let Ty::Fn(param_tys, ret) = &expression.ty else {
            return self.opaque_lambda(expression, params);
        };
        if params.len() != param_tys.len() {
            return self.opaque_lambda(expression, params);
        }

        let mut bound: HashSet<String> = params.iter().cloned().collect();
        let mut used = HashSet::new();
        collect_lambda_locals_block(body, &mut bound, &mut used);
        let mut capture_names: Vec<_> = used
            .into_iter()
            .filter(|name| self.lookup(name).is_some())
            .collect();
        capture_names.sort();

        let mut captures = Vec::with_capacity(capture_names.len());
        for name in capture_names {
            let Some(value) = self.lookup(&name) else {
                continue;
            };
            let Some(ty) = self.known_value_type(value) else {
                return self.opaque_lambda(expression, params);
            };
            if ty == Ty::Void || ty == Ty::Unknown {
                return self.opaque_lambda(expression, params);
            }
            captures.push((name, value, ty));
        }

        let closure_index = self.function.closures.len();
        let closure_name = format!("{}$closure{}", self.function.name, self.closure_counter);
        self.closure_counter += 1;
        let mut child_params: Vec<(String, Ty)> = captures
            .iter()
            .map(|(name, _, ty)| (name.clone(), ty.clone()))
            .collect();
        child_params.extend(params.iter().cloned().zip(param_tys.iter().cloned()));
        let child = HirFunction {
            name: closure_name.clone(),
            effect_source_key: lambda.effect_source_key.clone(),
            generics: Vec::new(),
            params: child_params.clone(),
            ret: (**ret).clone(),
            body: body.clone(),
            source_file: Some(self.function.name.clone()),
            effect_signature: lambda.effect_signature.clone(),
            effect_variable_substitutions: lambda.effect_variable_substitutions.clone(),
            effect_calls: lambda.effect_calls.clone(),
            indirect_effect_calls: lambda.indirect_effect_calls.clone(),
            closed_callback_calls: lambda.closed_callback_calls.clone(),
        };
        let body_ir = lower_function(
            &child,
            &self.iterator_items,
            &self.record_fields,
            &self.type_generics,
            &self.enum_variants,
        );
        self.function.closures.push(IrClosure {
            name: closure_name,
            params: child_params,
            ret: (**ret).clone(),
            captures: captures
                .iter()
                .map(|(name, _, ty)| (name.clone(), ty.clone()))
                .collect(),
            body: body_ir,
        });

        let dst = self.fresh();
        self.emit(IrInstr::ClosureMake {
            dst,
            closure: closure_index,
            captures: captures.into_iter().map(|(_, value, _)| value).collect(),
            ty: expression.ty.clone(),
        });
        dst
    }

    fn opaque_lambda(&mut self, expression: &HirExpr, params: &[String]) -> ValueId {
        let dst = self.fresh();
        self.emit(IrInstr::Opaque {
            dst: Some(dst),
            op: format!("lambda<{}>", params.join(",")),
            inputs: Vec::new(),
            ty: expression.ty.clone(),
        });
        dst
    }

    fn lookup(&self, name: &str) -> Option<ValueId> {
        self.locals
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    /// Creates a binding in the innermost scope (a declaration; see `bind` for assignments).
    fn declare(&mut self, name: &str, value: ValueId) {
        self.locals
            .last_mut()
            .expect("an IR local scope always exists")
            .insert(name.to_string(), value);
    }

    /// Rebinds the nearest visible binding of `name` (an assignment), or declares it when none is visible.
    fn bind(&mut self, name: &str, value: ValueId) {
        if let Some(scope) = self
            .locals
            .iter_mut()
            .rev()
            .find(|scope| scope.contains_key(name))
        {
            scope.insert(name.to_string(), value);
        } else {
            self.locals
                .last_mut()
                .expect("an IR local scope always exists")
                .insert(name.to_string(), value);
        }
    }

    /// The value of the binding each visible name resolves to right now: the innermost scope wins, as it does when the
    /// program reads the name. At the entry of a branch, loop or match this is the binding that the construct updates and
    /// that its join gives a `Phi`. A snapshot taken while a construct is being lowered inside a deeper scope must not
    /// use this; see `snapshot_visible_to`.
    fn snapshot_visible(&self) -> HashMap<String, ValueId> {
        self.snapshot_visible_to(self.locals.len())
    }

    /// Like `snapshot_visible`, but only through the first `depth` scopes: the bindings that existed when a construct
    /// started, with the value they have now. A scope opened inside the construct (a loop body, a `match` arm) may declare
    /// a shadow of one of those names; that shadow is a different binding, it ends with its scope, and it must not
    /// stand in for the outer binding on the construct's `break`, `continue` and arm edges.
    fn snapshot_visible_to(&self, depth: usize) -> HashMap<String, ValueId> {
        let mut visible = HashMap::new();
        for scope in self.locals.iter().take(depth) {
            visible.extend(scope.iter().map(|(name, value)| (name.clone(), *value)));
        }
        visible
    }

    fn known_value_type(&self, value: ValueId) -> Option<Ty> {
        self.function
            .blocks
            .iter()
            .flat_map(|block| block.instructions.iter())
            .find_map(|instruction| {
                defined_value_type(instruction)
                    .filter(|(id, _)| *id == value)
                    .map(|(_, ty)| ty)
            })
    }

    fn record_field_type(&self, subject_ty: &Ty, field: &str) -> Option<Ty> {
        let (name, args) = match subject_ty {
            Ty::Named(name) => (name, &[][..]),
            Ty::Applied(name, args) => (name, args.as_slice()),
            _ => return None,
        };
        let declared = self.record_fields.get(name)?;
        let generic_names = self.type_generics.get(name).cloned().unwrap_or_default();
        if generic_names.len() != args.len() {
            return declared
                .iter()
                .find(|(declared_name, _)| declared_name == field)
                .map(|(_, ty)| ty.clone());
        }
        let substitutions: HashMap<String, Ty> = generic_names
            .into_iter()
            .zip(args.iter().cloned())
            .collect();
        declared
            .iter()
            .find(|(declared_name, _)| declared_name == field)
            .map(|(_, ty)| substitute_type_generics(ty.clone(), &substitutions))
    }

    /// The fields of a variant of a declared enum, with the types that they have in `ty` when it is an instance of a
    /// generic one. The IR slice only uses this for by-value enum fields, so a missing entry keeps the function on the
    /// established HIR/AST fallback.
    fn enum_variant_fields(&self, ty: &Ty, variant: &str) -> Option<Vec<(Option<String>, Ty)>> {
        let (name, args) = match ty {
            Ty::Named(name) => (name, &[][..]),
            Ty::Applied(name, args) => (name, args.as_slice()),
            _ => return None,
        };
        let declared = self
            .enum_variants
            .get(&(name.clone(), variant.to_string()))?;
        let generics = self.type_generics.get(name).map_or(&[][..], Vec::as_slice);
        if generics.len() != args.len() {
            return None;
        }
        let substitutions = generics.iter().cloned().zip(args.iter().cloned()).collect();
        Some(
            declared
                .iter()
                .map(|(field, ty)| {
                    let ty = substitute_type_generics(ty.clone(), &substitutions);
                    (field.clone(), ty)
                })
                .collect(),
        )
    }

    fn enum_field_type(&self, ty: &Ty, variant: &str, index: usize) -> Option<Ty> {
        let result = self
            .enum_variant_fields(ty, variant)
            .and_then(|fields| fields.into_iter().nth(index))
            .map(|(_, field_ty)| field_ty);
        result
    }

    fn scalar_pattern_value(expr: &Expr, ty: &Ty) -> Option<IrScalarValue> {
        match (expr.unlocated(), ty) {
            (Expr::IntLiteral(value), Ty::Int) => Some(IrScalarValue::Int(*value)),
            (Expr::SizedIntLiteral(value, kind), Ty::Sized(expected)) if kind == expected => {
                Some(IrScalarValue::Sized(*value, *kind))
            }
            (Expr::FloatLiteral(value), Ty::Float) => Some(IrScalarValue::Float(*value)),
            (Expr::Float32Literal(value), Ty::Float32) => Some(IrScalarValue::Float32(*value)),
            (Expr::BoolLiteral(value), Ty::Bool) => Some(IrScalarValue::Bool(*value)),
            (Expr::StringLiteral(value), Ty::String) => Some(IrScalarValue::Str(value.clone())),
            (Expr::Unary(UnaryOp::Neg, operand), Ty::Int) => {
                let IrScalarValue::Int(value) = Self::scalar_pattern_value(operand, ty)? else {
                    return None;
                };
                value.checked_neg().map(IrScalarValue::Int)
            }
            (Expr::Unary(UnaryOp::Neg, operand), Ty::Sized(kind)) if kind.is_signed() => {
                let value = match Self::scalar_pattern_value(operand, ty)? {
                    IrScalarValue::Sized(value, _) => value,
                    _ => return None,
                };
                value
                    .checked_neg()
                    .map(|value| IrScalarValue::Sized(value, *kind))
            }
            (Expr::Unary(UnaryOp::Neg, operand), Ty::Float) => {
                let IrScalarValue::Float(value) = Self::scalar_pattern_value(operand, ty)? else {
                    return None;
                };
                Some(IrScalarValue::Float(-value))
            }
            (Expr::Unary(UnaryOp::Neg, operand), Ty::Float32) => {
                let IrScalarValue::Float32(value) = Self::scalar_pattern_value(operand, ty)? else {
                    return None;
                };
                Some(IrScalarValue::Float32(-value))
            }
            _ => None,
        }
    }

    /// Resolve a path produced while recursively binding an enum pattern.
    /// Records and wrapper patterns retain their source field paths; enum
    /// fields use the collision-free marker emitted by `bind_pattern`.
    fn pattern_path_type(&self, mut ty: Ty, path: &[String]) -> Option<Ty> {
        for component in path {
            if let Some(encoded) = component.strip_prefix("__ostrin_enum_field__") {
                let (variant, index) = encoded.rsplit_once("__")?;
                let index = index.parse::<usize>().ok()?;
                ty = self.enum_field_type(&ty, variant, index)?;
                continue;
            }
            ty = match &ty {
                Ty::Applied(name, args) if name == "Option" && args.len() == 1 => args[0].clone(),
                Ty::Applied(name, args) if name == "Result" && args.len() == 2 => {
                    match component.as_str() {
                        "Ok" => args[0].clone(),
                        "Err" => args[1].clone(),
                        _ => return self.record_field_type(&ty, component),
                    }
                }
                _ => self.record_field_type(&ty, component)?,
            };
        }
        Some(ty)
    }

    /// Whether the tests made for `pattern` check all of it. Only plain enums are tested in depth; inside an `Option`, a
    /// `Result`, a record or a generic enum every part has to accept any value.
    fn tests_whole_pattern(&self, ty: &Ty, pattern: &crate::ast::Pattern) -> bool {
        use crate::ast::Pattern;
        match pattern {
            Pattern::Wildcard | Pattern::Ident(_) => true,
            Pattern::Literal(literal) => Self::scalar_pattern_value(literal, ty).is_some(),
            Pattern::Range(start, _, end) => {
                *ty != Ty::String
                    && Self::scalar_pattern_value(start, ty).is_some()
                    && Self::scalar_pattern_value(end, ty).is_some()
            }
            Pattern::Variant(name, fields) => match self.enum_variant_fields(ty, name) {
                Some(declared) => fields.iter().enumerate().all(|(index, (field, part))| {
                    declared
                        .get(field_position(&declared, field, index))
                        .is_some_and(|(_, field_ty)| {
                            accepts_any_value(part)
                                || (self.is_declared_enum(field_ty)
                                    || !matches!(part, Pattern::Ident(_) | Pattern::Variant(..)))
                                    && self.tests_whole_pattern(field_ty, part)
                        })
                }),
                None => fields.iter().all(|(_, part)| accepts_any_value(part)),
            },
        }
    }

    fn is_declared_enum(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::Named(name) | Ty::Applied(name, _)
            if self.enum_variants.keys().any(|(owner, _)| owner == name))
    }

    /// Collect discriminant tests for nested plain enum patterns.  Payloads
    /// remain by-value, so this does not introduce ownership operations.  A
    /// later `PatternBind` check still rejects managed or generic payloads,
    /// preserving the conservative fallback boundary.
    fn enum_pattern_tests(
        &self,
        ty: &Ty,
        pattern: &crate::ast::Pattern,
        path: Vec<(String, usize)>,
        tests: &mut Vec<(Vec<(String, usize)>, String)>,
        scalar_tests: &mut Vec<IrScalarPattern>,
    ) {
        match pattern {
            crate::ast::Pattern::Ident(name) => {
                if self.enum_variant_fields(ty, name).is_some() {
                    tests.push((path, name.clone()));
                }
            }
            crate::ast::Pattern::Variant(name, fields) => {
                let Some(variant_fields) = self.enum_variant_fields(ty, name) else {
                    return;
                };
                tests.push((path.clone(), name.clone()));
                for (index, (field, subpattern)) in fields.iter().enumerate() {
                    let index = field_position(&variant_fields, field, index);
                    let Some((_, field_ty)) = variant_fields.get(index) else {
                        return;
                    };
                    let mut nested_path = path.clone();
                    nested_path.push((name.clone(), index));
                    self.enum_pattern_tests(field_ty, subpattern, nested_path, tests, scalar_tests);
                }
            }
            crate::ast::Pattern::Literal(literal) => {
                if let Some(value) = Self::scalar_pattern_value(literal, ty) {
                    scalar_tests.push(IrScalarPattern::Literal {
                        path,
                        value,
                        ty: ty.clone(),
                    });
                }
            }
            crate::ast::Pattern::Range(start, kind, end) => {
                if let (Some(start), Some(end)) = (
                    Self::scalar_pattern_value(start, ty),
                    Self::scalar_pattern_value(end, ty),
                ) {
                    scalar_tests.push(IrScalarPattern::Range {
                        path,
                        kind: *kind,
                        start,
                        end,
                        ty: ty.clone(),
                    });
                }
            }
            crate::ast::Pattern::Wildcard => {}
        }
    }

    fn patch_phi(&mut self, destination: ValueId, incoming: Vec<(BlockId, ValueId)>) {
        for block in &mut self.function.blocks {
            for instruction in &mut block.instructions {
                if let IrInstr::Phi {
                    dst,
                    incoming: values,
                    ..
                } = instruction
                {
                    if *dst == destination {
                        *values = incoming;
                        return;
                    }
                }
            }
        }
    }

    /// Puts the values of a snapshot back into the bindings it was taken from: for each name, the nearest scope that has
    /// it (the one the snapshot read). A shadowed outer binding of the same name is another binding and is not touched.
    fn restore_visible(&mut self, visible: &HashMap<String, ValueId>) {
        for (name, value) in visible {
            if let Some(scope) = self
                .locals
                .iter_mut()
                .rev()
                .find(|scope| scope.contains_key(name))
            {
                scope.insert(name.clone(), *value);
            }
        }
    }

    fn lower_block(&mut self, block: &HirBlock) -> Option<ValueId> {
        self.locals.push(HashMap::new());
        let result = self.lower_block_contents(block);
        self.locals.pop();
        result
    }

    fn lower_block_contents(&mut self, block: &HirBlock) -> Option<ValueId> {
        for statement in &block.stmts {
            self.lower_stmt(statement);
        }
        block.tail.as_deref().map(|tail| self.lower_expr(tail))
    }

    fn lower_stmt(&mut self, statement: &HirStmt) {
        match statement {
            HirStmt::Let {
                name,
                declared,
                value,
                ..
            } => {
                let expected = declared
                    .as_ref()
                    .map(crate::typeck::resolve_type)
                    .unwrap_or_else(|| value.ty.clone());
                let value = self.lower_expr_expected(value, &expected);
                self.emit(IrInstr::StoreLocal {
                    name: name.clone(),
                    value,
                });
                // A declaration always creates a binding in the innermost scope. It never rebinds an outer name of the
                // same spelling: that outer binding is still in effect after the block ends.
                self.declare(name, value);
            }
            HirStmt::Assign { name, value } => {
                let expected = self
                    .lookup(name)
                    .and_then(|previous| self.known_value_type(previous))
                    .unwrap_or_else(|| value.ty.clone());
                let value = self.lower_expr_expected(value, &expected);
                self.emit(IrInstr::StoreLocal {
                    name: name.clone(),
                    value,
                });
                self.bind(name, value);
            }
            HirStmt::FieldAssign { target, value } => {
                let value = self.lower_expr(value);
                if let HirKind::Field(object, field) = &target.kind {
                    let object = self.lower_expr(object);
                    self.emit(IrInstr::FieldStore {
                        object,
                        field: field.clone(),
                        value,
                    });
                } else {
                    let target = self.lower_expr(target);
                    self.emit(IrInstr::Opaque {
                        dst: None,
                        op: "field_assign".to_string(),
                        inputs: vec![target, value],
                        ty: Ty::Void,
                    });
                }
            }
            HirStmt::Return(value) => {
                let value = value.as_ref().map(|value| self.lower_expr(value));
                self.close_active_scopes();
                if self.region_depth > 0 {
                    self.terminate(IrTerminator::RegionReturn(value));
                } else {
                    self.terminate(IrTerminator::Return(value));
                }
            }
            HirStmt::Break(value) => {
                if let Some((break_block, _, scope_depth)) = self.break_targets.last().copied() {
                    if let Some(value) = value {
                        let value = self.lower_expr(value);
                        self.emit(IrInstr::Opaque {
                            dst: None,
                            op: "break_value".to_string(),
                            inputs: vec![value],
                            ty: Ty::Void,
                        });
                    }
                    self.close_scopes_to(scope_depth);
                    self.record_loop_edge(true);
                    self.terminate(IrTerminator::Goto(break_block));
                } else {
                    self.terminate(IrTerminator::Unreachable);
                }
            }
            HirStmt::Continue => {
                if let Some((_, continue_block, scope_depth)) = self.break_targets.last().copied() {
                    self.close_scopes_to(scope_depth);
                    self.record_loop_edge(false);
                    self.terminate(IrTerminator::Goto(continue_block));
                } else {
                    self.terminate(IrTerminator::Unreachable);
                }
            }
            HirStmt::While { cond, body } => self.lower_while(cond, body),
            HirStmt::For { var, iter, body } => self.lower_for(var, iter, body),
            HirStmt::Expr(expr) => {
                let _ = self.lower_expr(expr);
            }
        }
    }

    /// Records a `break`/`continue` edge with the values, at that point, of the bindings that existed when the loop
    /// started, so the loop can give its `Phi`s one incoming value per edge. Shadows declared inside the loop (in its
    /// body or in a block nested in it) are other bindings and are left out.
    fn record_loop_edge(&mut self, is_break: bool) {
        let block = self.current;
        let depth = self
            .loop_edges
            .last()
            .map_or(self.locals.len(), |edges| edges.depth);
        let visible = self.snapshot_visible_to(depth);
        if let Some(edges) = self.loop_edges.last_mut() {
            if is_break {
                edges.breaks.push((block, visible));
            } else {
                edges.continues.push((block, visible));
            }
        }
    }

    /// Emits one `Phi` per assigned variable at loop entry. Returns
    /// `(name, phi, initial)` triples; incoming backedges are patched later.
    fn loop_entry_phis(
        &mut self,
        visible_before: &HashMap<String, ValueId>,
        body_text: &str,
        preheader: BlockId,
        backedge_placeholder: BlockId,
    ) -> Vec<(String, ValueId, ValueId)> {
        let mut loop_phis = Vec::new();
        let mut ordered: Vec<(&String, &ValueId)> = visible_before.iter().collect();
        ordered.sort();
        for (name, initial) in ordered {
            if !assigned_in(body_text, name) {
                continue;
            }
            let ty = self.known_value_type(*initial).unwrap_or(Ty::Unknown);
            let destination = self.fresh();
            self.emit(IrInstr::Phi {
                dst: destination,
                incoming: vec![(preheader, *initial), (backedge_placeholder, *initial)],
                ty,
            });
            self.bind(name, destination);
            loop_phis.push((name.clone(), destination, *initial));
        }
        loop_phis
    }

    /// Emits the loop-exit block contents: when the loop has `break`s, every
    /// assigned variable is merged between the normal exit and each break.
    fn loop_exit_bindings(
        &mut self,
        loop_phis: &[(String, ValueId, ValueId)],
        exit_block: BlockId,
        breaks: &[(BlockId, HashMap<String, ValueId>)],
    ) {
        for (name, destination, _) in loop_phis {
            if breaks.is_empty() {
                self.bind(name, *destination);
                continue;
            }
            let ty = self.known_value_type(*destination).unwrap_or(Ty::Unknown);
            let merged = self.fresh();
            let mut incoming = vec![(exit_block, *destination)];
            for (block, values) in breaks {
                incoming.push((*block, values.get(name).copied().unwrap_or(*destination)));
            }
            self.emit(IrInstr::Phi {
                dst: merged,
                incoming,
                ty,
            });
            self.bind(name, merged);
        }
    }

    fn lower_while(&mut self, condition: &HirExpr, body: &HirBlock) {
        self.ensure_open();
        let preheader = self.current;
        let visible_before = self.snapshot_visible();
        let condition_block = self.new_block();
        let body_block = self.new_block();
        let after_block = self.new_block();
        self.terminate(IrTerminator::Goto(condition_block));

        self.current = condition_block;
        let body_text = format!("{body:?}");
        let loop_phis = self.loop_entry_phis(&visible_before, &body_text, preheader, body_block);
        let condition_value = self.lower_expr(condition);
        self.terminate(IrTerminator::Branch {
            condition: condition_value,
            then_block: body_block,
            else_block: after_block,
        });

        self.current = body_block;
        let scope_depth = self.active_scopes.len();
        self.break_targets
            .push((after_block, condition_block, scope_depth));
        self.loop_edges.push(LoopEdges {
            depth: self.locals.len(),
            ..LoopEdges::default()
        });
        let _ = self.lower_block(body);
        self.break_targets.pop();
        let edges = self.loop_edges.pop().unwrap_or_default();
        let body_open = !self.terminated();
        let backedge_block = self.current;
        let body_values = self.snapshot_visible();
        if body_open {
            self.terminate(IrTerminator::Goto(condition_block));
        }
        let mut backedges = Vec::new();
        if body_open {
            backedges.push((backedge_block, body_values));
        }
        backedges.extend(edges.continues);
        for (name, destination, initial) in &loop_phis {
            let mut incoming = vec![(preheader, *initial)];
            for (block, values) in &backedges {
                incoming.push((*block, values.get(name).copied().unwrap_or(*initial)));
            }
            self.patch_phi(*destination, incoming);
        }
        self.current = after_block;
        self.active_scopes.truncate(scope_depth);
        self.loop_exit_bindings(&loop_phis, condition_block, &edges.breaks);
    }

    /// `value.unwrap_or(fallback)` and `value.ok_or(error)` evaluate their argument only when there is no value: unless the
    /// moment does not matter, they are lowered as the `if` they stand for.
    fn lower_lazy_fallback(
        &mut self,
        recv: &HirExpr,
        method: &str,
        args: &[crate::hir::HirArg],
        ty: &Ty,
    ) -> Option<ValueId> {
        let [argument] = args else {
            return None;
        };
        let Ty::Applied(wrapper, payloads) = &recv.ty else {
            return None;
        };
        if !crate::order::is_lazy_method(&recv.ty, method)
            || argument.name.is_some()
            || crate::order::is_hir_constant(&argument.value)
        {
            return None;
        }
        let payload = payloads.first()?.clone();
        let expression = |ty: &Ty, kind: HirKind| HirExpr {
            ty: ty.clone(),
            kind,
        };
        let source = expression(&recv.ty, HirKind::Local(" receiver".to_string()));
        let call = |method: &str, ty: &Ty| {
            expression(
                ty,
                HirKind::MethodCall {
                    recv: Box::new(source.clone()),
                    method: method.to_string(),
                    args: Vec::new(),
                    type_args: Vec::new(),
                    subst: None,
                },
            )
        };
        let wrap = |name: &str, value: HirExpr| {
            expression(
                ty,
                HirKind::Call {
                    callee: Box::new(expression(&Ty::Unknown, HirKind::Global(name.to_string()))),
                    args: vec![crate::hir::HirArg { name: None, value }],
                    type_args: Vec::new(),
                    subst: None,
                },
            )
        };
        let block = |tail: HirExpr| HirBlock {
            stmts: Vec::new(),
            tail: Some(Box::new(tail)),
        };
        let (value, fallback) = if method == "ok_or" {
            (
                wrap("Ok", call("unwrap", &payload)),
                wrap("Err", argument.value.clone()),
            )
        } else {
            (call("unwrap", &payload), argument.value.clone())
        };
        let present = if wrapper == "Option" {
            "is_some"
        } else {
            "is_ok"
        };
        let receiver = self.lower_expr(recv);
        self.locals
            .push(HashMap::from([(" receiver".to_string(), receiver)]));
        let result = self.lower_if(
            &call(present, &Ty::Bool),
            &block(value),
            Some(&block(fallback)),
            ty,
        );
        self.locals.pop();
        Some(result)
    }

    /// `for x in list` as an index-driven SSA loop (same phi scheme as `while`).
    /// `continue` and the end of the body meet in a `step` block that advances
    /// the index.
    fn lower_for_list(&mut self, var: &str, iter: &HirExpr, element: &Ty, body: &HirBlock) {
        let mut source = self.lower_expr(iter);
        // The length is read once, before the loop, so elements added at the end are not visited.
        if crate::order::hir_loop_effect(iter, body) == crate::order::ListEffect::Change {
            let copy = self.fresh();
            self.emit(IrInstr::MethodCall {
                dst: Some(copy),
                method: LIST_COPY.to_string(),
                receiver: source,
                args: Vec::new(),
                ty: iter.ty.clone(),
            });
            source = copy;
        }
        let length = self.fresh();
        self.emit(IrInstr::MethodCall {
            dst: Some(length),
            method: "length".to_string(),
            receiver: source,
            args: Vec::new(),
            ty: Ty::Int,
        });
        let zero = self.const_value("0", Ty::Int);
        let preheader = self.current;
        let visible_before = self.snapshot_visible();
        let condition_block = self.new_block();
        let body_block = self.new_block();
        // A separate `step` block is only needed when `continue` must rejoin the
        // body's fall-through; otherwise the increment stays at the end of the
        // body so the loop's backedge block is the block holding the last uses.
        let body_text = format!("{body:?}");
        let needs_step = body_text.contains("Continue");
        let step_block = if needs_step {
            self.new_block()
        } else {
            body_block
        };
        let after_block = self.new_block();
        self.terminate(IrTerminator::Goto(condition_block));

        self.current = condition_block;
        let index = self.fresh();
        self.emit(IrInstr::Phi {
            dst: index,
            incoming: vec![(preheader, zero), (step_block, zero)],
            ty: Ty::Int,
        });
        let loop_phis = self.loop_entry_phis(&visible_before, &body_text, preheader, step_block);
        let has_next = self.fresh();
        self.emit(IrInstr::Binary {
            dst: has_next,
            op: BinOp::Lt,
            left: index,
            right: length,
            ty: Ty::Bool,
        });
        self.terminate(IrTerminator::Branch {
            condition: has_next,
            then_block: body_block,
            else_block: after_block,
        });

        self.current = body_block;
        let scope_depth = self.active_scopes.len();
        self.break_targets
            .push((after_block, step_block, scope_depth));
        self.loop_edges.push(LoopEdges {
            depth: self.locals.len(),
            ..LoopEdges::default()
        });
        self.locals.push(HashMap::new());
        let item = self.fresh();
        self.emit(IrInstr::Index {
            dst: item,
            object: source,
            index,
            ty: element.clone(),
        });
        self.locals
            .last_mut()
            .expect("loop scope")
            .insert(var.to_string(), item);
        let _ = self.lower_block_contents(body);
        self.locals.pop();
        self.break_targets.pop();
        let edges = self.loop_edges.pop().unwrap_or_default();
        let body_open = !self.terminated();
        let mut step_preds = Vec::new();
        if body_open {
            let values = self.snapshot_visible();
            step_preds.push((self.current, values));
            if needs_step {
                self.terminate(IrTerminator::Goto(step_block));
            }
        }
        step_preds.extend(edges.continues);

        // Step: merge the incoming bindings, then advance the index. Without
        // `continue` this runs inline at the end of the body block.
        let step_block = if needs_step { step_block } else { self.current };
        if needs_step {
            self.current = step_block;
        }
        let mut step_values: HashMap<String, ValueId> = HashMap::new();
        if step_preds.len() == 1 {
            step_values = step_preds[0].1.clone();
        } else {
            for (name, destination, initial) in &loop_phis {
                if step_preds.is_empty() {
                    break;
                }
                let ty = self.known_value_type(*destination).unwrap_or(Ty::Unknown);
                let merged = self.fresh();
                let incoming = step_preds
                    .iter()
                    .map(|(block, values)| (*block, values.get(name).copied().unwrap_or(*initial)))
                    .collect();
                self.emit(IrInstr::Phi {
                    dst: merged,
                    incoming,
                    ty,
                });
                step_values.insert(name.clone(), merged);
            }
        }
        let reachable = !step_preds.is_empty();
        if reachable {
            let one = self.const_value("1", Ty::Int);
            let next_index = self.fresh();
            self.emit(IrInstr::Binary {
                dst: next_index,
                op: BinOp::Add,
                left: index,
                right: one,
                ty: Ty::Int,
            });
            self.terminate(IrTerminator::Goto(condition_block));
            self.patch_phi(index, vec![(preheader, zero), (step_block, next_index)]);
        } else {
            if !self.terminated() {
                self.terminate(IrTerminator::Unreachable);
            }
            self.patch_phi(index, vec![(preheader, zero)]);
        }
        for (name, destination, initial) in &loop_phis {
            let mut incoming = vec![(preheader, *initial)];
            if reachable {
                incoming.push((
                    step_block,
                    step_values.get(name).copied().unwrap_or(*initial),
                ));
            }
            self.patch_phi(*destination, incoming);
        }
        self.current = after_block;
        self.active_scopes.truncate(scope_depth);
        self.loop_exit_bindings(&loop_phis, condition_block, &edges.breaks);
    }

    /// Lowers an integer range directly to an SSA loop. The interpreter's
    /// range contract is directional: positive steps walk upwards, negative
    /// steps walk downwards, and a zero step produces no items. Funnel all
    /// non-body exits through one block so loop-carried bindings can use the
    /// same phi machinery as list loops.
    fn lower_for_range(
        &mut self,
        var: &str,
        start: &HirExpr,
        kind: RangeKind,
        end: &HirExpr,
        step: Option<&HirExpr>,
        body: &HirBlock,
    ) {
        let start_value = self.lower_expr(start);
        let end_value = self.lower_expr(end);
        let step_value = step
            .map(|step| self.lower_expr(step))
            .unwrap_or_else(|| self.const_value("1", Ty::Int));
        let preheader = self.current;
        let visible_before = self.snapshot_visible();
        let condition_block = self.new_block();
        let positive_block = self.new_block();
        let negative_sign_block = self.new_block();
        let negative_block = self.new_block();
        let body_block = self.new_block();
        let step_block = self.new_block();
        let normal_exit_block = self.new_block();
        let after_block = self.new_block();
        self.terminate(IrTerminator::Goto(condition_block));

        self.current = condition_block;
        let index = self.fresh();
        self.emit(IrInstr::Phi {
            dst: index,
            incoming: vec![(preheader, start_value), (step_block, start_value)],
            ty: Ty::Int,
        });
        let body_text = format!("{body:?}");
        let loop_phis = self.loop_entry_phis(&visible_before, &body_text, preheader, step_block);
        let zero = self.const_value("0", Ty::Int);
        let positive = self.fresh();
        self.emit(IrInstr::Binary {
            dst: positive,
            op: BinOp::Gt,
            left: step_value,
            right: zero,
            ty: Ty::Bool,
        });
        self.terminate(IrTerminator::Branch {
            condition: positive,
            then_block: positive_block,
            else_block: negative_sign_block,
        });

        self.current = positive_block;
        let ascending = self.fresh();
        self.emit(IrInstr::Binary {
            dst: ascending,
            op: match kind {
                RangeKind::To => BinOp::LtEq,
                RangeKind::Until => BinOp::Lt,
            },
            left: index,
            right: end_value,
            ty: Ty::Bool,
        });
        self.terminate(IrTerminator::Branch {
            condition: ascending,
            then_block: body_block,
            else_block: normal_exit_block,
        });

        self.current = negative_sign_block;
        let negative = self.fresh();
        self.emit(IrInstr::Binary {
            dst: negative,
            op: BinOp::Lt,
            left: step_value,
            right: zero,
            ty: Ty::Bool,
        });
        self.terminate(IrTerminator::Branch {
            condition: negative,
            then_block: negative_block,
            else_block: normal_exit_block,
        });

        self.current = negative_block;
        let descending = self.fresh();
        self.emit(IrInstr::Binary {
            dst: descending,
            op: match kind {
                RangeKind::To => BinOp::GtEq,
                RangeKind::Until => BinOp::Gt,
            },
            left: index,
            right: end_value,
            ty: Ty::Bool,
        });
        self.terminate(IrTerminator::Branch {
            condition: descending,
            then_block: body_block,
            else_block: normal_exit_block,
        });

        self.current = normal_exit_block;
        self.terminate(IrTerminator::Goto(after_block));

        self.current = body_block;
        let scope_depth = self.active_scopes.len();
        self.break_targets
            .push((after_block, step_block, scope_depth));
        self.loop_edges.push(LoopEdges {
            depth: self.locals.len(),
            ..LoopEdges::default()
        });
        self.locals.push(HashMap::new());
        let item = self.fresh();
        self.emit(IrInstr::Move {
            dst: item,
            source: index,
            ty: Ty::Int,
        });
        self.locals
            .last_mut()
            .expect("range loop scope")
            .insert(var.to_string(), item);
        let _ = self.lower_block_contents(body);
        self.locals.pop();
        self.break_targets.pop();
        let edges = self.loop_edges.pop().unwrap_or_default();
        let body_open = !self.terminated();
        let mut step_preds = Vec::new();
        if body_open {
            step_preds.push((self.current, self.snapshot_visible()));
            self.terminate(IrTerminator::Goto(step_block));
        }
        step_preds.extend(edges.continues);

        self.current = step_block;
        let mut step_values = HashMap::new();
        if step_preds.len() == 1 {
            step_values = step_preds[0].1.clone();
        } else {
            for (name, destination, initial) in &loop_phis {
                if step_preds.is_empty() {
                    break;
                }
                let ty = self.known_value_type(*destination).unwrap_or(Ty::Unknown);
                let merged = self.fresh();
                let incoming = step_preds
                    .iter()
                    .map(|(block, values)| (*block, values.get(name).copied().unwrap_or(*initial)))
                    .collect();
                self.emit(IrInstr::Phi {
                    dst: merged,
                    incoming,
                    ty,
                });
                step_values.insert(name.clone(), merged);
            }
        }
        let reachable = !step_preds.is_empty();
        if reachable {
            let next_index = self.fresh();
            self.emit(IrInstr::Binary {
                dst: next_index,
                op: BinOp::Add,
                left: index,
                right: step_value,
                ty: Ty::Int,
            });
            self.terminate(IrTerminator::Goto(condition_block));
            self.patch_phi(
                index,
                vec![(preheader, start_value), (step_block, next_index)],
            );
        } else {
            self.terminate(IrTerminator::Unreachable);
            self.patch_phi(index, vec![(preheader, start_value)]);
        }
        for (name, destination, initial) in &loop_phis {
            let mut incoming = vec![(preheader, *initial)];
            if reachable {
                incoming.push((
                    step_block,
                    step_values.get(name).copied().unwrap_or(*initial),
                ));
            }
            self.patch_phi(*destination, incoming);
        }
        self.current = after_block;
        self.active_scopes.truncate(scope_depth);
        self.loop_exit_bindings(&loop_phis, normal_exit_block, &edges.breaks);
    }

    fn iterator_element_type(&self, ty: &Ty) -> Option<Ty> {
        let (name, actual_args) = match ty {
            Ty::Named(name) => (name, Vec::new()),
            Ty::Applied(name, args) => (name, args.clone()),
            _ => return None,
        };
        let info = self.iterator_items.get(name)?;
        if info.receiver_args.len() != actual_args.len() {
            return None;
        }
        let mut substitutions = HashMap::new();
        if !match_iterator_type(&info.receiver_args, &actual_args, &mut substitutions) {
            return None;
        }
        Some(substitute_iterator_type(&info.element, &substitutions))
    }

    /// Lowers a source whose iteration protocol yields `Option<T>` into an
    /// explicit polling CFG. `channel` selects the runtime receive operation;
    /// otherwise the source is a concrete record with `next()`.
    fn lower_for_option_source(
        &mut self,
        var: &str,
        source: ValueId,
        element: &Ty,
        body: &HirBlock,
        channel: bool,
    ) {
        let option_ty = Ty::Applied("Option".to_string(), vec![element.clone()]);
        let preheader = self.current;
        let visible_before = self.snapshot_visible();
        let condition_block = self.new_block();
        let body_block = self.new_block();
        let after_block = self.new_block();
        self.terminate(IrTerminator::Goto(condition_block));

        self.current = condition_block;
        let body_text = format!("{body:?}");
        let loop_phis =
            self.loop_entry_phis(&visible_before, &body_text, preheader, condition_block);
        let next = self.fresh();
        if channel {
            self.emit(IrInstr::ChannelReceive {
                dst: next,
                channel: source,
                ty: option_ty,
            });
        } else {
            self.emit(IrInstr::MethodCall {
                dst: Some(next),
                method: "next".to_string(),
                receiver: source,
                args: Vec::new(),
                ty: option_ty,
            });
        }
        let has_next = self.fresh();
        self.emit(IrInstr::TryCheck {
            dst: has_next,
            value: next,
        });
        self.terminate(IrTerminator::Branch {
            condition: has_next,
            then_block: body_block,
            else_block: after_block,
        });

        self.current = body_block;
        let scope_depth = self.active_scopes.len();
        self.break_targets
            .push((after_block, condition_block, scope_depth));
        self.loop_edges.push(LoopEdges {
            depth: self.locals.len(),
            ..LoopEdges::default()
        });
        self.locals.push(HashMap::new());
        let item = self.fresh();
        self.emit(IrInstr::TryValue {
            dst: item,
            value: next,
            ty: element.clone(),
        });
        self.locals
            .last_mut()
            .expect("iterator loop scope")
            .insert(var.to_string(), item);
        let _ = self.lower_block_contents(body);
        self.locals.pop();
        self.break_targets.pop();
        let edges = self.loop_edges.pop().unwrap_or_default();
        let body_open = !self.terminated();
        let mut backedges = Vec::new();
        if body_open {
            backedges.push((self.current, self.snapshot_visible()));
            self.terminate(IrTerminator::Goto(condition_block));
        }
        backedges.extend(edges.continues);
        for (name, destination, initial) in &loop_phis {
            let mut incoming = vec![(preheader, *initial)];
            for (block, values) in &backedges {
                incoming.push((*block, values.get(name).copied().unwrap_or(*initial)));
            }
            self.patch_phi(*destination, incoming);
        }
        self.current = after_block;
        self.active_scopes.truncate(scope_depth);
        self.loop_exit_bindings(&loop_phis, condition_block, &edges.breaks);
    }

    /// Lowers a concrete record iterator through its `next() -> Option<T>`
    /// protocol. Generic/indirect iterators continue through the legacy IR
    /// nodes until their ABI is made explicit.
    fn lower_for_iterator(&mut self, var: &str, iter: &HirExpr, element: &Ty, body: &HirBlock) {
        let source = self.lower_expr(iter);
        self.lower_for_option_source(var, source, element, body, false);
    }

    fn lower_for_channel(&mut self, var: &str, iter: &HirExpr, element: &Ty, body: &HirBlock) {
        let source = self.lower_expr(iter);
        self.lower_for_option_source(var, source, element, body, true);
    }

    fn lower_for(&mut self, var: &str, iter: &HirExpr, body: &HirBlock) {
        if let HirKind::Range(start, kind, end, step) = &iter.kind {
            if start.ty == Ty::Int && end.ty == Ty::Int && iter.ty == Ty::Int {
                self.lower_for_range(var, start, *kind, end, step.as_deref(), body);
                return;
            }
        }
        if let Ty::List(element) = &iter.ty {
            let element = (**element).clone();
            self.lower_for_list(var, iter, &element, body);
            return;
        }
        if let Ty::Applied(name, args) = &iter.ty {
            if name == "Channel" && args.len() == 1 {
                self.lower_for_channel(var, iter, &args[0], body);
                return;
            }
        }
        if let Some(element) = self.iterator_element_type(&iter.ty) {
            self.lower_for_iterator(var, iter, &element, body);
            return;
        }
        let source = self.lower_expr(iter);
        let iterator = self.fresh();
        self.emit(IrInstr::IterInit {
            dst: iterator,
            source,
            ty: iter.ty.clone(),
        });

        let condition_block = self.new_block();
        let body_block = self.new_block();
        let after_block = self.new_block();
        self.terminate(IrTerminator::Goto(condition_block));

        self.current = condition_block;
        let has_next = self.fresh();
        self.emit(IrInstr::IterHasNext {
            dst: has_next,
            iter: iterator,
        });
        self.terminate(IrTerminator::Branch {
            condition: has_next,
            then_block: body_block,
            else_block: after_block,
        });

        self.current = body_block;
        let scope_depth = self.active_scopes.len();
        self.break_targets
            .push((after_block, condition_block, scope_depth));
        self.loop_edges.push(LoopEdges {
            depth: self.locals.len(),
            ..LoopEdges::default()
        });
        self.locals.push(HashMap::new());
        let item = self.fresh();
        self.emit(IrInstr::IterNext {
            dst: item,
            iter: iterator,
            ty: Ty::Unknown,
        });
        self.locals
            .last_mut()
            .expect("loop scope")
            .insert(var.to_string(), item);
        let _ = self.lower_block_contents(body);
        self.locals.pop();
        self.break_targets.pop();
        self.loop_edges.pop();
        if !self.terminated() {
            self.terminate(IrTerminator::Goto(condition_block));
        }
        self.current = after_block;
        self.active_scopes.truncate(scope_depth);
    }

    /// Names visible before a branch construct that some branch re-binds.
    fn assigned_names(before: &HashMap<String, ValueId>, texts: &[String]) -> Vec<String> {
        let mut names: Vec<String> = before
            .keys()
            .filter(|name| texts.iter().any(|text| assigned_in(text, name)))
            .cloned()
            .collect();
        names.sort();
        names
    }

    /// At a join block: give every re-bound variable a `Phi` over the branches
    /// that reach it (or reuse the single/common value).
    fn merge_branch_bindings(
        &mut self,
        names: &[String],
        before: &HashMap<String, ValueId>,
        edges: &[(BlockId, HashMap<String, ValueId>)],
    ) {
        for name in names {
            let Some(initial) = before.get(name).copied() else {
                continue;
            };
            let incoming: Vec<(BlockId, ValueId)> = edges
                .iter()
                .map(|(block, values)| (*block, values.get(name).copied().unwrap_or(initial)))
                .collect();
            let Some(&(_, first)) = incoming.first() else {
                continue;
            };
            if incoming.iter().all(|(_, value)| *value == first) {
                self.bind(name, first);
                continue;
            }
            let ty = self.known_value_type(initial).unwrap_or(Ty::Unknown);
            let merged = self.fresh();
            self.emit(IrInstr::Phi {
                dst: merged,
                incoming,
                ty,
            });
            self.bind(name, merged);
        }
    }

    fn lower_if(
        &mut self,
        condition: &HirExpr,
        then_block: &HirBlock,
        else_block: Option<&HirBlock>,
        ty: &Ty,
    ) -> ValueId {
        let condition_value = self.lower_expr(condition);
        let then_id = self.new_block();
        let else_id = self.new_block();
        let merge_id = self.new_block();
        self.terminate(IrTerminator::Branch {
            condition: condition_value,
            then_block: then_id,
            else_block: else_id,
        });

        let visible_before = self.snapshot_visible();
        let branch_texts = [format!("{then_block:?}"), format!("{else_block:?}")];
        let assigned = Self::assigned_names(&visible_before, &branch_texts);
        self.current = then_id;
        let then_result = self.lower_block(then_block);
        let then_open = !self.terminated();
        let then_predecessor = self.current;
        let then_values = self.snapshot_visible();
        let then_value =
            then_result.unwrap_or_else(|| if then_open { self.unit() } else { self.fresh() });
        if then_open {
            self.terminate(IrTerminator::Goto(merge_id));
        }
        self.restore_visible(&visible_before);

        self.current = else_id;
        let else_result = else_block.and_then(|block| self.lower_block(block));
        let else_open = !self.terminated();
        let else_predecessor = self.current;
        let else_values = self.snapshot_visible();
        let else_value =
            else_result.unwrap_or_else(|| if else_open { self.unit() } else { self.fresh() });
        if else_open {
            self.terminate(IrTerminator::Goto(merge_id));
        }

        self.current = merge_id;
        let mut incoming = Vec::new();
        let mut edges = Vec::new();
        if then_open {
            incoming.push((then_predecessor, then_value));
            edges.push((then_predecessor, then_values));
        }
        if else_open {
            incoming.push((else_predecessor, else_value));
            edges.push((else_predecessor, else_values));
        }
        self.merge_branch_bindings(&assigned, &visible_before, &edges);
        if *ty == Ty::Void {
            return self.unit();
        }
        let dst = self.fresh();
        self.emit(IrInstr::Phi {
            dst,
            incoming,
            ty: ty.clone(),
        });
        dst
    }

    fn lower_match(&mut self, subject: &HirExpr, arms: &[crate::hir::HirArm], ty: &Ty) -> ValueId {
        let subject_value = self.lower_expr(subject);
        let merge_block = self.new_block();
        let mut test_block = self.current;
        let mut incoming = Vec::new();
        let mut edges = Vec::new();
        let visible_before = self.snapshot_visible();
        // The scopes open when the match starts. An arm opens its own scope for the names its pattern binds, which may
        // shadow one of the match's variables; its edge records only the bindings of the scopes below it.
        let entry_depth = self.locals.len();
        let arm_texts: Vec<String> = arms.iter().map(|arm| format!("{:?}", arm.body)).collect();
        let assigned = Self::assigned_names(&visible_before, &arm_texts);

        for arm in arms {
            let arm_block = self.new_block();
            let next_test = self.new_block();
            self.current = test_block;
            let test = self.fresh();
            let mut enum_tests = Vec::new();
            let mut scalar_tests = Vec::new();
            self.enum_pattern_tests(
                &subject.ty,
                &arm.pattern,
                Vec::new(),
                &mut enum_tests,
                &mut scalar_tests,
            );
            // A test that would leave out a part of the pattern is not emitted: the C emitter refuses this text, and the
            // function goes to the next emitter.
            let pattern = if self.tests_whole_pattern(&subject.ty, &arm.pattern) {
                format!("{:?}", arm.pattern)
            } else {
                enum_tests.clear();
                scalar_tests.clear();
                "Unsupported".to_string()
            };
            self.emit(IrInstr::PatternTest {
                dst: test,
                subject: subject_value,
                pattern,
                enum_tests,
                scalar_tests,
            });
            self.terminate(IrTerminator::Branch {
                condition: test,
                then_block: arm_block,
                else_block: next_test,
            });

            self.current = arm_block;
            self.locals.push(HashMap::new());
            self.bind_pattern(subject_value, &arm.pattern, Vec::new());
            let body_block = if arm.guard.is_some() {
                self.new_block()
            } else {
                arm_block
            };
            if let Some(guard) = &arm.guard {
                let guard_value = self.lower_expr(guard);
                self.terminate(IrTerminator::Branch {
                    condition: guard_value,
                    then_block: body_block,
                    else_block: next_test,
                });
                self.current = body_block;
            }
            let body_value = self.lower_block_contents(&arm.body).unwrap_or_else(|| {
                if !self.terminated() {
                    self.unit()
                } else {
                    self.fresh()
                }
            });
            let body_open = !self.terminated();
            if body_open {
                incoming.push((self.current, body_value));
                edges.push((self.current, self.snapshot_visible_to(entry_depth)));
                self.terminate(IrTerminator::Goto(merge_block));
            }
            // The arm's scope ends first, so that the values go back to the match's own bindings.
            self.locals.pop();
            self.restore_visible(&visible_before);
            test_block = next_test;
        }

        self.current = test_block;
        if !self.terminated() {
            self.terminate(IrTerminator::Unreachable);
        }
        self.current = merge_block;
        self.merge_branch_bindings(&assigned, &visible_before, &edges);
        if *ty == Ty::Void {
            return self.unit();
        }
        let dst = self.fresh();
        self.emit(IrInstr::Phi {
            dst,
            incoming,
            ty: ty.clone(),
        });
        dst
    }

    /// Lowers the scalar `Result` combinators whose callback is an inline
    /// lambda. The callback is expanded into the corresponding success/error
    /// CFG branch instead of becoming an opaque closure value. This keeps the
    /// ownership boundary identical to `try`: the source wrapper is inspected
    /// once, its active payload is borrowed through `TryValue` or
    /// `TryErrorValue`, and the selected result is joined with a `Phi`.
    fn lower_result_combinator(
        &mut self,
        receiver: ValueId,
        receiver_ty: &Ty,
        method: &str,
        callback: &HirExpr,
        result_ty: &Ty,
    ) -> Option<ValueId> {
        let Ty::Applied(receiver_name, receiver_args) = receiver_ty else {
            return None;
        };
        let Ty::Applied(result_name, result_args) = result_ty else {
            return None;
        };
        if receiver_name != "Result"
            || result_name != "Result"
            || receiver_args.len() != 2
            || result_args.len() != 2
        {
            return None;
        }
        let HirKind::Lambda(lambda) = &callback.kind else {
            return None;
        };
        if lambda.params.len() != 1 {
            return None;
        }

        let normal_block = self.new_block();
        let error_block = self.new_block();
        let merge_block = self.new_block();
        let check = self.fresh();
        self.emit(IrInstr::TryCheck {
            dst: check,
            value: receiver,
        });
        self.terminate(IrTerminator::Branch {
            condition: check,
            then_block: normal_block,
            else_block: error_block,
        });

        self.current = normal_block;
        let normal_payload = self.fresh();
        self.emit(IrInstr::TryValue {
            dst: normal_payload,
            value: receiver,
            ty: receiver_args[0].clone(),
        });
        let normal_value = match method {
            "map" => {
                let mapped = self.lower_inline_lambda(&lambda.params, &lambda.body, normal_payload);
                let dst = self.fresh();
                self.emit(IrInstr::Call {
                    dst: Some(dst),
                    callee: "Ok".to_string(),
                    args: vec![mapped],
                    ty: result_ty.clone(),
                });
                dst
            }
            "map_err" => {
                let dst = self.fresh();
                self.emit(IrInstr::Call {
                    dst: Some(dst),
                    callee: "Ok".to_string(),
                    args: vec![normal_payload],
                    ty: result_ty.clone(),
                });
                dst
            }
            "then" => self.lower_inline_lambda(&lambda.params, &lambda.body, normal_payload),
            _ => return None,
        };
        let normal_predecessor = self.current;
        let normal_open = !self.terminated();
        if normal_open {
            self.terminate(IrTerminator::Goto(merge_block));
        }

        self.current = error_block;
        let error_payload = self.fresh();
        self.emit(IrInstr::TryErrorValue {
            dst: error_payload,
            value: receiver,
            ty: receiver_args[1].clone(),
        });
        let error_value = match method {
            "map" | "then" => {
                let dst = self.fresh();
                self.emit(IrInstr::Call {
                    dst: Some(dst),
                    callee: "Err".to_string(),
                    args: vec![error_payload],
                    ty: result_ty.clone(),
                });
                dst
            }
            "map_err" => {
                let mapped = self.lower_inline_lambda(&lambda.params, &lambda.body, error_payload);
                let dst = self.fresh();
                self.emit(IrInstr::Call {
                    dst: Some(dst),
                    callee: "Err".to_string(),
                    args: vec![mapped],
                    ty: result_ty.clone(),
                });
                dst
            }
            _ => return None,
        };
        let error_predecessor = self.current;
        let error_open = !self.terminated();
        if error_open {
            self.terminate(IrTerminator::Goto(merge_block));
        }

        self.current = merge_block;
        let mut incoming = Vec::new();
        if normal_open {
            incoming.push((normal_predecessor, normal_value));
        }
        if error_open {
            incoming.push((error_predecessor, error_value));
        }
        if incoming.is_empty() {
            return Some(self.unit());
        }
        if incoming.len() == 1 {
            return Some(incoming[0].1);
        }
        let dst = self.fresh();
        self.emit(IrInstr::Phi {
            dst,
            incoming,
            ty: result_ty.clone(),
        });
        Some(dst)
    }

    /// The `Option` counterpart of `lower_result_combinator`. `TryError`
    /// materializes the `None` branch with the output element type, so the
    /// same ownership machinery covers both `Option<T>` and `Option<String>`.
    fn lower_option_combinator(
        &mut self,
        receiver: ValueId,
        receiver_ty: &Ty,
        method: &str,
        callback: &HirExpr,
        option_ty: &Ty,
    ) -> Option<ValueId> {
        let Ty::Applied(receiver_name, receiver_args) = receiver_ty else {
            return None;
        };
        let Ty::Applied(option_name, option_args) = option_ty else {
            return None;
        };
        if receiver_name != "Option"
            || option_name != "Option"
            || receiver_args.len() != 1
            || option_args.len() != 1
            || !matches!(method, "map" | "then")
        {
            return None;
        }
        let HirKind::Lambda(lambda) = &callback.kind else {
            return None;
        };
        if lambda.params.len() != 1 {
            return None;
        }

        let some_block = self.new_block();
        let none_block = self.new_block();
        let merge_block = self.new_block();
        let check = self.fresh();
        self.emit(IrInstr::TryCheck {
            dst: check,
            value: receiver,
        });
        self.terminate(IrTerminator::Branch {
            condition: check,
            then_block: some_block,
            else_block: none_block,
        });

        self.current = some_block;
        let payload = self.fresh();
        self.emit(IrInstr::TryValue {
            dst: payload,
            value: receiver,
            ty: receiver_args[0].clone(),
        });
        let some_value = self.lower_inline_lambda(&lambda.params, &lambda.body, payload);
        let mapped = if method == "map" {
            let dst = self.fresh();
            self.emit(IrInstr::Call {
                dst: Some(dst),
                callee: "Some".to_string(),
                args: vec![some_value],
                ty: option_ty.clone(),
            });
            dst
        } else {
            some_value
        };
        let some_predecessor = self.current;
        let some_open = !self.terminated();
        if some_open {
            self.terminate(IrTerminator::Goto(merge_block));
        }

        self.current = none_block;
        let none_value = self.fresh();
        self.emit(IrInstr::TryError {
            dst: none_value,
            value: receiver,
            ty: option_ty.clone(),
        });
        let none_predecessor = self.current;
        let none_open = !self.terminated();
        if none_open {
            self.terminate(IrTerminator::Goto(merge_block));
        }

        self.current = merge_block;
        let mut incoming = Vec::new();
        if some_open {
            incoming.push((some_predecessor, mapped));
        }
        if none_open {
            incoming.push((none_predecessor, none_value));
        }
        if incoming.is_empty() {
            return Some(self.unit());
        }
        if incoming.len() == 1 {
            return Some(incoming[0].1);
        }
        let dst = self.fresh();
        self.emit(IrInstr::Phi {
            dst,
            incoming,
            ty: option_ty.clone(),
        });
        Some(dst)
    }

    fn lower_inline_lambda(
        &mut self,
        params: &[String],
        body: &HirBlock,
        argument: ValueId,
    ) -> ValueId {
        self.locals.push(HashMap::new());
        self.locals
            .last_mut()
            .expect("inline lambda scope")
            .insert(params[0].clone(), argument);
        let value = self.lower_block(body).unwrap_or_else(|| self.unit());
        self.locals.pop();
        value
    }

    fn bind_pattern(&mut self, subject: ValueId, pattern: &crate::ast::Pattern, path: Vec<String>) {
        match pattern {
            crate::ast::Pattern::Ident(name) if name == "None" => {}
            crate::ast::Pattern::Ident(name) => {
                let subject_ty = self.known_value_type(subject).unwrap_or(Ty::Unknown);
                let ty = if path.is_empty() {
                    subject_ty
                } else if path
                    .iter()
                    .all(|part| part.starts_with("__ostrin_enum_field__"))
                {
                    self.pattern_path_type(subject_ty.clone(), &path)
                        .unwrap_or(Ty::Unknown)
                } else {
                    match &subject_ty {
                        Ty::Applied(name, args)
                            if name == "Option" && args.len() == 1 && path.len() == 1 =>
                        {
                            args[0].clone()
                        }
                        Ty::Applied(name, args)
                            if name == "Result" && args.len() == 2 && path.len() == 2 =>
                        {
                            match path[0].as_str() {
                                "Ok" => args[0].clone(),
                                "Err" => args[1].clone(),
                                _ => Ty::Unknown,
                            }
                        }
                        _ if path.len() == 1 => self
                            .record_field_type(&subject_ty, &path[0])
                            .or_else(|| {
                                let encoded = path[0].strip_prefix("__ostrin_enum_field__")?;
                                let (variant, index) = encoded.rsplit_once("__")?;
                                let index = index.parse::<usize>().ok()?;
                                let Ty::Named(enum_name) = &subject_ty else {
                                    return None;
                                };
                                self.enum_variants
                                    .get(&(enum_name.clone(), variant.to_string()))
                                    .and_then(|fields| fields.get(index))
                                    .map(|(_, ty)| ty.clone())
                            })
                            .unwrap_or(Ty::Unknown),
                        _ => Ty::Unknown,
                    }
                };
                let dst = self.fresh();
                self.emit(IrInstr::PatternBind {
                    dst,
                    subject,
                    name: name.clone(),
                    path,
                    ty,
                });
                self.locals
                    .last_mut()
                    .expect("match scope")
                    .insert(name.clone(), dst);
            }
            crate::ast::Pattern::Variant(pattern_variant, fields) => {
                // Keep the declaration position and constructor name in the
                // path for plain enum payloads.  The C ABI stores positional
                // fields as `f0`, `f1`, ... while the source pattern uses its
                // binding names (`Rectangle(width, height)`), so the emitter
                // cannot recover the union member from the binding name alone.
                // Records and the built-in Option/Result wrappers retain their
                // existing field paths.
                let plain_enum = self
                    .known_value_type(subject)
                    .and_then(|subject_ty| self.pattern_path_type(subject_ty, &path))
                    .is_some_and(|current_ty| self.is_declared_enum(&current_ty));
                let result_variant = if path.is_empty() {
                    matches!(
                        self.known_value_type(subject),
                        Some(Ty::Applied(name, args)) if name == "Result" && args.len() == 2
                    )
                } else {
                    false
                };
                let variant_name = match pattern {
                    crate::ast::Pattern::Variant(name, _) if result_variant => Some(name.clone()),
                    _ => None,
                };
                let declared = self
                    .known_value_type(subject)
                    .and_then(|subject_ty| self.pattern_path_type(subject_ty, &path))
                    .and_then(|ty| self.enum_variant_fields(&ty, pattern_variant))
                    .unwrap_or_default();
                for (index, (field, subpattern)) in fields.iter().enumerate() {
                    let index = field_position(&declared, field, index);
                    let mut nested = path.clone();
                    if let Some(variant) = &variant_name {
                        nested.push(variant.clone());
                    }
                    if plain_enum {
                        nested.push(format!("__ostrin_enum_field__{pattern_variant}__{index}"));
                    } else {
                        nested.push(field.clone());
                    }
                    self.bind_pattern(subject, subpattern, nested);
                }
            }
            crate::ast::Pattern::Wildcard
            | crate::ast::Pattern::Literal(_)
            | crate::ast::Pattern::Range(..) => {}
        }
    }

    fn lower_expr(&mut self, expression: &HirExpr) -> ValueId {
        match &expression.kind {
            HirKind::Int(value) => self.const_value(value.to_string(), expression.ty.clone()),
            HirKind::Sized(value, _) => self.const_value(value.to_string(), expression.ty.clone()),
            HirKind::Float(value) => self.const_value(format!("{value:?}"), expression.ty.clone()),
            HirKind::Float32(value) => {
                self.const_value(format!("{value:?}f32"), expression.ty.clone())
            }
            // Keep the source string unescaped in the IR. Each backend owns
            // the final literal encoding; the C emitter uses the same helper
            // as the HIR emitter instead of assuming Rust debug escaping is
            // valid C for every Unicode/control character.
            HirKind::Str(value) => self.const_value(value.clone(), expression.ty.clone()),
            HirKind::Char(value) => self.const_value(format!("{value:?}"), expression.ty.clone()),
            HirKind::Bool(value) => self.const_value(value.to_string(), expression.ty.clone()),
            HirKind::Unit(value, unit) => {
                let value = self.lower_expr(value);
                let dst = self.fresh();
                self.emit(IrInstr::Opaque {
                    dst: Some(dst),
                    op: format!("unit<{unit}>"),
                    inputs: vec![value],
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Local(name) => self.lookup(name).unwrap_or_else(|| {
                let dst = self.fresh();
                self.emit(IrInstr::Opaque {
                    dst: Some(dst),
                    op: format!("unbound_local<{name}>"),
                    inputs: Vec::new(),
                    ty: expression.ty.clone(),
                });
                dst
            }),
            HirKind::Global(name) => {
                let dst = self.fresh();
                self.emit(IrInstr::Global {
                    dst,
                    name: name.clone(),
                    ty: expression.ty.clone(),
                });
                if matches!(expression.ty, Ty::Fn(_, _)) {
                    self.function_globals.insert(dst, name.clone());
                }
                dst
            }
            HirKind::Unary(UnaryOp::Neg, operand)
                if matches!(
                    &operand.kind,
                    HirKind::Sized(value, kind)
                        if kind.is_signed() && *value == -kind.min()
                ) =>
            {
                // Match the checker/interpreter/native AST special case for
                // literals such as `-128i8`: the magnitude is represented by
                // the child literal, while the negated minimum is valid in
                // the signed target type.
                let HirKind::Sized(_, kind) = &operand.kind else {
                    unreachable!()
                };
                self.const_value(kind.min().to_string(), expression.ty.clone())
            }
            HirKind::Unary(op, operand) => {
                let operand = self.lower_expr(operand);
                let dst = self.fresh();
                self.emit(IrInstr::Unary {
                    dst,
                    op: *op,
                    operand,
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Binary(op, left_expr, right_expr)
                if matches!(op, BinOp::And | BinOp::Or)
                    && left_expr.ty == Ty::Bool
                    && right_expr.ty == Ty::Bool =>
            {
                // Short-circuit: the right operand only runs when the left one
                // does not already decide the result.
                let left = self.lower_expr(left_expr);
                let left_block = self.current;
                let right_block = self.new_block();
                let merge_block = self.new_block();
                let (then_block, else_block) = if *op == BinOp::And {
                    (right_block, merge_block)
                } else {
                    (merge_block, right_block)
                };
                self.terminate(IrTerminator::Branch {
                    condition: left,
                    then_block,
                    else_block,
                });
                self.current = right_block;
                let right = self.lower_expr(right_expr);
                let right_end = self.current;
                self.terminate(IrTerminator::Goto(merge_block));
                self.current = merge_block;
                let dst = self.fresh();
                self.emit(IrInstr::Phi {
                    dst,
                    incoming: vec![(left_block, left), (right_end, right)],
                    ty: Ty::Bool,
                });
                dst
            }
            HirKind::Binary(op, left, right) => {
                let left = self.lower_expr(left);
                let right = self.lower_expr(right);
                let dst = self.fresh();
                // Handler lambdas can introduce a parameter whose type is
                // known to the enclosing `Result`, while the HIR expression
                // itself still carries `Unknown`. Recover the scalar result
                // here so the native emitter can keep the handler in IR.
                let ty = if expression.ty != Ty::Unknown {
                    expression.ty.clone()
                } else {
                    let left_ty = self.known_value_type(left).unwrap_or(Ty::Unknown);
                    let right_ty = self.known_value_type(right).unwrap_or(Ty::Unknown);
                    match op {
                        BinOp::Eq
                        | BinOp::NotEq
                        | BinOp::Lt
                        | BinOp::Gt
                        | BinOp::LtEq
                        | BinOp::GtEq
                            if left_ty == right_ty && left_ty != Ty::Unknown =>
                        {
                            Ty::Bool
                        }
                        BinOp::Add if left_ty == Ty::String && right_ty == Ty::String => Ty::String,
                        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem
                            if left_ty == right_ty && left_ty != Ty::Unknown =>
                        {
                            left_ty
                        }
                        _ => Ty::Unknown,
                    }
                };
                self.emit(IrInstr::Binary {
                    dst,
                    op: *op,
                    left,
                    right,
                    ty,
                });
                dst
            }
            HirKind::Range(start, kind, end, step) => {
                let mut inputs = vec![self.lower_expr(start), self.lower_expr(end)];
                if let Some(step) = step {
                    inputs.push(self.lower_expr(step));
                }
                let dst = self.fresh();
                self.emit(IrInstr::Opaque {
                    dst: Some(dst),
                    op: format!("range<{kind:?}>"),
                    inputs,
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Call { callee, args, .. } => {
                let static_callee = match &callee.kind {
                    HirKind::Global(name) => Some(name.clone()),
                    _ => None,
                };
                let callee_value = (!static_callee.is_some()).then(|| self.lower_expr(callee));
                let args: Vec<ValueId> =
                    args.iter().map(|arg| self.lower_expr(&arg.value)).collect();
                let dst = if expression.ty == Ty::Void {
                    None
                } else {
                    Some(self.fresh())
                };
                if let Some(callee) = static_callee {
                    self.emit(IrInstr::Call {
                        dst,
                        callee,
                        args,
                        ty: expression.ty.clone(),
                    });
                } else {
                    self.emit(IrInstr::ClosureCall {
                        dst,
                        callee: callee_value.expect("dynamic callee lowered above"),
                        args,
                        ty: expression.ty.clone(),
                    });
                }
                dst.unwrap_or_else(|| self.unit())
            }
            HirKind::MethodCall {
                recv, method, args, ..
            } => {
                if let Some(value) = self.lower_lazy_fallback(recv, method, args, &expression.ty) {
                    return value;
                }
                let receiver = self.lower_expr(recv);
                if args.len() == 1
                    && args[0].name.is_none()
                    && matches!(method.as_str(), "map" | "map_err" | "then")
                {
                    if let Some(value) = self.lower_option_combinator(
                        receiver,
                        &recv.ty,
                        method,
                        &args[0].value,
                        &expression.ty,
                    ) {
                        return value;
                    }
                    if let Some(value) = self.lower_result_combinator(
                        receiver,
                        &recv.ty,
                        method,
                        &args[0].value,
                        &expression.ty,
                    ) {
                        return value;
                    }
                }
                let args: Vec<ValueId> =
                    args.iter().map(|arg| self.lower_expr(&arg.value)).collect();
                match (method.as_str(), args.as_slice()) {
                    ("send", [value]) => {
                        self.emit(IrInstr::ChannelSend {
                            channel: receiver,
                            value: *value,
                        });
                        self.unit()
                    }
                    ("receive", []) => {
                        let dst = self.fresh();
                        self.emit(IrInstr::ChannelReceive {
                            dst,
                            channel: receiver,
                            ty: expression.ty.clone(),
                        });
                        dst
                    }
                    ("close", []) => {
                        self.emit(IrInstr::ChannelClose { channel: receiver });
                        self.unit()
                    }
                    ("join", []) => {
                        let dst = self.fresh();
                        self.emit(IrInstr::TaskJoin {
                            dst,
                            task: receiver,
                            ty: expression.ty.clone(),
                        });
                        dst
                    }
                    _ => {
                        let dst = if expression.ty == Ty::Void {
                            None
                        } else {
                            Some(self.fresh())
                        };
                        if let Ty::Dyn(trait_name) = &recv.ty {
                            self.emit(IrInstr::DynCall {
                                dst,
                                trait_name: trait_name.clone(),
                                method: method.clone(),
                                receiver,
                                args,
                                ty: expression.ty.clone(),
                            });
                        } else {
                            self.emit(IrInstr::MethodCall {
                                dst,
                                method: method.clone(),
                                receiver,
                                args,
                                ty: expression.ty.clone(),
                            });
                        }
                        dst.unwrap_or_else(|| self.unit())
                    }
                }
            }
            HirKind::Field(object, field) => {
                let object = self.lower_expr(object);
                let dst = self.fresh();
                self.emit(IrInstr::Field {
                    dst,
                    object,
                    field: field.clone(),
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Index(object, index) => {
                let object = self.lower_expr(object);
                if let HirKind::Range(start, kind, end, step) = &index.kind {
                    // Keep range indexing explicit in the IR.  The endpoint
                    // type is still `Int` in the language, so preserving the
                    // range kind here avoids losing the slice shape before
                    // the native backend sees the operation.
                    let mut inputs = vec![object, self.lower_expr(start), self.lower_expr(end)];
                    if let Some(step) = step {
                        inputs.push(self.lower_expr(step));
                    }
                    let dst = self.fresh();
                    self.emit(IrInstr::Opaque {
                        dst: Some(dst),
                        op: format!("index_range<{kind:?}>"),
                        inputs,
                        ty: expression.ty.clone(),
                    });
                    return dst;
                }
                let index = self.lower_expr(index);
                let dst = self.fresh();
                self.emit(IrInstr::Index {
                    dst,
                    object,
                    index,
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::If(condition, then_block, else_block) => {
                self.lower_if(condition, then_block, else_block.as_ref(), &expression.ty)
            }
            HirKind::Block(block) => self.lower_block(block).unwrap_or_else(|| self.unit()),
            // Native code gets its loops from `native_forms`, as a `while`.
            HirKind::Loop(_) => {
                let dst = self.fresh();
                self.emit(IrInstr::Opaque {
                    dst: Some(dst),
                    op: "loop".to_string(),
                    inputs: Vec::new(),
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Lambda(lambda) => self.lower_lambda(expression, lambda),
            HirKind::List(values) | HirKind::Set(values) => {
                let element = match &expression.ty {
                    Ty::List(element) | Ty::Set(element) => element.as_ref(),
                    _ => unreachable!("list/set HIR expression must have a collection type"),
                };
                let fields = values
                    .iter()
                    .map(|value| self.lower_collection_element(value, element))
                    .collect();
                let dst = self.fresh();
                self.emit(IrInstr::Aggregate {
                    dst,
                    kind: "collection".to_string(),
                    fields,
                    field_names: Vec::new(),
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Map(values) => {
                let fields = values
                    .iter()
                    .flat_map(|(key, value)| [self.lower_expr(key), self.lower_expr(value)])
                    .collect();
                let dst = self.fresh();
                self.emit(IrInstr::Aggregate {
                    dst,
                    kind: "map".to_string(),
                    fields,
                    field_names: Vec::new(),
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::EmptyCollection(name, _) => {
                let dst = self.fresh();
                self.emit(IrInstr::Aggregate {
                    dst,
                    kind: format!("empty_{name}"),
                    fields: Vec::new(),
                    field_names: Vec::new(),
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Try(value, handler) => {
                self.lower_try(value, handler.as_deref(), &expression.ty)
            }
            HirKind::Within(value, unit) => {
                let value = self.lower_expr(value);
                let (op, inputs) = match &unit.kind {
                    HirKind::Range(start, kind, end, _) => (
                        format!("within<{kind:?}>"),
                        vec![value, self.lower_expr(start), self.lower_expr(end)],
                    ),
                    _ => ("within".to_string(), vec![value, self.lower_expr(unit)]),
                };
                let dst = self.fresh();
                self.emit(IrInstr::Opaque {
                    dst: Some(dst),
                    op,
                    inputs,
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Approximately(value, expected, tolerance) => {
                let inputs = vec![
                    self.lower_expr(value),
                    self.lower_expr(expected),
                    self.lower_expr(tolerance),
                ];
                let dst = self.fresh();
                self.emit(IrInstr::Opaque {
                    dst: Some(dst),
                    op: "approximately".to_string(),
                    inputs,
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::As(value, target) => {
                let value = self.lower_expr(value);
                let dst = self.fresh();
                self.emit(IrInstr::Opaque {
                    dst: Some(dst),
                    op: format!("as<{target}>"),
                    inputs: vec![value],
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::DynCoerce(value) => {
                let source = self.lower_expr(value);
                let dst = self.fresh();
                self.emit(IrInstr::DynBox {
                    dst,
                    source,
                    source_ty: value.ty.clone(),
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Record { name, fields, .. } => {
                let field_names = fields.iter().map(|(name, _)| name.clone()).collect();
                let fields = fields
                    .iter()
                    .map(|(_, value)| self.lower_expr(value))
                    .collect();
                let dst = self.fresh();
                self.emit(IrInstr::Aggregate {
                    dst,
                    kind: format!("record<{name}>"),
                    fields,
                    field_names,
                    ty: expression.ty.clone(),
                });
                dst
            }
            HirKind::Match(subject, arms) => self.lower_match(subject, arms, &expression.ty),
            HirKind::Spawn(block) => self.lower_spawn(block, false, &expression.ty),
            HirKind::SpawnScope(block) => self.lower_spawn_scope(block, &expression.ty),
            HirKind::Channel(_, capacity) => {
                let capacity = capacity.as_ref().map(|capacity| self.lower_expr(capacity));
                let dst = self.fresh();
                self.emit(IrInstr::ChannelNew {
                    dst,
                    capacity,
                    ty: expression.ty.clone(),
                });
                dst
            }
        }
    }

    fn lower_try(&mut self, value: &HirExpr, handler: Option<&HirExpr>, ty: &Ty) -> ValueId {
        let value = self.lower_expr(value);
        let normal_block = self.new_block();
        let catch_block = self.new_block();
        let merge_block = self.new_block();
        let check = self.fresh();
        self.emit(IrInstr::TryCheck { dst: check, value });
        self.terminate(IrTerminator::Branch {
            condition: check,
            then_block: normal_block,
            else_block: catch_block,
        });

        self.current = normal_block;
        let normal = self.fresh();
        self.emit(IrInstr::TryValue {
            dst: normal,
            value,
            ty: ty.clone(),
        });
        self.terminate(IrTerminator::Goto(merge_block));

        self.current = catch_block;
        let catch_incoming = if let Some(handler) = handler {
            let error_ty = match self.known_value_type(value) {
                Some(Ty::Applied(name, args)) if name == "Result" && args.len() == 2 => {
                    args[1].clone()
                }
                _ => Ty::Unknown,
            };
            let error = self.fresh();
            self.emit(IrInstr::TryErrorValue {
                dst: error,
                value,
                ty: error_ty,
            });
            let mapped_ty = match &self.function.ret {
                Ty::Applied(name, args) if name == "Result" && args.len() == 2 => args[1].clone(),
                _ => Ty::Unknown,
            };
            let mapped = if let HirKind::Lambda(lambda) = &handler.kind {
                if let Some(parameter) = lambda.params.first() {
                    self.locals.push(HashMap::new());
                    self.locals
                        .last_mut()
                        .expect("handler scope")
                        .insert(parameter.clone(), error);
                    let mapped = match self.lower_block(&lambda.body) {
                        Some(mapped) => mapped,
                        None if self.terminated() => self.fresh(),
                        None => self.unit(),
                    };
                    self.locals.pop();
                    mapped
                } else {
                    self.lower_expr(handler)
                }
            } else if let HirKind::Global(name) = &handler.kind {
                let mapped = self.fresh();
                self.emit(IrInstr::Call {
                    dst: Some(mapped),
                    callee: name.clone(),
                    args: vec![error],
                    ty: mapped_ty,
                });
                mapped
            } else if let HirKind::Local(name) = &handler.kind {
                let callee = self
                    .lookup(name)
                    .and_then(|value| self.function_globals.get(&value).cloned());
                if let Some(callee) = callee {
                    let mapped = self.fresh();
                    self.emit(IrInstr::Call {
                        dst: Some(mapped),
                        callee,
                        args: vec![error],
                        ty: mapped_ty,
                    });
                    mapped
                } else {
                    let callee = self.lower_expr(handler);
                    let mapped = self.fresh();
                    self.emit(IrInstr::ClosureCall {
                        dst: Some(mapped),
                        callee,
                        args: vec![error],
                        ty: mapped_ty,
                    });
                    mapped
                }
            } else {
                let callee = self.lower_expr(handler);
                let mapped = self.fresh();
                self.emit(IrInstr::ClosureCall {
                    dst: Some(mapped),
                    callee,
                    args: vec![error],
                    ty: mapped_ty,
                });
                mapped
            };
            if !self.terminated() {
                let propagated = self.fresh();
                self.emit(IrInstr::Call {
                    dst: Some(propagated),
                    callee: "Err".to_string(),
                    args: vec![mapped],
                    ty: self.function.ret.clone(),
                });
                self.terminate(IrTerminator::Return(Some(propagated)));
            }
            None
        } else {
            let propagated = self.fresh();
            self.emit(IrInstr::TryError {
                dst: propagated,
                value,
                ty: self.function.ret.clone(),
            });
            self.terminate(IrTerminator::Return(Some(propagated)));
            None
        };

        self.current = merge_block;
        let dst = self.fresh();
        let mut incoming = vec![(normal_block, normal)];
        if let Some((catch_predecessor, caught)) = catch_incoming {
            incoming.push((catch_predecessor, caught));
        }
        self.emit(IrInstr::Phi {
            dst,
            incoming,
            ty: ty.clone(),
        });
        dst
    }

    fn lower_spawn(&mut self, block: &HirBlock, scoped: bool, ty: &Ty) -> ValueId {
        debug_assert!(!scoped);
        let caller = self.current;
        let caller_locals = self.locals.clone();
        let region = self.new_block();
        self.current = region;
        self.locals = caller_locals.clone();
        self.region_depth += 1;
        let result = self.lower_block(block);
        self.region_depth -= 1;
        if !self.terminated() {
            self.terminate(IrTerminator::RegionReturn(result));
        }
        self.locals = caller_locals;
        self.current = caller;
        let dst = self.fresh();
        self.emit(IrInstr::Spawn {
            dst,
            region,
            scoped,
            ty: ty.clone(),
        });
        dst
    }

    fn lower_spawn_scope(&mut self, block: &HirBlock, ty: &Ty) -> ValueId {
        let scope = self.fresh_scope();
        self.emit(IrInstr::Opaque {
            dst: None,
            op: format!("scope_begin<{scope}>"),
            inputs: Vec::new(),
            ty: Ty::Void,
        });
        self.active_scopes.push(scope);
        let result = self.lower_block(block);
        self.active_scopes.pop();
        if !self.terminated() {
            self.emit_scope_end(scope);
        }
        result.unwrap_or_else(|| {
            if *ty == Ty::Void {
                self.unit()
            } else {
                self.fresh()
            }
        })
    }
}

pub fn defined_value_type(instruction: &IrInstr) -> Option<(ValueId, Ty)> {
    match instruction {
        IrInstr::Param { dst, ty, .. }
        | IrInstr::Const { dst, ty, .. }
        | IrInstr::Global { dst, ty, .. }
        | IrInstr::Move { dst, ty, .. }
        | IrInstr::DynBox { dst, ty, .. }
        | IrInstr::Unary { dst, ty, .. }
        | IrInstr::Binary { dst, ty, .. }
        | IrInstr::Field { dst, ty, .. }
        | IrInstr::Index { dst, ty, .. }
        | IrInstr::Aggregate { dst, ty, .. }
        | IrInstr::IterInit { dst, ty, .. }
        | IrInstr::IterNext { dst, ty, .. }
        | IrInstr::ClosureMake { dst, ty, .. }
        | IrInstr::PatternBind { dst, ty, .. }
        | IrInstr::TryValue { dst, ty, .. }
        | IrInstr::TryError { dst, ty, .. }
        | IrInstr::TryErrorValue { dst, ty, .. }
        | IrInstr::Spawn { dst, ty, .. }
        | IrInstr::ChannelNew { dst, ty, .. }
        | IrInstr::ChannelReceive { dst, ty, .. }
        | IrInstr::TaskJoin { dst, ty, .. }
        | IrInstr::LocalGet { dst, ty, .. }
        | IrInstr::Phi { dst, ty, .. } => Some((*dst, ty.clone())),
        IrInstr::PatternTest { dst, .. }
        | IrInstr::TryCheck { dst, .. }
        | IrInstr::IterHasNext { dst, .. } => Some((*dst, Ty::Bool)),
        IrInstr::Call {
            dst: Some(dst), ty, ..
        }
        | IrInstr::ClosureCall {
            dst: Some(dst), ty, ..
        }
        | IrInstr::MethodCall {
            dst: Some(dst), ty, ..
        }
        | IrInstr::DynCall {
            dst: Some(dst), ty, ..
        }
        | IrInstr::Opaque {
            dst: Some(dst), ty, ..
        } => Some((*dst, ty.clone())),
        IrInstr::StoreLocal { .. }
        | IrInstr::LocalSet { .. }
        | IrInstr::FieldStore { .. }
        | IrInstr::Call { dst: None, .. }
        | IrInstr::ClosureCall { dst: None, .. }
        | IrInstr::MethodCall { dst: None, .. }
        | IrInstr::DynCall { dst: None, .. }
        | IrInstr::Opaque { dst: None, .. }
        | IrInstr::ChannelSend { .. }
        | IrInstr::ChannelClose { .. }
        | IrInstr::Retain { .. }
        | IrInstr::Release { .. } => None,
    }
}

/// Conservative check (via the HIR debug form) that `name` is re-bound by an
/// assignment somewhere in `text`; unassigned variables need no loop `Phi`.
fn assigned_in(text: &str, name: &str) -> bool {
    text.contains(&format!("Assign {{ name: {name:?}"))
}

fn substitute_type_generics(ty: Ty, substitutions: &HashMap<String, Ty>) -> Ty {
    match ty {
        Ty::Named(name) => substitutions.get(&name).cloned().unwrap_or(Ty::Named(name)),
        Ty::List(inner) => Ty::List(Box::new(substitute_type_generics(*inner, substitutions))),
        Ty::Map(key, value) => Ty::Map(
            Box::new(substitute_type_generics(*key, substitutions)),
            Box::new(substitute_type_generics(*value, substitutions)),
        ),
        Ty::Set(inner) => Ty::Set(Box::new(substitute_type_generics(*inner, substitutions))),
        Ty::Applied(name, args) => Ty::Applied(
            name,
            args.into_iter()
                .map(|arg| substitute_type_generics(arg, substitutions))
                .collect(),
        ),
        Ty::Fn(params, ret) => Ty::Fn(
            params
                .into_iter()
                .map(|param| substitute_type_generics(param, substitutions))
                .collect(),
            Box::new(substitute_type_generics(*ret, substitutions)),
        ),
        other => other,
    }
}

pub fn lower(program: &HirProgram) -> IrProgram {
    IrProgram {
        functions: program
            .functions
            .iter()
            .map(|function| {
                lower_function(
                    function,
                    &program.iterator_items,
                    &program.record_fields,
                    &program.type_generics,
                    &program.enum_variants,
                )
            })
            .collect(),
    }
}

fn lower_function(
    function: &HirFunction,
    iterator_items: &HashMap<String, IteratorInfo>,
    record_fields: &HashMap<String, Vec<(String, Ty)>>,
    type_generics: &HashMap<String, Vec<String>>,
    enum_variants: &HashMap<(String, String), Vec<(Option<String>, Ty)>>,
) -> IrFunction {
    let mut builder = Builder::new(
        function,
        iterator_items,
        record_fields,
        type_generics,
        enum_variants,
    );
    for (index, (name, ty)) in function.params.iter().enumerate() {
        let value = builder.fresh();
        builder.emit(IrInstr::Param {
            dst: value,
            index,
            name: name.clone(),
            ty: ty.clone(),
        });
        builder.locals[0].insert(name.clone(), value);
    }
    let tail = builder.lower_block(&function.body);
    if !builder.terminated() {
        builder.terminate(IrTerminator::Return(tail));
    }
    for block in &mut builder.function.blocks {
        if block.terminator.is_none() {
            block.terminator = Some(IrTerminator::Unreachable);
        }
    }
    builder.function
}

fn match_iterator_type(
    patterns: &[Ty],
    actuals: &[Ty],
    substitutions: &mut HashMap<String, Ty>,
) -> bool {
    patterns
        .iter()
        .zip(actuals)
        .all(|(pattern, actual)| match_iterator_type_one(pattern, actual, substitutions))
}

fn match_iterator_type_one(
    pattern: &Ty,
    actual: &Ty,
    substitutions: &mut HashMap<String, Ty>,
) -> bool {
    match (pattern, actual) {
        (Ty::Generic(name), actual) => match substitutions.get(name) {
            Some(bound) => bound == actual,
            None => {
                substitutions.insert(name.clone(), actual.clone());
                true
            }
        },
        (Ty::Applied(a, aa), Ty::Applied(b, ba)) => {
            a == b && aa.len() == ba.len() && match_iterator_type(aa, ba, substitutions)
        }
        (Ty::List(a), Ty::List(b)) | (Ty::Set(a), Ty::Set(b)) => {
            match_iterator_type_one(a, b, substitutions)
        }
        (Ty::Map(ak, av), Ty::Map(bk, bv)) => {
            match_iterator_type_one(ak, bk, substitutions)
                && match_iterator_type_one(av, bv, substitutions)
        }
        (Ty::Fn(ap, ar), Ty::Fn(bp, br)) => {
            ap.len() == bp.len()
                && match_iterator_type(ap, bp, substitutions)
                && match_iterator_type_one(ar, br, substitutions)
        }
        (a, b) => a == b,
    }
}

fn substitute_iterator_type(ty: &Ty, substitutions: &HashMap<String, Ty>) -> Ty {
    match ty {
        Ty::Generic(name) => substitutions
            .get(name)
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        Ty::List(inner) => Ty::List(Box::new(substitute_iterator_type(inner, substitutions))),
        Ty::Set(inner) => Ty::Set(Box::new(substitute_iterator_type(inner, substitutions))),
        Ty::Map(key, value) => Ty::Map(
            Box::new(substitute_iterator_type(key, substitutions)),
            Box::new(substitute_iterator_type(value, substitutions)),
        ),
        Ty::Applied(name, args) => Ty::Applied(
            name.clone(),
            args.iter()
                .map(|arg| substitute_iterator_type(arg, substitutions))
                .collect(),
        ),
        Ty::Fn(params, ret) => Ty::Fn(
            params
                .iter()
                .map(|param| substitute_iterator_type(param, substitutions))
                .collect(),
            Box::new(substitute_iterator_type(ret, substitutions)),
        ),
        _ => ty.clone(),
    }
}

fn collect_lambda_locals_block(
    block: &HirBlock,
    bound: &mut HashSet<String>,
    used: &mut HashSet<String>,
) {
    for statement in &block.stmts {
        match statement {
            HirStmt::Let { name, value, .. } => {
                collect_lambda_locals_expr(value, bound, used);
                bound.insert(name.clone());
            }
            HirStmt::Assign { name, value } => {
                collect_lambda_locals_expr(value, bound, used);
                if !bound.contains(name) {
                    used.insert(name.clone());
                }
            }
            HirStmt::FieldAssign { target, value } => {
                collect_lambda_locals_expr(target, bound, used);
                collect_lambda_locals_expr(value, bound, used);
            }
            HirStmt::Return(value) | HirStmt::Break(value) => {
                if let Some(value) = value {
                    collect_lambda_locals_expr(value, bound, used);
                }
            }
            HirStmt::Continue => {}
            HirStmt::While { cond, body } => {
                collect_lambda_locals_expr(cond, bound, used);
                let mut nested = bound.clone();
                collect_lambda_locals_block(body, &mut nested, used);
            }
            HirStmt::For { var, iter, body } => {
                collect_lambda_locals_expr(iter, bound, used);
                let mut nested = bound.clone();
                nested.insert(var.clone());
                collect_lambda_locals_block(body, &mut nested, used);
            }
            HirStmt::Expr(value) => collect_lambda_locals_expr(value, bound, used),
        }
    }
    if let Some(tail) = &block.tail {
        collect_lambda_locals_expr(tail, bound, used);
    }
}

fn collect_lambda_locals_expr(
    expression: &HirExpr,
    bound: &mut HashSet<String>,
    used: &mut HashSet<String>,
) {
    match &expression.kind {
        HirKind::Local(name) if !bound.contains(name) => {
            used.insert(name.clone());
        }
        HirKind::Local(_)
        | HirKind::Int(_)
        | HirKind::Sized(_, _)
        | HirKind::Float(_)
        | HirKind::Float32(_)
        | HirKind::Str(_)
        | HirKind::Char(_)
        | HirKind::Bool(_)
        | HirKind::Global(_)
        | HirKind::EmptyCollection(..) => {}
        HirKind::Unit(value, _)
        | HirKind::Unary(_, value)
        | HirKind::Field(value, _)
        | HirKind::As(value, _)
        | HirKind::DynCoerce(value) => collect_lambda_locals_expr(value, bound, used),
        HirKind::Binary(_, left, right)
        | HirKind::Index(left, right)
        | HirKind::Within(left, right) => {
            collect_lambda_locals_expr(left, bound, used);
            collect_lambda_locals_expr(right, bound, used);
        }
        HirKind::Approximately(left, right, tolerance) => {
            collect_lambda_locals_expr(left, bound, used);
            collect_lambda_locals_expr(right, bound, used);
            collect_lambda_locals_expr(tolerance, bound, used);
        }
        HirKind::Range(start, _, end, step) => {
            collect_lambda_locals_expr(start, bound, used);
            collect_lambda_locals_expr(end, bound, used);
            if let Some(step) = step {
                collect_lambda_locals_expr(step, bound, used);
            }
        }
        HirKind::Call { callee, args, .. } => {
            collect_lambda_locals_expr(callee, bound, used);
            for arg in args {
                collect_lambda_locals_expr(&arg.value, bound, used);
            }
        }
        HirKind::MethodCall { recv, args, .. } => {
            collect_lambda_locals_expr(recv, bound, used);
            for arg in args {
                collect_lambda_locals_expr(&arg.value, bound, used);
            }
        }
        HirKind::If(condition, then_block, else_block) => {
            collect_lambda_locals_expr(condition, bound, used);
            let mut then_bound = bound.clone();
            collect_lambda_locals_block(then_block, &mut then_bound, used);
            if let Some(else_block) = else_block {
                let mut else_bound = bound.clone();
                collect_lambda_locals_block(else_block, &mut else_bound, used);
            }
        }
        HirKind::Block(block)
        | HirKind::Loop(block)
        | HirKind::Spawn(block)
        | HirKind::SpawnScope(block) => {
            let mut nested = bound.clone();
            collect_lambda_locals_block(block, &mut nested, used);
        }
        HirKind::Lambda(lambda) => {
            // A nested lambda captures names relative to its own parameters.
            // Propagating those free names to the enclosing scan lets the
            // outer closure carry values from its environment far enough for
            // the nested IR helper to capture them again.
            let mut nested_bound: HashSet<String> = lambda.params.iter().cloned().collect();
            collect_lambda_locals_block(&lambda.body, &mut nested_bound, used);
        }
        HirKind::List(values) | HirKind::Set(values) => {
            for value in values {
                collect_lambda_locals_expr(value, bound, used);
            }
        }
        HirKind::Map(values) => {
            for (key, value) in values {
                collect_lambda_locals_expr(key, bound, used);
                collect_lambda_locals_expr(value, bound, used);
            }
        }
        HirKind::Try(value, handler) => {
            collect_lambda_locals_expr(value, bound, used);
            if let Some(handler) = handler {
                collect_lambda_locals_expr(handler, bound, used);
            }
        }
        HirKind::Record { fields, .. } => {
            for (_, value) in fields {
                collect_lambda_locals_expr(value, bound, used);
            }
        }
        HirKind::Match(scrutinee, arms) => {
            collect_lambda_locals_expr(scrutinee, bound, used);
            for arm in arms {
                let mut arm_bound = bound.clone();
                collect_pattern_names(&arm.pattern, &mut arm_bound);
                if let Some(guard) = &arm.guard {
                    collect_lambda_locals_expr(guard, &mut arm_bound, used);
                }
                collect_lambda_locals_block(&arm.body, &mut arm_bound, used);
            }
        }
        HirKind::Channel(_, capacity) => {
            if let Some(capacity) = capacity {
                collect_lambda_locals_expr(capacity, bound, used);
            }
        }
    }
}

fn collect_pattern_names(pattern: &crate::ast::Pattern, bound: &mut HashSet<String>) {
    match pattern {
        crate::ast::Pattern::Ident(name) => {
            bound.insert(name.clone());
        }
        crate::ast::Pattern::Variant(_, fields) => {
            for (_, field) in fields {
                collect_pattern_names(field, bound);
            }
        }
        crate::ast::Pattern::Wildcard
        | crate::ast::Pattern::Literal(_)
        | crate::ast::Pattern::Range(..) => {}
    }
}

pub fn verify(program: &IrProgram) -> VerifyReport {
    let mut report = VerifyReport::default();
    fn collect_functions<'a>(functions: &'a [IrFunction], out: &mut Vec<&'a IrFunction>) {
        for function in functions {
            out.push(function);
            for closure in &function.closures {
                collect_functions(std::slice::from_ref(&closure.body), out);
            }
        }
    }
    let mut functions = Vec::new();
    collect_functions(&program.functions, &mut functions);
    for function in &functions {
        report.unresolved_effect_calls += function.effect_signature.open_calls.len();
        report.indirect_effect_calls += function.indirect_effect_calls.len();
        for variable in &function.effect_signature.variables {
            if !function
                .params
                .iter()
                .any(|(name, ty)| name == variable && matches!(ty, Ty::Fn(..)))
            {
                report.violations.push(format!(
                    "{}: effect variable ε_{} does not refer to a function-valued parameter",
                    function.name, variable
                ));
            }
        }
        for substitution in &function.effect_variable_substitutions {
            let caller_is_variable = function
                .effect_signature
                .variables
                .contains(&substitution.caller_parameter)
                && function.params.iter().any(|(name, ty)| {
                    name == &substitution.caller_parameter && matches!(ty, Ty::Fn(..))
                });
            let callee_is_variable = functions.iter().any(|target| {
                target.effect_source_key == substitution.callee
                    && target
                        .effect_signature
                        .variables
                        .contains(&substitution.callee_parameter)
                    && target.params.iter().any(|(name, ty)| {
                        name == &substitution.callee_parameter && matches!(ty, Ty::Fn(..))
                    })
            });
            if !caller_is_variable || !callee_is_variable {
                report.violations.push(format!(
                    "{}: effect substitution ε_{} <- ε_{} via '{}' does not resolve to callback variables",
                    function.name,
                    substitution.callee_parameter,
                    substitution.caller_parameter,
                    substitution.callee
                ));
            }
        }
        for callee in &function.effect_calls {
            let targets: Vec<_> = functions
                .iter()
                .filter(|candidate| candidate.effect_source_key == *callee)
                .collect();
            if targets.is_empty() {
                report.violations.push(format!(
                    "{}: local effect call '{}' has no corresponding IR function",
                    function.name, callee
                ));
                continue;
            }
            report.effect_edges += 1;
            for target in targets {
                for variable in &target.effect_signature.variables {
                    let closed = function
                        .closed_callback_calls
                        .get(&target.effect_source_key)
                        .is_some_and(|parameters| parameters.contains(variable));
                    let substituted =
                        function
                            .effect_variable_substitutions
                            .iter()
                            .any(|mapping| {
                                mapping.callee == target.effect_source_key
                                    && mapping.callee_parameter == *variable
                                    && function
                                        .effect_signature
                                        .variables
                                        .contains(&mapping.caller_parameter)
                            });
                    let remains_open =
                        function.effect_signature.open_calls.iter().any(|call| {
                            call == variable || call.ends_with(&format!(".{variable}"))
                        });
                    if !closed && !substituted && !remains_open {
                        report.violations.push(format!(
                            "{}: effect variable ε_{} from local call '{}' was neither substituted nor kept open",
                            function.name, variable, target.name
                        ));
                    }
                }
                for effect in &target.effect_signature.effects {
                    if !function.effect_signature.effects.contains(effect) {
                        report.violations.push(format!(
                            "{}: effect row is missing '{}' propagated from local call '{}'",
                            function.name,
                            effect.label(),
                            target.name
                        ));
                    }
                }
                for call in &target.effect_signature.open_calls {
                    let substituted = function
                        .closed_callback_calls
                        .get(&target.effect_source_key)
                        .is_some_and(|parameters| parameters.contains(call));
                    if !substituted && !function.effect_signature.open_calls.contains(call) {
                        report.violations.push(format!(
                            "{}: open effect call '{}' was not propagated from local call '{}'",
                            function.name, call, target.name
                        ));
                    }
                }
            }
        }
        for call in &function.indirect_effect_calls {
            let symbolic = function
                .effect_signature
                .variables
                .iter()
                .any(|variable| call == variable || call.ends_with(&format!(".{variable}")));
            if !function.effect_signature.open_calls.contains(call) && !symbolic {
                report.violations.push(format!(
                    "{}: indirect function call '{}' is missing its open effect marker",
                    function.name, call
                ));
            }
        }
        report.blocks += function.blocks.len();
        let mut predecessors = vec![Vec::<BlockId>::new(); function.blocks.len()];
        for block in &function.blocks {
            report.instructions += block.instructions.len();
            if block.terminator.is_none() {
                report.unterminated += 1;
                report.violations.push(format!(
                    "{}: bb{} has no terminator",
                    function.name, block.id
                ));
            }
            for instruction in &block.instructions {
                if matches!(instruction, IrInstr::Opaque { .. }) {
                    report.opaque += 1;
                }
                if let IrInstr::DynBox {
                    source,
                    source_ty,
                    ty,
                    ..
                } = instruction
                {
                    let actual = function
                        .blocks
                        .iter()
                        .flat_map(|candidate| candidate.instructions.iter())
                        .find_map(|candidate| {
                            defined_value_type(candidate)
                                .filter(|(value, _)| value == source)
                                .map(|(_, actual)| actual)
                        });
                    let source_is_concrete = matches!(source_ty, Ty::Named(_) | Ty::Applied(..));
                    if actual.as_ref() != Some(source_ty)
                        || !source_is_concrete
                        || !matches!(ty, Ty::Dyn(_))
                    {
                        report.violations.push(format!(
                            "{}: bb{} has invalid dyn boxing types (source {}, destination {})",
                            function.name,
                            block.id,
                            source_ty.describe(),
                            ty.describe()
                        ));
                    }
                }
            }
            if let Some(terminator) = &block.terminator {
                let targets = match terminator {
                    IrTerminator::Goto(target) => vec![*target],
                    IrTerminator::Branch {
                        then_block,
                        else_block,
                        ..
                    } => vec![*then_block, *else_block],
                    IrTerminator::Return(_)
                    | IrTerminator::RegionReturn(_)
                    | IrTerminator::Unreachable => Vec::new(),
                };
                for target in targets {
                    if target >= function.blocks.len() {
                        report.violations.push(format!(
                            "{}: bb{} targets missing bb{}",
                            function.name, block.id, target
                        ));
                    } else {
                        predecessors[target].push(block.id);
                    }
                }
            }
        }
        for block in &function.blocks {
            for instruction in &block.instructions {
                if let IrInstr::Phi { incoming, .. } = instruction {
                    if incoming.is_empty() {
                        report.violations.push(format!(
                            "{}: bb{} phi has no incoming edge",
                            function.name, block.id
                        ));
                        continue;
                    }
                    let actual = predecessors.get(block.id).cloned().unwrap_or_default();
                    let mut seen = std::collections::HashSet::new();
                    for (predecessor, _) in incoming {
                        if *predecessor >= function.blocks.len() {
                            report.violations.push(format!(
                                "{}: bb{} phi references missing predecessor bb{}",
                                function.name, block.id, predecessor
                            ));
                        } else if !actual.contains(predecessor) {
                            report.violations.push(format!(
                                "{}: bb{} phi predecessor bb{} is not a CFG predecessor",
                                function.name, block.id, predecessor
                            ));
                        }
                        if !seen.insert(*predecessor) {
                            report.violations.push(format!(
                                "{}: bb{} phi repeats predecessor bb{}",
                                function.name, block.id, predecessor
                            ));
                        }
                    }
                    for predecessor in actual {
                        if !seen.contains(&predecessor) {
                            report.violations.push(format!(
                                "{}: bb{} phi is missing predecessor bb{}",
                                function.name, block.id, predecessor
                            ));
                        }
                    }
                }
            }
        }
    }
    report
}

pub fn dump(program: &IrProgram) -> String {
    let mut out = String::new();
    for function in &program.functions {
        let params = function
            .params
            .iter()
            .map(|(name, ty)| format!("{name}: {}", ty.describe()))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            out,
            "ir fn {}({params}) -> {}",
            function.name,
            function.ret.describe()
        );
        if !function.effect_signature.effects.is_empty() {
            let _ = writeln!(
                out,
                "  effects: {}",
                function
                    .effect_signature
                    .effects
                    .iter()
                    .map(EffectKind::label)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !function.effect_signature.variables.is_empty() {
            let variables = function
                .effect_signature
                .variables
                .iter()
                .map(|name| format!("ε_{name}"))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out, "  effect variables: {variables}");
        }
        for substitution in &function.effect_variable_substitutions {
            let _ = writeln!(
                out,
                "  effect substitution: ε_{} <- ε_{} via {}",
                substitution.callee_parameter, substitution.caller_parameter, substitution.callee
            );
        }
        if !function.effect_signature.open_calls.is_empty() {
            let calls = function
                .effect_signature
                .open_calls
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out, "  unresolved effect calls: {calls}");
        }
        for block in &function.blocks {
            let _ = writeln!(out, "bb{}:", block.id);
            for instruction in &block.instructions {
                let _ = writeln!(out, "  {}", display_instruction(instruction));
            }
            if let Some(terminator) = &block.terminator {
                let _ = writeln!(out, "  {}", display_terminator(terminator));
            }
        }
        for closure in &function.closures {
            dump_closure_effects(&mut out, closure, 1);
        }
        out.push('\n');
    }
    out
}

fn dump_closure_effects(out: &mut String, closure: &IrClosure, depth: usize) {
    let indent = "  ".repeat(depth);
    let function = &closure.body;
    let _ = writeln!(
        out,
        "{indent}closure {} (effect source: {})",
        closure.name, function.effect_source_key
    );
    if !function.effect_signature.effects.is_empty() {
        let _ = writeln!(
            out,
            "{indent}  effects: {}",
            function
                .effect_signature
                .effects
                .iter()
                .map(EffectKind::label)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !function.effect_signature.variables.is_empty() {
        let _ = writeln!(
            out,
            "{indent}  effect variables: {}",
            function
                .effect_signature
                .variables
                .iter()
                .map(|name| format!("ε_{name}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !function.effect_signature.open_calls.is_empty() {
        let _ = writeln!(
            out,
            "{indent}  unresolved effect calls: {}",
            function
                .effect_signature
                .open_calls
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    for nested in &function.closures {
        dump_closure_effects(out, nested, depth + 1);
    }
}

#[cfg(test)]
mod effect_verifier_tests {
    use super::{dump, lower, verify};
    use crate::effects::{EffectKind, EffectSignature};
    use crate::hir::{HirBlock, HirFunction, HirProgram};
    use crate::types::Ty;
    use std::collections::{BTreeSet, HashMap};

    fn function(name: &str, effects: &[EffectKind], calls: &[&str]) -> HirFunction {
        let effects: BTreeSet<_> = effects.iter().cloned().collect();
        HirFunction {
            name: name.to_string(),
            effect_source_key: name.to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            ret: Ty::Void,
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
            effect_calls: calls.iter().map(|call| (*call).to_string()).collect(),
            indirect_effect_calls: BTreeSet::new(),
            closed_callback_calls: Default::default(),
        }
    }

    #[test]
    fn ir_preserves_typed_effect_rows_and_rejects_a_missing_call_effect() {
        let mut program = HirProgram {
            functions: vec![
                function("caller", &[EffectKind::Io], &["callee"]),
                function("callee", &[EffectKind::Io], &[]),
            ],
            arities: HashMap::new(),
            iterator_items: HashMap::new(),
            record_fields: HashMap::new(),
            type_generics: HashMap::new(),
            enum_variants: HashMap::new(),
        };
        program.functions[0]
            .effect_signature
            .open_calls
            .insert("dynamic.emit".to_string());
        program.functions[1]
            .effect_signature
            .open_calls
            .insert("dynamic.emit".to_string());
        let mut ir = lower(&program);
        assert!(ir.functions[0]
            .effect_signature
            .effects
            .contains(&EffectKind::Io));
        assert!(ir.functions[0]
            .effect_signature
            .open_calls
            .contains("dynamic.emit"));
        assert!(dump(&ir).contains("effects: io"));

        let valid = verify(&ir);
        assert_eq!(valid.effect_edges, 1);
        assert!(valid.violations.is_empty(), "{:?}", valid.violations);

        ir.functions[0].effect_signature.effects.clear();
        ir.functions[0].effect_signature.open_calls.clear();
        let invalid = verify(&ir);
        assert_eq!(invalid.effect_edges, 1);
        assert_eq!(invalid.violations.len(), 2);
        assert!(invalid.violations[0].contains("missing 'io'"));
        assert!(invalid.violations[1].contains("open effect call 'dynamic.emit'"));
    }

    #[test]
    fn ir_requires_forwarded_effect_variables_to_be_substituted_or_open() {
        let function_ty = || Ty::Fn(Vec::new(), Box::new(Ty::Void));
        let mut caller = function("caller", &[], &["callee"]);
        caller.params.push(("action".to_string(), function_ty()));
        caller
            .effect_signature
            .variables
            .insert("action".to_string());
        let mut callee = function("callee", &[], &[]);
        callee.params.push(("callback".to_string(), function_ty()));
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
        let ir = lower(&program);

        let report = verify(&ir);
        assert!(report
            .violations
            .iter()
            .any(|violation| violation.contains("neither substituted nor kept open")));
    }
}

fn display_instruction(instruction: &IrInstr) -> String {
    match instruction {
        IrInstr::Param {
            dst,
            index,
            name,
            ty,
        } => format!("%{dst} = param {index} {name}: {}", ty.describe()),
        IrInstr::Const { dst, value, ty } => format!("%{dst} = const {value}: {}", ty.describe()),
        IrInstr::Global { dst, name, ty } => format!("%{dst} = global @{name}: {}", ty.describe()),
        IrInstr::Move { dst, source, .. } => format!("%{dst} = move %{source}"),
        IrInstr::DynBox {
            dst,
            source,
            source_ty,
            ty,
        } => format!(
            "%{dst} = dyn_box %{source}:{} -> {}",
            source_ty.describe(),
            ty.describe()
        ),
        IrInstr::StoreLocal { name, value } => format!("store {name} <- %{value}"),
        IrInstr::Unary {
            dst, op, operand, ..
        } => format!("%{dst} = {op:?} %{operand}"),
        IrInstr::Binary {
            dst,
            op,
            left,
            right,
            ..
        } => format!("%{dst} = %{left} {op:?} %{right}"),
        IrInstr::Call {
            dst, callee, args, ..
        } => format!("{}call {callee}({})", result_prefix(*dst), value_list(args)),
        IrInstr::ClosureCall {
            dst, callee, args, ..
        } => format!(
            "{}closure_call %{callee}({})",
            result_prefix(*dst),
            value_list(args)
        ),
        IrInstr::ClosureMake {
            dst,
            closure,
            captures,
            ..
        } => format!("%{dst} = closure_make @{closure}({})", value_list(captures)),
        IrInstr::MethodCall {
            dst,
            method,
            receiver,
            args,
            ..
        } => format!(
            "{}method %{receiver}.{method}({})",
            result_prefix(*dst),
            value_list(args)
        ),
        IrInstr::DynCall {
            dst,
            trait_name,
            method,
            receiver,
            args,
            ty,
        } => format!(
            "{}dyn_call {trait_name} %{receiver}.{method}({}):{}",
            result_prefix(*dst),
            value_list(args),
            ty.describe()
        ),
        IrInstr::Field {
            dst, object, field, ..
        } => format!("%{dst} = field %{object}.{field}"),
        IrInstr::FieldStore {
            object,
            field,
            value,
        } => format!("field_store %{object}.{field} <- %{value}"),
        IrInstr::Index {
            dst, object, index, ..
        } => format!("%{dst} = index %{object}[%{index}]"),
        IrInstr::Aggregate {
            dst, kind, fields, ..
        } => format!("%{dst} = {kind}({})", value_list(fields)),
        IrInstr::IterInit { dst, source, .. } => format!("%{dst} = iter_init %{source}"),
        IrInstr::IterHasNext { dst, iter } => format!("%{dst} = iter_has_next %{iter}"),
        IrInstr::IterNext { dst, iter, .. } => format!("%{dst} = iter_next %{iter}"),
        IrInstr::PatternTest {
            dst,
            subject,
            pattern,
            ..
        } => format!("%{dst} = pattern_test %{subject} {pattern}"),
        IrInstr::PatternBind {
            dst,
            subject,
            name,
            path,
            ..
        } => format!(
            "%{dst} = pattern_bind %{subject} {name} path={}",
            path.join(".")
        ),
        IrInstr::TryCheck { dst, value } => format!("%{dst} = try_check %{value}"),
        IrInstr::TryValue { dst, value, .. } => format!("%{dst} = try_value %{value}"),
        IrInstr::TryError { dst, value, .. } => format!("%{dst} = try_error %{value}"),
        IrInstr::TryErrorValue { dst, value, .. } => format!("%{dst} = try_error_value %{value}"),
        IrInstr::Spawn {
            dst,
            region,
            scoped,
            ..
        } => format!(
            "%{dst} = spawn{} bb{region}",
            if *scoped { "_scope" } else { "" }
        ),
        IrInstr::ChannelNew { dst, capacity, .. } => format!(
            "%{dst} = channel({})",
            capacity.map_or_else(|| "unbounded".to_string(), |value| format!("%{value}"))
        ),
        IrInstr::ChannelSend { channel, value } => format!("channel_send %{channel}, %{value}"),
        IrInstr::ChannelReceive { dst, channel, .. } => {
            format!("%{dst} = channel_receive %{channel}")
        }
        IrInstr::ChannelClose { channel } => format!("channel_close %{channel}"),
        IrInstr::TaskJoin { dst, task, .. } => format!("%{dst} = task_join %{task}"),
        IrInstr::Phi { dst, incoming, .. } => format!(
            "%{dst} = phi {}",
            incoming
                .iter()
                .map(|(block, value)| format!("[bb{block}, %{value}]"))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        IrInstr::Opaque {
            dst, op, inputs, ..
        } => format!("{}opaque {op}({})", result_prefix(*dst), value_list(inputs)),
        IrInstr::LocalGet { dst, slot, .. } => format!("%{dst} = local {slot}"),
        IrInstr::LocalSet { slot, value, .. } => format!("local {slot} <- %{value}"),
        IrInstr::Retain { value } => format!("retain %{value}"),
        IrInstr::Release { value } => format!("release %{value}"),
    }
}

fn result_prefix(dst: Option<ValueId>) -> String {
    dst.map_or_else(String::new, |dst| format!("%{dst} = "))
}

fn value_list(values: &[ValueId]) -> String {
    values
        .iter()
        .map(|value| format!("%{value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn display_terminator(terminator: &IrTerminator) -> String {
    match terminator {
        IrTerminator::Goto(target) => format!("goto bb{target}"),
        IrTerminator::Branch {
            condition,
            then_block,
            else_block,
        } => format!("br %{condition} -> bb{then_block}, bb{else_block}"),
        IrTerminator::Return(value) => {
            value.map_or_else(|| "ret".to_string(), |value| format!("ret %{value}"))
        }
        IrTerminator::RegionReturn(value) => value.map_or_else(
            || "region_ret".to_string(),
            |value| format!("region_ret %{value}"),
        ),
        IrTerminator::Unreachable => "unreachable".to_string(),
    }
}

/// Where the field that a pattern calls `name` is declared; a field without a name goes by its position.
fn field_position(declared: &[(Option<String>, Ty)], name: &str, position: usize) -> usize {
    declared
        .iter()
        .position(|(field, _)| field.as_deref() == Some(name))
        .unwrap_or(position)
}

/// Whether `pattern` is `_` or a new name. A name with a capital letter may be a constructor.
fn accepts_any_value(pattern: &crate::ast::Pattern) -> bool {
    match pattern {
        crate::ast::Pattern::Wildcard => true,
        crate::ast::Pattern::Ident(name) => !name.starts_with(|c: char| c.is_uppercase()),
        _ => false,
    }
}

//! C generation straight from the HIR, for the functions it can already handle: this is the
//! first set of node families moved off the AST in the plan of
//! `docs/design/20-hir-y-ir.md`. Unsupported families still make `generate` return `None`,
//! so the AST generator remains the safe fallback.
//!
//! The emitted C mirrors what the AST generator writes for the same constructs (same
//! operators, `ostrin_idiv` for `Int / Int`, C blocks for scopes), so both paths behave
//! identically; the differential tests compare them through the interpreter.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use crate::ast::{BinOp, Expr, IntKind, RangeKind, UnaryOp};
use crate::hir::{HirArg, HirBlock, HirExpr, HirFunction, HirKind, HirStmt};
use crate::types::Ty;

type Bail<T> = Result<T, ()>;

/// What the emitter needs to know about the program, taken from the native backend's registry
/// (C type names are compared as strings, so this module never sees the backend's own types).
pub struct World {
    /// User functions: name -> (C parameter types, C return type).
    pub functions: HashMap<String, (Vec<String>, String)>,
    /// Optional direct C names for synthesized functions. Ordinary source
    /// functions use `c_name`; monomorphized generic instances already have
    /// their final C name (`identity__Int`) and must not receive the normal
    /// `ostrin_fn_` prefix a second time.
    pub function_c_names: HashMap<String, String>,
    /// Non-generic records: name -> [(field, C type)] in declaration order. Empty when reads of
    /// records must be tracked (E1101), which only the AST path knows how to do.
    pub records: HashMap<String, Vec<(String, String)>>,
    /// Source types for record fields, kept alongside C spellings so value
    /// coercions (notably concrete record -> `dyn Trait`) retain their typed
    /// ownership contract during record construction and replacement.
    pub record_field_types: HashMap<String, Vec<(String, Ty)>>,
    /// Applied generic records/enums are keyed by their HIR spelling
    /// (`Box<Int>`) and point at the concrete C instance (`Box__Int`).
    pub applied_records: HashMap<String, String>,
    pub applied_enums: HashMap<String, String>,
    /// Methods of records: (record, method) -> (C name, C parameter types with `self` first, C return type).
    pub methods: HashMap<(String, String), (String, Vec<String>, String)>,
    pub trait_methods: HashMap<String, HashMap<String, (Vec<String>, String)>>,
    pub dyn_impls: HashSet<(String, String)>,
    pub c_name: fn(&str) -> String,
    /// Non-generic enums (tagged unions passed by value) and their variants by name.
    pub enums: HashSet<String>,
    pub variants: std::collections::BTreeMap<String, VariantView>,
    /// Generic variants need the concrete enum name in their key because
    /// `Just<Int>` and `Just<String>` share the source-level variant name.
    pub applied_variants: std::collections::BTreeMap<(String, String), VariantView>,
    /// C declarations produced while lowering HIR lambdas/function values.
    /// They are drained by `codegen.rs` after all HIR bodies have been visited.
    pub closure_protos: RefCell<Vec<String>>,
    pub closure_bodies: RefCell<Vec<(String, String)>>,
    pub closure_counter: Cell<usize>,
}

/// One enum variant: its enum, tag and fields with C types (in declaration order).
#[derive(Clone)]
pub struct VariantView {
    pub enum_name: String,
    pub tag: usize,
    pub fields: Vec<(String, String)>,
}

fn is_scalar(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int | Ty::Float | Ty::Float32 | Ty::Sized(_) | Ty::Bool | Ty::String
    )
}

/// Scalars compatible in C without a conversion helper (`Int` where a `Float` goes, …).
fn c_compatible(arg: &str, param: &str) -> bool {
    arg == param
        || (matches!(arg, "int64_t" | "double" | "bool")
            && matches!(param, "int64_t" | "double" | "bool"))
}

fn contains_dyn(ty: &Ty) -> bool {
    match ty {
        Ty::Dyn(_) => true,
        Ty::List(elem) | Ty::Set(elem) => contains_dyn(elem),
        Ty::Map(key, value) => contains_dyn(key) || contains_dyn(value),
        Ty::Applied(_, args) => args.iter().any(contains_dyn),
        Ty::Fn(args, ret) => args.iter().any(contains_dyn) || contains_dyn(ret),
        _ => false,
    }
}

struct Emitter<'a> {
    world: &'a World,
    scopes: Vec<HashSet<String>>,
    ret: Ty,
    temp: usize,
    /// Direct locals in the current callable that own one native reference.
    /// Nested HIR blocks use `owned_block_locals` and are cleaned at block exit.
    owned_locals: Vec<(String, Ty)>,
    owned_block_locals: Vec<Vec<(String, Ty)>>,
    ownership_control_frames: Vec<usize>,
    /// The expressions being emitted whose operands need their order; the innermost is last.
    ordered: Vec<OrderedOperands>,
}

/// The operands of one expression that are evaluated into temporaries, from left to right, before the expression.
struct OrderedOperands {
    /// The addresses of the operands, in source order.
    operands: Vec<usize>,
    /// For each operand emitted so far, its temporary and the statement that fills it.
    temporaries: Vec<Option<(String, String)>>,
}

impl Emitter<'_> {
    fn coerce_dyn(&self, code: String, from: &Ty, to: &Ty) -> Bail<String> {
        if from == to {
            return Ok(code);
        }
        let Ty::Dyn(trait_name) = to else {
            return Ok(code);
        };
        let Ty::Named(record_name) = from else {
            return Err(());
        };
        if !self
            .world
            .dyn_impls
            .contains(&(trait_name.clone(), record_name.clone()))
        {
            return Err(());
        }
        Ok(format!(
            "(({trait_name}_Dyn){{ .self = (void*)({code}), .vtable = &{trait_name}__{record_name}__vtable }})"
        ))
    }

    fn coerce_dyn_list(
        &mut self,
        code: String,
        from: &Ty,
        to: &Ty,
        borrowed: bool,
    ) -> Bail<String> {
        let (Ty::List(from_elem), Ty::List(to_elem)) = (from, to) else {
            return Err(());
        };
        let (Ty::Named(record), Ty::Dyn(trait_name)) = (from_elem.as_ref(), to_elem.as_ref())
        else {
            return Err(());
        };
        if !self
            .world
            .dyn_impls
            .contains(&(trait_name.clone(), record.clone()))
        {
            return Err(());
        }
        let source_ty = self.c_type(from)?;
        let target_name = self.mangle_type(to)?;
        let target_c = self.c_type(to)?;
        let source = self.next_temp();
        let target = self.next_temp();
        let index = self.next_temp();
        let cleanup = if borrowed {
            String::new()
        } else {
            format!(" ostrin_release((void*){source});")
        };
        Ok(format!(
            "({{ {source_ty} {source} = {code}; {target_c} {target} = {target_name}_new_from_array(NULL, 0); for (int64_t {index} = 0; {index} < {source}->length; {index}++) {{ {trait_name}_Dyn __hir_dyn = ({trait_name}_Dyn){{ .self = (void*){source}->items[{index}], .vtable = &{trait_name}__{record}__vtable }}; {target_name}_push({target}, __hir_dyn); }}{cleanup} {target}; }})"
        ))
    }

    fn dyn_list_literal(&mut self, values: &[HirExpr], trait_name: &str) -> Bail<String> {
        let elem = Ty::Dyn(trait_name.to_string());
        let elem_c = self.c_type(&elem)?;
        let list_ty = Ty::List(Box::new(elem.clone()));
        let list_name = self.mangle_type(&list_ty)?;
        let list = self.next_temp();
        let mut body = format!("{list_name}* {list} = {list_name}_new_from_array(NULL, 0); ");
        for value in values {
            let concrete = self.expr(value)?;
            let boxed = self.coerce_dyn(concrete, &value.ty, &elem)?;
            if Self::borrowed_expr(value) {
                body.push_str(&format!("{list_name}_push({list}, {boxed}); "));
            } else {
                let item = self.next_temp();
                let release = self.release_managed_value(&item, &elem).ok_or(())?;
                body.push_str(&format!(
                    "{elem_c} {item} = {boxed}; {list_name}_push({list}, {item}); {release}; "
                ));
            }
        }
        Ok(format!("({{ {body} {list}; }})"))
    }
    /// The C type of a value the emitter handles: scalars, records, the
    /// monomorphized built-in wrappers and the collection structs emitted by
    /// codegen.
    fn c_type(&self, ty: &Ty) -> Bail<String> {
        match ty {
            Ty::Int => Ok("int64_t".to_string()),
            Ty::Float => Ok("double".to_string()),
            Ty::Float32 => Ok("float".to_string()),
            Ty::Sized(kind) => Ok(kind.c_type().to_string()),
            Ty::Bool => Ok("bool".to_string()),
            Ty::String => Ok("const char*".to_string()),
            Ty::Dyn(name) => Ok(format!("{name}_Dyn")),
            Ty::Named(n) if self.world.records.contains_key(n) => Ok(format!("{n}*")),
            Ty::Named(n) if self.world.enums.contains(n) => Ok(n.clone()),
            Ty::Applied(..) if self.world.applied_records.contains_key(&ty.describe()) => {
                Ok(format!("{}*", self.world.applied_records[&ty.describe()]))
            }
            Ty::Applied(..) if self.world.applied_enums.contains_key(&ty.describe()) => {
                Ok(self.world.applied_enums[&ty.describe()].clone())
            }
            // A flat List<dyn Trait> is a supported ownership shape: the
            // list runtime retains/releases each fat value through its
            // vtable hooks. Keep nested/heterogeneous dyn aggregates gated.
            Ty::List(elem) if matches!(elem.as_ref(), Ty::Dyn(_)) => {
                let Ty::Dyn(name) = elem.as_ref() else {
                    unreachable!()
                };
                Ok(format!("List_{name}*"))
            }
            Ty::List(elem) if !contains_dyn(elem) => {
                Ok(format!("List_{}*", self.mangle_type(elem)?))
            }
            Ty::Map(key, value) if !contains_dyn(key) && !contains_dyn(value) => Ok(format!(
                "Map_{}_{}*",
                self.mangle_type(key)?,
                self.mangle_type(value)?
            )),
            Ty::Set(elem) if !contains_dyn(elem) => Ok(format!("Set_{}*", self.mangle_type(elem)?)),
            Ty::Fn(..) => Ok("OstrinClosure".to_string()),
            Ty::Applied(name, args) if name == "Option" && args.len() == 1 => {
                Ok(format!("Option_{}", self.mangle_type(&args[0])?))
            }
            Ty::Applied(name, args) if name == "Result" && args.len() == 2 => Ok(format!(
                "Result_{}_{}",
                self.mangle_type(&args[0])?,
                self.mangle_type(&args[1])?
            )),
            _ => Err(()),
        }
    }

    fn mangle_type(&self, ty: &Ty) -> Bail<String> {
        Ok(match ty {
            Ty::Int => "Int".to_string(),
            Ty::Float => "Float".to_string(),
            Ty::Float32 => "Float32".to_string(),
            Ty::Sized(kind) => kind.name().to_string(),
            Ty::Bool => "Bool".to_string(),
            Ty::String => "String".to_string(),
            Ty::Void => "Void".to_string(),
            Ty::Named(n) => n.clone(),
            // The CType registry mangles a `dyn Trait` by its trait name: the helpers that are shared use that spelling.
            Ty::Dyn(n) => n.clone(),
            Ty::List(elem) if matches!(elem.as_ref(), Ty::Dyn(_)) => {
                let Ty::Dyn(name) = elem.as_ref() else {
                    unreachable!()
                };
                format!("List_{name}")
            }
            Ty::List(elem) if !contains_dyn(elem) => format!("List_{}", self.mangle_type(elem)?),
            Ty::Map(key, value) if !contains_dyn(key) && !contains_dyn(value) => format!(
                "Map_{}_{}",
                self.mangle_type(key)?,
                self.mangle_type(value)?
            ),
            Ty::Set(elem) if !contains_dyn(elem) => format!("Set_{}", self.mangle_type(elem)?),
            Ty::Fn(params, ret) => format!(
                "Fn_{}_to_{}",
                params
                    .iter()
                    .map(|param| self.mangle_type(param))
                    .collect::<Bail<Vec<_>>>()?
                    .join("_"),
                self.mangle_type(ret)?
            ),
            Ty::Applied(name, args) if name == "Option" && args.len() == 1 => {
                format!("Option_{}", self.mangle_type(&args[0])?)
            }
            Ty::Applied(name, args) if name == "Result" && args.len() == 2 => {
                format!(
                    "Result_{}_{}",
                    self.mangle_type(&args[0])?,
                    self.mangle_type(&args[1])?
                )
            }
            Ty::Applied(..) if self.world.applied_records.contains_key(&ty.describe()) => {
                self.world.applied_records[&ty.describe()].clone()
            }
            Ty::Applied(..) if self.world.applied_enums.contains_key(&ty.describe()) => {
                self.world.applied_enums[&ty.describe()].clone()
            }
            _ => return Err(()),
        })
    }

    fn field(&self, record: &Ty, field: &str) -> Bail<String> {
        let name = self.record_name(record)?;
        self.world
            .records
            .get(&name)
            .and_then(|fs| fs.iter().find(|(f, _)| f == field))
            .map(|(_, t)| t.clone())
            .ok_or(())
    }

    fn field_type(&self, record: &Ty, field: &str) -> Bail<Ty> {
        let name = self.record_name(record)?;
        self.world
            .record_field_types
            .get(&name)
            .and_then(|fields| fields.iter().find(|(candidate, _)| candidate == field))
            .map(|(_, ty)| ty.clone())
            .ok_or(())
    }

    fn record_name(&self, ty: &Ty) -> Bail<String> {
        match ty {
            Ty::Named(name) if self.world.records.contains_key(name) => Ok(name.clone()),
            Ty::Applied(..) => self
                .world
                .applied_records
                .get(&ty.describe())
                .cloned()
                .ok_or(()),
            _ => Err(()),
        }
    }

    fn enum_name(&self, ty: &Ty) -> Bail<String> {
        match ty {
            Ty::Named(name) if self.world.enums.contains(name) => Ok(name.clone()),
            Ty::Applied(..) => self
                .world
                .applied_enums
                .get(&ty.describe())
                .cloned()
                .ok_or(()),
            _ => Err(()),
        }
    }

    fn variant(&self, name: &str, ty: &Ty) -> Option<VariantView> {
        let enum_name = self.enum_name(ty).ok()?;
        self.world
            .applied_variants
            .get(&(enum_name.clone(), name.to_string()))
            .cloned()
            .or_else(|| {
                self.world
                    .variants
                    .get(name)
                    .filter(|variant| variant.enum_name == enum_name)
                    .cloned()
            })
    }

    fn variant_constructor(&mut self, e: &HirExpr, name: &str, args: &[HirArg]) -> Bail<String> {
        let v = self.variant(name, &e.ty).ok_or(())?;
        if v.fields.len() != args.len()
            || args.iter().any(|arg| arg.name.is_some())
            || self.c_type(&e.ty)? != v.enum_name
        {
            return Err(());
        }
        let mut inits = Vec::new();
        for (arg, (field, want)) in args.iter().zip(&v.fields) {
            if !c_compatible(&self.c_type(&arg.value.ty)?, want) {
                return Err(());
            }
            let mut code = self.expr(&arg.value)?;
            // The variant keeps a reference of its own to a value that someone else holds.
            if Self::borrowed_expr(&arg.value) {
                if let Some(retain) = self.retain_managed_value("__payload", &arg.value.ty) {
                    code = format!("({{ {want} __payload = {code}; {retain}; __payload; }})");
                }
            }
            inits.push(format!(
                ".{field} = {}",
                crate::codegen::enum_field_init(&code, &v.enum_name, want)
            ));
        }
        Ok(format!(
            "(({}){{ .tag = {}, .data.{name} = {{ {} }} }})",
            v.enum_name,
            v.tag,
            inits.join(", ")
        ))
    }
}

/// The body (without braces) of an eligible function, or `None`.
pub fn generate(f: &HirFunction, world: &World) -> Option<String> {
    let mut e = Emitter {
        world,
        scopes: vec![f.params.iter().map(|(n, _)| n.clone()).collect()],
        ret: f.ret.clone(),
        temp: 0,
        owned_locals: Vec::new(),
        owned_block_locals: Vec::new(),
        ownership_control_frames: Vec::new(),
        ordered: Vec::new(),
    };
    if !f.generics.is_empty() || f.params.iter().any(|(_, t)| e.c_type(t).is_err()) {
        return None;
    }
    if f.ret != Ty::Void && e.c_type(&f.ret).is_err() {
        return None;
    }
    let mut out = String::new();
    e.body(&f.body, &mut out).ok()?;
    Some(out)
}

impl Emitter<'_> {
    fn next_temp(&mut self) -> String {
        self.temp += 1;
        format!("__hir_t{}", self.temp)
    }

    fn managed(&self, ty: &Ty) -> bool {
        self.retain_managed_value("__hir_managed", ty).is_some()
    }

    /// Emits a retain for a value that may contain a managed reference behind
    /// a by-value Option/Result wrapper. HIR values use the same ref-counted
    /// runtime as the AST/IR emitters, but wrappers themselves are C structs,
    /// so they must never be cast to `void*` directly.
    fn retain_managed_value(&self, access: &str, ty: &Ty) -> Option<String> {
        match ty {
            Ty::Dyn(_) => Some(format!(
                "if (({access}).vtable && ({access}).vtable->retain) {{ ({access}).vtable->retain(({access}).self); }}"
            )),
            Ty::String | Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) => {
                Some(format!("ostrin_retain((void*)({access}))"))
            }
            Ty::Fn(_, _) => Some(format!("ostrin_retain((void*)({access}).env)")),
            Ty::Named(name) if self.world.records.contains_key(name) => {
                Some(format!("ostrin_retain((void*)({access}))"))
            }
            Ty::Named(name) if self.world.enums.contains(name) => {
                Some(format!("ostrin_retain_enum_{name}({access})"))
            }
            Ty::Applied(..) if self.world.applied_records.contains_key(&ty.describe()) => {
                Some(format!("ostrin_retain((void*)({access}))"))
            }
            Ty::Applied(..) if self.world.applied_enums.contains_key(&ty.describe()) => {
                Some(format!(
                    "ostrin_retain_enum_{}({access})",
                    self.world.applied_enums[&ty.describe()]
                ))
            }
            Ty::Applied(name, args) if name == "Option" && args.len() == 1 => self
                .retain_managed_value(&format!("({access}).value"), &args[0])
                .map(|body| format!("if (({access}).has) {{ {body}; }}")),
            Ty::Applied(name, args) if name == "Result" && args.len() == 2 => {
                let ok = self.retain_managed_value(&format!("({access}).value"), &args[0]);
                let err = self.retain_managed_value(&format!("({access}).error"), &args[1]);
                match (ok, err) {
                    (Some(ok), Some(err)) => {
                        Some(format!("if (({access}).ok) {{ {ok}; }} else {{ {err}; }}"))
                    }
                    (Some(ok), None) => Some(format!("if (({access}).ok) {{ {ok}; }}")),
                    (None, Some(err)) => Some(format!("if (!({access}).ok) {{ {err}; }}")),
                    (None, None) => None,
                }
            }
            _ => None,
        }
    }

    fn release_managed_value(&self, access: &str, ty: &Ty) -> Option<String> {
        match ty {
            Ty::Dyn(_) => Some(format!(
                "if (({access}).vtable && ({access}).vtable->release) {{ ({access}).vtable->release(({access}).self); }}"
            )),
            Ty::Named(name) if self.world.enums.contains(name) => {
                Some(format!("ostrin_drop_enum_{name}({access})"))
            }
            Ty::Applied(..) if self.world.applied_enums.contains_key(&ty.describe()) => {
                Some(format!(
                    "ostrin_drop_enum_{}({access})",
                    self.world.applied_enums[&ty.describe()]
                ))
            }
            Ty::Applied(name, args) if name == "Option" && args.len() == 1 => self
                .release_managed_value(&format!("({access}).value"), &args[0])
                .map(|body| format!("if (({access}).has) {{ {body}; }}")),
            Ty::Applied(name, args) if name == "Result" && args.len() == 2 => {
                let ok = self.release_managed_value(&format!("({access}).value"), &args[0]);
                let err = self.release_managed_value(&format!("({access}).error"), &args[1]);
                match (ok, err) {
                    (Some(ok), Some(err)) => {
                        Some(format!("if (({access}).ok) {{ {ok}; }} else {{ {err}; }}"))
                    }
                    (Some(ok), None) => Some(format!("if (({access}).ok) {{ {ok}; }}")),
                    (None, Some(err)) => Some(format!("if (!({access}).ok) {{ {err}; }}")),
                    (None, None) => None,
                }
            }
            _ => self
                .retain_managed_value(access, ty)
                .map(|body| body.replace("ostrin_retain", "ostrin_release")),
        }
    }

    fn borrowed_expr(expr: &HirExpr) -> bool {
        match &expr.kind {
            HirKind::Local(_) => true,
            // A field or element read from a temporary container is an owned value: the read retains it and releases the
            // container (see the Field and Index emitters), so consumers must treat it as fresh.
            // A slice or a mask of an array is a new array.
            HirKind::Index(obj, _) if is_array(&obj.ty) && is_array(&expr.ty) => false,
            HirKind::Field(obj, _) | HirKind::Index(obj, _) => Self::borrowed_expr(obj),
            // `?` lends the payload of a wrapper that someone else holds.
            HirKind::Try(inner, _) => Self::borrowed_expr(inner),
            // A by-value wrapper does not create another payload reference.
            // Unwrapping a borrowed wrapper borrows its payload; binding or
            // returning that payload must retain it, and iteration must not
            // release the wrapper's existing reference.
            HirKind::MethodCall {
                recv, method, args, ..
            } if method == "unwrap"
                && args.is_empty()
                && (is_option(&recv.ty) || is_result(&recv.ty)) =>
            {
                Self::borrowed_expr(recv)
            }
            _ => false,
        }
    }

    /// `unwrap` of an Option or a Result. A borrowed wrapper lends its payload, as before. A fresh wrapper (a call result)
    /// belongs to this expression: its payload is retained, the wrapper is released, and the caller owns the payload.
    fn unwrap_payload(
        &mut self,
        recv: &HirExpr,
        e: &HirExpr,
        recv_code: &str,
        rc: &str,
        temp: &str,
        check: &str,
        message: &str,
    ) -> Bail<String> {
        if Self::borrowed_expr(recv) {
            return Ok(format!("({{ {rc} {temp} = {recv_code}; if (!{temp}.{check}) {{ fprintf(stderr, \"ostrin: {message}\\n\"); exit(1); }} {temp}.value; }})"));
        }
        let payload_c = self.c_type(&e.ty)?;
        let value = self.next_temp();
        let retain = self
            .retain_managed_value(&value, &e.ty)
            .map(|r| format!("{r}; "))
            .unwrap_or_default();
        let release = self
            .release_managed_value(temp, &recv.ty)
            .map(|r| format!("{r}; "))
            .unwrap_or_default();
        Ok(format!("({{ {rc} {temp} = {recv_code}; if (!{temp}.{check}) {{ fprintf(stderr, \"ostrin: {message}\\n\"); exit(1); }} {payload_c} {value} = {temp}.value; {retain}{release}{value}; }})"))
    }

    /// Whether `expr` makes a value that whoever uses it must release: a call, a literal of a record or a list, a
    /// concatenation... A function value and a text literal are not counted.
    fn owned_value(&self, expr: &HirExpr) -> bool {
        !matches!(
            expr.kind,
            HirKind::Str(_) | HirKind::Global(_) | HirKind::Lambda(_)
        ) && !is_fn(&expr.ty)
            && !Self::borrowed_expr(expr)
            && self.managed(&expr.ty)
    }

    /// The code that passes `value` to a call. An owned value goes to a temporary, filled in `setup` and released in
    /// `cleanup`, because the function only borrows its parameters.
    fn passed(
        &mut self,
        value: &HirExpr,
        code: String,
        setup: &mut String,
        cleanup: &mut String,
    ) -> Bail<String> {
        if matches!(value.kind, HirKind::Lambda(..)) {
            // Who keeps the function takes a reference to what it captures, so the one of the literal ends here.
            let temp = self.next_temp();
            setup.push_str(&format!("OstrinClosure {temp} = {code}; "));
            cleanup.push_str(&format!("ostrin_release((void*)({temp}).env); "));
            return Ok(temp);
        }
        if !self.owned_value(value) {
            return Ok(code);
        }
        let temp = self.next_temp();
        let release = self.release_managed_value(&temp, &value.ty).ok_or(())?;
        setup.push_str(&format!("{} {temp} = {code}; ", self.c_type(&value.ty)?));
        cleanup.push_str(&format!("{release}; "));
        Ok(temp)
    }

    /// A call between the statements that fill its owned arguments and the ones that release them.
    fn call_between(&mut self, call: String, ty: &Ty, setup: &str, cleanup: &str) -> Bail<String> {
        if setup.is_empty() {
            return Ok(call);
        }
        if *ty == Ty::Void {
            return Ok(format!("({{ {setup} {call}; {cleanup} (void)0; }})"));
        }
        let result = self.next_temp();
        let result_ty = self.c_type(ty)?;
        Ok(format!(
            "({{ {setup} {result_ty} {result} = {call}; {cleanup} {result}; }})"
        ))
    }

    /// The statement that gives a managed value one more reference, or nothing.
    fn keep(&self, access: &str, ty: &Ty) -> String {
        self.retain_managed_value(access, ty)
            .map(|code| format!("{code}; "))
            .unwrap_or_default()
    }

    /// The statement that releases the receiver of a method when it was made for the call, or nothing.
    fn release_receiver(&self, recv: &HirExpr, temp: &str) -> Bail<String> {
        if !self.owned_value(recv) {
            return Ok(String::new());
        }
        let code = self.release_managed_value(temp, &recv.ty).ok_or(())?;
        Ok(format!("{code}; "))
    }

    /// `use_operands` applied to the two operands; the owned ones are kept in temporaries and released after it.
    fn with_operands(
        &mut self,
        (left, lc): (&HirExpr, String),
        (right, rc): (&HirExpr, String),
        result: &Ty,
        use_operands: impl Fn(&str, &str) -> String,
    ) -> Bail<String> {
        let (a, b, out) = (self.next_temp(), self.next_temp(), self.next_temp());
        if !self.owned_value(left) && !self.owned_value(right) {
            return Ok(use_operands(&lc, &rc));
        }
        let mut after = String::new();
        for (operand, temp) in [(left, &a), (right, &b)] {
            if self.owned_value(operand) {
                let code = self.release_managed_value(temp, &operand.ty).ok_or(())?;
                after.push_str(&format!("{code}; "));
            }
        }
        Ok(format!(
            "({{ {} {a} = {lc}; {} {b} = {rc}; {} {out} = {}; {after}{out}; }})",
            self.c_type(&left.ty)?,
            self.c_type(&right.ty)?,
            self.c_type(result)?,
            use_operands(&a, &b)
        ))
    }

    fn owned_local(&self, name: &str) -> bool {
        self.owned_block_locals
            .iter()
            .rev()
            .any(|frame| frame.iter().any(|(owned, _)| owned == name))
            || self.owned_locals.iter().any(|(owned, _)| owned == name)
    }

    fn owned_local_expr(&self, expr: &HirExpr) -> Option<String> {
        let HirKind::Local(name) = &expr.kind else {
            return None;
        };
        self.owned_local(name).then(|| name.clone())
    }

    fn track_owned_local(&mut self, name: &str, ty: &Ty, borrowed: bool, out: &mut String) {
        if !self.managed(ty) {
            return;
        }
        if borrowed {
            if let Some(retain) = self.retain_managed_value(name, ty) {
                out.push_str(&format!("    {retain};\n"));
            }
        }
        if let Some(release) = self.release_managed_value(name, ty) {
            out.push_str(&crate::cancel_cleanup::owned_note(name, &release));
        }
        if self.scopes.len() == 1 {
            if !self.owned_local(name) {
                self.owned_locals.push((name.to_string(), ty.clone()));
            }
        } else if let Some(frame) = self.owned_block_locals.last_mut() {
            if !frame.iter().any(|(owned, _)| owned == name) {
                frame.push((name.to_string(), ty.clone()));
            }
        } else if !self.owned_local(name) {
            self.owned_locals.push((name.to_string(), ty.clone()));
        }
    }

    fn cleanup(&self, out: &mut String, transfer: Option<&str>) {
        for frame in self.owned_block_locals.iter().rev() {
            for (name, ty) in frame.iter().rev() {
                if transfer == Some(name.as_str()) || !self.managed(ty) {
                    continue;
                }
                if let Some(release) = self.release_managed_value(name, ty) {
                    out.push_str(&format!("    {release};\n"));
                }
            }
        }
        for (name, ty) in self.owned_locals.iter().rev() {
            if transfer == Some(name.as_str()) || !self.managed(ty) {
                continue;
            }
            if let Some(release) = self.release_managed_value(name, ty) {
                out.push_str(&format!("    {release};\n"));
            }
        }
    }

    fn emit_control_cleanup(&self, out: &mut String) {
        let Some(&start) = self.ownership_control_frames.last() else {
            return;
        };
        for frame in self.owned_block_locals[start..].iter().rev() {
            for (name, ty) in frame.iter().rev() {
                if self.managed(ty) {
                    if let Some(release) = self.release_managed_value(name, ty) {
                        out.push_str(&format!("    {release};\n"));
                    }
                }
            }
        }
    }

    fn begin_loop(&mut self) -> usize {
        let frame = self.owned_block_locals.len();
        self.owned_block_locals.push(Vec::new());
        self.ownership_control_frames.push(frame);
        frame
    }

    fn end_loop(&mut self, frame: usize, out: &mut String) {
        for (name, ty) in self.owned_block_locals[frame].iter().rev() {
            if self.managed(ty) {
                if let Some(release) = self.release_managed_value(name, ty) {
                    out.push_str(&format!("    {release};\n"));
                }
            }
        }
        self.owned_block_locals
            .pop()
            .expect("loop ownership frame must exist");
        self.ownership_control_frames
            .pop()
            .expect("loop control frame must exist");
    }

    fn emit_return(
        &mut self,
        expr: Option<&HirExpr>,
        code: String,
        ty: &Ty,
        out: &mut String,
    ) -> Bail<()> {
        if self.managed(ty) {
            let cty = self.c_type(ty)?;
            let temp = self.next_temp();
            out.push_str(&format!("    {cty} {temp} = {code};\n"));
            let transfer = expr.and_then(|value| self.owned_local_expr(value));
            if transfer.is_none() && expr.is_some_and(Self::borrowed_expr) {
                if let Some(retain) = self.retain_managed_value(&temp, ty) {
                    out.push_str(&format!("    {retain};\n"));
                }
            }
            self.cleanup(out, transfer.as_deref());
            out.push_str(&format!("    return {temp};\n"));
        } else if *ty != Ty::Void
            && (!self.owned_locals.is_empty()
                || self
                    .owned_block_locals
                    .iter()
                    .any(|frame| !frame.is_empty()))
        {
            // Evaluate wrapper returns before releasing managed locals. A
            // by-value Result/Option may still contain a managed pointer.
            let cty = self.c_type(ty)?;
            let temp = self.next_temp();
            out.push_str(&format!("    {cty} {temp} = {code};\n"));
            self.cleanup(out, None);
            out.push_str(&format!("    return {temp};\n"));
        } else {
            self.cleanup(out, None);
            out.push_str(&format!("    return {code};\n"));
        }
        Ok(())
    }

    fn declared(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.contains(name))
    }

    fn body(&mut self, block: &HirBlock, out: &mut String) -> Bail<()> {
        for stmt in &block.stmts {
            self.stmt(stmt, out)?;
        }
        match &block.tail {
            Some(tail) if self.ret == Ty::Void => {
                self.expr_stmt(tail, out)?;
                self.cleanup(out, None);
                out.push_str("    return;\n");
            }
            Some(tail) => {
                let code = self.expr(tail)?;
                let ret = self.ret.clone();
                self.emit_return(Some(tail), code, &ret, out)?;
            }
            None if self.ret != Ty::Void => {
                // A function with a result and no tail expression ends in an explicit `return` (or never
                // returns). Nothing after that statement is reachable, and a bare `return;` in a function
                // that returns a value is a compile error for clang (-Wreturn-mismatch), although gcc
                // accepts it.
            }
            None => {
                self.cleanup(out, None);
                out.push_str("    return;\n");
            }
        }
        Ok(())
    }

    fn scoped_stmts(&mut self, block: &HirBlock, out: &mut String) -> Bail<()> {
        let frame = self.owned_block_locals.len();
        self.owned_block_locals.push(Vec::new());
        self.scopes.push(HashSet::new());
        for stmt in &block.stmts {
            self.stmt(stmt, out)?;
        }
        if let Some(tail) = &block.tail {
            self.expr_stmt(tail, out)?;
        }
        self.scopes.pop();
        for (name, ty) in self.owned_block_locals[frame].iter().rev() {
            if self.managed(ty) {
                if let Some(release) = self.release_managed_value(name, ty) {
                    out.push_str(&format!("    {release};\n"));
                }
            }
        }
        self.owned_block_locals
            .pop()
            .expect("statement ownership frame must exist");
        Ok(())
    }

    fn stmt(&mut self, stmt: &HirStmt, out: &mut String) -> Bail<()> {
        match stmt {
            HirStmt::Let {
                name,
                declared,
                value,
                ..
            } => {
                let declared_ty = declared
                    .as_ref()
                    .map(crate::typeck::resolve_type)
                    .unwrap_or_else(|| value.ty.clone());
                let ty = self.c_type(&declared_ty)?;
                if let Some(declared) = declared {
                    let declared = crate::typeck::resolve_type(declared);
                    if declared != value.ty
                        && !(matches!(declared, Ty::Dyn(_)) && matches!(value.ty, Ty::Named(_)))
                        && !matches!((&declared, &value.ty), (Ty::List(to), Ty::List(from)) if matches!(to.as_ref(), Ty::Dyn(_)) && matches!(from.as_ref(), Ty::Named(_)))
                    {
                        return Err(());
                    }
                }
                let dyn_list = match (&declared_ty, &value.kind) {
                    (Ty::List(to), HirKind::List(values)) if declared_ty != value.ty => {
                        match to.as_ref() {
                            Ty::Dyn(trait_name) => Some((values, trait_name.as_str())),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                let (code, owns_code) = if let Some((values, trait_name)) = dyn_list {
                    (self.dyn_list_literal(values, trait_name)?, false)
                } else {
                    let value_code = self.expr(value)?;
                    let converted_list = declared_ty != value.ty
                        && matches!((&declared_ty, &value.ty), (Ty::List(to), Ty::List(from)) if matches!(to.as_ref(), Ty::Dyn(_)) && matches!(from.as_ref(), Ty::Named(_)));
                    let code = if converted_list {
                        self.coerce_dyn_list(
                            value_code,
                            &value.ty,
                            &declared_ty,
                            Self::borrowed_expr(value),
                        )?
                    } else {
                        self.coerce_dyn(value_code, &value.ty, &declared_ty)?
                    };
                    (
                        code,
                        if converted_list {
                            false
                        } else {
                            Self::borrowed_expr(value)
                        },
                    )
                };
                out.push_str(&format!("    {ty} {name} = {code};\n"));
                self.track_owned_local(name, &declared_ty, owns_code, out);
                self.scopes.last_mut().expect("scope").insert(name.clone());
            }
            HirStmt::Assign { name, value } => {
                let code = self.expr(value)?;
                if self.declared(name) {
                    if self.owned_local(name) && self.managed(&value.ty) {
                        let temp = self.next_temp();
                        let ty = self.c_type(&value.ty)?;
                        out.push_str(&format!("    {ty} {temp} = {code};\n"));
                        if Self::borrowed_expr(value) {
                            if let Some(retain) = self.retain_managed_value(&temp, &value.ty) {
                                out.push_str(&format!("    {retain};\n"));
                            }
                        }
                        let release = self.release_managed_value(name, &value.ty).ok_or(())?;
                        out.push_str(&format!("    {release}; {name} = {temp};\n"));
                    } else {
                        out.push_str(&format!("    {name} = {code};\n"));
                    }
                } else {
                    let ty = self.c_type(&value.ty)?;
                    out.push_str(&format!("    {ty} {name} = {code};\n"));
                    self.track_owned_local(name, &value.ty, Self::borrowed_expr(value), out);
                    self.scopes.last_mut().expect("scope").insert(name.clone());
                }
            }
            HirStmt::FieldAssign { target, value } => {
                let HirKind::Field(obj, field) = &target.kind else {
                    return Err(());
                };
                let field_ty = self.field(&obj.ty, field)?;
                let target_ty = self.field_type(&obj.ty, field)?;
                if target_ty != target.ty {
                    return Err(());
                }
                let (o, value_code) = (self.expr(obj)?, self.expr(value)?);
                let v = self.coerce_dyn(value_code, &value.ty, &target_ty)?;
                let value_c = self.c_type(&target_ty)?;
                if value_c != field_ty {
                    return Err(());
                }
                if self.managed(&target_ty) {
                    // Same ownership as the AST path: the field keeps its own
                    // reference to a borrowed value, transfers a fresh value,
                    // and drops the old value. Evaluate before releasing so
                    // self-assignment through an alias remains valid.
                    let temp = self.next_temp();
                    let mut transition = String::new();
                    if Self::borrowed_expr(value) {
                        let retain = self.retain_managed_value(&temp, &target_ty).ok_or(())?;
                        transition.push_str(&format!("{retain}; "));
                    }
                    let release = self
                        .release_managed_value(&format!("({o})->{field}"), &target_ty)
                        .ok_or(())?;
                    out.push_str(&format!(
                        "    {field_ty} {temp} = {v}; {transition}{release}; ({o})->{field} = {temp};\n"
                    ));
                } else {
                    if !c_compatible(&self.c_type(&value.ty)?, &field_ty)
                        && self.c_type(&value.ty)? != field_ty
                    {
                        return Err(());
                    }
                    out.push_str(&format!("    {o}->{field} = {v};\n"));
                }
            }
            HirStmt::Return(Some(value)) => {
                let code = self.expr(value)?;
                let ret = self.ret.clone();
                self.emit_return(Some(value), code, &ret, out)?;
            }
            HirStmt::Return(None) => {
                self.cleanup(out, None);
                out.push_str("    return;\n");
            }
            HirStmt::Break(None) => {
                self.emit_control_cleanup(out);
                out.push_str("    break;\n");
            }
            HirStmt::Continue => {
                self.emit_control_cleanup(out);
                out.push_str("    continue;\n");
            }
            HirStmt::While { cond, body } => {
                let c = self.expr(cond)?;
                out.push_str(&format!("    while ({c}) {{\n"));
                let frame = self.begin_loop();
                self.scoped_stmts(body, out)?;
                self.end_loop(frame, out);
                out.push_str("    }\n");
            }
            HirStmt::For { var, iter, body } => {
                if let HirKind::Range(start, kind, end, step) = &iter.kind {
                    if start.ty != Ty::Int || end.ty != Ty::Int {
                        return Err(());
                    }
                    let (s, e) = (self.expr(start)?, self.expr(end)?);
                    let cmp = if *kind == RangeKind::To { "<=" } else { "<" };
                    // The bounds are evaluated once, before the loop variable exists.
                    let (first, last) = (self.next_temp(), self.next_temp());
                    let mut head = format!("int64_t {first} = {s}; int64_t {last} = {e};");
                    let (test, next) = match step {
                        Some(step) if step.ty == Ty::Int => {
                            let (by, step) = (self.next_temp(), self.expr(step)?);
                            head.push_str(&format!(" int64_t {by} = {step};"));
                            crate::codegen::stepped_range(var, cmp, &last, &by)
                        }
                        Some(_) => return Err(()),
                        None => (format!("{var} {cmp} {last}"), format!("{var}++")),
                    };
                    out.push_str(&format!(
                        "    {{ {head} for (int64_t {var} = {first}; {test}; {next}) {{\n"
                    ));
                    let frame = self.begin_loop();
                    self.scopes.push(HashSet::from([var.clone()]));
                    self.scoped_stmts(body, out)?;
                    self.scopes.pop();
                    self.end_loop(frame, out);
                    out.push_str("    } }\n");
                    return Ok(());
                }

                let Ty::List(elem) = &iter.ty else {
                    return Err(());
                };
                let list_c = self.c_type(&iter.ty)?;
                let elem_c = self.c_type(elem)?;
                let list_temp = self.next_temp();
                let index_temp = self.next_temp();
                let mut iter_code = self.expr(iter)?;
                let mut owns_iter = !Self::borrowed_expr(iter);
                let effect = crate::order::hir_loop_effect(iter, body);
                if effect == crate::order::ListEffect::Change {
                    let name = list_c.trim_end_matches('*');
                    let (source, copy) = (self.next_temp(), self.next_temp());
                    let release = if owns_iter {
                        format!("ostrin_release((void*){source}); ")
                    } else {
                        String::new()
                    };
                    iter_code = format!(
                        "({{ {list_c} {source} = {iter_code}; {list_c} {copy} = {name}_new_from_array({source}->items, {source}->length); {release}{copy}; }})"
                    );
                    owns_iter = true;
                }
                // Keep an owned iterable outside the per-iteration control
                // frame: return must release it, while break/continue must
                // leave its final release to the enclosing loop scope.
                self.owned_block_locals.push(if owns_iter {
                    vec![(list_temp.clone(), iter.ty.clone())]
                } else {
                    Vec::new()
                });
                // Elements that the body adds at the end are not visited.
                let (length, end) = if effect != crate::order::ListEffect::None {
                    let length = self.next_temp();
                    (format!("int64_t {length} = {list_temp}->length; "), length)
                } else {
                    (String::new(), format!("{list_temp}->length"))
                };
                out.push_str(&format!(
                    "    {{ {list_c} {list_temp} = {iter_code}; {length}for (int64_t {index_temp} = 0; {index_temp} < {end}; {index_temp}++) {{ {elem_c} {var} = {list_temp}->items[{index_temp}];\n"
                ));
                let frame = self.begin_loop();
                self.scopes.push(HashSet::from([var.clone()]));
                self.track_owned_local(var, elem, true, out);
                self.scoped_stmts(body, out)?;
                self.scopes.pop();
                self.end_loop(frame, out);
                out.push_str("    }\n");
                // A temporary list (literal or call result) is owned by the loop.
                if owns_iter {
                    out.push_str(&format!("    ostrin_release((void*){list_temp});\n"));
                }
                self.owned_block_locals
                    .pop()
                    .expect("iterable ownership frame must exist");
                out.push_str("    }\n");
            }
            HirStmt::Expr(e) => self.expr_stmt(e, out)?,
            _ => return Err(()),
        }
        Ok(())
    }

    /// An expression whose value is discarded (statement position).
    fn expr_stmt(&mut self, e: &HirExpr, out: &mut String) -> Bail<()> {
        match &e.kind {
            HirKind::If(cond, then_block, else_block) => {
                let c = self.expr(cond)?;
                out.push_str(&format!("    if ({c}) {{\n"));
                self.scoped_stmts(then_block, out)?;
                out.push_str("    }");
                if let Some(else_block) = else_block {
                    out.push_str(" else {\n");
                    self.scoped_stmts(else_block, out)?;
                    out.push_str("    }");
                }
                out.push('\n');
            }
            HirKind::Block(block) => {
                out.push_str("    {\n");
                self.scoped_stmts(block, out)?;
                out.push_str("    }\n");
            }
            _ => {
                let code = self.expr(e)?;
                let discarded = self.next_temp();
                match self.release_managed_value(&discarded, &e.ty) {
                    // An owned result that nobody uses is released at once.
                    Some(release) if !Self::borrowed_expr(e) => {
                        let ty = self.c_type(&e.ty)?;
                        out.push_str(&format!(
                            "    {{ {ty} {discarded} = {code}; {release}; }}\n"
                        ));
                    }
                    _ => out.push_str(&format!("    {code};\n")),
                }
            }
        }
        Ok(())
    }

    /// `match`, compiled like the AST path: a scrutinee variable, a `matched` flag, a result
    /// variable and one `if (!matched && <pattern>)` per arm, in source order.
    fn matching(
        &mut self,
        e: &HirExpr,
        scrutinee: &HirExpr,
        arms: &[crate::hir::HirArm],
    ) -> Bail<String> {
        if arms.is_empty() {
            return Err(());
        }
        let scrutinee_c = self.c_type(&scrutinee.ty)?;
        let void = e.ty == Ty::Void;
        let result_c = if void {
            String::new()
        } else {
            self.c_type(&e.ty)?
        };
        let scrutinee_code = self.expr(scrutinee)?;
        self.temp += 1;
        let (svar, mvar, rvar) = (
            format!("__hir_s{}", self.temp),
            format!("__hir_m{}", self.temp),
            format!("__hir_r{}", self.temp),
        );
        // A scrutinee made for this match belongs to it: `return` inside an arm releases it too.
        let owned = self.owned_value(scrutinee);
        self.owned_block_locals.push(if owned {
            vec![(svar.clone(), scrutinee.ty.clone())]
        } else {
            Vec::new()
        });
        let mut blocks = String::new();
        for arm in arms {
            let mut condition = format!("!{mvar}");
            let mut bindings = String::new();
            let mut bound = HashSet::new();
            self.pattern(
                &arm.pattern,
                &svar,
                &scrutinee.ty,
                &mut condition,
                &mut bindings,
                &mut bound,
            )?;
            self.scopes.push(bound);
            let guard = match &arm.guard {
                Some(g) => Some(self.expr(g)?),
                None => None,
            };
            let body = self.block_value(&arm.body);
            self.scopes.pop();
            let body = body?;
            let commit = if void {
                format!("{body}; {mvar} = 1;")
            } else {
                format!("{rvar} = {body}; {mvar} = 1;")
            };
            let commit = match guard {
                Some(g) => format!("if ({g}) {{ {commit} }}"),
                None => commit,
            };
            blocks.push_str(&format!("if ({condition}) {{ {bindings} {commit} }} "));
        }
        self.owned_block_locals
            .pop()
            .expect("scrutinee ownership frame must exist");
        let release = if owned {
            format!(
                "{};",
                self.release_managed_value(&svar, &scrutinee.ty).ok_or(())?
            )
        } else {
            String::new()
        };
        let decl = if void {
            String::new()
        } else {
            format!("{result_c} {rvar};")
        };
        let yielded = if void { "(void)0".to_string() } else { rvar };
        Ok(format!(
            "({{ {scrutinee_c} {svar} = {scrutinee_code}; int {mvar} = 0; {decl} {blocks} if (!{mvar}) {{ fprintf(stderr, \"ostrin: non-exhaustive match at runtime\\n\"); abort(); }} {release} {yielded}; }})"
        ))
    }

    /// One pattern: its condition (appended to `condition`) and the bindings it introduces.
    fn pattern(
        &mut self,
        pattern: &crate::ast::Pattern,
        var: &str,
        ty: &Ty,
        condition: &mut String,
        bindings: &mut String,
        bound: &mut HashSet<String>,
    ) -> Bail<()> {
        use crate::ast::Pattern;
        let c = self.c_type(ty)?;
        match pattern {
            Pattern::Wildcard => Ok(()),
            Pattern::Ident(name) if name == "None" && is_option(ty) => {
                condition.push_str(&format!(" && !{var}.has"));
                Ok(())
            }
            Pattern::Variant(name, fields) if is_option(ty) && name == "Some" => {
                let inner = option_inner(ty)?;
                if fields.len() != 1 {
                    return Err(());
                }
                condition.push_str(&format!(" && {var}.has"));
                self.pattern(
                    &fields[0].1,
                    &format!("{var}.value"),
                    &inner,
                    condition,
                    bindings,
                    bound,
                )
            }
            Pattern::Variant(name, fields)
                if is_result(ty) && matches!(name.as_str(), "Ok" | "Err") =>
            {
                let (ok, err) = result_types(ty)?;
                let (field_ty, flag, field) = if name == "Ok" {
                    (ok, "ok", "value")
                } else {
                    (err, "!ok", "error")
                };
                if fields.len() != 1 {
                    return Err(());
                }
                if flag == "ok" {
                    condition.push_str(&format!(" && {var}.ok"));
                } else {
                    condition.push_str(&format!(" && !{var}.ok"));
                }
                self.pattern(
                    &fields[0].1,
                    &format!("{var}.{field}"),
                    &field_ty,
                    condition,
                    bindings,
                    bound,
                )
            }
            Pattern::Ident(name) => {
                let unit = self.variant(name, ty).filter(|v| {
                    v.fields.is_empty()
                        && self.c_type(ty).ok().as_deref() == Some(v.enum_name.as_str())
                });
                match unit {
                    Some(v) => {
                        condition.push_str(&format!(" && ({var}.tag == {})", v.tag));
                    }
                    None => {
                        bindings.push_str(&format!("{c} {name} = {var}; "));
                        bound.insert(name.clone());
                    }
                }
                Ok(())
            }
            Pattern::Variant(name, fields) => {
                let v = self
                    .variant(name, ty)
                    .filter(|v| self.c_type(ty).ok().as_deref() == Some(v.enum_name.as_str()))
                    .ok_or(())?;
                condition.push_str(&format!(" && ({var}.tag == {})", v.tag));
                for (position, (field_name, sub)) in fields.iter().enumerate() {
                    let (actual, field_c) = v
                        .fields
                        .iter()
                        .find(|(n, _)| n == field_name)
                        .or_else(|| v.fields.get(position))
                        .ok_or(())?
                        .clone();
                    let field_ty = self.ty_of_c(&field_c)?;
                    self.pattern(
                        sub,
                        &crate::codegen::enum_field_value(
                            &format!("{var}.data.{name}.{actual}"),
                            &v.enum_name,
                            &field_c,
                        ),
                        &field_ty,
                        condition,
                        bindings,
                        bound,
                    )?;
                }
                Ok(())
            }
            Pattern::Literal(lit) => {
                let code = match lit.unlocated() {
                    Expr::IntLiteral(v) if *ty == Ty::Int => format!("INT64_C({v})"),
                    Expr::BoolLiteral(v) if *ty == Ty::Bool => v.to_string(),
                    Expr::StringLiteral(s) if *ty == Ty::String => {
                        crate::codegen::c_string_literal(s)
                    }
                    _ => return Err(()),
                };
                condition.push_str(&if *ty == Ty::String {
                    format!(" && (strcmp({var}, {code}) == 0)")
                } else {
                    format!(" && ({var} == {code})")
                });
                Ok(())
            }
            Pattern::Range(lo, kind, hi) => {
                let (Expr::IntLiteral(lo), Expr::IntLiteral(hi)) = (lo.unlocated(), hi.unlocated())
                else {
                    return Err(());
                };
                if *ty != Ty::Int {
                    return Err(());
                }
                let upper = if *kind == RangeKind::To { "<=" } else { "<" };
                condition.push_str(&format!(
                    " && ({var} >= INT64_C({lo}) && {var} {upper} INT64_C({hi}))"
                ));
                Ok(())
            }
        }
    }

    /// The `Ty` a variant field's C type stands for (only the types this emitter handles).
    fn ty_of_c(&self, c: &str) -> Bail<Ty> {
        Ok(match c {
            "int64_t" => Ty::Int,
            "double" => Ty::Float,
            "float" => Ty::Float32,
            "int8_t" => Ty::Sized(IntKind::I8),
            "int16_t" => Ty::Sized(IntKind::I16),
            "int32_t" => Ty::Sized(IntKind::I32),
            "uint8_t" => Ty::Sized(IntKind::U8),
            "uint16_t" => Ty::Sized(IntKind::U16),
            "uint32_t" => Ty::Sized(IntKind::U32),
            "uint64_t" => Ty::Sized(IntKind::U64),
            "ostrin_char" => Ty::Sized(IntKind::Char),
            "bool" => Ty::Bool,
            "const char*" => Ty::String,
            other => {
                if let Some(name) = other.strip_suffix('*') {
                    if self.world.records.contains_key(name) {
                        return Ok(Ty::Named(name.to_string()));
                    }
                }
                if self.world.enums.contains(other) {
                    return Ok(Ty::Named(other.to_string()));
                }
                return Err(());
            }
        })
    }

    fn block_value(&mut self, block: &HirBlock) -> Bail<String> {
        let mut body = String::new();
        let frame = self.owned_block_locals.len();
        self.owned_block_locals.push(Vec::new());
        self.scopes.push(HashSet::new());
        for stmt in &block.stmts {
            self.stmt(stmt, &mut body)?;
        }
        let tail_expr = block.tail.as_ref();
        let tail = match tail_expr {
            Some(t) => self.expr(t)?,
            None => "(void)0".to_string(),
        };
        // Only a local of this block is handed over: one of an outer block is released there, so its value is retained.
        let transfer = tail_expr
            .and_then(|value| self.owned_local_expr(value))
            .filter(|local| {
                self.owned_block_locals[frame]
                    .iter()
                    .any(|(name, _)| name == local)
            });
        let tail_ty = tail_expr.map(|value| value.ty.clone()).unwrap_or(Ty::Void);
        self.scopes.pop();
        let result = if self.managed(&tail_ty) {
            let cty = self.c_type(&tail_ty)?;
            let temp = self.next_temp();
            body.push_str(&format!("    {cty} {temp} = {tail};\n"));
            if transfer.is_none() && tail_expr.is_some_and(|value| Self::borrowed_expr(value)) {
                if let Some(retain) = self.retain_managed_value(&temp, &tail_ty) {
                    body.push_str(&format!("    {retain};\n"));
                }
            }
            for (name, ty) in self.owned_block_locals[frame].iter().rev() {
                if transfer == Some(name.clone()) || !self.managed(ty) {
                    continue;
                }
                if let Some(release) = self.release_managed_value(name, ty) {
                    body.push_str(&format!("    {release};\n"));
                }
            }
            format!("({{ {body} {temp}; }})")
        } else {
            // The value can read the locals of the block, so they are released after it.
            let mut releases = String::new();
            for (name, ty) in self.owned_block_locals[frame].iter().rev() {
                if !self.managed(ty) {
                    continue;
                }
                if let Some(release) = self.release_managed_value(name, ty) {
                    releases.push_str(&format!("    {release};\n"));
                }
            }
            if releases.is_empty() {
                format!("({{ {body} {tail}; }})")
            } else if tail_ty == Ty::Void {
                format!("({{ {body} {tail};\n{releases} (void)0; }})")
            } else {
                let cty = self.c_type(&tail_ty)?;
                let temp = self.next_temp();
                format!("({{ {body} {cty} {temp} = {tail};\n{releases} {temp}; }})")
            }
        };
        self.owned_block_locals
            .pop()
            .expect("block ownership frame must exist");
        Ok(result)
    }

    fn sized_binary(&mut self, op: BinOp, left: &HirExpr, right: &HirExpr) -> Bail<String> {
        let (Ty::Sized(kind), Ty::Sized(other)) = (&left.ty, &right.ty) else {
            return Err(());
        };
        if kind != other {
            return Err(());
        }
        let (lc, rc) = (self.expr(left)?, self.expr(right)?);
        let c = kind.c_type();
        let a = self.next_temp();
        let b = self.next_temp();
        let result = self.next_temp();
        let decl = format!("{c} {a} = {lc}; {c} {b} = {rc};");
        let overflow = "fprintf(stderr, \"runtime error: integer overflow\\n\"); exit(1);";
        Ok(match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                let builtin = match op {
                    BinOp::Add => "__builtin_add_overflow",
                    BinOp::Sub => "__builtin_sub_overflow",
                    BinOp::Mul => "__builtin_mul_overflow",
                    _ => unreachable!(),
                };
                format!("({{ {decl} {c} {result}; if ({builtin}({a}, {b}, &{result})) {{ {overflow} }} {result}; }})")
            }
            BinOp::Div => format!(
                "({{ {decl} if ({b} == 0) {{ fprintf(stderr, \"runtime error: division by zero\\n\"); exit(1); }} __int128 __q = (__int128){a} / (__int128){b}; if (__q < (__int128){} || __q > (__int128){}) {{ {overflow} }} ({c})__q; }})",
                kind.min(),
                kind.max()
            ),
            BinOp::Rem => format!(
                "({{ {decl} if ({b} == 0) {{ fprintf(stderr, \"runtime error: division by zero\\n\"); exit(1); }} ({c})((__int128){a} % (__int128){b}); }})"
            ),
            BinOp::Eq => format!("(({lc}) == ({rc}))"),
            BinOp::NotEq => format!("(({lc}) != ({rc}))"),
            BinOp::Lt => format!("(({lc}) < ({rc}))"),
            BinOp::Gt => format!("(({lc}) > ({rc}))"),
            BinOp::LtEq => format!("(({lc}) <= ({rc}))"),
            BinOp::GtEq => format!("(({lc}) >= ({rc}))"),
            BinOp::And | BinOp::Or => return Err(()),
        })
    }

    fn float32_binary(&mut self, op: BinOp, left: &HirExpr, right: &HirExpr) -> Bail<String> {
        if left.ty != Ty::Float32 || right.ty != Ty::Float32 {
            return Err(());
        }
        let (lc, rc) = (self.expr(left)?, self.expr(right)?);
        let c_op = match op {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => return Ok(format!("fmodf({lc}, {rc})")),
            BinOp::Eq => "==",
            BinOp::NotEq => "!=",
            BinOp::Lt => "<",
            BinOp::Gt => ">",
            BinOp::LtEq => "<=",
            BinOp::GtEq => ">=",
            BinOp::And | BinOp::Or => return Err(()),
        };
        let result = matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div);
        Ok(if result {
            format!("((float)(({lc}) {c_op} ({rc})))")
        } else {
            format!("(({lc}) {c_op} ({rc}))")
        })
    }

    fn expr(&mut self, e: &HirExpr) -> Bail<String> {
        let code = self.expr_in_order(e)?;
        // When `e` is an operand whose order matters, its value goes to a temporary.
        let address = std::ptr::from_ref(e) as usize;
        let found = self.ordered.last().and_then(|ordered| {
            let index = ordered.operands.iter().position(|at| *at == address)?;
            Some((index, ordered.temporaries[index].clone()))
        });
        let Some((index, before)) = found.filter(|_| e.ty != Ty::Void) else {
            return Ok(code);
        };
        let temporary = match before {
            Some((temporary, _)) => temporary,
            None => self.next_temp(),
        };
        let statement = format!("{} {temporary} = {code}; ", self.c_type(&e.ty)?);
        if let Some(ordered) = self.ordered.last_mut() {
            ordered.temporaries[index] = Some((temporary.clone(), statement));
        }
        Ok(temporary)
    }

    /// Emits `e`; when the order of its operands can be noticed, C evaluates them first, one per statement.
    fn expr_in_order(&mut self, e: &HirExpr) -> Bail<String> {
        let operands: Vec<usize> = crate::order::ordered_hir_operands(e)
            .into_iter()
            .map(|operand| std::ptr::from_ref(operand) as usize)
            .collect();
        if operands.is_empty() {
            return self.expr_value(e);
        }
        let depth = self.ordered.len();
        self.ordered.push(OrderedOperands {
            temporaries: vec![None; operands.len()],
            operands,
        });
        let code = self.expr_value(e);
        let ordered = self.ordered.drain(depth..).next();
        let code = code?;
        let statements: String = ordered
            .into_iter()
            .flat_map(|ordered| ordered.temporaries)
            .flatten()
            .map(|(_, statement)| statement)
            .collect();
        if statements.is_empty() {
            return Ok(code);
        }
        Ok(format!("({{ {statements}{code}; }})"))
    }

    fn expr_value(&mut self, e: &HirExpr) -> Bail<String> {
        if e.ty != Ty::Void {
            self.c_type(&e.ty)?;
        }
        match &e.kind {
            HirKind::Int(v) => match &e.ty {
                Ty::Sized(kind) => Ok(format!("(({}){})", kind.c_type(), v)),
                _ => Ok(format!("INT64_C({v})")),
            },
            HirKind::Sized(v, kind) => Ok(format!("(({}){})", kind.c_type(), v)),
            HirKind::Float(v) => match e.ty {
                Ty::Float32 => Ok(format!("((float)({v:?}))")),
                _ => Ok(format!("{v:?}")),
            },
            HirKind::Float32(v) => Ok(format!("((float)({v:?}))")),
            HirKind::Bool(v) => Ok(if *v { "true" } else { "false" }.to_string()),
            HirKind::Str(s) => Ok(crate::codegen::c_string_literal(s)),
            HirKind::Local(name) => Ok(name.clone()),
            HirKind::Lambda(lambda) => self.lambda_expr(e, &lambda.params, &lambda.body),
            HirKind::Global(name)
                if self
                    .variant(name, &e.ty)
                    .is_some_and(|v| v.fields.is_empty()) =>
            {
                let v = self.variant(name, &e.ty).ok_or(())?;
                if self.c_type(&e.ty)? != v.enum_name {
                    return Err(());
                }
                Ok(format!("(({}){{ .tag = {} }})", v.enum_name, v.tag))
            }
            HirKind::Global(name) if name == "None" && is_option(&e.ty) => {
                Ok(format!("(({}){{ .has = false }})", self.c_type(&e.ty)?))
            }
            HirKind::Global(name) if self.world.functions.contains_key(name) && is_fn(&e.ty) => {
                self.function_value(e, name)
            }
            HirKind::Match(scrutinee, arms) => self.matching(e, scrutinee, arms),
            HirKind::Field(obj, field) => {
                let field_ty = self.field(&obj.ty, field)?;
                if field_ty != self.c_type(&e.ty)? {
                    return Err(());
                }
                if Self::borrowed_expr(obj) {
                    return Ok(format!("{}->{field}", self.expr(obj)?));
                }
                let object = self.expr(obj)?;
                let object_c = self.c_type(&obj.ty)?;
                let owner = self.next_temp();
                let value = self.next_temp();
                let retain = self
                    .retain_managed_value(&value, &e.ty)
                    .map(|r| format!("{r}; "))
                    .unwrap_or_default();
                let release = self
                    .release_managed_value(&owner, &obj.ty)
                    .map(|r| format!("{r}; "))
                    .unwrap_or_default();
                Ok(format!("({{ {object_c} {owner} = {object}; {field_ty} {value} = {owner}->{field}; {retain}{release}{value}; }})"))
            }
            HirKind::DynCoerce(value) => {
                let code = self.expr(value)?;
                self.coerce_dyn(code, &value.ty, &e.ty)
            }
            HirKind::Record { fields, .. } => {
                let record = match &e.ty {
                    Ty::Named(name) if self.world.records.contains_key(name) => name.clone(),
                    Ty::Applied(..) => self
                        .world
                        .applied_records
                        .get(&e.ty.describe())
                        .cloned()
                        .ok_or(())?,
                    _ => return Err(()),
                };
                let declared = self.world.records.get(&record).ok_or(())?.clone();
                if fields.len() != declared.len() {
                    return Err(());
                }
                // Same shape as the AST path: allocate, then assign each field in source order.
                let temp = format!("__hir_rec{}", self.scopes.len());
                let mut body = format!(
                    "{record}* {temp} = ({record}*)ostrin_calloc_with_drop(1, sizeof({record}), (void (*)(void*))(ostrin_drop_{record})); if (!{temp}) {{ fprintf(stderr, \"ostrin: out of memory\\n\"); exit(1); }} "
                );
                for (field, value) in fields {
                    let want = declared
                        .iter()
                        .find(|(f, _)| f == field)
                        .map(|(_, t)| t.clone())
                        .ok_or(())?;
                    let target_ty = self
                        .world
                        .record_field_types
                        .get(&record)
                        .and_then(|fields| {
                            fields
                                .iter()
                                .find(|(candidate, _)| candidate == field)
                                .map(|(_, ty)| ty.clone())
                        })
                        .ok_or(())?;
                    let have = self.c_type(&target_ty)?;
                    if have != want {
                        return Err(());
                    }
                    let value_code = self.expr(value)?;
                    let code = self.coerce_dyn(value_code, &value.ty, &target_ty)?;
                    body.push_str(&format!("{temp}->{field} = {code}; "));
                    if Self::borrowed_expr(value) {
                        if let Some(retain) =
                            self.retain_managed_value(&format!("{temp}->{field}"), &target_ty)
                        {
                            body.push_str(&retain);
                            body.push_str("; ");
                        }
                    }
                }
                Ok(format!("({{ {body} {temp}; }})"))
            }
            HirKind::List(values) => self.list_literal(e, values),
            HirKind::Set(values) => self.set_literal(e, values),
            HirKind::Map(values) => self.map_literal(e, values),
            HirKind::EmptyCollection(_, _) => self.empty_collection(e),
            HirKind::Index(obj, index) => {
                let Ty::List(elem) = &obj.ty else {
                    return Err(());
                };
                if index.ty != Ty::Int || e.ty != **elem {
                    return Err(());
                }
                let list_name = self.mangle_type(&obj.ty)?;
                let obj_code = self.expr(obj)?;
                let index_code = self.expr(index)?;
                if Self::borrowed_expr(obj) {
                    return Ok(format!("{list_name}_get({obj_code}, {index_code})"));
                }
                // A fresh container is read through a temporary: the element is retained and the container released.
                let owner = self.next_temp();
                let value = self.next_temp();
                let owner_c = self.c_type(&obj.ty)?;
                let value_c = self.c_type(&e.ty)?;
                let retain = self
                    .retain_managed_value(&value, &e.ty)
                    .map(|r| format!("{r}; "))
                    .unwrap_or_default();
                let release = self
                    .release_managed_value(&owner, &obj.ty)
                    .map(|r| format!("{r}; "))
                    .unwrap_or_default();
                Ok(format!("({{ {owner_c} {owner} = {obj_code}; {value_c} {value} = {list_name}_get({owner}, {index_code}); {retain}{release}{value}; }})"))
            }
            HirKind::MethodCall {
                recv,
                method,
                args,
                subst: None,
                type_args,
            } if type_args.is_empty() => {
                if is_option(&recv.ty) {
                    return self.option_method(e, recv, method, args);
                }
                if is_result(&recv.ty) {
                    return self.result_method(e, recv, method, args);
                }
                if is_list(&recv.ty) || is_map(&recv.ty) || is_set(&recv.ty) {
                    return self.collection_method(e, recv, method, args);
                }
                if let Ty::Dyn(trait_name) = &recv.ty {
                    let (params, ret) = self
                        .world
                        .trait_methods
                        .get(trait_name)
                        .and_then(|methods| methods.get(method))
                        .cloned()
                        .ok_or(())?;
                    if params.len() != args.len() || args.iter().any(|a| a.name.is_some()) {
                        return Err(());
                    }
                    if e.ty == Ty::Void {
                        if ret != "void" {
                            return Err(());
                        }
                    } else if ret != self.c_type(&e.ty)? {
                        return Err(());
                    }
                    let recv_code = self.expr(recv)?;
                    let temp = self.next_temp();
                    let mut call_args = vec![format!("{temp}.self")];
                    for (arg, want) in args.iter().zip(&params) {
                        if !c_compatible(&self.c_type(&arg.value.ty)?, want) {
                            return Err(());
                        }
                        call_args.push(self.expr(&arg.value)?);
                    }
                    let call = format!("{temp}.vtable->{method}({})", call_args.join(", "));
                    return Ok(format!(
                        "({{ {trait_name}_Dyn {temp} = {recv_code}; {call}; }})"
                    ));
                }
                if method == "to_string" && args.is_empty() && e.ty == Ty::String {
                    let recv_code = self.expr(recv)?;
                    match &recv.ty {
                        Ty::Float32 => return Ok(format!("ostrin_single_to_string({recv_code})")),
                        Ty::Sized(kind) if kind.is_signed() => {
                            return Ok(format!("ostrin_int_to_string({recv_code})"))
                        }
                        Ty::Sized(IntKind::Char) => {
                            return Ok(format!("ostrin_char_to_string({recv_code})"))
                        }
                        Ty::Sized(_) => return Ok(format!("ostrin_uint_to_string({recv_code})")),
                        _ => {}
                    }
                }
                let owner = match own_type_key(&recv.ty, || self.c_type(&recv.ty)) {
                    Some(key) => key,
                    None => self.record_name(&recv.ty)?,
                };
                let (c_name, params, ret) = self
                    .world
                    .methods
                    .get(&(owner, method.clone()))
                    .ok_or(())?
                    .clone();
                if params.len() != args.len() + 1
                    || params[0] != self.c_type(&recv.ty)?
                    || args.iter().any(|a| a.name.is_some())
                {
                    return Err(());
                }
                if e.ty == Ty::Void {
                    if ret != "void" {
                        return Err(());
                    }
                } else if ret != self.c_type(&e.ty)? {
                    return Err(());
                }
                let (mut setup, mut cleanup) = (String::new(), String::new());
                let code = self.expr(recv)?;
                let mut codes = vec![self.passed(recv, code, &mut setup, &mut cleanup)?];
                for (arg, want) in args.iter().zip(&params[1..]) {
                    if !c_compatible(&self.c_type(&arg.value.ty)?, want) {
                        return Err(());
                    }
                    let code = self.expr(&arg.value)?;
                    codes.push(self.passed(&arg.value, code, &mut setup, &mut cleanup)?);
                }
                let call = format!("{c_name}({})", codes.join(", "));
                self.call_between(call, &e.ty, &setup, &cleanup)
            }
            HirKind::Unary(op, inner) => {
                if !is_scalar(&inner.ty) {
                    return Err(());
                }
                let code = self.expr(inner)?;
                match op {
                    UnaryOp::Neg if inner.ty == Ty::Int => Ok(format!("ostrin_ineg({code})")),
                    UnaryOp::Neg if matches!(inner.ty, Ty::Float | Ty::Float32) => {
                        Ok(format!("(-{code})"))
                    }
                    UnaryOp::Neg if matches!(inner.ty, Ty::Sized(kind) if kind.is_signed()) => {
                        Ok(format!("(-{code})"))
                    }
                    UnaryOp::Not if inner.ty == Ty::Bool => Ok(format!("(!{code})")),
                    _ => Err(()),
                }
            }
            HirKind::Binary(op, l, r) => {
                if !is_scalar(&l.ty) || !is_scalar(&r.ty) {
                    return Err(());
                }
                if matches!(l.ty, Ty::Sized(_)) || matches!(r.ty, Ty::Sized(_)) {
                    return self.sized_binary(*op, l, r);
                }
                if matches!(l.ty, Ty::Float32) || matches!(r.ty, Ty::Float32) {
                    return self.float32_binary(*op, l, r);
                }
                let (lc, rc) = (self.expr(l)?, self.expr(r)?);
                if l.ty == Ty::String || r.ty == Ty::String {
                    return match op {
                        BinOp::Add if l.ty == Ty::String && r.ty == Ty::String => {
                            // An owned operand is released once it has been copied into the new string.
                            self.with_operands((l, lc), (r, rc), &Ty::String, |a, b| {
                                format!("ostrin_str_concat({a}, {b})")
                            })
                        }
                        BinOp::Eq if l.ty == r.ty => {
                            self.with_operands((l, lc), (r, rc), &Ty::Bool, |a, b| {
                                format!("(strcmp({a}, {b}) == 0)")
                            })
                        }
                        BinOp::NotEq if l.ty == r.ty => {
                            self.with_operands((l, lc), (r, rc), &Ty::Bool, |a, b| {
                                format!("(strcmp({a}, {b}) != 0)")
                            })
                        }
                        BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq if l.ty == r.ty => {
                            let c_op = match op {
                                BinOp::Lt => "<",
                                BinOp::Gt => ">",
                                BinOp::LtEq => "<=",
                                _ => ">=",
                            };
                            self.with_operands((l, lc), (r, rc), &Ty::Bool, |a, b| {
                                format!("(strcmp({a}, {b}) {c_op} 0)")
                            })
                        }
                        _ => Err(()),
                    };
                }
                if *op == BinOp::Div && l.ty == Ty::Int && r.ty == Ty::Int {
                    return Ok(format!("ostrin_idiv({lc}, {rc})"));
                }
                if *op == BinOp::Rem {
                    return Ok(if l.ty == Ty::Int && r.ty == Ty::Int {
                        format!("ostrin_irem({lc}, {rc})")
                    } else {
                        format!("fmod({lc}, {rc})")
                    });
                }
                if l.ty == Ty::Int && r.ty == Ty::Int {
                    let helper = match op {
                        BinOp::Add => Some("ostrin_iadd"),
                        BinOp::Sub => Some("ostrin_isub"),
                        BinOp::Mul => Some("ostrin_imul"),
                        _ => None,
                    };
                    if let Some(helper) = helper {
                        return Ok(format!("{helper}({lc}, {rc})"));
                    }
                }
                let c_op = match op {
                    BinOp::Add => "+",
                    BinOp::Sub => "-",
                    BinOp::Mul => "*",
                    BinOp::Div => "/",
                    BinOp::Rem => unreachable!("handled above"),
                    BinOp::Eq => "==",
                    BinOp::NotEq => "!=",
                    BinOp::Lt => "<",
                    BinOp::Gt => ">",
                    BinOp::LtEq => "<=",
                    BinOp::GtEq => ">=",
                    BinOp::And => "&&",
                    BinOp::Or => "||",
                };
                Ok(format!("({lc} {c_op} {rc})"))
            }
            HirKind::Call { callee, args, .. }
                if matches!(&callee.kind, HirKind::Global(name) if name == "None")
                    && args.is_empty()
                    && is_option(&e.ty) =>
            {
                Ok(format!("(({}){{ .has = false }})", self.c_type(&e.ty)?))
            }
            HirKind::Call { callee, args, .. } if matches!(&callee.kind, HirKind::Global(name) if matches!(name.as_str(), "Some" | "Ok" | "Err")) =>
            {
                let HirKind::Global(name) = &callee.kind else {
                    return Err(());
                };
                self.constructor(e, name, args)
            }
            HirKind::Call { callee, args, .. } if matches!(&callee.kind, HirKind::Global(name) if self.variant(name, &e.ty).is_some()) =>
            {
                let HirKind::Global(name) = &callee.kind else {
                    return Err(());
                };
                self.variant_constructor(e, name, args)
            }
            HirKind::Call {
                callee,
                args,
                subst: None,
                type_args,
            } if type_args.is_empty() => {
                if matches!(&callee.kind, HirKind::Local(_) | HirKind::Lambda(..))
                    && is_fn(&callee.ty)
                {
                    return self.closure_call(e, callee, args);
                }
                let HirKind::Global(name) = &callee.kind else {
                    return Err(());
                };
                if name == "print"
                    && !self.world.functions.contains_key(name)
                    && args.len() == 1
                    && args[0].name.is_none()
                {
                    let arg = &args[0].value;
                    if !is_scalar(&arg.ty) {
                        return Err(());
                    }
                    let code = self.expr(arg)?;
                    return match arg.ty {
                        Ty::Int => Ok(format!("printf(\"%lld\\n\", (long long)({code}))")),
                        Ty::Float => Ok(format!("ostrin_print_float({code})")),
                        Ty::Float32 => Ok(format!("ostrin_print_single({code})")),
                        Ty::Sized(kind) if kind.is_signed() => {
                            Ok(format!("printf(\"%lld\\n\", (long long)({code}))"))
                        }
                        Ty::Sized(IntKind::Char) => Ok(format!("ostrin_print_char({code})")),
                        Ty::Sized(_) => {
                            Ok(format!("printf(\"%llu\\n\", (unsigned long long)({code}))"))
                        }
                        Ty::Bool => Ok(format!(
                            "printf(\"%s\\n\", (({code}) ? \"true\" : \"false\"))"
                        )),
                        Ty::String if Self::borrowed_expr(arg) => Ok(format!("printf(\"%s\\n\", {code})")),
                        // A fresh string (a concatenation or a call result) is owned by this statement: it is released after printing.
                        Ty::String => Ok(format!(
                            "({{ const char* __print_value = {code}; printf(\"%s\\n\", __print_value); ostrin_release((void*)__print_value); }})"
                        )),
                        _ => Err(()),
                    };
                }
                let (params, ret) = self.world.functions.get(name).ok_or(())?.clone();
                if params.len() != args.len() || args.iter().any(|a| a.name.is_some()) {
                    return Err(());
                }
                for (arg, want) in args.iter().zip(&params) {
                    let actual = self.c_type(&arg.value.ty)?;
                    if !c_compatible(&actual, want)
                        && !(matches!(arg.value.ty, Ty::Named(_)) && want.ends_with("_Dyn"))
                    {
                        return Err(());
                    }
                }
                if e.ty == Ty::Void {
                    if ret != "void" {
                        return Err(());
                    }
                } else if !c_compatible(&self.c_type(&e.ty)?, &ret) {
                    return Err(());
                }
                let emitted_name = self
                    .world
                    .function_c_names
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| (self.world.c_name)(name));
                let mut setup = String::new();
                let mut cleanup = String::new();
                let mut codes = Vec::with_capacity(args.len());
                for (arg, want) in args.iter().zip(&params) {
                    let boxed = matches!(arg.value.ty, Ty::Named(_)) && want.ends_with("_Dyn");
                    let code = if boxed {
                        let target = Ty::Dyn(want.trim_end_matches("_Dyn").to_string());
                        let value_code = self.expr(&arg.value)?;
                        self.coerce_dyn(value_code, &arg.value.ty, &target)?
                    } else {
                        self.expr(&arg.value)?
                    };
                    if boxed {
                        let temp = self.next_temp();
                        let cty =
                            self.c_type(&Ty::Dyn(want.trim_end_matches("_Dyn").to_string()))?;
                        setup.push_str(&format!("{cty} {temp} = {code}; "));
                        let release = self
                            .release_managed_value(
                                &temp,
                                &Ty::Dyn(want.trim_end_matches("_Dyn").to_string()),
                            )
                            .ok_or(())?;
                        cleanup.push_str(&format!("{release}; "));
                        codes.push(temp);
                    } else {
                        codes.push(self.passed(&arg.value, code, &mut setup, &mut cleanup)?);
                    }
                }
                let call = format!("{}({})", emitted_name, codes.join(", "));
                self.call_between(call, &e.ty, &setup, &cleanup)
            }
            HirKind::If(cond, then_block, Some(else_block)) if e.ty != Ty::Void => {
                let c = self.expr(cond)?;
                let (t, f) = (self.block_value(then_block)?, self.block_value(else_block)?);
                Ok(format!("(({c}) ? {t} : {f})"))
            }
            HirKind::Block(block) => self.block_value(block),
            HirKind::Try(inner, handler) => self.try_expr(inner, handler.as_deref()),
            HirKind::As(inner, target) => {
                let code = self.expr(inner)?;
                match target.as_str() {
                    "Float" | "Float64" => Ok(format!("((double)({code}))")),
                    "Float32" => Ok(format!("((float)({code}))")),
                    _ => Err(()),
                }
            }
            _ => Err(()),
        }
    }

    fn constructor(
        &mut self,
        e: &HirExpr,
        name: &str,
        args: &[crate::hir::HirArg],
    ) -> Bail<String> {
        if args.len() != 1 || args[0].name.is_some() {
            return Err(());
        }
        let (container, field, flag, expected) = match (name, &e.ty) {
            ("Some", Ty::Applied(n, ts)) if n == "Option" && ts.len() == 1 => {
                (self.c_type(&e.ty)?, "value", ".has = true", ts[0].clone())
            }
            ("Ok", Ty::Applied(n, ts)) if n == "Result" && ts.len() == 2 => {
                (self.c_type(&e.ty)?, "value", ".ok = true", ts[0].clone())
            }
            ("Err", Ty::Applied(n, ts)) if n == "Result" && ts.len() == 2 => {
                (self.c_type(&e.ty)?, "error", ".ok = false", ts[1].clone())
            }
            _ => return Err(()),
        };
        if args[0].value.ty != expected
            || !c_compatible(&self.c_type(&args[0].value.ty)?, &self.c_type(&expected)?)
        {
            return Err(());
        }
        let mut value = self.expr(&args[0].value)?;
        if expected == Ty::Void {
            value = format!("({{ {value}; 0; }})");
        }
        if self.managed(&expected) && Self::borrowed_expr(&args[0].value) {
            let temp = self.next_temp();
            let retain = self
                .retain_managed_value(&format!("{temp}.{field}"), &expected)
                .ok_or(())?;
            Ok(format!(
                "({{ {container} {temp} = (({container}){{ {flag}, .{field} = {value} }}); {retain}; {temp}; }})"
            ))
        } else {
            Ok(format!("(({container}){{ {flag}, .{field} = {value} }})"))
        }
    }

    fn option_method(
        &mut self,
        e: &HirExpr,
        recv: &HirExpr,
        method: &str,
        args: &[crate::hir::HirArg],
    ) -> Bail<String> {
        let inner = option_inner(&recv.ty)?;
        if args.iter().any(|a| a.name.is_some()) {
            return Err(());
        }
        let rc = self.c_type(&recv.ty)?;
        let recv_code = self.expr(recv)?;
        let temp = self.next_temp();
        match method {
            // A boolean answer keeps no part of the receiver, so a fresh receiver is released after it is read.
            "is_some" | "is_none" if args.is_empty() && e.ty == Ty::Bool => {
                let release = if Self::borrowed_expr(recv) {
                    String::new()
                } else {
                    self.release_managed_value(&temp, &recv.ty)
                        .map(|r| format!("{r}; "))
                        .unwrap_or_default()
                };
                let answer = if method == "is_some" {
                    format!("{temp}.has")
                } else {
                    format!("!{temp}.has")
                };
                Ok(format!(
                    "({{ {rc} {temp} = {recv_code}; bool __is = {answer}; {release}__is; }})"
                ))
            }
            "unwrap" if args.is_empty() && e.ty == inner => {
                self.unwrap_payload(recv, e, &recv_code, &rc, &temp, "has", "unwrap on None")
            }
            "unwrap_or" if args.len() == 1 && e.ty == inner && args[0].value.ty == inner => {
                let fallback = self.expr(&args[0].value)?;
                let result = self.c_type(&e.ty)?;
                let chosen = self.next_temp();
                let keep = self.keep(&chosen, &e.ty);
                let keep_fallback = if self.owned_value(&args[0].value) {
                    ""
                } else {
                    keep.as_str()
                };
                let release = self.release_receiver(recv, &temp)?;
                Ok(format!(
                    "({{ {rc} {temp} = {recv_code}; {result} {chosen}; if ({temp}.has) {{ {chosen} = {temp}.value; {keep}}} else {{ {chosen} = {fallback}; {keep_fallback}}} {release}{chosen}; }})"
                ))
            }
            "ok_or" if args.len() == 1 => {
                let error = args[0].value.ty.clone();
                let Ty::Applied(n, result_args) = &e.ty else {
                    return Err(());
                };
                if n != "Result"
                    || result_args.len() != 2
                    || result_args[0] != inner
                    || result_args[1] != error
                {
                    return Err(());
                }
                let result_c = self.c_type(&e.ty)?;
                let error_code = self.expr(&args[0].value)?;
                let keep = self.keep("__hir_r.value", &inner);
                let keep_error = if self.owned_value(&args[0].value) {
                    String::new()
                } else {
                    self.keep("__hir_r.error", &error)
                };
                let release = self.release_receiver(recv, &temp)?;
                Ok(format!("({{ {rc} {temp} = {recv_code}; {result_c} __hir_r; memset(&__hir_r, 0, sizeof __hir_r); if ({temp}.has) {{ __hir_r.ok = true; __hir_r.value = {temp}.value; {keep}}} else {{ __hir_r.ok = false; __hir_r.error = {error_code}; {keep_error}}} {release}__hir_r; }})"))
            }
            _ => Err(()),
        }
    }

    fn result_method(
        &mut self,
        e: &HirExpr,
        recv: &HirExpr,
        method: &str,
        args: &[crate::hir::HirArg],
    ) -> Bail<String> {
        let (ok, _err) = result_types(&recv.ty)?;
        if args.iter().any(|a| a.name.is_some()) {
            return Err(());
        }
        let rc = self.c_type(&recv.ty)?;
        let recv_code = self.expr(recv)?;
        let temp = self.next_temp();
        match method {
            // A boolean answer keeps no part of the receiver, so a fresh receiver is released after it is read.
            "is_ok" | "is_err" if args.is_empty() && e.ty == Ty::Bool => {
                let release = if Self::borrowed_expr(recv) {
                    String::new()
                } else {
                    self.release_managed_value(&temp, &recv.ty)
                        .map(|r| format!("{r}; "))
                        .unwrap_or_default()
                };
                let answer = if method == "is_ok" {
                    format!("{temp}.ok")
                } else {
                    format!("!{temp}.ok")
                };
                Ok(format!(
                    "({{ {rc} {temp} = {recv_code}; bool __is = {answer}; {release}__is; }})"
                ))
            }
            "unwrap" if args.is_empty() && e.ty == ok => {
                self.unwrap_payload(recv, e, &recv_code, &rc, &temp, "ok", "unwrap on Err")
            }
            "unwrap_or" if args.len() == 1 && e.ty == ok && args[0].value.ty == ok => {
                let fallback = self.expr(&args[0].value)?;
                let result = self.c_type(&e.ty)?;
                let chosen = self.next_temp();
                let keep = self.keep(&chosen, &e.ty);
                let keep_fallback = if self.owned_value(&args[0].value) {
                    ""
                } else {
                    keep.as_str()
                };
                let release = self.release_receiver(recv, &temp)?;
                Ok(format!(
                    "({{ {rc} {temp} = {recv_code}; {result} {chosen}; if ({temp}.ok) {{ {chosen} = {temp}.value; {keep}}} else {{ {chosen} = {fallback}; {keep_fallback}}} {release}{chosen}; }})"
                ))
            }
            "ok" if args.is_empty() => {
                let option = Ty::Applied("Option".to_string(), vec![ok.clone()]);
                if e.ty != option {
                    return Err(());
                }
                let option_c = self.c_type(&option)?;
                // A fresh receiver: the option takes a reference of its own, then the wrapper is released.
                let fresh = !Self::borrowed_expr(recv);
                let keep = if fresh {
                    self.retain_managed_value("__hir_o.value", &ok)
                        .map(|r| format!("{r}; "))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let drop_receiver = if fresh {
                    self.release_managed_value(&temp, &recv.ty)
                        .map(|r| format!("{r}; "))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                Ok(format!("({{ {rc} {temp} = {recv_code}; {option_c} __hir_o; memset(&__hir_o, 0, sizeof __hir_o); if ({temp}.ok) {{ __hir_o.has = true; __hir_o.value = {temp}.value; {keep}}} {drop_receiver}__hir_o; }})"))
            }
            _ => Err(()),
        }
    }

    fn lambda_expr(&mut self, e: &HirExpr, params: &[String], body: &HirBlock) -> Bail<String> {
        let Ty::Fn(param_tys, ret) = &e.ty else {
            return Err(());
        };
        if params.len() != param_tys.len() || hir_contains_lambda(body) {
            return Err(());
        }
        let captures = self.lambda_captures(params, body)?;
        let id = self.world.closure_counter.get();
        self.world.closure_counter.set(id + 1);
        let env_name = format!("OstrinHirEnv_{id}");
        let fn_name = format!("ostrin_hir_lambda_{id}");
        let ret_c = self.c_type(ret)?;
        let param_cs = param_tys
            .iter()
            .map(|ty| self.c_type(ty))
            .collect::<Bail<Vec<_>>>()?;
        let env_fields = captures
            .iter()
            .map(|(name, ty)| Ok(format!("{} {name}; ", self.c_type(ty)?)))
            .collect::<Bail<Vec<_>>>()?;
        let params_c = params
            .iter()
            .zip(&param_cs)
            .map(|(name, ty)| format!(", {ty} {name}"))
            .collect::<String>();

        let mut names = params.iter().cloned().collect::<HashSet<_>>();
        names.extend(captures.iter().map(|(name, _)| name.clone()));
        let mut lambda_emitter = Emitter {
            world: self.world,
            scopes: vec![names],
            ret: (**ret).clone(),
            temp: 0,
            owned_locals: Vec::new(),
            owned_block_locals: Vec::new(),
            ownership_control_frames: Vec::new(),
            ordered: Vec::new(),
        };
        let mut body_c = String::new();
        lambda_emitter.body(body, &mut body_c)?;

        let mut prototype = Vec::new();
        if !captures.is_empty() {
            prototype.push(format!(
                "typedef struct {{ {} }} {env_name};",
                env_fields.join("")
            ));
            let drop_name = format!("ostrin_hir_lambda_env_drop_{id}");
            prototype.push(format!("static void {drop_name}(void* __env);"));
            let mut drop_body = format!("    {env_name}* __e = __env;\n");
            for (name, ty) in &captures {
                if let Some(release) = self.release_managed_value(&format!("__e->{name}"), ty) {
                    drop_body.push_str(&format!("    {release};\n"));
                }
            }
            self.world
                .closure_bodies
                .borrow_mut()
                .push((format!("static void {drop_name}(void* __env)"), drop_body));
        }
        let signature = format!("static {ret_c} {fn_name}(void* __env{params_c})");
        if !captures.is_empty() {
            body_c = format!(
                "    {env_name}* __e = __env;\n{}",
                captures
                    .iter()
                    .map(|(name, ty)| format!(
                        "    {} {name} = __e->{name};\n",
                        self.c_type(ty).unwrap()
                    ))
                    .collect::<String>()
                    + &body_c
            );
        }
        prototype.push(format!("{signature};"));
        self.world.closure_protos.borrow_mut().extend(prototype);
        self.world
            .closure_bodies
            .borrow_mut()
            .push((signature, body_c));

        let env = if captures.is_empty() {
            "NULL".to_string()
        } else {
            let drop_name = format!("ostrin_hir_lambda_env_drop_{id}");
            let assignments = captures
                .iter()
                .map(|(name, ty)| {
                    let retain = self
                        .retain_managed_value(&format!("__ce->{name}"), ty)
                        .map(|body| format!("{body}; "))
                        .unwrap_or_default();
                    format!("__ce->{name} = {name}; {retain}")
                })
                .collect::<String>();
            format!(
                "({{ {env_name}* __ce = ({env_name}*)ostrin_calloc_with_drop(1, sizeof *__ce, (void (*)(void*)){drop_name}); if (!__ce) OSTRIN_OOM(); {assignments} (void*)__ce; }})"
            )
        };
        Ok(format!("((OstrinClosure){{ (void*){fn_name}, {env} }})"))
    }

    fn lambda_captures(&self, params: &[String], body: &HirBlock) -> Bail<Vec<(String, Ty)>> {
        let mut used = HashMap::new();
        let mut bound = params.iter().cloned().collect::<HashSet<_>>();
        collect_hir_locals_block(body, &mut used, &mut bound);
        let mut names = used
            .into_iter()
            .filter(|(name, _)| self.declared(name) && !bound.contains(name))
            .collect::<Vec<_>>();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, ty) in &names {
            self.c_type(ty)?;
        }
        Ok(names)
    }

    fn function_value(&mut self, e: &HirExpr, name: &str) -> Bail<String> {
        let Ty::Fn(params, ret) = &e.ty else {
            return Err(());
        };
        let Some((world_params, world_ret)) = self.world.functions.get(name) else {
            return Err(());
        };
        if world_params.len() != params.len()
            || world_params.iter().zip(params).any(|(actual, expected)| {
                !c_compatible(actual, &self.c_type(expected).unwrap_or_default())
            })
            || *world_ret != self.c_type(ret)?
        {
            return Err(());
        }
        let id = self.world.closure_counter.get();
        self.world.closure_counter.set(id + 1);
        let fn_name = format!("ostrin_hir_thunk_{id}");
        let params_c = world_params
            .iter()
            .enumerate()
            .map(|(index, ty)| format!(", {ty} a{index}"))
            .collect::<String>();
        let args = (0..params.len())
            .map(|index| format!("a{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let signature = format!("static {world_ret} {fn_name}(void* __env{params_c})");
        let call = format!("{}({args})", (self.world.c_name)(name));
        let body = if **ret == Ty::Void {
            format!("    (void)__env; {call};\n")
        } else {
            format!("    (void)__env; return {call};\n")
        };
        self.world
            .closure_protos
            .borrow_mut()
            .push(format!("{signature};"));
        self.world
            .closure_bodies
            .borrow_mut()
            .push((signature, body));
        Ok(format!("((OstrinClosure){{ (void*){fn_name}, NULL }})"))
    }

    fn closure_call(
        &mut self,
        e: &HirExpr,
        callee: &HirExpr,
        args: &[crate::hir::HirArg],
    ) -> Bail<String> {
        let Ty::Fn(params, ret) = &callee.ty else {
            return Err(());
        };
        if args.len() != params.len() || args.iter().any(|arg| arg.name.is_some()) {
            return Err(());
        }
        if e.ty != **ret {
            return Err(());
        }
        let callee_code = self.expr(callee)?;
        let mut arg_codes = Vec::with_capacity(args.len());
        for (arg, param) in args.iter().zip(params) {
            if !c_compatible(&self.c_type(&arg.value.ty)?, &self.c_type(param)?) {
                return Err(());
            }
            // Nothing here would release a new value after the call: the next emitter does.
            if self.managed(param) && !Self::borrowed_expr(&arg.value) {
                return Err(());
            }
            arg_codes.push(self.expr(&arg.value)?);
        }
        self.closure_call_raw(&callee_code, params, ret, &arg_codes)
    }

    fn closure_call_raw(
        &mut self,
        callee_code: &str,
        params: &[Ty],
        ret: &Ty,
        arg_codes: &[String],
    ) -> Bail<String> {
        let fn_type = self.closure_fn_type(params, ret)?;
        if arg_codes.len() != params.len() {
            return Err(());
        }
        let temp = self.next_temp();
        let rest = if arg_codes.is_empty() {
            String::new()
        } else {
            format!(", {}", arg_codes.join(", "))
        };
        Ok(format!(
            "({{ OstrinClosure {temp} = {callee_code}; (({fn_type}){temp}.fn)({temp}.env{rest}); }})"
        ))
    }

    fn closure_fn_type(&self, params: &[Ty], ret: &Ty) -> Bail<String> {
        let params = params
            .iter()
            .map(|ty| self.c_type(ty))
            .collect::<Bail<Vec<_>>>()?;
        Ok(format!(
            "{} (*)(void*{})",
            self.c_type(ret)?,
            params
                .iter()
                .map(|ty| format!(", {ty}"))
                .collect::<String>()
        ))
    }

    fn list_literal(&mut self, e: &HirExpr, values: &[HirExpr]) -> Bail<String> {
        let Ty::List(elem) = &e.ty else {
            return Err(());
        };
        let elem_c = self.c_type(elem)?;
        let name = self.mangle_type(&e.ty)?;
        if values.is_empty() {
            return Ok(format!("{name}_new_from_array(NULL, 0)"));
        }
        let temp = self.next_temp();
        let mut body = format!("{name}* {temp} = {name}_new_from_array(NULL, 0); ");
        for value in values {
            let value_c = self.c_type(&value.ty)?;
            let code = if c_compatible(&value_c, &elem_c) {
                self.expr(value)?
            } else {
                // A heterogeneous literal such as
                // `[Circle { .. }, Square { .. }]` is typed as
                // `List<dyn Shape>` by the checker. Preserve the fat value
                // and let the list's typed hooks retain its payload.
                let concrete = self.expr(value)?;
                self.coerce_dyn(concrete, &value.ty, elem)?
            };
            if self.managed(elem) && !Self::borrowed_expr(value) {
                let item = self.next_temp();
                let release = self.release_managed_value(&item, elem).ok_or(())?;
                body.push_str(&format!(
                    "{elem_c} {item} = {code}; {name}_push({temp}, {item}); {release}; "
                ));
            } else {
                body.push_str(&format!("{name}_push({temp}, {code}); "));
            }
        }
        Ok(format!("({{ {body} {temp}; }})"))
    }

    fn set_literal(&mut self, e: &HirExpr, values: &[HirExpr]) -> Bail<String> {
        let Ty::Set(elem) = &e.ty else { return Err(()) };
        let elem_c = self.c_type(elem)?;
        let name = self.mangle_type(&e.ty)?;
        let temp = self.next_temp();
        let mut body = format!("{name}* {temp} = {name}_new(); ");
        for value in values {
            if !c_compatible(&self.c_type(&value.ty)?, &elem_c) {
                return Err(());
            }
            let code = self.expr(value)?;
            body.push_str(&format!("{name}_add({temp}, {code}); "));
        }
        Ok(format!("({{ {body} {temp}; }})"))
    }

    fn map_literal(&mut self, e: &HirExpr, values: &[(HirExpr, HirExpr)]) -> Bail<String> {
        let Ty::Map(key, value) = &e.ty else {
            return Err(());
        };
        let key_c = self.c_type(key)?;
        let value_c = self.c_type(value)?;
        let name = self.mangle_type(&e.ty)?;
        let temp = self.next_temp();
        let mut body = format!("{name}* {temp} = {name}_new(); ");
        for (key_expr, value_expr) in values {
            if !c_compatible(&self.c_type(&key_expr.ty)?, &key_c)
                || !c_compatible(&self.c_type(&value_expr.ty)?, &value_c)
            {
                return Err(());
            }
            let key_code = self.expr(key_expr)?;
            let value_code = self.expr(value_expr)?;
            if self.managed(value) && !Self::borrowed_expr(value_expr) {
                let item = self.next_temp();
                let release = self.release_managed_value(&item, value).ok_or(())?;
                body.push_str(&format!(
                    "{value_c} {item} = {value_code}; {name}_set({temp}, {key_code}, {item}); {release}; "
                ));
                continue;
            }
            body.push_str(&format!("{name}_set({temp}, {key_code}, {value_code}); "));
        }
        Ok(format!("({{ {body} {temp}; }})"))
    }

    fn empty_collection(&mut self, e: &HirExpr) -> Bail<String> {
        if !matches!(e.ty, Ty::Map(..) | Ty::Set(_) | Ty::List(_)) {
            return Err(());
        }
        let maker = match e.ty {
            Ty::List(_) => "new_from_array(NULL, 0)",
            _ => "new()",
        };
        Ok(format!("{}_{maker}", self.mangle_type(&e.ty)?))
    }

    /// A method of a List, Map or Set. A receiver made just for this call is released afterwards when the answer is a
    /// number, a boolean or nothing, or holds a reference of its own, because such an answer outlives the receiver.
    fn collection_method(
        &mut self,
        e: &HirExpr,
        recv: &HirExpr,
        method: &str,
        args: &[crate::hir::HirArg],
    ) -> Bail<String> {
        let temporary = match &recv.kind {
            HirKind::Call { .. } | HirKind::List(_) | HirKind::Set(_) | HirKind::Map(_) => true,
            HirKind::MethodCall { method, .. } => {
                matches!(
                    method.as_str(),
                    "map" | "filter" | "keys" | "values" | "to_list"
                )
            }
            _ => false,
        };
        // A Map's `get` and `remove` hand out a reference of their own, so their answer survives the Map as well.
        let detached = matches!(e.ty, Ty::Int | Ty::Float | Ty::Bool | Ty::Void)
            || (is_map(&recv.ty) && matches!(method, "get" | "remove"));
        let mut setup = None;
        let mut target = recv.clone();
        if temporary && detached {
            let code = self.expr(recv)?;
            let name = self.next_temp();
            let cty = self.c_type(&recv.ty)?;
            setup = Some((format!("{cty} {name} = {code}; "), name.clone()));
            target.kind = HirKind::Local(name);
        }
        let call = if is_list(&recv.ty) {
            self.list_method(e, &target, method, args)?
        } else if is_map(&recv.ty) {
            self.map_method(e, &target, method, args)?
        } else {
            self.set_method(e, &target, method, args)?
        };
        let Some((setup, name)) = setup else {
            return Ok(call);
        };
        let release = self.release_managed_value(&name, &recv.ty).ok_or(())?;
        if e.ty == Ty::Void {
            return Ok(format!("({{ {setup}{call}; {release}; (void)0; }})"));
        }
        let result = self.next_temp();
        let result_ty = self.c_type(&e.ty)?;
        Ok(format!(
            "({{ {setup}{result_ty} {result} = {call}; {release}; {result}; }})"
        ))
    }

    fn list_method(
        &mut self,
        e: &HirExpr,
        recv: &HirExpr,
        method: &str,
        args: &[crate::hir::HirArg],
    ) -> Bail<String> {
        let Ty::List(elem) = &recv.ty else {
            return Err(());
        };
        if args.iter().any(|arg| arg.name.is_some()) {
            return Err(());
        }
        let elem_c = self.c_type(elem)?;
        let name = self.mangle_type(&recv.ty)?;
        if matches!(method, "map" | "filter" | "fold" | "any" | "all" | "find") {
            return self.list_combinator(e, recv, method, args);
        }
        let recv_code = self.expr(recv)?;
        match method {
            "length" | "count" if args.is_empty() && e.ty == Ty::Int => {
                Ok(format!("{name}_length({recv_code})"))
            }
            "push" if args.len() == 1 && e.ty == Ty::Void => {
                if !c_compatible(&self.c_type(&args[0].value.ty)?, &elem_c) {
                    return Err(());
                }
                let value = self.expr(&args[0].value)?;
                if self.managed(elem) && !Self::borrowed_expr(&args[0].value) {
                    let temp = self.next_temp();
                    let release = self.release_managed_value(&temp, elem).ok_or(())?;
                    Ok(format!(
                        "({{ {elem_c} {temp} = {value}; {name}_push({recv_code}, {temp}); {release}; }})"
                    ))
                } else {
                    Ok(format!("{name}_push({recv_code}, {value})"))
                }
            }
            "set" if args.len() == 2 && e.ty == Ty::Void => {
                if args[0].value.ty != Ty::Int
                    || !c_compatible(&self.c_type(&args[1].value.ty)?, &elem_c)
                {
                    return Err(());
                }
                let index = self.expr(&args[0].value)?;
                let value = self.expr(&args[1].value)?;
                if self.managed(elem) && !Self::borrowed_expr(&args[1].value) {
                    let temp = self.next_temp();
                    let release = self.release_managed_value(&temp, elem).ok_or(())?;
                    Ok(format!(
                        "({{ {elem_c} {temp} = {value}; {name}_set({recv_code}, {index}, {temp}); {release}; }})"
                    ))
                } else {
                    Ok(format!("{name}_set({recv_code}, {index}, {value})"))
                }
            }
            "remove_at" if args.len() == 1 && e.ty == **elem => {
                if args[0].value.ty != Ty::Int {
                    return Err(());
                }
                let index = self.expr(&args[0].value)?;
                Ok(format!("{name}_remove_at({recv_code}, {index})"))
            }
            "join"
                if matches!(**elem, Ty::String | Ty::Sized(IntKind::Char))
                    && args.len() == 1
                    && e.ty == Ty::String =>
            {
                if args[0].value.ty != Ty::String {
                    return Err(());
                }
                // The separator, and a list made for this call, are released after it.
                let separator = self.expr(&args[0].value)?;
                let join = if **elem == Ty::String {
                    "ostrin_s_join"
                } else {
                    "ostrin_s_join_chars"
                };
                self.with_operands(
                    (recv, recv_code),
                    (&args[0].value, separator),
                    &Ty::String,
                    |list, separator| {
                        format!("{join}(({list})->items, ({list})->length, {separator})")
                    },
                )
            }
            _ => Err(()),
        }
    }

    fn list_combinator(
        &mut self,
        e: &HirExpr,
        recv: &HirExpr,
        method: &str,
        args: &[crate::hir::HirArg],
    ) -> Bail<String> {
        let Ty::List(elem) = &recv.ty else {
            return Err(());
        };
        if args.iter().any(|arg| arg.name.is_some()) {
            return Err(());
        }
        let recv_c = self.c_type(&recv.ty)?;
        let recv_code = self.expr(recv)?;
        let list_name = self.mangle_type(&recv.ty)?;
        let list_temp = self.next_temp();
        let closure_temp = self.next_temp();
        let index_temp = self.next_temp();
        let mut head =
            format!("({{ {recv_c} {list_temp} = {recv_code}; OstrinClosure {closure_temp} = ");
        // A function that is made for this call is released after it, with the variables that it keeps.
        let done = match args.last() {
            Some(closure) if !Self::borrowed_expr(&closure.value) => {
                format!("ostrin_release((void*)({closure_temp}).env); ")
            }
            _ => String::new(),
        };

        match method {
            "map" => {
                let [closure] = args else { return Err(()) };
                let Ty::Fn(params, ret) = &closure.value.ty else {
                    return Err(());
                };
                if params.as_slice() != [(*elem.clone())] {
                    return Err(());
                }
                let Ty::List(out_elem) = &e.ty else {
                    return Err(());
                };
                if **ret != **out_elem {
                    return Err(());
                }
                let closure_code = self.expr(&closure.value)?;
                let out_c = self.c_type(out_elem)?;
                let out_ty = Ty::List(out_elem.clone());
                let out_name = self.mangle_type(&out_ty)?;
                let out_temp = self.next_temp();
                let fn_type = self.closure_fn_type(params, ret)?;
                let release_item = self
                    .release_managed_value("__hir_item", ret)
                    .map(|code| format!(" {code};"))
                    .unwrap_or_default();
                head.push_str(&format!(
                    "{closure_code}; {out_name}* {out_temp} = {out_name}_new_from_array(NULL, 0); for (int64_t {index_temp} = 0; {index_temp} < {list_temp}->length; {index_temp}++) {{ {out_c} __hir_item = (({fn_type}){closure_temp}.fn)({closure_temp}.env, {list_temp}->items[{index_temp}]); "
                ));
                head.push_str(&format!(
                    "{out_name}_push({out_temp}, __hir_item);{release_item} }} {done}{out_temp}; }})"
                ));
                return Ok(head);
            }
            "filter" => {
                let [closure] = args else { return Err(()) };
                let Ty::Fn(params, ret) = &closure.value.ty else {
                    return Err(());
                };
                if params.as_slice() != [(*elem.clone())] || **ret != Ty::Bool || e.ty != recv.ty {
                    return Err(());
                }
                let closure_code = self.expr(&closure.value)?;
                let out_temp = self.next_temp();
                let fn_type = self.closure_fn_type(params, ret)?;
                head.push_str(&format!(
                    "{closure_code}; {list_name}* {out_temp} = {list_name}_new_from_array(NULL, 0); for (int64_t {index_temp} = 0; {index_temp} < {list_temp}->length; {index_temp}++) {{ if ((({fn_type}){closure_temp}.fn)({closure_temp}.env, {list_temp}->items[{index_temp}])) {list_name}_push({out_temp}, {list_temp}->items[{index_temp}]); }} {done}{out_temp}; }})"
                ));
                Ok(head)
            }
            "fold" => {
                let [initial, closure] = args else {
                    return Err(());
                };
                let Ty::Fn(params, ret) = &closure.value.ty else {
                    return Err(());
                };
                // The other emitter releases the accumulator that each step replaces.
                if params.len() != 2 || params[1] != **elem || **ret != e.ty || self.managed(&e.ty)
                {
                    return Err(());
                }
                if !c_compatible(&self.c_type(&initial.value.ty)?, &self.c_type(&e.ty)?) {
                    return Err(());
                }
                let closure_code = self.expr(&closure.value)?;
                let accumulator = self.expr(&initial.value)?;
                let acc_c = self.c_type(&e.ty)?;
                let fn_type = self.closure_fn_type(params, ret)?;
                head.push_str(&format!(
                    "{closure_code}; {acc_c} __hir_acc = {accumulator}; for (int64_t {index_temp} = 0; {index_temp} < {list_temp}->length; {index_temp}++) {{ __hir_acc = (({fn_type}){closure_temp}.fn)({closure_temp}.env, __hir_acc, {list_temp}->items[{index_temp}]); }} {done}__hir_acc; }})"
                ));
                Ok(head)
            }
            "any" | "all" => {
                let [closure] = args else { return Err(()) };
                let Ty::Fn(params, ret) = &closure.value.ty else {
                    return Err(());
                };
                if params.as_slice() != [(*elem.clone())] || **ret != Ty::Bool || e.ty != Ty::Bool {
                    return Err(());
                }
                let closure_code = self.expr(&closure.value)?;
                let initial = if method == "all" { "true" } else { "false" };
                let wanted = if method == "all" {
                    "!__hir_pred"
                } else {
                    "__hir_pred"
                };
                let fn_type = self.closure_fn_type(params, ret)?;
                head.push_str(&format!(
                    "{closure_code}; bool __hir_result = {initial}; for (int64_t {index_temp} = 0; {index_temp} < {list_temp}->length; {index_temp}++) {{ bool __hir_pred = (({fn_type}){closure_temp}.fn)({closure_temp}.env, {list_temp}->items[{index_temp}]); if ({wanted}) {{ __hir_result = __hir_pred; break; }} }} {done}__hir_result; }})"
                ));
                Ok(head)
            }
            "find" => {
                let [closure] = args else { return Err(()) };
                let Ty::Fn(params, ret) = &closure.value.ty else {
                    return Err(());
                };
                if params.as_slice() != [(*elem.clone())] || **ret != Ty::Bool {
                    return Err(());
                }
                let expected = Ty::Applied("Option".to_string(), vec![(*elem.clone())]);
                if e.ty != expected {
                    return Err(());
                }
                let option_c = self.c_type(&e.ty)?;
                let closure_code = self.expr(&closure.value)?;
                let fn_type = self.closure_fn_type(params, ret)?;
                // The result keeps the element, also when the list is gone.
                let retain = self
                    .retain_managed_value("__hir_found.value", elem)
                    .map(|code| format!(" {code};"))
                    .unwrap_or_default();
                head.push_str(&format!(
                    "{closure_code}; {option_c} __hir_found; memset(&__hir_found, 0, sizeof __hir_found); for (int64_t {index_temp} = 0; {index_temp} < {list_temp}->length; {index_temp}++) {{ if ((({fn_type}){closure_temp}.fn)({closure_temp}.env, {list_temp}->items[{index_temp}])) {{ __hir_found.has = true; __hir_found.value = {list_temp}->items[{index_temp}];{retain} break; }} }} {done}__hir_found; }})"
                ));
                Ok(head)
            }
            _ => Err(()),
        }
    }

    /// A call whose arguments are only lent: the collection keeps references of its own, so a value made for this call
    /// is bound to a temporary and released once the call has run. `head` is the callee and receiver; `args` pairs each
    /// emitted argument with its expression.
    fn lending_call(
        &mut self,
        function: &str,
        recv_code: &str,
        args: &[(String, &HirExpr)],
        ty: &Ty,
    ) -> Bail<String> {
        let mut setup = String::new();
        let mut cleanup = String::new();
        let mut codes = vec![recv_code.to_string()];
        for (code, expr) in args {
            if !self.managed(&expr.ty) || Self::borrowed_expr(expr) {
                codes.push(code.clone());
                continue;
            }
            let temp = self.next_temp();
            let cty = self.c_type(&expr.ty)?;
            let release = self.release_managed_value(&temp, &expr.ty).ok_or(())?;
            setup.push_str(&format!("{cty} {temp} = {code}; "));
            cleanup.push_str(&format!("{release}; "));
            codes.push(temp);
        }
        let call = format!("{function}({})", codes.join(", "));
        if setup.is_empty() {
            Ok(call)
        } else if *ty == Ty::Void {
            Ok(format!("({{ {setup}{call}; {cleanup}(void)0; }})"))
        } else {
            let result = self.next_temp();
            let result_ty = self.c_type(ty)?;
            Ok(format!(
                "({{ {setup}{result_ty} {result} = {call}; {cleanup}{result}; }})"
            ))
        }
    }

    fn map_method(
        &mut self,
        e: &HirExpr,
        recv: &HirExpr,
        method: &str,
        args: &[crate::hir::HirArg],
    ) -> Bail<String> {
        let Ty::Map(key, value) = &recv.ty else {
            return Err(());
        };
        if args.iter().any(|arg| arg.name.is_some()) {
            return Err(());
        }
        let key_c = self.c_type(key)?;
        let value_c = self.c_type(value)?;
        let recv_code = self.expr(recv)?;
        let name = self.mangle_type(&recv.ty)?;
        match method {
            "get" | "remove"
                if args.len() == 1 && c_compatible(&self.c_type(&args[0].value.ty)?, &key_c) =>
            {
                let expected = Ty::Applied("Option".to_string(), vec![(*value.clone())]);
                if e.ty != expected {
                    return Err(());
                }
                let key_code = self.expr(&args[0].value)?;
                self.lending_call(
                    &format!("{name}_{method}"),
                    &recv_code,
                    &[(key_code, &args[0].value)],
                    &e.ty,
                )
            }
            "contains_key"
                if args.len() == 1
                    && e.ty == Ty::Bool
                    && c_compatible(&self.c_type(&args[0].value.ty)?, &key_c) =>
            {
                let key_code = self.expr(&args[0].value)?;
                self.lending_call(
                    &format!("{name}_contains_key"),
                    &recv_code,
                    &[(key_code, &args[0].value)],
                    &e.ty,
                )
            }
            "count" if args.is_empty() && e.ty == Ty::Int => {
                Ok(format!("{name}_count({recv_code})"))
            }
            "set" if args.len() == 2 && e.ty == Ty::Void => {
                if !c_compatible(&self.c_type(&args[0].value.ty)?, &key_c)
                    || !c_compatible(&self.c_type(&args[1].value.ty)?, &value_c)
                {
                    return Err(());
                }
                let key_code = self.expr(&args[0].value)?;
                let value_code = self.expr(&args[1].value)?;
                self.lending_call(
                    &format!("{name}_set"),
                    &recv_code,
                    &[(key_code, &args[0].value), (value_code, &args[1].value)],
                    &e.ty,
                )
            }
            "keys" if args.is_empty() && e.ty == Ty::List(Box::new((**key).clone())) => {
                Ok(format!("{name}_keys({recv_code})"))
            }
            "values" if args.is_empty() && e.ty == Ty::List(Box::new((**value).clone())) => {
                Ok(format!("{name}_values({recv_code})"))
            }
            _ => Err(()),
        }
    }

    fn set_method(
        &mut self,
        e: &HirExpr,
        recv: &HirExpr,
        method: &str,
        args: &[crate::hir::HirArg],
    ) -> Bail<String> {
        let Ty::Set(elem) = &recv.ty else {
            return Err(());
        };
        if args.iter().any(|arg| arg.name.is_some()) {
            return Err(());
        }
        let elem_c = self.c_type(elem)?;
        let recv_code = self.expr(recv)?;
        let name = self.mangle_type(&recv.ty)?;
        match method {
            "contains" if args.len() == 1 && e.ty == Ty::Bool => {
                if !c_compatible(&self.c_type(&args[0].value.ty)?, &elem_c) {
                    return Err(());
                }
                let item = self.expr(&args[0].value)?;
                Ok(self.lending_call(
                    &format!("{name}_contains"),
                    &recv_code,
                    &[(item, &args[0].value)],
                    &e.ty,
                )?)
            }
            "add" | "remove" if args.len() == 1 && e.ty == Ty::Void => {
                if !c_compatible(&self.c_type(&args[0].value.ty)?, &elem_c) {
                    return Err(());
                }
                let item = self.expr(&args[0].value)?;
                Ok(self.lending_call(
                    &format!("{name}_{method}"),
                    &recv_code,
                    &[(item, &args[0].value)],
                    &e.ty,
                )?)
            }
            "count" if args.is_empty() && e.ty == Ty::Int => {
                Ok(format!("{name}_count({recv_code})"))
            }
            "to_list" if args.is_empty() && e.ty == Ty::List(elem.clone()) => {
                Ok(format!("{name}_to_list({recv_code})"))
            }
            _ => Err(()),
        }
    }

    fn try_expr(&mut self, inner: &HirExpr, handler: Option<&HirExpr>) -> Bail<String> {
        if handler.is_some() {
            return Err(());
        }
        let container = self.c_type(&inner.ty)?;
        let value = self.expr(inner)?;
        let temp = self.next_temp();
        // Leaving early releases the function's managed locals, as `return` does.
        let mut cleanup = String::new();
        self.cleanup(&mut cleanup, None);
        match (&inner.ty, &self.ret) {
            (Ty::Applied(n, args), Ty::Applied(ret_n, ret_args))
                if n == "Option" && ret_n == "Option" && args.len() == 1 && ret_args.len() == 1 =>
            {
                if args[0] != ret_args[0] {
                    return Err(());
                }
                let ret_c = self.c_type(&self.ret)?;
                Ok(format!("({{ {container} {temp} = {value}; if (!{temp}.has) {{ {cleanup} return (({ret_c}){{ .has = false }}); }} {temp}.value; }})"))
            }
            (Ty::Applied(n, args), Ty::Applied(ret_n, ret_args))
                if n == "Result" && ret_n == "Result" && args.len() == 2 && ret_args.len() == 2 =>
            {
                if args[1] != ret_args[1] {
                    return Err(());
                }
                let ret_c = self.c_type(&self.ret)?;
                // An error borrowed from a local needs its own reference before that local is released.
                let access = format!("{temp}.error");
                let retain = self
                    .retain_managed_value(&access, &args[1])
                    .filter(|_| Self::borrowed_expr(inner) && !cleanup.is_empty());
                if let Some(retain) = retain {
                    cleanup = format!("{retain}; {cleanup}");
                }
                Ok(format!("({{ {container} {temp} = {value}; if (!{temp}.ok) {{ {cleanup} return (({ret_c}){{ .ok = false, .error = {temp}.error }}); }} {temp}.value; }})"))
            }
            _ => Err(()),
        }
    }
}

fn hir_contains_lambda(block: &HirBlock) -> bool {
    hir_block_any(block, &|e| matches!(e.kind, HirKind::Lambda(..)))
}

/// True when `pred` holds for any expression inside `block`.
pub fn hir_block_any(block: &HirBlock, pred: &dyn Fn(&HirExpr) -> bool) -> bool {
    block.stmts.iter().any(|stmt| hir_stmt_any(stmt, pred))
        || block.tail.as_deref().is_some_and(|e| hir_expr_any(e, pred))
}

fn hir_stmt_any(stmt: &HirStmt, pred: &dyn Fn(&HirExpr) -> bool) -> bool {
    match stmt {
        HirStmt::Let { value, .. } | HirStmt::Assign { value, .. } => hir_expr_any(value, pred),
        HirStmt::FieldAssign { target, value } => {
            hir_expr_any(target, pred) || hir_expr_any(value, pred)
        }
        HirStmt::Return(value) | HirStmt::Break(value) => {
            value.as_ref().is_some_and(|e| hir_expr_any(e, pred))
        }
        HirStmt::Continue => false,
        HirStmt::While { cond, body }
        | HirStmt::For {
            iter: cond, body, ..
        } => hir_expr_any(cond, pred) || hir_block_any(body, pred),
        HirStmt::Expr(value) => hir_expr_any(value, pred),
    }
}

/// True when `pred` holds for `expr` or for any expression nested inside it.
pub fn hir_expr_any(expr: &HirExpr, pred: &dyn Fn(&HirExpr) -> bool) -> bool {
    if pred(expr) {
        return true;
    }
    match &expr.kind {
        HirKind::Lambda(lambda) => hir_block_any(&lambda.body, pred),
        HirKind::Unit(value, _)
        | HirKind::Unary(_, value)
        | HirKind::Field(value, _)
        | HirKind::As(value, _)
        | HirKind::DynCoerce(value)
        | HirKind::Try(value, None) => hir_expr_any(value, pred),
        HirKind::Try(value, Some(handler)) => {
            hir_expr_any(value, pred) || hir_expr_any(handler, pred)
        }
        HirKind::Binary(_, left, right)
        | HirKind::Index(left, right)
        | HirKind::Within(left, right) => hir_expr_any(left, pred) || hir_expr_any(right, pred),
        HirKind::Approximately(a, b, tolerance) => {
            hir_expr_any(a, pred) || hir_expr_any(b, pred) || hir_expr_any(tolerance, pred)
        }
        HirKind::Range(start, _, end, step) => {
            hir_expr_any(start, pred)
                || hir_expr_any(end, pred)
                || step.as_deref().is_some_and(|e| hir_expr_any(e, pred))
        }
        HirKind::Call { callee, args, .. } => {
            hir_expr_any(callee, pred) || args.iter().any(|arg| hir_expr_any(&arg.value, pred))
        }
        HirKind::MethodCall { recv, args, .. } => {
            hir_expr_any(recv, pred) || args.iter().any(|arg| hir_expr_any(&arg.value, pred))
        }
        HirKind::If(cond, then_block, else_block) => {
            hir_expr_any(cond, pred)
                || hir_block_any(then_block, pred)
                || else_block.as_ref().is_some_and(|b| hir_block_any(b, pred))
        }
        HirKind::Block(block)
        | HirKind::Loop(block)
        | HirKind::Spawn(block)
        | HirKind::SpawnScope(block) => hir_block_any(block, pred),
        HirKind::List(values) | HirKind::Set(values) => {
            values.iter().any(|e| hir_expr_any(e, pred))
        }
        HirKind::Map(values) => values
            .iter()
            .any(|(key, value)| hir_expr_any(key, pred) || hir_expr_any(value, pred)),
        HirKind::Record { fields, .. } => fields.iter().any(|(_, value)| hir_expr_any(value, pred)),
        HirKind::Match(scrutinee, arms) => {
            hir_expr_any(scrutinee, pred)
                || arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(|e| hir_expr_any(e, pred))
                        || hir_block_any(&arm.body, pred)
                })
        }
        HirKind::Channel(_, capacity) => capacity.as_deref().is_some_and(|e| hir_expr_any(e, pred)),
        HirKind::Int(_)
        | HirKind::Sized(..)
        | HirKind::Float(_)
        | HirKind::Float32(_)
        | HirKind::Str(_)
        | HirKind::Char(_)
        | HirKind::Bool(_)
        | HirKind::Local(_)
        | HirKind::Global(_)
        | HirKind::EmptyCollection(..) => false,
    }
}

fn collect_hir_locals_block(
    block: &HirBlock,
    used: &mut HashMap<String, Ty>,
    bound: &mut HashSet<String>,
) {
    for stmt in &block.stmts {
        match stmt {
            HirStmt::Let { name, value, .. } => {
                collect_hir_locals_expr(value, used, bound);
                bound.insert(name.clone());
            }
            HirStmt::Assign { value, .. } => collect_hir_locals_expr(value, used, bound),
            HirStmt::FieldAssign { target, value } => {
                collect_hir_locals_expr(target, used, bound);
                collect_hir_locals_expr(value, used, bound);
            }
            HirStmt::Return(value) | HirStmt::Break(value) => {
                if let Some(value) = value {
                    collect_hir_locals_expr(value, used, bound);
                }
            }
            HirStmt::Continue => {}
            HirStmt::While { cond, body } => {
                collect_hir_locals_expr(cond, used, bound);
                collect_hir_locals_block(body, used, bound);
            }
            HirStmt::For { var, iter, body } => {
                collect_hir_locals_expr(iter, used, bound);
                bound.insert(var.clone());
                collect_hir_locals_block(body, used, bound);
            }
            HirStmt::Expr(value) => collect_hir_locals_expr(value, used, bound),
        }
    }
    if let Some(tail) = &block.tail {
        collect_hir_locals_expr(tail, used, bound);
    }
}

fn collect_hir_locals_expr(
    expr: &HirExpr,
    used: &mut HashMap<String, Ty>,
    bound: &mut HashSet<String>,
) {
    match &expr.kind {
        HirKind::Local(name) => {
            used.entry(name.clone()).or_insert_with(|| expr.ty.clone());
        }
        HirKind::Unit(value, _)
        | HirKind::Unary(_, value)
        | HirKind::Field(value, _)
        | HirKind::As(value, _)
        | HirKind::DynCoerce(value)
        | HirKind::Try(value, None) => collect_hir_locals_expr(value, used, bound),
        HirKind::Try(value, Some(handler)) => {
            collect_hir_locals_expr(value, used, bound);
            collect_hir_locals_expr(handler, used, bound);
        }
        HirKind::Binary(_, left, right)
        | HirKind::Index(left, right)
        | HirKind::Within(left, right) => {
            collect_hir_locals_expr(left, used, bound);
            collect_hir_locals_expr(right, used, bound);
        }
        HirKind::Approximately(a, b, tolerance) => {
            collect_hir_locals_expr(a, used, bound);
            collect_hir_locals_expr(b, used, bound);
            collect_hir_locals_expr(tolerance, used, bound);
        }
        HirKind::Range(start, _, end, step) => {
            collect_hir_locals_expr(start, used, bound);
            collect_hir_locals_expr(end, used, bound);
            if let Some(step) = step {
                collect_hir_locals_expr(step, used, bound);
            }
        }
        HirKind::Call { callee, args, .. } => {
            collect_hir_locals_expr(callee, used, bound);
            for arg in args {
                collect_hir_locals_expr(&arg.value, used, bound);
            }
        }
        HirKind::MethodCall { recv, args, .. } => {
            collect_hir_locals_expr(recv, used, bound);
            for arg in args {
                collect_hir_locals_expr(&arg.value, used, bound);
            }
        }
        HirKind::If(cond, then_block, else_block) => {
            collect_hir_locals_expr(cond, used, bound);
            collect_hir_locals_block(then_block, used, bound);
            if let Some(else_block) = else_block {
                collect_hir_locals_block(else_block, used, bound);
            }
        }
        HirKind::Block(block)
        | HirKind::Loop(block)
        | HirKind::Spawn(block)
        | HirKind::SpawnScope(block) => collect_hir_locals_block(block, used, bound),
        HirKind::Lambda(lambda) => collect_hir_locals_block(&lambda.body, used, bound),
        HirKind::List(values) | HirKind::Set(values) => {
            for value in values {
                collect_hir_locals_expr(value, used, bound);
            }
        }
        HirKind::Map(values) => {
            for (key, value) in values {
                collect_hir_locals_expr(key, used, bound);
                collect_hir_locals_expr(value, used, bound);
            }
        }
        HirKind::Record { fields, .. } => {
            for (_, value) in fields {
                collect_hir_locals_expr(value, used, bound);
            }
        }
        HirKind::Match(scrutinee, arms) => {
            collect_hir_locals_expr(scrutinee, used, bound);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    collect_hir_locals_expr(guard, used, bound);
                }
                collect_hir_locals_block(&arm.body, used, bound);
            }
        }
        HirKind::Channel(_, capacity) => {
            if let Some(capacity) = capacity {
                collect_hir_locals_expr(capacity, used, bound);
            }
        }
        HirKind::Int(_)
        | HirKind::Sized(..)
        | HirKind::Float(_)
        | HirKind::Float32(_)
        | HirKind::Str(_)
        | HirKind::Char(_)
        | HirKind::Bool(_)
        | HirKind::Global(_)
        | HirKind::EmptyCollection(..) => {}
    }
}

fn is_option(ty: &Ty) -> bool {
    matches!(ty, Ty::Applied(name, args) if name == "Option" && args.len() == 1)
}

fn is_result(ty: &Ty) -> bool {
    matches!(ty, Ty::Applied(name, args) if name == "Result" && args.len() == 2)
}

fn is_list(ty: &Ty) -> bool {
    matches!(ty, Ty::List(_))
}

fn is_array(ty: &Ty) -> bool {
    matches!(ty, Ty::Applied(name, _) if name == "Array")
}

fn is_map(ty: &Ty) -> bool {
    matches!(ty, Ty::Map(_, _))
}

fn is_set(ty: &Ty) -> bool {
    matches!(ty, Ty::Set(_))
}

fn is_fn(ty: &Ty) -> bool {
    matches!(ty, Ty::Fn(_, _))
}

fn option_inner(ty: &Ty) -> Bail<Ty> {
    let Ty::Applied(name, args) = ty else {
        return Err(());
    };
    (name == "Option" && args.len() == 1)
        .then(|| args[0].clone())
        .ok_or(())
}

fn result_types(ty: &Ty) -> Bail<(Ty, Ty)> {
    let Ty::Applied(name, args) = ty else {
        return Err(());
    };
    (name == "Result" && args.len() == 2)
        .then(|| (args[0].clone(), args[1].clone()))
        .ok_or(())
}

/// The key of a built-in type in the tables of methods of the program, from its type in C. `None` for other types.
pub fn own_type_key(ty: &Ty, c_type: impl FnOnce() -> Result<String, ()>) -> Option<String> {
    Some(match ty {
        Ty::Int | Ty::Float | Ty::Float32 | Ty::Bool | Ty::Sized(_) => ty.describe(),
        Ty::String => "String".to_string(),
        Ty::List(_) | Ty::Map(..) | Ty::Set(_) => c_type().ok()?.trim_end_matches('*').to_string(),
        Ty::Applied(name, _) if name == "Option" || name == "Result" => c_type().ok()?,
        _ => return None,
    })
}

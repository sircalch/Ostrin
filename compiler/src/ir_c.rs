//! Conservative C emission for the first IR-backed native functions.
//!
//! The emitter consumes the explicit CFG rather than walking HIR a second time.
//! SSA values become named C temporaries, branches become labels/gotos, and
//! phi nodes select the incoming value using the predecessor edge. The first
//! managed families supported here are `String`, scalar `Quantity`, scalar-element `List<T>`
//! (including the `List<String>` values produced by `String.split()`/`lines()`),
//! and the scalar-key/value core of `Map<K,V>`/`Set<T>`, plus scalar-payload
//! `Result<T,E>` values such as `String.to_int()`/`to_float()`; wrappers can
//! now compose over scalar collections and over other `Option`/`Result` values
//! with recursive ownership markers. Scalar numeric `Array<T>` 1D constructors,
//! parameters, indexing, element-wise arithmetic/comparisons and array methods use the same generated C array runtime. Quantity arrays share that storage with a unit tag for typed parameters, indexing, list conversion, slices, reductions and unit-aware element-wise arithmetic. Straight-line tasks additionally use a
//! generated C environment for immutable captures while larger aggregates,
//! branching task bodies and scopes retain the verified HIR/AST fallback.
//! The same boundary now also handles scalar casts, deterministic scalar/array
//! math builtins and array mapping helpers for numeric `abs`.

use std::collections::{HashMap, HashSet};

use crate::ast::{BinOp, IntKind, RangeKind, UnaryOp};
use crate::ir::{
    BlockId, IrFunction, IrInstr, IrScalarPattern, IrScalarValue, IrTerminator, ValueId,
};
use crate::types::{dim_div, dim_is_dimensionless, dim_mul, dim_pow, dim_to_string, Ty};

type Bail<T> = Result<T, ()>;
type Values = HashMap<ValueId, (String, Ty)>;
pub type RecordFields = HashMap<String, Vec<String>>;
pub type MethodNames = HashMap<(String, String), String>;
pub type FunctionNames = HashMap<String, String>;
/// C ABI signatures for object-safe methods and the concrete record/vtable
/// pairs already registered by the native backend.
pub type DynTraitMethods = HashMap<(String, String), (Vec<String>, String)>;
pub type DynImplementations = HashSet<(String, String)>;

/// Metadata for the plain, non-generic enum ABI emitted by `codegen.rs`.
/// Field types are already validated by the checker and the IR builder; the
/// C emitter only needs the generated union member names to construct and
/// project scalar payloads safely.
#[derive(Debug, Clone)]
pub struct VariantInfo {
    pub name: String,
    pub tag: usize,
    pub fields: Vec<(String, String)>,
}

pub type VariantFields = HashMap<(String, String), VariantInfo>;

const ENUM_MARKER: &str = "__ostrin_enum__";
pub const SCALAR_ENUM_MARKER: &str = "__ostrin_scalar_enum__";
const MANAGED_ENUM_MARKER: &str = "__ostrin_managed_enum__";

/// `RecordFields` is shared by the existing recursive ownership helpers.  A
/// private marker entry lets those helpers recognize a by-value enum without
/// widening every recursive helper signature with a second type table.
pub fn enum_marker(name: &str) -> String {
    format!("{ENUM_MARKER}{name}")
}

fn is_plain_enum(ty: &Ty, records: &RecordFields) -> bool {
    enum_name(ty, records).is_some()
}

fn enum_name(ty: &Ty, records: &RecordFields) -> Option<String> {
    match ty {
        Ty::Named(name) if records.contains_key(&enum_marker(name)) => Some(name.clone()),
        Ty::Applied(_, _) => {
            let instance = mangle_record_type(ty, records);
            records
                .contains_key(&enum_marker(&instance))
                .then_some(instance)
        }
        _ => None,
    }
}

/// The C name of an enum, or of an instance of a generic one, whose variants hold references.
fn managed_enum(ty: &Ty, records: &RecordFields) -> Option<String> {
    enum_name(ty, records).filter(|name| {
        records
            .get(&enum_marker(name))
            .is_some_and(|fields| fields.iter().any(|field| field == MANAGED_ENUM_MARKER))
    })
}

fn scalar_enum(ty: &Ty, records: &RecordFields) -> bool {
    enum_name(ty, records)
        .and_then(|name| records.get(&enum_marker(&name)))
        .is_some_and(|fields| fields.iter().any(|field| field == SCALAR_ENUM_MARKER))
}

fn record_name(ty: &Ty, records: &RecordFields) -> Option<String> {
    match ty {
        Ty::Named(name) if records.contains_key(name) => Some(name.clone()),
        Ty::Applied(name, args) => {
            let instance = format!(
                "{name}__{}",
                args.iter()
                    .map(|arg| mangle_record_type(arg, records))
                    .collect::<Vec<_>>()
                    .join("_")
            );
            records.contains_key(&instance).then_some(instance)
        }
        _ => None,
    }
}

fn mangle_record_type(ty: &Ty, records: &RecordFields) -> String {
    match ty {
        Ty::Int => "Int".to_string(),
        Ty::Float => "Float".to_string(),
        Ty::Float32 => "Float32".to_string(),
        Ty::Sized(kind) => kind.name().to_string(),
        Ty::Bool => "Bool".to_string(),
        Ty::Char => "Char".to_string(),
        Ty::String => "String".to_string(),
        Ty::Void => "Void".to_string(),
        // A dimension written as a type argument (`Box<Length>`) names the same instance as the inferred one.
        // A user's record or enum may carry a dimension's name (`enum Length`); it stays itself.
        Ty::Named(name)
            if !records.contains_key(name)
                && !records.contains_key(&enum_marker(name))
                && crate::types::is_dimension_name(name) =>
        {
            mangle_record_type(
                &Ty::Quantity(crate::types::dimension_from_name(name)),
                records,
            )
        }
        Ty::Named(name) => name.clone(),
        Ty::Applied(name, args)
            if matches!(
                name.as_str(),
                "Option" | "Result" | "List" | "Map" | "Set" | "Channel" | "Task"
            ) =>
        {
            format!(
                "{name}_{}",
                args.iter()
                    .map(|arg| mangle_record_type(arg, records))
                    .collect::<Vec<_>>()
                    .join("_")
            )
        }
        Ty::Applied(name, args) => format!(
            "{name}__{}",
            args.iter()
                .map(|arg| mangle_record_type(arg, records))
                .collect::<Vec<_>>()
                .join("_")
        ),
        Ty::List(element) => format!("List_{}", mangle_record_type(element, records)),
        Ty::Map(key, value) => format!(
            "Map_{}_{}",
            mangle_record_type(key, records),
            mangle_record_type(value, records)
        ),
        Ty::Set(element) => format!("Set_{}", mangle_record_type(element, records)),
        Ty::Fn(params, ret) => format!(
            "Fn_{}_to_{}",
            params
                .iter()
                .map(|param| mangle_record_type(param, records))
                .collect::<Vec<_>>()
                .join("_"),
            mangle_record_type(ret, records)
        ),
        // Generic record instances use the same dimension-aware names as the
        // native backend (`Box__Q_Length`, for example). Collapsing every
        // Quantity to a single marker makes IR miss the registered concrete
        // record and silently select the AST fallback.
        Ty::Quantity(dimension) => mangle_quantity_type(dimension),
        Ty::TemperaturePoint => "TemperaturePoint".to_string(),
        Ty::Dyn(name) => name.clone(),
        Ty::Generic(name) => name.clone(),
        Ty::Unknown => "Unknown".to_string(),
    }
}

/// The native codegen registers user methods on a concrete quantity under
/// the same key it uses for its `CType::Quantity` method table (`Q_Length`,
/// `Q_Length_Time^-1`, ...). Keep the IR method dispatcher in that namespace
/// so a method call on a scalar `Quantity<D>` can share the generated body.
fn mangle_quantity_type(dimension: &std::collections::HashMap<String, i32>) -> String {
    format!(
        "Q_{}",
        dim_to_string(dimension)
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
    )
}

#[derive(Clone, Copy)]
pub enum HelperRequest {
    Show,
    Equality,
    Ordering,
    Hash,
}

type HelperGenerator<'a> = dyn FnMut(HelperRequest, &str, &str, &Ty) -> Option<String> + 'a;

#[derive(Clone)]
struct SpawnHelper {
    callback: String,
    env_type: Option<String>,
    drop_env: Option<String>,
    captures: Vec<(ValueId, Ty)>,
}

type SpawnHelpers = HashMap<BlockId, SpawnHelper>;

#[derive(Clone)]
struct ClosureHelper {
    adapter: String,
    env_type: Option<String>,
    drop_name: Option<String>,
    captures: Vec<(String, Ty)>,
}

type ClosureHelpers = HashMap<usize, ClosureHelper>;

fn c_type(ty: &Ty, records: &RecordFields) -> Bail<String> {
    Ok(match ty {
        Ty::Int => "int64_t".to_string(),
        // An unconstrained `Result` error slot is represented as `Int` by
        // the native AST backend until a concrete `Err` value constrains it.
        Ty::Unknown => "int64_t".to_string(),
        Ty::Float => "double".to_string(),
        Ty::Float32 => "float".to_string(),
        Ty::Sized(kind) => kind.c_type().to_string(),
        Ty::Bool => "bool".to_string(),
        Ty::String => "const char*".to_string(),
        Ty::Quantity(_) => "Qty".to_string(),
        Ty::TemperaturePoint => "OstrinTemperaturePoint".to_string(),
        Ty::Named(name) if name == "Rng" => "OstrinRng*".to_string(),
        Ty::Named(name) if records.contains_key(&enum_marker(name)) => name.clone(),
        Ty::Applied(_, _) if is_plain_enum(ty, records) => enum_name(ty, records).ok_or(())?,
        Ty::List(element) if list_supported(element, records) => {
            format!("List_{}*", mangle_option_payload(element, records))
        }
        Ty::Map(key, value) if map_supported(key, value, records) => {
            format!(
                "Map_{}_{}*",
                mangle_record_type(key, records),
                mangle_record_type(value, records)
            )
        }
        Ty::Set(element) if set_supported(element, records) => {
            format!("Set_{}*", mangle_record_type(element, records))
        }
        Ty::Fn(_, _) => "OstrinClosure".to_string(),
        Ty::Dyn(name) => format!("{name}_Dyn"),
        Ty::Named(name) if records.contains_key(name) => format!("{name}*"),
        Ty::Applied(_, _) if record_name(ty, records).is_some() => {
            format!("{}*", record_name(ty, records).ok_or(())?)
        }
        Ty::Applied(name, args)
            if name == "Channel" && args.len() == 1 && channel_supported(&args[0], records) =>
        {
            format!("Channel_{}*", mangle_option_payload(&args[0], records))
        }
        Ty::Applied(name, args)
            if name == "Task" && args.len() == 1 && task_supported(&args[0], records) =>
        {
            format!("Task_{}*", mangle_task_payload(&args[0], records))
        }
        Ty::Applied(name, args) if name == "Array" && args.len() == 1 && array_supported(ty) => {
            format!("{}*", array_name(ty, records).ok_or(())?)
        }
        Ty::Applied(name, args)
            if name == "Option" && args.len() == 1 && option_supported(&args[0], records) =>
        {
            format!("Option_{}", mangle_option_payload(&args[0], records))
        }
        Ty::Applied(name, args)
            if name == "Result"
                && args.len() == 2
                && result_supported(&args[0], &args[1], records) =>
        {
            format!(
                "Result_{}_{}",
                mangle_result_payload(&args[0], records),
                mangle_result_payload(&args[1], records)
            )
        }
        Ty::Void => "void".to_string(),
        _ => return Err(()),
    })
}

fn scalar(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int | Ty::Float | Ty::Float32 | Ty::Sized(_) | Ty::Bool | Ty::String | Ty::Void
    )
}

fn quantity(ty: &Ty) -> bool {
    matches!(ty, Ty::Quantity(_))
}

/// The first record-pattern slice is deliberately limited to values whose C
/// representation can be copied without touching managed ownership.  The HIR
/// and AST emitters already handle richer fields; keeping this predicate
/// narrow lets the IR emitter migrate the scalar cases without inventing a
/// second ownership protocol for nested patterns.
fn record_pattern_scalar(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int | Ty::Float | Ty::Float32 | Ty::Sized(_) | Ty::Bool | Ty::Quantity(_)
    )
}

/// Scalar literal/range predicates on enum payloads remain limited to primitive
/// values. Tag tests and direct bindings can also project managed payloads;
/// their retain/release obligations are handled by the IR ownership pass.
fn enum_pattern_scalar(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int | Ty::Float | Ty::Float32 | Ty::Sized(_) | Ty::Bool
    )
}

fn scalar_pattern_value_code(value: &IrScalarValue) -> String {
    match value {
        IrScalarValue::Int(value) => format!("INT64_C({value})"),
        IrScalarValue::Sized(value, kind) => {
            format!("(({}){})", kind.c_type(), c_int_literal(*value))
        }
        IrScalarValue::Float(value) => format!("{value:?}"),
        IrScalarValue::Float32(value) => format!("((float){value:e}f)"),
        IrScalarValue::Bool(value) => value.to_string(),
        IrScalarValue::Str(value) => crate::codegen::c_string_literal(value),
    }
}

fn enum_value_supported(
    ty: &Ty,
    variants: &VariantFields,
    records: &RecordFields,
    visiting: &mut HashSet<String>,
) -> bool {
    if enum_pattern_scalar(ty) || *ty == Ty::String {
        return true;
    }
    let Some(name) = enum_name(ty, records) else {
        return false;
    };
    if !visiting.insert(name.clone()) {
        return false;
    }
    let supported = variants
        .iter()
        .filter(|((enum_name, _), _)| enum_name == &name)
        .all(|(_, variant)| {
            variant.fields.iter().all(|(_, field_c_type)| {
                matches!(
                    field_c_type.as_str(),
                    "int64_t"
                        | "double"
                        | "float"
                        | "bool"
                        | "int8_t"
                        | "int16_t"
                        | "int32_t"
                        | "uint8_t"
                        | "uint16_t"
                        | "uint32_t"
                        | "uint64_t"
                        | "const char*"
                ) || (records.contains_key(&enum_marker(field_c_type))
                    && enum_value_supported(
                        &Ty::Named(field_c_type.clone()),
                        variants,
                        records,
                        visiting,
                    ))
            })
        });
    visiting.remove(&name);
    supported
}

/// Marks the enum types whose complete payload graph is unmanaged. This lets
/// the general `supported` predicate stay conservative without needing variant
/// metadata at every call site. Nested enums are accepted only when their
/// complete payload graphs also pass this check.
pub fn register_scalar_enum_markers(records: &mut RecordFields, variants: &VariantFields) {
    let names = variants
        .keys()
        .map(|(name, _)| name.clone())
        .collect::<std::collections::BTreeSet<_>>();
    for name in names {
        let ty = Ty::Named(name.clone());
        if enum_value_supported(&ty, variants, records, &mut HashSet::new()) {
            let marker = records.entry(enum_marker(&name)).or_default();
            if !marker.iter().any(|field| field == SCALAR_ENUM_MARKER) {
                marker.push(SCALAR_ENUM_MARKER.to_string());
            }
        }
    }

    // Record which enum graphs own any references so the IR ownership pass
    // can retain/drop managed values at Phi edges. Scalar-only enums keep
    // their existing no-op ownership behavior. Iterate to a fixed point so
    // an enum containing another managed enum is recognized regardless of
    // declaration order.
    loop {
        let mut changed = false;
        for ((name, _), variant) in variants {
            let owns_managed_payload = variant.fields.iter().any(|(_, field_type)| {
                let primitive = matches!(
                    field_type.as_str(),
                    "int64_t"
                        | "double"
                        | "float"
                        | "bool"
                        | "int8_t"
                        | "int16_t"
                        | "int32_t"
                        | "uint8_t"
                        | "uint16_t"
                        | "uint32_t"
                        | "uint64_t"
                );
                if primitive {
                    return false;
                }
                // A recursive payload lives in a ref-counted heap box.
                if crate::codegen::enum_field_is_boxed(name, field_type) {
                    return true;
                }
                if let Some(fields) = records.get(&enum_marker(field_type)) {
                    return fields.iter().any(|field| field == MANAGED_ENUM_MARKER);
                }
                true
            });
            if owns_managed_payload {
                let marker = records.entry(enum_marker(name)).or_default();
                if !marker.iter().any(|field| field == MANAGED_ENUM_MARKER) {
                    marker.push(MANAGED_ENUM_MARKER.to_string());
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Returns the source-level constructor name from the debug representation
/// stored by `IrInstr::PatternTest`.  Record patterns are represented as
/// `Variant("Record", [...])`, just like enum payload patterns, so the C
/// emitter must verify the subject type before treating one as a record.
fn record_pattern_name(pattern: &str) -> Option<&str> {
    let rest = pattern.strip_prefix("Variant(\"")?;
    let end = rest.find("\", [")?;
    Some(&rest[..end])
}

/// Only accept one-level record patterns.  Nested variants, literals and
/// ranges require their own runtime representation and remain on HIR/AST.
fn is_shallow_record_pattern(pattern: &str) -> bool {
    pattern.starts_with("Variant(\"")
        && pattern.matches("Variant(\"").count() == 1
        && !pattern.contains("Literal(")
        && !pattern.contains("Range(")
        && !pattern.contains("Ident(\"None\")")
}

fn record_pattern_type(pattern: &str, subject_ty: &Ty, records: &RecordFields) -> Option<String> {
    if !is_shallow_record_pattern(pattern) {
        return None;
    }
    let pattern_name = record_pattern_name(pattern)?;
    let record = record_name(subject_ty, records)?;
    let base = record
        .split_once("__")
        .map_or(record.as_str(), |(base, _)| base);
    (pattern_name == base).then_some(record)
}

fn is_simple_enum_pattern(pattern: &str) -> bool {
    (pattern.starts_with("Ident(\"") || pattern.starts_with("Variant(\""))
        && !pattern.contains("Literal(")
        && !pattern.contains("Range(")
        && !pattern.contains("Ident(\"None\")")
}

fn pattern_constructor_name(pattern: &str) -> Option<&str> {
    if let Some(rest) = pattern.strip_prefix("Variant(\"") {
        return rest.split_once("\", ").map(|(name, _)| name);
    }
    pattern
        .strip_prefix("Ident(\"")
        .and_then(|rest| rest.strip_suffix("\")"))
}

fn enum_field_path(path: &[String]) -> Option<(&str, usize)> {
    let field = path.first()?.strip_prefix("__ostrin_enum_field__")?;
    let (variant, index) = field.rsplit_once("__")?;
    Some((variant, index.parse().ok()?))
}

/// Projects a nested by-value enum path through the generated tagged-union
/// layout. Every segment carries its parent variant and positional index, so
/// source binding names never affect the C member selected. Ownership of the
/// projected value is handled by the IR ownership pass for the binding type.
fn nested_enum_field_code(
    subject_code: &str,
    subject_ty: &Ty,
    path: &[String],
    expected_ty: &Ty,
    variants: &VariantFields,
    records: &RecordFields,
) -> Option<String> {
    if path.is_empty()
        || path
            .iter()
            .any(|part| !part.starts_with("__ostrin_enum_field__"))
    {
        return None;
    }
    let mut code = subject_code.to_string();
    let mut current_ty = subject_ty.clone();
    for (segment_index, part) in path.iter().enumerate() {
        let (variant_name, index) = enum_field_path(std::slice::from_ref(part))?;
        let variant = enum_variant(&current_ty, variant_name, variants, records)?;
        let (field_name, field_c_type) = variant.fields.get(index)?;
        code = crate::codegen::enum_field_value(
            &format!("({code}).data.{}.{}", variant.name, field_name),
            &enum_name(&current_ty, records)?,
            field_c_type,
        );
        if segment_index + 1 == path.len() {
            return (c_type(expected_ty, records).ok()?.as_str() == field_c_type).then_some(code);
        }
        if !records.contains_key(&enum_marker(field_c_type)) {
            return None;
        }
        current_ty = Ty::Named(field_c_type.clone());
    }
    None
}

fn enum_scalar_pattern_code(
    subject_code: &str,
    subject_ty: &Ty,
    pattern: &IrScalarPattern,
    variants: &VariantFields,
    records: &RecordFields,
) -> Option<String> {
    let (path, ty, condition) = match pattern {
        IrScalarPattern::Literal {
            path,
            value: value @ IrScalarValue::Str(_),
            ty,
        } => (
            path,
            ty,
            format!(
                "&& strcmp({{value}}, {}) == 0",
                scalar_pattern_value_code(value)
            ),
        ),
        IrScalarPattern::Literal { path, value, ty } => {
            (path, ty, format!("== {}", scalar_pattern_value_code(value)))
        }
        IrScalarPattern::Range {
            path,
            kind,
            start,
            end,
            ty,
        } => {
            let upper = if *kind == RangeKind::To { "<=" } else { "<" };
            (
                path,
                ty,
                format!(
                    ">= {} && {{value}} {upper} {}",
                    scalar_pattern_value_code(start),
                    scalar_pattern_value_code(end)
                ),
            )
        }
    };
    let encoded_path: Vec<String> = path
        .iter()
        .map(|(variant, index)| format!("__ostrin_enum_field__{variant}__{index}"))
        .collect();
    let projected = nested_enum_field_code(
        subject_code,
        subject_ty,
        &encoded_path,
        ty,
        variants,
        records,
    )?;
    Some(format!("({projected}) {condition}").replace("{value}", &format!("({projected})")))
}

fn direct_scalar_pattern_code(
    subject_code: &str,
    subject_ty: &Ty,
    pattern: &IrScalarPattern,
) -> Option<String> {
    match pattern {
        IrScalarPattern::Literal {
            path,
            value: value @ IrScalarValue::Str(_),
            ty,
        } if path.is_empty() && ty == subject_ty => Some(format!(
            "strcmp({subject_code}, {}) == 0",
            scalar_pattern_value_code(value)
        )),
        IrScalarPattern::Literal { path, value, ty } if path.is_empty() && ty == subject_ty => {
            Some(format!(
                "({subject_code}) == {}",
                scalar_pattern_value_code(value)
            ))
        }
        IrScalarPattern::Range {
            path,
            kind,
            start,
            end,
            ty,
        } if path.is_empty() && ty == subject_ty => {
            let upper = if *kind == RangeKind::To { "<=" } else { "<" };
            Some(format!(
                "({subject_code}) >= {} && ({subject_code}) {upper} {}",
                scalar_pattern_value_code(start),
                scalar_pattern_value_code(end)
            ))
        }
        _ => None,
    }
}

/// Project an enum field path whose final value is itself a plain enum.  The
/// type names in `VariantInfo` are C ABI names, so the marker table is enough
/// to recover the next semantic enum type without widening the backend data
/// structure.
fn nested_enum_projection_code(
    subject_code: &str,
    subject_ty: &Ty,
    path: &[(String, usize)],
    variants: &VariantFields,
    records: &RecordFields,
) -> Option<(String, Ty)> {
    if path.is_empty() {
        return Some((subject_code.to_string(), subject_ty.clone()));
    }
    let mut code = subject_code.to_string();
    let mut current_ty = subject_ty.clone();
    for (variant_name, index) in path {
        let variant = enum_variant(&current_ty, variant_name, variants, records)?;
        let (field_name, field_c_type) = variant.fields.get(*index)?;
        if !records.contains_key(&enum_marker(field_c_type)) {
            return None;
        }
        code = crate::codegen::enum_field_value(
            &format!("({code}).data.{}.{}", variant.name, field_name),
            &enum_name(&current_ty, records)?,
            field_c_type,
        );
        current_ty = Ty::Named(field_c_type.clone());
    }
    Some((code, current_ty))
}

fn enum_variant<'a>(
    subject_ty: &Ty,
    name: &str,
    variants: &'a VariantFields,
    records: &RecordFields,
) -> Option<&'a VariantInfo> {
    let enum_name = enum_name(subject_ty, records)?;
    variants.get(&(enum_name, name.to_string()))
}

fn array_element(ty: &Ty) -> Option<&Ty> {
    match ty {
        Ty::Applied(name, args) if name == "Array" && args.len() == 1 => Some(&args[0]),
        _ => None,
    }
}

fn measurement_type(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Applied(name, args)
            if args.len() == 1
                && (name == "Measurement" || name.ends_with("::Measurement"))
    )
}

/// The generated C array runtime has scalar numeric/boolean instantiations and
/// a structural ownership profile for `Array<Measurement<T>>`.
fn array_supported(ty: &Ty) -> bool {
    matches!(
        array_element(ty),
        Some(Ty::Int | Ty::Float | Ty::Float32 | Ty::Bool | Ty::Quantity(_))
    ) || array_element(ty).is_some_and(measurement_type)
}

/// Numeric array kernels are deliberately narrower than the structural array
/// runtime. Measurement arrays own managed records and currently expose only
/// construction, indexing, slicing and shape operations.
fn array_operator_supported(ty: &Ty) -> bool {
    matches!(
        array_element(ty),
        Some(Ty::Int | Ty::Float | Ty::Float32 | Ty::Bool | Ty::Quantity(_))
    )
}

/// Lists of arrays use the generated pointer-backed list runtime. Quantity
/// arrays share the `Array_Float` backing and carry their unit tag in the
/// array header, so the existing retain/release contract applies to them too.
fn list_array_supported(ty: &Ty) -> bool {
    matches!(
        array_element(ty),
        Some(Ty::Int | Ty::Float | Ty::Float32 | Ty::Bool | Ty::Quantity(_))
    ) || array_element(ty).is_some_and(measurement_type)
}

fn array_name(ty: &Ty, records: &RecordFields) -> Option<String> {
    array_element(ty)
        .filter(|element| {
            matches!(
                **element,
                Ty::Int | Ty::Float | Ty::Float32 | Ty::Bool | Ty::Quantity(_)
            ) || measurement_type(element)
        })
        .map(|element| match element {
            Ty::Quantity(_) => "Array_Float".to_string(),
            element if measurement_type(element) => {
                format!("Array_{}", mangle_option_payload(element, records))
            }
            _ => format!("Array_{}", mangle_scalar(element)),
        })
}

fn supported(ty: &Ty, records: &RecordFields) -> bool {
    *ty == Ty::Unknown
        || scalar(ty)
        || quantity(ty)
        || *ty == Ty::TemperaturePoint
        || array_supported(ty)
        || matches!(ty, Ty::Named(name) if name == "Rng")
        // By-value enums are IR-safe only when every payload is genuinely
        // unmanaged. Managed enums retain the verified HIR ownership path
        // until enum retain/release is represented in IR itself.
        || is_plain_enum(ty, records)
        || record_name(ty, records).is_some()
        || matches!(ty, Ty::List(element) if list_supported(element, records))
        || matches!(ty, Ty::Map(key, value) if map_supported(key, value, records))
        || matches!(ty, Ty::Set(element) if set_supported(element, records))
        || matches!(ty, Ty::Fn(params, ret) if params.iter().all(|param| *param != Ty::Void && supported(param, records)) && supported(ret, records))
        || matches!(ty, Ty::Dyn(_))
        || matches!(ty, Ty::Applied(name, args) if name == "Channel" && args.len() == 1 && channel_supported(&args[0], records))
        || matches!(ty, Ty::Applied(name, args) if name == "Task" && args.len() == 1 && task_supported(&args[0], records))
        || matches!(ty, Ty::Applied(name, args) if name == "Option" && args.len() == 1 && option_supported(&args[0], records))
        || matches!(ty, Ty::Applied(name, args) if name == "Result" && args.len() == 2 && result_supported(&args[0], &args[1], records))
}

fn list_element_supported(ty: &Ty, records: &RecordFields) -> bool {
    (scalar(ty) && *ty != Ty::Void)
        || quantity(ty)
        || *ty == Ty::TemperaturePoint
        || record_name(ty, records).is_some()
        // Enum values are stored inline in the generated list.  The C
        // list helpers already retain/drop managed enum payloads by active
        // variant, so this is safe for both scalar and managed enums.
        || is_plain_enum(ty, records)
        || matches!(ty, Ty::Applied(name, args) if name == "Task" && args.len() == 1 && task_supported(&args[0], records))
        || matches!(ty, Ty::Fn(params, ret) if params.iter().all(|param| *param != Ty::Void && supported(param, records)) && supported(ret, records))
}

fn list_supported(ty: &Ty, records: &RecordFields) -> bool {
    list_element_supported(ty, records)
        || list_array_supported(ty)
        || record_name(ty, records).is_some()
        || scalar_enum(ty, records)
        || matches!(ty, Ty::Applied(name, args) if name == "Channel" && args.len() == 1 && channel_supported(&args[0], records))
        || matches!(ty, Ty::List(element) if list_supported(element, records))
        // A list stores its element by value.  `Option<T>` is safe here when
        // the wrapper's own recursive retain/release contract is available:
        // the generated list destructor visits only the active payload and
        // leaves scalar `None` entries untouched.
        || matches!(ty, Ty::Applied(name, args) if name == "Option" && args.len() == 1 && option_supported(&args[0], records))
        || matches!(ty, Ty::Applied(name, args) if name == "Result" && args.len() == 2 && result_supported(&args[0], &args[1], records))
        || matches!(ty, Ty::Map(key, value) if map_supported(key, value, records))
        || matches!(ty, Ty::Set(element) if set_supported(element, records))
}

fn map_supported(key: &Ty, value: &Ty, records: &RecordFields) -> bool {
    (list_element_supported(key, records)
        || record_name(key, records).is_some()
        || matches!(key, Ty::List(inner) if list_supported(inner, records)))
        && (list_element_supported(value, records)
            || record_name(value, records).is_some()
            || matches!(value, Ty::List(inner) if list_supported(inner, records)))
}

fn set_supported(element: &Ty, records: &RecordFields) -> bool {
    list_element_supported(element, records)
        || record_name(element, records).is_some()
        || matches!(element, Ty::List(inner) if list_supported(inner, records))
}

fn channel_supported(element: &Ty, records: &RecordFields) -> bool {
    option_supported(element, records)
}

fn task_supported(result: &Ty, records: &RecordFields) -> bool {
    !quantity(result) && supported(result, records)
}

fn option_supported(element: &Ty, records: &RecordFields) -> bool {
    matches!(
        element,
        Ty::Int | Ty::Float | Ty::Float32 | Ty::Sized(_) | Ty::Bool | Ty::String
    ) || matches!(element, Ty::Dyn(_))
        || quantity(element)
        || array_supported(element)
        || matches!(element, Ty::List(inner) if list_supported(inner, records))
        || matches!(element, Ty::Map(key, value) if map_supported(key, value, records))
        || matches!(element, Ty::Set(inner) if set_supported(inner, records))
        || matches!(element, Ty::Applied(name, args) if name == "Option" && args.len() == 1 && option_supported(&args[0], records))
        || matches!(element, Ty::Applied(name, args) if name == "Result" && args.len() == 2 && result_supported(&args[0], &args[1], records))
        || record_name(element, records).is_some()
}

fn option_managed_payload(element: &Ty, records: &RecordFields) -> bool {
    managed_payload(element, records)
}

fn result_payload_supported(ty: &Ty, records: &RecordFields) -> bool {
    *ty == Ty::Unknown
        || scalar(ty)
        || matches!(ty, Ty::Dyn(_))
        || quantity(ty)
        || *ty == Ty::TemperaturePoint
        || array_supported(ty)
        || matches!(ty, Ty::List(inner) if list_supported(inner, records))
        || matches!(ty, Ty::Map(key, value) if map_supported(key, value, records))
        || matches!(ty, Ty::Set(inner) if set_supported(inner, records))
        || matches!(ty, Ty::Applied(name, args) if name == "Option" && args.len() == 1 && option_supported(&args[0], records))
        || matches!(ty, Ty::Applied(name, args) if name == "Result" && args.len() == 2 && result_supported(&args[0], &args[1], records))
        || record_name(ty, records).is_some()
}

fn result_supported(ok: &Ty, err: &Ty, records: &RecordFields) -> bool {
    result_payload_supported(ok, records) && result_payload_supported(err, records)
}

fn result_managed_payload(ty: &Ty, records: &RecordFields) -> bool {
    managed_payload(ty, records)
}

fn managed_payload(ty: &Ty, records: &RecordFields) -> bool {
    match ty {
        Ty::Dyn(_)
        | Ty::Quantity(_)
        | Ty::String
        | Ty::List(_)
        | Ty::Map(_, _)
        | Ty::Set(_)
        | Ty::Fn(_, _) => true,
        Ty::Applied(name, args) if name == "Array" && args.len() == 1 => array_supported(ty),
        Ty::Named(name) if name == "Rng" => true,
        Ty::Named(_) | Ty::Applied(_, _) if managed_enum(ty, records).is_some() => true,
        Ty::Named(name) => records.contains_key(name),
        Ty::Applied(_, _) if record_name(ty, records).is_some() => true,
        Ty::Applied(name, args) if name == "Channel" && args.len() == 1 => {
            channel_supported(&args[0], records)
        }
        Ty::Applied(name, args) if name == "Task" && args.len() == 1 => {
            task_supported(&args[0], records)
        }
        Ty::Applied(name, args) if name == "Option" && args.len() == 1 => {
            option_supported(&args[0], records) && managed_payload(&args[0], records)
        }
        Ty::Applied(name, args) if name == "Result" && args.len() == 2 => {
            result_supported(&args[0], &args[1], records)
                && (managed_payload(&args[0], records) || managed_payload(&args[1], records))
        }
        _ => false,
    }
}

fn option_type(element: &Ty) -> Ty {
    Ty::Applied("Option".to_string(), vec![element.clone()])
}

fn mangle_scalar(ty: &Ty) -> String {
    match ty {
        Ty::Int => "Int".to_string(),
        Ty::Float => "Float".to_string(),
        Ty::Float32 => "Float32".to_string(),
        Ty::Sized(kind) => kind.name().to_string(),
        Ty::Bool => "Bool".to_string(),
        Ty::String => "String".to_string(),
        _ => unreachable!("mangle_scalar only accepts scalar IR types"),
    }
}

fn mangle_option_payload(ty: &Ty, records: &RecordFields) -> String {
    match ty {
        // C wrapper identifiers use the trait name, while the stored value's
        // field type remains the explicit `Trait_Dyn` pair.
        Ty::Dyn(name) => name.clone(),
        Ty::Fn(_, _) => mangle_record_type(ty, records),
        Ty::TemperaturePoint => "TemperaturePoint".to_string(),
        Ty::Quantity(dimension) => format!(
            "Q_{}",
            crate::types::dim_to_string(dimension)
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect::<String>()
        ),
        Ty::Named(name) if is_plain_enum(ty, records) => name.clone(),
        Ty::Applied(_, _) if is_plain_enum(ty, records) => {
            enum_name(ty, records).unwrap_or_default()
        }
        Ty::Named(name) if records.contains_key(name) => name.clone(),
        Ty::Applied(_, _) if record_name(ty, records).is_some() => {
            record_name(ty, records).unwrap_or_default()
        }
        Ty::List(element) if list_supported(element, records) => {
            format!("List_{}", mangle_option_payload(element, records))
        }
        Ty::Map(key, value) if map_supported(key, value, records) => {
            format!(
                "Map_{}_{}",
                mangle_record_type(key, records),
                mangle_record_type(value, records)
            )
        }
        Ty::Set(element) if set_supported(element, records) => {
            format!("Set_{}", mangle_record_type(element, records))
        }
        Ty::Applied(name, args) if name == "Array" && args.len() == 1 && array_supported(ty) => {
            match &args[0] {
                Ty::Quantity(_) => "Array_Float".to_string(),
                element if measurement_type(element) => {
                    format!("Array_{}", mangle_option_payload(element, records))
                }
                element => format!("Array_{}", mangle_scalar(element)),
            }
        }
        Ty::Applied(name, args)
            if name == "Option" && args.len() == 1 && option_supported(&args[0], records) =>
        {
            format!("Option_{}", mangle_option_payload(&args[0], records))
        }
        Ty::Applied(name, args)
            if name == "Result"
                && args.len() == 2
                && result_supported(&args[0], &args[1], records) =>
        {
            format!(
                "Result_{}_{}",
                mangle_result_payload(&args[0], records),
                mangle_result_payload(&args[1], records)
            )
        }
        Ty::Applied(name, args)
            if name == "Channel" && args.len() == 1 && channel_supported(&args[0], records) =>
        {
            format!("Channel_{}", mangle_option_payload(&args[0], records))
        }
        Ty::Applied(name, args)
            if name == "Task" && args.len() == 1 && task_supported(&args[0], records) =>
        {
            format!("Task_{}", mangle_task_payload(&args[0], records))
        }
        _ => mangle_scalar(ty),
    }
}

fn mangle_result_payload(ty: &Ty, records: &RecordFields) -> String {
    if *ty == Ty::Void {
        "Void".to_string()
    } else if *ty == Ty::Unknown {
        "Int".to_string()
    } else {
        mangle_option_payload(ty, records)
    }
}

fn mangle_task_payload(ty: &Ty, records: &RecordFields) -> String {
    if *ty == Ty::Void {
        "Void".to_string()
    } else if *ty == Ty::Unknown {
        // Keep the placeholder ABI aligned with c_type(Ty::Unknown). This can
        // arise when a checked spawn body ends in an unresolved call; native
        // code generation must report/emit conservatively instead of panicking.
        "Int".to_string()
    } else {
        mangle_option_payload(ty, records)
    }
}

fn retain_payload(access: &str, ty: &Ty, records: &RecordFields) -> Option<String> {
    match ty {
        Ty::Dyn(_) => Some(format!(
            "if (({access}).vtable && ({access}).vtable->retain) {{ ({access}).vtable->retain(({access}).self); }}"
        )),
        Ty::Quantity(_) => Some(format!("ostrin_qty_retain({access})")),
        Ty::String | Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) => {
            Some(format!("ostrin_retain((void*){access})"))
        }
        Ty::Applied(name, args) if name == "Array" && args.len() == 1 && array_supported(ty) => {
            Some(format!("ostrin_retain((void*){access})"))
        }
        Ty::Named(name) if name == "Rng" => Some(format!("ostrin_retain((void*){access})")),
        Ty::Named(_) | Ty::Applied(_, _) if managed_enum(ty, records).is_some() => {
            managed_enum(ty, records).map(|name| format!("ostrin_retain_enum_{name}({access})"))
        }
        Ty::Named(name) if records.contains_key(name) => {
            Some(format!("ostrin_retain((void*){access})"))
        }
        Ty::Applied(_, _) if record_name(ty, records).is_some() => {
            Some(format!("ostrin_retain((void*){access})"))
        }
        Ty::Applied(name, args)
            if name == "Option"
                && args.len() == 1
                && option_supported(&args[0], records)
                && option_managed_payload(&args[0], records) =>
        {
            retain_payload(&format!("({access}).value"), &args[0], records)
                .map(|body| format!("if (({access}).has) {{ {body}; }}"))
        }
        Ty::Applied(name, args)
            if name == "Result"
                && args.len() == 2
                && result_supported(&args[0], &args[1], records)
                && result_managed_payload(ty, records) =>
        {
            let ok =
                retain_payload(&format!("({access}).value"), &args[0], records).unwrap_or_default();
            let err =
                retain_payload(&format!("({access}).error"), &args[1], records).unwrap_or_default();
            Some(format!("if (({access}).ok) {{ {ok}; }} else {{ {err}; }}"))
        }
        Ty::Applied(name, args)
            if name == "Task" && args.len() == 1 && task_supported(&args[0], records) =>
        {
            Some(format!("ostrin_retain((void*){access})"))
        }
        Ty::Applied(name, args)
            if name == "Channel" && args.len() == 1 && channel_supported(&args[0], records) =>
        {
            Some(format!("ostrin_retain((void*){access})"))
        }
        Ty::Fn(_, _) => Some(format!("ostrin_retain((void*)({access}).env)")),
        _ => None,
    }
}

fn release_payload(access: &str, ty: &Ty, records: &RecordFields) -> Option<String> {
    match ty {
        Ty::Dyn(_) => Some(format!(
            "if (({access}).vtable && ({access}).vtable->release) {{ ({access}).vtable->release(({access}).self); }}"
        )),
        Ty::Quantity(_) => Some(format!("ostrin_qty_release({access})")),
        Ty::Named(_) | Ty::Applied(_, _) if managed_enum(ty, records).is_some() => {
            managed_enum(ty, records).map(|name| format!("ostrin_drop_enum_{name}({access})"))
        }
        Ty::Applied(name, args)
            if name == "Option"
                && args.len() == 1
                && option_supported(&args[0], records)
                && option_managed_payload(&args[0], records) =>
        {
            release_payload(&format!("({access}).value"), &args[0], records)
                .map(|body| format!("if (({access}).has) {{ {body}; }}"))
        }
        Ty::Applied(name, args)
            if name == "Result"
                && args.len() == 2
                && result_supported(&args[0], &args[1], records)
                && result_managed_payload(ty, records) =>
        {
            let ok = release_payload(&format!("({access}).value"), &args[0], records);
            let err = release_payload(&format!("({access}).error"), &args[1], records);
            match (ok, err) {
                (Some(ok), Some(err)) => {
                    Some(format!("if (({access}).ok) {{ {ok}; }} else {{ {err}; }}"))
                }
                (Some(ok), None) => Some(format!("if (({access}).ok) {{ {ok}; }}")),
                (None, Some(err)) => Some(format!("if (!({access}).ok) {{ {err}; }}")),
                (None, None) => None,
            }
        }
        _ => retain_payload(access, ty, records)
            .map(|body| body.replace("ostrin_retain", "ostrin_release")),
    }
}

fn value_name(value: ValueId) -> String {
    format!("__ir_v{value}")
}

fn value_code(values: &Values, value: ValueId) -> Bail<String> {
    values.get(&value).map(|(code, _)| code.clone()).ok_or(())
}

fn value_ty(values: &Values, value: ValueId) -> Bail<Ty> {
    values.get(&value).map(|(_, ty)| ty.clone()).ok_or(())
}

fn closure_adapter_name(owner: &str, target: &str) -> String {
    format!(
        "ostrin_ir_closure_{}_{}",
        crate::codegen::c_function_name(owner),
        crate::codegen::c_function_name(target)
    )
}

fn closure_fn_type(params: &[Ty], ret: &Ty, records: &RecordFields) -> Bail<String> {
    let params = params
        .iter()
        .map(|ty| c_type(ty, records))
        .collect::<Bail<Vec<_>>>()?;
    let ret = c_type(ret, records)?;
    let params = std::iter::once("void*".to_string())
        .chain(params)
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!("{ret} (*)({params})"))
}

fn defined_value(instruction: &IrInstr) -> Option<(ValueId, Ty)> {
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

fn collect_values(function: &IrFunction, records: &RecordFields) -> Bail<Values> {
    let mut values = HashMap::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Some((value, ty)) = defined_value(instruction) {
                if !supported(&ty, records) {
                    return Err(());
                }
                if values.insert(value, (value_name(value), ty)).is_some() {
                    return Err(());
                }
            }
        }
    }
    Ok(values)
}

fn const_code(value: &str, ty: &Ty) -> Bail<String> {
    Ok(match ty {
        Ty::Int => format!("INT64_C({value})"),
        Ty::Float => value.to_string(),
        Ty::Float32 => {
            let value = value.strip_suffix("f32").unwrap_or(value);
            format!("((float)({value}))")
        }
        Ty::Sized(kind) => {
            let value = value.strip_suffix(kind.name()).unwrap_or(value);
            format!("(({}){value})", kind.c_type())
        }
        Ty::Bool => value.to_string(),
        Ty::String => crate::codegen::c_string_literal(value),
        Ty::Void if value == "unit" => "(void)0".to_string(),
        _ => return Err(()),
    })
}

fn c_int_literal(value: i128) -> String {
    if value > i64::MAX as i128 {
        format!("{value}ULL")
    } else if value == i64::MIN as i128 {
        "(-9223372036854775807LL - 1)".to_string()
    } else if value < 0 {
        format!("(-{}LL)", -value)
    } else {
        format!("{value}LL")
    }
}

const OVERFLOW_ABORT: &str = "fprintf(stderr, \"runtime error: integer overflow\\n\"); exit(1);";

/// Emit the same checked numeric conversion used by the AST/C backend for
/// explicit `as Int` and fixed-width integer casts.  Keeping the range checks
/// here is important: a direct C cast from a floating value outside the target
/// range is undefined, while Ostrin's interpreter reports a runtime error.
fn integer_conversion_code(source: &str, source_ty: &Ty, target: &Ty) -> Bail<String> {
    let (min, max, c_type) = match target {
        Ty::Int => (i64::MIN as i128, i64::MAX as i128, "int64_t"),
        Ty::Sized(kind) => (kind.min(), kind.max(), kind.c_type()),
        _ => return Err(()),
    };
    let source = if *source_ty == Ty::Float32 {
        format!("((double)({source}))")
    } else {
        source.to_string()
    };
    let fail =
        "fprintf(stderr, \"runtime error: value does not fit in the target integer type\\n\"); exit(1);";
    let temp = "__ostrin_ir_convert";
    if matches!(source_ty, Ty::Float | Ty::Float32) {
        // Truncate toward zero, then range-check exactly as the established
        // AST emitter does.  The NaN check prevents an undefined conversion.
        let low_check = if min == 0 {
            "-1.0".to_string()
        } else if min == i64::MIN as i128 {
            "-9223372036854775809.0".to_string()
        } else {
            format!("(double)({})", c_int_literal(min - 1))
        };
        let low_cmp = if min == i64::MIN as i128 { "<" } else { "<=" };
        let high = format!("{}.0", max + 1);
        Ok(format!(
            "({{ double {temp} = {source}; if ({temp} != {temp} || {temp} {low_cmp} {low_check} || {temp} >= {high}) {{ {fail} }} ({c_type}){temp}; }})"
        ))
    } else if matches!(source_ty, Ty::Int | Ty::Sized(_)) {
        Ok(format!(
            "({{ __int128 {temp} = (__int128)({source}); if ({temp} < (__int128){} || {temp} > (__int128){}) {{ {fail} }} ({c_type}){temp}; }})",
            c_int_literal(min),
            c_int_literal(max),
        ))
    } else {
        Err(())
    }
}

fn unary_code(op: UnaryOp, operand: &str, ty: &Ty) -> Bail<String> {
    match (op, ty) {
        (UnaryOp::Neg, Ty::Int) => Ok(format!("ostrin_ineg({operand})")),
        (UnaryOp::Neg, Ty::Float | Ty::Float32) => Ok(format!("(-{operand})")),
        (UnaryOp::Neg, Ty::Quantity(_)) => {
            Ok(format!("ostrin_qty_scale_mul({operand}, -1.0)"))
        }
        (UnaryOp::Neg, Ty::Sized(kind)) if kind.is_signed() => Ok(format!(
            "({{ {c} __ostrin_ir_neg = {operand}; if (__ostrin_ir_neg == ({c}){min}) {{ {OVERFLOW_ABORT} }} ({c})(-(__int128)__ostrin_ir_neg); }})",
            c = kind.c_type(),
            min = c_int_literal(kind.min()),
        )),
        (UnaryOp::Not, Ty::Bool) => Ok(format!("(!{operand})")),
        _ => Err(()),
    }
}

fn sized_binary_code(
    op: BinOp,
    left: &str,
    right: &str,
    kind: crate::ast::IntKind,
) -> Bail<String> {
    let c = kind.c_type();
    let a = "__ostrin_ir_a";
    let b = "__ostrin_ir_b";
    let checked = |builtin: &str| {
        format!(
            "({{ {c} {a} = {left}; {c} {b} = {right}; {c} __ostrin_ir_result; if ({builtin}({a}, {b}, &__ostrin_ir_result)) {{ {OVERFLOW_ABORT} }} __ostrin_ir_result; }})"
        )
    };
    Ok(match op {
        BinOp::Add => checked("__builtin_add_overflow"),
        BinOp::Sub => checked("__builtin_sub_overflow"),
        BinOp::Mul => checked("__builtin_mul_overflow"),
        BinOp::Div => format!(
            "({{ {c} {a} = {left}; {c} {b} = {right}; if ({b} == 0) {{ fprintf(stderr, \"runtime error: division by zero\\n\"); exit(1); }} __int128 __ostrin_ir_q = (__int128){a} / (__int128){b}; if (__ostrin_ir_q < (__int128){min} || __ostrin_ir_q > (__int128){max}) {{ {OVERFLOW_ABORT} }} ({c})__ostrin_ir_q; }})",
            min = c_int_literal(kind.min()),
            max = c_int_literal(kind.max()),
        ),
        BinOp::Rem => format!(
            "({{ {c} {a} = {left}; {c} {b} = {right}; if ({b} == 0) {{ fprintf(stderr, \"runtime error: division by zero\\n\"); exit(1); }} ({c})((__int128){a} % (__int128){b}); }})"
        ),
        BinOp::Eq => format!("(({left}) == ({right}))"),
        BinOp::NotEq => format!("(({left}) != ({right}))"),
        BinOp::Lt => format!("(({left}) < ({right}))"),
        BinOp::Gt => format!("(({left}) > ({right}))"),
        BinOp::LtEq => format!("(({left}) <= ({right}))"),
        BinOp::GtEq => format!("(({left}) >= ({right}))"),
        BinOp::And | BinOp::Or => return Err(()),
    })
}

fn binary_code(
    op: BinOp,
    left: &str,
    left_ty: &Ty,
    right: &str,
    right_ty: &Ty,
    ty: &Ty,
    equality: &mut HelperGenerator<'_>,
) -> Bail<String> {
    if *left_ty == Ty::TemperaturePoint || *right_ty == Ty::TemperaturePoint {
        let comparison = match op {
            BinOp::Eq => Some("== 0"),
            BinOp::NotEq => Some("!= 0"),
            BinOp::Lt => Some("< 0"),
            BinOp::Gt => Some("> 0"),
            BinOp::LtEq => Some("<= 0"),
            BinOp::GtEq => Some(">= 0"),
            _ => None,
        };
        if let (Some(comparison), Ty::TemperaturePoint, Ty::TemperaturePoint) =
            (comparison, left_ty, right_ty)
        {
            if *ty != Ty::Bool {
                return Err(());
            }
            return Ok(format!(
                "(ostrin_temperature_point_cmp({left}, {right}) {comparison})"
            ));
        }
        match (left_ty, right_ty, op) {
            (Ty::TemperaturePoint, Ty::TemperaturePoint, BinOp::Sub)
                if *ty == Ty::Quantity(crate::types::dim_single("Temperature")) =>
            {
                return Ok(format!(
                    "ostrin_qty_from_borrowed(ostrin_temperature_point_difference({left}, {right}), \"K\")"
                ));
            }
            (Ty::TemperaturePoint, Ty::Quantity(dimension), BinOp::Add | BinOp::Sub)
                if *dimension == crate::types::dim_single("Temperature")
                    && *ty == Ty::TemperaturePoint =>
            {
                return Ok(format!(
                    "ostrin_temperature_point_shift({left}, {right}, {})",
                    if op == BinOp::Add { 1 } else { -1 }
                ));
            }
            (Ty::Quantity(dimension), Ty::TemperaturePoint, BinOp::Add)
                if *dimension == crate::types::dim_single("Temperature")
                    && *ty == Ty::TemperaturePoint =>
            {
                return Ok(format!(
                    "ostrin_temperature_point_shift({right}, {left}, 1)"
                ));
            }
            _ => return Err(()),
        }
    }
    if quantity(left_ty) || quantity(right_ty) {
        let scalar_code = |code: &str, ty: &Ty| {
            matches!(ty, Ty::Int | Ty::Float).then(|| format!("(double)({code})"))
        };
        return match (left_ty, right_ty) {
            (Ty::Quantity(left_dim), Ty::Quantity(right_dim)) => match op {
                BinOp::Add => Ok(format!("ostrin_qty_add({left}, {right})")),
                BinOp::Sub => Ok(format!("ostrin_qty_sub({left}, {right})")),
                BinOp::Mul => {
                    let combined = dim_mul(left_dim, right_dim);
                    let helper = if dim_is_dimensionless(&combined) {
                        "ostrin_qty_mul_pure"
                    } else {
                        "ostrin_qty_mul"
                    };
                    if *ty != Ty::Quantity(combined) {
                        return Err(());
                    }
                    Ok(format!("{helper}({left}, {right})"))
                }
                BinOp::Div => {
                    let combined = dim_div(left_dim, right_dim);
                    if dim_is_dimensionless(&combined) {
                        if *ty == Ty::Float {
                            Ok(format!("ostrin_qty_ratio({left}, {right})"))
                        } else if *ty == Ty::Quantity(combined) {
                            // A generic signature may promise
                            // `Quantity<A / B>` even when one monomorphized
                            // instance has A == B. Preserve that declared
                            // dimensionless quantity representation; ordinary
                            // concrete quotients are still typed as Float.
                            Ok(format!(
                                "ostrin_qty_from_borrowed(ostrin_qty_ratio({left}, {right}), \"\")"
                            ))
                        } else {
                            Err(())
                        }
                    } else {
                        if *ty != Ty::Quantity(combined) {
                            return Err(());
                        }
                        Ok(format!("ostrin_qty_div({left}, {right})"))
                    }
                }
                BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => {
                    if *ty != Ty::Bool {
                        return Err(());
                    }
                    let comparison = match op {
                        BinOp::Eq => "== 0",
                        BinOp::NotEq => "!= 0",
                        BinOp::Lt => "< 0",
                        BinOp::Gt => "> 0",
                        BinOp::LtEq => "<= 0",
                        BinOp::GtEq => ">= 0",
                        _ => unreachable!(),
                    };
                    Ok(format!("(ostrin_qty_cmp({left}, {right}) {comparison})"))
                }
                _ => Err(()),
            },
            (Ty::Quantity(_), _) => {
                let Some(scalar) = scalar_code(right, right_ty) else {
                    return Err(());
                };
                match op {
                    BinOp::Mul if *ty == *left_ty => {
                        Ok(format!("ostrin_qty_scale_mul({left}, {scalar})"))
                    }
                    BinOp::Div if *ty == *left_ty => {
                        Ok(format!("ostrin_qty_scale_div({left}, {scalar})"))
                    }
                    _ => Err(()),
                }
            }
            (_, Ty::Quantity(right_dim)) => {
                let Some(scalar) = scalar_code(left, left_ty) else {
                    return Err(());
                };
                match op {
                    BinOp::Mul if *ty == *right_ty => {
                        Ok(format!("ostrin_qty_scale_mul({right}, {scalar})"))
                    }
                    BinOp::Div => {
                        let expected = Ty::Quantity(dim_pow(right_dim, -1));
                        if *ty != expected {
                            return Err(());
                        }
                        Ok(format!("ostrin_scalar_div_qty({scalar}, {right})"))
                    }
                    _ => Err(()),
                }
            }
            _ => Err(()),
        };
    }
    if let (Ty::Sized(left_kind), Ty::Sized(right_kind)) = (left_ty, right_ty) {
        if left_kind != right_kind {
            return Err(());
        }
        return sized_binary_code(op, left, right, *left_kind);
    }
    if *ty == Ty::String && op == BinOp::Add && *left_ty == Ty::String && *right_ty == Ty::String {
        return Ok(format!("ostrin_str_concat({left}, {right})"));
    }
    if matches!(op, BinOp::Eq | BinOp::NotEq) && left_ty == right_ty && !scalar(left_ty) {
        let expression = equality(HelperRequest::Equality, left, right, left_ty).ok_or(())?;
        return Ok(if op == BinOp::NotEq {
            format!("(!({expression}))")
        } else {
            expression
        });
    }
    if matches!(op, BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq)
        && left_ty == right_ty
        && !scalar(left_ty)
    {
        let expression = equality(HelperRequest::Ordering, left, right, left_ty).ok_or(())?;
        let comparison = match op {
            BinOp::Lt => "< 0",
            BinOp::Gt => "> 0",
            BinOp::LtEq => "<= 0",
            BinOp::GtEq => ">= 0",
            _ => unreachable!(),
        };
        return Ok(format!("({expression} {comparison})"));
    }
    if (*left_ty == Ty::String || *right_ty == Ty::String)
        && matches!(
            op,
            BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq
        )
        && *left_ty == *right_ty
    {
        let comparison = match op {
            BinOp::Eq => "== 0",
            BinOp::NotEq => "!= 0",
            BinOp::Lt => "< 0",
            BinOp::Gt => "> 0",
            BinOp::LtEq => "<= 0",
            _ => ">= 0",
        };
        return Ok(format!("(strcmp({left}, {right}) {comparison})"));
    }
    if *ty == Ty::Int && op == BinOp::Div {
        return Ok(format!("ostrin_idiv({left}, {right})"));
    }
    if op == BinOp::Rem {
        return Ok(if *left_ty == Ty::Int && *right_ty == Ty::Int {
            format!("ostrin_irem({left}, {right})")
        } else if *left_ty == Ty::Float32 {
            format!("fmodf({left}, {right})")
        } else {
            format!("fmod({left}, {right})")
        });
    }
    if *left_ty == Ty::Int && *right_ty == Ty::Int {
        let helper = match op {
            BinOp::Add => Some("ostrin_iadd"),
            BinOp::Sub => Some("ostrin_isub"),
            BinOp::Mul => Some("ostrin_imul"),
            _ => None,
        };
        if let Some(helper) = helper {
            return Ok(format!("{helper}({left}, {right})"));
        }
    }
    let symbol = match op {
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
    Ok(format!("(({left}) {symbol} ({right}))"))
}

fn numeric_scalar(ty: &Ty) -> bool {
    matches!(ty, Ty::Int | Ty::Float | Ty::Float32 | Ty::Sized(_))
}

/// The checker permits a `Float` scalar to operate on an `Array<Float32>`;
/// the scalar is converted by the generated C ABI. Keep that promotion
/// explicit at the IR boundary so the operation does not fall back to the
/// legacy AST emitter merely because the two scalar spellings differ.
fn array_scalar_compatible(element: &Ty, scalar_ty: &Ty) -> bool {
    element == scalar_ty || (*element == Ty::Float32 && *scalar_ty == Ty::Float)
}

/// Lower the unit-aware array operators that the legacy C emitter already
/// defines for `Array<Quantity<D>>`.  The quantity array runtime stores the
/// values in one canonical unit and keeps that unit on the array header; this
/// helper performs the same conversion and dimension checks before calling
/// the ordinary `Array_Float` kernels.
fn quantity_array_binary_code(
    dst: ValueId,
    op: BinOp,
    left: &str,
    left_ty: &Ty,
    right: &str,
    right_ty: &Ty,
    ty: &Ty,
) -> Bail<Option<String>> {
    let left_element = array_element(left_ty).cloned();
    let right_element = array_element(right_ty).cloned();
    let involved = matches!(left_element, Some(Ty::Quantity(_)))
        || matches!(right_element, Some(Ty::Quantity(_)))
        || matches!(left_ty, Ty::Quantity(_)) && right_element.is_some()
        || matches!(right_ty, Ty::Quantity(_)) && left_element.is_some();
    if !involved {
        return Ok(None);
    }

    let describe = |name: &str,
                    ty: &Ty|
     -> Bail<(
        String,
        bool,
        Option<String>,
        Option<crate::types::Dimension>,
    )> {
        match ty {
            Ty::Applied(name_ty, args) if name_ty == "Array" && args.len() == 1 => {
                if !matches!(args[0], Ty::Float | Ty::Quantity(_)) {
                    return Err(());
                }
                let dimension = match &args[0] {
                    Ty::Quantity(dimension) => Some(dimension.clone()),
                    _ => None,
                };
                let unit = dimension.as_ref().map(|_| format!("({name})->unit"));
                Ok((name.to_string(), true, unit, dimension))
            }
            Ty::Quantity(dimension) => Ok((
                format!("({name}).v"),
                false,
                Some(format!("({name}).u")),
                Some(dimension.clone()),
            )),
            ty if numeric_scalar(ty) => Ok((format!("(double)({name})"), false, None, None)),
            _ => Err(()),
        }
    };
    let (left_number, left_array, left_unit, left_dimension) =
        describe("__ostrin_qa_left", left_ty)?;
    let (right_number, right_array, right_unit, right_dimension) =
        describe("__ostrin_qa_right", right_ty)?;
    let left_name = "__ostrin_qa_left";
    let right_name = "__ostrin_qa_right";
    let left_decl = if left_array {
        format!("Array_Float* {left_name} = {left};")
    } else if matches!(left_ty, Ty::Quantity(_)) {
        format!("Qty {left_name} = {left};")
    } else {
        format!("double {left_name} = (double)({left});")
    };
    let right_decl = if right_array {
        format!("Array_Float* {right_name} = {right};")
    } else if matches!(right_ty, Ty::Quantity(_)) {
        format!("Qty {right_name} = {right};")
    } else {
        format!("double {right_name} = (double)({right});")
    };
    let arithmetic = match op {
        BinOp::Add => Some(0),
        BinOp::Sub => Some(1),
        BinOp::Mul => Some(2),
        BinOp::Div => Some(3),
        _ => None,
    };
    let comparison = match op {
        BinOp::Eq => Some(0),
        BinOp::NotEq => Some(1),
        BinOp::Lt => Some(2),
        BinOp::Gt => Some(3),
        BinOp::LtEq => Some(4),
        BinOp::GtEq => Some(5),
        _ => None,
    };
    let num = |left_code: &str,
               left_is_array: bool,
               right_code: &str,
               right_is_array: bool,
               comparison: bool,
               code: i32|
     -> Bail<String> {
        let (array_pair, array_scalar) = if comparison {
            ("cmp", "cmp_scalar")
        } else {
            ("binop", "scalar")
        };
        Ok(match (left_is_array, right_is_array) {
            (true, true) => format!("Array_Float_{array_pair}({left_code}, {right_code}, {code})"),
            (true, false) => {
                format!("Array_Float_{array_scalar}({left_code}, {right_code}, {code}, 0)")
            }
            (false, true) => {
                format!("Array_Float_{array_scalar}({right_code}, {left_code}, {code}, 1)")
            }
            (false, false) => return Err(()),
        })
    };
    let result_array = match ty {
        Ty::Applied(name, args) if name == "Array" && args.len() == 1 => args[0].clone(),
        _ => return Err(()),
    };
    let result_c = if result_array == Ty::Bool {
        "Array_Bool*"
    } else {
        "Array_Float*"
    };
    let result_name = format!("__ostrin_qa_result_{dst}");

    let mut declarations = format!("{left_decl} {right_decl}");
    let mut release = String::new();
    let mut right_code = right_number.clone();
    let mut right_is_array = right_array;
    let right_unit_for_operation = right_unit.clone();
    let right_dimension_for_operation = right_dimension.clone();
    let mut converted_right = None::<String>;
    let mut converted_scalar = None::<String>;
    let mut convert_right = |left_unit: &str| {
        if right_array {
            let Some(right_unit) = right_unit.as_deref() else {
                return;
            };
            let name = format!("__ostrin_qa_converted_{dst}");
            declarations.push_str(&format!(
                " Array_Float* {name} = ostrin_qa_converted({right_name}, {right_unit}, {left_unit});"
            ));
            release = format!("ostrin_release((void*){name});");
            right_code = name.clone();
            right_is_array = true;
            converted_right = Some(name);
        } else if matches!(right_ty, Ty::Quantity(_)) {
            let name = format!("__ostrin_qa_scalar_{dst}");
            declarations.push_str(&format!(
                " double {name} = ostrin_convert(({right_name}).v, ({right_name}).u, {left_unit});"
            ));
            right_code = name.clone();
            right_is_array = false;
            converted_scalar = Some(name);
        }
    };

    if matches!(op, BinOp::Add | BinOp::Sub) || comparison.is_some() {
        let left_dimension = left_dimension.clone().ok_or(())?;
        let right_dimension = right_dimension_for_operation.ok_or(())?;
        if right_dimension != left_dimension {
            return Err(());
        }
        let left_unit = left_unit.as_deref().ok_or(())?;
        convert_right(left_unit);
        let code = num(
            &left_number,
            left_array,
            &right_code,
            right_is_array,
            comparison.is_some(),
            comparison.or(arithmetic).ok_or(())?,
        )?;
        let body = if comparison.is_some() {
            code
        } else {
            format!("ostrin_qa_tag({code}, {left_unit})")
        };
        let expected = if comparison.is_some() {
            Ty::Applied("Array".to_string(), vec![Ty::Bool])
        } else {
            Ty::Applied("Array".to_string(), vec![Ty::Quantity(left_dimension)])
        };
        if *ty != expected {
            return Err(());
        }
        let _ = converted_right;
        let _ = converted_scalar;
        return Ok(Some(format!(
            "({{ {declarations} {result_c} {result_name} = {body}; {release} {result_name}; }})"
        )));
    }

    if !matches!(op, BinOp::Mul | BinOp::Div) {
        return Err(());
    }
    let divide = op == BinOp::Div;
    let code = arithmetic.ok_or(())?;
    match (left_unit.clone(), right_unit_for_operation.clone()) {
        (Some(left_unit), Some(right_unit)) => {
            let left_dimension = left_dimension.clone().ok_or(())?;
            let right_dimension = right_dimension_for_operation.ok_or(())?;
            let combined = if divide {
                dim_div(&left_dimension, &right_dimension)
            } else {
                dim_mul(&left_dimension, &right_dimension)
            };
            if divide && dim_is_dimensionless(&combined) {
                convert_right(&left_unit);
                let body = num(
                    &left_number,
                    left_array,
                    &right_code,
                    right_is_array,
                    false,
                    code,
                )?;
                if *ty != Ty::Applied("Array".to_string(), vec![Ty::Float]) {
                    return Err(());
                }
                let _ = converted_right;
                let _ = converted_scalar;
                return Ok(Some(format!(
                    "({{ {declarations} {result_c} {result_name} = {body}; {release} {result_name}; }})"
                )));
            }
            let product = num(
                &left_number,
                left_array,
                &right_number,
                right_array,
                false,
                code,
            )?;
            let body = if dim_is_dimensionless(&combined) {
                format!(
                    "({{ double __ostrin_qa_scale; const char* __ostrin_qa_unit = ostrin_unit_combine({left_unit}, {right_unit}, 0, &__ostrin_qa_scale); Array_Float* __ostrin_qa_product = {product}; if (__ostrin_qa_scale != 1.0) ostrin_qa_scale(__ostrin_qa_product, __ostrin_qa_scale); if (*__ostrin_qa_unit) ostrin_qa_scale(__ostrin_qa_product, ostrin_unit_expr_factor(__ostrin_qa_unit)); ostrin_release((void*)__ostrin_qa_unit); __ostrin_qa_product; }})"
                )
            } else {
                format!(
                    "({{ double __ostrin_qa_scale; const char* __ostrin_qa_unit = ostrin_unit_combine({left_unit}, {right_unit}, {}, &__ostrin_qa_scale); Array_Float* __ostrin_qa_product = {product}; if (__ostrin_qa_scale != 1.0) ostrin_qa_scale(__ostrin_qa_product, __ostrin_qa_scale); ostrin_qa_tag_owned(__ostrin_qa_product, __ostrin_qa_unit); __ostrin_qa_product; }})",
                    i32::from(divide)
                )
            };
            let expected = if dim_is_dimensionless(&combined) {
                Ty::Applied("Array".to_string(), vec![Ty::Float])
            } else {
                Ty::Applied("Array".to_string(), vec![Ty::Quantity(combined)])
            };
            if *ty != expected {
                return Err(());
            }
            Ok(Some(format!(
                "({{ {declarations} {result_c} {result_name} = {body}; {release} {result_name}; }})"
            )))
        }
        (Some(left_unit), None) => {
            let left_dimension = left_dimension.clone().ok_or(())?;
            let product = num(
                &left_number,
                left_array,
                &right_number,
                right_array,
                false,
                code,
            )?;
            let expected = Ty::Applied("Array".to_string(), vec![Ty::Quantity(left_dimension)]);
            if *ty != expected {
                return Err(());
            }
            let body = format!("ostrin_qa_tag({product}, {left_unit})");
            Ok(Some(format!(
                "({{ {declarations} {result_c} {result_name} = {body}; {release} {result_name}; }})"
            )))
        }
        (None, Some(right_unit)) => {
            let product = num(
                &left_number,
                left_array,
                &right_number,
                right_array,
                false,
                code,
            )?;
            let right_dimension = right_dimension_for_operation.ok_or(())?;
            let result_dimension = if divide {
                dim_pow(&right_dimension, -1)
            } else {
                right_dimension
            };
            let expected = Ty::Applied("Array".to_string(), vec![Ty::Quantity(result_dimension)]);
            if *ty != expected {
                return Err(());
            }
            let body = if divide {
                format!(
                    "({{ double __ostrin_qa_scale; const char* __ostrin_qa_unit = ostrin_unit_combine(\"\", {right_unit}, 1, &__ostrin_qa_scale); Array_Float* __ostrin_qa_product = {product}; if (__ostrin_qa_scale != 1.0) ostrin_qa_scale(__ostrin_qa_product, __ostrin_qa_scale); ostrin_qa_tag_owned(__ostrin_qa_product, __ostrin_qa_unit); __ostrin_qa_product; }})"
                )
            } else {
                format!("ostrin_qa_tag({product}, {right_unit})")
            };
            Ok(Some(format!(
                "({{ {declarations} {result_c} {result_name} = {body}; {release} {result_name}; }})"
            )))
        }
        (None, None) => Err(()),
    }
}

fn print_code(value: &str, ty: &Ty) -> Bail<String> {
    Ok(match ty {
        Ty::Int => format!("printf(\"%lld\\n\", (long long)({value}))"),
        Ty::Float => format!("ostrin_print_float({value})"),
        Ty::Float32 => format!("ostrin_print_single({value})"),
        Ty::Sized(kind) if kind.is_signed() => {
            format!("printf(\"%lld\\n\", (long long)({value}))")
        }
        Ty::Sized(IntKind::Char) => format!("ostrin_print_char({value})"),
        Ty::Sized(_) => format!("printf(\"%llu\\n\", (unsigned long long)({value}))"),
        Ty::Bool => format!("printf(\"%s\\n\", (({value}) ? \"true\" : \"false\"))"),
        Ty::String => format!("printf(\"%s\\n\", {value})"),
        Ty::Quantity(_) => format!("ostrin_print_qty({value})"),
        Ty::TemperaturePoint => format!("ostrin_print_temperature_point({value})"),
        _ => return Err(()),
    })
}

fn parse_int_result_code(receiver: &str) -> String {
    "({ Result_Int_String __ostrin_result; memset(&__ostrin_result, 0, sizeof __ostrin_result); const char* __ostrin_text = "
        .to_string()
        + receiver
        + "; if (*__ostrin_text == 0) { __ostrin_result.error = \"cannot parse integer from empty string\"; } else if (*__ostrin_text == ' ' || (*__ostrin_text >= 9 && *__ostrin_text <= 13)) { __ostrin_result.error = \"invalid digit found in string\"; } else { char* __ostrin_end; errno = 0; long long __ostrin_value = strtoll(__ostrin_text, &__ostrin_end, 10); if (errno == ERANGE) { __ostrin_result.error = __ostrin_value < 0 ? \"number too small to fit in target type\" : \"number too large to fit in target type\"; } else if (*__ostrin_end != 0 || __ostrin_end == __ostrin_text) { __ostrin_result.error = \"invalid digit found in string\"; } else { __ostrin_result.ok = true; __ostrin_result.value = (int64_t)__ostrin_value; } } __ostrin_result; })"
}

fn parse_float_result_code(receiver: &str) -> String {
    "({ Result_Float_String __ostrin_result; memset(&__ostrin_result, 0, sizeof __ostrin_result); const char* __ostrin_text = "
        .to_string()
        + receiver
        + "; int __ostrin_check = ostrin_s_float_check(__ostrin_text); if (__ostrin_check == 1) { __ostrin_result.error = \"cannot parse float from empty string\"; } else if (__ostrin_check == 2) { __ostrin_result.error = \"invalid float literal\"; } else { __ostrin_result.ok = true; __ostrin_result.value = strtod(__ostrin_text, NULL); } __ostrin_result; })"
}

fn codepoint_result_code(receiver: &str) -> String {
    "({ Result_Int_String __ostrin_result; memset(&__ostrin_result, 0, sizeof __ostrin_result); const char* __ostrin_text = "
        .to_string()
        + receiver
        + "; int64_t __ostrin_point = ostrin_s_codepoint(__ostrin_text); if (__ostrin_point < 0) { __ostrin_result.error = \"codepoint expects exactly one character\"; } else { __ostrin_result.ok = true; __ostrin_result.value = __ostrin_point; } __ostrin_result; })"
}

fn read_file_result_code(path: &str) -> String {
    format!(
        "({{ OstrinFileOutcome __ostrin_outcome = ostrin_file_read_cancelable({path}); Result_String_String __ostrin_result; memset(&__ostrin_result, 0, sizeof __ostrin_result); if (__ostrin_outcome.ok) {{ __ostrin_result.ok = true; __ostrin_result.value = ostrin_s_dup(__ostrin_outcome.value, strlen(__ostrin_outcome.value)); }} else {{ __ostrin_result.error = ostrin_s_dup(__ostrin_outcome.error, strlen(__ostrin_outcome.error)); }} ostrin_file_outcome_dispose(&__ostrin_outcome); __ostrin_result; }})",
        path = path
    )
}

fn write_file_result_code(path: &str, text: &str) -> String {
    format!(
        "({{ OstrinFileOutcome __ostrin_outcome = ostrin_file_write_cancelable({path}, {text}); Result_Void_String __ostrin_result; memset(&__ostrin_result, 0, sizeof __ostrin_result); if (__ostrin_outcome.ok) {{ __ostrin_result.ok = true; }} else {{ __ostrin_result.error = ostrin_s_dup(__ostrin_outcome.error, strlen(__ostrin_outcome.error)); }} ostrin_file_outcome_dispose(&__ostrin_outcome); __ostrin_result; }})",
        path = path,
        text = text
    )
}

fn format_float_result_code(value: &str, digits: &str) -> String {
    format!(
        "({{ Result_String_String __ostrin_result; memset(&__ostrin_result, 0, sizeof __ostrin_result); if (({digits}) < 0 || ({digits}) > 18) {{ __ostrin_result.error = \"float precision must be between 0 and 18\"; }} else {{ __ostrin_result.ok = true; __ostrin_result.value = ostrin_float_format((double)({value}), (int64_t)({digits})); }} __ostrin_result; }})"
    )
}

/// Emits the closure-backed list combinators that HIR previously expanded
/// inline.  Keeping the loop in the IR emitter lets the closure body stay on
/// the same typed CFG path while the generated list helpers retain elements
/// using their normal ownership contract.
fn list_combinator_call(
    method: &str,
    receiver: &str,
    receiver_ty: &Ty,
    args: &[ValueId],
    ty: &Ty,
    dst: ValueId,
    values: &Values,
    records: &RecordFields,
) -> Bail<String> {
    let Ty::List(element) = receiver_ty else {
        return Err(());
    };
    if args.is_empty() {
        return Err(());
    }
    let list_name = format!("List_{}", mangle_option_payload(element, records));
    let list_c = c_type(receiver_ty, records)?;
    let closure_value = if method == "fold" {
        *args.last().ok_or(())?
    } else {
        args[0]
    };
    let Ty::Fn(params, ret) = value_ty(values, closure_value)? else {
        return Err(());
    };
    if !supported(&ret, records) {
        return Err(());
    }
    let closure_code = value_code(values, closure_value)?;
    let closure_name = format!("__ir_list_{dst}_closure");
    let fn_type = closure_fn_type(&params, &ret, records)?;
    let call = |arguments: String| {
        format!(
            "(({}){closure_name}.fn)({closure_name}.env{arguments})",
            fn_type
        )
    };
    let index = format!("__ir_list_{dst}_index");
    let closure_decl = format!("OstrinClosure {closure_name} = {closure_code};");
    let loop_head = format!("for (int64_t {index} = 0; {index} < {receiver}->length; {index}++)");

    match method {
        "map" => {
            if args.len() != 1 || params.as_slice() != [(*element.clone())] || *ty == Ty::Void {
                return Err(());
            }
            let Ty::List(out_element) = ty else {
                return Err(());
            };
            if *ret != **out_element || !list_supported(out_element, records) {
                return Err(());
            }
            let out_name = format!("List_{}", mangle_option_payload(out_element, records));
            let out_ty = Ty::List(out_element.clone());
            let out_c = c_type(&out_ty, records)?;
            let out_elem_c = c_type(out_element, records)?;
            let out = format!("__ir_list_{dst}_out");
            let item = format!("__ir_list_{dst}_item");
            let release = release_payload(&item, out_element, records)
                .map(|code| format!("{code};"))
                .unwrap_or_default();
            let item_call = call(format!(", {receiver}->items[{index}]"));
            Ok(format!(
                "({{ {closure_decl} {out_c} {out} = {out_name}_new_from_array(NULL, 0); {loop_head} {{ {out_elem_c} {item} = {item_call}; {out_name}_push({out}, {item}); {release} }} {out}; }})"
            ))
        }
        "filter" => {
            if args.len() != 1
                || params.as_slice() != [(*element.clone())]
                || *ret != Ty::Bool
                || *ty != *receiver_ty
            {
                return Err(());
            }
            let out = format!("__ir_list_{dst}_out");
            let predicate = call(format!(", {receiver}->items[{index}]"));
            Ok(format!(
                "({{ {closure_decl} {list_c} {out} = {list_name}_new_from_array(NULL, 0); {loop_head} {{ if ({predicate}) {list_name}_push({out}, {receiver}->items[{index}]); }} {out}; }})"
            ))
        }
        "fold" => {
            if args.len() != 2
                || params.len() != 2
                || params[1] != **element
                || params[0] != value_ty(values, args[0])?
                || *ret != *ty
            {
                return Err(());
            }
            let acc_ty = value_ty(values, args[0])?;
            if acc_ty != *ty || !supported(&acc_ty, records) {
                return Err(());
            }
            let acc_c = c_type(&acc_ty, records)?;
            let acc = format!("__ir_list_{dst}_acc");
            let next = format!("__ir_list_{dst}_next");
            let initial = value_code(values, args[0])?;
            let retain_initial = retain_payload(&acc, &acc_ty, records)
                .map(|code| format!("{code};"))
                .unwrap_or_default();
            let release_acc = release_payload(&acc, &acc_ty, records)
                .map(|code| format!("{code};"))
                .unwrap_or_default();
            let folded = call(format!(", {acc}, {receiver}->items[{index}]"));
            Ok(format!(
                "({{ {closure_decl} {acc_c} {acc} = {initial}; {retain_initial} {loop_head} {{ {acc_c} {next} = {folded}; {release_acc} {acc} = {next}; }} {acc}; }})"
            ))
        }
        "any" | "all" => {
            if args.len() != 1
                || params.as_slice() != [(*element.clone())]
                || *ret != Ty::Bool
                || *ty != Ty::Bool
            {
                return Err(());
            }
            let result = format!("__ir_list_{dst}_result");
            let initial = if method == "any" { "false" } else { "true" };
            let wanted = if method == "any" { "true" } else { "false" };
            let predicate = call(format!(", {receiver}->items[{index}]"));
            let test = if method == "any" {
                predicate.clone()
            } else {
                format!("!({predicate})")
            };
            Ok(format!(
                "({{ {closure_decl} bool {result} = {initial}; {loop_head} {{ if ({test}) {{ {result} = {wanted}; break; }} }} {result}; }})"
            ))
        }
        "find" => {
            if args.len() != 1 || params.as_slice() != [(*element.clone())] || *ret != Ty::Bool {
                return Err(());
            }
            let expected = Ty::Applied("Option".to_string(), vec![(*element.clone())]);
            if *ty != expected || !option_supported(element, records) {
                return Err(());
            }
            let option_c = c_type(ty, records)?;
            let found = format!("__ir_list_{dst}_found");
            let predicate = call(format!(", {receiver}->items[{index}]"));
            let retain = retain_payload(&format!("{found}.value"), element, records)
                .map(|code| format!("{code};"))
                .unwrap_or_default();
            Ok(format!(
                "({{ {closure_decl} {option_c} {found}; memset(&{found}, 0, sizeof {found}); {loop_head} {{ if ({predicate}) {{ {found}.has = true; {found}.value = {receiver}->items[{index}]; {retain} break; }} }} {found}; }})"
            ))
        }
        _ => Err(()),
    }
}

/// The `Phi`s of a block take their values at the same time. When one of them reads another that comes before it, as in
/// `y = x; x = next` inside a loop, assigning them in turn would give it the new value, so they are emitted together, edge
/// by edge, with the old values saved first. Returns how many instructions were emitted: 0 when the order does not matter.
fn emit_parallel_phis(
    instructions: &[IrInstr],
    values: &Values,
    records: &RecordFields,
    out: &mut String,
) -> Bail<usize> {
    let phis: Vec<(usize, &ValueId, &Vec<(crate::ir::BlockId, ValueId)>, &Ty)> = instructions
        .iter()
        .enumerate()
        .filter_map(|(at, instruction)| match instruction {
            IrInstr::Phi { dst, incoming, ty } => Some((at, dst, incoming, ty)),
            _ => None,
        })
        .collect();
    let read_later = |index: usize, edge: Option<crate::ir::BlockId>| {
        phis[index + 1..].iter().any(|(_, _, incoming, _)| {
            incoming.iter().any(|(predecessor, value)| {
                value == phis[index].1 && edge.is_none_or(|edge| edge == *predecessor)
            })
        })
    };
    if !(0..phis.len()).any(|index| read_later(index, None)) {
        return Ok(0);
    }
    // Anything between the phis, or phis with other edges, is left to the next emitter.
    let edges: Vec<crate::ir::BlockId> = phis[0].2.iter().map(|(edge, _)| *edge).collect();
    for (index, (at, _, incoming, ty)) in phis.iter().enumerate() {
        if index != *at
            || !supported(ty, records)
            || **ty == Ty::Void
            || incoming.len() != edges.len()
        {
            return Err(());
        }
    }
    for (position, edge) in edges.iter().enumerate() {
        let keyword = if position == 0 { "if" } else { "else if" };
        out.push_str(&format!("    {keyword} (__ostrin_ir_pred == {edge}) {{"));
        for (index, (_, dst, _, ty)) in phis.iter().enumerate() {
            if read_later(index, Some(*edge)) {
                let name = value_name(**dst);
                out.push_str(&format!(" {} {name}_old = {name};", c_type(ty, records)?));
            }
        }
        for (index, (_, dst, incoming, ty)) in phis.iter().enumerate() {
            let (_, value) = incoming.iter().find(|(from, _)| from == edge).ok_or(())?;
            if value_ty(values, *value)? != **ty {
                return Err(());
            }
            let saved = phis[..index]
                .iter()
                .any(|(_, earlier, _, _)| *earlier == value);
            let code = if saved {
                format!("{}_old", value_name(*value))
            } else {
                value_code(values, *value)?
            };
            out.push_str(&format!(" {} = {code};", value_name(**dst)));
        }
        out.push_str(" }\n");
    }
    out.push_str("    else { abort(); }\n");
    Ok(phis.len())
}

fn emit_instruction(
    instruction: &IrInstr,
    values: &Values,
    owner: &str,
    known_functions: &FunctionNames,
    methods: &MethodNames,
    records: &RecordFields,
    variants: &VariantFields,
    dyn_methods: &DynTraitMethods,
    dyn_implementations: &DynImplementations,
    spawn_helpers: &SpawnHelpers,
    closure_helpers: &ClosureHelpers,
    helper: &mut HelperGenerator<'_>,
    out: &mut String,
) -> Bail<()> {
    match instruction {
        IrInstr::Param { dst, name, ty, .. } => {
            if !supported(ty, records) || *ty == Ty::Void {
                return Err(());
            }
            out.push_str(&format!("    {} = {name};\n", value_name(*dst)));
        }
        IrInstr::Global { dst, name, ty } => match ty {
            Ty::Applied(option_name, args)
                if name == "None"
                    && option_name == "Option"
                    && args.len() == 1
                    && option_supported(&args[0], records) =>
            {
                let c_name = format!("Option_{}", mangle_option_payload(&args[0], records));
                out.push_str(&format!(
                    "    {} = (({c_name}){{ .has = false }});\n",
                    value_name(*dst)
                ));
            }
            Ty::Fn(_, _) if known_functions.contains_key(name) => {
                let adapter = closure_adapter_name(owner, name);
                out.push_str(&format!(
                    "    {} = ((OstrinClosure){{ (void*){}, NULL }});\n",
                    value_name(*dst),
                    adapter
                ));
            }
            _ if enum_variant(ty, name, variants, records)
                .is_some_and(|variant| variant.fields.is_empty()) =>
            {
                let variant = enum_variant(ty, name, variants, records).ok_or(())?;
                let enum_name = enum_name(ty, records).ok_or(())?;
                out.push_str(&format!(
                    "    {} = (({enum_name}){{ .tag = {} }});\n",
                    value_name(*dst),
                    variant.tag
                ));
            }
            _ => return Err(()),
        },
        IrInstr::Const { dst, value, ty } => {
            if !scalar(ty) {
                return Err(());
            }
            if *ty != Ty::Void {
                out.push_str(&format!(
                    "    {} = {};\n",
                    value_name(*dst),
                    const_code(value, ty)?
                ));
            }
        }
        IrInstr::Move { dst, source, ty } => {
            if !supported(ty, records) || *ty == Ty::Void {
                return Err(());
            }
            out.push_str(&format!(
                "    {} = {};\n",
                value_name(*dst),
                value_code(values, *source)?
            ));
        }
        IrInstr::DynBox {
            dst,
            source,
            source_ty,
            ty,
        } => {
            let Ty::Dyn(trait_name) = ty else {
                return Err(());
            };
            let record = record_name(source_ty, records).ok_or(())?;
            if value_ty(values, *source)? != *source_ty
                || !dyn_implementations.contains(&(trait_name.clone(), record.clone()))
            {
                return Err(());
            }
            let source = value_code(values, *source)?;
            // The fat pointer owns an independent payload reference. Keep
            // data/vtable paired in one compound value and retain before the
            // source SSA value can be released by the ownership pass.
            out.push_str(&format!(
                "    ostrin_retain((void*){source}); {} = (({trait_name}_Dyn){{ .self = (void*){source}, .vtable = &{trait_name}__{record}__vtable }});\n",
                value_name(*dst)
            ));
        }
        IrInstr::StoreLocal { .. } => {}
        IrInstr::LocalGet { dst, slot, .. } => {
            out.push_str(&format!("    {} = __ir_s{slot};\n", value_name(*dst)));
        }
        IrInstr::LocalSet { slot, value, .. } => {
            out.push_str(&format!(
                "    __ir_s{slot} = {};\n",
                value_code(values, *value)?
            ));
        }
        IrInstr::Unary {
            dst,
            op,
            operand,
            ty,
        } => {
            if *op == UnaryOp::Not
                && matches!(array_element(ty), Some(Ty::Bool))
                && value_ty(values, *operand)? == *ty
                && array_supported(ty)
            {
                let array_c_name = array_name(ty, records).ok_or(())?;
                out.push_str(&format!(
                    "    {} = {array_c_name}_not({});\n",
                    value_name(*dst),
                    value_code(values, *operand)?
                ));
                return Ok(());
            }
            // Numeric arrays use the same element-wise negation kernel as the
            // legacy emitter. Keep this in IR alongside boolean `not` so an
            // expression such as `where(mask, values * 2, -values)` does not
            // force its whole containing function through the AST fallback.
            if *op == UnaryOp::Neg
                && matches!(array_element(ty), Some(Ty::Int | Ty::Float | Ty::Float32))
                && value_ty(values, *operand)? == *ty
                && array_supported(ty)
            {
                let array_c_name = array_name(ty, records).ok_or(())?;
                out.push_str(&format!(
                    "    {} = {array_c_name}_neg({});\n",
                    value_name(*dst),
                    value_code(values, *operand)?
                ));
                return Ok(());
            }
            if *op == UnaryOp::Neg
                && matches!(array_element(ty), Some(Ty::Quantity(_)))
                && value_ty(values, *operand)? == *ty
            {
                let operand_code = value_code(values, *operand)?;
                let result = format!(
                    "({{ Array_Float* __ostrin_qa_neg = {operand_code}; Array_Float* __ostrin_qa_result = Array_Float_neg(__ostrin_qa_neg); ostrin_qa_tag(__ostrin_qa_result, __ostrin_qa_neg->unit); __ostrin_qa_result; }})"
                );
                out.push_str(&format!("    {} = {result};\n", value_name(*dst)));
                return Ok(());
            }
            // `-x` on a user record calls its `neg` method (the same concrete symbol the AST emitter
            // uses), so unary minus on records no longer forces the whole function to the AST fallback.
            if *op == UnaryOp::Neg {
                if let Some(record) = record_name(ty, records) {
                    if value_ty(values, *operand)? == *ty {
                        if let Some(c_name) = methods.get(&(record, "neg".to_string())) {
                            out.push_str(&format!(
                                "    {} = {c_name}({});
",
                                value_name(*dst),
                                value_code(values, *operand)?
                            ));
                            return Ok(());
                        }
                    }
                }
            }
            if (!scalar(ty) && !quantity(ty)) || *ty == Ty::Void {
                return Err(());
            }
            let operand_ty = value_ty(values, *operand)?;
            if !scalar(&operand_ty) && !quantity(&operand_ty) {
                return Err(());
            }
            let code = unary_code(*op, &value_code(values, *operand)?, &operand_ty)?;
            out.push_str(&format!("    {} = {code};\n", value_name(*dst)));
        }
        IrInstr::Binary {
            dst,
            op,
            left,
            right,
            ty,
        } => {
            let left_ty = value_ty(values, *left)?;
            let right_ty = value_ty(values, *right)?;
            let left_array = array_element(&left_ty).cloned();
            let right_array = array_element(&right_ty).cloned();
            if left_array.is_some() || right_array.is_some() {
                if let Some(code) = quantity_array_binary_code(
                    *dst,
                    *op,
                    &value_code(values, *left)?,
                    &left_ty,
                    &value_code(values, *right)?,
                    &right_ty,
                    ty,
                )? {
                    out.push_str(&format!("    {} = {code};\n", value_name(*dst)));
                    return Ok(());
                }
                let left_is_array = left_array.is_some();
                let right_is_array = right_array.is_some();
                let arithmetic = match op {
                    BinOp::Add => Some(0),
                    BinOp::Sub => Some(1),
                    BinOp::Mul => Some(2),
                    BinOp::Div => Some(3),
                    BinOp::And => Some(4),
                    BinOp::Or => Some(5),
                    _ => None,
                };
                let comparison = match op {
                    BinOp::Eq => Some(0),
                    BinOp::NotEq => Some(1),
                    BinOp::Lt => Some(2),
                    BinOp::Gt => Some(3),
                    BinOp::LtEq => Some(4),
                    BinOp::GtEq => Some(5),
                    _ => None,
                };
                let (element, function, op_code, result_ty) =
                    match (left_array.clone(), right_array.clone()) {
                        (Some(element), Some(other)) if element == other => {
                            let Some(code) = arithmetic.or(comparison) else {
                                return Err(());
                            };
                            let result_ty = if comparison.is_some() {
                                Ty::Applied("Array".to_string(), vec![Ty::Bool])
                            } else {
                                Ty::Applied("Array".to_string(), vec![element.clone()])
                            };
                            (
                                element,
                                if comparison.is_some() { "cmp" } else { "binop" },
                                code,
                                result_ty,
                            )
                        }
                        (Some(element), None)
                            if scalar(&right_ty)
                                && array_scalar_compatible(&element, &right_ty) =>
                        {
                            let Some(code) = arithmetic.or(comparison) else {
                                return Err(());
                            };
                            let result_ty = if comparison.is_some() {
                                Ty::Applied("Array".to_string(), vec![Ty::Bool])
                            } else {
                                Ty::Applied("Array".to_string(), vec![element.clone()])
                            };
                            (
                                element,
                                if comparison.is_some() {
                                    "cmp_scalar"
                                } else {
                                    "scalar"
                                },
                                code,
                                result_ty,
                            )
                        }
                        (None, Some(element))
                            if scalar(&left_ty) && array_scalar_compatible(&element, &left_ty) =>
                        {
                            let Some(code) = arithmetic.or(comparison) else {
                                return Err(());
                            };
                            let result_ty = if comparison.is_some() {
                                Ty::Applied("Array".to_string(), vec![Ty::Bool])
                            } else {
                                Ty::Applied("Array".to_string(), vec![element.clone()])
                            };
                            (
                                element,
                                if comparison.is_some() {
                                    "cmp_scalar"
                                } else {
                                    "scalar"
                                },
                                code,
                                result_ty,
                            )
                        }
                        _ => return Err(()),
                    };
                if *ty != result_ty
                    || !array_operator_supported(&Ty::Applied(
                        "Array".to_string(),
                        vec![element.clone()],
                    ))
                {
                    return Err(());
                }
                let array_ty = Ty::Applied("Array".to_string(), vec![element.clone()]);
                let array_c_name = array_name(&array_ty, records).ok_or(())?;
                let left_code = value_code(values, *left)?;
                let right_code = value_code(values, *right)?;
                let code = match function {
                    "binop" | "cmp" if left_is_array && right_is_array => {
                        format!("{array_c_name}_{function}({left_code}, {right_code}, {op_code})")
                    }
                    "scalar" | "cmp_scalar" if left_is_array => format!(
                        "{array_c_name}_{function}({left_code}, {right_code}, {op_code}, 0)"
                    ),
                    "scalar" | "cmp_scalar" => format!(
                        "{array_c_name}_{function}({right_code}, {left_code}, {op_code}, 1)"
                    ),
                    _ => return Err(()),
                };
                out.push_str(&format!("    {} = {code};\n", value_name(*dst)));
                return Ok(());
            }
            // Reflected scalar operators (a Float or Int on the left) use the same concrete method symbols
            // as the AST/HIR emitters. The receiver stays on the right and
            // the scalar argument stays second, preserving the method ABI for
            // expressions such as `2.0 - z` (`z.rsub(2.0)`).
            if let Some(record) = record_name(&right_ty, records) {
                let method = match op {
                    BinOp::Add => Some("radd"),
                    BinOp::Sub => Some("rsub"),
                    BinOp::Mul => Some("rmul"),
                    BinOp::Div => Some("rdiv"),
                    _ => None,
                };
                if let Some(method) = method {
                    if let Some(c_name) = methods.get(&(record, method.to_string())) {
                        if (left_ty == Ty::Float || left_ty == Ty::Int) && *ty == right_ty {
                            let call = format!(
                                "{c_name}({}, {})",
                                value_code(values, *right)?,
                                value_code(values, *left)?
                            );
                            out.push_str(&format!("    {} = {call};\n", value_name(*dst)));
                            return Ok(());
                        }
                    }
                }
            }
            // User-defined record operators use the same concrete method
            // symbols as the AST/HIR emitters. Keep the IR path in lockstep
            // for closed record operands (for example `Complex * Complex`).
            if let (Some(record), Some(other_record)) = (
                record_name(&left_ty, records),
                record_name(&right_ty, records),
            ) {
                if record == other_record {
                    let method = match op {
                        BinOp::Add => Some("add"),
                        BinOp::Sub => Some("sub"),
                        BinOp::Mul => Some("mul"),
                        BinOp::Div => Some("div"),
                        BinOp::Eq | BinOp::NotEq => Some("equals"),
                        _ => None,
                    };
                    if let Some(method) = method {
                        if let Some(c_name) = methods.get(&(record.clone(), method.to_string())) {
                            let result_is_bool = matches!(op, BinOp::Eq | BinOp::NotEq);
                            if (result_is_bool && *ty != Ty::Bool)
                                || (!result_is_bool && *ty != left_ty)
                            {
                                return Err(());
                            }
                            let call = format!(
                                "{c_name}({}, {})",
                                value_code(values, *left)?,
                                value_code(values, *right)?
                            );
                            let code = if *op == BinOp::NotEq {
                                format!("(!({call}))")
                            } else {
                                call
                            };
                            out.push_str(&format!("    {} = {code};\n", value_name(*dst)));
                            return Ok(());
                        }
                    }
                    if matches!(op, BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq) {
                        if let Some(c_name) = methods.get(&(record, "compare".to_string())) {
                            if *ty != Ty::Bool {
                                return Err(());
                            }
                            let call = format!(
                                "{c_name}({}, {})",
                                value_code(values, *left)?,
                                value_code(values, *right)?
                            );
                            let test = match op {
                                BinOp::Lt => "== 0",
                                BinOp::Gt => "== 2",
                                BinOp::LtEq => "!= 2",
                                BinOp::GtEq => "!= 0",
                                _ => unreachable!(),
                            };
                            out.push_str(&format!(
                                "    {} = (({call}).tag {test});\n",
                                value_name(*dst)
                            ));
                            return Ok(());
                        }
                    }
                }
            }
            if (!scalar(ty) && !quantity(ty) && *ty != Ty::TemperaturePoint) || *ty == Ty::Void {
                return Err(());
            }
            let structural_equality = matches!(op, BinOp::Eq | BinOp::NotEq)
                && left_ty == right_ty
                && supported(&left_ty, records);
            let structural_ordering =
                matches!(op, BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq)
                    && left_ty == right_ty
                    && supported(&left_ty, records);
            if (!scalar(&left_ty) && !quantity(&left_ty) && left_ty != Ty::TemperaturePoint
                || !scalar(&right_ty) && !quantity(&right_ty) && right_ty != Ty::TemperaturePoint)
                && !structural_equality
                && !structural_ordering
            {
                return Err(());
            }
            let code = binary_code(
                *op,
                &value_code(values, *left)?,
                &left_ty,
                &value_code(values, *right)?,
                &right_ty,
                ty,
                helper,
            )?;
            out.push_str(&format!("    {} = {code};\n", value_name(*dst)));
        }
        IrInstr::TryCheck { dst, value } => {
            let Ty::Applied(name, args) = value_ty(values, *value)? else {
                return Err(());
            };
            let source = value_code(values, *value)?;
            let check = match (name.as_str(), args.as_slice()) {
                ("Option", [inner]) if option_supported(inner, records) => {
                    format!("({source}).has")
                }
                ("Result", [ok, err]) if result_supported(ok, err, records) => {
                    format!("({source}).ok")
                }
                _ => return Err(()),
            };
            out.push_str(&format!("    {} = {check};\n", value_name(*dst)));
        }
        IrInstr::TryValue { dst, value, ty } => {
            let Ty::Applied(name, args) = value_ty(values, *value)? else {
                return Err(());
            };
            let inner = match (name.as_str(), args.as_slice()) {
                ("Option", [inner]) if option_supported(inner, records) => inner,
                ("Result", [ok, err]) if result_supported(ok, err, records) => ok,
                _ => return Err(()),
            };
            if *ty != *inner || !supported(ty, records) {
                return Err(());
            }
            out.push_str(&format!(
                "    {} = ({}).value;\n",
                value_name(*dst),
                value_code(values, *value)?
            ));
        }
        IrInstr::TryError { dst, value, ty } => {
            let Ty::Applied(source_name, source_args) = value_ty(values, *value)? else {
                return Err(());
            };
            let source = value_code(values, *value)?;
            match ty {
                Ty::Applied(name, args) if name == "Option" && args.len() == 1 => {
                    if source_name != "Option"
                        || source_args.len() != 1
                        || !option_supported(&args[0], records)
                    {
                        return Err(());
                    }
                    let option_name =
                        format!("Option_{}", mangle_option_payload(&args[0], records));
                    out.push_str(&format!(
                        "    {} = (({option_name}){{ .has = false }});\n",
                        value_name(*dst)
                    ));
                }
                Ty::Applied(name, args) if name == "Result" && args.len() == 2 => {
                    if source_name != "Result"
                        || source_args.len() != 2
                        || source_args[1] != args[1]
                        || !result_supported(&args[0], &args[1], records)
                    {
                        return Err(());
                    }
                    let result_name = format!(
                        "Result_{}_{}",
                        mangle_result_payload(&args[0], records),
                        mangle_result_payload(&args[1], records)
                    );
                    out.push_str(&format!(
                        "    {} = (({result_name}){{ .ok = false, .error = ({}).error }});\n",
                        value_name(*dst),
                        source
                    ));
                    if let Some(retain) =
                        retain_payload(&format!("({source}).error"), &args[1], records)
                    {
                        out.push_str(&format!("    {retain};\n"));
                    }
                }
                _ => return Err(()),
            }
        }
        IrInstr::TryErrorValue { dst, value, ty } => {
            let Ty::Applied(name, args) = value_ty(values, *value)? else {
                return Err(());
            };
            if name != "Result"
                || args.len() != 2
                || *ty != args[1]
                || !result_supported(&args[0], &args[1], records)
            {
                return Err(());
            }
            out.push_str(&format!(
                "    {} = ({}).error;\n",
                value_name(*dst),
                value_code(values, *value)?
            ));
        }
        IrInstr::Aggregate {
            dst,
            kind,
            fields,
            field_names,
            ty,
        } => match ty {
            Ty::Named(_) | Ty::Applied(_, _) => {
                let Some(name) = record_name(ty, records) else {
                    return Err(());
                };
                let base_name = name
                    .split_once("__")
                    .map_or(name.as_str(), |(base, _)| base);
                let expected_kind = format!("record<{base_name}>");
                let Some(declared_fields) = records.get(&name) else {
                    return Err(());
                };
                if kind != &expected_kind
                    || fields.len() != field_names.len()
                    || fields.len() != declared_fields.len()
                    || field_names
                        .iter()
                        .any(|field| !declared_fields.contains(field))
                    || field_names.iter().collect::<HashSet<_>>().len() != field_names.len()
                {
                    return Err(());
                }
                for value in fields {
                    if !supported(&value_ty(values, *value)?, records) {
                        return Err(());
                    }
                }
                let code = value_name(*dst);
                out.push_str(&format!(
                    "    {code} = ({name}*)ostrin_calloc_with_drop(1, sizeof({name}), (void (*)(void*))(ostrin_drop_{name}));\n"
                ));
                out.push_str(&format!(
                    "    if (!{code}) {{ fprintf(stderr, \"ostrin: out of memory\\n\"); exit(1); }}\n"
                ));
                for (field, value) in field_names.iter().zip(fields) {
                    out.push_str(&format!(
                        "    {code}->{field} = {};\n",
                        value_code(values, *value)?
                    ));
                }
            }
            Ty::List(element) => {
                if !list_supported(element, records)
                    || (kind != "collection" && !kind.starts_with("empty_"))
                {
                    return Err(());
                }
                let element_c = c_type(element, records)?;
                let list_name = format!("List_{}", mangle_option_payload(element, records));
                let values = fields
                    .iter()
                    .map(|value| {
                        if value_ty(values, *value)? != **element {
                            return Err(());
                        }
                        value_code(values, *value)
                    })
                    .collect::<Bail<Vec<_>>>()?;
                let source = if values.is_empty() {
                    "NULL".to_string()
                } else {
                    format!("({element_c}[]){{ {} }}", values.join(", "))
                };
                out.push_str(&format!(
                    "    {} = {list_name}_new_from_array({source}, {});\n",
                    value_name(*dst),
                    values.len()
                ));
            }
            Ty::Set(element) => {
                if !set_supported(element, records)
                    || (kind != "collection" && !kind.starts_with("empty_"))
                {
                    return Err(());
                }
                let set_name = format!("Set_{}", mangle_record_type(element, records));
                out.push_str(&format!("    {} = {set_name}_new();\n", value_name(*dst)));
                for value in fields {
                    if value_ty(values, *value)? != **element {
                        return Err(());
                    }
                    out.push_str(&format!(
                        "    {set_name}_add({}, {});\n",
                        value_name(*dst),
                        value_code(values, *value)?
                    ));
                }
            }
            Ty::Map(key, value) => {
                if !map_supported(key, value, records)
                    || (kind != "map" && !kind.starts_with("empty_"))
                    || fields.len() % 2 != 0
                {
                    return Err(());
                }
                let map_name = format!(
                    "Map_{}_{}",
                    mangle_record_type(key, records),
                    mangle_record_type(value, records)
                );
                out.push_str(&format!("    {} = {map_name}_new();\n", value_name(*dst)));
                for pair in fields.chunks_exact(2) {
                    if value_ty(values, pair[0])? != **key || value_ty(values, pair[1])? != **value
                    {
                        return Err(());
                    }
                    out.push_str(&format!(
                        "    {map_name}_set({}, {}, {});\n",
                        value_name(*dst),
                        value_code(values, pair[0])?,
                        value_code(values, pair[1])?
                    ));
                }
            }
            _ => return Err(()),
        },
        IrInstr::Field {
            dst,
            object,
            field,
            ty,
        } => {
            let object_ty = value_ty(values, *object)?;
            let Some(record) = record_name(&object_ty, records) else {
                return Err(());
            };
            if !records.contains_key(&record) || !supported(ty, records) {
                return Err(());
            }
            out.push_str(&format!(
                "    {} = ({})->{};\n",
                value_name(*dst),
                value_code(values, *object)?,
                field
            ));
        }
        IrInstr::FieldStore {
            object,
            field,
            value,
        } => {
            let object_ty = value_ty(values, *object)?;
            let Some(record) = record_name(&object_ty, records) else {
                return Err(());
            };
            let value_ty = value_ty(values, *value)?;
            if !records
                .get(&record)
                .is_some_and(|fields| fields.iter().any(|name| name == field))
                || !supported(&value_ty, records)
            {
                return Err(());
            }
            let object_code = value_code(values, *object)?;
            let value_code = value_code(values, *value)?;
            let field_access = format!("({object_code})->{field}");
            // Record fields own their managed payloads. Retain the incoming
            // value before releasing the old field so self-assignment and
            // aliases remain valid while the destructor-visible field changes.
            if let Some(retain) = retain_payload(&value_code, &value_ty, records) {
                out.push_str(&format!("    {retain};\n"));
            }
            if let Some(release) = release_payload(&field_access, &value_ty, records) {
                out.push_str(&format!("    {release};\n"));
            }
            out.push_str(&format!(
                "    ({})->{} = {};\n",
                object_code, field, value_code
            ));
        }
        IrInstr::Index {
            dst,
            object,
            index,
            ty,
        } => {
            let object_ty = value_ty(values, *object)?;
            let index_code = value_code(values, *index)?;
            let object_code = value_code(values, *object)?;
            match object_ty {
                Ty::List(element)
                    if list_supported(&element, records)
                        && value_ty(values, *index)? == Ty::Int
                        && *ty == *element =>
                {
                    let list_name = format!("List_{}", mangle_option_payload(&element, records));
                    out.push_str(&format!(
                        "    {} = {list_name}_get({object_code}, {index_code});\n",
                        value_name(*dst)
                    ));
                }
                Ty::Applied(name, args)
                    if name == "Array"
                        && args.len() == 1
                        && array_supported(&Ty::Applied(name.clone(), args.clone()))
                        && *ty == Ty::Applied(name.clone(), args.clone())
                        && matches!(value_ty(values, *index)?, Ty::Applied(mask_name, mask_args) if mask_name == "Array" && mask_args.as_slice() == [Ty::Bool]) =>
                {
                    let array_c_name =
                        array_name(&Ty::Applied(name, args.clone()), records).ok_or(())?;
                    let code = if matches!(args[0], Ty::Quantity(_)) {
                        // Quantity arrays use the Array_Float backing but keep
                        // one shared unit label on the array header.  The
                        // mask kernel returns a fresh untagged array, so
                        // retain the source label for the result before the
                        // source value can be released by the IR ownership
                        // pass.
                        format!(
                            "ostrin_qa_tag({array_c_name}_mask({object_code}, {index_code}), ({object_code})->unit)"
                        )
                    } else {
                        format!("{array_c_name}_mask({object_code}, {index_code})")
                    };
                    out.push_str(&format!("    {} = {code};\n", value_name(*dst)));
                }
                Ty::Applied(name, args)
                    if name == "Array"
                        && args.len() == 1
                        && array_supported(&Ty::Applied(name.clone(), args.clone()))
                        && value_ty(values, *index)? == Ty::Int
                        && *ty == args[0] =>
                {
                    let array_c_name =
                        array_name(&Ty::Applied(name, args.clone()), records).ok_or(())?;
                    let code = if quantity(&args[0]) {
                        format!(
                            "ostrin_qty_from_borrowed({array_c_name}_index1({object_code}, {index_code}), {object_code}->unit)"
                        )
                    } else {
                        format!("{array_c_name}_index1({object_code}, {index_code})")
                    };
                    out.push_str(&format!("    {} = {code};\n", value_name(*dst),));
                }
                _ => return Err(()),
            }
        }
        IrInstr::DynCall {
            dst,
            trait_name,
            method,
            receiver,
            args,
            ty,
        } => {
            let expected_receiver = Ty::Dyn(trait_name.clone());
            if value_ty(values, *receiver)? != expected_receiver {
                return Err(());
            }
            let (param_types, return_type) = dyn_methods
                .get(&(trait_name.clone(), method.clone()))
                .ok_or(())?;
            if *ty == Ty::Void && dst.is_some()
                || *ty != Ty::Void && dst.is_none()
                || args.len() != param_types.len()
                || c_type(ty, records)? != *return_type
            {
                return Err(());
            }
            let mut call_args = vec![format!("{}.self", value_code(values, *receiver)?)];
            for (arg, param_ty) in args.iter().zip(param_types) {
                let arg_ty = value_ty(values, *arg)?;
                if c_type(&arg_ty, records)? != *param_ty {
                    return Err(());
                }
                call_args.push(value_code(values, *arg)?);
            }
            let call = format!(
                "({}).vtable->{method}({})",
                value_code(values, *receiver)?,
                call_args.join(", ")
            );
            if let Some(dst) = dst {
                out.push_str(&format!("    {} = {call};\n", value_name(*dst)));
            } else {
                out.push_str(&format!("    {call};\n"));
            }
        }
        IrInstr::MethodCall {
            dst,
            method,
            receiver,
            args,
            ty,
        } => {
            let receiver_ty = value_ty(values, *receiver)?;
            let receiver = value_code(values, *receiver)?;
            let own = crate::hir_c::own_type_key(&receiver_ty, || c_type(&receiver_ty, records))
                .and_then(|key| methods.get(&(key, method.clone())));
            let call = match receiver_ty {
                _ if own.is_some() => {
                    if !supported(&receiver_ty, records)
                        || *ty != Ty::Void && !supported(ty, records)
                    {
                        return Err(());
                    }
                    let mut call_args = vec![receiver.clone()];
                    for arg in args {
                        if !supported(&value_ty(values, *arg)?, records) {
                            return Err(());
                        }
                        call_args.push(value_code(values, *arg)?);
                    }
                    format!("{}({})", own.ok_or(())?, call_args.join(", "))
                }
                // `"${name}"` asks a text for its text: it is the same one, with a reference for the result.
                Ty::String if method == "to_string" && args.is_empty() && *ty == Ty::String => {
                    format!(
                        "({{ const char* __same = {receiver}; ostrin_retain((void*)__same); __same; }})"
                    )
                }
                Ty::List(_) | Ty::Map(..) | Ty::Set(_) | Ty::Named(_) | Ty::Applied(..)
                    if method == "to_string"
                        && args.is_empty()
                        && *ty == Ty::String
                        && supported(&receiver_ty, records) =>
                {
                    helper(HelperRequest::Show, &receiver, "", &receiver_ty).ok_or(())?
                }
                Ty::Quantity(dimension) => {
                    if method == "to_string" && args.is_empty() && *ty == Ty::String {
                        // Keep scalar quantity formatting on the same native
                        // runtime helper used by the legacy emitter. The
                        // dimension remains part of the checker type, while
                        // the unit label is carried by the Qty value.
                        format!("ostrin_qty_to_string({receiver})")
                    } else if method == "value" && args.is_empty() && *ty == Ty::Float {
                        format!("({receiver}).v")
                    } else if method == "unit_scale" && args.is_empty() && *ty == Ty::Float {
                        format!("ostrin_unit_expr_factor(({receiver}).u)")
                    } else if method == "dimension_key" && args.is_empty() && *ty == Ty::String {
                        crate::codegen::c_string_literal(&dim_to_string(&dimension))
                    } else {
                        let key = mangle_quantity_type(&dimension);
                        let c_name = methods.get(&(key, method.clone())).ok_or(())?;
                        if !supported(ty, records) {
                            return Err(());
                        }
                        let mut call_args = Vec::with_capacity(args.len() + 1);
                        call_args.push(receiver.clone());
                        for arg in args {
                            if !supported(&value_ty(values, *arg)?, records) {
                                return Err(());
                            }
                            call_args.push(value_code(values, *arg)?);
                        }
                        format!("{c_name}({})", call_args.join(", "))
                    }
                }
                Ty::Int => match (method.as_str(), args.as_slice(), ty) {
                    ("to_string", [], Ty::String) => {
                        format!("ostrin_int_to_string({receiver})")
                    }
                    _ => return Err(()),
                },
                Ty::Float => match (method.as_str(), args.as_slice(), ty) {
                    ("to_string", [], Ty::String) => {
                        format!("ostrin_float_to_string({receiver})")
                    }
                    _ => return Err(()),
                },
                Ty::Float32 => match (method.as_str(), args.as_slice(), ty) {
                    ("to_string", [], Ty::String) => {
                        format!("ostrin_single_to_string({receiver})")
                    }
                    _ => return Err(()),
                },
                Ty::Bool => match (method.as_str(), args.as_slice(), ty) {
                    ("to_string", [], Ty::String) => {
                        format!("(({receiver}) ? \"true\" : \"false\")")
                    }
                    _ => return Err(()),
                },
                Ty::Sized(kind) if kind.is_signed() => {
                    match (method.as_str(), args.as_slice(), ty) {
                        ("to_string", [], Ty::String) => {
                            format!("ostrin_int_to_string({receiver})")
                        }
                        _ => return Err(()),
                    }
                }
                Ty::Sized(kind) => match (method.as_str(), args.as_slice(), ty) {
                    ("to_string", [], Ty::String) if kind == IntKind::Char => {
                        format!("ostrin_char_to_string({receiver})")
                    }
                    ("to_string", [], Ty::String) => {
                        format!("ostrin_uint_to_string({receiver})")
                    }
                    _ => return Err(()),
                },
                Ty::Named(name) if name == "Rng" => {
                    let codes = args
                        .iter()
                        .map(|arg| value_code(values, *arg))
                        .collect::<Bail<Vec<_>>>()?;
                    match method.as_str() {
                        "next_float" if codes.is_empty() && *ty == Ty::Float => {
                            format!("ostrin_rng_float({receiver})")
                        }
                        "normal" if codes.is_empty() && *ty == Ty::Float => {
                            format!("ostrin_rng_normal({receiver})")
                        }
                        "next_int"
                            if codes.len() == 2
                                && value_ty(values, args[0])? == Ty::Int
                                && value_ty(values, args[1])? == Ty::Int
                                && *ty == Ty::Int =>
                        {
                            format!("ostrin_rng_int({receiver}, {}, {})", codes[0], codes[1])
                        }
                        "rand" | "randn"
                            if codes.len() == 1
                                && value_ty(values, args[0])? == Ty::List(Box::new(Ty::Int))
                                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float]) =>
                        {
                            format!("Array_Float_{method}({receiver}, {})", codes[0])
                        }
                        "randint"
                            if codes.len() == 3
                                && value_ty(values, args[0])? == Ty::Int
                                && value_ty(values, args[1])? == Ty::Int
                                && value_ty(values, args[2])? == Ty::List(Box::new(Ty::Int))
                                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Int]) =>
                        {
                            format!(
                                "Array_Int_randint({receiver}, {}, {}, {})",
                                codes[0], codes[1], codes[2]
                            )
                        }
                        "permutation"
                            if codes.len() == 1
                                && value_ty(values, args[0])? == Ty::Int
                                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Int]) =>
                        {
                            format!("Array_Int_permutation({receiver}, {})", codes[0])
                        }
                        _ => return Err(()),
                    }
                }
                Ty::Named(name) => {
                    let c_name = methods.get(&(name.clone(), method.clone())).ok_or(())?;
                    if !supported(ty, records) {
                        return Err(());
                    }
                    let mut call_args = Vec::with_capacity(args.len() + 1);
                    call_args.push(receiver.clone());
                    for arg in args {
                        if !supported(&value_ty(values, *arg)?, records) {
                            return Err(());
                        }
                        call_args.push(value_code(values, *arg)?);
                    }
                    format!("{c_name}({})", call_args.join(", "))
                }
                Ty::String => {
                    let codes = args
                        .iter()
                        .map(|arg| value_code(values, *arg))
                        .collect::<Bail<Vec<_>>>()?;
                    if method == "char_at"
                        && args.len() == 1
                        && value_ty(values, args[0])? == Ty::Int
                        && *ty == Ty::String
                    {
                        format!("ostrin_s_char_at({receiver}, {})", codes[0])
                    } else if method == "slice"
                        && args.len() == 2
                        && args.iter().all(|arg| value_ty(values, *arg) == Ok(Ty::Int))
                        && *ty == Ty::String
                    {
                        format!("ostrin_s_slice({receiver}, {}, {})", codes[0], codes[1])
                    } else if method == "codepoint"
                        && args.is_empty()
                        && *ty == Ty::Applied("Result".to_string(), vec![Ty::Int, Ty::String])
                    {
                        codepoint_result_code(&receiver)
                    } else {
                        let string_args = args
                            .iter()
                            .map(|arg| {
                                (value_ty(values, *arg) == Ok(Ty::String))
                                    .then(|| value_code(values, *arg))
                            })
                            .collect::<Option<Bail<Vec<_>>>>()
                            .ok_or(())??;
                        match (method.as_str(), string_args.as_slice(), ty) {
                        ("length", [], Ty::Int) => format!("ostrin_s_length({receiver})"),
                        ("is_empty", [], Ty::Bool) => format!("(*({receiver}) == 0)"),
                        ("trim", [], Ty::String) => format!("ostrin_s_trim({receiver})"),
                        ("to_upper", [], Ty::String) => format!("ostrin_s_upper({receiver})"),
                        ("to_lower", [], Ty::String) => format!("ostrin_s_lower({receiver})"),
                        ("contains", [pattern], Ty::Bool) => format!("(strstr({receiver}, {pattern}) != NULL)"),
                        ("starts_with", [pattern], Ty::Bool) => format!("ostrin_s_starts_with({receiver}, {pattern})"),
                        ("ends_with", [pattern], Ty::Bool) => format!("ostrin_s_ends_with({receiver}, {pattern})"),
                        ("replace", [from, to], Ty::String) => format!("ostrin_s_replace({receiver}, {from}, {to})"),
                        ("split", [separator], Ty::List(element)) if **element == Ty::String => format!(
                            "({{ int64_t __ostrin_split_count; const char** __ostrin_split_items = ostrin_s_split({receiver}, {separator}, &__ostrin_split_count); List_String* __ostrin_split_result = List_String_new_from_array(__ostrin_split_items, __ostrin_split_count); for (int64_t __ostrin_split_i = 0; __ostrin_split_i < __ostrin_split_count; __ostrin_split_i++) ostrin_release((void*)__ostrin_split_items[__ostrin_split_i]); ostrin_free((void*)__ostrin_split_items); __ostrin_split_result; }})"
                        ),
                        ("lines", [], Ty::List(element)) if **element == Ty::String => format!(
                            "({{ int64_t __ostrin_lines_count; const char** __ostrin_lines_items = ostrin_s_lines({receiver}, &__ostrin_lines_count); List_String* __ostrin_lines_result = List_String_new_from_array(__ostrin_lines_items, __ostrin_lines_count); for (int64_t __ostrin_lines_i = 0; __ostrin_lines_i < __ostrin_lines_count; __ostrin_lines_i++) ostrin_release((void*)__ostrin_lines_items[__ostrin_lines_i]); ostrin_free((void*)__ostrin_lines_items); __ostrin_lines_result; }})"
                        ),
                        ("chars", [], Ty::List(element))
                            if **element == Ty::Sized(IntKind::Char) =>
                        {
                            crate::codegen::chars_code(
                                "List_ostrin_Char",
                                &receiver,
                                ["__ostrin_count", "__ostrin_items", "__ostrin_chars"],
                            )
                        }
                        ("to_int", [], Ty::Applied(name, args))
                            if name == "Result" && args == &vec![Ty::Int, Ty::String] => parse_int_result_code(&receiver),
                        ("to_float", [], Ty::Applied(name, args))
                            if name == "Result" && args == &vec![Ty::Float, Ty::String] => parse_float_result_code(&receiver),
                        _ => return Err(()),
                    }
                    }
                }
                Ty::List(element) if list_supported(&element, records) => {
                    if matches!(
                        method.as_str(),
                        "map" | "filter" | "fold" | "any" | "all" | "find"
                    ) {
                        let dst = (*dst).ok_or(())?;
                        list_combinator_call(
                            method,
                            &receiver,
                            &Ty::List(element.clone()),
                            args,
                            ty,
                            dst,
                            values,
                            records,
                        )?
                    } else {
                        let list_name =
                            format!("List_{}", mangle_option_payload(&element, records));
                        match method.as_str() {
                            "length" | "count" if args.is_empty() && *ty == Ty::Int => {
                                format!("{list_name}_length({receiver})")
                            }
                            crate::ir::LIST_COPY if args.is_empty() => format!(
                                "{list_name}_new_from_array(({receiver})->items, ({receiver})->length)"
                            ),
                            "push"
                                if args.len() == 1
                                    && *ty == Ty::Void
                                    && value_ty(values, args[0])? == *element =>
                            {
                                format!(
                                    "{list_name}_push({receiver}, {})",
                                    value_code(values, args[0])?
                                )
                            }
                            "set"
                                if args.len() == 2
                                    && *ty == Ty::Void
                                    && value_ty(values, args[0])? == Ty::Int
                                    && value_ty(values, args[1])? == *element =>
                            {
                                format!(
                                    "{list_name}_set({receiver}, {}, {})",
                                    value_code(values, args[0])?,
                                    value_code(values, args[1])?
                                )
                            }
                            "remove_at"
                                if args.len() == 1
                                    && *ty == *element
                                    && value_ty(values, args[0])? == Ty::Int =>
                            {
                                format!(
                                    "{list_name}_remove_at({receiver}, {})",
                                    value_code(values, args[0])?
                                )
                            }
                            "join"
                                if args.len() == 1
                                    && matches!(
                                        *element,
                                        Ty::String | Ty::Sized(IntKind::Char)
                                    )
                                    && *ty == Ty::String
                                    && value_ty(values, args[0])? == Ty::String =>
                            {
                                let join = if *element == Ty::String {
                                    "ostrin_s_join"
                                } else {
                                    "ostrin_s_join_chars"
                                };
                                format!(
                                    "{join}({receiver}->items, {receiver}->length, {})",
                                    value_code(values, args[0])?
                                )
                            }
                            _ => return Err(()),
                        }
                    }
                }
                Ty::Applied(name, array_args)
                    if name == "Array"
                        && array_args.len() == 1
                        && array_supported(&Ty::Applied(name.clone(), array_args.clone())) =>
                {
                    let array_ty = Ty::Applied(name.clone(), array_args.clone());
                    let element = array_args[0].clone();
                    let array_c_name = array_name(&array_ty, records).ok_or(())?;
                    let codes = args
                        .iter()
                        .map(|arg| value_code(values, *arg))
                        .collect::<Bail<Vec<_>>>()?;
                    let with_args = |codes: &[String]| {
                        if codes.is_empty() {
                            String::new()
                        } else {
                            format!(", {}", codes.join(", "))
                        }
                    };
                    match method.as_str() {
                        "to_string" if codes.is_empty() && *ty == Ty::String => {
                            helper(HelperRequest::Show, &receiver, "", &array_ty).ok_or(())?
                        }
                        "unit" if codes.is_empty() && quantity(&element) && *ty == Ty::String => {
                            format!("ostrin_unit_cat({receiver}->unit, \"\", \"\")")
                        }
                        "values"
                            if codes.is_empty()
                                && quantity(&element)
                                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float]) =>
                        {
                            format!("ostrin_qa_tag(ostrin_qa_copy({receiver}), NULL)")
                        }
                        "sum" | "min" | "max" | "mean" | "median" | "std" | "sample_std"
                            if quantity(&element) && codes.is_empty() && *ty == element =>
                        {
                            format!(
                                "ostrin_qty_from_borrowed(Array_Float_{method}({receiver}), {receiver}->unit)"
                            )
                        }
                        "percentile"
                            if quantity(&element)
                                && codes.len() == 1
                                && value_ty(values, args[0])? == Ty::Float
                                && *ty == element =>
                        {
                            format!(
                                "ostrin_qty_from_borrowed(Array_Float_percentile({receiver}, {}), {receiver}->unit)",
                                codes[0]
                            )
                        }
                        "var" | "sample_var" if quantity(&element) && codes.is_empty() => {
                            let Ty::Quantity(dimension) = &element else {
                                return Err(());
                            };
                            let expected = Ty::Quantity(dim_mul(dimension, dimension));
                            if *ty != expected {
                                return Err(());
                            }
                            format!(
                                "({{ double __ostrin_q_var_scale; const char* __ostrin_q_unit = ostrin_unit_combine({receiver}->unit, {receiver}->unit, 0, &__ostrin_q_var_scale); Qty __ostrin_q_value = ostrin_qty_from_owned(Array_Float_{method}({receiver}), __ostrin_q_unit); if (__ostrin_q_var_scale != 1.0) __ostrin_q_value.v *= __ostrin_q_var_scale; __ostrin_q_value; }})"
                            )
                        }
                        "to_list"
                            if quantity(&element)
                                && codes.is_empty()
                                && *ty == Ty::List(Box::new(element.clone())) =>
                        {
                            let list_name =
                                format!("List_{}", mangle_option_payload(&element, records));
                            format!(
                                "({{ {list_name}* __ostrin_q_list = {list_name}_new_from_array(NULL, 0); for (int64_t __ostrin_q_i = 0; __ostrin_q_i < {receiver}->size; __ostrin_q_i++) {list_name}_push(__ostrin_q_list, ((Qty){{ {receiver}->data[__ostrin_q_i], {receiver}->unit }})); __ostrin_q_list; }})"
                            )
                        }
                        "cumsum" | "sort" | "transpose" | "reshape" | "row" | "col"
                            if quantity(&element) && *ty == array_ty =>
                        {
                            format!(
                                "({{ Array_Float* __ostrin_q_result = Array_Float_{method}({receiver}{}); ostrin_qa_tag(__ostrin_q_result, {receiver}->unit); __ostrin_q_result; }})",
                                with_args(&codes)
                            )
                        }
                        "shape" if codes.is_empty() && *ty == Ty::List(Box::new(Ty::Int)) => {
                            format!("{array_c_name}_shape({receiver})")
                        }
                        "rank" if codes.is_empty() && *ty == Ty::Int => {
                            format!("{array_c_name}_rank({receiver})")
                        }
                        "size" | "length" | "count" if codes.is_empty() && *ty == Ty::Int => {
                            format!("{array_c_name}_size({receiver})")
                        }
                        "sum" | "min" | "max"
                            if codes.is_empty()
                                && *ty == element
                                && matches!(element, Ty::Int | Ty::Float | Ty::Float32) =>
                        {
                            format!("{array_c_name}_{}({receiver})", method)
                        }
                        "mean" if codes.is_empty() => {
                            let expected = if element == Ty::Int {
                                Ty::Float
                            } else {
                                element.clone()
                            };
                            if *ty != expected {
                                return Err(());
                            }
                            format!("{array_c_name}_mean({receiver})")
                        }
                        "to_list"
                            if codes.is_empty()
                                && *ty == Ty::List(Box::new(element.clone()))
                                && !quantity(&element)
                                && list_supported(&element, records) =>
                        {
                            format!("{array_c_name}_to_list({receiver})")
                        }
                        "cumsum" | "sort"
                            if codes.is_empty()
                                && *ty == array_ty
                                && matches!(element, Ty::Int | Ty::Float | Ty::Float32) =>
                        {
                            format!("{array_c_name}_{}({receiver})", method)
                        }
                        "any" | "all"
                            if codes.is_empty() && *ty == Ty::Bool && element == Ty::Bool =>
                        {
                            format!("{array_c_name}_{}({receiver})", method)
                        }
                        "count_true"
                            if codes.is_empty() && *ty == Ty::Int && element == Ty::Bool =>
                        {
                            format!("{array_c_name}_count_true({receiver})")
                        }
                        "row" | "col"
                            if codes.len() == 1
                                && value_ty(values, args[0])? == Ty::Int
                                && !quantity(&element)
                                && *ty == array_ty =>
                        {
                            format!("{array_c_name}_{}({receiver}, {})", method, codes[0])
                        }
                        "reshape"
                            if codes.len() == 1
                                && value_ty(values, args[0])? == Ty::List(Box::new(Ty::Int))
                                && !quantity(&element)
                                && *ty == array_ty =>
                        {
                            format!("{array_c_name}_reshape({receiver}, {})", codes[0])
                        }
                        "transpose"
                            if codes.is_empty() && !quantity(&element) && *ty == array_ty =>
                        {
                            format!("{array_c_name}_transpose({receiver})")
                        }
                        "sum_axis"
                            if codes.len() == 1
                                && value_ty(values, args[0])? == Ty::Int
                                && *ty == array_ty
                                && matches!(element, Ty::Int | Ty::Float | Ty::Float32) =>
                        {
                            format!("{array_c_name}_sum_axis({receiver}, {})", codes[0])
                        }
                        "dot"
                            if codes.len() == 1
                                && element == Ty::Float
                                && value_ty(values, args[0])? == array_ty
                                && *ty == element =>
                        {
                            format!("{array_c_name}_dot({receiver}, {})", codes[0])
                        }
                        "matmul"
                            if codes.len() == 1
                                && element == Ty::Float
                                && value_ty(values, args[0])? == array_ty
                                && *ty == array_ty =>
                        {
                            format!("{array_c_name}_matmul({receiver}, {})", codes[0])
                        }
                        "to_float"
                            if codes.is_empty()
                                && element == Ty::Int
                                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float]) =>
                        {
                            "Array_Int_to_float(".to_string() + &receiver + ")"
                        }
                        "get"
                            if !codes.is_empty()
                                && codes.iter().zip(args).all(|(code, arg)| {
                                    !code.is_empty()
                                        && value_ty(values, *arg)
                                            .is_ok_and(|arg_ty| arg_ty == Ty::Int)
                                })
                                && *ty == element =>
                        {
                            let access = format!(
                                "{array_c_name}_get({receiver}, (int64_t[]){{ {} }}, {})",
                                codes.join(", "),
                                codes.len()
                            );
                            if quantity(&element) {
                                format!("ostrin_qty_from_borrowed({access}, {receiver}->unit)")
                            } else {
                                access
                            }
                        }
                        "set"
                            if codes.len() >= 2
                                && *ty == Ty::Void
                                && !quantity(&element)
                                && args[..args.len() - 1]
                                    .iter()
                                    .all(|arg| value_ty(values, *arg) == Ok(Ty::Int))
                                && value_ty(values, *args.last().ok_or(())?)? == element =>
                        {
                            let (value, indices) = codes.split_last().ok_or(())?;
                            format!(
                                "{array_c_name}_set({receiver}, (int64_t[]){{ {} }}, {}, {value})",
                                indices.join(", "),
                                indices.len()
                            )
                        }
                        "var" | "std" | "sample_var" | "sample_std" | "median"
                            if codes.is_empty()
                                && matches!(element, Ty::Float | Ty::Float32)
                                && *ty == element =>
                        {
                            format!("{array_c_name}_{}({receiver})", method)
                        }
                        "percentile"
                            if codes.len() == 1
                                && matches!(element, Ty::Float | Ty::Float32)
                                && value_ty(values, args[0])? == Ty::Float
                                && *ty == element =>
                        {
                            format!("{array_c_name}_percentile({receiver}, {})", codes[0])
                        }
                        _ => {
                            return Err(());
                        }
                    }
                }
                Ty::Map(key, value) if map_supported(&key, &value, records) => {
                    let map_name = format!(
                        "Map_{}_{}",
                        mangle_record_type(&key, records),
                        mangle_record_type(&value, records)
                    );
                    match method.as_str() {
                        "contains_key"
                            if args.len() == 1
                                && *ty == Ty::Bool
                                && value_ty(values, args[0])? == *key =>
                        {
                            format!(
                                "{map_name}_contains_key({receiver}, {})",
                                value_code(values, args[0])?
                            )
                        }
                        "get" | "remove"
                            if args.len() == 1
                                && option_supported(value.as_ref(), records)
                                && *ty == option_type(value.as_ref())
                                && value_ty(values, args[0])? == *key =>
                        {
                            format!(
                                "{map_name}_{method}({receiver}, {})",
                                value_code(values, args[0])?
                            )
                        }
                        "count" if args.is_empty() && *ty == Ty::Int => {
                            format!("{map_name}_count({receiver})")
                        }
                        "set"
                            if args.len() == 2
                                && *ty == Ty::Void
                                && value_ty(values, args[0])? == *key
                                && value_ty(values, args[1])? == *value =>
                        {
                            format!(
                                "{map_name}_set({receiver}, {}, {})",
                                value_code(values, args[0])?,
                                value_code(values, args[1])?
                            )
                        }
                        "keys" if args.is_empty() && *ty == Ty::List(key.clone()) => {
                            format!("{map_name}_keys({receiver})")
                        }
                        "values" if args.is_empty() && *ty == Ty::List(value.clone()) => {
                            format!("{map_name}_values({receiver})")
                        }
                        _ => return Err(()),
                    }
                }
                Ty::Applied(name, option_args)
                    if name == "Option"
                        && option_args.len() == 1
                        && option_supported(&option_args[0], records) =>
                {
                    let inner = option_args[0].clone();
                    let option_name = format!("Option_{}", mangle_option_payload(&inner, records));
                    match method.as_str() {
                        "is_some" if args.is_empty() && *ty == Ty::Bool => {
                            format!("({receiver}).has")
                        }
                        "is_none" if args.is_empty() && *ty == Ty::Bool => {
                            format!("!({receiver}).has")
                        }
                        "unwrap" if args.is_empty() && *ty == inner => {
                            let inner_c = c_type(&inner, records)?;
                            let retain = retain_payload("__ostrin_unwrapped", &inner, records)
                                .unwrap_or_default();
                            format!(
                                "({{ {option_name} __ostrin_option = {receiver}; if (!__ostrin_option.has) {{ fprintf(stderr, \"ostrin: unwrap on None\\n\"); exit(1); }} {inner_c} __ostrin_unwrapped = __ostrin_option.value; {retain}; __ostrin_unwrapped; }})"
                            )
                        }
                        "unwrap_or"
                            if args.len() == 1
                                && *ty == inner
                                && value_ty(values, args[0])? == inner =>
                        {
                            let fallback = value_code(values, args[0])?;
                            if option_managed_payload(&inner, records) {
                                let inner_c = c_type(&inner, records)?;
                                let retain_value =
                                    retain_payload("__ostrin_unwrapped", &inner, records)
                                        .unwrap_or_default();
                                let retain_fallback =
                                    retain_payload(&fallback, &inner, records).unwrap_or_default();
                                format!(
                                    "({{ {option_name} __ostrin_option = {receiver}; {inner_c} __ostrin_unwrapped; if (__ostrin_option.has) {{ __ostrin_unwrapped = __ostrin_option.value; {retain_value}; }} else {{ __ostrin_unwrapped = {fallback}; {retain_fallback}; }} __ostrin_unwrapped; }})"
                                )
                            } else {
                                format!(
                                    "({{ {option_name} __ostrin_option = {receiver}; __ostrin_option.has ? __ostrin_option.value : {fallback}; }})"
                                )
                            }
                        }
                        "ok_or" if args.len() == 1 => {
                            let error = value_ty(values, args[0])?;
                            let Ty::Applied(result_name_ty, result_args) = ty else {
                                return Err(());
                            };
                            if result_name_ty != "Result"
                                || result_args.len() != 2
                                || result_args[0] != inner
                                || result_args[1] != error
                                || !result_supported(&result_args[0], &result_args[1], records)
                            {
                                return Err(());
                            }
                            let result_name = format!(
                                "Result_{}_{}",
                                mangle_result_payload(&result_args[0], records),
                                mangle_result_payload(&result_args[1], records)
                            );
                            let error_code = value_code(values, args[0])?;
                            let retain_value =
                                retain_payload("__ostrin_result.value", &inner, records)
                                    .unwrap_or_default();
                            let retain_error =
                                retain_payload("__ostrin_result.error", &error, records)
                                    .unwrap_or_default();
                            format!(
                                "({{ {option_name} __ostrin_option = {receiver}; {result_name} __ostrin_result; memset(&__ostrin_result, 0, sizeof __ostrin_result); if (__ostrin_option.has) {{ __ostrin_result.ok = true; __ostrin_result.value = __ostrin_option.value; {retain_value}; }} else {{ __ostrin_result.ok = false; __ostrin_result.error = {error_code}; {retain_error}; }} __ostrin_result; }})"
                            )
                        }
                        _ => return Err(()),
                    }
                }
                Ty::Applied(name, result_args)
                    if name == "Result"
                        && result_args.len() == 2
                        && result_supported(&result_args[0], &result_args[1], records) =>
                {
                    let ok = result_args[0].clone();
                    let err = result_args[1].clone();
                    let result_name = format!(
                        "Result_{}_{}",
                        mangle_result_payload(&ok, records),
                        mangle_result_payload(&err, records)
                    );
                    match method.as_str() {
                        "is_ok" if args.is_empty() && *ty == Ty::Bool => format!("({receiver}).ok"),
                        "is_err" if args.is_empty() && *ty == Ty::Bool => {
                            format!("!({receiver}).ok")
                        }
                        "unwrap" if args.is_empty() && *ty == ok => {
                            let ok_c = c_type(&ok, records)?;
                            let retain = retain_payload("__ostrin_unwrapped", &ok, records)
                                .unwrap_or_default();
                            format!(
                                "({{ {result_name} __ostrin_result = {receiver}; if (!__ostrin_result.ok) {{ fprintf(stderr, \"ostrin: unwrap on Err\\n\"); exit(1); }} {ok_c} __ostrin_unwrapped = __ostrin_result.value; {retain}; __ostrin_unwrapped; }})"
                            )
                        }
                        "unwrap_or"
                            if args.len() == 1 && *ty == ok && value_ty(values, args[0])? == ok =>
                        {
                            let fallback = value_code(values, args[0])?;
                            if result_managed_payload(&ok, records) {
                                let ok_c = c_type(&ok, records)?;
                                let retain_value =
                                    retain_payload("__ostrin_unwrapped", &ok, records)
                                        .unwrap_or_default();
                                let retain_fallback =
                                    retain_payload(&fallback, &ok, records).unwrap_or_default();
                                format!(
                                    "({{ {result_name} __ostrin_result = {receiver}; {ok_c} __ostrin_unwrapped; if (__ostrin_result.ok) {{ __ostrin_unwrapped = __ostrin_result.value; {retain_value}; }} else {{ __ostrin_unwrapped = {fallback}; {retain_fallback}; }} __ostrin_unwrapped; }})"
                                )
                            } else {
                                format!(
                                    "({{ {result_name} __ostrin_result = {receiver}; __ostrin_result.ok ? __ostrin_result.value : {fallback}; }})"
                                )
                            }
                        }
                        "ok" if args.is_empty() && *ty == option_type(&ok) => {
                            let option_name =
                                format!("Option_{}", mangle_option_payload(&ok, records));
                            if option_managed_payload(&ok, records) {
                                let retain = retain_payload("__ostrin_option.value", &ok, records)
                                    .ok_or(())?;
                                format!(
                                    "({{ {option_name} __ostrin_option = (({option_name}){{ .has = ({receiver}).ok, .value = ({receiver}).value }}); if (__ostrin_option.has) {{ {retain}; }} __ostrin_option; }})"
                                )
                            } else {
                                format!("(({option_name}){{ .has = ({receiver}).ok, .value = ({receiver}).value }})")
                            }
                        }
                        _ => return Err(()),
                    }
                }
                Ty::Set(element) if set_supported(&element, records) => {
                    let set_name = format!("Set_{}", mangle_record_type(&element, records));
                    match method.as_str() {
                        "contains"
                            if args.len() == 1
                                && *ty == Ty::Bool
                                && value_ty(values, args[0])? == *element =>
                        {
                            format!(
                                "{set_name}_contains({receiver}, {})",
                                value_code(values, args[0])?
                            )
                        }
                        "add" | "remove"
                            if args.len() == 1
                                && *ty == Ty::Void
                                && value_ty(values, args[0])? == *element =>
                        {
                            format!(
                                "{set_name}_{method}({receiver}, {})",
                                value_code(values, args[0])?
                            )
                        }
                        "count" if args.is_empty() && *ty == Ty::Int => {
                            format!("{set_name}_count({receiver})")
                        }
                        "to_list" if args.is_empty() && *ty == Ty::List(element.clone()) => {
                            format!("{set_name}_to_list({receiver})")
                        }
                        _ => return Err(()),
                    }
                }
                Ty::Applied(name, task_args)
                    if name == "Task"
                        && task_args.len() == 1
                        && task_supported(&task_args[0], records) =>
                {
                    match method.as_str() {
                        "cancel" if args.is_empty() && *ty == Ty::Bool => {
                            let task_name =
                                format!("Task_{}", mangle_task_payload(&task_args[0], records));
                            format!("{task_name}_cancel({receiver})")
                        }
                        _ => return Err(()),
                    }
                }
                receiver_ty if enum_name(&receiver_ty, records).is_some() => {
                    let enum_name = enum_name(&receiver_ty, records).ok_or(())?;
                    let c_name = methods.get(&(enum_name, method.clone())).ok_or(())?;
                    if !supported(ty, records) {
                        return Err(());
                    }
                    let mut call_args = Vec::with_capacity(args.len() + 1);
                    call_args.push(receiver.clone());
                    for arg in args {
                        if !supported(&value_ty(values, *arg)?, records) {
                            return Err(());
                        }
                        call_args.push(value_code(values, *arg)?);
                    }
                    format!("{c_name}({})", call_args.join(", "))
                }
                receiver_ty if record_name(&receiver_ty, records).is_some() => {
                    let record = record_name(&receiver_ty, records).ok_or(())?;
                    let c_name = methods.get(&(record, method.clone())).ok_or(())?;
                    if !supported(ty, records) {
                        return Err(());
                    }
                    let mut call_args = Vec::with_capacity(args.len() + 1);
                    call_args.push(receiver.clone());
                    for arg in args {
                        if !supported(&value_ty(values, *arg)?, records) {
                            return Err(());
                        }
                        call_args.push(value_code(values, *arg)?);
                    }
                    format!("{c_name}({})", call_args.join(", "))
                }
                _ => return Err(()),
            };
            if let Some(dst) = dst {
                if *ty == Ty::Void {
                    return Err(());
                }
                out.push_str(&format!("    {} = {call};\n", value_name(*dst)));
            } else {
                if *ty != Ty::Void {
                    return Err(());
                }
                out.push_str(&format!("    {call};\n"));
            }
        }
        IrInstr::Call {
            dst,
            callee,
            args,
            ty,
        } => {
            if !supported(ty, records) {
                return Err(());
            }
            let codes = args
                .iter()
                .map(|value| value_code(values, *value))
                .collect::<Bail<Vec<_>>>()?;
            // A function the program declares wins over a built-in of the same name; `print` is the exception.
            let declared = known_functions.get(callee).filter(|_| callee != "print");
            let call = if let Some(c_function) = declared {
                for value in args {
                    if !supported(&value_ty(values, *value)?, records) {
                        return Err(());
                    }
                }
                format!("{}({})", c_function, codes.join(", "))
            } else if callee == "clone" && args.len() == 1 && *ty == value_ty(values, args[0])? {
                let arg_ty = value_ty(values, args[0])?;
                if !supported(&arg_ty, records) || arg_ty == Ty::Void {
                    return Err(());
                }
                if let Some(retain) = retain_payload("__ostrin_clone", &arg_ty, records) {
                    let ctype = c_type(&arg_ty, records)?;
                    format!(
                        "({{ {ctype} __ostrin_clone = {}; {retain}; __ostrin_clone; }})",
                        codes[0]
                    )
                } else {
                    codes[0].clone()
                }
            } else if callee == "drop" && args.len() == 1 && *ty == Ty::Void {
                let arg_ty = value_ty(values, args[0])?;
                if !supported(&arg_ty, records) {
                    return Err(());
                }
                // The value keeps its references: the end of its lifetime releases them, here as anywhere else.
                "(void)0".to_string()
            } else if callee == "temperature_point"
                && args.len() == 2
                && *ty == Ty::TemperaturePoint
                && matches!(
                    value_ty(values, args[0])?,
                    Ty::Int | Ty::Float | Ty::Float32
                )
                && value_ty(values, args[1])? == Ty::String
            {
                format!(
                    "ostrin_temperature_point_new((double)({}), {})",
                    codes[0], codes[1]
                )
            } else if callee == "temperature_point_to"
                && args.len() == 2
                && *ty == Ty::TemperaturePoint
                && value_ty(values, args[0])? == Ty::TemperaturePoint
                && value_ty(values, args[1])? == Ty::String
            {
                format!("ostrin_temperature_point_to({}, {})", codes[0], codes[1])
            } else if callee == "panic"
                && args.len() == 1
                && *ty == Ty::Void
                && value_ty(values, args[0])? == Ty::String
            {
                format!(
                    "({{ fprintf(stderr, \"runtime error: panic: %s\\n\", {}); exit(1); }})",
                    codes[0]
                )
            } else if callee == "hash" && args.len() == 1 && *ty == Ty::Int {
                // Keep hash calls on the same stable runtime helpers as the
                // legacy emitter. Composite values reuse generated structural
                // helpers for records, enums and collections.
                let arg_ty = value_ty(values, args[0])?;
                let hash = match arg_ty {
                    Ty::String => format!("ostrin_hash_string({})", codes[0]),
                    Ty::Sized(IntKind::Char) => format!("ostrin_hash_char({})", codes[0]),
                    Ty::Int | Ty::Bool | Ty::Sized(_) => {
                        format!("ostrin_hash_u64((uint64_t)({}))", codes[0])
                    }
                    Ty::Float => format!("ostrin_hash_float((double)({}))", codes[0]),
                    Ty::Float32 => format!("ostrin_hash_float32((float)({}))", codes[0]),
                    _ => helper(HelperRequest::Hash, &codes[0], "", &arg_ty).ok_or(())?,
                };
                format!("(int64_t)({hash})")
            } else if matches!(callee.as_str(), "cov" | "corr") && args.len() == 2 {
                let left_ty = value_ty(values, args[0])?;
                let right_ty = value_ty(values, args[1])?;
                let (Ty::Applied(left_name, left_args), Ty::Applied(right_name, right_args)) =
                    (&left_ty, &right_ty)
                else {
                    return Err(());
                };
                if left_name != "Array"
                    || right_name != "Array"
                    || left_args.len() != 1
                    || right_args.len() != 1
                    || left_args[0] != right_args[0]
                    || !matches!(left_args[0], Ty::Float | Ty::Float32)
                    || *ty != left_args[0]
                    || !array_supported(&left_ty)
                    || !array_supported(&right_ty)
                {
                    return Err(());
                }
                let array_c_name = array_name(&left_ty, records).ok_or(())?;
                format!("{array_c_name}_{callee}({}, {})", codes[0], codes[1])
            } else if callee == "rng"
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::Int
                && *ty == Ty::Named("Rng".to_string())
            {
                format!("ostrin_rng_new({})", codes[0])
            } else if callee == "array" && args.len() == 1 {
                let input_ty = value_ty(values, args[0])?;
                let Ty::Applied(name, array_args) = ty else {
                    return Err(());
                };
                if name != "Array" || array_args.len() != 1 || !array_supported(ty) {
                    return Err(());
                }
                let array_c_name = array_name(ty, records).ok_or(())?;
                if quantity(&array_args[0]) && input_ty == Ty::List(Box::new(array_args[0].clone()))
                {
                    let list_name =
                        format!("List_{}", mangle_option_payload(&array_args[0], records));
                    format!(
                        "({{ {list_name}* __ostrin_q_list = {source}; if (__ostrin_q_list->length < 1) OSTRIN_FAIL(\"an array can't be empty\"); int64_t __ostrin_q_shape[1] = {{ __ostrin_q_list->length }}; Array_Float* __ostrin_q_array = Array_Float_alloc(1, __ostrin_q_shape); for (int64_t __ostrin_q_i = 0; __ostrin_q_i < __ostrin_q_list->length; __ostrin_q_i++) __ostrin_q_array->data[__ostrin_q_i] = ostrin_convert(__ostrin_q_list->items[__ostrin_q_i].v, __ostrin_q_list->items[__ostrin_q_i].u, __ostrin_q_list->items[0].u); ostrin_qa_tag(__ostrin_q_array, __ostrin_q_list->items[0].u); __ostrin_q_array; }})",
                        source = codes[0]
                    )
                } else {
                    let mut expected = Ty::List(Box::new(array_args[0].clone()));
                    let mut depth = None;
                    for candidate in 1..=3 {
                        if input_ty == expected {
                            depth = Some(candidate);
                            break;
                        }
                        expected = Ty::List(Box::new(expected));
                    }
                    let Some(depth) = depth else {
                        return Err(());
                    };
                    format!("{array_c_name}_from{depth}({})", codes[0])
                }
            } else if callee == "full"
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::List(Box::new(Ty::Int))
            {
                let Ty::Applied(name, array_args) = ty else {
                    return Err(());
                };
                if name != "Array"
                    || array_args.len() != 1
                    || !matches!(array_args[0], Ty::Int | Ty::Float | Ty::Float32 | Ty::Bool)
                    || value_ty(values, args[1])? != array_args[0]
                    || !array_supported(ty)
                {
                    return Err(());
                }
                let array_c_name = array_name(ty, records).ok_or(())?;
                format!("{array_c_name}_full({}, {})", codes[0], codes[1])
            } else if callee == "arange"
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::Int
                && value_ty(values, args[1])? == Ty::Int
                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Int])
            {
                format!("Array_Int_arange({}, {})", codes[0], codes[1])
            } else if callee == "where" && args.len() == 3 {
                let mask_ty = Ty::Applied("Array".to_string(), vec![Ty::Bool]);
                let Ty::Applied(result_name, result_args) = ty else {
                    return Err(());
                };
                if result_name != "Array" || result_args.len() != 1 {
                    return Err(());
                }
                let element = result_args[0].clone();
                if !matches!(element, Ty::Int | Ty::Float | Ty::Float32 | Ty::Bool) {
                    return Err(());
                }
                if value_ty(values, args[0])? != mask_ty {
                    return Err(());
                }
                let result_ty = Ty::Applied("Array".to_string(), vec![element.clone()]);
                if *ty != result_ty || !array_supported(&result_ty) {
                    return Err(());
                }
                let scalar_or_array = |value: ValueId| {
                    let value_ty = value_ty(values, value)?;
                    if value_ty == result_ty {
                        Ok(true)
                    } else if value_ty == element {
                        Ok(false)
                    } else {
                        Err(())
                    }
                };
                let left_is_array = scalar_or_array(args[1])?;
                let right_is_array = scalar_or_array(args[2])?;
                let array_c_name = array_name(&result_ty, records).ok_or(())?;
                let operand = |value: ValueId, is_array: bool, slot: &str| {
                    let code = value_code(values, value)?;
                    if is_array {
                        Ok((code, String::new()))
                    } else {
                        let temp = format!("__ostrin_where_{slot}");
                        Ok((format!("{array_c_name}_from_scalar({code})"), temp))
                    }
                };
                let (left, left_temp) = operand(args[1], left_is_array, "left")?;
                let (right, right_temp) = operand(args[2], right_is_array, "right")?;
                let mask = codes[0].clone();
                let code = if left_is_array && right_is_array {
                    format!("{array_c_name}_where({mask}, {left}, {right})")
                } else {
                    let left_setup = if left_is_array {
                        String::new()
                    } else {
                        format!("{array_c_name}* {left_temp} = {left}; ")
                    };
                    let right_setup = if right_is_array {
                        String::new()
                    } else {
                        format!("{array_c_name}* {right_temp} = {right}; ")
                    };
                    let left_arg = if left_is_array {
                        left
                    } else {
                        left_temp.clone()
                    };
                    let right_arg = if right_is_array {
                        right
                    } else {
                        right_temp.clone()
                    };
                    let left_release = if left_is_array {
                        String::new()
                    } else {
                        format!("ostrin_release((void*){left_temp}); ")
                    };
                    let right_release = if right_is_array {
                        String::new()
                    } else {
                        format!("ostrin_release((void*){right_temp}); ")
                    };
                    format!(
                        "({{ {left_setup}{right_setup}{array_c_name}* __ostrin_where_result = {array_c_name}_where({mask}, {left_arg}, {right_arg}); {left_release}{right_release}__ostrin_where_result; }})"
                    )
                };
                code
            } else if callee == "parse_csv"
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::String
                && *ty == Ty::List(Box::new(Ty::List(Box::new(Ty::String))))
            {
                // `ostrin_s_csv` returns owned row buffers and retained
                // strings.  Build the nested list through the generated
                // helpers, then release each temporary layer after the next
                // layer has retained it.  This keeps the IR path equivalent
                // to the interpreter while making leak-check meaningful for
                // data programs that parse quoted CSV.
                let inner_ty = Ty::List(Box::new(Ty::String));
                let outer_ty = Ty::List(Box::new(inner_ty.clone()));
                let inner_name = format!("List_{}", mangle_option_payload(&Ty::String, records));
                let outer_name = format!("List_{}", mangle_option_payload(&inner_ty, records));
                let inner_c = c_type(&inner_ty, records)?;
                let outer_c = c_type(&outer_ty, records)?;
                let inner_items_c = format!("{inner_c}*");
                format!(
                    "({{ int64_t __ostrin_csv_row_count; int64_t* __ostrin_csv_col_counts; const char*** __ostrin_csv_rows = ostrin_s_csv({source}, &__ostrin_csv_row_count, &__ostrin_csv_col_counts); {inner_items_c} __ostrin_csv_lists = ({inner_items_c})ostrin_alloc(sizeof(*__ostrin_csv_lists) * (size_t)(__ostrin_csv_row_count + 1)); for (int64_t __ostrin_csv_row = 0; __ostrin_csv_row < __ostrin_csv_row_count; __ostrin_csv_row++) {{ __ostrin_csv_lists[__ostrin_csv_row] = {inner_name}_new_from_array(__ostrin_csv_rows[__ostrin_csv_row], __ostrin_csv_col_counts[__ostrin_csv_row]); for (int64_t __ostrin_csv_col = 0; __ostrin_csv_col < __ostrin_csv_col_counts[__ostrin_csv_row]; __ostrin_csv_col++) ostrin_release((void*)__ostrin_csv_rows[__ostrin_csv_row][__ostrin_csv_col]); ostrin_free((void*)__ostrin_csv_rows[__ostrin_csv_row]); }} {outer_c} __ostrin_csv_result = {outer_name}_new_from_array(__ostrin_csv_lists, __ostrin_csv_row_count); for (int64_t __ostrin_csv_row = 0; __ostrin_csv_row < __ostrin_csv_row_count; __ostrin_csv_row++) ostrin_release((void*)__ostrin_csv_lists[__ostrin_csv_row]); ostrin_free((void*)__ostrin_csv_lists); ostrin_free((void*)__ostrin_csv_rows); ostrin_free((void*)__ostrin_csv_col_counts); __ostrin_csv_result; }})",
                    source = codes[0]
                )
            } else if callee == "sum" && args.len() == 1 {
                let Ty::List(element) = value_ty(values, args[0])? else {
                    return Err(());
                };
                if *ty != *element {
                    return Err(());
                }
                let list_name = format!("List_{}", mangle_option_payload(&element, records));
                let list = format!("{list_name}* __ostrin_sum_list = {}", codes[0]);
                match *element {
                    Ty::Int => format!(
                        "({{ {list}; int64_t __ostrin_sum_value = 0; for (int64_t __ostrin_sum_i = 0; __ostrin_sum_i < __ostrin_sum_list->length; __ostrin_sum_i++) __ostrin_sum_value = ostrin_iadd(__ostrin_sum_value, __ostrin_sum_list->items[__ostrin_sum_i]); __ostrin_sum_value; }})"
                    ),
                    Ty::Float => format!(
                        "({{ {list}; double __ostrin_sum_value = 0.0; for (int64_t __ostrin_sum_i = 0; __ostrin_sum_i < __ostrin_sum_list->length; __ostrin_sum_i++) __ostrin_sum_value += __ostrin_sum_list->items[__ostrin_sum_i]; __ostrin_sum_value; }})"
                    ),
                    Ty::Quantity(_) => format!(
                        "({{ {list}; if (__ostrin_sum_list->length == 0) {{ OSTRIN_FAIL(\"sum of an empty list of quantities\"); }} Qty __ostrin_sum_value = __ostrin_sum_list->items[0]; for (int64_t __ostrin_sum_i = 1; __ostrin_sum_i < __ostrin_sum_list->length; __ostrin_sum_i++) __ostrin_sum_value = ostrin_qty_add(__ostrin_sum_value, __ostrin_sum_list->items[__ostrin_sum_i]); __ostrin_sum_value; }})"
                    ),
                    _ => return Err(()),
                }
            } else if callee == "parse_int"
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::String
                && *ty == Ty::Applied("Result".to_string(), vec![Ty::Int, Ty::String])
            {
                // The global parse_int builtin has the same checked result
                // contract as String.to_int(). Keep both spellings on one
                // native helper so file/CLI examples do not need the AST
                // emitter merely to parse an integer.
                parse_int_result_code(&codes[0])
            } else if (callee == "zeros" || callee == "ones")
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::List(Box::new(Ty::Int))
                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float])
            {
                // Keep the IR path aligned with Codegen::gen_builtin: these
                // constructors always produce dense Float arrays, filled with
                // the requested constant.
                let fill = if callee == "ones" { "1.0" } else { "0.0" };
                format!("Array_Float_full({}, {fill})", codes[0])
            } else if callee == "norm"
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::Applied("Array".to_string(), vec![Ty::Float])
                && *ty == Ty::Float
            {
                "Array_Float_norm(".to_string() + &codes[0] + ")"
            } else if callee == "histogram"
                && args.len() == 4
                && value_ty(values, args[0])? == Ty::Applied("Array".to_string(), vec![Ty::Float])
                && value_ty(values, args[1])? == Ty::Int
                && value_ty(values, args[2])? == Ty::Float
                && value_ty(values, args[3])? == Ty::Float
                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Int])
            {
                "Array_Float_histogram(".to_string() + &codes.join(", ") + ")"
            } else if matches!(callee.as_str(), "norm_pdf" | "norm_cdf")
                && args.len() == 3
                && value_ty(values, args[1])? == Ty::Float
                && value_ty(values, args[2])? == Ty::Float
            {
                let cdf = if callee == "norm_cdf" { 1 } else { 0 };
                let x_ty = value_ty(values, args[0])?;
                match x_ty {
                    Ty::Float if *ty == Ty::Float => format!(
                        "({{ double __ostrin_norm_sigma = {}; if (!(__ostrin_norm_sigma > 0.0)) OSTRIN_FAIL(\"the normal distribution needs sigma > 0\"); ostrin_dm_{}({}, {}, __ostrin_norm_sigma); }})",
                        codes[2], callee, codes[0], codes[1]
                    ),
                    Ty::Applied(name, element)
                        if name == "Array"
                            && element.as_slice() == [Ty::Float]
                            && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float]) =>
                    {
                        format!(
                            "Array_Float_norm_map({}, {}, {}, {})",
                            codes[0], codes[1], codes[2], cdf
                        )
                    }
                    _ => return Err(()),
                }
            } else if callee == "linspace"
                && args.len() == 3
                && value_ty(values, args[0])? == Ty::Float
                && value_ty(values, args[1])? == Ty::Float
                && value_ty(values, args[2])? == Ty::Int
                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float])
            {
                format!(
                    "Array_Float_linspace({}, {}, {})",
                    codes[0], codes[1], codes[2]
                )
            } else if matches!(callee.as_str(), "linfit" | "solve")
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::Applied("Array".to_string(), vec![Ty::Float])
                && value_ty(values, args[1])? == Ty::Applied("Array".to_string(), vec![Ty::Float])
                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float])
            {
                format!("Array_Float_{callee}({}, {})", codes[0], codes[1])
            } else if callee == "polyfit"
                && args.len() == 3
                && value_ty(values, args[0])? == Ty::Applied("Array".to_string(), vec![Ty::Float])
                && value_ty(values, args[1])? == Ty::Applied("Array".to_string(), vec![Ty::Float])
                && value_ty(values, args[2])? == Ty::Int
                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float])
            {
                format!(
                    "Array_Float_polyfit({}, {}, {})",
                    codes[0], codes[1], codes[2]
                )
            } else if callee == "polyval"
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::Applied("Array".to_string(), vec![Ty::Float])
            {
                match value_ty(values, args[1])? {
                    Ty::Float if *ty == Ty::Float => {
                        format!("Array_Float_polyval({}, {})", codes[0], codes[1])
                    }
                    Ty::Applied(name, element)
                        if name == "Array"
                            && element.as_slice() == [Ty::Float]
                            && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float]) =>
                    {
                        format!("Array_Float_polyval_array({}, {})", codes[0], codes[1])
                    }
                    _ => return Err(()),
                }
            } else if callee == "abs" && args.len() == 1 {
                let arg_ty = value_ty(values, args[0])?;
                if let Some(element) = array_element(&arg_ty) {
                    if *ty != arg_ty || !array_supported(&arg_ty) {
                        return Err(());
                    }
                    let function = match element {
                        Ty::Float => "fabs",
                        Ty::Float32 => "fabsf",
                        Ty::Int => "ostrin_abs_i64",
                        _ => return Err(()),
                    };
                    let array_c_name = array_name(&arg_ty, records).ok_or(())?;
                    format!("{array_c_name}_map({}, {function})", codes[0])
                } else {
                    match arg_ty {
                        Ty::Float if *ty == Ty::Float => format!("fabs({})", codes[0]),
                        Ty::Float32 if *ty == Ty::Float32 => format!("fabsf({})", codes[0]),
                        Ty::Int if *ty == Ty::Int => {
                            format!("ostrin_abs_i64({})", codes[0])
                        }
                        Ty::Sized(kind) if *ty == Ty::Sized(kind) => {
                            let c = kind.c_type();
                            let min = c_int_literal(kind.min());
                            format!(
                                "({{ {c} __ostrin_ir_abs = {value}; if (__ostrin_ir_abs == ({c}){min}) {{ {OVERFLOW_ABORT} }} ({c})(__ostrin_ir_abs < 0 ? -__ostrin_ir_abs : __ostrin_ir_abs); }})",
                                value = codes[0]
                            )
                        }
                        _ => return Err(()),
                    }
                }
            } else if matches!(
                callee.as_str(),
                "sin"
                    | "cos"
                    | "tan"
                    | "asin"
                    | "acos"
                    | "atan"
                    | "sinh"
                    | "cosh"
                    | "tanh"
                    | "exp"
                    | "ln"
                    | "log10"
                    | "sqrt"
                    | "floor"
                    | "ceil"
                    | "round"
                    | "erf"
            ) && args.len() == 1
            {
                let arg_ty = value_ty(values, args[0])?;
                let exact = matches!(callee.as_str(), "sqrt" | "floor" | "ceil" | "round");
                let base = if exact {
                    callee.to_string()
                } else {
                    format!("ostrin_dm_{callee}")
                };
                if let Some(element) = array_element(&arg_ty) {
                    if *ty != arg_ty || !array_supported(&arg_ty) {
                        return Err(());
                    }
                    let function = match element {
                        Ty::Float => base,
                        Ty::Float32 => format!("{base}f"),
                        _ => return Err(()),
                    };
                    let array_c_name = array_name(&arg_ty, records).ok_or(())?;
                    format!("{array_c_name}_map({}, {function})", codes[0])
                } else {
                    let function = match arg_ty {
                        Ty::Float if *ty == Ty::Float => base,
                        Ty::Float32 if *ty == Ty::Float32 => format!("{base}f"),
                        _ => return Err(()),
                    };
                    format!("{function}({})", codes[0])
                }
            } else if callee == "is_finite"
                && args.len() == 1
                && matches!(value_ty(values, args[0])?, Ty::Float | Ty::Float32)
                && *ty == Ty::Bool
            {
                format!("isfinite({})", codes[0])
            } else if callee == "pi" && args.is_empty() && *ty == Ty::Float {
                "3.141592653589793".to_string()
            } else if callee == "pow"
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::Float
                && value_ty(values, args[1])? == Ty::Float
                && *ty == Ty::Float
            {
                format!("ostrin_dm_pow({}, {})", codes[0], codes[1])
            } else if callee == "pow"
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::Float32
                && value_ty(values, args[1])? == Ty::Float32
                && *ty == Ty::Float32
            {
                format!("ostrin_dm_powf({}, {})", codes[0], codes[1])
            } else if callee == "atan2"
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::Float
                && value_ty(values, args[1])? == Ty::Float
                && *ty == Ty::Float
            {
                format!("ostrin_dm_atan2({}, {})", codes[0], codes[1])
            } else if callee == "atan2"
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::Float32
                && value_ty(values, args[1])? == Ty::Float32
                && *ty == Ty::Float32
            {
                format!("ostrin_dm_atan2f({}, {})", codes[0], codes[1])
            } else if matches!(callee.as_str(), "det" | "trace" | "norm")
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::Applied("Array".to_string(), vec![Ty::Float])
                && *ty == Ty::Float
            {
                format!("Array_Float_{callee}({})", codes[0])
            } else if matches!(callee.as_str(), "inv" | "eigvals")
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::Applied("Array".to_string(), vec![Ty::Float])
                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float])
            {
                format!("Array_Float_{callee}({})", codes[0])
            } else if callee == "eye"
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::Int
                && *ty == Ty::Applied("Array".to_string(), vec![Ty::Float])
            {
                "Array_Float_eye(".to_string() + &codes[0] + ")"
            } else if callee == "args" && args.is_empty() && *ty == Ty::List(Box::new(Ty::String)) {
                "({ List_String* __ostrin_args = List_String_new_from_array((const char**)ostrin_argv, (int64_t)ostrin_argc); __ostrin_args; })".to_string()
            } else if callee == "env" && args.len() == 1 && value_ty(values, args[0])? == Ty::String
            {
                let Ty::Applied(name, option_args) = ty else {
                    return Err(());
                };
                if name != "Option" || option_args.as_slice() != [Ty::String] {
                    return Err(());
                }
                format!(
                    "({{ const char* __ostrin_env = getenv({}); Option_String __ostrin_option; memset(&__ostrin_option, 0, sizeof __ostrin_option); if (__ostrin_env) {{ __ostrin_option.has = true; __ostrin_option.value = ostrin_s_dup(__ostrin_env, strlen(__ostrin_env)); }} __ostrin_option; }})",
                    codes[0]
                )
            } else if callee == "cwd" && args.is_empty() && *ty == Ty::String {
                "ostrin_cwd()".to_string()
            } else if callee == "char_from_codepoint"
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::Int
                && *ty == Ty::String
            {
                format!("ostrin_s_from_codepoint({})", codes[0])
            } else if callee == "path_join"
                && args.len() == 2
                && args
                    .iter()
                    .all(|value| value_ty(values, *value) == Ok(Ty::String))
                && *ty == Ty::String
            {
                format!("ostrin_s_path_join({}, {})", codes[0], codes[1])
            } else if callee == "file_exists"
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::String
                && *ty == Ty::Bool
            {
                format!("ostrin_file_exists({})", codes[0])
            } else if callee == "read_file"
                && args.len() == 1
                && value_ty(values, args[0])? == Ty::String
                && *ty == Ty::Applied("Result".to_string(), vec![Ty::String, Ty::String])
            {
                read_file_result_code(&codes[0])
            } else if callee == "write_file"
                && args.len() == 2
                && args
                    .iter()
                    .all(|value| value_ty(values, *value) == Ok(Ty::String))
                && *ty == Ty::Applied("Result".to_string(), vec![Ty::Void, Ty::String])
            {
                write_file_result_code(&codes[0], &codes[1])
            } else if callee == "format"
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::String
                && value_ty(values, args[1])? == Ty::List(Box::new(Ty::String))
                && *ty == Ty::String
            {
                // `format` borrows the replacement list while constructing a
                // fresh String, so keep the same temporary-list shape as the
                // legacy emitter and avoid consuming the caller's list.
                format!(
                    "({{ List_String* __ostrin_format_values = {}; ostrin_s_format({}, __ostrin_format_values->items, __ostrin_format_values->length); }})",
                    codes[1], codes[0]
                )
            } else if callee == "format_float_value"
                && args.len() == 2
                && value_ty(values, args[0])? == Ty::Float
                && value_ty(values, args[1])? == Ty::Int
                && *ty == Ty::Applied("Result".to_string(), vec![Ty::String, Ty::String])
            {
                format_float_result_code(&codes[0], &codes[1])
            } else if callee == "yield" && args.is_empty() && *ty == Ty::Void {
                "({\n#if defined(OSTRIN_NATIVE_THREADS)\n    ostrin_select_wait();\n#else\n    ostrin_yield();\n#endif\n    ostrin_task_checkpoint();\n    (void)0;\n})"
                    .to_string()
            } else if callee == "select" && args.len() == 1 {
                let Ty::List(element) = value_ty(values, args[0])? else {
                    return Err(());
                };
                let Ty::Applied(channel_name, channel_args) = element.as_ref() else {
                    return Err(());
                };
                if channel_name != "Channel"
                    || channel_args.len() != 1
                    || !channel_supported(&channel_args[0], records)
                    || *ty != option_type(&channel_args[0])
                {
                    return Err(());
                }
                let list_name = format!("List_{}", mangle_option_payload(&element, records));
                let channel_name = format!(
                    "Channel_{}",
                    mangle_option_payload(&channel_args[0], records)
                );
                let result_name = format!(
                    "Option_{}",
                    mangle_option_payload(&channel_args[0], records)
                );
                let element_c = c_type(&channel_args[0], records)?;
                let input = &codes[0];
                format!(
                    "({{ {list_name}* __ostrin_select_list = {input}; {result_name} __ostrin_select_result; memset(&__ostrin_select_result, 0, sizeof __ostrin_select_result); bool __ostrin_select_ready = false; if (!__ostrin_select_list || __ostrin_select_list->length == 0) OSTRIN_FAIL(\"select expects at least one channel\"); while (!__ostrin_select_ready) {{ if (ostrin_cancellation_requested()) {{ __ostrin_select_ready = true; }} else {{ for (int64_t __ostrin_select_index = 0; __ostrin_select_index < __ostrin_select_list->length; __ostrin_select_index++) {{ {element_c} __ostrin_select_value; int __ostrin_select_status = {channel_name}_try_receive(__ostrin_select_list->items[__ostrin_select_index], &__ostrin_select_value); if (__ostrin_select_status > 0) {{ __ostrin_select_result.has = true; __ostrin_select_result.value = __ostrin_select_value; __ostrin_select_ready = true; break; }} if (__ostrin_select_status < 0) {{ __ostrin_select_ready = true; break; }} }} if (!__ostrin_select_ready) {{\n#if defined(OSTRIN_NATIVE_THREADS)\n    ostrin_select_wait();\n#else\n    ostrin_select_step(__ostrin_select_list);\n#endif\n    }} }} }} __ostrin_select_result; }})"
                )
            } else if callee == "Some" && args.len() == 1 {
                let inner = value_ty(values, args[0])?;
                if !option_supported(&inner, records) || *ty != option_type(&inner) {
                    return Err(());
                }
                let option_name = format!("Option_{}", mangle_option_payload(&inner, records));
                if !option_managed_payload(&inner, records) {
                    format!("(({option_name}){{ .has = true, .value = {} }})", codes[0])
                } else {
                    let retain =
                        retain_payload("__ostrin_option.value", &inner, records).ok_or(())?;
                    format!(
                        "({{ {option_name} __ostrin_option = (({option_name}){{ .has = true, .value = {} }}); {retain}; __ostrin_option; }})",
                        codes[0]
                    )
                }
            } else if callee == "None" && args.is_empty() {
                let Ty::Applied(name, option_args) = ty else {
                    return Err(());
                };
                if name != "Option"
                    || option_args.len() != 1
                    || !option_supported(&option_args[0], records)
                {
                    return Err(());
                }
                let option_name =
                    format!("Option_{}", mangle_option_payload(&option_args[0], records));
                format!("(({option_name}){{ .has = false }})")
            } else if (callee == "Ok" || callee == "Err") && args.len() == 1 {
                let Ty::Applied(name, result_args) = ty else {
                    return Err(());
                };
                if name != "Result"
                    || result_args.len() != 2
                    || !result_supported(&result_args[0], &result_args[1], records)
                {
                    return Err(());
                }
                let expected = if callee == "Ok" {
                    &result_args[0]
                } else {
                    &result_args[1]
                };
                if value_ty(values, args[0])? != *expected {
                    return Err(());
                }
                let result_name = format!(
                    "Result_{}_{}",
                    mangle_result_payload(&result_args[0], records),
                    mangle_result_payload(&result_args[1], records)
                );
                let field = if callee == "Ok" { "value" } else { "error" };
                let active = if callee == "Ok" {
                    ".ok = true"
                } else {
                    ".ok = false"
                };
                // A Void payload has no storage: the call that produced it already ran as its own statement, and the
                // C struct only has a placeholder field, so the placeholder is written instead of the undeclared value.
                let payload = if *expected == Ty::Void {
                    String::from("0")
                } else {
                    codes[0].clone()
                };
                if result_managed_payload(expected, records) {
                    let retain =
                        retain_payload(&format!("__ostrin_result.{field}"), expected, records)
                            .ok_or(())?;
                    format!(
                        "({{ {result_name} __ostrin_result = (({result_name}){{ {active}, .{field} = {payload} }}); {retain}; __ostrin_result; }})"
                    )
                } else {
                    format!("(({result_name}){{ {active}, .{field} = {payload} }})")
                }
            } else if callee == "print" && args.len() == 1 {
                if *ty != Ty::Void {
                    return Err(());
                }
                let arg_ty = value_ty(values, args[0])?;
                if matches!(array_element(&arg_ty), Some(Ty::Quantity(_))) {
                    let float_array = Ty::Applied("Array".to_string(), vec![Ty::Float]);
                    let shown = helper(HelperRequest::Show, "__ostrin_q_show", "", &float_array)
                        .ok_or(())?;
                    format!(
                        "({{ Array_Float* __ostrin_q_show = {}; const char* __ostrin_q_text = ostrin_qa_show(__ostrin_q_show, {shown}); printf(\"%s\\n\", __ostrin_q_text); ostrin_release((void*)__ostrin_q_text); }})",
                        codes[0]
                    )
                } else if scalar(&arg_ty) || quantity(&arg_ty) || arg_ty == Ty::TemperaturePoint {
                    print_code(&codes[0], &arg_ty)?
                } else if supported(&arg_ty, records) {
                    // Collections, options and records print through the generated
                    // `ostrin_show_*` helper; the rendered text is an owned string.
                    let shown = helper(HelperRequest::Show, &codes[0], "", &arg_ty).ok_or(())?;
                    format!("({{ const char* __ostrin_shown = {shown}; printf(\"%s\\n\", __ostrin_shown); ostrin_release((void*)__ostrin_shown); }})")
                } else {
                    return Err(());
                }
            } else if callee == "assert"
                && args.len() == 1
                && *ty == Ty::Void
                && value_ty(values, args[0])? == Ty::Bool
            {
                format!(
                    "({{ if (!({})) {{ fprintf(stderr, \"runtime error: assertion failed\\n\"); exit(1); }} }})",
                    codes[0]
                )
            } else if callee == "assert_eq" && args.len() == 2 && *ty == Ty::Void {
                let left_ty = value_ty(values, args[0])?;
                let right_ty = value_ty(values, args[1])?;
                if left_ty != right_ty || !supported(&left_ty, records) {
                    return Err(());
                }
                let equal =
                    helper(HelperRequest::Equality, &codes[0], &codes[1], &left_ty).ok_or(())?;
                format!(
                    "({{ if (!{equal}) {{ fprintf(stderr, \"runtime error: assertion failed: left != right\\n\"); exit(1); }} }})"
                )
            } else if let Some(variant) = enum_variant(ty, callee, variants, records) {
                if variant.fields.len() != args.len()
                    || variant.fields.is_empty()
                    || !args.iter().all(|value| {
                        let Ok(arg_ty) = value_ty(values, *value) else {
                            return false;
                        };
                        supported(&arg_ty, records)
                    })
                {
                    return Err(());
                }
                let enum_name = enum_name(ty, records).ok_or(())?;
                let mut setup = Vec::new();
                let mut fields = Vec::with_capacity(variant.fields.len());
                for (index, (((field, field_c_type), code), value)) in variant
                    .fields
                    .iter()
                    .zip(codes.iter())
                    .zip(args.iter())
                    .enumerate()
                {
                    let arg_ty = value_ty(values, *value)?;
                    let actual_c_type = c_type(&arg_ty, records)?;
                    if actual_c_type != *field_c_type {
                        return Err(());
                    }
                    if retain_payload(code, &arg_ty, records).is_some() {
                        let temp = format!("__ostrin_enum_arg_{index}");
                        setup.push(format!("{actual_c_type} {temp} = {code};"));
                        if let Some(retain) = retain_payload(&temp, &arg_ty, records) {
                            setup.push(format!("{retain};"));
                        }
                        fields.push(format!(
                            ".{field} = {}",
                            crate::codegen::enum_field_init(&temp, &enum_name, field_c_type)
                        ));
                    } else {
                        fields.push(format!(
                            ".{field} = {}",
                            crate::codegen::enum_field_init(code, &enum_name, field_c_type)
                        ));
                    }
                }
                let value = format!(
                    "(({enum_name}){{ .tag = {}, .data.{} = {{ {} }} }})",
                    variant.tag,
                    variant.name,
                    fields.join(", ")
                );
                if setup.is_empty() {
                    value
                } else {
                    format!("({{ {} {value}; }})", setup.join(" "))
                }
            } else {
                return Err(());
            };
            if let Some(dst) = dst {
                if *ty == Ty::Void {
                    return Err(());
                }
                out.push_str(&format!("    {} = {call};\n", value_name(*dst)));
            } else {
                if *ty != Ty::Void {
                    return Err(());
                }
                out.push_str(&format!("    {call};\n"));
            }
        }
        IrInstr::ClosureCall {
            dst,
            callee,
            args,
            ty,
        } => {
            let Ty::Fn(params, ret) = value_ty(values, *callee)? else {
                return Err(());
            };
            if *ret != *ty || params.len() != args.len() || !supported(ty, records) {
                return Err(());
            }
            for (param, arg) in params.iter().zip(args) {
                if value_ty(values, *arg)? != *param || !supported(param, records) {
                    return Err(());
                }
            }
            let closure = value_code(values, *callee)?;
            let fn_type = closure_fn_type(&params, &ret, records)?;
            let mut call_args = Vec::with_capacity(args.len() + 1);
            call_args.push(format!("{closure}.env"));
            for arg in args {
                call_args.push(value_code(values, *arg)?);
            }
            let call = format!(
                "({{ OstrinClosure __ostrin_closure = {closure}; (({fn_type})__ostrin_closure.fn)({}); }})",
                call_args.join(", ")
            );
            if let Some(dst) = dst {
                if *ty == Ty::Void {
                    return Err(());
                }
                out.push_str(&format!("    {} = {call};\n", value_name(*dst)));
            } else {
                if *ty != Ty::Void {
                    return Err(());
                }
                out.push_str(&format!("    {call};\n"));
            }
        }
        IrInstr::ClosureMake {
            dst,
            closure,
            captures,
            ty,
        } => {
            let Ty::Fn(_, _) = ty else { return Err(()) };
            let helper = closure_helpers.get(closure).ok_or(())?;
            if helper.captures.len() != captures.len() {
                return Err(());
            }
            for ((_, capture_ty), capture) in helper.captures.iter().zip(captures) {
                if value_ty(values, *capture)? != *capture_ty || !supported(capture_ty, records) {
                    return Err(());
                }
            }
            let env = if let (Some(env_type), Some(drop_name)) =
                (&helper.env_type, &helper.drop_name)
            {
                let mut init = String::new();
                for ((name, capture_ty), capture) in helper.captures.iter().zip(captures) {
                    let field = format!("__ce->{name}");
                    init.push_str(&format!("{field} = {}; ", value_code(values, *capture)?));
                    if let Some(retain) = retain_payload(&field, capture_ty, records) {
                        init.push_str(&retain);
                        init.push_str("; ");
                    }
                }
                format!(
                    "({{ {env_type}* __ce = ({env_type}*)ostrin_calloc_with_drop(1, sizeof *__ce, (void (*)(void*)){drop_name}); {init}(void*)__ce; }})"
                )
            } else if helper.captures.is_empty() {
                "NULL".to_string()
            } else {
                return Err(());
            };
            out.push_str(&format!(
                "    {} = ((OstrinClosure){{ (void*){}, {} }});\n",
                value_name(*dst),
                helper.adapter,
                env
            ));
        }
        IrInstr::PatternTest {
            dst,
            subject,
            pattern,
            enum_tests,
            scalar_tests,
        } => {
            let subject_ty = value_ty(values, *subject)?;
            let subject = value_code(values, *subject)?;
            let test = match &subject_ty {
                Ty::Applied(name, args)
                    if name == "Option"
                        && args.len() == 1
                        && option_supported(&args[0], records) =>
                {
                    if pattern == "Ident(\"None\")" {
                        format!("!({subject}).has")
                    } else if pattern.starts_with("Variant(\"Some\",") {
                        format!("({subject}).has")
                    } else {
                        return Err(());
                    }
                }
                Ty::Applied(name, args)
                    if name == "Result"
                        && args.len() == 2
                        && result_supported(&args[0], &args[1], records) =>
                {
                    if pattern.starts_with("Variant(\"Ok\",") {
                        format!("({subject}).ok")
                    } else if pattern.starts_with("Variant(\"Err\",") {
                        format!("!({subject}).ok")
                    } else {
                        return Err(());
                    }
                }
                _ if pattern == "Wildcard" => "true".to_string(),
                _ if matches!(
                    subject_ty,
                    Ty::Int | Ty::Float | Ty::Float32 | Ty::Sized(_) | Ty::Bool | Ty::String
                ) && !scalar_tests.is_empty() =>
                {
                    scalar_tests
                        .iter()
                        .map(|test| {
                            direct_scalar_pattern_code(&subject, &subject_ty, test).ok_or(())
                        })
                        .collect::<Result<Vec<_>, _>>()?
                        .join(" && ")
                }
                _ if is_plain_enum(&subject_ty, records)
                    && (is_simple_enum_pattern(pattern) || !scalar_tests.is_empty())
                    && (pattern_constructor_name(pattern).is_some()
                        || !enum_tests.is_empty()
                        || !scalar_tests.is_empty()) =>
                {
                    let mut conditions = Vec::with_capacity(enum_tests.len() + scalar_tests.len());
                    if enum_tests.is_empty() && scalar_tests.is_empty() {
                        let name = pattern_constructor_name(pattern).ok_or(())?;
                        let variant =
                            enum_variant(&subject_ty, name, variants, records).ok_or(())?;
                        conditions.push(format!("({subject}).tag == {}", variant.tag));
                    }
                    for (path, name) in enum_tests {
                        let (projected, projected_ty) = nested_enum_projection_code(
                            &subject,
                            &subject_ty,
                            path,
                            variants,
                            records,
                        )
                        .ok_or(())?;
                        let variant =
                            enum_variant(&projected_ty, name, variants, records).ok_or(())?;
                        if path.is_empty()
                            && pattern.starts_with("Ident(\"")
                            && !variant.fields.is_empty()
                        {
                            return Err(());
                        }
                        conditions.push(format!("({projected}).tag == {}", variant.tag));
                    }
                    for scalar_test in scalar_tests {
                        conditions.push(
                            enum_scalar_pattern_code(
                                &subject,
                                &subject_ty,
                                scalar_test,
                                variants,
                                records,
                            )
                            .ok_or(())?,
                        );
                    }
                    conditions.join(" && ")
                }
                _ if pattern.starts_with("Ident(\"") => "true".to_string(),
                _ if record_pattern_type(pattern, &subject_ty, records).is_some() => {
                    // A checked record pattern has a single concrete record
                    // type, so its runtime test is true. Field names and
                    // binding types are validated by `PatternBind` below.
                    "true".to_string()
                }
                _ => return Err(()),
            };
            out.push_str(&format!("    {} = {test};\n", value_name(*dst)));
        }
        IrInstr::PatternBind {
            dst,
            subject,
            path,
            ty,
            ..
        } => {
            let subject_ty = value_ty(values, *subject)?;
            let (code, bound_ty) = if path.is_empty() {
                (value_code(values, *subject)?, subject_ty)
            } else {
                match &subject_ty {
                    Ty::Applied(name, args)
                        if name == "Option"
                            && args.len() == 1
                            && option_supported(&args[0], records)
                            && path.len() == 1 =>
                    {
                        (
                            format!("({}).value", value_code(values, *subject)?),
                            args[0].clone(),
                        )
                    }
                    Ty::Applied(name, args)
                        if name == "Result"
                            && args.len() == 2
                            && result_supported(&args[0], &args[1], records)
                            && path.len() == 2 =>
                    {
                        let field = match path[0].as_str() {
                            "Ok" => ("value", args[0].clone()),
                            "Err" => ("error", args[1].clone()),
                            _ => return Err(()),
                        };
                        (
                            format!("({}).{}", value_code(values, *subject)?, field.0),
                            field.1,
                        )
                    }
                    _ if is_plain_enum(&subject_ty, records)
                        && path
                            .iter()
                            .all(|part| part.starts_with("__ostrin_enum_field__"))
                        && !path.is_empty()
                        && supported(ty, records) =>
                    {
                        let code = nested_enum_field_code(
                            &value_code(values, *subject)?,
                            &subject_ty,
                            path,
                            ty,
                            variants,
                            records,
                        )
                        .ok_or(())?;
                        (code, ty.clone())
                    }
                    _ if is_plain_enum(&subject_ty, records)
                        && path.len() == 1
                        && supported(ty, records) =>
                    {
                        let enum_name = enum_name(&subject_ty, records).ok_or(())?;
                        let mut matches = variants
                            .iter()
                            .filter(|((name, _), variant)| {
                                name == &enum_name
                                    && variant.fields.iter().any(|(field, _)| field == &path[0])
                            })
                            .collect::<Vec<_>>();
                        if matches.is_empty() {
                            matches = variants
                                .iter()
                                .filter(|((name, _), variant)| {
                                    name == &enum_name && variant.fields.len() == 1
                                })
                                .collect::<Vec<_>>();
                        }
                        if matches.len() != 1 {
                            return Err(());
                        }
                        let variant = matches[0].1;
                        let field = variant.fields.first().ok_or(())?;
                        let code = crate::codegen::enum_field_value(
                            &format!(
                                "({}).data.{}.{}",
                                value_code(values, *subject)?,
                                variant.name,
                                field.0
                            ),
                            &enum_name,
                            &field.1,
                        );
                        (code, ty.clone())
                    }
                    _ if path.len() == 1
                        && record_pattern_scalar(ty)
                        && record_name(&subject_ty, records).is_some_and(|record| {
                            records
                                .get(&record)
                                .is_some_and(|fields| fields.iter().any(|field| field == &path[0]))
                        }) =>
                    {
                        (
                            format!("({})->{}", value_code(values, *subject)?, path[0]),
                            ty.clone(),
                        )
                    }
                    _ => return Err(()),
                }
            };
            if bound_ty != *ty {
                return Err(());
            }
            if *ty == Ty::Void {
                // A Void binding has no storage: Void values are never declared, and nothing reads the binding.
                // The projection is evaluated only to keep the source expression referenced, as the other arms do.
                out.push_str(&format!("    (void)({code});\n"));
            } else {
                out.push_str(&format!("    {} = {code};\n", value_name(*dst)));
            }
        }
        IrInstr::Phi { dst, incoming, ty } => {
            if !supported(ty, records) || *ty == Ty::Void || incoming.is_empty() {
                return Err(());
            }
            for (index, (predecessor, value)) in incoming.iter().enumerate() {
                let incoming_ty = value_ty(values, *value)?;
                if incoming_ty != *ty {
                    return Err(());
                }
                let keyword = if index == 0 { "if" } else { "else if" };
                out.push_str(&format!(
                    "    {keyword} (__ostrin_ir_pred == {predecessor}) {{ {} = {}; }}\n",
                    value_name(*dst),
                    value_code(values, *value)?
                ));
            }
            out.push_str("    else { abort(); }\n");
        }
        IrInstr::ChannelNew { dst, capacity, ty } => {
            let Ty::Applied(name, args) = ty else {
                return Err(());
            };
            if name != "Channel" || args.len() != 1 || !channel_supported(&args[0], records) {
                return Err(());
            }
            if let Some(capacity) = capacity {
                if value_ty(values, *capacity)? != Ty::Int {
                    return Err(());
                }
            }
            let channel_name = format!("Channel_{}", mangle_option_payload(&args[0], records));
            out.push_str(&format!(
                "    {} = {channel_name}_new();\n",
                value_name(*dst)
            ));
        }
        IrInstr::Spawn {
            dst, region, ty, ..
        } => {
            let Ty::Applied(name, args) = ty else {
                return Err(());
            };
            if name != "Task" || args.len() != 1 || !task_supported(&args[0], records) {
                return Err(());
            }
            let helper = spawn_helpers.get(region).ok_or(())?;
            let task_name = format!("Task_{}", mangle_task_payload(&args[0], records));
            let task = value_name(*dst);
            let env = if helper.captures.is_empty() {
                "NULL".to_string()
            } else {
                let env_type = helper.env_type.as_ref().ok_or(())?;
                let mut init = String::new();
                for (value, capture_ty) in &helper.captures {
                    init.push_str(&format!(
                        "__ce->__ir_v{value} = {}; ",
                        value_code(values, *value)?
                    ));
                    if let Some(retain) =
                        retain_payload(&format!("__ce->__ir_v{value}"), capture_ty, records)
                    {
                        init.push_str(&retain);
                        init.push_str("; ");
                    }
                }
                format!(
                    "({{ {env_type}* __ce = ({env_type}*)ostrin_alloc(sizeof *__ce); {init}(void*)__ce; }})"
                )
            };
            out.push_str(&format!(
                "    {task} = ({task_name}*)ostrin_calloc_with_drop(1, sizeof *{task}, (void (*)(void*)){task_name}_drop);\n"
            ));
            out.push_str(&format!(
                "    {task}->run = {}; {task}->env = {env}; {task}->drop_env = {}; {task}->group = ostrin_current_group();\n",
                helper.callback,
                helper.drop_env.as_deref().unwrap_or("NULL")
            ));
            out.push_str(&format!(
                "    ostrin_register_task({task}, {task_name}_poll, {task_name}_cancel_adapter);\n"
            ));
            out.push_str(&format!(
                "#if defined(OSTRIN_NATIVE_THREADS)\n    {task_name}_start({task});\n#endif\n"
            ));
        }
        IrInstr::ChannelSend { channel, value } => {
            let Ty::Applied(name, args) = value_ty(values, *channel)? else {
                return Err(());
            };
            if name != "Channel"
                || args.len() != 1
                || !channel_supported(&args[0], records)
                || value_ty(values, *value)? != args[0]
            {
                return Err(());
            }
            let channel_name = format!("Channel_{}", mangle_option_payload(&args[0], records));
            out.push_str(&format!(
                "    {channel_name}_send({}, {});\n",
                value_code(values, *channel)?,
                value_code(values, *value)?
            ));
        }
        IrInstr::ChannelReceive { dst, channel, ty } => {
            let Ty::Applied(channel_name, channel_args) = value_ty(values, *channel)? else {
                return Err(());
            };
            let Ty::Applied(option_name, option_args) = ty else {
                return Err(());
            };
            if channel_name != "Channel"
                || channel_args.len() != 1
                || option_name != "Option"
                || option_args.len() != 1
                || channel_args[0] != option_args[0]
                || !channel_supported(&channel_args[0], records)
            {
                return Err(());
            }
            let channel_c_name = format!(
                "Channel_{}",
                mangle_option_payload(&channel_args[0], records)
            );
            out.push_str(&format!(
                "    {} = {channel_c_name}_receive({});\n",
                value_name(*dst),
                value_code(values, *channel)?
            ));
        }
        IrInstr::ChannelClose { channel } => {
            let Ty::Applied(name, args) = value_ty(values, *channel)? else {
                return Err(());
            };
            if name != "Channel" || args.len() != 1 || !channel_supported(&args[0], records) {
                return Err(());
            }
            let channel_name = format!("Channel_{}", mangle_option_payload(&args[0], records));
            out.push_str(&format!(
                "    {channel_name}_close({});\n",
                value_code(values, *channel)?
            ));
        }
        IrInstr::TaskJoin { dst, task, ty } => {
            let Ty::Applied(name, args) = value_ty(values, *task)? else {
                return Err(());
            };
            if name != "Task"
                || args.len() != 1
                || args[0] != *ty
                || !task_supported(&args[0], records)
            {
                return Err(());
            }
            let task_name = format!("Task_{}", mangle_task_payload(&args[0], records));
            let call = format!("{task_name}_join({})", value_code(values, *task)?);
            if *ty == Ty::Void {
                out.push_str(&format!("    {call};\n"));
            } else {
                out.push_str(&format!("    {} = {call};\n", value_name(*dst)));
            }
        }
        IrInstr::Retain { value } => {
            let ty = value_ty(values, *value)?;
            match ty {
                Ty::Dyn(_) => {
                    let code = value_code(values, *value)?;
                    out.push_str(&format!(
                        "    if (({code}).vtable && ({code}).vtable->retain) {{ ({code}).vtable->retain(({code}).self); }}\n"
                    ));
                }
                Ty::Quantity(_) => {
                    out.push_str(&format!(
                        "    ostrin_qty_retain({});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::String | Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) => {
                    out.push_str(&format!(
                        "    ostrin_retain((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Applied(name, args)
                    if name == "Array" && args.len() == 1 && array_supported(&ty) =>
                {
                    out.push_str(&format!(
                        "    ostrin_retain((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Named(name) if name == "Rng" => {
                    out.push_str(&format!(
                        "    ostrin_retain((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Named(name) if records.contains_key(&name) => {
                    out.push_str(&format!(
                        "    ostrin_retain((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Applied(_, _) if record_name(&ty, records).is_some() => {
                    out.push_str(&format!(
                        "    ostrin_retain((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Applied(name, args)
                    if name == "Channel"
                        && args.len() == 1
                        && channel_supported(&args[0], records) =>
                {
                    out.push_str(&format!(
                        "    ostrin_retain((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Applied(name, args)
                    if name == "Task" && args.len() == 1 && task_supported(&args[0], records) =>
                {
                    out.push_str(&format!(
                        "    ostrin_retain((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Applied(name, args)
                    if name == "Option"
                        && args.len() == 1
                        && option_managed_payload(&args[0], records) =>
                {
                    let code = value_code(values, *value)?;
                    let retain =
                        retain_payload(&format!("({code}).value"), &args[0], records).ok_or(())?;
                    out.push_str(&format!("    if (({code}).has) {{ {retain}; }}\n"));
                }
                Ty::Applied(name, args)
                    if name == "Result"
                        && args.len() == 2
                        && result_supported(&args[0], &args[1], records) =>
                {
                    let code = value_code(values, *value)?;
                    let ok = retain_payload(&format!("({code}).value"), &args[0], records);
                    let err = retain_payload(&format!("({code}).error"), &args[1], records);
                    if ok.is_some() || err.is_some() {
                        out.push_str(&format!(
                            "    if (({code}).ok) {{ {}; }} else {{ {}; }}\n",
                            ok.unwrap_or_default(),
                            err.unwrap_or_default()
                        ));
                    }
                }
                Ty::Named(_) if is_plain_enum(&ty, records) => {
                    if let Some(retain) = retain_payload(&value_code(values, *value)?, &ty, records)
                    {
                        out.push_str(&format!("    {retain};\n"));
                    }
                }
                Ty::Applied(_, _) if is_plain_enum(&ty, records) => {
                    if let Some(retain) = retain_payload(&value_code(values, *value)?, &ty, records)
                    {
                        out.push_str(&format!("    {retain};\n"));
                    }
                }
                Ty::Fn(_, _) => {
                    out.push_str(&format!(
                        "    ostrin_retain((void*)({}).env);\n",
                        value_code(values, *value)?
                    ));
                }
                _ => return Err(()),
            }
        }
        IrInstr::Release { value } => {
            let ty = value_ty(values, *value)?;
            match ty {
                Ty::Dyn(_) => {
                    let code = value_code(values, *value)?;
                    out.push_str(&format!(
                        "    if (({code}).vtable && ({code}).vtable->release) {{ ({code}).vtable->release(({code}).self); }}\n"
                    ));
                }
                Ty::Quantity(_) => {
                    out.push_str(&format!(
                        "    ostrin_qty_release({});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::String | Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) => {
                    let code = value_code(values, *value)?;
                    out.push_str(&format!("    ostrin_release((void*){code});\n"));
                    // `select` ends by releasing its list of channels, and a task can be cancelled there.
                    if matches!(&ty, Ty::List(item) if matches!(&**item, Ty::Applied(name, _) if name == "Channel"))
                    {
                        out.push_str("    ostrin_task_checkpoint();\n");
                    }
                }
                Ty::Applied(name, args)
                    if name == "Array" && args.len() == 1 && array_supported(&ty) =>
                {
                    out.push_str(&format!(
                        "    ostrin_release((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Named(name) if name == "Rng" => {
                    out.push_str(&format!(
                        "    ostrin_release((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Named(name) if records.contains_key(&name) => {
                    out.push_str(&format!(
                        "    ostrin_release((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Applied(_, _) if record_name(&ty, records).is_some() => {
                    out.push_str(&format!(
                        "    ostrin_release((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Applied(name, args)
                    if name == "Channel"
                        && args.len() == 1
                        && channel_supported(&args[0], records) =>
                {
                    out.push_str(&format!(
                        "    ostrin_release((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Applied(name, args)
                    if name == "Task" && args.len() == 1 && task_supported(&args[0], records) =>
                {
                    out.push_str(&format!(
                        "    ostrin_release_owned((void*){});\n",
                        value_code(values, *value)?
                    ));
                }
                Ty::Applied(name, args)
                    if name == "Option"
                        && args.len() == 1
                        && option_managed_payload(&args[0], records) =>
                {
                    let code = value_code(values, *value)?;
                    let release =
                        release_payload(&format!("({code}).value"), &args[0], records).ok_or(())?;
                    out.push_str(&format!("    if (({code}).has) {{ {release}; }}\n"));
                }
                Ty::Applied(name, args)
                    if name == "Result"
                        && args.len() == 2
                        && result_supported(&args[0], &args[1], records) =>
                {
                    let code = value_code(values, *value)?;
                    let ok = release_payload(&format!("({code}).value"), &args[0], records);
                    let err = release_payload(&format!("({code}).error"), &args[1], records);
                    if ok.is_some() || err.is_some() {
                        out.push_str(&format!(
                            "    if (({code}).ok) {{ {}; }} else {{ {}; }}\n",
                            ok.unwrap_or_default(),
                            err.unwrap_or_default()
                        ));
                    }
                }
                Ty::Named(_) if is_plain_enum(&ty, records) => {
                    if let Some(release) =
                        release_payload(&value_code(values, *value)?, &ty, records)
                    {
                        out.push_str(&format!("    {release};\n"));
                    }
                }
                Ty::Applied(_, _) if is_plain_enum(&ty, records) => {
                    if let Some(release) =
                        release_payload(&value_code(values, *value)?, &ty, records)
                    {
                        out.push_str(&format!("    {release};\n"));
                    }
                }
                Ty::Fn(_, _) => {
                    out.push_str(&format!(
                        "    ostrin_release((void*)({}).env);\n",
                        value_code(values, *value)?
                    ));
                }
                _ => return Err(()),
            }
        }
        IrInstr::Opaque {
            dst: None,
            op,
            inputs,
            ty,
        } if inputs.is_empty() && *ty == Ty::Void => {
            if let Some(scope) = op
                .strip_prefix("scope_begin<")
                .and_then(|value| value.strip_suffix('>'))
            {
                let scope = scope.parse::<usize>().map_err(|_| ())?;
                out.push_str(&format!(
                    "    __ostrin_ir_scope_{scope} = ostrin_scope_begin();\n"
                ));
            } else if let Some(scope) = op
                .strip_prefix("scope_end<")
                .and_then(|value| value.strip_suffix('>'))
            {
                let scope = scope.parse::<usize>().map_err(|_| ())?;
                out.push_str(&format!(
                    "    ostrin_scope_end(__ostrin_ir_scope_{scope});\n"
                ));
            } else {
                return Err(());
            }
        }
        IrInstr::Opaque {
            dst: Some(dst),
            op,
            inputs,
            ty,
        } if *ty == Ty::Bool
            && inputs.len() == 3
            && matches!(op.as_str(), "within<To>" | "within<Until>") =>
        {
            let value = inputs[0];
            let start = inputs[1];
            let end = inputs[2];
            if !quantity(&value_ty(values, value)?)
                || !quantity(&value_ty(values, start)?)
                || !quantity(&value_ty(values, end)?)
            {
                return Err(());
            }
            let value = value_code(values, value)?;
            let start = value_code(values, start)?;
            let end = value_code(values, end)?;
            let upper = if op == "within<To>" { "<= 0" } else { "< 0" };
            out.push_str(&format!(
                "    {} = (ostrin_qty_cmp({value}, {start}) >= 0 && ostrin_qty_cmp({value}, {end}) {upper});\n",
                value_name(*dst)
            ));
        }
        IrInstr::Opaque {
            dst: Some(dst),
            op,
            inputs,
            ty,
        } if inputs.len() == 3
            && matches!(op.as_str(), "index_range<To>" | "index_range<Until>")
            && matches!(ty, Ty::Applied(name, args) if name == "Array" && args.len() == 1)
            && *ty == value_ty(values, inputs[0])? =>
        {
            let object_ty = value_ty(values, inputs[0])?;
            let Some(element) = array_element(&object_ty) else {
                return Err(());
            };
            if value_ty(values, inputs[1])? != Ty::Int || value_ty(values, inputs[2])? != Ty::Int {
                return Err(());
            }
            let array_c_name = array_name(&object_ty, records).ok_or(())?;
            let object = value_code(values, inputs[0])?;
            let start = value_code(values, inputs[1])?;
            let end = value_code(values, inputs[2])?;
            let end = if op == "index_range<To>" {
                format!("(({end}) + 1)")
            } else {
                end
            };
            let slice = format!("{array_c_name}_slice({object}, {start}, {end})");
            let code = if quantity(element) {
                format!(
                    "({{ Array_Float* __ostrin_q_slice = {slice}; ostrin_qa_tag(__ostrin_q_slice, {object}->unit); __ostrin_q_slice; }})"
                )
            } else {
                slice
            };
            out.push_str(&format!("    {} = {code};\n", value_name(*dst)));
        }
        IrInstr::Opaque {
            dst: Some(dst),
            op,
            inputs,
            ty,
        } if *ty == Ty::Bool && op == "approximately" && inputs.len() == 3 => {
            let as_f64 = |value: ValueId| -> Bail<String> {
                let code = value_code(values, value)?;
                match value_ty(values, value)? {
                    Ty::Quantity(_) => Ok(format!("({code}).v")),
                    Ty::Int | Ty::Float => Ok(format!("(double)({code})")),
                    _ => Err(()),
                }
            };
            let value = as_f64(inputs[0])?;
            let expected = as_f64(inputs[1])?;
            let tolerance = as_f64(inputs[2])?;
            out.push_str(&format!(
                "    {} = (fabs(({value}) - ({expected})) <= ({tolerance}));\n",
                value_name(*dst)
            ));
        }
        IrInstr::Opaque {
            dst: Some(dst),
            op,
            inputs,
            ty,
        } if inputs.len() == 1
            && op
                .strip_prefix("as<")
                .and_then(|unit| unit.strip_suffix('>'))
                .is_some_and(|_| matches!(array_element(ty), Some(Ty::Quantity(_)))) =>
        {
            let unit = op
                .strip_prefix("as<")
                .and_then(|unit| unit.strip_suffix('>'))
                .ok_or(())?;
            let source_ty = value_ty(values, inputs[0])?;
            let source = value_code(values, inputs[0])?;
            let code = match array_element(&source_ty) {
                Some(Ty::Quantity(_)) => {
                    format!(
                        "ostrin_qa_as({source}, {})",
                        crate::codegen::c_string_literal(unit)
                    )
                }
                Some(Ty::Float) => format!(
                    "ostrin_qa_tag(ostrin_qa_copy({source}), {})",
                    crate::codegen::c_string_literal(unit)
                ),
                _ => return Err(()),
            };
            out.push_str(&format!("    {} = {code};\n", value_name(*dst)));
        }
        IrInstr::Opaque {
            dst: Some(dst),
            op,
            inputs,
            ty,
        } if inputs.len() == 1
            && matches!(op.as_str(), "as<Float>" | "as<Float32>")
            && matches!(ty, Ty::Float | Ty::Float32) =>
        {
            let source_ty = value_ty(values, inputs[0])?;
            if !scalar(&source_ty) || source_ty == Ty::Void || source_ty == Ty::String {
                return Err(());
            }
            let source = value_code(values, inputs[0])?;
            let cast = if *ty == Ty::Float {
                format!("((double)({source}))")
            } else {
                format!("((float)({source}))")
            };
            out.push_str(&format!("    {} = {cast};\n", value_name(*dst)));
        }
        IrInstr::Opaque {
            dst: Some(dst),
            op,
            inputs,
            ty,
        } if inputs.len() == 1
            && op
                .strip_prefix("as<")
                .and_then(|target| target.strip_suffix('>'))
                .is_some_and(|target| {
                    matches!(target, "Int" | "Int64")
                        || crate::ast::IntKind::from_name(target).is_some()
                }) =>
        {
            let Some(target_name) = op
                .strip_prefix("as<")
                .and_then(|target| target.strip_suffix('>'))
            else {
                return Err(());
            };
            let target_ty = match target_name {
                "Int" | "Int64" => Ty::Int,
                other => crate::ast::IntKind::from_name(other)
                    .map(Ty::Sized)
                    .ok_or(())?,
            };
            if *ty != target_ty {
                return Err(());
            }
            let source_ty = value_ty(values, inputs[0])?;
            let source = value_code(values, inputs[0])?;
            let cast = integer_conversion_code(&source, &source_ty, &target_ty)?;
            out.push_str(&format!("    {} = {cast};\n", value_name(*dst)));
        }
        IrInstr::Opaque {
            dst: Some(dst),
            op,
            inputs,
            ty,
        } if quantity(ty) && inputs.len() == 1 => {
            let input = inputs[0];
            let source_ty = value_ty(values, input)?;
            let source = value_code(values, input)?;
            if let Some(unit) = op
                .strip_prefix("unit<")
                .and_then(|unit| unit.strip_suffix('>'))
            {
                let value = if quantity(&source_ty) {
                    format!("({source}).v")
                } else if scalar(&source_ty) {
                    format!("(double)({source})")
                } else {
                    return Err(());
                };
                out.push_str(&format!(
                    "    {} = ((Qty){{ {value}, {} }});\n",
                    value_name(*dst),
                    crate::codegen::c_string_literal(unit)
                ));
            } else if let Some(unit) = op
                .strip_prefix("as<")
                .and_then(|unit| unit.strip_suffix('>'))
            {
                let value = if quantity(&source_ty) {
                    format!(
                        "ostrin_convert(({source}).v, ({source}).u, {})",
                        crate::codegen::c_string_literal(unit)
                    )
                } else if scalar(&source_ty) {
                    format!("(double)({source})")
                } else {
                    return Err(());
                };
                out.push_str(&format!(
                    "    {} = ((Qty){{ {value}, {} }});\n",
                    value_name(*dst),
                    crate::codegen::c_string_literal(unit)
                ));
            } else {
                return Err(());
            }
        }
        _ => return Err(()),
    }
    Ok(())
}

/// The code of one instruction. In a program with tasks it also says what the function holds meanwhile, for
/// `cancel_cleanup` to keep when a task can stop there.
fn emit_block_instruction(
    function: &IrFunction,
    held: &HeldValues,
    at: (usize, usize),
    values: &Values,
    known_functions: &FunctionNames,
    methods: &MethodNames,
    records: &RecordFields,
    variants: &VariantFields,
    dyn_methods: &DynTraitMethods,
    dyn_implementations: &DynImplementations,
    spawn_helpers: &SpawnHelpers,
    closure_helpers: &ClosureHelpers,
    helper: &mut HelperGenerator<'_>,
    out: &mut String,
) -> Bail<()> {
    let instruction = &function.blocks[at.0].instructions[at.1];
    let mut emit = |instruction: &IrInstr, out: &mut String| {
        emit_instruction(
            instruction,
            values,
            &function.name,
            known_functions,
            methods,
            records,
            variants,
            dyn_methods,
            dyn_implementations,
            spawn_helpers,
            closure_helpers,
            helper,
            out,
        )
    };
    if !crate::cancel_cleanup::active() {
        return emit(instruction, out);
    }
    let mut code = String::new();
    emit(instruction, &mut code)?;
    if !code.contains('(') {
        out.push_str(&code);
        return Ok(());
    }
    let mut notes = Vec::new();
    for value in held.get(&at).into_iter().flatten() {
        let ty = value_ty(values, *value)?;
        let mut release = String::new();
        if !crate::ownership::requires_management(&ty)
            || emit(&IrInstr::Release { value: *value }, &mut release).is_err()
            || release.trim().is_empty()
        {
            continue;
        }
        notes.push((
            c_type(&ty, records)?,
            value_code(values, *value)?,
            release.replace("    ostrin_task_checkpoint();\n", ""),
        ));
    }
    out.push_str(&crate::cancel_cleanup::mark_instruction(&code, &notes));
    Ok(())
}

type HeldValues = HashMap<(usize, usize), Vec<ValueId>>;

fn held_values(function: &IrFunction) -> HeldValues {
    if crate::cancel_cleanup::active() {
        crate::cancel_cleanup::owned_at_instructions(function)
    } else {
        HeldValues::new()
    }
}

fn block_label(block: usize) -> String {
    format!("__ostrin_ir_bb{block}")
}

fn emit_terminator(
    function: &IrFunction,
    block: usize,
    terminator: &IrTerminator,
    values: &Values,
    out: &mut String,
) -> Bail<()> {
    let valid_target = |target: usize| target < function.blocks.len();
    match terminator {
        IrTerminator::Goto(target) => {
            if !valid_target(*target) {
                return Err(());
            }
            out.push_str(&format!(
                "    __ostrin_ir_pred = {block}; goto {};\n",
                block_label(*target)
            ));
        }
        IrTerminator::Branch {
            condition,
            then_block,
            else_block,
        } => {
            if !valid_target(*then_block) || !valid_target(*else_block) {
                return Err(());
            }
            if value_ty(values, *condition)? != Ty::Bool {
                return Err(());
            }
            let condition = value_code(values, *condition)?;
            out.push_str(&format!(
                "    if ({condition}) {{ __ostrin_ir_pred = {block}; goto {}; }} else {{ __ostrin_ir_pred = {block}; goto {}; }}\n",
                block_label(*then_block),
                block_label(*else_block)
            ));
        }
        IrTerminator::Return(value) => match value {
            Some(value) => {
                let ty = value_ty(values, *value)?;
                if ty != function.ret {
                    return Err(());
                }
                if ty == Ty::Void {
                    out.push_str("    return;\n");
                } else {
                    out.push_str(&format!("    return {};\n", value_code(values, *value)?));
                }
            }
            None if function.ret == Ty::Void => out.push_str("    return;\n"),
            None => return Err(()),
        },
        IrTerminator::Unreachable => out.push_str("    abort();\n"),
        IrTerminator::RegionReturn(_) => return Err(()),
    }
    Ok(())
}

fn emit_region_terminator(
    block: BlockId,
    terminator: &IrTerminator,
    region_blocks: &HashSet<BlockId>,
    values: &Values,
    result_ty: &Ty,
    captures: &[(ValueId, Ty)],
    records: &RecordFields,
    out: &mut String,
) -> Bail<()> {
    let valid_target = |target: BlockId| region_blocks.contains(&target);
    match terminator {
        IrTerminator::Goto(target) => {
            if !valid_target(*target) {
                return Err(());
            }
            out.push_str(&format!(
                "    __ostrin_ir_pred = {block}; goto {};\n",
                block_label(*target)
            ));
        }
        IrTerminator::Branch {
            condition,
            then_block,
            else_block,
        } => {
            if !valid_target(*then_block)
                || !valid_target(*else_block)
                || value_ty(values, *condition)? != Ty::Bool
            {
                return Err(());
            }
            let condition = value_code(values, *condition)?;
            out.push_str(&format!(
                "    if ({condition}) {{ __ostrin_ir_pred = {block}; goto {}; }} else {{ __ostrin_ir_pred = {block}; goto {}; }}\n",
                block_label(*then_block),
                block_label(*else_block)
            ));
        }
        IrTerminator::RegionReturn(value) => match value {
            Some(value) => {
                if value_ty(values, *value)? != *result_ty {
                    return Err(());
                }
                if *result_ty == Ty::Void {
                    out.push_str("    return;\n");
                } else {
                    let return_code = value_code(values, *value)?;
                    if captures.iter().any(|(captured, _)| *captured == *value)
                        && retain_payload(&return_code, result_ty, records).is_some()
                    {
                        out.push_str(&format!(
                            "    {};\n",
                            retain_payload(&return_code, result_ty, records).ok_or(())?
                        ));
                    }
                    out.push_str(&format!("    return {return_code};\n"));
                }
            }
            None if *result_ty == Ty::Void => out.push_str("    return;\n"),
            None => return Err(()),
        },
        IrTerminator::Unreachable => out.push_str("    abort();\n"),
        IrTerminator::Return(_) => return Err(()),
    }
    Ok(())
}

fn used_values(instruction: &IrInstr) -> Vec<ValueId> {
    match instruction {
        IrInstr::Move { source, .. } | IrInstr::DynBox { source, .. } => vec![*source],
        IrInstr::StoreLocal { value, .. } | IrInstr::LocalSet { value, .. } => vec![*value],
        IrInstr::Unary { operand, .. } => vec![*operand],
        IrInstr::Binary { left, right, .. } => vec![*left, *right],
        IrInstr::Call { args, .. } => args.clone(),
        IrInstr::ClosureCall { callee, args, .. } => std::iter::once(*callee)
            .chain(args.iter().copied())
            .collect(),
        IrInstr::ClosureMake { captures, .. } => captures.clone(),
        IrInstr::MethodCall { receiver, args, .. } | IrInstr::DynCall { receiver, args, .. } => {
            std::iter::once(*receiver)
                .chain(args.iter().copied())
                .collect()
        }
        IrInstr::Field { object, .. } => vec![*object],
        IrInstr::FieldStore { object, value, .. } => vec![*object, *value],
        IrInstr::Index { object, index, .. } => vec![*object, *index],
        IrInstr::Aggregate { fields, .. } => fields.clone(),
        IrInstr::IterInit { source, .. } => vec![*source],
        IrInstr::IterHasNext { iter, .. } | IrInstr::IterNext { iter, .. } => vec![*iter],
        IrInstr::PatternTest { subject, .. } | IrInstr::PatternBind { subject, .. } => {
            vec![*subject]
        }
        IrInstr::TryCheck { value, .. }
        | IrInstr::TryValue { value, .. }
        | IrInstr::TryError { value, .. }
        | IrInstr::TryErrorValue { value, .. } => vec![*value],
        IrInstr::Spawn { .. } => Vec::new(),
        IrInstr::ChannelNew { capacity, .. } => capacity.iter().copied().collect(),
        IrInstr::ChannelSend { channel, value } => vec![*channel, *value],
        IrInstr::ChannelReceive { channel, .. } => vec![*channel],
        IrInstr::ChannelClose { channel } => vec![*channel],
        IrInstr::TaskJoin { task, .. } => vec![*task],
        IrInstr::Phi { incoming, .. } => incoming.iter().map(|(_, value)| *value).collect(),
        IrInstr::Opaque { inputs, .. } => inputs.clone(),
        IrInstr::Retain { value } | IrInstr::Release { value } => vec![*value],
        IrInstr::Param { .. }
        | IrInstr::Const { .. }
        | IrInstr::Global { .. }
        | IrInstr::LocalGet { .. } => Vec::new(),
    }
}

fn terminator_values(terminator: &IrTerminator) -> Vec<ValueId> {
    match terminator {
        IrTerminator::Branch { condition, .. } => vec![*condition],
        IrTerminator::Return(Some(value)) | IrTerminator::RegionReturn(Some(value)) => vec![*value],
        IrTerminator::Goto(_)
        | IrTerminator::Return(None)
        | IrTerminator::RegionReturn(None)
        | IrTerminator::Unreachable => Vec::new(),
    }
}

fn reachable_region_blocks(function: &IrFunction, root: BlockId) -> Bail<Vec<BlockId>> {
    let mut pending = vec![root];
    let mut seen = HashSet::new();
    while let Some(block_id) = pending.pop() {
        if !seen.insert(block_id) {
            continue;
        }
        let block = function.blocks.get(block_id).ok_or(())?;
        let terminator = block.terminator.as_ref().ok_or(())?;
        match terminator {
            IrTerminator::Goto(target) => pending.push(*target),
            IrTerminator::Branch {
                then_block,
                else_block,
                ..
            } => {
                pending.push(*then_block);
                pending.push(*else_block);
            }
            IrTerminator::RegionReturn(_) | IrTerminator::Unreachable => {}
            IrTerminator::Return(_) => return Err(()),
        }
    }
    let mut blocks: Vec<_> = seen.into_iter().collect();
    blocks.sort_unstable();
    Ok(blocks)
}

fn build_closure_adapters(
    function: &IrFunction,
    known_functions: &FunctionNames,
    records: &RecordFields,
) -> Bail<Vec<(String, String)>> {
    let mut targets = HashSet::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let IrInstr::Global {
                name,
                ty: Ty::Fn(_, _),
                ..
            } = instruction
            {
                targets.insert(name.clone());
            }
        }
    }

    let mut adapters = Vec::new();
    let mut targets: Vec<_> = targets.into_iter().collect();
    targets.sort();
    for target in targets {
        let c_target = known_functions.get(&target).ok_or(())?;
        let adapter = closure_adapter_name(&function.name, &target);
        let Ty::Fn(params, ret) = function
            .blocks
            .iter()
            .flat_map(|block| block.instructions.iter())
            .find_map(|instruction| match instruction {
                IrInstr::Global { name, ty, .. } if *name == target => Some(ty.clone()),
                _ => None,
            })
            .ok_or(())?
        else {
            return Err(());
        };
        let c_params = params
            .iter()
            .enumerate()
            .map(|(index, ty)| Ok(format!("{} arg{index}", c_type(ty, records)?)))
            .collect::<Bail<Vec<_>>>()?;
        let signature = format!(
            "static {} {adapter}(void* __env{} )",
            c_type(&ret, records)?,
            if c_params.is_empty() {
                String::new()
            } else {
                format!(", {}", c_params.join(", "))
            }
        );
        let mut body = String::from("    (void)__env;\n");
        let call_args = (0..params.len())
            .map(|index| format!("arg{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        if ret.as_ref() == &Ty::Void {
            body.push_str(&format!("    {c_target}({call_args});\n"));
        } else {
            body.push_str(&format!("    return {c_target}({call_args});\n"));
        }
        adapters.push((signature, body));
    }
    Ok(adapters)
}

pub struct Generated {
    pub body: String,
    pub declarations: Vec<String>,
    pub helpers: Vec<(String, String)>,
}

fn build_spawn_helpers(
    function: &IrFunction,
    values: &Values,
    known_functions: &FunctionNames,
    methods: &MethodNames,
    records: &RecordFields,
    variants: &VariantFields,
    dyn_methods: &DynTraitMethods,
    dyn_implementations: &DynImplementations,
    spawn_helpers: &mut SpawnHelpers,
    closure_helpers: &ClosureHelpers,
    helper: &mut HelperGenerator<'_>,
) -> Bail<(Vec<String>, Vec<(String, String)>)> {
    let mut specs = Vec::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            let IrInstr::Spawn { region, ty, .. } = instruction else {
                continue;
            };
            let Ty::Applied(name, args) = ty else {
                return Err(());
            };
            if name != "Task" || args.len() != 1 || !task_supported(&args[0], records) {
                return Err(());
            }
            if spawn_helpers.contains_key(region) {
                return Err(());
            }
            let callback = format!(
                "ostrin_ir_task_{}_{}",
                crate::codegen::c_function_name(&function.name),
                region
            );
            spawn_helpers.insert(
                *region,
                SpawnHelper {
                    callback,
                    env_type: None,
                    drop_env: None,
                    captures: Vec::new(),
                },
            );
            specs.push((*region, args[0].clone()));
        }
    }

    specs.sort_by_key(|(region, _)| std::cmp::Reverse(*region));
    let held = held_values(function);
    let mut declarations = Vec::new();
    let mut helpers = Vec::with_capacity(specs.len());
    for (region, result_ty) in specs {
        let region_blocks = reachable_region_blocks(function, region)?;
        let region_set: HashSet<_> = region_blocks.iter().copied().collect();
        let mut definitions = HashSet::new();
        let mut has_return = false;
        for block_id in &region_blocks {
            let block = function.blocks.get(*block_id).ok_or(())?;
            for instruction in &block.instructions {
                if matches!(instruction, IrInstr::Param { .. }) {
                    return Err(());
                }
                if let Some((value, ty)) = defined_value(instruction) {
                    if !supported(&ty, records) || !definitions.insert(value) {
                        return Err(());
                    }
                }
            }
            if matches!(block.terminator, Some(IrTerminator::RegionReturn(_))) {
                has_return = true;
            }
        }
        if !has_return {
            return Err(());
        }
        let mut captured_values = HashSet::new();
        for block_id in &region_blocks {
            let block = function.blocks.get(*block_id).ok_or(())?;
            for instruction in &block.instructions {
                for value in used_values(instruction) {
                    if !definitions.contains(&value) {
                        captured_values.insert(value);
                    }
                }
                if let IrInstr::Spawn { region: nested, .. } = instruction {
                    let nested_helper = spawn_helpers.get(nested).ok_or(())?;
                    for (value, _) in &nested_helper.captures {
                        if !definitions.contains(value) {
                            captured_values.insert(*value);
                        }
                    }
                }
            }
            let terminator = block.terminator.as_ref().ok_or(())?;
            for value in terminator_values(terminator) {
                if !definitions.contains(&value) {
                    captured_values.insert(value);
                }
            }
        }
        captured_values.retain(|value| !definitions.contains(value));
        let mut captures: Vec<(ValueId, Ty)> = captured_values
            .into_iter()
            .map(|value| {
                values
                    .get(&value)
                    .map(|(_, ty)| (value, ty.clone()))
                    .ok_or(())
            })
            .collect::<Bail<Vec<_>>>()?;
        captures.sort_by_key(|(value, _)| *value);
        if captures
            .iter()
            .any(|(_, ty)| *ty == Ty::Void || !supported(ty, records))
        {
            return Err(());
        }
        for block_id in &region_blocks {
            let terminator = function.blocks[*block_id].terminator.as_ref().ok_or(())?;
            match terminator {
                IrTerminator::RegionReturn(Some(value))
                    if value_ty(values, *value)? != result_ty =>
                {
                    return Err(())
                }
                IrTerminator::RegionReturn(None) if result_ty != Ty::Void => return Err(()),
                _ => {}
            }
        }

        let helper_name = format!(
            "ostrin_ir_task_{}_{}",
            crate::codegen::c_function_name(&function.name),
            region
        );
        let env_type = (!captures.is_empty()).then(|| {
            format!(
                "OstrinIrTaskEnv_{}_{}",
                crate::codegen::c_function_name(&function.name),
                region
            )
        });
        let drop_name = env_type.as_ref().map(|_| {
            format!(
                "ostrin_ir_task_env_drop_{}_{}",
                crate::codegen::c_function_name(&function.name),
                region
            )
        });
        if let Some(env_type) = &env_type {
            let fields = captures
                .iter()
                .map(|(value, ty)| {
                    c_type(ty, records).map(|ctype| format!("{ctype} __ir_v{value};"))
                })
                .collect::<Bail<Vec<_>>>()?;
            declarations.push(format!(
                "typedef struct {{ {} }} {env_type};",
                fields.join(" ")
            ));
            declarations.push(format!(
                "static void {}(void* __env);",
                drop_name.as_deref().ok_or(())?
            ));
            let mut drop_body = format!("    {env_type}* __e = __env;\n");
            for (value, ty) in &captures {
                if let Some(release) = release_payload(&format!("__e->__ir_v{value}"), ty, records)
                {
                    drop_body.push_str("    ");
                    drop_body.push_str(&release);
                    drop_body.push_str(";\n");
                }
            }
            drop_body.push_str("    ostrin_release((void*)__env);\n");
            helpers.push((
                format!(
                    "static void {}(void* __env)",
                    drop_name.as_deref().ok_or(())?
                ),
                drop_body,
            ));
        }
        spawn_helpers.insert(
            region,
            SpawnHelper {
                callback: helper_name.clone(),
                env_type: env_type.clone(),
                drop_env: drop_name.clone(),
                captures: captures.clone(),
            },
        );
        let signature = format!(
            "static {} {helper_name}(void* __env)",
            c_type(&result_ty, records)?
        );
        let mut helper_values = values.clone();
        for (value, ty) in &captures {
            helper_values.insert(*value, (format!("__e->__ir_v{value}"), ty.clone()));
        }
        let mut body = if let Some(env_type) = &env_type {
            format!("    {env_type}* __e = __env;\n")
        } else {
            String::from("    (void)__env;\n")
        };
        let mut declarations: Vec<(ValueId, Ty)> = definitions
            .iter()
            .filter_map(|value| values.get(value).map(|(_, ty)| (*value, ty.clone())))
            .filter(|(_, ty)| *ty != Ty::Void)
            .collect();
        declarations.sort_by_key(|(value, _)| *value);
        for (value, ty) in declarations {
            body.push_str(&format!(
                "    {} {};\n",
                c_type(&ty, records)?,
                value_name(value)
            ));
        }
        let mut scopes = HashSet::new();
        for block_id in &region_blocks {
            let block = function.blocks.get(*block_id).ok_or(())?;
            for instruction in &block.instructions {
                if let IrInstr::Opaque { op, .. } = instruction {
                    if let Some(scope) = op
                        .strip_prefix("scope_begin<")
                        .and_then(|value| value.strip_suffix('>'))
                    {
                        scopes.insert(scope.parse::<usize>().map_err(|_| ())?);
                    }
                }
            }
        }
        let mut scopes: Vec<_> = scopes.into_iter().collect();
        scopes.sort_unstable();
        for scope in scopes {
            body.push_str(&format!(
                "    OstrinTaskGroup* __ostrin_ir_scope_{scope};\n"
            ));
        }
        body.push_str("    int __ostrin_ir_pred = -1;\n");
        body.push_str(&format!("    goto {};\n", block_label(region)));
        for block_id in &region_blocks {
            let block = function.blocks.get(*block_id).ok_or(())?;
            body.push_str(&format!("{}:\n", block_label(block.id)));
            let emitted =
                emit_parallel_phis(&block.instructions, &helper_values, records, &mut body)?;
            for index in emitted..block.instructions.len() {
                emit_block_instruction(
                    function,
                    &held,
                    (block.id, index),
                    &helper_values,
                    known_functions,
                    methods,
                    records,
                    variants,
                    dyn_methods,
                    dyn_implementations,
                    spawn_helpers,
                    closure_helpers,
                    helper,
                    &mut body,
                )?;
            }
            emit_region_terminator(
                block.id,
                block.terminator.as_ref().ok_or(())?,
                &region_set,
                &helper_values,
                &result_ty,
                &captures,
                records,
                &mut body,
            )?;
        }
        body.push_str("    abort();\n");
        helpers.push((signature, body));
    }
    Ok((declarations, helpers))
}

fn build_closure_helpers(
    function: &IrFunction,
    known_functions: &FunctionNames,
    methods: &MethodNames,
    records: &RecordFields,
    variants: &VariantFields,
    helper: &mut HelperGenerator<'_>,
) -> Bail<(ClosureHelpers, Vec<String>, Vec<(String, String)>)> {
    let mut closure_helpers = ClosureHelpers::new();
    let mut declarations = Vec::new();
    let mut helpers = Vec::new();

    for (index, closure) in function.closures.iter().enumerate() {
        if closure.captures.len() > closure.body.params.len()
            || closure
                .captures
                .iter()
                .zip(&closure.body.params)
                .any(|((name, ty), (body_name, body_ty))| name != body_name || ty != body_ty)
        {
            return Err(());
        }
        let (lowered_body_program, _) = crate::ownership::lower_linear(&crate::ir::IrProgram {
            functions: vec![closure.body.clone()],
        });
        let lowered_body = lowered_body_program
            .functions
            .into_iter()
            .next()
            .ok_or(())?;
        let generated = generate_with_helpers(
            &lowered_body,
            known_functions,
            methods,
            records,
            variants,
            helper,
        )
        .ok_or(())?;
        declarations.extend(generated.declarations);
        helpers.extend(generated.helpers);

        let base = crate::codegen::c_function_name(&closure.name);
        let body_name = format!("ostrin_ir_closure_body_{base}");
        let adapter = format!("ostrin_ir_closure_{base}");
        let env_type = (!closure.captures.is_empty()).then(|| format!("OstrinIrClosureEnv_{base}"));
        let drop_name = env_type
            .as_ref()
            .map(|_| format!("ostrin_ir_closure_drop_{base}"));

        let body_params = closure
            .body
            .params
            .iter()
            .map(|(name, ty)| Ok(format!("{} {name}", c_type(ty, records)?)))
            .collect::<Bail<Vec<_>>>()?;
        let body_param_list = if body_params.is_empty() {
            "void".to_string()
        } else {
            body_params.join(", ")
        };
        let body_signature = format!(
            "static {} {body_name}({body_param_list})",
            c_type(&closure.ret, records)?
        );
        declarations.push(format!("{body_signature};"));
        helpers.push((body_signature, generated.body));

        if let Some(env_type) = &env_type {
            let fields = closure
                .captures
                .iter()
                .map(|(name, ty)| Ok(format!("{} {name};", c_type(ty, records)?)))
                .collect::<Bail<Vec<_>>>()?;
            declarations.push(format!(
                "typedef struct {{ {} }} {env_type};",
                fields.join(" ")
            ));
            let drop_name = drop_name.as_deref().ok_or(())?;
            declarations.push(format!("static void {drop_name}(void* __env);"));
            let mut drop_body = format!("    {env_type}* __e = __env;\n");
            for (name, ty) in &closure.captures {
                if let Some(release) = release_payload(&format!("__e->{name}"), ty, records) {
                    drop_body.push_str("    ");
                    drop_body.push_str(&release);
                    drop_body.push_str(";\n");
                }
            }
            helpers.push((format!("static void {drop_name}(void* __env)"), drop_body));
        }

        let lambda_params = closure.body.params.iter().skip(closure.captures.len());
        let adapter_params = lambda_params
            .map(|(name, ty)| Ok(format!(", {} {name}", c_type(ty, records)?)))
            .collect::<Bail<Vec<_>>>()?
            .join("");
        let adapter_signature = format!(
            "static {} {adapter}(void* __env{adapter_params})",
            c_type(&closure.ret, records)?
        );
        declarations.push(format!("{adapter_signature};"));
        let mut adapter_body = String::new();
        if let Some(env_type) = &env_type {
            adapter_body.push_str(&format!("    {env_type}* __e = __env;\n"));
        } else {
            adapter_body.push_str("    (void)__env;\n");
        }
        let call_args = closure
            .captures
            .iter()
            .map(|(name, _)| {
                env_type
                    .as_ref()
                    .map(|_| format!("__e->{name}"))
                    .unwrap_or_else(|| name.clone())
            })
            .chain(
                closure
                    .body
                    .params
                    .iter()
                    .skip(closure.captures.len())
                    .map(|(name, _)| name.clone()),
            )
            .collect::<Vec<_>>()
            .join(", ");
        let call = format!("{body_name}({call_args})");
        if closure.ret == Ty::Void {
            adapter_body.push_str(&format!("    {call};\n"));
        } else {
            adapter_body.push_str(&format!("    return {call};\n"));
        }
        helpers.push((adapter_signature, adapter_body));

        closure_helpers.insert(
            index,
            ClosureHelper {
                adapter,
                env_type,
                drop_name,
                captures: closure.captures.clone(),
            },
        );
    }
    Ok((closure_helpers, declarations, helpers))
}

/// Emits an IR function when all of its values use a supported scalar or
/// collection representation and its CFG can be represented with ordinary C
/// labels and gotos.
#[allow(dead_code)]
pub fn generate(
    function: &IrFunction,
    known_functions: &FunctionNames,
    methods: &MethodNames,
    records: &RecordFields,
    variants: &VariantFields,
    show: &mut dyn FnMut(&str, &Ty) -> Option<String>,
) -> Option<String> {
    let mut helper = |request: HelperRequest, left: &str, _right: &str, ty: &Ty| match request {
        HelperRequest::Show => show(left, ty),
        HelperRequest::Equality | HelperRequest::Ordering | HelperRequest::Hash => None,
    };
    generate_with_helpers(
        function,
        known_functions,
        methods,
        records,
        variants,
        &mut helper,
    )
    .map(|generated| generated.body)
}

pub fn generate_with_helpers(
    function: &IrFunction,
    known_functions: &FunctionNames,
    methods: &MethodNames,
    records: &RecordFields,
    variants: &VariantFields,
    helper: &mut HelperGenerator<'_>,
) -> Option<Generated> {
    generate_with_dyn_metadata(
        function,
        known_functions,
        methods,
        records,
        variants,
        &DynTraitMethods::new(),
        &DynImplementations::new(),
        helper,
    )
}

pub fn generate_with_dyn_metadata(
    function: &IrFunction,
    known_functions: &FunctionNames,
    methods: &MethodNames,
    records: &RecordFields,
    variants: &VariantFields,
    dyn_methods: &DynTraitMethods,
    dyn_implementations: &DynImplementations,
    helper: &mut HelperGenerator<'_>,
) -> Option<Generated> {
    if function.entry >= function.blocks.len()
        || function
            .params
            .iter()
            .any(|(_, ty)| !supported(ty, records) || *ty == Ty::Void)
        || !supported(&function.ret, records)
    {
        return None;
    }
    if function
        .blocks
        .iter()
        .enumerate()
        .any(|(index, block)| block.id != index || block.terminator.is_none())
    {
        return None;
    }

    let values = match collect_values(function, records) {
        Ok(values) => values,
        Err(()) => return None,
    };
    let mut spawn_helpers = SpawnHelpers::new();
    let mut helper_declarations = Vec::new();
    let (closure_helpers, closure_declarations, mut helpers) = build_closure_helpers(
        function,
        known_functions,
        methods,
        records,
        variants,
        helper,
    )
    .ok()?;
    helper_declarations.extend(closure_declarations);
    helpers.extend(build_closure_adapters(function, known_functions, records).ok()?);
    let (spawn_declarations, spawn_helper_bodies) = build_spawn_helpers(
        function,
        &values,
        known_functions,
        methods,
        records,
        variants,
        dyn_methods,
        dyn_implementations,
        &mut spawn_helpers,
        &closure_helpers,
        helper,
    )
    .ok()?;
    helper_declarations.extend(spawn_declarations);
    helpers.extend(spawn_helper_bodies);
    let mut region_blocks = HashSet::new();
    for root in spawn_helpers.keys().copied() {
        region_blocks.extend(reachable_region_blocks(function, root).ok()?);
    }
    if function.blocks.iter().any(|block| {
        matches!(block.terminator, Some(IrTerminator::RegionReturn(_)))
            && !region_blocks.contains(&block.id)
    }) {
        return None;
    }
    let mut out = String::new();
    out.push_str("    int __ostrin_ir_pred = -1;\n");
    let mut scopes = HashSet::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let IrInstr::Opaque {
                dst: None,
                op,
                inputs,
                ty,
            } = instruction
            {
                if inputs.is_empty() && *ty == Ty::Void {
                    if let Some(scope) = op
                        .strip_prefix("scope_begin<")
                        .and_then(|value| value.strip_suffix('>'))
                    {
                        scopes.insert(scope.parse::<usize>().ok()?);
                    }
                }
            }
        }
    }
    let mut scopes: Vec<_> = scopes.into_iter().collect();
    scopes.sort_unstable();
    for scope in scopes {
        out.push_str(&format!(
            "    OstrinTaskGroup* __ostrin_ir_scope_{scope};\n"
        ));
    }
    let mut declarations: Vec<(ValueId, Ty)> = values
        .iter()
        .filter_map(|(value, (_, ty))| (*ty != Ty::Void).then_some((*value, ty.clone())))
        .collect();
    declarations.sort_by_key(|(value, _)| *value);
    for (value, ty) in declarations {
        out.push_str(&format!(
            "    {} {};\n",
            c_type(&ty, records).ok()?,
            value_name(value)
        ));
    }
    let slots: std::collections::BTreeMap<usize, &Ty> = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            IrInstr::LocalSet { slot, ty, .. } => Some((*slot, ty)),
            _ => None,
        })
        .collect();
    for (slot, ty) in slots {
        out.push_str(&format!(
            "    {} __ir_s{slot};\n",
            c_type(ty, records).ok()?
        ));
    }
    out.push_str(&format!("    goto {};\n", block_label(function.entry)));
    let held = held_values(function);

    for block in &function.blocks {
        if region_blocks.contains(&block.id) {
            continue;
        }
        out.push_str(&format!("{}:\n", block_label(block.id)));
        let emitted = emit_parallel_phis(&block.instructions, &values, records, &mut out).ok()?;
        for index in emitted..block.instructions.len() {
            if emit_block_instruction(
                function,
                &held,
                (block.id, index),
                &values,
                known_functions,
                methods,
                records,
                variants,
                dyn_methods,
                dyn_implementations,
                &spawn_helpers,
                &closure_helpers,
                helper,
                &mut out,
            )
            .is_err()
            {
                return None;
            }
        }
        emit_terminator(
            function,
            block.id,
            block.terminator.as_ref()?,
            &values,
            &mut out,
        )
        .ok()?;
    }
    // Every legal edge above terminates, but keep the C function well-formed
    // even if a future IR terminator gains a fall-through representation.
    out.push_str("    abort();\n");
    Some(Generated {
        body: out,
        declarations: helper_declarations,
        helpers,
    })
}

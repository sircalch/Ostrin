use crate::ast::*;

#[derive(Debug, Clone)]
pub struct Symbol {
    pub kind: &'static str,
    pub name: String,
    pub detail: String,
    pub span: Span,
    pub source_file: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MemberSymbol {
    pub owner: String,
    pub owner_generics: Vec<String>,
    pub kind: &'static str,
    pub name: String,
    pub detail: String,
    pub result_type: Option<String>,
    pub span: Option<Span>,
    pub source_file: Option<String>,
}

pub fn collect(items: &[Item]) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    for item in items {
        match item {
            Item::Function(function) => {
                symbols.push(function_symbol(function, "function", &function.name))
            }
            Item::Record(record) => {
                symbols.push(Symbol {
                    kind: "record",
                    name: record.name.clone(),
                    detail: format!("record {}{}", record.name, generic_suffix(&record.generics)),
                    span: record.span,
                    source_file: record.source_file.clone(),
                });
                for field in &record.fields {
                    symbols.push(Symbol {
                        kind: "field",
                        name: format!("{}.{}", record.name, field.name),
                        detail: format!("{}: {}", field.name, type_to_string(&field.ty)),
                        span: record.span,
                        source_file: record.source_file.clone(),
                    });
                }
            }
            Item::Enum(enum_decl) => {
                symbols.push(Symbol {
                    kind: "enum",
                    name: enum_decl.name.clone(),
                    detail: format!(
                        "enum {}{}",
                        enum_decl.name,
                        generic_suffix(&enum_decl.generics)
                    ),
                    span: enum_decl.span,
                    source_file: enum_decl.source_file.clone(),
                });
                for variant in &enum_decl.variants {
                    symbols.push(Symbol {
                        kind: "enumMember",
                        name: variant.name.clone(),
                        detail: format!("{}::{}", enum_decl.name, variant.name),
                        span: enum_decl.span,
                        source_file: enum_decl.source_file.clone(),
                    });
                }
            }
            Item::Trait(trait_decl) => {
                symbols.push(Symbol {
                    kind: "trait",
                    name: trait_decl.name.clone(),
                    detail: format!(
                        "trait {}{}",
                        trait_decl.name,
                        generic_suffix(&trait_decl.generics)
                    ),
                    span: trait_decl.span,
                    source_file: trait_decl.source_file.clone(),
                });
                for method in &trait_decl.methods {
                    symbols.push(Symbol {
                        kind: "method",
                        name: format!("{}.{}", trait_decl.name, method.name),
                        detail: method_signature(
                            &method.name,
                            &method.generics,
                            &method.params,
                            &method.return_type,
                        ),
                        span: trait_decl.span,
                        source_file: trait_decl.source_file.clone(),
                    });
                }
            }
            Item::Impl(implementation) => {
                let target = if let Some(trait_name) = &implementation.trait_name {
                    format!("impl {} for {}", trait_name, implementation.type_name)
                } else {
                    format!("impl {}", implementation.type_name)
                };
                symbols.push(Symbol {
                    kind: "implementation",
                    name: implementation.type_name.clone(),
                    detail: target,
                    span: implementation.span,
                    source_file: implementation.source_file.clone(),
                });
                for method in &implementation.methods {
                    symbols.push(function_symbol(
                        method,
                        "method",
                        &format!("{}.{}", implementation.type_name, method.name),
                    ));
                }
            }
            Item::Import(_) => {}
        }
    }
    symbols
}

/// Collects members that editor tooling can offer after a receiver expression.
/// User declarations are combined with the stable members exposed by the core
/// collection/result types so a language client does not need to duplicate the
/// language surface in JavaScript or another host language.
pub fn collect_members(items: &[Item]) -> Vec<MemberSymbol> {
    let mut members = core_members();
    for item in items {
        match item {
            Item::Record(record) => {
                for field in &record.fields {
                    members.push(MemberSymbol {
                        owner: record.name.clone(),
                        owner_generics: record
                            .generics
                            .iter()
                            .map(|generic| generic.name.clone())
                            .collect(),
                        kind: "field",
                        name: field.name.clone(),
                        detail: format!("{}: {}", field.name, type_to_string(&field.ty)),
                        result_type: Some(type_to_string(&field.ty)),
                        span: Some(record.span),
                        source_file: record.source_file.clone(),
                    });
                }
            }
            Item::Enum(enum_decl) => {
                for variant in &enum_decl.variants {
                    members.push(MemberSymbol {
                        owner: enum_decl.name.clone(),
                        owner_generics: enum_decl
                            .generics
                            .iter()
                            .map(|generic| generic.name.clone())
                            .collect(),
                        kind: "enumMember",
                        name: variant.name.clone(),
                        detail: format!("{}::{}", enum_decl.name, variant.name),
                        result_type: None,
                        span: Some(enum_decl.span),
                        source_file: enum_decl.source_file.clone(),
                    });
                }
            }
            Item::Trait(trait_decl) => {
                for method in &trait_decl.methods {
                    members.push(MemberSymbol {
                        owner: trait_decl.name.clone(),
                        owner_generics: trait_decl
                            .generics
                            .iter()
                            .map(|generic| generic.name.clone())
                            .collect(),
                        kind: "method",
                        name: method.name.clone(),
                        detail: method_signature(
                            &method.name,
                            &method.generics,
                            &method.params,
                            &method.return_type,
                        ),
                        result_type: Some(type_to_string(&method.return_type)),
                        span: Some(trait_decl.span),
                        source_file: trait_decl.source_file.clone(),
                    });
                }
            }
            Item::Impl(implementation) => {
                for method in &implementation.methods {
                    members.push(MemberSymbol {
                        owner: implementation.type_name.clone(),
                        owner_generics: implementation
                            .generics
                            .iter()
                            .map(|generic| generic.name.clone())
                            .collect(),
                        kind: "method",
                        name: method.name.clone(),
                        detail: method_signature(
                            &method.name,
                            &method.generics,
                            &method.params,
                            &method.return_type,
                        ),
                        result_type: Some(type_to_string(&method.return_type)),
                        span: Some(method.span),
                        source_file: method
                            .source_file
                            .clone()
                            .or_else(|| implementation.source_file.clone()),
                    });
                }
            }
            Item::Function(_) | Item::Import(_) => {}
        }
    }
    members
}

fn core_members() -> Vec<MemberSymbol> {
    let definitions: &[(&str, &str, &str, &str, &[&str])] = &[
        ("List", "length", "length() -> Int", "Int", &["T"]),
        ("List", "count", "count() -> Int", "Int", &["T"]),
        ("List", "push", "push(value: T) -> Void", "Void", &["T"]),
        (
            "List",
            "set",
            "set(index: Int, value: T) -> Void",
            "Void",
            &["T"],
        ),
        (
            "List",
            "remove_at",
            "remove_at(index: Int) -> T",
            "T",
            &["T"],
        ),
        (
            "List",
            "map",
            "map(transform: fn(T) -> U) -> List<U>",
            "List<U>",
            &["T"],
        ),
        (
            "List",
            "filter",
            "filter(predicate: fn(T) -> Bool) -> List<T>",
            "List<T>",
            &["T"],
        ),
        (
            "List",
            "fold",
            "fold(initial: U, combine: fn(U, T) -> U) -> U",
            "U",
            &["T"],
        ),
        (
            "List",
            "find",
            "find(predicate: fn(T) -> Bool) -> Option<T>",
            "Option<T>",
            &["T"],
        ),
        (
            "List",
            "any",
            "any(predicate: fn(T) -> Bool) -> Bool",
            "Bool",
            &["T"],
        ),
        (
            "List",
            "all",
            "all(predicate: fn(T) -> Bool) -> Bool",
            "Bool",
            &["T"],
        ),
        ("List", "is_empty", "is_empty() -> Bool", "Bool", &["T"]),
        ("List", "first", "first() -> Option<T>", "Option<T>", &["T"]),
        ("List", "last", "last() -> Option<T>", "Option<T>", &["T"]),
        (
            "List",
            "get",
            "get(index: Int) -> Option<T>",
            "Option<T>",
            &["T"],
        ),
        (
            "List",
            "contains",
            "contains(value: T) -> Bool",
            "Bool",
            &["T"],
        ),
        (
            "List",
            "index_of",
            "index_of(value: T) -> Option<Int>",
            "Option<Int>",
            &["T"],
        ),
        (
            "List",
            "slice",
            "slice(start: Int, end: Int) -> List<T>",
            "List<T>",
            &["T"],
        ),
        (
            "List",
            "concat",
            "concat(other: List<T>) -> List<T>",
            "List<T>",
            &["T"],
        ),
        (
            "List",
            "reversed",
            "reversed() -> List<T>",
            "List<T>",
            &["T"],
        ),
        ("List", "sorted", "sorted() -> List<T>", "List<T>", &["T"]),
        (
            "List",
            "sorted_by",
            "sorted_by(key: fn(T) -> K) -> List<T>",
            "List<T>",
            &["T"],
        ),
        ("List", "sum", "sum() -> T", "T", &["T"]),
        ("List", "max", "max() -> Option<T>", "Option<T>", &["T"]),
        ("List", "min", "min() -> Option<T>", "Option<T>", &["T"]),
        (
            "List",
            "insert",
            "insert(index: Int, value: T) -> Void",
            "Void",
            &["T"],
        ),
        ("List", "pop", "pop() -> Option<T>", "Option<T>", &["T"]),
        ("List", "clear", "clear() -> Void", "Void", &["T"]),
        ("Map", "count", "count() -> Int", "Int", &["K", "V"]),
        ("Map", "keys", "keys() -> List<K>", "List<K>", &["K", "V"]),
        (
            "Map",
            "values",
            "values() -> List<V>",
            "List<V>",
            &["K", "V"],
        ),
        (
            "Map",
            "get",
            "get(key: K) -> Option<V>",
            "Option<V>",
            &["K", "V"],
        ),
        (
            "Map",
            "remove",
            "remove(key: K) -> Option<V>",
            "Option<V>",
            &["K", "V"],
        ),
        (
            "Map",
            "contains_key",
            "contains_key(key: K) -> Bool",
            "Bool",
            &["K", "V"],
        ),
        (
            "Map",
            "set",
            "set(key: K, value: V) -> Void",
            "Void",
            &["K", "V"],
        ),
        ("Set", "count", "count() -> Int", "Int", &["T"]),
        ("Set", "to_list", "to_list() -> List<T>", "List<T>", &["T"]),
        (
            "Set",
            "contains",
            "contains(value: T) -> Bool",
            "Bool",
            &["T"],
        ),
        ("Set", "add", "add(value: T) -> Void", "Void", &["T"]),
        ("Set", "remove", "remove(value: T) -> Void", "Void", &["T"]),
        ("Option", "is_some", "is_some() -> Bool", "Bool", &["T"]),
        ("Option", "is_none", "is_none() -> Bool", "Bool", &["T"]),
        ("Option", "unwrap", "unwrap() -> T", "T", &["T"]),
        (
            "Option",
            "unwrap_or",
            "unwrap_or(default: T) -> T",
            "T",
            &["T"],
        ),
        (
            "Option",
            "ok_or",
            "ok_or(error: E) -> Result<T, E>",
            "Result<T, E>",
            &["T"],
        ),
        (
            "Option",
            "map",
            "map(transform: fn(T) -> U) -> Option<U>",
            "Option<U>",
            &["T"],
        ),
        (
            "Option",
            "then",
            "then(transform: fn(T) -> Option<U>) -> Option<U>",
            "Option<U>",
            &["T"],
        ),
        ("Result", "is_ok", "is_ok() -> Bool", "Bool", &["T", "E"]),
        ("Result", "is_err", "is_err() -> Bool", "Bool", &["T", "E"]),
        ("Result", "unwrap", "unwrap() -> T", "T", &["T", "E"]),
        (
            "Result",
            "unwrap_or",
            "unwrap_or(default: T) -> T",
            "T",
            &["T", "E"],
        ),
        (
            "Result",
            "ok",
            "ok() -> Option<T>",
            "Option<T>",
            &["T", "E"],
        ),
        (
            "Result",
            "map",
            "map(transform: fn(T) -> U) -> Result<U, E>",
            "Result<U, E>",
            &["T", "E"],
        ),
        (
            "Result",
            "map_err",
            "map_err(transform: fn(E) -> F) -> Result<T, F>",
            "Result<T, F>",
            &["T", "E"],
        ),
        (
            "Result",
            "then",
            "then(transform: fn(T) -> Result<U, E>) -> Result<U, E>",
            "Result<U, E>",
            &["T", "E"],
        ),
        ("Task", "join", "join() -> T", "T", &["T"]),
        ("Task", "cancel", "cancel() -> Bool", "Bool", &["T"]),
        ("Channel", "send", "send(value: T) -> Void", "Void", &["T"]),
        (
            "Channel",
            "receive",
            "receive() -> Option<T>",
            "Option<T>",
            &["T"],
        ),
        ("Channel", "close", "close() -> Void", "Void", &["T"]),
    ];
    definitions
        .iter()
        .map(
            |(owner, name, detail, result_type, generics)| MemberSymbol {
                owner: (*owner).to_string(),
                owner_generics: generics
                    .iter()
                    .map(|generic| (*generic).to_string())
                    .collect(),
                kind: "method",
                name: (*name).to_string(),
                detail: (*detail).to_string(),
                result_type: Some((*result_type).to_string()),
                span: None,
                source_file: None,
            },
        )
        .chain(shared_methods())
        .collect()
}

/// The methods of `methods.ostrin`.
fn shared_methods() -> Vec<MemberSymbol> {
    let mut members = Vec::new();
    for owner in crate::methods::TYPES {
        for name in crate::methods::names(owner) {
            let Some(f) = crate::methods::of_type(owner, &name) else {
                continue;
            };
            let owner_generics: Vec<String> = match f.params.first().map(|param| &param.ty) {
                Some(Type::Named(_, args)) => args.iter().map(type_to_string).collect(),
                _ => Vec::new(),
            };
            let generics: Vec<GenericParam> = f
                .generics
                .iter()
                .filter(|generic| !owner_generics.contains(&generic.name))
                .cloned()
                .collect();
            let signature = method_signature(&name, &generics, &f.params[1..], &f.return_type);
            members.push(MemberSymbol {
                owner: owner.to_string(),
                owner_generics,
                kind: "method",
                detail: signature.trim_start_matches("fn ").to_string(),
                name,
                result_type: Some(type_to_string(&f.return_type)),
                span: None,
                source_file: None,
            });
        }
    }
    members
}

fn function_symbol(function: &FunctionDecl, kind: &'static str, name: &str) -> Symbol {
    Symbol {
        kind,
        name: name.to_string(),
        detail: method_signature(
            &function.name,
            &function.generics,
            &function.params,
            &function.return_type,
        ),
        span: function.span,
        source_file: function.source_file.clone(),
    }
}

fn method_signature(
    name: &str,
    generics: &[GenericParam],
    params: &[Param],
    return_type: &Type,
) -> String {
    let parameters = params
        .iter()
        .map(|param| {
            let mut text = String::new();
            if param.is_mut {
                text.push_str("mut ");
            }
            text.push_str(&param.name);
            text.push_str(": ");
            text.push_str(&type_to_string(&param.ty));
            if param.default.is_some() {
                text.push_str(" = …");
            }
            text
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "fn {}{}({}) -> {}",
        name,
        generic_suffix(generics),
        parameters,
        type_to_string(return_type)
    )
}

fn generic_suffix(generics: &[GenericParam]) -> String {
    if generics.is_empty() {
        return String::new();
    }
    let params = generics
        .iter()
        .map(|generic| {
            if generic.bounds.is_empty() {
                generic.name.clone()
            } else {
                format!("{}: {}", generic.name, generic.bounds.join(" + "))
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("<{}>", params)
}

pub fn type_to_string(ty: &Type) -> String {
    match ty {
        Type::Named(name, args) if args.is_empty() => name.clone(),
        Type::Named(name, args) => format!(
            "{}<{}>",
            name,
            args.iter()
                .map(type_to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Type::Mul(left, right) => format!("{} * {}", type_to_string(left), type_to_string(right)),
        Type::Div(left, right) => format!("{} / {}", type_to_string(left), type_to_string(right)),
        Type::Pow(base, exponent) => format!("{}^{}", type_to_string(base), exponent),
        Type::Fn(params, result) => format!(
            "fn({}) -> {}",
            params
                .iter()
                .map(type_to_string)
                .collect::<Vec<_>>()
                .join(", "),
            type_to_string(result)
        ),
        Type::Dyn(traits) => format!("dyn {}", traits.join(" + ")),
    }
}

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::ast::*;
use crate::lexer::Lexer;
use crate::parser::Parser;

struct Module {
    items: Vec<Item>,
    exported: HashSet<String>,
}

#[derive(Debug, Clone)]
pub struct ModuleDiagnostic {
    pub message: String,
    pub file: Option<String>,
    pub line: Option<usize>,
    pub col: Option<usize>,
}

impl ModuleDiagnostic {
    fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            file: None,
            line: None,
            col: None,
        }
    }

    fn at(file: &Path, line: usize, col: usize, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            file: Some(file.display().to_string()),
            line: Some(line),
            col: Some(col),
        }
    }
}

impl std::fmt::Display for ModuleDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A message with a code of its own gets the form of the other errors of the compiler.
        if self.message.starts_with("OSTRIN-E") {
            write!(f, "error ")?;
        }
        write!(f, "{}", self.message)?;
        if let (Some(file), Some(line), Some(col)) = (&self.file, self.line, self.col) {
            write!(f, "\n  --> {file}:{line}:{col}")?;
        }
        Ok(())
    }
}

pub fn load_project_with_deps(
    entry_path: &Path,
    deps: &HashMap<String, PathBuf>,
) -> Result<Vec<Item>, Vec<ModuleDiagnostic>> {
    load_project(entry_path, deps, &HashMap::new())
}

/// Igual que `load_project_with_deps`, pero permite sustituir el contenido en
/// disco de ciertos archivos por texto en memoria (`overrides`, indexado por
/// ruta canónica). Lo usa el servidor LSP para resolver imports y workspace
/// completo usando el buffer sin guardar del editor en vez del último archivo
/// escrito a disco.
pub fn load_project(
    entry_path: &Path,
    deps: &HashMap<String, PathBuf>,
    overrides: &HashMap<PathBuf, String>,
) -> Result<Vec<Item>, Vec<ModuleDiagnostic>> {
    // Units declared by a previous compilation (the LSP reuses the process) don't carry over.
    crate::types::reset_user_units();
    let root = entry_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let mut cache: BTreeMap<Vec<String>, Module> = BTreeMap::new();
    let mut in_progress: Vec<Vec<String>> = Vec::new();
    let mut errors: Vec<ModuleDiagnostic> = Vec::new();
    if let Err(e) = load_module_file(
        entry_path,
        &[],
        &root,
        deps,
        overrides,
        &mut cache,
        &mut in_progress,
        &mut errors,
    ) {
        errors.push(e);
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let mut merged = Vec::new();
    let range_lists = Cell::new(false);
    let paths: Vec<Vec<String>> = cache.keys().cloned().collect();
    for module_path in paths {
        let (resolve_map, alias_map) = build_resolution_maps(&module_path, &cache)
            .map_err(|e| vec![ModuleDiagnostic::message(e)])?;
        let module = cache.get(&module_path).unwrap();
        let ctx = RewriteCtx {
            resolve_map: &resolve_map,
            alias_map: &alias_map,
            cache: &cache,
            chars_as_code_points: false,
            record_defaults: None,
            variant_fields: None,
            range_lists: &range_lists,
            without_modules: false,
        };
        for item in &module.items {
            let mut item = item.clone();
            rewrite_item(&mut item, &module_path, &ctx)
                .map_err(|e| vec![ModuleDiagnostic::message(e)])?;
            if !matches!(item, Item::Import(_)) {
                merged.push(item);
            }
        }
    }
    if range_lists.get() {
        merged.extend(range_functions());
    }
    name_pattern_fields(&mut merged);
    fill_record_defaults(&mut merged).map_err(|e| vec![ModuleDiagnostic::message(e)])?;
    crate::enum_order::write_comparisons(&mut merged);
    Ok(merged)
}

/// Gives the source of an editor, checked on its own, the lists of its ranges. Its modules are not loaded, so a name
/// that only they explain stays as it is: the checker reports it.
pub fn lower_ranges(items: &mut Vec<Item>) {
    let (resolve_map, alias_map, cache) = (HashMap::new(), HashMap::new(), BTreeMap::new());
    let range_lists = Cell::new(false);
    let ctx = RewriteCtx {
        resolve_map: &resolve_map,
        alias_map: &alias_map,
        cache: &cache,
        chars_as_code_points: false,
        record_defaults: None,
        variant_fields: None,
        range_lists: &range_lists,
        without_modules: true,
    };
    for item in items.iter_mut() {
        let _ = rewrite_merged(std::slice::from_mut(item), &ctx);
    }
    if range_lists.get() {
        items.extend(range_functions());
    }
    name_pattern_fields(items);
}

/// The functions that make the list of a range.
fn range_functions() -> Vec<Item> {
    let tokens = crate::lexer::Lexer::new(include_str!("ranges.ostrin"))
        .tokenize()
        .expect("ranges.ostrin has no lexical errors");
    let (mut items, errors) = crate::parser::Parser::new(tokens).parse_program();
    assert!(errors.is_empty(), "ranges.ostrin has errors: {errors:?}");
    for item in &mut items {
        if let Item::Function(f) = item {
            f.source_file = Some("<ranges>".to_string());
        }
    }
    items
}

/// In `Node(l, x, r)` the names are new ones when `Node` has no such fields: each one takes the field in its place.
/// This writes the name of that field, so that every stage finds it by name.
fn name_pattern_fields(items: &mut [Item]) {
    let mut known: HashMap<String, Vec<String>> = HashMap::new();
    let mut repeated = HashSet::new();
    for item in items.iter() {
        let Item::Enum(declared) = item else { continue };
        for variant in &declared.variants {
            let names: Option<Vec<String>> =
                variant.fields.iter().map(|f| f.name.clone()).collect();
            let before = known.insert(variant.name.clone(), names.clone().unwrap_or_default());
            if before.is_some_and(|before| Some(before) != names) {
                repeated.insert(variant.name.clone());
            }
        }
    }
    known.retain(|name, fields| !fields.is_empty() && !repeated.contains(name));
    if known.is_empty() {
        return;
    }
    let (resolve_map, alias_map, cache) = (HashMap::new(), HashMap::new(), BTreeMap::new());
    let _ = rewrite_merged(
        items,
        &RewriteCtx {
            resolve_map: &resolve_map,
            alias_map: &alias_map,
            cache: &cache,
            chars_as_code_points: false,
            range_lists: &Cell::new(false),
            without_modules: true,
            record_defaults: None,
            variant_fields: Some(&known),
        },
    );
}

fn name_fields(declared: &[String], fields: &mut [(String, Pattern)]) {
    let taken: HashSet<String> = fields
        .iter()
        .enumerate()
        .filter_map(|(at, (label, _))| {
            if label.starts_with('@') {
                declared.get(at)
            } else {
                declared.iter().find(|name| *name == label)
            }
        })
        .cloned()
        .collect();
    for (at, (label, pattern)) in fields.iter_mut().enumerate() {
        // `wrong: pattern` names a field, so it stays as it is and the checker reports it.
        let short =
            matches!(&*pattern, Pattern::Ident(name) | Pattern::Variant(name, _) if name == label);
        if !short || declared.contains(label) {
            continue;
        }
        if let Some(name) = declared.get(at).filter(|name| !taken.contains(*name)) {
            *label = name.clone();
        }
    }
}

/// Writes the default of every field a record literal leaves out into the literal, so the checker, the
/// interpreter and the native backend all see the same complete record.
fn fill_record_defaults(items: &mut [Item]) -> Result<(), String> {
    let mut defaults = HashMap::new();
    for item in items.iter() {
        if let Item::Record(record) = item {
            let fields: Vec<(String, Expr)> = record
                .fields
                .iter()
                .filter_map(|field| Some((field.name.clone(), field.default.clone()?)))
                .collect();
            if !fields.is_empty() {
                defaults.insert(record.name.clone(), fields);
            }
        }
    }
    if defaults.is_empty() {
        return Ok(());
    }
    let (resolve_map, alias_map, cache) = (HashMap::new(), HashMap::new(), BTreeMap::new());
    rewrite_merged(
        items,
        &RewriteCtx {
            resolve_map: &resolve_map,
            alias_map: &alias_map,
            cache: &cache,
            chars_as_code_points: false,
            range_lists: &Cell::new(false),
            without_modules: false,
            variant_fields: None,
            record_defaults: Some(&RecordDefaults {
                fields: defaults,
                filling: RefCell::new(Vec::new()),
                hidden: RefCell::new(HashSet::new()),
                position: Cell::new(Span { line: 0, col: 0 }),
                literals: Cell::new(0),
            }),
        },
    )
}

struct RecordDefaults {
    fields: HashMap<String, Vec<(String, Expr)>>,
    /// The records and fields whose defaults are being written now, to stop one that builds itself.
    filling: RefCell<Vec<(String, String)>>,
    /// Local names around the literal being completed. A default is written outside the function, so it must not
    /// pick them up.
    hidden: RefCell<HashSet<String>>,
    /// Where the innermost expression being rewritten starts.
    position: Cell<Span>,
    /// How many literals were placed, which gives each its own position.
    literals: Cell<usize>,
}

/// Columns from here on mark literals that come from a record's defaults.
const DEFAULT_LITERAL_COLUMN: usize = 1_000_000;

fn fill_literal(
    name: &str,
    fields: &mut Vec<(String, Expr)>,
    ctx: &RewriteCtx,
    bound: &HashSet<String>,
) -> Result<(), String> {
    let Some(defaults) = ctx.record_defaults else {
        return Ok(());
    };
    let Some(declared) = defaults.fields.get(name) else {
        return Ok(());
    };
    for (field, default) in declared {
        if fields.iter().any(|(given, _)| given == field) {
            continue;
        }
        if defaults
            .filling
            .borrow()
            .iter()
            .any(|(open, _)| open == name)
        {
            return Err(format!(
                "The default of field '{name}.{field}' builds another '{name}', without end."
            ));
        }
        let mut value = default.clone();
        // Literals inside a default add their own surroundings to those of the outer literal.
        let outer = defaults.hidden.borrow().clone();
        defaults.hidden.borrow_mut().extend(bound.iter().cloned());
        defaults
            .filling
            .borrow_mut()
            .push((name.to_string(), field.clone()));
        let filled = rewrite_expr(&mut value, ctx, &HashSet::new());
        defaults.filling.borrow_mut().pop();
        *defaults.hidden.borrow_mut() = outer;
        filled?;
        fields.push((field.clone(), value));
    }
    Ok(())
}

/// Si el primer segmento de la ruta del módulo coincide con el alias local
/// de una dependencia declarada en 'ostrin.toml' (documento 14, §4), el resto
/// de la ruta se resuelve dentro de la raíz de esa dependencia en vez de la
/// del propio proyecto — así 'import local_utils.helpers' funciona igual de
/// transparente que importar un módulo propio.
fn file_path_of(module_path: &[String], root: &Path, deps: &HashMap<String, PathBuf>) -> PathBuf {
    if let Some((first, rest)) = module_path.split_first() {
        if first == "std" && !deps.contains_key("std") {
            let mut p = PathBuf::from(STD_ROOT);
            for segment in rest {
                p.push(segment);
            }
            p.set_extension("ostrin");
            return p;
        }
        if let Some(dep_root) = deps.get(first) {
            let mut p = dep_root.clone();
            if rest.is_empty() {
                p.push("mod");
            } else {
                for segment in rest {
                    p.push(segment);
                }
            }
            p.set_extension("ostrin");
            return p;
        }
    }
    let mut p = root.to_path_buf();
    for segment in module_path {
        p.push(segment);
    }
    p.set_extension("ostrin");
    p
}

/// Virtual directory of the standard library. Its modules are written in Ostrin, embedded in the
/// compiler and imported like any other module (`import std.math`).
const STD_ROOT: &str = "<ostrin-std>";

const STD_MODULES: &[(&str, &str)] = &[
    ("math", include_str!("../std/math.ostrin")),
    ("lists", include_str!("../std/lists.ostrin")),
    ("strings", include_str!("../std/strings.ostrin")),
    ("time", include_str!("../std/time.ostrin")),
    ("json", include_str!("../std/json.ostrin")),
    ("args", include_str!("../std/args.ostrin")),
    ("env", include_str!("../std/env.ostrin")),
    ("maps", include_str!("../std/maps.ostrin")),
    ("viz", include_str!("../std/viz.ostrin")),
    ("numeric", include_str!("../std/numeric.ostrin")),
    ("measurements", include_str!("../std/measurements.ostrin")),
    ("symbolic", include_str!("../std/symbolic.ostrin")),
    ("bigint", include_str!("../std/bigint.ostrin")),
    ("arrays", include_str!("../std/arrays.ostrin")),
    ("polynomial", include_str!("../std/polynomial.ostrin")),
    ("mpolynomial", include_str!("../std/mpolynomial.ostrin")),
    ("rational", include_str!("../std/rational.ostrin")),
    ("linalg", include_str!("../std/linalg.ostrin")),
    ("solve", include_str!("../std/solve.ostrin")),
    ("autodiff", include_str!("../std/autodiff.ostrin")),
    ("data", include_str!("../std/data.ostrin")),
];

fn std_module_source(file_path: &Path) -> Option<io::Result<String>> {
    if !file_path.starts_with(STD_ROOT) {
        return None;
    }
    let name = file_path.file_stem()?.to_str()?;
    Some(
        match STD_MODULES.iter().find(|(module, _)| *module == name) {
            Some((_, source)) => Ok((*source).to_string()),
            None => {
                let available: Vec<&str> = STD_MODULES.iter().map(|(module, _)| *module).collect();
                Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "the standard library has no module '{name}' (available: {})",
                        available.join(", ")
                    ),
                ))
            }
        },
    )
}

fn read_module_source(
    file_path: &Path,
    overrides: &HashMap<PathBuf, String>,
) -> io::Result<String> {
    if let Some(source) = std_module_source(file_path) {
        return source;
    }
    let canonical = fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    if let Some(text) = overrides.get(&canonical) {
        return Ok(text.clone());
    }
    fs::read_to_string(file_path)
}

fn load_module_file(
    file_path: &Path,
    module_path: &[String],
    root: &Path,
    deps: &HashMap<String, PathBuf>,
    overrides: &HashMap<PathBuf, String>,
    cache: &mut BTreeMap<Vec<String>, Module>,
    in_progress: &mut Vec<Vec<String>>,
    errors: &mut Vec<ModuleDiagnostic>,
) -> Result<(), ModuleDiagnostic> {
    if cache.contains_key(module_path) {
        return Ok(());
    }
    if in_progress.iter().any(|p| p == module_path) {
        let label = |p: &[String]| {
            if p.is_empty() {
                "(entry)".to_string()
            } else {
                p.join(".")
            }
        };
        let mut chain: Vec<String> = in_progress.iter().map(|p| label(p)).collect();
        chain.push(label(module_path));
        return Err(ModuleDiagnostic::message(format!(
            "Error OSTRIN-E1081\nCircular import detected:\n    {}",
            chain.join(" → ")
        )));
    }
    in_progress.push(module_path.to_vec());

    let source = read_module_source(file_path, overrides).map_err(|e| {
        ModuleDiagnostic::at(
            file_path,
            1,
            1,
            format!(
                "could not read {} ({}): {e}",
                if module_path.is_empty() {
                    "the main source file".to_string()
                } else {
                    format!("module '{}'", module_path.join("."))
                },
                file_path.display()
            ),
        )
    })?;
    let tokens = Lexer::new(&source).tokenize().map_err(|e| {
        ModuleDiagnostic::at(
            file_path,
            e.line,
            e.col,
            format!("OSTRIN-E0002: lex error: {}", e.message),
        )
    })?;
    let (items, parse_errors) = Parser::new(tokens).parse_program();
    for e in parse_errors {
        errors.push(ModuleDiagnostic::at(
            file_path,
            e.line,
            e.col,
            format!("OSTRIN-E0001: parse error: {}", e.message),
        ));
    }

    for item in &items {
        if let Item::Import(imp) = item {
            if !cache.contains_key(&imp.path) {
                let dep_file = file_path_of(&imp.path, root, deps);
                load_module_file(
                    &dep_file,
                    &imp.path,
                    root,
                    deps,
                    overrides,
                    cache,
                    in_progress,
                    errors,
                )?;
            }
        }
    }

    in_progress.pop();
    let mut items = items;
    annotate_source_files(&mut items, file_path);
    let exported = compute_exports(&items);
    cache.insert(module_path.to_vec(), Module { items, exported });
    Ok(())
}

fn annotate_source_files(items: &mut [Item], file_path: &Path) {
    let source_file = Some(file_path.display().to_string());
    for item in items {
        match item {
            Item::Function(function) => function.source_file = source_file.clone(),
            Item::Record(record) => record.source_file = source_file.clone(),
            Item::Enum(enum_decl) => enum_decl.source_file = source_file.clone(),
            Item::Impl(implementation) => {
                implementation.source_file = source_file.clone();
                for method in &mut implementation.methods {
                    method.source_file = source_file.clone();
                }
            }
            Item::Trait(trait_decl) => trait_decl.source_file = source_file.clone(),
            _ => {}
        }
    }
}

fn compute_exports(items: &[Item]) -> HashSet<String> {
    let mut exported = HashSet::new();
    for item in items {
        match item {
            Item::Function(f) if f.is_pub => {
                exported.insert(f.name.clone());
            }
            Item::Record(r) if r.is_pub => {
                exported.insert(r.name.clone());
            }
            Item::Enum(e) if e.is_pub => {
                exported.insert(e.name.clone());
            }
            Item::Trait(t) if t.is_pub => {
                exported.insert(t.name.clone());
            }
            Item::Import(imp) if imp.is_pub => {
                if let Some(names) = &imp.names {
                    for n in names {
                        exported.insert(n.clone());
                    }
                } else if let Some(alias) = &imp.alias {
                    exported.insert(alias.clone());
                }
            }
            _ => {}
        }
    }
    exported
}

fn mangled(module_path: &[String], name: &str) -> String {
    if module_path.is_empty() {
        name.to_string()
    } else {
        format!("{}::{}", module_path.join("."), name)
    }
}

/// Sigue una cadena de 'pub import' hasta encontrar dónde vive de verdad el
/// símbolo, verificando visibilidad en cada salto (documento 07, §3 y §4).
fn resolve_export(
    target_path: &[String],
    name: &str,
    cache: &BTreeMap<Vec<String>, Module>,
) -> Result<String, String> {
    let Some(module) = cache.get(target_path) else {
        return Err(format!(
            "internal error: module '{}' was not loaded",
            target_path.join(".")
        ));
    };
    // Variants keep their bare name, so one belongs to whoever can see its enum.
    let is_public_variant = module.items.iter().any(|item| match item {
        Item::Enum(e) => {
            module.exported.contains(&e.name) && e.variants.iter().any(|v| v.name == name)
        }
        _ => false,
    });
    if is_public_variant && !module.exported.contains(name) {
        return Ok(name.to_string());
    }
    let declared = module.items.iter().any(|it| match it {
        Item::Function(f) => f.name == name,
        Item::Record(r) => r.name == name,
        Item::Enum(e) => e.name == name || e.variants.iter().any(|v| v.name == name),
        Item::Trait(t) => t.name == name,
        Item::Import(imp) => imp.names.iter().flatten().any(|n| n == name),
        Item::Impl(_) => false,
    });
    if !declared && !module.exported.contains(name) {
        let names = || module.exported.iter().map(String::as_str);
        // `json.get` is `json.object_get`: a name with the word in it helps more than one that is spelled alike.
        let mut like: Vec<&str> = names()
            .filter(|known| known.split('_').any(|word| word == name))
            .collect();
        like.sort_unstable();
        let hint = match crate::suggest::closest(name, names()) {
            Some(known) => format!(" Did you mean '{known}'?"),
            None if !like.is_empty() && like.len() <= 6 => {
                format!(" It has '{}'.", like.join("', '"))
            }
            None => String::new(),
        };
        return Err(format!(
            "Error OSTRIN-E1049\nModule '{}' has no '{name}'.{hint}",
            target_path.join(".")
        ));
    }
    if !module.exported.contains(name) {
        return Err(format!(
            "Error OSTRIN-E1080\n'{name}' is private to module '{}'.\nOnly symbols marked 'pub' are accessible from other modules.",
            target_path.join(".")
        ));
    }
    let declared_here = module.items.iter().any(|it| match it {
        Item::Function(f) => f.name == name,
        Item::Record(r) => r.name == name,
        Item::Enum(e) => e.name == name,
        Item::Trait(t) => t.name == name,
        _ => false,
    });
    if declared_here {
        return Ok(mangled(target_path, name));
    }
    for item in &module.items {
        if let Item::Import(imp) = item {
            if imp.is_pub {
                if let Some(names) = &imp.names {
                    if names.iter().any(|n| n == name) {
                        return resolve_export(&imp.path, name, cache);
                    }
                }
            }
        }
    }
    Err(format!(
        "internal error: exported name '{name}' not found in module '{}'",
        target_path.join(".")
    ))
}

fn build_resolution_maps(
    module_path: &[String],
    cache: &BTreeMap<Vec<String>, Module>,
) -> Result<(HashMap<String, String>, HashMap<String, Vec<String>>), String> {
    let module = cache.get(module_path).unwrap();
    let mut resolve_map = HashMap::new();
    let mut alias_map = HashMap::new();
    for item in &module.items {
        match item {
            Item::Function(f) => {
                resolve_map.insert(f.name.clone(), mangled(module_path, &f.name));
            }
            Item::Record(r) => {
                resolve_map.insert(r.name.clone(), mangled(module_path, &r.name));
            }
            Item::Enum(e) => {
                resolve_map.insert(e.name.clone(), mangled(module_path, &e.name));
            }
            Item::Trait(t) => {
                resolve_map.insert(t.name.clone(), mangled(module_path, &t.name));
            }
            Item::Import(imp) => {
                if let Some(names) = &imp.names {
                    for n in names {
                        resolve_map.insert(n.clone(), resolve_export(&imp.path, n, cache)?);
                    }
                } else {
                    let alias = imp
                        .alias
                        .clone()
                        .unwrap_or_else(|| imp.path.last().cloned().unwrap());
                    alias_map.insert(alias, imp.path.clone());

                    // The checker makes public type declarations from a module
                    // available in signatures even when the module is imported
                    // through a value namespace (for example,
                    // `import std.measurements` followed by
                    // `Measurement<Float>`). Keep the merged AST consistent
                    // with that rule. Functions remain behind the module alias;
                    // only exported records, enums, and traits enter the type
                    // resolution map.
                    if let Some(target) = cache.get(&imp.path) {
                        for name in &target.exported {
                            let is_type = target.items.iter().any(|item| match item {
                                Item::Record(record) => record.name == *name,
                                Item::Enum(enum_decl) => enum_decl.name == *name,
                                Item::Trait(trait_decl) => trait_decl.name == *name,
                                _ => false,
                            });
                            if is_type && !resolve_map.contains_key(name) {
                                resolve_map
                                    .insert(name.clone(), resolve_export(&imp.path, name, cache)?);
                            }
                        }
                    }
                }
            }
            Item::Impl(_) => {}
        }
    }
    Ok((resolve_map, alias_map))
}

struct RewriteCtx<'a> {
    resolve_map: &'a HashMap<String, String>,
    alias_map: &'a HashMap<String, Vec<String>>,
    cache: &'a BTreeMap<Vec<String>, Module>,
    /// Turns every `Char` literal into its code point (see [`chars_as_code_points`]).
    chars_as_code_points: bool,
    /// Defaults to write into record literals (see [`fill_record_defaults`]).
    record_defaults: Option<&'a RecordDefaults>,
    /// The field names of each enum variant (see [`name_pattern_fields`]).
    variant_fields: Option<&'a HashMap<String, Vec<String>>>,
    /// Set when the program uses a range as a list.
    range_lists: &'a Cell<bool>,
    /// The source of an editor, without its modules: a name that they explain stays as it is.
    without_modules: bool,
}

/// The native backend's view of `Char`: its code point, in a fixed-width integer of its own. It compares and lives in
/// collections as the other integers do; only its text and its hash are special. Call this on a program that has
/// already been checked, and check it again with `Checker::chars_as_code_points`.
pub fn chars_as_code_points(items: &[Item]) -> Result<Vec<Item>, String> {
    let resolve_map =
        HashMap::from([("Char".to_string(), crate::ast::CODE_POINT_TYPE.to_string())]);
    let (alias_map, cache) = (HashMap::new(), BTreeMap::new());
    let ctx = RewriteCtx {
        resolve_map: &resolve_map,
        alias_map: &alias_map,
        cache: &cache,
        chars_as_code_points: true,
        record_defaults: None,
        variant_fields: None,
        range_lists: &Cell::new(false),
        without_modules: false,
    };
    let mut lowered = items.to_vec();
    rewrite_merged(&mut lowered, &ctx)?;
    for item in &mut lowered {
        // The method `codepoint` goes through a text in `methods.ostrin`; here the letter is the number already.
        if let Item::Function(f) = item {
            if f.name == "ostrin_char_codepoint" {
                let letter = Expr::Ident(f.params[0].name.clone());
                let int = Expr::Ident("Int".to_string());
                f.body = crate::ast::Block {
                    stmts: Vec::new(),
                    tail: Some(Box::new(Expr::As(Box::new(letter), Box::new(int)))),
                };
            }
        }
    }
    Ok(lowered)
}

/// Rewrites a program whose modules are already merged.
fn rewrite_merged(items: &mut [Item], ctx: &RewriteCtx) -> Result<(), String> {
    for item in items {
        // An empty module path keeps names; the path a declaration already has must survive.
        let path = match item {
            Item::Record(r) => r.module_path.clone(),
            Item::Enum(e) => e.module_path.clone(),
            Item::Trait(t) => t.module_path.clone(),
            Item::Impl(im) => im.module_path.clone(),
            _ => Vec::new(),
        };
        rewrite_item(item, &[], ctx)?;
        match item {
            Item::Record(r) => r.module_path = path,
            Item::Enum(e) => e.module_path = path,
            Item::Trait(t) => t.module_path = path,
            Item::Impl(im) => im.module_path = path,
            _ => {}
        }
    }
    Ok(())
}

impl RewriteCtx<'_> {
    /// Gives a type's name the spelling it has in the merged program. `geometry.Shape` names its module.
    fn resolve_type_name(&self, name: &mut String) -> Result<(), String> {
        if let Some(resolved) = self.resolve_map.get(name.as_str()) {
            *name = resolved.clone();
        } else if let Some((alias, member)) = name.split_once('.').filter(|_| !name.contains("::"))
        {
            if self.without_modules {
                return Ok(());
            }
            let Some(target) = self.alias_map.get(alias) else {
                return Err(format!(
                    "Error OSTRIN-E1049\n'{name}' names a module '{alias}' that this file does not import."
                ));
            };
            *name = resolve_export(target, member, self.cache)?;
        }
        Ok(())
    }

    /// Bounds written with their module, such as `T: geometry.Area`.
    fn resolve_bounds(&self, generics: &mut [crate::ast::GenericParam]) -> Result<(), String> {
        for bound in generics.iter_mut().flat_map(|param| &mut param.bounds) {
            self.resolve_type_name(bound)?;
        }
        Ok(())
    }

    /// The fields of a record, by the name it has in the merged program.
    fn record_fields(&self, name: &str) -> Option<&[crate::ast::FieldDecl]> {
        self.cache.iter().find_map(|(path, module)| {
            module.items.iter().find_map(|item| match item {
                Item::Record(record) if mangled(path, &record.name) == name => {
                    Some(record.fields.as_slice())
                }
                _ => None,
            })
        })
    }
}

fn rewrite_pattern(pattern: &mut Pattern, ctx: &RewriteCtx) -> Result<(), String> {
    match pattern {
        Pattern::Literal(e) => rewrite_expr(e, ctx, &HashSet::new()),
        Pattern::Range(start, _, end) => {
            rewrite_expr(start, ctx, &HashSet::new())?;
            rewrite_expr(end, ctx, &HashSet::new())
        }
        Pattern::Variant(name, fields) => {
            if let Some(declared) = ctx.variant_fields.and_then(|known| known.get(name)) {
                name_fields(declared, fields);
            }
            for (_, field) in fields {
                rewrite_pattern(field, ctx)?;
            }
            Ok(())
        }
        Pattern::Wildcard | Pattern::Ident(_) => Ok(()),
    }
}

fn rewrite_item(item: &mut Item, module_path: &[String], ctx: &RewriteCtx) -> Result<(), String> {
    match item {
        Item::Function(f) => {
            f.name = mangled(module_path, &f.name);
            ctx.resolve_bounds(&mut f.generics)?;
            rewrite_signature(&mut f.params, &mut f.return_type, ctx)?;
            let bound: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
            rewrite_block(&mut f.body, ctx, &bound)?;
        }
        Item::Record(r) => {
            r.module_path = module_path.to_vec();
            r.name = mangled(module_path, &r.name);
            ctx.resolve_bounds(&mut r.generics)?;
            for field in &mut r.fields {
                rewrite_type(&mut field.ty, ctx)?;
                if let Some(default) = &mut field.default {
                    rewrite_expr(default, ctx, &HashSet::new())?;
                }
            }
        }
        Item::Enum(e) => {
            e.module_path = module_path.to_vec();
            e.name = mangled(module_path, &e.name);
            ctx.resolve_bounds(&mut e.generics)?;
            for variant in &mut e.variants {
                for field in &mut variant.fields {
                    rewrite_type(&mut field.ty, ctx)?;
                }
            }
        }
        Item::Impl(im) => {
            im.module_path = module_path.to_vec();
            ctx.resolve_bounds(&mut im.generics)?;
            if let Some(trait_name) = &mut im.trait_name {
                ctx.resolve_type_name(trait_name)?;
            }
            for trait_arg in &mut im.trait_args {
                rewrite_type(trait_arg, ctx)?;
            }
            ctx.resolve_type_name(&mut im.type_name)?;
            for type_arg in &mut im.type_args {
                rewrite_type(type_arg, ctx)?;
            }
            for m in &mut im.methods {
                ctx.resolve_bounds(&mut m.generics)?;
                rewrite_signature(&mut m.params, &mut m.return_type, ctx)?;
                let mut bound: HashSet<String> = m.params.iter().map(|p| p.name.clone()).collect();
                bound.insert("self".to_string());
                rewrite_block(&mut m.body, ctx, &bound)?;
            }
        }
        Item::Import(_) => {}
        Item::Trait(t) => {
            t.module_path = module_path.to_vec();
            ctx.resolve_bounds(&mut t.generics)?;
            for supertrait in &mut t.supertraits {
                ctx.resolve_type_name(supertrait)?;
            }
            t.name = mangled(module_path, &t.name);
            for method in &mut t.methods {
                ctx.resolve_bounds(&mut method.generics)?;
                rewrite_signature(&mut method.params, &mut method.return_type, ctx)?;
                if let Some(body) = &mut method.default_body {
                    let mut bound: HashSet<String> =
                        method.params.iter().map(|p| p.name.clone()).collect();
                    bound.insert("self".to_string());
                    rewrite_block(body, ctx, &bound)?;
                }
            }
        }
    }
    Ok(())
}

/// Types written in a signature name items of the module (or things it imported): they must be
/// spelled the way the merged program knows them, exactly like names in a body.
fn rewrite_signature(
    params: &mut [Param],
    return_type: &mut Type,
    ctx: &RewriteCtx,
) -> Result<(), String> {
    for param in params {
        rewrite_type(&mut param.ty, ctx)?;
        if let Some(default) = &mut param.default {
            rewrite_expr(default, ctx, &HashSet::new())?;
        }
    }
    rewrite_type(return_type, ctx)
}

/// Names bound locally (parameters, bindings, loop and pattern variables,
/// lambda parameters) shadow the module's own items: `fn f(light: Float)`
/// keeps `light` a parameter even when the module also defines `fn light`.
fn rewrite_block(
    block: &mut Block,
    ctx: &RewriteCtx,
    bound: &HashSet<String>,
) -> Result<(), String> {
    let mut local = bound.clone();
    for stmt in &mut block.stmts {
        rewrite_stmt(&mut stmt.stmt, ctx, &mut local)?;
    }
    if let Some(tail) = &mut block.tail {
        rewrite_expr(tail, ctx, &local)?;
    }
    Ok(())
}

fn pattern_names(pattern: &Pattern, bound: &mut HashSet<String>) {
    match pattern {
        Pattern::Ident(name) => {
            bound.insert(name.clone());
        }
        Pattern::Variant(_, fields) => {
            for (_, field) in fields {
                pattern_names(field, bound);
            }
        }
        Pattern::Wildcard | Pattern::Literal(_) | Pattern::Range(..) => {}
    }
}

fn rewrite_stmt(
    stmt: &mut Stmt,
    ctx: &RewriteCtx,
    bound: &mut HashSet<String>,
) -> Result<(), String> {
    match stmt {
        Stmt::Binding {
            ty, value, name, ..
        } => {
            if let Some(ty) = ty {
                rewrite_type(ty, ctx)?;
            }
            rewrite_expr(value, ctx, bound)?;
            bound.insert(name.clone());
            Ok(())
        }
        Stmt::Assign { value, name } => {
            rewrite_expr(value, ctx, bound)?;
            bound.insert(name.clone());
            Ok(())
        }
        Stmt::Return(Some(e)) | Stmt::Break(Some(e)) => rewrite_expr(e, ctx, bound),
        Stmt::Return(None) | Stmt::Break(None) | Stmt::Continue => Ok(()),
        Stmt::For {
            pattern,
            iter,
            body,
        } => {
            rewrite_range(iter, ctx, bound)?;
            let mut inner = bound.clone();
            inner.insert(pattern.clone());
            rewrite_block(body, ctx, &inner)
        }
        Stmt::While { cond, body } => {
            rewrite_expr(cond, ctx, bound)?;
            rewrite_block(body, ctx, bound)
        }
        Stmt::FieldAssign { target, value } => {
            rewrite_expr(target, ctx, bound)?;
            rewrite_expr(value, ctx, bound)
        }
        Stmt::Expr(e) => rewrite_expr(e, ctx, bound),
    }
}

/// `Pair<Int>(left: 1, right: 2)` builds a record: the same as `Pair<Int> { left: 1, right: 2 }`.
fn generic_constructor(expr: &Expr, ctx: &RewriteCtx, bound: &HashSet<String>) -> Option<Expr> {
    let Expr::GenericCall(callee, type_args, args) = expr else {
        return None;
    };
    let Expr::Ident(name) = callee.unlocated() else {
        return None;
    };
    if bound.contains(name) {
        return None;
    }
    let declared = ctx.record_fields(name)?;
    let mut fields = Vec::new();
    for (position, arg) in args.iter().enumerate() {
        fields.push(match arg {
            Arg::Named(field, value) => (field.clone(), value.clone()),
            Arg::Positional(value) => (declared.get(position)?.name.clone(), value.clone()),
        });
    }
    Some(Expr::GenericRecordLiteral(
        name.clone(),
        type_args.clone(),
        fields,
    ))
}

/// What a `for` goes over, an index or the limits of `within`: a range there stays one.
fn rewrite_range(expr: &mut Expr, ctx: &RewriteCtx, bound: &HashSet<String>) -> Result<(), String> {
    match expr {
        Expr::Located(inner, _) if matches!(inner.unlocated(), Expr::Range(..)) => {
            rewrite_range(inner, ctx, bound)
        }
        Expr::Range(first, _, end, step) => {
            rewrite_expr(first, ctx, bound)?;
            rewrite_expr(end, ctx, bound)?;
            match step {
                Some(step) => rewrite_expr(step, ctx, bound),
                None => Ok(()),
            }
        }
        _ => rewrite_expr(expr, ctx, bound),
    }
}

fn rewrite_expr(expr: &mut Expr, ctx: &RewriteCtx, bound: &HashSet<String>) -> Result<(), String> {
    match expr {
        Expr::Located(inner, range) => {
            let Some(defaults) = ctx.record_defaults else {
                return rewrite_expr(inner, ctx, bound);
            };
            if !defaults.filling.borrow().is_empty() {
                // A default is reported where the record is built. The type of a number is remembered by file,
                // line and column, so each one gets a column no written literal can have.
                range.start = defaults.position.get();
                if matches!(**inner, Expr::IntLiteral(_) | Expr::FloatLiteral(_)) {
                    defaults.literals.set(defaults.literals.get() + 1);
                    range.start.col = DEFAULT_LITERAL_COLUMN + defaults.literals.get();
                }
                range.end = range.start;
                return rewrite_expr(inner, ctx, bound);
            }
            let outer = defaults.position.replace(range.start);
            let result = rewrite_expr(inner, ctx, bound);
            defaults.position.set(outer);
            result
        }
        Expr::FieldAccess(obj, member) => {
            if let Expr::Ident(alias) = obj.as_ref() {
                if let Some(target_path) =
                    ctx.alias_map.get(alias).filter(|_| !bound.contains(alias))
                {
                    let resolved = resolve_export(target_path, member, ctx.cache)?;
                    *expr = Expr::Ident(resolved);
                    return Ok(());
                }
            }
            rewrite_expr(obj, ctx, bound)
        }
        Expr::Ident(name) => {
            // `bound` holds what the default itself binds, such as a lambda's parameters.
            if let Some(defaults) = ctx.record_defaults.filter(|_| !bound.contains(name)) {
                if let Some((record, field)) = defaults.filling.borrow().last() {
                    if defaults.hidden.borrow().contains(name) {
                        return Err(format!(
                            "The default of field '{record}.{field}' uses '{name}', which a local variable hides here; give the field explicitly."
                        ));
                    }
                }
            }
            if let Some(resolved) = ctx.resolve_map.get(name).filter(|_| !bound.contains(name)) {
                *name = resolved.clone();
            }
            Ok(())
        }
        Expr::UnitLiteral(n, _) => rewrite_expr(n, ctx, bound),
        Expr::Loop(b) => rewrite_block(b, ctx, bound),
        Expr::Unary(_, e) => rewrite_expr(e, ctx, bound),
        Expr::Binary(_, l, r) => {
            rewrite_expr(l, ctx, bound)?;
            rewrite_expr(r, ctx, bound)
        }
        // `xs = 1 to 4` and `(1 to n).map(f)`: the list of the numbers.
        Expr::Range(first, kind, end, step) => {
            rewrite_expr(first, ctx, bound)?;
            rewrite_expr(end, ctx, bound)?;
            if let Some(step) = step {
                rewrite_expr(step, ctx, bound)?;
            }
            let name = match kind {
                RangeKind::To => "ostrin_range_to",
                RangeKind::Until => "ostrin_range_until",
            };
            let take = |e: &mut Expr| std::mem::replace(e, Expr::IntLiteral(1));
            let args = [take(first), take(end)]
                .into_iter()
                .chain([step.as_mut().map_or(Expr::IntLiteral(1), |step| take(step))])
                .map(Arg::Positional)
                .collect();
            *expr = Expr::Call(Box::new(Expr::Ident(name.to_string())), args);
            ctx.range_lists.set(true);
            Ok(())
        }
        Expr::Call(callee, args) => {
            rewrite_expr(callee, ctx, bound)?;
            for a in args {
                match a {
                    Arg::Positional(e) | Arg::Named(_, e) => rewrite_expr(e, ctx, bound)?,
                }
            }
            Ok(())
        }
        Expr::GenericCall(callee, type_args, args) => {
            rewrite_expr(callee, ctx, bound)?;
            for type_arg in type_args {
                rewrite_type(type_arg, ctx)?;
            }
            for a in args {
                match a {
                    Arg::Positional(e) | Arg::Named(_, e) => rewrite_expr(e, ctx, bound)?,
                }
            }
            if let Some(literal) = generic_constructor(expr, ctx, bound) {
                *expr = literal;
            }
            Ok(())
        }
        Expr::Index(obj, idx) => {
            rewrite_expr(obj, ctx, bound)?;
            rewrite_range(idx, ctx, bound)
        }
        Expr::If(cond, then_b, else_b) => {
            rewrite_expr(cond, ctx, bound)?;
            rewrite_block(then_b, ctx, bound)?;
            if let Some(b) = else_b {
                rewrite_block(b, ctx, bound)?;
            }
            Ok(())
        }
        Expr::Block(b) => rewrite_block(b, ctx, bound),
        Expr::Lambda(params, b) => {
            let mut inner = bound.clone();
            inner.extend(params.iter().cloned());
            rewrite_block(b, ctx, &inner)
        }
        Expr::ListLiteral(items) | Expr::SetLiteral(items) => {
            for it in items {
                rewrite_expr(it, ctx, bound)?;
            }
            Ok(())
        }
        Expr::EmptyCollection(_, type_args) => {
            for type_arg in type_args {
                rewrite_type(type_arg, ctx)?;
            }
            Ok(())
        }
        Expr::SizedIntLiteral(..) | Expr::Float32Literal(_) => Ok(()),
        Expr::MapLiteral(pairs) => {
            for (k, v) in pairs {
                rewrite_expr(k, ctx, bound)?;
                rewrite_expr(v, ctx, bound)?;
            }
            Ok(())
        }
        Expr::Try(inner, catch) => {
            rewrite_expr(inner, ctx, bound)?;
            if let Some(c) = catch {
                rewrite_expr(c, ctx, bound)?;
            }
            Ok(())
        }
        Expr::Within(a, r) => {
            rewrite_expr(a, ctx, bound)?;
            rewrite_range(r, ctx, bound)
        }
        Expr::Approximately(a, b, t) => {
            rewrite_expr(a, ctx, bound)?;
            rewrite_expr(b, ctx, bound)?;
            rewrite_expr(t, ctx, bound)
        }
        Expr::As(e, _) => rewrite_expr(e, ctx, bound),
        Expr::RecordLiteral(name, fields) => {
            ctx.resolve_type_name(name)?;
            for (_, v) in fields.iter_mut() {
                rewrite_expr(v, ctx, bound)?;
            }
            fill_literal(name, fields, ctx, bound)
        }
        Expr::GenericRecordLiteral(name, type_args, fields) => {
            ctx.resolve_type_name(name)?;
            for type_arg in type_args {
                rewrite_type(type_arg, ctx)?;
            }
            for (_, v) in fields.iter_mut() {
                rewrite_expr(v, ctx, bound)?;
            }
            fill_literal(name, fields, ctx, bound)
        }
        Expr::Match(scrutinee, arms) => {
            rewrite_expr(scrutinee, ctx, bound)?;
            for arm in arms {
                if ctx.chars_as_code_points || ctx.variant_fields.is_some() {
                    rewrite_pattern(&mut arm.pattern, ctx)?;
                }
                let mut inner = bound.clone();
                pattern_names(&arm.pattern, &mut inner);
                if let Some(g) = &mut arm.guard {
                    rewrite_expr(g, ctx, &inner)?;
                }
                rewrite_block(&mut arm.body, ctx, &inner)?;
            }
            Ok(())
        }
        Expr::Spawn(b) | Expr::SpawnScope(b) => rewrite_block(b, ctx, bound),
        Expr::Channel(element_type, cap) => {
            rewrite_type(element_type, ctx)?;
            if let Some(c) = cap {
                rewrite_expr(c, ctx, bound)?;
            }
            Ok(())
        }
        Expr::CharLiteral(c) => {
            if ctx.chars_as_code_points {
                // Native strings end at a zero byte, so this one value would silently become the empty string.
                if *c == '\0' {
                    return Err("the native backend cannot represent the NUL character; run the program with --run".to_string());
                }
                *expr = Expr::SizedIntLiteral(u32::from(*c).into(), IntKind::Char);
            }
            Ok(())
        }
        Expr::IntLiteral(_)
        | Expr::FloatLiteral(_)
        | Expr::StringLiteral(_)
        | Expr::BoolLiteral(_) => Ok(()),
    }
}

fn rewrite_type(ty: &mut Type, ctx: &RewriteCtx) -> Result<(), String> {
    match ty {
        Type::Named(name, args) => {
            ctx.resolve_type_name(name)?;
            for arg in args {
                rewrite_type(arg, ctx)?;
            }
        }
        Type::Mul(left, right) | Type::Div(left, right) => {
            rewrite_type(left, ctx)?;
            rewrite_type(right, ctx)?;
        }
        Type::Pow(inner, _) => rewrite_type(inner, ctx)?,
        Type::Fn(params, ret) => {
            for param in params {
                rewrite_type(param, ctx)?;
            }
            rewrite_type(ret, ctx)?;
        }
        Type::Dyn(names) => {
            for name in names {
                ctx.resolve_type_name(name)?;
            }
        }
    }
    Ok(())
}

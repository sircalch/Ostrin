//! Native-only rewrite of the forms that the C emitters do not have, in terms of others that all of them do:
//!
//! - `x = loop { … break v … }` becomes a `while true` that leaves `v` in an `Option`;
//! - `m[k]` on a Map becomes a call to a generated function that looks the key up, or stops the program;
//! - `for x in set` goes through `set.to_list()`;
//! - `xs.map(f)`, with `f` a name, becomes `xs.map(fn(x) { f(x) })`;
//! - `xs.sorted()` and the other methods of `lists.ostrin` become calls to the functions of that file;
//! - `m.length()` and the other methods of `methods.ostrin` become calls to the functions of that file;
//! - a value that turns into a `dyn Trait` inside `Some(…)`, in a `return` or at the end of a branch goes through a
//!   generated function that takes and returns `dyn Trait`, because every emitter converts arguments;
//! - `tool.run(x)`, with `run` a field that holds a function, becomes `{ tool.run }(x)`;
//! - a branch that never ends, as in `None => panic("no")`, gets a value of the type of the others after it. The program
//!   never reaches that value.
//!
//! The interpreter runs the program as it was written.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};

use crate::ast::{
    Arg, Block, Expr, FunctionDecl, Item, LocatedStmt, MatchArm, Param, SourceRange, Span, Stmt,
    Type, UnaryOp,
};
use crate::rewrite::Rewrite;
use crate::typeck::{
    block_always_returns, is_open_type, never_ends, resolve_type_with_type_subst, type_from_ty,
    TypedProgram,
};
use crate::types::{ty_contains_unknown, Ty};

/// The first line of the expressions that this pass adds, after those of any file.
const PLACED_LINES: usize = 1 << 24;

struct Pass<'a> {
    typed: &'a TypedProgram,
    /// Whether `panic` is the built-in one.
    panics: bool,
    changed: Cell<bool>,
    count: Cell<usize>,
    /// The variable, and its type, that keeps the value of each loop around the current statement, innermost last. A loop without a
    /// value has none.
    results: RefCell<Vec<Option<(String, Type)>>>,
    /// The Map types that have a function to look a key up, in the order of their numbers.
    lookups: RefCell<Vec<(Ty, Ty)>>,
    /// The functions of `lists.ostrin` that the program needs.
    lists: RefCell<BTreeSet<String>>,
    /// The functions of `methods.ostrin` that the program needs.
    methods: RefCell<BTreeSet<String>>,
    /// The `dyn Trait` types that have a function to turn a value into one.
    boxes: RefCell<Vec<Ty>>,
}

/// The program without those forms, or `None` when it has none of them.
pub fn rewrite(items: &[Item], typed: &TypedProgram) -> Option<Vec<Item>> {
    let pass = Pass {
        typed,
        panics: !items
            .iter()
            .any(|item| matches!(item, Item::Function(f) if f.name == "panic")),
        changed: Cell::new(false),
        count: Cell::new(0),
        results: RefCell::new(Vec::new()),
        lookups: RefCell::new(Vec::new()),
        lists: RefCell::new(BTreeSet::new()),
        methods: RefCell::new(BTreeSet::new()),
        boxes: RefCell::new(Vec::new()),
    };
    let mut items = pass.items(items);
    if !pass.changed.get() {
        return None;
    }
    for (index, (key, value)) in pass.lookups.borrow().iter().enumerate() {
        items.push(Item::Function(lookup_function(index, key, value)));
    }
    for (index, ty) in pass.boxes.borrow().iter().enumerate() {
        let params = vec![param("value", ty)];
        let body = Block {
            stmts: Vec::new(),
            tail: Some(Box::new(ident("value"))),
        };
        items.push(Item::Function(function(box_name(index), params, ty, body)));
    }
    let functions = crate::methods::with_their_calls(&pass.methods.borrow());
    items.extend(
        functions
            .into_iter()
            .map(|f| Item::Function(f.as_ref().clone())),
    );
    let needed = pass.lists.into_inner();
    if !needed.is_empty() {
        items.extend(list_functions(&needed));
    }
    Some(items)
}

/// The methods of List that `lists.ostrin` has.
const LIST_METHODS: &[&str] = &[
    "is_empty",
    "first",
    "last",
    "get",
    "contains",
    "index_of",
    "slice",
    "concat",
    "reversed",
    "sorted",
    "sorted_by",
    "sum",
    "max",
    "min",
    "insert",
    "pop",
    "clear",
];

/// The function that does what `method` does on a list of `element`.
fn list_function(method: &str, element: &Ty) -> String {
    match (method, element) {
        ("sum", Ty::Int | Ty::Float | Ty::Float32 | Ty::Sized(_)) => {
            format!("ostrin_list_sum_{}", element.describe())
        }
        _ => format!("ostrin_list_{method}"),
    }
}

/// The declarations of the functions called `needed`.
fn list_functions(needed: &BTreeSet<String>) -> Vec<Item> {
    let mut source = include_str!("lists.ostrin").to_string();
    // A sum of numbers starts from the zero of their type.
    for name in needed {
        if let Some(number) = name.strip_prefix("ostrin_list_sum_") {
            let zero = if number.starts_with("Float") {
                "0.0"
            } else {
                "0"
            };
            source.push_str(&format!(
                "\nfn {name}(items: List<{number}>) -> {number} {{\n    mut total: {number} = {zero}\n    for item in items {{\n        total = total + item\n    }}\n    total\n}}\n"
            ));
        }
    }
    let tokens = crate::lexer::Lexer::new(&source)
        .tokenize()
        .expect("lists.ostrin has no lexical errors");
    let (items, errors) = crate::parser::Parser::new(tokens).parse_program();
    assert!(errors.is_empty(), "lists.ostrin has errors: {errors:?}");
    items
        .into_iter()
        .filter_map(|item| match item {
            Item::Function(mut f) if needed.contains(&f.name) => {
                // What the checker finds out is kept by file and position, so these need a file of their own.
                f.source_file = Some("<lists>".to_string());
                Some(Item::Function(f))
            }
            _ => None,
        })
        .collect()
}

fn lookup_name(index: usize) -> String {
    format!("ostrin_map_at_{index}")
}

fn box_name(index: usize) -> String {
    format!("ostrin_as_dyn_{index}")
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    let args = args.into_iter().map(Arg::Positional).collect();
    Expr::Call(Box::new(ident(name)), args)
}

fn method(object: Expr, name: &str, args: Vec<Expr>) -> Expr {
    let args = args.into_iter().map(Arg::Positional).collect();
    Expr::Call(
        Box::new(Expr::FieldAccess(Box::new(object), name.to_string())),
        args,
    )
}

fn located(stmt: Stmt) -> LocatedStmt {
    LocatedStmt {
        stmt,
        span: Span::default(),
    }
}

fn param(name: &str, ty: &Ty) -> Param {
    Param {
        name: name.to_string(),
        ty: type_from_ty(ty),
        default: None,
        is_mut: false,
    }
}

fn function(name: String, params: Vec<Param>, ret: &Ty, body: Block) -> FunctionDecl {
    FunctionDecl {
        name,
        is_pub: false,
        generics: Vec::new(),
        params,
        return_type: type_from_ty(ret),
        body,
        span: Span::default(),
        source_file: None,
    }
}

/// `fn ostrin_map_at_N(map: Map<K, V>, key: K) -> V`.
fn lookup_function(index: usize, key: &Ty, value: &Ty) -> FunctionDecl {
    let map = Ty::Map(Box::new(key.clone()), Box::new(value.clone()));
    let message = Expr::StringLiteral("the map has no key '".to_string());
    let shown = match key {
        Ty::String => Some(ident("key")),
        Ty::Int | Ty::Bool | Ty::Char | Ty::Sized(_) => {
            Some(method(ident("key"), "to_string", Vec::new()))
        }
        _ => None,
    };
    let message = match shown {
        Some(shown) => {
            let add = |a, b| Expr::Binary(crate::ast::BinOp::Add, Box::new(a), Box::new(b));
            add(add(message, shown), Expr::StringLiteral("'".to_string()))
        }
        None => Expr::StringLiteral("the map does not have that key".to_string()),
    };
    let stop = Block {
        stmts: vec![located(Stmt::Expr(call("panic", vec![message])))],
        tail: None,
    };
    let body = Block {
        stmts: vec![
            located(Stmt::Binding {
                mut_: false,
                name: "found".to_string(),
                ty: None,
                value: method(ident("map"), "get", vec![ident("key")]),
            }),
            located(Stmt::Expr(Expr::If(
                Box::new(method(ident("found"), "is_none", Vec::new())),
                stop,
                None,
            ))),
        ],
        tail: Some(Box::new(method(ident("found"), "unwrap", Vec::new()))),
    };
    let params = vec![param("map", &map), param("key", key)];
    function(lookup_name(index), params, value, body)
}

/// `e` with its literals written as numbers of the type `number`, when that is not `Int` or `Float`.
fn with_kind(e: Expr, number: &Ty) -> Expr {
    match (e, number) {
        (Expr::Located(inner, range), _) => {
            Expr::Located(Box::new(with_kind(*inner, number)), range)
        }
        (Expr::IntLiteral(n), Ty::Sized(kind)) => Expr::SizedIntLiteral(n as i128, *kind),
        (Expr::FloatLiteral(n), Ty::Float32) => Expr::Float32Literal(n as f32),
        (Expr::Unary(UnaryOp::Neg, inner), Ty::Sized(kind)) => match inner.unlocated() {
            Expr::IntLiteral(n) => Expr::SizedIntLiteral(-(*n as i128), *kind),
            _ => Expr::Unary(UnaryOp::Neg, inner),
        },
        (Expr::Unary(op, inner), _) => Expr::Unary(op, Box::new(with_kind(*inner, number))),
        (Expr::ListLiteral(items), _) => Expr::ListLiteral(
            items
                .into_iter()
                .map(|item| with_kind(item, number))
                .collect(),
        ),
        (e, _) => e,
    }
}

/// `e` with its untyped numbers given the types that they have in a value of type `ty`.
fn with_numbers_of(e: Expr, ty: &Ty) -> Expr {
    match (e, ty) {
        (Expr::Located(inner, range), _) => {
            Expr::Located(Box::new(with_numbers_of(*inner, ty)), range)
        }
        (Expr::ListLiteral(items), Ty::List(element)) => Expr::ListLiteral(
            items
                .into_iter()
                .map(|item| with_numbers_of(item, element))
                .collect(),
        ),
        (Expr::MapLiteral(entries), Ty::Map(key, value)) => Expr::MapLiteral(
            entries
                .into_iter()
                .map(|(k, v)| (with_numbers_of(k, key), with_numbers_of(v, value)))
                .collect(),
        ),
        (e, _) => with_kind(e, ty),
    }
}

/// The number of `item` in `known`, where it is added if it is new.
fn number_of<T: PartialEq>(known: &RefCell<Vec<T>>, item: T) -> usize {
    let mut known = known.borrow_mut();
    known.iter().position(|k| *k == item).unwrap_or_else(|| {
        known.push(item);
        known.len() - 1
    })
}

impl Pass<'_> {
    fn ty(&self, e: &Expr) -> Option<&Ty> {
        let recorded = |e: &Expr| self.typed.node_types.get(&(e as *const Expr as usize));
        recorded(e)
            .filter(|ty| !ty_contains_unknown(ty))
            .or_else(|| recorded(e.unlocated()))
    }

    fn change(&self) {
        self.changed.set(true);
    }

    fn body_of_loop(&self, body: &Block, result: Option<(String, Type)>) -> Block {
        self.results.borrow_mut().push(result);
        let body = self.block(body);
        self.results.borrow_mut().pop();
        body
    }

    /// The statements that do what the loop `e` does, and the expression that reads its value afterwards.
    fn lower_loop(&self, e: &Expr) -> Option<(Vec<LocatedStmt>, Option<Expr>)> {
        let Expr::Loop(body) = e.unlocated() else {
            return None;
        };
        let ty = self.ty(e).cloned().unwrap_or(Ty::Unknown);
        let has_value = !matches!(ty, Ty::Unknown | Ty::Void);
        if has_value && ty_contains_unknown(&ty) {
            return None;
        }
        self.change();
        let name = has_value.then(|| {
            self.count.set(self.count.get() + 1);
            (
                format!("ostrin_loop_{}", self.count.get()),
                type_from_ty(&ty),
            )
        });
        let mut stmts = Vec::new();
        if let Some((name, ty)) = &name {
            stmts.push(located(Stmt::Binding {
                mut_: true,
                name: name.clone(),
                ty: Some(Type::Named("Option".to_string(), vec![ty.clone()])),
                value: ident("None"),
            }));
        }
        let value = name
            .as_ref()
            .map(|(name, _)| method(ident(name), "unwrap", Vec::new()));
        stmts.push(located(Stmt::While {
            cond: Expr::BoolLiteral(true),
            body: self.body_of_loop(body, name),
        }));
        Some((stmts, value))
    }

    /// `block`, which never ends, followed by a value of type `ty`.
    fn with_value(&self, block: Block, ty: Type) -> Block {
        self.change();
        self.count.set(self.count.get() + 1);
        let name = format!("ostrin_never_{}", self.count.get());
        // In a generic function the types are found by position, so each new expression needs one that nothing else has.
        let placed = |e: Expr, column: usize| {
            let at = Span {
                line: PLACED_LINES + self.count.get(),
                col: column,
            };
            Expr::Located(Box::new(e), SourceRange { start: at, end: at })
        };
        let Block { mut stmts, tail } = block;
        stmts.extend(tail.map(|tail| located(Stmt::Expr(*tail))));
        stmts.push(located(Stmt::Binding {
            mut_: false,
            name: name.clone(),
            ty: Some(Type::Named("Option".to_string(), vec![ty])),
            value: placed(ident("None"), 1),
        }));
        let value = method(placed(ident(&name), 2), "unwrap", Vec::new());
        Block {
            stmts,
            tail: Some(Box::new(placed(value, 3))),
        }
    }

    /// The `if` or `match` called `e`, when it gives a value and some of its `branches` never end: these get one too.
    fn with_all_values(&self, e: &Expr, branches: &[&Block]) -> Option<Expr> {
        let never = |block: &Block| never_ends(block, self.panics, &self.typed.own_panics);
        if !branches.iter().any(|block| never(block)) {
            return None;
        }
        let site = |block: &&Block| {
            let tail = block.tail.as_deref()?.unlocated() as *const Expr as usize;
            self.typed.dyn_sites.get(&tail)
        };
        let ty = branches.iter().find_map(site).or_else(|| self.ty(e))?;
        if *ty == Ty::Void || ty_contains_unknown(ty) {
            return None;
        }
        let ty = type_from_ty(ty);
        let fill = |block: &Block| match never(block) {
            true => self.with_value(self.block(block), ty.clone()),
            false => self.block(block),
        };
        Some(match e {
            Expr::If(cond, yes, Some(no)) => Expr::If(self.boxed(cond), fill(yes), Some(fill(no))),
            Expr::Match(scrutinee, arms) => Expr::Match(
                self.boxed(scrutinee),
                arms.iter()
                    .map(|arm| MatchArm {
                        pattern: arm.pattern.clone(),
                        guard: arm.guard.as_ref().map(|guard| self.expr(guard)),
                        body: fill(&arm.body),
                    })
                    .collect(),
            ),
            _ => return None,
        })
    }

    /// `f` as a function literal, when it is the name of a function.
    fn literal_of(&self, f: &Expr) -> Option<Expr> {
        let Expr::Ident(name) = f.unlocated() else {
            return None;
        };
        let Some(Ty::Fn(params, _)) = self.ty(f) else {
            return None;
        };
        let names: Vec<String> = (0..params.len())
            .map(|index| format!("ostrin_arg_{index}"))
            .collect();
        let args = names.iter().map(|name| ident(name)).collect();
        let body = Block {
            stmts: Vec::new(),
            tail: Some(Box::new(call(name, args))),
        };
        Some(Expr::Lambda(names, body))
    }

    /// A call to a method of `methods.ostrin` as a call to its function.
    fn built_in_method(&self, callee: &Expr, explicit: &[Type], args: &[Arg]) -> Option<Expr> {
        let Expr::FieldAccess(object, name) = callee.unlocated() else {
            return None;
        };
        let address = callee.unlocated() as *const Expr as usize;
        if !self.typed.built_in_methods.contains(&address) {
            return None;
        }
        let receiver = self.ty(object)?;
        let f = crate::methods::of_receiver(receiver, name)?;
        let types = crate::methods::receiver_types(f, receiver)?;
        self.methods.borrow_mut().insert(f.name.clone());
        self.change();
        let mut all = vec![Arg::Positional(self.expr(object))];
        for (index, (arg, new)) in args.iter().zip(self.args(args)).enumerate() {
            let (Arg::Positional(value) | Arg::Named(_, value)) = arg;
            let (Arg::Positional(new) | Arg::Named(_, new)) = new;
            let new = self.literal_of(value).unwrap_or(new);
            let declared = match arg {
                Arg::Positional(_) => f.params.get(index + 1),
                Arg::Named(name, _) => f.params.iter().find(|param| param.name == *name),
            };
            let new = match declared.map(|param| &param.ty) {
                Some(Type::Fn(..)) | None => new,
                Some(ty) => with_numbers_of(
                    new,
                    &resolve_type_with_type_subst(ty, &types, &HashMap::new()),
                ),
            };
            all.push(match arg {
                Arg::Positional(_) => Arg::Positional(new),
                Arg::Named(name, _) => Arg::Named(name.clone(), new),
            });
        }
        let function = Box::new(ident(&f.name));
        if explicit.is_empty() {
            return Some(Expr::Call(function, all));
        }
        let mut explicit = explicit.iter().cloned();
        let all_types = f
            .generics
            .iter()
            .map(|generic| match types.get(&generic.name) {
                Some(ty) => Some(type_from_ty(ty)),
                None => explicit.next(),
            })
            .collect::<Option<Vec<Type>>>()?;
        Some(Expr::GenericCall(function, all_types, all))
    }

    fn form(&self, e: &Expr) -> Option<Expr> {
        match e {
            Expr::If(_, yes, Some(no)) => self.with_all_values(e, &[yes, no]),
            // A `match` that is there for what it does may have arms with a value, which nobody takes.
            Expr::Match(scrutinee, arms) if self.ty(e) == Some(&Ty::Void) => {
                let gives = |arm: &MatchArm| {
                    let ty = arm.body.tail.as_deref().and_then(|tail| self.ty(tail));
                    ty.is_some_and(|ty| *ty != Ty::Void)
                };
                if !arms.iter().any(gives) {
                    return None;
                }
                self.change();
                let arms = arms.iter().map(|arm| {
                    let mut body = self.block(&arm.body);
                    if gives(arm) {
                        let value = body.tail.take().map(|value| located(Stmt::Expr(*value)));
                        body.stmts.extend(value);
                    }
                    MatchArm {
                        pattern: arm.pattern.clone(),
                        guard: arm.guard.as_ref().map(|guard| self.expr(guard)),
                        body,
                    }
                });
                Some(Expr::Match(self.boxed(scrutinee), arms.collect()))
            }
            Expr::Match(_, arms) => {
                let branches: Vec<&Block> = arms.iter().map(|arm| &arm.body).collect();
                self.with_all_values(e, &branches)
            }
            Expr::Loop(_) => {
                let (stmts, value) = self.lower_loop(e)?;
                Some(Expr::Block(Block {
                    stmts,
                    tail: value.map(Box::new),
                }))
            }
            Expr::Index(object, index) => {
                let Some(Ty::Map(key, value)) = self.ty(object) else {
                    return None;
                };
                let (map, at) = (self.expr(object), self.expr(index));
                self.change();
                if is_open_type(key) || is_open_type(value) {
                    return Some(method(method(map, "get", vec![at]), "unwrap", Vec::new()));
                }
                let number = number_of(&self.lookups, ((**key).clone(), (**value).clone()));
                Some(call(&lookup_name(number), vec![map, at]))
            }
            // `[]` says nothing about its elements, but the checker knows them from the values around it.
            Expr::ListLiteral(items) if items.is_empty() => match self.ty(e) {
                Some(Ty::List(element)) if !ty_contains_unknown(element) => {
                    self.change();
                    Some(Expr::EmptyCollection(
                        "List".to_string(),
                        vec![type_from_ty(element)],
                    ))
                }
                _ => None,
            },
            Expr::GenericCall(callee, types, args) => self.built_in_method(callee, types, args),
            Expr::Call(callee, args) => {
                let Expr::FieldAccess(object, name) = callee.unlocated() else {
                    return None;
                };
                if let (Some(Ty::List(element)), true) =
                    (self.ty(object), LIST_METHODS.contains(&name.as_str()))
                {
                    let function = list_function(name, element);
                    self.lists.borrow_mut().insert(function.clone());
                    self.change();
                    let mut all = vec![Arg::Positional(self.expr(object))];
                    for (arg, new) in args.iter().zip(self.args(args)) {
                        let literal = match arg {
                            Arg::Positional(value) => self.literal_of(value),
                            Arg::Named(..) => None,
                        };
                        let new = literal.map_or(new, Arg::Positional);
                        // The index of `insert` and those of the like are not elements.
                        let is_element =
                            matches!(name.as_str(), "contains" | "index_of" | "concat")
                                || name == "insert" && all.len() == 2;
                        all.push(match new {
                            Arg::Positional(value) if is_element => {
                                Arg::Positional(with_kind(value, element))
                            }
                            new => new,
                        });
                    }
                    return Some(Expr::Call(Box::new(ident(&function)), all));
                }
                let address = callee.unlocated() as *const Expr as usize;
                if self.typed.field_calls.contains(&address) {
                    // As a block, the callee is a value and not the name of a method.
                    self.change();
                    let held = Block {
                        stmts: Vec::new(),
                        tail: Some(self.boxed(callee)),
                    };
                    return Some(Expr::Call(Box::new(Expr::Block(held)), self.args(args)));
                }
                if let Some(new) = self.built_in_method(callee, &[], args) {
                    return Some(new);
                }
                let takes_function = matches!(
                    name.as_str(),
                    "map" | "filter" | "fold" | "any" | "all" | "find"
                ) && matches!(self.ty(object), Some(Ty::List(_)));
                if !takes_function {
                    return None;
                }
                let literals: Vec<Option<Expr>> = args
                    .iter()
                    .map(|arg| match arg {
                        Arg::Positional(value) => self.literal_of(value),
                        Arg::Named(..) => None,
                    })
                    .collect();
                if literals.iter().all(Option::is_none) {
                    return None;
                }
                self.change();
                let args = self
                    .args(args)
                    .into_iter()
                    .zip(literals)
                    .map(|(arg, literal)| literal.map_or(arg, Arg::Positional))
                    .collect();
                Some(Expr::Call(self.boxed(callee), args))
            }
            _ => None,
        }
    }
}

impl Rewrite for Pass<'_> {
    fn function(&self, f: &FunctionDecl) -> FunctionDecl {
        let body = self.block(&f.body);
        let gives = !matches!(&f.return_type, Type::Named(name, _) if name == "Void");
        let lacks = never_ends(&f.body, self.panics, &self.typed.own_panics)
            && !block_always_returns(&f.body);
        FunctionDecl {
            body: match gives && lacks {
                true => self.with_value(body, f.return_type.clone()),
                false => body,
            },
            ..f.clone()
        }
    }

    fn expr(&self, e: &Expr) -> Expr {
        if let Expr::Located(inner, range) = e {
            return Expr::Located(self.boxed(inner), *range);
        }
        let new = self.form(e).unwrap_or_else(|| self.expr_parts(e));
        match self.typed.dyn_sites.get(&(e as *const Expr as usize)) {
            Some(ty) => {
                self.change();
                call(&box_name(number_of(&self.boxes, ty.clone())), vec![new])
            }
            None => new,
        }
    }

    fn stmt(&self, s: &Stmt) -> Stmt {
        match s {
            Stmt::While { cond, body } => Stmt::While {
                cond: self.expr(cond),
                body: self.body_of_loop(body, None),
            },
            Stmt::For {
                pattern,
                iter,
                body,
            } => {
                let mut source = self.expr(iter);
                if matches!(self.ty(iter), Some(Ty::Set(_))) {
                    self.change();
                    source = method(source, "to_list", Vec::new());
                }
                Stmt::For {
                    pattern: pattern.clone(),
                    iter: source,
                    body: self.body_of_loop(body, None),
                }
            }
            _ => self.stmt_parts(s),
        }
    }

    /// Loops become statements of the block that has them; elsewhere they need a block of their own.
    fn block(&self, block: &Block) -> Block {
        let mut stmts = Vec::with_capacity(block.stmts.len());
        for s in &block.stmts {
            let value = match &s.stmt {
                Stmt::Binding { value, .. }
                | Stmt::Assign { value, .. }
                | Stmt::Return(Some(value))
                | Stmt::Expr(value) => Some(value),
                Stmt::Break(Some(value)) => {
                    let result = self.results.borrow().last().cloned().flatten();
                    if let Some(name) = result {
                        let (name, ty) = name;
                        // With its type written, a value such as `None` needs nothing around it to be understood.
                        let given = format!("{name}_value");
                        stmts.push(LocatedStmt {
                            stmt: Stmt::Binding {
                                mut_: false,
                                name: given.clone(),
                                ty: Some(ty),
                                value: self.expr(value),
                            },
                            span: s.span,
                        });
                        let value = call("Some", vec![ident(&given)]);
                        for stmt in [Stmt::Assign { name, value }, Stmt::Break(None)] {
                            stmts.push(LocatedStmt { stmt, span: s.span });
                        }
                        continue;
                    }
                    // `break say()`: there is no value to keep, only something to do.
                    for stmt in [Stmt::Expr(self.expr(value)), Stmt::Break(None)] {
                        stmts.push(LocatedStmt { stmt, span: s.span });
                    }
                    self.change();
                    continue;
                }
                _ => None,
            };
            let lowered = value.and_then(|value| self.lower_loop(value));
            let Some((before, after)) = lowered else {
                stmts.push(LocatedStmt {
                    stmt: self.stmt(&s.stmt),
                    span: s.span,
                });
                continue;
            };
            stmts.extend(before);
            let Some(value) = after else {
                // `return loop { ... }` without a value still leaves the function.
                if matches!(s.stmt, Stmt::Return(_)) {
                    stmts.push(LocatedStmt {
                        stmt: Stmt::Return(None),
                        span: s.span,
                    });
                }
                continue;
            };
            let stmt = match &s.stmt {
                Stmt::Binding { mut_, name, ty, .. } => Stmt::Binding {
                    mut_: *mut_,
                    name: name.clone(),
                    ty: ty.clone(),
                    value,
                },
                Stmt::Assign { name, .. } => Stmt::Assign {
                    name: name.clone(),
                    value,
                },
                Stmt::Return(_) => Stmt::Return(Some(value)),
                _ => continue,
            };
            stmts.push(LocatedStmt { stmt, span: s.span });
        }
        let mut tail = None;
        if let Some(e) = &block.tail {
            match self.lower_loop(e) {
                Some((before, after)) => {
                    stmts.extend(before);
                    tail = after.map(Box::new);
                }
                None => tail = Some(self.boxed(e)),
            }
        }
        Block { stmts, tail }
    }
}

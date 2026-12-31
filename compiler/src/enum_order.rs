//! Writes the `compare` of every enum with `derives Ord` that has none: the variants go in the order they are declared,
//! and two values of the same variant compare their fields. The checker, the interpreter and the native backend then see
//! an ordinary implementation.

use crate::ast::{
    BinOp, Block, EnumDecl, Expr, FunctionDecl, ImplDecl, Item, LocatedStmt, MatchArm, Param,
    Pattern, Stmt, Type, VariantDecl,
};

pub fn write_comparisons(items: &mut Vec<Item>) {
    let has_own = |name: &str| {
        items.iter().any(|item| {
            matches!(item, Item::Impl(found) if found.type_name == name
                && found.methods.iter().any(|method| method.name == "compare"))
        })
    };
    let written: Vec<Item> = items
        .iter()
        .filter_map(|item| match item {
            Item::Enum(e)
                if e.generics.is_empty()
                    && e.derives.iter().any(|name| name == "Ord")
                    && !has_own(&e.name) =>
            {
                Some(Item::Impl(implementation(e)))
            }
            _ => None,
        })
        .collect();
    items.extend(written);
}

fn ident(name: &str) -> Expr {
    Expr::Ident(name.to_string())
}

fn arm(pattern: Pattern, body: Block) -> MatchArm {
    MatchArm {
        pattern,
        guard: None,
        body,
    }
}

fn gives(value: Expr) -> Block {
    Block {
        stmts: Vec::new(),
        tail: Some(Box::new(value)),
    }
}

/// The pattern of `variant`, with each field in a variable called `prefix` and its number, or ignored.
fn pattern(variant: &VariantDecl, prefix: Option<&str>) -> Pattern {
    if variant.fields.is_empty() {
        return Pattern::Ident(variant.name.clone());
    }
    let fields = (0..variant.fields.len())
        .map(|at| {
            let part = prefix.map_or(Pattern::Wildcard, |prefix| {
                Pattern::Ident(format!("{prefix}{at}"))
            });
            (format!("@{at}"), part)
        })
        .collect();
    Pattern::Variant(variant.name.clone(), fields)
}

fn implementation(e: &EnumDecl) -> ImplDecl {
    let at = |stmt| LocatedStmt { stmt, span: e.span };
    let less_or_greater = |a: &str, b: &str| {
        [(BinOp::Lt, "Less"), (BinOp::Gt, "Greater")].map(|(op, answer)| {
            let answer = Block {
                stmts: vec![at(Stmt::Return(Some(ident(answer))))],
                tail: None,
            };
            let test = Expr::Binary(op, Box::new(ident(a)), Box::new(ident(b)));
            at(Stmt::Expr(Expr::If(Box::new(test), answer, None)))
        })
    };
    let rank = |name: &str, of: &str| {
        let arms = e.variants.iter().enumerate().map(|(number, variant)| {
            arm(
                pattern(variant, None),
                gives(Expr::IntLiteral(number as i64)),
            )
        });
        at(Stmt::Binding {
            mut_: false,
            name: name.to_string(),
            ty: None,
            value: Expr::Match(Box::new(ident(of)), arms.collect()),
        })
    };
    let mut stmts = vec![rank("rank", "self"), rank("other_rank", "other")];
    stmts.extend(less_or_greater("rank", "other_rank"));
    for variant in e.variants.iter().filter(|v| !v.fields.is_empty()) {
        let fields = (0..variant.fields.len())
            .flat_map(|at| less_or_greater(&format!("mine{at}"), &format!("theirs{at}")))
            .collect();
        let only = |prefix, body, scrutinee| {
            let mut arms = vec![arm(pattern(variant, Some(prefix)), body)];
            if e.variants.len() > 1 {
                let nothing = Block {
                    stmts: Vec::new(),
                    tail: None,
                };
                arms.push(arm(Pattern::Wildcard, nothing));
            }
            Block {
                stmts: vec![at(Stmt::Expr(Expr::Match(
                    Box::new(ident(scrutinee)),
                    arms,
                )))],
                tail: None,
            }
        };
        let compare = Block {
            stmts: fields,
            tail: None,
        };
        let inner = only("theirs", compare, "other");
        stmts.extend(only("mine", inner, "self").stmts);
    }
    let param = |name: &str| Param {
        name: name.to_string(),
        ty: Type::Named("Self".to_string(), Vec::new()),
        default: None,
        is_mut: false,
    };
    ImplDecl {
        generics: Vec::new(),
        trait_name: Some("Ord".to_string()),
        trait_args: Vec::new(),
        type_name: e.name.clone(),
        type_args: Vec::new(),
        module_path: e.module_path.clone(),
        methods: vec![FunctionDecl {
            name: "compare".to_string(),
            is_pub: false,
            generics: Vec::new(),
            params: vec![param("self"), param("other")],
            return_type: Type::Named("Ordering".to_string(), Vec::new()),
            body: Block {
                stmts,
                tail: Some(Box::new(ident("Equal"))),
            },
            span: e.span,
            source_file: e.source_file.clone(),
        }],
        span: e.span,
        source_file: e.source_file.clone(),
    }
}

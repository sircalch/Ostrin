//! A register machine for the numeric part of a program.
//!
//! Walking the syntax tree costs far more than the arithmetic it performs. A function, or a loop, that only works with
//! `Int`, `Float`, `Bool` and lists of them is translated once to compact instructions over numbered registers. Anything
//! else makes the translation give up, and the tree walker runs that code as always; it still uses this machine for the
//! numeric functions and loops inside it. Results, evaluation order and error messages are the same in both.

use super::{convert_numeric, detmath, math, regress, Env, NameMap, RuntimeError, Value};
use crate::ast::*;
use crate::ast_scan::{block_any, expr_any};
use crate::typeck::ExprKey;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

type SharedList = Rc<RefCell<Vec<Value>>>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Elem {
    Int,
    Float,
    Bool,
    /// The list was empty when its loop was translated, and nothing has said what it holds yet.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ty {
    Int,
    Float,
    Bool,
    /// The register holds a position in the run's table of lists.
    List(Elem),
}

/// `K` instructions take a small constant instead of a second register. `N` jumps are taken when the comparison is
/// false, which for `Float` differs from the opposite comparison because of NaN.
#[derive(Debug, Clone, Copy)]
enum Op {
    Const(u16, u32),
    Move(u16, u16),
    AddI(u16, u16, u16),
    SubI(u16, u16, u16),
    MulI(u16, u16, u16),
    DivI(u16, u16, u16),
    RemI(u16, u16, u16),
    AddIK(u16, u16, i32),
    SubIK(u16, u16, i32),
    MulIK(u16, u16, i32),
    DivIK(u16, u16, i32),
    RemIK(u16, u16, i32),
    NegI(u16, u16),
    AbsI(u16, u16),
    AddF(u16, u16, u16),
    SubF(u16, u16, u16),
    MulF(u16, u16, u16),
    DivF(u16, u16, u16),
    RemF(u16, u16, u16),
    NegF(u16, u16),
    AbsF(u16, u16),
    Sqrt(u16, u16),
    Math(u16, u16, u16),
    Pow(u16, u16, u16),
    Atan2(u16, u16, u16),
    IsFinite(u16, u16),
    IntToFloat(u16, u16),
    FloatToInt(u16, u16),
    Not(u16, u16),
    LtI(u16, u16, u16),
    LeI(u16, u16, u16),
    EqI(u16, u16, u16),
    NeI(u16, u16, u16),
    LtF(u16, u16, u16),
    LeF(u16, u16, u16),
    EqF(u16, u16, u16),
    NeF(u16, u16, u16),
    Jump(u32),
    JumpTrue(u16, u32),
    JumpFalse(u16, u32),
    JLtI(u16, u16, u32),
    JLeI(u16, u16, u32),
    JEqI(u16, u16, u32),
    JNeI(u16, u16, u32),
    JLtK(u16, i32, u32),
    JLeK(u16, i32, u32),
    JGtK(u16, i32, u32),
    JGeK(u16, i32, u32),
    JEqK(u16, i32, u32),
    JNeK(u16, i32, u32),
    JLtF(u16, u16, u32),
    JLeF(u16, u16, u32),
    JEqF(u16, u16, u32),
    JNeF(u16, u16, u32),
    JNLtF(u16, u16, u32),
    JNLeF(u16, u16, u32),
    /// Advances a loop counter; leaves the loop if the counter cannot go further.
    Step(u16, i32, u32),
    ListLen(u16, u16),
    ListGet(u16, u16, u16, Elem),
    ListSet(u16, u16, u16, Elem),
    ListPush(u16, u16, Elem),
    /// Calls a function whose arguments, and then its result, are at the given register of the caller.
    Call(u32, u16),
    Return(u16),
    /// The end of a loop, or of a function without a result.
    End,
}

const _: () = assert!(std::mem::size_of::<Op>() <= 12);

#[derive(Default)]
struct Code {
    ops: Vec<Op>,
    consts: Vec<u64>,
    registers: usize,
}

#[derive(Clone)]
struct Signature {
    params: Vec<Ty>,
    result: Option<Ty>,
}

struct Function {
    code: u32,
    signature: Signature,
    /// Keeps the declaration alive, so that its address, the key of the table, is not reused.
    _decl: Rc<FunctionDecl>,
}

/// A variable that a loop shares with the code around it.
struct Capture {
    name: String,
    ty: Ty,
    register: u16,
    written: bool,
}

struct Region {
    code: u32,
    captures: Vec<Capture>,
    /// The result type of the function around the loop, for a `return` inside it.
    result: Option<Ty>,
}

enum RegionState {
    Ready(Region),
    /// Not translated because of a list whose element type was not known; worth trying again a few times.
    Undecided(u8),
    Failed,
}

/// What the translation needs to know about the program.
pub struct World<'a> {
    pub functions: &'a NameMap<String, Rc<FunctionDecl>>,
    pub variant_to_enum: &'a NameMap<String, String>,
    pub literal_kinds: &'a HashMap<ExprKey, LitKind>,
}

#[derive(Default)]
pub struct Engine {
    codes: Vec<Code>,
    functions: HashMap<usize, Option<Function>, PointerHash>,
    /// Functions that cannot run here, kept for the same reason.
    rejected: Vec<Rc<FunctionDecl>>,
    /// The loops met so far, by address, with the function each one is in. Holding the function keeps the address from
    /// being used again for another loop.
    regions: HashMap<usize, (RegionState, Rc<FunctionDecl>), PointerHash>,
    registers: Vec<u64>,
    frames: Vec<(u32, u32, usize)>,
    lists: Vec<SharedList>,
}

pub type PointerHash = std::hash::BuildHasherDefault<PointerHasher>;

/// Addresses are already well spread; one multiplication moves their entropy to the high bits too.
#[derive(Default)]
pub struct PointerHasher(u64);

impl std::hash::Hasher for PointerHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_usize(*byte as usize);
        }
    }
    fn write_usize(&mut self, value: usize) {
        self.0 = ((self.0 ^ value as u64) >> 3).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

/// Registers that a loop reserves for the variables it shares, below its own.
const CAPTURE_REGISTERS: u16 = 32;
const MAX_REGISTERS: u16 = 4000;
const MAX_DEPTH: usize = 10_000_000;
const MAX_STACK: usize = 16 * 1024 * 1024;
const UNDECIDED_ATTEMPTS: u8 = 8;

/// Built-in functions that win over a declared function of the same name.
const RESERVED: &[&str] = &[
    "print",
    "args",
    "yield",
    "env",
    "path_join",
    "cwd",
    "file_exists",
    "char_from_codepoint",
    "hash",
    "format",
    "format_float_value",
    "temperature_point",
    "temperature_point_to",
    "select",
    "clone",
    "drop",
    "sum",
    "read_file",
    "write_file",
    "parse_csv",
    "parse_int",
    "panic",
    "assert",
    "assert_eq",
];

fn type_of(ty: &Type) -> Option<Ty> {
    let Type::Named(name, args) = ty else {
        return None;
    };
    match (name.as_str(), args.as_slice()) {
        ("Int", []) => Some(Ty::Int),
        ("Float", []) => Some(Ty::Float),
        ("Bool", []) => Some(Ty::Bool),
        ("List", [element]) => match type_of(element)? {
            Ty::Int => Some(Ty::List(Elem::Int)),
            Ty::Float => Some(Ty::List(Elem::Float)),
            Ty::Bool => Some(Ty::List(Elem::Bool)),
            Ty::List(_) => None,
        },
        _ => None,
    }
}

fn result_of(ty: &Type) -> Option<Option<Ty>> {
    match ty {
        Type::Named(name, args) if name == "Void" && args.is_empty() => Some(None),
        other => type_of(other).map(Some),
    }
}

fn signature(decl: &FunctionDecl) -> Option<Signature> {
    if !decl.generics.is_empty() {
        return None;
    }
    Some(Signature {
        params: decl
            .params
            .iter()
            .map(|p| type_of(&p.ty))
            .collect::<Option<_>>()?,
        result: result_of(&decl.return_type)?,
    })
}

fn type_of_value(value: &Value) -> Option<Ty> {
    match value {
        Value::Int(_) => Some(Ty::Int),
        Value::Float(_) => Some(Ty::Float),
        Value::Bool(_) => Some(Ty::Bool),
        Value::List(items) => match items.borrow().first() {
            None => Some(Ty::List(Elem::Unknown)),
            Some(Value::Int(_)) => Some(Ty::List(Elem::Int)),
            Some(Value::Float(_)) => Some(Ty::List(Elem::Float)),
            Some(Value::Bool(_)) => Some(Ty::List(Elem::Bool)),
            Some(_) => None,
        },
        _ => None,
    }
}

/// True when a value of type `given` can go where the translation expected `expected`.
fn accepts(expected: Ty, given: Ty) -> bool {
    expected == given
        || matches!(
            (expected, given),
            (Ty::List(_), Ty::List(Elem::Unknown)) | (Ty::List(Elem::Unknown), Ty::List(_))
        )
}

fn elem_type(elem: Elem) -> Option<Ty> {
    match elem {
        Elem::Int => Some(Ty::Int),
        Elem::Float => Some(Ty::Float),
        Elem::Bool => Some(Ty::Bool),
        Elem::Unknown => None,
    }
}

fn type_elem(ty: Ty) -> Option<Elem> {
    match ty {
        Ty::Int => Some(Elem::Int),
        Ty::Float => Some(Elem::Float),
        Ty::Bool => Some(Elem::Bool),
        Ty::List(_) => None,
    }
}

/// True when evaluating `expr` can assign a variable, so an operand read before it must be copied first.
fn may_assign(expr: &Expr) -> bool {
    expr_any(expr, &|e| {
        matches!(
            e,
            Expr::Block(_) | Expr::If(..) | Expr::Loop(_) | Expr::Match(..)
        )
    })
}

/// True when control never continues after the block.
fn diverges(block: &Block) -> bool {
    if let Some(tail) = &block.tail {
        return expr_diverges(tail);
    }
    match block.stmts.last().map(|s| &s.stmt) {
        Some(Stmt::Return(_)) => true,
        Some(Stmt::Expr(e)) => expr_diverges(e),
        _ => false,
    }
}

fn expr_diverges(expr: &Expr) -> bool {
    match expr.unlocated() {
        Expr::If(_, yes, Some(no)) => diverges(yes) && diverges(no),
        Expr::Block(block) => diverges(block),
        _ => false,
    }
}

struct Loop {
    breaks: Vec<usize>,
    continues: Vec<usize>,
}

/// Functions referred to by the code being translated: their code positions, and the ones still to translate.
struct Pending {
    codes: HashMap<usize, u32>,
    queue: Vec<(Rc<FunctionDecl>, u32)>,
    next_code: u32,
}

struct Translator<'a> {
    world: &'a World<'a>,
    done: &'a HashMap<usize, Option<Function>, PointerHash>,
    pending: &'a mut Pending,
    file: Option<String>,
    code: Code,
    scopes: Vec<Vec<(String, Ty, u16)>>,
    next: u16,
    loops: Vec<Loop>,
    result: Option<Ty>,
    /// Loop counters and sources, which the body must not assign.
    fixed: Vec<u16>,
    env: Option<&'a Env>,
    captures: Vec<Capture>,
    undecided: bool,
}

impl<'a> Translator<'a> {
    fn new(
        world: &'a World<'a>,
        done: &'a HashMap<usize, Option<Function>, PointerHash>,
        pending: &'a mut Pending,
        file: Option<String>,
        result: Option<Ty>,
    ) -> Self {
        Translator {
            world,
            done,
            pending,
            file,
            code: Code::default(),
            scopes: vec![Vec::new()],
            next: 0,
            loops: Vec::new(),
            result,
            fixed: Vec::new(),
            env: None,
            captures: Vec::new(),
            undecided: false,
        }
    }

    fn emit(&mut self, op: Op) {
        self.code.ops.push(op);
    }

    fn here(&self) -> u32 {
        self.code.ops.len() as u32
    }

    fn alloc(&mut self) -> Option<u16> {
        let register = self.next;
        if register >= MAX_REGISTERS {
            return None;
        }
        self.next += 1;
        self.code.registers = self.code.registers.max(self.next as usize);
        Some(register)
    }

    /// Frees the temporaries above `mark` and gives the register for the result: the one asked for, or a new one.
    fn target(&mut self, want: Option<u16>, mark: u16) -> Option<u16> {
        self.next = mark;
        match want {
            Some(register) => Some(register),
            None => self.alloc(),
        }
    }

    fn constant(&mut self, register: u16, bits: u64) {
        let index = match self.code.consts.iter().position(|c| *c == bits) {
            Some(index) => index,
            None => {
                self.code.consts.push(bits);
                self.code.consts.len() - 1
            }
        };
        self.emit(Op::Const(register, index as u32));
    }

    fn patch(&mut self, jumps: Vec<usize>, target: u32) {
        for at in jumps {
            match &mut self.code.ops[at] {
                Op::Jump(to)
                | Op::JumpTrue(_, to)
                | Op::JumpFalse(_, to)
                | Op::JLtI(_, _, to)
                | Op::JLeI(_, _, to)
                | Op::JEqI(_, _, to)
                | Op::JNeI(_, _, to)
                | Op::JLtK(_, _, to)
                | Op::JLeK(_, _, to)
                | Op::JGtK(_, _, to)
                | Op::JGeK(_, _, to)
                | Op::JEqK(_, _, to)
                | Op::JNeK(_, _, to)
                | Op::JLtF(_, _, to)
                | Op::JLeF(_, _, to)
                | Op::JEqF(_, _, to)
                | Op::JNeF(_, _, to)
                | Op::JNLtF(_, _, to)
                | Op::JNLeF(_, _, to)
                | Op::Step(_, _, to) => *to = target,
                other => unreachable!("{other:?} is not a jump"),
            }
        }
    }

    fn jump(&mut self, op: Op, jumps: &mut Vec<usize>) {
        jumps.push(self.code.ops.len());
        self.emit(op);
    }

    // ---- variables ----

    fn lookup(&mut self, name: &str) -> Option<(Ty, u16)> {
        for scope in self.scopes.iter().rev() {
            if let Some((_, ty, register)) = scope.iter().rev().find(|(n, _, _)| n == name) {
                return Some((*ty, *register));
            }
        }
        // A variable of the code around the loop.
        let value = self.env?.get(name)?;
        let ty = type_of_value(&value)?;
        let register = self.captures.len() as u16;
        if register >= CAPTURE_REGISTERS {
            return None;
        }
        self.captures.push(Capture {
            name: name.to_string(),
            ty,
            register,
            written: false,
        });
        self.scopes[0].push((name.to_string(), ty, register));
        Some((ty, register))
    }

    fn is_variable(&self, name: &str) -> bool {
        self.scopes.iter().flatten().any(|(n, _, _)| n == name)
            || self.env.is_some_and(|env| env.contains(name))
    }

    /// Records what an empty list holds, once something says it.
    fn decide(&mut self, register: u16, elem: Elem) {
        for (_, ty, r) in self.scopes.iter_mut().flatten() {
            if *r == register && *ty == Ty::List(Elem::Unknown) {
                *ty = Ty::List(elem);
            }
        }
        for capture in &mut self.captures {
            if capture.register == register && capture.ty == Ty::List(Elem::Unknown) {
                capture.ty = Ty::List(elem);
            }
        }
    }

    fn assign(&mut self, ty: Ty, register: u16, value: &Expr) -> Option<()> {
        if self.fixed.contains(&register) {
            return None;
        }
        if self.into(value, register)? != ty || ty == Ty::List(Elem::Unknown) {
            return None;
        }
        for capture in &mut self.captures {
            if capture.register == register {
                capture.written = true;
            }
        }
        Some(())
    }

    /// Defines a name in the innermost scope, or gives it a new value there.
    fn define(&mut self, name: &str, annotation: Option<&Type>, value: &Expr) -> Option<()> {
        let scope = self.scopes.len() - 1;
        let existing = self.scopes[scope]
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, ty, r)| (*ty, *r));
        if let Some((ty, register)) = existing {
            if annotation.is_some_and(|a| type_of(a) != Some(ty)) {
                return None;
            }
            return self.assign(ty, register, value);
        }
        let register = self.alloc()?;
        let ty = self.into(value, register)?;
        if ty == Ty::List(Elem::Unknown) || annotation.is_some_and(|a| type_of(a) != Some(ty)) {
            return None;
        }
        self.next = register + 1;
        self.scopes[scope].push((name.to_string(), ty, register));
        Some(())
    }

    // ---- statements ----

    fn scoped(&mut self, body: impl FnOnce(&mut Self) -> Option<()>) -> Option<()> {
        let mark = self.next;
        self.scopes.push(Vec::new());
        let result = body(self);
        self.scopes.pop();
        self.next = mark;
        result
    }

    /// A block whose value is not used.
    fn block(&mut self, block: &Block) -> Option<()> {
        self.scoped(|t| t.statements(block))
    }

    fn statements(&mut self, block: &Block) -> Option<()> {
        for stmt in &block.stmts {
            self.statement(&stmt.stmt)?;
        }
        match &block.tail {
            Some(tail) => self.discard(tail),
            None => Some(()),
        }
    }

    fn statement(&mut self, stmt: &Stmt) -> Option<()> {
        match stmt {
            Stmt::Binding {
                name, ty, value, ..
            } => self.define(name, ty.as_ref(), value),
            Stmt::Assign { name, value } => match self.lookup(name) {
                Some((ty, register)) => self.assign(ty, register, value),
                // A variable of a type this machine does not hold is not a new name.
                None if self.is_variable(name) => None,
                None => self.define(name, None, value),
            },
            Stmt::Return(value) => {
                match (value, self.result) {
                    (Some(value), Some(result)) => {
                        let mark = self.next;
                        let (ty, register) = self.expr(value, None)?;
                        if ty != result {
                            return None;
                        }
                        self.next = mark;
                        self.emit(Op::Return(register));
                    }
                    // Inside a loop, `End` would only leave the loop.
                    (None, None) if self.env.is_none() => self.emit(Op::End),
                    _ => return None,
                }
                Some(())
            }
            Stmt::Break(None) => {
                let at = self.code.ops.len();
                self.loops.last_mut()?.breaks.push(at);
                self.emit(Op::Jump(0));
                Some(())
            }
            Stmt::Break(Some(_)) => None,
            Stmt::Continue => {
                let at = self.code.ops.len();
                self.loops.last_mut()?.continues.push(at);
                self.emit(Op::Jump(0));
                Some(())
            }
            Stmt::While { cond, body } => self.while_loop(cond, body),
            Stmt::For {
                pattern,
                iter,
                body,
            } => match iter.unlocated() {
                Expr::Range(start, kind, end, step) => {
                    self.range_loop(pattern, start, *kind, end, step.as_deref(), body)
                }
                _ => self.list_loop(pattern, iter, body),
            },
            Stmt::FieldAssign { .. } => None,
            Stmt::Expr(e) => self.discard(e),
        }
    }

    fn enter_loop(&mut self) {
        self.loops.push(Loop {
            breaks: Vec::new(),
            continues: Vec::new(),
        });
    }

    fn while_loop(&mut self, cond: &Expr, body: &Block) -> Option<()> {
        let mut to_test = Vec::new();
        self.jump(Op::Jump(0), &mut to_test);
        let top = self.here();
        self.enter_loop();
        self.block(body)?;
        let exits = self.loops.pop()?;
        let test = self.here();
        self.patch(to_test, test);
        self.patch(exits.continues, test);
        let mut again = Vec::new();
        self.cond(cond, true, &mut again)?;
        self.patch(again, top);
        let end = self.here();
        self.patch(exits.breaks, end);
        Some(())
    }

    fn range_loop(
        &mut self,
        pattern: &str,
        start: &Expr,
        kind: RangeKind,
        end: &Expr,
        step: Option<&Expr>,
        body: &Block,
    ) -> Option<()> {
        let step = match step {
            Some(step) => i32::try_from(self.int_literal(step)?).ok()?,
            None => 1,
        };
        if step == 0 {
            return None;
        }
        self.scoped(|t| {
            let counter = t.alloc()?;
            let limit = t.alloc()?;
            if t.into(start, counter)? != Ty::Int || t.into(end, limit)? != Ty::Int {
                return None;
            }
            t.scopes
                .last_mut()?
                .push((pattern.to_string(), Ty::Int, counter));
            t.fixed.push(counter);
            let enters = |to: u32| match (kind, step > 0) {
                (RangeKind::Until, true) => Op::JLtI(counter, limit, to),
                (RangeKind::To, true) => Op::JLeI(counter, limit, to),
                (RangeKind::Until, false) => Op::JLtI(limit, counter, to),
                (RangeKind::To, false) => Op::JLeI(limit, counter, to),
            };
            let mut to_test = Vec::new();
            t.jump(Op::Jump(0), &mut to_test);
            let top = t.here();
            t.enter_loop();
            t.statements(body)?;
            let mut exits = t.loops.pop()?;
            let advance = t.here();
            t.patch(exits.continues, advance);
            t.jump(Op::Step(counter, step, 0), &mut exits.breaks);
            let test = t.here();
            t.patch(to_test, test);
            t.emit(enters(top));
            let end = t.here();
            t.patch(exits.breaks, end);
            t.fixed.pop();
            Some(())
        })
    }

    /// `for x in xs`. The tree walker iterates a copy of the list; without a call or a change to a list in the body, the
    /// list itself gives the same elements.
    fn list_loop(&mut self, pattern: &str, iter: &Expr, body: &Block) -> Option<()> {
        if block_any(body, &|e| matches!(e, Expr::Call(..))) {
            return None;
        }
        self.scoped(|t| {
            let list = t.alloc()?;
            let Ty::List(elem) = t.into(iter, list)? else {
                return None;
            };
            let Some(item_type) = elem_type(elem) else {
                t.undecided = true;
                return None;
            };
            let counter = t.alloc()?;
            let limit = t.alloc()?;
            let item = t.alloc()?;
            t.constant(counter, 0);
            t.emit(Op::ListLen(limit, list));
            t.scopes
                .last_mut()?
                .push((pattern.to_string(), item_type, item));
            let mut to_test = Vec::new();
            t.jump(Op::Jump(0), &mut to_test);
            let top = t.here();
            t.emit(Op::ListGet(item, list, counter, elem));
            t.enter_loop();
            t.block(body)?;
            let mut exits = t.loops.pop()?;
            let advance = t.here();
            t.patch(exits.continues, advance);
            t.jump(Op::Step(counter, 1, 0), &mut exits.breaks);
            let test = t.here();
            t.patch(to_test, test);
            t.emit(Op::JLtI(counter, limit, top));
            let end = t.here();
            t.patch(exits.breaks, end);
            Some(())
        })
    }

    /// An expression evaluated only for its effects.
    fn discard(&mut self, expr: &Expr) -> Option<()> {
        let mark = self.next;
        match expr.unlocated() {
            Expr::If(cond, yes, no) => {
                let mut to_else = Vec::new();
                self.cond(cond, false, &mut to_else)?;
                self.block(yes)?;
                let mut to_end = Vec::new();
                if no.is_some() {
                    self.jump(Op::Jump(0), &mut to_end);
                }
                let at = self.here();
                self.patch(to_else, at);
                if let Some(no) = no {
                    self.block(no)?;
                    let end = self.here();
                    self.patch(to_end, end);
                }
            }
            Expr::Block(block) => self.block(block)?,
            Expr::Loop(body) => {
                let top = self.here();
                self.enter_loop();
                self.block(body)?;
                self.emit(Op::Jump(top));
                let exits = self.loops.pop()?;
                self.patch(exits.continues, top);
                let end = self.here();
                self.patch(exits.breaks, end);
            }
            Expr::Call(callee, args) => {
                if !self.list_change(callee, args)? {
                    self.call(callee, args, None)?;
                }
            }
            _ => {
                self.expr(expr, None)?;
            }
        }
        self.next = mark;
        Some(())
    }

    /// `xs.push(v)` and `xs.set(i, v)`. False when the call is something else.
    fn list_change(&mut self, callee: &Expr, args: &[Arg]) -> Option<bool> {
        let Expr::FieldAccess(object, method) = callee.unlocated() else {
            return Some(false);
        };
        match (method.as_str(), args) {
            ("push", [Arg::Positional(item)]) => {
                let (list_type, list, item_type, item) = self.pair(object, item)?;
                let elem = self.stored(list_type, list, item_type)?;
                self.emit(Op::ListPush(list, item, elem));
                Some(true)
            }
            ("set", [Arg::Positional(index), Arg::Positional(item)]) => {
                let (list_type, mut list) = self.expr(object, None)?;
                if may_assign(index) || may_assign(item) {
                    list = self.copy(list)?;
                }
                let (index_type, index, item_type, item) = self.pair(index, item)?;
                if index_type != Ty::Int {
                    return None;
                }
                let elem = self.stored(list_type, list, item_type)?;
                self.emit(Op::ListSet(list, index, item, elem));
                Some(true)
            }
            _ => Some(false),
        }
    }

    fn stored(&mut self, list_type: Ty, list: u16, item_type: Ty) -> Option<Elem> {
        let elem = type_elem(item_type)?;
        match list_type {
            Ty::List(known) if known == elem => Some(elem),
            Ty::List(Elem::Unknown) => {
                self.decide(list, elem);
                Some(elem)
            }
            _ => None,
        }
    }

    // ---- function results ----

    /// The body of a function with a result: every path ends in a return.
    fn returning(&mut self, block: &Block) -> Option<()> {
        self.scoped(|t| {
            for stmt in &block.stmts {
                t.statement(&stmt.stmt)?;
            }
            match &block.tail {
                Some(tail) => t.return_expr(tail),
                None if diverges(block) => Some(()),
                None => None,
            }
        })
    }

    fn return_expr(&mut self, expr: &Expr) -> Option<()> {
        match expr.unlocated() {
            Expr::If(cond, yes, Some(no)) => {
                let mut to_else = Vec::new();
                self.cond(cond, false, &mut to_else)?;
                self.returning(yes)?;
                let at = self.here();
                self.patch(to_else, at);
                self.returning(no)
            }
            Expr::Block(block) => self.returning(block),
            _ => {
                let mark = self.next;
                let (ty, register) = self.expr(expr, None)?;
                if Some(ty) != self.result {
                    return None;
                }
                self.next = mark;
                self.emit(Op::Return(register));
                Some(())
            }
        }
    }

    // ---- expressions ----

    fn copy(&mut self, register: u16) -> Option<u16> {
        let to = self.alloc()?;
        self.emit(Op::Move(to, register));
        Some(to)
    }

    /// Evaluates into a given register. The register is written last, so the expression can read its old value.
    fn into(&mut self, expr: &Expr, register: u16) -> Option<Ty> {
        let mark = self.next;
        let (ty, at) = self.expr(expr, Some(register))?;
        if at != register {
            self.emit(Op::Move(register, at));
        }
        self.next = mark;
        Some(ty)
    }

    /// Two operands, evaluated in order.
    fn pair(&mut self, left: &Expr, right: &Expr) -> Option<(Ty, u16, Ty, u16)> {
        let (left_type, mut a) = self.expr(left, None)?;
        if may_assign(right) {
            a = self.copy(a)?;
        }
        let (right_type, b) = self.expr(right, None)?;
        Some((left_type, a, right_type, b))
    }

    /// The kind the checker gave to a literal without a suffix, when it is not the usual one.
    fn has_other_kind(&self, range: &SourceRange) -> bool {
        !self.world.literal_kinds.is_empty()
            && self.world.literal_kinds.contains_key(&ExprKey {
                file: self.file.clone(),
                start: range.start,
                end: range.end,
            })
    }

    fn int_literal(&self, expr: &Expr) -> Option<i64> {
        match expr {
            Expr::Located(inner, range) => {
                if matches!(**inner, Expr::IntLiteral(_)) && self.has_other_kind(range) {
                    return None;
                }
                self.int_literal(inner)
            }
            Expr::IntLiteral(n) => Some(*n),
            Expr::Unary(UnaryOp::Neg, inner) => self.int_literal(inner)?.checked_neg(),
            _ => None,
        }
    }

    fn small_literal(&self, expr: &Expr) -> Option<i32> {
        self.int_literal(expr).and_then(|n| i32::try_from(n).ok())
    }

    fn expr(&mut self, expr: &Expr, want: Option<u16>) -> Option<(Ty, u16)> {
        let mark = self.next;
        if let Some(n) = self.int_literal(expr) {
            let to = self.target(want, mark)?;
            self.constant(to, n as u64);
            return Some((Ty::Int, to));
        }
        match expr {
            Expr::Located(inner, range) => {
                if matches!(**inner, Expr::IntLiteral(_) | Expr::FloatLiteral(_))
                    && self.has_other_kind(range)
                {
                    return None;
                }
                self.expr(inner, want)
            }
            Expr::FloatLiteral(x) => {
                let to = self.target(want, mark)?;
                self.constant(to, x.to_bits());
                Some((Ty::Float, to))
            }
            Expr::BoolLiteral(b) => {
                let to = self.target(want, mark)?;
                self.constant(to, *b as u64);
                Some((Ty::Bool, to))
            }
            Expr::Ident(name) => self.lookup(name),
            Expr::Unary(op, inner) => {
                let (ty, a) = self.expr(inner, None)?;
                let to = self.target(want, mark)?;
                match (op, ty) {
                    (UnaryOp::Neg, Ty::Int) => self.emit(Op::NegI(to, a)),
                    (UnaryOp::Neg, Ty::Float) => self.emit(Op::NegF(to, a)),
                    (UnaryOp::Not, Ty::Bool) => self.emit(Op::Not(to, a)),
                    _ => return None,
                }
                Some((ty, to))
            }
            Expr::Binary(BinOp::And | BinOp::Or, ..) => {
                // The result may be a variable the operands read, so it is built elsewhere.
                let to = self.alloc()?;
                self.constant(to, 0);
                let mut to_end = Vec::new();
                self.cond(expr, false, &mut to_end)?;
                self.constant(to, 1);
                let end = self.here();
                self.patch(to_end, end);
                self.next = to + 1;
                Some((Ty::Bool, to))
            }
            Expr::Binary(op, left, right) => self.binary(*op, left, right, want),
            Expr::If(cond, yes, Some(no)) => {
                let to = self.alloc()?;
                let mut to_else = Vec::new();
                self.cond(cond, false, &mut to_else)?;
                let yes_type = self.block_value(yes, to)?;
                let mut to_end = Vec::new();
                self.jump(Op::Jump(0), &mut to_end);
                let at = self.here();
                self.patch(to_else, at);
                let no_type = self.block_value(no, to)?;
                let end = self.here();
                self.patch(to_end, end);
                self.next = to + 1;
                (yes_type == no_type).then_some((yes_type, to))
            }
            Expr::Block(block) => {
                let to = self.alloc()?;
                let ty = self.block_value(block, to)?;
                self.next = to + 1;
                Some((ty, to))
            }
            Expr::As(value, target) => {
                let Expr::Ident(target) = target.unlocated() else {
                    return None;
                };
                let (ty, a) = self.expr(value, None)?;
                match (ty, target.as_str()) {
                    (Ty::Int, "Int") | (Ty::Float, "Float") => Some((ty, a)),
                    (Ty::Int, "Float") => {
                        let to = self.target(want, mark)?;
                        self.emit(Op::IntToFloat(to, a));
                        Some((Ty::Float, to))
                    }
                    (Ty::Float, "Int") => {
                        let to = self.target(want, mark)?;
                        self.emit(Op::FloatToInt(to, a));
                        Some((Ty::Int, to))
                    }
                    _ => None,
                }
            }
            Expr::Index(list, index) => {
                let (list_type, a, index_type, b) = self.pair(list, index)?;
                let Ty::List(elem) = list_type else {
                    return None;
                };
                let Some(ty) = elem_type(elem) else {
                    self.undecided = true;
                    return None;
                };
                if index_type != Ty::Int {
                    return None;
                }
                let to = self.target(want, mark)?;
                self.emit(Op::ListGet(to, a, b, elem));
                Some((ty, to))
            }
            Expr::FieldAccess(list, field) if field == "length" => self.length(list, want),
            Expr::Call(callee, args) => {
                let (ty, at) = self.call(callee, args, want)?;
                Some((ty?, at))
            }
            _ => None,
        }
    }

    fn length(&mut self, list: &Expr, want: Option<u16>) -> Option<(Ty, u16)> {
        let mark = self.next;
        let (Ty::List(_), a) = self.expr(list, None)? else {
            return None;
        };
        let to = self.target(want, mark)?;
        self.emit(Op::ListLen(to, a));
        Some((Ty::Int, to))
    }

    fn block_value(&mut self, block: &Block, to: u16) -> Option<Ty> {
        let tail = block.tail.as_ref()?;
        let mut ty = None;
        self.scoped(|t| {
            for stmt in &block.stmts {
                t.statement(&stmt.stmt)?;
            }
            ty = Some(t.into(tail, to)?);
            Some(())
        })?;
        ty
    }

    fn binary(
        &mut self,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        want: Option<u16>,
    ) -> Option<(Ty, u16)> {
        let mark = self.next;
        let arithmetic = matches!(
            op,
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem
        );
        if let (true, Some(k)) = (arithmetic, self.small_literal(right)) {
            let (Ty::Int, a) = self.expr(left, None)? else {
                return None;
            };
            let to = self.target(want, mark)?;
            self.emit(match op {
                BinOp::Add => Op::AddIK(to, a, k),
                BinOp::Sub => Op::SubIK(to, a, k),
                BinOp::Mul => Op::MulIK(to, a, k),
                BinOp::Div => Op::DivIK(to, a, k),
                _ => Op::RemIK(to, a, k),
            });
            return Some((Ty::Int, to));
        }
        let (left_type, a, right_type, b) = self.pair(left, right)?;
        if left_type != right_type {
            return None;
        }
        let to = self.target(want, mark)?;
        use BinOp::*;
        let (ty, made) = match (left_type, op) {
            (Ty::Int, Add) => (Ty::Int, Op::AddI(to, a, b)),
            (Ty::Int, Sub) => (Ty::Int, Op::SubI(to, a, b)),
            (Ty::Int, Mul) => (Ty::Int, Op::MulI(to, a, b)),
            (Ty::Int, Div) => (Ty::Int, Op::DivI(to, a, b)),
            (Ty::Int, Rem) => (Ty::Int, Op::RemI(to, a, b)),
            (Ty::Float, Add) => (Ty::Float, Op::AddF(to, a, b)),
            (Ty::Float, Sub) => (Ty::Float, Op::SubF(to, a, b)),
            (Ty::Float, Mul) => (Ty::Float, Op::MulF(to, a, b)),
            (Ty::Float, Div) => (Ty::Float, Op::DivF(to, a, b)),
            (Ty::Float, Rem) => (Ty::Float, Op::RemF(to, a, b)),
            (Ty::Int, Lt) => (Ty::Bool, Op::LtI(to, a, b)),
            (Ty::Int, Gt) => (Ty::Bool, Op::LtI(to, b, a)),
            (Ty::Int, LtEq) => (Ty::Bool, Op::LeI(to, a, b)),
            (Ty::Int, GtEq) => (Ty::Bool, Op::LeI(to, b, a)),
            (Ty::Int | Ty::Bool, Eq) => (Ty::Bool, Op::EqI(to, a, b)),
            (Ty::Int | Ty::Bool, NotEq) => (Ty::Bool, Op::NeI(to, a, b)),
            (Ty::Float, Lt) => (Ty::Bool, Op::LtF(to, a, b)),
            (Ty::Float, Gt) => (Ty::Bool, Op::LtF(to, b, a)),
            (Ty::Float, LtEq) => (Ty::Bool, Op::LeF(to, a, b)),
            (Ty::Float, GtEq) => (Ty::Bool, Op::LeF(to, b, a)),
            (Ty::Float, Eq) => (Ty::Bool, Op::EqF(to, a, b)),
            (Ty::Float, NotEq) => (Ty::Bool, Op::NeF(to, a, b)),
            _ => return None,
        };
        self.emit(made);
        Some((ty, to))
    }

    /// Jumps when the condition has the value `when`; falls through otherwise.
    fn cond(&mut self, expr: &Expr, when: bool, jumps: &mut Vec<usize>) -> Option<()> {
        let mark = self.next;
        match expr.unlocated() {
            Expr::Unary(UnaryOp::Not, inner) => return self.cond(inner, !when, jumps),
            Expr::Binary(op @ (BinOp::And | BinOp::Or), left, right) => {
                // `and` is decided by a false left side, `or` by a true one.
                let decided = *op == BinOp::Or;
                if decided == when {
                    self.cond(left, when, jumps)?;
                    return self.cond(right, when, jumps);
                }
                let mut skip = Vec::new();
                self.cond(left, decided, &mut skip)?;
                self.cond(right, when, jumps)?;
                let at = self.here();
                self.patch(skip, at);
                return Some(());
            }
            Expr::Binary(op, left, right)
                if matches!(
                    op,
                    BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq | BinOp::Eq | BinOp::NotEq
                ) =>
            {
                use BinOp::*;
                // For integers, "not less" is "greater or equal".
                let whole = match (op, when) {
                    (op, true) => *op,
                    (Lt, _) => GtEq,
                    (Gt, _) => LtEq,
                    (LtEq, _) => Gt,
                    (GtEq, _) => Lt,
                    (Eq, _) => NotEq,
                    _ => Eq,
                };
                if let Some(k) = self.small_literal(right) {
                    let (Ty::Int, a) = self.expr(left, None)? else {
                        return None;
                    };
                    self.jump(
                        match whole {
                            Lt => Op::JLtK(a, k, 0),
                            LtEq => Op::JLeK(a, k, 0),
                            Gt => Op::JGtK(a, k, 0),
                            GtEq => Op::JGeK(a, k, 0),
                            Eq => Op::JEqK(a, k, 0),
                            _ => Op::JNeK(a, k, 0),
                        },
                        jumps,
                    );
                    self.next = mark;
                    return Some(());
                }
                let (left_type, a, right_type, b) = self.pair(left, right)?;
                if left_type != right_type {
                    return None;
                }
                let made = match (left_type, whole) {
                    (Ty::Int, Lt) => Op::JLtI(a, b, 0),
                    (Ty::Int, Gt) => Op::JLtI(b, a, 0),
                    (Ty::Int, LtEq) => Op::JLeI(a, b, 0),
                    (Ty::Int, GtEq) => Op::JLeI(b, a, 0),
                    (Ty::Int | Ty::Bool, Eq) => Op::JEqI(a, b, 0),
                    (Ty::Int | Ty::Bool, NotEq) => Op::JNeI(a, b, 0),
                    (Ty::Float, _) => match (op, when) {
                        (Lt, true) => Op::JLtF(a, b, 0),
                        (Lt, false) => Op::JNLtF(a, b, 0),
                        (Gt, true) => Op::JLtF(b, a, 0),
                        (Gt, false) => Op::JNLtF(b, a, 0),
                        (LtEq, true) => Op::JLeF(a, b, 0),
                        (LtEq, false) => Op::JNLeF(a, b, 0),
                        (GtEq, true) => Op::JLeF(b, a, 0),
                        (GtEq, false) => Op::JNLeF(b, a, 0),
                        (Eq, true) | (NotEq, false) => Op::JEqF(a, b, 0),
                        _ => Op::JNeF(a, b, 0),
                    },
                    _ => return None,
                };
                self.jump(made, jumps);
            }
            _ => {
                let (Ty::Bool, a) = self.expr(expr, None)? else {
                    return None;
                };
                self.jump(
                    if when {
                        Op::JumpTrue(a, 0)
                    } else {
                        Op::JumpFalse(a, 0)
                    },
                    jumps,
                );
            }
        }
        self.next = mark;
        Some(())
    }

    /// A call to a declared function or a mathematical one. The type is `None` for a function without a result.
    fn call(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        want: Option<u16>,
    ) -> Option<(Option<Ty>, u16)> {
        let mark = self.next;
        if let Expr::FieldAccess(list, method) = callee.unlocated() {
            if method == "length" && args.is_empty() {
                let (ty, at) = self.length(list, want)?;
                return Some((Some(ty), at));
            }
            return None;
        }
        // Only a bare name is a global function here, as in the tree walker.
        let Expr::Ident(name) = callee.unlocated() else {
            return None;
        };
        if self.is_variable(name)
            || RESERVED.contains(&name.as_str())
            || self.world.variant_to_enum.contains_key(name)
        {
            return None;
        }
        let args = args
            .iter()
            .map(|arg| match arg {
                Arg::Positional(e) => Some(e),
                Arg::Named(..) => None,
            })
            .collect::<Option<Vec<_>>>()?;
        if let Some(decl) = self.world.functions.get(name) {
            let signature = signature(decl)?;
            if signature.params.len() != args.len() {
                return None;
            }
            let code = self.function_code(decl)?;
            let base = self.alloc()?;
            for (at, (arg, param)) in args.iter().zip(&signature.params).enumerate() {
                let register = if at == 0 { base } else { self.alloc()? };
                if self.into(arg, register)? != *param {
                    return None;
                }
            }
            self.emit(Op::Call(code, base));
            self.next = base + 1;
            return Some((signature.result, base));
        }
        if regress::is_regress(name, args.len()) || !math::is_math(name, args.len()) {
            return None;
        }
        let (ty, to) = match args.as_slice() {
            [] => {
                let to = self.target(want, mark)?;
                self.constant(to, std::f64::consts::PI.to_bits());
                (Ty::Float, to)
            }
            [x] => {
                let (ty, a) = self.expr(x, None)?;
                let to = self.target(want, mark)?;
                match (name.as_str(), ty) {
                    ("abs", Ty::Int) => self.emit(Op::AbsI(to, a)),
                    ("abs", Ty::Float) => self.emit(Op::AbsF(to, a)),
                    ("is_finite", Ty::Float) => {
                        self.emit(Op::IsFinite(to, a));
                        return Some((Some(Ty::Bool), to));
                    }
                    ("sqrt", Ty::Float) => self.emit(Op::Sqrt(to, a)),
                    (_, Ty::Float) => {
                        let index = math::UNARY.iter().position(|f| f == name)?;
                        self.emit(Op::Math(to, a, index as u16));
                    }
                    _ => return None,
                }
                (ty, to)
            }
            [x, y] => {
                let (Ty::Float, a, Ty::Float, b) = self.pair(x, y)? else {
                    return None;
                };
                let to = self.target(want, mark)?;
                self.emit(if name == "pow" {
                    Op::Pow(to, a, b)
                } else {
                    Op::Atan2(to, a, b)
                });
                (Ty::Float, to)
            }
            _ => return None,
        };
        Some((Some(ty), to))
    }

    fn function_code(&mut self, decl: &Rc<FunctionDecl>) -> Option<u32> {
        let key = Rc::as_ptr(decl) as usize;
        match self.done.get(&key) {
            Some(Some(function)) => return Some(function.code),
            Some(None) => return None,
            None => {}
        }
        if let Some(code) = self.pending.codes.get(&key) {
            return Some(*code);
        }
        let code = self.pending.next_code;
        self.pending.next_code += 1;
        self.pending.codes.insert(key, code);
        self.pending.queue.push((Rc::clone(decl), code));
        Some(code)
    }
}

/// How a run ended.
enum Outcome {
    End,
    Return(u64),
}

impl Engine {
    /// Calls a function with this machine. `None` when it cannot run it, and then nothing has been evaluated.
    pub fn call(
        &mut self,
        decl: &Rc<FunctionDecl>,
        args: &[Value],
    ) -> Option<Result<Value, RuntimeError>> {
        let function = self.functions.get(&(Rc::as_ptr(decl) as usize))?.as_ref()?;
        let types = &function.signature.params;
        if types.len() != args.len()
            || !types
                .iter()
                .zip(args)
                .all(|(ty, arg)| type_of_value(arg).is_some_and(|given| accepts(*ty, given)))
        {
            return None;
        }
        let (code, result) = (function.code, function.signature.result);
        self.reserve(0, code);
        for (at, arg) in args.iter().enumerate() {
            self.registers[at] = self.load(arg);
        }
        let outcome = self.run(code);
        let value = outcome.map(|outcome| self.outcome_value(outcome, result));
        self.lists.clear();
        Some(value.map_err(RuntimeError::Error))
    }

    /// True when a call to this function can use the machine. Translates it on its first call.
    pub fn prepare(&mut self, decl: &Rc<FunctionDecl>, world: &World) -> bool {
        let key = Rc::as_ptr(decl) as usize;
        if let Some(function) = self.functions.get(&key) {
            return function.is_some();
        }
        if signature(decl).is_none() {
            self.reject(decl);
            return false;
        }
        let first = self.codes.len() as u32;
        let mut pending = Pending {
            codes: HashMap::from([(key, first)]),
            queue: vec![(Rc::clone(decl), first)],
            next_code: first + 1,
        };
        if !self.translate_pending(&mut pending, world) {
            self.reject(decl);
            return false;
        }
        true
    }

    fn reject(&mut self, decl: &Rc<FunctionDecl>) {
        let key = Rc::as_ptr(decl) as usize;
        if self.functions.insert(key, None).is_none() {
            self.rejected.push(Rc::clone(decl));
        }
    }

    /// Translates the functions that are waiting, and the ones they call. They are kept only if all of them can run
    /// here, because this machine cannot call back into the tree walker.
    fn translate_pending(&mut self, pending: &mut Pending, world: &World) -> bool {
        let mut made: Vec<(Rc<FunctionDecl>, u32, Code)> = Vec::new();
        while let Some((decl, code)) = pending.queue.pop() {
            match self.translate_function(&decl, pending, world) {
                Some(translated) => made.push((decl, code, translated)),
                None => {
                    self.reject(&decl);
                    return false;
                }
            }
        }
        self.codes
            .resize_with(pending.next_code as usize, Code::default);
        for (decl, code, translated) in made {
            self.codes[code as usize] = translated;
            let signature = signature(&decl).expect("translated functions have a signature");
            self.functions.insert(
                Rc::as_ptr(&decl) as usize,
                Some(Function {
                    code,
                    signature,
                    _decl: decl,
                }),
            );
        }
        true
    }

    fn translate_function(
        &self,
        decl: &Rc<FunctionDecl>,
        pending: &mut Pending,
        world: &World,
    ) -> Option<Code> {
        let signature = signature(decl)?;
        let mut t = Translator::new(
            world,
            &self.functions,
            pending,
            decl.source_file.clone(),
            signature.result,
        );
        for (param, ty) in decl.params.iter().zip(&signature.params) {
            let register = t.alloc()?;
            t.scopes[0].push((param.name.clone(), *ty, register));
        }
        // A result always has a register to go to.
        t.code.registers = t.code.registers.max(1);
        // Parameters and the variables of the body share one scope.
        if signature.result.is_some() {
            for stmt in &decl.body.stmts {
                t.statement(&stmt.stmt)?;
            }
            match &decl.body.tail {
                Some(tail) => t.return_expr(tail)?,
                None if diverges(&decl.body) => {}
                None => return None,
            }
        } else {
            t.statements(&decl.body)?;
        }
        t.emit(Op::End);
        Some(t.code)
    }

    /// Runs a loop with this machine. `None` when it cannot, and then nothing has been evaluated.
    pub fn run_loop(
        &mut self,
        stmt: &Stmt,
        env: &Env,
        decl: &Rc<FunctionDecl>,
        world: &World,
    ) -> Option<Result<Value, RuntimeError>> {
        let key = stmt as *const Stmt as usize;
        let attempts = match self.regions.get(&key).map(|(state, _)| state) {
            Some(RegionState::Ready(_)) => None,
            Some(RegionState::Failed) => return None,
            Some(RegionState::Undecided(attempts)) => Some(*attempts),
            None => Some(0),
        };
        if let Some(attempts) = attempts {
            let state = match self.translate_loop(stmt, env, decl, world) {
                Ok(region) => RegionState::Ready(region),
                Err(true) if attempts < UNDECIDED_ATTEMPTS => RegionState::Undecided(attempts + 1),
                Err(_) => RegionState::Failed,
            };
            let ready = matches!(state, RegionState::Ready(_));
            self.regions.insert(key, (state, Rc::clone(decl)));
            if !ready {
                return None;
            }
        }
        // Taken out while it runs, so that the machine can be borrowed; loops here never run one another.
        let Some((RegionState::Ready(region), owner)) = self.regions.remove(&key) else {
            unreachable!("the loop was translated");
        };
        let result = self.run_region(&region, env);
        self.regions
            .insert(key, (RegionState::Ready(region), owner));
        result
    }

    fn translate_loop(
        &mut self,
        stmt: &Stmt,
        env: &Env,
        decl: &Rc<FunctionDecl>,
        world: &World,
    ) -> Result<Region, bool> {
        let code = self.codes.len() as u32;
        let mut pending = Pending {
            codes: HashMap::new(),
            queue: Vec::new(),
            next_code: code + 1,
        };
        let result = result_of(&decl.return_type).flatten();
        let mut t = Translator::new(
            world,
            &self.functions,
            &mut pending,
            decl.source_file.clone(),
            result,
        );
        t.env = Some(env);
        t.next = CAPTURE_REGISTERS;
        t.code.registers = CAPTURE_REGISTERS as usize;
        if t.statement(stmt).is_none() {
            return Err(t.undecided);
        }
        t.emit(Op::End);
        let (translated, captures) = (t.code, t.captures);
        if !self.translate_pending(&mut pending, world) {
            return Err(false);
        }
        self.codes[code as usize] = translated;
        Ok(Region {
            code,
            captures,
            result,
        })
    }

    fn run_region(&mut self, region: &Region, env: &Env) -> Option<Result<Value, RuntimeError>> {
        self.reserve(0, region.code);
        for capture in &region.captures {
            let value = env
                .get(&capture.name)
                .filter(|v| type_of_value(v).is_some_and(|given| accepts(capture.ty, given)));
            let Some(value) = value else {
                self.lists.clear();
                return None;
            };
            self.registers[capture.register as usize] = self.load(&value);
        }
        let outcome = self.run(region.code);
        // Also after an error: a closure that outlives the failure can still read these variables.
        for capture in region.captures.iter().filter(|c| c.written) {
            let value = self.value(self.registers[capture.register as usize], capture.ty);
            env.assign(&capture.name, value);
        }
        let result = match outcome {
            Ok(Outcome::End) => Ok(Value::Void),
            Ok(returned) => Err(RuntimeError::Return(
                self.outcome_value(returned, region.result),
            )),
            Err(message) => Err(RuntimeError::Error(message)),
        };
        self.lists.clear();
        Some(result)
    }

    fn load(&mut self, value: &Value) -> u64 {
        match value {
            Value::Int(n) => *n as u64,
            Value::Float(x) => x.to_bits(),
            Value::Bool(b) => *b as u64,
            Value::List(items) => {
                self.lists.push(Rc::clone(items));
                self.lists.len() as u64 - 1
            }
            _ => unreachable!("checked by type_of_value"),
        }
    }

    fn value(&self, bits: u64, ty: Ty) -> Value {
        match ty {
            Ty::Int => Value::Int(bits as i64),
            Ty::Float => Value::Float(f64::from_bits(bits)),
            Ty::Bool => Value::Bool(bits != 0),
            Ty::List(_) => Value::List(Rc::clone(&self.lists[bits as usize])),
        }
    }

    fn outcome_value(&self, outcome: Outcome, result: Option<Ty>) -> Value {
        match (outcome, result) {
            (Outcome::Return(bits), Some(ty)) => self.value(bits, ty),
            _ => Value::Void,
        }
    }

    fn reserve(&mut self, base: usize, code: u32) {
        let needed = base + self.codes[code as usize].registers;
        if self.registers.len() < needed {
            self.registers.resize(needed.max(256), 0);
        }
    }

    fn run(&mut self, code: u32) -> Result<Outcome, String> {
        self.frames.clear();
        let result = execute(
            &self.codes,
            &mut self.registers,
            &mut self.frames,
            &self.lists,
            code,
        );
        // A very deep recursion should not hold its memory for the rest of the program.
        if self.registers.len() > 1 << 20 {
            self.registers.truncate(1 << 16);
            self.registers.shrink_to_fit();
            self.frames = Vec::new();
        }
        result
    }
}

#[cold]
fn overflow(a: i64, op: &str, b: i64) -> String {
    format!("integer overflow: {a} {op} {b} does not fit in Int")
}

#[cold]
fn out_of_bounds(index: i64) -> String {
    format!("index out of bounds: {index}")
}

#[cold]
fn division_by_zero() -> String {
    "division by zero".to_string()
}

fn divide(a: i64, b: i64) -> Result<i64, String> {
    if b == 0 {
        return Err(division_by_zero());
    }
    a.checked_div(b).ok_or_else(|| overflow(a, "/", b))
}

fn remainder(a: i64, b: i64) -> Result<i64, String> {
    if b == 0 {
        return Err(division_by_zero());
    }
    Ok(a.wrapping_rem(b))
}

fn to_int(x: f64) -> Result<i64, String> {
    // Every value in this range fits; the general conversion words the errors.
    if x.abs() < 9.0e18 {
        return Ok(x as i64);
    }
    match convert_numeric(Value::Float(x), "Int") {
        Ok(Value::Int(n)) => Ok(n),
        Err(RuntimeError::Error(message)) => Err(message),
        _ => Err(format!("cannot convert {x} to Int")),
    }
}

fn element(bits: u64, elem: Elem) -> Value {
    match elem {
        Elem::Int | Elem::Unknown => Value::Int(bits as i64),
        Elem::Float => Value::Float(f64::from_bits(bits)),
        Elem::Bool => Value::Bool(bits != 0),
    }
}

fn execute(
    codes: &[Code],
    stack: &mut Vec<u64>,
    frames: &mut Vec<(u32, u32, usize)>,
    lists: &[SharedList],
    start: u32,
) -> Result<Outcome, String> {
    let mut current = start;
    let mut code = &codes[start as usize];
    let mut base = 0usize;
    let mut pc = 0usize;
    let mut r: &mut [u64] = &mut stack[..code.registers];

    macro_rules! int {
        ($a:expr) => {
            r[$a as usize] as i64
        };
    }
    macro_rules! float {
        ($a:expr) => {
            f64::from_bits(r[$a as usize])
        };
    }
    macro_rules! set {
        ($to:expr, $value:expr) => {{
            let value = $value;
            r[$to as usize] = value as u64;
        }};
    }
    macro_rules! set_float {
        ($to:expr, $value:expr) => {{
            let value: f64 = $value;
            r[$to as usize] = value.to_bits();
        }};
    }
    macro_rules! checked {
        ($to:expr, $a:expr, $b:expr, $method:ident, $sign:expr) => {{
            let (a, b): (i64, i64) = ($a, $b);
            match a.$method(b) {
                Some(value) => r[$to as usize] = value as u64,
                None => return Err(overflow(a, $sign, b)),
            }
        }};
    }
    macro_rules! jump_if {
        ($test:expr, $to:expr) => {
            if $test {
                pc = $to as usize;
            }
        };
    }

    loop {
        let op = code.ops[pc];
        pc += 1;
        match op {
            Op::Const(to, index) => r[to as usize] = code.consts[index as usize],
            Op::Move(to, a) => r[to as usize] = r[a as usize],
            Op::AddI(to, a, b) => checked!(to, int!(a), int!(b), checked_add, "+"),
            Op::SubI(to, a, b) => checked!(to, int!(a), int!(b), checked_sub, "-"),
            Op::MulI(to, a, b) => checked!(to, int!(a), int!(b), checked_mul, "*"),
            Op::DivI(to, a, b) => set!(to, divide(int!(a), int!(b))?),
            Op::RemI(to, a, b) => set!(to, remainder(int!(a), int!(b))?),
            Op::AddIK(to, a, k) => checked!(to, int!(a), k as i64, checked_add, "+"),
            Op::SubIK(to, a, k) => checked!(to, int!(a), k as i64, checked_sub, "-"),
            Op::MulIK(to, a, k) => checked!(to, int!(a), k as i64, checked_mul, "*"),
            Op::DivIK(to, a, k) => set!(to, divide(int!(a), k as i64)?),
            Op::RemIK(to, a, k) => set!(to, remainder(int!(a), k as i64)?),
            Op::NegI(to, a) => match int!(a).checked_neg() {
                Some(value) => set!(to, value),
                None => return Err(overflow(0, "-", int!(a))),
            },
            Op::AbsI(to, a) => match int!(a).checked_abs() {
                Some(value) => set!(to, value),
                None => return Err("integer overflow: abs of the smallest Int".to_string()),
            },
            Op::AddF(to, a, b) => set_float!(to, float!(a) + float!(b)),
            Op::SubF(to, a, b) => set_float!(to, float!(a) - float!(b)),
            Op::MulF(to, a, b) => set_float!(to, float!(a) * float!(b)),
            Op::DivF(to, a, b) => set_float!(to, float!(a) / float!(b)),
            Op::RemF(to, a, b) => set_float!(to, float!(a) % float!(b)),
            Op::NegF(to, a) => set_float!(to, -float!(a)),
            Op::AbsF(to, a) => set_float!(to, float!(a).abs()),
            Op::Sqrt(to, a) => set_float!(to, float!(a).sqrt()),
            Op::Math(to, a, function) => {
                set_float!(to, math::f64_fn(math::UNARY[function as usize], float!(a)))
            }
            Op::Pow(to, a, b) => set_float!(to, detmath::pow(float!(a), float!(b))),
            Op::Atan2(to, a, b) => set_float!(to, detmath::atan2(float!(a), float!(b))),
            Op::IsFinite(to, a) => set!(to, float!(a).is_finite()),
            Op::IntToFloat(to, a) => set_float!(to, int!(a) as f64),
            Op::FloatToInt(to, a) => set!(to, to_int(float!(a))?),
            Op::Not(to, a) => r[to as usize] = (r[a as usize] == 0) as u64,
            Op::LtI(to, a, b) => set!(to, int!(a) < int!(b)),
            Op::LeI(to, a, b) => set!(to, int!(a) <= int!(b)),
            Op::EqI(to, a, b) => set!(to, int!(a) == int!(b)),
            Op::NeI(to, a, b) => set!(to, int!(a) != int!(b)),
            Op::LtF(to, a, b) => set!(to, float!(a) < float!(b)),
            Op::LeF(to, a, b) => set!(to, float!(a) <= float!(b)),
            Op::EqF(to, a, b) => set!(to, float!(a) == float!(b)),
            Op::NeF(to, a, b) => set!(to, float!(a) != float!(b)),
            Op::Jump(to) => pc = to as usize,
            Op::JumpTrue(a, to) => jump_if!(r[a as usize] != 0, to),
            Op::JumpFalse(a, to) => jump_if!(r[a as usize] == 0, to),
            Op::JLtI(a, b, to) => jump_if!(int!(a) < int!(b), to),
            Op::JLeI(a, b, to) => jump_if!(int!(a) <= int!(b), to),
            Op::JEqI(a, b, to) => jump_if!(int!(a) == int!(b), to),
            Op::JNeI(a, b, to) => jump_if!(int!(a) != int!(b), to),
            Op::JLtK(a, k, to) => jump_if!(int!(a) < k as i64, to),
            Op::JLeK(a, k, to) => jump_if!(int!(a) <= k as i64, to),
            Op::JGtK(a, k, to) => jump_if!(int!(a) > k as i64, to),
            Op::JGeK(a, k, to) => jump_if!(int!(a) >= k as i64, to),
            Op::JEqK(a, k, to) => jump_if!(int!(a) == k as i64, to),
            Op::JNeK(a, k, to) => jump_if!(int!(a) != k as i64, to),
            Op::JLtF(a, b, to) => jump_if!(float!(a) < float!(b), to),
            Op::JLeF(a, b, to) => jump_if!(float!(a) <= float!(b), to),
            Op::JEqF(a, b, to) => jump_if!(float!(a) == float!(b), to),
            Op::JNeF(a, b, to) => jump_if!(float!(a) != float!(b), to),
            Op::JNLtF(a, b, to) => {
                let less = float!(a) < float!(b);
                jump_if!(!less, to)
            }
            Op::JNLeF(a, b, to) => {
                let less_or_equal = float!(a) <= float!(b);
                jump_if!(!less_or_equal, to)
            }
            Op::Step(counter, by, exit) => match int!(counter).checked_add(by as i64) {
                Some(value) => set!(counter, value),
                None => pc = exit as usize,
            },
            Op::ListLen(to, list) => {
                set!(to, lists[r[list as usize] as usize].borrow().len())
            }
            Op::ListGet(to, list, index, elem) => {
                let index = int!(index);
                let items = lists[r[list as usize] as usize].borrow();
                let bits = match (elem, items.get(index as usize)) {
                    (Elem::Int, Some(Value::Int(n))) => *n as u64,
                    (Elem::Float, Some(Value::Float(x))) => x.to_bits(),
                    (Elem::Bool, Some(Value::Bool(b))) => *b as u64,
                    (_, None) => return Err(out_of_bounds(index)),
                    (_, Some(other)) => {
                        return Err(format!("internal error: unexpected list element '{other}'"))
                    }
                };
                r[to as usize] = bits;
            }
            Op::ListSet(list, index, item, elem) => {
                let index = int!(index);
                let mut items = lists[r[list as usize] as usize].borrow_mut();
                match items.get_mut(index as usize) {
                    Some(slot) => *slot = element(r[item as usize], elem),
                    None => return Err(out_of_bounds(index)),
                }
            }
            Op::ListPush(list, item, elem) => lists[r[list as usize] as usize]
                .borrow_mut()
                .push(element(r[item as usize], elem)),
            Op::Call(function, arguments) => {
                if frames.len() >= MAX_DEPTH || base >= MAX_STACK {
                    return Err("stack overflow: too many nested calls".to_string());
                }
                frames.push((current, pc as u32, base));
                current = function;
                code = &codes[function as usize];
                base += arguments as usize;
                pc = 0;
                let end = base + code.registers;
                if stack.len() < end {
                    stack.resize(end * 2, 0);
                }
                r = &mut stack[base..end];
            }
            Op::Return(_) | Op::End => {
                let result = match op {
                    Op::Return(a) => Some(r[a as usize]),
                    _ => None,
                };
                let Some((caller, at, caller_base)) = frames.pop() else {
                    return Ok(match result {
                        Some(bits) => Outcome::Return(bits),
                        None => Outcome::End,
                    });
                };
                // The caller finds the result where it put the first argument. Without a caller, that register can hold
                // a variable of the code around a loop, which still has to be written back.
                if let Some(bits) = result {
                    r[0] = bits;
                }
                current = caller;
                code = &codes[caller as usize];
                base = caller_base;
                pc = at as usize;
                r = &mut stack[base..base + code.registers];
            }
        }
    }
}

//! A register machine for the common part of a program.
//!
//! Walking the syntax tree costs far more than the work it performs. A function, or a loop, that only works with `Int`,
//! `Float`, `Bool`, `String`, records and enums without type parameters, and lists of them, is translated once to compact
//! instructions over numbered registers. Anything else makes the translation give up, and the tree walker runs that code
//! as always; it still uses this machine for the functions and loops inside it that qualify. Results, evaluation order
//! and error messages are the same in both.
//!
//! There are two files of registers: numbers and `Bool` are plain 64-bit words, and everything else is a `Value`. The type
//! of an operand, known when translating, says which file its register is in.

use super::{
    convert_numeric, detmath, find_method, lists, math, regress, Env, Fields, Name, NameMap,
    RuntimeError, RuntimeImpl, TypeArgs, Value,
};
use crate::ast::*;
use crate::ast_scan::{block_any, expr_any};
use crate::typeck::ExprKey;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Elem {
    Int,
    Float,
    Bool,
    Str,
    /// A record or an enum: a position in the table of types.
    Rec(u16),
    Enum(u16),
    /// The list was empty when its loop was translated, and nothing has said what it holds yet.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ty {
    Int,
    Float,
    Bool,
    Str,
    Rec(u16),
    Enum(u16),
    List(Elem),
}

impl Ty {
    /// True when the register of such a value is in the file of objects.
    fn is_object(self) -> bool {
        !matches!(self, Ty::Int | Ty::Float | Ty::Bool)
    }
}

/// A register of each file, while the type of the result that goes to one of them is not known.
#[derive(Debug, Clone, Copy)]
struct Dest {
    number: u16,
    object: u16,
}

impl Dest {
    /// The place of a variable: its type says which of the two registers is the real one.
    fn at(register: u16) -> Dest {
        Dest {
            number: register,
            object: register,
        }
    }

    fn of(self, ty: Ty) -> u16 {
        if ty.is_object() {
            self.object
        } else {
            self.number
        }
    }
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
    MoveObj(u16, u16),
    /// Takes a prepared value: a text, or a variant without fields.
    ConstObj(u16, u32),
    ListCopy(u16, u16),
    ListGetObj(u16, u16, u16),
    ListSetObj(u16, u16, u16),
    ListPushObj(u16, u16),
    ListInsert(u16, u16, u16, Elem),
    ListInsertObj(u16, u16, u16),
    ListIsEmpty(u16, u16),
    /// `xs.contains(v)`.
    ListHas(u16, u16, u16, Elem),
    ListHasStr(u16, u16, u16),
    ListSum(u16, u16, Elem),
    /// `xs.first().unwrap()` and the like.
    ListEnd(u16, u16, End, Elem),
    ListEndObj(u16, u16, End),
    /// `xs.sorted()` and `xs.reversed()`: whether to sort.
    ListOrder(u16, u16, bool),
    ListConcat(u16, u16, u16),
    /// Leaves out the last element, or all of them.
    ListDrop(u16, bool),
    /// Builds a record, an enum value or a list as its description says.
    Make(u16, u32),
    Get(u16, u16, u16, Elem),
    GetObj(u16, u16, u16),
    Set(u16, u16, u16, Elem),
    SetObj(u16, u16, u16),
    JNotVariant(u16, u16, u32),
    NoMatch,
    Concat(u16, u16, u16),
    EqS(u16, u16, u16),
    ToText(u16, u16, Elem),
    ToTextObj(u16, u16),
    /// Calls a function whose arguments, and then its result, are at the given registers of the caller.
    Call(u32, u16, u16),
    Return(u16),
    ReturnObj(u16),
    /// The end of a loop, or of a function without a result.
    End,
}

const _: () = assert!(std::mem::size_of::<Op>() <= 12);

/// Which element a method takes from a list.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    First,
    Last,
    /// The last one, which leaves the list.
    Pop,
}

impl End {
    fn of(method: &str) -> Option<End> {
        match method {
            "first" => Some(End::First),
            "last" => Some(End::Last),
            "pop" => Some(End::Pop),
            _ => None,
        }
    }

    fn take(self, list: &Value) -> Result<Value, String> {
        let list = items(list)?;
        let found = match self {
            End::First => list.borrow().first().cloned(),
            End::Last => list.borrow().last().cloned(),
            End::Pop => list.borrow_mut().pop(),
        };
        found.ok_or_else(|| "called Option.unwrap() on None".to_string())
    }
}

#[derive(Default)]
struct Code {
    ops: Vec<Op>,
    consts: Vec<u64>,
    registers: usize,
    /// How many registers of the file of objects it uses.
    objects: usize,
    values: Vec<Value>,
    makes: Vec<Make>,
    /// The fields that its instructions read and write: the name, and the position where it should be.
    fields: Vec<(Name, usize)>,
    variants: Vec<Name>,
}

/// A value to build, and the registers that its parts are in.
struct Make {
    kind: Made,
    parts: Vec<(Name, Ty, u16)>,
}

enum Made {
    Record(Name),
    Enum(Name, Name),
    List,
}

/// The records and enums that translated code works with.
#[derive(Default)]
struct Types {
    shapes: Vec<Shape>,
    by_name: HashMap<String, Ty>,
}

struct Shape {
    name: Name,
    decl: ShapeDecl,
}

#[derive(Clone)]
enum ShapeDecl {
    Record(Rc<RecordDecl>),
    Enum(Rc<EnumDecl>),
}

impl Types {
    /// A record or an enum of the program, without type parameters.
    fn named(&mut self, name: &str, world: &World) -> Option<Ty> {
        if let Some(ty) = self.by_name.get(name) {
            return Some(*ty);
        }
        let index = u16::try_from(self.shapes.len()).ok()?;
        let (ty, decl) = if let Some(decl) = world.records.get(name) {
            if !decl.generics.is_empty() {
                return None;
            }
            (Ty::Rec(index), ShapeDecl::Record(Rc::clone(decl)))
        } else {
            let decl = world.enums.get(name)?;
            // The tree walker knows some methods of these names by heart.
            if !decl.generics.is_empty() || name == "Option" || name == "Result" {
                return None;
            }
            (Ty::Enum(index), ShapeDecl::Enum(Rc::clone(decl)))
        };
        self.shapes.push(Shape {
            name: Name::of(name),
            decl,
        });
        self.by_name.insert(name.to_string(), ty);
        Some(ty)
    }

    /// `owner` is the type that `Self` means.
    fn of(&mut self, ty: &Type, world: &World, owner: Option<&str>) -> Option<Ty> {
        let Type::Named(name, args) = ty else {
            return None;
        };
        match (name.as_str(), args.as_slice()) {
            ("Int", []) => Some(Ty::Int),
            ("Float", []) => Some(Ty::Float),
            ("Bool", []) => Some(Ty::Bool),
            ("String", []) => Some(Ty::Str),
            ("List", [element]) => type_elem(self.of(element, world, owner)?).map(Ty::List),
            ("Self", []) => self.named(owner?, world),
            (name, []) => self.named(name, world),
            _ => None,
        }
    }

    fn signature(&mut self, decl: &Rc<FunctionDecl>, world: &World) -> Option<Signature> {
        if !decl.generics.is_empty() {
            return None;
        }
        let owner = match world.owners.get(&(Rc::as_ptr(decl) as usize)) {
            // A method of a generic type: a name in it can be a type parameter.
            Some(None) => return None,
            Some(Some(owner)) => Some(owner.as_str()),
            None => None,
        };
        let params = decl
            .params
            .iter()
            .map(|p| self.of(&p.ty, world, owner))
            .collect::<Option<_>>()?;
        let result = match &decl.return_type {
            Type::Named(name, args) if name == "Void" && args.is_empty() => None,
            other => Some(self.of(other, world, owner)?),
        };
        Some(Signature { params, result })
    }

    fn of_value(&mut self, value: &Value, world: &World) -> Option<Ty> {
        match value {
            Value::Int(_) => Some(Ty::Int),
            Value::Float(_) => Some(Ty::Float),
            Value::Bool(_) => Some(Ty::Bool),
            Value::String(_) => Some(Ty::Str),
            Value::Record(name, _) => self
                .named(name.as_str(), world)
                .filter(|ty| matches!(ty, Ty::Rec(_))),
            Value::EnumInstance(name, ..) => self
                .named(name.as_str(), world)
                .filter(|ty| matches!(ty, Ty::Enum(_))),
            Value::List(items) => match items.borrow().first() {
                None => Some(Ty::List(Elem::Unknown)),
                Some(first) => type_elem(self.of_value(first, world)?).map(Ty::List),
            },
            _ => None,
        }
    }

    /// True when a value can go where the translation expected this type.
    fn fits(&self, ty: Ty, value: &Value) -> bool {
        match (ty, value) {
            (Ty::Int, Value::Int(_))
            | (Ty::Float, Value::Float(_))
            | (Ty::Bool, Value::Bool(_))
            | (Ty::Str, Value::String(_)) => true,
            (Ty::Rec(index), Value::Record(name, _))
            | (Ty::Enum(index), Value::EnumInstance(name, ..)) => {
                self.shapes[index as usize].name == *name
            }
            (Ty::List(elem), Value::List(items)) => {
                let items = items.borrow();
                match elem {
                    Elem::Unknown => items.is_empty(),
                    _ => items
                        .first()
                        .is_none_or(|item| elem_type(elem).is_some_and(|ty| self.fits(ty, item))),
                }
            }
            _ => false,
        }
    }

    /// The same for a variable whose declared type is not known: the values of a `List<dyn Trait>` can be of several
    /// types.
    fn fits_entirely(&self, ty: Ty, value: &Value) -> bool {
        match (ty, value) {
            (Ty::List(elem @ (Elem::Rec(_) | Elem::Enum(_))), Value::List(items)) => items
                .borrow()
                .iter()
                .all(|item| elem_type(elem).is_some_and(|ty| self.fits(ty, item))),
            _ => self.fits(ty, value),
        }
    }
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
    pub records: &'a NameMap<String, Rc<RecordDecl>>,
    pub enums: &'a NameMap<String, Rc<EnumDecl>>,
    pub impls: &'a NameMap<String, Vec<RuntimeImpl>>,
    /// Whether a type of the program has its own `to_string`.
    pub own_text: bool,
    pub owners: &'a HashMap<usize, Option<String>, PointerHash>,
    pub default_methods: &'a HashMap<String, Vec<Rc<FunctionDecl>>>,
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
    objects: Vec<Value>,
    frames: Vec<Frame>,
    types: RefCell<Types>,
}

/// Where a call goes back to: the code, the position in it, and its first register of each file.
#[derive(Clone, Copy)]
struct Frame {
    code: u32,
    pc: u32,
    base: usize,
    object_base: usize,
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
const MAX_OBJECTS: usize = 4 * 1024 * 1024;
const UNDECIDED_ATTEMPTS: u8 = 8;

fn elem_type(elem: Elem) -> Option<Ty> {
    match elem {
        Elem::Int => Some(Ty::Int),
        Elem::Float => Some(Ty::Float),
        Elem::Bool => Some(Ty::Bool),
        Elem::Str => Some(Ty::Str),
        Elem::Rec(index) => Some(Ty::Rec(index)),
        Elem::Enum(index) => Some(Ty::Enum(index)),
        Elem::Unknown => None,
    }
}

fn type_elem(ty: Ty) -> Option<Elem> {
    match ty {
        Ty::Int => Some(Elem::Int),
        Ty::Float => Some(Elem::Float),
        Ty::Bool => Some(Elem::Bool),
        Ty::Str => Some(Elem::Str),
        Ty::Rec(index) => Some(Elem::Rec(index)),
        Ty::Enum(index) => Some(Elem::Enum(index)),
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
        Expr::Match(_, arms) => arms.iter().all(|arm| diverges(&arm.body)),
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
    types: &'a RefCell<Types>,
    done: &'a HashMap<usize, Option<Function>, PointerHash>,
    pending: &'a mut Pending,
    file: Option<String>,
    code: Code,
    scopes: Vec<Vec<(String, Ty, u16)>>,
    /// The first free register of each file.
    next: Dest,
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
        types: &'a RefCell<Types>,
        done: &'a HashMap<usize, Option<Function>, PointerHash>,
        pending: &'a mut Pending,
        file: Option<String>,
        result: Option<Ty>,
    ) -> Self {
        Translator {
            world,
            types,
            done,
            pending,
            file,
            code: Code::default(),
            scopes: vec![Vec::new()],
            next: Dest::at(0),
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
        let register = self.next.number;
        if register >= MAX_REGISTERS {
            return None;
        }
        self.next.number += 1;
        self.code.registers = self.code.registers.max(self.next.number as usize);
        Some(register)
    }

    /// Sets a register of the file of objects aside. It counts for the code only once something is written to it, so that
    /// numeric code uses none.
    fn alloc_object(&mut self) -> Option<u16> {
        let register = self.next.object;
        if register >= MAX_REGISTERS {
            return None;
        }
        self.next.object += 1;
        Some(register)
    }

    fn writes_object(&mut self, register: u16) {
        self.code.objects = self.code.objects.max(register as usize + 1);
    }

    fn alloc_for(&mut self, ty: Ty) -> Option<u16> {
        if ty.is_object() {
            let register = self.alloc_object()?;
            self.writes_object(register);
            Some(register)
        } else {
            self.alloc()
        }
    }

    /// A place for a result whose type is not known yet; `keep` then frees the register that it does not need.
    fn alloc_any(&mut self) -> Option<Dest> {
        Some(Dest {
            number: self.alloc()?,
            object: self.alloc_object()?,
        })
    }

    /// Frees all that was set aside since `mark`, except the register of `dest` for a result of this type.
    fn keep(&mut self, mark: Dest, dest: Dest, ty: Ty) -> u16 {
        self.next = mark;
        let register = dest.of(ty);
        if ty.is_object() {
            self.next.object = register + 1;
        } else {
            self.next.number = register + 1;
        }
        register
    }

    /// Frees the temporaries above `mark` and gives the register for the result: the one asked for, or a new one.
    fn target(&mut self, want: Option<Dest>, mark: Dest) -> Option<u16> {
        self.next = mark;
        match want {
            Some(dest) => Some(dest.number),
            None => self.alloc(),
        }
    }

    /// The same for a result of the file of objects.
    fn target_object(&mut self, want: Option<Dest>, mark: Dest) -> Option<u16> {
        self.next = mark;
        let register = match want {
            Some(dest) => dest.object,
            None => self.alloc_object()?,
        };
        self.writes_object(register);
        Some(register)
    }

    fn target_for(&mut self, ty: Ty, want: Option<Dest>, mark: Dest) -> Option<u16> {
        if ty.is_object() {
            self.target_object(want, mark)
        } else {
            self.target(want, mark)
        }
    }

    fn move_to(&mut self, ty: Ty, to: u16, from: u16) {
        if ty.is_object() {
            self.writes_object(to);
            self.emit(Op::MoveObj(to, from));
        } else {
            self.emit(Op::Move(to, from));
        }
    }

    fn type_of(&self, ty: &Type) -> Option<Ty> {
        // `Self` cannot appear here: the parser accepts it only in signatures.
        self.types.borrow_mut().of(ty, self.world, None)
    }

    fn shape(&self, index: u16) -> (Name, ShapeDecl) {
        let types = self.types.borrow();
        let shape = &types.shapes[index as usize];
        (shape.name.clone(), shape.decl.clone())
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
                | Op::JNotVariant(_, _, to)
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
        let ty = self.types.borrow_mut().of_value(&value, self.world)?;
        let register = self.captures.len() as u16;
        if register >= CAPTURE_REGISTERS {
            return None;
        }
        if ty.is_object() {
            self.writes_object(register);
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
        if !ty.is_object() && self.fixed.contains(&register) {
            return None;
        }
        if self.into(value, Dest::at(register))? != ty || ty == Ty::List(Elem::Unknown) {
            return None;
        }
        for capture in &mut self.captures {
            if capture.register == register && capture.ty.is_object() == ty.is_object() {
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
            if annotation.is_some_and(|a| self.type_of(a) != Some(ty)) {
                return None;
            }
            return self.assign(ty, register, value);
        }
        let mark = self.next;
        let dest = self.alloc_any()?;
        let ty = self.into(value, dest)?;
        if ty == Ty::List(Elem::Unknown) || annotation.is_some_and(|a| self.type_of(a) != Some(ty))
        {
            return None;
        }
        let register = self.keep(mark, dest, ty);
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
                        self.emit_return(ty, register);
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
            Stmt::FieldAssign { target, value } => self.field_assign(target, value),
            Stmt::Expr(e) => self.discard(e),
        }
    }

    fn emit_return(&mut self, ty: Ty, register: u16) {
        self.emit(if ty.is_object() {
            Op::ReturnObj(register)
        } else {
            Op::Return(register)
        });
    }

    /// `object.field = value`: the value is evaluated first.
    fn field_assign(&mut self, target: &Expr, value: &Expr) -> Option<()> {
        let Expr::FieldAccess(object, field) = target.unlocated() else {
            return None;
        };
        let mark = self.next;
        let (ty, mut from) = self.expr(value, None)?;
        if may_assign(object) {
            from = self.copy(ty, from)?;
        }
        let (Ty::Rec(index), record) = self.expr(object, None)? else {
            return None;
        };
        let (at, field_type) = self.record_field(index, field)?;
        if field_type != ty {
            return None;
        }
        self.emit(match type_elem(ty).filter(|_| !ty.is_object()) {
            Some(elem) => Op::Set(record, at, from, elem),
            None => Op::SetObj(record, at, from),
        });
        self.next = mark;
        Some(())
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
            if t.into(start, Dest::at(counter))? != Ty::Int
                || t.into(end, Dest::at(limit))? != Ty::Int
            {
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
        let may_change = block_any(body, &|e| matches!(e, Expr::Call(..)));
        self.scoped(|t| {
            let list = t.alloc_object()?;
            let Ty::List(elem) = t.into(iter, Dest::at(list))? else {
                return None;
            };
            let Some(item_type) = elem_type(elem) else {
                t.undecided = true;
                return None;
            };
            if may_change {
                t.emit(Op::ListCopy(list, list));
            }
            let counter = t.alloc()?;
            let limit = t.alloc()?;
            let item = t.alloc_for(item_type)?;
            t.constant(counter, 0);
            t.emit(Op::ListLen(limit, list));
            t.scopes
                .last_mut()?
                .push((pattern.to_string(), item_type, item));
            let mut to_test = Vec::new();
            t.jump(Op::Jump(0), &mut to_test);
            let top = t.here();
            t.emit(if item_type.is_object() {
                Op::ListGetObj(item, list, counter)
            } else {
                Op::ListGet(item, list, counter, elem)
            });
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
            Expr::Match(scrutinee, arms) => {
                self.match_arms(scrutinee, arms, &mut |t, body| t.block(body))?;
            }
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
                self.emit(if item_type.is_object() {
                    Op::ListPushObj(list, item)
                } else {
                    Op::ListPush(list, item, elem)
                });
                Some(true)
            }
            ("pop" | "clear", []) => {
                let (Ty::List(_), list) = self.expr(object, None)? else {
                    return Some(false);
                };
                self.emit(Op::ListDrop(list, method == "clear"));
                Some(true)
            }
            ("set" | "insert", [Arg::Positional(index), Arg::Positional(item)]) => {
                let (list_type, mut list) = self.expr(object, None)?;
                if may_assign(index) || may_assign(item) {
                    list = self.copy(list_type, list)?;
                }
                let (index_type, index, item_type, item) = self.pair(index, item)?;
                if index_type != Ty::Int {
                    return None;
                }
                let elem = self.stored(list_type, list, item_type)?;
                self.emit(match (method == "set", item_type.is_object()) {
                    (true, true) => Op::ListSetObj(list, index, item),
                    (true, false) => Op::ListSet(list, index, item, elem),
                    (false, true) => Op::ListInsertObj(list, index, item),
                    (false, false) => Op::ListInsert(list, index, item, elem),
                });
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
            Expr::Match(scrutinee, arms) => {
                self.match_arms(scrutinee, arms, &mut |t, body| t.returning(body))
            }
            _ => {
                let mark = self.next;
                let (ty, register) = self.expr(expr, None)?;
                if Some(ty) != self.result {
                    return None;
                }
                self.next = mark;
                self.emit_return(ty, register);
                Some(())
            }
        }
    }

    // ---- expressions ----

    fn copy(&mut self, ty: Ty, register: u16) -> Option<u16> {
        let to = self.alloc_for(ty)?;
        self.move_to(ty, to, register);
        Some(to)
    }

    /// Evaluates into a given place. Its register is written last, so the expression can read its old value.
    fn into(&mut self, expr: &Expr, dest: Dest) -> Option<Ty> {
        let mark = self.next;
        let (ty, at) = self.expr(expr, Some(dest))?;
        if at != dest.of(ty) {
            self.move_to(ty, dest.of(ty), at);
        }
        self.next = mark;
        Some(ty)
    }

    /// Two operands, evaluated in order.
    fn pair(&mut self, left: &Expr, right: &Expr) -> Option<(Ty, u16, Ty, u16)> {
        let (left_type, mut a) = self.expr(left, None)?;
        if may_assign(right) {
            a = self.copy(left_type, a)?;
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

    fn expr(&mut self, expr: &Expr, want: Option<Dest>) -> Option<(Ty, u16)> {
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
            Expr::StringLiteral(text) => {
                let to = self.target_object(want, mark)?;
                self.value(to, Value::String(text.clone()));
                Some((Ty::Str, to))
            }
            Expr::Ident(name) => {
                if self.is_variable(name) {
                    return self.lookup(name);
                }
                self.construct(name, &[], want)
            }
            Expr::RecordLiteral(name, fields) => self.record_literal(name, fields, want),
            Expr::ListLiteral(items) if !items.is_empty() => {
                let mut parts = Vec::with_capacity(items.len());
                for (at, item) in items.iter().enumerate() {
                    let (ty, from) = self.part(item, &items[at + 1..])?;
                    parts.push((Name::of(""), ty, from));
                }
                let first = parts[0].1;
                let elem = type_elem(first)?;
                if parts.iter().any(|(_, ty, _)| *ty != first) {
                    return None;
                }
                let to = self.target_object(want, mark)?;
                self.make(to, Made::List, parts);
                Some((Ty::List(elem), to))
            }
            Expr::Match(scrutinee, arms) => {
                let dest = self.alloc_any()?;
                let mut ty = None;
                self.match_arms(scrutinee, arms, &mut |t, body| {
                    t.branch(body, dest, &mut ty)
                })?;
                let ty = ty?;
                Some((ty, self.keep(mark, dest, ty)))
            }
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
                self.next = mark;
                self.next.number = to + 1;
                Some((Ty::Bool, to))
            }
            Expr::Binary(op, left, right) => self.binary(*op, left, right, want),
            Expr::If(cond, yes, Some(no)) => {
                let dest = self.alloc_any()?;
                let mut ty = None;
                let mut to_else = Vec::new();
                self.cond(cond, false, &mut to_else)?;
                self.branch(yes, dest, &mut ty)?;
                let mut to_end = Vec::new();
                self.jump(Op::Jump(0), &mut to_end);
                let at = self.here();
                self.patch(to_else, at);
                self.branch(no, dest, &mut ty)?;
                let end = self.here();
                self.patch(to_end, end);
                let ty = ty?;
                Some((ty, self.keep(mark, dest, ty)))
            }
            Expr::Block(block) => {
                let dest = self.alloc_any()?;
                let mut ty = None;
                self.branch(block, dest, &mut ty)?;
                let ty = ty?;
                Some((ty, self.keep(mark, dest, ty)))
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
                let to = self.target_for(ty, want, mark)?;
                self.emit(if ty.is_object() {
                    Op::ListGetObj(to, a, b)
                } else {
                    Op::ListGet(to, a, b, elem)
                });
                Some((ty, to))
            }
            Expr::FieldAccess(object, field) => {
                let (ty, a) = self.expr(object, None)?;
                match ty {
                    Ty::List(_) if field == "length" => {
                        let to = self.target(want, mark)?;
                        self.emit(Op::ListLen(to, a));
                        Some((Ty::Int, to))
                    }
                    Ty::Rec(index) => {
                        let (at, ty) = self.record_field(index, field)?;
                        let to = self.target_for(ty, want, mark)?;
                        self.get(ty, to, a, at);
                        Some((ty, to))
                    }
                    _ => None,
                }
            }
            Expr::Call(callee, args) => {
                let (ty, at) = self.call(callee, args, want)?;
                Some((ty?, at))
            }
            _ => None,
        }
    }

    /// The value of a block goes to `dest`. A block that never ends normally has none; the others must agree on the type.
    fn branch(&mut self, block: &Block, dest: Dest, ty: &mut Option<Ty>) -> Option<()> {
        self.scoped(|t| {
            for stmt in &block.stmts {
                t.statement(&stmt.stmt)?;
            }
            match &block.tail {
                Some(tail) if expr_diverges(tail) => t.discard(tail),
                Some(tail) => {
                    let made = t.into(tail, dest)?;
                    (made != Ty::List(Elem::Unknown) && *ty.get_or_insert(made) == made)
                        .then_some(())
                }
                None => diverges(block).then_some(()),
            }
        })
    }

    // ---- objects ----

    fn value(&mut self, to: u16, value: Value) {
        self.code.values.push(value);
        self.emit(Op::ConstObj(to, self.code.values.len() as u32 - 1));
    }

    fn make(&mut self, to: u16, kind: Made, parts: Vec<(Name, Ty, u16)>) {
        self.code.makes.push(Make { kind, parts });
        self.emit(Op::Make(to, self.code.makes.len() as u32 - 1));
    }

    /// A part of a value, evaluated before the ones in `rest`.
    fn part(&mut self, expr: &Expr, rest: &[Expr]) -> Option<(Ty, u16)> {
        let (ty, from) = self.expr(expr, None)?;
        if ty == Ty::List(Elem::Unknown) {
            return None;
        }
        if rest.iter().any(may_assign) {
            return Some((ty, self.copy(ty, from)?));
        }
        Some((ty, from))
    }

    fn field_index(&mut self, name: Name, position: usize) -> Option<u16> {
        let field = (name, position);
        let index = match self.code.fields.iter().position(|f| *f == field) {
            Some(index) => index,
            None => {
                self.code.fields.push(field);
                self.code.fields.len() - 1
            }
        };
        u16::try_from(index).ok()
    }

    /// The field of a record: how the instructions name it, and its type.
    fn record_field(&mut self, record: u16, field: &str) -> Option<(u16, Ty)> {
        let (_, ShapeDecl::Record(decl)) = self.shape(record) else {
            return None;
        };
        let position = decl.fields.iter().position(|f| f.name == field)?;
        let ty = self.type_of(&decl.fields[position].ty)?;
        Some((self.field_index(Name::of(field), position)?, ty))
    }

    fn get(&mut self, ty: Ty, to: u16, object: u16, field: u16) {
        self.emit(match type_elem(ty).filter(|_| !ty.is_object()) {
            Some(elem) => Op::Get(to, object, field, elem),
            None => Op::GetObj(to, object, field),
        });
    }

    fn record_literal(
        &mut self,
        name: &str,
        fields: &[(String, Expr)],
        want: Option<Dest>,
    ) -> Option<(Ty, u16)> {
        let mark = self.next;
        let ty = self.types.borrow_mut().named(name, self.world)?;
        let Ty::Rec(index) = ty else {
            return None;
        };
        let (name, ShapeDecl::Record(decl)) = self.shape(index) else {
            return None;
        };
        // The loader has written the omitted defaults into the literal.
        if fields.len() != decl.fields.len() {
            return None;
        }
        let mut parts: Vec<Option<(Name, Ty, u16)>> = decl.fields.iter().map(|_| None).collect();
        for (at, (field, value)) in fields.iter().enumerate() {
            let position = decl.fields.iter().position(|f| f.name == *field)?;
            let (ty, mut from) = self.expr(value, None)?;
            if ty == Ty::List(Elem::Unknown) {
                return None;
            }
            if fields[at + 1..].iter().any(|(_, later)| may_assign(later)) {
                from = self.copy(ty, from)?;
            }
            if self
                .type_of(&decl.fields[position].ty)
                .is_some_and(|expected| expected != ty)
            {
                return None;
            }
            parts[position] = Some((Name::of(field), ty, from));
        }
        let parts = parts.into_iter().collect::<Option<Vec<_>>>()?;
        let to = self.target_object(want, mark)?;
        self.make(to, Made::Record(name), parts);
        Some((ty, to))
    }

    /// A value of an enum: `Variant` or `Variant(…)`.
    fn construct(&mut self, variant: &str, args: &[Arg], want: Option<Dest>) -> Option<(Ty, u16)> {
        let mark = self.next;
        let owner = self.world.variant_to_enum.get(variant)?;
        let ty = self.types.borrow_mut().named(owner, self.world)?;
        let Ty::Enum(index) = ty else {
            return None;
        };
        let (name, ShapeDecl::Enum(decl)) = self.shape(index) else {
            return None;
        };
        let declared = decl.variants.iter().find(|v| v.name == variant)?;
        if args.len() != declared.fields.len() {
            return None;
        }
        let variant = Name::of(variant);
        if args.is_empty() {
            let to = self.target_object(want, mark)?;
            self.value(
                to,
                Value::EnumInstance(name, variant, Fields::default(), TypeArgs::default()),
            );
            return Some((ty, to));
        }
        let mut parts: Vec<Option<(Name, Ty, u16)>> = args.iter().map(|_| None).collect();
        for (at, arg) in args.iter().enumerate() {
            let (position, value) = match arg {
                Arg::Positional(value) => (at, value),
                Arg::Named(field, value) => (
                    declared
                        .fields
                        .iter()
                        .position(|f| f.name.as_ref() == Some(field))?,
                    value,
                ),
            };
            let (ty, mut from) = self.expr(value, None)?;
            if ty == Ty::List(Elem::Unknown) {
                return None;
            }
            let later = args[at + 1..].iter().any(|arg| match arg {
                Arg::Positional(e) | Arg::Named(_, e) => may_assign(e),
            });
            if later {
                from = self.copy(ty, from)?;
            }
            let field = &declared.fields[position];
            if self
                .type_of(&field.ty)
                .is_some_and(|expected| expected != ty)
            {
                return None;
            }
            parts[position] = Some((part_name(field, position), ty, from));
        }
        let parts = parts.into_iter().collect::<Option<Vec<_>>>()?;
        let to = self.target_object(want, mark)?;
        self.make(to, Made::Enum(name, variant), parts);
        Some((ty, to))
    }

    // ---- match ----

    /// Tries the arms in order, and translates the body of each one with `body`.
    fn match_arms(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        body: &mut dyn FnMut(&mut Self, &Block) -> Option<()>,
    ) -> Option<()> {
        // A guard that assigns the variable being matched would change what the next arms see.
        if arms
            .iter()
            .any(|arm| arm.guard.as_ref().is_some_and(may_assign))
        {
            return None;
        }
        self.scoped(|t| {
            let (ty, value) = t.expr(scrutinee, None)?;
            let mut done = Vec::new();
            for arm in arms {
                let mut fails = Vec::new();
                t.scoped(|t| {
                    t.pattern(&arm.pattern, ty, value, &mut fails)?;
                    if let Some(guard) = &arm.guard {
                        t.cond(guard, false, &mut fails)?;
                    }
                    body(t, &arm.body)
                })?;
                t.jump(Op::Jump(0), &mut done);
                let next = t.here();
                t.patch(fails, next);
            }
            t.emit(Op::NoMatch);
            let end = t.here();
            t.patch(done, end);
            Some(())
        })
    }

    /// Jumps to `fails` when the value does not match; otherwise defines the names of the pattern.
    fn pattern(
        &mut self,
        pattern: &Pattern,
        ty: Ty,
        value: u16,
        fails: &mut Vec<usize>,
    ) -> Option<()> {
        match pattern {
            Pattern::Wildcard => Some(()),
            Pattern::Ident(name) if self.world.variant_to_enum.contains_key(name) => {
                self.variant_test(name, ty, value, fails).map(|_| ())
            }
            Pattern::Ident(name) => {
                if ty == Ty::List(Elem::Unknown) {
                    return None;
                }
                let register = self.copy(ty, value)?;
                self.scopes.last_mut()?.push((name.clone(), ty, register));
                Some(())
            }
            Pattern::Literal(literal) => {
                if let Some(n) = self.small_literal(literal) {
                    if ty != Ty::Int {
                        return None;
                    }
                    self.jump(Op::JNeK(value, n, 0), fails);
                    return Some(());
                }
                match (literal.unlocated(), ty) {
                    (Expr::BoolLiteral(true), Ty::Bool) => {
                        self.jump(Op::JumpFalse(value, 0), fails)
                    }
                    (Expr::BoolLiteral(false), Ty::Bool) => {
                        self.jump(Op::JumpTrue(value, 0), fails)
                    }
                    (Expr::StringLiteral(_), Ty::Str) => {
                        let mark = self.next;
                        let (_, text) = self.expr(literal, None)?;
                        let equal = self.alloc()?;
                        self.emit(Op::EqS(equal, value, text));
                        self.jump(Op::JumpFalse(equal, 0), fails);
                        self.next = mark;
                    }
                    _ => return None,
                }
                Some(())
            }
            Pattern::Range(start, kind, end) => {
                let (start, end) = (self.small_literal(start)?, self.small_literal(end)?);
                if ty != Ty::Int {
                    return None;
                }
                self.jump(Op::JLtK(value, start, 0), fails);
                self.jump(
                    match kind {
                        RangeKind::To => Op::JGtK(value, end, 0),
                        RangeKind::Until => Op::JGeK(value, end, 0),
                    },
                    fails,
                );
                Some(())
            }
            Pattern::Variant(name, subpatterns) => {
                let fields: Vec<(Name, Type)> = match ty {
                    Ty::Enum(_) => self
                        .variant_test(name, ty, value, fails)?
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(at, field)| (part_name(field, at), field.ty.clone()))
                        .collect(),
                    Ty::Rec(index) => {
                        let (record, ShapeDecl::Record(decl)) = self.shape(index) else {
                            return None;
                        };
                        if record != *name {
                            return None;
                        }
                        decl.fields
                            .iter()
                            .map(|field| (Name::of(&field.name), field.ty.clone()))
                            .collect()
                    }
                    _ => return None,
                };
                for (at, (field, subpattern)) in subpatterns.iter().enumerate() {
                    let numbered = field
                        .strip_prefix('@')
                        .and_then(|index| index.parse::<usize>().ok());
                    let position = match numbered {
                        Some(index) => (index < fields.len()).then_some(index),
                        // Without a field of that name, the position counts, but only for a field without a name.
                        None => fields
                            .iter()
                            .position(|(name, _)| name == field)
                            .or_else(|| {
                                let (name, _) = fields.get(at)?;
                                (matches!(ty, Ty::Rec(_)) || *name == at.to_string()).then_some(at)
                            }),
                    }?;
                    if matches!(subpattern, Pattern::Wildcard) {
                        continue;
                    }
                    let (name, declared) = &fields[position];
                    let part_type = self.type_of(declared)?;
                    let part = self.alloc_for(part_type)?;
                    let index = self.field_index(name.clone(), position)?;
                    self.get(part_type, part, value, index);
                    match subpattern {
                        Pattern::Ident(name) if !self.world.variant_to_enum.contains_key(name) => {
                            self.scopes
                                .last_mut()?
                                .push((name.clone(), part_type, part));
                        }
                        _ => self.pattern(subpattern, part_type, part, fails)?,
                    }
                }
                Some(())
            }
        }
    }

    fn variant_test(
        &mut self,
        variant: &str,
        ty: Ty,
        value: u16,
        fails: &mut Vec<usize>,
    ) -> Option<VariantDecl> {
        let Ty::Enum(index) = ty else {
            return None;
        };
        let (_, ShapeDecl::Enum(decl)) = self.shape(index) else {
            return None;
        };
        let declared = decl.variants.iter().find(|v| v.name == variant)?.clone();
        let name = Name::of(variant);
        let at = match self.code.variants.iter().position(|v| *v == name) {
            Some(at) => at,
            None => {
                self.code.variants.push(name);
                self.code.variants.len() - 1
            }
        };
        self.jump(Op::JNotVariant(value, u16::try_from(at).ok()?, 0), fails);
        Some(declared)
    }

    fn binary(
        &mut self,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        want: Option<Dest>,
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
        if left_type == Ty::Str {
            return match op {
                BinOp::Add => {
                    let to = self.target_object(want, mark)?;
                    self.emit(Op::Concat(to, a, b));
                    Some((Ty::Str, to))
                }
                BinOp::Eq | BinOp::NotEq => {
                    let to = self.target(want, mark)?;
                    self.emit(Op::EqS(to, a, b));
                    if op == BinOp::NotEq {
                        self.emit(Op::Not(to, to));
                    }
                    Some((Ty::Bool, to))
                }
                _ => None,
            };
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
                if left_type == Ty::Str && matches!(whole, Eq | NotEq) {
                    let equal = self.alloc()?;
                    self.emit(Op::EqS(equal, a, b));
                    self.jump(
                        if whole == Eq {
                            Op::JumpTrue(equal, 0)
                        } else {
                            Op::JumpFalse(equal, 0)
                        },
                        jumps,
                    );
                    self.next = mark;
                    return Some(());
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
        want: Option<Dest>,
    ) -> Option<(Option<Ty>, u16)> {
        let mark = self.next;
        if let Expr::FieldAccess(object, method) = callee.unlocated() {
            return self.method_call(object, method, args, want);
        }
        // Only a bare name is a global function here, as in the tree walker.
        let Expr::Ident(name) = callee.unlocated() else {
            return None;
        };
        if self.is_variable(name) || name == "print" {
            return None;
        }
        if self.world.variant_to_enum.contains_key(name) {
            let (ty, at) = self.construct(name, args, want)?;
            return Some((Some(ty), at));
        }
        let args = args
            .iter()
            .map(|arg| match arg {
                Arg::Positional(e) => Some(e),
                Arg::Named(..) => None,
            })
            .collect::<Option<Vec<_>>>()?;
        if let Some(decl) = self.world.functions.get(name) {
            return self.function_call(&Rc::clone(decl), None, &args);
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

    /// The arguments go to consecutive registers of their file, where the function finds them as its first ones. The
    /// receiver of a method is already there: its type, the first registers, and what was in use before it.
    fn function_call(
        &mut self,
        decl: &Rc<FunctionDecl>,
        receiver: Option<(Ty, Dest, Dest)>,
        args: &[&Expr],
    ) -> Option<(Option<Ty>, u16)> {
        let signature = self.types.borrow_mut().signature(decl, self.world)?;
        let mut params = signature.params.as_slice();
        let (base, mark) = match receiver {
            Some((ty, base, mark)) => {
                let (first, rest) = params.split_first()?;
                if *first != ty {
                    return None;
                }
                params = rest;
                (base, mark)
            }
            None => {
                let mark = self.next;
                let base = self.alloc_any()?;
                self.next = mark;
                (base, mark)
            }
        };
        if params.len() != args.len() {
            return None;
        }
        let code = self.function_code(decl)?;
        for (arg, param) in args.iter().zip(params) {
            let register = self.alloc_for(*param)?;
            if self.into(arg, Dest::at(register))? != *param {
                return None;
            }
        }
        self.emit(Op::Call(code, base.number, base.object));
        let Some(ty) = signature.result else {
            self.next = mark;
            return Some((None, base.number));
        };
        if ty.is_object() {
            self.writes_object(base.object);
        }
        Some((Some(ty), self.keep(mark, base, ty)))
    }

    fn method_call(
        &mut self,
        object: &Expr,
        method: &str,
        args: &[Arg],
        want: Option<Dest>,
    ) -> Option<(Option<Ty>, u16)> {
        let mark = self.next;
        if let ("unwrap", [], Expr::Call(callee, given)) = (method, args, object.unlocated()) {
            if let (Expr::FieldAccess(list, name), []) = (callee.unlocated(), given.as_slice()) {
                if let Some(end) = End::of(name) {
                    return self.list_end(list, end, want, mark);
                }
            }
        }
        // If this is a call to a function of the program, the receiver goes where the first argument does.
        let base = self.alloc_any()?;
        let (ty, a) = self.expr(object, Some(base))?;
        if method == "to_string" && args.is_empty() {
            // The method of the program may be for a value inside this one.
            if self.world.own_text && ty.is_object() && ty != Ty::Str {
                return None;
            }
            let elem = type_elem(ty)?;
            let to = self.target_object(want, mark)?;
            self.emit(if ty.is_object() {
                Op::ToTextObj(to, a)
            } else {
                Op::ToText(to, a, elem)
            });
            return Some((Some(Ty::Str), to));
        }
        let type_name = match ty {
            Ty::List(_) if method == "length" && args.is_empty() => {
                let to = self.target(want, mark)?;
                self.emit(Op::ListLen(to, a));
                return Some((Some(Ty::Int), to));
            }
            Ty::List(elem) => {
                let (ty, to) = self.list_method((elem, a), method, args, want, mark)?;
                return Some((Some(ty), to));
            }
            Ty::Rec(index) | Ty::Enum(index) => self.shape(index).0,
            Ty::Int => Name::of("Int"),
            Ty::Float => Name::of("Float"),
            _ => return None,
        };
        let declared = self.world.impls.get(type_name.as_str());
        let decl = declared
            .and_then(|impls| find_method(impls, self.world.default_methods, &[], method))
            .or_else(|| crate::methods::of_type(type_name.as_str(), method).cloned())?;
        let args = args
            .iter()
            .map(|arg| match arg {
                Arg::Positional(e) => Some(e),
                Arg::Named(..) => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let first = base.of(ty);
        if a != first {
            self.move_to(ty, first, a);
        }
        self.keep(mark, base, ty);
        self.function_call(&decl, Some((ty, base, mark)), &args)
    }

    /// `xs.first().unwrap()`, `xs.last().unwrap()` and `xs.pop().unwrap()`.
    fn list_end(
        &mut self,
        list: &Expr,
        end: End,
        want: Option<Dest>,
        mark: Dest,
    ) -> Option<(Option<Ty>, u16)> {
        let (Ty::List(elem), list) = self.expr(list, None)? else {
            return None;
        };
        let ty = elem_type(elem)?;
        let to = self.target_for(ty, want, mark)?;
        self.emit(if ty.is_object() {
            Op::ListEndObj(to, list, end)
        } else {
            Op::ListEnd(to, list, end, elem)
        });
        Some((Some(ty), to))
    }

    /// The methods of a list with plain elements, whose comparisons run nothing of the program.
    fn list_method(
        &mut self,
        (elem, list): (Elem, u16),
        method: &str,
        args: &[Arg],
        want: Option<Dest>,
        mark: Dest,
    ) -> Option<(Ty, u16)> {
        let plain = matches!(elem, Elem::Int | Elem::Float | Elem::Bool | Elem::Str);
        match (method, args) {
            ("is_empty", []) => {
                let to = self.target(want, mark)?;
                self.emit(Op::ListIsEmpty(to, list));
                Some((Ty::Bool, to))
            }
            ("contains", [Arg::Positional(item)]) if plain && !may_assign(item) => {
                let (item_type, item) = self.expr(item, None)?;
                if type_elem(item_type) != Some(elem) {
                    return None;
                }
                let to = self.target(want, mark)?;
                self.emit(if item_type.is_object() {
                    Op::ListHasStr(to, list, item)
                } else {
                    Op::ListHas(to, list, item, elem)
                });
                Some((Ty::Bool, to))
            }
            ("sum", []) if matches!(elem, Elem::Int | Elem::Float) => {
                let to = self.target(want, mark)?;
                self.emit(Op::ListSum(to, list, elem));
                Some((elem_type(elem)?, to))
            }
            ("sorted", []) if plain => {
                let to = self.target_object(want, mark)?;
                self.emit(Op::ListOrder(to, list, true));
                Some((Ty::List(elem), to))
            }
            ("reversed", []) if elem != Elem::Unknown => {
                let to = self.target_object(want, mark)?;
                self.emit(Op::ListOrder(to, list, false));
                Some((Ty::List(elem), to))
            }
            ("concat", [Arg::Positional(other)]) if !may_assign(other) => {
                let (other_type, other) = self.expr(other, None)?;
                if elem == Elem::Unknown || other_type != Ty::List(elem) {
                    return None;
                }
                let to = self.target_object(want, mark)?;
                self.emit(Op::ListConcat(to, list, other));
                Some((Ty::List(elem), to))
            }
            _ => None,
        }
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

/// The name that a field of a variant has in its values.
fn part_name(field: &VariantFieldDecl, position: usize) -> Name {
    match &field.name {
        Some(name) => Name::of(name),
        None => Name::of(&position.to_string()),
    }
}

/// How a run ended.
enum Outcome {
    End,
    Return(u64),
    ReturnObject(Value),
}

impl Engine {
    /// Calls a function with this machine. `None` when it cannot run it, and then nothing has been evaluated.
    pub fn call(
        &mut self,
        decl: &Rc<FunctionDecl>,
        args: &[Value],
        unmoved: bool,
    ) -> Option<Result<Value, RuntimeError>> {
        let function = self.functions.get(&(Rc::as_ptr(decl) as usize))?.as_ref()?;
        let types = &function.signature.params;
        let known = self.types.borrow();
        if types.len() != args.len()
            || !types.iter().zip(args).all(|(ty, arg)| known.fits(*ty, arg))
            // The tree walker checks each use of a record that was sent through a channel.
            || !unmoved && types.iter().any(|ty| ty.is_object())
        {
            return None;
        }
        drop(known);
        let (code, result) = (function.code, function.signature.result);
        let mut next = Dest::at(0);
        let places: Vec<u16> = types
            .iter()
            .map(|ty| {
                let register = next.of(*ty);
                if ty.is_object() {
                    next.object += 1;
                } else {
                    next.number += 1;
                }
                register
            })
            .collect();
        self.reserve(code);
        for (register, arg) in places.into_iter().zip(args) {
            self.load(register, arg);
        }
        let outcome = self.run(code);
        let value = outcome.map(|outcome| outcome_value(outcome, result));
        self.objects.clear();
        Some(value.map_err(RuntimeError::Error))
    }

    /// True when a call to this function can use the machine. Translates it on its first call.
    pub fn prepare(&mut self, decl: &Rc<FunctionDecl>, world: &World) -> bool {
        let key = Rc::as_ptr(decl) as usize;
        if let Some(function) = self.functions.get(&key) {
            return function.is_some();
        }
        if self.types.borrow_mut().signature(decl, world).is_none() {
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
            let signature = self
                .types
                .borrow_mut()
                .signature(&decl, world)
                .expect("translated functions have a signature");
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
        let signature = self.types.borrow_mut().signature(decl, world)?;
        let mut t = Translator::new(
            world,
            &self.types,
            &self.functions,
            pending,
            decl.source_file.clone(),
            signature.result,
        );
        for (param, ty) in decl.params.iter().zip(&signature.params) {
            let register = t.alloc_for(*ty)?;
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
        unmoved: bool,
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
        let result = self.run_region(&region, env, unmoved);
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
        let result = self
            .types
            .borrow_mut()
            .signature(decl, world)
            .and_then(|signature| signature.result);
        let mut t = Translator::new(
            world,
            &self.types,
            &self.functions,
            &mut pending,
            decl.source_file.clone(),
            result,
        );
        t.env = Some(env);
        t.next = Dest::at(CAPTURE_REGISTERS);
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

    fn run_region(
        &mut self,
        region: &Region,
        env: &Env,
        unmoved: bool,
    ) -> Option<Result<Value, RuntimeError>> {
        if !unmoved && region.captures.iter().any(|c| c.ty.is_object()) {
            return None;
        }
        self.reserve(region.code);
        for capture in &region.captures {
            let value = env
                .get(&capture.name)
                .filter(|value| self.types.borrow().fits_entirely(capture.ty, value));
            let Some(value) = value else {
                self.objects.clear();
                return None;
            };
            self.load(capture.register, &value);
        }
        let outcome = self.run(region.code);
        // Also after an error: a closure that outlives the failure can still read these variables.
        for capture in region.captures.iter().filter(|c| c.written) {
            let register = capture.register as usize;
            let value = if capture.ty.is_object() {
                self.objects[register].clone()
            } else {
                number(self.registers[register], capture.ty)
            };
            env.assign(&capture.name, value);
        }
        let result = match outcome {
            Ok(Outcome::End) => Ok(Value::Void),
            Ok(returned) => Err(RuntimeError::Return(outcome_value(returned, region.result))),
            Err(message) => Err(RuntimeError::Error(message)),
        };
        self.objects.clear();
        Some(result)
    }

    fn load(&mut self, register: u16, value: &Value) {
        let register = register as usize;
        match value {
            Value::Int(n) => self.registers[register] = *n as u64,
            Value::Float(x) => self.registers[register] = x.to_bits(),
            Value::Bool(b) => self.registers[register] = *b as u64,
            object => self.objects[register] = object.clone(),
        }
    }

    fn reserve(&mut self, code: u32) {
        let code = &self.codes[code as usize];
        if self.registers.len() < code.registers {
            self.registers.resize(code.registers.max(256), 0);
        }
        if self.objects.len() < code.objects {
            self.objects.resize(code.objects, Value::Void);
        }
    }

    fn run(&mut self, code: u32) -> Result<Outcome, String> {
        self.frames.clear();
        let result = execute(
            &self.codes,
            &mut self.registers,
            &mut self.objects,
            &mut self.frames,
            code,
        );
        // A very deep recursion should not hold its memory for the rest of the program.
        if self.registers.len() > 1 << 20 {
            self.registers.truncate(1 << 16);
            self.registers.shrink_to_fit();
            self.frames = Vec::new();
        }
        if self.objects.len() > 1 << 16 {
            self.objects.truncate(1 << 12);
            self.objects.shrink_to_fit();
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

/// The value in a register of numbers.
fn number(bits: u64, ty: Ty) -> Value {
    match ty {
        Ty::Float => Value::Float(f64::from_bits(bits)),
        Ty::Bool => Value::Bool(bits != 0),
        _ => Value::Int(bits as i64),
    }
}

fn element(bits: u64, elem: Elem) -> Value {
    match elem {
        Elem::Float => Value::Float(f64::from_bits(bits)),
        Elem::Bool => Value::Bool(bits != 0),
        _ => Value::Int(bits as i64),
    }
}

/// What a register of numbers holds for this value.
#[inline(always)]
fn bits_of(value: &Value, elem: Elem) -> Result<u64, String> {
    match (elem, value) {
        (Elem::Int, Value::Int(n)) => Ok(*n as u64),
        (Elem::Float, Value::Float(x)) => Ok(x.to_bits()),
        (Elem::Bool, Value::Bool(b)) => Ok(*b as u64),
        _ => Err(unexpected(value)),
    }
}

fn outcome_value(outcome: Outcome, result: Option<Ty>) -> Value {
    match (outcome, result) {
        (Outcome::Return(bits), Some(ty)) => number(bits, ty),
        (Outcome::ReturnObject(value), _) => value,
        _ => Value::Void,
    }
}

#[cold]
fn unexpected(value: &Value) -> String {
    format!("internal error: unexpected value '{value}'")
}

/// The items of a list that the translation knows is one.
#[inline(always)]
fn items(value: &Value) -> Result<&RefCell<Vec<Value>>, String> {
    match value {
        Value::List(items) => Ok(items),
        other => Err(unexpected(other)),
    }
}

fn insert(list: &Value, index: i64, item: Value) -> Result<(), String> {
    let mut list = items(list)?.borrow_mut();
    match usize::try_from(index) {
        Ok(at) if at <= list.len() => list.insert(at, item),
        _ => return Err(out_of_bounds(index)),
    }
    Ok(())
}

fn sum(list: &[Value], elem: Elem) -> Result<u64, String> {
    if elem == Elem::Float {
        let mut total = 0.0;
        for item in list {
            total += f64::from_bits(bits_of(item, elem)?);
        }
        return Ok(total.to_bits());
    }
    let mut total = 0i64;
    for item in list {
        let item = bits_of(item, elem)? as i64;
        total = total
            .checked_add(item)
            .ok_or_else(|| overflow(total, "+", item))?;
    }
    Ok(total as u64)
}

/// Position of a field: normally the declared one.
#[inline(always)]
fn find_field(fields: &[(Name, Value)], (name, position): &(Name, usize)) -> Result<usize, String> {
    if fields.get(*position).is_some_and(|(n, _)| n == name) {
        return Ok(*position);
    }
    fields
        .iter()
        .position(|(n, _)| n == name)
        .ok_or_else(|| format!("internal error: no field '{name}'"))
}

/// Reads a field of a record or of an enum value.
#[inline(always)]
fn with_field<T>(
    object: &Value,
    field: &(Name, usize),
    read: impl FnOnce(&Value) -> Result<T, String>,
) -> Result<T, String> {
    match object {
        Value::Record(_, data) => {
            let data = data.borrow();
            read(&data[find_field(&data, field)?].1)
        }
        Value::EnumInstance(_, _, fields, _) => {
            let fields = fields.as_slice();
            read(&fields[find_field(fields, field)?].1)
        }
        other => Err(unexpected(other)),
    }
}

fn set_field(object: &Value, field: &(Name, usize), value: Value) -> Result<(), String> {
    let Value::Record(_, data) = object else {
        return Err(unexpected(object));
    };
    let mut data = data.borrow_mut();
    let at = find_field(&data, field)?;
    data[at].1 = value;
    Ok(())
}

fn build(make: &Make, numbers: &[u64], objects: &[Value]) -> Value {
    let part = |ty: Ty, from: u16| {
        if ty.is_object() {
            objects[from as usize].clone()
        } else {
            number(numbers[from as usize], ty)
        }
    };
    let named = || {
        make.parts
            .iter()
            .map(|(name, ty, from)| (name.clone(), part(*ty, *from)))
            .collect()
    };
    match &make.kind {
        Made::Record(name) => Value::Record(name.clone(), Rc::new(RefCell::new(named()))),
        Made::Enum(name, variant) => Value::EnumInstance(
            name.clone(),
            variant.clone(),
            Fields::new(named()),
            TypeArgs::default(),
        ),
        Made::List => Value::List(Rc::new(RefCell::new(
            make.parts
                .iter()
                .map(|(_, ty, from)| part(*ty, *from))
                .collect(),
        ))),
    }
}

fn execute(
    codes: &[Code],
    stack: &mut Vec<u64>,
    objects: &mut Vec<Value>,
    frames: &mut Vec<Frame>,
    start: u32,
) -> Result<Outcome, String> {
    let mut current = start;
    let mut code = &codes[start as usize];
    let mut base = 0usize;
    let mut pc = 0usize;
    let mut object_base = 0usize;
    let mut r: &mut [u64] = &mut stack[..code.registers];
    let mut o: &mut [Value] = &mut objects[..code.objects];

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

    // Ends the run when there is no caller. The registers can then hold variables of the code around a loop, which still
    // have to be written back. A function called from here releases its objects; the caller finds the result where the
    // first argument of its file was.
    macro_rules! leave {
        ($result:expr) => {
            if frames.is_empty() {
                return Ok($result);
            }
            if code.objects > 0 {
                for object in o.iter_mut() {
                    *object = Value::Void;
                }
            }
        };
    }
    macro_rules! back {
        () => {
            if let Some(caller) = frames.pop() {
                current = caller.code;
                code = &codes[current as usize];
                base = caller.base;
                object_base = caller.object_base;
                pc = caller.pc as usize;
                r = &mut stack[base..base + code.registers];
                if code.objects > 0 {
                    o = &mut objects[object_base..object_base + code.objects];
                }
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
            Op::ListLen(to, list) => set!(to, items(&o[list as usize])?.borrow().len()),
            Op::ListGet(to, list, index, elem) => {
                let index = int!(index);
                match items(&o[list as usize])?.borrow().get(index as usize) {
                    Some(item) => r[to as usize] = bits_of(item, elem)?,
                    None => return Err(out_of_bounds(index)),
                }
            }
            Op::ListSet(list, index, item, elem) => {
                let index = int!(index);
                match items(&o[list as usize])?
                    .borrow_mut()
                    .get_mut(index as usize)
                {
                    Some(slot) => *slot = element(r[item as usize], elem),
                    None => return Err(out_of_bounds(index)),
                }
            }
            Op::ListPush(list, item, elem) => items(&o[list as usize])?
                .borrow_mut()
                .push(element(r[item as usize], elem)),
            Op::MoveObj(to, a) => o[to as usize] = o[a as usize].clone(),
            Op::ConstObj(to, index) => o[to as usize] = code.values[index as usize].clone(),
            Op::ListCopy(to, list) => {
                let copy = items(&o[list as usize])?.borrow().clone();
                o[to as usize] = Value::List(Rc::new(RefCell::new(copy)));
            }
            Op::ListGetObj(to, list, index) => {
                let index = int!(index);
                let item = items(&o[list as usize])?
                    .borrow()
                    .get(index as usize)
                    .cloned();
                match item {
                    Some(item) => o[to as usize] = item,
                    None => return Err(out_of_bounds(index)),
                }
            }
            Op::ListSetObj(list, index, item) => {
                let index = int!(index);
                let item = o[item as usize].clone();
                match items(&o[list as usize])?
                    .borrow_mut()
                    .get_mut(index as usize)
                {
                    Some(slot) => *slot = item,
                    None => return Err(out_of_bounds(index)),
                }
            }
            Op::ListPushObj(list, item) => {
                let item = o[item as usize].clone();
                items(&o[list as usize])?.borrow_mut().push(item);
            }
            Op::ListInsert(list, index, item, elem) => insert(
                &o[list as usize],
                int!(index),
                element(r[item as usize], elem),
            )?,
            Op::ListInsertObj(list, index, item) => {
                insert(&o[list as usize], int!(index), o[item as usize].clone())?
            }
            Op::ListIsEmpty(to, list) => {
                set!(to, items(&o[list as usize])?.borrow().is_empty())
            }
            Op::ListHas(to, list, item, elem) => {
                let wanted = element(r[item as usize], elem);
                set!(to, lists::has_plain(items(&o[list as usize])?, &wanted))
            }
            Op::ListHasStr(to, list, item) => {
                set!(
                    to,
                    lists::has_plain(items(&o[list as usize])?, &o[item as usize])
                )
            }
            Op::ListSum(to, list, elem) => {
                r[to as usize] = sum(&items(&o[list as usize])?.borrow(), elem)?
            }
            Op::ListEnd(to, list, end, elem) => {
                r[to as usize] = bits_of(&end.take(&o[list as usize])?, elem)?
            }
            Op::ListEndObj(to, list, end) => o[to as usize] = end.take(&o[list as usize])?,
            Op::ListOrder(to, list, sort) => {
                let mut copy = items(&o[list as usize])?.borrow().clone();
                if sort {
                    copy = lists::sorted_plain(copy);
                } else {
                    copy.reverse();
                }
                o[to as usize] = Value::List(Rc::new(RefCell::new(copy)));
            }
            Op::ListConcat(to, list, other) => {
                let mut all = items(&o[list as usize])?.borrow().clone();
                all.extend_from_slice(&items(&o[other as usize])?.borrow());
                o[to as usize] = Value::List(Rc::new(RefCell::new(all)));
            }
            Op::ListDrop(list, all) => {
                let list = items(&o[list as usize])?;
                if all {
                    drop(std::mem::take(&mut *list.borrow_mut()));
                } else {
                    let last = list.borrow_mut().pop();
                    drop(last);
                }
            }
            Op::Make(to, index) => o[to as usize] = build(&code.makes[index as usize], r, o),
            Op::Get(to, object, field, elem) => {
                r[to as usize] =
                    with_field(&o[object as usize], &code.fields[field as usize], |value| {
                        bits_of(value, elem)
                    })?;
            }
            Op::GetObj(to, object, field) => {
                o[to as usize] =
                    with_field(&o[object as usize], &code.fields[field as usize], |value| {
                        Ok(value.clone())
                    })?;
            }
            Op::Set(object, field, from, elem) => set_field(
                &o[object as usize],
                &code.fields[field as usize],
                element(r[from as usize], elem),
            )?,
            Op::SetObj(object, field, from) => set_field(
                &o[object as usize],
                &code.fields[field as usize],
                o[from as usize].clone(),
            )?,
            Op::JNotVariant(object, variant, to) => match &o[object as usize] {
                Value::EnumInstance(_, name, ..) => {
                    jump_if!(*name != code.variants[variant as usize], to)
                }
                other => return Err(unexpected(other)),
            },
            Op::NoMatch => return Err("no 'match' arm matched the value".to_string()),
            Op::Concat(to, a, b) => match (&o[a as usize], &o[b as usize]) {
                (Value::String(a), Value::String(b)) => {
                    let mut text = String::with_capacity(a.len() + b.len());
                    text.push_str(a);
                    text.push_str(b);
                    o[to as usize] = Value::String(text);
                }
                (other, _) => return Err(unexpected(other)),
            },
            Op::EqS(to, a, b) => match (&o[a as usize], &o[b as usize]) {
                (Value::String(a), Value::String(b)) => set!(to, a == b),
                (other, _) => return Err(unexpected(other)),
            },
            Op::ToText(to, a, elem) => {
                o[to as usize] = Value::String(element(r[a as usize], elem).to_string())
            }
            Op::ToTextObj(to, a) => o[to as usize] = Value::String(o[a as usize].to_string()),
            Op::Call(function, arguments, object_arguments) => {
                if frames.len() >= MAX_DEPTH || base >= MAX_STACK || object_base >= MAX_OBJECTS {
                    return Err("stack overflow: too many nested calls".to_string());
                }
                frames.push(Frame {
                    code: current,
                    pc: pc as u32,
                    base,
                    object_base,
                });
                current = function;
                code = &codes[function as usize];
                base += arguments as usize;
                object_base += object_arguments as usize;
                pc = 0;
                let end = base + code.registers;
                if stack.len() < end {
                    stack.resize(end * 2, 0);
                }
                r = &mut stack[base..end];
                // Code that uses no objects leaves the caller's in place, and never looks at them.
                if code.objects > 0 {
                    let end = object_base + code.objects;
                    if objects.len() < end {
                        objects.resize(end * 2, Value::Void);
                    }
                    o = &mut objects[object_base..end];
                }
            }
            Op::Return(a) => {
                let bits = r[a as usize];
                leave!(Outcome::Return(bits));
                r[0] = bits;
                back!();
            }
            Op::ReturnObj(a) => {
                let value = o[a as usize].clone();
                leave!(Outcome::ReturnObject(value));
                o[0] = value;
                back!();
            }
            Op::End => {
                leave!(Outcome::End);
                back!();
            }
        }
    }
}

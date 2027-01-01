use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::fs;
use std::io::{BufRead, Write};
use std::rc::{Rc, Weak};

use serde_json::{json, Value as JsonValue};

use crate::ast::*;
use crate::protocol;

mod array;
mod detmath;
mod fast;
mod fields;
mod lists;
mod math;
mod qarray;
mod regress;
mod rng;
mod strings;
mod tasks;
use crate::types::{
    builtin_temperature_point_unit, combine_quantities_with_role, compare_quantities_with_role,
    convert_value_with_role, dim_div, dim_is_dimensionless, dim_mul, dim_pow, dim_to_string,
    resolve_unit_expr, resolve_unit_factor, unit_combine, Dimension, QuantityArithmetic,
    QuantityRole, RoleAwareQuantity, UnitDefinition,
};
pub use fields::{Fields, Name, TypeArgs};

#[derive(Clone)]
pub(crate) struct MapState {
    entries: Vec<(Value, Value)>,
    /// Hash buckets store entry indexes so iteration remains insertion-ordered;
    /// scalar-key lookups stay O(1), while mutable reference-backed keys are
    /// reindexed immediately before lookup.
    index: HashMap<u64, Vec<usize>>,
    refresh_before_lookup: bool,
}

impl MapState {
    fn new(entries: Vec<(Value, Value)>) -> Self {
        let mut state = Self {
            entries,
            index: HashMap::new(),
            refresh_before_lookup: false,
        };
        state.rebuild_index();
        state
    }

    fn rebuild_index(&mut self) {
        self.rebuild_index_with(map_key_hash);
    }

    fn rebuild_index_with<F>(&mut self, hash_value: F)
    where
        F: Fn(&Value) -> Option<u64>,
    {
        self.index.clear();
        for (position, (key, _)) in self.entries.iter().enumerate() {
            if let Some(hash) = hash_value(key) {
                self.index.entry(hash).or_default().push(position);
            }
        }
        self.refresh_before_lookup = self.entries.iter().any(|(key, _)| value_may_mutate(key));
    }

    /// Positions that may hold the looked-up key. `exact` says that a missing
    /// bucket proves the key is absent (see `hash_is_exact`).
    fn candidates_with_hash(&self, hash: Option<u64>, exact: bool) -> Vec<usize> {
        candidate_positions(&self.index, self.entries.len(), hash, exact)
    }

    /// Appends a new key and indexes only it, so inserting stays O(1).
    fn append(&mut self, key: Value, value: Value, hash: Option<u64>) {
        if let Some(hash) = hash {
            self.index.entry(hash).or_default().push(self.entries.len());
        }
        self.refresh_before_lookup |= value_may_mutate(&key);
        self.entries.push((key, value));
    }
}

impl std::ops::Deref for MapState {
    type Target = Vec<(Value, Value)>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl std::ops::DerefMut for MapState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.entries
    }
}

impl IntoIterator for MapState {
    type Item = (Value, Value);
    type IntoIter = std::vec::IntoIter<(Value, Value)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

#[derive(Clone)]
pub(crate) struct SetState {
    entries: Vec<Value>,
    index: HashMap<u64, Vec<usize>>,
    refresh_before_lookup: bool,
}

impl SetState {
    fn new(entries: Vec<Value>) -> Self {
        let mut state = Self {
            entries,
            index: HashMap::new(),
            refresh_before_lookup: false,
        };
        state.rebuild_index();
        state
    }

    fn rebuild_index(&mut self) {
        self.rebuild_index_with(map_key_hash);
    }

    fn rebuild_index_with<F>(&mut self, hash_value: F)
    where
        F: Fn(&Value) -> Option<u64>,
    {
        self.index.clear();
        for (position, value) in self.entries.iter().enumerate() {
            if let Some(hash) = hash_value(value) {
                self.index.entry(hash).or_default().push(position);
            }
        }
        self.refresh_before_lookup = self.entries.iter().any(value_may_mutate);
    }

    fn candidates_with_hash(&self, hash: Option<u64>, exact: bool) -> Vec<usize> {
        candidate_positions(&self.index, self.entries.len(), hash, exact)
    }

    fn append(&mut self, value: Value, hash: Option<u64>) {
        if let Some(hash) = hash {
            self.index.entry(hash).or_default().push(self.entries.len());
        }
        self.refresh_before_lookup |= value_may_mutate(&value);
        self.entries.push(value);
    }
}

impl std::ops::Deref for SetState {
    type Target = Vec<Value>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl std::ops::DerefMut for SetState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.entries
    }
}

impl IntoIterator for SetState {
    type Item = Value;
    type IntoIter = std::vec::IntoIter<Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

#[derive(Clone)]
pub enum Value {
    Int(i64),
    /// A fixed-width integer (`UInt8`, `Int32`, …), stored widened.
    Sized(i128, IntKind),
    /// A single-precision float (`Float32`).
    F32(f32),
    /// A dense N-dimensional numeric array (`Array<T>`), by reference like `List`.
    Array(Rc<RefCell<array::ArrayData>>),
    /// A reproducible random generator (`Rng`), by reference.
    Rng(Rc<RefCell<rng::RngState>>),
    Float(f64),
    Bool(bool),
    Char(char),
    String(String),
    Quantity(f64, Box<Dimension>, String),
    /// An absolute temperature reading. It stays distinct from a linear
    /// `Quantity<Temperature>` interval even though both share the dimension.
    /// Source construction and backend lowering remain gated until parity is
    /// implemented; this runtime variant is exercised by focused unit tests.
    TemperaturePoint(f64, String),
    // Las listas tienen identidad de referencia porque sus operaciones
    // mutables (`push`/`remove_at`) deben ser visibles desde aliases del
    // mismo binding, igual que Map y Set.
    List(Rc<RefCell<Vec<Value>>>),
    Closure(Rc<Vec<String>>, Rc<Block>, Env),
    Record(Name, Rc<RefCell<Vec<(Name, Value)>>>),
    /// `Weak(record)`: does not keep the record alive. The name is the record's type.
    Weak(std::rc::Weak<RefCell<Vec<(Name, Value)>>>, Name),
    EnumInstance(Name, Name, Fields, TypeArgs),
    Task(Rc<RefCell<TaskState>>),
    Channel(Rc<RefCell<ChannelState>>),
    Map(Rc<RefCell<MapState>>),
    Set(Rc<RefCell<SetState>>),
    Void,
}

/// Every evaluation returns a `Value` by value, so a large variant makes all of them slower: box the big payloads.
const _: () = assert!(std::mem::size_of::<Value>() <= 48);

fn candidate_positions(
    index: &HashMap<u64, Vec<usize>>,
    len: usize,
    hash: Option<u64>,
    exact: bool,
) -> Vec<usize> {
    match hash.map(|hash| index.get(&hash)) {
        Some(Some(positions)) => positions.clone(),
        Some(None) if exact => Vec::new(),
        _ => (0..len).collect(),
    }
}

/// Keys whose equality is the equality of their contents, so equal keys always
/// share a hash. Others (floats, quantities in different units, records with
/// their own `equals`) still fall back to comparing every entry.
fn hash_is_exact(value: &Value) -> bool {
    matches!(
        value,
        Value::Int(_) | Value::Sized(..) | Value::Bool(_) | Value::Char(_) | Value::String(_)
    )
}

fn map_key_hash(value: &Value) -> Option<u64> {
    stable_hash_value(value)
}

fn value_may_mutate(value: &Value) -> bool {
    match value {
        Value::List(_) | Value::Map(_) | Value::Set(_) | Value::Record(_, _) => true,
        Value::EnumInstance(_, _, fields, _) => fields.iter().any(|(_, v)| value_may_mutate(v)),
        _ => false,
    }
}

fn stable_hash_u64(mut value: u64) -> u64 {
    value ^= value >> 30;
    value = value.wrapping_mul(0xbf58476d1ce4e5b9);
    value ^= value >> 27;
    value = value.wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

fn stable_hash_string(value: &str) -> u64 {
    let mut hash = 1469598103934665603u64;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(1099511628211);
    }
    hash
}

fn stable_hash_combine(left: u64, right: u64) -> u64 {
    stable_hash_u64(left ^ right.rotate_left(17))
}

fn stable_hash_value(value: &Value) -> Option<u64> {
    match value {
        Value::Int(n) => Some(stable_hash_u64(*n as u64)),
        Value::Sized(n, _) => Some(stable_hash_u64(*n as u64)),
        Value::F32(n) => Some(stable_hash_u64(u64::from(n.to_bits()))),
        Value::Float(n) => Some(stable_hash_u64(n.to_bits())),
        Value::Bool(value) => Some(stable_hash_u64(u64::from(*value))),
        Value::String(value) => Some(stable_hash_string(value)),
        // As the one-character string it is in a native program.
        Value::Char(value) => Some(stable_hash_string(value.encode_utf8(&mut [0; 4]))),
        Value::EnumInstance(type_name, variant, fields, _)
            if type_name == "Option" || type_name == "Result" =>
        {
            let tag = stable_hash_string(&format!("{type_name}::{variant}"));
            if let Some(inner) = fields.get("0") {
                Some(stable_hash_combine(tag, stable_hash_value(inner)?))
            } else {
                Some(tag)
            }
        }
        _ => None,
    }
}

struct RuntimeImpl {
    generics: Vec<GenericParam>,
    trait_name: Option<String>,
    type_args: Vec<Type>,
    methods: Vec<Rc<FunctionDecl>>,
    /// True for lists, maps, sets, options and results, whose values do not say what they hold. The checker makes sure
    /// that no two of their methods have the same name.
    of_built_in: bool,
}

pub struct ChannelState {
    queue: VecDeque<Value>,
    closed: bool,
    waiters: tasks::Waiters,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Default)]
struct TaskGroup {
    cancel_requested: bool,
    /// Its tasks that have not ended, by age.
    members: BTreeSet<u64>,
    /// Those that may be able to go on.
    ready: BTreeSet<u64>,
    /// The task that waits for them at the end of the scope.
    waiter: Option<u64>,
}

pub(crate) struct TaskState {
    /// Its place among all tasks: the older, the lower.
    ordinal: u64,
    body: Rc<Block>,
    env: Env,
    status: TaskStatus,
    cancel_requested: bool,
    group: Option<Rc<RefCell<TaskGroup>>>,
    active_scope_groups: Vec<Rc<RefCell<TaskGroup>>>,
    result: Option<Result<Value, String>>,
    /// Where a started task goes on, while it is paused.
    paused: Option<tasks::Paused>,
    /// The task that this one waits for in a `join`.
    joining: Option<Rc<RefCell<TaskState>>>,
    waiters: tasks::Waiters,
}

/// Who writes a value that is part of another one.
trait Writer {
    /// Whether it runs code of the program, which may change what is being written.
    const RUNS_CODE: bool;
    fn write(&mut self, f: &mut dyn fmt::Write, value: &Value) -> fmt::Result;
}

/// Writes every value as the language does.
struct Plain;

impl Writer for Plain {
    const RUNS_CODE: bool = false;
    fn write(&mut self, f: &mut dyn fmt::Write, value: &Value) -> fmt::Result {
        write_value(f, value, self)
    }
}

/// Writes the values of a type that has its own `to_string` with it.
struct Own<'a> {
    interpreter: &'a mut Interpreter,
    env: &'a Env,
    error: Option<RuntimeError>,
}

impl Writer for Own<'_> {
    const RUNS_CODE: bool = true;
    fn write(&mut self, f: &mut dyn fmt::Write, value: &Value) -> fmt::Result {
        let own = match value {
            Value::Record(..) | Value::EnumInstance(..) => {
                self.interpreter.find_method_for_value(value, "to_string")
            }
            _ => None,
        };
        let Some(own) = own else {
            return write_value(f, value, self);
        };
        match self
            .interpreter
            .call_user_function(&own, vec![value.clone()], self.env.clone())
        {
            Ok(text) => write!(f, "{text}"),
            Err(error) => {
                self.error = Some(error);
                Err(fmt::Error)
            }
        }
    }
}

/// What a collection holds while it is written: a copy when the code of the program runs in the middle.
enum Held<'a, C> {
    Shared(std::cell::Ref<'a, C>),
    Copy(C),
}

impl<'a, C: Clone> Held<'a, C> {
    fn of<W: Writer>(state: &'a RefCell<C>, _: &W) -> Self {
        if W::RUNS_CODE {
            Held::Copy(state.borrow().clone())
        } else {
            Held::Shared(state.borrow())
        }
    }
}

impl<C> std::ops::Deref for Held<'_, C> {
    type Target = C;
    fn deref(&self) -> &C {
        match self {
            Held::Shared(state) => state,
            Held::Copy(state) => state,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_value(f, self, &mut Plain)
    }
}

fn write_value<W: Writer>(f: &mut dyn fmt::Write, value: &Value, writer: &mut W) -> fmt::Result {
    {
        match value {
            Value::Int(n) => write!(f, "{n}"),
            Value::Sized(n, _) => write!(f, "{n}"),
            Value::F32(n) => write!(f, "{n}"),
            Value::Array(a) => write!(f, "{}", array::display(&a.borrow())),
            Value::Rng(_) => write!(f, "Rng"),
            Value::Float(n) => write!(f, "{n}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Char(c) => write!(f, "{c}"),
            Value::String(s) => write!(f, "{s}"),
            Value::Quantity(v, _, unit) if unit.is_empty() => write!(f, "{v}"),
            Value::Quantity(v, _, unit) => write!(f, "{v} {unit}"),
            Value::TemperaturePoint(v, unit) => write!(f, "{v} {unit} (absolute)"),
            Value::List(state) => {
                write!(f, "[")?;
                for (i, item) in Held::of(state, writer).iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    writer.write(f, item)?;
                }
                write!(f, "]")
            }
            Value::Closure(..) => write!(f, "<function>"),
            Value::Record(name, data) => {
                write!(f, "{} {{ ", crate::ast::own_name(name))?;
                for (i, (k, v)) in Held::of(data, writer).iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{k}: ")?;
                    writer.write(f, v)?;
                }
                write!(f, " }}")
            }
            Value::EnumInstance(_, variant, fields, _) => {
                if fields.is_empty() {
                    write!(f, "{variant}")
                } else if let Some(positional) = positional_fields(fields) {
                    write!(f, "{variant}(")?;
                    for (i, v) in positional.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        writer.write(f, v)?;
                    }
                    write!(f, ")")
                } else {
                    write!(f, "{variant}(")?;
                    for (i, (k, v)) in fields.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        // A field without a name is stored under its position, which is not shown.
                        if k.parse::<usize>().is_ok() {
                            writer.write(f, v)?;
                        } else {
                            write!(f, "{k}: ")?;
                            writer.write(f, v)?;
                        }
                    }
                    write!(f, ")")
                }
            }
            Value::Task(task) => {
                let state = task.borrow();
                match (&state.status, &state.result) {
                    (TaskStatus::Completed, Some(Ok(value))) => {
                        let value = value.clone();
                        drop(state);
                        write!(f, "Task(")?;
                        writer.write(f, &value)?;
                        write!(f, ")")
                    }
                    (TaskStatus::Failed, Some(Err(error))) => write!(f, "Task(error: {error})"),
                    (TaskStatus::Running, _) => write!(f, "Task(running)"),
                    (TaskStatus::Cancelled, _) => write!(f, "Task(cancelled)"),
                    _ => write!(f, "Task(pending)"),
                }
            }
            Value::Channel(state) => write!(f, "Channel({} pending)", state.borrow().queue.len()),
            Value::Weak(_, name) => write!(f, "Weak<{}>", crate::ast::own_name(name)),
            Value::Map(state) => {
                write!(f, "[")?;
                for (i, (k, v)) in Held::of(state, writer).iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    writer.write(f, k)?;
                    write!(f, ": ")?;
                    writer.write(f, v)?;
                }
                write!(f, "]")
            }
            Value::Set(state) => {
                write!(f, "{{")?;
                for (i, v) in Held::of(state, writer).iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    writer.write(f, v)?;
                }
                write!(f, "}}")
            }
            Value::Void => write!(f, ""),
        }
    }
}

fn fields_get<'a>(data: &'a [(Name, Value)], key: &str) -> Option<&'a Value> {
    data.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn fields_set(data: &mut Vec<(Name, Value)>, key: &str, value: Value) {
    match data.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value,
        None => data.push((Name::of(key), value)),
    }
}

fn positional_fields(fields: &Fields) -> Option<Vec<&Value>> {
    let mut indexed: Vec<(usize, &Value)> = Vec::with_capacity(fields.len());
    for (k, v) in fields.iter() {
        indexed.push((k.parse::<usize>().ok()?, v));
    }
    indexed.sort_by_key(|(i, _)| *i);
    if indexed.iter().enumerate().all(|(pos, (i, _))| pos == *i) {
        Some(indexed.into_iter().map(|(_, v)| v).collect())
    } else {
        None
    }
}

pub enum RuntimeError {
    Error(String),
    Return(Value),
    Break(Option<Value>),
    Continue,
    /// A cooperative task observed a cancellation request at a statement
    /// boundary; the scheduler consumes this internally.
    TaskCancelled,
    /// Unwinds the whole program when a connected debugger sends
    /// `disconnect`/`terminate` while execution is paused (see `dap.rs`).
    Terminated,
}

pub type EvalResult = Result<Value, RuntimeError>;

/// FNV-1a: a fast, deterministic hasher for the interpreter's name tables. Names are short, and every variable read,
/// binding and call looks one up; the standard hasher is much slower on such keys, and it is not needed here because no
/// security property depends on these tables.
#[derive(Default, Clone, Copy)]
pub(crate) struct NameHasher(u64);

impl std::hash::Hasher for NameHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut hash = if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        };
        for byte in bytes {
            hash ^= *byte as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = hash;
    }
}

pub(crate) type NameMap<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<NameHasher>>;

/// Frames up to this many names are searched linearly (no hashing, no table). Larger frames build a name index: a linear
/// search over a long frame cost about twice as much per lookup (measured: a 120-name loop body was 2.1x slower than the
/// hash-map frame it replaced, and the linear search only helped frames of a few names).
const FRAME_INDEX_THRESHOLD: usize = 16;

/// The variables of one frame, in definition order. Only the first `live` entries of `vars` belong to the frame; the
/// rest are stale slots left by `truncate_to`, kept so that a loop body that defines the same names on every iteration
/// does not allocate again. `index` maps a name to a position; an entry is trusted only if that position is live and
/// holds that name, so stale entries never answer a lookup. The debugger sorts the names it reports, so order is not
/// observable.
struct Frame {
    vars: Vec<(Name, Value)>,
    live: usize,
    index: Option<HashMap<String, usize>>,
    parent: Option<Env>,
}

impl Frame {
    fn new(parent: Option<Env>) -> Self {
        Frame {
            vars: Vec::new(),
            live: 0,
            index: None,
            parent,
        }
    }

    fn live_vars(&self) -> &[(Name, Value)] {
        &self.vars[..self.live]
    }

    fn position(&self, name: &str) -> Option<usize> {
        match &self.index {
            Some(index) => index
                .get(name)
                .copied()
                .filter(|&p| p < self.live && self.vars[p].0 == name),
            None => self.vars[..self.live].iter().position(|(n, _)| n == name),
        }
    }

    /// Adds a name that is not in the frame. A stale slot is reused in place, so its name is rewritten without a new
    /// allocation when the buffer is large enough.
    fn push(&mut self, name: &str, value: Value) {
        let position = self.live;
        if position < self.vars.len() {
            let slot = &mut self.vars[position];
            if slot.0 != name {
                slot.0 = Name::of(name);
            }
            slot.1 = value;
        } else {
            self.vars.push((Name::of(name), value));
        }
        self.live += 1;
        if let Some(index) = &mut self.index {
            match index.get_mut(name) {
                Some(entry) => *entry = position,
                None => {
                    index.insert(name.to_string(), position);
                }
            }
        } else if self.live > FRAME_INDEX_THRESHOLD {
            self.index = Some(
                self.vars[..self.live]
                    .iter()
                    .enumerate()
                    .map(|(position, (n, _))| (n.to_string(), position))
                    .collect(),
            );
        }
    }

    /// Makes the frame hold only its first `len` variables, as a fresh frame would at that point.
    fn truncate_to(&mut self, len: usize) {
        // The values go out of scope now, not when the slot is reused, so a weak reference to one sees it die.
        for slot in self.vars.iter_mut().take(self.live).skip(len) {
            slot.1 = Value::Void;
        }
        self.live = self.live.min(len);
    }
}

/// Finished call frames kept for reuse; deeper recursion than this allocates as before.
const FRAME_POOL_LIMIT: usize = 256;

#[derive(Clone)]
pub struct Env(Rc<RefCell<Frame>>);

impl Env {
    fn root() -> Self {
        Env(Rc::new(RefCell::new(Frame::new(None))))
    }

    /// Empties a finished call's frame for the next call, keeping its buffers. Returns false, and leaves it alone,
    /// when something else (a closure) still refers to it.
    fn reset_if_unshared(&self) -> bool {
        if Rc::strong_count(&self.0) != 1 {
            return false;
        }
        let mut frame = self.0.borrow_mut();
        for slot in &mut frame.vars {
            slot.1 = Value::Void;
        }
        frame.live = 0;
        frame.index = None;
        frame.parent = None;
        true
    }

    fn child(&self) -> Self {
        Env(Rc::new(RefCell::new(Frame::new(Some(self.clone())))))
    }

    fn define(&self, name: &str, value: Value) {
        let mut frame = self.0.borrow_mut();
        match frame.position(name) {
            Some(position) => frame.vars[position].1 = value,
            None => frame.push(name, value),
        }
    }

    fn get(&self, name: &str) -> Option<Value> {
        let found = {
            let frame = self.0.borrow();
            frame
                .position(name)
                .map(|position| frame.vars[position].1.clone())
        };
        if found.is_some() {
            return found;
        }
        self.0.borrow().parent.as_ref().and_then(|p| p.get(name))
    }

    /// Reasigna 'name' en el frame donde ya existe (subiendo por los padres);
    /// si no existe en ninguno, lo define en el frame actual (nuevo binding
    /// inmutable implícito, documento 01 §1.1 / documento 10 §5.1).
    fn assign(&self, name: &str, value: Value) {
        let parent = {
            let mut frame = self.0.borrow_mut();
            if let Some(position) = frame.position(name) {
                frame.vars[position].1 = value;
                return;
            }
            frame.parent.clone()
        };
        match parent {
            Some(p) if p.contains(name) => p.assign(name, value),
            _ => self.define(name, value),
        }
    }

    fn contains(&self, name: &str) -> bool {
        self.0.borrow().position(name).is_some()
            || self
                .0
                .borrow()
                .parent
                .as_ref()
                .is_some_and(|p| p.contains(name))
    }
}

/// One entry in the call stack the debugger reports through
/// `stackTrace`/`scopes`/`variables`. Pushed and popped only at real function
/// call boundaries (`call_user_function*`, closure calls); a nested block
/// (`if`/`while`/`for`/`match`/`spawn`) just updates `current_env`/`line` on
/// the frame that is already on top, since none of those introduce a new
/// logical stack frame.
#[derive(Clone)]
struct CallFrame {
    /// The function this frame runs. Shared, so a call records it without copying its name or file.
    decl: Rc<FunctionDecl>,
    line: usize,
    /// The environment `call_user_function` created for this call (holding
    /// its parameters). `variables` walks from `current_env` up to and
    /// including this one, then stops — showing only this frame's locals,
    /// not whatever lexically encloses it.
    base_env: Env,
    current_env: Env,
}

#[derive(PartialEq)]
enum StepMode {
    None,
    Into,
    /// Also covers step-out: both just mean "run until the call stack is at
    /// or shallower than `step_depth`", they only differ in what `step_depth`
    /// was set to when the request came in.
    UntilDepth,
}

/// Debug Adapter Protocol session state, owned by the `Interpreter` while a
/// program runs under `ostrinc --dap` (see `dap.rs`). Reading/writing this
/// struct's transport happens entirely within `interpreter/mod.rs` because
/// answering `stackTrace`/`variables`/`evaluate` needs direct access to the
/// interpreter's live state at the exact moment execution is paused — there
/// is no separate thread or coroutine involved, pausing just means "block on
/// a read from stdin instead of returning", using the interpreter's own
/// existing call stack as the only stack that matters.
pub struct Debugger {
    reader: Box<dyn BufRead>,
    writer: Box<dyn Write>,
    breakpoints: HashMap<String, HashSet<usize>>,
    seq: i64,
    pending_entry_stop: bool,
    step: StepMode,
    step_depth: usize,
}

impl Debugger {
    pub fn new(
        reader: Box<dyn BufRead>,
        writer: Box<dyn Write>,
        breakpoints: HashMap<String, HashSet<usize>>,
        stop_on_entry: bool,
    ) -> Self {
        Debugger {
            reader,
            writer,
            breakpoints,
            seq: 0,
            pending_entry_stop: stop_on_entry,
            step: StepMode::None,
            step_depth: 0,
        }
    }

    pub fn set_breakpoints(&mut self, file: String, lines: HashSet<usize>) {
        self.breakpoints.insert(file, lines);
    }

    fn next_seq(&mut self) -> i64 {
        self.seq += 1;
        self.seq
    }

    pub fn send_event(&mut self, event: &str, body: JsonValue) {
        let seq = self.next_seq();
        let _ = protocol::write_message(
            &mut *self.writer,
            &json!({ "seq": seq, "type": "event", "event": event, "body": body }),
        );
    }

    pub fn send_output(&mut self, text: &str) {
        self.send_event("output", json!({ "category": "stdout", "output": text }));
    }

    fn send_response(&mut self, request_seq: i64, command: &str, body: JsonValue) {
        let seq = self.next_seq();
        let _ = protocol::write_message(
            &mut *self.writer,
            &json!({
                "seq": seq, "type": "response", "request_seq": request_seq,
                "success": true, "command": command, "body": body
            }),
        );
    }
}

fn dap_scopes(arguments: &JsonValue) -> JsonValue {
    let frame_id = arguments
        .get("frameId")
        .and_then(JsonValue::as_i64)
        .unwrap_or(0);
    json!({ "scopes": [{ "name": "Locals", "variablesReference": frame_id + 1, "expensive": false }] })
}

fn dap_set_breakpoints(dbg: &mut Debugger, arguments: &JsonValue) -> JsonValue {
    let path = arguments
        .get("source")
        .and_then(|source| source.get("path"))
        .and_then(JsonValue::as_str)
        .map(|path| {
            std::fs::canonicalize(path)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| path.to_string())
        })
        .unwrap_or_default();
    let requested = arguments
        .get("breakpoints")
        .and_then(JsonValue::as_array)
        .cloned()
        .unwrap_or_default();
    let lines: HashSet<usize> = requested
        .iter()
        .filter_map(|entry| entry.get("line").and_then(JsonValue::as_u64))
        .map(|line| line as usize)
        .collect();
    dbg.set_breakpoints(path, lines);
    let verified: Vec<JsonValue> = requested
        .iter()
        .map(|entry| json!({ "verified": true, "line": entry.get("line").cloned().unwrap_or(JsonValue::Null) }))
        .collect();
    json!({ "breakpoints": verified })
}

type ClosureParts = (Rc<Vec<String>>, Rc<Block>, Rc<FunctionDecl>);

pub struct Interpreter {
    functions: NameMap<String, Rc<FunctionDecl>>,
    records: NameMap<String, Rc<RecordDecl>>,
    enums: NameMap<String, Rc<EnumDecl>>,
    variant_to_enum: NameMap<String, String>,
    impls: NameMap<String, Vec<RuntimeImpl>>,
    /// The type that each method written in an `impl` belongs to, by the address of the method; `None` for a generic one.
    owners: HashMap<usize, Option<String>, fast::PointerHash>,
    /// Whether a type of the program has its own `to_string`.
    own_text: bool,
    /// The methods that each trait implements itself, made once: the register machine knows a loop by its address.
    default_methods: HashMap<String, Vec<Rc<FunctionDecl>>>,
    derives: HashMap<String, Vec<String>>,
    runtime_record_type_args: HashMap<usize, Vec<Type>>,
    /// Names of records/enums whose representation contains mutable state.
    /// Immutable records are copy/share-safe when sent through a channel.
    movable_types: HashSet<String>,
    moved: HashMap<usize, Weak<RefCell<Vec<(Name, Value)>>>>,
    moved_sweep_at: usize,
    call_stack: Vec<CallFrame>,
    /// Frames of finished calls, reused so that a call does not allocate its scope again.
    frame_pool: Vec<Env>,
    debugger: Option<Debugger>,
    terminated: bool,
    /// Cooperative tasks created by `spawn`. The interpreter owns the queue;
    /// a Task value is only a handle to one of these states. This keeps the
    /// interpreter deterministic while giving `spawn` real deferred
    /// semantics before the native thread backend is introduced.
    /// The tasks that have not ended, by age.
    tasks: BTreeMap<u64, Rc<RefCell<TaskState>>>,
    /// Those that may be able to go on.
    ready_tasks: BTreeSet<u64>,
    next_task: u64,
    /// Cooperative tasks currently executing. Nested progress from
    /// `yield()` temporarily pushes another task and restores the parent.
    active_tasks: Vec<Rc<RefCell<TaskState>>>,
    /// Structured scope groups active in the currently executing task.
    /// `run_task` saves and restores this stack when cooperative `yield()`
    /// enters another task.
    scope_groups: Vec<Rc<RefCell<TaskGroup>>>,
    /// How the running task pauses, and stacks of tasks that ended, for the next ones.
    fibers: tasks::Fibers,
    /// Integer literals the checker typed as fixed-width (see `TypedProgram::literal_kinds`).
    literal_kinds: HashMap<crate::typeck::ExprKey, LitKind>,
    /// What each `xs.sum()` gives for an empty list, unless it is the `Int` 0.
    sum_kinds: HashMap<crate::typeck::ExprKey, SumKind>,
    /// Runs the numeric functions and loops of the program.
    fast: fast::Engine,
    /// True while the code running belongs to a declared function, whose syntax tree lives as long as the program.
    /// The bodies of closures and tasks are copies that can disappear, so their loops are not remembered.
    in_declared_body: bool,
    /// Closures evaluated before, by the address of their body, with the function that keeps that address valid.
    closures: HashMap<usize, ClosureParts, fast::PointerHash>,
}

/// The method that a type with these implementations has: its own first, then one that a trait gives by default.
fn find_method(
    implementations: &[RuntimeImpl],
    default_methods: &HashMap<String, Vec<Rc<FunctionDecl>>>,
    type_args: &[Type],
    method: &str,
) -> Option<Rc<FunctionDecl>> {
    let applies = |implementation: &RuntimeImpl| {
        implementation.of_built_in || applied_type_args_match(type_args, implementation)
    };
    for implementation in implementations {
        if !applies(implementation) {
            continue;
        }
        if let Some(explicit) = implementation.methods.iter().find(|f| f.name == method) {
            return Some(explicit.clone());
        }
    }
    for implementation in implementations {
        if !applies(implementation) {
            continue;
        }
        let Some(trait_name) = &implementation.trait_name else {
            continue;
        };
        let default = default_methods
            .get(trait_name)
            .and_then(|methods| methods.iter().find(|f| f.name == method));
        if let Some(default) = default {
            return Some(Rc::clone(default));
        }
    }
    None
}

fn default_methods_of(trait_decl: &TraitDecl) -> Vec<Rc<FunctionDecl>> {
    trait_decl
        .methods
        .iter()
        .filter_map(|method| {
            Some(Rc::new(FunctionDecl {
                name: method.name.clone(),
                is_pub: false,
                generics: method.generics.clone(),
                params: method.params.clone(),
                return_type: method.return_type.clone(),
                body: method.default_body.clone()?,
                span: Span::default(),
                source_file: None,
            }))
        })
        .collect()
}

impl Interpreter {
    /// Supplies the checker's fixed-width literal choices.
    pub fn with_literal_kinds(mut self, kinds: HashMap<crate::typeck::ExprKey, LitKind>) -> Self {
        for (key, kind) in kinds {
            match kind {
                LitKind::EmptySum(kind) => {
                    self.sum_kinds.insert(key, kind);
                }
                _ => {
                    self.literal_kinds.insert(key, kind);
                }
            }
        }
        self
    }

    pub fn new(items: &[Item]) -> Self {
        let mut functions = NameMap::default();
        let mut records = NameMap::default();
        let mut enums = NameMap::default();
        let mut variant_to_enum = NameMap::default();
        let mut impls: NameMap<String, Vec<RuntimeImpl>> = NameMap::default();
        let mut default_methods = HashMap::new();
        let mut owners: HashMap<usize, Option<String>, fast::PointerHash> = HashMap::default();
        let mut derives: HashMap<String, Vec<String>> = HashMap::new();
        for item in items {
            match item {
                Item::Function(f) => {
                    functions.insert(f.name.clone(), Rc::new(f.clone()));
                }
                Item::Record(r) => {
                    derives.insert(r.name.clone(), r.derives.clone());
                    records.insert(r.name.clone(), Rc::new(r.clone()));
                }
                Item::Enum(e) => {
                    for v in &e.variants {
                        variant_to_enum.insert(v.name.clone(), e.name.clone());
                    }
                    derives.insert(e.name.clone(), e.derives.clone());
                    enums.insert(e.name.clone(), Rc::new(e.clone()));
                }
                Item::Impl(im) => {
                    let methods: Vec<Rc<FunctionDecl>> = im
                        .methods
                        .iter()
                        .map(|method| Rc::new(method.clone()))
                        .collect();
                    let plain = im.generics.is_empty() && im.type_args.is_empty();
                    for method in &methods {
                        let owner = plain.then(|| im.type_name.clone());
                        owners.insert(Rc::as_ptr(method) as usize, owner);
                    }
                    let entry = impls.entry(im.type_name.clone()).or_default();
                    entry.push(RuntimeImpl {
                        generics: im.generics.clone(),
                        trait_name: im.trait_name.clone(),
                        type_args: im.type_args.clone(),
                        methods,
                        of_built_in: matches!(
                            im.type_name.as_str(),
                            "List" | "Map" | "Set" | "Option" | "Result"
                        ),
                    });
                }
                // Los 'import' ya se resolvieron y desazucararon al fusionar
                // los módulos (compiler/src/modules.rs) antes de llegar aquí.
                Item::Import(_) => {}
                // Se conservan para que find_method pueda ejecutar cuerpos por
                // defecto cuando un impl no proporciona una sobrescritura.
                Item::Trait(trait_decl) => {
                    default_methods.insert(trait_decl.name.clone(), default_methods_of(trait_decl));
                }
            }
        }
        // Option/Result son parte del núcleo del lenguaje (documento 04) y no
        // necesitan que el programa los declare — se registran aquí como si
        // fueran de la stdlib, salvo que el propio programa ya los redefina.
        for (variant, owner) in [
            ("Some", "Option"),
            ("None", "Option"),
            ("Ok", "Result"),
            ("Err", "Result"),
            ("Less", "Ordering"),
            ("Equal", "Ordering"),
            ("Greater", "Ordering"),
        ] {
            variant_to_enum
                .entry(variant.to_string())
                .or_insert_with(|| owner.to_string());
        }
        let movable_types = crate::ownership::movable_types(items);
        let own_text = items.iter().any(|item| match item {
            Item::Impl(im) => im.methods.iter().any(|method| method.name == "to_string"),
            Item::Trait(t) => t.methods.iter().any(|method| method.name == "to_string"),
            _ => false,
        });
        Interpreter {
            own_text,
            functions,
            records,
            enums,
            variant_to_enum,
            impls,
            owners,
            default_methods,
            derives,
            runtime_record_type_args: HashMap::new(),
            movable_types,
            moved: HashMap::new(),
            moved_sweep_at: 256,
            call_stack: Vec::new(),
            frame_pool: Vec::new(),
            debugger: None,
            literal_kinds: HashMap::new(),
            sum_kinds: HashMap::new(),
            fast: fast::Engine::default(),
            in_declared_body: false,
            closures: HashMap::default(),
            terminated: false,
            tasks: BTreeMap::new(),
            ready_tasks: BTreeSet::new(),
            next_task: 0,
            active_tasks: Vec::new(),
            scope_groups: Vec::new(),
            fibers: tasks::Fibers::default(),
        }
    }

    /// Attaches a debugger before `run_main` executes; every statement
    /// boundary will now check breakpoints/step state and, when this
    /// program's own `print()` runs, its output is relayed as a DAP `output`
    /// event instead of going straight to the real stdout (see `dap.rs`).
    pub fn attach_debugger(&mut self, debugger: Debugger) {
        self.debugger = Some(debugger);
    }

    /// Reclaims the debugger transport after `run_main` returns, so the
    /// caller (`dap.rs`) can send the final `exited`/`terminated` events over
    /// the same stdio stream. `None` only when a pause loop's stdin read
    /// failed outright (client vanished without a clean `disconnect`).
    pub fn take_debugger(&mut self) -> Option<Debugger> {
        self.debugger.take()
    }

    fn task_error(error: RuntimeError) -> String {
        match error {
            RuntimeError::Error(message) => message,
            RuntimeError::Return(_) => {
                "task returned through an invalid control-flow path".to_string()
            }
            RuntimeError::Break(_) => "task escaped with break".to_string(),
            RuntimeError::Continue => "task escaped with continue".to_string(),
            RuntimeError::TaskCancelled => "task was cancelled".to_string(),
            RuntimeError::Terminated => "task was terminated by the debugger".to_string(),
        }
    }

    fn has_derive(&self, type_name: &str, trait_name: &str) -> bool {
        self.derives
            .get(type_name)
            .is_some_and(|d| d.iter().any(|t| t == trait_name))
    }

    fn hash_value(&self, value: &Value) -> Option<u64> {
        match value {
            Value::List(state) => {
                let mut hash = stable_hash_string("List");
                let items = state.borrow().clone();
                for item in &items {
                    hash = stable_hash_combine(hash, self.hash_value(item)?);
                }
                Some(hash)
            }
            Value::Map(state) => {
                let entries = state.borrow().entries.clone();
                let mut sum = 0u64;
                for (key, value) in &entries {
                    let entry = stable_hash_combine(self.hash_value(key)?, self.hash_value(value)?);
                    sum = sum.wrapping_add(entry.rotate_left(17));
                }
                Some(stable_hash_combine(
                    stable_hash_string("Map"),
                    stable_hash_u64(sum ^ entries.len() as u64),
                ))
            }
            Value::Set(state) => {
                let entries = state.borrow().entries.clone();
                let mut sum = 0u64;
                for item in &entries {
                    sum = sum.wrapping_add(self.hash_value(item)?.rotate_left(17));
                }
                Some(stable_hash_combine(
                    stable_hash_string("Set"),
                    stable_hash_u64(sum ^ entries.len() as u64),
                ))
            }
            Value::Record(type_name, data) if self.has_derive(type_name, "Hash") => {
                let declaration = self.records.get(type_name.as_str())?;
                let mut hash = stable_hash_string(&format!("Record::{type_name}"));
                let fields = data.borrow();
                for field in &declaration.fields {
                    let value = fields_get(&fields, &field.name)?;
                    hash = stable_hash_combine(hash, self.hash_value(value)?);
                }
                Some(hash)
            }
            Value::EnumInstance(type_name, variant, fields, _)
                if type_name == "Option" || type_name == "Result" =>
            {
                let tag = stable_hash_string(&format!("{type_name}::{variant}"));
                if let Some(inner) = fields.get("0") {
                    Some(stable_hash_combine(tag, self.hash_value(inner)?))
                } else {
                    Some(tag)
                }
            }
            Value::EnumInstance(type_name, variant_name, fields, _)
                if self.has_derive(type_name, "Hash") =>
            {
                let declaration = self.enums.get(type_name.as_str())?;
                let variant = declaration
                    .variants
                    .iter()
                    .find(|candidate| *variant_name == candidate.name)?;
                let mut hash = stable_hash_string(&format!("Enum::{type_name}::{variant_name}"));
                for (index, field) in variant.fields.iter().enumerate() {
                    let key = field.name.clone().unwrap_or_else(|| index.to_string());
                    hash = stable_hash_combine(hash, self.hash_value(fields.get(&key)?)?);
                }
                Some(hash)
            }
            _ => stable_hash_value(value),
        }
    }

    fn current_task_group(&self) -> Option<Rc<RefCell<TaskGroup>>> {
        self.scope_groups.last().cloned().or_else(|| {
            self.active_tasks
                .last()
                .and_then(|task| task.borrow().group.clone())
        })
    }

    fn cancel_task_group(&mut self, group: &Rc<RefCell<TaskGroup>>) {
        group.borrow_mut().cancel_requested = true;
        let members: Vec<u64> = group.borrow().members.iter().copied().collect();
        for ordinal in members {
            if let Some(task) = self.tasks.get(&ordinal).cloned() {
                self.cancel_task(&task);
            }
        }
    }

    /// Cancels a task and the tasks of its scopes. False when it had ended.
    fn cancel_task(&mut self, task: &Rc<RefCell<TaskState>>) -> bool {
        let status = task.borrow().status;
        match status {
            TaskStatus::Pending => {
                {
                    let mut state = task.borrow_mut();
                    state.status = TaskStatus::Cancelled;
                    state.result = Some(Err("task was cancelled".to_string()));
                }
                self.forget_task(task);
                true
            }
            TaskStatus::Running => {
                let groups = {
                    let mut state = task.borrow_mut();
                    state.cancel_requested = true;
                    state.active_scope_groups.clone()
                };
                let ordinal = task.borrow().ordinal;
                self.make_ready(ordinal);
                for group in groups {
                    self.cancel_task_group(&group);
                }
                true
            }
            TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled => false,
        }
    }

    /// Hashes values for collection indexes only when the equality contract
    /// is known to match. Built-in collections and sum types use their
    /// structural equality; user types require both derives and no custom
    /// `equals` method, otherwise lookup safely falls back to a linear scan.
    fn index_hash(&self, value: &Value) -> Option<u64> {
        match value {
            Value::List(state) => {
                let mut hash = stable_hash_string("List");
                for item in &state.borrow().clone() {
                    hash = stable_hash_combine(hash, self.index_hash(item)?);
                }
                Some(hash)
            }
            Value::Map(state) => {
                let entries = state.borrow().entries.clone();
                let mut sum = 0u64;
                for (key, value) in &entries {
                    let entry = stable_hash_combine(self.index_hash(key)?, self.index_hash(value)?);
                    sum = sum.wrapping_add(entry.rotate_left(17));
                }
                Some(stable_hash_combine(
                    stable_hash_string("Map"),
                    stable_hash_u64(sum ^ entries.len() as u64),
                ))
            }
            Value::Set(state) => {
                let entries = state.borrow().entries.clone();
                let mut sum = 0u64;
                for item in &entries {
                    sum = sum.wrapping_add(self.index_hash(item)?.rotate_left(17));
                }
                Some(stable_hash_combine(
                    stable_hash_string("Set"),
                    stable_hash_u64(sum ^ entries.len() as u64),
                ))
            }
            Value::EnumInstance(type_name, variant, fields, _)
                if type_name == "Option" || type_name == "Result" =>
            {
                let tag = stable_hash_string(&format!("{type_name}::{variant}"));
                if let Some(inner) = fields.get("0") {
                    Some(stable_hash_combine(tag, self.index_hash(inner)?))
                } else {
                    Some(tag)
                }
            }
            Value::Record(type_name, data)
                if self.has_derive(type_name, "Hash")
                    && self.has_derive(type_name, "Eq")
                    && self.find_method_for_value(value, "equals").is_none() =>
            {
                let declaration = self.records.get(type_name.as_str())?;
                let mut hash = stable_hash_string(&format!("Record::{type_name}"));
                let fields = data.borrow();
                for field in &declaration.fields {
                    let value = fields_get(&fields, &field.name)?;
                    hash = stable_hash_combine(hash, self.index_hash(value)?);
                }
                Some(hash)
            }
            Value::EnumInstance(type_name, variant_name, fields, _)
                if self.has_derive(type_name, "Hash")
                    && self.has_derive(type_name, "Eq")
                    && self.find_method_for_value(value, "equals").is_none() =>
            {
                let declaration = self.enums.get(type_name.as_str())?;
                let variant = declaration
                    .variants
                    .iter()
                    .find(|candidate| *variant_name == candidate.name)?;
                let mut hash = stable_hash_string(&format!("Enum::{type_name}::{variant_name}"));
                for (index, field) in variant.fields.iter().enumerate() {
                    let key = field.name.clone().unwrap_or_else(|| index.to_string());
                    hash = stable_hash_combine(hash, self.index_hash(fields.get(&key)?)?);
                }
                Some(hash)
            }
            _ => stable_hash_value(value),
        }
    }

    fn reindex_map(&self, state: &Rc<RefCell<MapState>>) {
        state
            .borrow_mut()
            .rebuild_index_with(|value| self.index_hash(value));
    }

    fn reindex_set(&self, state: &Rc<RefCell<SetState>>) {
        state
            .borrow_mut()
            .rebuild_index_with(|value| self.index_hash(value));
    }

    /// Genera 'equals' campo por campo, en el orden de declaración del
    /// 'record' (documento 12, §2.1: 'derive(Eq)') — para 'enum', compara
    /// primero la variante y luego sus campos.
    fn derived_equals(&mut self, lv: &Value, rv: &Value, env: &Env) -> Result<bool, RuntimeError> {
        match (lv, rv) {
            (Value::Record(tn1, d1), Value::Record(tn2, d2)) if tn1 == tn2 => {
                let Some(decl) = self.records.get(tn1.as_str()).cloned() else {
                    return Ok(false);
                };
                for field in &decl.fields {
                    let a = fields_get(&d1.borrow(), &field.name).cloned();
                    let b = fields_get(&d2.borrow(), &field.name).cloned();
                    match (a, b) {
                        (Some(a), Some(b)) => {
                            if !truthy(&self.eval_binary(BinOp::Eq, a, b, env)?) {
                                return Ok(false);
                            }
                        }
                        _ => return Ok(false),
                    }
                }
                Ok(true)
            }
            (Value::EnumInstance(tn1, v1, f1, _), Value::EnumInstance(tn2, v2, f2, _))
                if tn1 == tn2 =>
            {
                if v1 != v2 {
                    return Ok(false);
                }
                for (k, a) in f1.iter() {
                    let Some(b) = f2.get(k) else { return Ok(false) };
                    if !truthy(&self.eval_binary(BinOp::Eq, a.clone(), b.clone(), env)?) {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Structural equality for the collection and sum types supplied by the
    /// language core. Records/enums still use `derive(Eq)` or an explicit
    /// `equals` method; these built-ins have a stable value semantics even
    /// though their storage is reference counted internally.
    fn structural_equals(
        &mut self,
        lv: &Value,
        rv: &Value,
        env: &Env,
    ) -> Result<bool, RuntimeError> {
        match (lv, rv) {
            (Value::List(left), Value::List(right)) => {
                let left = left.borrow().clone();
                let right = right.borrow().clone();
                if left.len() != right.len() {
                    return Ok(false);
                }
                for (a, b) in left.into_iter().zip(right) {
                    if !truthy(&self.eval_binary(BinOp::Eq, a, b, env)?) {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (Value::Map(left), Value::Map(right)) => {
                let left = left.borrow().clone();
                let right = right.borrow().clone();
                if left.len() != right.len() {
                    return Ok(false);
                }
                for (key, value) in left {
                    let mut found = false;
                    for (other_key, other_value) in right.entries.iter() {
                        if truthy(&self.eval_binary(
                            BinOp::Eq,
                            key.clone(),
                            other_key.clone(),
                            env,
                        )?) {
                            if !truthy(&self.eval_binary(
                                BinOp::Eq,
                                value.clone(),
                                other_value.clone(),
                                env,
                            )?) {
                                return Ok(false);
                            }
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (Value::Set(left), Value::Set(right)) => {
                let left = left.borrow().clone();
                let right = right.borrow().clone();
                if left.len() != right.len() {
                    return Ok(false);
                }
                for value in left {
                    let mut found = false;
                    for other in right.entries.iter() {
                        if truthy(&self.eval_binary(
                            BinOp::Eq,
                            value.clone(),
                            other.clone(),
                            env,
                        )?) {
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (
                Value::EnumInstance(left_type, left_variant, left_fields, _),
                Value::EnumInstance(right_type, right_variant, right_fields, _),
            ) if left_type == right_type && matches!(left_type.as_str(), "Option" | "Result") => {
                if left_variant != right_variant {
                    return Ok(false);
                }
                match (left_fields.get("0"), right_fields.get("0")) {
                    (Some(a), Some(b)) => Ok(truthy(&self.eval_binary(
                        BinOp::Eq,
                        a.clone(),
                        b.clone(),
                        env,
                    )?)),
                    (None, None) => Ok(true),
                    _ => Ok(false),
                }
            }
            _ => Ok(false),
        }
    }

    fn map_find(
        &mut self,
        state: &Rc<RefCell<MapState>>,
        key: &Value,
        env: &Env,
    ) -> Result<Option<usize>, RuntimeError> {
        if state.borrow().refresh_before_lookup {
            self.reindex_map(state);
        }
        let candidates = state
            .borrow()
            .candidates_with_hash(self.index_hash(key), hash_is_exact(key));
        for index in candidates {
            let existing = state.borrow().entries[index].0.clone();
            if truthy(&self.eval_binary(BinOp::Eq, existing, key.clone(), env)?) {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    fn set_find(
        &mut self,
        state: &Rc<RefCell<SetState>>,
        value: &Value,
        env: &Env,
    ) -> Result<Option<usize>, RuntimeError> {
        if state.borrow().refresh_before_lookup {
            self.reindex_set(state);
        }
        let candidates = state
            .borrow()
            .candidates_with_hash(self.index_hash(value), hash_is_exact(value));
        for index in candidates {
            let existing = state.borrow().entries[index].clone();
            if truthy(&self.eval_binary(BinOp::Eq, existing, value.clone(), env)?) {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    /// Genera 'compare' para 'record' con 'derive(Ord)': orden lexicográfico
    /// por campo, en el orden de declaración (documento 12, §2.2). Los
    /// 'enum' con 'derive(Ord)' distintos de 'Ordering' no están cubiertos
    /// todavía (necesitarían el orden de declaración de variantes).
    fn compare_values(&mut self, a: &Value, b: &Value, env: &Env) -> Result<i32, RuntimeError> {
        if matches!(a, Value::Record(..) | Value::EnumInstance(..)) {
            let type_name = value_type_name(a);
            if let Some(f) = self.find_method_for_value(a, "compare") {
                let ordering =
                    self.call_user_function(&f, vec![a.clone(), b.clone()], env.clone())?;
                return Ok(ordering_to_i32(&ordering));
            }
            if self.has_derive(&type_name, "Ord") {
                if let (Value::Record(tn, d1), Value::Record(_, d2)) = (a, b) {
                    let Some(decl) = self.records.get(tn.as_str()).cloned() else {
                        return Err(RuntimeError::Error(format!(
                            "'{type_name}' has no field declaration to compare"
                        )));
                    };
                    for field in &decl.fields {
                        let fa = fields_get(&d1.borrow(), &field.name).cloned();
                        let fb = fields_get(&d2.borrow(), &field.name).cloned();
                        if let (Some(fa), Some(fb)) = (fa, fb) {
                            let c = self.compare_values(&fa, &fb, env)?;
                            if c != 0 {
                                return Ok(c);
                            }
                        }
                    }
                    return Ok(0);
                }
            }
            return Err(RuntimeError::Error(format!(
                "'{type_name}' does not implement 'Ord'"
            )));
        }
        compare(a, b)
    }

    /// Puntero identidad de un Record, usado para el seguimiento de "movido"
    /// tras enviarlo por un canal (documento 09, §2.1 — error E1101). Es la
    /// única forma de seguimiento de propiedad de todo el lenguaje, y solo
    /// aplica a valores con campos 'mut' (los únicos con identidad real,
    /// documento 11).
    fn record_ptr(v: &Value) -> Option<usize> {
        match v {
            Value::Record(_, data) => Some(Rc::as_ptr(data) as usize),
            _ => None,
        }
    }

    /// Despacha un operador binario a través de 'impl Trait for Type' cuando
    /// el operando izquierdo es un tipo definido por el usuario (documento 03,
    /// §4: los operadores no son un caso especial, se habilitan implementando
    /// el trait estándar correspondiente). Los tipos incorporados (Int, Float,
    /// Quantity, String, Bool) siguen resolviéndose por la vía rápida existente.
    fn eval_binary(&mut self, op: BinOp, lv: Value, rv: Value, env: &Env) -> EvalResult {
        // `2.0 * x` with a user type on the right: the reflected method (`rmul`, `radd`, …) of that type.
        if matches!(rv, Value::Record(..) | Value::EnumInstance(..))
            && !matches!(lv, Value::Record(..) | Value::EnumInstance(..))
        {
            if let Some(method) = operator_method_name(op)
                .filter(|_| op != BinOp::Eq)
                .map(|m| format!("r{m}"))
            {
                if let Some(f) = self.find_method_for_value(&rv, &method) {
                    return self.call_user_function(&f, vec![rv, lv], env.clone());
                }
            }
        }
        if matches!(lv, Value::List(..) | Value::Map(..) | Value::Set(..))
            || matches!(rv, Value::List(..) | Value::Map(..) | Value::Set(..))
            || matches!((&lv, &rv), (Value::EnumInstance(a, ..), Value::EnumInstance(b, ..)) if a == "Option" && b == "Option" || a == "Result" && b == "Result")
        {
            return match op {
                BinOp::Eq => Ok(Value::Bool(self.structural_equals(&lv, &rv, env)?)),
                BinOp::NotEq => Ok(Value::Bool(!self.structural_equals(&lv, &rv, env)?)),
                _ => Err(RuntimeError::Error(
                    "only '==' and '!=' are defined for collections, Option and Result".to_string(),
                )),
            };
        }
        if matches!(lv, Value::Record(..) | Value::EnumInstance(..)) {
            let type_name = value_type_name(&lv);
            if let Some(method) = operator_method_name(op) {
                if let Some(f) = self.find_method_for_value(&lv, method) {
                    return self.call_user_function(&f, vec![lv, rv], env.clone());
                }
                if op == BinOp::Eq && self.has_derive(&type_name, "Eq") {
                    return Ok(Value::Bool(self.derived_equals(&lv, &rv, env)?));
                }
            }
            if matches!(op, BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq) {
                if let Some(f) = self.find_method_for_value(&lv, "compare") {
                    let ordering = self.call_user_function(&f, vec![lv, rv], env.clone())?;
                    return ordering_matches(op, &ordering).map(Value::Bool);
                }
                if self.has_derive(&type_name, "Ord") {
                    let c = self.compare_values(&lv, &rv, env)?;
                    return Ok(Value::Bool(match op {
                        BinOp::Lt => c < 0,
                        BinOp::Gt => c > 0,
                        BinOp::LtEq => c <= 0,
                        BinOp::GtEq => c >= 0,
                        _ => unreachable!(),
                    }));
                }
            }
            if op == BinOp::NotEq {
                if let Some(f) = self.find_method_for_value(&lv, "equals") {
                    let eq = self.call_user_function(&f, vec![lv, rv], env.clone())?;
                    return Ok(Value::Bool(!truthy(&eq)));
                }
                if self.has_derive(&type_name, "Eq") {
                    return Ok(Value::Bool(!self.derived_equals(&lv, &rv, env)?));
                }
            }
            return Err(RuntimeError::Error(format!(
                "'{type_name}' does not implement the trait needed for this operator"
            )));
        }
        eval_binary_builtin(op, lv, rv)
    }

    fn call_callable(&mut self, f: Value, args: Vec<Value>, _env: &Env) -> EvalResult {
        match f {
            Value::Closure(params, body, captured) => {
                let call_env = captured.child();
                for (p, a) in params.iter().zip(args.into_iter()) {
                    call_env.define(p, a);
                }
                match self.eval_detached_body(&body, &call_env) {
                    Ok(v) => Ok(v),
                    Err(RuntimeError::Return(v)) => Ok(v),
                    other => other,
                }
            }
            other => Err(RuntimeError::Error(format!("'{other}' is not callable"))),
        }
    }

    fn call_method_on_value(
        &mut self,
        receiver: Value,
        method: &str,
        args: Vec<Value>,
        env: &Env,
    ) -> EvalResult {
        let type_name = value_type_name(&receiver);
        let Some(f) = self
            .find_method_for_value(&receiver, method)
            .or_else(|| self.built_in_method(&receiver, method))
        else {
            return Err(RuntimeError::Error(format!(
                "no method '{method}' for type '{type_name}'"
            )));
        };
        let mut values = vec![receiver];
        values.extend(args);
        self.call_user_function(&f, values, env.clone())
    }

    /// The text of a value, as `to_string`, `print` and `${}` give it.
    fn text_of(&mut self, value: &Value, env: &Env) -> Result<String, RuntimeError> {
        if !self.own_text {
            return Ok(value.to_string());
        }
        let mut text = String::new();
        let mut own = Own {
            interpreter: self,
            env,
            error: None,
        };
        let written = own.write(&mut text, value);
        match (written, own.error) {
            (Err(_), Some(error)) => Err(error),
            _ => Ok(text),
        }
    }

    fn find_method_for_value(&self, receiver: &Value, method: &str) -> Option<Rc<FunctionDecl>> {
        let implementations = self.impls.get(type_name_of(receiver))?;
        let type_args = self.runtime_type_args(receiver);
        find_method(implementations, &self.default_methods, &type_args, method)
    }

    /// The methods of `methods.ostrin` that programs call once per letter or per word, without the cost of a call.
    fn simple_method(
        &mut self,
        receiver: &Value,
        method: &str,
        args: &[Arg],
        env: &Env,
    ) -> Result<Option<Value>, RuntimeError> {
        Ok(Some(match (receiver, method, args) {
            (Value::Char(letter), "is_digit", []) => Value::Bool(letter.is_ascii_digit()),
            (Value::Char(letter), "is_ascii_letter", []) => {
                Value::Bool(letter.is_ascii_alphabetic())
            }
            (Value::Char(letter), "is_whitespace", []) => Value::Bool(strings::is_space(*letter)),
            (Value::Char(letter), "codepoint", []) => Value::Int(*letter as i64),
            (Value::Map(map), "length", []) => Value::Int(map.borrow().entries.len() as i64),
            (Value::Map(map), "is_empty", []) => Value::Bool(map.borrow().entries.is_empty()),
            (Value::Map(map), "get_or", [Arg::Positional(key), Arg::Positional(default)]) => {
                let key = self.eval_expr(key, env)?;
                let default = self.eval_expr(default, env)?;
                match self.map_find(map, &key, env)? {
                    Some(index) => map.borrow().entries[index].1.clone(),
                    None => default,
                }
            }
            _ => return Ok(None),
        }))
    }

    /// The function of `methods.ostrin` for a method of a built-in type. It joins those of the program the first time,
    /// with the functions that it calls.
    fn built_in_method(&mut self, receiver: &Value, method: &str) -> Option<Rc<FunctionDecl>> {
        let name = &crate::methods::of_type(type_name_of(receiver), method)?.name;
        if !self.functions.contains_key(name) {
            let needed = std::collections::BTreeSet::from([name.clone()]);
            for f in crate::methods::with_their_calls(&needed) {
                self.functions.insert(f.name.clone(), Rc::clone(f));
            }
        }
        self.functions.get(name).cloned()
    }

    fn runtime_type_args(&self, value: &Value) -> Vec<Type> {
        match value {
            // Only a generic record has an entry; one at the address of another type's record is out of date.
            Value::Record(name, _)
                if self
                    .records
                    .get(name.as_str())
                    .is_some_and(|decl| decl.generics.is_empty()) =>
            {
                Vec::new()
            }
            Value::Record(_, data) => self
                .runtime_record_type_args
                .get(&(Rc::as_ptr(data) as usize))
                .cloned()
                .unwrap_or_default(),
            Value::EnumInstance(_, _, _, type_args) => type_args.to_vec(),
            Value::Quantity(_, dimension, _) => vec![dimension_to_type(dimension)],
            _ => Vec::new(),
        }
    }

    fn infer_record_type_args(&self, name: &str, fields: &[(Name, Value)]) -> Vec<Type> {
        let Some(decl) = self.records.get(name) else {
            return Vec::new();
        };
        if decl.generics.is_empty() {
            return Vec::new();
        }
        let generic_names: HashSet<String> = decl
            .generics
            .iter()
            .map(|generic| generic.name.clone())
            .collect();
        let mut substitutions = HashMap::new();
        for field in &decl.fields {
            let Some((_, value)) = fields
                .iter()
                .find(|(field_name, _)| field_name == &field.name)
            else {
                continue;
            };
            self.infer_runtime_type(&field.ty, value, &generic_names, &mut substitutions);
        }
        decl.generics
            .iter()
            .map(|generic| substitutions.get(&generic.name).cloned())
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default()
    }

    fn infer_enum_type_args(
        &self,
        enum_name: &str,
        variant_name: &str,
        fields: &[(Name, Value)],
    ) -> Vec<Type> {
        let Some(decl) = self.enums.get(enum_name) else {
            return Vec::new();
        };
        if decl.generics.is_empty() {
            return Vec::new();
        }
        let Some(variant) = decl
            .variants
            .iter()
            .find(|variant| variant.name == variant_name)
        else {
            return Vec::new();
        };
        let generic_names: HashSet<String> = decl
            .generics
            .iter()
            .map(|generic| generic.name.clone())
            .collect();
        let mut substitutions = HashMap::new();
        for (index, field) in variant.fields.iter().enumerate() {
            let key = field.name.clone().unwrap_or_else(|| index.to_string());
            let Some(value) = fields_get(fields, &key) else {
                continue;
            };
            let actual = self.runtime_type_of_value(value);
            type_pattern_matches(&field.ty, &actual, &generic_names, &mut substitutions);
        }
        decl.generics
            .iter()
            .map(|generic| substitutions.get(&generic.name).cloned())
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default()
    }

    fn infer_runtime_type(
        &self,
        pattern: &Type,
        value: &Value,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, Type>,
    ) {
        let actual = self.runtime_type_of_value(value);
        type_pattern_matches(pattern, &actual, generic_names, substitutions);
    }

    fn runtime_type_of_value(&self, value: &Value) -> Type {
        match value {
            Value::Sized(_, kind) => Type::Named(kind.name().to_string(), Vec::new()),
            Value::F32(_) => Type::Named("Float32".to_string(), Vec::new()),
            Value::Rng(_) => Type::Named("Rng".to_string(), Vec::new()),
            Value::Array(a) => {
                let element = a
                    .borrow()
                    .data
                    .first()
                    .map(|v| self.runtime_type_of_value(v))
                    .unwrap_or_else(|| Type::Named("Unknown".to_string(), Vec::new()));
                Type::Named("Array".to_string(), vec![element])
            }
            Value::List(state) => {
                let element = state
                    .borrow()
                    .first()
                    .map(|value| self.runtime_type_of_value(value))
                    .unwrap_or_else(|| Type::Named("Unknown".to_string(), Vec::new()));
                Type::Named("List".to_string(), vec![element])
            }
            Value::Map(state) => {
                let (key, value) = state
                    .borrow()
                    .first()
                    .map(|(key, value)| {
                        (
                            self.runtime_type_of_value(key),
                            self.runtime_type_of_value(value),
                        )
                    })
                    .unwrap_or_else(|| {
                        (
                            Type::Named("Unknown".to_string(), Vec::new()),
                            Type::Named("Unknown".to_string(), Vec::new()),
                        )
                    });
                Type::Named("Map".to_string(), vec![key, value])
            }
            Value::Set(state) => {
                let element = state
                    .borrow()
                    .first()
                    .map(|value| self.runtime_type_of_value(value))
                    .unwrap_or_else(|| Type::Named("Unknown".to_string(), Vec::new()));
                Type::Named("Set".to_string(), vec![element])
            }
            Value::Record(name, _) => Type::Named(name.to_string(), self.runtime_type_args(value)),
            Value::EnumInstance(name, _, _, type_args) => {
                Type::Named(name.to_string(), type_args.to_vec())
            }
            Value::Int(_) => Type::Named("Int".to_string(), Vec::new()),
            Value::Float(_) => Type::Named("Float".to_string(), Vec::new()),
            Value::Bool(_) => Type::Named("Bool".to_string(), Vec::new()),
            Value::Char(_) => Type::Named("Char".to_string(), Vec::new()),
            Value::String(_) => Type::Named("String".to_string(), Vec::new()),
            Value::Quantity(..) => {
                Type::Named("Quantity".to_string(), self.runtime_type_args(value))
            }
            Value::TemperaturePoint(..) => Type::Named("TemperaturePoint".to_string(), Vec::new()),
            Value::Closure(..) => Type::Named("Function".to_string(), Vec::new()),
            Value::Task(_) => Type::Named("Task".to_string(), Vec::new()),
            Value::Channel(_) => Type::Named("Channel".to_string(), Vec::new()),
            Value::Weak(..) => Type::Named("Weak".to_string(), Vec::new()),
            Value::Void => Type::Named("Void".to_string(), Vec::new()),
        }
    }

    /// The zero-argument functions named `test_*`, in source order: what
    /// `ostrinc --test` runs.
    pub fn test_function_names(&self) -> Vec<String> {
        let mut tests: Vec<(usize, String)> = self
            .functions
            .values()
            .filter(|f| f.name.starts_with("test_") && f.params.is_empty())
            .map(|f| (f.span.line, f.name.clone()))
            .collect();
        tests.sort();
        tests.into_iter().map(|(_, name)| name).collect()
    }

    pub fn run_main(&mut self) -> Result<Value, String> {
        self.run_function("main")
    }

    pub fn run_function(&mut self, name: &str) -> Result<Value, String> {
        let Some(main_fn) = self.functions.get(name).cloned() else {
            return Err(format!("no '{name}' function found"));
        };
        let env = Env::root();
        let result = self.call_user_function(&main_fn, vec![], env);
        self.end_tasks();
        match result {
            Ok(v) => Ok(v),
            Err(RuntimeError::Error(msg)) => Err(msg),
            Err(RuntimeError::Return(v)) => Ok(v),
            Err(RuntimeError::Break(_)) => Err("'break' outside a loop".to_string()),
            Err(RuntimeError::Continue) => Err("'continue' outside a loop".to_string()),
            Err(RuntimeError::TaskCancelled) => Err("task was cancelled".to_string()),
            Err(RuntimeError::Terminated) => Err("debug session terminated".to_string()),
        }
    }

    /// Pushes/pops the `CallFrame` a debugger session reports through
    /// `stackTrace`, wrapping the `Return`-unwinding both call paths below
    /// already needed. Not used by `call_callable` (lambdas don't carry a
    /// declared name/source span worth showing as their own frame; their
    /// statements are attributed to whichever named frame called them).
    fn run_function_body(&mut self, f: &Rc<FunctionDecl>, call_env: &Env) -> EvalResult {
        let outer = std::mem::replace(&mut self.in_declared_body, true);
        self.call_stack.push(CallFrame {
            decl: Rc::clone(f),
            line: f.span.line,
            base_env: call_env.clone(),
            current_env: call_env.clone(),
        });
        let result = match self.eval_block_in(&f.body, call_env) {
            Ok(v) => Ok(v),
            Err(RuntimeError::Return(v)) => Ok(v),
            other => other,
        };
        self.call_stack.pop();
        self.in_declared_body = outer;
        if self.frame_pool.len() < FRAME_POOL_LIMIT && call_env.reset_if_unshared() {
            self.frame_pool.push(call_env.clone());
        }
        result
    }

    /// Runs the body of a closure or a task.
    fn eval_detached_body(&mut self, body: &Block, env: &Env) -> EvalResult {
        let outer = std::mem::replace(&mut self.in_declared_body, false);
        let result = self.eval_block(body, env);
        self.in_declared_body = outer;
        result
    }

    /// True when calls to `f` run on the register machine. Never under a debugger, which steps through the tree.
    fn runs_fast(&mut self, f: &Rc<FunctionDecl>) -> bool {
        self.debugger.is_none()
            && self.fast.prepare(
                f,
                &fast::World {
                    functions: &self.functions,
                    variant_to_enum: &self.variant_to_enum,
                    literal_kinds: &self.literal_kinds,
                    records: &self.records,
                    enums: &self.enums,
                    impls: &self.impls,
                    owners: &self.owners,
                    default_methods: &self.default_methods,
                    own_text: self.own_text,
                },
            )
    }

    /// Runs a loop on the register machine, if it can run there.
    fn fast_loop(&mut self, stmt: &Stmt, env: &Env) -> Option<EvalResult> {
        if !self.in_declared_body || self.debugger.is_some() {
            return None;
        }
        let decl = &self.call_stack.last()?.decl;
        let unmoved = self.moved.is_empty();
        self.fast.run_loop(
            stmt,
            env,
            decl,
            &fast::World {
                functions: &self.functions,
                variant_to_enum: &self.variant_to_enum,
                literal_kinds: &self.literal_kinds,
                records: &self.records,
                enums: &self.enums,
                impls: &self.impls,
                owners: &self.owners,
                default_methods: &self.default_methods,
                own_text: self.own_text,
            },
            unmoved,
        )
    }

    fn call_frame(&mut self) -> Env {
        self.frame_pool.pop().unwrap_or_else(Env::root)
    }

    /// A named function runs in a fresh scope: its body never sees (nor, via
    /// `x = ...`, rebinds) the caller's locals. `_caller_env` is kept for the
    /// call sites' symmetry with closures.
    fn call_user_function(
        &mut self,
        f: &Rc<FunctionDecl>,
        args: Vec<Value>,
        _caller_env: Env,
    ) -> EvalResult {
        if self.runs_fast(f) {
            if let Some(result) = self.fast.call(f, &args, self.moved.is_empty()) {
                return result;
            }
        }
        let call_env = self.call_frame();
        for (param, arg) in f.params.iter().zip(args.into_iter()) {
            call_env.define(&param.name, arg);
        }
        self.run_function_body(f, &call_env)
    }

    fn call_user_function_with_args(
        &mut self,
        f: &Rc<FunctionDecl>,
        args: &[Arg],
        closure_env: Env,
    ) -> EvalResult {
        self.call_with_receiver(f, None, args, closure_env)
    }

    /// Binds positional, named and defaulted arguments; a method's already
    /// evaluated receiver fills the first parameter (`self`).
    fn call_with_receiver(
        &mut self,
        f: &Rc<FunctionDecl>,
        receiver: Option<Value>,
        args: &[Arg],
        closure_env: Env,
    ) -> EvalResult {
        // Fast path: a purely positional call with one argument per parameter. The arguments are evaluated in the
        // caller's environment, in order, and bound directly; this is what the general path below does for such a call.
        if receiver.is_none()
            && args.len() == f.params.len()
            && args.iter().all(|arg| matches!(arg, Arg::Positional(_)))
        {
            if self.runs_fast(f) {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval_arg(arg, &closure_env)?);
                }
                return self.call_user_function(f, values, closure_env);
            }
            let call_env = self.call_frame();
            for (param, arg) in f.params.iter().zip(args.iter()) {
                let value = self.eval_arg(arg, &closure_env)?;
                call_env.define(&param.name, value);
            }
            return self.run_function_body(f, &call_env);
        }
        let mut values: Vec<Option<Value>> = (0..f.params.len()).map(|_| None).collect();
        let mut next_positional = 0usize;
        if let Some(receiver) = receiver {
            if !values.is_empty() {
                values[0] = Some(receiver);
                next_positional = 1;
            }
        }
        let mut saw_named = false;

        for arg in args {
            match arg {
                Arg::Positional(_) => {
                    if saw_named {
                        return Err(RuntimeError::Error(
                            "positional arguments must come before named arguments".to_string(),
                        ));
                    }
                    if next_positional >= f.params.len() {
                        return Err(RuntimeError::Error(format!(
                            "function '{}' expects at most {} argument(s), got {}",
                            f.name,
                            f.params.len(),
                            args.len()
                        )));
                    }
                    values[next_positional] = Some(self.eval_arg(arg, &closure_env)?);
                    next_positional += 1;
                }
                Arg::Named(name, _) => {
                    saw_named = true;
                    let Some(index) = f.params.iter().position(|param| param.name == *name) else {
                        return Err(RuntimeError::Error(format!(
                            "function '{}' has no parameter named '{}'",
                            f.name, name
                        )));
                    };
                    if values[index].is_some() {
                        return Err(RuntimeError::Error(format!(
                            "parameter '{}' was supplied more than once",
                            name
                        )));
                    }
                    values[index] = Some(self.eval_arg(arg, &closure_env)?);
                }
            }
        }

        let call_env = self.call_frame();
        for (index, param) in f.params.iter().enumerate() {
            let value = match values[index].take() {
                Some(value) => value,
                None => match &param.default {
                    Some(default) => self.eval_expr(default, &call_env)?,
                    None => {
                        return Err(RuntimeError::Error(format!(
                            "missing required argument '{}' when calling '{}'",
                            param.name, f.name
                        )));
                    }
                },
            };
            call_env.define(&param.name, value);
        }

        self.run_function_body(f, &call_env)
    }

    fn eval_block(&mut self, block: &Block, env: &Env) -> EvalResult {
        // Only a binding or an assignment can add a name to the block's own scope; without one, no scope is needed.
        if !block
            .stmts
            .iter()
            .any(|s| matches!(s.stmt, Stmt::Binding { .. } | Stmt::Assign { .. }))
        {
            return self.eval_block_in(block, env);
        }
        let inner = env.child();
        self.eval_block_in(block, &inner)
    }

    /// Runs a block in the frame it is given. A loop body uses the frame that holds its loop variable, which is created
    /// fresh for each iteration, so a variable of the body is local to that iteration exactly as before.
    fn eval_block_in(&mut self, block: &Block, inner: &Env) -> EvalResult {
        for stmt in &block.stmts {
            self.before_statement(inner, stmt.span.line)?;
            self.eval_stmt(&stmt.stmt, inner)?;
        }
        match &block.tail {
            Some(e) => {
                // A block's last expression (no trailing statement after it)
                // is parsed as `tail`, not pushed onto `stmts` — without this,
                // a breakpoint on e.g. the single-line body of a `for` loop
                // would never fire. `parse_expr` always wraps its result in
                // `Expr::Located`, so the source line is right here.
                if let Expr::Located(_, range) = e.as_ref() {
                    self.before_statement(inner, range.start.line)?;
                }
                self.eval_expr(e, inner)
            }
            None => Ok(Value::Void),
        }
    }

    /// Runs right before every statement executes: keeps the top call frame's
    /// reported line/scope current for the debugger, and — only when a
    /// debugger is attached — checks whether this is a breakpoint or the
    /// target of an in-flight step request and, if so, blocks until the
    /// debugger sends a command that lets execution continue.
    fn before_statement(&mut self, env: &Env, line: usize) -> Result<(), RuntimeError> {
        if let Some(frame) = self.call_stack.last_mut() {
            frame.line = line;
            if !Rc::ptr_eq(&frame.current_env.0, &env.0) {
                frame.current_env = env.clone();
            }
        }
        if self.debugger.is_some() {
            self.maybe_pause(line);
        }
        if self.terminated {
            return Err(RuntimeError::Terminated);
        }
        self.check_task_cancellation()
    }

    fn check_task_cancellation(&self) -> Result<(), RuntimeError> {
        if self.active_tasks.last().is_some_and(|task| {
            let state = task.borrow();
            state.cancel_requested
                || state
                    .group
                    .as_ref()
                    .is_some_and(|group| group.borrow().cancel_requested)
        }) {
            return Err(RuntimeError::TaskCancelled);
        }
        Ok(())
    }

    fn maybe_pause(&mut self, line: usize) {
        let reason = {
            let Some(dbg) = self.debugger.as_ref() else {
                return;
            };
            if dbg.pending_entry_stop {
                Some("entry")
            } else if self
                .call_stack
                .last()
                .and_then(|frame| frame.decl.source_file.as_deref())
                .is_some_and(|file| {
                    dbg.breakpoints
                        .get(file)
                        .is_some_and(|lines| lines.contains(&line))
                })
            {
                Some("breakpoint")
            } else {
                let depth = self.call_stack.len();
                match dbg.step {
                    StepMode::Into => Some("step"),
                    StepMode::UntilDepth if depth <= dbg.step_depth => Some("step"),
                    _ => None,
                }
            }
        };
        if let Some(reason) = reason {
            self.enter_pause(reason);
        }
    }

    /// Hands control to the debugger: sends `stopped`, then blocks reading
    /// DAP requests from stdin and answering them directly from the live
    /// interpreter state until a `continue`/step/`disconnect` command tells
    /// it to let this statement actually run.
    fn enter_pause(&mut self, reason: &str) {
        let Some(mut dbg) = self.debugger.take() else {
            return;
        };
        dbg.pending_entry_stop = false;
        dbg.step = StepMode::None;
        dbg.send_event(
            "stopped",
            json!({ "reason": reason, "threadId": 1, "allThreadsStopped": true }),
        );
        loop {
            let message = match protocol::read_message(&mut *dbg.reader) {
                Ok(Some(bytes)) => bytes,
                _ => {
                    // stdin closed without a clean `disconnect` — stop the
                    // program the same way an explicit disconnect would.
                    self.terminated = true;
                    return;
                }
            };
            let Ok(value) = serde_json::from_slice::<JsonValue>(&message) else {
                continue;
            };
            let command = value
                .get("command")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .to_string();
            let request_seq = value.get("seq").and_then(JsonValue::as_i64).unwrap_or(0);
            let arguments = value.get("arguments").cloned().unwrap_or(JsonValue::Null);
            match command.as_str() {
                "threads" => dbg.send_response(
                    request_seq,
                    &command,
                    json!({ "threads": [{ "id": 1, "name": "main" }] }),
                ),
                "stackTrace" => {
                    let body = self.dap_stack_trace();
                    dbg.send_response(request_seq, &command, body);
                }
                "scopes" => {
                    let body = dap_scopes(&arguments);
                    dbg.send_response(request_seq, &command, body);
                }
                "variables" => {
                    let body = self.dap_variables(&arguments);
                    dbg.send_response(request_seq, &command, body);
                }
                "evaluate" => {
                    let body = self.dap_evaluate(&arguments);
                    dbg.send_response(request_seq, &command, body);
                }
                "setBreakpoints" => {
                    let body = dap_set_breakpoints(&mut dbg, &arguments);
                    dbg.send_response(request_seq, &command, body);
                }
                "continue" => {
                    dbg.step = StepMode::None;
                    dbg.send_response(
                        request_seq,
                        &command,
                        json!({ "allThreadsContinued": true }),
                    );
                    self.debugger = Some(dbg);
                    return;
                }
                "next" => {
                    dbg.step = StepMode::UntilDepth;
                    dbg.step_depth = self.call_stack.len();
                    dbg.send_response(request_seq, &command, json!({}));
                    self.debugger = Some(dbg);
                    return;
                }
                "stepIn" => {
                    dbg.step = StepMode::Into;
                    dbg.send_response(request_seq, &command, json!({}));
                    self.debugger = Some(dbg);
                    return;
                }
                "stepOut" => {
                    dbg.step = StepMode::UntilDepth;
                    dbg.step_depth = self.call_stack.len().saturating_sub(1);
                    dbg.send_response(request_seq, &command, json!({}));
                    self.debugger = Some(dbg);
                    return;
                }
                "pause" => dbg.send_response(request_seq, &command, json!({})),
                "disconnect" | "terminate" => {
                    dbg.send_response(request_seq, &command, json!({}));
                    self.terminated = true;
                    self.debugger = Some(dbg);
                    return;
                }
                _ => dbg.send_response(request_seq, &command, json!({})),
            }
        }
    }

    fn dap_stack_trace(&self) -> JsonValue {
        let frames: Vec<JsonValue> = self
            .call_stack
            .iter()
            .enumerate()
            .rev()
            .map(|(id, frame)| {
                json!({
                    "id": id,
                    "name": frame.decl.name,
                    "line": frame.line,
                    "column": 1,
                    "source": frame.decl.source_file.as_ref().map(|file| json!({
                        "path": file,
                        "name": std::path::Path::new(file).file_name().and_then(|n| n.to_str()).unwrap_or(file)
                    }))
                })
            })
            .collect();
        json!({ "stackFrames": frames, "totalFrames": frames.len() })
    }

    fn dap_variables(&self, arguments: &JsonValue) -> JsonValue {
        let reference = arguments
            .get("variablesReference")
            .and_then(JsonValue::as_i64)
            .unwrap_or(0);
        let frame_id = reference.saturating_sub(1).max(0) as usize;
        let Some(frame) = self.call_stack.get(frame_id) else {
            return json!({ "variables": [] });
        };
        let base_ptr = Rc::as_ptr(&frame.base_env.0) as usize;
        let mut seen = HashSet::new();
        let mut variables = Vec::new();
        let mut current = Some(frame.current_env.clone());
        while let Some(env) = current {
            let is_base = Rc::as_ptr(&env.0) as usize == base_ptr;
            let parent = {
                let borrowed = env.0.borrow();
                for (name, value) in borrowed.live_vars() {
                    if seen.insert(name.to_string()) {
                        variables.push((name.clone(), format!("{value}")));
                    }
                }
                borrowed.parent.clone()
            };
            if is_base {
                break;
            }
            current = parent;
        }
        variables.sort_by(|a, b| a.0.cmp(&b.0));
        let variables: Vec<JsonValue> = variables
            .into_iter()
            .map(|(name, value)| json!({ "name": name.as_str(), "value": value, "variablesReference": 0 }))
            .collect();
        json!({ "variables": variables })
    }

    /// Evaluates a watch/REPL expression against the paused frame's live
    /// environment — the same parser and evaluator the program itself runs
    /// on, not a separate mini-language. `self.debugger` is `None` for the
    /// duration of this call (it lives in `enter_pause`'s local `dbg`
    /// instead), so a breakpoint can't recursively trigger while evaluating
    /// a watch expression.
    fn dap_evaluate(&mut self, arguments: &JsonValue) -> JsonValue {
        let expression = arguments
            .get("expression")
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        let frame_id = arguments.get("frameId").and_then(JsonValue::as_i64);
        let env = match frame_id {
            Some(id) => self
                .call_stack
                .get(id as usize)
                .map(|frame| frame.current_env.clone()),
            None => self
                .call_stack
                .last()
                .map(|frame| frame.current_env.clone()),
        };
        let Some(env) = env else {
            return json!({ "result": "<no active frame>", "variablesReference": 0 });
        };
        let tokens = match crate::lexer::Lexer::new(expression).tokenize() {
            Ok(tokens) => tokens,
            Err(error) => {
                return json!({ "result": format!("lex error: {}", error.message), "variablesReference": 0 })
            }
        };
        let expr = match crate::parser::Parser::new(tokens).parse_expr() {
            Ok(expr) => expr,
            Err(error) => {
                return json!({ "result": format!("parse error: {}", error.message), "variablesReference": 0 })
            }
        };
        // This syntax tree lives only until the end of this call, so nothing about it may be remembered by address.
        let outer = std::mem::replace(&mut self.in_declared_body, false);
        let result = self.eval_expr(&expr, &env);
        self.in_declared_body = outer;
        match result {
            Ok(value) => json!({ "result": format!("{value}"), "variablesReference": 0 }),
            Err(RuntimeError::Error(message)) => {
                json!({ "result": format!("error: {message}"), "variablesReference": 0 })
            }
            Err(_) => {
                json!({ "result": "error: control flow escaped the expression", "variablesReference": 0 })
            }
        }
    }

    fn eval_stmt(&mut self, stmt: &Stmt, env: &Env) -> EvalResult {
        let is_loop = match stmt {
            Stmt::For { .. } | Stmt::While { .. } => true,
            Stmt::Expr(e) => matches!(e.unlocated(), Expr::Loop(_)),
            _ => false,
        };
        if is_loop {
            if let Some(result) = self.fast_loop(stmt, env) {
                return result;
            }
        }
        match stmt {
            Stmt::Binding { name, value, .. } => {
                let v = self.eval_expr(value, env)?;
                env.define(name, v);
                Ok(Value::Void)
            }
            Stmt::Assign { name, value } => {
                let v = self.eval_expr(value, env)?;
                env.assign(name, v);
                Ok(Value::Void)
            }
            Stmt::Return(e) => {
                let v = match e {
                    Some(e) => self.eval_expr(e, env)?,
                    None => Value::Void,
                };
                Err(RuntimeError::Return(v))
            }
            Stmt::Break(e) => {
                let v = match e {
                    Some(e) => Some(self.eval_expr(e, env)?),
                    None => None,
                };
                Err(RuntimeError::Break(v))
            }
            Stmt::Continue => Err(RuntimeError::Continue),
            Stmt::For {
                pattern,
                iter,
                body,
            } => {
                if matches!(iter.unlocated(), Expr::Range(..)) {
                    let (s, e, step_v, kind) = self.range_plan(iter, env)?;
                    // A body without a closure or a spawned task cannot keep its frame, so one frame serves
                    // every iteration. After each iteration the frame is cut back to the loop variable, which
                    // is what a fresh frame would hold at the start of the next one.
                    let reuse = !crate::ast_scan::block_any(body, &|expr| {
                        matches!(
                            expr,
                            Expr::Lambda(..) | Expr::Spawn(_) | Expr::SpawnScope(_)
                        )
                    });
                    let shared = reuse.then(|| env.child());
                    let mut i = s;
                    while Self::range_has_next(i, e, step_v, kind) {
                        let loop_env = match &shared {
                            Some(frame) => frame.clone(),
                            None => env.child(),
                        };
                        loop_env.define(pattern, Value::Int(i));
                        let outcome = self.eval_block_in(body, &loop_env);
                        if reuse {
                            loop_env.0.borrow_mut().truncate_to(1);
                        }
                        match outcome {
                            Ok(_) => {}
                            Err(RuntimeError::Break(_)) => break,
                            Err(RuntimeError::Continue) => {}
                            Err(other) => return Err(other),
                        }
                        i += step_v;
                    }
                    return Ok(Value::Void);
                }
                let source = match self.eval_expr(iter, env)? {
                    Value::Set(state) => {
                        let items = state.borrow().iter().cloned().collect();
                        Value::List(Rc::new(RefCell::new(items)))
                    }
                    other => other,
                };
                match source {
                    Value::Channel(state) => loop {
                        self.check_task_cancellation()?;
                        let popped = state.borrow_mut().queue.pop_front();
                        match popped {
                            Some(item) => {
                                if let Some(ptr) = Self::record_ptr(&item) {
                                    self.moved.remove(&ptr);
                                }
                                let loop_env = env.child();
                                loop_env.define(pattern, item);
                                match self.eval_block(body, &loop_env) {
                                    Ok(_) => {}
                                    Err(RuntimeError::Break(_)) => break,
                                    Err(RuntimeError::Continue) => continue,
                                    Err(other) => return Err(other),
                                }
                            }
                            None if state.borrow().closed => break,
                            None => {
                                self.wait_step(
                                    tasks::Wait::Channel(state.clone()),
                                    "channel receive would block: no runnable task remains",
                                )?;
                                self.check_task_cancellation()?;
                            }
                        }
                    },
                    Value::List(state) => {
                        // The loop goes over the list as it was: the body can change it.
                        let items = state.borrow().clone();
                        for item in items {
                            let loop_env = env.child();
                            loop_env.define(pattern, item);
                            match self.eval_block(body, &loop_env) {
                                Ok(_) => {}
                                Err(RuntimeError::Break(_)) => break,
                                Err(RuntimeError::Continue) => continue,
                                Err(other) => return Err(other),
                            }
                        }
                    }
                    // Protocolo Iterator (documento 06 §3): se llama '.next()'
                    // repetidamente sobre la propia fuente hasta que devuelva
                    // 'None'. Es perezoso (no colecciona nada por adelantado),
                    // a diferencia del caso List/Range de arriba.
                    other if self.find_method_for_value(&other, "next").is_some() => loop {
                        match self.call_method_on_value(other.clone(), "next", vec![], env)? {
                            Value::EnumInstance(_, variant, fields, _) if variant == "Some" => {
                                let item = fields.get("0").cloned().unwrap_or(Value::Void);
                                let loop_env = env.child();
                                loop_env.define(pattern, item);
                                match self.eval_block(body, &loop_env) {
                                    Ok(_) => {}
                                    Err(RuntimeError::Break(_)) => break,
                                    Err(RuntimeError::Continue) => continue,
                                    Err(other) => return Err(other),
                                }
                            }
                            Value::EnumInstance(_, variant, _, _) if variant == "None" => break,
                            other => {
                                return Err(RuntimeError::Error(format!(
                                    "'next()' must return Option, got '{other}'"
                                )));
                            }
                        }
                    },
                    other => {
                        return Err(RuntimeError::Error(format!("'{other}' is not iterable")));
                    }
                }
                Ok(Value::Void)
            }
            Stmt::While { cond, body } => {
                loop {
                    let c = self.eval_expr(cond, env)?;
                    if !truthy(&c) {
                        break;
                    }
                    match self.eval_block(body, env) {
                        Ok(_) => {}
                        Err(RuntimeError::Break(_)) => break,
                        Err(RuntimeError::Continue) => continue,
                        Err(other) => return Err(other),
                    }
                }
                Ok(Value::Void)
            }
            Stmt::FieldAssign { target, value } => {
                let v = self.eval_expr(value, env)?;
                match target.unlocated() {
                    Expr::FieldAccess(obj, field) => match self.eval_expr(obj, env)? {
                        Value::Record(_, data) => {
                            fields_set(&mut data.borrow_mut(), field, v);
                            Ok(Value::Void)
                        }
                        other => Err(RuntimeError::Error(format!(
                            "cannot assign a field on '{other}'"
                        ))),
                    },
                    _ => Err(RuntimeError::Error("invalid assignment target".to_string())),
                }
            }
            Stmt::Expr(e) => self.eval_expr(e, env),
        }
    }

    /// The bounds of a range expression: its start, its end, its step and its kind. Evaluated once, in source order.
    fn range_plan(
        &mut self,
        expr: &Expr,
        env: &Env,
    ) -> Result<(i64, i64, i64, RangeKind), RuntimeError> {
        match expr.unlocated() {
            Expr::Range(start, kind, end, step) => {
                let sv = self.eval_expr(start, env)?;
                let ev = self.eval_expr(end, env)?;
                let step_v = match step {
                    Some(s) => as_i64(&self.eval_expr(s, env)?)?,
                    None => 1,
                };
                let (s, e) = (as_i64(&sv)?, as_i64(&ev)?);
                Ok((s, e, step_v, *kind))
            }
            _ => Err(RuntimeError::Error("not a range".to_string())),
        }
    }

    /// True while a range with these bounds still has a value to produce. A zero step produces no values.
    fn range_has_next(i: i64, e: i64, step_v: i64, kind: RangeKind) -> bool {
        if step_v > 0 {
            (kind == RangeKind::To && i <= e) || (kind == RangeKind::Until && i < e)
        } else if step_v < 0 {
            (kind == RangeKind::To && i >= e) || (kind == RangeKind::Until && i > e)
        } else {
            false
        }
    }

    /// The values of a record literal, in the order the record declares its fields. Loading a project already
    /// writes the omitted defaults into the literal; an expression typed in the debugger still needs them here.
    fn record_literal_fields(
        &mut self,
        name: &str,
        fields: &[(String, Expr)],
        env: &Env,
    ) -> Result<Vec<(Name, Value)>, RuntimeError> {
        let mut data: Vec<(Name, Value)> = Vec::with_capacity(fields.len());
        for (field, value) in fields {
            let value = self.eval_expr(value, env)?;
            fields_set(&mut data, field, value);
        }
        let Some(decl) = self.records.get(name).cloned() else {
            return Ok(data);
        };
        for (index, field) in decl.fields.iter().enumerate() {
            if data
                .get(index)
                .is_some_and(|(given, _)| *given == field.name)
            {
                continue;
            }
            if let Some(at) = data.iter().position(|(given, _)| *given == field.name) {
                let entry = data.remove(at);
                data.insert(index.min(data.len()), entry);
            } else if let Some(default) = &field.default {
                let value = self.eval_expr(default, &Env::root())?;
                data.insert(index.min(data.len()), (Name::of(&field.name), value));
            }
        }
        Ok(data)
    }

    /// The parameters and body that a closure holds. Those of code in a declared function are copied once and kept with
    /// that function, so that evaluating the same closure again does not copy its syntax tree.
    fn closure_parts(
        &mut self,
        owner: Option<Rc<FunctionDecl>>,
        body: &Block,
        params: impl FnOnce() -> Vec<String>,
    ) -> (Rc<Vec<String>>, Rc<Block>) {
        let Some(owner) = owner else {
            return (Rc::new(params()), Rc::new(body.clone()));
        };
        let (params, body, _) = self
            .closures
            .entry(body as *const Block as usize)
            .or_insert_with(|| (Rc::new(params()), Rc::new(body.clone()), owner));
        (Rc::clone(params), Rc::clone(body))
    }

    fn new_record(&mut self, name: &str, data: Vec<(Name, Value)>, type_args: Vec<Type>) -> Value {
        let storage = Rc::new(RefCell::new(data));
        let address = Rc::as_ptr(&storage) as usize;
        if !type_args.is_empty() {
            self.runtime_record_type_args.insert(address, type_args);
        } else if !self.runtime_record_type_args.is_empty() {
            // The address may have belonged to a generic record that is gone.
            self.runtime_record_type_args.remove(&address);
        }
        Value::Record(Name::of(name), storage)
    }

    fn eval_expr(&mut self, expr: &Expr, env: &Env) -> EvalResult {
        match expr {
            Expr::Located(inner, range) => {
                // Only a numeric literal can have a fixed-width kind: other nodes skip the lookup and its key.
                if !self.literal_kinds.is_empty()
                    && matches!(**inner, Expr::IntLiteral(_) | Expr::FloatLiteral(_))
                {
                    let key = crate::typeck::ExprKey {
                        file: self
                            .call_stack
                            .last()
                            .and_then(|frame| frame.decl.source_file.clone()),
                        start: range.start,
                        end: range.end,
                    };
                    if let Some(kind) = self.literal_kinds.get(&key).copied() {
                        match (inner.as_ref(), kind) {
                            (Expr::IntLiteral(n), LitKind::Int(kind)) => {
                                return Ok(Value::Sized(*n as i128, kind))
                            }
                            (Expr::FloatLiteral(f), LitKind::F32) => {
                                return Ok(Value::F32(*f as f32))
                            }
                            _ => {}
                        }
                    }
                }
                self.eval_expr(inner, env)
            }
            Expr::SizedIntLiteral(n, kind) => Ok(Value::Sized(*n, *kind)),
            Expr::Float32Literal(f) => Ok(Value::F32(*f)),
            Expr::IntLiteral(n) => Ok(Value::Int(*n)),
            Expr::FloatLiteral(n) => Ok(Value::Float(*n)),
            Expr::StringLiteral(s) => Ok(Value::String(s.clone())),
            Expr::CharLiteral(c) => Ok(Value::Char(*c)),
            Expr::BoolLiteral(b) => Ok(Value::Bool(*b)),
            Expr::UnitLiteral(num, unit) => {
                let n = as_f64(&self.eval_expr(num, env)?)?;
                let dim = resolve_unit_expr(unit)
                    .map_err(|u| RuntimeError::Error(format!("unknown unit '{u}'")))?;
                Ok(Value::Quantity(n, Box::new(dim), unit.clone()))
            }
            Expr::Ident(name) => {
                if let Some(v) = env.get(name) {
                    if let Some(ptr) = Self::record_ptr(&v) {
                        let is_moved = self
                            .moved
                            .get(&ptr)
                            .is_some_and(|record| record.upgrade().is_some());
                        if is_moved {
                            return Err(RuntimeError::Error(format!(
                                "'{name}' was moved into a channel send earlier and cannot be used afterwards."
                            )));
                        }
                        self.moved.remove(&ptr);
                    }
                    return Ok(v);
                }
                if let Some(enum_name) = self.variant_to_enum.get(name).cloned() {
                    return Ok(Value::EnumInstance(
                        Name::of(&enum_name),
                        Name::of(name),
                        Fields::default(),
                        TypeArgs::default(),
                    ));
                }
                // A named function used as a value: a closure over its own parameters.
                if let Some(decl) = self.functions.get(name).cloned() {
                    let (params, body) =
                        self.closure_parts(Some(Rc::clone(&decl)), &decl.body, || {
                            decl.params.iter().map(|p| p.name.clone()).collect()
                        });
                    return Ok(Value::Closure(params, body, Env::root()));
                }
                Err(RuntimeError::Error(format!("undefined name '{name}'")))
            }
            Expr::Unary(UnaryOp::Neg, e) if matches!(e.unlocated(), Expr::SizedIntLiteral(v, k) if k.is_signed() && *v == -k.min()) =>
            {
                let Expr::SizedIntLiteral(_, kind) = e.unlocated() else {
                    unreachable!()
                };
                Ok(Value::Sized(kind.min(), *kind))
            }
            Expr::Unary(op, e) => {
                let v = self.eval_expr(e, env)?;
                match (op, &v) {
                    (UnaryOp::Neg, Value::Int(n)) => int_result(n.checked_neg(), 0, "-", *n),
                    (UnaryOp::Neg, Value::Sized(n, kind)) if kind.is_signed() && kind.fits(-n) => {
                        Ok(Value::Sized(-n, *kind))
                    }
                    (UnaryOp::Neg, Value::Sized(_, kind)) => Err(RuntimeError::Error(format!(
                        "integer overflow: cannot negate this {}",
                        kind.name()
                    ))),
                    (UnaryOp::Neg, Value::Float(n)) => Ok(Value::Float(-n)),
                    (UnaryOp::Neg, Value::F32(n)) => Ok(Value::F32(-n)),
                    (UnaryOp::Neg, Value::Record(..) | Value::EnumInstance(..)) => {
                        match self.find_method_for_value(&v, "neg") {
                            Some(f) => self.call_user_function(&f, vec![v.clone()], env.clone()),
                            None => Err(RuntimeError::Error(format!(
                                "'{}' has no 'neg' method",
                                value_type_name(&v)
                            ))),
                        }
                    }
                    (UnaryOp::Neg, Value::Array(_)) if qarray::unit_of(&v).is_some() => {
                        qarray::negate(&v)
                    }
                    (UnaryOp::Neg, Value::Array(_)) => array::negate(&v),
                    (UnaryOp::Not, Value::Array(_)) => array::not_array(&v),
                    (UnaryOp::Neg, Value::Quantity(n, d, u)) => {
                        Ok(Value::Quantity(-n, d.clone(), u.clone()))
                    }
                    (UnaryOp::Neg, Value::TemperaturePoint(..)) => Err(RuntimeError::Error(
                        "negating an absolute TemperaturePoint is undefined".to_string(),
                    )),
                    (UnaryOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
                    _ => Err(RuntimeError::Error(format!(
                        "cannot apply unary operator to '{v}'"
                    ))),
                }
            }
            Expr::Binary(op, l, r) => {
                let lv = self.eval_expr(l, env)?;
                // `and`/`or` short-circuit on plain booleans (masks stay elementwise).
                if let Value::Bool(left) = &lv {
                    match op {
                        BinOp::And if !*left => return Ok(Value::Bool(false)),
                        BinOp::Or if *left => return Ok(Value::Bool(true)),
                        _ => {}
                    }
                }
                let rv = self.eval_expr(r, env)?;
                // Two `Int`s need none of the collection, method or unit cases below.
                if let (Value::Int(a), Value::Int(b)) = (&lv, &rv) {
                    if let Some(result) = int_fast_path(*op, *a, *b) {
                        return Ok(result);
                    }
                }
                self.eval_binary(*op, lv, rv, env)
            }
            Expr::Range(start, _, end, _) => {
                let s = self.eval_expr(start, env)?;
                let e = self.eval_expr(end, env)?;
                Ok(Value::String(format!("Range({s}, {e})")))
            }
            Expr::Call(callee, args) => self.eval_call(callee, args, env, None),
            Expr::GenericCall(callee, type_args, args) => {
                self.eval_call(callee, args, env, Some(type_args))
            }
            Expr::FieldAccess(obj, field) => self.eval_method(obj, field, &[], env),
            Expr::Index(obj, idx) if matches!(idx.unlocated(), Expr::Range(_, _, _, None)) => {
                // `a[lo until hi]` / `a[lo to hi]` on an array: a slice, not a list of indices.
                let ov = self.eval_expr(obj, env)?;
                let Expr::Range(start, kind, end, _) = idx.unlocated() else {
                    unreachable!()
                };
                let lo = as_i64(&self.eval_expr(start, env)?)?;
                let hi = as_i64(&self.eval_expr(end, env)?)?
                    + if *kind == RangeKind::To { 1 } else { 0 };
                match ov {
                    Value::Array(a) => {
                        let unit = a.borrow().unit.clone();
                        Ok(qarray::with_unit(&array::slice(&a, lo, hi)?, unit))
                    }
                    other => Err(RuntimeError::Error(format!("cannot slice '{other}'"))),
                }
            }
            Expr::Index(obj, idx) => {
                let ov = self.eval_expr(obj, env)?;
                let index_value = self.eval_expr(idx, env)?;
                if let (Value::Array(a), Value::Array(_)) = (&ov, &index_value) {
                    let unit = a.borrow().unit.clone();
                    return Ok(qarray::with_unit(
                        &array::index_mask(a, &index_value)?,
                        unit,
                    ));
                }
                if let Value::Map(state) = &ov {
                    let found = self.map_find(state, &index_value, env)?;
                    return found
                        .map(|at| state.borrow().entries[at].1.clone())
                        .ok_or_else(|| {
                            RuntimeError::Error(format!("the map has no key '{index_value}'"))
                        });
                }
                let iv = as_i64(&index_value)?;
                match ov {
                    Value::List(state) => {
                        state.borrow().get(iv as usize).cloned().ok_or_else(|| {
                            RuntimeError::Error(format!("index out of bounds: {iv}"))
                        })
                    }
                    Value::Array(a) => {
                        let element = array::index1(&a, iv)?;
                        match a.borrow().unit.clone() {
                            Some(unit) => qarray::index(element, &unit),
                            None => Ok(element),
                        }
                    }
                    other => Err(RuntimeError::Error(format!("cannot index '{other}'"))),
                }
            }
            Expr::If(cond, then_block, else_block) => {
                let c = self.eval_expr(cond, env)?;
                if truthy(&c) {
                    self.eval_block(then_block, env)
                } else {
                    match else_block {
                        Some(b) => self.eval_block(b, env),
                        None => Ok(Value::Void),
                    }
                }
            }
            Expr::Block(b) => self.eval_block(b, env),
            Expr::Lambda(params, body) => {
                let owner = match self.call_stack.last() {
                    Some(frame) if self.in_declared_body => Some(Rc::clone(&frame.decl)),
                    _ => None,
                };
                let (params, body) = self.closure_parts(owner, body, || params.clone());
                Ok(Value::Closure(params, body, env.clone()))
            }
            Expr::ListLiteral(items) => {
                let mut values = Vec::with_capacity(items.len());
                for it in items {
                    values.push(self.eval_expr(it, env)?);
                }
                Ok(Value::List(Rc::new(RefCell::new(values))))
            }
            Expr::SetLiteral(items) => {
                let mut values: Vec<Value> = Vec::with_capacity(items.len());
                for it in items {
                    let v = self.eval_expr(it, env)?;
                    let mut dup = false;
                    for existing in &values {
                        if truthy(&self.eval_binary(BinOp::Eq, existing.clone(), v.clone(), env)?) {
                            dup = true;
                            break;
                        }
                    }
                    if !dup {
                        values.push(v);
                    }
                }
                let state = Rc::new(RefCell::new(SetState::new(values)));
                self.reindex_set(&state);
                Ok(Value::Set(state))
            }
            Expr::EmptyCollection(name, _) => {
                if name == "Map" {
                    let state = Rc::new(RefCell::new(MapState::new(Vec::new())));
                    self.reindex_map(&state);
                    Ok(Value::Map(state))
                } else if name == "List" {
                    self.eval_expr(&Expr::ListLiteral(Vec::new()), env)
                } else {
                    let state = Rc::new(RefCell::new(SetState::new(Vec::new())));
                    self.reindex_set(&state);
                    Ok(Value::Set(state))
                }
            }
            Expr::MapLiteral(pairs) => {
                let mut values: Vec<(Value, Value)> = Vec::with_capacity(pairs.len());
                for (k, v) in pairs {
                    let kv = self.eval_expr(k, env)?;
                    let vv = self.eval_expr(v, env)?;
                    let mut replaced = false;
                    for entry in values.iter_mut() {
                        if truthy(&self.eval_binary(BinOp::Eq, entry.0.clone(), kv.clone(), env)?) {
                            entry.1 = vv.clone();
                            replaced = true;
                            break;
                        }
                    }
                    if !replaced {
                        values.push((kv, vv));
                    }
                }
                let state = Rc::new(RefCell::new(MapState::new(values)));
                self.reindex_map(&state);
                Ok(Value::Map(state))
            }
            Expr::Try(inner, catch) => {
                let value = self.eval_expr(inner, env)?;
                match value {
                    Value::EnumInstance(enum_name, variant, fields, type_args)
                        if enum_name == "Option" =>
                    {
                        match variant.as_str() {
                            "Some" => Ok(fields.get("0").cloned().unwrap_or(Value::Void)),
                            "None" => Err(RuntimeError::Return(Value::EnumInstance(
                                enum_name, variant, fields, type_args,
                            ))),
                            _ => Err(RuntimeError::Error("invalid Option variant".to_string())),
                        }
                    }
                    Value::EnumInstance(enum_name, variant, fields, _type_args)
                        if enum_name == "Result" =>
                    {
                        match variant.as_str() {
                            "Ok" => Ok(fields.get("0").cloned().unwrap_or(Value::Void)),
                            "Err" => {
                                let error = fields.get("0").cloned().unwrap_or(Value::Void);
                                let propagated = if let Some(catch_expr) = catch {
                                    let handler = self.eval_expr(catch_expr, env)?;
                                    self.call_callable(handler, vec![error], env)?
                                } else {
                                    error
                                };
                                Err(RuntimeError::Return(err_value(propagated)))
                            }
                            _ => Err(RuntimeError::Error("invalid Result variant".to_string())),
                        }
                    }
                    other => Err(RuntimeError::Error(format!(
                        "'try' expects Option or Result, got '{other}'"
                    ))),
                }
            }
            Expr::Within(a, r) => {
                let av = self.eval_expr(a, env)?;
                if let Expr::Range(start, kind, end, _) = r.as_ref().unlocated() {
                    let sv = self.eval_expr(start, env)?;
                    let ev = self.eval_expr(end, env)?;
                    if let (Value::Quantity(..), Value::Quantity(..), Value::Quantity(..)) =
                        (&av, &sv, &ev)
                    {
                        // Quantities compare across units (`6 ft within (1.5 m to 2 m)`).
                        let low = compare(&av, &sv)?;
                        let high = compare(&av, &ev)?;
                        return Ok(Value::Bool(
                            low >= 0
                                && if *kind == RangeKind::To {
                                    high <= 0
                                } else {
                                    high < 0
                                },
                        ));
                    }
                    let a_f = as_f64(&av)?;
                    let s_f = as_f64(&sv)?;
                    let e_f = as_f64(&ev)?;
                    let inside = match kind {
                        RangeKind::To => a_f >= s_f && a_f <= e_f,
                        RangeKind::Until => a_f >= s_f && a_f < e_f,
                    };
                    Ok(Value::Bool(inside))
                } else {
                    Err(RuntimeError::Error(
                        "'within' expects a range on the right-hand side".to_string(),
                    ))
                }
            }
            Expr::Approximately(a, b, tol) => {
                let av = as_f64(&self.eval_expr(a, env)?)?;
                let bv = as_f64(&self.eval_expr(b, env)?)?;
                let tv = as_f64(&self.eval_expr(tol, env)?)?;
                Ok(Value::Bool((av - bv).abs() <= tv))
            }
            Expr::As(e, unit_expr) if matches!(unit_expr.as_ref().unlocated(), Expr::Ident(sym) if matches!(sym.as_str(), "Int" | "Int64" | "Float" | "Float64" | "Float32") || IntKind::from_name(sym).is_some()) =>
            {
                let value = self.eval_expr(e, env)?;
                let Expr::Ident(target) = unit_expr.as_ref().unlocated() else {
                    unreachable!()
                };
                convert_numeric(value, target)
            }
            Expr::As(e, unit_expr) => {
                let value = self.eval_expr(e, env)?;
                if let Expr::Ident(sym) = unit_expr.as_ref().unlocated() {
                    let dim = resolve_unit_expr(sym)
                        .map_err(|u| RuntimeError::Error(format!("unknown unit '{u}'")))?;
                    // A quantity is converted into the target unit; a pure number
                    // is given that unit (document 01, §3.3–3.4).
                    if let Value::Array(_) = &value {
                        return qarray::as_unit(&value, sym);
                    }
                    let v = match &value {
                        Value::Quantity(v, _, from) => convert(*v, from, sym)?,
                        other => as_f64(other)?,
                    };
                    Ok(Value::Quantity(v, Box::new(dim), sym.clone()))
                } else {
                    Err(RuntimeError::Error(
                        "'as' expects a unit identifier".to_string(),
                    ))
                }
            }
            Expr::Loop(block) => loop {
                match self.eval_block(block, env) {
                    Ok(_) => {}
                    Err(RuntimeError::Break(v)) => return Ok(v.unwrap_or(Value::Void)),
                    Err(RuntimeError::Continue) => continue,
                    Err(other) => return Err(other),
                }
            },
            Expr::RecordLiteral(name, fields) => {
                let data = self.record_literal_fields(name, fields, env)?;
                let type_args = self.infer_record_type_args(name, &data);
                Ok(self.new_record(name, data, type_args))
            }
            Expr::GenericRecordLiteral(name, type_args, fields) => {
                let data = self.record_literal_fields(name, fields, env)?;
                Ok(self.new_record(name, data, type_args.clone()))
            }
            Expr::Match(scrutinee, arms) => {
                let v = self.eval_expr(scrutinee, env)?;
                for arm in arms {
                    let arm_env = env.child();
                    if self.try_match(&arm.pattern, &v, &arm_env)? {
                        if let Some(guard) = &arm.guard {
                            let g = self.eval_expr(guard, &arm_env)?;
                            if !truthy(&g) {
                                continue;
                            }
                        }
                        return self.eval_block(&arm.body, &arm_env);
                    }
                }
                Err(RuntimeError::Error(
                    "no 'match' arm matched the value".to_string(),
                ))
            }
            Expr::Spawn(block) => {
                let ordinal = self.next_task;
                self.next_task += 1;
                let task = Rc::new(RefCell::new(TaskState {
                    ordinal,
                    body: Rc::new(block.clone()),
                    env: env.clone(),
                    status: TaskStatus::Pending,
                    cancel_requested: false,
                    group: self.current_task_group(),
                    active_scope_groups: Vec::new(),
                    result: None,
                    paused: None,
                    joining: None,
                    waiters: tasks::Waiters::default(),
                }));
                self.add_task(&task);
                Ok(Value::Task(task))
            }
            Expr::SpawnScope(block) => {
                let group = Rc::new(RefCell::new(TaskGroup::default()));
                self.scope_groups.push(group.clone());
                if let Some(task) = self.active_tasks.last() {
                    task.borrow_mut().active_scope_groups.push(group.clone());
                }
                let body_result = self.eval_block(block, env);
                self.scope_groups.pop();
                let result = match body_result {
                    Ok(value) => self
                        .drain_task_group(&group)
                        .and_then(|()| self.check_task_cancellation())
                        .map(|()| value),
                    Err(error) => {
                        // A cancelled or failed scope actively cancels its
                        // children before propagating the control flow error.
                        self.cancel_task_group(&group);
                        let _ = self.drain_task_group(&group);
                        Err(error)
                    }
                };
                // Until here, who cancels this task also cancels the children that it waits for.
                if let Some(task) = self.active_tasks.last() {
                    task.borrow_mut().active_scope_groups.pop();
                }
                result
            }
            Expr::Channel(_, _capacity) => {
                Ok(Value::Channel(Rc::new(RefCell::new(ChannelState {
                    queue: VecDeque::new(),
                    closed: false,
                    waiters: tasks::Waiters::default(),
                }))))
            }
        }
    }

    fn try_match(
        &mut self,
        pattern: &Pattern,
        value: &Value,
        env: &Env,
    ) -> Result<bool, RuntimeError> {
        match pattern {
            Pattern::Wildcard => Ok(true),
            Pattern::Literal(lit) => {
                let lit_v = self.eval_expr(lit, env)?;
                Ok(values_equal(&lit_v, value))
            }
            Pattern::Range(start, kind, end) => {
                let start = self.eval_expr(start, env)?;
                let end = self.eval_expr(end, env)?;
                // `compare` finds NaN equal to every number, but a range with NaN holds none.
                if [value, &start, &end].into_iter().any(is_nan_value)
                    || compare(value, &start)? < 0
                {
                    return Ok(false);
                }
                let above = compare(value, &end)?;
                Ok(match kind {
                    RangeKind::To => above <= 0,
                    RangeKind::Until => above < 0,
                })
            }
            Pattern::Ident(name) => {
                // Un identificador que nombra una variante conocida es un
                // patrón de constructor, no un binding. Sin esta distinción,
                // `Red => ...` capturaría también `Yellow` y `Green`.
                if self.variant_to_enum.contains_key(name) {
                    return Ok(matches!(
                        value,
                        Value::EnumInstance(_, variant_name, _, _) if variant_name == name
                    ));
                }
                if let Value::EnumInstance(_, variant_name, fields, _) = value {
                    if variant_name == name && fields.is_empty() {
                        return Ok(true);
                    }
                }
                env.define(name, value.clone());
                Ok(true)
            }
            Pattern::Variant(vname, field_pats) => match value {
                Value::EnumInstance(_, variant_name, fields, _) if variant_name == vname => {
                    for (position, (fname, sub)) in field_pats.iter().enumerate() {
                        let Some(fv) = pattern_field_value(fields, fname, position) else {
                            return Ok(false);
                        };
                        if !self.try_match(sub, &fv.clone(), env)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                Value::Record(type_name, data) if type_name == vname => {
                    let snapshot: Vec<(Name, Value)> = data
                        .borrow()
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    for (position, (fname, sub)) in field_pats.iter().enumerate() {
                        let field = if let Some(index) = fname
                            .strip_prefix('@')
                            .and_then(|index| index.parse::<usize>().ok())
                        {
                            snapshot.get(index)
                        } else {
                            snapshot
                                .iter()
                                .find(|(key, _)| key == fname)
                                .or_else(|| snapshot.get(position))
                        };
                        let Some((_, fv)) = field else {
                            return Ok(false);
                        };
                        if !self.try_match(sub, fv, env)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                _ => Ok(false),
            },
        }
    }

    fn eval_call(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        env: &Env,
        explicit_type_args: Option<&[Type]>,
    ) -> EvalResult {
        // A local binding (such as a function-typed parameter) shadows global functions and
        // built-ins of the same name, so it is called through its value below.
        let global_callee = match callee {
            Expr::Ident(name) if !env.contains(name) => Some(name),
            _ => None,
        };
        if let Some(name) = global_callee {
            // A declared function wins over a built-in of the same name, as in native programs; `print` is the exception.
            if name != "print" {
                if let Some(f) = self.functions.get(name).cloned() {
                    return self.call_user_function_with_args(&f, args, env.clone());
                }
            }
            match name.as_str() {
                "print" => {
                    let mut v = self.eval_arg(&args[0], env)?;
                    if self.own_text {
                        v = Value::String(self.text_of(&v, env)?);
                    }
                    match &mut self.debugger {
                        Some(dbg) => dbg.send_output(&format!("{v}\n")),
                        None => {
                            use std::io::Write;
                            // A closed pipe (`ostrinc --run prog | head`) ends the
                            // program quietly, as a native binary does.
                            if let Err(err) = writeln!(std::io::stdout(), "{v}") {
                                if err.kind() == std::io::ErrorKind::BrokenPipe {
                                    std::process::exit(0);
                                }
                                return Err(RuntimeError::Error(format!(
                                    "cannot write to standard output: {err}"
                                )));
                            }
                        }
                    }
                    return Ok(Value::Void);
                }
                "args" => {
                    let values = std::env::args()
                        .skip_while(|value| value != "--")
                        .skip(1)
                        .map(Value::String)
                        .collect();
                    return Ok(Value::List(Rc::new(RefCell::new(values))));
                }
                "yield" => {
                    let _ = self.run_next_task(None)?;
                    self.check_task_cancellation()?;
                    return Ok(Value::Void);
                }
                "env" => {
                    let key = self.eval_arg(&args[0], env)?;
                    let Value::String(key) = key else {
                        return Err(RuntimeError::Error(
                            "'env' expects a String name".to_string(),
                        ));
                    };
                    return Ok(match std::env::var(key) {
                        Ok(value) => some_value(Value::String(value)),
                        Err(_) => none_value(),
                    });
                }
                "path_join" => {
                    let left = self.eval_arg(&args[0], env)?;
                    let right = self.eval_arg(&args[1], env)?;
                    let (Value::String(left), Value::String(right)) = (left, right) else {
                        return Err(RuntimeError::Error(
                            "'path_join' expects two String arguments".to_string(),
                        ));
                    };
                    let left = left.trim_end_matches(|c| c == '/' || c == '\\');
                    let right = right.trim_start_matches(|c| c == '/' || c == '\\');
                    return Ok(Value::String(match (left.is_empty(), right.is_empty()) {
                        (true, _) => right.to_string(),
                        (_, true) => left.to_string(),
                        _ => format!("{left}/{right}"),
                    }));
                }
                "cwd" => {
                    return std::env::current_dir()
                        .map(|path| Value::String(path.to_string_lossy().into_owned()))
                        .map_err(|error| RuntimeError::Error(format!("'cwd' failed: {error}")));
                }
                "file_exists" => {
                    let path = self.eval_arg(&args[0], env)?;
                    let Value::String(path) = path else {
                        return Err(RuntimeError::Error(
                            "'file_exists' expects a String path".to_string(),
                        ));
                    };
                    return Ok(Value::Bool(std::path::Path::new(&path).is_file()));
                }
                "char_from_codepoint" => {
                    let codepoint = as_i64(&self.eval_arg(&args[0], env)?)?;
                    let Some(ch) = char::from_u32(codepoint as u32) else {
                        return Err(RuntimeError::Error(format!(
                            "invalid Unicode code point: {codepoint}"
                        )));
                    };
                    return Ok(Value::String(ch.to_string()));
                }
                "hash" => {
                    let value = self.eval_arg(&args[0], env)?;
                    let hash = self.hash_value(&value).ok_or_else(|| {
                        RuntimeError::Error("'hash' supports scalar values, hashable Option/Result/collection values, or records/enums with derive(Hash)".to_string())
                    })?;
                    return Ok(Value::Int(hash as i64));
                }
                "format" => {
                    let template = self.eval_arg(&args[0], env)?;
                    let values = self.eval_arg(&args[1], env)?;
                    let (Value::String(template), Value::List(values)) = (template, values) else {
                        return Err(RuntimeError::Error(
                            "'format' expects a String and a List<String>".to_string(),
                        ));
                    };
                    let values = values.borrow().clone();
                    let mut rendered = String::with_capacity(template.len());
                    let mut chars = template.chars().peekable();
                    let mut index = 0usize;
                    while let Some(ch) = chars.next() {
                        if ch == '{' && chars.peek() == Some(&'}') {
                            chars.next();
                            let Some(Value::String(value)) = values.get(index) else {
                                return Err(RuntimeError::Error(format!(
                                    "'format' needs a value for placeholder {index}"
                                )));
                            };
                            rendered.push_str(value);
                            index += 1;
                        } else {
                            rendered.push(ch);
                        }
                    }
                    return Ok(Value::String(rendered));
                }
                "format_float_value" => {
                    let value = self.eval_arg(&args[0], env)?;
                    let digits = as_i64(&self.eval_arg(&args[1], env)?)?;
                    let Value::Float(value) = value else {
                        return Err(RuntimeError::Error(
                            "'format_float_value' expects a Float and an Int".to_string(),
                        ));
                    };
                    if !(0..=18).contains(&digits) {
                        return Ok(err_value(Value::String(
                            "float precision must be between 0 and 18".to_string(),
                        )));
                    }
                    return Ok(ok_value(Value::String(format!(
                        "{value:.precision$}",
                        precision = digits as usize
                    ))));
                }
                "temperature_point" => {
                    let value = as_f64(&self.eval_arg(&args[0], env)?)?;
                    let Value::String(unit) = self.eval_arg(&args[1], env)? else {
                        return Err(RuntimeError::Error(
                            "'temperature_point' expects a numeric value and a String scale"
                                .to_string(),
                        ));
                    };
                    if !value.is_finite() {
                        return Err(RuntimeError::Error(
                            "'temperature_point' requires a finite value".to_string(),
                        ));
                    }
                    if builtin_temperature_point_unit(&unit).is_none() {
                        return Err(RuntimeError::Error(format!(
                            "'temperature_point' scale must be 'K', 'degC' or 'degF', got '{unit}'"
                        )));
                    }
                    return Ok(Value::TemperaturePoint(value, unit));
                }
                "temperature_point_to" => {
                    let Value::TemperaturePoint(value, from_unit) = self.eval_arg(&args[0], env)?
                    else {
                        return Err(RuntimeError::Error(
                            "'temperature_point_to' expects a TemperaturePoint and a String scale"
                                .to_string(),
                        ));
                    };
                    let Value::String(to_unit) = self.eval_arg(&args[1], env)? else {
                        return Err(RuntimeError::Error(
                            "'temperature_point_to' expects a TemperaturePoint and a String scale"
                                .to_string(),
                        ));
                    };
                    let from = builtin_temperature_point_unit(&from_unit).ok_or_else(|| {
                        RuntimeError::Error(format!(
                            "'temperature_point_to' source has invalid scale '{from_unit}'"
                        ))
                    })?;
                    let to = builtin_temperature_point_unit(&to_unit).ok_or_else(|| {
                        RuntimeError::Error(format!(
                            "'temperature_point_to' scale must be 'K', 'degC' or 'degF', got '{to_unit}'"
                        ))
                    })?;
                    let converted = convert_value_with_role(
                        value,
                        &from,
                        &to,
                        &QuantityRole::Point("Temperature".to_string()),
                    )
                    .map_err(RuntimeError::Error)?;
                    return Ok(Value::TemperaturePoint(converted, to_unit));
                }
                "select" => {
                    let channels = self.eval_arg(&args[0], env)?;
                    let Value::List(channels) = channels else {
                        return Err(RuntimeError::Error(
                            "'select' expects a List<Channel<T>>".to_string(),
                        ));
                    };
                    let channels = channels.borrow().clone();
                    if channels.is_empty() {
                        return Err(RuntimeError::Error(
                            "'select' expects at least one channel".to_string(),
                        ));
                    }
                    loop {
                        self.check_task_cancellation()?;
                        for channel in &channels {
                            let Value::Channel(state) = channel else {
                                return Err(RuntimeError::Error(
                                    "'select' expects a List<Channel<T>>".to_string(),
                                ));
                            };
                            let mut state = state.borrow_mut();
                            if let Some(value) = state.queue.pop_front() {
                                if let Some(ptr) = Self::record_ptr(&value) {
                                    self.moved.remove(&ptr);
                                }
                                return Ok(some_value(value));
                            }
                            if state.closed {
                                return Ok(none_value());
                            }
                        }
                        self.wait_step(
                            tasks::Wait::Select(channels.clone()),
                            "select would block: no runnable task remains",
                        )?;
                    }
                }
                // The interpreter already uses Rc-backed identity for
                // records and collections. Cloning a Value therefore creates
                // the same logical alias as native retain; drop is a
                // deliberate no-op here because Rust releases the temporary
                // Value at the end of this call.
                "clone" => {
                    return Ok(self.eval_arg(&args[0], env)?);
                }
                "drop" => {
                    let _ = self.eval_arg(&args[0], env)?;
                    return Ok(Value::Void);
                }
                "sum" => {
                    let v = self.eval_arg(&args[0], env)?;
                    return match v {
                        Value::List(state) => sum_values(&state.borrow()),
                        other => Err(RuntimeError::Error(format!(
                            "'sum' expects a List, got '{other}'"
                        ))),
                    };
                }
                "read_file" => {
                    let path = self.eval_arg(&args[0], env)?;
                    let Value::String(path) = path else {
                        return Err(RuntimeError::Error(
                            "'read_file' expects a String path".to_string(),
                        ));
                    };
                    return Ok(match fs::read_to_string(&path) {
                        Ok(contents) => ok_value(Value::String(contents)),
                        Err(error) => err_value(Value::String(file_error_text(&error))),
                    });
                }
                "write_file" => {
                    let path = self.eval_arg(&args[0], env)?;
                    let contents = self.eval_arg(&args[1], env)?;
                    let (Value::String(path), Value::String(contents)) = (path, contents) else {
                        return Err(RuntimeError::Error(
                            "'write_file' expects a String path and String contents".to_string(),
                        ));
                    };
                    return Ok(match fs::write(&path, contents) {
                        Ok(()) => ok_value(Value::Void),
                        Err(error) => err_value(Value::String(file_error_text(&error))),
                    });
                }
                "parse_csv" => {
                    let text = self.eval_arg(&args[0], env)?;
                    let Value::String(text) = text else {
                        return Err(RuntimeError::Error(
                            "'parse_csv' expects a String".to_string(),
                        ));
                    };
                    return Ok(strings::csv_value(&text));
                }
                "parse_int" => {
                    let text = self.eval_arg(&args[0], env)?;
                    let Value::String(text) = text else {
                        return Err(RuntimeError::Error(
                            "'parse_int' expects a String".to_string(),
                        ));
                    };
                    return Ok(match text.parse::<i64>() {
                        Ok(value) => ok_value(Value::Int(value)),
                        Err(error) => err_value(Value::String(error.to_string())),
                    });
                }
                "Weak" if !self.functions.contains_key("Weak") => {
                    return match self.eval_arg(&args[0], env)? {
                        Value::Record(type_name, data) => {
                            Ok(Value::Weak(Rc::downgrade(&data), type_name))
                        }
                        other => Err(RuntimeError::Error(format!(
                            "'Weak' only refers to records, not '{other}'"
                        ))),
                    };
                }
                "panic" => {
                    let message = self.eval_arg(&args[0], env)?;
                    return Err(RuntimeError::Error(format!("panic: {message}")));
                }
                "assert" => {
                    let condition = self.eval_arg(&args[0], env)?;
                    if !truthy(&condition) {
                        return Err(RuntimeError::Error("assertion failed".to_string()));
                    }
                    return Ok(Value::Void);
                }
                "assert_eq" => {
                    let left = self.eval_arg(&args[0], env)?;
                    let right = self.eval_arg(&args[1], env)?;
                    let equal = self.eval_binary(BinOp::Eq, left.clone(), right.clone(), env)?;
                    if !truthy(&equal) {
                        return Err(RuntimeError::Error(format!(
                            "assertion failed: left = {left}, right = {right}"
                        )));
                    }
                    return Ok(Value::Void);
                }
                _ => {}
            }
            if let Some(enum_name) = self.variant_to_enum.get(name).cloned() {
                return self.construct_variant(&enum_name, name, args, env, explicit_type_args);
            }
            // Regression / distributions on Array<Float> (a user function of the same name wins, above).
            if regress::is_regress(name, args.len()) {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval_arg(arg, env)?);
                }
                return regress::call(name, &values);
            }
            // Math builtins (a user function of the same name wins, above).
            if math::is_math(name, args.len()) {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval_arg(arg, env)?);
                }
                return math::call(name, &values);
            }
            // Array constructors (a user function of the same name wins, above).
            match (name.as_str(), args.len()) {
                ("rng", 1) => {
                    let seed = as_i64(&self.eval_arg(&args[0], env)?)?;
                    return Ok(Value::Rng(Rc::new(RefCell::new(rng::RngState::new(seed)))));
                }
                ("where", 3) => {
                    let mask = self.eval_arg(&args[0], env)?;
                    let a = self.eval_arg(&args[1], env)?;
                    let b = self.eval_arg(&args[2], env)?;
                    return array::where_select(&mask, &a, &b);
                }
                ("cov", 2) | ("corr", 2) => {
                    let a = self.eval_arg(&args[0], env)?;
                    let b = self.eval_arg(&args[1], env)?;
                    return array::cov_corr(name, &a, &b);
                }
                ("array", 1) => {
                    let list = self.eval_arg(&args[0], env)?;
                    let made = array::from_list(&list)?;
                    return Ok(qarray::from_quantities(&made)?.unwrap_or(made));
                }
                ("zeros", 1) | ("ones", 1) => {
                    let shape = self.eval_arg(&args[0], env)?;
                    return array::full(
                        &shape,
                        Value::Float(if name == "ones" { 1.0 } else { 0.0 }),
                    );
                }
                ("full", 2) => {
                    let shape = self.eval_arg(&args[0], env)?;
                    let value = self.eval_arg(&args[1], env)?;
                    return array::full(&shape, value);
                }
                ("arange", 2) => {
                    let start = as_i64(&self.eval_arg(&args[0], env)?)?;
                    let stop = as_i64(&self.eval_arg(&args[1], env)?)?;
                    return array::arange(start, stop);
                }
                ("linspace", 3) => {
                    let a = as_f64(&self.eval_arg(&args[0], env)?)?;
                    let b = as_f64(&self.eval_arg(&args[1], env)?)?;
                    let n = as_i64(&self.eval_arg(&args[2], env)?)?;
                    return array::linspace(a, b, n);
                }
                _ => {}
            }
        }
        if let Expr::FieldAccess(obj, method) = callee.unlocated() {
            let receiver = self.eval_expr(obj, env)?;
            if method == "to_string" {
                return Ok(Value::String(self.text_of(&receiver, env)?));
            }
            if let Value::Quantity(v, dimension, unit) = &receiver {
                if args.is_empty() && method == "value" {
                    return Ok(Value::Float(*v));
                }
                if args.is_empty() && method == "unit" {
                    return Ok(Value::String(unit.clone()));
                }
                if args.is_empty() && method == "unit_scale" {
                    let scale = crate::types::resolve_unit_factor(unit).map_err(unit_error)?;
                    return Ok(Value::Float(scale));
                }
                if args.is_empty() && method == "dimension_key" {
                    return Ok(Value::String(dim_to_string(dimension)));
                }
            }
            if method == "length" {
                if let Value::List(state) = &receiver {
                    return Ok(Value::Int(state.borrow().len() as i64));
                }
            }
            if let Value::List(state) = &receiver {
                if let Some(result) = self.list_method(state, method, callee, args, env) {
                    return result;
                }
                match method.as_str() {
                    "join" => {
                        let sep = self.eval_arg(&args[0], env)?;
                        let Value::String(sep) = sep else {
                            return Err(RuntimeError::Error(
                                "'join' expects a String separator".to_string(),
                            ));
                        };
                        return strings::join(&state.borrow(), &sep);
                    }
                    "push" => {
                        let item = self.eval_arg(&args[0], env)?;
                        state.borrow_mut().push(item);
                        return Ok(Value::Void);
                    }
                    "set" => {
                        let index = as_i64(&self.eval_arg(&args[0], env)?)?;
                        let item = self.eval_arg(&args[1], env)?;
                        let mut items = state.borrow_mut();
                        let slot = usize::try_from(index)
                            .ok()
                            .and_then(|index| items.get_mut(index))
                            .ok_or_else(|| {
                                RuntimeError::Error(format!("index out of bounds: {index}"))
                            })?;
                        *slot = item;
                        return Ok(Value::Void);
                    }
                    "remove_at" => {
                        let index = as_i64(&self.eval_arg(&args[0], env)?)?;
                        let index = usize::try_from(index).map_err(|_| {
                            RuntimeError::Error(format!("index out of bounds: {index}"))
                        })?;
                        let mut items = state.borrow_mut();
                        if index >= items.len() {
                            return Err(RuntimeError::Error(format!(
                                "index out of bounds: {index}"
                            )));
                        }
                        return Ok(items.remove(index));
                    }
                    "map" => {
                        let f = self.eval_arg(&args[0], env)?;
                        let items = state.borrow().clone();
                        let mut out = Vec::with_capacity(items.len());
                        for it in items {
                            out.push(self.call_callable(f.clone(), vec![it], env)?);
                        }
                        return Ok(Value::List(Rc::new(RefCell::new(out))));
                    }
                    "filter" => {
                        let f = self.eval_arg(&args[0], env)?;
                        let items = state.borrow().clone();
                        let mut out = Vec::new();
                        for it in items {
                            if truthy(&self.call_callable(f.clone(), vec![it.clone()], env)?) {
                                out.push(it);
                            }
                        }
                        return Ok(Value::List(Rc::new(RefCell::new(out))));
                    }
                    "fold" => {
                        let mut acc = self.eval_arg(&args[0], env)?;
                        let f = self.eval_arg(&args[1], env)?;
                        let items = state.borrow().clone();
                        for it in items {
                            acc = self.call_callable(f.clone(), vec![acc, it], env)?;
                        }
                        return Ok(acc);
                    }
                    "find" => {
                        let f = self.eval_arg(&args[0], env)?;
                        let items = state.borrow().clone();
                        for it in items {
                            if truthy(&self.call_callable(f.clone(), vec![it.clone()], env)?) {
                                return Ok(some_value(it));
                            }
                        }
                        return Ok(none_value());
                    }
                    "any" => {
                        let f = self.eval_arg(&args[0], env)?;
                        let items = state.borrow().clone();
                        for it in items {
                            if truthy(&self.call_callable(f.clone(), vec![it], env)?) {
                                return Ok(Value::Bool(true));
                            }
                        }
                        return Ok(Value::Bool(false));
                    }
                    "all" => {
                        let f = self.eval_arg(&args[0], env)?;
                        let items = state.borrow().clone();
                        for it in items {
                            if !truthy(&self.call_callable(f.clone(), vec![it], env)?) {
                                return Ok(Value::Bool(false));
                            }
                        }
                        return Ok(Value::Bool(true));
                    }
                    "count" => return Ok(Value::Int(state.borrow().len() as i64)),
                    _ => {}
                }
            }
            if let Value::Map(state) = &receiver {
                match method.as_str() {
                    "get" => {
                        let k = self.eval_arg(&args[0], env)?;
                        if let Some(index) = self.map_find(state, &k, env)? {
                            return Ok(some_value(state.borrow().entries[index].1.clone()));
                        }
                        return Ok(none_value());
                    }
                    "contains_key" => {
                        let k = self.eval_arg(&args[0], env)?;
                        return Ok(Value::Bool(self.map_find(state, &k, env)?.is_some()));
                    }
                    "keys" => {
                        return Ok(Value::List(Rc::new(RefCell::new(
                            state.borrow().iter().map(|(k, _)| k.clone()).collect(),
                        ))))
                    }
                    "values" => {
                        return Ok(Value::List(Rc::new(RefCell::new(
                            state.borrow().iter().map(|(_, v)| v.clone()).collect(),
                        ))))
                    }
                    "count" => return Ok(Value::Int(state.borrow().len() as i64)),
                    "set" => {
                        let k = self.eval_arg(&args[0], env)?;
                        let v = self.eval_arg(&args[1], env)?;
                        let found = self.map_find(state, &k, env)?;
                        let hash = self.index_hash(&k);
                        match found {
                            Some(i) => {
                                // An equal key usually hashes the same, so the
                                // index stays valid.
                                let previous = state.borrow().entries[i].0.clone();
                                let moved = self.index_hash(&previous) != hash;
                                state.borrow_mut().entries[i] = (k, v);
                                if moved {
                                    self.reindex_map(state);
                                }
                            }
                            None => state.borrow_mut().append(k, v, hash),
                        }
                        return Ok(Value::Void);
                    }
                    "remove" => {
                        let k = self.eval_arg(&args[0], env)?;
                        let Some(index) = self.map_find(state, &k, env)? else {
                            return Ok(none_value());
                        };
                        let value = state.borrow().entries[index].1.clone();
                        state.borrow_mut().entries.remove(index);
                        self.reindex_map(state);
                        return Ok(some_value(value));
                    }
                    _ => {}
                }
            }
            if let Value::String(text) = &receiver {
                if strings::STRING_METHODS.contains(&method.as_str()) {
                    let mut values = Vec::with_capacity(args.len());
                    for arg in args {
                        values.push(self.eval_arg(arg, env)?);
                    }
                    if let Some(result) = strings::call_method(text, method, &values) {
                        return result;
                    }
                }
            }
            if let Value::Rng(state) = &receiver {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval_arg(arg, env)?);
                }
                return rng::call_method(&mut state.borrow_mut(), method, &values);
            }
            if let Value::Array(state) = &receiver {
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval_arg(arg, env)?);
                }
                let unit = state.borrow().unit.clone();
                return match unit {
                    Some(unit) => qarray::call_method(state, &unit, method, values),
                    None => array::call_method(state, method, values),
                };
            }
            if let Value::Set(state) = &receiver {
                match method.as_str() {
                    "contains" => {
                        let x = self.eval_arg(&args[0], env)?;
                        return Ok(Value::Bool(self.set_find(state, &x, env)?.is_some()));
                    }
                    "count" => return Ok(Value::Int(state.borrow().len() as i64)),
                    "to_list" => {
                        let items = state.borrow().iter().cloned().collect();
                        return Ok(Value::List(Rc::new(RefCell::new(items))));
                    }
                    "add" => {
                        let x = self.eval_arg(&args[0], env)?;
                        if self.set_find(state, &x, env)?.is_none() {
                            let hash = self.index_hash(&x);
                            state.borrow_mut().append(x, hash);
                        }
                        return Ok(Value::Void);
                    }
                    "remove" => {
                        let x = self.eval_arg(&args[0], env)?;
                        if let Some(index) = self.set_find(state, &x, env)? {
                            state.borrow_mut().entries.remove(index);
                            self.reindex_set(state);
                        }
                        return Ok(Value::Void);
                    }
                    _ => {}
                }
            }
            if let Value::EnumInstance(enum_name, variant, fields, _) = &receiver {
                if enum_name == "Option" {
                    match method.as_str() {
                        "is_some" => return Ok(Value::Bool(variant == "Some")),
                        "is_none" => return Ok(Value::Bool(variant == "None")),
                        "unwrap" => {
                            return fields.get("0").cloned().ok_or_else(|| {
                                RuntimeError::Error("called Option.unwrap() on None".to_string())
                            });
                        }
                        "unwrap_or" => {
                            return match fields.get("0").cloned() {
                                Some(value) => Ok(value),
                                None => self.eval_arg(&args[0], env),
                            };
                        }
                        "ok_or" => {
                            return match fields.get("0").cloned() {
                                Some(value) => Ok(ok_value(value)),
                                None => Ok(err_value(self.eval_arg(&args[0], env)?)),
                            };
                        }
                        "map" => {
                            if let Some(value) = fields.get("0").cloned() {
                                let f = self.eval_arg(&args[0], env)?;
                                return Ok(some_value(self.call_callable(f, vec![value], env)?));
                            }
                            return Ok(none_value());
                        }
                        "then" => {
                            if let Some(value) = fields.get("0").cloned() {
                                let f = self.eval_arg(&args[0], env)?;
                                return self.call_callable(f, vec![value], env);
                            }
                            return Ok(none_value());
                        }
                        _ => {}
                    }
                }
                if enum_name == "Result" {
                    match method.as_str() {
                        "is_ok" => return Ok(Value::Bool(variant == "Ok")),
                        "is_err" => return Ok(Value::Bool(variant == "Err")),
                        "unwrap" => {
                            return fields.get("0").cloned().ok_or_else(|| {
                                RuntimeError::Error("called Result.unwrap() on Err".to_string())
                            });
                        }
                        "unwrap_or" => {
                            return match variant.as_str() {
                                "Ok" => Ok(fields.get("0").cloned().unwrap_or(Value::Void)),
                                _ => self.eval_arg(&args[0], env),
                            };
                        }
                        "ok" => {
                            return match variant.as_str() {
                                "Ok" => {
                                    Ok(some_value(fields.get("0").cloned().unwrap_or(Value::Void)))
                                }
                                _ => Ok(none_value()),
                            };
                        }
                        "map" => {
                            if variant == "Ok" {
                                let f = self.eval_arg(&args[0], env)?;
                                let value = fields.get("0").cloned().unwrap_or(Value::Void);
                                return Ok(ok_value(self.call_callable(f, vec![value], env)?));
                            }
                            return Ok(receiver.clone());
                        }
                        "map_err" => {
                            if variant == "Err" {
                                let f = self.eval_arg(&args[0], env)?;
                                let error = fields.get("0").cloned().unwrap_or(Value::Void);
                                return Ok(err_value(self.call_callable(f, vec![error], env)?));
                            }
                            return Ok(receiver.clone());
                        }
                        "then" => {
                            if variant == "Ok" {
                                let f = self.eval_arg(&args[0], env)?;
                                let value = fields.get("0").cloned().unwrap_or(Value::Void);
                                return self.call_callable(f, vec![value], env);
                            }
                            return Ok(receiver.clone());
                        }
                        _ => {}
                    }
                }
            }
            if let Value::Task(result) = &receiver {
                match method.as_str() {
                    "join" => return self.join_task(result.clone()),
                    "cancel" if args.is_empty() => {
                        let cancelled = self.cancel_task(result);
                        return Ok(Value::Bool(cancelled));
                    }
                    "cancel" => {
                        return Err(RuntimeError::Error(
                            "Method 'cancel' expects 0 argument(s)".to_string(),
                        ));
                    }
                    _ => {}
                }
            }
            if let Value::Weak(target, name) = &receiver {
                if method == "upgrade" && args.is_empty() {
                    return Ok(match target.upgrade() {
                        Some(data) => some_value(Value::Record(name.clone(), data)),
                        None => none_value(),
                    });
                }
            }
            if let Value::Channel(state) = &receiver {
                match method.as_str() {
                    "send" => {
                        if state.borrow().closed {
                            return Err(RuntimeError::Error(
                                "cannot send on a closed channel".to_string(),
                            ));
                        }
                        let v = self.eval_arg(&args[0], env)?;
                        if let Value::Record(name, data) = &v {
                            if self.movable_types.contains(name.as_str()) {
                                if self.moved.len() >= self.moved_sweep_at {
                                    self.moved.retain(|_, record| record.strong_count() > 0);
                                    self.moved_sweep_at =
                                        self.moved.len().saturating_mul(2).max(256);
                                }
                                self.moved
                                    .insert(Rc::as_ptr(data) as usize, Rc::downgrade(data));
                            }
                        }
                        state.borrow_mut().queue.push_back(v);
                        self.wake_channel(state);
                        return Ok(Value::Void);
                    }
                    "receive" => loop {
                        self.check_task_cancellation()?;
                        let popped = state.borrow_mut().queue.pop_front();
                        if let Some(v) = popped {
                            if let Some(ptr) = Self::record_ptr(&v) {
                                self.moved.remove(&ptr);
                            }
                            return Ok(Value::EnumInstance(
                                Name::of("Option"),
                                Name::of("Some"),
                                Fields::single(v),
                                TypeArgs::default(),
                            ));
                        }
                        if state.borrow().closed {
                            return Ok(Value::EnumInstance(
                                Name::of("Option"),
                                Name::of("None"),
                                Fields::default(),
                                TypeArgs::default(),
                            ));
                        }
                        self.wait_step(
                            tasks::Wait::Channel(state.clone()),
                            "channel receive would block: no runnable task remains",
                        )?;
                        self.check_task_cancellation()?;
                    },
                    "close" => {
                        state.borrow_mut().closed = true;
                        self.wake_channel(state);
                        return Ok(Value::Void);
                    }
                    _ => {}
                }
            }
            let declared = self.find_method_for_value(&receiver, method);
            if declared.is_none() {
                if let Some(value) = self.simple_method(&receiver, method, args, env)? {
                    return Ok(value);
                }
            }
            if let Some(f) = declared.or_else(|| self.built_in_method(&receiver, method)) {
                if args.iter().any(|a| matches!(a, Arg::Named(..)))
                    || args.len() + 1 < f.params.len()
                {
                    return self.call_with_receiver(&f, Some(receiver), args, env.clone());
                }
                let mut values = vec![receiver];
                for a in args {
                    values.push(self.eval_arg(a, env)?);
                }
                return self.call_user_function(&f, values, env.clone());
            }
            // A field that holds a function is called like a method.
            if let Value::Record(_, data) = &receiver {
                let held = fields_get(&data.borrow(), method).cloned();
                if let Some(held @ Value::Closure(..)) = held {
                    let mut values = Vec::with_capacity(args.len());
                    for a in args {
                        values.push(self.eval_arg(a, env)?);
                    }
                    return self.call_callable(held, values, env);
                }
            }
            return Err(RuntimeError::Error(format!(
                "no method '{method}' for type '{}'",
                type_name_of(&receiver)
            )));
        }
        let callee_v = self.eval_expr(callee, env)?;
        match callee_v {
            Value::Closure(params, body, captured) => {
                let call_env = captured.child();
                for (p, a) in params.iter().zip(args.iter()) {
                    call_env.define(p, self.eval_arg(a, env)?);
                }
                match self.eval_detached_body(&body, &call_env) {
                    Ok(v) => Ok(v),
                    Err(RuntimeError::Return(v)) => Ok(v),
                    other => other,
                }
            }
            other => Err(RuntimeError::Error(format!("'{other}' is not callable"))),
        }
    }

    fn construct_variant(
        &mut self,
        enum_name: &str,
        variant_name: &str,
        args: &[Arg],
        env: &Env,
        explicit_type_args: Option<&[Type]>,
    ) -> EvalResult {
        let field_names: Vec<Option<Name>> = self
            .enums
            .get(enum_name)
            .and_then(|e| e.variants.iter().find(|v| v.name == variant_name))
            .map(|v| {
                v.fields
                    .iter()
                    .map(|f| f.name.as_deref().map(Name::of))
                    .collect()
            })
            .unwrap_or_default();
        let mut fields: Vec<(Name, Value)> = Vec::with_capacity(args.len());
        for (i, arg) in args.iter().enumerate() {
            match arg {
                Arg::Named(fname, e) => {
                    let value = self.eval_expr(e, env)?;
                    fields_set(&mut fields, fname, value);
                }
                Arg::Positional(e) => {
                    let value = self.eval_expr(e, env)?;
                    match field_names.get(i) {
                        Some(Some(name)) => fields_set(&mut fields, name, value),
                        _ => fields_set(&mut fields, &i.to_string(), value),
                    }
                }
            }
        }
        // Named arguments can come in any order; the value keeps the declared one.
        if fields.len() > 1 {
            fields.sort_by_key(|(name, _)| {
                field_names
                    .iter()
                    .position(|declared| declared.as_ref() == Some(name))
                    // A field without a name is stored under its position.
                    .or_else(|| name.parse().ok())
            });
        }
        let type_args = explicit_type_args
            .map(|args| args.to_vec())
            .unwrap_or_else(|| self.infer_enum_type_args(enum_name, variant_name, &fields));
        Ok(Value::EnumInstance(
            Name::of(enum_name),
            Name::of(variant_name),
            Fields::new(fields),
            TypeArgs::new(type_args),
        ))
    }

    fn eval_arg(&mut self, arg: &Arg, env: &Env) -> EvalResult {
        match arg {
            Arg::Positional(e) | Arg::Named(_, e) => self.eval_expr(e, env),
        }
    }

    fn eval_method(&mut self, obj: &Expr, field: &str, _args: &[Expr], env: &Env) -> EvalResult {
        let v = self.eval_expr(obj, env)?;
        match (field, &v) {
            ("length", Value::List(state)) => Ok(Value::Int(state.borrow().len() as i64)),
            (_, Value::Record(_, data)) => fields_get(&data.borrow(), field)
                .cloned()
                .ok_or_else(|| RuntimeError::Error(format!("'{v}' has no field '{field}'"))),
            (_, Value::EnumInstance(_, _, fields, _)) => fields
                .get(field)
                .cloned()
                .ok_or_else(|| RuntimeError::Error(format!("'{v}' has no field '{field}'"))),
            _ => Err(RuntimeError::Error(format!(
                "'{v}' has no field/method '{field}'"
            ))),
        }
    }
}

fn pattern_field_value<'a>(fields: &'a Fields, name: &str, position: usize) -> Option<&'a Value> {
    if let Some(index) = name
        .strip_prefix('@')
        .and_then(|index| index.parse::<usize>().ok())
    {
        // The fields are in their declared order, whether they have names or not.
        return fields.as_slice().get(index).map(|(_, value)| value);
    }
    fields
        .get(name)
        .or_else(|| fields.get(&position.to_string()))
}

fn value_type_name(v: &Value) -> String {
    type_name_of(v).to_string()
}

fn type_name_of(v: &Value) -> &str {
    match v {
        Value::Record(name, _) => name,
        Value::EnumInstance(name, _, _, _) => name,
        Value::List(_) => "List",
        Value::Int(_) => "Int",
        Value::Sized(_, kind) => kind.name(),
        Value::F32(_) => "Float32",
        Value::Array(_) => "Array",
        Value::Rng(_) => "Rng",
        Value::Float(_) => "Float",
        Value::Bool(_) => "Bool",
        Value::Char(_) => "Char",
        Value::String(_) => "String",
        Value::Quantity(..) => "Quantity",
        Value::TemperaturePoint(..) => "TemperaturePoint",
        Value::Closure(..) => "Function",
        Value::Task(_) => "Task",
        Value::Channel(_) => "Channel",
        Value::Weak(..) => "Weak",
        Value::Map(_) => "Map",
        Value::Set(_) => "Set",
        Value::Void => "Void",
    }
}

fn dimension_to_type(dimension: &Dimension) -> Type {
    if dimension.len() == 1 {
        if let Some((name, exponent)) = dimension.iter().next() {
            if *exponent == 1 {
                return Type::Named(name.clone(), Vec::new());
            }
        }
    }
    Type::Named(dim_to_string(dimension), Vec::new())
}

fn applied_type_args_match(actual: &[Type], implementation: &RuntimeImpl) -> bool {
    let generic_names: HashSet<String> = implementation
        .generics
        .iter()
        .map(|generic| generic.name.clone())
        .collect();
    if actual.is_empty()
        && !implementation.type_args.is_empty()
        && implementation
            .type_args
            .iter()
            .all(|pattern| type_pattern_is_generic(pattern, &generic_names))
    {
        return true;
    }
    if actual.len() != implementation.type_args.len() {
        return false;
    }
    let mut substitutions = HashMap::new();
    implementation
        .type_args
        .iter()
        .zip(actual.iter())
        .all(|(pattern, actual)| {
            type_pattern_matches(pattern, actual, &generic_names, &mut substitutions)
        })
}

fn type_pattern_is_generic(pattern: &Type, generic_names: &HashSet<String>) -> bool {
    match pattern {
        Type::Named(name, args) if args.is_empty() => generic_names.contains(name),
        Type::Named(_, args) => args
            .iter()
            .all(|arg| type_pattern_is_generic(arg, generic_names)),
        Type::Mul(left, right) | Type::Div(left, right) => {
            type_pattern_is_generic(left, generic_names)
                && type_pattern_is_generic(right, generic_names)
        }
        Type::Pow(base, _) => type_pattern_is_generic(base, generic_names),
        Type::Fn(params, return_type) => {
            params
                .iter()
                .all(|param| type_pattern_is_generic(param, generic_names))
                && type_pattern_is_generic(return_type, generic_names)
        }
        Type::Dyn(_) => false,
    }
}

fn type_pattern_matches(
    pattern: &Type,
    actual: &Type,
    generic_names: &HashSet<String>,
    substitutions: &mut HashMap<String, Type>,
) -> bool {
    match (pattern, actual) {
        (Type::Named(name, args), actual) if args.is_empty() && generic_names.contains(name) => {
            match substitutions.get(name) {
                Some(previous) => previous == actual,
                None => {
                    substitutions.insert(name.clone(), actual.clone());
                    true
                }
            }
        }
        (Type::Named(pattern_name, pattern_args), Type::Named(actual_name, actual_args)) => {
            pattern_name == actual_name
                && pattern_args.len() == actual_args.len()
                && pattern_args
                    .iter()
                    .zip(actual_args)
                    .all(|(pattern, actual)| {
                        type_pattern_matches(pattern, actual, generic_names, substitutions)
                    })
        }
        (Type::Mul(pattern_left, pattern_right), Type::Mul(actual_left, actual_right))
        | (Type::Div(pattern_left, pattern_right), Type::Div(actual_left, actual_right)) => {
            type_pattern_matches(pattern_left, actual_left, generic_names, substitutions)
                && type_pattern_matches(pattern_right, actual_right, generic_names, substitutions)
        }
        (Type::Pow(pattern_base, pattern_exponent), Type::Pow(actual_base, actual_exponent)) => {
            pattern_exponent == actual_exponent
                && type_pattern_matches(pattern_base, actual_base, generic_names, substitutions)
        }
        (Type::Fn(pattern_params, pattern_return), Type::Fn(actual_params, actual_return)) => {
            pattern_params.len() == actual_params.len()
                && pattern_params
                    .iter()
                    .zip(actual_params)
                    .all(|(pattern, actual)| {
                        type_pattern_matches(pattern, actual, generic_names, substitutions)
                    })
                && type_pattern_matches(pattern_return, actual_return, generic_names, substitutions)
        }
        (Type::Dyn(pattern_traits), Type::Dyn(actual_traits)) => pattern_traits == actual_traits,
        _ => false,
    }
}

fn operator_method_name(op: BinOp) -> Option<&'static str> {
    match op {
        BinOp::Add => Some("add"),
        BinOp::Sub => Some("sub"),
        BinOp::Mul => Some("mul"),
        BinOp::Div => Some("div"),
        BinOp::Eq => Some("equals"),
        _ => None,
    }
}

fn ordering_to_i32(v: &Value) -> i32 {
    match v {
        Value::EnumInstance(_, variant, _, _) if variant == "Less" => -1,
        Value::EnumInstance(_, variant, _, _) if variant == "Greater" => 1,
        _ => 0,
    }
}

fn ordering_matches(op: BinOp, ordering: &Value) -> Result<bool, RuntimeError> {
    let Value::EnumInstance(_, variant, _, _) = ordering else {
        return Err(RuntimeError::Error(format!(
            "'compare' must return an Ordering, got '{ordering}'"
        )));
    };
    Ok(matches!(
        (op, variant.as_str()),
        (BinOp::Lt, "Less")
            | (BinOp::Gt, "Greater")
            | (BinOp::LtEq, "Less")
            | (BinOp::LtEq, "Equal")
            | (BinOp::GtEq, "Greater")
            | (BinOp::GtEq, "Equal")
    ))
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Int(x), Value::Float(y)) | (Value::Float(y), Value::Int(x)) => *x as f64 == *y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Char(x), Value::Char(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        _ => false,
    }
}

/// The text of a failed `read_file`/`write_file`, as the native runtime reports it (C's `strerror`), so that
/// both backends give a program the same message.
fn file_error_text(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "No such file or directory".to_string(),
        std::io::ErrorKind::PermissionDenied => "Permission denied".to_string(),
        _ => {
            // Elsewhere Rust prints the same `strerror` text followed by the error number.
            let text = error.to_string();
            match text.rfind(" (os error ") {
                Some(end) => text[..end].to_string(),
                None => text,
            }
        }
    }
}

fn some_value(v: Value) -> Value {
    Value::EnumInstance(
        Name::of("Option"),
        Name::of("Some"),
        Fields::single(v),
        TypeArgs::default(),
    )
}

fn none_value() -> Value {
    Value::EnumInstance(
        Name::of("Option"),
        Name::of("None"),
        Fields::default(),
        TypeArgs::default(),
    )
}

fn ok_value(v: Value) -> Value {
    Value::EnumInstance(
        Name::of("Result"),
        Name::of("Ok"),
        Fields::single(v),
        TypeArgs::default(),
    )
}

fn err_value(v: Value) -> Value {
    Value::EnumInstance(
        Name::of("Result"),
        Name::of("Err"),
        Fields::single(v),
        TypeArgs::default(),
    )
}

/// `Int` arithmetic is checked: a result that does not fit in 64 bits stops the
/// program instead of wrapping (design note 19).
fn int_result(value: Option<i64>, a: i64, op: &str, b: i64) -> Result<Value, RuntimeError> {
    value.map(Value::Int).ok_or_else(|| {
        RuntimeError::Error(format!(
            "integer overflow: {a} {op} {b} does not fit in Int"
        ))
    })
}

fn sum_values(items: &[Value]) -> EvalResult {
    let mut acc: Option<Value> = None;
    for item in items {
        acc = Some(match acc {
            None => item.clone(),
            Some(a) => eval_binary_builtin(BinOp::Add, a, item.clone())?,
        });
    }
    Ok(acc.unwrap_or(Value::Int(0)))
}

fn truthy(v: &Value) -> bool {
    matches!(v, Value::Bool(true))
}

fn as_i64(v: &Value) -> Result<i64, RuntimeError> {
    match v {
        Value::Int(n) => Ok(*n),
        Value::F32(n) => Ok(*n as i64),
        Value::Sized(n, _) => i64::try_from(*n)
            .map_err(|_| RuntimeError::Error(format!("integer {n} does not fit in Int"))),
        Value::Float(n) => Ok(*n as i64),
        other => Err(RuntimeError::Error(format!(
            "expected a number, got '{other}'"
        ))),
    }
}

fn as_f64(v: &Value) -> Result<f64, RuntimeError> {
    match v {
        Value::Int(n) => Ok(*n as f64),
        Value::Sized(n, _) => Ok(*n as f64),
        Value::F32(n) => Ok(*n as f64),
        Value::Float(n) => Ok(*n),
        Value::Quantity(n, _, _) => Ok(*n),
        other => Err(RuntimeError::Error(format!(
            "expected a number, got '{other}'"
        ))),
    }
}

/// Arithmetic and comparison on fixed-width integers: never mixes kinds,
/// and every result must fit its type (overflow is a runtime error, not wrap-around).
fn sized_binary(op: BinOp, lv: Value, rv: Value) -> EvalResult {
    use BinOp::*;
    if matches!(op, And | Or) {
        return Ok(Value::Bool(if op == And {
            truthy(&lv) && truthy(&rv)
        } else {
            truthy(&lv) || truthy(&rv)
        }));
    }
    let (a, b, kind) = match (&lv, &rv) {
        (Value::Sized(a, k1), Value::Sized(b, k2)) if k1 == k2 => (*a, *b, *k1),
        (Value::Sized(a, k), Value::Int(b)) => (*a, *b as i128, *k),
        (Value::Int(a), Value::Sized(b, k)) => (*a as i128, *b, *k),
        _ => {
            return Err(RuntimeError::Error(format!(
                "mismatched integer types: '{lv}' and '{rv}'"
            )))
        }
    };
    let overflow = |what: &str| {
        RuntimeError::Error(format!(
            "integer overflow: {a} {what} {b} does not fit in {}",
            kind.name()
        ))
    };
    let checked = |value: Option<i128>, what: &str| match value {
        Some(v) if kind.fits(v) => Ok(Value::Sized(v, kind)),
        _ => Err(overflow(what)),
    };
    match op {
        Add => checked(a.checked_add(b), "+"),
        Sub => checked(a.checked_sub(b), "-"),
        Mul => checked(a.checked_mul(b), "*"),
        Div => {
            if b == 0 {
                Err(RuntimeError::Error("division by zero".to_string()))
            } else {
                checked(a.checked_div(b), "/")
            }
        }
        Rem => {
            if b == 0 {
                Err(RuntimeError::Error("division by zero".to_string()))
            } else {
                checked(a.checked_rem(b), "%")
            }
        }
        Eq => Ok(Value::Bool(a == b)),
        NotEq => Ok(Value::Bool(a != b)),
        Lt => Ok(Value::Bool(a < b)),
        Gt => Ok(Value::Bool(a > b)),
        LtEq => Ok(Value::Bool(a <= b)),
        GtEq => Ok(Value::Bool(a >= b)),
        And | Or => unreachable!(),
    }
}

/// `x as UInt8` / `as Int` / `as Float`: an explicit, range-checked conversion.
fn convert_numeric(value: Value, target: &str) -> EvalResult {
    // A `Float32` converts exactly like the `Float` holding the same value.
    let value = match value {
        Value::F32(f) if target != "Float32" => Value::Float(f as f64),
        other => other,
    };
    if target == "Float32" {
        return match &value {
            Value::Int(n) => Ok(Value::F32(*n as f32)),
            Value::Sized(n, _) => Ok(Value::F32(*n as f32)),
            Value::Float(f) => Ok(Value::F32(*f as f32)),
            Value::F32(f) => Ok(Value::F32(*f)),
            other => Err(RuntimeError::Error(format!(
                "cannot convert '{other}' to Float32"
            ))),
        };
    }
    let integer: Option<i128> = match &value {
        Value::Int(n) => Some(*n as i128),
        Value::Sized(n, _) => Some(*n),
        Value::Float(f) => {
            if !f.is_finite() {
                return Err(RuntimeError::Error(format!(
                    "cannot convert {f} to {target}"
                )));
            }
            if target == "Float" {
                None
            } else {
                Some(f.trunc() as i128)
            }
        }
        other => {
            return Err(RuntimeError::Error(format!(
                "cannot convert '{other}' to {target}"
            )))
        }
    };
    match target {
        "Float" | "Float64" => Ok(Value::Float(match &value {
            Value::Float(f) => *f,
            _ => integer.unwrap() as f64,
        })),
        "Int" | "Int64" => {
            let n = integer.unwrap();
            i64::try_from(n)
                .map(Value::Int)
                .map_err(|_| RuntimeError::Error(format!("value {n} does not fit in Int")))
        }
        other => {
            let kind = IntKind::from_name(other).expect("checked by the caller");
            let n = integer.unwrap();
            if kind.fits(n) {
                Ok(Value::Sized(n, kind))
            } else {
                Err(RuntimeError::Error(format!(
                    "value {n} does not fit in {}",
                    kind.name()
                )))
            }
        }
    }
}

/// Single-precision arithmetic: both operands must be `Float32` (the checker
/// guarantees it), and every operation rounds to `f32`.
fn f32_binary(op: BinOp, lv: Value, rv: Value) -> EvalResult {
    use BinOp::*;
    if matches!(op, And | Or) {
        return Ok(Value::Bool(if op == And {
            truthy(&lv) && truthy(&rv)
        } else {
            truthy(&lv) || truthy(&rv)
        }));
    }
    let (Value::F32(a), Value::F32(b)) = (&lv, &rv) else {
        return Err(RuntimeError::Error(format!(
            "mismatched float types: '{lv}' and '{rv}'"
        )));
    };
    let (a, b) = (*a, *b);
    Ok(match op {
        Add => Value::F32(a + b),
        Sub => Value::F32(a - b),
        Mul => Value::F32(a * b),
        Div => Value::F32(a / b),
        Rem => Value::F32(a % b),
        Eq => Value::Bool(a == b),
        NotEq => Value::Bool(a != b),
        Lt => Value::Bool(a < b),
        Gt => Value::Bool(a > b),
        LtEq => Value::Bool(a <= b),
        GtEq => Value::Bool(a >= b),
        And | Or => unreachable!(),
    })
}

/// The `Int` operators that cannot fail. Overflow, division and everything else take the general path, which
/// reports them.
#[inline]
fn int_fast_path(op: BinOp, a: i64, b: i64) -> Option<Value> {
    Some(match op {
        BinOp::Add => Value::Int(a.checked_add(b)?),
        BinOp::Sub => Value::Int(a.checked_sub(b)?),
        BinOp::Mul => Value::Int(a.checked_mul(b)?),
        BinOp::Lt => Value::Bool(a < b),
        BinOp::Gt => Value::Bool(a > b),
        BinOp::LtEq => Value::Bool(a <= b),
        BinOp::GtEq => Value::Bool(a >= b),
        BinOp::Eq => Value::Bool(a == b),
        BinOp::NotEq => Value::Bool(a != b),
        _ => return None,
    })
}

fn eval_binary_builtin(op: BinOp, lv: Value, rv: Value) -> EvalResult {
    use BinOp::*;
    if matches!(lv, Value::TemperaturePoint(..)) || matches!(rv, Value::TemperaturePoint(..)) {
        return affine_temperature_binary(op, &lv, &rv);
    }
    if matches!(lv, Value::Array(_)) || matches!(rv, Value::Array(_)) {
        if let Some(result) = qarray::binary(op, &lv, &rv) {
            return result;
        }
        return array::binary(op, lv, rv);
    }
    if matches!(lv, Value::Sized(..)) || matches!(rv, Value::Sized(..)) {
        return sized_binary(op, lv, rv);
    }
    if matches!(lv, Value::F32(_)) || matches!(rv, Value::F32(_)) {
        return f32_binary(op, lv, rv);
    }
    match op {
        Add | Sub => match (&lv, &rv) {
            (Value::Quantity(a, d1, u1), Value::Quantity(b, d2, u2)) => {
                if d1 != d2 {
                    return Err(RuntimeError::Error(format!(
                        "Invalid dimensional operation: {} vs {}",
                        dim_to_string(d1),
                        dim_to_string(d2)
                    )));
                }
                let converted_b = convert(*b, u2, u1)?;
                let result = if op == Add { a + converted_b } else { a - converted_b };
                Ok(Value::Quantity(result, d1.clone(), u1.clone()))
            }
            (Value::Quantity(..), _) | (_, Value::Quantity(..)) => Err(RuntimeError::Error(
                "cannot combine a Quantity with a plain scalar without an explicit unit ('as <unit>')".to_string(),
            )),
            (Value::String(a), Value::String(b)) if op == Add => Ok(Value::String(format!("{a}{b}"))),
            (Value::Int(a), Value::Int(b)) => {
                if op == Add {
                    int_result(a.checked_add(*b), *a, "+", *b)
                } else {
                    int_result(a.checked_sub(*b), *a, "-", *b)
                }
            }
            _ => {
                let a = as_f64(&lv)?;
                let b = as_f64(&rv)?;
                Ok(Value::Float(if op == Add { a + b } else { a - b }))
            }
        },
        Mul | Div => match (&lv, &rv) {
            (Value::Quantity(a, d1, u1), Value::Quantity(b, d2, u2)) => {
                let combined_dim = if op == Mul { dim_mul(d1, d2) } else { dim_div(d1, d2) };
                if op == Div && dim_is_dimensionless(&combined_dim) {
                    let converted_b = convert(*b, u2, u1)?;
                    Ok(Value::Float(a / converted_b))
                } else {
                    quantity_product(*a, u1, *b, u2, combined_dim, op == Div)
                }
            }
            (Value::Quantity(a, d, u), scalar) if op == Mul || op == Div => {
                let s = as_f64(scalar)?;
                let value = if op == Mul { a * s } else { a / s };
                Ok(Value::Quantity(value, d.clone(), u.clone()))
            }
            (scalar, Value::Quantity(a, d, u)) if op == Mul => {
                let s = as_f64(scalar)?;
                Ok(Value::Quantity(s * a, d.clone(), u.clone()))
            }
            (scalar, Value::Quantity(a, d, u)) if op == Div => {
                let s = as_f64(scalar)?;
                // `2 / (3 km/m)`: cancelling units leave a scale that applies too.
                let (scale, unit) = unit_combine("", u, true).map_err(unit_error)?;
                let mut value = s / a;
                if scale != 1.0 {
                    value *= scale;
                }
                Ok(Value::Quantity(value, Box::new(dim_pow(d, -1)), unit))
            }
            // `Int / Int` is integer division (truncating), matching the type
            // checker, which types it `Int` — the runtime used to return a
            // `Float` here, contradicting the static type.
            (Value::Int(a), Value::Int(b)) => {
                if op == Mul {
                    int_result(a.checked_mul(*b), *a, "*", *b)
                } else if *b == 0 {
                    Err(RuntimeError::Error("division by zero".to_string()))
                } else {
                    int_result(a.checked_div(*b), *a, "/", *b)
                }
            }
            _ => {
                let a = as_f64(&lv)?;
                let b = as_f64(&rv)?;
                Ok(Value::Float(if op == Mul { a * b } else { a / b }))
            }
        },
        Rem => match (&lv, &rv) {
            (Value::Quantity(..), _) | (_, Value::Quantity(..)) => {
                Err(RuntimeError::Error("the '%' operator does not apply to quantities".to_string()))
            }
            (Value::Int(a), Value::Int(b)) => {
                if *b == 0 {
                    Err(RuntimeError::Error("division by zero".to_string()))
                } else {
                    Ok(Value::Int(a.wrapping_rem(*b)))
                }
            }
            _ => Ok(Value::Float(as_f64(&lv)? % as_f64(&rv)?)),
        },
        Eq | NotEq | Lt | Gt | LtEq | GtEq => {
            // IEEE 754: a comparison with NaN is unordered, so only `!=` is true. The native backend
            // already compiles to C comparisons; without this the interpreter reported NaN == NaN.
            if is_nan_value(&lv) || is_nan_value(&rv) {
                return Ok(Value::Bool(op == NotEq));
            }
            let ordering = compare(&lv, &rv)?;
            Ok(Value::Bool(match op {
                Eq => ordering == 0,
                NotEq => ordering != 0,
                Lt => ordering < 0,
                Gt => ordering > 0,
                LtEq => ordering <= 0,
                GtEq => ordering >= 0,
                _ => unreachable!(),
            }))
        }
        And => Ok(Value::Bool(truthy(&lv) && truthy(&rv))),
        Or => Ok(Value::Bool(truthy(&lv) || truthy(&rv))),
    }
}

fn role_aware_temperature(value: &Value) -> Result<RoleAwareQuantity, RuntimeError> {
    let temperature = resolve_unit_expr("K").map_err(unit_error)?;
    match value {
        Value::TemperaturePoint(value, unit) => {
            let definition = builtin_temperature_point_unit(unit).ok_or_else(|| {
                RuntimeError::Error(format!("unknown absolute temperature scale '{unit}'"))
            })?;
            Ok(RoleAwareQuantity {
                value: *value,
                unit: definition,
                role: QuantityRole::Point("Temperature".to_string()),
            })
        }
        Value::Quantity(value, dimension, unit) if **dimension == temperature => {
            let scale = resolve_unit_factor(unit).map_err(unit_error)?;
            Ok(RoleAwareQuantity {
                value: *value,
                unit: UnitDefinition::linear((**dimension).clone(), scale),
                role: QuantityRole::Linear,
            })
        }
        Value::Quantity(_, dimension, _) => Err(RuntimeError::Error(format!(
            "TemperaturePoint arithmetic requires a Temperature interval, got {}",
            dim_to_string(dimension)
        ))),
        other => Err(RuntimeError::Error(format!(
            "TemperaturePoint arithmetic requires another point or a Temperature interval, got '{}'",
            value_type_name(other)
        ))),
    }
}

fn affine_temperature_binary(op: BinOp, left: &Value, right: &Value) -> EvalResult {
    use BinOp::*;
    let left_value = role_aware_temperature(left)?;
    let right_value = role_aware_temperature(right)?;
    match op {
        Add | Sub => {
            let operation = if op == Add {
                QuantityArithmetic::Add
            } else {
                QuantityArithmetic::Subtract
            };
            let result = combine_quantities_with_role(&left_value, &right_value, operation)
                .map_err(RuntimeError::Error)?;
            match result.role {
                QuantityRole::Point(_) => {
                    if !result.value.is_finite() {
                        return Err(RuntimeError::Error(
                            "absolute temperature arithmetic overflowed".to_string(),
                        ));
                    }
                    let unit = match (left, right) {
                        (Value::TemperaturePoint(_, unit), _) => unit,
                        (_, Value::TemperaturePoint(_, unit)) => unit,
                        _ => unreachable!("point result must have a point operand"),
                    };
                    Ok(Value::TemperaturePoint(result.value, unit.clone()))
                }
                QuantityRole::Linear => {
                    // Point differences are returned in coherent kelvins so
                    // the ordinary linear Quantity runtime can represent them.
                    let difference = result.value * result.unit.scale;
                    if !difference.is_finite() {
                        return Err(RuntimeError::Error(
                            "absolute temperature arithmetic overflowed".to_string(),
                        ));
                    }
                    Ok(Value::Quantity(
                        difference,
                        Box::new(result.unit.dimension),
                        "K".to_string(),
                    ))
                }
            }
        }
        Eq | NotEq | Lt | Gt | LtEq | GtEq => {
            let ordering = compare_quantities_with_role(&left_value, &right_value)
                .map_err(RuntimeError::Error)?;
            Ok(Value::Bool(match op {
                Eq => ordering == std::cmp::Ordering::Equal,
                NotEq => ordering != std::cmp::Ordering::Equal,
                Lt => ordering == std::cmp::Ordering::Less,
                Gt => ordering == std::cmp::Ordering::Greater,
                LtEq => ordering != std::cmp::Ordering::Greater,
                GtEq => ordering != std::cmp::Ordering::Less,
                _ => unreachable!(),
            }))
        }
        _ => Err(RuntimeError::Error(format!(
            "operator '{op:?}' is undefined for absolute TemperaturePoint values"
        ))),
    }
}

fn compare(lv: &Value, rv: &Value) -> Result<i32, RuntimeError> {
    match (lv, rv) {
        (Value::TemperaturePoint(..), _) | (_, Value::TemperaturePoint(..)) => {
            let left = role_aware_temperature(lv)?;
            let right = role_aware_temperature(rv)?;
            compare_quantities_with_role(&left, &right)
                .map(|ordering| match ordering {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                })
                .map_err(RuntimeError::Error)
        }
        (Value::Quantity(a, d1, u1), Value::Quantity(b, d2, u2)) => {
            if d1 != d2 {
                return Err(RuntimeError::Error(
                    "cannot compare quantities of different dimensions".to_string(),
                ));
            }
            let converted_b = convert(*b, u2, u1)?;
            Ok(cmp_f64(*a, converted_b))
        }
        (Value::String(a), Value::String(b)) => Ok(if a == b {
            0
        } else if a < b {
            -1
        } else {
            1
        }),
        (Value::Char(a), Value::Char(b)) => Ok(a.cmp(b) as i8 as _),
        (Value::Int(a), Value::Int(b)) => Ok(a.cmp(b) as i8 as _),
        (Value::Bool(a), Value::Bool(b)) => Ok(if a == b {
            0
        } else if !*a {
            -1
        } else {
            1
        }),
        _ => Ok(cmp_f64(as_f64(lv)?, as_f64(rv)?)),
    }
}

fn is_nan_value(value: &Value) -> bool {
    match value {
        Value::Float(x) => x.is_nan(),
        Value::Quantity(x, ..) => x.is_nan(),
        _ => false,
    }
}

fn cmp_f64(a: f64, b: f64) -> i32 {
    if a < b {
        -1
    } else if a > b {
        1
    } else {
        0
    }
}

fn unit_error(message: String) -> RuntimeError {
    if message.contains(' ') {
        RuntimeError::Error(message)
    } else {
        RuntimeError::Error(format!("unknown unit '{message}'"))
    }
}

/// `a * b` / `a / b` between quantities, with the unit in canonical form
/// (`types::unit_combine`). A result without dimension is a plain number.
fn quantity_product(
    a: f64,
    u1: &str,
    b: f64,
    u2: &str,
    dim: Dimension,
    divide: bool,
) -> EvalResult {
    let (scale, unit) = unit_combine(u1, u2, divide).map_err(unit_error)?;
    let mut value = if divide { a / b } else { a * b };
    if scale != 1.0 {
        value *= scale;
    }
    if dim_is_dimensionless(&dim) {
        if !unit.is_empty() {
            value *= resolve_unit_factor(&unit).map_err(unit_error)?;
        }
        return Ok(if divide {
            Value::Float(value)
        } else {
            Value::Quantity(value, Box::new(dim), String::new())
        });
    }
    Ok(Value::Quantity(value, Box::new(dim), unit))
}

fn convert(value: f64, from_unit: &str, to_unit: &str) -> Result<f64, RuntimeError> {
    if from_unit == to_unit {
        return Ok(value);
    }
    let from = UnitDefinition::linear(
        resolve_unit_expr(from_unit).map_err(unit_error)?,
        resolve_unit_factor(from_unit).map_err(unit_error)?,
    );
    let to = UnitDefinition::linear(
        resolve_unit_expr(to_unit).map_err(unit_error)?,
        resolve_unit_factor(to_unit).map_err(unit_error)?,
    );
    convert_value_with_role(value, &from, &to, &QuantityRole::Linear).map_err(unit_error)
}

#[cfg(test)]
mod frame_tests {
    //! Stale slots of a reused loop frame must never answer a lookup, and the name index must stay consistent with the
    //! live part of the frame across truncations, shadowing and redefinitions.
    use super::*;

    fn int(value: i64) -> Value {
        Value::Int(value)
    }

    fn read(env: &Env, name: &str) -> Option<i64> {
        match env.get(name) {
            Some(Value::Int(v)) => Some(v),
            _ => None,
        }
    }

    #[test]
    fn small_frame_lookup_and_truncation() {
        let env = Env::root().child();
        env.define("a", int(1));
        env.define("b", int(2));
        env.0.borrow_mut().truncate_to(1);
        assert_eq!(read(&env, "a"), Some(1));
        assert_eq!(read(&env, "b"), None, "a stale slot must not be visible");
        env.define("c", int(3));
        assert_eq!(read(&env, "c"), Some(3));
        assert_eq!(read(&env, "b"), None);
    }

    #[test]
    fn indexed_frame_stale_entries_never_answer() {
        let env = Env::root().child();
        for k in 0..40 {
            env.define(&format!("v{k}"), int(k));
        }
        assert!(
            env.0.borrow().index.is_some(),
            "a frame of 40 names is indexed"
        );
        env.0.borrow_mut().truncate_to(1);
        for k in 1..40 {
            assert_eq!(read(&env, &format!("v{k}")), None, "v{k} is stale");
        }
        // redefine in a different order: the stale index entries point at slots now holding other names
        env.define("w", int(100));
        env.define("v5", int(55));
        assert_eq!(read(&env, "w"), Some(100));
        assert_eq!(read(&env, "v5"), Some(55));
        assert_eq!(read(&env, "v6"), None);
        assert_eq!(read(&env, "v0"), Some(0), "the kept slot is untouched");
    }

    #[test]
    fn redefinition_updates_the_existing_slot() {
        let env = Env::root().child();
        for k in 0..20 {
            env.define(&format!("x{k}"), int(k));
        }
        env.define("x3", int(333));
        assert_eq!(read(&env, "x3"), Some(333));
        assert_eq!(
            env.0.borrow().live,
            20,
            "a redefinition does not add a slot"
        );
    }

    #[test]
    fn shadowed_name_in_the_parent_is_found_only_when_not_in_the_frame() {
        let parent = Env::root().child();
        parent.define("q", int(7));
        let child = parent.child();
        assert_eq!(read(&child, "q"), Some(7));
        child.define("q", int(9));
        assert_eq!(read(&child, "q"), Some(9));
        assert_eq!(
            read(&parent, "q"),
            Some(7),
            "the parent keeps its own binding"
        );
    }

    #[test]
    fn live_vars_excludes_stale_slots() {
        let env = Env::root().child();
        for k in 0..5 {
            env.define(&format!("s{k}"), int(k));
        }
        env.0.borrow_mut().truncate_to(2);
        let names: Vec<String> = env
            .0
            .borrow()
            .live_vars()
            .iter()
            .map(|(n, _)| n.to_string())
            .collect();
        assert_eq!(names, vec!["s0".to_string(), "s1".to_string()]);
    }
}

#[cfg(test)]
mod affine_temperature_runtime_tests {
    use super::*;

    fn point(value: f64, unit: &str) -> Value {
        Value::TemperaturePoint(value, unit.to_string())
    }

    fn interval(value: f64) -> Value {
        Value::Quantity(
            value,
            Box::new(resolve_unit_expr("K").unwrap()),
            "K".to_string(),
        )
    }

    fn runtime_value(result: EvalResult) -> Value {
        result.unwrap_or_else(|error| match error {
            RuntimeError::Error(message) => panic!("{message}"),
            _ => panic!("unexpected control flow in affine runtime test"),
        })
    }

    #[test]
    fn interpreter_affine_points_shift_compare_and_subtract_as_intervals() {
        let shifted = runtime_value(eval_binary_builtin(
            BinOp::Add,
            point(0.0, "degC"),
            interval(10.0),
        ));
        assert!(
            matches!(shifted, Value::TemperaturePoint(value, ref unit) if value == 10.0 && unit == "degC")
        );

        let shifted = runtime_value(eval_binary_builtin(
            BinOp::Add,
            interval(10.0),
            point(0.0, "degC"),
        ));
        assert!(
            matches!(shifted, Value::TemperaturePoint(value, ref unit) if value == 10.0 && unit == "degC")
        );

        let difference = runtime_value(eval_binary_builtin(
            BinOp::Sub,
            point(32.0, "degF"),
            point(0.0, "degC"),
        ));
        assert!(
            matches!(difference, Value::Quantity(value, _, ref unit) if value == 0.0 && unit == "K")
        );

        let equal = runtime_value(eval_binary_builtin(
            BinOp::Eq,
            point(0.0, "degC"),
            point(32.0, "degF"),
        ));
        assert!(matches!(equal, Value::Bool(true)));
        let less = runtime_value(eval_binary_builtin(
            BinOp::Lt,
            point(0.0, "degC"),
            point(33.0, "degF"),
        ));
        assert!(matches!(less, Value::Bool(true)));
    }

    #[test]
    fn interpreter_affine_points_reject_invalid_arithmetic_and_roles() {
        assert!(eval_binary_builtin(BinOp::Add, point(0.0, "degC"), point(32.0, "degF")).is_err());
        assert!(eval_binary_builtin(BinOp::Sub, interval(1.0), point(0.0, "degC")).is_err());
        assert!(eval_binary_builtin(BinOp::Mul, point(0.0, "degC"), Value::Int(2)).is_err());
        assert!(eval_binary_builtin(
            BinOp::Eq,
            point(0.0, "degC"),
            Value::Quantity(
                0.0,
                Box::new(resolve_unit_expr("m").unwrap()),
                "m".to_string()
            )
        )
        .is_err());
    }

    #[test]
    fn interpreter_affine_runtime_matches_coherent_temperature_equations() {
        let scales = ["K", "degC", "degF"];
        let readings = [-273.15_f64, -40.0, 0.0, 37.0, 100.0, 1.0e6];
        let tolerance = |magnitude: f64| 16.0 * f64::EPSILON * magnitude.abs().max(1.0);

        for left_unit in scales {
            let left_definition = builtin_temperature_point_unit(left_unit).unwrap();
            for right_unit in scales {
                let right_definition = builtin_temperature_point_unit(right_unit).unwrap();
                for left_value in readings {
                    let left_coherent =
                        left_value.mul_add(left_definition.scale, left_definition.offset);
                    for right_value in readings {
                        let right_coherent =
                            right_value.mul_add(right_definition.scale, right_definition.offset);
                        let difference = runtime_value(eval_binary_builtin(
                            BinOp::Sub,
                            point(left_value, left_unit),
                            point(right_value, right_unit),
                        ));
                        match difference {
                            Value::Quantity(actual, dimension, unit) => {
                                assert_eq!(*dimension, resolve_unit_expr("K").unwrap());
                                assert_eq!(unit, "K");
                                let expected = left_coherent - right_coherent;
                                let roundoff_scale = left_coherent
                                    .abs()
                                    .max(right_coherent.abs())
                                    .max(expected.abs());
                                assert!(
                                    (actual - expected).abs() <= tolerance(roundoff_scale),
                                    "{left_value} {left_unit} - {right_value} {right_unit}: expected {expected} K, got {actual} K"
                                );
                            }
                            other => panic!(
                                "point difference returned {other}, expected a linear Quantity"
                            ),
                        }

                        let equal = runtime_value(eval_binary_builtin(
                            BinOp::Eq,
                            point(left_value, left_unit),
                            point(right_value, right_unit),
                        ));
                        let comparison_scale = left_coherent.abs().max(right_coherent.abs());
                        let expected_equal =
                            (left_coherent - right_coherent).abs() <= tolerance(comparison_scale);
                        assert!(
                            matches!(equal, Value::Bool(actual) if actual == expected_equal),
                            "{left_value} {left_unit} == {right_value} {right_unit}: expected {expected_equal}, got {equal}"
                        );
                    }
                }
            }
        }
    }
}

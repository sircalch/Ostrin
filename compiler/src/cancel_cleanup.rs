//! What a cancelled task still holds.
//!
//! A task stops in the middle of a wait by jumping out of all its functions, so the releases at their ends never run.
//! This pass makes each function say, just before a call in which its task can stop, which of its variables hold a
//! reference; the runtime (`ostrin_stop_task`) releases those before it jumps.
//!
//! It works on the generated C, after the three emitters, because the answer to "which calls can stop?" needs the whole
//! program and because temporaries exist only there. Two sources say what a function holds:
//!
//! - The IR emitter writes the answer for every instruction, from the retains and releases of the ownership pass
//!   (`owned_at_instructions`), as `//@held` lines that this pass keeps or drops.
//! - The other two write structured C. A variable holds a reference at a call when the code that always runs after the
//!   call releases it before anything else changes who owns it. An owned local that moves out has a `/*@owned ...*/` note.
//!
//! When the code is not clear the variable is left out: a missing one loses memory, a wrong one would release it twice.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::ast::{Expr, Item};
use crate::ir::{IrFunction, IrInstr, IrTerminator, ValueId};

thread_local! {
    static HAS_TASKS: Cell<bool> = const { Cell::new(false) };
}

/// Only programs that spawn tasks pay for any of this.
pub fn prepare(items: &[Item]) {
    let spawns = |block: &crate::ast::Block| {
        crate::ast_scan::block_any(block, &|expr| matches!(expr, Expr::Spawn(_)))
    };
    let found = items.iter().any(|item| match item {
        Item::Function(function) => spawns(&function.body),
        Item::Impl(block) => block.methods.iter().any(|method| spawns(&method.body)),
        _ => false,
    });
    HAS_TASKS.with(|flag| flag.set(found));
}

pub fn active() -> bool {
    HAS_TASKS.with(Cell::get)
}

/// The note that an emitter leaves after the declaration of a local that owns its reference.
pub fn owned_note(name: &str, release: &str) -> String {
    if active() {
        format!("    /*@owned {name}|{release}*/\n")
    } else {
        String::new()
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The IR: which values hold a reference after each instruction.

/// For every instruction, the values that are owned while it runs and after it, without its own result. A value is owned
/// where every way on releases it, returns it or hands it to a `Phi`, once more than it retains it.
pub fn owned_at_instructions(function: &IrFunction) -> HashMap<(usize, usize), Vec<ValueId>> {
    type Counts = BTreeMap<ValueId, i32>;
    let count = function.blocks.len();
    let mut borrowed: HashSet<ValueId> = HashSet::new();
    let mut defined_in: HashMap<ValueId, usize> = HashMap::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Some(value) = defined(instruction) {
                defined_in.insert(value, block.id);
                if matches!(
                    instruction,
                    IrInstr::Param { .. } | IrInstr::Const { .. } | IrInstr::Global { .. }
                ) {
                    borrowed.insert(value);
                }
            }
        }
    }
    // The body of a task is part of the function that spawns it, but its values are its own.
    let mut owner = vec![usize::MAX; count];
    let mut roots = vec![function.entry];
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let IrInstr::Spawn { region, .. } = instruction {
                roots.push(*region);
            }
        }
    }
    for root in roots {
        let mut pending = vec![root];
        while let Some(at) = pending.pop() {
            if at >= count || owner[at] != usize::MAX {
                continue;
            }
            owner[at] = root;
            pending.extend(successors(function, at));
        }
    }

    // `None` is a block from which nothing is known to return yet.
    let mut entry: Vec<Option<Counts>> = vec![None; count];
    let at_end = |block: usize, entry: &[Option<Counts>]| -> Option<Counts> {
        let mut counts: Option<Counts> = None;
        match function.blocks[block].terminator.as_ref()? {
            IrTerminator::Return(value) | IrTerminator::RegionReturn(value) => {
                let mut held = Counts::new();
                if let Some(value) = value {
                    held.insert(*value, 1);
                }
                return Some(held);
            }
            IrTerminator::Unreachable => return None,
            _ => {}
        }
        for next in successors(function, block) {
            let Some(mut after) = entry.get(next).cloned().flatten() else {
                continue;
            };
            let mut handed: Vec<(ValueId, i32)> = Vec::new();
            for instruction in &function.blocks[next].instructions {
                if let IrInstr::Phi { dst, incoming, .. } = instruction {
                    let held = after.remove(dst).unwrap_or(0);
                    if let Some((_, value)) = incoming.iter().find(|(from, _)| *from == block) {
                        handed.push((*value, held));
                    }
                }
            }
            for (value, held) in handed {
                *after.entry(value).or_insert(0) += held;
            }
            counts = Some(match counts {
                None => after,
                Some(mut known) => {
                    // A missing count is zero.
                    known.retain(|value, _| after.contains_key(value));
                    for (value, held) in &mut known {
                        *held = (*held).min(after[value]);
                    }
                    known
                }
            });
        }
        counts
    };
    let step = |block: usize, index: usize, counts: &mut Counts| {
        let instructions = &function.blocks[block].instructions;
        match &instructions[index] {
            IrInstr::Release { value } => *counts.entry(*value).or_insert(0) += 1,
            IrInstr::Retain { value } => {
                // An aggregate takes over the references that were retained right before it.
                let taken = instructions[index + 1..]
                    .iter()
                    .find(|next| !matches!(next, IrInstr::Retain { .. }))
                    .is_some_and(|next| {
                        matches!(next, IrInstr::Aggregate { fields, .. } if fields.contains(value))
                    });
                if !taken {
                    *counts.entry(*value).or_insert(0) -= 1;
                }
            }
            // The successor of a block sees its `Phi`s through the edge.
            IrInstr::Phi { .. } => {}
            instruction => {
                if let Some(value) = defined(instruction) {
                    counts.remove(&value);
                }
            }
        }
    };
    // Counts only go down once a block is known, so this ends; the limit guards against a mistake.
    for _ in 0..(count * 4 + 8) {
        let mut changed = false;
        for block in (0..count).rev() {
            let Some(mut counts) = at_end(block, &entry) else {
                continue;
            };
            for index in (0..function.blocks[block].instructions.len()).rev() {
                step(block, index, &mut counts);
            }
            if entry[block].as_ref() != Some(&counts) {
                entry[block] = Some(counts);
                changed = true;
            }
        }
        if !changed {
            let mut held = HashMap::new();
            for block in 0..count {
                let Some(mut counts) = at_end(block, &entry) else {
                    continue;
                };
                for index in (0..function.blocks[block].instructions.len()).rev() {
                    let result = defined(&function.blocks[block].instructions[index]);
                    let owned: Vec<ValueId> = counts
                        .iter()
                        .filter(|(value, held)| {
                            **held > 0
                                && Some(**value) != result
                                && !borrowed.contains(value)
                                && defined_in
                                    .get(value)
                                    .is_some_and(|at| owner[*at] == owner[block])
                        })
                        .map(|(value, _)| *value)
                        .collect();
                    if !owned.is_empty() {
                        held.insert((block, index), owned);
                    }
                    step(block, index, &mut counts);
                }
            }
            return held;
        }
    }
    HashMap::new()
}

fn successors(function: &IrFunction, block: usize) -> Vec<usize> {
    match function
        .blocks
        .get(block)
        .and_then(|block| block.terminator.as_ref())
    {
        Some(IrTerminator::Goto(target)) => vec![*target],
        Some(IrTerminator::Branch {
            then_block,
            else_block,
            ..
        }) => vec![*then_block, *else_block],
        _ => Vec::new(),
    }
}

fn defined(instruction: &IrInstr) -> Option<ValueId> {
    crate::ownership::defined_value(instruction).map(|(value, _)| value)
}

/// Puts what is held around the code of one IR instruction. `held` has the C type, the name and the release of each.
pub fn mark_instruction(code: &str, held: &[(String, String, String)]) -> String {
    let mut out = String::new();
    for (ctype, name, release) in held {
        let release = release.trim().replace('\n', " ");
        out.push_str(&format!("//@held\t{ctype}\t{name}\t{release}\n"));
    }
    out.push_str("//@begin\n");
    out.push_str(code);
    if !code.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("//@end\n");
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// The generated C.

/// Rewrites the functions in which a task can stop and returns the helpers that release what they hold.
pub fn apply(bodies: &mut [(String, String)]) -> String {
    if !active() {
        return String::new();
    }
    let pausing = Pausing::find(bodies);
    let mut drops = Drops::default();
    for (signature, body) in bodies.iter_mut() {
        let stops = function_name(signature).is_some_and(|name| pausing.functions.contains(name));
        if body.contains("//@begin\n") {
            *body = finish_ir(body, stops, &pausing, &mut drops);
        } else if stops {
            if let Some(changed) = Structured::rewrite(body, false, &pausing, &mut drops) {
                *body = changed;
            }
        }
        if body.contains("/*@owned ") {
            *body = without_notes(body);
        }
    }
    drops.code
}

fn without_notes(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find("/*@owned ") {
        out.push_str(&rest[..at]);
        let note = &rest[at..];
        rest = note.find("*/").map_or("", |end| &note[end + 2..]);
    }
    out.push_str(rest);
    out
}

/// The functions that release a variable, one for each pair of type and release.
#[derive(Default)]
struct Drops {
    names: HashMap<String, String>,
    code: String,
}

impl Drops {
    fn slot(&mut self, held: &Held) -> String {
        // `(*v)` stands for the variable.
        let release = replace_word(&held.release, &held.name, "(*v)");
        let body = format!(
            "    {}* v = ({}*)at;\n    {}\n",
            held.ctype,
            held.ctype,
            if release.ends_with(';') || release.ends_with('}') {
                release
            } else {
                format!("{release};")
            }
        );
        let next = self.names.len();
        let code = &mut self.code;
        let name = self.names.entry(body).or_insert_with_key(|body| {
            let name = format!("ostrin_drop_held_{next}");
            code.push_str(&format!("static void {name}(void* at) {{\n{body}}}\n\n"));
            name
        });
        format!("{{ {name}, (void*)&{} }}", held.name)
    }

    fn slots(&mut self, held: &[Held]) -> String {
        let slots: Vec<String> = held.iter().map(|held| self.slot(held)).collect();
        format!("(const OstrinHeldSlot[]){{ {} }}", slots.join(", "))
    }
}

#[derive(Clone, Debug)]
struct Held {
    ctype: String,
    name: String,
    release: String,
}

const FRAME: &str = "__attribute__((cleanup(ostrin_held_leave)))";

fn finish_ir(body: &str, stops: bool, pausing: &Pausing, drops: &mut Drops) -> String {
    let mut out = String::with_capacity(body.len());
    let mut held: Vec<Held> = Vec::new();
    let mut code = String::new();
    let mut inside = false;
    let mut used = false;
    for line in body.split_inclusive('\n') {
        if let Some(note) = line.strip_prefix("//@held\t") {
            let mut parts = note.trim_end().splitn(3, '\t');
            if let (Some(ctype), Some(name), Some(release)) =
                (parts.next(), parts.next(), parts.next())
            {
                held.push(Held {
                    ctype: ctype.to_string(),
                    name: name.to_string(),
                    release: release.to_string(),
                });
            }
        } else if line == "//@begin\n" {
            inside = true;
        } else if line == "//@end\n" {
            inside = false;
            let pauses = stops && pausing.in_text(&code);
            if pauses {
                // The instruction can have variables of its own, such as the list that a `map` is making.
                if let Some(changed) = Structured::rewrite(&code, true, pausing, drops) {
                    code = changed;
                }
            }
            if pauses && !held.is_empty() {
                used = true;
                out.push_str(&format!(
                    "    __ostrin_held.slots = {}; __ostrin_held.count = {};\n{code}    __ostrin_held.count = 0;\n",
                    drops.slots(&held),
                    held.len()
                ));
            } else {
                out.push_str(&code);
            }
            held.clear();
            code.clear();
        } else if inside {
            code.push_str(line);
        } else {
            out.push_str(line);
        }
    }
    if used {
        out.insert_str(
            0,
            &format!(
                "    OstrinHeld __ostrin_held {FRAME} = {{ ostrin_held, NULL, 0 }}; ostrin_held = &__ostrin_held;\n"
            ),
        );
    }
    out
}

/// The generated functions in which a task can stop.
struct Pausing {
    functions: HashSet<String>,
    /// Some function can stop, so a call of a function value or of a method of a `dyn` value can too.
    indirect: bool,
}

/// What the runtime has for waiting, and where it looks for a cancellation.
const WAITS: [&str; 7] = [
    "ostrin_task_checkpoint",
    "ostrin_receive_wait",
    "ostrin_select_step",
    "ostrin_select_wait",
    "ostrin_yield",
    "ostrin_join_wait",
    "ostrin_scope_end",
];

impl Pausing {
    fn find(bodies: &[(String, String)]) -> Pausing {
        let names: HashSet<&str> = bodies
            .iter()
            .filter_map(|(signature, _)| function_name(signature))
            .collect();
        struct Facts<'a> {
            name: &'a str,
            calls: HashSet<&'a str>,
            indirect: bool,
        }
        let facts: Vec<Facts<'_>> = bodies
            .iter()
            .filter_map(|(signature, body)| {
                let name = function_name(signature)?;
                let mut calls = HashSet::new();
                for (word, _, end) in words(body) {
                    if body[end..].starts_with('(')
                        && (names.contains(word) || WAITS.contains(&word))
                    {
                        calls.insert(word);
                    }
                }
                Some(Facts {
                    name,
                    calls,
                    indirect: calls_indirectly(body),
                })
            })
            .collect();
        let mut pausing = Pausing {
            functions: HashSet::new(),
            indirect: false,
        };
        loop {
            let before = (pausing.functions.len(), pausing.indirect);
            for fact in &facts {
                if pausing.functions.contains(fact.name) {
                    continue;
                }
                if (fact.indirect && pausing.indirect)
                    || fact
                        .calls
                        .iter()
                        .any(|call| WAITS.contains(call) || pausing.functions.contains(*call))
                {
                    pausing.functions.insert(fact.name.to_string());
                }
            }
            // The tables of `dyn` values are not among the bodies: any method that can stop may be behind one.
            pausing.indirect = !pausing.functions.is_empty();
            if before == (pausing.functions.len(), pausing.indirect) {
                return pausing;
            }
        }
    }

    fn in_text(&self, code: &str) -> bool {
        words(code).any(|(word, _, end)| {
            code[end..].starts_with('(') && (WAITS.contains(&word) || self.functions.contains(word))
        }) || (self.indirect && calls_indirectly(code))
    }
}

/// Whether the code calls a function value or a method of a `dyn` value.
fn calls_indirectly(code: &str) -> bool {
    code.contains(".fn)(") || code.contains("->fn)(") || {
        let mut rest = code;
        let mut found = false;
        while let Some(at) = rest.find("vtable->") {
            rest = &rest[at + 8..];
            let end = rest.find(|c: char| !is_word(c)).unwrap_or(rest.len());
            if !matches!(&rest[..end], "retain" | "release") && rest[end..].starts_with('(') {
                found = true;
                break;
            }
        }
        found
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn function_name(signature: &str) -> Option<&str> {
    let end = signature.find('(')?;
    let head = signature[..end].trim_end();
    let start = head.rfind(|c: char| !is_word(c)).map_or(0, |at| {
        at + head[at..].chars().next().map_or(1, char::len_utf8)
    });
    (start < head.len()).then_some(&head[start..])
}

/// The identifiers of `code` with their positions, without what is in strings and characters.
fn words(code: &str) -> impl Iterator<Item = (&str, usize, usize)> {
    let bytes = code.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() {
            let byte = bytes[at];
            if byte == b'"' || byte == b'\'' {
                at = skip_quoted(bytes, at);
            } else if byte == b'_' || byte.is_ascii_alphanumeric() || byte >= 0x80 {
                let start = at;
                while at < bytes.len()
                    && (bytes[at] == b'_' || bytes[at].is_ascii_alphanumeric() || bytes[at] >= 0x80)
                {
                    at += 1;
                }
                if !byte.is_ascii_digit() {
                    return Some((&code[start..at], start, at));
                }
            } else {
                at += 1;
            }
        }
        None
    })
}

fn skip_quoted(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut at = start + 1;
    while at < bytes.len() && bytes[at] != quote {
        at += if bytes[at] == b'\\' { 2 } else { 1 };
    }
    (at + 1).min(bytes.len())
}

fn replace_word(code: &str, name: &str, with: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut last = 0;
    for (word, start, end) in words(code) {
        if word == name && !is_member(code, start) {
            out.push_str(&code[last..start]);
            out.push_str(with);
            last = end;
        }
    }
    out.push_str(&code[last..]);
    out
}

/// Whether the word at `start` is the name of a field.
fn is_member(code: &str, start: usize) -> bool {
    code[..start].ends_with('.') || code[..start].ends_with("->")
}

#[derive(Debug)]
struct CBlock {
    statements: Vec<Statement>,
    end: usize,
    /// `({ ... })`: its last statement is its value.
    expression: bool,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Kind {
    Simple,
    Label,
    /// The controlling expression of `if`, `while` or `switch`, between its parentheses.
    Condition,
    /// The header of `for`.
    Header,
    /// A block that is a statement, or the branch of one.
    Nested,
    Note,
}

/// A piece of a block, in order. The branches of a statement are `Nested` pieces after its condition.
#[derive(Debug)]
struct Statement {
    kind: Kind,
    start: usize,
    end: usize,
    blocks: Vec<CBlock>,
    /// Without braces after `if (...)`, `else`...: something put before it needs them.
    bare: bool,
}

/// Reads the C that the HIR and AST emitters write, which is a small part of the language.
struct Reader<'a> {
    code: &'a str,
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while self.at < self.bytes.len() {
            if self.bytes[self.at].is_ascii_whitespace() {
                self.at += 1;
            } else if self.code[self.at..].starts_with("//") {
                while self.at < self.bytes.len() && self.bytes[self.at] != b'\n' {
                    self.at += 1;
                }
            } else if self.code[self.at..].starts_with("/*")
                && !self.code[self.at..].starts_with("/*@owned ")
            {
                self.at = self.code[self.at..]
                    .find("*/")
                    .map_or(self.bytes.len(), |end| self.at + end + 2);
            } else {
                break;
            }
        }
    }

    fn word(&self) -> &str {
        let rest = &self.code[self.at..];
        let end = rest.find(|c: char| !is_word(c)).unwrap_or(rest.len());
        &rest[..end]
    }

    /// The statements up to the closing brace, which stays unread, or the end of the code.
    fn block(&mut self, expression: bool) -> Option<CBlock> {
        let mut statements = Vec::new();
        loop {
            self.space();
            if self.at >= self.bytes.len() || self.bytes[self.at] == b'}' {
                return Some(CBlock {
                    statements,
                    end: self.at,
                    expression,
                });
            }
            self.statement(&mut statements, false)?;
        }
    }

    fn braces(&mut self) -> Option<CBlock> {
        self.at += 1;
        let block = self.block(false)?;
        if self.bytes.get(self.at) != Some(&b'}') {
            return None;
        }
        self.at += 1;
        Some(block)
    }

    fn branch(&mut self, out: &mut Vec<Statement>) -> Option<()> {
        self.space();
        let start = self.at;
        let block = if self.bytes.get(self.at) == Some(&b'{') {
            self.braces()?
        } else {
            let mut statements = Vec::new();
            self.statement(&mut statements, true)?;
            CBlock {
                statements,
                end: self.at,
                expression: false,
            }
        };
        out.push(Statement {
            kind: Kind::Nested,
            start,
            end: self.at,
            blocks: vec![block],
            bare: false,
        });
        Some(())
    }

    fn statement(&mut self, out: &mut Vec<Statement>, bare: bool) -> Option<()> {
        self.space();
        let start = self.at;
        let rest = &self.code[start..];
        if rest.starts_with("/*@owned ") {
            self.at = start + rest.find("*/")? + 2;
            out.push(Statement {
                kind: Kind::Note,
                start,
                end: self.at,
                blocks: Vec::new(),
                bare,
            });
            return Some(());
        }
        // Code for more than one way to compile is not read.
        if rest.starts_with('#') {
            return None;
        }
        if rest.starts_with('{') {
            return self.branch(out);
        }
        let word = self.word().to_string();
        match word.as_str() {
            "if" | "while" | "switch" | "for" => {
                self.at += word.len();
                self.space();
                if self.bytes.get(self.at) != Some(&b'(') {
                    return None;
                }
                self.at += 1;
                let from = self.at;
                let blocks = self.expression(b')')?;
                out.push(Statement {
                    kind: if word == "for" {
                        Kind::Header
                    } else {
                        Kind::Condition
                    },
                    start: from,
                    end: self.at - 1,
                    blocks,
                    bare: false,
                });
                self.branch(out)?;
                self.space();
                if word == "if" && self.word() == "else" {
                    self.at += 4;
                    self.branch(out)?;
                }
                Some(())
            }
            "do" | "goto" | "typedef" | "static" => None,
            "case" | "default" => {
                self.at += rest.find(':')? + 1;
                out.push(Statement {
                    kind: Kind::Label,
                    start,
                    end: self.at,
                    blocks: Vec::new(),
                    bare,
                });
                Some(())
            }
            _ => {
                let blocks = self.expression(b';')?;
                out.push(Statement {
                    kind: Kind::Simple,
                    start,
                    end: self.at,
                    blocks,
                    bare,
                });
                Some(())
            }
        }
    }

    /// Goes past `end`, outside all brackets, and returns the statement expressions on the way.
    fn expression(&mut self, end: u8) -> Option<Vec<CBlock>> {
        let mut blocks = Vec::new();
        let mut open: Vec<u8> = Vec::new();
        while self.at < self.bytes.len() {
            let byte = self.bytes[self.at];
            if open.is_empty() && byte == end {
                self.at += 1;
                return Some(blocks);
            }
            match byte {
                b'"' | b'\'' => {
                    self.at = skip_quoted(self.bytes, self.at);
                    continue;
                }
                b'#' => return None,
                b'(' => {
                    let mut next = self.at + 1;
                    while self.bytes.get(next).is_some_and(u8::is_ascii_whitespace) {
                        next += 1;
                    }
                    if self.bytes.get(next) == Some(&b'{') {
                        self.at = next + 1;
                        let block = self.block(true)?;
                        if self.bytes.get(self.at) != Some(&b'}') {
                            return None;
                        }
                        self.at += 1;
                        self.space();
                        if self.bytes.get(self.at) != Some(&b')') {
                            return None;
                        }
                        blocks.push(block);
                    } else {
                        open.push(b')');
                    }
                }
                b'[' => open.push(b']'),
                b'{' => open.push(b'}'),
                b')' | b']' | b'}' => {
                    if open.pop() != Some(byte) {
                        return None;
                    }
                }
                _ => {}
            }
            self.at += 1;
        }
        None
    }
}

/// Where a call is: from the outermost block to the innermost, and in each the statement that has it.
type Path<'a> = Vec<(&'a CBlock, usize)>;

struct Structured<'a> {
    code: &'a str,
    pausing: &'a Pausing,
    drops: &'a mut Drops,
    /// What to put in the code, and where.
    inserts: Vec<(usize, String)>,
    frames: usize,
    inner_only: bool,
}

struct Declaration<'a> {
    ctype: &'a str,
    name: &'a str,
    value: Option<&'a str>,
}

impl<'a> Structured<'a> {
    /// `inner_only` leaves the outermost statements alone: a `goto` can go past them.
    fn rewrite(
        body: &str,
        inner_only: bool,
        pausing: &Pausing,
        drops: &mut Drops,
    ) -> Option<String> {
        let mut reader = Reader {
            code: body,
            bytes: body.as_bytes(),
            at: 0,
        };
        let block = reader.block(false)?;
        if reader.at != body.len() {
            return None;
        }
        let mut pass = Structured {
            code: body,
            pausing,
            drops,
            inserts: Vec::new(),
            frames: 0,
            inner_only,
        };
        pass.visit(&block, &mut Vec::new(), &HashSet::new());
        let mut inserts = pass.inserts;
        if inserts.is_empty() {
            return None;
        }
        inserts.sort_by_key(|(at, _)| *at);
        let mut out = String::with_capacity(body.len() + inserts.len() * 80);
        let mut last = 0;
        for (at, text) in inserts {
            out.push_str(&body[last..at]);
            out.push_str(&text);
            last = at;
        }
        out.push_str(&body[last..]);
        Some(out)
    }

    fn text(&self, statement: &Statement) -> &'a str {
        &self.code[statement.start..statement.end]
    }

    /// The text of a statement without the statement expressions in it.
    fn own_text(&self, statement: &Statement) -> String {
        let mut out = String::new();
        let mut at = statement.start;
        for block in &statement.blocks {
            // From the first statement, or the end of an empty block.
            let from = block.statements.first().map_or(block.end, |s| s.start);
            if from >= at {
                out.push_str(&self.code[at..from]);
            }
            at = block.end;
        }
        out.push_str(&self.code[at..statement.end]);
        out
    }

    fn visit<'b>(
        &mut self,
        block: &'b CBlock,
        path: &mut Path<'b>,
        held_outside: &HashSet<String>,
    ) {
        let labels = block
            .statements
            .iter()
            .any(|statement| statement.kind == Kind::Label);
        for (index, statement) in block.statements.iter().enumerate() {
            path.push((block, index));
            let mut held_inside = held_outside.clone();
            if (path.len() > 1 || !self.inner_only)
                && matches!(statement.kind, Kind::Simple | Kind::Condition)
                && self.pausing.in_text(&self.own_text(statement))
            {
                let held = self.held_at(path, held_outside);
                if !held.is_empty() && self.hold(block, index, labels, &held) {
                    held_inside.extend(held.into_iter().map(|held| held.name));
                }
            }
            for inner in &statement.blocks {
                self.visit(inner, path, &held_inside);
            }
            path.pop();
        }
    }

    /// Puts a frame around one statement. Leaving its block in any way removes the frame.
    fn hold(&mut self, block: &CBlock, index: usize, labels: bool, held: &[Held]) -> bool {
        let statement = &block.statements[index];
        let frame = format!("__ostrin_held{}", self.frames);
        let slots = self.drops.slots(held);
        let begin = format!(
            "OstrinHeld {frame} {FRAME} = {{ ostrin_held, {slots}, {} }}; ostrin_held = &{frame};",
            held.len()
        );
        if statement.kind == Kind::Condition {
            let value = format!("__ostrin_condition{}", self.frames);
            self.inserts.push((
                statement.start,
                format!("({{ {begin} __auto_type {value} = ("),
            ));
            self.inserts
                .push((statement.end, format!("); {value}; }})")));
        } else {
            let last = index + 1 == block.statements.len();
            let braces = statement.bare || labels;
            if braces
                && (block.expression && last || self.declaration(self.text(statement)).is_some())
            {
                return false;
            }
            let (open, close) = if braces { ("{ ", " }") } else { ("", "") };
            self.inserts
                .push((statement.start, format!("{open}{begin} ")));
            if last || braces || leaves(self.text(statement)) {
                self.inserts.push((statement.end, close.to_string()));
            } else {
                self.inserts
                    .push((statement.end, format!(" {frame}.count = 0;")));
            }
        }
        self.frames += 1;
        true
    }

    fn held_at(&self, path: &Path<'_>, held_outside: &HashSet<String>) -> Vec<Held> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut out = Vec::new();
        for level in (0..path.len()).rev() {
            let (block, index) = path[level];
            for at in (0..index).rev() {
                let statement = &block.statements[at];
                if statement.kind != Kind::Simple {
                    continue;
                }
                let Some(declared) = self.declaration(self.text(statement)) else {
                    continue;
                };
                // An outer variable of the same name can't be reached from here.
                if !seen.insert(declared.name) || held_outside.contains(declared.name) {
                    continue;
                }
                if let Some(release) = self.release_at(path, level, at, &declared) {
                    out.push(Held {
                        ctype: declared.ctype.to_string(),
                        name: declared.name.to_string(),
                        release,
                    });
                }
            }
        }
        out
    }

    /// How to release a variable that is declared at `path[level]`, statement `from`, if it holds a reference at the end
    /// of the path.
    fn release_at(
        &self,
        path: &Path<'_>,
        level: usize,
        from: usize,
        declared: &Declaration<'_>,
    ) -> Option<String> {
        let name = declared.name;
        // Before the call: it has a value that nothing released.
        let mut has_value = declared.value.is_some();
        let mut written = has_value;
        for (depth, (block, index)) in path.iter().enumerate().skip(level) {
            let start = if depth == level { from + 1 } else { 0 };
            for statement in &block.statements[start..*index] {
                written |=
                    statement.kind == Kind::Simple && assigns(&self.own_text(statement), name);
                if let Some(now) = self.last_change(statement, name) {
                    has_value = now;
                }
            }
        }
        // A branch may have been the only one to write it.
        if !has_value || !written {
            return None;
        }
        // The emitter said that it owns its reference until its block ends.
        let block = path[level].0;
        let noted = block.statements[from + 1..path[level].1]
            .iter()
            .filter(|statement| statement.kind == Kind::Note)
            .find_map(|note| {
                let text = self
                    .text(note)
                    .strip_prefix("/*@owned ")?
                    .strip_suffix("*/")?;
                let (owned, release) = text.split_once('|')?;
                (owned == name).then(|| format!("{release};"))
            });
        if noted.is_some() {
            return noted;
        }
        // After it, from the inside out: the first thing that happens to its reference.
        for (depth, (block, index)) in path.iter().enumerate().skip(level).rev() {
            match self.fate_in(block, index + 1, name) {
                Fate::Nothing => {}
                Fate::Released(release) => return Some(release),
                Fate::Kept => return None,
            }
        }
        // Its block hands it out: follow it to the variables that get it, from block to block.
        let mut handed = name;
        for depth in (0..=level).rev() {
            let block = path[depth].0;
            let last = block.statements.last()?;
            let text = self.text(last).trim();
            let returned = text.strip_prefix("return ");
            if last.kind != Kind::Simple
                || (returned.is_none() && !block.expression)
                || !self.same_value(block, returned.unwrap_or(text), handed)
            {
                if depth == level {
                    return None;
                }
                break;
            }
            let receiver = (returned.is_none() && depth > 0)
                .then(|| path[depth - 1])
                .and_then(|(outer, index)| {
                    let statement = &outer.statements[index];
                    let declared = self.declaration(self.text(statement))?;
                    self.whole_value(statement, &declared)?;
                    Some((outer, index, declared.name))
                });
            let Some((outer, index, receiver)) = receiver else {
                break;
            };
            match self.fate_in(outer, index + 1, receiver) {
                Fate::Nothing => handed = receiver,
                Fate::Released(release) => return Some(replace_word(&release, receiver, name)),
                Fate::Kept => break,
            }
        }
        // Nothing tells who releases it, but a new reference has no other owner yet.
        self.has_new_reference(&path[level].0.statements[from], declared)
            .then(|| format!("ostrin_release((void*)({name}));"))
    }

    /// The statement expression that is all of the value of a declaration.
    fn whole_value<'b>(
        &self,
        statement: &'b Statement,
        declared: &Declaration<'_>,
    ) -> Option<&'b CBlock> {
        let value = declared.value?.trim();
        let [block] = statement.blocks.as_slice() else {
            return None;
        };
        let own = self.own_text(statement);
        let around: String = own[own.find('=')? + 1..]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        (block.expression && value.starts_with("({") && around == "({});").then_some(block)
    }

    /// Whether a variable starts with a reference that was made for it, also in a statement expression.
    fn has_new_reference(&self, statement: &Statement, declared: &Declaration<'_>) -> bool {
        if declared.is_new() {
            return true;
        }
        if !declared.ctype.ends_with('*') {
            return false;
        }
        let Some(block) = self.whole_value(statement, declared) else {
            return false;
        };
        self.gives_new_reference(block)
    }

    fn gives_new_reference(&self, block: &CBlock) -> bool {
        let Some((last, before)) = block.statements.split_last() else {
            return false;
        };
        if let [inner] = last.blocks.as_slice() {
            let around: String = self
                .own_text(last)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            return inner.expression && around == "({});" && self.gives_new_reference(inner);
        }
        let name = self.text(last).trim().trim_end_matches(';').trim();
        let made = before.iter().rev().any(|statement| {
            self.declaration(self.text(statement)).is_some_and(|inner| {
                inner.name == name && self.has_new_reference(statement, &inner)
            })
        }) || before.iter().any(|statement| {
            statement.kind == Kind::Simple
                && statement.blocks.is_empty()
                && self.retains(self.text(statement), name)
        });
        made && !before
            .iter()
            .any(|statement| self.last_change(statement, name) == Some(false))
    }

    /// Whether what a block hands out is the variable, maybe under other names.
    fn same_value(&self, block: &CBlock, text: &str, name: &str) -> bool {
        let mut text = text.trim_end_matches(';').trim();
        for statement in block.statements.iter().rev() {
            if text == name {
                return true;
            }
            if let Some(declared) = self.declaration(self.text(statement)) {
                if declared.name == text {
                    text = declared.value.map_or("", str::trim);
                }
            }
        }
        text == name
    }

    /// Whether the variable has a reference after a statement that can change that: `Some(false)` when it released it.
    fn last_change(&self, statement: &Statement, name: &str) -> Option<bool> {
        let mut change = None;
        if statement.kind == Kind::Simple
            && self
                .declaration(self.text(statement))
                .is_some_and(|declared| declared.name == name)
        {
            // Another variable with this name, in an inner block.
            return None;
        }
        for block in &statement.blocks {
            let mut inner = None;
            let mut leaves_block = false;
            for nested in &block.statements {
                if nested.kind == Kind::Simple
                    && self
                        .declaration(self.text(nested))
                        .is_some_and(|declared| declared.name == name)
                {
                    break;
                }
                if let Some(now) = self.last_change(nested, name) {
                    inner = Some(now);
                }
                leaves_block |= nested.kind == Kind::Simple && leaves(self.text(nested));
            }
            // What happens on a way out does not matter to the code after it.
            if !leaves_block && inner.is_some() {
                change = inner;
            }
        }
        if matches!(statement.kind, Kind::Simple | Kind::Header) {
            let own = self.own_text(statement);
            if self.is_release(own.trim(), name) {
                change = Some(false);
            } else if assigns(&own, name) {
                change = Some(true);
            }
        }
        change
    }

    /// What a later statement does to the reference of the variable.
    fn fate(&self, statement: &Statement, name: &str) -> Fate {
        let text = self.text(statement);
        if !words(text).any(|(word, _, _)| word == name) {
            return Fate::Nothing;
        }
        match statement.kind {
            Kind::Note | Kind::Label => return Fate::Nothing,
            Kind::Condition | Kind::Header => return Fate::Nothing,
            Kind::Nested => {
                if self.retains(text, name) {
                    return Fate::Kept;
                }
                return Fate::Nothing;
            }
            Kind::Simple => {}
        }
        let own = self.own_text(statement);
        if self.is_release(own.trim(), name) {
            return Fate::Released(own.trim().to_string());
        }
        if self.retains(&own, name) {
            return Fate::Kept;
        }
        // Statement expressions that always run.
        if !own.contains('?') && !own.contains("&&") && !own.contains("||") {
            for block in &statement.blocks {
                match self.fate_in(block, 0, name) {
                    Fate::Nothing => {}
                    other => return other,
                }
            }
        } else if statement.blocks.iter().any(|block| {
            block
                .statements
                .iter()
                .any(|s| self.retains(self.text(s), name))
        }) {
            return Fate::Kept;
        }
        Fate::Nothing
    }

    fn fate_in(&self, block: &CBlock, from: usize, name: &str) -> Fate {
        for (at, statement) in block.statements.iter().enumerate().skip(from) {
            if statement.kind == Kind::Simple {
                if let Some(declared) = self.declaration(self.text(statement)) {
                    if declared.name == name {
                        return Fate::Nothing;
                    }
                    // Another name for the same reference.
                    if declared.value.map(str::trim) == Some(name) {
                        return match self.fate_in(block, at + 1, declared.name) {
                            Fate::Released(release) => {
                                Fate::Released(replace_word(&release, declared.name, name))
                            }
                            other => other,
                        };
                    }
                }
            }
            if let Some(release) = self.conditional_release(block, at, name) {
                return Fate::Released(release);
            }
            match self.fate(statement, name) {
                Fate::Nothing => {}
                other => return other,
            }
            if leaves(self.text(statement)) {
                break;
            }
        }
        Fate::Nothing
    }

    /// `if ((x).has) { release((x).value); }` and the like, for values that hold a reference only sometimes.
    fn conditional_release(&self, block: &CBlock, at: usize, name: &str) -> Option<String> {
        let condition = &block.statements[at];
        let text = self.text(condition);
        if condition.kind != Kind::Condition
            || !touches(text, name)
            || !words(text).all(|(word, start, _)| word == name || is_member(text, start))
        {
            return None;
        }
        let mut release = format!("if ({text})");
        let mut branches = 0;
        for branch in block.statements[at + 1..]
            .iter()
            .take(2)
            .take_while(|statement| statement.kind == Kind::Nested)
        {
            // After the first, only what follows `else` belongs to it.
            if branches == 1 {
                let between = &self.code[block.statements[at + 1].end..branch.start];
                if between.trim() != "else" {
                    break;
                }
                release.push_str(" else");
            }
            let inner = branch.blocks.first()?;
            let mut any = false;
            let mut skip = 0;
            for (index, statement) in inner.statements.iter().enumerate() {
                if statement.kind == Kind::Nested && skip > 0 {
                    skip -= 1;
                    continue;
                }
                let text = self.text(statement).trim();
                if text == ";" {
                    continue;
                }
                if self.conditional_release(inner, index, name).is_some() {
                    skip = 2;
                } else if !(statement.kind == Kind::Simple && self.is_release(text, name)) {
                    return None;
                }
                any = true;
            }
            if !any {
                return None;
            }
            release.push(' ');
            release.push_str(self.text(branch));
            branches += 1;
        }
        (branches > 0).then_some(release)
    }

    fn retains(&self, code: &str, name: &str) -> bool {
        words(code).any(|(word, start, _)| {
            (word.starts_with("ostrin_retain") || word == "ostrin_qty_retain" || word == "retain")
                && code[start..]
                    .split(';')
                    .next()
                    .is_some_and(|call| touches(call, name))
        })
    }

    /// Whether a statement only releases what the variable has.
    fn is_release(&self, text: &str, name: &str) -> bool {
        // The release of a `dyn` value goes through its table.
        if text.contains(".vtable->release(") {
            return text.split(".vtable->release(").count() == 2
                && words(text).all(|(word, start, _)| word == name || is_member(text, start));
        }
        let Some(open) = text.find('(') else {
            return false;
        };
        let call = text[..open].trim();
        (matches!(
            call,
            "ostrin_release" | "ostrin_release_owned" | "ostrin_qty_release"
        ) || call.starts_with("ostrin_drop_enum_"))
            && touches(text, name)
            && words(text).all(|(word, start, _)| {
                word == name || word == call || word == "void" || is_member(text, start)
            })
    }

    fn declaration<'t>(&self, text: &'t str) -> Option<Declaration<'t>> {
        let bytes = text.as_bytes();
        let mut at = 0;
        let mut names: Vec<(usize, usize)> = Vec::new();
        while at < bytes.len() {
            let byte = bytes[at];
            if byte.is_ascii_whitespace() {
                at += 1;
            } else if byte == b'*' {
                if names.is_empty() {
                    return None;
                }
                at += 1;
            } else if byte == b'_' || byte.is_ascii_alphanumeric() || byte >= 0x80 {
                let start = at;
                while at < bytes.len()
                    && (bytes[at] == b'_' || bytes[at].is_ascii_alphanumeric() || bytes[at] >= 0x80)
                {
                    at += 1;
                }
                names.push((start, at));
            } else {
                break;
            }
        }
        let (start, end) = *names.last()?;
        let value = match bytes.get(at) {
            Some(b';') => None,
            Some(b'=') if bytes.get(at + 1) != Some(&b'=') => {
                Some(text[at + 1..].trim_end().trim_end_matches(';'))
            }
            _ => return None,
        };
        let first = &text[names[0].0..names[0].1];
        if names.len() < 2 || matches!(first, "return" | "goto" | "else" | "extern") {
            return None;
        }
        Some(Declaration {
            ctype: text[..start].trim(),
            name: &text[start..end],
            value,
        })
    }
}

impl Declaration<'_> {
    /// Whether the variable starts with an object that was just made.
    fn is_new(&self) -> bool {
        let Some(value) = self.value.map(str::trim) else {
            return false;
        };
        if !self.ctype.ends_with('*') {
            return false;
        }
        if let Some(cast) = value.strip_prefix('(') {
            return cast.split_once(')').is_some_and(|(ctype, rest)| {
                ctype.chars().all(|c| is_word(c) || matches!(c, ' ' | '*'))
                    && (rest.starts_with("ostrin_calloc_with_drop(")
                        || rest.starts_with("ostrin_alloc_with_drop("))
            });
        }
        let end = value.find(|c: char| !is_word(c)).unwrap_or(value.len());
        value[end..].starts_with('(')
            && (value[..end].ends_with("_new_from_array")
                || value[..end].ends_with("_new")
                || matches!(&value[..end], "ostrin_str_concat" | "ostrin_int_to_string"))
    }
}

enum Fate {
    Nothing,
    Released(String),
    /// It gets one more owner, so what comes later says nothing about now.
    Kept,
}

/// Whether the code uses the variable itself or a part of its value, and not something that it points to.
fn touches(code: &str, name: &str) -> bool {
    words(code).any(|(word, start, end)| {
        let after = code[end..].trim_start_matches(')');
        word == name
            && !is_member(code, start)
            && !after.starts_with("->")
            && !after.starts_with('[')
    }) && !words(code).any(|(word, start, end)| {
        let after = code[end..].trim_start_matches(')');
        word == name
            && !is_member(code, start)
            && (after.starts_with("->") || after.starts_with('['))
    })
}

fn assigns(code: &str, name: &str) -> bool {
    words(code).any(|(word, start, end)| {
        let after = code[end..].trim_start();
        word == name
            && !is_member(code, start)
            && after.starts_with('=')
            && !after.starts_with("==")
    })
}

/// Whether a statement goes somewhere else than to the next one.
fn leaves(text: &str) -> bool {
    let word = text
        .find(|c: char| !is_word(c))
        .map_or(text, |end| &text[..end]);
    matches!(word, "return" | "break" | "continue" | "goto" | "abort")
}

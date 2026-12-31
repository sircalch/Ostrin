//! Records that never leave a function need no memory of their own.
//!
//! The pass runs on the IR before the ownership operations are placed. It puts small functions that work with records
//! in the place of their calls, and then replaces every record that does not escape by the values of its fields. Its
//! result is optional: the native backend keeps the original function when it cannot emit the changed one.

use std::collections::{HashMap, HashSet};

use crate::ast::BinOp;
use crate::ir::{BlockId, IrBlock, IrFunction, IrInstr, IrProgram, IrTerminator, ValueId};
use crate::types::Ty;

const CALLEE_INSTRUCTIONS: usize = 80;
const CALLEE_BLOCKS: usize = 12;
const CALLER_INSTRUCTIONS: usize = 4000;
const ROUNDS: usize = 8;

/// The functions that may take the place of their calls, by name.
pub type Library = HashMap<String, IrFunction>;

/// The functions of the program that the pass improves, and all of them as a library for generic instances.
/// `frozen` has the records whose identity a program cannot notice.
pub fn optimize(program: &IrProgram, frozen: &HashSet<String>) -> (Vec<IrFunction>, Library) {
    let mut names: HashMap<&str, usize> = HashMap::new();
    for function in &program.functions {
        *names.entry(&function.name).or_default() += 1;
    }
    let mut library: Library = program
        .functions
        .iter()
        .filter(|function| names[function.name.as_str()] == 1)
        .map(|function| (function.name.clone(), function.clone()))
        .collect();
    let mut won = HashSet::new();
    for _ in 0..ROUNDS {
        let mut next = Vec::new();
        for function in &program.functions {
            let Some(current) = library.get(&function.name) else {
                continue;
            };
            if let Some((better, fewer)) = improve(current, &library, frozen) {
                if fewer {
                    won.insert(function.name.clone());
                }
                next.push(better);
            }
        }
        if next.is_empty() {
            break;
        }
        for function in next {
            library.insert(function.name.clone(), function);
        }
    }
    // Without a record less, there is nothing to win over the original.
    let improved = program
        .functions
        .iter()
        .filter(|function| won.contains(&function.name))
        .filter_map(|function| library.get(&function.name).cloned())
        .collect();
    (improved, library)
}

/// The same for one instance of a generic function.
pub fn optimize_one(
    function: &IrFunction,
    library: &Library,
    frozen: &HashSet<String>,
) -> Option<IrFunction> {
    let mut current = function.clone();
    let mut won = false;
    for _ in 0..ROUNDS {
        let Some((better, fewer)) = improve(&current, library, frozen) else {
            break;
        };
        current = better;
        won |= fewer;
    }
    won.then_some(current)
}

/// One round over a function, and whether it makes fewer records.
fn improve(
    function: &IrFunction,
    library: &Library,
    frozen: &HashSet<String>,
) -> Option<(IrFunction, bool)> {
    let inlined = inline_calls(function, library);
    match replace_records(inlined.as_ref().unwrap_or(function), frozen) {
        Some(better) => Some((better, true)),
        None => inlined.map(|function| (function, false)),
    }
}

fn size(function: &IrFunction) -> usize {
    function.blocks.iter().map(|b| b.instructions.len()).sum()
}

fn has_regions(function: &IrFunction) -> bool {
    function.blocks.iter().any(|block| {
        matches!(block.terminator, None | Some(IrTerminator::RegionReturn(_)))
            || block
                .instructions
                .iter()
                .any(|instruction| matches!(instruction, IrInstr::Spawn { .. }))
    })
}

fn is_record(ty: &Ty) -> bool {
    match ty {
        Ty::Named(_) => true,
        Ty::Applied(name, _) => !matches!(
            name.as_str(),
            "Array"
                | "List"
                | "Map"
                | "Set"
                | "Option"
                | "Result"
                | "Task"
                | "Channel"
                | "Quantity"
        ),
        _ => false,
    }
}

fn is_scalar(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int | Ty::Float | Ty::Float32 | Ty::Bool | Ty::Char | Ty::Sized(_)
    )
}

/// The function of the program that an instruction runs, with its arguments, result and type.
fn called<'a>(
    instruction: &IrInstr,
    library: &'a Library,
    types: &HashMap<ValueId, Ty>,
) -> Option<(&'a IrFunction, Vec<ValueId>, Option<ValueId>, Ty)> {
    match instruction {
        IrInstr::Call {
            dst,
            callee,
            args,
            ty,
        } => Some((library.get(callee)?, args.clone(), *dst, ty.clone())),
        IrInstr::MethodCall {
            dst,
            method,
            receiver,
            args,
            ty,
        } => {
            let Ty::Named(owner) = types.get(receiver)? else {
                return None;
            };
            let target = library.get(&format!("{owner}.{method}"))?;
            let args = std::iter::once(*receiver).chain(args.iter().copied());
            Some((target, args.collect(), *dst, ty.clone()))
        }
        IrInstr::Binary {
            dst,
            op,
            left,
            right,
            ty,
        } => {
            let name = match op {
                BinOp::Add => "add",
                BinOp::Sub => "sub",
                BinOp::Mul => "mul",
                BinOp::Div => "div",
                _ => return None,
            };
            let (left_ty, right_ty) = (types.get(left)?, types.get(right)?);
            let (target, args) = match (left_ty, right_ty) {
                (Ty::Named(owner), Ty::Named(other)) if owner == other => {
                    (format!("{owner}.{name}"), vec![*left, *right])
                }
                (Ty::Float | Ty::Int, Ty::Named(owner)) => {
                    (format!("{owner}.r{name}"), vec![*right, *left])
                }
                _ => return None,
            };
            Some((library.get(&target)?, args, Some(*dst), ty.clone()))
        }
        _ => None,
    }
}

fn value_types(function: &IrFunction) -> HashMap<ValueId, Ty> {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(crate::ir::defined_value_type)
        .collect()
}

/// Whether the function can take the place of a call: small, about records, and with no call to the program left.
fn can_inline(function: &IrFunction, library: &Library) -> bool {
    let about_records =
        is_record(&function.ret) || function.params.iter().any(|(_, t)| is_record(t));
    if !about_records
        || size(function) > CALLEE_INSTRUCTIONS
        || function.blocks.len() > CALLEE_BLOCKS
        || !function.closures.is_empty()
        || has_regions(function)
    {
        return false;
    }
    let types = value_types(function);
    function.blocks.iter().all(|block| {
        block.instructions.iter().all(|instruction| {
            let plain = match instruction {
                IrInstr::Param { .. }
                | IrInstr::Const { .. }
                | IrInstr::Move { .. }
                | IrInstr::StoreLocal { .. }
                | IrInstr::Unary { .. }
                | IrInstr::Binary { .. }
                | IrInstr::Call { .. }
                | IrInstr::MethodCall { .. }
                | IrInstr::Field { .. }
                | IrInstr::FieldStore { .. }
                | IrInstr::Index { .. }
                | IrInstr::Phi { .. } => true,
                IrInstr::Aggregate { kind, .. } => kind.starts_with("record<"),
                _ => false,
            };
            plain && called(instruction, library, &types).is_none()
        })
    })
}

fn next_value(function: &IrFunction) -> ValueId {
    fn highest(function: &IrFunction, top: &mut ValueId) {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if let Some((value, _)) = crate::ir::defined_value_type(instruction) {
                    *top = (*top).max(value);
                }
            }
        }
        for closure in &function.closures {
            highest(&closure.body, top);
        }
    }
    let mut top = 0;
    highest(function, &mut top);
    top + 1
}

/// One round: every call of an accepted function in `function` is replaced by its body.
fn inline_calls(function: &IrFunction, library: &Library) -> Option<IrFunction> {
    if has_regions(function) {
        return None;
    }
    let mut out = function.clone();
    let mut types = value_types(function);
    let mut fresh = next_value(function);
    let mut replaced: HashMap<ValueId, ValueId> = HashMap::new();
    let mut accepted: HashMap<String, bool> = HashMap::new();
    let mut length = size(function);
    let mut any = false;
    let mut at = 0;
    while at < out.blocks.len() {
        let mut index = 0;
        while index < out.blocks[at].instructions.len() {
            let instruction = &out.blocks[at].instructions[index];
            let Some((callee, args, dst, ty)) = called(instruction, library, &types) else {
                index += 1;
                continue;
            };
            let fits = callee.name != function.name
                && length + size(callee) <= CALLER_INSTRUCTIONS
                && *accepted
                    .entry(callee.name.clone())
                    .or_insert_with(|| can_inline(callee, library))
                && callee.ret == ty
                && callee.params.len() == args.len()
                && callee
                    .params
                    .iter()
                    .zip(&args)
                    .all(|((_, param), arg)| types.get(arg) == Some(param));
            let returns: Vec<BlockId> = callee
                .blocks
                .iter()
                .filter(|block| matches!(block.terminator, Some(IrTerminator::Return(_))))
                .map(|block| block.id)
                .collect();
            if !fits || returns.is_empty() {
                index += 1;
                continue;
            }
            any = true;
            length += size(callee);
            // The values and the blocks of the callee get numbers of the caller.
            let mut names: HashMap<ValueId, ValueId> = HashMap::new();
            for block in &callee.blocks {
                for instruction in &block.instructions {
                    if let IrInstr::Param { dst, index, .. } = instruction {
                        names.insert(*dst, args[*index]);
                    } else if let Some((value, ty)) = crate::ir::defined_value_type(instruction) {
                        names.insert(value, fresh);
                        types.insert(fresh, ty);
                        fresh += 1;
                    }
                }
            }
            let single = callee.blocks.len() == 1;
            let base = out.blocks.len();
            let mut bodies: Vec<IrBlock> = callee.blocks.clone();
            for block in &mut bodies {
                block.id += base;
                block
                    .instructions
                    .retain(|i| !matches!(i, IrInstr::Param { .. } | IrInstr::StoreLocal { .. }));
                for instruction in &mut block.instructions {
                    rename(instruction, &mut |value| {
                        *value = names.get(value).copied().unwrap_or(*value)
                    });
                    if let IrInstr::Phi { incoming, .. } = instruction {
                        for (from, _) in incoming {
                            *from += base;
                        }
                    }
                }
                if let Some(terminator) = &mut block.terminator {
                    rename_terminator(terminator, &mut |value| {
                        *value = names.get(value).copied().unwrap_or(*value)
                    });
                    retarget(terminator, &mut |block| *block += base);
                }
            }
            let result = |block: &IrBlock| match block.terminator {
                Some(IrTerminator::Return(value)) => value,
                _ => None,
            };
            if single {
                let body = bodies.remove(0);
                match (dst, result(&body)) {
                    (Some(dst), Some(value)) => {
                        replaced.insert(dst, value);
                    }
                    (Some(_), None) => return None,
                    _ => {}
                }
                let count = body.instructions.len();
                out.blocks[at]
                    .instructions
                    .splice(index..=index, body.instructions);
                index += count;
                continue;
            }
            let after = base + bodies.len();
            let mut rest = out.blocks[at].instructions.split_off(index);
            rest.remove(0);
            let exits: Vec<(BlockId, Option<ValueId>)> = returns
                .iter()
                .map(|block| (base + block, result(&bodies[*block])))
                .collect();
            if let Some(dst) = dst {
                let mut incoming = Vec::new();
                for (block, value) in &exits {
                    incoming.push((*block, (*value)?));
                }
                if let [(_, value)] = incoming[..] {
                    replaced.insert(dst, value);
                } else if ty == Ty::Void {
                    rest.insert(
                        0,
                        IrInstr::Const {
                            dst,
                            value: "unit".to_string(),
                            ty: Ty::Void,
                        },
                    );
                } else {
                    rest.insert(0, IrInstr::Phi { dst, incoming, ty });
                }
            }
            for (block, _) in &exits {
                bodies[block - base].terminator = Some(IrTerminator::Goto(after));
            }
            let terminator = out.blocks[at]
                .terminator
                .replace(IrTerminator::Goto(base + callee.entry));
            let mut followers = Vec::new();
            if let Some(mut end) = terminator.clone() {
                retarget(&mut end, &mut |block| followers.push(*block));
            }
            out.blocks.extend(bodies);
            out.blocks.push(IrBlock {
                id: after,
                instructions: rest,
                terminator,
            });
            for follower in followers {
                for instruction in &mut out.blocks[follower].instructions {
                    if let IrInstr::Phi { incoming, .. } = instruction {
                        for (from, _) in incoming {
                            if *from == at {
                                *from = after;
                            }
                        }
                    }
                }
            }
            // The rest of this block is looked at as a block of its own.
            break;
        }
        at += 1;
    }
    if !any {
        return None;
    }
    substitute(&mut out, &replaced);
    Some(out)
}

fn substitute(function: &mut IrFunction, replaced: &HashMap<ValueId, ValueId>) {
    let mut follow = |value: &mut ValueId| {
        while let Some(next) = replaced.get(value) {
            *value = *next;
        }
    };
    for block in &mut function.blocks {
        for instruction in &mut block.instructions {
            rename_uses(instruction, &mut follow);
        }
        if let Some(terminator) = &mut block.terminator {
            rename_terminator(terminator, &mut follow);
        }
    }
}

fn retarget(terminator: &mut IrTerminator, change: &mut dyn FnMut(&mut BlockId)) {
    match terminator {
        IrTerminator::Goto(target) => change(target),
        IrTerminator::Branch {
            then_block,
            else_block,
            ..
        } => {
            change(then_block);
            change(else_block);
        }
        _ => {}
    }
}

fn rename_terminator(terminator: &mut IrTerminator, change: &mut dyn FnMut(&mut ValueId)) {
    match terminator {
        IrTerminator::Branch { condition, .. } => change(condition),
        IrTerminator::Return(Some(value)) | IrTerminator::RegionReturn(Some(value)) => {
            change(value)
        }
        _ => {}
    }
}

fn rename(instruction: &mut IrInstr, change: &mut dyn FnMut(&mut ValueId)) {
    rename_uses(instruction, change);
    if let Some(dst) = destination(instruction) {
        change(dst);
    }
}

fn destination(instruction: &mut IrInstr) -> Option<&mut ValueId> {
    match instruction {
        IrInstr::Const { dst, .. }
        | IrInstr::Move { dst, .. }
        | IrInstr::Unary { dst, .. }
        | IrInstr::Binary { dst, .. }
        | IrInstr::Field { dst, .. }
        | IrInstr::Index { dst, .. }
        | IrInstr::Aggregate { dst, .. }
        | IrInstr::Phi { dst, .. } => Some(dst),
        IrInstr::Call { dst, .. } | IrInstr::MethodCall { dst, .. } => dst.as_mut(),
        _ => None,
    }
}

/// Every value that the instruction reads.
fn rename_uses(instruction: &mut IrInstr, change: &mut dyn FnMut(&mut ValueId)) {
    match instruction {
        IrInstr::Move { source, .. }
        | IrInstr::DynBox { source, .. }
        | IrInstr::IterInit { source, .. } => change(source),
        IrInstr::StoreLocal { value, .. }
        | IrInstr::LocalSet { value, .. }
        | IrInstr::TryCheck { value, .. }
        | IrInstr::TryValue { value, .. }
        | IrInstr::TryError { value, .. }
        | IrInstr::TryErrorValue { value, .. }
        | IrInstr::Retain { value }
        | IrInstr::Release { value } => change(value),
        IrInstr::Unary { operand, .. } => change(operand),
        IrInstr::Binary { left, right, .. } => {
            change(left);
            change(right);
        }
        IrInstr::Call { args, .. } => args.iter_mut().for_each(change),
        IrInstr::ClosureCall { callee, args, .. } => {
            change(callee);
            args.iter_mut().for_each(change);
        }
        IrInstr::ClosureMake { captures, .. } => captures.iter_mut().for_each(change),
        IrInstr::MethodCall { receiver, args, .. } | IrInstr::DynCall { receiver, args, .. } => {
            change(receiver);
            args.iter_mut().for_each(change);
        }
        IrInstr::Field { object, .. } => change(object),
        IrInstr::FieldStore { object, value, .. } => {
            change(object);
            change(value);
        }
        IrInstr::Index { object, index, .. } => {
            change(object);
            change(index);
        }
        IrInstr::Aggregate { fields, .. } => fields.iter_mut().for_each(change),
        IrInstr::IterHasNext { iter, .. } | IrInstr::IterNext { iter, .. } => change(iter),
        IrInstr::PatternTest { subject, .. } | IrInstr::PatternBind { subject, .. } => {
            change(subject)
        }
        IrInstr::ChannelNew { capacity, .. } => capacity.iter_mut().for_each(change),
        IrInstr::ChannelSend { channel, value } => {
            change(channel);
            change(value);
        }
        IrInstr::ChannelReceive { channel, .. } | IrInstr::ChannelClose { channel } => {
            change(channel)
        }
        IrInstr::TaskJoin { task, .. } => change(task),
        IrInstr::Phi { incoming, .. } => incoming.iter_mut().for_each(|(_, value)| change(value)),
        IrInstr::Opaque { inputs, .. } => inputs.iter_mut().for_each(change),
        IrInstr::Param { .. }
        | IrInstr::Const { .. }
        | IrInstr::Global { .. }
        | IrInstr::LocalGet { .. }
        | IrInstr::Spawn { .. } => {}
    }
}

fn uses(instruction: &IrInstr) -> Vec<ValueId> {
    let mut found = Vec::new();
    rename_uses(&mut instruction.clone(), &mut |value| found.push(*value));
    found
}

/// Records joined by moves and phis: all of them stay, or all of them become their fields.
#[derive(Default)]
struct Group {
    members: Vec<ValueId>,
    /// Where its records are made.
    made: Vec<BlockId>,
    phis: usize,
    read: Vec<String>,
    stored: bool,
    /// Where one of them is used whole.
    escapes: Vec<BlockId>,
    broken: bool,
}

/// `function` with fewer records, or nothing when it has none to replace.
fn replace_records(function: &IrFunction, frozen: &HashSet<String>) -> Option<IrFunction> {
    if has_regions(function) {
        return None;
    }
    let mut out = function.clone();
    // An earlier round can have given variables to other records.
    let mut slots = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            IrInstr::LocalGet { slot, .. } | IrInstr::LocalSet { slot, .. } => Some(slot + 1),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let mut any = false;
    // A record inside another one is free once the outer one is gone.
    while let Some(next) = replace_round(&out, frozen, &mut slots) {
        out = next;
        any = true;
    }
    any.then_some(out)
}

fn root(parents: &mut HashMap<ValueId, ValueId>, value: ValueId) -> ValueId {
    let mut top = value;
    while let Some(next) = parents.get(&top).filter(|next| **next != top) {
        top = *next;
    }
    parents.insert(value, top);
    top
}

fn replace_round(
    function: &IrFunction,
    frozen: &HashSet<String>,
    slots: &mut usize,
) -> Option<IrFunction> {
    let types = value_types(function);
    let mut parents: HashMap<ValueId, ValueId> = HashMap::new();
    let mut outside: HashSet<ValueId> = HashSet::new();
    for (value, ty) in &types {
        if is_record(ty) {
            parents.insert(*value, *value);
        }
    }
    for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
        let Some((dst, _)) = crate::ir::defined_value_type(instruction) else {
            continue;
        };
        if !parents.contains_key(&dst) {
            continue;
        }
        let sources: Vec<ValueId> = match instruction {
            IrInstr::Aggregate {
                kind,
                fields,
                field_names,
                ..
            } if kind.starts_with("record<") && fields.len() == field_names.len() => continue,
            IrInstr::Move { source, .. } => vec![*source],
            IrInstr::Phi { incoming, .. } => incoming.iter().map(|(_, value)| *value).collect(),
            _ => {
                outside.insert(dst);
                continue;
            }
        };
        for source in sources {
            if types.get(&source) != types.get(&dst) {
                outside.insert(dst);
                continue;
            }
            let (a, b) = (root(&mut parents, dst), root(&mut parents, source));
            parents.insert(a, b);
        }
    }
    let mut groups: HashMap<ValueId, Group> = HashMap::new();
    let mut group_of: HashMap<ValueId, ValueId> = HashMap::new();
    let mut records: Vec<ValueId> = parents.keys().copied().collect();
    records.sort_unstable();
    for value in records {
        let top = root(&mut parents, value);
        group_of.insert(value, top);
        let group = groups.entry(top).or_default();
        group.members.push(value);
        group.broken |= outside.contains(&value);
    }
    for block in &function.blocks {
        for instruction in &block.instructions {
            match instruction {
                IrInstr::Field { object, field, .. } => {
                    if let Some(group) = group_of.get(object).and_then(|top| groups.get_mut(top)) {
                        if !group.read.contains(field) {
                            group.read.push(field.clone());
                        }
                    }
                    continue;
                }
                IrInstr::FieldStore { object, value, .. } => {
                    if let Some(group) = group_of.get(object).and_then(|top| groups.get_mut(top)) {
                        group.stored = true;
                    }
                    if let Some(group) = group_of.get(value).and_then(|top| groups.get_mut(top)) {
                        group.escapes.push(block.id);
                    }
                    continue;
                }
                IrInstr::Move { .. } | IrInstr::StoreLocal { .. } => continue,
                IrInstr::Phi { dst, .. } => {
                    if let Some(group) = group_of.get(dst).and_then(|top| groups.get_mut(top)) {
                        group.phis += 1;
                    }
                    continue;
                }
                IrInstr::Aggregate { dst, .. } => {
                    if let Some(group) = group_of.get(dst).and_then(|top| groups.get_mut(top)) {
                        group.made.push(block.id);
                    }
                }
                _ => {}
            }
            let whole: HashSet<ValueId> = uses(instruction).into_iter().collect();
            for value in whole {
                if let Some(group) = group_of.get(&value).and_then(|top| groups.get_mut(top)) {
                    group.escapes.push(block.id);
                }
            }
        }
        if let Some(IrTerminator::Return(Some(value))) = &block.terminator {
            if let Some(group) = group_of.get(value).and_then(|top| groups.get_mut(top)) {
                group.escapes.push(block.id);
            }
        }
    }
    let loops = loops(function);
    let mut tops: Vec<ValueId> = groups.keys().copied().collect();
    tops.sort_unstable();
    for top in tops {
        let group = &groups[&top];
        if group.broken || group.made.is_empty() {
            continue;
        }
        if group.stored {
            if group.phis == 0 && group.made.len() == 1 && group.escapes.is_empty() {
                if let Some(out) = with_slots(function, group, &types, slots) {
                    return Some(out);
                }
            }
            continue;
        }
        if !group.escapes.is_empty() {
            let known = match &types[&top] {
                Ty::Named(name) | Ty::Applied(name, _) => frozen.contains(name),
                _ => false,
            };
            // Making the record where it is needed whole must not make more of them than before.
            let useful = !group.read.is_empty() || group.phis > 0;
            if !known || !useful || !covered(&group.made, &group.escapes, &loops) {
                continue;
            }
        }
        if let Some(out) = with_fields(function, group, &types) {
            return Some(out);
        }
    }
    None
}

/// Whether each use can be matched with a different place that makes a record at least as often.
fn covered(made: &[BlockId], used: &[BlockId], loops: &[(BlockId, HashSet<BlockId>)]) -> bool {
    let around = |block: &BlockId| -> HashSet<BlockId> {
        loops
            .iter()
            .filter(|(_, body)| body.contains(block))
            .map(|(header, _)| *header)
            .collect()
    };
    let mut free: Vec<HashSet<BlockId>> = made.iter().map(around).collect();
    let mut wanted: Vec<HashSet<BlockId>> = used.iter().map(around).collect();
    wanted.sort_by_key(|loops| std::cmp::Reverse(loops.len()));
    for want in wanted {
        let best = (0..free.len())
            .filter(|index| want.is_subset(&free[*index]))
            .min_by_key(|index| free[*index].len());
        match best {
            Some(index) => {
                free.swap_remove(index);
            }
            None => return false,
        }
    }
    true
}

/// The loops of the function: the block that starts each one, and all its blocks.
fn loops(function: &IrFunction) -> Vec<(BlockId, HashSet<BlockId>)> {
    let next: Vec<Vec<BlockId>> = function
        .blocks
        .iter()
        .map(|block| {
            let mut targets = Vec::new();
            if let Some(mut terminator) = block.terminator.clone() {
                retarget(&mut terminator, &mut |target| targets.push(*target));
            }
            targets
        })
        .collect();
    let mut before = vec![Vec::new(); next.len()];
    for (from, targets) in next.iter().enumerate() {
        for target in targets {
            before[*target].push(from);
        }
    }
    let mut found: Vec<(BlockId, HashSet<BlockId>)> = Vec::new();
    // 1: on the path from the entry, 2: done.
    let mut state = vec![0u8; next.len()];
    let mut path = vec![(function.entry, 0usize)];
    state[function.entry] = 1;
    while let Some((block, at)) = path.pop() {
        let Some(target) = next[block].get(at).copied() else {
            state[block] = 2;
            continue;
        };
        path.push((block, at + 1));
        if state[target] == 0 {
            state[target] = 1;
            path.push((target, 0));
        } else if state[target] == 1 {
            let mut body = HashSet::from([target]);
            let mut pending = vec![block];
            while let Some(member) = pending.pop() {
                if body.insert(member) {
                    pending.extend(&before[member]);
                }
            }
            match found.iter_mut().find(|(header, _)| *header == target) {
                Some((_, blocks)) => blocks.extend(body),
                None => found.push((target, body)),
            }
        }
    }
    found
}

type Shape = (String, Vec<String>, Ty);

/// The kind, the names of the fields and the type of the records of the group.
fn shape(function: &IrFunction, members: &HashSet<ValueId>) -> Option<Shape> {
    let mut found: Option<Shape> = None;
    for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
        if let IrInstr::Aggregate {
            dst,
            kind,
            field_names,
            ty,
            ..
        } = instruction
        {
            if members.contains(dst) {
                let same = |names: &[String]| {
                    names.len() == field_names.len()
                        && names.iter().all(|n| field_names.contains(n))
                };
                match &found {
                    None => found = Some((kind.clone(), field_names.clone(), ty.clone())),
                    Some((k, names, t)) if k == kind && t == ty && same(names) => {}
                    _ => return None,
                }
            }
        }
    }
    found
}

/// Records that never change: each field of each record is a value, joined where the records were joined.
fn with_fields(
    function: &IrFunction,
    group: &Group,
    types: &HashMap<ValueId, Ty>,
) -> Option<IrFunction> {
    let members: HashSet<ValueId> = group.members.iter().copied().collect();
    let (kind, names, ty) = shape(function, &members)?;
    let wanted: Vec<String> = if group.escapes.is_empty() {
        group.read.clone()
    } else {
        names.clone()
    };
    let mut fresh = next_value(function);
    let mut parts: HashMap<(ValueId, String), ValueId> = HashMap::new();
    let mut field_types: HashMap<String, Ty> = HashMap::new();
    let mut moves: HashMap<ValueId, ValueId> = HashMap::new();
    for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
        match instruction {
            IrInstr::Aggregate {
                dst,
                fields,
                field_names,
                ..
            } if members.contains(dst) => {
                for (name, value) in field_names.iter().zip(fields) {
                    let ty = types.get(value)?;
                    if field_types
                        .entry(name.clone())
                        .or_insert_with(|| ty.clone())
                        != ty
                    {
                        return None;
                    }
                    parts.insert((*dst, name.clone()), *value);
                }
            }
            IrInstr::Phi { dst, .. } if members.contains(dst) => {
                for name in &wanted {
                    parts.insert((*dst, name.clone()), fresh);
                    fresh += 1;
                }
            }
            IrInstr::Move { dst, source, .. } if members.contains(dst) => {
                moves.insert(*dst, *source);
            }
            _ => {}
        }
    }
    let part = |value: ValueId, name: &str| -> Option<ValueId> {
        let mut value = value;
        while let Some(source) = moves.get(&value) {
            value = *source;
        }
        parts.get(&(value, name.to_string())).copied()
    };
    let mut out = function.clone();
    let mut replaced: HashMap<ValueId, ValueId> = HashMap::new();
    for block in &mut out.blocks {
        let mut joins = Vec::new();
        let mut body = Vec::new();
        for mut instruction in std::mem::take(&mut block.instructions) {
            match &instruction {
                IrInstr::Aggregate { dst, .. } | IrInstr::Move { dst, .. }
                    if members.contains(dst) =>
                {
                    continue
                }
                IrInstr::StoreLocal { value, .. } if members.contains(value) => continue,
                IrInstr::Phi { dst, incoming, .. } if members.contains(dst) => {
                    for name in &wanted {
                        let mut values = Vec::new();
                        for (from, value) in incoming {
                            values.push((*from, part(*value, name)?));
                        }
                        joins.push(IrInstr::Phi {
                            dst: part(*dst, name)?,
                            incoming: values,
                            ty: field_types.get(name)?.clone(),
                        });
                    }
                    continue;
                }
                IrInstr::Phi { .. } => {
                    joins.push(instruction);
                    continue;
                }
                IrInstr::Field {
                    dst,
                    object,
                    field,
                    ty,
                } if members.contains(object) => {
                    if field_types.get(field)? != ty {
                        return None;
                    }
                    replaced.insert(*dst, part(*object, field)?);
                    continue;
                }
                _ => {}
            }
            let mut whole: Vec<ValueId> = uses(&instruction);
            whole.retain(|value| members.contains(value));
            whole.sort_unstable();
            whole.dedup();
            for value in whole {
                let mut fields = Vec::new();
                for name in &names {
                    fields.push(part(value, name)?);
                }
                body.push(IrInstr::Aggregate {
                    dst: fresh,
                    kind: kind.clone(),
                    fields,
                    field_names: names.clone(),
                    ty: ty.clone(),
                });
                rename_uses(&mut instruction, &mut |used| {
                    if *used == value {
                        *used = fresh;
                    }
                });
                fresh += 1;
            }
            body.push(instruction);
        }
        if let Some(IrTerminator::Return(Some(value))) = &mut block.terminator {
            if members.contains(value) {
                let mut fields = Vec::new();
                for name in &names {
                    fields.push(part(*value, name)?);
                }
                body.push(IrInstr::Aggregate {
                    dst: fresh,
                    kind: kind.clone(),
                    fields,
                    field_names: names.clone(),
                    ty: ty.clone(),
                });
                *value = fresh;
                fresh += 1;
            }
        }
        joins.extend(body);
        block.instructions = joins;
    }
    substitute(&mut out, &replaced);
    Some(out)
}

/// A record whose fields change, but with a single name: each field is a variable of the function.
fn with_slots(
    function: &IrFunction,
    group: &Group,
    types: &HashMap<ValueId, Ty>,
    slots: &mut usize,
) -> Option<IrFunction> {
    let members: HashSet<ValueId> = group.members.iter().copied().collect();
    let (_, names, _) = shape(function, &members)?;
    let slot = |name: &str| Some(*slots + names.iter().position(|field| field == name)?);
    let mut field_types: HashMap<String, Ty> = HashMap::new();
    let mut out = function.clone();
    for block in &mut out.blocks {
        let mut body = Vec::new();
        for instruction in std::mem::take(&mut block.instructions) {
            match &instruction {
                IrInstr::Aggregate {
                    dst,
                    fields,
                    field_names,
                    ..
                } if members.contains(dst) => {
                    for (name, value) in field_names.iter().zip(fields) {
                        let ty = types.get(value).filter(|ty| is_scalar(ty))?.clone();
                        field_types.insert(name.clone(), ty.clone());
                        body.push(IrInstr::LocalSet {
                            slot: slot(name)?,
                            value: *value,
                            ty,
                        });
                    }
                }
                IrInstr::Move { dst, .. } if members.contains(dst) => {}
                IrInstr::StoreLocal { value, .. } if members.contains(value) => {}
                IrInstr::Field {
                    dst,
                    object,
                    field,
                    ty,
                } if members.contains(object) => body.push(IrInstr::LocalGet {
                    dst: *dst,
                    slot: slot(field)?,
                    ty: ty.clone(),
                }),
                IrInstr::FieldStore {
                    object,
                    field,
                    value,
                } if members.contains(object) => body.push(IrInstr::LocalSet {
                    slot: slot(field)?,
                    value: *value,
                    ty: types.get(value)?.clone(),
                }),
                _ => body.push(instruction),
            }
        }
        block.instructions = body;
    }
    // Reads and writes must have the type that the field started with.
    let declared: HashMap<usize, &Ty> = names
        .iter()
        .enumerate()
        .filter_map(|(at, name)| Some((*slots + at, field_types.get(name)?)))
        .collect();
    for instruction in out.blocks.iter().flat_map(|b| &b.instructions) {
        if let IrInstr::LocalGet { slot, ty, .. } | IrInstr::LocalSet { slot, ty, .. } = instruction
        {
            if *slot >= *slots && declared.get(slot) != Some(&ty) {
                return None;
            }
        }
    }
    *slots += names.len();
    Some(out)
}

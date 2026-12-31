//! The List methods that native programs take from `lists.ostrin`. Both compare the same elements in the same order: a
//! `compare` or an `equals` of the program can print, or not be an order at all.

use super::*;

type Items = Rc<RefCell<Vec<Value>>>;

/// The methods that this file runs. The rest are in `eval_call`.
const METHODS: &[&str] = &[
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

fn new_list(items: Vec<Value>) -> Value {
    Value::List(Rc::new(RefCell::new(items)))
}

fn option(value: Option<Value>) -> Value {
    value.map_or_else(none_value, some_value)
}

/// How two values of a type that the program cannot give an order of its own compare.
fn plain_order(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
        (Value::Float(a), Value::Float(b)) => a.partial_cmp(b),
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        (Value::Char(a), Value::Char(b)) => Some(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

/// True when every element is of the same plain type and has a place in its order, which NaN has not.
fn plainly_ordered(items: &[Value]) -> bool {
    items
        .first()
        .is_some_and(|first| items.iter().all(|item| plain_order(first, item).is_some()))
}

fn plain_position(list: &RefCell<Vec<Value>>, target: &Value) -> Option<usize> {
    let is_target = |item: &Value| plain_order(item, target).is_some_and(|order| order.is_eq());
    list.borrow().iter().position(is_target)
}

/// `contains` for elements of a plain type.
pub(super) fn has_plain(list: &RefCell<Vec<Value>>, target: &Value) -> bool {
    plain_position(list, target).is_some()
}

/// `sorted` for elements of a plain type.
pub(super) fn sorted_plain(items: Vec<Value>) -> Vec<Value> {
    let mut items = items;
    if plainly_ordered(&items) {
        items.sort_by(|a, b| plain_order(a, b).unwrap_or(std::cmp::Ordering::Equal));
        return items;
    }
    let greater = |a: usize, b: usize| {
        let order = plain_order(&items[a], &items[b]);
        Ok(order.is_some_and(|order| order.is_gt()))
    };
    match merge_sort((0..items.len()).collect(), greater) {
        Ok(order) => order.into_iter().map(|at| items[at].clone()).collect(),
        Err(_) => items,
    }
}

/// The same merges as `ostrin_list_sorted`.
fn merge_sort(
    positions: Vec<usize>,
    mut greater: impl FnMut(usize, usize) -> Result<bool, RuntimeError>,
) -> Result<Vec<usize>, RuntimeError> {
    let mut from = positions;
    let total = from.len();
    let mut into = from.clone();
    let mut width = 1;
    while width < total {
        let mut start = 0;
        while start < total {
            let middle = (start + width).min(total);
            let end = (middle + width).min(total);
            let (mut left, mut right) = (start, middle);
            for slot in &mut into[start..end] {
                let take_right = left == middle || right < end && greater(from[left], from[right])?;
                let taken = if take_right { &mut right } else { &mut left };
                *slot = from[*taken];
                *taken += 1;
            }
            start = end;
        }
        std::mem::swap(&mut from, &mut into);
        width *= 2;
    }
    Ok(from)
}

fn located_range(e: &Expr) -> Option<SourceRange> {
    match e {
        Expr::Located(_, range) => Some(*range),
        _ => None,
    }
}

fn out_of_bounds(index: i64) -> RuntimeError {
    RuntimeError::Error(format!("index out of bounds: {index}"))
}

impl Interpreter {
    /// Runs `method` on a list, or gives `None` when it is not one of the methods here.
    pub(super) fn list_method(
        &mut self,
        list: &Items,
        method: &str,
        callee: &Expr,
        args: &[Arg],
        env: &Env,
    ) -> Option<EvalResult> {
        METHODS
            .contains(&method)
            .then(|| self.run_list_method(list, method, callee, args, env))
    }

    fn run_list_method(
        &mut self,
        list: &Items,
        method: &str,
        callee: &Expr,
        args: &[Arg],
        env: &Env,
    ) -> EvalResult {
        let mut given = Vec::with_capacity(args.len());
        for arg in args {
            given.push(self.eval_arg(arg, env)?);
        }
        let mut given = given.into_iter();
        let mut next = || {
            given
                .next()
                .ok_or_else(|| RuntimeError::Error(format!("'{method}' expects another argument")))
        };
        Ok(match method {
            "is_empty" => Value::Bool(list.borrow().is_empty()),
            "first" => option(list.borrow().first().cloned()),
            "last" => option(list.borrow().last().cloned()),
            "get" => {
                let index = usize::try_from(as_i64(&next()?)?).ok();
                option(index.and_then(|index| list.borrow().get(index).cloned()))
            }
            "contains" => Value::Bool(self.position(list, &next()?, env)?.is_some()),
            "index_of" => {
                let found = self.position(list, &next()?, env)?;
                option(found.map(|index| Value::Int(index as i64)))
            }
            "slice" => {
                let (start, end) = (as_i64(&next()?)?, as_i64(&next()?)?);
                let items = list.borrow();
                if start < 0 || end < start || end > items.len() as i64 {
                    return Err(RuntimeError::Error(format!(
                        "'slice' range out of bounds: {start} until {end}"
                    )));
                }
                new_list(items[start as usize..end as usize].to_vec())
            }
            "concat" => {
                let Value::List(other) = next()? else {
                    return Err(RuntimeError::Error("'concat' expects a List".to_string()));
                };
                let mut out = list.borrow().clone();
                out.extend_from_slice(&other.borrow());
                new_list(out)
            }
            "reversed" => new_list(list.borrow().iter().rev().cloned().collect()),
            "sorted" => {
                let items = list.borrow().clone();
                let order = self.sorted_positions(&items, env)?;
                new_list(order.into_iter().map(|at| items[at].clone()).collect())
            }
            "sorted_by" => {
                let key = next()?;
                let items = list.borrow().clone();
                let mut keys = Vec::with_capacity(items.len());
                for item in &items {
                    keys.push(self.call_callable(key.clone(), vec![item.clone()], env)?);
                }
                let order = self.sorted_positions(&keys, env)?;
                new_list(order.into_iter().map(|at| items[at].clone()).collect())
            }
            "sum" => {
                let items = list.borrow().clone();
                self.sum(&items, callee, env)?
            }
            "max" | "min" => {
                let mut best = list.borrow().first().cloned();
                let mut at = 1;
                // A `compare` of the program may change the list.
                while let (Some(kept), Some(item)) = (&best, list.borrow().get(at).cloned()) {
                    let better = if method == "max" {
                        self.is_greater(&item, kept, env)?
                    } else {
                        self.is_greater(kept, &item, env)?
                    };
                    if better {
                        best = Some(item);
                    }
                    at += 1;
                }
                option(best)
            }
            "insert" => {
                let index = as_i64(&next()?)?;
                let value = next()?;
                let mut items = list.borrow_mut();
                match usize::try_from(index) {
                    Ok(at) if at <= items.len() => items.insert(at, value),
                    _ => return Err(out_of_bounds(index)),
                }
                Value::Void
            }
            "pop" => {
                let last = list.borrow_mut().pop();
                option(last)
            }
            "clear" => {
                // What the values release may look at this list, so it is already empty by then.
                let items = std::mem::take(&mut *list.borrow_mut());
                drop(items);
                Value::Void
            }
            _ => unreachable!("'{method}' is not in METHODS"),
        })
    }

    fn is_greater(&mut self, a: &Value, b: &Value, env: &Env) -> Result<bool, RuntimeError> {
        if let Some(order) = plain_order(a, b) {
            return Ok(order.is_gt());
        }
        Ok(truthy(&self.eval_binary(
            BinOp::Gt,
            a.clone(),
            b.clone(),
            env,
        )?))
    }

    fn position(
        &mut self,
        list: &Items,
        target: &Value,
        env: &Env,
    ) -> Result<Option<usize>, RuntimeError> {
        if matches!(
            target,
            Value::Int(_) | Value::Float(_) | Value::String(_) | Value::Bool(_)
        ) {
            return Ok(plain_position(list, target));
        }
        let mut at = 0;
        loop {
            // An `equals` of the program may change the list.
            let Some(item) = list.borrow().get(at).cloned() else {
                return Ok(None);
            };
            if truthy(&self.eval_binary(BinOp::Eq, item, target.clone(), env)?) {
                return Ok(Some(at));
            }
            at += 1;
        }
    }

    /// The positions of `keys` from the smallest to the greatest; equal ones keep their order.
    fn sorted_positions(&mut self, keys: &[Value], env: &Env) -> Result<Vec<usize>, RuntimeError> {
        let mut from: Vec<usize> = (0..keys.len()).collect();
        if plainly_ordered(keys) {
            from.sort_by(|a, b| {
                plain_order(&keys[*a], &keys[*b]).unwrap_or(std::cmp::Ordering::Equal)
            });
            return Ok(from);
        }
        merge_sort(from, |a, b| self.is_greater(&keys[a], &keys[b], env))
    }

    fn sum(&mut self, items: &[Value], callee: &Expr, env: &Env) -> EvalResult {
        let mut total = match items.first() {
            Some(Value::Int(_)) => Value::Int(0),
            Some(Value::Float(_)) => Value::Float(0.0),
            Some(Value::F32(_)) => Value::F32(0.0),
            Some(Value::Sized(_, kind)) => Value::Sized(0, *kind),
            Some(first) => {
                let mut total = first.clone();
                for item in &items[1..] {
                    total = self.eval_binary(BinOp::Add, total, item.clone(), env)?;
                }
                return Ok(total);
            }
            None => return self.empty_sum(callee),
        };
        for item in items {
            total = match (&total, item) {
                (Value::Float(a), Value::Float(b)) => Value::Float(a + b),
                (Value::Int(a), Value::Int(b)) if a.checked_add(*b).is_some() => Value::Int(a + b),
                _ => self.eval_binary(BinOp::Add, total, item.clone(), env)?,
            };
        }
        Ok(total)
    }

    /// An empty list does not know what it is a list of, but the checker does.
    fn empty_sum(&self, callee: &Expr) -> EvalResult {
        let kind = located_range(callee).and_then(|range| {
            let key = crate::typeck::ExprKey {
                file: self
                    .call_stack
                    .last()
                    .and_then(|frame| frame.decl.source_file.clone()),
                start: range.start,
                end: range.end,
            };
            self.sum_kinds.get(&key).copied()
        });
        match kind {
            Some(SumKind::Float) => Ok(Value::Float(0.0)),
            Some(SumKind::Float32) => Ok(Value::F32(0.0)),
            Some(SumKind::Sized(kind)) => Ok(Value::Sized(0, kind)),
            Some(SumKind::Quantity) => Err(RuntimeError::Error(
                "'sum' of an empty list has no unit".to_string(),
            )),
            None => Ok(Value::Int(0)),
        }
    }
}

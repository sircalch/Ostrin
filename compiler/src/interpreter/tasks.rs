//! The cooperative scheduler of the interpreter, with the same rules as `task_runtime.c` for native programs.
//!
//! A started task has a stack of its own, so it can pause in the middle of a call while others go on. Whoever waits runs
//! the oldest task that can go on; when there is none, a task pauses and `main` fails, because nothing can happen any more.
//! Only the tasks that may be able to go on are asked: a paused one is asked again when something wakes it up. A task that
//! can go on is among them, or an older one of its scope that waits for the same thing is: one message wakes up one task.
//! WebAssembly has no stacks to switch: there a task runs to its end on the stack of whoever waits for it.

use super::*;

/// What a paused task waits for.
#[derive(Clone)]
pub(super) enum Wait {
    Channel(Rc<RefCell<ChannelState>>),
    Select(Vec<Value>),
    Task(Rc<RefCell<TaskState>>),
    /// The end of a `spawn_scope`: a cancelled task waits for its children too.
    Group(Rc<RefCell<TaskGroup>>),
}

/// The tasks that wait for a channel or a task, by age, for each scope that they belong to.
#[derive(Default)]
pub(super) struct Waiters(Vec<(usize, BTreeSet<u64>)>);

impl Waiters {
    /// The oldest one of each scope.
    fn first(&self) -> Vec<u64> {
        self.0
            .iter()
            .filter_map(|(_, waiting)| waiting.first().copied())
            .collect()
    }

    #[cfg(not(target_family = "wasm"))]
    fn enter(&mut self, scope: usize, ordinal: u64) {
        match self.0.iter_mut().find(|(other, _)| *other == scope) {
            Some((_, waiting)) => {
                waiting.insert(ordinal);
            }
            None => self.0.push((scope, BTreeSet::from([ordinal]))),
        }
    }

    /// Gives the next one of the same scope.
    #[cfg(not(target_family = "wasm"))]
    fn leave(&mut self, scope: usize, ordinal: u64) -> Option<u64> {
        let at = self.0.iter().position(|(other, _)| *other == scope)?;
        let waiting = &mut self.0[at].1;
        waiting.remove(&ordinal);
        let next = waiting.first().copied();
        if next.is_none() {
            self.0.swap_remove(at);
        }
        next
    }
}

pub(super) struct Paused {
    wait: Wait,
    #[cfg(not(target_family = "wasm"))]
    coroutine: fibers::TaskCoroutine,
}

/// What the interpreter knows about the code that runs now, apart from what is on the stack.
#[cfg(not(target_family = "wasm"))]
#[derive(Default)]
struct Execution {
    call_stack: Vec<CallFrame>,
    active_tasks: Vec<Rc<RefCell<TaskState>>>,
    scope_groups: Vec<Rc<RefCell<TaskGroup>>>,
    in_declared_body: bool,
    yielder: Option<*const fibers::TaskYielder>,
}

#[cfg(not(target_family = "wasm"))]
mod fibers {
    use super::*;
    use corosensei::{stack::DefaultStack, Coroutine, Yielder};

    /// Both sides of a switch hand over the interpreter, so that the compiler knows that the other side changes it.
    pub(super) type TaskCoroutine = Coroutine<*mut Interpreter, *mut Interpreter, EvalResult>;
    pub(super) type TaskYielder = Yielder<*mut Interpreter, *mut Interpreter>;

    /// The tree walker uses large frames. Only the pages that a stack uses take memory.
    const STACK_BYTES: usize = 64 * 1024 * 1024;
    const SPARE_STACKS: usize = 64;

    #[derive(Default)]
    pub(in crate::interpreter) struct Fibers {
        pub(super) yielder: Option<*const TaskYielder>,
        /// What the task that pauses now waits for.
        pub(super) wait: Option<Wait>,
        spare: Vec<DefaultStack>,
    }

    impl Fibers {
        pub(super) fn take_stack(&mut self) -> Result<DefaultStack, RuntimeError> {
            match self.spare.pop() {
                Some(stack) => Ok(stack),
                None => DefaultStack::new(STACK_BYTES).map_err(|error| {
                    RuntimeError::Error(format!("cannot make a stack for a task: {error}"))
                }),
            }
        }

        pub(super) fn give_stack(&mut self, stack: DefaultStack) {
            if self.spare.len() < SPARE_STACKS {
                self.spare.push(stack);
            }
        }
    }
}

#[cfg(not(target_family = "wasm"))]
pub(super) use fibers::Fibers;

#[cfg(target_family = "wasm")]
#[derive(Default)]
pub(super) struct Fibers;

fn has_ended(task: &Rc<RefCell<TaskState>>) -> bool {
    !matches!(
        task.borrow().status,
        TaskStatus::Pending | TaskStatus::Running
    )
}

fn channel_is_ready(channel: &Rc<RefCell<ChannelState>>) -> bool {
    let channel = channel.borrow();
    !channel.queue.is_empty() || channel.closed
}

impl Interpreter {
    /// The result of a task, once it has ended.
    pub(super) fn join_task(&mut self, task: Rc<RefCell<TaskState>>) -> EvalResult {
        let current = self.active_tasks.last().cloned();
        if let Some(current) = &current {
            current.borrow_mut().joining = Some(task.clone());
        }
        let result = self.join_until_ended(&task);
        if let Some(current) = &current {
            current.borrow_mut().joining = None;
        }
        result
    }

    fn join_until_ended(&mut self, task: &Rc<RefCell<TaskState>>) -> EvalResult {
        loop {
            let status = task.borrow().status;
            match status {
                TaskStatus::Pending => {
                    if let Some(result) = self.advance_task(task)? {
                        return Ok(result);
                    }
                }
                TaskStatus::Running => {
                    if self.join_is_cyclic(task) {
                        return Err(RuntimeError::Error(
                            "cyclic task join would deadlock".to_string(),
                        ));
                    }
                    self.wait_step(
                        Wait::Task(task.clone()),
                        "task join would block: no runnable task remains",
                    )?;
                    if !has_ended(task) {
                        self.check_task_cancellation()?;
                    }
                }
                TaskStatus::Completed | TaskStatus::Failed => {
                    return match task.borrow().result.clone() {
                        Some(Ok(value)) => Ok(value),
                        Some(Err(error)) => {
                            Err(RuntimeError::Error(format!("task failed: {error}")))
                        }
                        None => Err(RuntimeError::Error("ended task has no result".to_string())),
                    };
                }
                TaskStatus::Cancelled => {
                    return Err(RuntimeError::Error("task was cancelled".to_string()));
                }
            }
        }
    }

    /// True when the running task would wait for itself.
    #[cfg(not(target_family = "wasm"))]
    fn join_is_cyclic(&self, task: &Rc<RefCell<TaskState>>) -> bool {
        let Some(current) = self.active_tasks.last() else {
            return false;
        };
        let mut next = Some(task.clone());
        while let Some(task) = next {
            if Rc::ptr_eq(&task, current) {
                return true;
            }
            if has_ended(&task) {
                return false;
            }
            next = task.borrow().joining.clone();
        }
        false
    }

    #[cfg(target_family = "wasm")]
    fn join_is_cyclic(&self, _task: &Rc<RefCell<TaskState>>) -> bool {
        true
    }

    fn task_can_run(&self, task: &Rc<RefCell<TaskState>>) -> bool {
        let state = task.borrow();
        if state.status == TaskStatus::Pending {
            return true;
        }
        let Some(paused) = &state.paused else {
            return false;
        };
        let cancelled = state.cancel_requested
            || state
                .group
                .as_ref()
                .is_some_and(|group| group.borrow().cancel_requested);
        (cancelled && !matches!(paused.wait, Wait::Group(_))) || self.is_ready(&paused.wait)
    }

    fn is_ready(&self, wait: &Wait) -> bool {
        match wait {
            Wait::Channel(channel) => channel_is_ready(channel),
            Wait::Select(channels) => channels
                .iter()
                .any(|channel| matches!(channel, Value::Channel(state) if channel_is_ready(state))),
            Wait::Task(task) => has_ended(task),
            Wait::Group(group) => {
                group.borrow().members.is_empty() || self.first_ready_in(group).is_some()
            }
        }
    }

    pub(super) fn add_task(&mut self, task: &Rc<RefCell<TaskState>>) {
        let ordinal = task.borrow().ordinal;
        if let Some(group) = &task.borrow().group {
            group.borrow_mut().members.insert(ordinal);
        }
        self.tasks.insert(ordinal, task.clone());
        self.make_ready(ordinal);
    }

    /// The task may be able to go on. Then so may the one that waits for the end of its scope, to run it.
    pub(super) fn make_ready(&mut self, mut ordinal: u64) {
        while let Some(task) = self.tasks.get(&ordinal) {
            self.ready_tasks.insert(ordinal);
            let task = task.borrow();
            let Some(group) = &task.group else { return };
            let mut group = group.borrow_mut();
            if !group.ready.insert(ordinal) {
                return;
            }
            let Some(waiter) = group.waiter else { return };
            ordinal = waiter;
        }
    }

    pub(super) fn wake_channel(&mut self, channel: &Rc<RefCell<ChannelState>>) {
        if channel.borrow().waiters.0.is_empty() {
            return;
        }
        let first = channel.borrow().waiters.first();
        for ordinal in first {
            self.make_ready(ordinal);
        }
    }

    /// A task has ended: whoever waits for it, or for its scope, can go on.
    pub(super) fn forget_task(&mut self, task: &Rc<RefCell<TaskState>>) {
        let ordinal = task.borrow().ordinal;
        self.tasks.remove(&ordinal);
        self.ready_tasks.remove(&ordinal);
        let mut woken = task.borrow().waiters.first();
        if let Some(group) = &task.borrow().group {
            let mut group = group.borrow_mut();
            group.members.remove(&ordinal);
            group.ready.remove(&ordinal);
            if group.members.is_empty() {
                woken.extend(group.waiter);
            }
        }
        for ordinal in woken {
            self.make_ready(ordinal);
        }
    }

    fn can_run(&self, ordinal: u64) -> Option<Rc<RefCell<TaskState>>> {
        self.tasks
            .get(&ordinal)
            .filter(|task| self.task_can_run(task))
            .cloned()
    }

    /// The oldest candidate of a scope that can go on. Those before it are dropped.
    fn first_ready_in(&self, group: &Rc<RefCell<TaskGroup>>) -> Option<Rc<RefCell<TaskState>>> {
        loop {
            let ordinal = group.borrow().ready.first().copied()?;
            if let Some(task) = self.can_run(ordinal) {
                return Some(task);
            }
            group.borrow_mut().ready.remove(&ordinal);
        }
    }

    fn first_ready(&mut self) -> Option<Rc<RefCell<TaskState>>> {
        loop {
            let ordinal = self.ready_tasks.first().copied()?;
            if let Some(task) = self.can_run(ordinal) {
                return Some(task);
            }
            self.ready_tasks.remove(&ordinal);
        }
    }

    /// Runs the oldest task that can go on, of one group or of all, until it ends or pauses. False when there is none.
    pub(super) fn run_next_task(
        &mut self,
        group: Option<&Rc<RefCell<TaskGroup>>>,
    ) -> Result<bool, RuntimeError> {
        let task = match group {
            Some(group) => self.first_ready_in(group),
            None => self.first_ready(),
        };
        let Some(task) = task else { return Ok(false) };
        match self.advance_task(&task) {
            Ok(_) | Err(RuntimeError::TaskCancelled) => Ok(true),
            Err(error) => Err(error),
        }
    }

    /// One step of a wait: lets another task go on or, if none can, pauses this one until it is ready or cancelled. The
    /// caller repeats it until it has what it waits for.
    pub(super) fn wait_step(&mut self, wait: Wait, message: &str) -> Result<(), RuntimeError> {
        if self.run_next_task(None)? || self.pause_task(wait) {
            return Ok(());
        }
        Err(RuntimeError::Error(message.to_string()))
    }

    pub(super) fn drain_task_group(
        &mut self,
        group: &Rc<RefCell<TaskGroup>>,
    ) -> Result<(), RuntimeError> {
        loop {
            while self.run_next_task(Some(group))? {}
            if group.borrow().members.is_empty() {
                return Ok(());
            }
            self.wait_step(
                Wait::Group(group.clone()),
                "task scope would block: no runnable task remains",
            )?;
        }
    }

    /// The program is over: paused tasks leave through their cancellation, and those that never ran are forgotten.
    pub(super) fn end_tasks(&mut self) {
        let tasks: Vec<_> = self.tasks.values().cloned().collect();
        for task in &tasks {
            if task.borrow().status == TaskStatus::Pending {
                task.borrow_mut().status = TaskStatus::Cancelled;
                self.forget_task(task);
            } else {
                task.borrow_mut().cancel_requested = true;
                let ordinal = task.borrow().ordinal;
                self.make_ready(ordinal);
            }
        }
        drop(tasks);
        while !matches!(self.run_next_task(None), Ok(false)) {}
        self.tasks.clear();
        self.ready_tasks.clear();
    }

    /// Runs the body of a task that starts now. The interpreter's state is already the task's own.
    fn run_task_body(&mut self, task: &Rc<RefCell<TaskState>>) -> EvalResult {
        let (body, env) = {
            let state = task.borrow();
            (state.body.clone(), state.env.clone())
        };
        match self.eval_detached_body(&body, &env) {
            Ok(value) | Err(RuntimeError::Return(value)) => Ok(value),
            Err(RuntimeError::TaskCancelled) => Err(RuntimeError::TaskCancelled),
            Err(error) => Err(RuntimeError::Error(Self::task_error(error))),
        }
    }

    /// Records how a task ended, and gives its result as its waiter sees it.
    fn end_task(&mut self, task: &Rc<RefCell<TaskState>>, outcome: EvalResult) -> EvalResult {
        {
            let mut state = task.borrow_mut();
            state.active_scope_groups.clear();
            let (status, result) = match &outcome {
                Ok(value) => (TaskStatus::Completed, Ok(value.clone())),
                Err(RuntimeError::Error(error)) => (TaskStatus::Failed, Err(error.clone())),
                Err(_) => (TaskStatus::Cancelled, Err("task was cancelled".to_string())),
            };
            state.status = status;
            state.result = Some(result);
        }
        self.forget_task(task);
        match outcome {
            Err(RuntimeError::Error(error)) => {
                Err(RuntimeError::Error(format!("task failed: {error}")))
            }
            outcome => outcome,
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl Interpreter {
    fn swap_execution(&mut self, with: Execution) -> Execution {
        Execution {
            call_stack: std::mem::replace(&mut self.call_stack, with.call_stack),
            active_tasks: std::mem::replace(&mut self.active_tasks, with.active_tasks),
            scope_groups: std::mem::replace(&mut self.scope_groups, with.scope_groups),
            in_declared_body: std::mem::replace(&mut self.in_declared_body, with.in_declared_body),
            yielder: std::mem::replace(&mut self.fibers.yielder, with.yielder),
        }
    }

    /// Starts a task or goes on with a paused one. `None` when it paused again.
    fn advance_task(
        &mut self,
        task: &Rc<RefCell<TaskState>>,
    ) -> Result<Option<Value>, RuntimeError> {
        let paused = task.borrow_mut().paused.take();
        let mut coroutine = match paused {
            Some(paused) => paused.coroutine,
            None => {
                let stack = self.fibers.take_stack()?;
                let task = task.clone();
                fibers::TaskCoroutine::with_stack(stack, move |yielder, interpreter| {
                    // SAFETY: the interpreter outlives its tasks, and only one side of a switch runs at a time.
                    let interpreter = unsafe { &mut *interpreter };
                    interpreter.fibers.yielder = Some(yielder as *const _);
                    interpreter.run_task_body(&task)
                })
            }
        };
        let starts = task.borrow().status == TaskStatus::Pending;
        let mut execution = Execution::default();
        if starts {
            task.borrow_mut().status = TaskStatus::Running;
            execution.active_tasks.push(task.clone());
            if self.debugger.is_some() {
                // A debugger shows the statements of a task in the frame of whoever started it.
                execution.call_stack.extend(self.call_stack.last().cloned());
            }
        }
        let outer = self.swap_execution(execution);
        let step = coroutine.resume(self as *mut Interpreter);
        self.swap_execution(outer);
        match step {
            corosensei::CoroutineResult::Yield(_) => {
                let wait = self.fibers.wait.take();
                if let Some(wait) = wait {
                    task.borrow_mut().paused = Some(Paused { wait, coroutine });
                    // It may have been cancelled before it paused.
                    if self.task_can_run(task) {
                        let ordinal = task.borrow().ordinal;
                        self.make_ready(ordinal);
                    }
                }
                Ok(None)
            }
            corosensei::CoroutineResult::Return(outcome) => {
                self.fibers.give_stack(coroutine.into_stack());
                self.end_task(task, outcome).map(Some)
            }
        }
    }

    /// Pauses the running task. False in `main`, which has nobody to give way to.
    fn pause_task(&mut self, wait: Wait) -> bool {
        let Some(yielder) = self.fibers.yielder else {
            return false;
        };
        let Some(task) = self.active_tasks.last().cloned() else {
            return false;
        };
        self.enter_wait(&wait, &task);
        self.fibers.wait = Some(wait.clone());
        let mine = self.swap_execution(Execution::default());
        // SAFETY: the yielder lives on the stack of the running task for as long as the task does.
        unsafe { &*yielder }.suspend(self as *mut Interpreter);
        self.swap_execution(mine);
        self.leave_wait(&wait, &task);
        true
    }

    fn scope_key(task: &TaskState) -> usize {
        task.group
            .as_ref()
            .map_or(0, |group| Rc::as_ptr(group) as usize)
    }

    fn enter_wait(&mut self, wait: &Wait, task: &Rc<RefCell<TaskState>>) {
        let (ordinal, scope) = (task.borrow().ordinal, Self::scope_key(&task.borrow()));
        match wait {
            Wait::Channel(channel) => channel.borrow_mut().waiters.enter(scope, ordinal),
            Wait::Select(channels) => {
                for channel in channels {
                    if let Value::Channel(channel) = channel {
                        channel.borrow_mut().waiters.enter(scope, ordinal);
                    }
                }
            }
            Wait::Task(other) => other.borrow_mut().waiters.enter(scope, ordinal),
            Wait::Group(group) => group.borrow_mut().waiter = Some(ordinal),
        }
    }

    /// The next one that waits for the same thing can go on, if there is still something for it.
    fn leave_wait(&mut self, wait: &Wait, task: &Rc<RefCell<TaskState>>) {
        let (ordinal, scope) = (task.borrow().ordinal, Self::scope_key(&task.borrow()));
        let leave_channel = |channel: &Rc<RefCell<ChannelState>>| {
            let next = channel.borrow_mut().waiters.leave(scope, ordinal);
            next.filter(|_| channel_is_ready(channel))
        };
        let mut next = Vec::new();
        match wait {
            Wait::Channel(channel) => next.extend(leave_channel(channel)),
            Wait::Select(channels) => {
                for channel in channels {
                    if let Value::Channel(channel) = channel {
                        next.extend(leave_channel(channel));
                    }
                }
            }
            Wait::Task(other) => {
                let waiting = other.borrow_mut().waiters.leave(scope, ordinal);
                next.extend(waiting.filter(|_| has_ended(other)));
            }
            Wait::Group(group) => group.borrow_mut().waiter = None,
        }
        for ordinal in next {
            self.make_ready(ordinal);
        }
    }
}

#[cfg(target_family = "wasm")]
impl Interpreter {
    fn advance_task(
        &mut self,
        task: &Rc<RefCell<TaskState>>,
    ) -> Result<Option<Value>, RuntimeError> {
        task.borrow_mut().status = TaskStatus::Running;
        let outer_scope_groups = std::mem::take(&mut self.scope_groups);
        self.active_tasks.push(task.clone());
        let outcome = self.run_task_body(task);
        self.active_tasks.pop();
        self.scope_groups = outer_scope_groups;
        self.end_task(task, outcome).map(Some)
    }

    fn pause_task(&mut self, _wait: Wait) -> bool {
        false
    }
}

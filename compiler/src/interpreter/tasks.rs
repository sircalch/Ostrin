//! The cooperative scheduler of the interpreter, with the same rules as `task_runtime.c` for native programs.
//!
//! A started task has a stack of its own, so it can pause in the middle of a call while others go on. Whoever waits runs
//! the oldest task that can go on; when there is none, a task pauses and `main` fails, because nothing can happen any more.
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
                let mut children = self
                    .tasks
                    .iter()
                    .filter(|task| Self::same_task_group(task, group))
                    .peekable();
                children.peek().is_none() || children.any(|task| self.task_can_run(task))
            }
        }
    }

    /// Runs the oldest task that can go on, of one group or of all, until it ends or pauses. False when there is none.
    pub(super) fn run_next_task(
        &mut self,
        group: Option<&Rc<RefCell<TaskGroup>>>,
    ) -> Result<bool, RuntimeError> {
        let task = self
            .tasks
            .iter()
            .find(|task| {
                group.is_none_or(|group| Self::same_task_group(task, group))
                    && self.task_can_run(task)
            })
            .cloned();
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
            if !self
                .tasks
                .iter()
                .any(|task| Self::same_task_group(task, group))
            {
                return Ok(());
            }
            self.wait_step(
                Wait::Group(group.clone()),
                "task scope would block: no runnable task remains",
            )?;
        }
    }

    pub(super) fn forget_ended_tasks(&mut self) {
        self.tasks.retain(|task| !has_ended(task));
    }

    /// The program is over: paused tasks leave through their cancellation, and those that never ran are forgotten.
    pub(super) fn end_tasks(&mut self) {
        for task in &self.tasks {
            let mut state = task.borrow_mut();
            if state.status == TaskStatus::Pending {
                state.status = TaskStatus::Cancelled;
            } else {
                state.cancel_requested = true;
            }
        }
        self.forget_ended_tasks();
        while !matches!(self.run_next_task(None), Ok(false)) {}
        self.tasks.clear();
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
        if let Some(position) = self.tasks.iter().position(|other| Rc::ptr_eq(other, task)) {
            self.tasks.remove(position);
        }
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
        self.fibers.wait = Some(wait);
        let mine = self.swap_execution(Execution::default());
        // SAFETY: the yielder lives on the stack of the running task for as long as the task does.
        unsafe { &*yielder }.suspend(self as *mut Interpreter);
        self.swap_execution(mine);
        true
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

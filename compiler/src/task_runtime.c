
/* Tasks of a program without native threads. Without OSTRIN_TASKS_PAUSE a task runs to its end on the stack of whoever
   waits for it. With it, a started task has a stack of its own (a fiber), so it can pause while others go on. The
   compiler asks for that only in programs that use `receive`, `select` or `yield`: without them no task has to pause. */
#if !defined(OSTRIN_NATIVE_THREADS)
#if defined(OSTRIN_TASKS_PAUSE) && (defined(_WIN64) || (!defined(_WIN32) && !defined(__wasm__)))
#define OSTRIN_FIBERS
#endif

#if defined(OSTRIN_FIBERS)
#if defined(__SANITIZE_ADDRESS__)
#define OSTRIN_ASAN_FIBERS
#elif defined(__has_feature)
#if __has_feature(address_sanitizer)
#define OSTRIN_ASAN_FIBERS
#endif
#endif
#if defined(OSTRIN_ASAN_FIBERS)
#include <sanitizer/common_interface_defs.h>
#endif
#if defined(_WIN64)
/* Declared by hand, so that these programs do not need windows.h. */
extern void* ostrin_k32_convert_thread(void*, unsigned long) __asm__("ConvertThreadToFiberEx");
extern void* ostrin_k32_create_fiber(size_t, size_t, unsigned long, void (*)(void*), void*) __asm__("CreateFiberEx");
extern void ostrin_k32_switch(void*) __asm__("SwitchToFiber");
extern void ostrin_k32_delete_fiber(void*) __asm__("DeleteFiber");
#else
#include <sys/mman.h>
#if defined(__APPLE__)
#define OSTRIN_ASM_NAME(name) "_" name
#else
#define OSTRIN_ASM_NAME(name) name
#endif
/* Leaves the running stack, whose pointer goes to `*from`, for the one at `to`. Only the registers that a call keeps have
   to be saved. `ucontext` does this too, with a system call each time, and macOS no longer supports it. */
#if defined(__x86_64__)
#define OSTRIN_STACK_ASM
#define OSTRIN_SAVED_WORDS 7
extern void ostrin_stack_switch(void** from, void* to);
__asm__(
    ".text\n"
    ".p2align 4\n"
    ".globl " OSTRIN_ASM_NAME("ostrin_stack_switch") "\n"
    OSTRIN_ASM_NAME("ostrin_stack_switch") ":\n"
    "  pushq %rbp\n  pushq %rbx\n  pushq %r12\n  pushq %r13\n  pushq %r14\n  pushq %r15\n"
    "  subq $8, %rsp\n  stmxcsr (%rsp)\n  fnstcw 4(%rsp)\n"
    "  movq %rsp, (%rdi)\n  movq %rsi, %rsp\n"
    "  ldmxcsr (%rsp)\n  fldcw 4(%rsp)\n  addq $8, %rsp\n"
    "  popq %r15\n  popq %r14\n  popq %r13\n  popq %r12\n  popq %rbx\n  popq %rbp\n"
    "  retq\n");
#elif defined(__aarch64__)
#define OSTRIN_STACK_ASM
#define OSTRIN_SAVED_WORDS 20
extern void ostrin_stack_switch(void** from, void* to);
__asm__(
    ".text\n"
    ".p2align 2\n"
    ".globl " OSTRIN_ASM_NAME("ostrin_stack_switch") "\n"
    OSTRIN_ASM_NAME("ostrin_stack_switch") ":\n"
    "  sub sp, sp, #160\n"
    "  stp x19, x20, [sp, #0]\n  stp x21, x22, [sp, #16]\n  stp x23, x24, [sp, #32]\n"
    "  stp x25, x26, [sp, #48]\n  stp x27, x28, [sp, #64]\n  stp x29, x30, [sp, #80]\n"
    "  stp d8, d9, [sp, #96]\n  stp d10, d11, [sp, #112]\n"
    "  stp d12, d13, [sp, #128]\n  stp d14, d15, [sp, #144]\n"
    "  mov x9, sp\n  str x9, [x0]\n  mov sp, x1\n"
    "  ldp x19, x20, [sp, #0]\n  ldp x21, x22, [sp, #16]\n  ldp x23, x24, [sp, #32]\n"
    "  ldp x25, x26, [sp, #48]\n  ldp x27, x28, [sp, #64]\n  ldp x29, x30, [sp, #80]\n"
    "  ldp d8, d9, [sp, #96]\n  ldp d10, d11, [sp, #112]\n"
    "  ldp d12, d13, [sp, #128]\n  ldp d14, d15, [sp, #144]\n"
    "  add sp, sp, #160\n"
    "  ret\n");
#else
#include <ucontext.h>
#endif
#endif

/* Only the pages that a stack uses take memory. */
#define OSTRIN_FIBER_STACK ((size_t)8 << 20)
#define OSTRIN_FIBER_SPARE 64

typedef struct OstrinFiber {
#if defined(_WIN64)
    void* handle;
#elif defined(OSTRIN_STACK_ASM)
    void* pointer;
#else
    ucontext_t context;
#endif
    void* stack;
    size_t stack_size;
    OstrinTaskHeader* task;
    OstrinTaskPoll poll;
    bool (*ready)(void*);
    void* argument;
    bool cancellable;
    bool finished;
    struct OstrinFiber* resumer;
    struct OstrinFiber* next;
} OstrinFiber;

static OstrinFiber ostrin_main_fiber;
static OstrinFiber* ostrin_current_fiber = &ostrin_main_fiber;
static OstrinFiber* ostrin_spare_fibers = NULL;
static size_t ostrin_spare_count = 0;
/* The program is over: a paused task that wakes up only cleans up. */
static bool ostrin_tasks_ending = false;

static void ostrin_fiber_switch(OstrinFiber* from, OstrinFiber* to) {
    OstrinTaskExecution* execution = ostrin_current_execution;
    OstrinTaskScopeFrame* scopes = ostrin_scope_stack;
    OstrinHeld* held = ostrin_held;
    ostrin_current_fiber = to;
#if defined(OSTRIN_ASAN_FIBERS)
    void* fake_stack = NULL;
    __sanitizer_start_switch_fiber(&fake_stack, to->stack, to->stack_size);
#endif
#if defined(_WIN64)
    (void)from;
    ostrin_k32_switch(to->handle);
#elif defined(OSTRIN_STACK_ASM)
    ostrin_stack_switch(&from->pointer, to->pointer);
#else
    if (swapcontext(&from->context, &to->context) != 0) OSTRIN_FAIL("cannot switch to a task");
#endif
#if defined(OSTRIN_ASAN_FIBERS)
    __sanitizer_finish_switch_fiber(fake_stack, NULL, NULL);
#endif
    ostrin_current_execution = execution;
    ostrin_scope_stack = scopes;
    ostrin_held = held;
}

static void ostrin_fiber_main(void) {
    OstrinFiber* self = ostrin_current_fiber;
#if defined(OSTRIN_ASAN_FIBERS)
    const void* bottom = NULL;
    size_t size = 0;
    __sanitizer_finish_switch_fiber(NULL, &bottom, &size);
    if (self->resumer == &ostrin_main_fiber) {
        ostrin_main_fiber.stack = (void*)bottom;
        ostrin_main_fiber.stack_size = size;
    }
#endif
    for (;;) {
        ostrin_current_execution = NULL;
        ostrin_scope_stack = NULL;
        ostrin_held = NULL;
        (void)self->poll(self->task);
        self->finished = true;
        ostrin_fiber_switch(self, self->resumer);
    }
}

#if defined(_WIN64)
static void ostrin_fiber_entry(void* unused) {
    (void)unused;
    ostrin_fiber_main();
}
#endif

static OstrinFiber* ostrin_fiber_take(void) {
    OstrinFiber* fiber = ostrin_spare_fibers;
    if (fiber) {
        ostrin_spare_fibers = fiber->next;
        ostrin_spare_count--;
        return fiber;
    }
    fiber = (OstrinFiber*)calloc(1, sizeof *fiber);
    if (!fiber) OSTRIN_OOM();
#if defined(_WIN64)
    /* The flag 1 (FIBER_FLAG_FLOAT_SWITCH) keeps the floating point state of each task. */
    if (!ostrin_main_fiber.handle) ostrin_main_fiber.handle = ostrin_k32_convert_thread(NULL, 1);
    fiber->handle = ostrin_k32_create_fiber(16384, OSTRIN_FIBER_STACK, 1, ostrin_fiber_entry, NULL);
    if (!ostrin_main_fiber.handle || !fiber->handle) OSTRIN_FAIL("cannot make a stack for a task");
#else
    int flags = MAP_PRIVATE | MAP_ANON;
#if defined(MAP_NORESERVE)
    flags |= MAP_NORESERVE;
#endif
    fiber->stack_size = OSTRIN_FIBER_STACK;
    fiber->stack = mmap(NULL, fiber->stack_size, PROT_READ | PROT_WRITE, flags, -1, 0);
    if (fiber->stack == MAP_FAILED) OSTRIN_FAIL("cannot make a stack for a task");
    /* The lowest pages stay closed, so that a task that runs out of stack stops instead of writing elsewhere. */
    (void)mprotect(fiber->stack, 65536, PROT_NONE);
#if defined(OSTRIN_STACK_ASM)
    /* What the first switch takes: empty registers, and where to start. */
    void** top = (void**)((char*)fiber->stack + fiber->stack_size) - 2;
#if defined(__x86_64__)
    /* The return address, right above the saved registers. */
    top[0] = (void*)(uintptr_t)ostrin_fiber_main;
    void** saved = top - OSTRIN_SAVED_WORDS;
    unsigned int control[2] = {0x1f80, 0x037f};
    memcpy(saved, control, sizeof control);
#else
    void** saved = top - OSTRIN_SAVED_WORDS;
    saved[11] = (void*)(uintptr_t)ostrin_fiber_main;
#endif
    fiber->pointer = saved;
#else
    if (getcontext(&fiber->context) != 0) OSTRIN_FAIL("cannot make a stack for a task");
    fiber->context.uc_stack.ss_sp = fiber->stack;
    fiber->context.uc_stack.ss_size = fiber->stack_size;
    fiber->context.uc_link = NULL;
    makecontext(&fiber->context, ostrin_fiber_main, 0);
#endif
#endif
    return fiber;
}

static void ostrin_fiber_give(OstrinFiber* fiber) {
    fiber->task = NULL;
    fiber->ready = NULL;
    if (ostrin_spare_count < OSTRIN_FIBER_SPARE) {
        fiber->next = ostrin_spare_fibers;
        ostrin_spare_fibers = fiber;
        ostrin_spare_count++;
        return;
    }
#if defined(_WIN64)
    ostrin_k32_delete_fiber(fiber->handle);
#else
    munmap(fiber->stack, fiber->stack_size);
#endif
    free(fiber);
}

/* Goes on with a task until it ends or pauses. */
static void ostrin_fiber_resume(OstrinFiber* fiber) {
    fiber->ready = NULL;
    fiber->resumer = ostrin_current_fiber;
    ostrin_fiber_switch(ostrin_current_fiber, fiber);
    if (fiber->finished) {
        fiber->task->fiber = NULL;
        ostrin_fiber_give(fiber);
    }
}
#endif

/* Runs a task that has not started. The caller holds a reference to it. */
static void ostrin_task_start(void* raw, OstrinTaskPoll poll) {
#if defined(OSTRIN_FIBERS)
    OstrinTaskHeader* task = (OstrinTaskHeader*)raw;
    if (task->status != 0) return;
    OstrinFiber* fiber = ostrin_fiber_take();
    fiber->task = task;
    fiber->poll = poll;
    fiber->finished = false;
    task->fiber = fiber;
    ostrin_fiber_resume(fiber);
#else
    (void)poll(raw);
#endif
}

static bool ostrin_task_can_run(OstrinTaskHeader* task) {
    if (task->status == 0) return true;
#if defined(OSTRIN_FIBERS)
    OstrinFiber* fiber = (OstrinFiber*)task->fiber;
    if (task->status == 1 && fiber && fiber->ready) {
        if (fiber->ready(fiber->argument)) return true;
        if (!fiber->cancellable) return false;
        return atomic_load(&task->cancel_requested) || (task->group && atomic_load(&task->group->cancel_requested));
    }
#endif
    return false;
}

/* Runs the oldest task that can go on, of one group or (NULL) of all, until it ends or pauses. */
static bool ostrin_run_next(OstrinTaskGroup* group) {
    OstrinTaskNode* chosen = NULL;
    for (OstrinTaskNode* node = ostrin_tasks; node; node = node->next) {
        if (group && node->group != group) continue;
        if (chosen && node->ordinal > chosen->ordinal) continue;
        if (ostrin_task_can_run((OstrinTaskHeader*)node->task)) chosen = node;
    }
    if (!chosen) return false;
    void* task = chosen->task;
    ostrin_retain(task);
#if defined(OSTRIN_FIBERS)
    if (((OstrinTaskHeader*)task)->status == 1) ostrin_fiber_resume((OstrinFiber*)((OstrinTaskHeader*)task)->fiber);
    else ostrin_task_start(task, chosen->poll);
#else
    ostrin_task_start(task, chosen->poll);
#endif
    ostrin_retire_task(task);
    return true;
}

static void ostrin_yield(void) { (void)ostrin_run_next(NULL); }

/* One step of a wait: lets another task go on or, if none can, pauses this one until it is ready or cancelled. The
   caller repeats it until it has what it waits for. */
static void ostrin_wait_step(bool (*ready)(void*), void* argument, bool cancellable, const char* message) {
    if (ostrin_run_next(NULL)) return;
#if defined(OSTRIN_FIBERS)
    OstrinFiber* self = ostrin_current_fiber;
    if (self != &ostrin_main_fiber) {
        self->argument = argument;
        self->cancellable = cancellable;
        self->ready = ready;
        ostrin_fiber_switch(self, self->resumer);
        if (cancellable && ostrin_tasks_ending) ostrin_stop_task();
        return;
    }
#else
    (void)ready;
    (void)argument;
    (void)cancellable;
#endif
    OSTRIN_FAIL(message);
}

/* What every channel has first, whatever it carries. */
typedef struct __attribute__((may_alias)) { void* items; int64_t head; int64_t length; int64_t capacity; bool closed; } OstrinChannelHeader;
typedef struct __attribute__((may_alias)) { void** items; int64_t length; } OstrinChannelList;

static bool ostrin_channel_ready(void* raw) {
    OstrinChannelHeader* channel = (OstrinChannelHeader*)raw;
    return channel->head < channel->length || channel->closed;
}

static bool ostrin_select_ready(void* raw) {
    OstrinChannelList* list = (OstrinChannelList*)raw;
    for (int64_t i = 0; i < list->length; i++) {
        if (ostrin_channel_ready(list->items[i])) return true;
    }
    return false;
}

static void ostrin_receive_wait(void* channel) {
    ostrin_wait_step(ostrin_channel_ready, channel, true, "channel receive would block: no runnable task remains");
}

static void ostrin_select_step(void* list) {
    ostrin_wait_step(ostrin_select_ready, list, true, "select would block: no runnable task remains");
}

#if defined(OSTRIN_FIBERS)
static bool ostrin_task_ended(void* raw) {
    int status = ((OstrinTaskHeader*)raw)->status;
    return status == 2 || status == 3;
}
#endif

/* Returns when the task has ended. */
static void ostrin_join_wait(void* raw, OstrinTaskPoll poll) {
    OstrinTaskHeader* task = (OstrinTaskHeader*)raw;
#if defined(OSTRIN_FIBERS)
    OstrinTaskHeader* self = ostrin_current_fiber->task;
    if (self) self->joining = task;
    ostrin_task_start(task, poll);
    while (task->status == 1) {
        for (OstrinTaskHeader* other = task; self && other && other->status == 1; other = (OstrinTaskHeader*)other->joining) {
            if (other == self) OSTRIN_FAIL("cyclic task join would deadlock");
        }
        ostrin_wait_step(ostrin_task_ended, task, true, "task join would block: no runnable task remains");
        if (task->status == 1) ostrin_task_checkpoint();
    }
    if (self) self->joining = NULL;
#else
    ostrin_task_start(task, poll);
    if (task->status == 1) OSTRIN_FAIL("cyclic task join would deadlock");
#endif
    /* Whoever cancelled this task may have cancelled the other one too, and that is no failure of this one. */
    if (task->status == 3) ostrin_task_checkpoint();
}

#if defined(OSTRIN_FIBERS)
static bool ostrin_group_ready(void* raw) {
    bool ended = true;
    for (OstrinTaskNode* node = ostrin_tasks; node; node = node->next) {
        if (node->group != (OstrinTaskGroup*)raw || ostrin_task_ended(node->task)) continue;
        if (ostrin_task_can_run((OstrinTaskHeader*)node->task)) return true;
        ended = false;
    }
    return ended;
}
#endif

static void ostrin_drain_group(OstrinTaskGroup* group) {
    for (;;) {
        while (ostrin_run_next(group)) {}
#if defined(OSTRIN_FIBERS)
        if (!ostrin_group_ready(group)) {
            ostrin_wait_step(ostrin_group_ready, group, false, "task scope would block: no runnable task remains");
            continue;
        }
#endif
        break;
    }
    /* What is left has ended. */
    OstrinTaskNode** link = &ostrin_tasks;
    while (*link) {
        OstrinTaskNode* node = *link;
        if (node->group == group) {
            *link = node->next;
            ostrin_release(node->task);
            free(node);
            link = &ostrin_tasks;
        } else {
            link = &node->next;
        }
    }
}

/* The program is over. Tasks that never ran are forgotten; those that paused release what they hold. */
static void ostrin_end_tasks(void) {
#if defined(OSTRIN_FIBERS)
    ostrin_tasks_ending = true;
    OstrinTaskNode* node = ostrin_tasks;
    while (node) {
        OstrinTaskHeader* task = (OstrinTaskHeader*)node->task;
        node = node->next;
        if (task->status == 0) {
            ostrin_unregister_task(task);
            node = ostrin_tasks;
        } else if (task->status == 1) {
            atomic_store(&task->cancel_requested, true);
        }
    }
    while (ostrin_run_next(NULL)) {}
#endif
    while (ostrin_tasks) ostrin_unregister_task(ostrin_tasks->task);
}
#endif

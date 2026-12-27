//! Finds syntax errors without running a script.
use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Function, Runtime, Value};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

/// Compiles a script the way Postman's sandbox does: inside of an asynchronous
/// function. Two lines go before the source in what the engine sees.
const COMPILE: &str = "(Object.getPrototypeOf(async function () {}).constructor)";
const LINES_BEFORE: usize = 2;
/// Text that closes the function early goes on to run what follows it. Nothing
/// is there for it to reach, but it must not go on forever.
const TIME_LIMIT: Duration = Duration::from_millis(100);
const MEMORY_LIMIT: usize = 64 << 20;
/// Windows gives the main thread 1 MB.
const STACK_LIMIT: usize = 256 << 10;

/// Why a script cannot be run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxError {
    pub message: String,
    /// Where it was noticed, in bytes: the length of the source if something is
    /// missing at its end.
    pub at: usize,
}

struct Checker {
    context: Context,
    _runtime: Runtime,
    deadline: Rc<Cell<Option<Instant>>>,
}

impl Checker {
    fn new() -> Option<Self> {
        let runtime = Runtime::new().ok()?;
        runtime.set_memory_limit(MEMORY_LIMIT);
        runtime.set_max_stack_size(STACK_LIMIT);
        let deadline = Rc::new(Cell::new(None));
        let limit = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || {
            limit.get().is_some_and(|limit| Instant::now() >= limit)
        })));
        Some(Self {
            context: Context::full(&runtime).ok()?,
            _runtime: runtime,
            deadline,
        })
    }

    fn check(&self, source: &str) -> Option<SyntaxError> {
        self.deadline.set(Some(Instant::now() + TIME_LIMIT));
        self.context.with(|ctx| {
            let compile: Function = ctx.eval(COMPILE).ok()?;
            let compiled = compile.call::<_, Value>((source,)).catch(&ctx);
            error_of(&ctx, compiled.err()?, source)
        })
    }
}

fn error_of<'js>(ctx: &Ctx<'js>, error: CaughtError<'js>, source: &str) -> Option<SyntaxError> {
    let CaughtError::Exception(exception) = error else {
        return None;
    };
    let kind: Function = ctx.globals().get("SyntaxError").ok()?;
    if !exception.is_instance_of(&kind) {
        return None;
    }
    // Such as `    at <input>:3:12`, with the column in bytes.
    let stack = exception.stack()?;
    let mut numbers = stack.lines().next()?.rsplit(':');
    let mut number = || numbers.next()?.trim_end_matches(')').parse::<usize>().ok();
    let (column, line) = (number()?, number()?);
    let mut lines = source.split_inclusive('\n');
    let before: usize = lines
        .by_ref()
        .take(line.checked_sub(LINES_BEFORE + 1)?)
        .map(str::len)
        .sum();
    let mut at = match lines.next() {
        Some(line) => {
            before
                + column
                    .saturating_sub(1)
                    .min(line.trim_end_matches(['\r', '\n']).len())
        }
        None => source.len(),
    };
    while !source.is_char_boundary(at) {
        at -= 1;
    }
    Some(SyntaxError {
        message: exception.message()?,
        at,
    })
}

/// The first syntax error in a script, if there is any.
pub fn check(source: &str) -> Option<SyntaxError> {
    thread_local! {
        static CHECKER: RefCell<Option<Checker>> = const { RefCell::new(None) };
    }
    CHECKER.with_borrow_mut(|checker| {
        if checker.is_none() {
            *checker = Checker::new();
        }
        checker.as_ref()?.check(source)
    })
}

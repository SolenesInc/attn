use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_char, c_int};
use std::mem;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::time::Duration;

use attn_modules::catalog::nearest_names;
use attn_rt::golang;
use rquickjs::{Context, Ctx, JsLifetime, Persistent, Runtime, Value, qjs};
use serde_json::value::RawValue;

use crate::heap::{Heap, LimitedAllocator};
use crate::script::{
    ARGUMENTS, Answer, Call, FAILED_TEXT, Job, Limits, Message, Output, RESULT_TEXT, Refusal,
    encode_line, size,
};

const PRELUDE: &str = include_str!("../../../internal/script/prelude.js");

const OUT_OF_MEMORY: &str = "out of memory";
const STACK_OVERFLOW: &str = "Maximum call stack size exceeded";

type Host = Box<dyn FnMut(&[u8]) -> Answer>;

struct Engine {
    source: String,
    functions: Vec<String>,
    limits: Limits,
    host: RefCell<Host>,
    heap: Rc<Heap>,
    began: Cell<Option<Duration>>,
    sent: Cell<usize>,
    logs: RefCell<Vec<String>>,
    logged: Cell<usize>,
    dropped: Cell<usize>,
    stopped: RefCell<Option<String>>,
    unhandled: RefCell<Vec<Rejection>>,
}

struct Rejection {
    promise: Persistent<Value<'static>>,
    reason: Persistent<Value<'static>>,
}

struct Hosted(Rc<Engine>);

unsafe impl JsLifetime<'_> for Hosted {
    type Changed<'to> = Hosted;
}

enum Thrown {
    Internal(String),
    Type(String),
}

pub fn execute_on_this_thread(job: Job, host: impl FnMut(&[u8]) -> Answer + 'static) -> Output {
    let engine = Rc::new(Engine {
        heap: Heap::new(job.limits.memory),
        source: job.source,
        functions: job.functions,
        limits: job.limits,
        host: RefCell::new(Box::new(host)),
        began: Cell::default(),
        sent: Cell::default(),
        logs: RefCell::default(),
        logged: Cell::default(),
        dropped: Cell::default(),
        stopped: RefCell::default(),
        unhandled: RefCell::default(),
    });
    let (runtime, context) = match engine.new_runtime() {
        Ok(started) => started,
        Err(err) => return not_started(err),
    };
    let out = context.with(|ctx| engine.execute(&ctx));
    mem::forget((context, runtime));
    out
}

fn not_started(err: impl std::fmt::Display) -> Output {
    Output::failed(format!("the script's runner did not start: {err}"))
}

impl Engine {
    fn new_runtime(self: &Rc<Engine>) -> rquickjs::Result<(Runtime, Context)> {
        let runtime = Runtime::new_with_alloc(LimitedAllocator(self.heap.clone()))?;
        runtime.set_max_stack_size(self.limits.stack);
        runtime.set_gc_threshold(usize::MAX);
        let engine = self.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || engine.interrupt())));
        let engine = self.clone();
        runtime.set_host_promise_rejection_tracker(Some(Box::new(
            move |ctx, promise, reason, handled| {
                engine.track_rejection(&ctx, promise, reason, handled);
            },
        )));
        let context = Context::full(&runtime)?;
        Ok((runtime, context))
    }

    fn execute(self: &Rc<Engine>, ctx: &Ctx) -> Output {
        unsafe { qjs::JS_SetCanBlock(runtime_of(ctx), false) };
        let _ = ctx.store_userdata(Hosted(self.clone()));
        let names = serde_json::to_string(&self.functions).unwrap_or_default();
        let mut start = eval(ctx, PRELUDE, c"attn");
        if !start.is_exception() {
            start = call(
                &start,
                &[
                    function(ctx, call_command),
                    function(ctx, call_log),
                    function(ctx, call_search),
                    parse_json(ctx, &names),
                ],
            );
        }
        if start.is_exception() {
            return not_started(match JsError::read(&ctx.catch()) {
                Some(err) => format!("{}: {}", err.name, err.message),
                None => NO_ERROR.to_string(),
            });
        }

        self.began.set(Some(thread_cpu()));
        let returned = call(&start, &[string(ctx, &self.source)]);
        if !returned.is_exception() {
            while run_job(ctx) > 0 {}
        }
        self.heap.raise_limit(2 * self.limits.memory);
        let mut out = self.outcome(ctx, &returned);
        self.stop_at_heap_limit();
        if let Some(limit) = &*self.stopped.borrow() {
            out = Output::failed(stopped_by(limit));
        }
        out.failed = cut_and_say_so(out.failed, FAILED_TEXT);
        out.logs = self.logs.take();
        out.dropped += self.dropped.get();
        out
    }

    fn stop_at_heap_limit(&self) {
        if self.heap.was_refused() {
            self.stop(|| format!("memory limit of {}", size(self.limits.memory)));
        }
    }

    fn stop(&self, limit: impl FnOnce() -> String) {
        self.stopped.borrow_mut().get_or_insert_with(limit);
    }

    fn outcome<'js>(&self, ctx: &Ctx<'js>, returned: &Value<'js>) -> Output {
        if ctx.has_exception() {
            return self.failure(&ctx.catch());
        }
        if promise_state(returned) == qjs::JSPromiseStateEnum_JS_PROMISE_REJECTED {
            return self.threw("the script threw ", &promise_result(returned));
        }
        let rejection = rejection_nothing_handled(ctx);
        if rejection.is_exception() {
            return self.failure(&ctx.catch());
        }
        if rejection.is_array() {
            let reason = owned(ctx, unsafe {
                qjs::JS_GetPropertyUint32(ctx.as_raw().as_ptr(), rejection.as_raw(), 0)
            });
            let what = "the script rejected a promise that nothing handles with ";
            return self.threw(what, &reason);
        }
        if promise_state(returned) == qjs::JSPromiseStateEnum_JS_PROMISE_PENDING {
            return Output::failed(
                "the script did not finish: it waits for a promise that nothing resolves",
            );
        }
        let result = promise_result(returned);
        if result.is_undefined() {
            return Output::default();
        }
        let Some(result) = json_text(&text(&result).unwrap_or_default()) else {
            return Output::default();
        };
        let (returned, dropped) = cut(result, RESULT_TEXT);
        Output {
            returned,
            has: true,
            dropped,
            ..Output::default()
        }
    }

    fn threw(&self, what: &str, reason: &Value) -> Output {
        if reason.is_error() {
            return self.failure(reason);
        }
        Output::failed(format!("{what}{}", json_of(reason)))
    }

    fn command(&self, ctx: &Ctx, args: &[qjs::JSValue]) -> Result<Option<String>, Thrown> {
        self.go_on()?;
        let [name, sent @ ..] = args else {
            return Err(wrong_command_call());
        };
        if sent.len() != 1 || !is_string(*name) {
            return Err(wrong_command_call());
        }
        let name = raw_text(ctx, *name).unwrap_or_default();
        let sent = match sent[0] {
            sent if is_string(sent) => raw_text(ctx, sent).unwrap_or_default(),
            _ => String::new(),
        };
        if ctx.has_exception() {
            return Err(Thrown::Internal(OUT_OF_MEMORY.into()));
        }
        let args = compact(&sent)
            .ok_or_else(|| Thrown::Type(format!("{name} takes one object of named arguments")))?;
        self.ask(&Message {
            call: Some(Call { name, args }),
            ..Message::default()
        })
    }

    fn search(&self, ctx: &Ctx, args: &[qjs::JSValue]) -> Result<Option<String>, Thrown> {
        self.go_on()?;
        let sent = one_text(ctx, args, "search takes one JSON object")?;
        let sent = compact(&sent).ok_or_else(|| {
            Thrown::Type("search takes a query string or one options object".into())
        })?;
        self.ask(&Message {
            search: Some(sent),
            ..Message::default()
        })
    }

    fn ask(&self, message: &Message) -> Result<Option<String>, Thrown> {
        let line = encode_line(message);
        self.sent.set(self.sent.get() + line.len());
        if self.sent.get() > ARGUMENTS {
            self.stop(|| format!("limit of {} of arguments to commands", size(ARGUMENTS)));
            self.go_on()?;
        }
        let answer = (self.host.borrow_mut())(&line);
        Ok(Some(serde_json::to_string(&answer).unwrap_or_default()))
    }

    fn log(&self, ctx: &Ctx, args: &[qjs::JSValue]) -> Result<Option<String>, Thrown> {
        self.go_on()?;
        const USAGE: &str = "log takes one JSON string";
        let line = json_text(&one_text(ctx, args, USAGE)?);
        let line = line.ok_or_else(|| Thrown::Type(USAGE.into()))? + "\n";
        let (mut kept, dropped) = cut(line, RESULT_TEXT - self.logged.get());
        self.logged.set(self.logged.get() + kept.chars().count());
        self.dropped.set(self.dropped.get() + dropped);
        if !kept.is_empty() {
            if kept.ends_with('\n') {
                kept.pop();
            }
            self.logs.borrow_mut().push(kept);
        }
        Ok(None)
    }

    fn go_on(&self) -> Result<(), Thrown> {
        self.interrupt();
        match &*self.stopped.borrow() {
            Some(limit) => Err(Thrown::Internal(stopped_by(limit))),
            None => Ok(()),
        }
    }

    fn interrupt(&self) -> bool {
        self.stop_at_heap_limit();
        let compute = self.limits.compute;
        if let Some(began) = self.began.get()
            && thread_cpu().saturating_sub(began) > compute
        {
            self.stop(|| {
                let compute = golang::duration_string(compute);
                format!("compute limit of {compute} of its own work")
            });
        }
        self.stopped.borrow().is_some()
    }

    fn track_rejection<'js>(
        &self,
        ctx: &Ctx<'js>,
        promise: Value<'js>,
        reason: Value<'js>,
        handled: bool,
    ) {
        let promise = Persistent::save(ctx, promise);
        let mut unhandled = self.unhandled.borrow_mut();
        let known = unhandled.iter().position(|kept| kept.promise == promise);
        match known {
            Some(at) if handled => drop(unhandled.remove(at)),
            Some(at) => unhandled[at].reason = Persistent::save(ctx, reason),
            None if handled => {}
            None => unhandled.push(Rejection {
                promise,
                reason: Persistent::save(ctx, reason),
            }),
        }
    }

    fn first_unhandled<'js>(&self, ctx: &Ctx<'js>) -> Option<Value<'js>> {
        let mut unhandled = self.unhandled.borrow_mut();
        let first = (!unhandled.is_empty()).then(|| unhandled.remove(0))?;
        first.reason.restore(ctx).ok()
    }

    fn failure(&self, thrown: &Value) -> Output {
        let Some(err) = JsError::read(thrown) else {
            return Output::failed(format!(
                "the script ended with an error that could not be read: {NO_ERROR}"
            ));
        };
        if err.name == "RangeError" && err.message == STACK_OVERFLOW {
            let limit = format!("stack limit of {}", size(self.limits.stack));
            return Output::failed(stopped_by(&limit));
        }
        let line = self.line(&err.stack);
        let at = match line {
            0 => String::new(),
            _ => format!(" at line {line}"),
        };
        let mut failed = format!("{}{at}: {}", err.name, err.message);
        if err.name == "Refusal"
            && let Ok(refusal) =
                serde_json::from_str::<Refusal>(&golang::tolerant_json(err.json.as_bytes()))
        {
            let Refusal {
                command, code, fix, ..
            } = refusal;
            failed = format!("{command} refused{at}: {code}: {}", err.message);
            if !fix.is_empty() {
                failed += &format!("\nFix: {fix}");
            }
        } else if err.name == "ReferenceError"
            && let Some(name) = err.message.strip_suffix(" is not defined")
        {
            let near = nearest_names(name, &self.functions, 3);
            if !near.is_empty() {
                failed += &format!("; near it: {}", near.join(", "));
            }
        }
        Output {
            line,
            failed,
            ..Output::default()
        }
    }

    fn line(&self, stack: &str) -> usize {
        let Some((_, frame)) = stack.split_once("<input>:") else {
            return 0;
        };
        let digits = frame.bytes().take_while(u8::is_ascii_digit).count();
        let line = match &frame[..digits] {
            "" => 0,
            digits => digits.parse().unwrap_or(usize::MAX),
        };
        line.min(1 + self.source.matches('\n').count())
    }
}

const NO_ERROR: &str = "javascript exception";

struct JsError {
    name: String,
    message: String,
    stack: String,
    json: String,
}

impl JsError {
    fn read(thrown: &Value) -> Option<JsError> {
        let field = |name: &CStr| {
            let ctx = thrown.ctx();
            let field = owned(ctx, unsafe {
                qjs::JS_GetPropertyStr(ctx.as_raw().as_ptr(), thrown.as_raw(), name.as_ptr())
            });
            match field.is_undefined() {
                true => String::new(),
                false => text(&field).unwrap_or_default(),
            }
        };
        thrown.is_error().then(|| JsError {
            name: field(c"name"),
            message: field(c"message"),
            stack: field(c"stack"),
            json: json_of(thrown),
        })
    }
}

fn rejection_nothing_handled<'js>(ctx: &Ctx<'js>) -> Value<'js> {
    let catch = "(wait) => { try { wait() } catch (reason) { return [reason] } }";
    let caught = eval(ctx, catch, c"<input>");
    call(&caught, &[function(ctx, call_wait)])
}

fn wait<'js>(engine: &Engine, ctx: &Ctx<'js>) -> Value<'js> {
    let promise = eval(ctx, "Promise.resolve()", c"<input>");
    loop {
        if let Some(reason) = engine.first_unhandled(ctx) {
            return throw(reason);
        }
        if promise.is_exception() {
            return promise;
        }
        match promise_state(&promise) {
            qjs::JSPromiseStateEnum_JS_PROMISE_REJECTED => return throw(promise_result(&promise)),
            qjs::JSPromiseStateEnum_JS_PROMISE_PENDING => match run_job(ctx) {
                ..0 => return owned(ctx, qjs::JS_EXCEPTION),
                0 => return Value::new_undefined(ctx.clone()),
                _ => {}
            },
            _ => return Value::new_undefined(ctx.clone()),
        }
    }
}

unsafe extern "C" fn call_command(
    ctx: *mut qjs::JSContext,
    _this: qjs::JSValue,
    count: c_int,
    args: *mut qjs::JSValue,
) -> qjs::JSValue {
    unsafe { answer(ctx, count, args, Engine::command) }
}

unsafe extern "C" fn call_search(
    ctx: *mut qjs::JSContext,
    _this: qjs::JSValue,
    count: c_int,
    args: *mut qjs::JSValue,
) -> qjs::JSValue {
    unsafe { answer(ctx, count, args, Engine::search) }
}

unsafe extern "C" fn call_log(
    ctx: *mut qjs::JSContext,
    _this: qjs::JSValue,
    count: c_int,
    args: *mut qjs::JSValue,
) -> qjs::JSValue {
    unsafe { answer(ctx, count, args, Engine::log) }
}

unsafe extern "C" fn call_wait(
    ctx: *mut qjs::JSContext,
    _this: qjs::JSValue,
    _count: c_int,
    _args: *mut qjs::JSValue,
) -> qjs::JSValue {
    let (engine, ctx) = unsafe { hosted(ctx) };
    handed_over(wait(&engine, &ctx))
}

unsafe fn hosted<'js>(ctx: *mut qjs::JSContext) -> (Rc<Engine>, Ctx<'js>) {
    let ctx = unsafe { Ctx::from_raw(NonNull::new_unchecked(ctx)) };
    let engine = ctx.userdata::<Hosted>().map(|hosted| hosted.0.clone());
    (
        engine.expect("the engine is stored before a script runs"),
        ctx,
    )
}

type HostFunction = fn(&Engine, &Ctx, &[qjs::JSValue]) -> Result<Option<String>, Thrown>;

unsafe fn answer(
    ctx: *mut qjs::JSContext,
    count: c_int,
    args: *mut qjs::JSValue,
    run: HostFunction,
) -> qjs::JSValue {
    let (engine, ctx) = unsafe { hosted(ctx) };
    let args = match count {
        1.. => unsafe { std::slice::from_raw_parts(args, count as usize) },
        _ => &[],
    };
    let raw = ctx.as_raw().as_ptr();
    match run(&engine, &ctx, args) {
        Ok(Some(answer)) => handed_over(string(&ctx, &answer)),
        Ok(None) => qjs::JS_UNDEFINED,
        Err(Thrown::Internal(message)) => unsafe {
            qjs::JS_ThrowInternalError(raw, c"%s".as_ptr(), c_text(&message).as_ptr())
        },
        Err(Thrown::Type(message)) => unsafe {
            qjs::JS_ThrowTypeError(raw, c"%s".as_ptr(), c_text(&message).as_ptr())
        },
    }
}

fn wrong_command_call() -> Thrown {
    Thrown::Type("a command is called with its name and its arguments".into())
}

fn one_text(ctx: &Ctx, args: &[qjs::JSValue], usage: &str) -> Result<String, Thrown> {
    let [only] = args else {
        return Err(Thrown::Type(usage.into()));
    };
    if !is_string(*only) {
        return Err(Thrown::Type(usage.into()));
    }
    let text = raw_text(ctx, *only).unwrap_or_default();
    match ctx.has_exception() {
        true => Err(Thrown::Internal(OUT_OF_MEMORY.into())),
        false => Ok(text),
    }
}

fn compact(json: &str) -> Option<Box<RawValue>> {
    serde_json::from_str::<&RawValue>(json).ok()?;
    let (mut in_string, mut escaped) = (false, false);
    let kept = json.chars().filter(|c| {
        let keep = in_string || !matches!(c, ' ' | '\t' | '\r' | '\n');
        match c {
            _ if escaped => escaped = false,
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            _ => {}
        }
        keep
    });
    RawValue::from_string(kept.collect()).ok()
}

fn json_text(json: &str) -> Option<String> {
    let text: Option<String> =
        serde_json::from_str(&golang::tolerant_json(json.as_bytes())).ok()?;
    Some(text.unwrap_or_default())
}

fn cut(mut text: String, limit: usize) -> (String, usize) {
    let dropped = text.chars().count().saturating_sub(limit);
    if dropped > 0
        && let Some((at, _)) = text.char_indices().nth(limit)
    {
        text.truncate(at);
    }
    (text, dropped)
}

fn cut_and_say_so(text: String, limit: usize) -> String {
    match cut(text, limit) {
        (text, 0) => text,
        (kept, dropped) => {
            format!("{kept}\n…attn left out the last {dropped} characters of this error.")
        }
    }
}

fn stopped_by(limit: &str) -> String {
    format!("the script stopped: it reached its {limit}")
}

fn thread_cpu() -> Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut now) };
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

fn runtime_of(ctx: &Ctx) -> *mut qjs::JSRuntime {
    unsafe { qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) }
}

fn owned<'js>(ctx: &Ctx<'js>, raw: qjs::JSValue) -> Value<'js> {
    unsafe { Value::from_raw(ctx.clone(), raw) }
}

fn handed_over(value: Value) -> qjs::JSValue {
    unsafe { qjs::JS_DupValue(value.ctx().as_raw().as_ptr(), value.as_raw()) }
}

fn throw<'js>(reason: Value<'js>) -> Value<'js> {
    let ctx = reason.ctx().clone();
    ctx.throw(reason);
    owned(&ctx, qjs::JS_EXCEPTION)
}

fn eval<'js>(ctx: &Ctx<'js>, code: &'static str, file: &CStr) -> Value<'js> {
    let source = c_text(code);
    owned(ctx, unsafe {
        qjs::JS_Eval(
            ctx.as_raw().as_ptr(),
            source.as_ptr(),
            code.len() as _,
            file.as_ptr(),
            qjs::JS_EVAL_TYPE_GLOBAL as c_int,
        )
    })
}

fn call<'js>(function: &Value<'js>, args: &[Value<'js>]) -> Value<'js> {
    let ctx = function.ctx();
    let mut raw: Vec<_> = args.iter().map(Value::as_raw).collect();
    owned(ctx, unsafe {
        qjs::JS_Call(
            ctx.as_raw().as_ptr(),
            function.as_raw(),
            qjs::JS_UNDEFINED,
            raw.len() as c_int,
            raw.as_mut_ptr(),
        )
    })
}

fn function<'js>(
    ctx: &Ctx<'js>,
    run: unsafe extern "C" fn(
        *mut qjs::JSContext,
        qjs::JSValue,
        c_int,
        *mut qjs::JSValue,
    ) -> qjs::JSValue,
) -> Value<'js> {
    owned(ctx, unsafe {
        qjs::JS_NewCFunction2(
            ctx.as_raw().as_ptr(),
            Some(run),
            ptr::null(),
            0,
            qjs::JSCFunctionEnum_JS_CFUNC_generic,
            0,
        )
    })
}

fn string<'js>(ctx: &Ctx<'js>, text: &str) -> Value<'js> {
    owned(ctx, unsafe {
        qjs::JS_NewStringLen(ctx.as_raw().as_ptr(), text.as_ptr().cast(), text.len() as _)
    })
}

fn parse_json<'js>(ctx: &Ctx<'js>, json: &str) -> Value<'js> {
    let source = c_text(json);
    owned(ctx, unsafe {
        qjs::JS_ParseJSON(
            ctx.as_raw().as_ptr(),
            source.as_ptr(),
            json.len() as _,
            c"".as_ptr(),
        )
    })
}

fn run_job(ctx: &Ctx) -> c_int {
    let mut of = ptr::null_mut();
    unsafe { qjs::JS_ExecutePendingJob(runtime_of(ctx), &raw mut of) }
}

fn promise_state(value: &Value) -> qjs::JSPromiseStateEnum {
    unsafe { qjs::JS_PromiseState(value.ctx().as_raw().as_ptr(), value.as_raw()) }
}

fn promise_result<'js>(promise: &Value<'js>) -> Value<'js> {
    let ctx = promise.ctx();
    owned(ctx, unsafe {
        qjs::JS_PromiseResult(ctx.as_raw().as_ptr(), promise.as_raw())
    })
}

fn is_string(value: qjs::JSValue) -> bool {
    unsafe { qjs::JS_IsString(value) }
}

fn json_of(value: &Value) -> String {
    let ctx = value.ctx();
    let json = owned(ctx, unsafe {
        let raw = ctx.as_raw().as_ptr();
        qjs::JS_JSONStringify(raw, value.as_raw(), qjs::JS_NULL, qjs::JS_NULL)
    });
    text(&json).unwrap_or_default()
}

fn text(value: &Value) -> Option<String> {
    raw_text(value.ctx(), value.as_raw())
}

fn raw_text(ctx: &Ctx, value: qjs::JSValue) -> Option<String> {
    let raw = ctx.as_raw().as_ptr();
    let chars: *const c_char = unsafe { qjs::JS_ToCString(raw, value) };
    if chars.is_null() {
        return None;
    }
    let text = golang::tolerant_text(unsafe { CStr::from_ptr(chars) }.to_bytes()).into_owned();
    unsafe { qjs::JS_FreeCString(raw, chars) };
    Some(text)
}

fn c_text(text: &str) -> CString {
    let until_zero = text.split('\0').next().unwrap_or_default();
    CString::new(until_zero).unwrap_or_default()
}

//! Runs flow scripts inside a WebAssembly sandbox (wasmtime).
//!
//! The guest is a JavaScript engine compiled to `wasm32-wasip1`
//! (`script-guest/`, prebuilt into `apps/server/wasm/script.wasm`). The host
//! gives it nothing real: the few WASI functions it imports are implemented
//! here with fixed time, fixed randomness, no environment and discarded
//! output. Each run gets a fresh instance with a fuel budget (CPU), a memory
//! cap, a wall-clock deadline (epoch interruption) and an output size cap.

use std::sync::OnceLock;
use std::time::Duration;

use majan_core::script as rules;
use serde_json::{Value, json};
use wasmtime::{Caller, Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

/// The prebuilt guest; rebuild with `script-guest/build.sh`.
const GUEST: &[u8] = include_bytes!("../../wasm/script.wasm");
/// Epoch ticks per second; deadlines are counted in ticks.
const TICK: Duration = Duration::from_millis(10);
/// WASI errno for "function not supported".
const ENOSYS: i32 = 52;
/// Fixed time every script sees: 2026-01-01T00:00:00Z, in nanoseconds.
const FIXED_TIME_NS: u64 = 1_767_225_600_000_000_000;

#[derive(Debug)]
pub enum ScriptError {
    /// The script threw, returned something that is not JSON, or broke a limit.
    Failed(String),
    /// The sandbox could not be set up (a server problem, not the script's).
    Host(String),
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScriptError::Failed(m) => write!(f, "script failed: {m}"),
            ScriptError::Host(m) => write!(f, "script sandbox error: {m}"),
        }
    }
}

/// Limits for one run. `Default` uses the platform rules.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub fuel: u64,
    pub memory_bytes: usize,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            fuel: rules::FUEL,
            memory_bytes: rules::MAX_MEMORY_BYTES,
            timeout: Duration::from_millis(rules::DEFAULT_TIMEOUT_MS),
            max_output_bytes: rules::MAX_OUTPUT_BYTES,
        }
    }
}

struct Sandbox {
    engine: Engine,
    module: Module,
}

/// The engine (with its epoch ticker) and the compiled guest, made once.
fn sandbox() -> Result<&'static Sandbox, ScriptError> {
    static SANDBOX: OnceLock<Result<Sandbox, String>> = OnceLock::new();
    SANDBOX
        .get_or_init(|| {
            let engine = new_engine()?;
            let module = Module::new(&engine, GUEST).map_err(|e| format!("cannot compile the script runtime: {e}"))?;
            Ok(Sandbox { engine, module })
        })
        .as_ref()
        .map_err(|e| ScriptError::Host(e.clone()))
}

fn new_engine() -> Result<Engine, String> {
    let mut config = Config::new();
    config.consume_fuel(true);
    config.epoch_interruption(true);
    // Guest stack overflow must trap, not take the server down.
    config.max_wasm_stack(1024 * 1024);
    let engine = Engine::new(&config).map_err(|e| e.to_string())?;
    let ticker = engine.weak();
    std::thread::Builder::new()
        .name("script-epoch".into())
        .spawn(move || {
            while let Some(engine) = ticker.upgrade() {
                engine.increment_epoch();
                drop(engine);
                std::thread::sleep(TICK);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(engine)
}

/// Runs `source` with `input` and returns its JSON result. Blocking: call it
/// from `spawn_blocking`.
pub fn run(source: &str, input: &Value, limits: Limits) -> Result<Value, ScriptError> {
    let request = serde_json::to_vec(&json!({ "source": source, "input": input })).map_err(|e| ScriptError::Host(e.to_string()))?;
    if request.len() > rules::MAX_INPUT_BYTES + source.len() + 64 {
        return Err(ScriptError::Failed(format!("input is larger than {} bytes", rules::MAX_INPUT_BYTES)));
    }
    let sb = sandbox()?;
    run_module(&sb.engine, &sb.module, &request, limits)
}

struct State {
    limits: StoreLimits,
}

fn run_module(engine: &Engine, module: &Module, request: &[u8], limits: Limits) -> Result<Value, ScriptError> {
    let mut store = Store::new(
        engine,
        State { limits: StoreLimitsBuilder::new().memory_size(limits.memory_bytes).instances(1).tables(4).memories(1).trap_on_grow_failure(true).build() },
    );
    store.limiter(|s| &mut s.limits);
    store.set_fuel(limits.fuel).map_err(|e| ScriptError::Host(e.to_string()))?;
    let ticks = (limits.timeout.as_millis() / TICK.as_millis()).max(1) as u64;
    store.set_epoch_deadline(ticks);

    let linker = linker(engine)?;
    // Only the WASI functions below exist; any other import fails here.
    let instance = linker.instantiate(&mut store, module).map_err(|e| ScriptError::Failed(trap_message(&e, &limits)))?;
    if let Ok(init) = instance.get_typed_func::<(), ()>(&mut store, "_initialize") {
        init.call(&mut store, ()).map_err(|e| ScriptError::Failed(trap_message(&e, &limits)))?;
    }
    let memory = instance.get_memory(&mut store, "memory").ok_or_else(|| ScriptError::Host("guest has no memory".into()))?;
    let alloc = instance.get_typed_func::<u32, u32>(&mut store, "alloc").map_err(|e| ScriptError::Host(e.to_string()))?;
    let run = instance.get_typed_func::<(u32, u32), u64>(&mut store, "run").map_err(|e| ScriptError::Host(e.to_string()))?;

    let len = u32::try_from(request.len()).map_err(|_| ScriptError::Failed("input too large".into()))?;
    let ptr = alloc.call(&mut store, len).map_err(|e| ScriptError::Failed(trap_message(&e, &limits)))?;
    memory.write(&mut store, ptr as usize, request).map_err(|e| ScriptError::Host(e.to_string()))?;
    let packed = run.call(&mut store, (ptr, len)).map_err(|e| ScriptError::Failed(trap_message(&e, &limits)))?;

    let (out_ptr, out_len) = ((packed >> 32) as usize, (packed & 0xffff_ffff) as usize);
    if out_len > limits.max_output_bytes + 64 {
        return Err(ScriptError::Failed(format!("result is larger than {} bytes", limits.max_output_bytes)));
    }
    let mut out = vec![0u8; out_len];
    memory.read(&store, out_ptr, &mut out).map_err(|_| ScriptError::Failed("result out of bounds".into()))?;
    let reply: Value = serde_json::from_slice(&out).map_err(|_| ScriptError::Failed("malformed result".into()))?;
    match (reply.get("ok"), reply.get("error")) {
        (Some(v), _) => Ok(v.clone()),
        (_, Some(Value::String(e))) => Err(ScriptError::Failed(e.chars().take(500).collect())),
        _ => Err(ScriptError::Failed("malformed result".into())),
    }
}

/// Explains a trap in the script author's terms.
fn trap_message(e: &wasmtime::Error, limits: &Limits) -> String {
    match e.downcast_ref::<wasmtime::Trap>() {
        Some(wasmtime::Trap::OutOfFuel) => "CPU budget exhausted".into(),
        Some(wasmtime::Trap::Interrupt) => format!("timed out after {} ms", limits.timeout.as_millis()),
        Some(wasmtime::Trap::StackOverflow) => "stack overflow (too much recursion)".into(),
        Some(wasmtime::Trap::UnreachableCodeReached) => "the script runtime aborted (often out of memory)".into(),
        Some(t) => format!("trap: {t}"),
        None => {
            let text = format!("{e:#}");
            if text.contains("memory") && text.contains("limit") {
                format!("memory limit of {} MiB exceeded", limits.memory_bytes / (1024 * 1024))
            } else {
                text.chars().take(300).collect()
            }
        }
    }
}

const WASI: &str = "wasi_snapshot_preview1";

/// Stand-ins for the guest's WASI imports. None of them reaches the host.
fn linker(engine: &Engine) -> Result<Linker<State>, ScriptError> {
    let mut l = Linker::new(engine);
    let host = |e: wasmtime::Error| ScriptError::Host(e.to_string());
    // Deterministic bytes: the same script gives the same result on retry.
    l.func_wrap(WASI, "random_get", |mut c: Caller<'_, State>, ptr: i32, len: i32| -> i32 {
        let Some(mem) = c.get_export("memory").and_then(|e| e.into_memory()) else { return ENOSYS };
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let bytes: Vec<u8> = (0..len.max(0))
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect();
        if mem.write(&mut c, ptr as u32 as usize, &bytes).is_err() { 21 } else { 0 }
    })
    .map_err(host)?;
    // No environment variables.
    l.func_wrap(WASI, "environ_sizes_get", |mut c: Caller<'_, State>, count: i32, size: i32| -> i32 {
        let Some(mem) = c.get_export("memory").and_then(|e| e.into_memory()) else { return ENOSYS };
        let zero = 0u32.to_le_bytes();
        if mem.write(&mut c, count as u32 as usize, &zero).is_err() || mem.write(&mut c, size as u32 as usize, &zero).is_err() { 21 } else { 0 }
    })
    .map_err(host)?;
    l.func_wrap(WASI, "environ_get", |_: Caller<'_, State>, _: i32, _: i32| -> i32 { 0 }).map_err(host)?;
    // A fixed clock, for the same reason as randomness.
    l.func_wrap(WASI, "clock_time_get", |mut c: Caller<'_, State>, _id: i32, _precision: i64, out: i32| -> i32 {
        let Some(mem) = c.get_export("memory").and_then(|e| e.into_memory()) else { return ENOSYS };
        if mem.write(&mut c, out as u32 as usize, &FIXED_TIME_NS.to_le_bytes()).is_err() { 21 } else { 0 }
    })
    .map_err(host)?;
    // Output is discarded but reported as written, so the guest does not retry.
    l.func_wrap(WASI, "fd_write", |mut c: Caller<'_, State>, _fd: i32, iovs: i32, iovs_len: i32, written: i32| -> i32 {
        let Some(mem) = c.get_export("memory").and_then(|e| e.into_memory()) else { return ENOSYS };
        let mut total: u32 = 0;
        for i in 0..iovs_len.clamp(0, 1024) as usize {
            let mut iov = [0u8; 8];
            if mem.read(&c, iovs as u32 as usize + i * 8, &mut iov).is_err() {
                return 21;
            }
            total = total.saturating_add(u32::from_le_bytes([iov[4], iov[5], iov[6], iov[7]]));
        }
        if mem.write(&mut c, written as u32 as usize, &total.to_le_bytes()).is_err() { 21 } else { 0 }
    })
    .map_err(host)?;
    l.func_wrap(WASI, "poll_oneoff", |_: Caller<'_, State>, _: i32, _: i32, _: i32, _: i32| -> i32 { ENOSYS }).map_err(host)?;
    l.func_wrap(WASI, "sched_yield", |_: Caller<'_, State>| -> i32 { 0 }).map_err(host)?;
    l.func_wrap(WASI, "proc_exit", |_: Caller<'_, State>, code: i32| -> wasmtime::Result<()> {
        Err(wasmtime::Error::msg(format!("the script runtime exited ({code})")))
    })
    .map_err(host)?;
    Ok(l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn js(source: &str, input: Value) -> Result<Value, ScriptError> {
        run(source, &input, Limits { timeout: Duration::from_millis(3_000), ..Limits::default() })
    }

    fn failed(r: Result<Value, ScriptError>) -> String {
        match r {
            Err(ScriptError::Failed(m)) => m,
            other => panic!("expected a script failure, got {other:?}"),
        }
    }

    #[test]
    fn computes_from_input() {
        let out = js("const items = input.items; return { count: items.length, total: items.reduce((a, b) => a + b.price, 0) }", json!({"items": [{"price": 5}, {"price": 7.5}]})).unwrap();
        assert_eq!(out, json!({"count": 2, "total": 12.5}));
        assert_eq!(js("return 'سلام ' + input.name", json!({"name": "مَجان"})).unwrap(), json!("سلام مَجان"));
        assert_eq!(js("let x = 1", json!(null)).unwrap(), Value::Null);
    }

    #[test]
    fn reports_errors_and_non_json() {
        assert!(failed(js("throw new Error('bad total')", json!({}))).contains("bad total"));
        assert!(failed(js("return {", json!({}))).contains("SyntaxError"));
        assert!(failed(js("return () => 1", json!({}))).contains("not JSON"));
    }

    #[test]
    fn has_no_ambient_capabilities() {
        // No host objects, and time and randomness are fixed.
        assert_eq!(js("return [typeof fetch, typeof require, typeof process, typeof XMLHttpRequest]", json!({})).unwrap(), json!(["undefined", "undefined", "undefined", "undefined"]));
        assert_eq!(js("return new Date().getUTCFullYear()", json!({})).unwrap(), json!(2026));
        let a = js("return Math.random()", json!({})).unwrap();
        assert_eq!(a, js("return Math.random()", json!({})).unwrap());
    }

    #[test]
    fn stops_infinite_loops() {
        // Compile first: compilation is not part of a script's time budget.
        sandbox().unwrap();
        let started = std::time::Instant::now();
        let r = run("while (true) {}", &json!({}), Limits { timeout: Duration::from_millis(300), ..Limits::default() });
        let m = failed(r);
        assert!(m.contains("timed out") || m.contains("CPU"), "{m}");
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
        let r = run("while (true) {}", &json!({}), Limits { fuel: 50_000_000, timeout: Duration::from_secs(30), ..Limits::default() });
        assert!(failed(r).contains("CPU"));
    }

    #[test]
    fn caps_memory_and_output() {
        let bomb = "const a = []; while (true) { a.push('x'.repeat(1 << 20)); } ";
        let r = run(bomb, &json!({}), Limits { memory_bytes: 32 * 1024 * 1024, timeout: Duration::from_secs(10), ..Limits::default() });
        assert!(matches!(r, Err(ScriptError::Failed(_))));
        let r = run("return 'x'.repeat(2000)", &json!({}), Limits { max_output_bytes: 1000, ..Limits::default() });
        assert!(failed(r).contains("larger than"));
        assert!(failed(js("function f() { return f() + 1 } return f()", json!({}))).len() > 3);
    }

    #[test]
    fn rejects_modules_with_other_imports() {
        let engine = new_engine().unwrap();
        let wasm = wat::parse_str(r#"(module (import "env" "open_socket" (func (result i32))) (memory (export "memory") 1))"#).unwrap();
        let module = Module::new(&engine, wasm).unwrap();
        let r = run_module(&engine, &module, b"{}", Limits::default());
        assert!(failed(r).contains("open_socket"));
    }
}

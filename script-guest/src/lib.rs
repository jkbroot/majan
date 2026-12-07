//! JavaScript runtime compiled to WebAssembly for the flow `script` step.
//!
//! ABI (no imports): the host calls `alloc(len)`, writes a JSON request
//! `{"source": "...", "input": <json>}` there, then calls `run(ptr, len)`,
//! which returns `(out_ptr << 32) | out_len` pointing at a JSON reply:
//! `{"ok": <json>}` or `{"error": "message"}`.

use boa_engine::{Context, JsValue, Source, js_string};
use serde_json::{Value, json};

#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: u32) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len as usize);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

#[unsafe(no_mangle)]
pub extern "C" fn run(ptr: *const u8, len: u32) -> u64 {
    // SAFETY: the host wrote `len` bytes at `ptr`, which `alloc` returned.
    let request = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
    let reply = match evaluate(request) {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": e }),
    };
    let out = serde_json::to_vec(&reply).unwrap_or_else(|_| b"{\"error\":\"unserializable result\"}".to_vec());
    let out = out.into_boxed_slice();
    let (p, l) = (out.as_ptr() as u64, out.len() as u64);
    std::mem::forget(out);
    (p << 32) | l
}

fn evaluate(request: &[u8]) -> Result<Value, String> {
    let request: Value = serde_json::from_slice(request).map_err(|e| format!("bad request: {e}"))?;
    let source = request["source"].as_str().ok_or("missing source")?;
    let input = serde_json::to_string(&request["input"]).map_err(|e| e.to_string())?;
    let mut ctx = Context::default();
    // The script is a function body: `input` is the step input, `return` gives the result.
    let program = format!(
        "(function () {{ 'use strict'; const input = JSON.parse({input_lit}); \
         const __r = (function (input) {{\n{source}\n}})(input); \
         return __r === undefined ? 'null' : JSON.stringify(__r); }})()",
        input_lit = serde_json::to_string(&input).map_err(|e| e.to_string())?,
    );
    let value = ctx.eval(Source::from_bytes(program.as_bytes())).map_err(|e| e.to_string())?;
    let text = match value {
        JsValue::String(s) => s.to_std_string_escaped(),
        _ => return Err("result is not JSON-serializable".into()),
    };
    let _ = js_string!("");
    serde_json::from_str(&text).map_err(|e| format!("result is not JSON: {e}"))
}

/// Deterministic bytes for `getrandom` (Math.random, hash seeds). Scripts must
/// give the same result when a step is retried, so there is no real entropy.
fn fixed_random(buf: &mut [u8]) -> Result<(), getrandom::Error> {
    static mut STATE: u64 = 0x9E37_79B9_7F4A_7C15;
    for b in buf {
        // SAFETY: the guest is single-threaded.
        unsafe {
            STATE ^= STATE << 13;
            STATE ^= STATE >> 7;
            STATE ^= STATE << 17;
            *b = STATE as u8;
        }
    }
    Ok(())
}
getrandom::register_custom_getrandom!(fixed_random);

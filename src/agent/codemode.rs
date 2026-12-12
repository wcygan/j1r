//! Code Mode is a disposable copy of the signed executable. It starts before
//! normal CLI initialization, without opening the catalog or a model client.
//! The parent is authoritative about RPC, deadlines and the size of every frame.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub const WORKER: &str = "--job-index-js";
pub const CODE_BYTES: usize = 12_000;
pub const RESULT_BYTES: usize = 16_000;
const RPC_BYTES: usize = 8192;
const REPLY_BYTES: usize = 224_000;
const WALL: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Frame {
    Call { method: String, args: Value },
    Done { value: Value },
    Error { message: String },
}

fn send<T: Serialize>(out: &mut impl Write, msg: &T, limit: usize) -> Result<()> {
    let bytes = serde_json::to_vec(msg)?;
    ensure!(bytes.len() <= limit, "Message too large");
    out.write_all(&bytes)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

fn recv<T: DeserializeOwned>(input: &mut impl BufRead, limit: usize) -> Result<T> {
    let mut buf = Vec::new();
    input.take(limit as u64 + 1).read_until(b'\n', &mut buf)?;
    ensure!(
        buf.last() == Some(&b'\n'),
        "Code Mode stopped or exceeded its output limit"
    );
    Ok(serde_json::from_slice(&buf)?)
}

/// Only a trusted host may supply the binary. A model can supply source only.
#[derive(Clone)]
pub struct Sandbox(PathBuf);
impl Sandbox {
    pub fn installed() -> Result<Self> {
        Ok(Self(std::env::current_exe()?))
    }
    /// For integration tests and embedding the packaged worker in a harness.
    pub fn with_app(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn execute(
        &self,
        code: &str,
        stop: &AtomicBool,
        until: Instant,
        mut call: impl FnMut(&str, Value) -> Result<Value>,
    ) -> Result<Value> {
        ensure!(
            !code.trim().is_empty() && code.len() <= CODE_BYTES,
            "Use 1–12000 bytes of JavaScript"
        );
        let deadline = until.min(Instant::now() + WALL);
        ensure!(
            !stop.load(Ordering::Acquire) && Instant::now() < deadline,
            "Stopped"
        );
        let mut child = Command::new(&self.0)
            .arg(WORKER)
            .env_clear()
            .current_dir(std::path::MAIN_SEPARATOR_STR)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Could not start the local JavaScript worker")?;
        let mut to_child = child.stdin.take().unwrap();
        let mut from_child = BufReader::new(child.stdout.take().unwrap());
        // A deadline outside the VM also covers compilation, native built-ins,
        // a wedged message reader and code that never yields to the interrupt.
        std::thread::scope(|scope| {
            let (done, watch) = mpsc::channel::<()>();
            let guard = scope.spawn(move || {
                let interrupted = loop {
                    if stop.load(Ordering::Acquire) || Instant::now() >= deadline {
                        break true;
                    }
                    match watch.recv_timeout(Duration::from_millis(20)) {
                        Err(mpsc::RecvTimeoutError::Timeout) => (),
                        _ => break false,
                    }
                };
                let _ = child.kill();
                let _ = child.wait();
                interrupted
            });
            let result = (|| {
                send(&mut to_child, &code, CODE_BYTES * 6 + 2)?;
                for _ in 0..=super::lifecycle::READ_LIMIT {
                    let msg = recv::<Frame>(&mut from_child, RESULT_BYTES + 128)?;
                    ensure!(
                        Instant::now() < deadline && !stop.load(Ordering::Acquire),
                        "Stopped"
                    );
                    match msg {
                        Frame::Done { value } => {
                            ensure!(
                                serde_json::to_vec(&value)?.len() <= RESULT_BYTES,
                                "Return a smaller result"
                            );
                            return Ok(value);
                        }
                        Frame::Error { message } => {
                            bail!("{}", message.chars().take(360).collect::<String>())
                        }
                        Frame::Call { method, args } => {
                            ensure!(
                                method.len() <= 32
                                    && args.is_object()
                                    && serde_json::to_vec(&args)?.len() <= RPC_BYTES,
                                "Invalid tool arguments"
                            );
                            let reply = match call(&method, args) {
                                Ok(data) => json!({"ok":data}),
                                Err(problem) => {
                                    json!({"error":problem.to_string().chars().take(300).collect::<String>()})
                                }
                            };
                            send(&mut to_child, &reply, REPLY_BYTES)?;
                        }
                    }
                }
                bail!("Too many Code Mode calls")
            })();
            drop(done);
            let interrupted = guard
                .join()
                .map_err(|_| anyhow::anyhow!("Worker stopped"))?;
            ensure!(!interrupted, "Code Mode stopped or exceeded five seconds");
            result
        })
    }
}

// Nothing here receives a path, a credential, a network client, a DB handle
// or a general executable. The parent validates every operation again.
fn bridge(text: String) -> String {
    let exchange = || -> Result<Value> {
        ensure!(text.len() <= RPC_BYTES, "Arguments are too large");
        let (method, args): (String, Value) = serde_json::from_str(&text)?;
        send(
            &mut std::io::stdout().lock(),
            &Frame::Call { method, args },
            RPC_BYTES + 64,
        )?;
        recv(&mut std::io::stdin().lock(), REPLY_BYTES)
    };
    match exchange() {
        Ok(value) => value.to_string(),
        Err(_) => json!({"error":"Invalid call or oversized tool arguments"}).to_string(),
    }
}

const BOOTSTRAP: &str = r#"
(function (rpc) {
  'use strict';
  const encode = JSON.stringify, decode = JSON.parse;
  const tool = name => (args = {}) => {
    const result = decode(rpc(encode([name, args])));
    if ('error' in result) throw new Error(result.error);
    return result.ok;
  };
  return Object.freeze({
    search: tool('search_jobs'),
    details: tool('job_details'),
    catalog: tool('catalog')
  });
})
"#;

/// Only trim after the program has finished. JS spread, map, filter and
/// JSON.stringify must continue to see normal records while computing.
fn reduce_postings(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(reduce_postings),
        Value::Object(fields) => {
            if fields.get("id").is_some_and(Value::is_i64)
                && fields
                    .get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.len() > 1200)
            {
                fields.remove("text");
                fields.insert("text_omitted".into(), Value::Bool(true));
                fields.insert("truncated".into(), Value::Bool(true));
            }
            fields.values_mut().for_each(reduce_postings);
        }
        _ => {}
    }
}

fn evaluate(code: &str) -> Result<Value> {
    use rquickjs::{CatchResultExt, Context, Function, Object, Promise, Runtime};
    ensure!(code.len() <= CODE_BYTES, "Program too long");
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(24 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    let deadline = Instant::now() + WALL - Duration::from_millis(400);
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    let context = Context::full(&runtime)?;
    context.with(|ctx| -> Result<Value> {
        let init: Function = ctx.eval(BOOTSTRAP)?;
        let api: Object = init.call((Function::new(ctx.clone(), bridge)?,))?;
        ctx.globals().set("index", api)?;
        let code = code.trim();
        let source = format!("(async () => {{ 'use strict';\n{code}\n}})()");
        let promise = ctx
            .eval::<Promise, _>(source)
            .catch(&ctx)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let result = promise
            .finish::<rquickjs::Value>()
            .catch(&ctx)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let json = ctx
            .json_stringify(result)
            .catch(&ctx)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .context("Use return with a JSON result")?
            .to_string()?;
        let hint = "Return less than 16000 bytes, for example selected IDs and short evidence";
        ensure!(json.len() <= REPLY_BYTES, hint);
        let mut value: Value = serde_json::from_str(&json)?;
        if json.len() > RESULT_BYTES {
            reduce_postings(&mut value);
            ensure!(serde_json::to_vec(&value)?.len() <= RESULT_BYTES, hint);
        }
        Ok(value)
    })
}

/// Enter the OS restriction only in the disposable process. macOS still
/// ships this named profile in its SDK, but marks it deprecated. Fail closed
/// if it cannot be installed. Never fall back to unrestricted execution.
#[cfg(target_os = "macos")]
fn confine() -> Result<()> {
    use std::ffi::c_char;
    #[link(name = "sandbox")]
    unsafe extern "C" {
        static kSBXProfilePureComputation: c_char;
        fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> i32;
        fn sandbox_free_error(error: *mut c_char);
    }
    const NAMED: u64 = 1;
    let mut error = std::ptr::null_mut();
    // SAFETY: sandbox.h declares the constant as a static NUL-terminated
    // array. The API writes the out pointer, which is released exactly once.
    let status = unsafe {
        let result = sandbox_init(&raw const kSBXProfilePureComputation, NAMED, &mut error);
        if !error.is_null() {
            sandbox_free_error(error);
        }
        result
    };
    ensure!(status == 0, "The local code worker could not be isolated.");
    Ok(())
}

pub fn worker_main() -> Result<()> {
    #[cfg(target_os = "macos")]
    if let Err(e) = confine() {
        return send(
            &mut std::io::stdout().lock(),
            &Frame::Error {
                message: e.to_string(),
            },
            RESULT_BYTES,
        );
    }
    let code: String = recv(&mut std::io::stdin().lock(), CODE_BYTES * 6 + 2)?;
    let frame = match evaluate(&code) {
        Ok(value) => Frame::Done { value },
        Err(e) => Frame::Error {
            message: e.to_string().chars().take(360).collect(),
        },
    };
    send(&mut std::io::stdout().lock(), &frame, RESULT_BYTES + 128)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn computation_profile_denies_file_and_socket_access() -> Result<()> {
    // Never confine the main test runner.
    const CHILD: &str = "J1R_ISOLATION_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = Command::new(std::env::current_exe()?)
            .env_clear()
            .env(CHILD, "1")
            .args([
                "--exact",
                "agent::codemode::computation_profile_denies_file_and_socket_access",
                "--nocapture",
            ])
            .status()?;
        ensure!(status.success(), "Worker access test failed");
        return Ok(());
    }
    let file = std::env::current_exe()?;
    drop(std::fs::File::open(&file)?);
    confine()?;
    assert_eq!(
        std::fs::File::open(file).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
    Ok(())
}

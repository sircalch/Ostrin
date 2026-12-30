//! A Model Context Protocol server over stdio, so coding agents can check, run, test and format Ostrin directly.
//!
//! Messages are JSON-RPC 2.0, one per line. Every tool runs this same compiler as a separate process with a time
//! limit: a program that stops, crashes or never ends cannot take the server with it.

use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// The newest protocol revision this server was written against, offered when the client asks for an unknown one.
const PROTOCOL_VERSION: &str = "2025-06-18";
const KNOWN_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];
const DEFAULT_SECONDS: u64 = 10;
const MAX_SECONDS: u64 = 120;
/// What a tool returns at most of each output stream.
const OUTPUT_LIMIT: usize = 32 * 1024;
/// The name a program sent as text has in its diagnostics.
const INLINE_NAME: &str = "input.ostrin";

pub fn run() -> ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(&message),
            Err(error) => Some(failure(
                Value::Null,
                -32700,
                &format!("invalid JSON: {error}"),
            )),
        };
        if let Some(reply) = reply {
            let mut out = stdout.lock();
            if writeln!(out, "{reply}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    }
    ExitCode::SUCCESS
}

fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn handle(message: &Value) -> Option<Value> {
    // A message without an id is a notification, which never gets an answer.
    let id = message.get("id").filter(|id| !id.is_null())?.clone();
    let params = message.get("params").unwrap_or(&Value::Null);
    let result = match message.get("method").and_then(Value::as_str) {
        Some("initialize") => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|version| KNOWN_VERSIONS.contains(version))
                .unwrap_or(PROTOCOL_VERSION);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "ostrin", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Read ostrin_guide once before writing Ostrin: its syntax differs from other languages. Then use ostrin_check until there are no errors, applying each diagnostic's fix."
            })
        }
        Some("ping") => json!({}),
        Some("tools/list") => json!({ "tools": tools() }),
        Some("tools/call") => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params.get("arguments").unwrap_or(&Value::Null);
            match call(name, arguments) {
                Some(Ok(text)) => {
                    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
                }
                Some(Err(text)) => {
                    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
                }
                None => return Some(failure(id, -32602, &format!("unknown tool '{name}'"))),
            }
        }
        Some(method) => {
            return Some(failure(
                id,
                -32601,
                &format!("method '{method}' is not supported"),
            ))
        }
        None => return Some(failure(id, -32600, "the request has no method")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn tools() -> Value {
    let program = json!({
        "source": { "type": "string", "description": "The program's text. Give this or 'path'." },
        "path": { "type": "string", "description": "An .ostrin file on disk. Needed for programs with their own modules." }
    });
    let mut timed = program.clone();
    timed["timeout_seconds"] = json!({
        "type": "integer", "minimum": 1, "maximum": MAX_SECONDS,
        "description": format!("Stops the program after this long. Default {DEFAULT_SECONDS}.")
    });
    let mut run = timed.clone();
    run["stdin"] =
        json!({ "type": "string", "description": "Text the program reads from standard input." });
    let tool = |name: &str, description: &str, properties: &Value, read_only: bool| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties },
            "annotations": { "readOnlyHint": read_only }
        })
    };
    json!([
        tool(
            "ostrin_guide",
            "A short guide to Ostrin's syntax, standard methods and work loop. Read it before writing Ostrin.",
            &json!({}),
            true
        ),
        tool(
            "ostrin_check",
            "Type-checks a program without running it and returns every error at once, one JSON object per line. When an error has a 'fix', replacing that range with 'replacement' applies it.",
            &program,
            true
        ),
        tool(
            "ostrin_run",
            "Type-checks and runs a program, and returns its output and exit code. The program runs with the user's own permissions.",
            &run,
            false
        ),
        tool(
            "ostrin_test",
            "Runs every test_* function of a program and reports which passed.",
            &timed,
            false
        ),
        tool(
            "ostrin_format",
            "Returns the program in Ostrin's standard format. Files are not changed.",
            &program,
            true
        ),
    ])
}

/// Runs a tool. None when there is no such tool; Err when it could not do its job.
fn call(name: &str, arguments: &Value) -> Option<Result<String, String>> {
    let flags: &[&str] = match name {
        "ostrin_guide" => return Some(Ok(include_str!("agent_guide.md").to_string())),
        "ostrin_check" => &["--check", "--json"],
        "ostrin_run" => &["--run"],
        "ostrin_test" => &["--test"],
        "ostrin_format" => &["--fmt"],
        _ => return None,
    };
    let seconds = arguments
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_SECONDS)
        .clamp(1, MAX_SECONDS);
    let input = arguments
        .get("stdin")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Some(Program::from(arguments).and_then(|program| {
        let outcome = compile(flags, &program.path, input, Duration::from_secs(seconds))?;
        Ok(describe(name, &program, &outcome))
    }))
}

/// The program a tool works on; one sent as text lives in a folder of its own that goes away with it.
struct Program {
    path: PathBuf,
    folder: Option<PathBuf>,
}

impl Program {
    fn from(arguments: &Value) -> Result<Program, String> {
        let text = |key: &str| arguments.get(key).and_then(Value::as_str);
        match (text("source"), text("path")) {
            (Some(source), None) => {
                static NEXT: AtomicU64 = AtomicU64::new(0);
                let folder = std::env::temp_dir().join(format!(
                    "ostrin_mcp_{}_{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                let path = folder.join(INLINE_NAME);
                fs::create_dir_all(&folder)
                    .and_then(|()| fs::write(&path, source))
                    .map_err(|error| format!("could not store the program: {error}"))?;
                Ok(Program {
                    path,
                    folder: Some(folder),
                })
            }
            (None, Some(path)) if Path::new(path).is_file() => Ok(Program {
                path: PathBuf::from(path),
                folder: None,
            }),
            (None, Some(path)) => Err(format!("there is no file '{path}'")),
            _ => Err("give either 'source' or 'path'".to_string()),
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        if let Some(folder) = &self.folder {
            let _ = fs::remove_file(&self.path);
            // Only an empty folder goes: a file the program wrote next to itself is left alone.
            let _ = fs::remove_dir(folder);
        }
    }
}

struct Outcome {
    /// None when the time limit stopped it.
    code: Option<i32>,
    stdout: String,
    stderr: String,
    limit: Duration,
}

fn compile(flags: &[&str], path: &Path, input: &str, limit: Duration) -> Result<Outcome, String> {
    let compiler =
        std::env::current_exe().map_err(|error| format!("could not find the compiler: {error}"))?;
    let mut child = Command::new(compiler)
        .args(flags)
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start the compiler: {error}"))?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = input.to_string();
    // A program that never reads its input leaves this write failing or waiting until it ends.
    thread::spawn(move || stdin.write_all(input.as_bytes()));
    let stdout = collect(child.stdout.take().expect("piped"));
    let stderr = collect(child.stderr.take().expect("piped"));
    let started = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status.code().unwrap_or(-1)),
            Ok(None) if started.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => thread::sleep(Duration::from_millis(2)),
            Err(error) => return Err(format!("lost the compiler process: {error}")),
        }
    };
    Ok(Outcome {
        code,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
        limit,
    })
}

/// Reads a stream to its end, so the program never blocks on it, but keeps only the first part.
fn collect<R: Read + Send + 'static>(mut stream: R) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut total = 0;
        let mut buffer = [0u8; 8192];
        while let Ok(count) = stream.read(&mut buffer) {
            if count == 0 {
                break;
            }
            total += count;
            let room = OUTPUT_LIMIT.saturating_sub(kept.len());
            kept.extend_from_slice(&buffer[..count.min(room)]);
        }
        let mut text = String::from_utf8_lossy(&kept).replace("\r\n", "\n");
        if total > kept.len() {
            text.push_str(&format!("\n[cut: {total} bytes in all]\n"));
        }
        text
    })
}

fn describe(tool: &str, program: &Program, outcome: &Outcome) -> String {
    let shown = |text: &str| {
        // The temporary place of a program sent as text means nothing to the caller.
        if program.folder.is_none() {
            return text.to_string();
        }
        let path = program.path.display().to_string();
        text.replace(&path.replace('\\', "\\\\"), INLINE_NAME)
            .replace(&path, INLINE_NAME)
    };
    let (stdout, stderr) = (shown(&outcome.stdout), shown(&outcome.stderr));
    let Some(code) = outcome.code else {
        return format!(
            "Stopped after {} s: the time limit.\n{stdout}{stderr}",
            outcome.limit.as_secs()
        );
    };
    match tool {
        "ostrin_check" if code == 0 => "No errors.".to_string(),
        "ostrin_check" => format!("{stdout}{stderr}"),
        "ostrin_format" if code == 0 => stdout,
        _ => {
            let mut text = format!("exit code {code}\n");
            for (name, part) in [("stdout", &stdout), ("stderr", &stderr)] {
                if !part.is_empty() {
                    text.push_str(&format!("--- {name}\n{part}"));
                    if !part.ends_with('\n') {
                        text.push('\n');
                    }
                }
            }
            text
        }
    }
}

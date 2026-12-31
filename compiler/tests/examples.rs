use std::fs;
use std::io::{Read, Write};
use std::process::{Command, Output, Stdio};

use serde_json::json;

fn example_path(rel: &str) -> String {
    format!("{}/../examples/{}", env!("CARGO_MANIFEST_DIR"), rel)
}

fn fixture_path(rel: &str) -> String {
    format!("{}/tests/fixtures/{}", env!("CARGO_MANIFEST_DIR"), rel)
}

/// Builds the same `file://` URI shape an editor would send for a real file
/// on disk, percent-encoding the parts (like the space in this repo's own
/// "Lenguaje nuevo" directory name) the way `lsp.rs`'s `path_to_uri` does.
fn file_uri(rel: &str) -> String {
    let path = fs::canonicalize(example_path(rel)).expect("example file must exist on disk");
    let normalized = path.display().to_string().replace('\\', "/");
    let mut out = String::from("file://");
    if !normalized.starts_with('/') {
        out.push('/');
    }
    for ch in normalized.chars() {
        match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' | '~' | '/' | ':' => out.push(ch),
            other => out.push_str(&format!("%{:02X}", other as u32)),
        }
    }
    out
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args(args)
        .output()
        .expect("failed to run ostrinc")
}

fn run_with_env(args: &[&str], key: &str, value: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args(args)
        .env(key, value)
        .output()
        .expect("failed to run ostrinc with environment")
}

fn run_stdin(args: &[&str], source: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run ostrinc with stdin");
    child
        .stdin
        .take()
        .expect("missing stdin pipe")
        .write_all(source.as_bytes())
        .expect("failed to write source to ostrinc");
    child
        .wait_with_output()
        .expect("failed to collect ostrinc output")
}

fn lsp_frame(body: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
}

fn run_lsp(messages: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .arg("--lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run ostrinc LSP");
    {
        let mut stdin = child.stdin.take().expect("missing LSP stdin pipe");
        for message in messages {
            stdin
                .write_all(&lsp_frame(message))
                .expect("failed to write LSP message");
        }
    }
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .expect("missing LSP stdout pipe")
        .read_to_end(&mut output)
        .expect("failed to read LSP output");
    let status = child.wait().expect("failed to wait for LSP");
    Output {
        status,
        stdout: output,
        stderr: Vec::new(),
    }
}

fn run_dap(messages: &[String]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .arg("--dap")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run ostrinc DAP");
    {
        let mut stdin = child.stdin.take().expect("missing DAP stdin pipe");
        for message in messages {
            stdin
                .write_all(&lsp_frame(message))
                .expect("failed to write DAP message");
        }
    }
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .expect("missing DAP stdout pipe")
        .read_to_end(&mut output)
        .expect("failed to read DAP output");
    let status = child.wait().expect("failed to wait for DAP");
    Output {
        status,
        stdout: output,
        stderr: Vec::new(),
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

#[test]
fn hello_type_checks_ok() {
    let out = run(&[&example_path("hello.ostrin")]);
    assert!(out.status.success());
    assert!(stdout(&out).contains("OK"));
}

#[test]
fn community_starter_project_runs_from_manifest() {
    let project = writable_copy("../templates/ostrin-community-starter");
    let out = run(&["--run", "--project", &project]);
    assert!(
        out.status.success(),
        "starter project failed: {}",
        stderr(&out)
    );
    assert_eq!(
        stdout(&out).replace("\r\n", "\n"),
        "Hello from a public Ostrin project\n"
    );
}

#[test]
fn record_fields_are_checked_and_generic_fields_are_substituted() {
    let out = run(&["--run", &example_path("field_access.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).lines().collect::<Vec<_>>(), ["9", "seven"]);
}

#[test]
fn invalid_record_field_access_and_assignment_are_rejected() {
    let out = run(&[&example_path("field_access_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("E1043"), "missing field diagnostic: {err}");
    assert!(err.contains("missing"), "missing field name: {err}");
    assert!(
        err.contains("E1041"),
        "missing field assignment diagnostic: {err}"
    );
    assert!(
        err.contains("String") && err.contains("Int"),
        "missing field types: {err}"
    );
}

#[test]
fn named_and_default_function_arguments_work() {
    let out = run(&["--run", &example_path("function_arguments.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["Ostrin!", "Ostrin?"]
    );
}

#[test]
fn function_argument_count_names_and_types_are_checked() {
    let out = run(&[&example_path("function_argument_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("E1041"), "missing argument diagnostic: {err}");
    assert!(
        err.contains("Missing required argument 'value'"),
        "missing arity diagnostic: {err}"
    );
    assert!(
        err.contains("String") && err.contains("Int"),
        "missing argument types: {err}"
    );
    assert!(
        err.contains("no parameter named 'extra'"),
        "missing named argument diagnostic: {err}"
    );
    assert!(
        err.contains("Positional arguments must come before named arguments"),
        "missing ordering diagnostic: {err}"
    );
}

#[test]
fn collection_lookup_results_are_option_types() {
    let out = run(&[&example_path("collection_types_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1041"),
        "missing Option argument diagnostic: {err}"
    );
    assert!(
        err.contains("Option<Int>"),
        "collection lookup did not preserve Option<Int>: {err}"
    );
}

#[test]
fn task_channel_and_iterator_types_are_checked() {
    let out = run(&[&example_path("concurrency_types_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1041"),
        "missing concurrency type diagnostic: {err}"
    );
    assert!(
        err.contains("Method 'send' expects 'Int', got 'String'"),
        "missing channel send diagnostic: {err}"
    );
    assert!(
        err.contains("Option<Int>"),
        "missing channel receive type: {err}"
    );
    assert!(err.contains("String"), "missing task join type: {err}");
}

#[test]
fn collection_method_arguments_are_checked() {
    let out = run(&[&example_path("collection_argument_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1041"),
        "missing collection argument diagnostic: {err}"
    );
    assert!(
        err.contains("push") && err.contains("expects 'Int'") && err.contains("String"),
        "missing List argument types: {err}"
    );
    assert!(
        err.contains("get") && err.contains("expects 'String'") && err.contains("Int"),
        "missing Map key type: {err}"
    );
    assert!(
        err.contains("add") && err.contains("expects 'Int'"),
        "missing Set element type: {err}"
    );
}

#[test]
fn control_flow_conditions_and_explicit_returns_are_checked() {
    let out = run(&[&example_path("control_type_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("If condition expects 'Bool', got 'Int'"),
        "missing if condition diagnostic: {err}"
    );
    assert!(
        err.contains("While condition expects 'Bool', got 'String'"),
        "missing while condition diagnostic: {err}"
    );
    assert!(
        err.contains("Logical operators expect 'Bool' operands"),
        "missing logical operand diagnostic: {err}"
    );
    assert!(
        err.contains("Return expression expects 'Int', got 'String'"),
        "missing return type diagnostic: {err}"
    );
    assert!(
        err.contains("Empty return expects function return type 'Void'"),
        "missing empty return diagnostic: {err}"
    );
    assert!(
        err.contains("Default value for 'value' expects 'Int', got 'String'"),
        "missing default value diagnostic: {err}"
    );
}

#[test]
fn option_and_result_methods_run() {
    let out = run(&["--run", &example_path("option_result.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        [
            "true",
            "Some(5)",
            "Some(5)",
            "4",
            "Ok(4)",
            "true",
            "9",
            "Err(missing)",
            "true",
            "Ok(8)",
            "Some(7)",
            "true",
            "Err(bad!)",
            "None"
        ]
    );
}

#[test]
fn option_and_result_lambdas_receive_contextual_types() {
    let out = run(&[
        "--members",
        "--json",
        &example_path("option_result_types.ostrin"),
    ]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("\"name\":\"mapped\",\"type\":\"Option<Int>\""));
    assert!(text.contains("\"name\":\"chained\",\"type\":\"Option<Int>\""));
    assert!(text.contains("\"name\":\"result_mapped\",\"type\":\"Result<Int, String>\""));
    assert!(text.contains("\"name\":\"error_mapped\",\"type\":\"Result<Int, String>\""));
}

#[test]
fn option_and_result_method_arguments_are_checked() {
    let out = run(&[&example_path("option_result_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1041"),
        "missing Option/Result diagnostic: {err}"
    );
    assert!(
        err.contains("unwrap_or") && err.contains("expects 'Int'") && err.contains("String"),
        "missing unwrap_or type diagnostic: {err}"
    );
    assert!(
        err.contains("map") && err.contains("fn(Int)"),
        "missing map callback-shape diagnostic: {err}"
    );
}

#[test]
fn try_unwraps_and_propagates_option_and_result() {
    let out = run(&["--run", &example_path("try_result.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["Ok(4)", "Err(converted: bad)", "Some(10)", "None"]
    );
}

#[test]
fn try_requires_a_matching_enclosing_result_type() {
    let out = run(&[&example_path("try_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("E1041"), "missing try diagnostic: {err}");
    assert!(
        err.contains("enclosing Option/Result"),
        "missing container mismatch: {err}"
    );
    assert!(
        err.contains("propagates error type") && err.contains("String") && err.contains("Int"),
        "missing error propagation mismatch: {err}"
    );
    assert!(
        err.contains("try catch") && err.contains("fn(String)"),
        "missing catch signature mismatch: {err}"
    );
}

#[test]
fn standard_library_file_io_and_parsing_work() {
    let out = run(&["--run", &example_path("stdlib_io.ostrin")]);
    let _ = fs::remove_file("target/ostrin-stdlib-test.txt");
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["true", "42", "hello from Ostrin"]
    );
    let report = run(&["--native-type-report", &example_path("stdlib_io.ostrin")]);
    if !skip_if_no_c_compiler(&report) {
        assert!(
            report.status.success(),
            "stdlib_io type report failed: {}",
            stderr(&report)
        );
        assert!(
            stdout(&report).contains("native-source: examples/stdlib_io.ostrin ir=1 hir=0 ast=0")
                && stdout(&report).contains("ast-fallback: 0"),
            "stdlib_io still uses the AST fallback: {}",
            stdout(&report)
        );
    }
}

#[test]
fn native_ir_file_io_preserves_results_and_ownership() {
    let file = example_path("native_ir_file_io.ostrin");
    let interpreted = run(&["--run", &file]);
    let _ = fs::remove_file("target/ostrin-ir-file-io.txt");
    let _ = fs::remove_file("target/ostrin-ir-file-io-missing.txt");
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    assert_eq!(expected, "true\ntrue\nhello from IR\ntrue\n");

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|value| value.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 3,
        "file I/O example did not use the IR emitter: {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "file I/O example left a HIR fallback: {report_text}"
    );

    let exe = temp_artifact("native-ir-file-io.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native IR file I/O binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file("target/ostrin-ir-file-io.txt");
    let _ = fs::remove_file("target/ostrin-ir-file-io-missing.txt");
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native file I/O leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_source = run(&["--emit-c", "--native-threads", &file]);
    assert!(
        threaded_source.status.success(),
        "native-thread file I/O emission failed: {}",
        stderr(&threaded_source)
    );
    let threaded_source = stdout(&threaded_source);
    assert!(
        threaded_source.contains("ostrin_file_read_cancelable"),
        "native file I/O did not lower read_file through the cancelable helper: {threaded_source}"
    );
    assert!(
        threaded_source.contains("ostrin_file_write_cancelable"),
        "native file I/O did not lower write_file through the cancelable helper: {threaded_source}"
    );
    assert!(
        threaded_source.contains("ostrin_file_request_wait"),
        "native file I/O did not use the cancelable request wait: {threaded_source}"
    );
    assert!(
        threaded_source.contains("ostrin_thread_start_detached"),
        "native file I/O did not emit the detached worker runtime: {threaded_source}"
    );

    let threaded_exe = temp_artifact("native-ir-file-io-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    if skip_if_no_c_compiler(&threaded_compile) {
        return;
    }
    assert!(
        threaded_compile.status.success(),
        "native-thread compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread IR file I/O binary");
    let _ = fs::remove_file(&threaded_exe);
    let _ = fs::remove_file("target/ostrin-ir-file-io.txt");
    let _ = fs::remove_file("target/ostrin-ir-file-io-missing.txt");
    assert!(
        threaded.status.success(),
        "native-thread binary failed: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&threaded.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&threaded.stderr).contains("live_allocations=0"),
        "native-thread file I/O leaked: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
}

#[test]
fn standard_library_arguments_are_checked() {
    let out = run(&[&example_path("stdlib_io_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1041"),
        "missing standard library diagnostic: {err}"
    );
    assert!(
        err.contains("read_file") && err.contains("String") && err.contains("Int"),
        "missing read_file type diagnostic: {err}"
    );
    assert!(
        err.contains("write_file") && err.contains("String") && err.contains("Int"),
        "missing write_file type diagnostic: {err}"
    );
    assert!(
        err.contains("parse_int") && err.contains("Bool"),
        "missing parse_int type diagnostic: {err}"
    );
}

#[test]
fn json_diagnostics_are_editor_friendly_and_keep_source_locations() {
    let out = run(&["--json", &example_path("field_access_errors.ostrin")]);
    assert!(!out.status.success());
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines.len(),
        4,
        "expected one JSON object per diagnostic: {text}"
    );
    assert!(lines
        .iter()
        .all(|line| line.starts_with('{') && line.ends_with('}')));
    assert!(text.contains("\"code\":\"E1043\""));
    assert!(text.contains("\"message\":\"Type 'Score' has no field 'missing'.\""));
    assert!(text.contains("\"line\":8"));
    assert!(text.contains("\"column\":5"));
}

#[test]
fn compiler_checks_unsaved_stdin_source_for_editor_integrations() {
    let source = "fn main() -> Void {\n    if 1 {\n        print(\"bad\")\n    }\n}\n";
    let out = run_stdin(
        &[
            "--stdin",
            "--check",
            "--json",
            "--file",
            "C:/workspace/unsaved.ostrin",
        ],
        source,
    );
    assert!(!out.status.success());
    let text = stdout(&out);
    assert!(
        text.contains("\"severity\":\"error\""),
        "missing JSON diagnostic: {text}"
    );
    assert!(
        text.contains("C:/workspace/unsaved.ostrin"),
        "missing source path: {text}"
    );

    let valid = run_stdin(
        &[
            "--stdin",
            "--check",
            "--json",
            "--file",
            "C:/workspace/unsaved.ostrin",
        ],
        "fn main() -> Void {\n    print(\"ok\")\n}\n",
    );
    assert!(valid.status.success(), "stderr: {}", stderr(&valid));
    assert!(
        stdout(&valid).is_empty(),
        "JSON success should be silent: {}",
        stdout(&valid)
    );
}

#[test]
fn compiler_lsp_negotiates_and_publishes_diagnostics() {
    let out = run_lsp(&[
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        r##"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///C:/workspace/lsp.ostrin","languageId":"ostrin","version":1,"text":"fn main() -> Void {\n    if 1 {\n        print(\"bad\")\n    }\n}\n"}}}"##,
        r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///C:/workspace/lsp.ostrin"},"position":{"line":0,"character":4}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"textDocument/completion","params":{"textDocument":{"uri":"file:///C:/workspace/lsp.ostrin"},"position":{"line":0,"character":4}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///C:/workspace/lsp.ostrin"},"position":{"line":0,"character":4}}}"#,
        r##"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///C:/workspace/lsp.ostrin","version":2},"contentChanges":[{"text":"fn main() -> Void {\n    print(\"ok\")\n}\n"}]}}"##,
        r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    ]);
    assert!(out.status.success(), "LSP exited unsuccessfully");
    let text = stdout(&out);
    assert!(
        text.contains("\"hoverProvider\":true"),
        "missing initialize capabilities: {text}"
    );
    assert!(
        text.contains("textDocument/publishDiagnostics"),
        "missing diagnostics notification: {text}"
    );
    assert!(
        text.contains("OSTRIN-E1041"),
        "missing type diagnostic: {text}"
    );
    assert!(
        text.contains("\"line\":1"),
        "missing zero-based diagnostic range: {text}"
    );
    assert!(
        text.contains("\"id\":3") && text.contains("Ostrin function"),
        "missing hover response: {text}"
    );
    assert!(
        text.contains("\"id\":4") && text.contains("\"label\":\"main\""),
        "missing completion response: {text}"
    );
    assert!(
        text.contains("\"id\":5") && text.contains("\"uri\":\"file:///C:/workspace/lsp.ostrin\""),
        "missing definition response: {text}"
    );
    assert!(
        text.contains("\"diagnostics\":[]"),
        "didChange should clear diagnostics: {text}"
    );
}

#[test]
fn compiler_lsp_resolves_imports_across_open_documents() {
    let main_uri = file_uri("proj1/main.ostrin");
    let units_uri = file_uri("proj1/physics/units.ostrin");
    let main_text = fs::read_to_string(example_path("proj1/main.ostrin")).unwrap();
    let units_text = fs::read_to_string(example_path("proj1/physics/units.ostrin")).unwrap();

    let initialize = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}).to_string();
    let open_units = json!({
        "jsonrpc":"2.0","method":"textDocument/didOpen",
        "params":{"textDocument":{"uri":units_uri,"languageId":"ostrin","version":1,"text":units_text}}
    }).to_string();
    let open_main = json!({
        "jsonrpc":"2.0","method":"textDocument/didOpen",
        "params":{"textDocument":{"uri":main_uri,"languageId":"ostrin","version":1,"text":main_text}}
    }).to_string();
    // `to_kelvin` is called as `units.to_kelvin(...)` on main.ostrin's line 5
    // (0-based): "    k = units.to_kelvin(25.0)".
    let hover = json!({
        "jsonrpc":"2.0","id":2,"method":"textDocument/hover",
        "params":{"textDocument":{"uri":main_uri},"position":{"line":5,"character":15}}
    })
    .to_string();
    let references = json!({
        "jsonrpc":"2.0","id":3,"method":"textDocument/references",
        "params":{"textDocument":{"uri":main_uri},"position":{"line":5,"character":15},"context":{"includeDeclaration":true}}
    }).to_string();
    let signature_help = json!({
        "jsonrpc":"2.0","id":4,"method":"textDocument/signatureHelp",
        "params":{"textDocument":{"uri":main_uri},"position":{"line":5,"character":25}}
    })
    .to_string();
    let semantic_tokens = json!({
        "jsonrpc":"2.0","id":5,"method":"textDocument/semanticTokens/full",
        "params":{"textDocument":{"uri":main_uri}}
    })
    .to_string();
    let rename = json!({
        "jsonrpc":"2.0","id":6,"method":"textDocument/rename",
        "params":{"textDocument":{"uri":main_uri},"position":{"line":5,"character":15},"newName":"to_kelvin_renamed"}
    }).to_string();
    // Break the import by editing units.ostrin in memory only (never written
    // to disk): this must be visible immediately in main.ostrin's diagnostics,
    // proving resolution uses the live buffer, not the file on disk.
    let broken_units_text = units_text.replace("pub fn meters_to_km", "fn meters_to_km");
    let break_units = json!({
        "jsonrpc":"2.0","method":"textDocument/didChange",
        "params":{"textDocument":{"uri":units_uri,"version":2},"contentChanges":[{"text":broken_units_text}]}
    }).to_string();
    let retouch_main = json!({
        "jsonrpc":"2.0","method":"textDocument/didChange",
        "params":{"textDocument":{"uri":main_uri,"version":2},"contentChanges":[{"text":main_text}]}
    })
    .to_string();

    let out = run_lsp(&[
        &initialize,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        &open_units,
        &open_main,
        &hover,
        &references,
        &signature_help,
        &semantic_tokens,
        &rename,
        &break_units,
        &retouch_main,
        r#"{"jsonrpc":"2.0","id":7,"method":"shutdown","params":null}"#,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    ]);
    assert!(
        out.status.success(),
        "LSP exited unsuccessfully: {}",
        stderr(&out)
    );
    let text = stdout(&out);

    assert!(
        text.contains("\"id\":2") && text.contains("to_kelvin") && text.contains("Ostrin function"),
        "hover should resolve a symbol declared in the imported file: {text}"
    );
    let references_reply = extract_result(&text, 3);
    let reference_count = references_reply.matches("\"range\"").count();
    assert!(
        reference_count >= 3,
        "references should span both the declaration and every call site across files: {references_reply}"
    );
    assert!(
        references_reply.contains(&units_uri.replace('\\', "\\\\"))
            || references_reply.contains("units.ostrin"),
        "references should include the declaration file: {references_reply}"
    );

    let signature_reply = extract_result(&text, 4);
    assert!(
        signature_reply.contains("celsius") && signature_reply.contains("Float"),
        "signature help should describe to_kelvin's parameter: {signature_reply}"
    );

    let tokens_reply = extract_result(&text, 5);
    assert!(
        tokens_reply.contains("\"data\":["),
        "semantic tokens should return a data array: {tokens_reply}"
    );
    assert_ne!(
        tokens_reply, "{\"data\":[]}",
        "semantic tokens should not be empty for a resolved file: {tokens_reply}"
    );

    let rename_reply = extract_result(&text, 6);
    assert!(
        rename_reply.contains("\"changes\""),
        "rename should produce a workspace edit: {rename_reply}"
    );
    assert!(
        rename_reply.contains("to_kelvin_renamed"),
        "rename should carry the new name in the edit: {rename_reply}"
    );

    assert!(
        text.contains("OSTRIN")
            || text.contains("private")
            || text.contains("not found")
            || text.contains("Error"),
        "editing the imported file in memory should surface a diagnostic on the importer: {text}"
    );
}

#[test]
fn compiler_lsp_finds_references_in_unopened_workspace_files() {
    let root_uri = file_uri("proj1");
    let main_uri = file_uri("proj1/main.ostrin");
    let main_text = fs::read_to_string(example_path("proj1/main.ostrin")).unwrap();

    // `physics/units.ostrin` is never opened here — the server must read it
    // straight from disk (via the workspace root from `initialize`) to find
    // `to_kelvin`'s declaration for a references/rename request.
    let initialize = json!({
        "jsonrpc":"2.0","id":1,"method":"initialize",
        "params":{"rootUri":root_uri}
    })
    .to_string();
    let open_main = json!({
        "jsonrpc":"2.0","method":"textDocument/didOpen",
        "params":{"textDocument":{"uri":main_uri,"languageId":"ostrin","version":1,"text":main_text}}
    }).to_string();
    let references = json!({
        "jsonrpc":"2.0","id":2,"method":"textDocument/references",
        "params":{"textDocument":{"uri":main_uri},"position":{"line":5,"character":15},"context":{"includeDeclaration":true}}
    }).to_string();
    let rename = json!({
        "jsonrpc":"2.0","id":3,"method":"textDocument/rename",
        "params":{"textDocument":{"uri":main_uri},"position":{"line":5,"character":15},"newName":"to_kelvin_renamed"}
    }).to_string();

    let out = run_lsp(&[
        &initialize,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        &open_main,
        &references,
        &rename,
        r#"{"jsonrpc":"2.0","id":4,"method":"shutdown","params":null}"#,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    ]);
    assert!(
        out.status.success(),
        "LSP exited unsuccessfully: {}",
        stderr(&out)
    );
    let text = stdout(&out);

    let references_reply = extract_result(&text, 2);
    let reference_count = references_reply.matches("\"range\"").count();
    assert!(
        reference_count >= 3,
        "references should include occurrences from the never-opened units.ostrin: {references_reply}"
    );
    assert!(
        references_reply.contains("units.ostrin"),
        "references should point into the on-disk file that was never opened: {references_reply}"
    );

    let rename_reply = extract_result(&text, 3);
    assert!(
        rename_reply.contains("units.ostrin"),
        "rename should also produce an edit for the on-disk declaration file: {rename_reply}"
    );
}

fn extract_result(stream: &str, id: u64) -> String {
    let marker = format!("\"id\":{id},");
    let start = stream
        .find(&marker)
        .unwrap_or_else(|| panic!("no reply for id {id} in: {stream}"));
    let tail = &stream[start..];
    let end = tail.find("Content-Length").unwrap_or(tail.len());
    tail[..end].to_string()
}

/// Splits raw DAP/LSP stdout back into individual JSON messages, using the
/// `Content-Length` framing byte-for-byte instead of text search — the
/// bodies below contain nested objects, so scanning for substrings like
/// `"request_seq":N` can't reliably find a message's own boundaries.
fn parse_framed_messages(out: &Output) -> Vec<serde_json::Value> {
    let bytes = &out.stdout;
    let mut offset = 0usize;
    let mut messages = Vec::new();
    while offset < bytes.len() {
        let header_end = match bytes[offset..].windows(4).position(|w| w == b"\r\n\r\n") {
            Some(pos) => offset + pos,
            None => break,
        };
        let header = String::from_utf8_lossy(&bytes[offset..header_end]);
        let length: usize = header
            .lines()
            .find_map(|line| {
                line.strip_prefix("Content-Length:")
                    .map(|value| value.trim().parse().unwrap())
            })
            .expect("frame missing Content-Length");
        let body_start = header_end + 4;
        let body = &bytes[body_start..body_start + length];
        messages.push(serde_json::from_slice(body).expect("frame body must be valid JSON"));
        offset = body_start + length;
    }
    messages
}

#[test]
fn compiler_dap_hits_breakpoints_and_reports_locals() {
    // `examples/fibonacci.ostrin` loops 10 times over `print(n)` at line 24;
    // a breakpoint there should pause once per iteration, with `n` and `fib`
    // (defined earlier in the same function) both visible as locals.
    let program = example_path("fibonacci.ostrin");
    let mut seq = 0u64;
    let mut next = |value: serde_json::Value| -> String {
        seq += 1;
        let mut object = value.as_object().cloned().unwrap();
        object.insert("seq".to_string(), json!(seq));
        object.insert("type".to_string(), json!("request"));
        json!(object).to_string()
    };

    let mut messages = vec![
        next(json!({"command":"initialize","arguments":{}})),
        next(json!({"command":"launch","arguments":{"program":program,"stopOnEntry":false}})),
        next(json!({
            "command":"setBreakpoints",
            "arguments":{"source":{"path":program},"breakpoints":[{"line":24}]}
        })),
        next(json!({"command":"configurationDone","arguments":{}})),
    ];
    // The loop runs exactly 10 times; inspect the first stop in full, then
    // just keep continuing through the remaining nine.
    messages.push(next(
        json!({"command":"stackTrace","arguments":{"threadId":1}}),
    ));
    messages.push(next(json!({"command":"scopes","arguments":{"frameId":0}})));
    messages.push(next(
        json!({"command":"variables","arguments":{"variablesReference":1}}),
    ));
    messages.push(next(
        json!({"command":"evaluate","arguments":{"expression":"n","frameId":0}}),
    ));
    // Each expression is a new syntax tree: the code of one lambda must not answer for the next one.
    for k in 0..20 {
        let expression = format!("[10].map(fn(v) {{ v + {k} }})");
        messages.push(next(
            json!({"command":"evaluate","arguments":{"expression":expression,"frameId":0}}),
        ));
    }
    for _ in 0..10 {
        messages.push(next(
            json!({"command":"continue","arguments":{"threadId":1}}),
        ));
    }

    let out = run_dap(&messages);
    assert!(
        out.status.success(),
        "DAP session exited unsuccessfully: {}",
        stderr(&out)
    );
    let received = parse_framed_messages(&out);

    let events = |name: &str| -> Vec<&serde_json::Value> {
        received
            .iter()
            .filter(|m| m["type"] == "event" && m["event"] == name)
            .collect()
    };
    let response = |request_seq: u64| -> &serde_json::Value {
        received
            .iter()
            .find(|m| m["type"] == "response" && m["request_seq"] == request_seq)
            .unwrap_or_else(|| {
                panic!("no response for request_seq {request_seq} in: {received:#?}")
            })
    };

    assert_eq!(
        events("initialized").len(),
        1,
        "expected exactly one initialized event: {received:#?}"
    );
    let stopped = events("stopped");
    assert_eq!(
        stopped.len(),
        10,
        "the breakpoint on line 24 should be hit once per loop iteration: {received:#?}"
    );
    assert!(stopped
        .iter()
        .all(|event| event["body"]["reason"] == "breakpoint"));

    for k in 0..20 {
        assert_eq!(response(9 + k)["body"]["result"], format!("[{}]", 10 + k));
    }

    let stack_trace = &response(5)["body"];
    let top_frame = &stack_trace["stackFrames"][0];
    assert_eq!(top_frame["name"], "main");
    assert_eq!(top_frame["line"], 24);

    let variables = response(7)["body"]["variables"]
        .as_array()
        .expect("variables body");
    let names: Vec<&str> = variables
        .iter()
        .filter_map(|v| v["name"].as_str())
        .collect();
    assert!(
        names.contains(&"n"),
        "locals should include the loop variable: {names:?}"
    );
    assert!(
        names.contains(&"fib"),
        "locals should include a variable from an outer statement in the same function: {names:?}"
    );

    assert_eq!(
        response(8)["body"]["result"],
        "0",
        "evaluating 'n' on the first iteration should be 0"
    );

    let output_text: String = events("output")
        .iter()
        .filter_map(|event| event["body"]["output"].as_str())
        .collect();
    // Fibonacci(10) starting at 0,1: 0 1 1 2 3 5 8 13 21 34.
    assert_eq!(
        output_text, "0\n1\n1\n2\n3\n5\n8\n13\n21\n34\n",
        "unexpected printed sequence"
    );

    assert_eq!(
        events("terminated").len(),
        1,
        "expected a terminated event: {received:#?}"
    );
    let exited = events("exited");
    assert_eq!(exited.len(), 1, "expected an exited event: {received:#?}");
    assert_eq!(
        exited[0]["body"]["exitCode"], 0,
        "program should exit cleanly"
    );
}

#[test]
fn compiler_dap_stops_on_entry_steps_and_disconnects_cleanly() {
    // No breakpoints at all here — `stopOnEntry` should pause before the
    // very first statement of `main` runs, `next` should move exactly one
    // statement without touching anything inside a nested block, and
    // `disconnect` mid-run should stop the program before it reaches any of
    // its `print()` calls (all of which come later, inside the `for` loop).
    let program = example_path("hello.ostrin");
    let mut seq = 0u64;
    let mut next_msg = |value: serde_json::Value| -> String {
        seq += 1;
        let mut object = value.as_object().cloned().unwrap();
        object.insert("seq".to_string(), json!(seq));
        object.insert("type".to_string(), json!("request"));
        json!(object).to_string()
    };

    let messages = vec![
        next_msg(json!({"command":"initialize","arguments":{}})),
        next_msg(json!({"command":"launch","arguments":{"program":program,"stopOnEntry":true}})),
        next_msg(json!({"command":"configurationDone","arguments":{}})),
        next_msg(json!({"command":"stackTrace","arguments":{"threadId":1}})),
        next_msg(json!({"command":"next","arguments":{"threadId":1}})),
        next_msg(json!({"command":"stackTrace","arguments":{"threadId":1}})),
        next_msg(json!({"command":"disconnect","arguments":{}})),
    ];

    let out = run_dap(&messages);
    let received = parse_framed_messages(&out);
    let events = |name: &str| -> Vec<&serde_json::Value> {
        received
            .iter()
            .filter(|m| m["type"] == "event" && m["event"] == name)
            .collect()
    };
    let response = |request_seq: u64| -> &serde_json::Value {
        received
            .iter()
            .find(|m| m["type"] == "response" && m["request_seq"] == request_seq)
            .unwrap_or_else(|| {
                panic!("no response for request_seq {request_seq} in: {received:#?}")
            })
    };

    let stopped = events("stopped");
    assert_eq!(
        stopped.len(),
        2,
        "expected an entry stop and a step stop: {received:#?}"
    );
    assert_eq!(stopped[0]["body"]["reason"], "entry");
    assert_eq!(stopped[1]["body"]["reason"], "step");

    let first_line = response(4)["body"]["stackFrames"][0]["line"]
        .as_i64()
        .unwrap();
    let second_line = response(6)["body"]["stackFrames"][0]["line"]
        .as_i64()
        .unwrap();
    assert_eq!(
        first_line, 8,
        "stopOnEntry should land on main's first statement"
    );
    assert_eq!(
        second_line, 9,
        "'next' should move exactly one statement forward in the same frame"
    );

    // Disconnecting here happens before the loop that calls print() ever
    // runs, so the only 'output' event should be the interpreter reporting
    // its own termination, not anything the Ostrin program printed.
    let output = events("output");
    assert_eq!(
        output.len(),
        1,
        "no Ostrin print() should have run yet: {received:#?}"
    );
    assert!(output[0]["body"]["output"]
        .as_str()
        .unwrap()
        .contains("terminated"));
    assert_eq!(events("terminated").len(), 1);
}

/// Path for a temporary native artifact, unique per test process so parallel
/// `cargo test` runs never collide.
// A build without --locked writes the lockfile. Writing it again must not change its bytes, and the file must end with
// exactly one newline (the generator used to add a blank line at the end, which modified the tracked example on every build).
#[test]
fn lockfile_rewrite_is_byte_stable_and_ends_with_one_newline() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/data_project");
    let root = std::env::temp_dir().join(format!("ostrin-lock-stable-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_tree(&source, &root);
    let entry = root.join("app").join("main.ostrin").display().to_string();
    let lock = root.join("app").join("ostrin.lock");
    let first = run(&["--run", &entry]);
    assert!(first.status.success(), "stderr: {}", stderr(&first));
    let after_first = fs::read(&lock).expect("lockfile written");
    let second = run(&["--run", &entry]);
    assert!(second.status.success(), "stderr: {}", stderr(&second));
    let after_second = fs::read(&lock).expect("lockfile present");
    assert_eq!(
        after_first, after_second,
        "a second build changed the lockfile"
    );
    assert!(
        after_second.ends_with(b"\"\n"),
        "lockfile must end with one newline"
    );
    assert!(
        !after_second.ends_with(b"\n\n"),
        "lockfile must not end with a blank line"
    );
    let _ = fs::remove_dir_all(&root);
}

/// Copies a tracked example (or template) to a unique temporary directory and returns its path. Tests that build a project
/// may update their ostrin.lock, so they build a copy and never the tracked files.
fn writable_copy(source_relative: &str) -> String {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(source_relative);
    let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let to = std::env::temp_dir().join(format!("ostrin-writable-{}-{index}", std::process::id()));
    let _ = fs::remove_dir_all(&to);
    copy_tree(&from, &to);
    to.display().to_string()
}

/// Copies a directory tree. Used to run an example project from a temporary location, so that a build may update its
/// lockfile without changing the tracked example.
fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    fs::create_dir_all(to).expect("create temporary project directory");
    for entry in fs::read_dir(from).expect("read example project") {
        let entry = entry.expect("read directory entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy example file");
        }
    }
}

fn temp_artifact(name: &str) -> String {
    // Tests run in parallel inside one process and several of them compile the same example. A
    // per-call counter keeps each artifact path unique, so no test can overwrite or delete another's
    // executable while it runs.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir()
        .join(format!(
            "ostrin_native_test_{}_{id}_{name}",
            std::process::id()
        ))
        .display()
        .to_string()
}

fn temp_source(name: &str, source: &str) -> String {
    let path = temp_artifact(name);
    fs::write(&path, source).expect("failed to write temporary Ostrin source");
    path
}

/// True when `--compile` failed only because no GNU-compatible C compiler is
/// installed — a real, environment-dependent condition (this suite can't
/// require every machine it runs on to have gcc/clang), not a codegen bug.
fn skip_if_no_c_compiler(compile: &Output) -> bool {
    if !compile.status.success() && stderr(compile).contains("no GNU-compatible C compiler found") {
        eprintln!("skipping: no GNU-compatible C compiler available on this machine");
        true
    } else {
        false
    }
}

fn assert_cancel_output(output: &str, context: &str) {
    let mut lines: Vec<_> = output.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        vec!["parent-started", "true"],
        "{context}: cancellation events differed: {output:?}"
    );
    assert!(!output.contains("child-must-not-run"));
    assert!(!output.contains("parent-must-not-run"));
}

#[test]
fn native_backend_compiles_and_runs_fibonacci() {
    let report = run(&[
        "--native-type-report",
        &example_path("native_fibonacci.ostrin"),
    ]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 1,
        "recursive scalar function did not use the IR emitter: {}",
        stdout(&report)
    );

    let emitted = run(&["--emit-c", &example_path("native_fibonacci.ostrin")]);
    assert!(
        emitted.status.success(),
        "IR C emission failed: {}",
        stderr(&emitted)
    );
    assert!(
        stdout(&emitted).contains("__ostrin_ir_bb3:"),
        "expected CFG labels in IR output"
    );
    assert!(
        stdout(&emitted).contains("__ostrin_ir_pred"),
        "expected predecessor tracking for phi lowering"
    );

    let exe = temp_artifact("fibonacci.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("native_fibonacci.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    assert!(
        stdout(&compile).contains("compiled:"),
        "expected a confirmation message: {}",
        stdout(&compile)
    );

    let run_output = Command::new(&exe)
        .output()
        .unwrap_or_else(|e| panic!("failed to run compiled binary '{exe}': {e}"));
    let _ = fs::remove_file(&exe);
    assert!(
        run_output.status.success(),
        "compiled binary exited unsuccessfully"
    );
    // The MinGW C runtime's stdout is opened in text mode, so it rewrites
    // "\n" to "\r\n" on Windows; normalize before comparing.
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "0\n1\n1\n2\n3\n5\n8\n13\n21\n34\n",
        "native binary should print the same Fibonacci sequence the interpreter does"
    );
}

#[test]
fn native_backend_compiles_and_runs_strings_and_booleans() {
    let exe = temp_artifact("strings.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("native_strings.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );

    let run_output = Command::new(&exe)
        .output()
        .unwrap_or_else(|e| panic!("failed to run compiled binary '{exe}': {e}"));
    let _ = fs::remove_file(&exe);
    assert!(
        run_output.status.success(),
        "compiled binary exited unsuccessfully"
    );
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "Hello, Ostrin\nHello, Ostrin\nHello, Ostrin\ntrue\nfalse\n",
        "native binary should exercise String concatenation, while-loops and Bool printing correctly"
    );
}

#[test]
fn native_backend_emit_c_writes_readable_c_source() {
    let out = run(&["--emit-c", &example_path("native_fibonacci.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert!(source.contains("#include <stdint.h>"));
    assert!(source.contains("int64_t ostrin_fn_fib(int64_t n)"));
    assert!(
        source.contains("int main(int argc, char** argv)"),
        "the generated file must supply its own C main: {source}"
    );
}

#[test]
fn cooperative_c_runtime_guards_thread_only_headers() {
    let cooperative = run(&["--emit-c", &example_path("native_fibonacci.ostrin")]);
    assert!(
        cooperative.status.success(),
        "cooperative emit failed: {}",
        stderr(&cooperative)
    );
    let source = stdout(&cooperative);
    assert!(source.contains("#if defined(OSTRIN_NATIVE_THREADS) && defined(_WIN32)"));
    assert!(
        source.contains("typedef int OstrinMutex;"),
        "cooperative runtime should provide no-op locks: {source}"
    );
    assert!(!source.contains("#define OSTRIN_NATIVE_THREADS"));

    let threaded = run(&[
        "--emit-c",
        "--native-threads",
        &example_path("native_threads.ostrin"),
    ]);
    assert!(
        threaded.status.success(),
        "threaded emit failed: {}",
        stderr(&threaded)
    );
    assert!(stdout(&threaded).contains("#define OSTRIN_NATIVE_THREADS"));
    assert!(
        stdout(&threaded).contains("#include <pthread.h>")
            || stdout(&threaded).contains("#include <windows.h>")
    );
}

#[test]
fn wasm_target_emits_cooperative_c_and_rejects_native_threads() {
    let wasm = run(&[
        "--emit-c",
        "--target",
        "wasm32-wasi",
        &example_path("hello.ostrin"),
    ]);
    assert!(
        wasm.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasm)
    );
    let source = stdout(&wasm);
    assert!(!source.contains("#define OSTRIN_NATIVE_THREADS"));
    assert!(source.contains("typedef int OstrinMutex;"));

    let threaded = run(&[
        "--emit-c",
        "--target",
        "wasm32-wasi",
        "--native-threads",
        &example_path("hello.ostrin"),
    ]);
    assert!(!threaded.status.success());
    assert!(stderr(&threaded).contains("--native-threads is not supported for target wasm32-wasi"));
}

#[test]
fn wasm_program_matrix_emits_without_native_thread_dependencies() {
    for file in [
        "hello.ostrin",
        "wasi_io_contract.ostrin",
        "native_ir_file_io.ostrin",
        "native_ir_managed_consumers.ostrin",
        "numeric_complex.ostrin",
    ] {
        let wasm = run(&["--emit-c", "--target", "wasm32-wasi", &example_path(file)]);
        assert!(
            wasm.status.success(),
            "WASI C emission failed for {file}: {}",
            stderr(&wasm)
        );
        let source = stdout(&wasm);
        assert!(
            !source.contains("#define OSTRIN_NATIVE_THREADS"),
            "WASI program {file} enabled native threads"
        );
        assert!(
            source.contains("typedef int OstrinMutex;"),
            "WASI program {file} did not use the cooperative runtime"
        );
    }

    let package = run(&[
        "--emit-c",
        "--target",
        "wasm32-wasi",
        "--project",
        &format!("{}/main_app", writable_copy("../examples/pkg_project")),
    ]);
    assert!(
        package.status.success(),
        "WASI package C emission failed: {}",
        stderr(&package)
    );
    assert!(!stdout(&package).contains("#define OSTRIN_NATIVE_THREADS"));
}

#[test]
fn program_arguments_match_between_interpreter_and_native() {
    let file = example_path("args.ostrin");
    let interpreted = run(&["--run", &file, "--", "uno", "dos"]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), "2\nuno\ndos\n");

    let exe = temp_artifact("args.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .args(["uno", "dos"])
        .output()
        .expect("run args binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "2\nuno\ndos\n"
    );
}

#[test]
fn environment_and_paths_match_between_interpreter_and_native() {
    let file = example_path("env_path.ostrin");
    let interpreted = run_with_env(&["--run", &file], "OSTRIN_TEST_VALUE", "Ostrin");
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    assert_eq!(expected, "Some(Ostrin)\nsrc/main.ostrin\n");

    let exe = temp_artifact("env-path.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .env("OSTRIN_TEST_VALUE", "Ostrin")
        .output()
        .expect("run environment/path binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn standard_args_and_env_modules_match_between_interpreter_and_native() {
    let file = example_path("std_args_env.ostrin");
    let interpreted = run_with_env(
        &["--run", &file, "--", "uno", "dos"],
        "OSTRIN_TEST_VALUE",
        "Ostrin",
    );
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    assert_eq!(
        expected,
        "2\nuno\ndos\ntrue\ntrue\nOstrin\ntrue\nsrc/main.ostrin\ntrue\n"
    );

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|value| value.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 8,
        "std args/env modules still fall back from IR: {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "std args/env modules left a HIR fallback: {report_text}"
    );

    let exe = temp_artifact("std-args-env.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .env("OSTRIN_TEST_VALUE", "Ostrin")
        .args(["uno", "dos"])
        .output()
        .expect("run std args/env binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "std args/env native ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn structural_equality_matches_between_interpreter_and_native() {
    let file = example_path("structural_equality.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    assert_eq!(expected, "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n");

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|value| value.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 1,
        "structural equality still falls back from IR: {}",
        stdout(&report)
    );

    let exe = temp_artifact("structural-equality.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run structural equality binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "structural equality leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn formatting_and_filesystem_builtins_match_between_interpreter_and_native() {
    let file = example_path("format_filesystem.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    assert_eq!(expected, "2 + 3 = 5\ntrue\ntrue\n");

    let exe = temp_artifact("format-filesystem.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run formatting/filesystem binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn hash_map_scalars_match_between_interpreter_and_native() {
    let file = example_path("hash_map_stress.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    assert_eq!(
        expected,
        "51\nSome(999)\nfalse\nSome(98)\n51\ntrue\nfalse\n"
    );

    let exe = temp_artifact("hash-map-stress.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("run hash map binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn hash_builtin_matches_between_interpreter_and_native() {
    let file = example_path("hash_builtin.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");

    let exe = temp_artifact("hash-builtin.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run hash builtin binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn composite_collection_keys_match_between_interpreter_and_native() {
    let file = example_path("hash_map_composite.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    assert_eq!(expected, "Some(ok)\nfalse\nSome(updated)\n1\ntrue\nfalse\n1\nSome(eleven)\ntrue\n1\nSome(stable)\ntrue\n");

    let exe = temp_artifact("hash-map-composite.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run composite hash map binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn hash_rejects_unhashable_composite_payloads() {
    let out = run_stdin(
        &["--stdin", "--check", "--file", "C:/workspace/hash_error.ostrin"],
        "record NoHash {\n    value: Int\n}\nenum NoHashEnum {\n    Value(Int)\n}\nfn main() -> Void {\n    print(hash([1, 2]))\n    print(hash(NoHash { value: 1 }))\n    print(hash(Value(1)))\n}\n",
    );
    assert!(!out.status.success());
    let text = stderr(&out);
    assert!(text.contains("E1041"), "missing hash diagnostic: {text}");
    assert!(
        text.contains("derive(Hash)"),
        "missing hash contract: {text}"
    );
}

#[test]
fn map_and_set_require_hash_and_eq_bounds() {
    let out = run_stdin(
        &["--stdin", "--check", "--file", "C:/workspace/collection_bounds.ostrin"],
        "record HashOnly: Hash {\n    value: Int\n}\nrecord EqOnly: Eq {\n    value: Int\n}\nfn main() -> Void {\n    mut values = Map<HashOnly, Int>()\n    mut seen = Set<EqOnly>()\n}\n",
    );
    assert!(!out.status.success());
    let text = stderr(&out);
    assert!(
        text.contains("Map key type 'HashOnly' must satisfy Hash + Eq"),
        "missing Map bound diagnostic: {text}"
    );
    assert!(
        text.contains("Set element type 'EqOnly' must satisfy Hash + Eq"),
        "missing Set bound diagnostic: {text}"
    );
    assert!(
        text.contains("missing Eq") && text.contains("missing Hash"),
        "missing individual bounds: {text}"
    );
}

#[test]
fn native_backend_exposes_ownership_runtime_and_leak_check() {
    let out = run(&[
        "--emit-c",
        "--leak-check",
        &example_path("native_fibonacci.ostrin"),
    ]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert!(source.contains("static void ostrin_retain(void* ptr)"));
    assert!(source.contains("static void ostrin_release(void* ptr)"));
    assert!(source.contains("static void ostrin_mem_report(void)"));
    assert!(source.contains("ostrin memory: live_allocations="));
    assert!(source.contains("ostrin_mem_report();"));
}

#[test]
fn native_ownership_primitives_release_composite_allocations() {
    let exe = temp_artifact("ownership_primitives.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("ownership_primitives.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "ownership compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run ownership primitive binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "ownership binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "3\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "explicit clone/drop should release the list and its backing storage: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ownership_automatically_releases_aliases_reassignments_and_returns() {
    let exe = temp_artifact("ownership-auto.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("ownership_auto.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "ownership auto compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run automatic ownership binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "ownership auto binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "3\n1\n1\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "automatic ownership should release aliases, replaced values and returned values: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ownership_releases_loop_and_branch_locals() {
    let exe = temp_artifact("ownership-loops.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("ownership_loops.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "ownership loop compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run loop ownership binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "ownership loop binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "3\n1\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "loop and branch locals should be released per iteration: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ownership_releases_ast_loop_locals() {
    let exe = temp_artifact("ownership-loops-ast.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("ownership_loops_ast.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "AST ownership loop compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run AST loop ownership binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "AST ownership loop binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "2\nNone\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "AST loop locals should be released per iteration: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_threads_use_os_thread_and_blocking_channel_runtime() {
    let exe = temp_artifact("native-threads.exe");
    let compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &exe,
        &example_path("native_threads.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native thread compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native thread binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native thread binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "7\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native thread runtime should release task, environment and channel allocations: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_threads_scope_drain_releases_nested_task_handles() {
    let exe = temp_artifact("native-scope-ownership.exe");
    let compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &exe,
        &example_path("concurrency_scheduler.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native scope compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native scope binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native scope binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    let output_lines: Vec<_> = String::from_utf8_lossy(&native.stdout)
        .replace("\r\n", "\n")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        output_lines.len(),
        6,
        "unexpected task output: {output_lines:?}"
    );
    let mut initial_lines = output_lines[..2].to_vec();
    initial_lines.sort();
    assert_eq!(initial_lines, vec!["main", "task"]);
    assert_eq!(output_lines.get(2).map(String::as_str), Some("42"));
    assert_eq!(output_lines.last().map(String::as_str), Some("7"));
    let mut concurrent_lines = output_lines[3..output_lines.len() - 1].to_vec();
    concurrent_lines.sort();
    assert_eq!(concurrent_lines, vec!["scope-body", "scope-task"]);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "nested spawn_scope task handles should be released: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn compiler_lowers_hir_to_verified_cfg_ir() {
    let out = run(&["--ir", &example_path("native_fibonacci.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert!(source.contains("ir fn"));
    assert!(source.contains("bb0:"));
    assert!(
        source.contains("br %"),
        "the loop must become an explicit branch: {source}"
    );
    assert!(
        source.contains("ret"),
        "the IR must terminate functions: {source}"
    );
    assert!(source.contains("ir functions:"));
    assert!(
        source.contains("ir violations: 0"),
        "IR verifier reported a problem: {source}"
    );
}

#[test]
fn compiler_lowers_match_and_try_to_explicit_ir_control_flow() {
    let match_ir = run(&["--ir", &example_path("native_enums.ostrin")]);
    assert!(match_ir.status.success(), "stderr: {}", stderr(&match_ir));
    let match_source = stdout(&match_ir);
    assert!(match_source.contains("pattern_test"));
    assert!(match_source.contains("pattern_bind"));
    assert!(match_source.contains("phi"));
    assert!(
        !match_source.contains("opaque match"),
        "match was left opaque: {match_source}"
    );

    let try_ir = run(&["--ir", &example_path("native_result.ostrin")]);
    assert!(try_ir.status.success(), "stderr: {}", stderr(&try_ir));
    let try_source = stdout(&try_ir);
    assert!(try_source.contains("try_check"));
    assert!(try_source.contains("try_value"));
    assert!(try_source.contains("try_error"));
    assert!(
        !try_source.contains("opaque try"),
        "try was left opaque: {try_source}"
    );
}

#[test]
fn compiler_lowers_concurrency_operations_to_explicit_ir() {
    let out = run(&["--ir", &example_path("native_concurrency.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert!(source.contains("channel("));
    assert!(source.contains("channel_send"));
    assert!(source.contains("channel_receive"));
    assert!(source.contains("channel_close"));
    assert!(source.contains("spawn"));
    assert!(source.contains("task_join"));
    assert!(source.contains("region_ret"));
    assert!(
        !source.contains("opaque concurrency"),
        "concurrency remained opaque: {source}"
    );
}

#[test]
fn compiler_reports_conservative_ownership_facts() {
    let out = run(&["--ownership-report", &example_path("native_records.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert!(source.contains("ownership managed-values:"));
    assert!(source.contains("ownership last-use-candidates:"));
    assert!(
        source.contains("Point"),
        "record values should be classified as managed: {source}"
    );
    assert!(
        source.contains("candidate=true"),
        "straight-line record uses should be reported: {source}"
    );
}

#[test]
fn compiler_inserts_only_conservative_linear_releases() {
    let out = run(&["--ownership-ir", &example_path("ownership_linear.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert!(
        source.contains("release %"),
        "the channel transfer should have a release marker: {source}"
    );
    assert!(
        source.contains("ownership-ir inserted-releases: 2"),
        "unexpected lowering summary: {source}"
    );
}

#[test]
fn compiler_marks_reference_aliases_with_retains() {
    let out = run(&["--ownership-ir", &example_path("native_records.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert!(
        source.contains("retain %"),
        "managed aggregate aliases need retain markers: {source}"
    );
    assert!(
        source.contains("ownership-ir inserted-retains:"),
        "missing retain summary: {source}"
    );
}

#[test]
fn compiler_reports_static_channel_move_violations() {
    let out = run(&[
        "--ownership-check",
        &example_path("moved_after_send.ostrin"),
    ]);
    assert!(
        !out.status.success(),
        "use-after-send must be rejected by the ownership check"
    );
    let source = format!("{}{}", stdout(&out), stderr(&out));
    assert!(
        source.contains("OSTRIN-E1101"),
        "missing static E1101: {source}"
    );
    assert!(
        source.contains("sent at") && source.contains("then used at"),
        "missing move locations: {source}"
    );
}

#[test]
fn native_backend_emits_centralized_memory_cleanup() {
    let out = run(&["--emit-c", &example_path("native_hir_collections.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert!(source.contains("typedef struct OstrinAllocation"));
    assert!(source.contains("static void* ostrin_alloc(size_t size)"));
    assert!(source.contains("static void* ostrin_realloc(void* old_ptr, size_t size)"));
    assert!(source.contains("static void ostrin_free(void* ptr)"));
    assert!(source.contains("atexit(ostrin_mem_cleanup);"));
    assert!(
        source.contains("ostrin_realloc("),
        "collection growth must use the tracked allocator"
    );
}

#[test]
fn advanced_compiles_natively_once_it_has_a_main() {
    // `advanced.ostrin` is a syntax showcase without a `main`.
    let mut source = std::fs::read_to_string(example_path("advanced.ostrin")).unwrap();
    source.push_str("\nfn main() -> Void {\n    print(1)\n}\n");
    let (interpreted, native) = run_both("advanced_main", &source);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&native).trim(), "1");
}

#[test]
fn moved_after_send_is_rejected_statically_in_both_entry_points() {
    // E1101 is now a compiler diagnostic shared by the interpreter and native
    // entry points. No backend should be generated for a use-after-send.
    let file = example_path("moved_after_send.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(!interpreted.status.success());
    let interpreted_error = format!("{}{}", stdout(&interpreted), stderr(&interpreted));
    assert!(
        interpreted_error.contains("OSTRIN-E1101"),
        "missing E1101: {interpreted_error}"
    );
    assert!(
        interpreted_error.contains("used after channel send"),
        "unexpected diagnostic: {interpreted_error}"
    );

    let exe = temp_artifact("moved.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    assert!(
        !compile.status.success(),
        "native compilation must stop at E1101"
    );
    assert!(
        stderr(&compile).contains("OSTRIN-E1101"),
        "missing native E1101: {}",
        stderr(&compile)
    );
    let _ = fs::remove_file(&exe);
}

#[test]
fn immutable_records_can_be_shared_through_channels() {
    let interpreted = run(&["--run", &example_path("immutable_record_channel.ostrin")]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).trim(), "1");

    let exe = temp_artifact("immutable-record.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("immutable_record_channel.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&native.stdout).trim(), "1");
}

#[test]
fn released_moved_records_do_not_poison_reused_allocation_addresses() {
    let file = temp_source(
        "e1101-released-record-reuse.ostrin",
        r#"
record Buffer {
    mut value: Int
}

fn retire_sent_record() -> Void {
    ch = channel<Buffer>()
    payload = Buffer { value: -1 }
    ch.send(payload)
    ch.receive()
    ch.close()
}

fn churn(seed: Int) -> Int {
    mut total = 0
    for index in 0 until 2048 {
        retire_sent_record()
        fresh = Buffer { value: seed + index }
        total = total + fresh.value
    }
    total
}

fn main() -> Void {
    first = spawn { churn(0) }
    second = spawn { churn(1) }
    print(first.join() + second.join())
}
"#,
    );
    let interpreted = run(&["--run", &file]);
    let exe = temp_artifact("e1101-released-record-reuse.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    let threaded_exe = temp_artifact("e1101-released-record-reuse-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    let _ = fs::remove_file(&file);

    assert!(
        interpreted.status.success(),
        "a freed record address was treated as moved by the interpreter: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).trim(), "4194304");
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native compilation failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native allocation-reuse test");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&native.stdout).trim(), "4194304");
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native move tracking retained released records: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    if skip_if_no_c_compiler(&threaded_compile) {
        return;
    }
    assert!(
        threaded_compile.status.success(),
        "native-thread compilation failed: {}",
        stderr(&threaded_compile)
    );
    let threaded = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread allocation-reuse test");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded.status.success(),
        "native-thread run failed: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&threaded.stdout).trim(), "4194304");
    assert!(
        String::from_utf8_lossy(&threaded.stderr).contains("live_allocations=0"),
        "threaded move tracking retained released records: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
}

#[test]
fn channel_receiver_can_use_transferred_mutable_record() {
    let file = temp_source(
        "e1101-channel-record-transfer.ostrin",
        r#"
record Buffer {
    mut value: Int
}

fn main() -> Void {
    ch = channel<Buffer>()
    payload = Buffer { value: 7 }
    ch.send(payload)
    received = ch.receive()
    ch.close()
    match received {
        Some(buffer) => print(buffer.value),
        None => print(-1)
    }
}
"#,
    );
    let interpreted = run(&["--run", &file]);
    let exe = temp_artifact("e1101-channel-record-transfer.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    let threaded_exe = temp_artifact("e1101-channel-record-transfer-threads.exe");
    let threaded_compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args([
            "--compile",
            "--native-threads",
            "--leak-check",
            "--out",
            &threaded_exe,
            &file,
        ])
        .env("OSTRIN_NO_IR_CODEGEN", "1")
        .env("OSTRIN_NO_HIR_CODEGEN", "1")
        .output()
        .expect("compile transfer test through the AST backend");
    let _ = fs::remove_file(&file);

    assert!(
        interpreted.status.success(),
        "interpreter rejected use by the receiving binding: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).trim(), "7");
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native compilation failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native transfer test");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&native.stdout).trim(), "7");
    assert!(String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"));

    if skip_if_no_c_compiler(&threaded_compile) {
        return;
    }
    assert!(
        threaded_compile.status.success(),
        "native-thread compilation failed: {}",
        stderr(&threaded_compile)
    );
    let threaded = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread transfer test");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded.status.success(),
        "native-thread run failed: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&threaded.stdout).trim(), "7");
    assert!(
        String::from_utf8_lossy(&threaded.stderr).contains("live_allocations=0"),
        "AST native-thread transfer left allocations live: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );

    let invalid_file = temp_source(
        "e1101-channel-stale-alias.ostrin",
        r#"
record Buffer {
    mut value: Int
}

fn main() -> Void {
    ch = channel<Buffer>()
    payload = Buffer { value: 7 }
    stale_alias = payload
    ch.send(payload)
    received = ch.receive()
    ch.close()
    print(stale_alias.value)
}
"#,
    );
    let invalid = run(&["--run", &invalid_file]);
    let _ = fs::remove_file(&invalid_file);
    assert!(
        !invalid.status.success(),
        "receiving the value must not restore the sender's stale alias"
    );
    assert!(
        stderr(&invalid).contains("OSTRIN-E1101"),
        "stale sender alias was not rejected by static ownership checking: {}",
        stderr(&invalid)
    );
}

#[test]
fn native_backend_compiles_and_runs_records() {
    // Nested, heap-allocated records with a `mut` field mutated through its
    // binding, a record passed by identity into another function, and a
    // record literal nesting another record literal as one of its fields.
    let exe = temp_artifact("records.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("native_records.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );

    let run_output = Command::new(&exe)
        .output()
        .unwrap_or_else(|e| panic!("failed to run compiled binary '{exe}': {e}"));
    let _ = fs::remove_file(&exe);
    assert!(
        run_output.status.success(),
        "compiled binary exited unsuccessfully"
    );
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "11\n2\n13\n",
        "native binary should match the interpreter's output for the same program"
    );
}

#[test]
fn native_backend_compiles_and_runs_record_methods() {
    // Static (compile-time-resolved) method dispatch: `Counter.increment`
    // mutates through a `mut self` receiver shared via the record's
    // pointer identity, and `Point.manhattan_distance` calls a plain
    // top-level function from inside a method body.
    let exe = temp_artifact("methods.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("native_methods.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );

    let run_output = Command::new(&exe)
        .output()
        .unwrap_or_else(|e| panic!("failed to run compiled binary '{exe}': {e}"));
    let _ = fs::remove_file(&exe);
    assert!(
        run_output.status.success(),
        "compiled binary exited unsuccessfully"
    );
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "7\n7\n",
        "native binary should match the interpreter's output for the same program"
    );
}

#[test]
fn native_backend_compiles_and_runs_enums_and_match() {
    // A named-field variant (`Circle(radius: Int)`, constructed with a
    // named argument), a positional-field variant (`Rectangle(Int, Int)`,
    // whose fields the pattern `Rectangle(width, height)` must resolve by
    // position, not name), a unit variant, and matches over a plain Int and
    // scalar enum payloads. All four functions now use the typed IR/C path,
    // including the plain Int match and enum literal/range predicates.
    let exe = temp_artifact("enums.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("native_enums.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let report = run(&["--native-type-report", &example_path("native_enums.ostrin")]);
    assert!(
        report.status.success(),
        "native enum type report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report).contains("native-source: examples/native_enums.ostrin ir=4 hir=0 ast=0"),
        "plain enum functions did not stay on the IR/C path: {}",
        stdout(&report)
    );

    let wasi = run(&[
        "--emit-c",
        "--target",
        "wasm32-wasi",
        &example_path("native_enums.ostrin"),
    ]);
    assert!(
        wasi.status.success(),
        "WASI scalar enum pattern emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains(".data.Number.f0) == INT64_C(0)")
            && wasi_source.contains(".data.Number.f0) >= INT64_C(1)")
            && wasi_source.contains(".data.Flag.f0) == true")
            && !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "WASI scalar enum predicates were not emitted from IR: {wasi_source}"
    );

    let run_output = Command::new(&exe)
        .output()
        .unwrap_or_else(|e| panic!("failed to run compiled binary '{exe}': {e}"));
    let _ = fs::remove_file(&exe);
    assert!(
        run_output.status.success(),
        "compiled binary exited unsuccessfully"
    );
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "27\n20\n0\nzero\nsmall\nnegative\nlarge\nzero token\nsmall token\n9\nyes token\nno token\ndone token\n",
        "native binary should match the interpreter's output for the same program"
    );
    assert!(
        String::from_utf8_lossy(&run_output.stderr).contains("live_allocations=0"),
        "scalar enum patterns leaked native allocations: {}",
        String::from_utf8_lossy(&run_output.stderr)
    );
}

#[test]
fn native_backend_compiles_and_runs_exhaustive_enum_match() {
    let file = example_path("match_exhaustive.ostrin");
    let exe = temp_artifact("match-exhaustive-enums.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "enum match compile failed: {}",
        stderr(&compile)
    );
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "enum match type report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report)
            .contains("native-source: examples/match_exhaustive.ostrin ir=2 hir=0 ast=0"),
        "exhaustive enum match did not stay on IR/C: {}",
        stdout(&report)
    );
    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI enum match emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("struct TrafficLight")
            && wasi_source.contains("(__ir_v0).tag == 0")
            && wasi_source.contains(".tag = 2"),
        "WASI enum match emission omitted tagged-union IR: {wasi_source}"
    );
    assert!(!wasi_source.contains("#define OSTRIN_NATIVE_THREADS"));
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native exhaustive enum match");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native exhaustive enum match failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "red\nyellow\ngreen\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "enum match leaked native allocations: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_enum_fixed_width_payloads_preserve_parity() {
    // The enum payload slice is deliberately limited to fixed-width scalar
    // values here. Literal/range patterns, managed payloads, generic enums
    // and nested patterns remain on their existing paths.
    let file = example_path("sized_ints_contexts.ostrin");
    let expected = "-128\n-1\n15\n215\n42\n7\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        expected,
        "interpreter output"
    );

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/sized_ints_contexts.ostrin ir=3 hir=0 ast=0"),
        "fixed-width enum functions did not stay on IR/C: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI fixed-width enum emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "WASI fixed-width enum emission unexpectedly enabled native threads"
    );
    for marker in [
        "struct Sample",
        "uint8_t f0",
        "int16_t f0",
        "(__ir_v0).data.Reading.f0",
        "(__ir_v0).data.Pair.f0",
    ] {
        assert!(
            wasi_source.contains(marker),
            "WASI C omitted fixed-width enum IR marker '{marker}'"
        );
    }

    let exe = temp_artifact("native-ir-enum-fixed-width.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "fixed-width enum native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run fixed-width enum binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "fixed-width enum native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected,
        "native output"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "fixed-width enum IR path leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_managed_enum_payload_fallback_preserves_ownership() {
    // Managed enum payload ownership is type-directed by the active tag. This
    // graph now uses IR for enum construction, aliases, list storage/removal,
    // matching, and destruction.
    let file = temp_source(
        "native-managed-enum-payload.ostrin",
        "enum Message {\n    Text(String)\n    Empty\n}\n\nfn make(flag: Bool) -> Message {\n    if flag { Text(\"first\" + \" message\") } else { Text(\"second\" + \" message\") }\n}\n\nfn show(message: Message) -> Void {\n    match message {\n        Text(text) => print(text),\n        Empty => print(\"empty\"),\n    }\n}\n\nfn main() -> Void {\n    alias = make(true)\n    show(make(false))\n    mut messages: List<Message> = []\n    messages.push(alias)\n    messages.push(alias)\n    messages.push(make(false))\n    removed = messages.remove_at(0)\n    drop(messages)\n    replacement = \"other\" + \" message\"\n    show(removed)\n    show(alias)\n    print(replacement)\n}\n",
    );
    let expected = "second message\nfirst message\nfirst message\nother message\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.lines().any(|line| line == "ir-generated: 3")
            && report_text.lines().any(|line| line == "hir-generated: 0")
            && report_text.lines().any(|line| line == "ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "managed enum ownership graph should lower through IR without divergence: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI fallback emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_retain_enum_Message(Message value)")
            && wasi_source.contains("ostrin_retain_enum_Message(value)")
            && wasi_source.contains("ostrin_drop_enum_Message(Message value)")
            && wasi_source.contains("ostrin_release((void*)(value.data.Text.f0))"),
        "WASI output omitted managed enum retain/release dispatch"
    );

    let exe = temp_artifact("native-managed-enum-payload.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native fallback compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run managed enum fallback binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native fallback failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed enum fallback leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_managed_enum_record_field_retains_payload() {
    let file = temp_source(
        "native-managed-enum-record-field.ostrin",
        "enum Message {\n    Text(String)\n    Empty\n}\nrecord Envelope {\n    mut message: Message\n}\nfn make(flag: Bool) -> Message {\n    if flag { Text(\"field\" + \" payload\") } else { Text(\"replacement\" + \" payload\") }\n}\nfn inspect(message: Message) -> Void {\n    match message {\n        Text(text) => print(text),\n        Empty => print(\"empty\"),\n    }\n}\nfn main() -> Void {\n    original = make(true)\n    replacement = make(false)\n    mut envelope = Envelope { message: original }\n    envelope.message = replacement\n    inspect(envelope.message)\n    drop(envelope)\n    inspect(original)\n    inspect(replacement)\n}\n",
    );
    let expected = "replacement payload\nfield payload\nreplacement payload\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 0") && report_text.contains("divergences: 0"),
        "managed enum field crossed the IR ownership boundary or diverged: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_retain_enum_Message")
            && wasi_source.contains("ostrin_drop_enum_Message")
            && wasi_source.contains("ostrin_drop_Envelope"),
        "WASI C omitted enum field ownership helpers"
    );

    let exe = temp_artifact("native-managed-enum-record-field.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run managed enum record field binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed enum field leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_managed_enum_loop_escapes_preserve_payloads() {
    let file = temp_source(
        "native-managed-enum-loop.ostrin",
        "enum Message {\n    Text(String)\n    Empty\n}\nfn make(flag: Bool) -> Message {\n    if flag { Text(\"first\" + \" message\") } else { Text(\"second\" + \" message\") }\n}\nfn show(message: Message) -> Void {\n    match message {\n        Text(text) => print(text),\n        Empty => print(\"empty\"),\n    }\n}\nfn main() -> Void {\n    mut messages: List<Message> = []\n    mut i = 0\n    while i < 64 {\n        messages.push(make(i < 32))\n        i = i + 1\n    }\n    for message in messages {\n        show(message)\n    }\n    drop(messages)\n}\n",
    );
    let expected = format!(
        "{}{}",
        "first message\n".repeat(32),
        "second message\n".repeat(32)
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 0") && report_text.contains("divergences: 0"),
        "managed enum loop escaped the verified HIR boundary or diverged: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_retain_enum_Message")
            && wasi_source.contains("ostrin_drop_enum_Message"),
        "WASI output omitted enum ownership dispatch for loop storage"
    );

    let exe = temp_artifact("native-managed-enum-loop.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run managed enum loop binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed enum loop leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_managed_enum_result_error_and_early_return_preserve_payloads() {
    let file = temp_source(
        "native-managed-enum-result-error.ostrin",
        include_str!("fixtures/managed_enum_result_error.ostrin"),
    );
    let expected = "ok payload\nno payload\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.lines().any(|line| line == "ir-generated: 1")
            && report_text.lines().any(|line| line == "hir-generated: 3")
            && report_text.lines().any(|line| line == "ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "managed enum Result should preserve mixed IR/HIR ownership without divergence: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_retain_enum_Message")
            && wasi_source.contains("ostrin_drop_enum_Message"),
        "WASI output omitted enum ownership dispatch for Result branches"
    );

    let exe = temp_artifact("native-managed-enum-result-error.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run managed enum Result binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed enum Result leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_managed_enum_phi_owns_the_selected_payload() {
    let file = temp_source(
        "native-managed-enum-phi.ostrin",
        include_str!("fixtures/managed_enum_phi.ostrin"),
    );
    let expected = "first payload\nsecond payload\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR lowering failed: {}", stderr(&ir));
    assert!(
        stdout(&ir).contains("phi"),
        "managed enum branch join did not produce an IR Phi: {}",
        stdout(&ir)
    );

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report)
            .lines()
            .any(|line| line == "ir-generated: 3")
            && stdout(&report).contains("divergences: 0"),
        "managed enum Phi should use the IR path without divergence: {}",
        stdout(&report)
    );

    let exe = temp_artifact("native-managed-enum-phi.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run managed enum Phi binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed enum Phi leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_managed_enum_loop_phi_releases_replaced_payloads() {
    let file = temp_source(
        "native-managed-enum-loop-phi.ostrin",
        include_str!("fixtures/managed_enum_loop_phi.ostrin"),
    );
    let expected = "first payload\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR lowering failed: {}", stderr(&ir));
    let ir_text = stdout(&ir);
    assert!(
        ir_text.contains("%4 = phi [bb0, %1] [bb2, %11]"),
        "managed enum loop did not produce a loop-carried Phi: {ir_text}"
    );

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report)
            .lines()
            .any(|line| line == "ir-generated: 3")
            && stdout(&report).contains("divergences: 0"),
        "managed enum loop Phi should use IR without divergence: {}",
        stdout(&report)
    );

    let exe = temp_artifact("native-managed-enum-loop-phi.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run managed enum loop Phi binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed enum loop Phi leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_managed_enum_closure_capture_owns_payload() {
    let file = temp_source(
        "native-managed-enum-closure-capture.ostrin",
        include_str!("fixtures/managed_enum_closure_capture.ostrin"),
    );
    let expected = "closure payload\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report)
            .lines()
            .any(|line| line == "ir-generated: 2")
            && stdout(&report).contains("divergences: 0"),
        "managed enum closure capture should use IR without divergence: {}",
        stdout(&report)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_retain_enum_Message")
            && wasi_source.contains("ostrin_drop_enum_Message"),
        "WASI C omitted ownership helpers for the closure environment"
    );

    let exe = temp_artifact("native-managed-enum-closure-capture.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run managed enum closure capture binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed enum closure capture leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_managed_enum_task_capture_owns_payload() {
    let file = temp_source(
        "native-managed-enum-task-capture.ostrin",
        include_str!("fixtures/managed_enum_task_capture.ostrin"),
    );
    let expected = "task payload\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report)
            .lines()
            .any(|line| line == "ir-generated: 2")
            && stdout(&report).contains("divergences: 0"),
        "managed enum task capture should use IR without divergence: {}",
        stdout(&report)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_retain_enum_Message")
            && wasi_source.contains("ostrin_drop_enum_Message")
            && wasi_source.contains("ostrin_ir_task_env_drop_"),
        "WASI C omitted task environment ownership helpers"
    );

    for (target, flags) in [
        ("native-managed-enum-task.exe", vec!["--compile"]),
        (
            "native-managed-enum-task-threads.exe",
            vec!["--native-threads", "--compile"],
        ),
    ] {
        let exe = temp_artifact(target);
        let mut args = flags;
        args.extend(["--leak-check", "--out", &exe, &file]);
        let compile = run(&args);
        assert!(
            compile.status.success(),
            "native compile for {target} failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .unwrap_or_else(|error| panic!("run {target}: {error}"));
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "native binary {target} failed: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "managed enum task capture leaked in {target}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
    let _ = fs::remove_file(&file);
}

#[test]
fn native_managed_enum_task_cancellation_drops_captured_payload() {
    let file = temp_source(
        "native-managed-enum-task-cancel.ostrin",
        include_str!("fixtures/managed_enum_task_cancel.ostrin"),
    );
    let expected = "true\nfalse\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_retain_enum_Message")
            && wasi_source.contains("ostrin_drop_enum_Message")
            && wasi_source.contains("ostrin_ir_task_env_drop_"),
        "WASI C omitted cancelled task environment ownership helpers"
    );

    for (target, flags) in [
        ("native-managed-enum-task-cancel.exe", vec!["--compile"]),
        (
            "native-managed-enum-task-cancel-threads.exe",
            vec!["--native-threads", "--compile"],
        ),
    ] {
        let exe = temp_artifact(target);
        let mut args = flags;
        args.extend(["--leak-check", "--out", &exe, &file]);
        let compile = run(&args);
        assert!(
            compile.status.success(),
            "native compile for {target} failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .unwrap_or_else(|error| panic!("run {target}: {error}"));
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "native binary {target} failed: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        let actual = String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n");
        if target.contains("threads") {
            assert!(
                actual.lines().count() == 2
                    && actual.lines().all(|line| matches!(line, "true" | "false")),
                "native-thread cancellation returned an invalid result sequence: {actual}"
            );
        } else {
            assert_eq!(actual, expected);
        }
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "cancelled managed enum task leaked in {target}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
    let _ = fs::remove_file(&file);
}

#[test]
fn native_backend_compiles_and_runs_generic_functions() {
    // Monomorphization: `identity<T>` is called with Int, String and a
    // record (Pair), so it must be emitted three times — once per concrete
    // type actually used, never a single generic C function — and `max<T>`
    // exercises a generic function whose body itself isn't trivial (an
    // `if`-expression comparing its own type parameter).
    let exe = temp_artifact("generics.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("native_generics.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );

    let run_output = Command::new(&exe)
        .output()
        .unwrap_or_else(|e| panic!("failed to run compiled binary '{exe}': {e}"));
    let _ = fs::remove_file(&exe);
    assert!(
        run_output.status.success(),
        "compiled binary exited unsuccessfully"
    );
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "42\nhello\n7\n9\n9\n",
        "native binary should match the interpreter's output for the same program"
    );
}

#[test]
fn native_backend_emits_one_c_function_per_concrete_instantiation() {
    // Same source as above, inspected via --emit-c instead of run: there
    // must be exactly one definition per (function, concrete type) pair
    // actually called, reused across repeated calls with the same type
    // rather than duplicated.
    let out = run(&["--emit-c", &example_path("native_generics.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert_eq!(source.matches("identity__Int(int64_t value)").count(), 1);
    assert_eq!(
        source
            .matches("identity__String(const char* value)")
            .count(),
        1
    );
    assert_eq!(source.matches("identity__Pair(Pair* value)").count(), 1);
    assert_eq!(source.matches("max__Int(int64_t a, int64_t b)").count(), 1);
    assert!(
        !source.contains("<T>"),
        "no generic syntax should leak into the generated C: {source}"
    );
}

#[test]
fn native_ir_infers_empty_generic_collection_arguments_from_checker() {
    let source = temp_source(
        "native_empty_generic_argument",
        "fn identity<T>(items: List<T>, value: T) -> T {\n\
         value\n\
         }\n\
         fn main() -> Void {\n\
         print(identity([], 42))\n\
         }\n",
    );

    let report = run(&["--native-type-report", &source]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&source);
        return;
    }
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.lines().any(|line| line == "ir-generated: 2"),
        "generic call should stay in IR after contextualizing its empty list: {report_text}"
    );
    assert!(
        report_text.lines().any(|line| line == "ast-fallback: 0"),
        "empty generic list argument introduced an AST fallback: {report_text}"
    );

    let exe = temp_artifact("native_empty_generic_argument.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &source]);
    let _ = fs::remove_file(&source);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run empty generic argument example");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "42\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "empty generic collection argument leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_backend_compiles_and_runs_dyn_trait() {
    // A standalone `dyn Shape` (no `List`, which the native backend doesn't
    // support at all): a function parameter typed `dyn Shape` boxing two
    // different concrete records at two call sites, an explicitly-typed
    // `dyn Shape` binding, and a second trait method (`scale`) called
    // through the same dyn value — exercising the vtable dispatch itself,
    // not just a single trivial method.
    let exe = temp_artifact("dyn_trait.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("native_dyn_trait.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );

    let run_output = Command::new(&exe)
        .output()
        .unwrap_or_else(|e| panic!("failed to run compiled binary '{exe}': {e}"));
    let _ = fs::remove_file(&exe);
    assert!(
        run_output.status.success(),
        "compiled binary exited unsuccessfully"
    );
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "12\n9\n3\n4\n",
        "native binary should match the interpreter's output for the same program"
    );
    assert!(
        String::from_utf8_lossy(&run_output.stderr).contains("live_allocations=0"),
        "dyn trait ownership leaked: {}",
        String::from_utf8_lossy(&run_output.stderr)
    );
}

#[test]
fn native_dyn_trait_alias_keeps_both_receivers_alive() {
    let file = fixture_path("native_dyn_trait_alias.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), "12\n12\n");

    let exe = temp_artifact("dyn-trait-alias.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run dyn trait alias binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        stdout(&interpreted).replace("\r\n", "\n")
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dyn trait alias leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_dyn_trait_hir_return_and_phi_preserve_ownership() {
    let file = fixture_path("native_dyn_trait_return_phi.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), "12\n12\n");

    let exe = temp_artifact("dyn-trait-return-phi.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run dyn trait return/phi binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "12\n12\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dyn trait return/phi leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_dyn_trait_list_owns_elements_across_argument_return_and_drop() {
    let file = fixture_path("native_dyn_trait_list.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = "12\n9\n3\n48\n48\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("dyn-trait-list.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run dyn trait list binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dyn trait list leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_dyn_trait_record_field_replacement_preserves_pair_ownership() {
    let file = example_path("native_dyn_trait_record_field.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = "12\n12\n9\n9\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("dyn-trait-record-field.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run dyn trait record-field binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dyn trait record-field replacement leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_dyn_trait_generic_record_field_preserves_pair_ownership() {
    let file = example_path("native_dyn_trait_generic_field.ostrin");
    let expected = "first\nfirst\nsecond\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report).contains("ir-generated: 3") && stdout(&report).contains("ast-fallback: 0"),
        "generic dyn field did not lower completely through IR: {}",
        stdout(&report)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_c = stdout(&wasi);
    assert!(
        wasi_c.contains("Speaker__First__vtable")
            && wasi_c.contains("Speaker__Second__vtable")
            && wasi_c.contains("ostrin_drop_Holder__Speaker")
            && wasi_c.contains(".vtable->release"),
        "WASI C omitted generic dyn field dispatch or pair cleanup"
    );

    let exe = temp_artifact("dyn-trait-generic-field.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run dyn trait generic record-field binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "generic dyn record field leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_dyn_trait_option_and_result_wrappers_preserve_pair_ownership() {
    let file = example_path("native_dyn_trait_wrappers.ostrin");
    let expected = "optional\nempty\nresult\nfailure\nnested\nempty\noptional\nempty\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 7"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_c = stdout(&wasi);
    assert!(
        wasi_c.contains("Speaker_Dyn"),
        "dyn pair missing from WASI C"
    );
    assert!(
        wasi_c.contains("Option_Speaker"),
        "Option wrapper missing from WASI C"
    );
    assert!(
        wasi_c.contains("Result_Speaker_String"),
        "Result wrapper missing from WASI C"
    );
    assert!(
        wasi_c.contains("vtable->release"),
        "dyn release hook missing from WASI C"
    );

    let exe = temp_artifact("dyn-trait-option-result.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run dyn Trait wrapper binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dyn Trait wrapper leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_dyn_trait_closure_capture_outlives_the_source_scope() {
    let file = example_path("native_dyn_trait_closure_capture.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = "12\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("dyn-trait-closure-capture.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run dyn trait closure-capture binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dyn trait closure capture leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_dyn_trait_task_capture_preserves_pair_ownership() {
    let file = fixture_path("native_dyn_trait_task_capture.ostrin");
    let expected = "task payload\ntask payload\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report).contains("ir-generated: 2") && stdout(&report).contains("ast-fallback: 0"),
        "dyn task capture did not lower through IR: {}",
        stdout(&report)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Message__Speaker__retain")
            && wasi_source.contains("Message__Speaker__release")
            && wasi_source.contains("ostrin_ir_task_env_drop_"),
        "WASI C omitted the dyn payload task ownership hooks"
    );

    for (target, flags) in [
        ("native-dyn-trait-task.exe", vec!["--compile"]),
        (
            "native-dyn-trait-task-threads.exe",
            vec!["--native-threads", "--compile"],
        ),
    ] {
        let exe = temp_artifact(target);
        let mut args = flags;
        args.extend(["--leak-check", "--out", &exe, &file]);
        let compile = run(&args);
        assert!(
            compile.status.success(),
            "native compile for {target} failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .unwrap_or_else(|error| panic!("run {target}: {error}"));
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "native binary {target} failed: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "dyn task capture leaked in {target}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
}

#[test]
fn native_dyn_trait_task_cancellation_releases_captured_pair() {
    let file = fixture_path("native_dyn_trait_task_cancel.ostrin");
    let expected = "true\nfalse\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Message__Speaker__release")
            && wasi_source.contains("ostrin_ir_task_env_drop_"),
        "WASI C omitted dyn cancellation cleanup hooks"
    );

    for (target, flags) in [
        ("native-dyn-trait-cancel.exe", vec!["--compile"]),
        (
            "native-dyn-trait-cancel-threads.exe",
            vec!["--native-threads", "--compile"],
        ),
    ] {
        let exe = temp_artifact(target);
        let mut args = flags;
        args.extend(["--leak-check", "--out", &exe, &file]);
        let compile = run(&args);
        assert!(
            compile.status.success(),
            "native compile for {target} failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .unwrap_or_else(|error| panic!("run {target}: {error}"));
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "native binary {target} failed: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        let actual = String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n");
        if target.contains("threads") {
            assert!(
                actual.lines().count() == 2
                    && actual.lines().all(|line| matches!(line, "true" | "false")),
                "native-thread cancellation returned invalid results: {actual}"
            );
        } else {
            assert_eq!(actual, expected);
        }
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "dyn payload leaked after cancellation in {target}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
}

#[test]
fn native_backend_dedups_vtables_across_repeated_boxing() {
    // `Circle` is boxed into `dyn Shape` twice in native_dyn_trait.ostrin
    // (once via describe(), once via the explicit `boxed: dyn Shape =`
    // binding); its vtable must be emitted exactly once, not duplicated
    // (which would be a C "redefinition" compile error, not just wasteful).
    let out = run(&["--emit-c", &example_path("native_dyn_trait.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    assert_eq!(
        source.matches("Shape__Circle__vtable = {").count(),
        1,
        "Circle's vtable should be emitted once: {source}"
    );
    assert_eq!(
        source.matches("Shape__Square__vtable = {").count(),
        1,
        "Square's vtable should be emitted once: {source}"
    );
    assert!(
        source.contains(".retain = Shape__Circle__retain")
            && source.contains(".release = Shape__Circle__release")
            && source.contains(".retain = Shape__Square__retain")
            && source.contains(".release = Shape__Square__release"),
        "dyn Shape vtables must carry lifecycle hooks: {source}"
    );
}

#[test]
fn native_backend_compiles_and_runs_lists() {
    // Three distinct monomorphized List instantiations in one program
    // (List<Int>, List<Point> and List<String>): literals, `.length()`,
    // `.push()`, indexing, `.remove_at()`, `for x in list`, and a plain
    // function taking `List<Int>` as a parameter (register_list_types'
    // reason to exist: nothing else in that function's own body
    // constructs a list, so its signature is the only thing that would
    // ever discover List_Int without it).
    let exe = temp_artifact("lists.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("native_lists.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );

    let run_output = Command::new(&exe)
        .output()
        .unwrap_or_else(|e| panic!("failed to run compiled binary '{exe}': {e}"));
    let _ = fs::remove_file(&exe);
    assert!(
        run_output.status.success(),
        "compiled binary exited unsuccessfully"
    );
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "4\n5\n1\n5\n15\n1\n4\n14\n3\n7\na\nb\nc\n",
        "native binary should match the interpreter's output for the same program"
    );
}

#[test]
fn native_backend_compiles_and_runs_list_combinators_with_captures() {
    // map/filter/fold/any/all with lambdas that capture an enclosing local
    // (`offset`), including a `map` that changes the element type.
    let exe = temp_artifact("closures.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("native_closures.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let report = run(&[
        "--native-type-report",
        &example_path("native_closures.ostrin"),
    ]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1") && report_text.contains("ast-fallback: 0"),
        "list combinators did not stay on the IR path: {report_text}"
    );
    let run_output = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "11\n12\n13\n14\n15\n16\n3\n210\ntrue\nfalse\nn!\nn!\nn!\nn!\nn!\nn!\n"
    );
}

#[test]
fn native_ir_emitter_handles_nested_csv_lists_and_ownership() {
    let file = example_path("csv_parse.ostrin");
    let expected = "2\n3\na|b|c\n3\n1|2|3\n3\n2\nnombre|nota\n2\nPerez, Ana|9.5\n2\ndijo \"hola\"|7\n1\n3\nx|linea1\nlinea2|z\n2\n3\n||\n1\n\n0\ncabecera: invalid digit found in string\n3\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed for csv_parse.ostrin: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed for csv_parse.ostrin: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 2")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "nested CSV lists did not stay on the IR path: {report_text}"
    );

    let exe = temp_artifact("native_ir_csv_parse.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native CSV compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native csv_parse binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native CSV run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "nested CSV lists leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_emitter_handles_dataframe_panics_and_array_correlation() {
    let file = example_path("dataframe.ostrin");
    let expected = "5\nciudad,temp,lluvia\ntemp: n=5 mean=16.5 std=5.244044240850758 min=10 max=23.5\nlluvia: n=5 mean=2.1 std=1.7146428199482247 min=0 max=4.5\n2\ntemp: n=2 mean=22.5 std=1 min=21.5 max=23.5\n-0.9675629734578927\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed for dataframe.ostrin: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed for dataframe.ostrin: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 7")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "dataframe did not stay on the verified IR path: {report_text}"
    );

    let exe = temp_artifact("native_ir_dataframe.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native dataframe compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native dataframe binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native dataframe run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dataframe native path leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let panic_file = temp_source(
        "native_ir_panic.ostrin",
        "fn main() -> Void {\n    panic(\"boom\")\n}\n",
    );
    let panic_report = run(&["--native-type-report", &panic_file]);
    assert!(
        panic_report.status.success(),
        "panic report failed: {}",
        stderr(&panic_report)
    );
    assert!(
        stdout(&panic_report).contains("ir-generated: 1")
            && stdout(&panic_report).contains("ast-fallback: 0"),
        "panic builtin did not stay on the IR path: {}",
        stdout(&panic_report)
    );
    let panic_exe = temp_artifact("native_ir_panic.exe");
    let panic_compile = run(&["--compile", "--out", &panic_exe, &panic_file]);
    assert!(
        panic_compile.status.success(),
        "panic native compile failed: {}",
        stderr(&panic_compile)
    );
    let panic_native = Command::new(&panic_exe)
        .output()
        .expect("failed to run native panic binary");
    let _ = fs::remove_file(&panic_exe);
    assert!(
        !panic_native.status.success(),
        "panic binary unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&panic_native.stderr).contains("runtime error: panic: boom"),
        "native panic message changed: {}",
        String::from_utf8_lossy(&panic_native.stderr)
    );
}

#[test]
fn native_backend_compiles_the_original_dyn_trait_example() {
    // The project's own dyn_trait.ostrin: List<dyn Shape>, .fold() with a
    // lambda calling a trait method through the vtable, and Float printing
    // that must match the interpreter digit for digit.
    let exe = temp_artifact("dyn_trait_original.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("dyn_trait.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let run_output = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "12.56636\n9\n3.14159\n24.70795\n"
    );
    assert!(
        String::from_utf8_lossy(&run_output.stderr).contains("live_allocations=0"),
        "original dyn trait example leaked: {}",
        String::from_utf8_lossy(&run_output.stderr)
    );
}

#[test]
fn native_backend_compiles_and_runs_option() {
    // Some/None (a bare `None` typed by return position, `if` arms and call
    // arguments), match on Option, is_some/unwrap/unwrap_or, and List.find.
    let exe = temp_artifact("option.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("native_option.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let run_output = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
        "value\nnothing\ntrue\n3\n-1\n5\ntrue\n6\n"
    );
}

#[test]
fn native_backend_compiles_and_runs_result_and_try() {
    // Result<T, E> with Ok/Err typed from the return position, early return
    // through `try` for both Result and Option, a `catch` error handler that
    // maps the error type, match on Ok/Err, and a call as a `match`
    // scrutinee (which used to be misparsed as a trailing closure).
    for (file, expected) in [
        (
            "native_result.ostrin",
            "ok\nnegative\n10\ntrue\n0\n4\ntrue\n",
        ),
        ("native_result_catch.ostrin", "2\nbad code\n"),
    ] {
        let interpreted = run(&["--run", &example_path(file)]);
        assert!(
            interpreted.status.success(),
            "interpreter failed on {file}: {}",
            stderr(&interpreted)
        );
        assert_eq!(
            stdout(&interpreted).replace("\r\n", "\n"),
            expected,
            "interpreter output for {file}"
        );

        let exe = temp_artifact(&format!("{file}.exe"));
        let compile = run(&["--compile", "--out", &exe, &example_path(file)]);
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(
            compile.status.success(),
            "compile failed for {file}: {}",
            stderr(&compile)
        );
        let run_output = Command::new(&exe).output().unwrap();
        let _ = fs::remove_file(&exe);
        assert_eq!(
            String::from_utf8_lossy(&run_output.stdout).replace("\r\n", "\n"),
            expected,
            "native output for {file}"
        );
    }
}

#[test]
fn native_hir_handles_option_result_core() {
    // The structural Option/Result family now comes from HIR: constructors,
    // match, basic queries, unwrap/unwrap_or, ok/ok_or and propagation with
    // `try`. Result and scalar/String Option combinators with inline lambdas
    // are covered by the native IR tests; non-inline handlers remain fallback
    // paths.
    for (file, minimum_hir_functions) in [
        ("native_option.ostrin", 2usize),
        ("native_hir_option_locals.ostrin", 1usize),
        ("native_result.ostrin", 6usize),
        ("native_result_catch.ostrin", 3usize),
        ("native_ir_result_combinators.ostrin", 9usize),
        ("option_result.ostrin", 1usize),
        ("try_result.ostrin", 5usize),
    ] {
        let report = run(&["--native-type-report", &example_path(file)]);
        if skip_if_no_c_compiler(&report) {
            return;
        }
        assert!(
            report.status.success(),
            "native type report failed for {file}: {}",
            stderr(&report)
        );
        // Functions migrate from HIR to the IR emitter over time; count both.
        let hir_functions: usize = stdout(&report)
            .lines()
            .filter_map(|line| {
                line.strip_prefix("hir-generated: ")
                    .or_else(|| line.strip_prefix("ir-generated: "))
                    .and_then(|n| n.trim().parse::<usize>().ok())
            })
            .sum();
        assert!(hir_functions >= minimum_hir_functions, "{file} generated only {hir_functions} HIR function(s), expected at least {minimum_hir_functions}");
    }
}

#[test]
fn native_hir_handles_scalar_widths() {
    // Float32 and fixed-width integer functions should use the HIR emitter
    // without losing single-precision rounding or checked integer overflow.
    for (file, expected) in [
        (
            "float32.ostrin",
            "0.3\ntrue\n0.30000000000000004\n0.33333334\n16777216\n3\n7\n0.10000000149011612\n25\n[1.5, 2.5]\n-0.1\n1.5\n0.1!\n",
        ),
        (
            "sized_ints.ostrin",
            "255\n145\n200\ntrue\ntrue\n-100\n100\n-120\n18446744073709551615\n300\n1000\n7\n10\n256\n1073741823\n2147483647\n2147483647!\n",
        ),
    ] {
        let path = example_path(file);
        let interpreted = run(&["--run", &path]);
        assert!(interpreted.status.success(), "interpreter failed for {file}: {}", stderr(&interpreted));
        assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected, "interpreter output for {file}");

        let report = run(&["--native-type-report", &path]);
        if skip_if_no_c_compiler(&report) {
            return;
        }
        assert!(report.status.success(), "native type report failed for {file}: {}", stderr(&report));
        let report_text = stdout(&report);
        let hir_functions = report_text
            .lines()
            .find_map(|line| line.strip_prefix("hir-generated: ").and_then(|n| n.trim().parse::<usize>().ok()))
            .unwrap_or(0);
        let ir_functions = report_text
            .lines()
            .find_map(|line| line.strip_prefix("ir-generated: ").and_then(|n| n.trim().parse::<usize>().ok()))
            .unwrap_or(0);
        assert!(hir_functions + ir_functions >= 1, "{file} did not generate any function from HIR/IR");
        if file == "float32.ostrin" {
            let ast_functions = report_text
                .lines()
                .find_map(|line| line.strip_prefix("ast-fallback: ").and_then(|n| n.trim().parse::<usize>().ok()))
                .unwrap_or(0);
            assert_eq!(ast_functions, 0, "Float32 scalar-width example regressed to AST fallback: {report_text}");
        }

        let exe = temp_artifact(&format!("hir_{file}.exe"));
        let compile = run(&["--compile", "--out", &exe, &path]);
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(compile.status.success(), "compile failed for {file}: {}", stderr(&compile));
        let native = Command::new(&exe).output().expect("failed to run scalar HIR binary");
        let _ = fs::remove_file(&exe);
        assert!(native.status.success(), "native run failed for {file}: {}", String::from_utf8_lossy(&native.stderr));
        assert_eq!(String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"), expected, "native output for {file}");
    }
}

#[test]
fn native_ir_emitter_handles_scalar_functions() {
    let file = example_path("int_division.ostrin");
    let expected = "3\n3\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 1,
        "scalar example did not exercise the IR native emitter: {}",
        stdout(&report)
    );

    let exe = temp_artifact("native_ir_scalar.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run IR scalar binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_assert_builtins_preserve_parity() {
    let file = example_path("testing.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ast-fallback: 0"),
        "assert/assert_eq helpers left an AST fallback: {report_text}"
    );
    assert!(
        report_text.contains("ir-generated: 5"),
        "assert/assert_eq helpers did not lower all test functions: {report_text}"
    );

    let exe = temp_artifact("native_ir_assert_builtins.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native assert binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native assert helpers leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn channel_move_analysis_respects_mutually_exclusive_cfg_paths() {
    let file = temp_source(
        "e1101-exclusive-paths.ostrin",
        r#"
record Buffer {
    mut value: Int
}

fn inspect(flag: Bool) -> Void {
    ch = channel<Buffer>()
    mut buffer = Buffer { value: 5 }
    if flag {
        ch.send(buffer)
    } else {
        print(buffer.value)
    }
    ch.close()
}

fn main() -> Void {
    inspect(false)
}
"#,
    );
    let checked = run(&["--ownership-check", &file]);
    let typechecked = run(&["--check", &file]);
    let emitted = run(&["--emit-c", &file]);
    let executed = run(&["--run", &file]);
    let compiled = run(&["--compile", &file]);
    let _ = fs::remove_file(&file);

    assert!(
        checked.status.success(),
        "exclusive paths were reported as a move violation: {}",
        stdout(&checked)
    );
    assert!(
        typechecked.status.success(),
        "--check rejected mutually exclusive paths: {}",
        stderr(&typechecked)
    );
    assert!(
        emitted.status.success(),
        "--emit-c rejected mutually exclusive paths: {}",
        stderr(&emitted)
    );
    assert!(
        executed.status.success(),
        "valid non-sending branch was rejected: {}",
        stderr(&executed)
    );
    assert_eq!(stdout(&executed).trim(), "5");
    if !skip_if_no_c_compiler(&compiled) {
        assert!(
            compiled.status.success(),
            "native compilation rejected exclusive paths: {}",
            stderr(&compiled)
        );
    }
}

#[test]
fn channel_move_analysis_checks_only_the_selected_phi_input() {
    let file = temp_source(
        "e1101-phi-exclusive-paths.ostrin",
        r#"
record Buffer {
    mut value: Int
}

fn choose_buffer(flag: Bool) -> Void {
    ch = channel<Buffer>()
    mut buffer = Buffer { value: 5 }
    mut selected = buffer
    if flag {
        ch.send(buffer)
        selected = Buffer { value: 9 }
    } else {
        selected = buffer
    }
    ch.close()
    print(selected.value)
}

fn main() -> Void {
    choose_buffer(true)
}
"#,
    );
    let checked = run(&["--ownership-check", &file]);
    let typechecked = run(&["--check", &file]);
    let emitted = run(&["--emit-c", &file]);
    let executed = run(&["--run", &file]);
    let _ = fs::remove_file(&file);

    assert!(
        checked.status.success(),
        "a non-selected Phi input was treated as a use: stdout={} stderr={}",
        stdout(&checked),
        stderr(&checked)
    );
    assert!(
        typechecked.status.success(),
        "--check rejected a non-selected Phi input: {}",
        stderr(&typechecked)
    );
    assert!(
        emitted.status.success(),
        "--emit-c rejected a non-selected Phi input: {}",
        stderr(&emitted)
    );
    assert!(
        executed.status.success(),
        "valid path-sensitive Phi was rejected: {}",
        stderr(&executed)
    );
    assert_eq!(stdout(&executed).trim(), "9");
}

#[test]
fn channel_move_analysis_follows_branch_joins_and_loop_backedges() {
    let file = temp_source(
        "e1101-cfg-joins.ostrin",
        r#"
record Buffer {
    mut value: Int
}

fn after_join(flag: Bool) -> Void {
    ch = channel<Buffer>()
    mut buffer = Buffer { value: 5 }
    if flag {
        ch.send(buffer)
    }
    print(buffer.value)
}

fn after_backedge() -> Void {
    ch = channel<Buffer>()
    mut buffer = Buffer { value: 5 }
    while buffer.value > 0 {
        ch.send(buffer)
    }
}

fn phi_after_move(flag: Bool) -> Void {
    ch = channel<Buffer>()
    mut buffer = Buffer { value: 5 }
    mut selected = Buffer { value: 11 }
    if flag {
        ch.send(buffer)
        selected = buffer
    } else {
        selected = Buffer { value: 13 }
    }
    print(selected.value)
}

fn main() -> Void {}
"#,
    );
    let checked = run(&["--ownership-check", &file]);
    let typechecked = run(&["--check", &file]);
    let emitted = run(&["--emit-c", &file]);
    let interpreted = run(&["--run", &file]);
    let compiled = run(&["--compile", &file]);
    let _ = fs::remove_file(&file);
    let report = stdout(&checked);

    assert!(
        !checked.status.success(),
        "a path that uses a moved value was not rejected: {report}"
    );
    assert!(
        report.matches("OSTRIN-E1101").count() >= 4,
        "expected join, loop and moved-phi diagnostics: {report}"
    );
    assert_eq!(
        report.matches("after_join").count(),
        1,
        "expected one post-join use: {report}"
    );
    assert_eq!(
        report.matches("after_backedge").count(),
        2,
        "expected condition and repeated-send uses: {report}"
    );
    assert!(
        report.contains("phi_after_move"),
        "missing moved Phi diagnostic: {report}"
    );
    assert!(
        report.contains("after_join"),
        "missing post-join diagnostic: {report}"
    );
    assert!(
        report.contains("after_backedge"),
        "missing loop-backedge diagnostic: {report}"
    );
    assert!(
        !typechecked.status.success(),
        "--check must reject a possible use after move"
    );
    assert!(
        stderr(&typechecked).contains("OSTRIN-E1101"),
        "missing --check E1101: {}",
        stderr(&typechecked)
    );
    assert!(
        !emitted.status.success(),
        "--emit-c must reject a possible use after move"
    );
    assert!(
        stderr(&emitted).contains("OSTRIN-E1101"),
        "missing --emit-c E1101: {}",
        stderr(&emitted)
    );
    assert!(
        !interpreted.status.success(),
        "interpreter entry point must reject E1101: {}",
        stderr(&interpreted)
    );
    assert!(
        stderr(&interpreted).contains("OSTRIN-E1101"),
        "missing interpreter diagnostic: {}",
        stderr(&interpreted)
    );
    assert!(
        !compiled.status.success(),
        "native entry point must reject E1101 before codegen"
    );
    assert!(
        stderr(&compiled).contains("OSTRIN-E1101"),
        "missing native diagnostic: {}",
        stderr(&compiled)
    );
}

#[test]
fn native_ir_emitter_handles_directional_integer_ranges() {
    let file = example_path("native_ir_ranges.ostrin");
    let expected = "25\n20\n19\n0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert_eq!(
        ir_functions, 5,
        "all range functions should use the IR emitter: {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "range example fell back to HIR: {report_text}"
    );

    let exe = temp_artifact("native_ir_ranges.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run range IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "range IR leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_user_iterator_protocol() {
    let file = example_path("fibonacci.ostrin");
    let expected = "0\n1\n1\n2\n3\n5\n8\n13\n21\n34\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 1,
        "iterator consumer did not use the IR emitter: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "iterator IR emission failed: {}",
        stderr(&emitted)
    );
    assert!(
        stdout(&emitted).contains("Fibonacci__next(__ir_v"),
        "iterator method call missing from IR C: {}",
        stdout(&emitted)
    );

    let exe = temp_artifact("native_ir_user_iterator.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run user iterator IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "user iterator leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_generic_iterator_protocol() {
    let file = example_path("native_generic_iterator.ostrin");
    let expected = "7\n7\n7\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 2"),
        "generic iterator did not use IR: {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "generic iterator fell back to HIR: {report_text}"
    );
    assert!(
        report_text.contains("divergences: 0"),
        "generic iterator diverged: {report_text}"
    );
    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "generic iterator IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("Cursor__Int__next(__ir_v"),
        "generic iterator call missing from IR C: {source}"
    );
    assert!(
        !source.contains("iter_init"),
        "generic iterator used the legacy ABI: {source}"
    );
    let exe = temp_artifact("native_ir_generic_iterator.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run generic iterator IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "generic iterator leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_generic_iterators_with_nested_managed_values() {
    let file = example_path("native_generic_iterator_nested.ostrin");
    let expected = "a|b\na|b\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 2")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "nested generic iterator did not stay on the verified IR path: {report_text}"
    );

    let exe = temp_artifact("native_ir_generic_iterator_nested.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run nested generic iterator binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "nested generic iterator leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_generic_iterator_preserves_explicit_result_payload_type() {
    let file = example_path("native_generic_iterator_result.ostrin");
    let expected = "failure\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 2")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "generic iterator Result payload left the verified IR path: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Cursor__Result_String_String__next")
            && wasi_source.contains("Option_Result_String_String")
            && wasi_source.contains("ostrin_drop_Cursor__Result_String_String")
            && !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "WASI C omitted generic iterator Result ownership helpers: {wasi_source}"
    );

    let exe = temp_artifact("native_ir_generic_iterator_result.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run generic iterator Result binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "generic iterator Result leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_emitter_handles_channel_iterator_protocol() {
    let file = example_path("native_ir_channel_iterator.ostrin");
    let expected = "3\ntrue\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1"),
        "channel iterator did not use the IR emitter: {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "channel iterator fell back to HIR: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "channel IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("Channel_Int_send"),
        "channel send missing from IR C: {source}"
    );
    assert!(
        source.contains("Channel_Int_receive"),
        "channel receive missing from IR C: {source}"
    );
    assert!(
        source.contains("Channel_Int_close"),
        "channel close missing from IR C: {source}"
    );

    let exe = temp_artifact("native_ir_channel_iterator.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run channel iterator IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "channel iterator leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );

    let threaded_exe = temp_artifact("native_ir_channel_iterator_threads.exe");
    let threaded_compile = run(&[
        "--native-threads",
        "--compile",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    if skip_if_no_c_compiler(&threaded_compile) {
        return;
    }
    assert!(
        threaded_compile.status.success(),
        "native-threads compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded = Command::new(&threaded_exe)
        .output()
        .expect("failed to run threaded channel iterator IR binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded.status.success(),
        "threaded native run failed: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert!(
        String::from_utf8_lossy(&threaded.stderr).contains("live_allocations=0"),
        "threaded channel iterator leaked: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&threaded.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_spawn_cfg_scope_and_nested_join() {
    let file = example_path("native_ir_spawn_join.ostrin");
    let expected = "7\n7\ncaptured\ninside task\n21\n6\n8\ncaptured!\n3\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1"),
        "spawn/join did not use the IR emitter: {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "spawn/join fell back to HIR: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "spawn/join IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("ostrin_ir_task_ostrin_main_"),
        "spawn callback missing from IR C: {source}"
    );
    assert!(
        source.contains("OstrinIrTaskEnv_ostrin_main_"),
        "captured task environment missing from IR C: {source}"
    );
    assert!(
        source.contains("ostrin_ir_task_env_drop_ostrin_main_"),
        "captured task drop helper missing from IR C: {source}"
    );
    assert!(
        source.contains("__e->__ir_v16"),
        "spawn CFG did not read its captured branch condition from the environment: {source}"
    );
    assert!(
        source.contains("__ostrin_ir_bb6"),
        "spawn CFG branch target missing from IR C: {source}"
    );
    assert!(
        source.contains("ostrin_scope_begin()"),
        "spawn_scope did not lower to the native scope runtime: {source}"
    );
    assert!(
        source.contains("ostrin_scope_end(__ostrin_ir_scope_0)"),
        "spawn_scope cleanup missing from IR C: {source}"
    );
    assert!(
        source.contains("ostrin_scope_end(__ostrin_ir_scope_1)"),
        "break path did not close its nested scope in IR C: {source}"
    );
    assert!(
        source.matches("ostrin_ir_task_ostrin_main_").count() >= 8,
        "nested native task callbacks missing from IR C: {source}"
    );
    assert!(
        source.contains("Task_Int_join"),
        "task join missing from IR C: {source}"
    );
    assert!(
        source.contains("Task_String_join"),
        "managed task join missing from IR C: {source}"
    );

    let exe = temp_artifact("native_ir_spawn_join.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run spawn/join IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "spawn/join leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );

    let threaded_exe = temp_artifact("native_ir_spawn_join_threads.exe");
    let threaded_compile = run(&[
        "--native-threads",
        "--compile",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    if skip_if_no_c_compiler(&threaded_compile) {
        return;
    }
    assert!(
        threaded_compile.status.success(),
        "native-threads compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded = Command::new(&threaded_exe)
        .output()
        .expect("failed to run threaded spawn/join IR binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded.status.success(),
        "threaded native run failed: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert!(
        String::from_utf8_lossy(&threaded.stderr).contains("live_allocations=0"),
        "threaded spawn/join leaked: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&threaded.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_task_cancel() {
    let file = example_path("native_ir_task_cancel.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "task cancel type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1"),
        "task cancel did not use the IR emitter: {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "task cancel fell back to HIR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter task cancel failed: {}",
        stderr(&interpreted)
    );
    let expected = "true\nfalse\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-task-cancel.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native task cancel compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native task cancel binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native task cancel failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native task cancel leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("native-ir-task-cancel-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread task cancel compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread task cancel binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded.status.success(),
        "native-thread task cancel failed: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    let threaded_stdout = String::from_utf8_lossy(&threaded.stdout).replace("\r\n", "\n");
    assert!(
        threaded_stdout.lines().count() == 2
            && threaded_stdout
                .lines()
                .all(|line| matches!(line, "true" | "false")),
        "native-thread task cancel returned an invalid result sequence: {threaded_stdout}"
    );
    assert!(
        String::from_utf8_lossy(&threaded.stderr).contains("live_allocations=0"),
        "native-thread task cancel leaked: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "task cancel C emission failed: {}",
        stderr(&emitted)
    );
    assert!(
        stdout(&emitted).contains("Task_Int_cancel"),
        "native C did not call the typed cancel helper"
    );
}

#[test]
fn native_ir_task_argument_and_return_preserve_ownership() {
    let file = example_path("native_ir_task_argument_return.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "task argument/return type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 2")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "task argument/return regressed from IR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter task argument/return failed: {}",
        stderr(&interpreted)
    );
    let expected = "7\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-task-argument-return.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native task argument/return compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native task argument/return binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native task argument/return failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native task argument/return leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("native-ir-task-argument-return-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread task argument/return compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread task argument/return binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded.status.success(),
        "native-thread task argument/return failed: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&threaded.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&threaded.stderr).contains("live_allocations=0"),
        "native-thread task argument/return leaked: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
}

#[test]
fn native_ir_task_result_error_preserves_ownership() {
    let file = example_path("native_ir_task_result.ostrin");
    let expected = "value\nfailure\n";
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "task Result type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 2")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "task Result regressed from IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "task Result WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("Task_Result_String_String")
            && stdout(&wasi).contains("Result_String_String")
            && stdout(&wasi).contains("ostrin_release"),
        "task Result WASI ownership helpers missing"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter task Result failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    for (suffix, extra) in [
        ("", Vec::<&str>::new()),
        ("-threads", vec!["--native-threads"]),
    ] {
        let exe = temp_artifact(&format!("native-ir-task-result{suffix}.exe"));
        let mut args = vec!["--compile", "--leak-check", "--out", exe.as_str()];
        args.extend(extra);
        args.push(&file);
        let compiled = run(&args);
        if skip_if_no_c_compiler(&compiled) {
            return;
        }
        assert!(
            compiled.status.success(),
            "task Result compile failed ({suffix}): {}",
            stderr(&compiled)
        );
        let native = Command::new(&exe)
            .output()
            .expect("run native task Result binary");
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "task Result native run failed ({suffix}): {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "task Result leaked ({suffix}): {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
}

#[test]
fn native_ir_task_record_field_preserves_ownership() {
    let file = example_path("native_ir_task_record_field.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "task record-field type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "task record field regressed from IR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter task record field failed: {}",
        stderr(&interpreted)
    );
    let expected = "9\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-task-record-field.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native task record-field compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native task record-field binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native task record field failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native task record field leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_list_record_field_preserves_ownership() {
    let file = example_path("native_ir_list_record_field.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "list record-field type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "list record field regressed from IR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter list record field failed: {}",
        stderr(&interpreted)
    );
    let expected = "a,b,c\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-list-record-field.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native list record-field compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native list record-field binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native list record field failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native list record field leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_list_loop_phi_preserves_ownership() {
    let file = example_path("native_ir_list_loop_phi.ostrin");
    let ownership = run(&["--ownership-ir", &file]);
    assert!(
        ownership.status.success(),
        "list loop Phi ownership lowering failed: {}",
        stderr(&ownership)
    );
    let ownership_source = stdout(&ownership);
    assert!(
        ownership_source.contains("phi") && ownership_source.contains("release %4"),
        "list loop did not expose the carried value and its release: {ownership_source}"
    );

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "list loop Phi type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 2")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "list loop Phi regressed from IR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter list loop Phi failed: {}",
        stderr(&interpreted)
    );
    let expected = "a,0,1,2\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-list-loop-phi.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native list loop Phi compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native list loop Phi binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native list loop Phi failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native list loop Phi leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_list_closure_capture_preserves_ownership() {
    let file = example_path("native_ir_list_closure_capture.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "list closure-capture type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "list closure capture regressed from IR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter list closure capture failed: {}",
        stderr(&interpreted)
    );
    let expected = "a,b\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-list-closure-capture.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native list closure-capture compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native list closure-capture binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native list closure capture failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native list closure capture leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_map_set_branch_preserves_ownership() {
    let file = example_path("native_ir_map_set_branch.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "map/set branch type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 3")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "map/set branch regressed from IR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter map/set branch failed: {}",
        stderr(&interpreted)
    );
    let expected = "1\n2\n1\ntrue\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI map/set branch emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Map_String_Int") && wasi_source.contains("Set_String"),
        "WASI C omitted map/set branch runtime: {wasi_source}"
    );

    let exe = temp_artifact("native-ir-map-set-branch.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native map/set branch compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native map/set branch binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native map/set branch failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native map/set branch leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_map_set_closure_capture_preserves_ownership() {
    let file = example_path("native_ir_map_set_closure_capture.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "map/set closure type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "map/set closure capture regressed from IR: {report_text}"
    );
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter map/set closure capture failed: {}",
        stderr(&interpreted)
    );
    let expected = "4\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    let exe = temp_artifact("native-ir-map-set-closure-capture.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native map/set closure compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native map/set closure binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native map/set closure failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native map/set closure leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}
#[test]
fn native_ir_list_task_capture_preserves_ownership() {
    let file = example_path("native_ir_list_task_capture.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "list task-capture type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "list task capture regressed from IR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter list task capture failed: {}",
        stderr(&interpreted)
    );
    let expected = "a,b\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    for (suffix, extra) in [("", Vec::new()), ("-threads", vec!["--native-threads"])] {
        let exe = temp_artifact(&format!("native-ir-list-task-capture{suffix}.exe"));
        let mut args = vec!["--compile", "--leak-check", "--out", &exe, &file];
        if !extra.is_empty() {
            args.insert(1, "--native-threads");
        }
        let compiled = run(&args);
        if skip_if_no_c_compiler(&compiled) {
            return;
        }
        assert!(
            compiled.status.success(),
            "native list task-capture compile failed: {}",
            stderr(&compiled)
        );
        let native = Command::new(&exe)
            .output()
            .expect("run native list task-capture binary");
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "native list task capture failed: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "native list task capture leaked: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
}

#[test]
fn native_ir_map_set_task_capture_preserves_ownership() {
    let file = example_path("native_ir_map_set_task_capture.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "map/set task type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "map/set task capture regressed from IR: {report_text}"
    );
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter map/set task capture failed: {}",
        stderr(&interpreted)
    );
    let expected = "4\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    for (suffix, extra) in [("", Vec::new()), ("-threads", vec!["--native-threads"])] {
        let exe = temp_artifact(&format!("native-ir-map-set-task-capture{suffix}.exe"));
        let mut args = vec!["--compile", "--leak-check", "--out", &exe, &file];
        if !extra.is_empty() {
            args.insert(1, "--native-threads");
        }
        let compiled = run(&args);
        if skip_if_no_c_compiler(&compiled) {
            return;
        }
        assert!(
            compiled.status.success(),
            "native map/set task compile failed: {}",
            stderr(&compiled)
        );
        let native = Command::new(&exe)
            .output()
            .expect("run native map/set task binary");
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "native map/set task failed: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "native map/set task leaked: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
}
#[test]
fn native_ir_map_record_field_preserves_ownership() {
    let file = example_path("native_ir_map_record_field.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "map record-field type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "map record field regressed from IR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter map record field failed: {}",
        stderr(&interpreted)
    );
    let expected = "5\n2\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-map-record-field.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native map record-field compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native map record-field binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native map record field failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native map record field leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_set_record_field_preserves_ownership() {
    let file = example_path("native_ir_set_record_field.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "set record-field type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "set record field regressed from IR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter set record field failed: {}",
        stderr(&interpreted)
    );
    let expected = "true\n3\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-set-record-field.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native set record-field compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native set record-field binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native set record field failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native set record field leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_emitter_handles_yield_with_task_runtime() {
    let file = example_path("native_ir_yield.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "yield type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1"),
        "yield did not use the IR emitter: {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "yield fell back to HIR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter yield failed: {}",
        stderr(&interpreted)
    );
    let expected = "7\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-yield.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native yield compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native yield binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native yield failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native yield leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("native-ir-yield-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread yield compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread yield binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded.status.success(),
        "native-thread yield failed: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&threaded.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&threaded.stderr).contains("live_allocations=0"),
        "native-thread yield leaked: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );

    let emitted = run(&["--emit-c", "--native-threads", &file]);
    assert!(
        emitted.status.success(),
        "yield C emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(source.contains("ostrin_select_wait()"));
    assert!(source.contains("ostrin_yield()"));
    assert!(source.contains("ostrin_task_checkpoint()"));
}

#[test]
fn native_ir_emitter_handles_select_over_channels() {
    let file = example_path("native_ir_select.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "select type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1"),
        "select did not use the IR emitter: {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "select fell back to HIR: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter select failed: {}",
        stderr(&interpreted)
    );
    let expected = "7\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-select.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native select compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native select binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native select failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native select leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("native-ir-select-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread select compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread select binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded.status.success(),
        "native-thread select failed: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&threaded.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&threaded.stderr).contains("live_allocations=0"),
        "native-thread select leaked: {}",
        String::from_utf8_lossy(&threaded.stderr)
    );

    let emitted = run(&["--emit-c", "--native-threads", &file]);
    assert!(
        emitted.status.success(),
        "select C emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(source.contains("List_Channel_Int_new_from_array"));
    assert!(source.contains("Channel_Int_try_receive"));
    assert!(source.contains("ostrin_task_checkpoint()"));
}

#[test]
fn native_ir_emitter_handles_strings_and_ownership_markers() {
    let file = example_path("native_ir_strings.ostrin");
    let expected = "true\nfalse\nHello, Ostrin\nfallback\nHello, Alias\nalias-fallback\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 6,
        "string example did not use the IR emitter: {}",
        stdout(&report)
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "string IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("ostrin_str_concat(__ir_v"),
        "string concatenation did not come from IR: {source}"
    );
    assert!(
        source.contains("strcmp(__ir_v"),
        "string equality did not come from IR: {source}"
    );
    assert!(
        source.contains("ostrin_release((void*)__ir_v"),
        "IR ownership release marker was not emitted: {source}"
    );
    assert!(
        !source.contains("ostrin_retain((void*)__ir_v"),
        "Phi ownership transfer should not retain the incoming branch value: {source}"
    );

    let exe = temp_artifact("native_ir_strings.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run string IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "string IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_releases_managed_loop_phi_values() {
    let file = example_path("native_ir_managed_loop.ostrin");
    let expected = "startxxx\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let ownership = run(&["--ownership-ir", &file]);
    assert!(
        ownership.status.success(),
        "ownership lowering failed: {}",
        stderr(&ownership)
    );
    let ownership_source = stdout(&ownership);
    assert!(
        ownership_source.contains("phi"),
        "managed loop did not lower through a Phi: {ownership_source}"
    );
    assert!(
        ownership_source
            .lines()
            .filter(|line| line.trim_start().starts_with("release %"))
            .count()
            >= 2,
        "loop-carried String was not released on its backedge: {ownership_source}"
    );

    let exe = temp_artifact("native_ir_managed_loop.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run managed loop binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed loop Phi ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_emitter_handles_lists_and_ownership_markers() {
    let file = example_path("native_ir_lists.ostrin");
    let expected = "4\n4\n5\n4\n4\n0\n2\nA-one|B-two\nA-one\n1\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 4,
        "list example did not use the IR emitter: {}",
        stdout(&report)
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "list IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("List_Int_new_from_array"),
        "list construction did not come from IR: {source}"
    );
    assert!(
        source.contains("List_String_new_from_array"),
        "managed string list construction did not come from IR: {source}"
    );
    assert!(
        source.contains("List_Int_push"),
        "list push did not come from IR: {source}"
    );
    assert!(
        source.contains("List_Int_get"),
        "list indexing did not come from IR: {source}"
    );
    assert!(
        source.contains("List_Int_remove_at"),
        "list removal did not come from IR: {source}"
    );
    assert!(
        source.contains("ostrin_s_join"),
        "managed string list join did not come from IR: {source}"
    );
    assert!(
        source.contains("ostrin_release((void*)__ir_v"),
        "IR list ownership release marker was not emitted: {source}"
    );

    let exe = temp_artifact("native_ir_lists.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run list IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "list IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_scalar_array_parameters_and_indexing() {
    let file = fixture_path("native_ir_array_index.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert_eq!(
        ir_functions, 24,
        "array constructor, parameter, index, binary and method functions did not use the IR emitter: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "array IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("Array_Float_index1"),
        "Float array indexing did not come from IR: {source}"
    );
    assert!(
        source.contains("Array_Int_index1"),
        "Int array indexing did not come from IR: {source}"
    );
    assert!(
        source.contains("Array_Float_from1"),
        "Float array construction did not come from IR: {source}"
    );
    assert!(
        source.contains("Array_Int_from1"),
        "Int array construction did not come from IR: {source}"
    );
    for helper in [
        "Array_Float_sum",
        "Array_Int_mean",
        "Array_Int_sort",
        "Array_Int_reshape",
        "Array_Float_dot",
        "Array_Int_to_float",
        "Array_Bool_any",
        "Array_Int_get",
        "Array_Int_set",
        "Array_Int_from2",
        "Array_Int_from3",
        "Array_Int_binop",
        "Array_Float_scalar",
        "Array_Int_cmp_scalar",
        "Array_Bool_binop",
    ] {
        assert!(
            source.contains(helper),
            "array method {helper} did not come from IR: {source}"
        );
    }

    let exe = temp_artifact("native_ir_arrays.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "array IR compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run array IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "array IR run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "array IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_emitter_handles_numeric_array_builtins() {
    let file = fixture_path("native_ir_numeric_builtins.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.lines().any(|line| line == "ir-generated: 8"),
        "numeric array builtins did not use IR: {report_text}"
    );
    assert!(
        report_text.lines().any(|line| line == "ast-fallback: 0"),
        "numeric array builtins unexpectedly fell back to AST: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "numeric array builtin IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    for marker in [
        "Array_Float_full",
        "Array_Int_full",
        "Array_Int_arange",
        "Array_Float_norm",
        "Array_Float_map",
        "Array_Float_eye",
        "ostrin_dm_sin",
        "ostrin_dm_ln",
        "sqrt(",
    ] {
        assert!(
            source.contains(marker),
            "expected numeric array IR marker '{marker}' in generated C: {source}"
        );
    }

    let exe = temp_artifact("native_ir_numeric_builtins.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "numeric array builtin compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run numeric array builtin binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "numeric array builtin binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "numeric array builtin IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI numeric array builtin emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Array_Int_full") && wasi_source.contains("Array_Int_arange"),
        "WASI C omitted full/arange helpers: {wasi_source}"
    );
    assert!(
        !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "WASI C unexpectedly enabled native threads"
    );
}

#[test]
fn native_ir_math_functions_lower_atan2_and_sized_abs() {
    let file = example_path("math_functions.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "math functions interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "math functions report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text
            .lines()
            .any(|line| line == "native-source: examples/math_functions.ostrin ir=4 hir=0 ast=0"),
        "math functions did not use the IR path for atan2 and sized abs: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "math functions C emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("double ostrin_fn_angle(double y, double x)")
            && source.contains("__ir_v2 = ostrin_dm_atan2(__ir_v0, __ir_v1);")
            && source.contains("float ostrin_fn_angle32(float y, float x)")
            && source.contains("__ir_v2 = ostrin_dm_atan2f(__ir_v0, __ir_v1);")
            && source.contains("__ostrin_ir_abs")
            && source.contains("int8_t __ostrin_ir_abs"),
        "atan2 or sized abs did not use the native IR emitter: {source}"
    );

    let exe = temp_artifact("math-functions-sized-abs.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "math functions native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run math functions native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "math functions native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "math functions native ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "math functions WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("__ostrin_ir_abs")
            && wasi_source.contains("int8_t __ostrin_ir_abs")
            && !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "math functions WASI C omitted sized abs lowering: {wasi_source}"
    );

    let min_file = temp_source(
        "sized-abs-min.ostrin",
        "fn main() -> Void {\n    print(abs(-128i8))\n}\n",
    );
    let min_interpreted = run(&["--run", &min_file]);
    assert!(!min_interpreted.status.success());
    assert!(
        stderr(&min_interpreted).contains("integer overflow: abs(-128) does not fit in Int8"),
        "interpreter did not reject the signed minimum: {}",
        stderr(&min_interpreted)
    );
    let min_exe = temp_artifact("sized-abs-min.exe");
    let min_compile = run(&["--compile", "--out", &min_exe, &min_file]);
    let _ = fs::remove_file(&min_file);
    assert!(
        min_compile.status.success(),
        "minimum sized abs native compile failed: {}",
        stderr(&min_compile)
    );
    let min_native = Command::new(&min_exe)
        .output()
        .expect("run minimum sized abs native binary");
    let _ = fs::remove_file(&min_exe);
    assert!(!min_native.status.success());
    assert!(
        String::from_utf8_lossy(&min_native.stderr).contains("runtime error: integer overflow"),
        "native did not reject the signed minimum: {}",
        String::from_utf8_lossy(&min_native.stderr)
    );
}

#[test]
fn native_ir_detmath_lowers_pow_float32() {
    let file = example_path("detmath.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "detmath interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "detmath report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text
            .lines()
            .any(|line| line == "native-source: examples/detmath.ostrin ir=3 hir=0 ast=0"),
        "detmath did not use the IR path for pow: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "detmath C emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("double ostrin_fn_pow_scalar(double base, double exponent)")
            && source.contains("__ir_v2 = ostrin_dm_pow(__ir_v0, __ir_v1);")
            && source.contains("float ostrin_fn_pow_scalar32(float base, float exponent)")
            && source.contains("__ir_v2 = ostrin_dm_powf(__ir_v0, __ir_v1);"),
        "pow helpers did not use the native IR emitter: {source}"
    );

    let exe = temp_artifact("detmath-pow-float32.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "detmath native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run detmath native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "detmath native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "detmath native ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "detmath WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_dm_pow(")
            && wasi_source.contains("ostrin_dm_powf(")
            && !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "detmath WASI C did not preserve deterministic pow lowering: {wasi_source}"
    );
}

#[test]
fn native_ir_float32_array_scalars_match_interpreter_native_and_wasi() {
    let file = fixture_path("native_ir_float32_array_scalar.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.lines().any(|line| line == "ir-generated: 6"),
        "Float32 array scalar functions did not use IR: {report_text}"
    );
    assert!(
        report_text.lines().any(|line| line == "ast-fallback: 0"),
        "Float32 array scalar functions unexpectedly fell back to AST: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "Float32 array scalar IR emission failed: {}",
        stderr(&emitted)
    );
    assert!(
        stdout(&emitted).contains("Array_Float32_scalar")
            && stdout(&emitted).contains("Array_Float32_show"),
        "native C omitted the Float32 scalar or show helper"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI Float32 array scalar emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Array_Float32_scalar") && wasi_source.contains("Array_Float32_show"),
        "WASI C omitted the Float32 scalar or show helper"
    );
    assert!(
        !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "WASI C unexpectedly enabled native threads"
    );

    let exe = temp_artifact("native_ir_float32_array_scalar.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "Float32 array scalar native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run Float32 array scalar binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Float32 array scalar native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Float32 array scalar IR leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_array_selection_matches_interpreter_native_and_wasi() {
    let file = fixture_path("native_ir_array_selection.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.lines().any(|line| line == "ir-generated: 15"),
        "array selection functions did not use IR: {report_text}"
    );
    assert!(
        report_text.lines().any(|line| line == "ast-fallback: 0"),
        "array selection unexpectedly fell back to AST: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "array selection IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    for marker in [
        "Array_Int_mask",
        "Array_Float_mask",
        "Array_Float32_mask",
        "Array_Bool_mask",
        "Array_Bool_not",
        "Array_Int_slice",
        "Array_Int_where",
        "Array_Float_where",
        "Array_Float32_where",
        "Array_Bool_where",
        "Array_Int_neg",
        "Array_Float_neg",
        "Array_Float32_neg",
    ] {
        assert!(
            source.contains(marker),
            "expected array selection IR marker '{marker}' in generated C: {source}"
        );
    }

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI array selection emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "WASI array selection unexpectedly enabled native threads"
    );
    assert!(
        wasi_source.contains("Array_Int_mask") && wasi_source.contains("Array_Bool_where"),
        "WASI C omitted array selection helpers"
    );

    let exe = temp_artifact("native_ir_array_selection.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "array selection native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run array selection binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "array selection native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "array selection IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_quantity_array_selection_preserves_unit_and_ownership() {
    let file = fixture_path("native_ir_quantity_array_selection.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.lines().any(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|value| value.parse::<usize>().ok())
                .is_some_and(|count| count > 0)
        }),
        "quantity array selection did not use IR: {report_text}"
    );
    assert!(
        report_text.lines().any(|line| line == "ast-fallback: 0"),
        "quantity array selection unexpectedly fell back to AST: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "quantity array selection IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("Array_Float_mask") && source.contains("ostrin_qa_tag"),
        "native C omitted quantity array mask tagging: {source}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI quantity array selection emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Array_Float_mask") && wasi_source.contains("ostrin_qa_tag"),
        "WASI C omitted quantity array mask tagging"
    );

    let exe = temp_artifact("native_ir_quantity_array_selection.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "quantity array selection native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run quantity array selection binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "quantity array selection native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "quantity array selection IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_emitter_checks_float_and_integer_casts() {
    let file = fixture_path("native_ir_numeric_casts.ostrin");
    let expected = "3\n-3\n255\n3\n300\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.lines().any(|line| line == "ir-generated: 1"),
        "numeric casts did not use IR: {report_text}"
    );
    assert!(
        report_text.lines().any(|line| line == "ast-fallback: 0"),
        "numeric casts unexpectedly fell back to AST: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "numeric cast IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    for marker in [
        "value does not fit in the target integer type",
        "__int128 __ostrin_ir_convert",
        "int8_t",
        "uint16_t",
    ] {
        assert!(
            source.contains(marker),
            "expected checked numeric cast marker '{marker}' in generated C"
        );
    }

    let exe = temp_artifact("native_ir_numeric_casts.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "numeric cast compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run numeric cast binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "numeric cast binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "numeric cast IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let overflow_file = fixture_path("native_ir_numeric_cast_overflow.ostrin");
    let overflow_interpreted = run(&["--run", &overflow_file]);
    assert!(
        !overflow_interpreted.status.success(),
        "out-of-range numeric cast unexpectedly succeeded in the interpreter"
    );
    assert!(
        stderr(&overflow_interpreted).contains("does not fit"),
        "interpreter reported the wrong cast error: {}",
        stderr(&overflow_interpreted)
    );
    let overflow_exe = temp_artifact("native_ir_numeric_cast_overflow.exe");
    let overflow_compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &overflow_exe,
        &overflow_file,
    ]);
    if skip_if_no_c_compiler(&overflow_compile) {
        return;
    }
    assert!(
        overflow_compile.status.success(),
        "out-of-range numeric cast compile failed: {}",
        stderr(&overflow_compile)
    );
    let overflow_native = Command::new(&overflow_exe)
        .output()
        .expect("failed to run numeric cast overflow binary");
    let _ = fs::remove_file(&overflow_exe);
    assert!(
        !overflow_native.status.success(),
        "out-of-range numeric cast unexpectedly succeeded natively"
    );
    assert!(
        String::from_utf8_lossy(&overflow_native.stderr).contains("value does not fit"),
        "native reported the wrong cast error: {}",
        String::from_utf8_lossy(&overflow_native.stderr)
    );
}

#[test]
fn native_ir_emitter_handles_record_lists() {
    let file = example_path("native_ir_record_lists.ostrin");
    let expected = "3\n2\npt\n1\n2\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 3,
        "record list example did not use the IR emitter: {}",
        stdout(&report)
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "record list IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("List_Point_new_from_array"),
        "record list construction missing: {source}"
    );
    assert!(
        source.contains("List_Point_remove_at"),
        "record list removal missing: {source}"
    );

    let exe = temp_artifact("native_ir_record_lists.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run record list binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "record list leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_for_lists() {
    let file = example_path("native_ir_for_lists.ostrin");
    let expected = "6
ab
";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 3,
        "for list example did not use the IR emitter: {}",
        stdout(&report)
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "for list IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    assert!(
        source.contains("List_Int_length"),
        "for list construction missing: {source}"
    );
    assert!(
        source.contains("List_String_get"),
        "for list removal missing: {source}"
    );

    let exe = temp_artifact("native_ir_for_lists.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run for list binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "for list leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn fmt_normalizes_layout_and_supports_write_and_check() {
    let messy = "fn main() -> Void {\r\nprint(\"{\")   \n\n\n    if true {\nprint(1)\n}\n}\n\n";
    let clean =
        "fn main() -> Void {\n    print(\"{\")\n\n    if true {\n        print(1)\n    }\n}\n";
    let path = temp_artifact("fmt_messy.ostrin");
    fs::write(&path, messy).unwrap();

    let printed = run(&["--fmt", &path]);
    assert!(printed.status.success(), "fmt failed: {}", stderr(&printed));
    assert_eq!(stdout(&printed).replace("\r\n", "\n"), clean);

    let check = run(&["--fmt", "--check", &path]);
    assert!(
        !check.status.success(),
        "--check must fail on unformatted input"
    );

    let write = run(&["--fmt", "--write", &path]);
    assert!(
        write.status.success(),
        "fmt --write failed: {}",
        stderr(&write)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), clean);

    let check = run(&["--fmt", "--check", &path]);
    assert!(
        check.status.success(),
        "--check must pass after --write: {}",
        stderr(&check)
    );
    let _ = fs::remove_file(&path);
}

#[test]
fn native_ir_merges_branch_and_loop_bindings_and_supports_rem() {
    // (file, expected stdout, minimum IR-generated functions)
    for (file, expected, minimum_ir) in [
        ("native_ir_branch_merge.ostrin", "5\n0\n5\n7\n", 3usize),
        ("native_ir_break_continue.ostrin", "9\n9\nab\n802\n", 4usize),
        ("rem_operator.ostrin", "1\n-1\n1\n1.5\n4\n12\n", 1usize),
    ] {
        let path = example_path(file);
        let interpreted = run(&["--run", &path]);
        assert!(
            interpreted.status.success(),
            "interpreter failed for {file}: {}",
            stderr(&interpreted)
        );
        assert_eq!(
            stdout(&interpreted).replace("\r\n", "\n"),
            expected,
            "interpreter output for {file}"
        );

        let report = run(&["--native-type-report", &path]);
        if skip_if_no_c_compiler(&report) {
            return;
        }
        let ir_functions = stdout(&report)
            .lines()
            .find_map(|line| {
                line.strip_prefix("ir-generated: ")
                    .and_then(|n| n.trim().parse::<usize>().ok())
            })
            .unwrap_or(0);
        assert!(
            ir_functions >= minimum_ir,
            "{file} generated only {ir_functions} IR function(s): {}",
            stdout(&report)
        );

        let exe = temp_artifact(&format!("merge_{file}.exe"));
        let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
        assert!(
            compile.status.success(),
            "compile failed for {file}: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .expect("failed to run native binary");
        let _ = fs::remove_file(&exe);
        assert!(native.status.success(), "native run failed for {file}");
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "{file} leaked: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected,
            "native output for {file}"
        );
    }
}

#[test]
fn rem_operator_reports_zero_divisor_and_type_errors() {
    let zero = temp_artifact("rem_zero.ostrin");
    fs::write(
        &zero,
        "fn main() -> Void {\n    z = 0\n    print(5 % z)\n}\n",
    )
    .unwrap();
    let output = run(&["--run", &zero]);
    assert!(!output.status.success(), "division by zero must fail");
    assert!(
        stderr(&output).contains("division by zero"),
        "unexpected stderr: {}",
        stderr(&output)
    );
    let _ = fs::remove_file(&zero);

    let bad = temp_artifact("rem_type.ostrin");
    fs::write(&bad, "fn main() -> Void {\n    print(\"a\" % 2)\n}\n").unwrap();
    let output = run(&[&bad]);
    assert!(!output.status.success());
    assert!(
        stdout(&output).contains("E1041") || stderr(&output).contains("E1041"),
        "expected E1041"
    );
    let _ = fs::remove_file(&bad);
}

#[test]
fn native_ir_string_methods_cross_block_ownership_and_short_circuit() {
    // (file, expected stdout, minimum IR-generated functions)
    for (file, expected, minimum_ir) in [
        (
            "native_ir_string_methods.ostrin",
            "OSTRIN!\nmixed\na+b+c\n0\n30\n5\ntrue\n4\n2\ns\nstr\n115\n",
            3usize,
        ),
        (
            "native_ir_string_results.ostrin",
            "41\nfalse\n0\n3.25\nfalse\n0\ntrue\ntrue\n9\n7\n8\n",
            3usize,
        ),
        (
            "native_ir_try_strings.ostrin",
            "VALUE!\ntrue\nrecovered: FAILURE\n",
            5usize,
        ),
        (
            "native_ir_cross_block_ownership.ostrin",
            "item-x\nitem-x!\n9\n2\n4\n24\n",
            7usize,
        ),
        ("short_circuit.ostrin", "false\ntrue\ntrue\nfalse\n", 3usize),
        ("native_ir_param_ownership.ostrin", "abcd\nabcd\n", 3usize),
        (
            "native_ir_print_compound.ostrin",
            "[ab, c]\nPoint { x: 3, label: pt }\nSome(yes)\nNone\n[1, 2, 3]\n[k: vw]\n",
            4usize,
        ),
    ] {
        let path = example_path(file);
        let interpreted = run(&["--run", &path]);
        assert!(
            interpreted.status.success(),
            "interpreter failed for {file}: {}",
            stderr(&interpreted)
        );
        assert_eq!(
            stdout(&interpreted).replace("\r\n", "\n"),
            expected,
            "interpreter output for {file}"
        );

        let report = run(&["--native-type-report", &path]);
        if skip_if_no_c_compiler(&report) {
            return;
        }
        let ir_functions = stdout(&report)
            .lines()
            .find_map(|line| {
                line.strip_prefix("ir-generated: ")
                    .and_then(|n| n.trim().parse::<usize>().ok())
            })
            .unwrap_or(0);
        assert!(
            ir_functions >= minimum_ir,
            "{file} generated only {ir_functions} IR function(s): {}",
            stdout(&report)
        );

        let exe = temp_artifact(&format!("xblock_{file}.exe"));
        let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
        assert!(
            compile.status.success(),
            "compile failed for {file}: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .expect("failed to run native binary");
        let _ = fs::remove_file(&exe);
        assert!(native.status.success(), "native run failed for {file}");
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "{file} leaked: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected,
            "native output for {file}"
        );
    }
}

#[test]
fn native_ir_option_combinators_preserve_some_none_and_ownership() {
    let file = "native_ir_option_combinators.ostrin";
    let path = example_path(file);
    let expected = "mapped: VALUE\nnone\n5\nnone\n";
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed for {file}: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed for {file}: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 9,
        "{file} generated only {ir_functions} IR function(s): {}",
        stdout(&report)
    );

    let exe = temp_artifact("native_ir_option_combinators.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed for {file}: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run Option combinator binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native run failed for {file}");
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "{file} leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_option_list_preserves_payload_and_ownership() {
    let file = "native_ir_option_list.ostrin";
    let path = example_path(file);
    let expected = "2\nalpha\nnone\n2\ngamma\nbad\n";
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed for {file}: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed for {file}: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 5,
        "{file} generated only {ir_functions} IR function(s): {}",
        stdout(&report)
    );

    let exe = temp_artifact("native_ir_option_list.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed for {file}: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run Option<List> binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed for {file}: {}",
        stderr(&compile)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "{file} leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_compound_collections_preserve_payload_and_ownership() {
    let file = "native_ir_compound_collections.ostrin";
    let path = example_path(file);
    let expected = "2\nnone\n3\nbad set\n";
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed for {file}: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed for {file}: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 5,
        "{file} generated only {ir_functions} IR function(s): {}",
        stdout(&report)
    );

    let exe = temp_artifact("native_ir_compound_collections.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed for {file}: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run compound collection binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed for {file}: {}",
        stderr(&compile)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "{file} leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_nested_wrappers_preserve_recursive_ownership() {
    let file = "native_ir_nested_wrappers.ostrin";
    let path = example_path(file);
    let expected =
        "nested\ninner none\nok\nnested error\nnested\nouter fallback\nok\nok fallback\nnested\n\
deep payload\ndeep payload\ninner fallback\ndeep payload\ninner fallback\nouter fallback\n";
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed for {file}: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed for {file}: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 10,
        "{file} generated only {ir_functions} IR function(s): {}",
        stdout(&report)
    );
    assert!(
        stdout(&report).contains("hir-generated: 0"),
        "{file} unexpectedly used a HIR fallback: {}",
        stdout(&report)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &path]);
    assert!(
        wasi.status.success(),
        "WASI emission failed for {file}: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains(
            "static void List_Result_Option_Result_Option_String_String_String_drop(void* raw)"
        ) && wasi_source.contains("list->items[i]).value).value).error"),
        "WASI output omitted recursive list-wrapper destruction for {file}"
    );

    let exe = temp_artifact("native_ir_nested_wrappers.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed for {file}: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run nested wrapper binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed for {file}: {}",
        stderr(&compile)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "{file} leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_try_global_handler_preserves_error_ownership() {
    let file = "native_ir_try_handler.ostrin";
    let path = example_path(file);
    let expected = "VALUE!\nhandled: FAILURE\n";
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed for {file}: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed for {file}: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 6,
        "{file} generated only {ir_functions} IR function(s): {}",
        stdout(&report)
    );

    let exe = temp_artifact("native_ir_try_handler.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed for {file}: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run global try handler binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native run failed for {file}");
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "{file} leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_try_local_handler_preserves_error_ownership() {
    let file = "native_ir_try_local_handler.ostrin";
    let path = example_path(file);
    let expected = "VALUE!\nhandled: FAILURE\n";
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed for {file}: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed for {file}: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 6,
        "{file} generated only {ir_functions} IR function(s): {}",
        stdout(&report)
    );

    let exe = temp_artifact("native_ir_try_local_handler.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed for {file}: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run local try handler binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native run failed for {file}");
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "{file} leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_try_captured_handler_preserves_closure_ownership() {
    let file = "native_ir_try_captured_handler.ostrin";
    let path = example_path(file);
    let expected = "VALUE!\nhandled: FAILURE\n";
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed for {file}: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed for {file}: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 6,
        "{file} generated only {ir_functions} IR function(s): {report_text}"
    );
    assert!(
        report_text.contains("hir-generated: 0"),
        "{file} unexpectedly used a HIR fallback: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &path]);
    assert!(
        wasi.status.success(),
        "WASI emission failed for {file}: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_fn_make_recover")
            && wasi_source.contains("ostrin_release")
            && wasi_source.contains("Result_String_String"),
        "{file} WASI output omitted captured-handler ownership helpers: {wasi_source}"
    );

    let exe = temp_artifact("native_ir_try_captured_handler.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed for {file}: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run captured try handler binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native run failed for {file}");
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "{file} leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

/// Deterministic generator of small programs (integer arithmetic, `%`, `if`, `while`, `for`,
/// `break`/`continue`, `and`/`or`, plus a `String` and a `List<Int>` per function) used to compare
/// the interpreter with the native backend, including leak checks on the managed values.
struct ProgramGen {
    state: u64,
    loop_id: usize,
}

impl ProgramGen {
    fn new(seed: u64) -> Self {
        Self {
            state: seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407),
            loop_id: 0,
        }
    }

    fn next(&mut self, bound: u64) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.state >> 33) % bound
    }

    fn int_expr(&mut self, vars: &[String], depth: u32) -> String {
        if depth == 0 || self.next(4) == 0 {
            return match self.next(6) {
                0 => format!("{}", self.next(30)),
                1 => "s.length()".to_string(),
                2 => "l.length()".to_string(),
                _ => vars[self.next(vars.len() as u64) as usize].clone(),
            };
        }
        let left = self.int_expr(vars, depth - 1);
        let right = self.int_expr(vars, depth - 1);
        match self.next(6) {
            0 | 1 => format!("({left} + {right})"),
            2 => format!("({left} - {right})"),
            3 => format!("(({left} * {right}) % 1000)"),
            4 => format!("({left} / {})", 1 + self.next(9)),
            _ => format!("({left} % {})", 1 + self.next(9)),
        }
    }

    fn bool_expr(&mut self, vars: &[String], depth: u32) -> String {
        if depth > 0 && self.next(3) == 0 {
            let left = self.bool_expr(vars, depth - 1);
            let right = self.bool_expr(vars, depth - 1);
            let op = if self.next(2) == 0 { "and" } else { "or" };
            return format!("({left} {op} {right})");
        }
        let ops = ["<", ">", "==", "!=", "<=", ">="];
        let left = self.int_expr(vars, 2);
        let right = self.int_expr(vars, 2);
        format!("{left} {} {right}", ops[self.next(6) as usize])
    }

    fn assignment(&mut self, vars: &[String], pad: &str) -> String {
        let target = ["a", "b", "c"][self.next(3) as usize];
        let value = self.int_expr(vars, 3);
        format!("{pad}{target} = ({value}) % 100000\n")
    }

    fn block(
        &mut self,
        vars: &mut Vec<String>,
        depth: u32,
        in_loop: bool,
        indent: usize,
    ) -> String {
        let pad = "    ".repeat(indent);
        let mut out = String::new();
        for _ in 0..(1 + self.next(3)) {
            let choices = if depth >= 3 { 4 } else { 10 };
            match self.next(choices) {
                0 | 1 => out.push_str(&self.assignment(vars, &pad)),
                2 => {
                    let piece = ["\"ab\"", "\"c\"", "\"xyz\""][self.next(3) as usize];
                    let line = match self.next(3) {
                        0 => format!("s = s + {piece}"),
                        1 => format!("s = {piece} + s"),
                        _ => "s = s.to_upper()".to_string(),
                    };
                    out.push_str(&format!("{pad}{line}\n"));
                }
                3 => {
                    let value = self.int_expr(vars, 2);
                    out.push_str(&format!("{pad}l.push({value})\n"));
                }
                4 if in_loop => {
                    let keyword = if self.next(2) == 0 {
                        "break"
                    } else {
                        "continue"
                    };
                    let cond = self.bool_expr(vars, 1);
                    out.push_str(&format!("{pad}if {cond} {{\n{pad}    {keyword}\n{pad}}}\n"));
                }
                4 | 5 | 6 => {
                    let cond = self.bool_expr(vars, 2);
                    let then_body = self.block(vars, depth + 1, in_loop, indent + 1);
                    out.push_str(&format!("{pad}if {cond} {{\n{then_body}{pad}}}"));
                    if self.next(2) == 0 {
                        let else_body = self.block(vars, depth + 1, in_loop, indent + 1);
                        out.push_str(&format!(" else {{\n{else_body}{pad}}}"));
                    }
                    out.push('\n');
                }
                7 | 8 => {
                    self.loop_id += 1;
                    let counter = format!("i{}", self.loop_id);
                    let limit = 1 + self.next(5);
                    out.push_str(&format!(
                        "{pad}mut {counter} = 0\n{pad}while {counter} < {limit} {{\n"
                    ));
                    out.push_str(&format!("{pad}    {counter} = {counter} + 1\n"));
                    vars.push(counter);
                    let body = self.block(vars, depth + 1, true, indent + 1);
                    vars.pop();
                    out.push_str(&format!("{body}{pad}}}\n"));
                }
                _ => {
                    self.loop_id += 1;
                    let item = format!("x{}", self.loop_id);
                    let items: Vec<String> = (0..(1 + self.next(4)))
                        .map(|_| format!("{}", self.next(20)))
                        .collect();
                    out.push_str(&format!("{pad}for {item} in [{}] {{\n", items.join(", ")));
                    vars.push(item);
                    let body = self.block(vars, depth + 1, true, indent + 1);
                    vars.pop();
                    out.push_str(&format!("{body}{pad}}}\n"));
                }
            }
        }
        out
    }

    fn program(&mut self, functions: usize) -> String {
        let mut source = String::new();
        for index in 0..functions {
            let mut vars: Vec<String> =
                ["a", "b", "c", "n"].iter().map(|v| v.to_string()).collect();
            let body = self.block(&mut vars, 0, false, 1);
            source.push_str(&format!(
                "fn f{index}(n: Int) -> Int {{\n    mut a = n\n    mut b = 1\n    mut c = 2\n    mut s = \"\"\n    mut l = [n]\n{body}    (a + b + c + s.length() + l.length()) % 1000003\n}}\n\n"
            ));
        }
        source.push_str("fn main() -> Void {\n");
        for index in 0..functions {
            for arg in ["0", "1", "7", "-3"] {
                source.push_str(&format!("    print(f{index}({arg}))\n"));
            }
        }
        source.push_str("}\n");
        source
    }
}

#[test]
fn generated_programs_agree_between_interpreter_and_native_backend() {
    // `OSTRIN_FUZZ_SEEDS=200 cargo test generated_programs` widens the search.
    let seed_count: u64 = std::env::var("OSTRIN_FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    for seed in 1..=seed_count {
        let source = ProgramGen::new(seed).program(10);
        let path = temp_artifact(&format!("generated_{seed}.ostrin"));
        fs::write(&path, &source).unwrap();

        let interpreted = run(&["--run", &path]);
        assert!(
            interpreted.status.success(),
            "interpreter failed for seed {seed}: {}\n{source}",
            stderr(&interpreted)
        );

        let exe = temp_artifact(&format!("generated_{seed}.exe"));
        let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
        if skip_if_no_c_compiler(&compile) {
            let _ = fs::remove_file(&path);
            return;
        }
        assert!(
            compile.status.success(),
            "native compile failed for seed {seed}: {}\n{source}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .expect("failed to run generated binary");
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "native run failed for seed {seed}: {}\n{source}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            stdout(&interpreted).replace("\r\n", "\n"),
            "interpreter and native output differ for seed {seed}\n{source}"
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "native binary leaked for seed {seed}: {}\n{source}",
            String::from_utf8_lossy(&native.stderr)
        );
        let _ = fs::remove_file(&path);
    }
}

/// Generates wrapper-heavy programs independently from the scalar generator above.  Keeping the
/// values behind functions and passing them through parameters exercises the ownership boundary
/// that a hand-written example can easily miss: the wrapper itself is consumed while its selected
/// `String` payload must survive the call and the final `print`.
struct ManagedWrapperGen {
    state: u64,
}

impl ManagedWrapperGen {
    fn new(seed: u64) -> Self {
        Self {
            state: seed
                .wrapping_mul(2862933555777941757)
                .wrapping_add(3037000493),
        }
    }

    fn next(&mut self, bound: u64) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.state >> 33) % bound.max(1)
    }

    fn program(&mut self, seed: u64) -> String {
        let cases = 3 + self.next(3);
        let mut source = String::new();
        let mut option_flags = Vec::new();
        let mut result_flags = Vec::new();

        for case in 0..cases {
            let option_some = self.next(2) == 0;
            let result_ok = self.next(2) == 0;
            option_flags.push(option_some);
            result_flags.push(result_ok);
            let option_literal = format!("option-{seed}-{case}");
            let result_literal = format!("result-{seed}-{case}");
            source.push_str(&format!(
                "fn option_{case}() -> Option<String> {{\n\
    if {option_some} {{\n\
        Some(\"{option_literal}\")\n\
    }} else {{\n\
        None\n\
    }}\n\
}}\n\n\
fn result_{case}() -> Result<String, String> {{\n\
    if {result_ok} {{\n\
        Ok(\"{result_literal}\")\n\
    }} else {{\n\
        Err(\"error-{seed}-{case}\")\n\
    }}\n\
}}\n\n\
fn consume_option_{case}(value: Option<String>) -> String {{\n\
    value.unwrap_or(\"option parameter fallback\")\n\
}}\n\n\
fn consume_result_{case}(value: Result<String, String>) -> String {{\n\
    value.unwrap_or(\"result parameter fallback\")\n\
}}\n\n"
            ));
        }

        source.push_str("fn main() -> Void {\n");
        for case in 0..cases {
            source.push_str(&format!(
                "    print(option_{case}().unwrap_or(\"option fallback\"))\n"
            ));
            if option_flags[case as usize] {
                source.push_str(&format!("    print(option_{case}().unwrap())\n"));
            } else {
                source.push_str(&format!(
                    "    print(option_{case}().unwrap_or(\"option safe fallback\"))\n"
                ));
            }
            source.push_str(&format!(
                "    match option_{case}().ok_or(\"option error\") {{\n\
        Ok(value) => print(value),\n\
        Err(error) => print(error),\n\
    }}\n"
            ));
            source.push_str(&format!(
                "    print(result_{case}().unwrap_or(\"result fallback\"))\n"
            ));
            if result_flags[case as usize] {
                source.push_str(&format!("    print(result_{case}().unwrap())\n"));
            } else {
                source.push_str(&format!(
                    "    print(result_{case}().unwrap_or(\"result safe fallback\"))\n"
                ));
            }
            source.push_str(&format!("    print(result_{case}().ok().is_some())\n"));
            source.push_str(&format!(
                "    print(consume_option_{case}(option_{case}()))\n"
            ));
            source.push_str(&format!(
                "    print(consume_result_{case}(result_{case}()))\n"
            ));
        }
        source.push_str("}\n");
        source
    }
}

#[test]
fn generated_managed_wrappers_agree_between_interpreter_and_native_backend() {
    // `OSTRIN_FUZZ_SEEDS=50 cargo test generated_managed_wrappers` widens the search.
    let seed_count: u64 = std::env::var("OSTRIN_FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    for seed in 1..=seed_count {
        let mut generator = ManagedWrapperGen::new(seed);
        let source = generator.program(seed);
        let path = temp_artifact(&format!("generated_managed_{seed}.ostrin"));
        fs::write(&path, &source).unwrap();

        let interpreted = run(&["--run", &path]);
        assert!(
            interpreted.status.success(),
            "interpreter failed for managed seed {seed}: {}\n{source}",
            stderr(&interpreted)
        );

        let exe = temp_artifact(&format!("generated_managed_{seed}.exe"));
        let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
        if skip_if_no_c_compiler(&compile) {
            let _ = fs::remove_file(&path);
            return;
        }
        assert!(
            compile.status.success(),
            "native compile failed for managed seed {seed}: {}\n{source}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .expect("failed to run generated managed binary");
        let _ = fs::remove_file(&exe);
        let _ = fs::remove_file(&path);
        assert!(
            native.status.success(),
            "native run failed for managed seed {seed}: {}\n{source}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            stdout(&interpreted).replace("\r\n", "\n"),
            "interpreter and native output differ for managed seed {seed}\n{source}"
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "native managed wrapper program leaked for seed {seed}: {}\n{source}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
}

/// Mutates real programs (deleting, duplicating, truncating and swapping spans) and checks that the
/// front end reports diagnostics instead of crashing. A Rust panic exits with code 101 and prints
/// "panicked at"; a stack overflow kills the process without an exit code.
#[test]
fn front_end_never_panics_on_mutated_sources() {
    let mut state: u64 = 0x9E3779B97F4A7C15;
    let mut next = |bound: usize| -> usize {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) as usize) % bound.max(1)
    };
    let mut files: Vec<_> = fs::read_dir(example_path(""))
        .unwrap()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "ostrin"))
        .collect();
    files.sort();
    let path = temp_artifact("mutated.ostrin");
    let mut checked = 0;
    // `OSTRIN_FUZZ_SEEDS=N` mutates every example N times instead of every third one 3 times.
    let widened: Option<usize> = std::env::var("OSTRIN_FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok());
    let rounds = widened.unwrap_or(3);
    for file in files.iter().step_by(if widened.is_some() { 1 } else { 3 }) {
        let source: Vec<char> = fs::read_to_string(file).unwrap().chars().collect();
        if source.len() < 20 {
            continue;
        }
        for round in 0..rounds {
            let mut mutated = source.clone();
            let start = next(mutated.len() - 1);
            let span = 1 + next(40.min(mutated.len() - start));
            match (round + next(3)) % 4 {
                0 => {
                    mutated.drain(start..start + span);
                }
                1 => {
                    let copy: Vec<char> = mutated[start..start + span].to_vec();
                    let at = next(mutated.len());
                    for (offset, ch) in copy.into_iter().enumerate() {
                        mutated.insert(at + offset, ch);
                    }
                }
                2 => mutated.truncate(start),
                _ => {
                    let other = next(mutated.len() - span);
                    for offset in 0..span {
                        mutated.swap(start + offset, other + offset);
                    }
                }
            }
            let text: String = mutated.into_iter().collect();
            fs::write(&path, &text).unwrap();
            let output = run(&["--check", &path]);
            let code = output.status.code();
            assert!(
                matches!(code, Some(0) | Some(1)) && !stderr(&output).contains("panicked at"),
                "front end crashed (exit {code:?}) on a mutation of {}:\n{}\n--- stderr ---\n{}",
                file.display(),
                text,
                stderr(&output)
            );
            checked += 1;
        }
    }
    let _ = fs::remove_file(&path);
    assert!(
        checked > 60,
        "expected to check many mutations, checked {checked}"
    );
}

#[test]
fn deeply_nested_input_does_not_crash_the_front_end() {
    let path = temp_artifact("deep_nesting.ostrin");
    for (label, source) in [
        (
            "parens",
            format!(
                "fn main() -> Void {{\n    print({}1{})\n}}\n",
                "(".repeat(3000),
                ")".repeat(3000)
            ),
        ),
        (
            "blocks",
            format!(
                "fn main() -> Void {{\n{}{}}}\n",
                "    if true {\n".repeat(1500),
                "    }\n".repeat(1500)
            ),
        ),
        (
            "unclosed",
            format!("fn main() -> Void {{\n    print({}\n", "[".repeat(3000)),
        ),
    ] {
        fs::write(&path, source).unwrap();
        let output = run(&["--check", &path]);
        let code = output.status.code();
        assert!(
            matches!(code, Some(0) | Some(1)) && !stderr(&output).contains("panicked at"),
            "nesting case '{label}' crashed the front end (exit {code:?}): {}",
            stderr(&output)
        );
    }
    let _ = fs::remove_file(&path);
}

#[test]
fn std_library_modules_agree_between_backends_and_pass_their_own_tests() {
    let tests = run(&["--test", &example_path("std_tests.ostrin")]);
    assert!(
        tests.status.success(),
        "std tests failed: {}{}",
        stdout(&tests),
        stderr(&tests)
    );
    assert!(
        stdout(&tests).contains("10 passed"),
        "unexpected std test output: {}",
        stdout(&tests)
    );

    let path = example_path("std_library.ostrin");
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = "3\n2.5\n10\n6\n12\n1024\ntrue\n1\n[3, 2, 1]\n[1, 2, 3, 4, 5]\n[apple, fig, pear]\n[1, 2]\n[1, 2, 3]\n[2, 3, 4, 5]\nSome(9)\nSome(2)\nababab\n007\n2\nOstrin\n[a, b, c]\n[a, b]\ntrue\n2 + 3 = 5\ns\nstr\n115\n115\n2024-02-29\n1\n29\n{\"ok\":true,\"items\":[1,2]}\n[ok, items]\n2\nfalse\ntrue\nfalse\n3\n0\n2\n2\n3.14\n-0.125\n2\ntrue\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let emitted = run(&["--emit-c", &path]);
    assert!(
        emitted.status.success(),
        "std library C emission failed: {}",
        stderr(&emitted)
    );
    assert!(
        stdout(&emitted).contains("ostrin_float_format"),
        "float formatter did not reach native C: {}",
        stdout(&emitted)
    );

    let exe = temp_artifact("std_library.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run std binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "std library native ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let missing = temp_artifact("std_missing.ostrin");
    fs::write(
        &missing,
        "import std.nope\nfn main() -> Void {\n    print(1)\n}\n",
    )
    .unwrap();
    let output = run(&[&missing]);
    assert!(!output.status.success());
    let text = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        text.contains("no module 'nope'")
            && text.contains("math, lists, strings, time, json, args, env, maps"),
        "unhelpful message: {text}"
    );
    let _ = fs::remove_file(&missing);
}

#[test]
fn json_standard_library_matches_between_backends_and_is_leak_free() {
    let path = example_path("json_library.ostrin");
    let report = run(&["--native-type-report", &path]);
    assert!(
        report.status.success(),
        "JSON native type report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report)
            .lines()
            .any(|line| line == "native-source: <ostrin-std>/json.ostrin ir=33 hir=3 ast=0"),
        "JSON parser should lower string escapes and numeric parsing through IR: {}",
        stdout(&report)
    );
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = "{\"name\":\"Ostrin\",\"items\":[true,null,3.5],\"unicode\":\"😀\"}\nOstrin\n[name, items, unicode]\n[1,false]\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("json_library.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native JSON compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run JSON binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native JSON run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native JSON ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_time_native_example_is_leak_free() {
    let path = example_path("time_library.ostrin");
    let exe = temp_artifact("time_library_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run time binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "true\nfalse\ntrue\n60\n1\n2024-02-29\n29\n2\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native leak report: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn functions_ending_in_return_type_check_and_run_natively() {
    let source = "fn f() -> Int {\n    return 1\n}\nfn g(x: Int) -> Int {\n    y = x + 1\n    return y + 2\n}\nfn h(c: Bool) -> Int {\n    if c {\n        return 1\n    } else {\n        return 2\n    }\n}\nfn main() -> Void {\n    print(f())\n    print(g(1))\n    print(h(true))\n    print(h(false))\n}\n";
    let path = temp_artifact("ends_in_return.ostrin");
    fs::write(&path, source).unwrap();
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), "1\n4\n1\n2\n");
    let exe = temp_artifact("ends_in_return.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("failed to run binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&path);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "1\n4\n1\n2\n"
    );
    assert!(String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"));
}

#[test]
fn native_allocator_scales_linearly_with_live_allocations() {
    // The runtime used to keep live allocations in a linked list scanned on every retain/release,
    // making 60 000 live strings take ~15 s; a hash table makes it a few milliseconds.
    let source = "fn build(n: Int) -> Int {\n    mut words: List<String> = []\n    mut i = 0\n    while i < n {\n        words.push(\"w\" + \"x\")\n        i = i + 1\n    }\n    words.length()\n}\n\nfn main() -> Void {\n    print(build(60000))\n}\n";
    let path = temp_artifact("allocator_scale.ostrin");
    fs::write(&path, source).unwrap();
    let exe = temp_artifact("allocator_scale.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let started = std::time::Instant::now();
    let native = Command::new(&exe).output().expect("failed to run binary");
    let elapsed = started.elapsed();
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&path);
    assert!(native.status.success());
    assert_eq!(String::from_utf8_lossy(&native.stdout).trim(), "60000");
    assert!(String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"));
    assert!(
        elapsed.as_secs_f64() < 5.0,
        "allocator is superlinear again: {elapsed:?}"
    );
}

#[test]
fn new_scaffolds_a_project_that_runs_and_passes_its_own_test() {
    let root = temp_artifact("scaffold_project");
    let _ = fs::remove_dir_all(&root);
    let created = run(&["--new", &root]);
    assert!(
        created.status.success(),
        "--new failed: {}",
        stderr(&created)
    );
    for file in ["ostrin.toml", "main.ostrin", ".gitignore"] {
        assert!(
            std::path::Path::new(&root).join(file).exists(),
            "missing {file}"
        );
    }

    let output = run(&["--project", &root, "--run"]);
    assert!(
        output.status.success(),
        "project run failed: {}",
        stderr(&output)
    );
    assert_eq!(stdout(&output).replace("\r\n", "\n"), "Hello, Ostrin!\n3\n");

    let entry = format!("{root}/main.ostrin");
    let tests = run(&["--test", &entry]);
    assert!(
        tests.status.success(),
        "project test failed: {}{}",
        stdout(&tests),
        stderr(&tests)
    );
    assert!(
        stdout(&tests).contains("1 passed"),
        "unexpected test output: {}",
        stdout(&tests)
    );

    let again = run(&["--new", &root]);
    assert!(
        !again.status.success(),
        "--new must not overwrite an existing project"
    );
    let _ = fs::remove_dir_all(&root);

    let invalid = run(&["--new", &format!("{root}/bad name!")]);
    assert!(!invalid.status.success());
}

#[test]
fn native_ir_emitter_handles_scalar_maps_and_sets() {
    let file = example_path("native_ir_maps_sets.ostrin");
    let expected = "3\ntrue\nfalse\n3\n3\n1\n3\n3\n2\ntrue\nfalse\n1\n2\n2\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 3,
        "map/set example did not use the IR emitter: {}",
        stdout(&report)
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "map/set IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    for helper in [
        "Map_String_Int_new",
        "Map_String_Int_set",
        "Map_String_Int_contains_key",
        "Map_String_Int_keys",
        "Map_String_Int_values",
        "Set_String_new",
        "Set_String_add",
        "Set_String_remove",
        "Set_String_contains",
        "ostrin_release((void*)__ir_v",
    ] {
        assert!(
            source.contains(helper),
            "expected IR map/set helper '{helper}' in generated C: {source}"
        );
    }

    let exe = temp_artifact("native_ir_maps_sets.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run map/set IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "map/set IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_scalar_map_options() {
    let file = example_path("native_ir_map_options.ostrin");
    let expected = "3\n-1\ntrue\ntrue\n3\n5\n2\n5\n1\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 3,
        "map Option example did not use the IR emitter: {}",
        stdout(&report)
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "map Option IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    for helper in [
        "typedef struct { bool has; int64_t value; } Option_Int;",
        "Map_String_Int_get",
        "Map_String_Int_remove",
        ".has",
        "ostrin: unwrap on None",
    ] {
        assert!(
            source.contains(helper),
            "expected scalar Option support '{helper}' in generated C: {source}"
        );
    }

    let exe = temp_artifact("native_ir_map_options.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run map Option IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "map Option IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_managed_options_and_patterns() {
    let file = example_path("native_ir_managed_options.ostrin");
    let expected = "native\nfalse\nempty\nalpha\ntrue\nbeta\n1\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 3,
        "managed Option example did not use the IR emitter: {}",
        stdout(&report)
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "managed Option IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    for helper in [
        "typedef struct { bool has; const char* value; } Option_String;",
        "Map_String_String_get",
        "Map_String_String_remove",
        "ostrin_retain((void*)__ostrin_option.value)",
        ".has",
    ] {
        assert!(
            source.contains(helper),
            "expected managed Option support '{helper}' in generated C: {source}"
        );
    }

    let exe = temp_artifact("native_ir_managed_options.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run managed Option IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed Option IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_managed_option_result_consumers_preserve_ownership() {
    let file = example_path("native_ir_managed_consumers.ostrin");
    let expected = "native option\nnative option\noption fallback\nnative option\noption error\nnative result\nnative result\nresult fallback\ntrue\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 10,
        "managed Option/Result consumers did not migrate to IR: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "managed consumer IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    for helper in [
        "ostrin: unwrap on None",
        "ostrin: unwrap on Err",
        "__ostrin_unwrapped",
        "__ostrin_result.ok = true",
        "__ostrin_result.ok = false",
    ] {
        assert!(
            source.contains(helper),
            "expected managed consumer support '{helper}' in generated C: {source}"
        );
    }

    let exe = temp_artifact("native_ir_managed_consumers.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "managed consumer compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run managed consumer binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "managed consumer binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "managed Option/Result consumers leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_records_and_option_record_ownership() {
    let file = example_path("native_ir_records.ostrin");
    let expected = "3\nseven\nempty\nthree\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 5,
        "record example did not use the IR emitter: {report_text}"
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "record IR emission failed: {}",
        stderr(&emitted)
    );
    let source = stdout(&emitted);
    for marker in [
        "typedef struct { bool has; Point* value; } Option_Point;",
        "ostrin_calloc_with_drop(1, sizeof(Point)",
        "ostrin_calloc_with_drop(1, sizeof(Box)",
        "ostrin_retain((void*)__ir_v",
        "ostrin_release((void*)__ir_v",
    ] {
        assert!(
            source.contains(marker),
            "expected record IR marker '{marker}' in generated C: {source}"
        );
    }

    let exe = temp_artifact("native_ir_records.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run record IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "record IR ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_hir_unwrap_retains_borrowed_payloads_and_releases_iterables() {
    let file = temp_source(
        "native-hir-unwrap-managed.ostrin",
        r#"import std.json

fn option_twice(values: Option<List<Value>>) -> Result<Float, String> {
    label: Option<String> = Some("borrowed" + " option")
    copy = label.unwrap()
    joined = label.unwrap() + " payload"
    if copy != "borrowed option" or joined != "borrowed option payload" {
        return Err("option string alias changed")
    }
    mut total = 0.0
    for item in values.unwrap() {
        unwrapped = Some(item).unwrap()
        match json.as_number(unwrapped) {
            Some(number) => { total = total + number },
            _ => { return Err("non-number") },
        }
    }
    for item in values.unwrap() {
        match json.as_number(item) {
            Some(number) => { total = total + number },
            _ => { return Err("non-number") },
        }
    }
    Ok(total)
}

fn result_twice(values: Result<List<Value>, String>) -> Result<Float, String> {
    label: Result<String, String> = Ok("borrowed" + " result")
    copy = label.unwrap()
    joined = label.unwrap() + " payload"
    if copy != "borrowed result" or joined != "borrowed result payload" {
        return Err("result string alias changed")
    }
    mut total = 0.0
    for item in values.unwrap() {
        wrapped: Result<Value, String> = Ok(item)
        match json.as_number(wrapped.unwrap()) {
            Some(number) => { total = total + number },
            _ => { return Err("non-number") },
        }
    }
    for item in values.unwrap() {
        match json.as_number(item) {
            Some(number) => { total = total + number },
            _ => { return Err("non-number") },
        }
    }
    Ok(total)
}

fn fresh_values() -> Option<List<Value>> {
    Some([json.number_value(1.0), json.number_value(2.0)])
}

fn controlled(mode: Int) -> Result<Float, String> {
    mut total = 0.0
    for item in fresh_values().unwrap() {
        match json.as_number(item) {
            Some(number) => {
                if mode == 1 { return Ok(number) }
                if mode == 2 { break }
                if mode == 3 { continue }
                if mode == 4 { return Err("stopped") }
                total = total + number
            },
            _ => { return Err("non-number") },
        }
    }
    Ok(total)
}

fn main() -> Void {
    mut values: List<Value> = [json.number_value(1.0), json.number_value(2.0)]
    option: Option<List<Value>> = Some(values)
    result: Result<List<Value>, String> = Ok(values)
    for i in 0 until 5 {
        print(option_twice(option).unwrap())
        print(result_twice(result).unwrap())
        print(values.length())
    }
    print(controlled(0).unwrap())
    print(controlled(1).unwrap())
    print(controlled(2).unwrap())
    print(controlled(3).unwrap())
    print(controlled(4).is_err())
    invalid: Option<List<Value>> = Some([json.text_value("text")])
    print(option_twice(invalid).is_err())
    invalid_result: Result<List<Value>, String> = Ok([json.text_value("text")])
    print(result_twice(invalid_result).is_err())
}
"#,
    );
    let expected = "6\n6\n2\n".repeat(5) + "3\n1\n0\n0\ntrue\ntrue\ntrue\n";
    let interpreted = run(&["--run", &file]);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    let report = run(&["--native-type-report", &file]);
    assert!(report.status.success(), "{}", stderr(&report));
    assert!(
        stdout(&report).contains("hir-generated: 6")
            && stdout(&report).contains("ast-fallback: 0")
            && stdout(&report).contains("divergences: 0"),
        "regression must exercise HIR without AST fallback: {}",
        stdout(&report)
    );
    let exe = temp_artifact("native-hir-unwrap-managed.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(compile.status.success(), "{}", stderr(&compile));
    let native = Command::new(&exe)
        .output()
        .expect("run HIR unwrap regression");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "HIR unwrap failed ({}): {}",
        native.status,
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "HIR unwrap or iterable cleanup leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_nested_record_option_payload_ownership() {
    let file = temp_source(
        "native-ir-nested-record-option.ostrin",
        "record Boxed {\n    value: Option<String>\n}\n\nfn choose(flag: Bool) -> Boxed {\n    value = if flag { Some(\"left\" + \" branch\") } else { Some(\"right\" + \" branch\") }\n    Boxed { value: value }\n}\n\nfn collect(flag: Bool) -> List<Boxed> {\n    mut items = [choose(flag)]\n    mut i = 0\n    while i < 3 {\n        items.push(choose(i < 2))\n        i = i + 1\n    }\n    items\n}\n\nfn main() -> Void {\n    for item in collect(true) {\n        print(item.value.unwrap())\n    }\n}\n",
    );
    let expected = "left branch\nleft branch\nleft branch\nright branch\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR lowering failed: {}", stderr(&ir));
    let ir_text = stdout(&ir);
    assert!(
        ir_text.to_ascii_lowercase().contains("phi"),
        "nested managed branch did not produce a Phi in IR: {ir_text}"
    );

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 3"), "{report_text}");
    assert!(report_text.contains("hir-generated: 0"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let exe = temp_artifact("native-ir-nested-record-option.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run nested record option binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(native.status.success(), "native binary failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "nested record option payload leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_nested_aggregate_field_preserves_ownership() {
    let file = example_path("native_ir_nested_aggregate_field.ostrin");
    let expected = "nested\n";
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "nested aggregate field type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "nested aggregate field regressed from IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "nested aggregate field WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("Option_Inner") && stdout(&wasi).contains("ostrin_release"),
        "nested aggregate field WASI ownership helpers missing"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "nested aggregate field interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-ir-nested-aggregate-field.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "nested aggregate field compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run nested aggregate field binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "nested aggregate field native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "nested aggregate field leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_nested_aggregate_loop_preserves_ownership() {
    let file = example_path("native_ir_nested_aggregate_loop.ostrin");
    let expected = "a\nnone\n";
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "nested aggregate loop type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 3")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "nested aggregate loop did not stay fully on the typed backend: {report_text}"
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "nested aggregate loop interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-nested-aggregate-loop.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "nested aggregate loop compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run nested aggregate loop binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "nested aggregate loop binary failed"
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "nested aggregate loop leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_emitter_preserves_checked_fixed_width_arithmetic() {
    let file = example_path("native_ir_sized.ostrin");
    let expected = "120\n-4\n-7\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 4,
        "fixed-width scalar functions did not use IR: {}",
        stdout(&report)
    );

    let exe = temp_artifact("native_ir_sized.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run fixed-width IR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_emitter_handles_cfg_control_flow() {
    let file = example_path("native_ir_control_flow.ostrin");
    let expected = "-1\n0\n1\n15\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let ir_functions = stdout(&report)
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 3,
        "branch/loop example did not use the IR emitter: {}",
        stdout(&report)
    );

    let emitted = run(&["--emit-c", &file]);
    assert!(
        emitted.status.success(),
        "IR CFG emission failed: {}",
        stderr(&emitted)
    );
    assert!(
        stdout(&emitted).contains("__ostrin_ir_pred"),
        "expected phi predecessor tracking"
    );
    assert!(
        stdout(&emitted).contains("__ostrin_ir_bb3:"),
        "expected branch merge label"
    );

    let exe = temp_artifact("native_ir_control_flow.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run IR CFG binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_hir_handles_collections_core() {
    // Collection literals, indexing, iteration and the non-closure methods
    // are now emitted directly from HIR; closure-family coverage is exercised
    // by the dedicated IR closure regressions below.
    let file = example_path("native_hir_collections.ostrin");
    let expected = "3\n2\n1\n9\n10\ntrue\n2\n2\ntrue\n2\n1\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let generated: usize = stdout(&report)
        .lines()
        .filter_map(|line| {
            line.strip_prefix("hir-generated: ")
                .or_else(|| line.strip_prefix("ir-generated: "))
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .sum();
    assert!(
        generated >= 1,
        "collections example did not use the HIR/IR backends"
    );

    let exe = temp_artifact("native_hir_collections.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run collections binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "collections binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn native_ir_list_option_string_ownership() {
    let file = temp_source(
        "native-hir-list-option-string.ostrin",
        r#"
fn main() -> Void {
    mut pushed: List<Option<String>> = []
    pushed.push(Some("push " + "payload"))
    pushed.push(None<String>())

    literal: List<Option<String>> = [Some("literal " + "payload"), None<String>()]
    print(pushed[0].unwrap())
    print(pushed[1].is_none())
    print(literal[0].unwrap())
    print(literal[1].is_none())
}
"#,
    );
    let expected = "push payload\ntrue\nliteral payload\ntrue\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "List<Option<String>> did not use the IR path: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "List<Option<String>> WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("struct List_Option_String")
            && wasi_source.contains("List_Option_String_push")
            && wasi_source.contains(".has")
            && wasi_source.contains("ostrin_retain")
            && wasi_source.contains("ostrin_release"),
        "WASI C omitted recursive List<Option<String>> ownership helpers"
    );

    let exe = temp_artifact("native-ir-list-option-string.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native leak-check compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run List<Option<String>> binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native List<Option<String>> run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "List<Option<String>> leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_option_none_reassignment_keeps_concrete_payload_type() {
    let file = temp_source(
        "native-ir-option-none-reassignment.ostrin",
        r#"
fn main() -> Void {
    mut value: Option<String> = Some("old" + " payload")
    alias = value
    value = None
    match alias {
        Some(text) => print(text),
        None => print("none"),
    }
    drop(value)
    drop(alias)
}
"#,
    );
    let expected = "old payload\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Option<String> reassignment interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Option<String> reassignment native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "Option<String> reassignment must preserve the concrete Option ABI in IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Option<String> reassignment WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("Option_String") && !stdout(&wasi).contains("Option_Unknown"),
        "WASI C did not keep the concrete Option<String> representation"
    );

    let exe = temp_artifact("native-ir-option-none-reassignment.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "Option<String> reassignment leak-check compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Option<String> reassignment binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "Option<String> reassignment native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Option<String> reassignment leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn mutable_reassignment_uses_existing_adt_type_context() {
    let file = temp_source(
        "mutable-reassignment-adt-context.ostrin",
        r#"
record Envelope<T> {
    value: T
}

fn main() -> Void {
    mut maybe = Some("old")
    maybe = None
    match maybe {
        Some(text) => print(text),
        None => print("none"),
    }

    mut result = Ok("ok")
    result = Err("bad")
    match result {
        Ok(text) => print(text),
        Err(text) => print(text),
    }

    mut envelope = Envelope { value: 1 }
    envelope = Envelope { value: 2 }
    print(envelope.value)
}
"#,
    );
    let expected = "none\nbad\n2\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "contextual reassignment interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "contextual reassignment native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "contextual reassignment should stay on typed IR: {report_text}"
    );

    let exe = temp_artifact("mutable-reassignment-adt-context.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "contextual reassignment native compilation failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run contextual reassignment binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "contextual reassignment native execution failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "contextual reassignment leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn mutable_reassignment_rejects_incompatible_adt_value() {
    let file = temp_source(
        "mutable-reassignment-adt-error.ostrin",
        r#"
fn main() -> Void {
    mut maybe = Some("text")
    maybe = Some(42)
}
"#,
    );
    let out = run(&[&file]);
    let _ = fs::remove_file(&file);
    assert!(
        !out.status.success(),
        "incompatible reassignment unexpectedly passed"
    );
    let err = stderr(&out);
    assert!(
        err.contains("E1041") && err.contains("mutable binding 'maybe"),
        "missing contextual reassignment diagnostic: {err}"
    );
}

#[test]
fn native_ir_list_result_string_ownership() {
    let file = temp_source(
        "native-ir-list-result-string.ostrin",
        r#"
fn main() -> Void {
    mut pushed: List<Result<String, String>> = []
    pushed.push(Ok("push " + "value"))
    pushed.push(Err("push " + "error"))

    literal: List<Result<String, String>> = [Ok("literal " + "value"), Err("literal " + "error")]
    print(pushed[0].unwrap())
    print(pushed[1].is_err())
    print(pushed[1].unwrap_or("push fallback"))
    print(literal[0].unwrap())
    print(literal[1].is_err())
    print(literal[1].unwrap_or("literal fallback"))
}
"#,
    );
    let expected = "push value\ntrue\npush fallback\nliteral value\ntrue\nliteral fallback\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "List<Result<String, String>> did not use the IR path: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "List<Result<String, String>> WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("struct List_Result_String_String")
            && wasi_source.contains("List_Result_String_String_push")
            && wasi_source.contains(".ok")
            && wasi_source.contains("ostrin_retain")
            && wasi_source.contains("ostrin_release"),
        "WASI C omitted recursive List<Result<String, String>> ownership helpers"
    );

    let exe = temp_artifact("native-ir-list-result-string.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native leak-check compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run List<Result<String, String>> binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native List<Result<String, String>> run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "List<Result<String, String>> leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_map_set_loop_phi_preserves_ownership() {
    let file = example_path("native_ir_map_set_loop_phi.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "map/set loop-Phi type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 3")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "map/set loop-Phi regressed from IR: {report_text}"
    );
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter map/set loop-Phi failed: {}",
        stderr(&interpreted)
    );
    let expected = "3\n2\n3\ntrue\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    let exe = temp_artifact("native-ir-map-set-loop-phi.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native map/set loop-Phi compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native map/set loop-Phi binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native map/set loop-Phi failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "native map/set loop-Phi leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_list_map_set_ownership() {
    let file = temp_source(
        "native-ir-list-map-set.ostrin",
        r#"
fn main() -> Void {
    mut maps: List<Map<Int, String>> = []
    mut first_map = Map<Int, String>()
    first_map.set(1, "one " + "value")
    maps.push(first_map)

    mut sets: List<Set<Int>> = []
    mut first_set = Set<Int>()
    first_set.add(7)
    sets.push(first_set)

    print(maps[0].get(1).unwrap())
    print(maps[0].contains_key(1))
    print(sets[0].contains(7))
    print(sets[0].count())
}
"#,
    );
    let expected = "one value\ntrue\ntrue\n1\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "List<Map<Int, String>>/List<Set<Int>> did not use the IR path: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "List<Map<Int, String>>/List<Set<Int>> WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("struct List_Map_Int_String")
            && wasi_source.contains("List_Map_Int_String_push")
            && wasi_source.contains("struct List_Set_Int")
            && wasi_source.contains("List_Set_Int_push")
            && wasi_source.contains("ostrin_retain")
            && wasi_source.contains("ostrin_release"),
        "WASI C omitted nested map/set list ownership helpers"
    );

    let exe = temp_artifact("native-ir-list-map-set.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native leak-check compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run List<Map>/List<Set> binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native List<Map>/List<Set> run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "List<Map<Int, String>>/List<Set<Int>> leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_handles_captured_closures_core() {
    // Captured closures, including a nested closure with a transitive
    // environment, a named function used as a value and the list combinators
    // all cross the IR boundary. Unsupported shapes keep the established
    // fallback.
    let file = example_path("native_hir_closures.ostrin");
    let expected = "15\nvalue!\n5\n23\nnested \n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let hir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("hir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 3,
        "closure example generated only {ir_functions} IR functions: {report_text}"
    );
    assert_eq!(
        hir_functions, 0,
        "captured closure example fell back to HIR: {report_text}"
    );

    let ir = run(&["--ir", &file]);
    assert!(
        ir.status.success(),
        "closure IR dump failed: {}",
        stderr(&ir)
    );
    let ir_text = stdout(&ir);
    assert!(
        ir_text.contains("ir opaque: 0"),
        "nested closure lowering left an opaque IR node: {ir_text}"
    );
    assert!(
        ir_text.contains("ir violations: 0"),
        "nested closure lowering violated IR invariants: {ir_text}"
    );

    let exe = temp_artifact("native_hir_closures.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run closure binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "closure binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "captured closure leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_handles_named_function_values_and_indirect_calls() {
    // A named function used as a local value can now cross the IR boundary:
    // direct calls through the value and passing it to another function both
    // use the same closure ABI; the captured-closure regression covers
    // environment-backed lambdas separately.
    let file = example_path("native_ir_function_values.ostrin");
    let expected = "5\n10\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let hir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("hir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 3,
        "named function value example generated only {ir_functions} IR functions"
    );
    assert_eq!(
        hir_functions, 0,
        "named function values should not force a HIR fallback: {report_text}"
    );

    let exe = temp_artifact("native_ir_function_values.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run function-value binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        stderr(&native)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "function values leaked: {}",
        stderr(&native)
    );
}

#[test]
fn native_ir_owns_function_values_in_lists_and_record_fields() {
    // This example combines captured functions in List<fn> with a closure in a
    // record field. Both must retain and release their environments in IR/C.
    let file = example_path("native_function_values.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text
            .contains("native-source: examples/native_function_values.ostrin ir=10 hir=0 ast=0")
            && report_text.contains("ast-fallback: 0"),
        "function values should lower fully through IR: {report_text}"
    );

    let exe = temp_artifact("native_function_values_ownership.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native function-values example");
    assert!(
        native.status.success(),
        "native execution failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "function values stored in aggregates leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_handles_concrete_generic_instances() {
    // The generic declaration is lowered once, then specialized into concrete
    // IR for each call: scalar identity, List indexing, recursive calls and
    // Option methods share the same native representation as non-generic code.
    let file = example_path("native_hir_generics.ostrin");
    let expected = "4\nostrin\n42\n27\nloop\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let hir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("hir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert_eq!(
        hir_functions, 0,
        "generic instances unexpectedly fell back to HIR: {report_text}"
    );
    assert!(
        ir_functions >= 6,
        "generic IR example generated only {ir_functions} functions: {report_text}"
    );

    let exe = temp_artifact("native_hir_generics.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run generic HIR binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "generic HIR binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "generic IR binary leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_hir_handles_generic_records_and_enums() {
    // Applied record/enum types keep their HIR spelling (`Pair<Int, String>` /
    // `Maybe<Int>`) while the native backend resolves them to concrete C
    // instances. This specifically exercises generic fields, enum patterns,
    // constructors and methods inside specialized generic bodies.
    let file = example_path("native_generic_types.ostrin");
    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let hir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("hir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        hir_functions >= 3,
        "generic record/enum example generated only {hir_functions} HIR functions"
    );
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let ast_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ast-fallback: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert!(
        ir_functions >= 9,
        "generic record/enum example generated only {ir_functions} IR functions"
    );
    assert_eq!(
        ast_functions, 0,
        "generic record/enum example still uses AST fallback: {report_text}"
    );

    let c = run(&["--emit-c", &file]);
    assert!(c.status.success(), "C emission failed: {}", stderr(&c));
    assert!(
        stdout(&c).contains("Pair__String_Int* __ir_v"),
        "generic record literal did not reach the IR C emitter"
    );

    let exe = temp_artifact("native_generic_types.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run generic record/enum binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "generic record/enum binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "one\n1\n1\ntrue\nhi\n3\n4\nb\n99\n1\n2\n1.5\n"
    );
}

#[test]
fn native_ir_generic_record_quantity_argument_preserves_dimension_and_ownership() {
    let file = temp_source(
        "native-generic-record-quantity",
        r#"record Box<T> { value: T }
fn main() -> Void {
    length_box = Box<Quantity<Length>> { value: 12 m }
    time_box = Box<Quantity<Time>> { value: 3 s }
    print(length_box.value)
    print(time_box.value)
}
"#,
    );
    let expected = "12 m\n3 s\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 1"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI generic Quantity record emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Box__Q_Length") && wasi_source.contains("Box__Q_Time"),
        "WASI C did not preserve distinct Quantity record instances"
    );

    let exe = temp_artifact("native-generic-record-quantity.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run generic Quantity record binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "generic Quantity record ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_ir_handles_generic_methods_with_ir_for_generic_records() {
    // Generic method instances now lower through the IR pending queue,
    // including concrete generic-record returns.
    let file = example_path("native_generic_methods.ostrin");
    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let hir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("hir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let ir_functions = report_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("ir-generated: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    assert_eq!(
        hir_functions, 0,
        "generic method unexpectedly fell back to HIR: {report_text}"
    );
    assert!(
        ir_functions >= 5,
        "generic method example generated only {ir_functions} IR functions: {report_text}"
    );
    assert_eq!(
        report_text.lines().find_map(|line| {
            line.strip_prefix("ast-fallback: ")
                .and_then(|n| n.trim().parse::<usize>().ok())
        }),
        Some(0),
        "generic-receiver trait method calls should be specialized from checker substitutions and generated through IR: {report_text}"
    );

    let c = run(&["--emit-c", &file]);
    assert!(c.status.success(), "C emission failed: {}", stderr(&c));
    assert!(
        stdout(&c).contains("Box__String* __ir_v"),
        "generic method record return did not come from IR"
    );

    let expected = run(&["--run", &file]);
    assert!(
        expected.status.success(),
        "interpreter failed: {}",
        stderr(&expected)
    );
    let exe = temp_artifact("native_generic_methods_ir.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run generic method binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "generic method binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        stdout(&expected).replace("\r\n", "\n")
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "generic method binary leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    // The same prepass must remain valid for the cooperative WASI target.
    // This checks the generated ABI and verifies that the target does not
    // accidentally enable the native-thread runtime.
    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "generic method WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Wrapper__echo__Int")
            && wasi_source.contains("Box__Int__swap_in__String"),
        "WASI C omitted checker-resolved generic method symbols"
    );
    assert!(
        !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "generic method WASI emission unexpectedly enabled native threads"
    );
}

#[test]
fn int_division_truncates_in_both_backends() {
    // The type checker types `Int / Int` as `Int`; the interpreter used to
    // return a Float (7 / 2 -> 3.5), contradicting it.
    let interpreted = run(&["--run", &example_path("int_division.ostrin")]);
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), "3\n3\n");

    let exe = temp_artifact("int_division.exe");
    let compile = run(&[
        "--compile",
        "--out",
        &exe,
        &example_path("int_division.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    let native = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "3\n3\n"
    );
}

#[test]
fn native_backend_quantities_match_the_interpreter() {
    // Dimension is static, the unit is a runtime string (as in the
    // interpreter): mixed-unit addition, dimensionless division returning a
    // Float, a generic `<D: Dimension>` function, compound units built at
    // runtime (`m/s`, `kg*m/s*m/s`), comparisons across units, `as`,
    // `within`, `approximately`, unary minus and scalar/Quantity math, plus
    // `shapes.ostrin`: an `impl` on an enum, a list of enums and `to_string()`.
    for file in [
        "physics.ostrin",
        "native_units.ostrin",
        "shapes.ostrin",
        "unit_algebra.ostrin",
    ] {
        let interpreted = run(&["--run", &example_path(file)]);
        assert!(
            interpreted.status.success(),
            "interpreter failed on {file}: {}",
            stderr(&interpreted)
        );
        let expected = stdout(&interpreted).replace("\r\n", "\n");

        let exe = temp_artifact(&format!("{file}.exe"));
        let compile = run(&["--compile", "--out", &exe, &example_path(file)]);
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(
            compile.status.success(),
            "compile failed for {file}: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe).output().unwrap();
        let _ = fs::remove_file(&exe);
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected,
            "output mismatch for {file}"
        );
    }

    let report = run(&["--native-type-report", &example_path("native_units.ostrin")]);
    assert!(
        report.status.success(),
        "report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let source_line = report_text
        .lines()
        .find(|line| line.starts_with("native-source: examples/native_units.ostrin "))
        .expect("native_units must have a per-source report");
    let ir_count = source_line
        .split_whitespace()
        .find_map(|field| field.strip_prefix("ir=")?.parse::<usize>().ok())
        .expect("native_units report must include an IR count");
    assert!(
        ir_count >= 3,
        "quantity arithmetic regressed to the legacy backend: {source_line}"
    );

    let shapes_report = run(&["--native-type-report", &example_path("shapes.ostrin")]);
    assert!(
        shapes_report.status.success(),
        "shapes report failed: {}",
        stderr(&shapes_report)
    );
    assert!(
        stdout(&shapes_report)
            .lines()
            .any(|line| line == "native-source: examples/shapes.ostrin ir=3 hir=0 ast=0"),
        "managed Quantity enum payloads did not cross the IR ownership boundary: {}",
        stdout(&shapes_report)
    );
}

#[test]
fn native_trait_defaults_are_lowered_to_ir() {
    let report = run(&[
        "--native-type-report",
        &example_path("native_trait_defaults.ostrin"),
    ]);
    assert!(
        report.status.success(),
        "trait-default report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text
            .contains("native-source: examples/native_trait_defaults.ostrin ir=6 hir=0 ast=0"),
        "trait defaults regressed to the legacy backend: {report_text}"
    );
    let emitted = run(&["--emit-c", &example_path("native_trait_defaults.ostrin")]);
    assert!(
        emitted.status.success(),
        "C emission failed: {}",
        stderr(&emitted)
    );
    assert!(
        stdout(&emitted).contains(".vtable->greeting(")
            && stdout(&emitted).contains(".vtable->shout("),
        "dyn dispatch was not emitted from the typed IR: {}",
        stdout(&emitted)
    );

    let file = example_path("native_trait_defaults.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let exe = temp_artifact("native_trait_defaults_dyn_ir.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .unwrap_or_else(|error| panic!("failed to run compiled binary '{exe}': {error}"));
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native binary failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        stdout(&interpreted).replace("\r\n", "\n"),
        "native dyn dispatch should match the interpreter"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dyn dispatch leaked a payload: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn hir_ir_preserve_checker_approved_dyn_argument_coercions() {
    let hir = run(&["--hir", &example_path("native_trait_defaults.ostrin")]);
    assert!(hir.status.success(), "HIR failed: {}", stderr(&hir));
    let hir_text = stdout(&hir);
    assert!(
        hir_text.contains("dyn<dyn Named>(Dog {"),
        "HIR did not preserve the Dog-to-dyn argument coercion: {hir_text}"
    );
    assert!(
        hir_text.contains("dyn<dyn Named>(Cat {"),
        "HIR did not preserve the Cat-to-dyn argument coercion: {hir_text}"
    );

    let ir = run(&["--ir", &example_path("native_trait_defaults.ostrin")]);
    assert!(ir.status.success(), "IR failed: {}", stderr(&ir));
    let ir_text = stdout(&ir);
    assert!(ir_text.contains("dyn_box %1:Dog -> dyn Named"), "{ir_text}");
    assert!(ir_text.contains("dyn_box %6:Cat -> dyn Named"), "{ir_text}");
    assert!(
        ir_text.contains("dyn_box %11:Box<Int> -> dyn Named"),
        "generic record boxing was not preserved as a typed IR operation: {ir_text}"
    );
    assert!(
        ir_text.contains("dyn_call Named %0.greeting()")
            && ir_text.contains("dyn_call Named %0.shout()"),
        "dynamic trait method calls were not preserved as typed IR operations: {ir_text}"
    );
    assert!(
        ir_text.contains("ir violations: 0"),
        "IR verifier rejected the typed dyn boxing operation: {ir_text}"
    );
}

#[test]
fn native_ir_emitter_handles_scalar_quantities() {
    let file = temp_source(
        "native-ir-quantities.ostrin",
        "fn main() -> Void {\n    d = 1500 m\n    print(d within (1 km to 2 km))\n    print(d approximately 1499 m tolerance 2 m)\n    print(-d)\n    print(d as km)\n    print(d + 500 m)\n    print(d.to_string())\n}\n",
    );
    let expected = "true\ntrue\n-1500 m\n1.5 km\n2000 m\n1500 m\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 1"), "{report_text}");
    assert!(report_text.contains("hir-generated: 0"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let exe = temp_artifact("native-ir-quantities.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("run quantity binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "quantity IR path leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_quantity_array_record_field_preserves_unit_and_ownership() {
    let file = fixture_path("native_ir_quantity_array_record_field.ostrin");
    let expected = "[1, 2, 3] m\n[2, 3] m\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 1"), "{report_text}");
    assert!(report_text.contains("hir-generated: 0"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("struct Spectrum")
            && wasi_source.contains("static void ostrin_drop_Spectrum")
            && wasi_source.contains("ostrin_release((void*)(value->values))"),
        "WASI C omitted Array record-field ownership: {wasi_source}"
    );

    let exe = temp_artifact("native-ir-quantity-array-record-field.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run quantity-array record-field binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "quantity-array record field leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_quantity_array_argument_return_alias_preserves_unit_and_ownership() {
    let file = temp_source(
        "native-quantity-array-argument-return-alias.ostrin",
        "fn identity(values: Array<Quantity<Length>>) -> Array<Quantity<Length>> {\n    values\n}\n\nfn main() -> Void {\n    original = array([1 m, 2 m, 3 m])\n    returned = identity(original)\n    print(original)\n    print(returned)\n    print(returned[1 until 3])\n}\n",
    );
    let expected = "[1, 2, 3] m\n[1, 2, 3] m\n[2, 3] m\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 2"), "{report_text}");
    assert!(report_text.contains("hir-generated: 0"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("struct Array_Float") && wasi_source.contains("ostrin_qa_tag"),
        "WASI C omitted quantity-array ownership or unit-tag helpers"
    );

    let exe = temp_artifact("native-quantity-array-argument-return-alias.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run quantity-array argument/return binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "quantity-array argument/return alias leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_quantity_array_compound_units_release_owned_labels() {
    // Array<Quantity<D>> stores one shared unit label. A result such as
    // `m/s` comes from unit_combine and must be owned by the array, while a
    // slice borrows that same label. The native path must retain/release both
    // references without leaking or freeing the label twice.
    let file = temp_source(
        "native-quantity-array-unit-ownership.ostrin",
        "fn main() -> Void {\n    distances = array([1 m, 2 m, 3 m])\n    speeds = distances / (1 s)\n    sliced = speeds[0 until 2]\n    print(sliced)\n}\n",
    );
    let expected = "[1, 2] m/s\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 1"), "{report_text}");
    assert!(report_text.contains("hir-generated: 0"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("struct Array_Float {"),
        "WASI source omitted the Array<Float> backing runtime"
    );
    assert!(
        wasi_source.contains("Array_Float_alloc("),
        "WASI source omitted Array<Float> allocation support"
    );

    let exe = temp_artifact("native-quantity-array-unit-ownership.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run quantity-array ownership binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(native.status.success(), "native binary failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "quantity-array unit ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_quantity_list_escape_retains_array_unit_labels() {
    // `Array<Quantity<D>>.to_list()` copies the array's unit pointer into
    // each by-value `Qty`. The list must retain that label before the array
    // is released; otherwise a dynamically combined unit (such as `m^2`)
    // becomes a dangling pointer and native output diverges from the
    // interpreter.
    let file = temp_source(
        "native-quantity-list-escape.ostrin",
        "fn main() -> Void {\n    values = array([1 m, 2 m]) * array([1 m, 2 m])\n    escaped = values.to_list()\n    print(escaped)\n}\n",
    );
    let expected = "[1 m^2, 4 m^2]\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 1"), "{report_text}");
    assert!(report_text.contains("hir-generated: 0"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("List_Q_Length_drop")
            && wasi_source.contains("ostrin_qty_retain(list->items[i])")
            && wasi_source.contains("ostrin_qty_release(list->items[i])"),
        "WASI source omitted quantity-list label ownership"
    );

    let exe = temp_artifact("native-quantity-list-escape.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run quantity-list escape binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "quantity-list unit label leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_quantity_scalar_escape_retains_array_unit_labels() {
    // A scalar reduction returns a Qty by value.  Its unit label must be
    // retained before the source array is released, otherwise a dynamic unit
    // such as m/s becomes dangling at the next scalar consumer.
    let file = temp_source(
        "native-quantity-scalar-escape.ostrin",
        "fn id(q: Quantity<Length / Time>) -> Quantity<Length / Time> {\n    q\n}\nfn main() -> Void {\n    values = array([1 m, 2 m, 3 m]) / (1 s)\n    peak = values.max()\n    escaped = id(peak)\n    print(escaped)\n}\n",
    );
    let expected = "3 m/s\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 2"), "{report_text}");
    assert!(report_text.contains("hir-generated: 0"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_qty_from_borrowed")
            && wasi_source.contains("ostrin_qty_retain")
            && wasi_source.contains("ostrin_qty_release"),
        "WASI C omitted scalar Quantity ownership helpers"
    );

    let exe = temp_artifact("native-quantity-scalar-escape.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run quantity scalar escape binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "scalar Quantity unit label leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_quantity_phi_escape_retains_array_unit_labels() {
    // Both branches produce owned scalar quantities from arrays. The selected
    // value must survive the branch merge and the arrays' last-use cleanup.
    let file = temp_source(
        "native-quantity-phi-escape.ostrin",
        r#"fn choose(flag: Bool, left: Quantity<Length / Time>, right: Quantity<Length / Time>) -> Quantity<Length / Time> {
    if flag { left } else { right }
}
fn loop_choose(first: Quantity<Length / Time>, second: Quantity<Length / Time>) -> Quantity<Length / Time> {
    mut selected = first
    mut index = 0
    while index < 2 {
        selected = second
        index = index + 1
    }
    selected
}
fn main() -> Void {
    slow = (array([1 m, 2 m, 3 m]) / (1 s)).max()
    fast = (array([4 m, 5 m, 6 m]) / (1 s)).max()
    print(choose(true, slow, fast))
    print(choose(false, slow, fast))
    print(loop_choose(slow, fast))
}
"#,
    );
    let expected = "3 m/s\n6 m/s\n6 m/s\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 3"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("ostrin_qty_retain") && stdout(&wasi).contains("ostrin_qty_release"),
        "WASI C omitted scalar Quantity ownership helpers"
    );

    let exe = temp_artifact("native-quantity-phi-escape.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run quantity Phi escape binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "scalar Quantity Phi ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_quantity_record_field_owns_dynamic_unit_label() {
    let file = temp_source(
        "native-quantity-record-field.ostrin",
        r#"record Peak {
    value: Quantity<Length / Time>
}
fn main() -> Void {
    speed = (array([1 m, 2 m, 3 m]) / (1 s)).max()
    peak = Peak { value: speed }
    print(peak.value)
}
"#,
    );
    let expected = "3 m/s\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 1"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_qty_retain")
            && wasi_source.contains("ostrin_qty_release(value->value);"),
        "WASI C omitted typed Quantity ownership in the record destructor"
    );

    let exe = temp_artifact("native-quantity-record-field.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Quantity record ownership binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Quantity record ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_option_quantity_owns_dynamic_unit_label() {
    let file = temp_source(
        "native-option-quantity.ostrin",
        r#"fn maybe(flag: Bool) -> Option<Quantity<Length / Time>> {
    if flag {
        Some((array([1 m, 2 m, 3 m]) / (1 s)).max())
    } else {
        None
    }
}
fn main() -> Void {
    match maybe(true) {
        Some(value) => print(value),
        None => print("none"),
    }
    match maybe(false) {
        Some(value) => print(value),
        None => print("none"),
    }
}
"#,
    );
    let expected = "3 m/s\nnone\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 2"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_qty_retain") && wasi_source.contains("ostrin_qty_release"),
        "WASI C omitted typed Quantity ownership for Option payloads"
    );

    let exe = temp_artifact("native-option-quantity.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Option<Quantity> ownership binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Option<Quantity> ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_result_quantity_owns_dynamic_unit_label() {
    let file = temp_source(
        "native-result-quantity.ostrin",
        r#"fn maybe(flag: Bool) -> Result<Quantity<Length / Time>, String> {
    if flag {
        Ok((array([1 m, 2 m, 3 m]) / (1 s)).max())
    } else {
        Err("unavailable")
    }
}
fn maybe_nested(flag: Bool) -> Result<Option<Quantity<Length / Time>>, String> {
    if flag {
        Ok(Some((array([1 m, 2 m, 3 m]) / (1 s)).max()))
    } else {
        Err("unavailable")
    }
}
fn empty_nested() -> Result<Option<Quantity<Length / Time>>, String> {
    Ok(None)
}
fn main() -> Void {
    match maybe(true) {
        Ok(value) => print(value),
        Err(error) => print(error),
    }
    match maybe(false) {
        Ok(value) => print(value),
        Err(error) => print(error),
    }
    nested_some = maybe_nested(true)
    nested_error = maybe_nested(false)
    nested_none = empty_nested()
    print("nested results returned")
}
"#,
    );
    let expected = "3 m/s\nunavailable\nnested results returned\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR lowering failed: {}", stderr(&ir));
    let ir_text = stdout(&ir);
    assert!(
        ir_text.to_ascii_lowercase().contains("phi"),
        "managed Result error branch did not produce a Phi in IR: {ir_text}"
    );

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 4"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_qty_retain") && wasi_source.contains("ostrin_qty_release"),
        "WASI C omitted typed Quantity ownership for Result payloads"
    );

    let exe = temp_artifact("native-result-quantity.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Result<Quantity> ownership binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Result<Quantity> ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let ast_exe = temp_artifact("native-result-quantity-ast.exe");
    let ast_compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args(["--compile", "--leak-check", "--out"])
        .arg(&ast_exe)
        .arg(&file)
        .env("OSTRIN_NO_IR_CODEGEN", "1")
        .env("OSTRIN_NO_HIR_CODEGEN", "1")
        .output()
        .expect("compile Result<Quantity> through the legacy AST backend");
    assert!(
        ast_compile.status.success(),
        "legacy AST compile failed: {}",
        String::from_utf8_lossy(&ast_compile.stderr)
    );
    let ast_native = Command::new(&ast_exe)
        .output()
        .expect("run legacy AST Result<Quantity> binary");
    let _ = fs::remove_file(&ast_exe);
    let _ = fs::remove_file(&file);
    assert!(
        ast_native.status.success(),
        "legacy AST binary failed: {}",
        String::from_utf8_lossy(&ast_native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&ast_native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&ast_native.stderr).contains("live_allocations=0"),
        "legacy AST Result<Quantity> ownership leaked: {}",
        String::from_utf8_lossy(&ast_native.stderr)
    );
}

#[test]
fn native_codegen_rejects_unknown_spawn_result_without_panicking() {
    // An unknown call at the end of a spawn body makes its result Unknown.
    // The checker rejects the name, and native lowering must do the same
    // instead of panicking while naming Task<T>.
    let file = temp_source(
        "native-unknown-spawn-result.ostrin",
        "fn main() -> Void {\n    task = spawn { rint(\"x\") }\n}\n",
    );
    let checked = run(&["--check", &file]);
    assert!(
        stderr(&checked).contains("OSTRIN-E1049"),
        "{}",
        stderr(&checked)
    );

    for mode in ["--native-type-report", "--emit-c"] {
        let out = run(&[mode, &file]);
        let diagnostic = stderr(&out);
        assert!(!out.status.success(), "{mode} accepted an unresolved call");
        assert!(
            !diagnostic.contains("panicked"),
            "{mode} panicked on an unknown task payload: {diagnostic}"
        );
        assert!(
            diagnostic.contains("Undefined name 'rint'")
                || diagnostic.contains("unknown function 'rint'"),
            "{mode} omitted the native diagnostic: {diagnostic}"
        );
    }
    let _ = fs::remove_file(file);
}

#[test]
fn native_list_of_quantity_arrays_matches_interpreter_and_wasi() {
    let file = temp_source(
        "native-list-quantity-arrays.ostrin",
        "fn main() -> Void {\n    first = array([1 m, 2 m]) / (1 s)\n    second = array([3 m, 4 m]) / (1 s)\n    grouped: List<Array<Quantity<Length / Time>>> = [first, second]\n    print(grouped.length())\n    print(grouped[0])\n    print(grouped[1])\n}\n",
    );
    let expected = "2\n[1, 2] m/s\n[3, 4] m/s\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        report.status.success(),
        "native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ir-generated: 1"), "{report_text}");
    assert!(report_text.contains("hir-generated: 0"), "{report_text}");
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("struct List_Array_Float {"),
        "WASI source omitted List<Array<Quantity<D>>> runtime"
    );
    assert!(
        wasi_source.contains("struct Array_Float {"),
        "WASI source omitted Array<Quantity<D>> backing runtime"
    );
    assert!(
        wasi_source.contains("ostrin_qa_tag_owned"),
        "WASI source omitted owned quantity-array unit tagging"
    );

    let exe = temp_artifact("native-list-quantity-arrays.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run list quantity-array binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "list quantity-array ownership leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_backend_monomorphizes_one_list_struct_per_element_type() {
    let out = run(&["--emit-c", &example_path("native_lists.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let source = stdout(&out);
    for struct_name in ["List_Int", "List_Point", "List_String"] {
        assert_eq!(
            source.matches(&format!("struct {struct_name} {{")).count(),
            1,
            "expected exactly one '{struct_name}' definition: {source}"
        );
    }
}

#[test]
fn cli_exposes_help_and_version() {
    let version = run(&["--version"]);
    assert!(version.status.success());
    assert!(stdout(&version).contains(concat!("ostrinc ", env!("CARGO_PKG_VERSION"))));

    let help = run(&["--help"]);
    assert!(help.status.success());
    assert!(stdout(&help).contains("--json"));
    assert!(stdout(&help).contains("--check"));
    assert!(stdout(&help).contains("--symbols"));
    assert!(stdout(&help).contains("--members"));
    assert!(stdout(&help).contains("--types"));
    assert!(stdout(&help).contains("--effect-report"));
    assert!(stdout(&help).contains("--require-closed-effects"));
    assert!(stdout(&help).contains("--provenance-report"));
    assert!(stdout(&help).contains("--project"));
    assert!(stdout(&help).contains("--native-threads"));
    assert!(stdout(&help).contains("wasm32-wasi"));
}

#[test]
fn experimental_effect_report_exposes_measurement_and_io_sites() {
    let out = run(&[
        "--effect-report",
        &example_path("measurement_scalar.ostrin"),
    ]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("effect-report: experimental conservative typed effect inference"));
    assert!(
        text.contains("measurement"),
        "missing measurement effect: {text}"
    );
    assert!(text.contains("io"), "missing IO effect from print: {text}");
    assert!(text.contains("std.measurements::standard"));

    let json = run(&[
        "--effect-report",
        "--json",
        &example_path("measurement_scalar.ostrin"),
    ]);
    assert!(json.status.success(), "stderr: {}", stderr(&json));
    let json_text = stdout(&json);
    assert!(json_text.contains("\"schema\":\"ostrin.effect-report/v0\""));
    assert!(json_text.contains("\"conservative\":true"));
    assert!(json_text.contains("\"effect_kinds\":["));
    assert!(json_text.contains("\"function_effects\":{") && json_text.contains("\"main\":["));
    assert!(json_text.contains("\"effect\":\"measurement\""));
}

#[test]
fn experimental_effect_report_separates_filesystem_external_and_console_io() {
    let file = temp_source(
        "effects-host-boundaries.ostrin",
        "fn read_data(path: String) -> Result<String, String> { read_file(path) }\n\
         fn read_via_wrapper(path: String) -> Result<String, String> { read_data(path) }\n\
         fn exists(path: String) -> Bool { file_exists(path) }\n\
         fn print_message() -> Void { print(\"status\") }\n\
         fn process_args() -> List<String> { args() }\n\
         fn read_environment(name: String) -> Option<String> { env(name) }\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    for function in ["read_data", "read_via_wrapper", "exists"] {
        assert_eq!(
            report["function_effects"][function],
            serde_json::json!(["filesystem"]),
            "{function} must be classified as filesystem access"
        );
    }
    assert_eq!(
        report["function_effects"]["print_message"],
        serde_json::json!(["io"])
    );
    for function in ["process_args", "read_environment"] {
        assert_eq!(
            report["function_effects"][function],
            serde_json::json!(["external"]),
            "{function} must be classified as a process environment observation"
        );
    }
    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("effects: filesystem"));
    assert!(stdout(&hir).contains("effects: external"));
    assert!(stdout(&hir).contains("hir violations: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("effects: filesystem"));
    assert!(stdout(&ir).contains("effects: external"));
    assert!(stdout(&ir).contains("ir violations: 0"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_report_respects_local_functions_shadowing_effectful_builtins() {
    let file = temp_source(
        "effects-local-builtin-shadowing.ostrin",
        r#"fn read_file(path: String) -> String { println("local implementation")
    path
}
fn print(value: String) -> Void { }
fn main() -> Void {
    contents = read_file("data")
    print(contents)
}
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert_eq!(
        report["function_effects"]["read_file"],
        serde_json::json!(["io"]),
        "the local read_file body should retain its actual println effect"
    );
    assert_eq!(
        report["function_effect_signatures"]["print"]["effects"],
        serde_json::json!([]),
        "the local print function should not inherit the builtin's IO effect"
    );
    assert_eq!(
        report["function_effects"]["main"],
        serde_json::json!(["io"]),
        "main should inherit only the local read_file implementation's IO row"
    );
    assert!(
        !report["effect_kinds"]
            .as_array()
            .is_some_and(|effects| effects.iter().any(|effect| effect == "filesystem")),
        "a locally resolved read_file call must not be classified as filesystem IO"
    );

    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("fn main() -> Void\n  effects: io"));
    assert!(stdout(&hir).contains("hir violations: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("fn main() -> Void\n  effects: io"));
    assert!(stdout(&ir).contains("ir violations: 0"));
    let _ = fs::remove_file(file);
}

#[test]
fn dimensional_measurement_native_smoke_matches_interpreter_and_wasi() {
    let file = example_path("measurement_quantity_native_smoke.ostrin");
    let expected = "24 m\n1\n0.4\n0 m\n0\nLength*Time\n0.8246211251235323\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "dimensional Measurement interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "dimensional Measurement IR lowering failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_quantity_native_smoke.ostrin ir=1 hir=0 ast=0")
            && report_text.contains("ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "dimensional Measurement native smoke must lower main through IR with no type divergence: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "dimensional Measurement WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    for marker in [
        "std_measurements__Measurement__Q_Length",
        "std_measurements__Measurement__Q_Length_Time",
        "ostrin_drop_std_measurements__Measurement__Q_Length",
    ] {
        assert!(
            wasi_source.contains(marker),
            "dimensional Measurement WASI ownership marker {marker} is missing"
        );
    }

    let exe = temp_artifact("measurement-quantity-native-smoke.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "dimensional Measurement native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run dimensional Measurement binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "dimensional Measurement native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dimensional Measurement leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn dimensional_measurement_lab_matches_interpreter_and_native() {
    let file = example_path("measurement_lab.ostrin");
    let expected = "exact zero uncertainty (m) = 0\nunknown reading = sensor offline\nshared readings\n8 m\nstandard uncertainty (m) = 0.2\nproduct dimension = Length^2\nproduct contribution\n8000 cm^2\nproduct standard uncertainty = 0.8\nsame-source ratio = 1 ± 0\ncross-dimension ratio = 5 m/s\nspeed dimension = Length*Time^-1\nspeed standard uncertainty (m/s) = 0.5024937810560445\ndimensionless scalar covariance\nsum variance = 7\nsum uncertainty = 2.6458\ndimensioned source correlation\nproduct dimension = Length*Time\nproduct standard uncertainty = 0.6082762530298219\ninvalid correlation diagonal = correlation matrix diagonal must equal one\nmissing correlation source = correlation model is missing a measurement source id\nnear-perfect contributions\nnear-length = 10000000000000000\nnear-time = -10000000000000000\nrounded perfect correlation = correlation coefficient is numerically unresolved\nunit-conversion cancellation = correlated measurement uncertainty is numerically unresolved after unit conversion\n";
    let analytic_uncertainty = (0.3_f64.powi(2) + 0.4_f64.powi(2) + 2.0 * 0.5 * 0.3 * 0.4).sqrt();
    assert!((analytic_uncertainty - 0.608_276_253_029_821_9).abs() < 1e-15);
    // The exact coherent residual is 128/100 = 32/25 metres.
    let exact_sigma_difference_cm = 1_000_000_000_000_000_256_i128 - 1_000_000_000_000_000_128_i128;
    assert_eq!(exact_sigma_difference_cm, 128);
    let exact_residual_meters = (exact_sigma_difference_cm, 100_i128);
    assert_eq!(exact_residual_meters, (128, 100));
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "dimensional Measurement Lab interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "dimensional correlation type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("examples/measurement_lab.ostrin ir=")
            && report_text.contains("ast=0")
            && report_text.contains("ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "dimensioned correlation must lower without AST fallback or type divergence: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "dimensioned correlation WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("std_measurements__SourceCorrelation")
            && wasi_source.contains("correlation matrix diagonal must equal one"),
        "dimensioned correlation WASI output omitted its concrete model or validation path"
    );

    let exe = temp_artifact("measurement-lab.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "dimensional Measurement Lab native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run dimensional Measurement Lab binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "dimensional Measurement Lab native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dimensional Measurement Lab leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn pendulum_calibration_workflow_matches_interpreter_native_and_wasi_emission() {
    let work =
        std::env::temp_dir().join(format!("ostrin_pendulum_workflow_{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).expect("failed to create pendulum workflow input directory");
    let source = example_path("viz_pendulum_calibration.ostrin");
    let staged_source = work.join("viz_pendulum_calibration.ostrin");
    fs::copy(&source, &staged_source).expect("failed to stage pendulum source");
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../experiments/pendulum-calibration.inputs.json");
    fs::copy(&data, work.join("data.json")).expect("failed to stage pendulum input snapshot");
    let backend = run(&["--native-type-report", &source]);
    assert!(backend.status.success(), "{}", stderr(&backend));
    assert!(
        stdout(&backend).contains("examples/viz_pendulum_calibration.ostrin ir=9 hir=2 ast=0")
            && stdout(&backend).contains("ast-fallback: 0")
            && stdout(&backend).contains("divergences: 0"),
        "the dimensional workflow must preserve its typed backend profile: {}",
        stdout(&backend)
    );
    let expected = "workflow = dimensional pendulum calibration; synthetic data\n\
observations = 6, repeatability sources = 12, shared sources = 2\n\
fit: T² = 4.025 L + 0.0006 s²; R² = 0.999979\n\
g = 9.8084 m/s²; linearized standard uncertainty = 0.0485 m/s²\n\
shared-source correlation (ruler zero, clock zero) = 0.2\n\
independent variance contribution = 0.04826689993418455 m/s²\n";

    let interpreted = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .current_dir(&work)
        .arg("--run")
        .arg(&staged_source)
        .output()
        .expect("failed to run pendulum workflow in the interpreter");
    assert!(
        interpreted.status.success(),
        "pendulum workflow interpreter failed: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    let interpreted_stdout = String::from_utf8_lossy(&interpreted.stdout).replace("\r\n", "\n");
    let (interpreted_report, interpreted_svg) = interpreted_stdout
        .split_once("<svg")
        .expect("pendulum workflow should render the fit and input table as SVG");
    assert_eq!(interpreted_report, expected);
    assert!(interpreted_svg.contains("Pendulum calibration · linearized model"));
    assert!(interpreted_svg.contains("Synthetic pendulum calibration inputs"));
    assert!(
        interpreted_svg.contains("0.0021"),
        "the input table must include both repeatability and shared clock-offset uncertainty in u(T)"
    );
    assert!(interpreted_svg.contains("data-table-row=\"5\""));

    let wasi_c = work.join("pendulum-wasi.c");
    let wasi_emit = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .current_dir(&work)
        .args(["--emit-c", "--target", "wasm32-wasi", "--out"])
        .arg(&wasi_c)
        .arg(&staged_source)
        .output()
        .expect("failed to emit pendulum workflow for WASI");
    assert!(
        wasi_emit.status.success(),
        "pendulum workflow WASI emission failed: {}",
        String::from_utf8_lossy(&wasi_emit.stderr)
    );
    let wasi_source = fs::read_to_string(&wasi_c).expect("missing emitted WASI C source");
    assert!(wasi_source.contains("data.json"));

    let exe = work.join(if cfg!(windows) {
        "pendulum-native.exe"
    } else {
        "pendulum-native"
    });
    let exe_text = exe.to_string_lossy().to_string();
    let native_compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .current_dir(&work)
        .args(["--compile", "--leak-check", "--out", &exe_text])
        .arg(&staged_source)
        .output()
        .expect("failed to compile pendulum workflow natively");
    if skip_if_no_c_compiler(&native_compile) {
        let _ = fs::remove_dir_all(&work);
        return;
    }
    assert!(
        native_compile.status.success(),
        "pendulum workflow native compile failed: {}",
        String::from_utf8_lossy(&native_compile.stderr)
    );
    for repeat in 0..8 {
        let native = Command::new(&exe)
            .current_dir(&work)
            .output()
            .expect("failed to run native pendulum workflow");
        assert!(
            native.status.success(),
            "pendulum workflow native run {repeat} failed with status {}:\nstdout:\n{}\nstderr:\n{}",
            native.status,
            String::from_utf8_lossy(&native.stdout),
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            interpreted_stdout,
            "interpreter and native figure/report should match byte-for-byte on run {repeat}"
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "pendulum workflow run {repeat} leaked: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }

    let fixture: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&data).expect("read pendulum fixture"))
            .expect("parse pendulum fixture");
    assert!(fixture["parameters"].get("length_m_1").is_none());
    assert!(fixture["parameters"].get("period_s_1").is_none());
    let mut shortened = fixture.clone();
    // Independent analytical case: T^2 = 4 L, so g = pi^2.
    shortened["parameters"]["length_m"] = serde_json::json!([1.0, 4.0, 9.0]);
    shortened["parameters"]["period_s"] = serde_json::json!([2.0, 4.0, 6.0]);
    fs::write(work.join("data.json"), shortened.to_string()).expect("stage three-row arrays");
    let short_interpreted = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .current_dir(&work)
        .arg("--run")
        .arg(&staged_source)
        .output()
        .expect("interpret three-row arrays");
    let short_native = Command::new(&exe)
        .current_dir(&work)
        .output()
        .expect("run three-row arrays");
    assert!(short_interpreted.status.success() && short_native.status.success());
    let short_stdout = String::from_utf8_lossy(&short_native.stdout).replace("\r\n", "\n");
    assert_eq!(
        short_stdout,
        String::from_utf8_lossy(&short_interpreted.stdout).replace("\r\n", "\n")
    );
    assert!(
        short_stdout.contains("observations = 3, repeatability sources = 6, shared sources = 2\n")
    );
    assert!(
        short_stdout.contains("g = 9.8696 m/s²;"),
        "array values must determine the analytical result: {short_stdout}"
    );
    assert!(short_stdout.contains("<svg") && short_stdout.contains("data-table-row=\"2\""));
    assert!(!short_stdout.contains("data-table-row=\"5\""));
    assert!(String::from_utf8_lossy(&short_native.stderr).contains("live_allocations=0"));

    let mut oversized = fixture.clone();
    oversized["parameters"]["length_m"] = serde_json::json!(vec![0.5; 32]);
    oversized["parameters"]["period_s"] = serde_json::json!(vec![1.4; 32]);
    fs::write(work.join("data.json"), oversized.to_string()).expect("stage too many source pairs");

    for (field, invalid, expected) in [
        (
            "/parameters",
            oversized["parameters"].clone(),
            "input error: covariance profile supports at most 31 paired readings\n",
        ),
        (
            "/parameters/length_repeat_sigma_m",
            serde_json::json!(-0.1),
            "input error: standard uncertainties must be non-negative\n",
        ),
        (
            "/parameters/ruler_clock_zero_correlation",
            serde_json::json!(1.1),
            "input error: shared-source correlation must be between -1 and 1\n",
        ),
        (
            "/parameters/length_m/2",
            serde_json::json!(-0.45),
            "input error: all lengths and periods must be finite and positive\n",
        ),
        (
            "/parameters/length_m",
            serde_json::json!("not an array"),
            "input error: length_m must be a numeric array\n",
        ),
        (
            "/parameters/length_m/2",
            serde_json::json!("not a number"),
            "input error: length_m must be a numeric array\n",
        ),
        (
            "/parameters/period_s",
            serde_json::json!([1.0, 2.0]),
            "input error: provide at least three paired length and period readings\n",
        ),
    ] {
        let mut changed = fixture.clone();
        *changed
            .pointer_mut(field)
            .expect("invalid-case path exists") = invalid;
        fs::write(work.join("data.json"), changed.to_string()).expect("stage invalid fixture");
        for (mut command, native) in [
            (
                {
                    let mut command = Command::new(env!("CARGO_BIN_EXE_ostrinc"));
                    command.arg("--run").arg(&staged_source);
                    command
                },
                false,
            ),
            (Command::new(&exe), true),
        ] {
            let result = command
                .current_dir(&work)
                .output()
                .expect("run invalid pendulum input");
            assert!(
                result.status.success(),
                "{field}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&result.stdout).replace("\r\n", "\n"),
                expected
            );
            if native {
                assert!(
                    String::from_utf8_lossy(&result.stderr).contains("live_allocations=0"),
                    "{field}: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
        }
    }

    fs::remove_file(work.join("data.json")).expect("failed to remove pendulum input snapshot");
    let missing_interpreter = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .current_dir(&work)
        .arg("--run")
        .arg(&staged_source)
        .output()
        .expect("failed to check missing pendulum input in the interpreter");
    assert!(missing_interpreter.status.success());
    assert!(
        String::from_utf8_lossy(&missing_interpreter.stdout).trim_end()
            == "input error: could not read data.json",
        "interpreter should report a stable missing-input error: {}",
        String::from_utf8_lossy(&missing_interpreter.stdout)
    );
    let missing_native = Command::new(&exe)
        .current_dir(&work)
        .output()
        .expect("failed to check missing pendulum input in the native binary");
    assert!(missing_native.status.success());
    assert!(
        String::from_utf8_lossy(&missing_native.stdout).trim_end()
            == "input error: could not read data.json",
        "native binary should report a stable missing-input error: {}",
        String::from_utf8_lossy(&missing_native.stdout)
    );
    assert!(
        String::from_utf8_lossy(&missing_native.stderr).contains("live_allocations=0"),
        "missing-input native path leaked: {}",
        String::from_utf8_lossy(&missing_native.stderr)
    );
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn dimensional_measurement_full_surface_matches_native_and_wasi() {
    let file = example_path("measurement_quantity_direct_shape.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "direct Measurement<Quantity> interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        "12 m\nLength\n0.02\nLength\n0\nunknown dimensional uncertainty = sensor offline\nLength\n0.2\n20 cm\n0.2\n24 m\n40 cm\n1\nLength\n0.4\n2\n0.28284271247461906\noverflowing dimensional uncertainty = measurement uncertainty overflowed\nLength^2\nLength\nLength^2\n0.8\nLength*Time\n0.2\n0.6000000000000001\n0.632455532033676\n1\n0\ndimensionless quantity quotient = dimensionless quotient requires div_quantity_same\n0.03535533905932738\nLength*Time^-1\n5\n0.05\n-0.5\nLength*Time^-1\n0.5024937810560445\nzero dimensional denominator = measurement division by zero\n0 m\n0 cm\n0\nchanged dimensional source sigma = measurement source id was reused with a different dimension or sigma\nnegative dimensional sigma = measurement sigma must be non-negative\nempty dimensional source id = measurement source id must not be empty\nnon-finite dimensional value = measurement value must be finite\nnon-finite dimensional sigma = measurement sigma must be finite\n"
    );

    let native = run(&["--native-type-report", &file]);
    assert!(
        native.status.success(),
        "the full dimensional Measurement surface should lower through IR: {}",
        stderr(&native)
    );
    let report = stdout(&native);
    assert!(
        report.contains("examples/measurement_quantity_direct_shape.ostrin ir=1 hir=0 ast=0")
            && report.contains("ast-fallback: 0")
            && report.contains("divergences: 0"),
        "direct Measurement<Quantity> must lower main through IR with no type divergence: {report}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "direct Measurement<Quantity> WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("std_measurements__Measurement__Q_Length"),
        "direct Measurement<Quantity> WASI output omitted its concrete measurement type"
    );

    let exe = temp_artifact("measurement-quantity-direct-shape.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "direct Measurement<Quantity> native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run direct Measurement<Quantity> binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "direct Measurement<Quantity> native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        stdout(&interpreted).replace("\r\n", "\n")
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "direct Measurement<Quantity> leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn generic_dimensional_measurement_wrapper_matches_native_and_wasi() {
    let file = example_path("measurement_quantity_shape.ostrin");
    let expected = "12 m\ntrue\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "generic Measurement<Quantity<D>> interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "generic Measurement<Quantity<D>> IR lowering failed: {}",
        stderr(&report)
    );
    let report = stdout(&report);
    assert!(
        report.contains("examples/measurement_quantity_shape.ostrin ir=2 hir=0 ast=0")
            && report.contains("ast-fallback: 0")
            && report.contains("divergences: 0"),
        "generic Measurement<Quantity<D>> must specialize through IR without fallback: {report}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "generic Measurement<Quantity<D>> WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("std_measurements__Measurement__Q_Length"),
        "generic Measurement<Quantity<D>> WASI output omitted the concrete dimension"
    );

    let exe = temp_artifact("measurement-quantity-generic-wrapper.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "generic Measurement<Quantity<D>> native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run generic Measurement<Quantity<D>> native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "generic Measurement<Quantity<D>> native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "generic Measurement<Quantity<D>> leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn nested_measurement_dimension_conflicts_are_rejected_at_call_site() {
    let source = temp_source(
        "nested_measurement_dimension_conflict",
        "import std.measurements\n\
         fn accept_same_dimension<D: Dimension>(left: Option<Measurement<Quantity<D>>>, right: Option<Measurement<Quantity<D>>>) -> Void {\n\
             print(\"accepted\")\n\
         }\n\
         fn main() -> Void {\n\
             length = Some(measurements.from_quantity_source(1 m, 0.1 m, \"length\", \"ruler\").unwrap())\n\
             time = Some(measurements.from_quantity_source(1 s, 0.1 s, \"time\", \"clock\").unwrap())\n\
             accept_same_dimension(length, time)\n\
         }\n",
    );
    let checked = run(&["--check", &source]);
    let _ = fs::remove_file(&source);
    assert!(
        !checked.status.success(),
        "the same generic dimension must not accept nested Length and Time measurements"
    );
    let diagnostics = stderr(&checked);
    assert!(
        diagnostics.contains("OSTRIN-E1042")
            && diagnostics
                .contains("Generic dimension 'D' was inferred as both 'Length' and 'Time'"),
        "expected a dimension conflict diagnostic at the call site: {diagnostics}"
    );
}

#[test]
fn measurement_quantity_record_field_replacement_preserves_alias_ownership() {
    let source = temp_source(
        "measurement_quantity_record_field_replacement",
        r#"import std.measurements
record Sample { mut reading: Measurement<Quantity<Length>> }
fn main() -> Void {
    mut sample = Sample { reading: measurements.from_quantity_source(12 m, 20 cm, "first", "ruler").unwrap() }
    alias = sample
    sample.reading = measurements.from_quantity_source(3 m, 10 cm, "second", "scale").unwrap()
    print(alias.reading.value)
    print(sample.reading.value)
    drop(alias)
    drop(sample)
}
"#,
    );
    let expected = "3 m\n3 m\n";

    let interpreted = run(&["--run", &source]);
    assert!(
        interpreted.status.success(),
        "Measurement<Quantity> record replacement failed in interpreter: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &source]);
    assert!(report.status.success(), "stderr: {}", stderr(&report));
    let report = stdout(&report);
    assert!(
        report.contains("ir=1 hir=0 ast=0")
            && report.contains("ast-fallback: 0")
            && report.contains("divergences: 0"),
        "Measurement<Quantity> field replacement must lower through IR without fallback: {report}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &source]);
    assert!(
        wasi.status.success(),
        "Measurement<Quantity> field replacement WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("std_measurements__Measurement__Q_Length"),
        "WASI output omitted the concrete Measurement<Quantity<Length>> field type"
    );

    let exe = temp_artifact("measurement-quantity-record-field-replacement.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &source]);
    if skip_if_no_c_compiler(&compile) {
        let _ = fs::remove_file(&source);
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement<Quantity> field replacement native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement<Quantity> field replacement binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&source);
    assert!(
        native.status.success(),
        "Measurement<Quantity> field replacement native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement<Quantity> record replacement leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn dimensional_measurements_reject_non_finite_coherent_values() {
    let source = temp_source(
        "measurement_coherent_finiteness",
        "import std.measurements\n\
         fn main() -> Void {\n\
         match measurements.from_quantity_source(2e305 km, 1 m, \"constructor\", \"large\") {\n\
         Ok(_) => print(\"constructor accepted overflow\"),\n\
         Err(message) => print(\"constructor = \" + message),\n\
         }\n\
         left = measurements.from_quantity_source(1e305 km, 1 m, \"left\", \"left\").unwrap()\n\
         right = measurements.from_quantity_source(1e305 km, 1 m, \"right\", \"right\").unwrap()\n\
         match measurements.add_quantity(left, right) {\n\
         Ok(_) => print(\"addition accepted overflow\"),\n\
         Err(message) => print(\"addition = \" + message),\n\
         }\n\
         subtract_left = measurements.from_quantity_source(1e305 km, 1 m, \"subtract-left\", \"left\").unwrap()\n\
         subtract_right = measurements.from_quantity_source(-1e305 km, 1 m, \"subtract-right\", \"right\").unwrap()\n\
         match measurements.sub_quantity(subtract_left, subtract_right) {\n\
         Ok(_) => print(\"subtraction accepted overflow\"),\n\
         Err(message) => print(\"subtraction = \" + message),\n\
         }\n\
         unknown_add_left = Measurement<Quantity<Length>> { value: 1e305 km, sources: [], known: false, reason: \"unknown\" }\n\
         unknown_add_right = Measurement<Quantity<Length>> { value: 1e305 km, sources: [], known: false, reason: \"unknown\" }\n\
         match measurements.add_quantity(unknown_add_left, unknown_add_right) {\n\
         Ok(_) => print(\"unknown addition accepted overflow\"),\n\
         Err(message) => print(\"unknown addition = \" + message),\n\
         }\n\
         unknown_sub_left = Measurement<Quantity<Length>> { value: 1e305 km, sources: [], known: false, reason: \"unknown\" }\n\
         unknown_sub_right = Measurement<Quantity<Length>> { value: -1e305 km, sources: [], known: false, reason: \"unknown\" }\n\
         match measurements.sub_quantity(unknown_sub_left, unknown_sub_right) {\n\
         Ok(_) => print(\"unknown subtraction accepted overflow\"),\n\
         Err(message) => print(\"unknown subtraction = \" + message),\n\
         }\n\
         product_left = measurements.from_quantity_source(1.5e151 km, 1 m, \"product-left\", \"left\").unwrap()\n\
         product_right = measurements.from_quantity_source(1.5e151 km, 1 m, \"product-right\", \"right\").unwrap()\n\
         match measurements.mul_quantity(product_left, product_right) {\n\
         Ok(_) => print(\"product accepted overflow\"),\n\
         Err(message) => print(\"product = \" + message),\n\
         }\n\
         unknown_left = Measurement<Quantity<Length>> { value: 1.5e151 km, sources: [], known: false, reason: \"unknown\" }\n\
         unknown_right = Measurement<Quantity<Length>> { value: 1.5e151 km, sources: [], known: false, reason: \"unknown\" }\n\
         match measurements.mul_quantity(unknown_left, unknown_right) {\n\
         Ok(_) => print(\"unknown product accepted overflow\"),\n\
         Err(message) => print(\"unknown product = \" + message),\n\
         }\n\
         invalid = Measurement<Quantity<Length>> { value: 2e305 km, sources: [], known: true, reason: \"\" }\n\
         match measurements.quantity_uncertainty(invalid) {\n\
         Ok(_) => print(\"uncertainty accepted overflow\"),\n\
         Err(message) => print(\"uncertainty = \" + message),\n\
         }\n\
         }\n",
    );
    let interpreted = run(&["--run", &source]);
    let _ = fs::remove_file(&source);
    assert!(
        interpreted.status.success(),
        "dimensional measurement finiteness probe failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        "constructor = measurement value must be finite\naddition = measurement value must be finite\nsubtraction = measurement value must be finite\nunknown addition = measurement value must be finite\nunknown subtraction = measurement value must be finite\nproduct = measurement value must be finite\nunknown product = measurement value must be finite\nuncertainty = measurement value must be finite\n"
    );
}

#[test]
fn dimensional_measurement_state_constructors_are_explicit_and_finite() {
    let source = temp_source(
        "measurement_quantity_state_constructors",
        "import std.measurements\n\
         fn main() -> Void {\n\
         exact_value = measurements.exact_quantity(0 cm).unwrap()\n\
         print(exact_value.known)\n\
         print(measurements.quantity_uncertainty(exact_value).unwrap().value)\n\
         unknown_value = measurements.unknown_quantity(12 m, \"sensor offline\").unwrap()\n\
         print(unknown_value.known)\n\
         match measurements.quantity_uncertainty(unknown_value) {\n\
         Ok(_) => print(\"unknown uncertainty accepted\"),\n\
         Err(message) => print(\"unknown uncertainty = \" + message),\n\
         }\n\
         match measurements.exact_quantity(2e305 km) {\n\
         Ok(_) => print(\"non-finite exact accepted\"),\n\
         Err(message) => print(\"non-finite exact = \" + message),\n\
         }\n\
         match measurements.unknown_quantity(2e305 km, \"unknown\") {\n\
         Ok(_) => print(\"non-finite unknown accepted\"),\n\
         Err(message) => print(\"non-finite unknown = \" + message),\n\
         }\n\
         }\n",
    );
    let interpreted = run(&["--run", &source]);
    let _ = fs::remove_file(&source);
    assert!(
        interpreted.status.success(),
        "dimensional Measurement state constructors failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        "true\n0\nfalse\nunknown uncertainty = sensor offline\nnon-finite exact = measurement value must be finite\nnon-finite unknown = measurement value must be finite\n"
    );
}

#[test]
fn native_temperature_point_measurement_matches_interpreter_and_wasi() {
    let source = temp_source(
        "temperature_point_measurement_boundary",
        "import std.measurements\n\
         fn main() -> Void {\n\
         point = temperature_point(20.0, \"degC\")\n\
         measured = Measurement<TemperaturePoint> { value: point, sources: [], known: true, reason: \"\" }\n\
         print(measured.value)\n\
         }\n",
    );
    let interpreted = run(&["--run", &source]);
    assert!(
        interpreted.status.success(),
        "interpreter generic-record probe failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        "20 degC (absolute)\n"
    );

    let report = run(&["--native-type-report", &source]);
    if skip_if_no_c_compiler(&report) {
        let _ = fs::remove_file(&source);
        return;
    }
    assert!(
        report.status.success(),
        "Measurement<TemperaturePoint> native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &source]);
    assert!(
        wasi.status.success(),
        "Measurement<TemperaturePoint> WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    for marker in [
        "std_measurements__Measurement__TemperaturePoint",
        "List_std_measurements__Sensitivity__TemperaturePoint",
        "OstrinTemperaturePoint",
    ] {
        assert!(
            wasi_source.contains(marker),
            "WASI Measurement<TemperaturePoint> C omitted `{marker}`"
        );
    }

    let exe = temp_artifact("temperature_point_measurement_native.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &source]);
    assert!(
        compile.status.success(),
        "Measurement<TemperaturePoint> native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native Measurement<TemperaturePoint> binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement<TemperaturePoint> native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "20 degC (absolute)\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement<TemperaturePoint> leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    let _ = fs::remove_file(source);
}

#[test]
fn temperature_point_measurement_field_replacement_preserves_alias_ownership() {
    let source = fixture_path("temperature_point_measurement_field.ostrin.txt");
    let expected = "30 degC (absolute)\n30 degC (absolute)\nreplacement offline\n";

    let interpreted = run(&["--run", &source]);
    assert!(
        interpreted.status.success(),
        "TemperaturePoint field replacement failed in interpreter: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &source]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "TemperaturePoint field replacement native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir=1 hir=0 ast=0")
            && report_text.contains("ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "TemperaturePoint field replacement must lower through IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &source]);
    assert!(
        wasi.status.success(),
        "TemperaturePoint field replacement WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("std_measurements__Measurement__TemperaturePoint"),
        "WASI output omitted the concrete TemperaturePoint measurement field type"
    );

    let exe = temp_artifact("temperature_point_measurement_field_replacement.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &source]);
    assert!(
        compile.status.success(),
        "TemperaturePoint field replacement native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run TemperaturePoint field replacement binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "TemperaturePoint field replacement native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "TemperaturePoint field replacement leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn temperature_point_measurement_arguments_returns_and_phis_preserve_ownership() {
    let source = fixture_path("temperature_point_measurement_phis.ostrin.txt");
    let expected = "20 degC (absolute)\n30 degC (absolute)\n42 degC (absolute)\nsensor 42\n20 degC (absolute)\nsensor 20\n";

    let interpreted = run(&["--run", &source]);
    assert!(
        interpreted.status.success(),
        "TemperaturePoint argument/return/Phi interpreter run failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &source]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "TemperaturePoint argument/return/Phi native report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir=4 hir=0 ast=0")
            && report_text.contains("ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "TemperaturePoint arguments, returns, Phi and loop-Phi must lower through IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &source]);
    assert!(
        wasi.status.success(),
        "TemperaturePoint argument/return/Phi WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("std_measurements__Measurement__TemperaturePoint"),
        "WASI output omitted the concrete TemperaturePoint measurement type"
    );

    let exe = temp_artifact("temperature_point_measurement_arguments_returns_phis.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &source]);
    assert!(
        compile.status.success(),
        "TemperaturePoint argument/return/Phi native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run TemperaturePoint argument/return/Phi binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "TemperaturePoint argument/return/Phi native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "TemperaturePoint argument/return/Phi leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn temperature_point_native_backend_matches_interpreter() {
    let file_arg = fixture_path("temperature_point_affine.ostrin.txt");
    let interpreted = run(&["--run", &file_arg]);
    assert!(
        interpreted.status.success(),
        "TemperaturePoint interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");

    let exe = temp_artifact("temperature_point_native.exe");
    let native = run(&["--compile", "--out", &exe, &file_arg]);
    assert!(
        native.status.success(),
        "native TemperaturePoint compile failed: {}",
        stderr(&native)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native TemperaturePoint program");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native TemperaturePoint program failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file_arg]);
    assert!(
        wasi.status.success(),
        "WASI TemperaturePoint C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    for marker in [
        "typedef struct { double value; int scale; } OstrinTemperaturePoint;",
        "ostrin_temperature_point_new",
        "ostrin_temperature_point_cmp",
        "ostrin_temperature_point_shift",
        "ostrin_print_temperature_point",
    ] {
        assert!(
            wasi_source.contains(marker),
            "WASI TemperaturePoint C omitted `{marker}`"
        );
    }
    assert!(
        !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
        "WASI TemperaturePoint C enabled native threads"
    );

    let fallback_exe = temp_artifact("temperature_point_ast_fallback.exe");
    let fallback_compile = run_with_env(
        &["--compile", "--out", &fallback_exe, &file_arg],
        "OSTRIN_NO_IR_CODEGEN",
        "1",
    );
    assert!(
        fallback_compile.status.success(),
        "AST fallback compilation of TemperaturePoint failed: {}",
        stderr(&fallback_compile)
    );
    let fallback_native = Command::new(&fallback_exe)
        .output()
        .expect("run TemperaturePoint AST fallback binary");
    let _ = fs::remove_file(&fallback_exe);
    assert!(
        fallback_native.status.success(),
        "TemperaturePoint AST fallback binary failed: {}",
        String::from_utf8_lossy(&fallback_native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&fallback_native.stdout).replace("\r\n", "\n"),
        expected
    );
    let bad_conversion = temp_source(
        "temperature_point_native_bad_conversion_scale",
        "fn main() -> Void {\n\
         point = temperature_point(0.0, \"degC\")\n\
         print(temperature_point_to(point, \"degR\"))\n\
         }\n",
    );
    let interpreted_bad_conversion = run(&["--run", &bad_conversion]);
    assert!(!interpreted_bad_conversion.status.success());
    assert!(stderr(&interpreted_bad_conversion).contains("scale must be 'K', 'degC' or 'degF'"));
    let bad_conversion_exe = temp_artifact("temperature_point_bad_conversion_scale.exe");
    let bad_conversion_compile = run(&["--compile", "--out", &bad_conversion_exe, &bad_conversion]);
    assert!(
        bad_conversion_compile.status.success(),
        "native invalid conversion scale did not compile: {}",
        stderr(&bad_conversion_compile)
    );
    let native_bad_conversion = Command::new(&bad_conversion_exe)
        .output()
        .expect("run native invalid point conversion");
    let _ = fs::remove_file(&bad_conversion_exe);
    let _ = fs::remove_file(&bad_conversion);
    assert!(!native_bad_conversion.status.success());
    assert!(
        String::from_utf8_lossy(&native_bad_conversion.stderr)
            .contains("scale must be 'K', 'degC' or 'degF'"),
        "native invalid conversion scale diagnostic was unclear: {}",
        String::from_utf8_lossy(&native_bad_conversion.stderr)
    );
    let bad_scale = temp_source(
        "temperature_point_native_bad_scale",
        "fn main() -> Void { print(temperature_point(20.0, \"degR\")) }\n",
    );
    let interpreted_bad_scale = run(&["--run", &bad_scale]);
    assert!(!interpreted_bad_scale.status.success());
    let bad_exe = temp_artifact("temperature_point_bad_scale.exe");
    let bad_compile = run(&["--compile", "--out", &bad_exe, &bad_scale]);
    assert!(
        bad_compile.status.success(),
        "native invalid-scale fixture failed to compile: {}",
        stderr(&bad_compile)
    );
    let native_bad_scale = Command::new(&bad_exe)
        .output()
        .expect("run native invalid temperature scale case");
    let _ = fs::remove_file(bad_exe);
    let _ = fs::remove_file(bad_scale);
    assert!(!native_bad_scale.status.success());
    assert!(
        String::from_utf8_lossy(&native_bad_scale.stderr)
            .contains("scale must be 'K', 'degC' or 'degF'"),
        "native invalid-scale diagnostic was unclear: {}",
        String::from_utf8_lossy(&native_bad_scale.stderr)
    );
}

#[test]
fn temperature_point_constructor_keeps_kelvin_intervals_linear() {
    let file = temp_source(
        "temperature_point_constructor",
        "fn make_point(value: Float, scale: String) -> TemperaturePoint {\n\
         temperature_point(value, scale)\n\
         }\n\
         fn main() -> Void {\n\
             c = make_point(0.0, \"degC\")\n\
             f = make_point(32.0, \"degF\")\n\
             k = make_point(273.15, \"K\")\n\
             assert(c == f)\n\
             assert(c == k)\n\
             shifted = c + (10.0 K)\n\
             print(shifted)\n\
             print(shifted - c)\n\
             assert(temperature_point_to(shifted, \"degF\") == make_point(50.0, \"degF\"))\n\
             print(temperature_point_to(c, \"degF\"))\n\
             print(310 K)\n\
         }\n",
    );
    let interpreted = run(&["--run", &file]);
    let _ = fs::remove_file(&file);
    assert!(
        interpreted.status.success(),
        "explicit temperature point constructor failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        "10 degC (absolute)\n10 K\n32 degF (absolute)\n310 K\n"
    );

    let invalid = temp_source(
        "temperature_point_invalid_scale",
        "fn main() -> Void { print(temperature_point(20.0, \"degR\")) }\n",
    );
    let rejected = run(&["--run", &invalid]);
    let _ = fs::remove_file(invalid);
    assert!(
        !rejected.status.success(),
        "unknown point scale was accepted"
    );
    assert!(
        stderr(&rejected).contains("scale must be 'K', 'degC' or 'degF'"),
        "invalid point scale should have an actionable runtime diagnostic: {}",
        stderr(&rejected)
    );
}

#[test]
fn temperature_point_arithmetic_rejects_overflow_in_interpreter_and_native() {
    for (name, body) in [
        (
            "temperature_point_difference_overflow",
            "left = temperature_point(1.7e308, \"K\")\n\
             right = temperature_point(-1.7e308, \"K\")\n\
             print(left - right)\n",
        ),
        (
            "temperature_point_shift_overflow",
            "point = temperature_point(1.7e308, \"K\")\n\
             print(point + 1.7e308 K)\n",
        ),
    ] {
        let source = temp_source(name, &format!("fn main() -> Void {{\n{body}}}\n"));
        let interpreted = run(&["--run", &source]);
        assert!(!interpreted.status.success(), "interpreter accepted {name}");
        assert!(
            stderr(&interpreted).contains("absolute temperature arithmetic overflowed"),
            "unexpected interpreter diagnostic for {name}: {}",
            stderr(&interpreted)
        );

        for (backend, ast_fallback) in [("IR", false), ("AST fallback", true)] {
            let exe = temp_artifact(&format!("{name}_{backend}.exe"));
            let compile_args = ["--compile", "--out", &exe, &source];
            let compiled = if ast_fallback {
                run_with_env(&compile_args, "OSTRIN_NO_IR_CODEGEN", "1")
            } else {
                run(&compile_args)
            };
            assert!(
                compiled.status.success(),
                "{backend} compile failed for {name}: {}",
                stderr(&compiled)
            );
            let native = Command::new(&exe)
                .output()
                .expect("run native overflow case");
            let _ = fs::remove_file(&exe);
            assert!(
                !native.status.success(),
                "{backend} backend accepted {name}"
            );
            assert!(
                String::from_utf8_lossy(&native.stderr)
                    .contains("absolute temperature arithmetic overflowed"),
                "unexpected {backend} diagnostic for {name}: {}",
                String::from_utf8_lossy(&native.stderr)
            );
        }
        let _ = fs::remove_file(&source);
    }
}

#[test]
fn temperature_point_conversion_rejects_overflow_in_interpreter_and_native() {
    let source = temp_source(
        "temperature_point_conversion_overflow",
        "fn main() -> Void {\n\
         point = temperature_point(1.7e308, \"K\")\n\
         print(temperature_point_to(point, \"degF\"))\n\
         }\n",
    );
    let interpreted = run(&["--run", &source]);
    assert!(!interpreted.status.success());
    assert!(
        stderr(&interpreted).contains("absolute temperature arithmetic overflowed"),
        "unexpected interpreter diagnostic: {}",
        stderr(&interpreted)
    );

    for (backend, ast_fallback) in [("IR", false), ("AST fallback", true)] {
        let exe = temp_artifact(&format!(
            "temperature_point_conversion_overflow_{backend}.exe"
        ));
        let compile_args = ["--compile", "--out", &exe, &source];
        let compiled = if ast_fallback {
            run_with_env(&compile_args, "OSTRIN_NO_IR_CODEGEN", "1")
        } else {
            run(&compile_args)
        };
        assert!(
            compiled.status.success(),
            "{backend} compile failed: {}",
            stderr(&compiled)
        );
        let native = Command::new(&exe)
            .output()
            .expect("run native conversion overflow case");
        let _ = fs::remove_file(&exe);
        assert!(
            !native.status.success(),
            "{backend} accepted conversion overflow"
        );
        assert!(
            String::from_utf8_lossy(&native.stderr)
                .contains("absolute temperature arithmetic overflowed"),
            "unexpected {backend} diagnostic: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
    let _ = fs::remove_file(source);
}

#[test]
fn measurement_array_structural_ownership_matches_interpreter_native_and_wasi() {
    let file = example_path("measurement_array_shape.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement array interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted);
    assert!(
        expected.contains("value: 2") && expected.contains("value: 3"),
        "Measurement array display must preserve distinct elements: {expected}"
    );
    assert!(
        expected.contains("2\n"),
        "unexpected Measurement array output: {expected}"
    );

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement array native type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ast-fallback: 0") && report_text.contains("divergences: 0"),
        "Measurement array must lower through typed IR: {report_text}"
    );

    let exe = temp_artifact("measurement_array_structural.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compiled.status.success(),
        "native Measurement array compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement array binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native Measurement array failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    let normalize_measurement_record_name = |output: String| {
        output.replace(
            "std.measurements::Measurement",
            "std_measurements__Measurement",
        )
    };
    assert_eq!(
        normalize_measurement_record_name(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n")
        ),
        normalize_measurement_record_name(expected),
        "native Measurement array diverged"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement array leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement array WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("Array_std_measurements__Measurement__Float"),
        "WASI output omitted Measurement array runtime"
    );
}

#[test]
fn measurement_array_numeric_operators_are_rejected_explicitly() {
    for (case, expression) in [
        ("addition", "values + values"),
        ("comparison", "values < values"),
    ] {
        let source = format!(
            r#"import std.measurements

fn main() -> Void {{
    values: Array<Measurement<Float>> = array([
        measurements.exact(2.0),
        measurements.exact(3.0)
    ])
    result = {expression}
}}
"#
        );
        let path = temp_source(&format!("measurement-array-{case}-error.ostrin"), &source);
        let checked = run(&[&path]);
        let _ = fs::remove_file(&path);
        assert!(
            !checked.status.success(),
            "numeric Measurement array operator '{expression}' unexpectedly compiled"
        );
        let diagnostics = stderr(&checked);
        assert!(
            diagnostics.contains("E1042"),
            "missing structural-only diagnostic for '{expression}': {diagnostics}"
        );
        assert!(
            diagnostics.contains("structural access only"),
            "diagnostic did not explain the supported profile for '{expression}': {diagnostics}"
        );
    }
}

#[test]
fn experimental_effect_report_propagates_to_callers() {
    let out = run(&[
        "--effect-report",
        "--json",
        &example_path("effects_transitive.ostrin"),
    ]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let artifact: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert_eq!(
        artifact["function_effects"]["emit_marker"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        artifact["function_effects"]["main"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        artifact["function_calls"]["main"],
        serde_json::json!(["emit_marker"])
    );
    assert_eq!(artifact["unresolved_calls"], serde_json::json!({}));
    assert_eq!(
        artifact["effect_coverage"],
        serde_json::json!({"count_unit": "distinct_function_operation_edges", "known_calls": 2, "symbolic_calls": 0, "unresolved_calls": 0, "complete": true})
    );
}

#[test]
fn effect_coverage_counts_distinct_function_operation_edges() {
    let file = temp_source(
        "effects-duplicate-operation-edges.ostrin",
        "fn main() -> Void {\n    print(\"first\")\n    print(\"second\")\n}\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert_eq!(
        report["function_calls"]["main"],
        serde_json::json!(["print"])
    );
    assert_eq!(
        report["effect_coverage"]["count_unit"],
        "distinct_function_operation_edges"
    );
    assert_eq!(report["effect_coverage"]["known_calls"], 1);
    assert_eq!(report["effect_coverage"]["unresolved_calls"], 0);
    let _ = fs::remove_file(&file);
}

#[test]
fn require_closed_effects_accepts_resolved_rows_and_rejects_open_boundaries() {
    let resolved = temp_source(
        "effects-closed-gate.ostrin",
        "fn emit() -> Void { print(\"known io\") }\nfn main() -> Void { emit() }\n",
    );
    let out = run(&["--require-closed-effects", "--json", &resolved]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(report["effect_closure"]["status"], "closed");
    assert_eq!(report["effect_closure"]["required"], true);

    let open = temp_source(
        "effects-open-gate.ostrin",
        "fn main() -> Void { unknown_host_call() }\n",
    );
    let out = run(&["--require-closed-effects", "--json", &open]);
    assert!(
        !out.status.success(),
        "open effect boundary passed the gate"
    );
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(report["effect_closure"]["status"], "open");
    assert_eq!(report["effect_closure"]["open_calls"], 1);
    assert!(stderr(&out).contains("--require-closed-effects"));

    let symbolic = temp_source(
        "effects-symbolic-gate.ostrin",
        "fn invoke(callback: fn() -> Void) -> Void { callback() }\n",
    );
    let out = run(&["--require-closed-effects", "--json", &symbolic]);
    assert!(
        !out.status.success(),
        "symbolic effect row passed the closed gate"
    );
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(report["effect_closure"]["status"], "open");
    assert_eq!(report["effect_closure"]["symbolic_variables"], 1);

    let ill_typed = temp_source(
        "effects-ill-typed-gate.ostrin",
        "fn main() -> Void { print(1 + true) }\n",
    );
    let out = run(&["--require-closed-effects", "--json", &ill_typed]);
    assert!(
        !out.status.success(),
        "ill-typed source passed the effect gate"
    );
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(report["effect_closure"]["status"], "open");
    assert!(report["effect_closure"]["type_errors"].as_u64().unwrap() > 0);
    let _ = fs::remove_file(resolved);
    let _ = fs::remove_file(open);
    let _ = fs::remove_file(symbolic);
    let _ = fs::remove_file(ill_typed);
}

#[test]
fn hir_verifies_transitive_effect_rows_across_recursive_call_cycles() {
    let file = temp_source(
        "effects-recursive-cycle.ostrin",
        "fn left() -> Void { right() }\n\
         fn right() -> Void { if true { print(\"effect\") } else { left() } }\n\
         fn main() -> Void { left() }\n\
         fn quiet() -> Void {}\n\
         fn quiet_caller() -> Void { quiet() }\n",
    );
    let out = run(&["--hir", "--quiet", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("hir effect edges: 4"), "{text}");
    assert!(text.contains("hir violations: 0"), "{text}");

    let out = run(&["--ir", "--quiet", &file]);
    assert!(out.status.success(), "IR stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("ir effect edges: 4"), "{text}");
    assert!(text.contains("ir violations: 0"), "{text}");
    let _ = fs::remove_file(&file);
}

#[test]
fn experimental_effect_report_propagates_through_qualified_impl_methods() {
    let file = temp_source(
        "effects-qualified-method.ostrin",
        "trait Output {\n    fn emit(self) -> Void\n}\n\
         record Console { marker: Int }\n\
         impl Output for Console {\n    fn emit(self) -> Void {\n        print(\"effect\")\n    }\n}\n\
         fn forward(console: Console) -> Void {\n    console.emit()\n}\n\
         fn main() -> Void {\n    forward(Console { marker: 0 })\n}\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert_eq!(
        report["function_effects"]["Console.emit"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_calls"]["forward"],
        serde_json::json!(["console.emit"])
    );
    assert_eq!(
        report["function_effects"]["forward"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effects"]["main"],
        serde_json::json!(["io"])
    );
    assert_eq!(report["unresolved_calls"], serde_json::json!({}));
    assert_eq!(
        report["effect_coverage"],
        serde_json::json!({"count_unit": "distinct_function_operation_edges", "known_calls": 3, "symbolic_calls": 0, "unresolved_calls": 0, "complete": true})
    );
}

#[test]
fn experimental_effect_report_resolves_homonymous_methods_by_receiver_type() {
    let file = temp_source(
        "effects-ambiguous-method.ostrin",
        "trait Output {\n    fn emit(self) -> Void\n}\n\
         record Console { marker: Int }\n\
         record Logger { marker: Int }\n\
         impl Output for Console {\n    fn emit(self) -> Void {\n        print(\"console\")\n    }\n}\n\
         impl Output for Logger {\n    fn emit(self) -> Void {\n        print(\"logger\")\n    }\n}\n\
         fn forward(console: Console) -> Void {\n    console.emit()\n    console.emit()\n}\n\
         fn dynamic_forward(console: dyn Output) -> Void {\n    console.emit()\n}\n\
         fn dynamic_wrapper(console: dyn Output) -> Void {\n    dynamic_forward(console)\n}\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    let forward_sites = report["resolved_call_sites"]
        .as_array()
        .expect("resolved source callsites must be reported")
        .iter()
        .filter(|site| site["function"] == "forward")
        .collect::<Vec<_>>();
    assert_eq!(
        forward_sites.len(),
        2,
        "duplicate calls retain separate sites"
    );
    for (site, line) in forward_sites.iter().zip([17, 18]) {
        assert_eq!(site["operation"], "console.emit");
        assert_eq!(site["dispatch"], "static");
        assert_eq!(site["targets"], serde_json::json!(["Console.emit"]));
        assert_eq!(site["line"], line);
        assert_eq!(site["col"], 5);
        assert!(site["file"]
            .as_str()
            .is_some_and(|file| file.ends_with("effects-ambiguous-method.ostrin")));
    }
    assert_eq!(
        report["function_effects"]["Console.emit"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effects"]["Logger.emit"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effects"]["forward"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["unresolved_calls"]["dynamic_forward"],
        serde_json::json!(["console.emit"])
    );
    assert_eq!(
        report["open_effect_calls"]["dynamic_wrapper"],
        serde_json::json!(["console.emit"])
    );
    assert_eq!(
        report["effect_coverage"],
        serde_json::json!({"count_unit": "distinct_function_operation_edges", "known_calls": 4, "symbolic_calls": 0, "unresolved_calls": 1, "complete": false})
    );

    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(
        stdout(&hir).contains("hir effect edges: 2"),
        "{}",
        stdout(&hir)
    );
    assert!(
        stdout(&hir).contains("fn forward(console: Console) -> Void\n  effects: io"),
        "{}",
        stdout(&hir)
    );
    assert!(stdout(&hir).contains("unresolved effect calls: console.emit"));
    assert!(
        stdout(&hir).contains("hir unresolved effect calls: 2"),
        "{}",
        stdout(&hir)
    );

    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(
        stdout(&ir).contains("ir effect edges: 2"),
        "{}",
        stdout(&ir)
    );
    assert!(stdout(&ir).contains("unresolved effect calls: console.emit"));
    assert!(stdout(&ir).contains("ir unresolved effect calls: 2"));
    assert!(stdout(&ir).contains("effects: io"));
    let _ = fs::remove_file(&file);
}

#[test]
fn experimental_effect_report_propagates_effects_through_generic_trait_bounds() {
    let file = temp_source(
        "effects-generic-trait-method.ostrin",
        "trait Output {\n    fn emit(self) -> Void\n}\n\
         record Console { marker: Int }\n\
         record Remote { marker: Int }\n\
         impl Output for Console {\n    fn emit(self) -> Void {\n        print(\"console\")\n    }\n}\n\
         impl Output for Remote {\n    fn emit(self) -> Void {\n        host.callback()\n    }\n}\n\
         fn emit_any<T: Output>(value: T) -> Void {\n    value.emit()\n}\n\
         fn main() -> Void {\n    emit_any(Console { marker: 0 })\n}\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");

    let generic_targets = report["resolved_call_targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["function"] == "emit_any" && target["operation"] == "value.emit")
        .expect("generic trait calls must preserve their candidate targets");
    assert_eq!(generic_targets["dispatch"], "generic-trait-candidates");
    assert!(generic_targets["targets"]
        .as_array()
        .is_some_and(|targets| !targets.is_empty()));
    let generic_site = report["resolved_call_sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["function"] == "emit_any" && site["operation"] == "value.emit")
        .expect("generic trait call occurrence must preserve its source location");
    assert_eq!(generic_site["dispatch"], "generic-trait-candidates");
    assert_eq!(generic_site["line"], 17);
    assert_eq!(generic_site["col"], 5);
    assert_eq!(
        report["function_effect_signatures"]["emit_any"]["effects"],
        serde_json::json!(["io"]),
        "known effects from visible implementations of a generic trait bound must propagate"
    );
    assert_eq!(
        report["function_effect_signatures"]["emit_any"]["open_calls"],
        serde_json::json!(["host.callback"]),
        "an unknown effect in any visible implementation must keep the generic row open"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["effects"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"], false,
        "a call through a generic trait bound must not hide an open implementation effect"
    );
    assert_eq!(
        report["unresolved_calls"].get("emit_any"),
        None,
        "the generic bound method itself is resolved against visible implementations"
    );

    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("hir unresolved effect calls: 3"));
    assert!(!stdout(&hir).contains("unresolved effect calls: value.emit"));
    assert!(stdout(&hir).contains("fn emit_any<T>(value: T) -> Void\n  effects: io"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("ir unresolved effect calls: 3"));
    assert!(!stdout(&ir).contains("unresolved effect calls: value.emit"));
    assert!(stdout(&ir).contains("ir fn emit_any(value: T) -> Void\n  effects: io"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_report_substitutes_callbacks_through_generic_trait_methods() {
    let file = temp_source(
        "effects-generic-trait-callback.ostrin",
        "trait Handler {\n    fn run(self, action: fn() -> Void) -> Void\n}\n\
         record Direct { marker: Int }\n\
         impl Handler for Direct {\n    fn run(self, action: fn() -> Void) -> Void {\n        action()\n    }\n}\n\
         fn run_any<T: Handler>(value: T, action: fn() -> Void) -> Void {\n    value.run(action)\n}\n\
         fn io_action() -> Void {\n    print(\"callback\")\n}\n\
         fn host_action() -> Void {\n    host.callback()\n}\n\
         fn main() -> Void {\n    run_any(Direct { marker: 0 }, io_action)\n}\n\
         fn open_main() -> Void {\n    run_any(Direct { marker: 0 }, host_action)\n}\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");

    assert_eq!(
        report["function_effect_signatures"]["run_any"]["row_closed"], false,
        "the generic method's callback variable should be represented symbolically"
    );
    assert_eq!(
        report["function_effect_signatures"]["run_any"]["open_calls"],
        serde_json::json!([])
    );
    assert_eq!(
        report["function_effect_signatures"]["run_any"]["variables"],
        serde_json::json!(["ε_action"]),
        "the unresolved callback contract should remain an explicit effect variable"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["effects"],
        serde_json::json!(["io"]),
        "the concrete callback effect must propagate through trait dispatch to its caller"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"], true,
        "a known callback passed through a generic trait method should close the caller row"
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["open_calls"],
        serde_json::json!(["host.callback"]),
        "an unknown effect in the concrete callback must remain open through trait dispatch"
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["row_closed"],
        false
    );
    assert_eq!(
        report["effect_variable_substitutions"]["run_any"][0]["callee"],
        serde_json::json!("Direct.run")
    );

    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    let hir_text = stdout(&hir);
    assert!(!hir_text.contains("unresolved effect calls: value.run"));
    assert!(hir_text.contains("effects: io"));
    assert!(hir_text.contains("effect substitution: ε_action <- ε_action via Direct.run"));
    assert!(hir_text.contains("unresolved effect calls: host.callback"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    let ir_text = stdout(&ir);
    assert!(!ir_text.contains("unresolved effect calls: value.run"));
    assert!(ir_text.contains("effects: io"));
    assert!(ir_text.contains("effect substitution: ε_action <- ε_action via Direct.run"));
    assert!(ir_text.contains("unresolved effect calls: host.callback"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_report_closes_only_typed_intrinsics_and_builtin_methods() {
    let file = temp_source(
        "effects-typed-intrinsics.ostrin",
        "trait Getter {\n    fn get(self) -> Float\n}\n\
         trait Printer {\n    fn print(self) -> Void\n}\n\
         trait Normalizer {\n    fn normal(self) -> Float\n}\n\
         record MutableBox { mut value: Int }\n\
         fn helper(x: Float) -> Float {\n    x\n}\n\
         fn calls_helper(x: Float) -> Float {\n    helper(x)\n}\n\
         fn math(x: Float) -> Float {\n    sin(x)\n}\n\
         fn array_read(xs: Array<Float>) -> Float {\n    xs.get(0)\n}\n\
         fn stable_hash(value: Int) -> Int {\n    hash(value)\n}\n\
         fn stringify(value: Int) -> String {\n    value.to_string()\n}\n\
         fn dynamic_read(value: dyn Getter) -> Float {\n    value.get()\n}\n\
         fn dynamic_print(value: dyn Printer) -> Void {\n    value.print()\n}\n\
         fn dynamic_normal(value: dyn Normalizer) -> Float {\n    value.normal()\n}\n\
         fn draw(generator: Rng) -> Array<Float> {\n    generator.randn([8])\n}\n\
         fn list_push() -> Void {\n    mut values: List<Int> = []\n    values.push(1)\n}\n\
         fn array_set() -> Void {\n    mut values = array([1.0])\n    values.set(0, 2.0)\n}\n\
         fn map_set() -> Void {\n    mut values: Map<Int, String> = Map<Int, String>()\n    values.set(1, \"one\")\n}\n\
         fn set_add() -> Void {\n    mut values: Set<Int> = Set<Int>()\n    values.add(1)\n}\n\
         fn field_mutation() -> Void {\n    mut value = MutableBox { value: 0 }\n    value.value = 1\n}\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert!(report["unresolved_calls"].get("math").is_none());
    assert!(report["unresolved_calls"].get("array_read").is_none());
    assert!(report["unresolved_calls"].get("stable_hash").is_none());
    assert!(report["unresolved_calls"].get("stringify").is_none());
    assert_eq!(
        report["unresolved_calls"]["dynamic_read"],
        serde_json::json!(["value.get"])
    );
    assert_eq!(
        report["unresolved_calls"]["dynamic_print"],
        serde_json::json!(["value.print"])
    );
    assert!(report["function_effects"].get("dynamic_print").is_none());
    assert_eq!(
        report["unresolved_calls"]["dynamic_normal"],
        serde_json::json!(["value.normal"])
    );
    assert!(report["function_effects"].get("dynamic_normal").is_none());
    assert_eq!(
        report["function_effects"]["draw"],
        serde_json::json!(["random(seed)"])
    );
    for function in [
        "list_push",
        "array_set",
        "map_set",
        "set_add",
        "field_mutation",
    ] {
        assert_eq!(
            report["function_effects"][function],
            serde_json::json!(["state(local)"]),
            "{function} must expose observable local-state mutation"
        );
        assert!(
            report["unresolved_calls"].get(function).is_none(),
            "{function} is a typed intrinsic or field mutation, not an unknown call"
        );
    }
    assert_eq!(
        report["classified_calls"]["list_push"],
        serde_json::json!(["values.push"])
    );
    assert_eq!(
        report["known_effect_free_calls"]["array_read"],
        serde_json::json!(["xs.get"])
    );
    assert_eq!(
        report["known_effect_free_calls"]["stable_hash"],
        serde_json::json!(["hash"])
    );
    assert_eq!(
        report["known_effect_free_calls"]["stringify"],
        serde_json::json!(["value.to_string"])
    );
    let local_target = report["resolved_call_targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["function"] == "calls_helper" && target["operation"] == "helper")
        .expect("the report must retain the operation-to-function target association");
    assert_eq!(local_target["targets"], serde_json::json!(["helper"]));
    assert_eq!(local_target["dispatch"], "static");
    assert_eq!(
        report["resolved_call_operations"]["calls_helper"],
        serde_json::json!(["helper"])
    );
}

#[test]
fn experimental_effect_report_tracks_trait_defaults_and_excludes_overrides() {
    let file = temp_source(
        "effects-trait-defaults.ostrin",
        "trait Output {\n\
             fn inherited(self) -> Void {\n        print(\"inherited\")\n    }\n\
             fn overridden(self) -> Void {\n        print(\"default\")\n    }\n}\n\
         record Console { marker: Int }\n\
         impl Output for Console {\n\
             fn overridden(self) -> Void {\n        println(\"override\")\n    }\n\
         }\n\
         fn exercise(console: Console) -> Void {\n\
             console.inherited()\n\
             console.overridden()\n\
         }\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(
        out.status.success(),
        "effect report failed: {}",
        stderr(&out)
    );
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");

    assert_eq!(
        report["function_effects"]["Console.inherited"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effects"]["Console.overridden"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effects"]["exercise"],
        serde_json::json!(["io"])
    );
    let sites = report["sites"].as_array().expect("sites must be an array");
    assert!(sites
        .iter()
        .any(|site| { site["function"] == "Console.inherited" && site["operation"] == "print" }));
    assert!(sites.iter().any(|site| {
        site["function"] == "Console.overridden" && site["operation"] == "println"
    }));
    assert!(!sites
        .iter()
        .any(|site| { site["function"] == "Console.overridden" && site["operation"] == "print" }));
    assert_eq!(
        report["effect_coverage"],
        serde_json::json!({"count_unit": "distinct_function_operation_edges", "known_calls": 4, "symbolic_calls": 0, "unresolved_calls": 0, "complete": true})
    );

    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR failed: {}", stderr(&hir));
    assert!(
        stdout(&hir).contains("hir effect edges: 2"),
        "{}",
        stdout(&hir)
    );
    assert!(stdout(&hir).contains("hir unresolved effect calls: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR failed: {}", stderr(&ir));
    assert!(
        stdout(&ir).contains("ir effect edges: 2"),
        "{}",
        stdout(&ir)
    );
    assert!(stdout(&ir).contains("ir unresolved effect calls: 0"));
    let _ = fs::remove_file(&file);
}

#[test]
fn experimental_effect_report_keeps_unknown_calls_unresolved() {
    let file = temp_source(
        "effects-unknown.ostrin",
        "fn main() -> Void {\n    value = 1 + mystery_host_operation()\n    value = nested_host_operation() + 1\n    - another_host_operation()\n    mystery_host_operation()\n    -minus_host_operation()\n    value = 1 + host.print()\n    print(\"known builtin\")\n}\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let artifact: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert_eq!(
        artifact["unresolved_calls"]["main"],
        serde_json::json!([
            "another_host_operation",
            "host.print",
            "minus_host_operation",
            "mystery_host_operation",
            "nested_host_operation"
        ])
    );
    let unresolved_sites = artifact["unresolved_call_sites"]
        .as_array()
        .expect("unresolved callsites must be reported as an array");
    assert_eq!(unresolved_sites.len(), 6);
    for (site, (operation, line, col)) in unresolved_sites.iter().zip([
        ("mystery_host_operation", 2, 17),
        ("nested_host_operation", 3, 13),
        ("another_host_operation", 4, 7),
        ("mystery_host_operation", 5, 5),
        ("minus_host_operation", 6, 6),
        ("host.print", 7, 17),
    ]) {
        assert_eq!(site["function"], "main");
        assert_eq!(site["operation"], operation);
        assert_eq!(site["line"], line);
        assert_eq!(site["col"], col);
        assert!(site["file"]
            .as_str()
            .is_some_and(|file| file.ends_with("effects-unknown.ostrin")));
    }
    assert_eq!(
        artifact["effect_coverage"],
        serde_json::json!({"count_unit": "distinct_function_operation_edges", "known_calls": 1, "symbolic_calls": 0, "unresolved_calls": 5, "complete": false}),
        "coverage still counts distinct operation edges, not source occurrences"
    );
    let text = run(&["--effect-report", &file]);
    assert!(text.status.success(), "stderr: {}", stderr(&text));
    assert!(stdout(&text).contains("unresolved call sites: 6"));
    assert!(stdout(&text).contains(":2:17 main -> mystery_host_operation (effect unknown)"));
    assert!(stdout(&text).contains(":3:13 main -> nested_host_operation (effect unknown)"));
    assert!(stdout(&text).contains(":4:7 main -> another_host_operation (effect unknown)"));
    assert!(stdout(&text).contains(":5:5 main -> mystery_host_operation (effect unknown)"));
    assert!(stdout(&text).contains(":6:6 main -> minus_host_operation (effect unknown)"));
    assert!(stdout(&text).contains(":7:17 main -> host.print (effect unknown)"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_report_keeps_function_value_calls_open() {
    let file = temp_source(
        "effects-indirect-function.ostrin",
        concat!(
            "fn apply(action: fn() -> Void) -> Void {\n",
            "    action()\n",
            "    action()\n",
            "}\n",
            "fn main() -> Void { apply(fn() { print(\"inside\") }) }\n"
        ),
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert_eq!(
        report["indirect_calls"]["apply"],
        serde_json::json!(["action"])
    );
    assert_eq!(
        report["open_effect_calls"]["apply"],
        serde_json::json!(["action"])
    );
    let indirect_sites = report["indirect_call_sites"]
        .as_array()
        .expect("indirect callsites must be reported as an array");
    assert_eq!(
        indirect_sites.len(),
        2,
        "duplicate invocations retain both sites"
    );
    for (site, line) in indirect_sites.iter().zip([2, 3]) {
        assert_eq!(site["function"], "apply");
        assert_eq!(site["operation"], "action");
        assert_eq!(site["line"], line);
        assert_eq!(site["col"], 5);
        assert!(site["file"]
            .as_str()
            .is_some_and(|file| file.ends_with("effects-indirect-function.ostrin")));
    }
    assert!(report["function_effects"].get("apply").is_none());
    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("hir indirect effect calls: 1"));
    assert!(stdout(&hir).contains("hir unresolved effect calls: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("ir indirect effect calls: 1"));
    assert!(stdout(&ir).contains("ir unresolved effect calls: 0"));
    let text = run(&["--effect-report", &file]);
    assert!(text.status.success(), "stderr: {}", stderr(&text));
    assert!(stdout(&text).contains("indirect call sites: 2"));
    assert!(stdout(&text)
        .contains(":2:5 apply -> action (indirect; effect status in open_effect_calls)"));
    assert!(stdout(&text)
        .contains(":3:5 apply -> action (indirect; effect status in open_effect_calls)"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_report_attributes_direct_lambda_effect_to_invocation() {
    let file = temp_source(
        "effects-direct-callback.ostrin",
        "fn invoke(action: fn() -> Void) -> Void { action() }\n\
         fn main() -> Void { invoke(fn() { print(\"run\") }) }\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert_eq!(
        report["function_effects"]["main"],
        serde_json::json!(["io"])
    );
    assert!(
        !report["open_effect_calls"]["main"]
            .as_array()
            .is_some_and(|calls| calls.iter().any(|call| call == "action")),
        "a known callback should close the callsite's callback effect row"
    );
    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("fn main() -> Void\n  effects: io"));
    assert!(stdout(&hir).contains("hir violations: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("effects: io"));
    assert!(stdout(&ir).contains("ir violations: 0"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_report_only_attributes_effects_from_invoked_callbacks() {
    let file = temp_source(
        "effects-callback-invocation-contract.ostrin",
        "fn invoke_first(action: fn() -> Void, deferred: fn() -> Void) -> Void { action() }\n\
         fn forward(action: fn() -> Void) -> Void { invoke_first(action, fn() { print(\"deferred\") }) }\n\
         fn ignore(action: fn() -> Void) -> Void {}\n\
         fn emit() -> Void { print(\"function value\") }\n\
         fn quiet() -> Void {}\n\
         fn main() -> Void { forward(fn() {}) }\n\
         fn main_named() -> Void { invoke_first(deferred: emit, action: fn() {}) }\n\
         fn main_callable() -> Void { invoke_first(emit, fn() {}) }\n\
         fn apply_unknown(action: fn() -> Void) -> Void { action() }\n\
         fn main_unknown(action: fn() -> Void) -> Void { apply_unknown(action) }\n\
         fn apply_alias(action: fn() -> Void) -> Void { saved: fn() -> Void = action\n\
             saved()\n\
         }\n\
         fn main_alias() -> Void { apply_alias(emit) }\n\
         fn apply_reassigned_alias(action: fn() -> Void) -> Void { mut saved: fn() -> Void = quiet
             saved = action
             saved()
         }\n\
         fn main_reassigned_alias() -> Void { apply_reassigned_alias(emit) }\n\
         fn call_known_alias() -> Void { saved: fn() -> Void = emit
             saved()
         }\n\
         fn invoke_mixed(action: fn() -> Void) -> Void { apply_unknown(emit)\n\
             apply_unknown(action)\n\
         }\n\
         fn main_mixed() -> Void { invoke_mixed(fn() {}) }\n\
         fn unknown_emitter() -> Void { hidden_host_operation() }\n\
         fn main_open_callback() -> Void { apply_unknown(unknown_emitter) }\n\
         fn nested_shadow(action: fn() -> Void) -> Void { saved: fn() -> Void = action\n\
             if true { saved: fn() -> Void = emit }\n\
             apply_unknown(saved)\n\
         }\n\
         fn nested_known_shadow() -> Void { saved: fn() -> Void = emit\n\
             if true { saved: fn() -> Void = quiet }\n\
             apply_unknown(saved)\n\
         }\n\
         fn unused_callbacks() -> Void {\n\
             invoke_first(fn() {}, fn() { print(\"not invoked\") })\n\
             ignore(fn() { print(\"also not invoked\") })\n\
         }\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    for function in ["main", "main_named", "unused_callbacks"] {
        assert!(
            !report["function_effects"][function]
                .as_array()
                .is_some_and(|row| row.iter().any(|effect| effect == "io")),
            "{function} inherited effects from a callback that was not invoked: {}",
            report["function_effects"]
        );
    }
    for function in ["invoke_first", "forward"] {
        assert!(
            !report["function_effects"][function]
                .as_array()
                .is_some_and(|row| row.iter().any(|effect| effect == "io")),
            "the open callback behavior of {function} became a fabricated known effect"
        );
    }
    assert_eq!(
        report["open_effect_calls"]["apply_unknown"],
        serde_json::json!(["action"]),
        "invoking a callback with no effect row must leave the wrapper open"
    );
    assert_eq!(
        report["open_effect_calls"]["main_unknown"],
        serde_json::json!(["action"]),
        "an unknown callback parameter must remain open through wrappers"
    );
    assert_eq!(
        report["function_effects"]["main_alias"],
        serde_json::json!(["io"]),
        "an invoked local alias of a known callback should preserve its known row"
    );
    assert_eq!(
        report["function_effects"]["main_reassigned_alias"],
        serde_json::json!(["io"]),
        "a straight-line alias reassignment must retain the proven callback identity"
    );
    assert_eq!(
        report["function_effects"]["call_known_alias"],
        serde_json::json!(["io"]),
        "calling a known local function through an alias must propagate its effects"
    );
    assert!(!report["unresolved_calls"]["call_known_alias"]
        .as_array()
        .is_some_and(|calls| calls.iter().any(|call| call == "saved")));
    assert!(
        !report["open_effect_calls"]["main_alias"]
            .as_array()
            .is_some_and(|calls| calls.iter().any(|call| call == "action")),
        "the known alias callback should discharge the generic open marker"
    );
    assert_eq!(
        report["function_effects"]["main_callable"],
        serde_json::json!(["io"]),
        "a known function value's effects should flow when its callback parameter is invoked"
    );
    assert_eq!(
        report["open_effect_calls"]["invoke_mixed"],
        serde_json::json!(["action"]),
        "a known sibling call must not close another callsite with an unknown callback"
    );
    assert_eq!(
        report["function_effects"]["main_mixed"],
        serde_json::json!(["io"]),
        "known callback effects should substitute at the outer callsite"
    );
    assert!(!report["open_effect_calls"]["main_mixed"]
        .as_array()
        .is_some_and(|calls| calls.iter().any(|call| call == "action")));
    assert_eq!(
        report["open_effect_calls"]["main_open_callback"],
        serde_json::json!(["hidden_host_operation"]),
        "substitution must retain unresolved calls from the known callback body"
    );
    assert!(
        report["open_effect_calls"]["nested_shadow"]
            .as_array()
            .is_some_and(|calls| calls.iter().any(|call| call == "action")),
        "an inner shadow must leave the outer callback alias open"
    );
    assert!(
        !report["function_effects"]["nested_shadow"]
            .as_array()
            .is_some_and(|row| row.iter().any(|effect| effect == "io")),
        "an inner shadow must not attribute the inner function's IO to the outer callback"
    );
    assert_eq!(
        report["function_effects"]["nested_known_shadow"],
        serde_json::json!(["io"]),
        "leaving a shadowing block must restore the outer known callback alias"
    );
    assert!(
        report["function_effects"]
            .as_object()
            .unwrap()
            .iter()
            .any(|(name, row)| {
                name.starts_with("forward::<lambda@") && row == &serde_json::json!(["io"])
            }),
        "the deferred lambda's own effect row was lost"
    );
    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("hir violations: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("ir violations: 0"));
    let _ = fs::remove_file(&file);
}

#[test]
fn experimental_effect_report_propagates_through_typed_list_combinators() {
    let file = temp_source(
        "effects-list-combinators.ostrin",
        "fn transform_io(value: Int) -> Int { print(\"item\")\n\
             value\n\
         }\n\
         fn map_io() -> Void { values: List<Int> = [1, 2]\n\
             mapped: List<Int> = values.map(transform_io)\n\
         }\n\
         fn map_pure() -> Void { values: List<Int> = [1, 2]\n\
             mapped: List<Int> = values.map(fn(value) { value })\n\
         }\n\
         fn map_inline_io() -> Void { values: List<Int> = [1]\n\
             mapped: List<Int> = values.map(fn(value) { print(value)\n\
                 value\n\
             })\n\
         }\n\
         fn map_open(callback: fn(Int) -> Int) -> Void { values: List<Int> = [1]\n\
             mapped: List<Int> = values.map(callback)\n\
         }\n\
         fn option_map_io(value: Option<Int>) -> Option<Int> { value.map(transform_io) }\n\
         fn result_map_io(value: Result<Int, String>) -> Result<Int, String> { value.map(transform_io) }\n\
         fn option_then_io(value: Option<Int>) -> Option<Int> { value.then(fn(item) { print(item)\n\
             Some(item)\n\
         }) }\n\
         fn result_then_io(value: Result<Int, String>) -> Result<Int, String> { value.then(fn(item) { print(item)\n\
             Ok(item)\n\
         }) }\n\
         fn transform_error(value: String) -> String { print(value)\n\
             value\n\
         }\n\
         fn result_map_err_io(value: Result<Int, String>) -> Result<Int, String> { value.map_err(transform_error) }\n\
         record Mapper { value: Int }\n\
         impl Mapper { fn map(self, callback: fn(Int) -> Int) -> Int { self.value } }\n\
         fn user_map_no_invoke(mapper: Mapper) -> Int { mapper.map(fn(value) { print(value)\n\
             value\n\
         }) }\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert_eq!(
        report["function_effects"]["map_io"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effects"]["map_inline_io"],
        serde_json::json!(["io"]),
        "an inline lambda's effects must flow through List.map"
    );
    for function in [
        "option_map_io",
        "option_then_io",
        "result_map_io",
        "result_map_err_io",
        "result_then_io",
    ] {
        assert_eq!(
            report["function_effects"][function],
            serde_json::json!(["io"]),
            "{function} must inherit the callback's IO effect"
        );
    }
    assert!(
        !report["function_effects"]["user_map_no_invoke"]
            .as_array()
            .is_some_and(|row| row.iter().any(|effect| effect == "io")),
        "a user-defined map method that ignores its callback must not inherit its effects"
    );
    assert!(
        !report["function_effects"]["map_pure"]
            .as_array()
            .is_some_and(|row| row.iter().any(|effect| effect == "io")),
        "a pure map callback must not invent IO"
    );
    assert!(
        report["open_effect_calls"]["map_open"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty()),
        "a function-typed parameter passed to map must keep the caller open"
    );
    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("fn map_io() -> Void\n  effects: io"));
    assert!(stdout(&hir).contains("hir violations: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("fn map_io() -> Void\n  effects: io"));
    assert!(stdout(&ir).contains("ir violations: 0"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_variables_survive_effect_report_hir_and_ir() {
    let file = temp_source(
        "effects-variables.ostrin",
        r#"fn invoke(callback: fn() -> Void) -> Void { callback() }
fn wrapper(action: fn() -> Void) -> Void { invoke(action) }
fn main() -> Void { wrapper(fn() { print("run") }) }
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(
        report["function_effect_variables"]["invoke"],
        serde_json::json!(["ε_callback"])
    );
    assert_eq!(
        report["function_effect_variables"]["wrapper"],
        serde_json::json!(["ε_action"])
    );
    assert_eq!(
        report["function_effect_signatures"]["invoke"]["variables"],
        serde_json::json!(["ε_callback"])
    );
    assert_eq!(
        report["function_effect_signatures"]["invoke"]["row_closed"],
        serde_json::json!(false),
        "a symbolic callback is covered, but its effect row remains polymorphic"
    );
    assert_eq!(
        report["function_effect_signatures"]["invoke"]["open_calls"],
        serde_json::json!([])
    );
    assert_eq!(
        report["symbolic_effect_calls"]["invoke"],
        serde_json::json!(["callback"])
    );
    assert_eq!(report["unresolved_calls"]["invoke"], serde_json::json!([]));
    assert_eq!(report["effect_coverage"]["symbolic_calls"], 1);
    assert_eq!(report["effect_coverage"]["unresolved_calls"], 0);
    assert_eq!(
        report["function_effect_signatures"]["main"]["effects"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"],
        serde_json::json!(true)
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["purity_proven"],
        serde_json::json!(false)
    );
    assert_eq!(
        report["effect_variable_substitutions"]["wrapper"],
        serde_json::json!([{
            "callee": "invoke",
            "callee_parameter": "callback",
            "caller_parameter": "action"
        }])
    );
    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir)
        .contains("fn wrapper(action: fn() -> Void) -> Void\n  effect variables: ε_action"));
    assert!(stdout(&hir).contains("effect substitution: ε_callback <- ε_action via invoke"));
    assert!(stdout(&hir).contains("hir violations: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir)
        .contains("fn wrapper(action: fn() -> Void) -> Void\n  effect variables: ε_action"));
    assert!(stdout(&ir).contains("effect substitution: ε_callback <- ε_action via invoke"));
    assert!(stdout(&ir).contains("ir violations: 0"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_variables_compose_through_generic_callback_wrappers() {
    let file = temp_source(
        "effects-generic-callback-wrappers.ostrin",
        r#"fn apply<T>(value: T, action: fn(T) -> Void) -> Void { action(value) }
fn forward<U>(value: U, action: fn(U) -> Void) -> Void { apply(value, action) }
fn output(value: Int) -> Void { print("effect") }
fn unknown(value: Int) -> Void { host_effect() }
fn main() -> Void { forward(2, output) }
fn open_main() -> Void { forward(2, unknown) }
"#,
    );

    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    for function in ["apply", "forward"] {
        assert_eq!(
            report["function_effect_signatures"][function]["variables"],
            serde_json::json!(["ε_action"]),
            "{function} must preserve its generic callback effect variable"
        );
        assert_eq!(
            report["function_effect_signatures"][function]["row_closed"],
            serde_json::json!(false),
            "a generic callback row remains symbolic until a caller supplies a callback"
        );
    }
    assert_eq!(
        report["effect_variable_substitutions"]["forward"],
        serde_json::json!([{
            "callee": "apply",
            "callee_parameter": "action",
            "caller_parameter": "action"
        }])
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["effects"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"],
        serde_json::json!(true)
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["purity_proven"],
        serde_json::json!(false)
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["open_calls"],
        serde_json::json!(["host_effect"]),
        "an unknown effect must remain open through generic callback wrappers"
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["row_closed"],
        serde_json::json!(false)
    );
    assert_eq!(report["effect_coverage"]["symbolic_calls"], 1);
    assert_eq!(report["effect_coverage"]["unresolved_calls"], 1);

    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("effect substitution: ε_action <- ε_action via apply"));
    assert!(stdout(&hir).contains("fn main() -> Void\n  effects: io"));
    assert!(stdout(&hir).contains("fn open_main() -> Void\n  unresolved effect calls: host_effect"));
    assert!(stdout(&hir).contains("hir violations: 0"));

    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("effect substitution: ε_action <- ε_action via apply"));
    assert!(stdout(&ir).contains("ir fn main() -> Void\n  effects: io"));
    assert!(
        stdout(&ir).contains("ir fn open_main() -> Void\n  unresolved effect calls: host_effect")
    );
    assert!(stdout(&ir).contains("ir violations: 0"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_variables_compose_through_imported_generic_wrappers() {
    let project = std::env::temp_dir().join(format!(
        "ostrin_effect_module_callbacks_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&project);
    fs::create_dir_all(&project).unwrap();
    fs::write(
        project.join("ostrin.toml"),
        "[package]\nname = \"effect_module_probe\"\nversion = \"0.1.0\"\nentry = \"main.ostrin\"\n",
    )
    .unwrap();
    fs::write(
        project.join("shared.ostrin"),
        "pub fn apply<T>(value: T, action: fn(T) -> Void) -> Void { action(value) }\n",
    )
    .unwrap();
    fs::write(
        project.join("main.ostrin"),
        r#"import shared
fn output(value: Int) -> Void { print("effect") }
fn unknown(value: Int) -> Void { host_effect() }
fn wrapper() -> Void { shared.apply(2, output) }
fn open_main() -> Void { shared.apply(2, unknown) }
fn main() -> Void { wrapper() }
"#,
    )
    .unwrap();
    let project_path = project.display().to_string();

    let out = run(&["--effect-report", "--json", "--project", &project_path]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["function_effect_signatures"]["shared::apply"]["variables"],
        serde_json::json!(["ε_action"])
    );
    assert_eq!(
        report["function_effect_signatures"]["wrapper"]["effects"],
        serde_json::json!(["io"]),
        "a known callback effect must propagate through the imported generic function"
    );
    assert_eq!(
        report["function_effect_signatures"]["wrapper"]["row_closed"],
        serde_json::json!(true)
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["open_calls"],
        serde_json::json!(["host_effect"]),
        "an unknown callback effect must remain open across a module boundary"
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["row_closed"],
        serde_json::json!(false)
    );
    assert_eq!(
        report["effect_coverage"]["symbolic_calls"],
        serde_json::json!(1)
    );
    assert_eq!(
        report["effect_coverage"]["unresolved_calls"],
        serde_json::json!(1)
    );

    let hir = run(&["--hir", "--project", &project_path]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("fn wrapper() -> Void\n  effects: io"));
    assert!(stdout(&hir).contains("fn open_main() -> Void\n  unresolved effect calls: host_effect"));
    assert!(stdout(&hir).contains("hir violations: 0"));

    let ir = run(&["--ir", "--project", &project_path]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("ir fn wrapper() -> Void\n  effects: io"));
    assert!(
        stdout(&ir).contains("ir fn open_main() -> Void\n  unresolved effect calls: host_effect")
    );
    assert!(stdout(&ir).contains("ir violations: 0"));

    fs::remove_dir_all(project).unwrap();
}

#[test]
fn experimental_effect_signatures_compose_through_callbacks_without_claiming_purity() {
    let file = temp_source(
        "effects-signature-composition.ostrin",
        r#"fn invoke(callback: fn() -> Void) -> Void { callback() }
fn wrap(callback: fn() -> Void) -> Void { invoke(callback) }
fn forward(callback: fn() -> Void) -> Void { wrap(callback) }
fn pure_callback() -> Void {}
fn io_callback() -> Void { print("io") }
fn unresolved_callback() -> Void { host_effect() }
fn pure_call() -> Void { forward(pure_callback) }
fn io_call() -> Void { forward(io_callback) }
fn open_call() -> Void { forward(unresolved_callback) }
fn symbolic_call(callback: fn() -> Void) -> Void { forward(callback) }
fn main() -> Void {}
"#,
    );

    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    for function in ["pure_callback", "pure_call", "main"] {
        assert_eq!(
            report["function_effect_signatures"][function]["effects"],
            serde_json::json!([]),
            "{function} should have no inferred known effects"
        );
        assert_eq!(
            report["function_effect_signatures"][function]["row_closed"],
            serde_json::json!(true),
            "{function} should have a closed inferred row"
        );
        assert_eq!(
            report["function_effect_signatures"][function]["purity_proven"],
            serde_json::json!(false),
            "a closed empty inventory row must not be presented as a purity proof"
        );
    }
    assert_eq!(
        report["function_effect_signatures"]["io_call"]["effects"],
        serde_json::json!(["io"])
    );
    assert_eq!(
        report["function_effect_signatures"]["io_call"]["row_closed"],
        serde_json::json!(true)
    );
    assert_eq!(
        report["function_effect_signatures"]["open_call"]["open_calls"],
        serde_json::json!(["host_effect"]),
        "a known callback body with an unresolved operation must remain open"
    );
    assert_eq!(
        report["function_effect_signatures"]["open_call"]["row_closed"],
        serde_json::json!(false)
    );
    for function in ["invoke", "wrap", "forward", "symbolic_call"] {
        assert_eq!(
            report["function_effect_signatures"][function]["variables"],
            serde_json::json!(["ε_callback"]),
            "{function} should preserve its callback effect variable"
        );
        assert_eq!(
            report["function_effect_signatures"][function]["row_closed"],
            serde_json::json!(false),
            "an unresolved symbolic callback is not a closed effect row"
        );
    }

    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("fn open_call() -> Void\n  unresolved effect calls: host_effect"));
    assert!(stdout(&hir).contains("hir violations: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(
        stdout(&ir).contains("ir fn open_call() -> Void\n  unresolved effect calls: host_effect")
    );
    assert!(stdout(&ir).contains("ir violations: 0"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_signature_does_not_hide_unknown_calls_with_callback_suffixes() {
    let file = temp_source(
        "effects-callback-name-collision.ostrin",
        r#"fn invoke_and_unknown(callback: fn() -> Void) -> Void {
    callback()
    host.callback()
}
fn io_callback() -> Void { print("callback") }
fn main() -> Void { invoke_and_unknown(io_callback) }
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(
        report["function_effect_signatures"]["invoke_and_unknown"]["open_calls"],
        serde_json::json!(["host.callback"]),
        "an unrelated unresolved member call must not be mistaken for ε_callback"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["open_calls"],
        serde_json::json!(["host.callback"]),
        "substituting the known callback must not close another unknown call"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"],
        serde_json::json!(false)
    );
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_drop_uses_typed_recursive_destructor_effects() {
    let file = temp_source(
        "effects-typed-drop.ostrin",
        r#"record SafeChild { text: String }
record SafeValue {
    child: SafeChild
    labels: List<String>
}
record TaskValue {
    task: Task<Int>
}
fn release_string(value: String) -> Void { drop(value) }
fn release_safe(value: SafeValue) -> Void { drop(value) }
fn release_task_record(value: TaskValue) -> Void { drop(value) }
fn release_task_list(values: List<Task<Int>>) -> Void { drop(values) }
fn release_generic<T>(value: T) -> Void { drop(value) }
fn main() -> Void {
    task = spawn { 1 }
    drop(task)
}
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        stdout(&out),
        stderr(&out)
    );
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    for function in ["release_string", "release_safe"] {
        assert_eq!(report["function_effects"].get(function), None);
        assert_eq!(
            report["known_effect_free_calls"][function],
            serde_json::json!(["drop"]),
            "known type destructor in {function} has no host effect"
        );
        assert_eq!(report["unresolved_calls"].get(function), None);
    }
    for function in ["release_task_record", "release_task_list", "main"] {
        assert_eq!(
            report["function_effects"][function],
            serde_json::json!(["concurrency"]),
            "dropping a task handle in {function} can interact with the scheduler"
        );
        assert_eq!(report["unresolved_calls"].get(function), None);
    }
    assert_eq!(
        report["unresolved_calls"]["release_generic"],
        serde_json::json!(["drop"]),
        "the generic payload destructor must remain open"
    );
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_signature_keeps_unknown_calls_inside_known_callbacks_open() {
    let file = temp_source(
        "effects-open-known-callback-body.ostrin",
        r#"fn invoke(callback: fn() -> Void) -> Void { callback() }
fn host_callback() -> Void { host.callback() }
fn caller() -> Void { invoke(host_callback) }
fn main() -> Void { caller() }
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    for function in ["host_callback", "caller", "main"] {
        assert_eq!(
            report["function_effect_signatures"][function]["open_calls"],
            serde_json::json!(["host.callback"]),
            "the open call in the known callback body must remain visible in {function}"
        );
        assert_eq!(
            report["function_effect_signatures"][function]["row_closed"],
            serde_json::json!(false),
            "{function} must not receive a falsely closed effect row"
        );
    }
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_signatures_compose_through_closure_captured_callbacks() {
    let file = temp_source(
        "effects-closure-captured-callback.ostrin",
        r#"fn wrapper(action: fn() -> Void) -> Void {
    deferred: fn() -> Void = fn() { action() }
    deferred()
}
fn io_action() -> Void { print("effect") }
fn unknown_action() -> Void { host.callback() }
fn main() -> Void { wrapper(io_action) }
fn open_main() -> Void { wrapper(unknown_action) }
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["function_effect_signatures"]["wrapper"]["variables"],
        serde_json::json!(["ε_action"]),
        "the callback invoked by a captured closure remains a symbolic row variable"
    );
    assert_eq!(
        report["function_effect_signatures"]["wrapper"]["open_calls"],
        serde_json::json!([]),
        "a local closure call with a known captured callback has a verified effect edge"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["effects"],
        serde_json::json!(["io"]),
        "the concrete callback row must reach the caller through the closure"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"],
        true
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["open_calls"],
        serde_json::json!(["host.callback"]),
        "an unresolved effect in a captured callback must remain open without keeping the local closure call open"
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["row_closed"],
        false
    );
    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    let hir_text = stdout(&hir);
    assert!(hir_text.contains("hir violations: 0"));
    assert!(
        hir_text.contains("[effect variables: ε_action]")
            && hir_text.contains("effect substitution: ε_action <- ε_action via wrapper::<lambda@"),
        "HIR must retain the captured callback row and its local closure edge: {hir_text}"
    );
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    let ir_text = stdout(&ir);
    assert!(ir_text.contains("ir violations: 0"));
    assert!(
        ir_text.contains("closure wrapper$closure")
            && ir_text.contains("(effect source: wrapper::<lambda@")
            && ir_text.contains("effect variables: ε_action"),
        "IR must retain the captured callback row on the synthesized closure: {ir_text}"
    );
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_signatures_compose_through_nested_captured_closures() {
    let file = temp_source(
        "effects-nested-closure-captured-callback.ostrin",
        r#"fn wrapper(action: fn() -> Void) -> Void {
    first: fn() -> Void = fn() {
        deferred: fn() -> Void = fn() { action() }
        deferred()
    }
    first()
}
fn io_action() -> Void { print("effect") }
fn unknown_action() -> Void { host.callback() }
fn main() -> Void { wrapper(io_action) }
fn open_main() -> Void { wrapper(unknown_action) }
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["function_effect_signatures"]["main"]["effects"],
        serde_json::json!(["io"]),
        "the concrete callback row must pass through both local closures"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"],
        true
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["open_calls"],
        serde_json::json!(["host.callback"]),
        "an unknown effect inside the captured callback must remain open"
    );
    assert_eq!(
        report["effect_variable_substitutions"]["wrapper"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "the outer function must substitute its callback into the first closure"
    );
    let nested_lambda = report["effect_variable_substitutions"]
        .as_object()
        .unwrap()
        .keys()
        .find(|name| name.starts_with("wrapper::<lambda@"))
        .expect("the first closure must forward its captured callback to the nested closure");
    assert_eq!(
        report["effect_variable_substitutions"][nested_lambda]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    let hir_text = stdout(&hir);
    assert!(hir_text.contains("hir violations: 0"), "{hir_text}");
    assert!(hir_text.contains("effect substitution: ε_action <- ε_action via wrapper::<lambda@"));

    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    let ir_text = stdout(&ir);
    assert!(ir_text.contains("ir violations: 0"), "{ir_text}");
    assert!(
        ir_text.contains("closure wrapper$closure0$closure0")
            && ir_text.contains("effect variables: ε_action"),
        "IR must preserve effect metadata on the nested closure: {ir_text}"
    );
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_signatures_follow_a_directly_returned_closure() {
    let file = temp_source(
        "effects-returned-closure.ostrin",
        r#"fn main() -> Void {
    deferred: fn() -> Void = make(io_action)
    deferred()
}
fn main_direct_call() -> Void {
    make(io_action)()
}
fn main_alias() -> Void {
    deferred: fn() -> Void = make_alias(io_action)
    deferred()
}
fn main_same_branch_alias() -> Void {
    deferred: fn() -> Void = choose_same(io_action, true)
    deferred()
}
fn main_match_alias() -> Void {
    deferred: fn() -> Void = choose_match(io_action, Left)
    deferred()
}
fn main_guarded_match() -> Void {
    deferred: fn() -> Void = choose_guarded(io_action, Left, true)
    deferred()
}
fn open_alias() -> Void {
    deferred: fn() -> Void = make_alias(unknown_action)
    deferred()
}
fn open_main() -> Void {
    deferred: fn() -> Void = make(unknown_action)
    deferred()
}
fn discard() -> Void {
    deferred: fn() -> Void = make(io_action)
}
fn io_action() -> Void { print("effect") }
fn unknown_action() -> Void { host.callback() }
fn make(action: fn() -> Void) -> fn() -> Void {
    return fn() { action() }
}
fn make_alias(action: fn() -> Void) -> fn() -> Void {
    deferred = fn() { action() }
    return deferred
}
fn choose_same(action: fn() -> Void, flag: Bool) -> fn() -> Void {
    deferred = fn() { action() }
    if flag { deferred } else { deferred }
}
enum Choice { Left Right }
fn choose_match(action: fn() -> Void, choice: Choice) -> fn() -> Void {
    deferred = fn() { action() }
    match choice {
        _ => deferred,
    }
}
fn choose_guarded(action: fn() -> Void, choice: Choice, flag: Bool) -> fn() -> Void {
    deferred = fn() { action() }
    match choice {
        Left if flag => deferred,
        _ => deferred,
    }
}
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["function_effect_signatures"]["make"]["effects"],
        serde_json::json!([]),
        "creating and returning the closure must not execute its callback"
    );
    assert_eq!(
        report["function_effect_signatures"]["make"]["variables"],
        serde_json::json!([]),
        "the factory's row must not inherit the deferred callback variable"
    );
    assert_eq!(
        report["function_effect_signatures"]["make"]["purity_proven"], false,
        "an empty factory row is not a proof of purity"
    );
    assert_eq!(
        report["function_effect_signatures"]["discard"]["effects"],
        serde_json::json!([]),
        "constructing and discarding the closure must not attribute its deferred IO"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["effects"],
        serde_json::json!(["io"]),
        "invoking the returned closure must propagate the actual callback's effect"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"],
        true
    );
    assert_eq!(
        report["function_effect_signatures"]["main_direct_call"]["effects"],
        serde_json::json!(["io"]),
        "directly invoking a returned closure must propagate its captured callback effect"
    );
    assert_eq!(
        report["function_effect_signatures"]["main_direct_call"]["row_closed"], true,
        "a directly invoked statically identified closure must keep its effect row closed"
    );
    assert_eq!(
        report["function_effect_signatures"]["make_alias"]["effects"],
        serde_json::json!([]),
        "returning a local closure alias must not execute its callback"
    );
    assert_eq!(
        report["function_effect_signatures"]["main_alias"]["effects"],
        serde_json::json!(["io"]),
        "invoking a single returned local closure alias must propagate its captured callback effect"
    );
    assert_eq!(
        report["function_effect_signatures"]["main_alias"]["row_closed"],
        true
    );
    assert_eq!(
        report["function_effect_signatures"]["choose_same"]["effects"],
        serde_json::json!([]),
        "choosing the same closure identity across branches must defer its callback effect"
    );
    assert_eq!(
        report["function_effect_signatures"]["main_same_branch_alias"]["effects"],
        serde_json::json!(["io"]),
        "a branch-selected alias with one closure identity must propagate its callback effect"
    );
    assert_eq!(
        report["function_effect_signatures"]["main_same_branch_alias"]["row_closed"],
        true
    );
    assert_eq!(
        report["function_effect_signatures"]["choose_match"]["effects"],
        serde_json::json!([]),
        "a match that returns the same closure identity must not execute its callback"
    );
    assert_eq!(
        report["function_effect_signatures"]["main_match_alias"]["effects"],
        serde_json::json!(["io"]),
        "exhaustive match arms returning one identity must propagate its callback effect"
    );
    assert_eq!(
        report["function_effect_signatures"]["main_match_alias"]["row_closed"],
        true
    );
    assert_eq!(
        report["function_effect_signatures"]["main_guarded_match"]["row_closed"], false,
        "a guarded match arm must leave closure identity unresolved"
    );
    assert_eq!(
        report["function_effect_signatures"]["main_guarded_match"]["open_calls"],
        serde_json::json!(["deferred"])
    );
    assert_eq!(
        report["function_effect_signatures"]["open_alias"]["open_calls"],
        serde_json::json!(["host.callback"]),
        "unknown effects captured by an aliased returned closure must remain open"
    );
    assert_eq!(
        report["function_effect_signatures"]["open_main"]["open_calls"],
        serde_json::json!(["host.callback"]),
        "unknown effects in a returned closure must remain open at its invocation"
    );

    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    assert!(stdout(&hir).contains("hir violations: 0"));
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    assert!(stdout(&ir).contains("ir violations: 0"));
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_signatures_keep_ambiguous_returned_closures_open() {
    let file = temp_source(
        "effects-ambiguous-returned-closure.ostrin",
        r#"fn choose(action: fn() -> Void, flag: Bool) -> fn() -> Void {
    if flag { fn() { action() } } else { fn() { action() } }
}
fn choose_mixed(action: fn() -> Void, flag: Bool) -> fn() -> Void {
    if flag { fn() { action() } } else { unknown_action }
}
fn choose_mutating(action: fn() -> Void, flag: Bool) -> fn() -> Void {
    deferred = fn() { action() }
    if flag { deferred = unknown_action }
    deferred
}
fn io_action() -> Void { print("effect") }
fn unknown_action() -> Void { host.callback() }
fn main() -> Void {
    deferred: fn() -> Void = choose(io_action, true)
    deferred()
}
fn mixed_main() -> Void {
    deferred: fn() -> Void = choose_mixed(io_action, true)
    deferred()
}
fn mutating_main() -> Void {
    deferred: fn() -> Void = choose_mutating(io_action, true)
    deferred()
}
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["function_effect_signatures"]["main"]["effects"],
        serde_json::json!(["io"]),
        "the known callback effect may be retained as a safe over-approximation"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"], false,
        "a conditional choice between closures is not assigned one precise identity"
    );
    assert_eq!(
        report["function_effect_signatures"]["main"]["open_calls"],
        serde_json::json!(["deferred"]),
        "invoking an ambiguous returned closure must remain explicitly open"
    );
    assert_eq!(
        report["function_effect_signatures"]["mixed_main"]["row_closed"], false,
        "a known closure on one branch cannot close a return with an unknown alternative"
    );
    assert_eq!(
        report["function_effect_signatures"]["mixed_main"]["open_calls"],
        serde_json::json!(["deferred"])
    );
    assert_eq!(
        report["function_effect_signatures"]["mutating_main"]["row_closed"], false,
        "a conditional reassignment must invalidate the earlier closure identity"
    );
    assert_eq!(
        report["function_effect_signatures"]["mutating_main"]["open_calls"],
        serde_json::json!(["deferred"])
    );
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_report_keeps_type_invalid_partial_matches_open() {
    let file = temp_source(
        "effects-partial-returned-closure-match.ostrin",
        r#"enum Choice { Left Right }
fn choose(action: fn() -> Void, choice: Choice) -> fn() -> Void {
    deferred = fn() { action() }
    match choice { Left => deferred }
}
fn main() -> Void {
    deferred: fn() -> Void = choose(io_action, Left)
    deferred()
}
fn io_action() -> Void { print("effect") }
"#,
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["effect_closure"]["status"], "open",
        "a type-invalid partial match cannot claim global effect closure"
    );
    assert!(report["effect_closure"]["type_errors"].as_u64().unwrap() > 0);
    assert_eq!(
        report["function_effect_signatures"]["main"]["row_closed"], false,
        "type errors must keep per-function effect rows open"
    );
    assert!(
        report["function_effect_signatures"]["main"]["type_errors"]
            .as_u64()
            .unwrap()
            > 0
    );
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_effect_report_separates_lambda_creation_from_indirect_execution() {
    let file = temp_source(
        "effects-lambda-execution.ostrin",
        "fn invoke(action: fn() -> Void) -> Void { action() }\n\
         fn make_only() -> Void { action: fn() -> Void = fn() { print(\"deferred\") } }\n\
         fn wrapper(action: fn() -> Void) -> Void { invoke(action) }\n\
         fn forwarding(action: fn() -> Void) -> Void { wrapper(action) }\n\
         fn main() -> Void { forwarding(fn() { print(\"run\") }) }\n",
    );
    let out = run(&["--effect-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("effect report must be JSON");
    assert!(report["function_effects"].get("make_only").is_none());
    assert_eq!(
        report["open_effect_calls"]["wrapper"],
        serde_json::json!(["action"])
    );
    assert!(!report["open_effect_calls"]["main"]
        .as_array()
        .is_some_and(|calls| calls.iter().any(|call| call == "action")));
    assert_eq!(
        report["open_effect_calls"]["forwarding"],
        serde_json::json!(["action"])
    );
    assert_eq!(
        report["function_effects"]["main"],
        serde_json::json!(["io"])
    );
    assert!(!report["open_effect_calls"]["main"]
        .as_array()
        .is_some_and(|calls| calls.iter().any(|call| call == "action")));
    let lambda_rows = report["function_effects"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(name, _)| name.starts_with("make_only::<lambda@"))
        .collect::<Vec<_>>();
    assert_eq!(lambda_rows.len(), 1);
    assert_eq!(lambda_rows[0].1, &serde_json::json!(["io"]));
    let hir = run(&["--hir", &file]);
    assert!(hir.status.success(), "HIR stderr: {}", stderr(&hir));
    let hir_text = stdout(&hir);
    assert!(
        hir_text.contains("[effects: io]"),
        "HIR lost the lambda row: {hir_text}"
    );
    assert!(
        !hir_text.contains("fn make_only() -> Void\n  effects: io"),
        "creating the closure must not attribute its deferred IO to make_only"
    );
    let ir = run(&["--ir", &file]);
    assert!(ir.status.success(), "IR stderr: {}", stderr(&ir));
    let ir_text = stdout(&ir);
    assert!(
        ir_text.contains("closure make_only$closure")
            && ir_text.contains("(effect source: make_only::<lambda@"),
        "IR must retain the source identity of the synthesized closure: {ir_text}"
    );
    assert!(
        ir_text.contains("effects: io"),
        "IR lost the lambda row: {ir_text}"
    );
    let _ = fs::remove_file(file);
}

#[test]
fn experimental_provenance_report_contains_source_hash_and_effects() {
    let out = run(&[
        "--provenance-report",
        "--json",
        "--target",
        "wasm32-wasi",
        &example_path("measurement_scalar.ostrin"),
    ]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let artifact: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("provenance report must be JSON");
    assert_eq!(artifact["schema"], "ostrin.provenance/v0");
    assert_eq!(artifact["experimental"], true);
    assert_eq!(artifact["verified"], false);
    assert_eq!(artifact["compiler"]["target"], "wasm32-wasi");
    assert_eq!(artifact["runtime"]["schema"], "ostrin.runtime/v1");
    assert_eq!(artifact["runtime"]["status"], "partial");
    assert_eq!(artifact["runtime"]["target"], "wasm32-wasi");
    assert_eq!(artifact["runtime"]["wasi"], "preview1");
    assert_eq!(artifact["runtime"]["runner"], "WASI host");
    assert!(artifact["runtime"]["compiler_lockfile"]["sha256"]
        .as_str()
        .is_some_and(|hash| hash.starts_with("sha256:") && hash.len() == 71));
    assert!(artifact["runtime"]["missing"]
        .as_array()
        .is_some_and(|missing| missing.iter().any(|item| item == "input snapshots")));
    let entry = artifact["program"]["entry"]
        .as_str()
        .expect("repository entry should use a portable relative path");
    assert!(!std::path::Path::new(entry).is_absolute());
    assert!(
        entry.ends_with("examples/measurement_scalar.ostrin")
            || entry.ends_with("examples\\measurement_scalar.ostrin")
    );
    let repository_path = std::env::current_dir().expect("test working directory");
    assert!(!artifact
        .to_string()
        .contains(&repository_path.display().to_string()));
    assert!(!artifact
        .to_string()
        .contains(&repository_path.to_string_lossy().replace('\\', "/")));
    assert!(artifact["program"]["source_hash"]
        .as_str()
        .is_some_and(|hash| hash.starts_with("sha256:") && hash.len() == 71));
    assert!(artifact["activity"]["effects"]
        .as_array()
        .is_some_and(|effects| effects.iter().any(|effect| effect == "measurement")));
    assert_eq!(artifact["reproducibility"]["level"], "unverified");

    let text = run(&[
        "--provenance-report",
        &example_path("measurement_scalar.ostrin"),
    ]);
    assert!(text.status.success(), "stderr: {}", stderr(&text));
    assert!(stdout(&text).contains("provenance-report: experimental artifact"));
    assert!(stdout(&text).contains("source-hash: sha256:"));
}

#[test]
fn provenance_report_preserves_open_effects_and_callback_variables() {
    let file = temp_source(
        "provenance-open-effect-callback.ostrin",
        r#"fn invoke(callback: fn() -> Void) -> Void { callback() }
fn host_callback() -> Void { host.callback() }
fn caller() -> Void { invoke(host_callback) }
fn main() -> Void {
    caller()
    print("temporary input")
}
"#,
    );
    let out = run(&["--provenance-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let artifact: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("provenance report must be JSON");
    assert!(artifact["program"]["entry"].is_null());
    assert_eq!(
        artifact["activity"]["function_effect_signatures"]["invoke"]["variables"],
        serde_json::json!(["ε_callback"])
    );
    assert_eq!(
        artifact["activity"]["function_effect_signatures"]["invoke"]["purity_proven"],
        false
    );
    assert_eq!(
        artifact["reproducibility"]["level"], "unverified",
        "open callbacks and host calls must not be described as an R0 candidate"
    );
    assert_eq!(artifact["activity"]["effect_coverage"]["complete"], false);
    let unresolved_sites = artifact["activity"]["unresolved_call_sites"]
        .as_array()
        .expect("provenance should retain unresolved callsite evidence");
    assert_eq!(unresolved_sites.len(), 1);
    assert!(unresolved_sites[0]["file"].is_null());
    let effect_sites = artifact["activity"]["sites"]
        .as_array()
        .expect("classified effect sites should be present");
    assert!(!effect_sites.is_empty());
    assert!(effect_sites.iter().all(|site| site["file"].is_null()));
    assert!(!artifact
        .to_string()
        .contains(&std::env::temp_dir().display().to_string()));
    assert!(!artifact
        .to_string()
        .contains(&std::env::temp_dir().to_string_lossy().replace('\\', "/")));
    assert_eq!(
        artifact["reproducibility"]["evidence_requirements"]["model"],
        "constraints-only"
    );
    assert_eq!(
        artifact["reproducibility"]["evidence_requirements"]["guarantee"],
        false
    );
    assert!(
        artifact["reproducibility"]["evidence_requirements"]["requirements"]
            .as_array()
            .is_some_and(|requirements| {
                requirements
                    .iter()
                    .any(|item| item == "callback_effect_rows")
                    && requirements
                        .iter()
                        .any(|item| item == "resolve_or_capture_unknown_calls")
            })
    );
    for function in ["host_callback", "caller", "main"] {
        assert_eq!(
            artifact["activity"]["function_effect_signatures"][function]["open_calls"],
            serde_json::json!(["host.callback"]),
            "provenance must preserve the open operation in {function}"
        );
        assert_eq!(
            artifact["activity"]["function_effect_signatures"][function]["row_closed"],
            false
        );
    }
    assert!(artifact["activity"]["indirect_calls"]
        .as_array()
        .is_some_and(|calls| calls.iter().any(|entry| {
            entry["function"] == "invoke" && entry["calls"] == serde_json::json!(["callback"])
        })));
    let _ = fs::remove_file(file);
}

#[test]
fn provenance_report_maps_effects_to_required_reproducibility_evidence() {
    let file = temp_source(
        "provenance-effect-evidence-requirements.ostrin",
        r#"fn main() -> Void {
    data = read_file("measurements.csv")
    rng_value = rng(17)
    samples = rng_value.randn([8])
    print(samples.mean())
}
"#,
    );
    let out = run(&["--provenance-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let artifact: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("provenance report must be JSON");
    let requirements = artifact["reproducibility"]["evidence_requirements"]["requirements"]
        .as_array()
        .expect("evidence requirements must be an array");
    for required in [
        "input_snapshots_and_hashes",
        "seed_and_rng_algorithm",
        "captured_outputs_and_hashes",
    ] {
        assert!(
            requirements.iter().any(|item| item == required),
            "missing {required}: {requirements:?}"
        );
    }
    assert_eq!(artifact["reproducibility"]["level"], "unverified");
    assert_eq!(
        artifact["reproducibility"]["evidence_requirements"]["guarantee"],
        false
    );
    let _ = fs::remove_file(file);
}

#[test]
fn provenance_report_keeps_local_state_without_external_capture_requirement() {
    let file = temp_source(
        "provenance-local-state-requirements.ostrin",
        r#"fn main() -> Void {
    mut values: List<Int> = []
    values.push(1)
}
"#,
    );
    let out = run(&["--provenance-report", "--json", &file]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let artifact: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("provenance report must be JSON");
    let signature = &artifact["activity"]["function_effect_signatures"]["main"];
    assert!(signature["effects"]
        .as_array()
        .is_some_and(|effects| { effects.iter().any(|effect| effect == "state(local)") }));
    let requirements = artifact["reproducibility"]["evidence_requirements"]["requirements"]
        .as_array()
        .expect("evidence requirements must be an array");
    assert!(!requirements
        .iter()
        .any(|item| item == "input_snapshots_and_hashes"));
    let _ = fs::remove_file(file);
}

#[test]
fn provenance_report_hashes_nearby_project_manifest_and_lockfile() {
    let out = run(&[
        "--provenance-report",
        "--json",
        "--target",
        "wasm32-wasi",
        &example_path("data_project/app/main.ostrin"),
    ]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let artifact: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("provenance report must be JSON");
    assert_eq!(
        artifact["runtime"]["project"]["manifest"]["path"],
        "ostrin.toml"
    );
    assert!(artifact["runtime"]["project"]["manifest"]["sha256"]
        .as_str()
        .is_some_and(|hash| hash.starts_with("sha256:") && hash.len() == 71));
    assert_eq!(
        artifact["runtime"]["project"]["lockfile"]["path"],
        "ostrin.lock"
    );
    assert!(artifact["runtime"]["project"]["lockfile"]["sha256"]
        .as_str()
        .is_some_and(|hash| hash.starts_with("sha256:") && hash.len() == 71));
}

#[test]
fn compiler_exports_symbols_and_signatures_for_editor_tools() {
    let out = run(&["--symbols", "--json", &example_path("advanced.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("\"kind\":\"function\""));
    assert!(text.contains("\"name\":\"double\""));
    assert!(text.contains("fn double<D: Dimension>(x: Quantity<D>) -> Quantity<D>"));
    assert!(text.contains("\"line\":1"));
}

#[test]
fn compiler_exports_type_members_and_local_bindings_for_editor_tools() {
    let out = run(&["--members", "--json", &example_path("collections.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("\"memberKind\":\"method\",\"owner\":\"List\",\"name\":\"push\""));
    assert!(text.contains("\"owner\":\"Map\",\"name\":\"get\""));
    assert!(text.contains("\"kind\":\"binding\",\"name\":\"numbers\",\"type\":\"List<Int>\",\"function\":\"main\",\"scopeDepth\":1"));
    assert!(text.contains("\"name\":\"doubled\",\"type\":\"List<Int>\""));
    assert!(text.contains("\"name\":\"evens\",\"type\":\"List<Int>\""));
    assert!(text.contains("\"name\":\"total\",\"type\":\"Int\""));
    assert!(text.contains("\"name\":\"found\",\"type\":\"Option<Int>\""));

    let advanced = run(&["--members", "--json", &example_path("advanced.ostrin")]);
    assert!(advanced.status.success(), "stderr: {}", stderr(&advanced));
    let advanced_text = stdout(&advanced);
    assert!(advanced_text.contains(
        "\"name\":\"x\",\"type\":\"Quantity<D>\",\"function\":\"double\",\"scopeDepth\":0"
    ));

    let generics = run(&["--members", "--json", &example_path("generics.ostrin")]);
    assert!(generics.status.success(), "stderr: {}", stderr(&generics));
    let generics_text = stdout(&generics);
    assert!(generics_text
        .contains("\"name\":\"a\",\"type\":\"Score\",\"function\":\"main\",\"scopeDepth\":1"));
    assert!(generics_text.contains("\"owner\":\"Score\",\"name\":\"value\""));
    assert!(generics_text.contains("\"resultType\":\"Int\""));
    assert!(generics_text.contains("\"line\":5,\"column\":1"));
}

#[test]
fn compiler_exports_inferred_expression_types_for_editor_tools() {
    let out = run(&[
        "--types",
        "--json",
        &example_path("option_result_types.ostrin"),
    ]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("\"kind\":\"expression\""));
    assert!(text.contains("\"type\":\"Option<Int>\""));
    assert!(text.contains("\"type\":\"Result<Int, String>\""));
    assert!(text.contains("\"line\":2,\"column\":13"));
    assert!(text.contains("\"endLine\":2,\"endColumn\":20"));
}

#[test]
fn advanced_type_checks_ok() {
    let out = run(&[&example_path("advanced.ostrin")]);
    assert!(out.status.success());
}

#[test]
fn newlines_type_checks_ok() {
    let out = run(&[&example_path("newlines.ostrin")]);
    assert!(out.status.success());
}

#[test]
fn shapes_type_checks_ok() {
    let out = run(&[&example_path("shapes.ostrin")]);
    assert!(out.status.success());
}

#[test]
fn dimensional_errors_are_all_reported() {
    let out = run(&[&example_path("errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("E1024"), "missing E1024 in: {err}");
    assert!(err.contains("E1025"), "missing E1025 in: {err}");
    assert!(err.contains("E1001"), "missing E1001 in: {err}");
    assert_eq!(
        err.matches("E1024").count(),
        2,
        "expected E1024 to appear twice: {err}"
    );
}

#[test]
fn physics_runs_with_correct_unit_arithmetic() {
    let out = run(&["--run", &example_path("physics.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[1], "5 m/s");
    assert_eq!(lines[2], "6 kg");
    assert_eq!(lines[3], "400000000");
    assert_eq!(lines[4], "15");
}

#[test]
fn fibonacci_iterator_protocol_works() {
    let out = run(&["--run", &example_path("fibonacci.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let expected = ["0", "1", "1", "2", "3", "5", "8", "13", "21", "34"];
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, expected);
}

#[test]
fn traits_dispatch_operators_via_impl() {
    let out = run(&["--run", &example_path("traits.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "Vector2 { x: 4, y: 6 }",
            "true",
            "false",
            "true",
            "false",
            "true"
        ]
    );
}

#[test]
fn derive_eq_and_ord_work_without_manual_impl() {
    let out = run(&["--run", &example_path("derive.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["true", "false", "true", "true", "true"]);
    let report = run(&["--native-type-report", &example_path("derive.ostrin")]);
    if !skip_if_no_c_compiler(&report) {
        assert!(
            stdout(&report).contains("native-source: examples/derive.ostrin ir=1 hir=0 ast=0"),
            "derive Eq/Ord should use the structural IR helpers: {}",
            stdout(&report)
        );
    }
}

#[test]
fn dyn_trait_dispatches_polymorphically() {
    let out = run(&["--run", &example_path("dyn_trait.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["12.56636", "9", "3.14159", "24.70795"]);
}

#[test]
fn concurrency_channel_and_task_work() {
    let out = run(&["--run", &example_path("concurrency.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["1", "2", "3", "4", "5", "7"]);
}

#[test]
fn concurrency_scheduler_defers_tasks_and_drains_scopes() {
    let out = run(&["--run", &example_path("concurrency_scheduler.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        ["main", "task", "42", "scope-body", "scope-task", "7"]
    );
}

#[test]
fn pending_tasks_can_be_cancelled_before_they_run() {
    let file = example_path("concurrency_cancel.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), "true\nfalse\n");

    let exe = temp_artifact("cancel.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "native cancellation compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native cancellation binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native cancellation binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "true\nfalse\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "cancellation leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("cancel-native-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread cancellation compile failed: {}",
        stderr(&threaded_compile)
    );
    let _ = fs::remove_file(&threaded_exe);
}

#[test]
fn running_tasks_honor_cancellation_at_cooperative_checkpoints() {
    let file = example_path("concurrency_cancel_safe.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = "started\n1\ntrue\ncontroller-finished\nfalse\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("cancel-safe.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "safe cancellation compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native safe cancellation binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native safe cancellation failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "safe cancellation leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("cancel-safe-native-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread safe cancellation compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded_native = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread safe cancellation binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded_native.status.success(),
        "native-thread safe cancellation failed: {}",
        String::from_utf8_lossy(&threaded_native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&threaded_native.stderr).contains("live_allocations=0"),
        "native-thread safe cancellation leaked: {}",
        String::from_utf8_lossy(&threaded_native.stderr)
    );

    let threaded = run(&["--emit-c", "--native-threads", &file]);
    assert!(
        threaded.status.success(),
        "native-thread safe cancellation emission failed: {}",
        stderr(&threaded)
    );
    let source = stdout(&threaded);
    assert!(source.contains("cancel_requested"));
    assert!(source.contains("ostrin_task_checkpoint"));
}

#[test]
fn cancelling_a_parent_task_cancels_its_spawn_scope_group() {
    let file = example_path("concurrency_scope_cancel.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        "parent-started\ntrue\n"
    );

    let exe = temp_artifact("scope-cancel.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "scope cancellation compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run scope cancellation binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "scope cancellation binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    let native_stdout = String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n");
    assert!(
        !native_stdout.contains("parent-must-not-run"),
        "parent continued after cancellation: {native_stdout}"
    );
    assert!(
        !native_stdout.contains("child-must-not-run"),
        "child escaped its cancelled scope: {native_stdout}"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "scope cancellation leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("scope-cancel-native-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread scope cancellation compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded_native = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread scope cancellation binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded_native.status.success(),
        "native-thread scope cancellation failed: {}",
        String::from_utf8_lossy(&threaded_native.stderr)
    );
    let threaded_stdout = String::from_utf8_lossy(&threaded_native.stdout);
    assert!(
        !threaded_stdout.contains("parent-must-not-run"),
        "native parent continued after cancellation: {threaded_stdout}"
    );
    assert!(
        !threaded_stdout.contains("child-must-not-run"),
        "native child escaped its cancelled scope: {threaded_stdout}"
    );
    assert!(
        String::from_utf8_lossy(&threaded_native.stderr).contains("live_allocations=0"),
        "native-thread scope cancellation leaked: {}",
        String::from_utf8_lossy(&threaded_native.stderr)
    );
}

#[test]
fn cancelling_a_task_wakes_a_blocked_channel_receive() {
    let file = example_path("concurrency_cancel_blocked_receive.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        "blocked-started\ntrue\n"
    );

    let exe = temp_artifact("cancel-blocked-receive.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "blocked receive compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run blocked receive binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "blocked receive binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "blocked-started\ntrue\n"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "blocked receive leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("cancel-blocked-receive-native-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread blocked receive compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded_native = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread blocked receive binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded_native.status.success(),
        "native-thread blocked receive failed: {}",
        String::from_utf8_lossy(&threaded_native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&threaded_native.stdout).replace("\r\n", "\n"),
        "blocked-started\ntrue\n"
    );
    assert!(
        String::from_utf8_lossy(&threaded_native.stderr).contains("live_allocations=0"),
        "native-thread blocked receive leaked: {}",
        String::from_utf8_lossy(&threaded_native.stderr)
    );

    let emitted = run(&["--emit-c", "--native-threads", &file]);
    assert!(
        emitted.status.success(),
        "native-thread blocked receive emission failed: {}",
        stderr(&emitted)
    );
    assert!(stdout(&emitted).contains("ostrin_cond_wait_timeout"));
    assert!(stdout(&emitted).contains("ostrin_task_checkpoint"));
}

#[test]
fn cancelled_tasks_do_not_release_dropped_child_handles_twice() {
    let file = example_path("concurrency_cancel_after_drop.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        "parent-started\ntrue\n"
    );

    let exe = temp_artifact("cancel-after-drop.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "cancel-after-drop compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run cancel-after-drop binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "cancel-after-drop binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_cancel_output(
        &String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "native cancel-after-drop",
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "dropped child handle leaked or was released twice: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("cancel-after-drop-native-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--leak-check",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread cancel-after-drop compile failed: {}",
        stderr(&threaded_compile)
    );
    let threaded_native = Command::new(&threaded_exe)
        .output()
        .expect("run native-thread cancel-after-drop binary");
    let _ = fs::remove_file(&threaded_exe);
    assert!(
        threaded_native.status.success(),
        "native-thread cancel-after-drop failed: {}",
        String::from_utf8_lossy(&threaded_native.stderr)
    );
    assert_cancel_output(
        &String::from_utf8_lossy(&threaded_native.stdout).replace("\r\n", "\n"),
        "native-thread cancel-after-drop",
    );
    assert!(
        String::from_utf8_lossy(&threaded_native.stderr).contains("live_allocations=0"),
        "native-thread dropped child handle leaked or was released twice: {}",
        String::from_utf8_lossy(&threaded_native.stderr)
    );

    let emitted = run(&["--emit-c", "--native-threads", &file]);
    assert!(
        emitted.status.success(),
        "cancel-after-drop emission failed: {}",
        stderr(&emitted)
    );
    assert!(stdout(&emitted).contains("released"));
    assert!(stdout(&emitted).contains("ostrin_release_owned"));
}

#[test]
fn yield_advances_the_cooperative_scheduler_and_compiles_with_threads() {
    let file = example_path("concurrency_yield.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    assert_eq!(expected, "main\ntask\nafter\n");

    let exe = temp_artifact("yield.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native yield compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run native yield binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native yield binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "yield leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let threaded_exe = temp_artifact("yield-native-threads.exe");
    let threaded_compile = run(&[
        "--compile",
        "--native-threads",
        "--out",
        &threaded_exe,
        &file,
    ]);
    assert!(
        threaded_compile.status.success(),
        "native-thread yield compile failed: {}",
        stderr(&threaded_compile)
    );
    let _ = fs::remove_file(&threaded_exe);
}

#[test]
fn native_ir_lab_concurrency_owns_task_list_elements() {
    let file = example_path("lab_concurrency.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "lab report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report)
            .lines()
            .any(|line| line == "native-source: examples/lab_concurrency.ostrin ir=2 hir=0 ast=0"),
        "lab concurrency retained an AST fallback: {}",
        stdout(&report)
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "lab interpreter failed: {}",
        stderr(&interpreted)
    );
    let exe = temp_artifact("lab-concurrency-ir.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "lab native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run lab concurrency binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "lab native execution failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        stdout(&interpreted),
        "lab concurrency diverged between interpreter and native backend"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "lab concurrency leaked task-list ownership: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn concurrency_select_matches_between_interpreter_and_native_modes() {
    let file = example_path("concurrency_select.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    assert_eq!(expected, "9\n7\nNone\n");

    for (label, extra) in [
        ("cooperative", Vec::<&str>::new()),
        ("native-threads", vec!["--native-threads"]),
    ] {
        let exe = temp_artifact(&format!("concurrency-select-{label}.exe"));
        let mut args = vec!["--compile", "--leak-check", "--out", exe.as_str()];
        args.extend(extra);
        args.push(&file);
        let compile = run(&args);
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(
            compile.status.success(),
            "{label} native compile failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .expect("run native select binary");
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "{label} native binary failed: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected,
            "{label} output differs"
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "{label} select runtime leaked allocations: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
}

#[test]
fn select_requires_a_homogeneous_channel_list() {
    let out = run_stdin(
        &[
            "--stdin",
            "--check",
            "--file",
            "C:/workspace/select_error.ostrin",
        ],
        "fn main() -> Void {\n    print(select([1, 2]))\n}\n",
    );
    assert!(!out.status.success());
    let text = stderr(&out);
    assert!(
        text.contains("E1041"),
        "missing select type diagnostic: {text}"
    );
    assert!(
        text.contains("List<Channel<T>>"),
        "missing select contract: {text}"
    );
}

#[test]
fn spawn_capturing_mut_is_rejected() {
    let out = run(&[&example_path("concurrency_errors.ostrin")]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("E1100"));
}

#[test]
fn moved_channel_value_cannot_be_reused() {
    let out = run(&["--run", &example_path("moved_after_send.ostrin")]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("OSTRIN-E1101"));
}

#[test]
fn collections_map_set_and_combinators_work() {
    let out = run(&["--run", &example_path("collections.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "Some(1.5)",
            "false",
            "Some(12)",
            "2",
            "3",
            "true",
            "false",
            "2",
            "[2, 4, 6, 8, 10, 12]",
            "[2, 4, 6]",
            "21",
            "Some(4)",
            "true",
            "true"
        ]
    );
}

#[test]
fn list_mutation_is_shared_through_aliases() {
    let out = run(&["--run", &example_path("list_mutation.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["2", "[1, 3, 4]", "[1, 3, 4]", "3"]);
}

#[test]
fn list_mutation_requires_mutable_binding() {
    let source = example_path("list_mutation_error.ostrin");
    let out = run(&[&source]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("E1053"), "missing E1053 in: {err}");
    assert!(
        err.contains("immutable binding 'numbers'"),
        "unexpected error: {err}"
    );
}

#[test]
fn exhaustive_enum_match_checks_and_runs() {
    let out = run(&["--run", &example_path("match_exhaustive.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["red", "yellow", "green"]
    );
}

#[test]
fn non_exhaustive_enum_match_is_rejected() {
    let out = run(&[&example_path("match_non_exhaustive.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("E1060"), "missing E1060 in: {err}");
    assert!(err.contains("Green"), "missing variant in: {err}");
}

#[test]
fn generic_functions_infer_types_and_honor_trait_bounds() {
    let out = run(&["--run", &example_path("generics.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["true", "false", "7"]
    );
}

#[test]
fn generic_trait_bound_is_rejected_at_call_site() {
    let out = run(&[&example_path("generics_bound_error.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("E1042"), "missing E1042: {err}");
    assert!(err.contains("Plain"), "missing concrete type in: {err}");
    assert!(err.contains("Comparable"), "missing bound in: {err}");
}

#[test]
fn nested_enum_and_record_patterns_run() {
    let out = run(&["--run", &example_path("match_nested.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).lines().collect::<Vec<_>>(), ["42", "0", "5"]);
}

#[test]
fn malformed_match_patterns_are_rejected() {
    let out = run(&[&example_path("match_pattern_error.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("E1061"), "missing E1061: {err}");
    assert!(
        err.contains("other"),
        "missing unknown field diagnostic: {err}"
    );
    assert!(
        err.contains("Pattern literal has type 'Bool'"),
        "missing nested type diagnostic: {err}"
    );
    assert!(
        err.contains("carries data"),
        "missing bare constructor diagnostic: {err}"
    );
}

#[test]
fn generic_enum_and_record_patterns_are_instantiated() {
    let out = run(&["--run", &example_path("generic_nested_patterns.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["9", "7", "good", "failed", "empty", "4"]
    );
}

#[test]
fn native_ir_record_patterns_match_interpreter_native_and_wasi() {
    for (file, expected_report, marker) in [
        (
            "match_nested.ostrin",
            "native-source: examples/match_nested.ostrin ir=3 hir=0 ast=0",
            "(__ir_v0).data.Wrapped.f0).data.Ready.f0",
        ),
        (
            "generic_nested_patterns.ostrin",
            "native-source: examples/generic_nested_patterns.ostrin ir=2 hir=2 ast=0",
            "(__ir_v0)->first",
        ),
    ] {
        let file_path = example_path(file);
        let interpreted = run(&["--run", &file_path]);
        assert!(
            interpreted.status.success(),
            "interpreter failed for {file}: {}",
            stderr(&interpreted)
        );
        let expected = stdout(&interpreted).replace("\r\n", "\n");

        let report = run(&["--native-type-report", &file_path]);
        assert!(
            report.status.success(),
            "native type report failed for {file}: {}",
            stderr(&report)
        );
        assert!(
            stdout(&report).contains(expected_report),
            "record pattern did not use the IR emitter for {file}: {}",
            stdout(&report)
        );

        let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file_path]);
        assert!(
            wasi.status.success(),
            "WASI record pattern emission failed for {file}: {}",
            stderr(&wasi)
        );
        let wasi_source = stdout(&wasi);
        assert!(
            wasi_source.contains(marker),
            "WASI C omitted the IR record field projection for {file}: {marker}"
        );
        if file == "match_nested.ostrin" {
            assert!(
                wasi_source.contains("Ready.f0) >= INT64_C(40)")
                    && wasi_source.contains("Ready.f0) <= INT64_C(50)"),
                "WASI C omitted the nested enum scalar range predicate: {wasi_source}"
            );
        }
        assert!(
            !wasi_source.contains("#define OSTRIN_NATIVE_THREADS"),
            "WASI record pattern emission unexpectedly enabled native threads for {file}"
        );

        let exe = temp_artifact(&format!("record-pattern-{file}.exe"));
        let compile = run(&["--compile", "--leak-check", "--out", &exe, &file_path]);
        assert!(
            compile.status.success(),
            "native record pattern compile failed for {file}: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .expect("failed to run native record pattern binary");
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "native record pattern binary failed for {file}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected,
            "native record pattern output mismatch for {file}"
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "native record pattern leaked for {file}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
}

#[test]
fn nested_generic_match_reports_missing_inner_combination() {
    let out = run(&[&example_path("generic_nested_patterns_error.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("E1060"), "missing E1060: {err}");
    assert!(
        err.contains("Just"),
        "missing partially-covered variant: {err}"
    );
}

#[test]
fn trait_supertraits_and_default_methods_dispatch() {
    let out = run(&["--run", &example_path("traits_defaults.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "7");
}

#[test]
fn trait_required_methods_supertraits_and_signatures_are_checked() {
    let out = run(&[&example_path("traits_semantics_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1050"),
        "missing supertrait diagnostic: {err}"
    );
    assert!(err.contains("E1054"), "missing signature diagnostic: {err}");
    assert!(
        err.contains("E1055"),
        "missing required-method diagnostic: {err}"
    );
}

#[test]
fn trait_supertraits_are_transitive_and_collisions_are_rejected() {
    let out = run(&[&example_path("traits_coherence_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1050"),
        "missing transitive-supertrait diagnostic: {err}"
    );
    assert!(
        err.contains("Root"),
        "missing transitive supertrait name: {err}"
    );
    assert!(
        err.contains("E1057"),
        "missing inherited-method collision diagnostic: {err}"
    );
}

#[test]
fn trait_orphan_rule_rejects_foreign_trait_for_foreign_type() {
    let out = run(&[&example_path("proj_orphan/main.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1056"),
        "missing orphan-rule diagnostic: {err}"
    );
    assert!(
        err.contains("ForeignTrait"),
        "missing foreign trait name: {err}"
    );
    assert!(
        err.contains("ForeignType"),
        "missing foreign type name: {err}"
    );
}

#[test]
fn trait_orphan_rule_allows_local_trait_for_foreign_type() {
    let out = run(&[&example_path("proj_coherence_allowed/main.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
}

#[test]
fn explicit_generic_arguments_select_function_types() {
    let out = run(&["--run", &example_path("generics_explicit.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["7", "a", "Just(a)", "5 m", "1"]
    );
}

#[test]
fn explicit_generic_arguments_check_arity_types_and_bounds() {
    let out = run(&[&example_path("generics_explicit_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1042"),
        "missing explicit-generic diagnostic: {err}"
    );
    assert!(
        err.contains("explicit generic argument"),
        "missing arity diagnostic: {err}"
    );
    assert!(err.contains("Plain"), "missing explicit-bound type: {err}");
}

#[test]
fn generic_impls_generic_methods_and_constructors_are_preserved() {
    let out = run(&["--run", &example_path("generic_impls_and_methods.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "ok");
}

#[test]
fn generic_trait_arguments_specialize_method_signatures() {
    let out = run(&[&example_path("generic_trait_args_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1054"),
        "missing trait-signature diagnostic: {err}"
    );
    assert!(
        err.contains("Bad.convert"),
        "missing implementation name: {err}"
    );
}

#[test]
fn transitive_trait_defaults_dispatch_through_supertraits() {
    let out = run(&["--run", &example_path("traits_defaults_transitive.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "9");
}

#[test]
fn applied_generic_impls_dispatch_by_record_arguments() {
    let out = run(&["--run", &example_path("generic_impl_dispatch.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["integer", "text"]
    );
}

#[test]
fn applied_generic_impls_do_not_fall_back_to_another_type() {
    let out = run(&["--run", &example_path("generic_impl_dispatch_error.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1042"),
        "missing static method diagnostic: {err}"
    );
    assert!(
        err.contains("Type 'Box<String>' has no method 'label'"),
        "missing applied type/method in diagnostic: {err}"
    );
}

#[test]
fn concrete_method_arguments_are_checked_before_runtime() {
    let out = run(&[&example_path("concrete_method_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1042"),
        "missing static argument diagnostic: {err}"
    );
    assert!(
        err.contains("Argument for 'add' expects 'Int', got 'String'"),
        "missing method argument types in diagnostic: {err}"
    );
}

#[test]
fn trait_default_bodies_are_type_checked() {
    let out = run(&[&example_path("trait_default_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1041"),
        "missing default-body type diagnostic: {err}"
    );
    assert!(
        err.contains("Broken.value") && err.contains("Int") && err.contains("String"),
        "missing default method and types in diagnostic: {err}"
    );
}

#[test]
fn impl_generic_bounds_are_honored_for_applied_methods() {
    let out = run(&[&example_path("impl_bounds_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1042"),
        "missing impl-bound method diagnostic: {err}"
    );
    assert!(
        err.contains("Box<Plain>") && err.contains("no method 'label'"),
        "missing rejected applied type/method in diagnostic: {err}"
    );
}

#[test]
fn applied_generic_enum_impls_dispatch_by_constructor_arguments() {
    let out = run(&["--run", &example_path("generic_enum_dispatch.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["integer enum", "text enum"]
    );
}

#[test]
fn quantity_impls_dispatch_by_dimension_argument() {
    let out = run(&["--run", &example_path("quantity_impl_dispatch.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).lines().collect::<Vec<_>>(),
        ["length quantity", "time quantity"]
    );
}

#[test]
fn native_ir_quantity_impls_dispatch_by_dimension() {
    let file = example_path("quantity_impl_dispatch.ostrin");
    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "quantity impl report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text
            .contains("native-source: examples/quantity_impl_dispatch.ostrin ir=3 hir=0 ast=0"),
        "quantity impl methods did not use the IR path: {report_text}"
    );

    let expected = run(&["--run", &file]);
    assert!(
        expected.status.success(),
        "quantity impl interpreter failed: {}",
        stderr(&expected)
    );
    let exe = temp_artifact("quantity_impl_dispatch_ir.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "quantity impl native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run quantity impl binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "quantity impl native binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        stdout(&expected).replace("\r\n", "\n")
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "quantity impl native binary leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn multi_file_project_resolves_qualified_alias_and_named_imports() {
    let out = run(&["--run", &example_path("proj1/main.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["298.15", "273.15", "5"]);
}

#[test]
fn private_symbol_is_rejected_across_modules() {
    let out = run(&[&example_path("proj_private/main.ostrin")]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("E1080"));
}

#[test]
fn circular_import_is_detected() {
    let out = run(&[&example_path("proj_cycle/main.ostrin")]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("E1081"));
}

#[test]
fn parser_recovers_and_reports_every_syntax_error() {
    let out = run(&[&example_path("parse_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert_eq!(
        err.matches("parse error").count(),
        3,
        "expected exactly 3 parse errors: {err}"
    );
}

#[test]
fn path_dependency_resolves_and_runs() {
    let entry = format!(
        "{}/main_app/main.ostrin",
        writable_copy("../examples/pkg_project")
    );
    let out = run(&["--run", &entry]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "hola, Ostrin");
}

#[test]
fn transitive_path_dependencies_resolve_and_lock_reproducibly() {
    let root =
        std::env::temp_dir().join(format!("ostrin_transitive_package_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let project = root.join("project");
    let shared = root.join("shared");
    let nested = root.join("nested");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&shared).unwrap();
    fs::create_dir_all(&nested).unwrap();

    fs::write(
        nested.join("ostrin.toml"),
        "[package]\nname = \"nested\"\nversion = \"0.2.0\"\nentry = \"value.ostrin\"\n",
    )
    .unwrap();
    fs::write(
        nested.join("value.ostrin"),
        "pub fn text() -> String { \"transitive\" }\n",
    )
    .unwrap();
    fs::write(
        shared.join("ostrin.toml"),
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\nentry = \"helpers.ostrin\"\n\n[dependencies]\nnested_utils = { path = \"../nested\" }\n",
    )
    .unwrap();
    fs::write(
        shared.join("helpers.ostrin"),
        "import nested_utils.value\n\npub fn greet() -> String { value.text() }\n",
    )
    .unwrap();
    fs::write(
        project.join("ostrin.toml"),
        "[package]\nname = \"transitive_app\"\nversion = \"0.1.0\"\nentry = \"main.ostrin\"\n\n[dependencies]\nshared = { path = \"../shared\" }\n",
    )
    .unwrap();
    fs::write(
        project.join("main.ostrin"),
        "import shared.helpers\n\nfn main() -> Void {\n    print(helpers.greet())\n}\n",
    )
    .unwrap();

    let project_text = project.display().to_string();
    let first = run(&["--run", "--project", &project_text]);
    assert!(
        first.status.success(),
        "transitive package run failed: {}",
        stderr(&first)
    );
    assert_eq!(stdout(&first).trim(), "transitive");

    let lockfile = fs::read_to_string(project.join("ostrin.lock")).unwrap();
    assert!(
        lockfile.contains("name = \"shared\""),
        "lockfile omitted direct package: {lockfile}"
    );
    assert!(
        lockfile.contains("name = \"nested_utils\""),
        "lockfile omitted transitive package: {lockfile}"
    );
    assert!(
        !lockfile.contains(&root.display().to_string()),
        "lockfile should keep transitive paths portable: {lockfile}"
    );
    let locked = run(&["--locked", "--run", "--project", &project_text]);
    assert!(
        locked.status.success(),
        "locked transitive package run failed: {}",
        stderr(&locked)
    );
    assert_eq!(stdout(&locked).trim(), "transitive");
    assert_eq!(
        fs::read_to_string(project.join("ostrin.lock")).unwrap(),
        lockfile
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn native_backend_compiles_project_manifest_and_path_dependency() {
    let project = format!("{}/main_app", writable_copy("../examples/pkg_project"));
    let exe = temp_artifact("pkg_project.exe");
    let compile = run(&["--compile", "--project", &project, "--out", &exe]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "package compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("compiled package should run");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "compiled package exited unsuccessfully: {}",
        stderr(&native)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).trim(),
        "hola, Ostrin"
    );
}

#[test]
fn project_manifest_selects_entry_and_writes_portable_lockfile() {
    let project = format!("{}/main_app", writable_copy("../examples/pkg_project"));
    let out = run(&["--run", "--project", &project]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "hola, Ostrin");

    let lockfile = fs::read_to_string(format!("{project}/ostrin.lock"))
        .expect("project build should write ostrin.lock");
    assert!(
        lockfile.contains("lockfile_version = 1"),
        "lockfile should declare its schema: {lockfile}"
    );
    assert!(
        lockfile.contains("source = \"path\""),
        "lockfile should identify path dependencies: {lockfile}"
    );
    assert!(
        lockfile.contains("package_version = \"0.0.0\""),
        "lockfile should record the dependency version: {lockfile}"
    );
    assert!(
        lockfile.lines().any(|line| {
            line.strip_prefix("content_sha256 = \"")
                .and_then(|value| value.strip_suffix('"'))
                .is_some_and(|hash| {
                    hash.len() == 64 && hash.chars().all(|ch| ch.is_ascii_hexdigit())
                })
        }),
        "lockfile should record a SHA-256 content hash: {lockfile}"
    );
    assert!(
        lockfile.contains("resolved_path = \"../shared_lib\""),
        "lockfile should use a project-relative path: {lockfile}"
    );
    assert!(
        !lockfile.contains("Lenguaje nuevo"),
        "lockfile should not embed this checkout's absolute path: {lockfile}"
    );
}

#[test]
fn locked_path_dependency_rejects_content_tampering() {
    let root =
        std::env::temp_dir().join(format!("ostrin_package_integrity_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dependency = root.join("shared");
    let project = root.join("project");
    fs::create_dir_all(&dependency).unwrap();
    fs::create_dir_all(&project).unwrap();
    fs::write(
        dependency.join("ostrin.toml"),
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\nentry = \"helpers.ostrin\"\n",
    )
    .unwrap();
    fs::write(
        dependency.join("helpers.ostrin"),
        "pub fn greet() -> String { \"before\" }\n",
    )
    .unwrap();
    fs::write(
        project.join("ostrin.toml"),
        "[package]\nname = \"integrity_app\"\nversion = \"0.1.0\"\nentry = \"main.ostrin\"\n\n[dependencies]\nshared = { path = \"../shared\" }\n",
    )
    .unwrap();
    fs::write(
        project.join("main.ostrin"),
        "import shared.helpers\n\nfn main() -> Void {\n    print(helpers.greet())\n}\n",
    )
    .unwrap();

    let project_text = project.display().to_string();
    let first = run(&["--run", "--project", &project_text]);
    assert!(
        first.status.success(),
        "initial package run failed: {}",
        stderr(&first)
    );
    let locked = run(&["--locked", "--run", "--project", &project_text]);
    assert!(
        locked.status.success(),
        "locked package run failed: {}",
        stderr(&locked)
    );
    fs::write(
        dependency.join("helpers.ostrin"),
        "pub fn greet() -> String { \"after\" }\n",
    )
    .unwrap();

    let tampered = run(&["--locked", "--run", "--project", &project_text]);
    assert!(
        !tampered.status.success(),
        "locked package run should reject source tampering"
    );
    let error = stderr(&tampered);
    assert!(
        error.contains("content hash changed"),
        "unexpected integrity error: {error}"
    );
    assert!(
        error.contains("shared"),
        "integrity error should name the dependency: {error}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn git_dependency_fails_clearly_without_network_access() {
    let out = run(&[&example_path("pkg_git_test/main.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("does not fetch git dependencies automatically"),
        "unexpected message: {err}"
    );
}

#[test]
fn git_dependency_can_be_fetched_only_with_explicit_flag() {
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("skipping explicit Git package test: git is not installed");
        return;
    }

    let root = std::env::temp_dir().join(format!("ostrin_git_package_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dependency = root.join("dependency");
    let project = root.join("project");
    fs::create_dir_all(&dependency).unwrap();
    fs::create_dir_all(&project).unwrap();
    fs::write(
        dependency.join("helpers.ostrin"),
        "pub fn greet() -> String { \"git package\" }\n",
    )
    .unwrap();
    let dependency_text = dependency.display().to_string().replace('\\', "/");
    let init = Command::new("git")
        .args(["-C", &dependency_text, "init"])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "git init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    let add = Command::new("git")
        .args(["-C", &dependency_text, "add", "."])
        .output()
        .unwrap();
    assert!(
        add.status.success(),
        "git add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    let commit = Command::new("git")
        .args([
            "-C",
            &dependency_text,
            "-c",
            "user.name=Ostrin Tests",
            "-c",
            "user.email=ostrinc-tests@example.invalid",
            "commit",
            "-m",
            "initial",
        ])
        .output()
        .unwrap();
    assert!(
        commit.status.success(),
        "git commit failed: {}",
        String::from_utf8_lossy(&commit.stderr)
    );

    let git_url = format!("file:///{dependency_text}");
    fs::write(
        project.join("ostrin.toml"),
        format!(
            "[package]\nname = \"git_app\"\nversion = \"0.1.0\"\nentry = \"main.ostrin\"\n\n[dependencies]\nshared = {{ git = \"{git_url}\", rev = \"HEAD\" }}\n"
        ),
    )
    .unwrap();
    fs::write(
        project.join("main.ostrin"),
        "import shared.helpers\n\nfn main() -> Void {\n    print(helpers.greet())\n}\n",
    )
    .unwrap();

    let project_text = project.display().to_string();
    let out = run(&["--fetch", "--run", "--project", &project_text]);
    assert!(
        out.status.success(),
        "explicit Git fetch failed: {}",
        stderr(&out)
    );
    assert_eq!(stdout(&out).trim(), "git package");
    let lockfile = fs::read_to_string(project.join("ostrin.lock")).unwrap();
    assert!(
        lockfile.contains("source = \"git\""),
        "lockfile lost Git source: {lockfile}"
    );
    assert!(
        lockfile.contains("requested = \"HEAD\""),
        "lockfile lost requested revision: {lockfile}"
    );
    assert!(
        lockfile
            .lines()
            .any(|line| line.starts_with("resolved_rev = \"") && line.len() >= 56),
        "lockfile did not record a resolved commit: {lockfile}"
    );
    assert!(
        lockfile.contains("resolved_path = \".ostrin/packages/"),
        "lockfile did not use the project cache: {lockfile}"
    );
    let resolved_path = lockfile
        .lines()
        .find_map(|line| {
            line.strip_prefix("resolved_path = \"")
                .and_then(|value| value.strip_suffix('"'))
        })
        .expect("Git lockfile should contain a resolved path");
    let cache_path = project.join(resolved_path);
    let cache_path_text = cache_path.display().to_string();
    let remove_remote = Command::new("git")
        .args(["-C", &cache_path_text, "remote", "remove", "origin"])
        .output()
        .unwrap();
    assert!(
        remove_remote.status.success(),
        "could not make the cache offline: {}",
        String::from_utf8_lossy(&remove_remote.stderr)
    );
    let locked = run(&["--locked", "--run", "--project", &project_text]);
    assert!(
        locked.status.success(),
        "locked build should use the cached commit: {}",
        stderr(&locked)
    );
    assert_eq!(stdout(&locked).trim(), "git package");
    assert_eq!(
        fs::read_to_string(project.join("ostrin.lock")).unwrap(),
        lockfile,
        "--locked must not rewrite the lockfile"
    );
    let normal = run(&["--run", "--project", &project_text]);
    assert!(
        normal.status.success(),
        "normal build should reuse a valid lockfile without network: {}",
        stderr(&normal)
    );
    let _ = fs::remove_dir_all(&cache_path);
    let missing = run(&["--locked", "--run", "--project", &project_text]);
    assert!(
        !missing.status.success(),
        "--locked should reject a missing cached checkout"
    );
    assert!(
        stderr(&missing).contains("checkout") && stderr(&missing).contains("missing"),
        "unexpected missing-cache error: {}",
        stderr(&missing)
    );
    let restored = run(&["--fetch", "--run", "--project", &project_text]);
    assert!(
        restored.status.success(),
        "--fetch should restore a missing locked checkout: {}",
        stderr(&restored)
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn native_backend_generic_records_and_enums_match_the_interpreter() {
    // Generic records/enums are monomorphized per concrete instantiation:
    // field access, generic + specialized `impl`s (including trait impls
    // for `Box<Int>` vs `Box<String>`), nested variant/record patterns,
    // explicit and inferred type arguments, and a bare `Nothing` completed
    // from the expected type.
    for file in [
        "native_generic_types.ostrin",
        "field_access.ostrin",
        "generic_impl_dispatch.ostrin",
        "generic_enum_dispatch.ostrin",
        "generic_nested_patterns.ostrin",
        "native_display.ostrin",
        "native_derive.ostrin",
        "native_named_args.ostrin",
        "native_concurrency.ostrin",
        "concurrency.ostrin",
        "concurrency_scheduler.ostrin",
        "fibonacci.ostrin",
        "native_builtins.ostrin",
        "native_generic_methods.ostrin",
        "generic_impls_and_methods.ostrin",
        "generics_explicit.ostrin",
        "quantity_impl_dispatch.ostrin",
        "option_result.ostrin",
        "option_result_types.ostrin",
        "try_result.ostrin",
        "native_trait_defaults.ostrin",
        "traits_defaults.ostrin",
        "traits_defaults_transitive.ostrin",
        "native_collections.ostrin",
        "collections.ostrin",
        "function_arguments.ostrin",
        "traits.ostrin",
    ] {
        let interpreted = run(&["--run", &example_path(file)]);
        assert!(
            interpreted.status.success(),
            "interpreter failed on {file}: {}",
            stderr(&interpreted)
        );
        let expected = stdout(&interpreted).replace("\r\n", "\n");

        let exe = temp_artifact(&format!("{file}.exe"));
        let compile = run(&["--compile", "--out", &exe, &example_path(file)]);
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(
            compile.status.success(),
            "compile failed for {file}: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe).output().unwrap();
        let _ = fs::remove_file(&exe);
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected,
            "output mismatch for {file}"
        );
    }
}

#[test]
fn test_mode_runs_test_functions_and_reports_failures() {
    let ok = run(&["--test", &example_path("testing.ostrin")]);
    assert!(
        ok.status.success(),
        "all tests should pass: {}",
        stdout(&ok)
    );
    let text = stdout(&ok);
    assert!(
        text.contains("test test_add ... ok") && text.contains("3 passed; 0 failed"),
        "unexpected output: {text}"
    );

    let bad = run(&["--test", &example_path("testing_failure.ostrin")]);
    assert!(
        !bad.status.success(),
        "failing tests must give a non-zero exit code"
    );
    let text = stdout(&bad);
    assert!(
        text.contains("test test_passes ... ok"),
        "unexpected output: {text}"
    );
    assert!(
        text.contains("test test_fails ... FAILED (assertion failed: left = 4, right = 5)"),
        "unexpected output: {text}"
    );
    assert!(
        text.contains("test test_condition_fails ... FAILED (assertion failed)"),
        "unexpected output: {text}"
    );
    assert!(
        text.contains("1 passed; 2 failed"),
        "unexpected output: {text}"
    );
}

#[test]
fn fixed_width_integer_overflow_is_an_error_in_both_backends() {
    // 250 + 5 fits a UInt8, 250 + 10 does not: both the interpreter and the
    // native backend must print the first result and then fail with an
    // overflow error rather than wrapping around.
    let file = example_path("sized_ints_overflow.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(!interpreted.status.success());
    assert!(stdout(&interpreted)
        .replace("\r\n", "\n")
        .starts_with("255\n"));
    assert!(
        stderr(&interpreted).contains("integer overflow"),
        "unexpected stderr: {}",
        stderr(&interpreted)
    );

    let exe = temp_artifact("overflow.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert!(!native.status.success());
    assert!(String::from_utf8_lossy(&native.stdout)
        .replace("\r\n", "\n")
        .starts_with("255\n"));
    assert!(String::from_utf8_lossy(&native.stderr).contains("integer overflow"));
}

#[test]
fn array_shape_mismatch_is_a_runtime_error_in_both_backends() {
    // (2, 3) + (2,) can't be broadcast: both backends must print the shape,
    // then fail with the same kind of error instead of reading out of bounds.
    let file = example_path("arrays_shape_mismatch.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(!interpreted.status.success());
    assert!(stdout(&interpreted)
        .replace("\r\n", "\n")
        .starts_with("[2, 3]\n"));
    assert!(
        stderr(&interpreted).contains("shape mismatch"),
        "unexpected stderr: {}",
        stderr(&interpreted)
    );

    let exe = temp_artifact("shape_mismatch.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert!(!native.status.success());
    assert!(String::from_utf8_lossy(&native.stdout)
        .replace("\r\n", "\n")
        .starts_with("[2, 3]\n"));
    assert!(String::from_utf8_lossy(&native.stderr).contains("shape mismatch"));
}

#[test]
fn empty_mask_is_a_runtime_error_in_both_backends() {
    // A mask that selects nothing would produce an empty array, which Ostrin
    // arrays never are: both backends print the first selection, then fail.
    let file = example_path("array_empty_mask.ostrin");
    let interpreted = run(&["--run", &file]);
    assert!(!interpreted.status.success());
    assert!(stdout(&interpreted)
        .replace("\r\n", "\n")
        .starts_with("[1, 2, 3]\n"));
    assert!(
        stderr(&interpreted).contains("selects no elements"),
        "unexpected stderr: {}",
        stderr(&interpreted)
    );

    let exe = temp_artifact("empty_mask.exe");
    let compile = run(&["--compile", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert!(!native.status.success());
    assert!(String::from_utf8_lossy(&native.stdout)
        .replace("\r\n", "\n")
        .starts_with("[1, 2, 3]\n"));
    assert!(String::from_utf8_lossy(&native.stderr).contains("selects no elements"));
}

#[test]
fn table_library_module_runs_identically_in_both_backends() {
    // A build without --locked may rewrite ostrin.lock. The project is run from a copy, so the tracked example is never
    // modified by the test; the copy keeps the relative path to ../tables that the manifest uses.
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/data_project");
    let root = std::env::temp_dir().join(format!("ostrin-table-lib-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_tree(&source, &root);
    let entry = root.join("app").join("main.ostrin").display().to_string();
    let interpreted = run(&["--run", &entry]);
    assert!(
        interpreted.status.success(),
        "stderr: {}",
        stderr(&interpreted)
    );
    let exe = temp_artifact("table_lib.exe");
    let compiled = run(&["--compile", "--out", &exe, &entry]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(compiled.status.success(), "stderr: {}", stderr(&compiled));
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    let native_text = String::from_utf8_lossy(&native.stdout).to_string();
    assert_eq!(
        stdout(&interpreted).lines().collect::<Vec<_>>(),
        native_text.lines().collect::<Vec<_>>()
    );
    assert!(
        stdout(&interpreted).contains("Cusco: n=2 media=11"),
        "unexpected output: {}",
        stdout(&interpreted)
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn svg_plot_package_runs_identically_in_both_backends() {
    let entry = example_path("plot_project/app/main.ostrin");
    let interpreted = run(&["--run", &entry]);
    assert!(
        interpreted.status.success(),
        "stderr: {}",
        stderr(&interpreted)
    );
    let exe = temp_artifact("plot_lib.exe");
    let compiled = run(&["--compile", "--out", &exe, &entry]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(compiled.status.success(), "stderr: {}", stderr(&compiled));
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    let native_text = String::from_utf8_lossy(&native.stdout).to_string();
    assert_eq!(
        stdout(&interpreted).lines().collect::<Vec<_>>(),
        native_text.lines().collect::<Vec<_>>()
    );
    assert!(
        stdout(&interpreted).contains("<polyline"),
        "expected an SVG polyline: {}",
        stdout(&interpreted)
    );
}

#[test]
fn autodiff_package_runs_identically_in_both_backends() {
    let entry = example_path("autodiff_project/app/main.ostrin");
    let interpreted = run(&["--run", &entry]);
    assert!(
        interpreted.status.success(),
        "stderr: {}",
        stderr(&interpreted)
    );
    let text = stdout(&interpreted);
    // f(x) = x^3 - 2x - 5: f(2) = -1, f'(2) = 10; Newton converges to 2.0945514815423265.
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "0.25",
            "-1",
            "10",
            "1.58448345995801",
            "-51",
            "50",
            "2.0945514815423265"
        ]
    );
    let exe = temp_artifact("autodiff_lib.exe");
    let compiled = run(&["--compile", "--out", &exe, &entry]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(compiled.status.success(), "stderr: {}", stderr(&compiled));
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    let native_text = String::from_utf8_lossy(&native.stdout).to_string();
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        native_text.lines().collect::<Vec<_>>()
    );
}

#[test]
fn as_converts_quantities_into_the_target_unit() {
    // `q as unit` used to relabel the value (`1500 m as km` printed `1500 km`).
    let out = run(&["--run", &example_path("unit_conversion.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out).replace("\r\n", "\n"),
        "1.5 km\n2.5 m\n1.5 h\n40 m\n0.04 km\n40 m\n3 nm\ntrue\n"
    );
}

#[test]
fn function_typed_parameters_shadow_global_functions() {
    // `f` inside `combine` is the two-argument parameter, not the global `fn f`.
    let out = run(&["--run", &example_path("function_value_shadowing.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).replace("\r\n", "\n"), "20\n5\n6\n");

    let rejected = run(&[
        "--check",
        &example_path("function_value_arity_errors.ostrin"),
    ]);
    assert!(!rejected.status.success());
    assert!(
        stderr(&rejected).contains("OSTRIN-E1041") || stdout(&rejected).contains("OSTRIN-E1041")
    );
}

#[test]
fn unit_algebra_simplifies_and_converts_compound_units() {
    let text = interpreter_and_native_agree("unit_algebra.ostrin");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "20 m/s",
            "72 km/h",
            "15000 kg*m^2/s^2",
            "15 kJ",
            "3.5850860420650097 kcal",
            "735.75 kg*m/s^2",
            "735.75 N",
            "14.715 kPa",
            "1 atm",
            "180 km",
            "45 km",
            "2400 m",
            "6 m^3",
            "0.25 Hz",
            "10800 kJ",
            "1",
            "0.25 L",
            "127137.6 km/h^2",
            "0.0006666666666666666",
            "[0.0005, 0.001]",
            "2 m",
            "0.2777777777777778",
            "Length*Time^-1",
            "1.7018",
            "3.4036",
            "Length",
        ]
    );

    let file = example_path("unit_algebra.ostrin");
    let expected = format!("{}\n", lines.join("\n"));

    let exe = temp_artifact("quantity-unit-scale-leak-check.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run unit scale binary");
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "unit scale leaked a generated quantity unit label: {}",
        String::from_utf8_lossy(&native.stderr)
    );

    let converted = temp_source(
        "quantity_unit_scale_converted_receiver",
        "fn main() -> Void {\n\
         q = (1 m * 2 s) as m*s\n\
         print(q.unit_scale())\n\
         }\n",
    );
    let converted_exe = temp_artifact("quantity-unit-scale-converted-leak-check.exe");
    let converted_compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &converted_exe,
        &converted,
    ]);
    if !skip_if_no_c_compiler(&converted_compile) {
        assert!(
            converted_compile.status.success(),
            "converted quantity compile failed: {}",
            stderr(&converted_compile)
        );
        let converted_native = Command::new(&converted_exe)
            .output()
            .expect("run converted quantity unit scale binary");
        assert_eq!(
            String::from_utf8_lossy(&converted_native.stdout).replace("\r\n", "\n"),
            "1\n"
        );
        assert!(
            String::from_utf8_lossy(&converted_native.stderr).contains("live_allocations=0"),
            "converted quantity receiver leaked its source unit label: {}",
            String::from_utf8_lossy(&converted_native.stderr)
        );
    }
    let _ = fs::remove_file(&converted_exe);
    let _ = fs::remove_file(&converted);

    let closed_effects = run(&["--require-closed-effects", "--check", &file]);
    assert!(
        closed_effects.status.success(),
        "unit_scale should remain effect-free: {}",
        stderr(&closed_effects)
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(
        stdout(&wasi).contains("ostrin_unit_expr_factor"),
        "WASI C is missing the coherent-unit scale helper"
    );
}

#[test]
fn unit_conversions_between_dimensions_are_rejected() {
    let out = run(&["--check", &example_path("unit_conversion_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1026") && err.contains("to 's', which measures Time"),
        "missing as diagnostic: {err}"
    );
    assert!(
        err.contains("Length/Time (Velocity)"),
        "missing compound target: {err}"
    );
    assert!(
        err.contains("E1024") && err.contains("(Energy)") && err.contains("(Force)"),
        "missing named dimensions: {err}"
    );
}

/// Runs `file` with the interpreter and natively and returns the interpreter's
/// stdout after checking both agree (`None` when no C compiler is available).
fn interpreter_and_native_agree(file: &str) -> String {
    let interpreted = run(&["--run", &example_path(file)]);
    assert!(
        interpreted.status.success(),
        "interpreter failed on {file}: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    let exe = temp_artifact(&format!("{file}.exe"));
    let compile = run(&["--compile", "--out", &exe, &example_path(file)]);
    if skip_if_no_c_compiler(&compile) {
        return expected;
    }
    assert!(
        compile.status.success(),
        "compile failed for {file}: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected,
        "output mismatch for {file}"
    );
    expected
}

#[test]
fn a_function_body_never_rebinds_the_callers_locals() {
    // `h = ...` in a callee used to walk up into the caller's frame.
    assert_eq!(
        interpreter_and_native_agree("function_scope_isolation.ostrin"),
        "14\n400\n4\n1\n"
    );
}

#[test]
fn methods_accept_named_and_default_arguments() {
    // Also checks that a chained `c.mark(..).mark(..)` statement runs once natively.
    assert_eq!(
        interpreter_and_native_agree("method_default_args.ostrin"),
        "[a:black:1, b:red:1, c:black:2.5, d:blue:1]\n31\n24\n"
    );
}

#[test]
fn float_literals_accept_scientific_notation() {
    assert_eq!(
        interpreter_and_native_agree("scientific_literals.ostrin"),
        "6.02214076\n1.5\n2000\ntrue\n532 nm\n"
    );
}

fn svg_lines(output: &str) -> Vec<String> {
    output.lines().map(str::to_string).collect()
}

#[test]
fn viz_figures_label_axes_with_the_units_of_their_quantities() {
    let out = interpreter_and_native_agree("viz_units.ostrin");
    assert!(out.contains(">time [s]</text>"), "missing x unit: {out}");
    assert!(
        out.contains(">speed [km/h]</text>"),
        "missing converted y unit: {out}"
    );
    assert!(out.starts_with("top speed 97.91999999999999 km/h, distance 0.764 km\n<svg xmlns=\"http://www.w3.org/2000/svg\""));
}

#[test]
fn viz_units_quantity_plots_lower_to_ir_and_preserve_ownership() {
    let report = run(&["--native-type-report", &example_path("viz_units.ostrin")]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "viz_units type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/viz_units.ostrin ir=1 hir=0 ast=0")
            && report_text.contains("ast-fallback: 0"),
        "viz_units quantity plots did not stay on the IR path: {report_text}"
    );

    let wasi = run(&[
        "--emit-c",
        "--target",
        "wasm32-wasi",
        &example_path("viz_units.ostrin"),
    ]);
    assert!(
        wasi.status.success(),
        "WASI C emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Figure__unit_line__Q_Time")
            && wasi_source.contains("Figure__unit_scatter__Q_Time")
            && wasi_source.contains("ostrin_qty_retain")
            && wasi_source.contains("ostrin_qty_release"),
        "WASI C omitted typed quantity plot calls or ownership helpers"
    );

    let expected = interpreter_and_native_agree("viz_units.ostrin");
    let exe = temp_artifact("viz-units-quantity-ownership.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("viz_units.ostrin"),
    ]);
    assert!(
        compile.status.success(),
        "native leak-check compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run IR-generated Quantity plot binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "native Quantity plot binary failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "IR-generated Quantity plots leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn viz_layouts_keep_one_top_level_svg_element() {
    // The website extracts a figure from the first "<svg" line to the first
    // "</svg>" line, so nested panels must close inline.
    let out = run(&["--run", &example_path("viz_dashboard.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let lines = svg_lines(&stdout(&out));
    let first = lines
        .iter()
        .find(|l| l.starts_with("<svg"))
        .expect("an <svg> line");
    assert!(
        first.contains("xmlns") && first.contains("width=\"960\""),
        "the first <svg> line is the whole figure: {first}"
    );
    assert_eq!(lines.iter().filter(|l| l.as_str() == "</svg>").count(), 1);
    assert_eq!(
        stdout(&out).matches("<svg").count(),
        5,
        "four panels inside one figure"
    );
}

#[test]
fn viz_3d_scenes_and_heatmaps_render_their_marks() {
    let surface = stdout(&run(&["--run", &example_path("viz_surface.ostrin")]));
    // 35 × 35 cells, two triangles each, plus the three axis panels.
    assert_eq!(surface.matches("<polygon").count(), 35 * 35 * 2 + 3);
    assert!(
        surface.contains("linearGradient"),
        "surface colorbar missing"
    );
    let heat = stdout(&run(&["--run", &example_path("viz_heatmap.ostrin")]));
    assert!(
        heat.matches("<rect").count() > 48 * 48,
        "heatmap cells missing"
    );
    assert_eq!(
        heat.matches("stroke=\"#ffffff\" stroke-width=\"1.2\"")
            .count(),
        10,
        "ten contour levels"
    );
}

#[test]
fn viz_3d_vector_fields_render_depth_sorted_arrowheads() {
    let out = interpreter_and_native_agree("viz_vector_field.ostrin");
    assert_eq!(out.matches("class=\"vector3\"").count(), 25);
    assert_eq!(out.matches("→").count(), 25);
    assert_eq!(
        out.matches("<polygon points=").count(),
        28,
        "three axis panels plus 25 arrowheads"
    );
}

#[test]
fn viz_3d_volume_slices_render_depth_sorted_cells() {
    let out = interpreter_and_native_agree("viz_volume_slices.ostrin");
    assert_eq!(out.matches("class=\"slice-cell\"").count(), 3 * 16 * 16);
    assert!(out.matches("<title>").count() >= 3 * 16 * 16);
    assert!(out.contains("linearGradient"), "volume colorbar missing");
}

#[test]
fn viz_3d_isosurfaces_render_mesh_triangles() {
    let out = interpreter_and_native_agree("viz_isosurface.ostrin");
    assert!(out.matches("class=\"isosurface-cell\"").count() > 1000);
    assert!(out.contains("isosurface level 0.42"));
    assert!(
        out.matches("<polygon").count() > 1000,
        "isosurface mesh missing"
    );
}

#[test]
fn viz_boxplots_render_quartiles_whiskers_and_medians() {
    let out = interpreter_and_native_agree("viz_boxplot.ostrin");
    assert_eq!(out.matches("<rect class=\"boxplot\"").count(), 3);
    assert_eq!(out.matches("Q1 ").count(), 3);
    assert_eq!(out.matches("median ").count(), 3);
    assert!(out.contains("<line") && out.contains("stroke-width=\"2.4\""));
}

#[test]
fn viz_histograms_render_bins_and_use_numeric_ir() {
    let out = interpreter_and_native_agree("viz_histogram.ostrin");
    assert_eq!(out.matches("class=\"bar\"").count(), 48);
    assert!(out.contains("N(4, 1.5²) density"));

    let report = run(&[
        "--native-type-report",
        &example_path("viz_histogram.ostrin"),
    ]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "type report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report).contains("native-source: <ostrin-std>/viz.ostrin ir=150 hir=0 ast=0"),
        "histogram did not use the visualization IR path: {}",
        stdout(&report)
    );
    assert!(
        stdout(&report).contains("native-source: examples/viz_histogram.ostrin ir=3 hir=0 ast=0")
            && stdout(&report).contains("ast-fallback: 0"),
        "histogram entry point did not use the numeric IR path through its JSON import boundary: {}",
        stdout(&report)
    );

    let exe = temp_artifact("viz_histogram_ir.exe");
    let compiled = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("viz_histogram.ostrin"),
    ]);
    assert!(
        compiled.status.success(),
        "leak-check compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run histogram leak-check binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "histogram leak-check run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations="),
        "histogram leak-check did not report allocations: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn viz_orbits_use_ir_for_nested_numeric_array_lists() {
    let out = interpreter_and_native_agree("viz_orbits.ostrin");
    assert!(out.starts_with("comet: a = 1.8 AU, period 2.41 years\n"));
    assert!(out.contains("Earth after one year: x = 0.98 AU\n"));
    assert!(out.contains("<svg") && out.contains("Kepler orbits"));

    let report = run(&["--native-type-report", &example_path("viz_orbits.ostrin")]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "nested array-list type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/viz_orbits.ostrin ir=3 hir=0 ast=0")
            && report_text.contains("ast-fallback: 0"),
        "viz_orbits did not use the nested array-list IR path: {report_text}"
    );

    let wasm = run(&[
        "--emit-c",
        "--target",
        "wasm32-wasi",
        &example_path("viz_orbits.ostrin"),
    ]);
    assert!(
        wasm.status.success(),
        "nested array-list WASI emission failed: {}",
        stderr(&wasm)
    );
    let wasm_c = stdout(&wasm);
    assert!(
        wasm_c.contains("List_Array_Float_new_from_array") && wasm_c.contains("ostrin_fn_orbit"),
        "WASI C emission omitted the nested array-list helpers"
    );

    let exe = temp_artifact("viz_orbits_nested_array_list.exe");
    let compiled = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("viz_orbits.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compiled) {
        return;
    }
    assert!(
        compiled.status.success(),
        "nested array-list leak-check compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run nested array-list leak-check binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "nested array-list leak-check run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "nested array-list leak-check found live allocations: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn normal_distribution_pdf_and_cdf_use_numeric_ir_for_scalar_and_arrays() {
    let file = temp_source(
        "native_ir_normal_distribution.ostrin",
        r#"
fn main() -> Void {
    print(norm_pdf(0.0, 0.0, 1.0))
    print(norm_cdf(0.0, 0.0, 1.0))
    xs = array([-1.0, 0.0, 1.0])
    print(norm_pdf(xs, 0.0, 1.0))
    print(norm_cdf(xs, 0.0, 1.0))
}
"#,
    );

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "normal distribution interpreter failed: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "normal distribution type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "normal distribution did not stay on the IR path: {report_text}"
    );

    let wasm = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasm.status.success(),
        "normal distribution WASI emission failed: {}",
        stderr(&wasm)
    );
    let wasm_c = stdout(&wasm);
    assert!(
        wasm_c.contains("Array_Float_norm_map") && wasm_c.contains("ostrin_dm_norm_cdf"),
        "WASI C emission omitted normal distribution helpers"
    );

    let exe = temp_artifact("native_ir_normal_distribution.exe");
    let compiled = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compiled) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        compiled.status.success(),
        "normal distribution leak-check compile failed: {}",
        stderr(&compiled)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run normal distribution leak-check binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "normal distribution leak-check run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected,
        "normal distribution output differs between interpreter and native"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations="),
        "normal distribution leak-check did not report allocations: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn viz_violins_render_kde_shapes_and_medians() {
    let out = interpreter_and_native_agree("viz_violin.ostrin");
    assert_eq!(out.matches("class=\"violin\"").count(), 3);
    assert_eq!(out.matches("median ").count(), 3);
    assert!(out.contains("fill-opacity=\"0.28\""));

    let report = run(&["--native-type-report", &example_path("viz_violin.ostrin")]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "type report failed: {}",
        stderr(&report)
    );
    assert!(
        stdout(&report).contains("native-source: <ostrin-std>/viz.ostrin ir=150 hir=0 ast=0"),
        "violin did not use the visualization IR path: {}",
        stdout(&report)
    );
}

#[test]
fn viz_hexbins_render_density_cells_and_colorbar() {
    let out = interpreter_and_native_agree("viz_hexbin.ostrin");
    assert_eq!(out.matches("class=\"hexbin-cell\"").count(), 18 * 14);
    assert_eq!(out.matches("count ").count(), 18 * 14);
    assert!(out.contains("linearGradient"), "hexbin colorbar missing");

    // The figure builder chain used to force the whole entry point through
    // the AST because ownership lowering kept a manual method allow-list.
    // Every method now follows the borrowed-call contract, so this concrete
    // visualization remains on the ownership-aware IR/C path.
    let report = run(&["--native-type-report", &example_path("viz_hexbin.ostrin")]);
    if !skip_if_no_c_compiler(&report) {
        assert!(
            report.status.success(),
            "hexbin native type report failed: {}",
            stderr(&report)
        );
        let report_text = stdout(&report);
        assert!(
            report_text.contains("native-source: examples/viz_hexbin.ostrin ir=3 hir=0 ast=0")
                && report_text.contains("ast-fallback: 0"),
            "hexbin entry point did not use the ownership-aware IR path: {report_text}"
        );
    }
}

#[test]
fn viz_contourf_renders_discrete_filled_bands_and_lines() {
    let out = interpreter_and_native_agree("viz_contourf.ostrin");
    assert_eq!(out.matches("class=\"contourf-cell\"").count(), 47 * 47);
    assert_eq!(out.matches("band ").count(), 47 * 47);
    assert_eq!(
        out.matches("stroke=\"#ffffff\" stroke-width=\"1.2\"")
            .count(),
        9
    );
    assert!(out.contains("linearGradient"), "contourf colorbar missing");
}

#[test]
fn viz_quiver_renders_2d_vectors_with_arrowheads_and_tooltips() {
    let out = interpreter_and_native_agree("viz_quiver.ostrin");
    assert_eq!(out.matches("class=\"quiver\"").count(), 17 * 13);
    assert_eq!(out.matches("<polygon").count(), 17 * 13 - 1);
    assert_eq!(out.matches("velocity:").count(), 17 * 13);
    assert!(out.contains("2D rotational velocity field"));
}

#[test]
fn viz_streamplot_integrates_bidirectional_streamlines_with_tooltips() {
    let out = interpreter_and_native_agree("viz_streamplot.ostrin");
    assert_eq!(out.matches("class=\"streamplot\"").count(), 9 * 7);
    assert_eq!(out.matches("flow streamline").count(), 1);
    assert!(out.contains("2D streamline field"));
}

#[test]
fn viz_exports_reproducibility_metadata_for_figures() {
    let out = interpreter_and_native_agree("viz_provenance.ostrin");
    assert_eq!(out.matches("<ostrin-provenance").count(), 1);
    assert!(out.contains(
        "source-hash=\"sha256:6b96f1d1f4f1b955a7dff03d7bcf6af6e1f1ca5fbd1eea6fb3d7c2c7fb3c95d2\""
    ));
    assert!(out.contains(
        "data-hash=\"sha256:0a0e6b9b33e2b1bd3706d0b2d6e0f6e7a8e3e95d6b8a36b0c4c9d6af79c61d1a\""
    ));
    assert!(out.contains("seed=\"2026-09-27T03:40Z / seed=42\""));
    assert!(out.contains("compiler=\"ostrinc 0.1.0\""));
}

#[test]
fn viz_tables_render_headers_rows_and_tooltips() {
    let out = interpreter_and_native_agree("viz_table.ostrin");
    assert!(out.contains("<svg") && out.contains("ODE solver comparison"));
    assert_eq!(out.matches("class=\"table-header\"").count(), 4);
    assert_eq!(out.matches("class=\"table-cell\"").count(), 16);
    assert_eq!(out.matches("<title>").count(), 16);
    assert!(out.contains("4 rows · 4 columns"));
}

#[test]
fn arrays_of_quantities_keep_one_unit_and_check_dimensions() {
    let report = run(&[
        "--native-type-report",
        &example_path("quantity_arrays.ostrin"),
    ]);
    if !skip_if_no_c_compiler(&report) {
        assert!(
            report.status.success(),
            "quantity-array report failed: {}",
            stderr(&report)
        );
        let report_text = stdout(&report);
        assert!(
            report_text.contains("ir-generated: 2")
                && report_text.contains("hir-generated: 0")
                && report_text.contains("ast-fallback: 0")
                && report_text.contains("divergences: 0"),
            "quantity arrays did not stay on the verified IR path: {report_text}"
        );
    }
    let out = interpreter_and_native_agree("quantity_arrays.ostrin");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        [
            "[0, 1, 2, 3, 4] s",
            "[0, 3, 12, 27, 48] m",
            "48 m",
            "[0, 10.799999999999999, 43.199999999999996, 97.19999999999999, 172.79999999999998] km/h",
            "[0, 0.009, 0.144, 0.729, 2.304] kJ",
            "0.048 km",
            "18 m",
            "17.69745744450315 m",
            "313.2 m^2",
            "[1000, 1003, 1012, 1027, 1048] m",
            "[false, false, true, true, true]",
            "[0, 0.003, 0.012, 0.027, 0.048]",
            "[-3, -12] m",
            "m",
            "[0 m, 3 m, 12 m, 27 m, 48 m]",
            "[1, 0.5, 0.3333333333333333, 0.25] 1/s",
            "[0, 100, 200, 300] m",
        ]
    );

    // The whole Quantity array gallery owns and releases its unit labels,
    // including labels that escape through scalar and list values.
    let exe = temp_artifact("quantity_arrays_leaks.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("quantity_arrays.ostrin"),
    ]);
    if !skip_if_no_c_compiler(&compile) {
        assert!(
            compile.status.success(),
            "leak-check compile failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .expect("run quantity-array leak-check binary");
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "quantity-array binary failed: {}",
            stderr(&native)
        );
        let report = stderr(&native);
        let live = report
            .split("live_allocations=")
            .nth(1)
            .and_then(|tail| tail.split_whitespace().next())
            .and_then(|value| value.parse::<usize>().ok())
            .expect("quantity-array leak-check did not report live allocations");
        assert!(
            live == 0,
            "quantity-array gallery leaked allocations: live_allocations={live}; report: {report}"
        );
    }
    let errors = run(&["--check", &example_path("quantity_arrays_errors.ostrin")]);
    assert!(!errors.status.success());
    let err = stderr(&errors);
    assert!(
        err.contains("E1024")
            && err.contains("Array<Quantity<Length>>")
            && err.contains("Array<Quantity<Time>>"),
        "{err}"
    );
    assert!(err.contains("E1026") && err.contains("to 'h'"), "{err}");
}

#[test]
fn native_fresh_temporaries_are_released() {
    // Arrays (shape and data included), values pushed into lists, String method
    // receivers and concatenation operands used to stay alive until exit.
    let expected = interpreter_and_native_agree("native_memory_temporaries.ostrin");
    let exe = temp_artifact("native_memory_temporaries_leaks.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("native_memory_temporaries.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(compile.status.success(), "stderr: {}", stderr(&compile));
    let native = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    let report = String::from_utf8_lossy(&native.stderr).to_string();
    assert!(report.contains("live_allocations=0 "), "leaked: {report}");
}

#[test]
fn programs_declare_their_own_units_and_dimensions() {
    let out = interpreter_and_native_agree("user_units.ostrin");
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "790 coin",
            "3.4 gem",
            "1.609344 km",
            "3.6575999999999995 m^2",
            "206.84270999999998 kPa",
            "4.4704 m/s",
            "true"
        ]
    );
    let errors = run(&["--check", &example_path("user_units_errors.ostrin")]);
    assert!(!errors.status.success());
    let err = stderr(&errors);
    assert!(
        err.contains("E1024") && err.contains("Money") && err.contains("Length"),
        "{err}"
    );
    assert!(err.contains("E1026") && err.contains("to 'coin'"), "{err}");

    // Malformed declarations are reported where they are written.
    let path = temp_artifact("bad_units.ostrin");
    fs::write(&path, "unit x : Flavor\nunit m : Length\ndefine 1 ft = 2 m\nfn main() -> Void {\n    print(1)\n}\n").unwrap();
    let bad = run(&["--check", &path]);
    let _ = fs::remove_file(&path);
    let err = stderr(&bad);
    assert!(!bad.status.success());
    assert!(err.contains("unknown dimension 'Flavor'"), "{err}");
    assert!(err.contains("unit 'm' is already defined"), "{err}");
    assert!(err.contains("unknown unit 'ft' in 'define'"), "{err}");
}

#[test]
fn within_compares_quantities_across_units() {
    let path = temp_artifact("within_units.ostrin");
    fs::write(&path, "fn main() -> Void {\n    print(1500 m within (1 km to 2 km))\n    print(2 km within (1 km until 2000 m))\n}\n").unwrap();
    let out = run(&["--run", &path]);
    let _ = fs::remove_file(&path);
    assert_eq!(stdout(&out).replace("\r\n", "\n"), "true\nfalse\n");
}

#[test]
fn std_numeric_solves_integrates_interpolates_and_transforms() {
    let out = run(&["--run", &example_path("numeric_methods.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out).replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 18, "unexpected output: {text}");
    let number = |line: &str| -> f64 {
        line.trim_start_matches("Ok(")
            .trim_end_matches(')')
            .parse()
            .unwrap_or_else(|_| panic!("not a number: {line}"))
    };
    let close = |line: &str, want: f64, tol: f64| {
        assert!((number(line) - want).abs() < tol, "{line} vs {want}")
    };
    let root = 2f64.sqrt();
    close(lines[0], root, 1e-9); // bisect
    close(lines[1], root, 1e-12); // secant
    close(lines[2], root, 1e-12); // newton
    close(lines[3], 2.0, 1e-8); // simpson of sin over [0, pi]
    close(lines[4], 2.0, 1e-3); // trapz on 101 samples
    close(lines[5], 1.0, 1e-8); // derivative of sin at 0
    close(lines[6], 1.5, 1e-6); // golden-section minimum
    close(lines[7], 5.0, 1e-12); // linear interpolation
    close(lines[8], 0.5, 1e-12); // natural cubic spline, symmetric point
    assert!(
        lines[9].starts_with("[0.99999999"),
        "rk4 after one period: {}",
        lines[9]
    );
    assert!(
        lines[10].starts_with("[0.99999997"),
        "rk45 after one period: {}",
        lines[10]
    );
    assert_eq!(lines[11], "59"); // accepted rk45 steps
    close(lines[12], 1.0, 1e-9); // FFT amplitude at 5 Hz
    close(lines[13], 0.5, 1e-9); // FFT amplitude at 12 Hz
    assert_eq!(lines[14], "true"); // ifft(fft(x)) == x
    assert!(
        number(lines[15]) < 0.9,
        "non-power-of-two DFT leaks: {}",
        lines[15]
    );
    assert_eq!(lines[16], "[0, 0.2, 0.4]"); // odd n: bin k is k / (n dt), no Nyquist bin
    assert_eq!(lines[17], "[0, 0.25, 0.5, 0.75, 1]"); // even n ends at 1 / (2 dt)
}

#[test]
fn std_numeric_complex_matches_interpreter_and_native() {
    let expected = "sum = 4 + 2i\nproduct = 11 + -2i\nquotient = -1 + 2i\nconjugate = 3 + -4i\nsquare = -7 + 24i\npolar = 1.0000000000000004 + 1.732050807568877i\nscalar left = 5 + 4i\nscalar difference = -1 + -4i\nscaled = 6 + 8i\nscalar quotient = 0.24 + -0.32i\nmagnitude = 5\nmagnitude check = true\nEuler check = 0.0000000000000001224646799076922\n";
    assert_eq!(
        interpreter_and_native_agree("numeric_complex.ostrin"),
        expected
    );

    let report = run(&[
        "--native-type-report",
        &example_path("numeric_complex.ostrin"),
    ]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(report.status.success(), "stderr: {}", stderr(&report));
    assert!(
        stdout(&report)
            .lines()
            .any(|line| line == "native-source: examples/numeric_complex.ostrin ir=3 hir=0 ast=0"),
        "numeric_complex should be fully lowered through IR/C: {}",
        stdout(&report)
    );

    let exe = temp_artifact("numeric_complex_leak.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &example_path("numeric_complex.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(compile.status.success(), "stderr: {}", stderr(&compile));
    let native = Command::new(&exe).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0 "),
        "Complex operator lowering leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_numeric_cholesky_matches_interpreter_and_native() {
    assert_eq!(
        interpreter_and_native_agree("numeric_cholesky.ostrin"),
        "L =\n[[2, 0, 0], [0.5, 1.6583, 0], [0.5, -0.1508, 1.3143]]\nreconstruction residual = 0\nsolution =\n[-0.3684, 0.7895, 1.6842]\nsolve residual = 0\ninvalid matrix = cholesky needs a positive-definite matrix\nnonsymmetric matrix = cholesky needs a symmetric matrix\nnonsquare matrix = cholesky needs a square matrix\n"
    );

    let report = run(&[
        "--native-type-report",
        &example_path("numeric_cholesky.ostrin"),
    ]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "numeric type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let numeric_source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: <ostrin-std>/numeric.ostrin "))
        .unwrap_or_else(|| panic!("missing std.numeric source report: {report_text}"));
    assert!(
        numeric_source.contains("ir=87")
            && numeric_source.contains("hir=0")
            && numeric_source.contains("ast=0"),
        "numeric linear algebra regression in native lowering: {numeric_source}"
    );
}

#[test]
fn std_measurements_scalar_closure_capture_preserves_ownership() {
    let file = example_path("measurement_closure.ostrin");
    let expected = "2 ± 0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement closure interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement closure type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_closure.ostrin ir=1 hir=0 ast=0"),
        "Measurement closure did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement closure WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("OstrinIrClosureEnv_")
            && wasi_source.contains("std_measurements__Measurement__Float"),
        "Measurement closure ownership markers missing: {wasi_source}"
    );

    let exe = temp_artifact("measurement-closure.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement closure compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement closure binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement closure native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement closure leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_scalar_clone_preserves_ownership() {
    let file = example_path("measurement_clone.ostrin");
    let expected = "2 ± 0\n2 ± 0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement clone interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement clone type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_clone.ostrin ir=1 hir=0 ast=0"),
        "Measurement clone did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement clone WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("std_measurements__Measurement__Float")
            && wasi_source.contains("ostrin_retain"),
        "Measurement clone ownership markers missing: {wasi_source}"
    );

    let exe = temp_artifact("measurement-clone.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement clone compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement clone binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement clone native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement clone leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_scalar_argument_and_return_preserve_ownership() {
    let file = example_path("measurement_return.ostrin");
    let expected = "2 ± 0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement return interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement return type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_return.ostrin ir=3 hir=0 ast=0"),
        "Measurement argument/return did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement return WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_fn_make")
            && wasi_source.contains("ostrin_fn_identity")
            && wasi_source.contains("ostrin_retain((void*)__ir_v"),
        "Measurement argument/return ownership markers missing: {wasi_source}"
    );

    let exe = temp_artifact("measurement-return.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement return compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement return binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement return native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement argument/return leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_scalar_record_field_preserves_ownership() {
    let file = example_path("measurement_record.ostrin");
    let expected = "2 ± 0\n3 ± 0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement record interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement record type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_record.ostrin ir=1 hir=0 ast=0"),
        "Measurement record did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement record WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("struct Sample")
            && wasi_source.contains("static void ostrin_drop_Sample")
            && wasi_source.contains("ostrin_release((void*)(value->measurement))"),
        "Measurement record WASI ownership marker missing: {wasi_source}"
    );

    let exe = temp_artifact("measurement-record-field.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement record compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement record binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement record native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement record leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_scalar_list_preserves_ownership() {
    let file = example_path("measurement_list.ostrin");
    let expected = "2 ± 0\n3 ± 0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement list interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement list type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_list.ostrin ir=1 hir=0 ast=0"),
        "Measurement list did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement list WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("List_std_measurements__Measurement__Float")
            && wasi_source.contains("std_measurements__Measurement__Float")
            && wasi_source.contains("ostrin_retain"),
        "Measurement list ownership markers missing: {wasi_source}"
    );

    let exe = temp_artifact("measurement-list.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement list compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement list binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement list native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement list leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_scalar_branch_preserves_ownership() {
    let file = example_path("measurement_branch.ostrin");
    let expected = "2 ± 0\n3 ± 0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement branch interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement branch type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_branch.ostrin ir=2 hir=0 ast=0"),
        "Measurement branch did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement branch WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_fn_choose")
            && wasi_source.contains("std_measurements__Measurement__Float")
            && wasi_source.contains("ostrin_release"),
        "Measurement branch ownership markers missing: {wasi_source}"
    );

    let exe = temp_artifact("measurement-branch.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement branch compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement branch binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement branch native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement branch leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_scalar_result_error_preserves_ownership() {
    let file = example_path("measurement_result.ostrin");
    let expected = "2 ± 0\nbad\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement Result interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement Result type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_result.ostrin ir=2 hir=0 ast=0"),
        "Measurement Result did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement Result WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Result_std_measurements__Measurement__Float_String")
            && wasi_source.contains("std_measurements__Measurement__Float")
            && wasi_source.contains("ostrin_release"),
        "Measurement Result ownership markers missing: {wasi_source}"
    );

    let exe = temp_artifact("measurement-result.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement Result compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement Result binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement Result native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement Result leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_scalar_loop_preserves_ownership() {
    let file = example_path("measurement_loop.ostrin");
    let expected = "2 ± 0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement loop interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement loop type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_loop.ostrin ir=2 hir=0 ast=0"),
        "Measurement loop did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement loop WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_fn_choose")
            && wasi_source.contains("std_measurements__Measurement__Float")
            && wasi_source.contains("ostrin_release"),
        "Measurement loop ownership markers missing: {wasi_source}"
    );

    let exe = temp_artifact("measurement-loop.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement loop compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement loop binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement loop native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement loop leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_scalar_phi_preserves_ownership() {
    let file = example_path("measurement_phi.ostrin");
    let expected = "2 ± 0\n3 ± 0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement Phi interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement Phi type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_phi.ostrin ir=2 hir=0 ast=0"),
        "Measurement Phi did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement Phi WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("ostrin_fn_choose")
            && wasi_source.contains("if (__ostrin_ir_pred == 1)")
            && wasi_source.contains("std_measurements__Measurement__Float"),
        "Measurement Phi ownership markers missing: {wasi_source}"
    );

    let exe = temp_artifact("measurement-phi.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement Phi compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run Measurement Phi binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement Phi native run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement Phi leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_scalar_task_capture_preserves_ownership() {
    let file = example_path("measurement_task.ostrin");
    let expected = "2 ± 0\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "Measurement task interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement task type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("native-source: examples/measurement_task.ostrin ir=1 hir=0 ast=0"),
        "Measurement task did not use IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement task WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Task_std_measurements__Measurement__Float")
            && wasi_source.contains("OstrinIrTaskEnv_")
            && wasi_source.contains("ostrin_ir_task_env_drop_"),
        "Measurement task ownership markers missing: {wasi_source}"
    );

    for (target, flags) in [
        ("measurement-task.exe", vec!["--compile"]),
        (
            "measurement-task-threads.exe",
            vec!["--native-threads", "--compile"],
        ),
    ] {
        let exe = temp_artifact(target);
        let mut args = flags;
        args.extend(["--leak-check", "--out", &exe, &file]);
        let compile = run(&args);
        assert!(
            compile.status.success(),
            "Measurement task compile for {target} failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .unwrap_or_else(|error| panic!("run {target}: {error}"));
        let _ = fs::remove_file(&exe);
        assert!(
            native.status.success(),
            "Measurement task native run for {target} failed: {}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected
        );
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "Measurement task leaked in {target}: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }
}

#[test]
fn std_measurements_scalar_matches_interpreter_and_native() {
    let file = example_path("measurement_scalar.ostrin");
    let expected = "x = 12.3 ± 0.02\nx + x = 24.6 ± 0.04\nx - x = 0 ± 0\nx + y = 13.8 ± 0.03605551275463989\n2x = 24.6 ± 0.04\nx * x = 151.29000000000002 ± 0.49200000000000005\nx * y = 18.450000000000003 ± 0.3702175036380641\nx / x = 1 ± 0\nunknown = unknown: scale received a measurement with unknown uncertainty\ninvalid sigma = measurement sigma must be non-negative\nempty source = measurement source label must not be empty\nnon-finite value = measurement value must be finite\nnon-finite sigma = measurement sigma must be finite\ninfinite sigma = measurement sigma must be finite\nnon-finite exact = unknown: exact measurement value must be finite\nsame id, different labels = -1 ± 0\ndifferent ids, same label = 7 ± 0.14142135623730953\nsource sigma mismatch = measurement source id was reused with a different sigma\nempty source id = measurement source id must not be empty\nlegacy and explicit id = -1 ± 0\nunknown series = series offline\n";
    assert_eq!(
        interpreter_and_native_agree("measurement_scalar.ostrin"),
        expected
    );

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "measurement type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let measurement_source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: <ostrin-std>/measurements.ostrin "))
        .unwrap_or_else(|| panic!("missing std.measurements source report: {report_text}"));
    assert!(
        measurement_source.contains("ir=54")
            && measurement_source.contains("hir=0")
            && measurement_source.contains("ast=0"),
        "measurement lowering regressed: {measurement_source}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    for marker in [
        "ostrin_drop_std_measurements__Measurement__Float",
        "ostrin_drop_std_measurements__Sensitivity",
        "List_std_measurements__Sensitivity__Float_drop",
        "for (int64_t i = 0; i < list->length; i++)",
        "ostrin_release((void*)(value->sources))",
        "ostrin_release((void*)(value->reason))",
        "ostrin_release((void*)(value->source_id))",
        "ostrin_release((void*)(value->label))",
    ] {
        assert!(
            wasi_source.contains(marker),
            "Measurement WASI output is missing recursive ownership marker {marker}"
        );
    }

    let exe = temp_artifact("measurement-scalar-ownership.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement ownership compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run Measurement ownership binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement ownership run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement scalar lifecycle leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_covariance_matches_analytic_oracle_and_wasi() {
    let file = example_path("measurement_covariance.ostrin");
    let correlated_sum_variance = 1.0_f64 * 4.0 * 1.0 + 2.0 * 1.0 * 1.0 + 1.0 * 1.0 * 1.0;
    let correlated_difference_variance = 1.0_f64 * 4.0 * 1.0 - 2.0 * 1.0 * 1.0 + 1.0 * 1.0 * 1.0;
    let independent_sum_variance = 1.0_f64 * 4.0 * 1.0 + 1.0 * 1.0 * 1.0;
    let rounded_factor_projection_oracle =
        (350_000_000_000_000_000.0_f64 - 35.0 * 10_000_000_000_000_000.0).powi(2)
            + (119_999_999_999_999_984.0_f64 - 12.0 * 10_000_000_000_000_000.0).powi(2);
    assert_eq!(rounded_factor_projection_oracle, 256.0);
    let near_perfect_correlation_oracle = 12.0e15_f64 * (15.0_f64 - 14.999_999_999_999_998_f64);
    assert!((near_perfect_correlation_oracle - 21.316_282_072_803_006).abs() < 1e-12);
    let subnormal_variance_ratio_geometric_mean = 1.0e150_f64 * (3.0e-24_f64).sqrt();
    let subnormal_variance_ratio_correlation =
        8.660_254_037_844_386e137_f64 / subnormal_variance_ratio_geometric_mean;
    assert!((subnormal_variance_ratio_correlation - 0.5).abs() < 1e-15);
    let subnormal_variance_ratio_oracle = 2.0 + 2.0 * subnormal_variance_ratio_correlation;
    assert!((subnormal_variance_ratio_oracle - 3.0).abs() < 1e-14);
    let subnormal_geometric_scale_correlation = 1.0_f64 / 3.0_f64.sqrt();
    let subnormal_geometric_scale_oracle = 2.0 + 2.0 * subnormal_geometric_scale_correlation;
    assert!((subnormal_geometric_scale_oracle - 3.154_700_538_379_251_5).abs() < 1e-15);
    let review_subnormal_geometric_scale_correlation = 1.0_f64 / 6.0_f64.sqrt();
    let review_subnormal_geometric_scale_oracle =
        2.0 + 2.0 * review_subnormal_geometric_scale_correlation;
    assert!((review_subnormal_geometric_scale_oracle - 2.816_496_580_927_726).abs() < 1e-15);
    // 90-digit Decimal oracle computed from the exact binary Float inputs.
    let rounded_geometric_mean_oracle = 1.158_751_715_360_156_3_f64;
    assert!(rounded_geometric_mean_oracle > 1.15 && rounded_geometric_mean_oracle < 1.17);
    // Exact integer ratio for the binary source sigma 1 + 2^-52 and stored
    // contributions 1e16 and -9999999999999998 under an all-ones covariance.
    let adjusted_contribution_residual_oracle =
        (-992_800_745_259_006_i64 as f64 / 4_503_599_627_370_497_i64 as f64).powi(2);
    assert!((adjusted_contribution_residual_oracle - 0.048_596_460_630_071_24).abs() < 1e-15);
    // Python Fraction oracle over the exact binary source sigmas and stored contributions.
    let equal_adjustment_residual_oracle = 1.232_595_164_407_831_7_f64;
    assert!(equal_adjustment_residual_oracle > 1.23 && equal_adjustment_residual_oracle < 1.24);
    // 100-digit Decimal oracle for 2e16 * (1 - c / sqrt(11)), with c the exact
    // binary64 value represented by 3.3166247903554.
    let rounded_root_product_oracle = 0.235_978_214_230_015_98_f64;
    assert!(rounded_root_product_oracle > 0.2359 && rounded_root_product_oracle < 0.2361);
    // 100-digit Decimal oracle using exact binary Float inputs and sqrt(5e-324).
    let subnormal_rounded_square_adjustment_oracle = 4.930_380_657_631_321_6_f64;
    assert!(subnormal_rounded_square_adjustment_oracle > 4.9);
    assert!(subnormal_rounded_square_adjustment_oracle < 5.0);
    // Exact ratio oracle for averaging adjacent subnormal entries before
    // correlation conversion: ((1u + 2u) / 2) / (4u) = 3/8.
    let unequal_subnormal_midpoint_oracle = 2.0 + 2.0 * (3.0 / 8.0);
    assert_eq!(unequal_subnormal_midpoint_oracle, 2.75);
    let rounded = |value: f64| ((value * 10_000.0).round() / 10_000.0).to_string();
    let expected = format!(
        "correlated sum variance = {}\n\
         correlated sum uncertainty = {}\n\
         correlated difference variance = {}\n\
         correlated difference uncertainty = {}\n\
         scaled correlated variance = {}\n\
         within-tolerance symmetric variance = {}\n\
         independent sum uncertainty = {}\n\
         rank-deficient cancellation uncertainty = 0\n\
         subnormal covariance cancellation variance = 0\n\
         unequal subnormal covariance midpoint variance = {}\n\
         wide-scale covariance cancellation variance = 0\n\
         rank-three compensated variance = 1\n\
         rank-three reordered compensated variance = 1\n\
         rank-three 1e16 compensated variance = 1\n\
         rank-three 1e16 reordered compensated variance = 1\n\
         power-of-two gradient normalization variance = 4\n\
         sqrt-three rank-one cancellation variance = 0\n\
         unresolved positive pivot = covariance correlation is numerically unresolved\n\
         near-perfect covariance residual variance = covariance correlation is numerically unresolved\n\
         subnormal variance ratio covariance variance = 3\n\
         subnormal geometric covariance scale = covariance correlation is numerically unresolved\n\
         review subnormal geometric covariance = covariance correlation is numerically unresolved\n\
         rounded geometric covariance = covariance correlation is numerically unresolved\n\
         rounded root product covariance = covariance correlation is numerically unresolved\n\
         direct contribution cancellation variance = 16\n\
         adjusted contribution cancellation = propagated covariance projection is numerically unresolved\n\
         equal rounded adjustment cancellation = propagated covariance projection is numerically unresolved\n\
         subnormal rounded source squares = propagated covariance projection is numerically unresolved\n\
         rounded factor projection = propagated covariance projection is numerically unresolved\n\
         subnormal contribution normalization = propagated covariance contribution normalization loses subnormal precision\n\
         nonuniform rank-one covariance variance = 0.01\n\
         large finite PSD covariance = accepted\n\
         indefinite covariance = covariance matrix must be positive semidefinite\n\
         large indefinite covariance = covariance matrix must be positive semidefinite\n\
         nonsymmetric covariance = covariance matrix must be symmetric within tolerance\n\
         duplicate covariance id = covariance source ids must be unique\n\
         non-finite covariance = covariance entries must be finite\n\
         excessive covariance tolerance = covariance relative tolerance must not exceed 1e-6\n\
         underflowed source variance = measurement source variance underflows Float range\n\
         subnormal source variance = covariance diagonal must match the measurement source sigma\n\
         source variance mismatch = covariance diagonal must match the measurement source sigma\n\
         missing source = covariance model is missing a measurement source id\n\
         unknown uncertainty = covariance propagation needs known measurement uncertainty\n",
        rounded(correlated_sum_variance),
        rounded(correlated_sum_variance.sqrt()),
        rounded(correlated_difference_variance),
        rounded(correlated_difference_variance.sqrt()),
        rounded(4.0 * correlated_sum_variance),
        rounded(correlated_sum_variance),
        rounded(independent_sum_variance.sqrt()),
         unequal_subnormal_midpoint_oracle,
    );
    assert_eq!(
        interpreter_and_native_agree("measurement_covariance.ostrin"),
        expected
    );

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "Measurement covariance type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let measurement_source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: <ostrin-std>/measurements.ostrin "))
        .unwrap_or_else(|| panic!("missing std.measurements source report: {report_text}"));
    assert!(
        measurement_source.contains("hir=0") && measurement_source.contains("ast=0"),
        "covariance support introduced a type-checker or AST fallback: {measurement_source}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "Measurement covariance WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    for marker in [
        "ostrin_drop_std_measurements__SourceCovariance",
        "ostrin_drop_std_numeric__Eigen",
        "SourceCovariance*",
        "covariance matrix must be positive semidefinite",
    ] {
        assert!(
            wasi_source.contains(marker),
            "Measurement covariance WASI output is missing {marker}"
        );
    }

    let exe = temp_artifact("measurement-covariance.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "Measurement covariance compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run Measurement covariance binary");
    let _ = fs::remove_file(&exe);
    assert!(
        native.status.success(),
        "Measurement covariance run failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "Measurement covariance lifecycle leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_measurements_series_feeds_reproducible_error_bars() {
    let out = interpreter_and_native_agree("viz_bars.ostrin");
    assert!(
        out.starts_with("<svg") && out.contains("Dose response"),
        "measurement SVG output changed: {}",
        out.lines().take(3).collect::<Vec<_>>().join("\\n")
    );
    assert!(
        out.contains("standard uncertainty") && out.contains("mean"),
        "the SVG is missing its uncertainty series: {out}"
    );
}

#[test]
fn std_numeric_lu_matches_interpreter_and_native() {
    assert_eq!(
        interpreter_and_native_agree("numeric_lu.ostrin"),
        "L =\n[[1, 0, 0], [0, 1, 0], [0.5, 0.5, 1]]\nU =\n[[2, 0, 1], [0, 2, 1], [0, 0, -1]]\npermutation =\n[2, 0, 1]\ndeterminant = -4\nreconstruction residual = 0\nsolution =\n[0.5, 0.5, 2]\nsolve residual = 0\nsingular matrix = lu found a singular matrix\nnonsquare matrix = lu needs a square matrix\n"
    );
}

#[test]
fn std_numeric_svd_matches_interpreter_and_native() {
    assert_eq!(
        interpreter_and_native_agree("numeric_svd.ostrin"),
        "singular values =\n[3.2566, 1.8424]\nrank = 2\ncondition number = 1.7676\nreconstruction residual = 0\nleast-squares solution =\n[1, 2]\nsolve residual = 0\nsingular rank = 1\nsingular condition error = condition number is undefined for a rank-deficient matrix\nnonsquare input = svd needs a two-dimensional matrix\n"
    );

    let report = run(&["--native-type-report", &example_path("numeric_svd.ostrin")]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "numeric SVD type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let numeric_source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: <ostrin-std>/numeric.ostrin "))
        .unwrap_or_else(|| panic!("missing std.numeric source report: {report_text}"));
    assert!(
        numeric_source.contains("ir=87")
            && numeric_source.contains("hir=0")
            && numeric_source.contains("ast=0"),
        "numeric SVD lowering report changed unexpectedly: {numeric_source}"
    );
}

#[test]
fn std_numeric_eigen_matches_interpreter_and_native() {
    assert_eq!(
        interpreter_and_native_agree("numeric_eigen.ostrin"),
        "eigenvalues =\n[1, 3]\neigenvectors =\n[[0.7071, 0.7071], [-0.7071, 0.7071]]\nreconstruction residual = 0\nnonsymmetric input = eigen needs a symmetric matrix\nnonsquare input = eigen needs a square matrix\n"
    );

    let report = run(&[
        "--native-type-report",
        &example_path("numeric_eigen.ostrin"),
    ]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "numeric eigen type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let numeric_source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: <ostrin-std>/numeric.ostrin "))
        .unwrap_or_else(|| panic!("missing std.numeric source report: {report_text}"));
    assert!(
        numeric_source.contains("ir=87")
            && numeric_source.contains("hir=0")
            && numeric_source.contains("ast=0"),
        "numeric eigen lowering report changed unexpectedly: {numeric_source}"
    );
}

#[test]
fn std_numeric_complex_linear_algebra_matches_interpreter_and_native() {
    assert_eq!(
        interpreter_and_native_agree("numeric_complex_linear_algebra.ostrin"),
        "solution[0] = 0.8 + -0.6i\nsolution[1] = -0.2 + 0.4i\nsolve residual = 0\nadjoint product [0,0] = 6 + 0i\ninvalid matrix = complex_matrix data length must equal rows * cols\nsingular solve = complex solve found a singular or rank-deficient matrix\n"
    );

    let report = run(&[
        "--native-type-report",
        &example_path("numeric_complex_linear_algebra.ostrin"),
    ]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "numeric complex type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let numeric_source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: <ostrin-std>/numeric.ostrin "))
        .unwrap_or_else(|| panic!("missing std.numeric source report: {report_text}"));
    assert!(
        numeric_source.contains("ir=87")
            && numeric_source.contains("hir=0")
            && numeric_source.contains("ast=0"),
        "numeric complex lowering report changed unexpectedly: {numeric_source}"
    );
}

#[test]
fn std_viz_animates_frames_with_css_only() {
    let out = run(&["--run", &example_path("viz_animation.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let svg = stdout(&out);
    assert!(
        svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"640\" height=\"400\"")
    );
    assert_eq!(svg.matches("<g class=\"ostrin-frame").count(), 24);
    assert!(
        svg.contains("animation:ostrin-frames 3000ms step-end infinite"),
        "8 fps × 24 frames"
    );
    assert!(svg.contains("@keyframes ostrin-frames{0%{opacity:1}4.167%{opacity:0}}"));
    assert!(
        svg.contains("style=\"animation-delay:2875ms\""),
        "last frame starts at 23 × 125 ms"
    );
    assert!(svg.contains("prefers-reduced-motion"));
    // Ids are renamed per frame, so frames never share a clip path.
    assert!(svg.contains("id=\"f0-") && svg.contains("id=\"f23-") && svg.contains("url(#f23-"));
    assert!(!svg.contains("<script"));
    assert_eq!(
        svg.lines()
            .filter(|line| line.starts_with("</svg>"))
            .count(),
        1
    );
}

#[test]
fn std_numeric_integrates_and_differentiates_quantity_arrays() {
    let text = interpreter_and_native_agree("numeric_units.ostrin");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "distance: 20.066666666666666 km",
            "after 10 min: 9.75 km",
            "start acceleration: 0.07407407407407407 m/s^2",
            "braking at the end: -0.06944444444444445 m/s^2",
            "speed at 7.5 min: 83.5 km/h",
            "mean speed: 60.20000000000001 km/h",
        ]
    );
}

#[test]
fn std_numeric_quantity_arrays_use_the_ir_boundary() {
    let report = run(&[
        "--native-type-report",
        &example_path("numeric_units.ostrin"),
    ]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "quantity-array type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    let numeric_source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: <ostrin-std>/numeric.ostrin "))
        .unwrap_or_else(|| panic!("missing std.numeric source report: {report_text}"));
    assert!(
        numeric_source.contains("ir=91")
            && numeric_source.contains("hir=0")
            && numeric_source.contains("ast=0"),
        "quantity-array IR coverage regressed: {numeric_source}"
    );
    let entry_source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: examples/numeric_units.ostrin "))
        .unwrap_or_else(|| panic!("missing numeric_units source report: {report_text}"));
    assert!(
        entry_source.contains("ir=1")
            && entry_source.contains("hir=0")
            && entry_source.contains("ast=0"),
        "generic-call IR prepass regressed: {entry_source}"
    );
}

#[test]
fn dimension_generics_bind_inside_arrays() {
    let out = run(&["--check", &example_path("unit_generic_errors.ostrin")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("E1042") && err.contains("Generic dimension 'X' was inferred as both"),
        "missing conflict: {err}"
    );
}

#[test]
fn std_viz_animates_computed_motion_with_smil() {
    let out = run(&["--run", &example_path("viz_double_pendulum.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let text = stdout(&out).replace("\r\n", "\n");
    let (first, svg) = text.split_once('\n').expect("summary line, then the SVG");
    assert!(
        first.ends_with("energy drift below 1e-6: true"),
        "rk45 must conserve energy: {first}"
    );
    assert!(svg.starts_with(
        "<svg data-ostrin-motion=\"true\" xmlns=\"http://www.w3.org/2000/svg\" width=\"560\" height=\"560\""
    ));
    // Fixed rod (x2, y2), moving segment (x1, y1, x2, y2), two masses (cx, cy)
    // and one trail (dash offset): every animated attribute loops over 12 s.
    assert_eq!(
        svg.matches("dur=\"12s\" repeatCount=\"indefinite\"")
            .count(),
        2 + 4 + 2 + 2 + 1
    );
    let values = svg
        .split("attributeName=\"cx\"")
        .nth(1)
        .and_then(|rest| rest.split("values=\"").nth(1))
        .expect("cx values");
    let values = values.split('"').next().unwrap();
    assert_eq!(
        values.split(';').count(),
        721,
        "60 samples per second over 12 s"
    );
    assert!(
        svg.contains("pathLength=\"1000\"") && svg.contains("attributeName=\"stroke-dashoffset\"")
    );
    assert!(!svg.contains("<script"));
    assert_eq!(
        svg.lines()
            .filter(|line| line.starts_with("</svg>"))
            .count(),
        1
    );

    let string = run(&["--run", &example_path("viz_string.ostrin")]);
    assert!(string.status.success(), "stderr: {}", stderr(&string));
    let text = stdout(&string);
    assert!(text.starts_with("height at the pluck: 0.29, half a period later: -0.08"));
    let shapes = text
        .split("attributeName=\"d\"")
        .nth(1)
        .and_then(|rest| rest.split("values=\"").nth(1))
        .expect("d values");
    assert_eq!(
        shapes.split('"').next().unwrap().split(';').count(),
        91,
        "one path per step"
    );
}

#[test]
fn std_viz_marks_linked_plot_points_and_table_rows() {
    let out = run(&["--run", &example_path("viz_linked_data.ostrin")]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let svg = stdout(&out);
    assert_eq!(svg.matches("data-viz-index=\"").count(), 10);
    assert_eq!(
        svg.matches("<circle class=\"pt\" data-viz-index=").count(),
        5
    );
    assert_eq!(
        svg.matches("<g class=\"table-row\" role=\"row\"").count(),
        5
    );
    assert!(svg.contains("role=\"table\" data-ostrin-table=\"true\""));
    assert!(svg.contains("data-ostrin-bind=\"calibration:hover\""));
    assert!(svg.contains("data-ostrin-bind=\"calibration:select\""));
}

#[test]
fn native_ir_record_option_none_uses_the_declared_field_type() {
    let file = temp_source(
        "native-ir-record-option-none-context.ostrin",
        r#"
record Holder {
    value: Option<String>
}

record Bundle<T> {
    seed: T
    value: Option<T>
}

fn main() -> Void {
    holder: Holder = Holder { value: None }
    bundle = Bundle { seed: "seed", value: None }
    print(holder.value.is_none())
    print(bundle.value.is_none())
}
"#,
    );
    let expected = "true\ntrue\n";

    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "record Option None interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let hir = run(&["--hir", &file]);
    assert!(
        hir.status.success(),
        "record Option None HIR failed: {}",
        stderr(&hir)
    );
    let hir_text = stdout(&hir);
    assert!(
        hir_text.contains("Option<String>") && hir_text.contains("Bundle<String>"),
        "record field contexts were not preserved in HIR: {hir_text}"
    );

    let report = run(&["--native-type-report", &file]);
    assert!(
        report.status.success(),
        "record Option None type report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.contains("ir-generated: 1")
            && report_text.contains("hir-generated: 0")
            && report_text.contains("ast-fallback: 0"),
        "record field context should preserve Option<String> in native IR: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "record Option None WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Option_String") && !wasi_source.contains("Option_Unknown"),
        "WASI C did not preserve the declared Option<String> field ABI"
    );

    let exe = temp_artifact("native-ir-record-option-none-context.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "record Option None native compilation failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run record Option None binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert!(
        native.status.success(),
        "record Option None native execution failed: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "record Option None leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_string_cursor_cache_preserves_utf8_semantics_without_leaks() {
    // 720 code points (1440 bytes) mixing 1-, 2-, 3- and 4-byte characters, read forward, backward
    // and across a reallocation; the expected values were checked by hand against the repeating
    // 6-code-point pattern "abé漢😀z".
    let expected =
        "720\ntrue\n75733796\n漢😀zab\nabé\nzabé漢😀z\nbé漢😀z\n漢\n0\n721\n!\n😀z!\n720\n4\né\n";
    let file = "native_string_cursor_cache.ostrin";
    let path = example_path(file);
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("string_cursor_cache.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native run failed");
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn temperature_point_lists_lower_to_ir_with_native_parity_and_no_leaks() {
    // 20 degC = 293.15 K, -5 degC = 268.15 K, 68 degF equals 20 degC (delta 0 K), and the hottest
    // reading is 300 K. Lists of absolute points must not fall back to the AST backend.
    let expected = "4\n68 degF (absolute)\n300 K (absolute)\n293.15 K (absolute)\n268.15 K (absolute)\n0 K\n-25 K\n4\nlab\n4\n5\n300 K (absolute)\n";
    let file = "temperature_point_lists.ostrin";
    let path = example_path(file);
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("hir-generated: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &path]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    for marker in ["List_TemperaturePoint", "OstrinTemperaturePoint"] {
        assert!(wasi_source.contains(marker), "WASI C omitted `{marker}`");
    }

    let exe = temp_artifact("temperature_point_lists.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native run failed");
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn temperature_point_list_elements_keep_affine_type_errors() {
    // Elements read from a list are still absolute points: points cannot be added together and a
    // linear interval cannot be stored where a point is expected.
    for (name, source, expected) in [
        (
            "temperature_point_list_add",
            "fn main() -> Void {\n\
             r = [temperature_point(20.0, \"degC\"), temperature_point(25.0, \"degC\")]\n\
             print(r[0] + r[1])\n\
             }\n",
            "adding two absolute points is undefined",
        ),
        (
            "temperature_point_list_push_interval",
            "fn main() -> Void {\n\
             mut r: List<TemperaturePoint> = []\n\
             r.push(20 K)\n\
             print(r.length())\n\
             }\n",
            "expects 'TemperaturePoint', got 'Quantity<Temperature>'",
        ),
    ] {
        let path = temp_source(name, source);
        let checked = run(&["--check", &path]);
        let _ = fs::remove_file(&path);
        assert!(!checked.status.success(), "{name} was accepted");
        assert!(
            stderr(&checked).contains(expected) || stdout(&checked).contains(expected),
            "{name}: {}{}",
            stdout(&checked),
            stderr(&checked)
        );
    }
}

#[test]
fn pendulum_calibration_rejects_invalid_inputs_with_typed_messages_and_backend_parity() {
    let work = std::env::temp_dir().join(format!("ostrin_pendulum_inputs_{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).expect("failed to create pendulum input directory");
    let source = example_path("viz_pendulum_calibration.ostrin");
    let staged_source = work.join("viz_pendulum_calibration.ostrin");
    fs::copy(&source, &staged_source).expect("failed to stage pendulum source");
    let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../experiments/pendulum-calibration.inputs.json");
    let fixture: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&fixture_path).expect("read pendulum fixture"))
            .expect("parse pendulum fixture");

    let exe = work.join(if cfg!(windows) {
        "pendulum-inputs.exe"
    } else {
        "pendulum-inputs"
    });
    let exe_text = exe.to_string_lossy().to_string();
    let native_compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .current_dir(&work)
        .args(["--compile", "--leak-check", "--out", &exe_text])
        .arg(&staged_source)
        .output()
        .expect("failed to compile pendulum workflow natively");
    if skip_if_no_c_compiler(&native_compile) {
        let _ = fs::remove_dir_all(&work);
        return;
    }
    assert!(
        native_compile.status.success(),
        "pendulum native compile failed: {}",
        String::from_utf8_lossy(&native_compile.stderr)
    );

    type Mutate = fn(&mut serde_json::Value);
    let cases: Vec<(&str, Option<&str>, Mutate, &str)> = vec![
        (
            "one_point",
            None,
            |j| {
                j["parameters"]["length_m"] = serde_json::json!([0.25]);
                j["parameters"]["period_s"] = serde_json::json!([1.0037]);
            },
            "input error: provide at least three paired length and period readings",
        ),
        (
            "two_points",
            None,
            |j| {
                j["parameters"]["length_m"] = serde_json::json!([0.25, 0.35]);
                j["parameters"]["period_s"] = serde_json::json!([1.0037, 1.186]);
            },
            "input error: provide at least three paired length and period readings",
        ),
        (
            "mismatched_lengths",
            None,
            |j| j["parameters"]["period_s"] = serde_json::json!([1.0037, 1.186, 1.3473, 1.4869]),
            "input error: provide at least three paired length and period readings",
        ),
        (
            "zero_length",
            None,
            |j| j["parameters"]["length_m"][2] = serde_json::json!(0.0),
            "input error: all lengths and periods must be finite and positive",
        ),
        (
            "negative_period",
            None,
            |j| j["parameters"]["period_s"][1] = serde_json::json!(-1.2),
            "input error: all lengths and periods must be finite and positive",
        ),
        (
            "identical_lengths",
            None,
            |j| j["parameters"]["length_m"] = serde_json::json!([0.5, 0.5, 0.5, 0.5, 0.5, 0.5]),
            "input error: at least two distinct lengths are required to fit the period-length relation",
        ),
        (
            "negative_uncertainty",
            None,
            |j| j["parameters"]["length_repeat_sigma_m"] = serde_json::json!(-0.1),
            "input error: standard uncertainties must be non-negative",
        ),
        (
            "correlation_out_of_range",
            None,
            |j| j["parameters"]["ruler_clock_zero_correlation"] = serde_json::json!(1.5),
            "input error: shared-source correlation must be between -1 and 1",
        ),
        (
            "missing_period_array",
            None,
            |j| {
                j["parameters"].as_object_mut().unwrap().remove("period_s");
            },
            "input error: period_s must be a numeric array",
        ),
        (
            "not_json",
            Some("{ not json"),
            |_| {},
            "input error: data.json is not valid JSON",
        ),
        (
            "empty_file",
            Some(""),
            |_| {},
            "input error: data.json is not valid JSON",
        ),
    ];

    for (name, raw, mutate, expected) in cases {
        let text = match raw {
            Some(raw) => raw.to_string(),
            None => {
                let mut input = fixture.clone();
                mutate(&mut input);
                serde_json::to_string_pretty(&input).expect("serialize pendulum variant")
            }
        };
        fs::write(work.join("data.json"), text).expect("write pendulum variant");
        let interpreted = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
            .current_dir(&work)
            .arg("--run")
            .arg(&staged_source)
            .output()
            .expect("failed to run pendulum variant in the interpreter");
        let native = Command::new(&exe)
            .current_dir(&work)
            .output()
            .expect("failed to run pendulum variant natively");
        let interpreted_out = String::from_utf8_lossy(&interpreted.stdout).replace("\r\n", "\n");
        let native_out = String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n");
        assert_eq!(
            interpreted_out,
            format!("{expected}\n"),
            "{name}: interpreter"
        );
        assert_eq!(native_out, interpreted_out, "{name}: native differs");
        assert!(
            String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
            "{name} leaked: {}",
            String::from_utf8_lossy(&native.stderr)
        );
    }

    // Zero standard uncertainty is a valid exact input, not an input error.
    let mut exact = fixture.clone();
    exact["parameters"]["length_repeat_sigma_m"] = serde_json::json!(0.0);
    fs::write(
        work.join("data.json"),
        serde_json::to_string_pretty(&exact).expect("serialize exact variant"),
    )
    .expect("write exact variant");
    let accepted = Command::new(&exe)
        .current_dir(&work)
        .output()
        .expect("failed to run exact-uncertainty variant natively");
    let accepted_out = String::from_utf8_lossy(&accepted.stdout).replace("\r\n", "\n");
    assert!(
        accepted_out.starts_with("workflow = dimensional pendulum calibration; synthetic data\n")
            && accepted_out.contains("\ng = "),
        "zero repeatability sigma should still produce a report: {accepted_out}"
    );
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn temperature_point_scale_arithmetic_is_exact_and_matches_across_backends() {
    // Same-scale shifts and differences stay in the point's own scale, so 20 degC + 0.3 K is
    // 20.3 degC, not a kelvin round trip (20.30000000000001). Conversions use fused multiply-add
    // in both backends; 98.6 degF is exactly 37 degC and 310.15 K, and 36.6 - 36.0 is the exact
    // binary difference of the two inputs.
    let source = fixture_path("temperature_point_rounding.ostrin.txt");
    let expected = "20.3 degC (absolute)\n68.54 degF (absolute)\n293.45 K (absolute)\n37 degC (absolute)\n310.15 K (absolute)\n-40 degF (absolute)\n0.6000000000000014 K\ntrue\ntrue\ntrue\n";

    let interpreted = run(&["--run", &source]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("temperature_point_rounding.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &source]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native run failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected,
        "native must match the interpreter bit for bit"
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn temperature_readings_propagate_interval_uncertainty_with_backend_parity() {
    // a = 20 degC + (0.3 +- 0.1) K. Converting to degF changes only the reference, so the
    // uncertainty stays the 0.1 K interval. Two readings from the same probe cancel their shared
    // source (u = 0); independent sources add in quadrature: sqrt(0.2^2 + 0.1^2).
    let expected = "20.3 degC (absolute)\n0.1\n68.54 degF (absolute)\n0.1\n0.8 K\n0\n0.8 K\n0.223606797749979\n";
    let path = example_path("temperature_readings.ostrin");
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &path]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    assert!(stdout(&wasi).contains("TemperatureReading"));

    let exe = temp_artifact("temperature_readings.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native run failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn temperature_readings_with_unknown_offsets_stay_unknown() {
    // An unknown offset keeps its nominal point but never reports a numeric uncertainty, and a
    // difference involving it is unknown rather than silently exact.
    let source = temp_source(
        "temperature_reading_unknown",
        "import std.measurements\n\
         fn main() -> Void {\n\
         ref = temperature_point(25.0, \"degC\")\n\
         known = measurements.from_quantity_source(0.5 K, 0.1 K, \"probe\", \"probe\").unwrap()\n\
         unknown = measurements.unknown_quantity(0.5 K, \"probe offline\").unwrap()\n\
         a = measurements.temperature_reading(ref, known)\n\
         b = measurements.temperature_reading(ref, unknown)\n\
         print(measurements.temperature_reading_point(b))\n\
         match measurements.temperature_reading_uncertainty(b) {\n\
         Ok(u) => print(u.value),\n\
         Err(message) => print(message),\n\
         }\n\
         diff = measurements.temperature_reading_difference(a, b).unwrap()\n\
         print(diff.known)\n\
         match measurements.quantity_uncertainty(diff) {\n\
         Ok(u) => print(u.value),\n\
         Err(message) => print(message),\n\
         }\n\
         }\n",
    );
    let expected = "25.5 degC (absolute)\nprobe offline\nfalse\nadd received a measurement with unknown uncertainty\n";
    let interpreted = run(&["--run", &source]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("temperature_reading_unknown.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &source]);
    let _ = fs::remove_file(&source);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn temperature_point_statistics_use_affine_means_with_backend_parity() {
    // Mean of 20 degC, 68 degF (= 20 degC), 300 K (= 26.85 degC) and -5 degC is 15.4625 degC:
    // points are averaged as reference + mean(offsets), never summed. Span is 26.85 - (-5) K.
    let expected = "300 K (absolute)\n-5 degC (absolute)\n15.462500000000006 degC (absolute)\n31.850000000000023 K\n288.61249999999995 K (absolute)\ntemperature list is empty\n";
    let path = example_path("temperature_statistics.ostrin");
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");

    let exe = temp_artifact("temperature_statistics.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native run failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_memory_detail_report_is_opt_in_and_does_not_change_the_default_line() {
    let path = format!(
        "{}/../benchmarks/measurement-source-identity.ostrin",
        env!("CARGO_MANIFEST_DIR")
    );
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let exe = temp_artifact("memory_detail.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );

    let plain = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let plain_err = String::from_utf8_lossy(&plain.stderr).to_string();
    assert!(
        plain_err.contains("ostrin memory: live_allocations=0"),
        "{plain_err}"
    );
    assert!(
        !plain_err.contains("memory-detail"),
        "default run must not print the detail line: {plain_err}"
    );

    let detailed = Command::new(&exe)
        .env("OSTRIN_MEM_DETAIL", "1")
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    let detailed_err = String::from_utf8_lossy(&detailed.stderr).to_string();
    let line = detailed_err
        .lines()
        .find(|line| line.starts_with("ostrin memory-detail: total_bytes="))
        .unwrap_or_else(|| panic!("missing detail line: {detailed_err}"));
    let bytes: u64 = line
        .trim_start_matches("ostrin memory-detail: total_bytes=")
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .expect("total_bytes is numeric");
    assert!(bytes > 0, "{line}");
    assert!(line.contains(" peak_rss_kb="), "{line}");
}

#[test]
fn std_numeric_adaptive_simpson_and_brent_match_interpreter_and_native() {
    // Closed-form checks (sin, sqrt, exp integrals; Wallis cubic; fixed point of cos) with the
    // error estimate and convergence flag, including the depth-limited case that must report
    // converged = false.
    assert_eq!(
        interpreter_and_native_agree("numeric_adaptive_brent.ostrin"),
        "sin: within 1e-9 = true, error estimate ok = true, converged = true, evaluations = 473\nsqrt: within 1e-9 = true, error estimate ok = true, converged = true, evaluations = 653\nexp reversed: within 1e-9 = true, error estimate ok = true, converged = true, evaluations = 129\nempty: within 1e-9 = true, error estimate ok = true, converged = true, evaluations = 0\nbad tolerance: adaptive_simpson needs a positive tolerance\ndepth limited: within 1e-9 = false, error estimate ok = false, converged = false, evaluations = 33\nnon-finite: adaptive_simpson integrand returned a non-finite value\nnan comparisons: false true false false\nwallis: within 1e-12 = true\nfixed point of cos: within 1e-12 = true\nsame sign: brent needs f(a) and f(b) with opposite signs\n"
    );
}

#[test]
fn std_symbolic_core_matches_interpreter_and_native_without_leaks() {
    // Canonical sums and products, exact rationals, assumption-gated division, derivatives of
    // polynomial, product, chain and logarithmic forms, substitution, evaluation and expansion.
    assert_eq!(
        interpreter_and_native_agree("symbolic_core.ostrin"),
        "2*x\n5/2*x\ntrue\nx^2\n0\nx^0\n1\nd(x^3)/dx = 3*x^2\nd(x*sin(x))/dx = sin(x) + x*cos(x)\nd(exp(2x))/dx = 2*exp(2*x)\nd(ln(x^2))/dx = 2*x^(-1)\nd(x^x)/dx = error: differentiating a power with a variable exponent needs a positive base\nd(x^p)/dx = p^p*(1 + ln(p))\nd(y)/dx = 0\n1 + x + 3*x^2\n15\n15\nerror: no value for symbol x\nx^2 + y^2 + 2*x*y\n"
    );
    let path = example_path("symbolic_core.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_core_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_symbolic_validation_agrees_with_independent_oracles_in_both_backends() {
    // 28 derivative checks against central differences, expansion and substitution against direct
    // evaluation, H20 and H60 against their exact values, exact arithmetic beyond 64 bits, assumption-gated rules and the
    // typed failure cases.
    let output = interpreter_and_native_agree("symbolic_validation.ostrin");
    assert_eq!(
        output,
        "derivative checks: 28, failures: 0\nd(q^q) at 2: true\nexpansion and substitution agree: 8 of 8\ncommutative sum: true\ncommutative product: true\ndistributive law: true\nx - x: 0\nx * x: x^2\nH20 = 55835135/15519504\nH20 exact: true\nstatus of a healthy store: []\n2^62 * 4 = 18446744073709551616\n2^200 = 1606938044258990275541962092341162602522202993782792835301376\nH60 = 15117092380124150817026911/3230237388259077233637600\nd(huge * x^3)/dx = 370370367037037036703703703670*x^2\nhuge as float: 123456789012345680000000000000\n1/huge * huge = 1\nstatus after big arithmetic: []\nstatus after division by zero: division by zero\ndiff on a failed store: error: division by zero\nx / x with real x: x^0\nq / q with positive q: 1\nexp(ln(x)) with real x: exp(ln(x))\nexp(ln(q)) with positive q: q\nln(exp(x)): x\n(x^2)^(1/2) with real x: (x^2)^(1/2)\n(q^2)^(1/2) with positive q: q\nd(x^x)/dx: error: differentiating a power with a variable exponent needs a positive base\nd(tan(x))/dx: error: no derivative rule for function tan\ndiff by a number: error: diff needs a symbol to differentiate by\nmissing value: error: no value for symbol x\nln(-1): error: ln of a non-positive number\n"
    );
    let path = example_path("symbolic_validation.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    let symbolic_source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: <ostrin-std>/symbolic.ostrin "))
        .unwrap_or_else(|| panic!("missing std.symbolic source report: {report_text}"));
    assert!(
        // The IR count grows with the module (157 after the composition of conditional steps was added; 162 after the
        // multivariate expression conversions, expression_term_lines and expression_of_term_lines, were added; 163 after
        // the repeated-name check and the negative-exponent refusal; 164 after rat_quotient, the promoting division the
        // closed forms and the cancellation rule use); the guarded property is that no node falls back to the slower HIR
        // or AST lowering.
        symbolic_source.contains("ir=164")
            && symbolic_source.contains("hir=0")
            && symbolic_source.contains("ast=0"),
        "symbolic lowering regressed: {symbolic_source}"
    );
}

#[test]
fn std_mpolynomial_identities_and_refusals_match_in_both_backends() {
    // Distributivity, commutativity, the product rule, evaluation as a homomorphism, merging and zero-dropping, exact
    // fractions, degrees, and agreement with std.symbolic's derivative and expression round trip, plus refusals.
    let output = interpreter_and_native_agree("mpolynomial_core.ostrin");
    assert_eq!(
        output,
        "p = 2*x^2*y - 3*y + 1/2\n(p q)(2,-1,3) = -45/2 (p = -9/2, q = 5)\ndifferent variables: the polynomials are over different variables\nwrong arity: a term has 2 exponents for 3 variables\nbad exponent: refused\nsin(x): not a polynomial in these variables: sin(x)\nnegative exponent: refused\nrepeated variable: the variable x is repeated\nindex outside the variables: refused\nexponent above the limit: refused\nall multivariate checks passed\n"
    );
    let path = example_path("mpolynomial_core.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    let source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: examples/mpolynomial_core.ostrin "))
        .unwrap_or_else(|| panic!("missing mpolynomial source report: {report_text}"));
    assert!(
        source.contains("hir=0") && source.contains("ast=0"),
        "mpolynomial lowering fell back to HIR or AST: {source}"
    );
}

#[test]
fn mpolynomial_oracle_cases_match_the_independent_bigint_oracle_in_both_backends() {
    // 58 interchange cases (9 of them refusals) generated by scripts/mpolynomial-oracle.mjs, whose expected lines come from
    // a separate BigInt implementation of rationals and polynomials. Any difference is a failure, not a snapshot update.
    let output = interpreter_and_native_agree("mpolynomial_oracle.ostrin");
    let expected_path = format!(
        "{}/../tests/oracle/mpolynomial-expected.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    let expected = std::fs::read_to_string(&expected_path)
        .unwrap_or_else(|error| panic!("cannot read {expected_path}: {error}"));
    assert_eq!(output, expected.replace("\r\n", "\n"));
}

#[test]
fn mpolynomial_division_hand_cases_and_refusals_match_in_both_backends() {
    // Exact division, several divisors (hand computed), rational coefficients, the zero polynomial, a univariate
    // cross-check against std.polynomial.poly_divmod, the identity and remainder property, and refusals.
    let output = interpreter_and_native_agree("mpolynomial_division.ostrin");
    assert_eq!(
        output,
        "no divisors: give at least one divisor\nzero divisor: a divisor is the zero polynomial\ndifferent variables: the divisors and the polynomial are over different variables\nall division checks passed\n"
    );
}

#[test]
fn mpolynomial_division_cases_match_the_independent_bigint_oracle_in_both_backends() {
    // 42 division cases (4 refusals) generated by scripts/mpolynomial-oracle.mjs, compared exactly with its expected lines.
    let output = interpreter_and_native_agree("mpolynomial_division_oracle.ostrin");
    let expected_path = format!(
        "{}/../tests/oracle/mpolynomial-division-expected.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    let expected = std::fs::read_to_string(&expected_path)
        .unwrap_or_else(|error| panic!("cannot read {expected_path}: {error}"));
    assert_eq!(output, expected.replace("\r\n", "\n"));
}

#[test]
fn rational_hand_cases_keep_excluded_points_in_both_backends() {
    // (x^2 - 1)/(x - 1) reduces to x + 1, and x = 1 stays excluded through sums, products, quotients, derivatives and
    // compositions; hand-computed values; refusals with the requirement named.
    let output = interpreter_and_native_agree("rational_core.ostrin");
    assert_eq!(
        output,
        "division by zero: division by the zero function\nzero denominator: the denominator is the zero polynomial\nexcluded point: undefined at 1: the requirement [-1, 1] != 0 fails there\nall rational checks passed\n"
    );
}

#[test]
fn rational_cases_match_the_independent_oracle_in_both_backends() {
    // 528 points of 66 generated cases (92 undefined), from un-reduced formulas computed by scripts/rational-oracle.mjs.
    let output = interpreter_and_native_agree("rational_oracle.ostrin");
    let expected_path = format!(
        "{}/../tests/oracle/rational-expected.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    let expected = std::fs::read_to_string(&expected_path)
        .unwrap_or_else(|error| panic!("cannot read {expected_path}: {error}"));
    assert_eq!(output, expected.replace("\r\n", "\n"));
}

#[test]
fn rational_equation_cases_hold_in_both_backends() {
    // (x^2 - 1)/(x - 1) = 3 keeps x = 2 and lists x = 1 as an excluded point; = 2 is rejected; x^2 - 2 has two exact
    // irrational roots; repeated roots keep their multiplicity; identities and contradictions are complete answers; a
    // cubic residue is partial, never "no solution".
    let output = interpreter_and_native_agree("rational_equations.ostrin");
    assert_eq!(output, "(x^2 - 1)/(x - 1) = 2: no_solution; excluded: x = 1: excluded, the requirement [-1, 1] != 0 vanishes there\nx^2 - 2 = 0: 0 + 1/2*sqrt(8) | 0 - 1/2*sqrt(8) (exact (no approximate values are produced))\n(x^2 - 1)/(x - 1) = x + 1: identity on the domain [-1, 1] != 0 ; [1] != 0\nx^3 - 2 = 0: partial; pending: a factor of degree 3 without rational roots is not solved by this method\nall rational equation checks passed\n");
}

#[test]
fn rational_equation_cases_match_the_independent_oracle_in_both_backends() {
    // 60 equations (fixed and seeded) from scripts/rational-equations-oracle.mjs, computed from the un-reduced formulas.
    let output = interpreter_and_native_agree("rational_equations_oracle.ostrin");
    let expected_path = format!(
        "{}/../tests/oracle/rational-equations-expected.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    let expected = std::fs::read_to_string(&expected_path)
        .unwrap_or_else(|error| panic!("cannot read {expected_path}: {error}"));
    assert_eq!(output, expected.replace("\r\n", "\n"));
}

#[test]
fn loop_frame_semantics_agree_in_both_backends() {
    // Closures created in loops (per-iteration capture, survivors), outer rebinding, nested loops, break and continue,
    // early return from a loop, recursion, mutation through a record, and shadowing. Each value was checked by hand.
    let output = interpreter_and_native_agree("loop_semantics.ostrin");
    assert_eq!(
        output,
        "capture per iteration: 33\nsurvivors: 10 11 12\nouter after loop: 9\nnested sum: 99\ncontinue sum: 25 break at: 5\nfirst above 50: 8\nfib sum: 88\nrecord count: 10\nshadow untouched: 7\ndone\n"
    );
}

#[test]
fn loop_closure_mutation_pins_the_interpreter_semantics() {
    // A closure that assigns to an outer name, called in a loop: the interpreter rebinds the outer name (6).
    let output = stdout(&run(&[
        "--run",
        &fixture_path("loop_closure_mutation.ostrin"),
    ]));
    assert_eq!(output, "closure mutation: 6\n");
}

#[test]
fn loop_closure_mutation_agrees_on_native_backend() {
    // The native path compiles and runs the binary: a closure that assigns an outer `mut` must rebind it (6).
    let path = fixture_path("loop_closure_mutation.ostrin");
    let exe = temp_artifact("loop_closure_mutation.exe");
    let compile = run(&["--compile", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native binary failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "closure mutation: 6\n"
    );
}

#[test]
fn captured_mutable_bindings_share_storage_with_closures_in_both_backends() {
    // design 02 §4: a closure that captures a `mut` binding reads and reassigns that same binding.
    // The expected values are worked out by hand from the program; the interpreter and the native backend must agree.
    let expected = "A read after outer write: 5\nB closure writes: 2\nC mixed writes: 23\ncall through cell: 40\ndirect call: 20\nlog: 12\n";
    let interpreted = stdout(&run(&["--run", &fixture_path("capture_cells.ostrin")]));
    assert_eq!(interpreted.replace("\r\n", "\n"), expected, "interpreter");
    let exe = temp_artifact("capture_cells.exe");
    let compile = run(&[
        "--compile",
        "--leak-check",
        "--out",
        &exe,
        &fixture_path("capture_cells.ostrin"),
    ]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native binary failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected,
        "native"
    );
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "captured cells must not leak: {}",
        stderr(&native)
    );
}

#[test]
fn loop_body_shadow_is_pinned_on_the_interpreter() {
    // A body `mut` that shadows an outer `mut` is a new binding: the outer value stays 7.
    let output = stdout(&run(&["--run", &fixture_path("loop_body_shadow.ostrin")]));
    assert_eq!(
        output.replace("\r\n", "\n"),
        "shadow reads: 21 outer q: 7\n"
    );
}

#[test]
fn loop_body_shadow_agrees_on_native_backend() {
    let path = fixture_path("loop_body_shadow.ostrin");
    let exe = temp_artifact("loop_body_shadow.exe");
    let compile = run(&["--compile", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        "shadow reads: 21 outer q: 7\n"
    );
}

#[test]
fn shadowing_scopes_agree_in_every_backend_path() {
    // Blocks, nested loops, branches, functions with return inside a loop, break/continue. Expected values are by hand.
    // The default native path is IR; the HIR and AST fallbacks are forced by their environment switches, so the three
    // native paths and the interpreter are checked against the same output.
    let expected = "block shadow: 1\nearly: 6 10\nassign outer: 4\nnested: 22 k: 100\nbranch assign: 9\nbranch shadow: 6\nbc outer: 0\n";
    let path = fixture_path("shadowing_scopes.ostrin");
    let interpreted = stdout(&run(&["--run", &path]));
    assert_eq!(interpreted.replace("\r\n", "\n"), expected, "interpreter");
    let variants: [(&str, &[(&str, &str)]); 3] = [
        ("ir", &[]),
        ("hir", &[("OSTRIN_NO_IR_CODEGEN", "1")]),
        (
            "ast",
            &[
                ("OSTRIN_NO_IR_CODEGEN", "1"),
                ("OSTRIN_NO_HIR_CODEGEN", "1"),
            ],
        ),
    ];
    for (label, env) in variants {
        let exe = temp_artifact(&format!("shadowing_scopes_{label}.exe"));
        let mut compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"));
        compile.args(["--compile", "--out", &exe, &path]);
        for (key, value) in env {
            compile.env(key, value);
        }
        let compile = compile.output().expect("run ostrinc");
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(
            compile.status.success(),
            "{label} compile failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe).output().expect("run native binary");
        let _ = fs::remove_file(&exe);
        assert!(native.status.success(), "{label} binary failed");
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected,
            "{label} native path"
        );
    }
}

#[test]
fn shadowing_nested_control_flow_agrees_in_every_backend_path() {
    // A branch, a loop or a match nested inside a scope that shadows a variable must update the shadow and leave the outer
    // variable alone. The IR route used to resolve a name to the outermost binding when it joined branches and loops, so
    // the updates of the shadow were lost (it printed 1 where 20 was expected). The fixture has one line per construct;
    // every value is worked out by hand. The interpreter and the IR, HIR and AST native paths must all print them.
    let expected = "shadow after inner if: 20\n\
                    outer after: 1\n\
                    if else in shadow: 15 17\n\
                    level 3: 200\n\
                    level 2: 10\n\
                    level 1: 1\n\
                    while in shadow: 6\n\
                    while outer: 100\n\
                    for in shadow: 6\n\
                    for outer: 1\n\
                    break with shadow: 3\n\
                    continue with shadow: 34\n\
                    arm shadow: 6\n\
                    match outer: 1\n\
                    match outer none: 9\n\
                    else shadow: 31\n\
                    else outer: 1\n";
    let path = fixture_path("shadowing_nested_control_flow.ostrin");
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        expected,
        "interpreter"
    );
    let variants: [(&str, &[(&str, &str)]); 3] = [
        ("ir", &[]),
        ("hir", &[("OSTRIN_NO_IR_CODEGEN", "1")]),
        (
            "ast",
            &[
                ("OSTRIN_NO_IR_CODEGEN", "1"),
                ("OSTRIN_NO_HIR_CODEGEN", "1"),
            ],
        ),
    ];
    for (label, env) in variants {
        let exe = temp_artifact(&format!("shadowing_nested_{label}.exe"));
        let mut compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"));
        compile.args(["--compile", "--out", &exe, &path]);
        for (key, value) in env {
            compile.env(key, value);
        }
        let compile = compile.output().expect("run ostrinc");
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(
            compile.status.success(),
            "{label} compile failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe).output().expect("run native binary");
        let _ = fs::remove_file(&exe);
        assert!(native.status.success(), "{label} binary failed");
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            expected,
            "{label} native path"
        );
    }
}

#[test]
fn rational_roots_excluded_by_a_denominator_are_listed_exactly_and_are_not_solutions() {
    // R1 = (x-3)(x^2-2)/(x^2-2), R2 = 0. The solution 3 is valid; +-sqrt(2) vanish the original denominator x^2-2 and are
    // excluded, written exactly as +-1/2*sqrt(8) (the same text as a solution).
    let output = stdout(&run(&[
        "--run",
        &fixture_path("rational_root_domain.ostrin"),
    ]));
    assert_eq!(
        output.replace("\r\n", "\n"),
        "status: solved\nsolutions: 3\nkinds: rational\nexcluded: x = 0 + 1/2*sqrt(8): excluded, the requirement [-2, 0, 1] != 0 vanishes there | x = 0 - 1/2*sqrt(8): excluded, the requirement [-2, 0, 1] != 0 vanishes there\n"
    );
}

#[test]
fn rational_solver_states_when_the_excluded_list_is_not_exhaustive() {
    // A requirement of degree three: +-sqrt(2) do not vanish x^3 - 2, so they are solutions; the excluded list is not
    // claimed exhaustive, and the completeness field says so.
    let output = stdout(&run(&[
        "--run",
        &fixture_path("rational_root_domain_cubic.ostrin"),
    ]));
    let output = output.replace("\r\n", "\n");
    assert!(
        output.contains("solutions: 3 | 0 + 1/2*sqrt(8) | 0 - 1/2*sqrt(8)\n"),
        "{output}"
    );
    assert!(output.contains("excluded: \n"), "{output}");
    assert!(
        output.contains("the excluded list is not exhaustive"),
        "completeness must say the excluded list is not exhaustive: {output}"
    );
}

#[test]
fn captured_loop_frame_reuse_agrees_in_both_backends() {
    // Frame reuse (interpreter): a body must see a fresh frame each iteration, including a large body and break/continue.
    let expected = "big frame: 88\nbreak continue total: 22\n";
    let path = fixture_path("loop_frame_reuse.ostrin");
    let interpreted = stdout(&run(&["--run", &path]));
    assert_eq!(interpreted.replace("\r\n", "\n"), expected, "interpreter");
    let exe = temp_artifact("loop_frame_reuse.exe");
    let compile = run(&["--compile", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native binary failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected,
        "native"
    );
}

#[test]
fn captured_mutable_binding_shadowed_in_the_same_function_agrees_natively() {
    // The name `w` is declared twice; the closure captures the inner declaration only. Capture is per declaration,
    // so the native backend agrees with the interpreter.
    let path = fixture_path("capture_cells_shadowed.ostrin");
    let expected = "shadow result: 101 outer: 4\n";
    let interpreted = stdout(&run(&["--run", &path]));
    assert_eq!(interpreted.replace("\r\n", "\n"), expected, "interpreter");
    let exe = temp_artifact("capture_cells_shadowed.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native binary failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected,
        "native"
    );
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "leak: {}",
        stderr(&native)
    );
}

#[test]
fn captured_mutable_bindings_across_scopes_agree_in_both_backends() {
    // Independent closures, closures sharing a binding, a captured name shadowed in a loop, nested captures, and a
    // closure that outlives the function that created it. Expected values are by hand.
    let expected = "c1 3 c2 1\nshared 9\nshadow total 23 outer 5\nnested 22\n";
    let path = fixture_path("capture_scopes.ostrin");
    let interpreted = stdout(&run(&["--run", &path]));
    assert_eq!(interpreted.replace("\r\n", "\n"), expected, "interpreter");
    let exe = temp_artifact("capture_scopes.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success(), "native binary failed");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected,
        "native"
    );
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "leak: {}",
        stderr(&native)
    );
}

#[test]
fn captured_lambda_env_leak_on_ast_path() {
    // A closure created inside another closure's body is released by the AST codegen (see docs/loop-frames.md).
    let path = fixture_path("lambda_env_leak.ostrin");
    let exe = temp_artifact("lambda_env_leak.exe");
    let compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args(["--compile", "--leak-check", "--out", &exe, &path])
        .env("OSTRIN_NO_IR_CODEGEN", "1")
        .env("OSTRIN_NO_HIR_CODEGEN", "1")
        .output()
        .expect("run ostrinc");
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).output().expect("run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "leak: {}",
        stderr(&native)
    );
}

#[test]
fn ownership_fixtures_agree_on_every_codegen_route_and_leave_no_allocation() {
    // The ownership programs under tests/fixtures/ownership. Each one runs on the IR, HIR and AST native routes: every route
    // must print what the interpreter prints and must end with no live allocation (--leak-check). Sanitizers are not part of
    // this test; scripts/native-sanitize.mjs runs them under WSL gcc with AddressSanitizer and UndefinedBehaviorSanitizer.
    const PROGRAMS: &[&str] = &[
        "own_immutable_capture.ostrin",
        "own_mutable_capture.ostrin",
        "own_nested_closure.ostrin",
        "own_return_survive.ostrin",
        "own_early_return_error.ostrin",
        "own_recursion.ostrin",
        "own_collections_reassign.ostrin",
        "own_c_keyword_names.ostrin",
        "capture_declarations.ostrin",
        "function_value_capture.ostrin",
        "native_round_regressions.ostrin",
        "residual/r10_field_array_receiver.ostrin",
        "residual/r11_field_into_list.ostrin",
        "residual/r12_field_through_function.ostrin",
        "residual/r13_payload_kept_after_unwrap.ostrin",
        "residual/r14_reassign_from_own_field.ostrin",
        "residual/r15_option_field.ostrin",
        "residual/r16_is_ok_on_fresh_result.ostrin",
        "residual/r17_index_then_field.ostrin",
        "residual/r1_temp_field.ostrin",
        "residual/r2_temp_field_method.ostrin",
        "residual/r3_chained_fields.ostrin",
        "residual/r4_result_unwrap_field.ostrin",
        "residual/r5_stored_then_field.ostrin",
        "residual/r6_field_used_twice.ostrin",
        "residual/r7_field_outlives_temp.ostrin",
        "residual/r8_solve_chain.ostrin",
        "residual/r9_fresh_array_receiver.ostrin",
        "residual/r18_closure_captures_temp_field.ostrin",
        "residual/r19_early_return_temp_field.ostrin",
        "residual/r20_loop_temp_field_break.ostrin",
        "residual/r21_fresh_result_option_methods.ostrin",
    ];
    let routes: [(&str, &[(&str, &str)]); 3] = [
        ("ir", &[]),
        ("hir", &[("OSTRIN_NO_IR_CODEGEN", "1")]),
        (
            "ast",
            &[
                ("OSTRIN_NO_IR_CODEGEN", "1"),
                ("OSTRIN_NO_HIR_CODEGEN", "1"),
            ],
        ),
    ];
    for program in PROGRAMS {
        let path = fixture_path(&format!("ownership/{program}"));
        let interpreted = run(&["--run", &path]);
        assert!(
            interpreted.status.success(),
            "interpreter failed on {program}: {}",
            stderr(&interpreted)
        );
        let expected = stdout(&interpreted);
        for (route, env) in routes {
            let exe = temp_artifact(&format!("{route}_{}.exe", program.replace('/', "_")));
            let mut command = Command::new(env!("CARGO_BIN_EXE_ostrinc"));
            command.args(["--compile", "--leak-check", "--out", &exe, &path]);
            for (key, value) in env.iter().copied() {
                command.env(key, value);
            }
            let compile = command.output().expect("run ostrinc");
            if skip_if_no_c_compiler(&compile) {
                return;
            }
            assert!(
                compile.status.success(),
                "{program} on the {route} route: compile failed: {}",
                stderr(&compile)
            );
            let native = Command::new(&exe).output().expect("run native binary");
            let _ = fs::remove_file(&exe);
            assert_eq!(
                stdout(&native).replace("\r\n", "\n"),
                expected.replace("\r\n", "\n"),
                "{program} on the {route} route: native output differs from the interpreter"
            );
            assert!(
                stderr(&native).contains("live_allocations=0"),
                "{program} on the {route} route leaks: {}",
                stderr(&native)
            );
        }
    }
}

#[test]
fn existing_closure_fixtures_agree_on_every_codegen_route_and_leave_no_allocation() {
    // The closure, capture and task fixtures that predate the ownership suite. Same contract as the ownership test: every
    // IR, HIR and AST route prints what the interpreter prints and ends with no live allocation. A task that captures a
    // `dyn Trait` value was the case that failed to compile on the HIR and AST routes before the task environment used the
    // typed release helpers.
    const PROGRAMS: &[&str] = &[
        "capture_cells.ostrin",
        "capture_cells_shadowed.ostrin",
        "capture_scopes.ostrin",
        "lambda_env_leak.ostrin",
        "loop_closure_mutation.ostrin",
        "loop_frame_reuse.ostrin",
        "managed_enum_closure_capture.ostrin",
        "managed_enum_task_capture.ostrin",
        "managed_enum_task_cancel.ostrin",
        "native_dyn_trait_task_capture.ostrin",
        "native_dyn_trait_task_cancel.ostrin",
    ];
    let routes: [(&str, &[(&str, &str)]); 3] = [
        ("ir", &[]),
        ("hir", &[("OSTRIN_NO_IR_CODEGEN", "1")]),
        (
            "ast",
            &[
                ("OSTRIN_NO_IR_CODEGEN", "1"),
                ("OSTRIN_NO_HIR_CODEGEN", "1"),
            ],
        ),
    ];
    for program in PROGRAMS {
        let path = fixture_path(program);
        let interpreted = run(&["--run", &path]);
        assert!(
            interpreted.status.success(),
            "interpreter failed on {program}: {}",
            stderr(&interpreted)
        );
        let expected = stdout(&interpreted);
        for (route, env) in routes {
            let exe = temp_artifact(&format!("existing_{route}_{program}.exe"));
            let mut command = Command::new(env!("CARGO_BIN_EXE_ostrinc"));
            command.args(["--compile", "--leak-check", "--out", &exe, &path]);
            for (key, value) in env.iter().copied() {
                command.env(key, value);
            }
            let compile = command.output().expect("run ostrinc");
            if skip_if_no_c_compiler(&compile) {
                return;
            }
            assert!(
                compile.status.success(),
                "{program} on the {route} route: compile failed: {}",
                stderr(&compile)
            );
            let native = Command::new(&exe).output().expect("run native binary");
            let _ = fs::remove_file(&exe);
            assert_eq!(
                stdout(&native).replace("\r\n", "\n"),
                expected.replace("\r\n", "\n"),
                "{program} on the {route} route: native output differs from the interpreter"
            );
            assert!(
                stderr(&native).contains("live_allocations=0"),
                "{program} on the {route} route leaks: {}",
                stderr(&native)
            );
        }
    }
}

/// One expected token of an oracle line: exact text, `value|tolerance`, `<=bound`, or `text|alternative`.
fn oracle_token_matches(expected: &str, actual: &str) -> bool {
    if let Some(bound) = expected.strip_prefix("<=") {
        return match (actual.parse::<f64>(), bound.parse::<f64>()) {
            (Ok(x), Ok(b)) => x <= b,
            _ => false,
        };
    }
    if let Some((left, right)) = expected.split_once('|') {
        if let (Ok(value), Ok(tolerance)) = (left.parse::<f64>(), right.parse::<f64>()) {
            return match actual.parse::<f64>() {
                Ok(x) => (x - value).abs() <= tolerance,
                Err(_) => false,
            };
        }
        return actual == left || actual == right;
    }
    expected == actual
}

#[test]
fn linalg_oracle_agrees_in_both_backends_and_leaves_no_allocation() {
    // examples/linalg_oracle.ostrin is generated by scripts/linalg-oracle.mjs from exact rational arithmetic. Every
    // route must match every expected line (tokens as documented in the generator), and must end with no live allocation.
    let program = example_path("linalg_oracle.ostrin");
    let expected = fs::read_to_string(format!(
        "{}/../tests/oracle/linalg-expected.txt",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("read linalg-expected.txt");
    let expected_lines: Vec<&str> = expected.lines().collect();
    let interpreted = run(&["--run", &program]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let interp_out = stdout(&interpreted);
    let routes: [(&str, &[(&str, &str)]); 3] = [
        ("ir", &[]),
        ("hir", &[("OSTRIN_NO_IR_CODEGEN", "1")]),
        (
            "ast",
            &[
                ("OSTRIN_NO_IR_CODEGEN", "1"),
                ("OSTRIN_NO_HIR_CODEGEN", "1"),
            ],
        ),
    ];
    for (route, env) in routes {
        let exe = temp_artifact(&format!("linalg_oracle_{route}.exe"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_ostrinc"));
        command.args(["--compile", "--leak-check", "--out", &exe, &program]);
        for (key, value) in env.iter().copied() {
            command.env(key, value);
        }
        let compile = command.output().expect("run ostrinc");
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(
            compile.status.success(),
            "{route}: compile failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe).output().expect("run native binary");
        let _ = fs::remove_file(&exe);
        let out = stdout(&native).replace("\r\n", "\n");
        // Both backends must produce the same double for every printed number. The text may differ: the interpreter prints
        // the shortest round-tripping decimal, and the native formatter sometimes prints one more digit for the same double.
        let interp_lines: Vec<&str> = interp_out.lines().collect();
        let native_lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            native_lines.len(),
            interp_lines.len(),
            "{route}: line count differs from the interpreter"
        );
        for (index, (n, i)) in native_lines.iter().zip(&interp_lines).enumerate() {
            let nt: Vec<&str> = n.split(' ').collect();
            let it: Vec<&str> = i.split(' ').collect();
            assert_eq!(
                nt.len(),
                it.len(),
                "{route}, line {index}: token count differs from the interpreter"
            );
            for (a, b) in nt.iter().zip(&it) {
                let same = a == b
                    || matches!((a.parse::<f64>(), b.parse::<f64>()), (Ok(x), Ok(y)) if x.to_bits() == y.to_bits());
                assert!(
                    same,
                    "{route}, line {index}: {a:?} and {b:?} are different values"
                );
            }
        }
        assert!(
            stderr(&native).contains("live_allocations=0"),
            "{route} leaks: {}",
            stderr(&native)
        );
        let actual_lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            actual_lines.len(),
            expected_lines.len(),
            "{route}: line count"
        );
        for (index, (line, want)) in actual_lines.iter().zip(&expected_lines).enumerate() {
            let got: Vec<&str> = line.split(' ').collect();
            let wanted: Vec<&str> = want.split(' ').collect();
            assert_eq!(
                got.len(),
                wanted.len(),
                "{route}, line {index}: token count\n  got:  {line}\n  want: {want}"
            );
            for (g, w) in got.iter().zip(&wanted) {
                assert!(oracle_token_matches(w, g), "{route}, line {index}: token {g:?} does not match {w:?}\n  got:  {line}\n  want: {want}");
            }
        }
    }
}

#[test]
fn linalg_properties_agree_in_both_backends_and_leave_no_allocation() {
    // examples/linalg_properties.ostrin is generated by scripts/linalg-properties.mjs. Each check prints a number or a
    // status; the expected lines carry the reference value and its rounding bound (see the generator). Every route must
    // match every line, print the same doubles as the interpreter, and end with no live allocation.
    let program = example_path("linalg_properties.ostrin");
    let expected = fs::read_to_string(format!(
        "{}/../tests/oracle/linalg-properties-expected.txt",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("read linalg-properties-expected.txt");
    let expected_lines: Vec<&str> = expected.lines().collect();
    let interpreted = run(&["--run", &program]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let interp_out = stdout(&interpreted);
    let routes: [(&str, &[(&str, &str)]); 3] = [
        ("ir", &[]),
        ("hir", &[("OSTRIN_NO_IR_CODEGEN", "1")]),
        (
            "ast",
            &[
                ("OSTRIN_NO_IR_CODEGEN", "1"),
                ("OSTRIN_NO_HIR_CODEGEN", "1"),
            ],
        ),
    ];
    for (route, env) in routes {
        let exe = temp_artifact(&format!("linalg_properties_{route}.exe"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_ostrinc"));
        command.args(["--compile", "--leak-check", "--out", &exe, &program]);
        for (key, value) in env.iter().copied() {
            command.env(key, value);
        }
        let compile = command.output().expect("run ostrinc");
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(
            compile.status.success(),
            "{route}: compile failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe).output().expect("run native binary");
        let _ = fs::remove_file(&exe);
        let out = stdout(&native).replace("\r\n", "\n");
        let interp_lines: Vec<&str> = interp_out.lines().collect();
        let native_lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            native_lines.len(),
            interp_lines.len(),
            "{route}: line count differs from the interpreter"
        );
        for (index, (n, i)) in native_lines.iter().zip(&interp_lines).enumerate() {
            let nt: Vec<&str> = n.split(' ').collect();
            let it: Vec<&str> = i.split(' ').collect();
            assert_eq!(
                nt.len(),
                it.len(),
                "{route}, line {index}: token count differs from the interpreter"
            );
            for (a, b) in nt.iter().zip(&it) {
                let same = a == b
                    || matches!((a.parse::<f64>(), b.parse::<f64>()), (Ok(x), Ok(y)) if x.to_bits() == y.to_bits());
                assert!(
                    same,
                    "{route}, line {index}: {a:?} and {b:?} are different values"
                );
            }
        }
        assert!(
            stderr(&native).contains("live_allocations=0"),
            "{route} leaks: {}",
            stderr(&native)
        );
        assert_eq!(
            native_lines.len(),
            expected_lines.len(),
            "{route}: line count"
        );
        for (index, (line, want)) in native_lines.iter().zip(&expected_lines).enumerate() {
            let got: Vec<&str> = line.split(' ').collect();
            let wanted: Vec<&str> = want.split(' ').collect();
            assert_eq!(
                got.len(),
                wanted.len(),
                "{route}, line {index}: token count\n  got:  {line}\n  want: {want}"
            );
            for (g, w) in got.iter().zip(&wanted) {
                assert!(oracle_token_matches(w, g), "{route}, line {index}: token {g:?} does not match {w:?}\n  got:  {line}\n  want: {want}");
            }
        }
    }
}

#[test]
fn linalg_regression_example_recovers_the_exact_quadratic_on_both_backends() {
    // Normal equations of an exact quadratic fit, solved by std.linalg.solve_checked. The expected coefficients are 1, 2, 0.5.
    let output = interpreter_and_native_agree("linalg_regression.ostrin");
    assert_eq!(
        output.replace("\r\n", "\n"),
        "c0 1\nc1 2\nc2 0.5\nstatus ok\nresidual below 1e-9: true\n"
    );
}

// Runs a command and fails the test, instead of hanging the suite, when it does not finish within `seconds`.
fn output_within(command: &mut Command, seconds: u64, what: &str) -> Output {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("could not start {what}: {error}"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    loop {
        match child.try_wait().expect("poll the child process") {
            Some(_) => return child.wait_with_output().expect("collect the child output"),
            None if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{what} did not finish within {seconds} s: it is running forever");
            }
            None => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
}

#[test]
fn solve_checked_terminates_on_subnormal_and_extreme_entries_on_both_backends() {
    // Equilibration scales each row and column by a power of two. For an entry in the subnormal range that factor lies
    // beyond the largest double, and the scaling loop used to run forever on an infinite factor. Every system in the
    // fixture has the exact solution 1, from 5e-324 up to 1e308.
    let path = fixture_path("linalg_subnormal.ostrin");
    let expected = "subnormal-1e-310 x 1 status ok\n\
                    subnormal-1e-320 x 1 status ok\n\
                    smallest-subnormal x 1 status ok\n\
                    near-largest x 1 status ok\n\
                    mixed-diagonal x 1 1 status ok\n\
                    overflow-in-substitution error solve_checked: the solution is not finite: a value overflowed while solving\n\
                    overflow-in-residual error solve_checked: the residual is not finite: a value overflowed while checking the solution\n\
                    residual-inf overflow error residual_inf: a value overflowed while computing the residual\n\
                    residual-inf control 1\n\
                    frobenius-large ok\n\
                    frobenius-small ok\n\
                    frobenius-zero ok\n\
                    frobenius-nan nan\n\
                    norm1-nan nan\n\
                    norm-inf-nan nan\n\
                    vector-norm-inf-nan nan\n";
    let interpreted = output_within(
        Command::new(env!("CARGO_BIN_EXE_ostrinc")).args(["--run", &path]),
        120,
        "the interpreter on linalg_subnormal.ostrin",
    );
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("linalg_subnormal.exe");
    let compile = run(&["--compile", "--out", &exe, &path]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(
        compile.status.success(),
        "native compile failed: {}",
        stderr(&compile)
    );
    let native = output_within(
        &mut Command::new(&exe),
        120,
        "the native linalg_subnormal binary",
    );
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn untyped_closure_parameter_is_refused_by_the_native_backend_with_a_diagnostic() {
    // The interpreter runs this program, but the native backend cannot infer the type of the untyped parameter `f`. It must
    // refuse with a diagnostic that names the limitation; it must never emit code for the call.
    let path = fixture_path("ownership/untyped_closure_parameter.ostrin");
    let exe = temp_artifact("untyped_closure_parameter.exe");
    let compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args(["--compile", "--out", &exe, &path])
        .output()
        .expect("run ostrinc");
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    let _ = fs::remove_file(&exe);
    assert!(
        !compile.status.success(),
        "the native backend must refuse this program"
    );
    assert!(
        stderr(&compile).contains("cannot determine the type of the function value 'f'"),
        "unexpected diagnostic: {}",
        stderr(&compile)
    );
}

#[test]
fn std_symbolic_workflow_builds_derivatives_and_a_real_figure_in_both_backends() {
    let output = interpreter_and_native_agree("symbolic_workflow.ostrin");
    assert!(
        output.starts_with(
            "x(t) = A*exp(-t*g)*cos(t*w)
v(t) = -A*g*exp(-t*g)*cos(t*w) - A*w*exp(-t*g)*sin(t*w)
"
        ),
        "{}",
        &output[..output.len().min(400)]
    );
    assert!(
        output.contains(
            "ODE residual below 1e-12: true
"
        ),
        "ODE residual check failed"
    );
    assert!(
        output.contains(
            "samples: 240
figure is svg: true
<svg "
        ),
        "figure missing"
    );
    assert!(output.contains("</svg>"), "figure is not closed");
}

#[test]
fn std_numeric_polyfit_matches_interpreter_and_native() {
    // The quadratic 1 - 3x + 0.5x^2 is recovered from exact samples; the noisy line has slope 1.97
    // and intercept 1.06 from the normal equations; invalid inputs return typed messages.
    assert_eq!(
        interpreter_and_native_agree("numeric_polyfit.ostrin"),
        "quadratic at 0: true\nquadratic at 2.5: true\nquadratic residual small: true\nline intercept: true\nline slope: true\nline residual positive: true\nlength mismatch: polyfit needs xs and ys with the same length\ntoo few: polyfit needs at least degree + 1 samples\nnegative degree: polyfit needs a non-negative degree\nrepeated x: polyfit could not determine the polynomial: qr found a linearly dependent column\nnon-finite: polyfit needs finite samples\n"
    );
}

#[test]
fn recursive_enum_matches_interpreter_and_native() {
    // Direct (Expr, Tree) and mutual (Stmt/Body) recursion, shared subtrees, nested patterns and
    // lists of recursive values all run natively with the interpreter's output.
    assert_eq!(
        interpreter_and_native_agree("recursive_enum.ostrin"),
        "(2 * x + 5)\n25\n(3 * y + 3 * y)\n24\nz\n20\n28\n3\n2\n"
    );
}

#[test]
fn native_recursive_enum_boxes_payloads_and_frees_them() {
    // A payload whose type is the enclosing enum is a ref-counted heap box owned by the parent
    // variant; construction, matching, retain/drop and WASI emission must all agree on that.
    let file = example_path("recursive_enum.ostrin");
    let report = run(&["--native-type-report", &file]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        report.status.success(),
        "report failed: {}",
        stderr(&report)
    );
    let report_text = stdout(&report);
    assert!(
        report_text.lines().any(|line| line == "ast-fallback: 0")
            && report_text.contains("divergences: 0"),
        "recursive enums should lower without AST fallback: {report_text}"
    );

    let wasi = run(&["--emit-c", "--target", "wasm32-wasi", &file]);
    assert!(
        wasi.status.success(),
        "WASI emission failed: {}",
        stderr(&wasi)
    );
    let wasi_source = stdout(&wasi);
    assert!(
        wasi_source.contains("Expr* f0;")
            && wasi_source.contains("ostrin_box_enum_Expr(")
            && wasi_source.contains("ostrin_release((void*)(value.data.Add.f0))"),
        "WASI output omitted the recursive enum box"
    );

    let exe = temp_artifact("recursive-enum-leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run recursive enum binary");
    let _ = fs::remove_file(&exe);
    assert!(native.status.success());
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "recursive enum leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn native_recursive_enum_boxes_wrapper_list_and_generic_payloads() {
    // Recursion through an Option wrapper, a List of the enum itself and a generic enum
    // instance: each must compile natively, match the interpreter and free every box.
    let file = temp_source(
        "native-recursive-enum-shapes.ostrin",
        "enum Chain {\n    End\n    Link(Int, Option<Chain>)\n}\n\nenum Bag {\n    Items(List<Bag>)\n    Item(Int)\n}\n\nenum Tree<T> {\n    Leaf\n    Node(Tree<T>, T, Tree<T>)\n}\n\nfn chain_length(c: Chain) -> Int {\n    match c {\n        End => 0,\n        Link(n, next) => match next {\n            Some(rest) => 1 + chain_length(rest),\n            None => 1,\n        },\n    }\n}\n\nfn bag_sum(b: Bag) -> Int {\n    match b {\n        Items(items) => {\n            mut total = 0\n            for item in items {\n                total = total + bag_sum(item)\n            }\n            total\n        },\n        Item(n) => n,\n    }\n}\n\nfn size<T>(t: Tree<T>) -> Int {\n    match t {\n        Leaf => 0,\n        Node(l, v, r) => size(l) + 1 + size(r),\n    }\n}\n\nfn main() -> Void {\n    print(chain_length(Link(1, Some(Link(2, Some(Link(3, None)))))))\n    print(bag_sum(Items([Item(1), Items([Item(2), Item(3)])])))\n    t: Tree<Int> = Node(Node(Leaf, 1, Leaf), 2, Leaf)\n    print(size(t))\n}\n",
    );
    let expected = "3\n6\n2\n";
    let interpreted = run(&["--run", &file]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);

    let exe = temp_artifact("native-recursive-enum-shapes.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        let _ = fs::remove_file(&file);
        return;
    }
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("run recursive shapes binary");
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(&file);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "recursive enum shapes leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn main_return_type_sets_the_process_exit_status_in_both_backends() {
    // `Int` is the status; `Err` of a `Result<Int, String>` prints `error: <message>` on stderr and
    // exits 1; `Void` still exits 0. Native binaries report no leaked allocations.
    for (file, status, stdout_expected, stderr_expected) in [
        ("exit_status_code.ostrin", 3, "computed\n", ""),
        (
            "exit_status_result.ostrin",
            1,
            "start\n",
            "error: value too large",
        ),
        ("exit_status_void.ostrin", 0, "done\n", ""),
    ] {
        let path = example_path(file);
        let interpreted = run(&["--run", &path]);
        assert_eq!(
            interpreted.status.code(),
            Some(status),
            "{file} interpreter status"
        );
        assert_eq!(
            stdout(&interpreted).replace("\r\n", "\n"),
            stdout_expected,
            "{file} interpreter stdout"
        );
        assert!(
            stderr(&interpreted).contains(stderr_expected),
            "{file}: {}",
            stderr(&interpreted)
        );

        let report = run(&["--native-type-report", &path]);
        if skip_if_no_c_compiler(&report) {
            return;
        }
        let exe = temp_artifact(&format!("{file}.exit.exe"));
        let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
        assert!(
            compile.status.success(),
            "{file} compile failed: {}",
            stderr(&compile)
        );
        let native = Command::new(&exe)
            .output()
            .expect("failed to run native binary");
        let _ = fs::remove_file(&exe);
        let native_err = String::from_utf8_lossy(&native.stderr).to_string();
        assert_eq!(native.status.code(), Some(status), "{file} native status");
        assert_eq!(
            String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
            stdout_expected,
            "{file} native stdout"
        );
        assert!(native_err.contains(stderr_expected), "{file}: {native_err}");
        assert!(
            native_err.contains("live_allocations=0"),
            "{file} leaked: {native_err}"
        );
    }
}

#[test]
fn std_bigint_core_matches_interpreter_and_native_without_leaks() {
    // 2^100, 30!, signed parsing, truncated signed division with a = q*b + r, gcd(20!, 2^70) = 2^18
    // and the 64-bit boundary of to_int; all values were also computed with JavaScript BigInt.
    assert_eq!(
        interpreter_and_native_agree("bigint_core.ostrin"),
        "1267650600228229401496703205376\n265252859812191058636308480000000\n-123456789012345678901234567890\n-1001123595505\n617283949493688452\ntrue\n262144\nOk(9223372036854775807)\nErr(bigint does not fit in Int)\n"
    );
    let path = example_path("bigint_core.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let exe = temp_artifact("bigint_core_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_bigint_validation_matches_an_independent_oracle_in_both_backends() {
    // 40 signed operands of up to 60 digits: the length and last six characters of each sum,
    // difference, product, quotient, remainder and gcd were reproduced row by row with JavaScript
    // BigInt; the program also checks a = q*b + r, |r| < |b|, the remainder sign, gcd | a, gcd | b
    // and the parse/print round trip.
    let output = interpreter_and_native_agree("bigint_validation.ostrin");
    assert_eq!(
        output,
        "case 0: sum=33/556927 diff=33/556911 prod=33/455352 quot=31/069614 rem=2/-7 gcd=1/1\ncase 1: sum=29/739700 diff=29/099420 prod=46/061600 quot=14/474565 rem=16/658660 gcd=2/20\ncase 2: sum=8/261062 diff=8/541296 prod=14/997943 quot=4/-152 rem=6/103395 gcd=2/61\ncase 3: sum=12/706965 diff=12/904173 prod=18/325676 quot=8/099111 rem=5/64525 gcd=1/1\ncase 4: sum=60/829090 diff=60/810174 prod=89/079456 quot=32/738611 rem=29/036794 gcd=1/2\ncase 5: sum=42/406659 diff=42/699699 prod=58/287080 quot=26/099959 rem=17/560499 gcd=1/1\ncase 6: sum=40/056217 diff=40/787693 prod=66/522210 quot=14/016169 rem=26/039677 gcd=1/1\ncase 7: sum=27/542546 diff=27/238516 prod=33/569965 quot=21/657742 rem=6/240401 gcd=1/7\ncase 8: sum=36/290908 diff=37/101738 prod=42/210955 quot=1/0 rem=7/094585 gcd=1/1\ncase 9: sum=11/000000 diff=11/852578 prod=22/311521 quot=3/-16 rem=10/605665 gcd=1/1\ncase 10: sum=55/836428 diff=55/503304 prod=87/220692 quot=21/565543 rem=34/696700 gcd=1/2\ncase 11: sum=47/121270 diff=47/812702 prod=71/531976 quot=26/572031 rem=23/197790 gcd=1/2\ncase 12: sum=35/961221 diff=35/568575 prod=46/070054 quot=22/240888 rem=13/910074 gcd=1/1\ncase 13: sum=61/800543 diff=61/193189 prod=66/723718 quot=56/092128 rem=7/151522 gcd=1/1\ncase 14: sum=31/698631 diff=30/698699 prod=33/754610 quot=1/0 rem=2/34 gcd=1/1\ncase 15: sum=46/079375 diff=46/950617 prod=81/927484 quot=10/377250 rem=36/537246 gcd=1/3\ncase 16: sum=36/240950 diff=36/624078 prod=64/111896 quot=11/391539 rem=27/655518 gcd=1/2\ncase 17: sum=57/769711 diff=57/796395 prod=69/506874 quot=43/141042 rem=14/565417 gcd=1/1\ncase 18: sum=49/740373 diff=49/616237 prod=70/465260 quot=30/672031 rem=20/298413 gcd=1/1\ncase 19: sum=20/308247 diff=21/721745 prod=37/091996 quot=1/0 rem=17/793251 gcd=1/1\ncase 20: sum=40/898018 diff=40/763046 prod=50/717448 quot=29/783568 rem=12/700580 gcd=1/2\ncase 21: sum=56/383615 diff=56/881597 prod=94/200546 quot=21/665348 rem=37/968738 gcd=1/1\ncase 22: sum=16/392054 diff=15/000000 prod=27/584729 quot=2/10 rem=14/735757 gcd=1/1\ncase 23: sum=50/730184 diff=50/502920 prod=87/036864 quot=13/456512 rem=36/244968 gcd=1/8\ncase 24: sum=27/065220 diff=28/563202 prod=48/711101 quot=1/0 rem=21/248991 gcd=1/1\ncase 25: sum=58/366890 diff=58/052262 prod=76/238864 quot=41/601201 rem=17/875462 gcd=1/2\ncase 26: sum=39/445946 diff=38/446052 prod=41/637947 quot=1/0 rem=2/53 gcd=1/1\ncase 27: sum=23/179797 diff=24/952533 prod=37/461280 quot=1/0 rem=14/113632 gcd=1/1\ncase 28: sum=53/083986 diff=53/661260 prod=57/215149 quot=47/955715 rem=6/-83078 gcd=1/1\ncase 29: sum=44/721898 diff=44/721846 prod=44/768672 quot=42/873918 rem=2/-4 gcd=1/2\ncase 30: sum=27/721284 diff=28/697868 prod=51/284192 quot=1/0 rem=24/488292 gcd=1/4\ncase 31: sum=8/439860 diff=8/129058 prod=15/786941 quot=2/-1 rem=8/439860 gcd=1/1\ncase 32: sum=53/231926 diff=53/701192 prod=72/862153 quot=35/237302 rem=19/346725 gcd=1/1\ncase 33: sum=41/283616 diff=40/616496 prod=71/320640 quot=1/0 rem=30/666440 gcd=1/8\ncase 34: sum=60/324584 diff=60/657464 prod=83/034560 quot=38/997790 rem=24/823424 gcd=1/8\ncase 35: sum=29/817106 diff=28/083006 prod=55/945200 quot=1/0 rem=26/132950 gcd=1/2\ncase 36: sum=49/266167 diff=49/554325 prod=62/333434 quot=36/745187 rem=14/612473 gcd=1/1\ncase 37: sum=18/083006 diff=18/817106 prod=30/945200 quot=5/10030 rem=14/461556 gcd=1/2\ncase 38: sum=37/768054 diff=37/436868 prod=54/324373 quot=20/243443 rem=17/145762 gcd=1/1\ncase 39: sum=41/831131 diff=41/323457 prod=72/922922 quot=10/810232 rem=30/937478 gcd=1/1\nidentities held: 40 of 40\ndivision by zero: bigint division by zero\nbad digit: bigint found a non-digit character\nempty: bigint needs at least one digit\nnegative power: bigint power needs a non-negative exponent\nmin int: -9223372036854775808\nzero is not negative: 0\n"
    );
    let path = example_path("bigint_validation.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    let source = report_text
        .lines()
        .find(|line| line.starts_with("native-source: <ostrin-std>/bigint.ostrin "))
        .unwrap_or_else(|| panic!("missing std.bigint source report: {report_text}"));
    assert!(
        // One function more than before: ratio_float, the Float quotient that no longer turns two out-of-range integers into NaN.
        source.contains("ir=75") && source.contains("hir=0") && source.contains("ast=0"),
        "bigint lowering regressed: {source}"
    );
}

#[test]
fn measurement_accumulation_shares_unscaled_sources_and_allocates_less() {
    // 50,000 additions of a measurement with one shared source. Merging sources used to copy every
    // source twice per operation (450,008 managed allocations in total); one pass that reuses
    // unscaled records needs 200,010. The output is unchanged and the bound guards the regression.
    let path = format!(
        "{}/../benchmarks/measurement-source-identity.ostrin",
        env!("CARGO_MANIFEST_DIR")
    );
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    let exe = temp_artifact("measurement_accumulation.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        stdout(&interpreted).replace("\r\n", "\n")
    );
    let native_err = String::from_utf8_lossy(&native.stderr).to_string();
    assert!(
        native_err.contains("live_allocations=0"),
        "leaked: {native_err}"
    );
    let total: u64 = native_err
        .split("total_allocations=")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|digits| digits.parse().ok())
        .unwrap_or_else(|| panic!("no total_allocations in: {native_err}"));
    assert!(
        total <= 220_000,
        "measurement accumulation regressed to {total} allocations"
    );
}

#[test]
fn measurement_duplicate_source_ids_keep_merging_and_validating_in_both_backends() {
    // A caller can push a second source with the same id into a measurement's list. The single-pass
    // source merge must keep the original semantics for such lists: duplicates are merged (1 source,
    // contribution 2 + 3 scaled), a different sigma is rejected, and nothing leaks.
    let path = format!(
        "{}/tests/fixtures/measurement_duplicate_sources.ostrin.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    let expected =
        "2\n1\n1\n1\n0.1\n1\n1\nfalse\nmeasurement source id was reused with a different sigma\n";
    let interpreted = run(&["--run", &path]);
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let exe = temp_artifact("measurement_duplicates.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected
    );
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn symbolic_units_propagate_dimensions_through_expressions_in_both_backends() {
    // Kinetic energy has dimension Length^2*Mass*Time^-2 and its derivative with respect to v is
    // m*v; the pendulum period 2*pi*sqrt(L/g) comes out as Time (the square root halves the
    // exponents); adding Mass and Length/Time, taking sin of a length and a dimensional exponent
    // are reported as typed errors; E / E simplifies to the dimensionless 1.
    assert_eq!(
        interpreter_and_native_agree("symbolic_units.ostrin"),
        "E = 1/2*m*v^2\ndim E = Length^2*Mass*Time^-2\ndE/dv = m*v\ndim dE/dv = Length*Mass*Time^-1\ndim d(E/L)/dL = Mass*Time^-2\nT = 2*pi*L^(1/2)*g^(-1/2)\ndim L/g = Time^2\ndim T = Time\ndim dT/dL = Length^-1*Time\nE / E = 1 with dim 1\nm + v: error: cannot add terms with different dimensions: Mass and Length*Time^-1\nsin(L): error: sin needs a dimensionless argument, got Length\nsin(L / L): 1\nm^v: error: an exponent must be dimensionless, got Length*Time^-1\nL^(1/3): Length^(1/3)\nk: Length^2*Time^-1\nw: Base2^2*Ángulo^-1\nw^2: Base2^4*Ángulo^-2\nleading digit: dimension '2D' has an unexpected character at position 0\nbad dimension: a dimension exponent after ^ must be an integer or n/d\n"
    );
    let path = example_path("symbolic_units.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let exe = temp_artifact("symbolic_units_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_bigint_operators_match_an_external_oracle_in_both_backends() {
    // +, -, * and the six comparisons on BigInt values; 30 random pairs satisfy the ring identity
    // (a+b)(a-b) = a*a - b*b, commutativity and the order laws, and 19 of them have x < y, which
    // JavaScript BigInt reproduces from the same generator.
    assert_eq!(
        interpreter_and_native_agree("bigint_operators.ostrin"),
        "-864197532086419753208641975320\n1111111110111111111011111111100\n-121932631137021795226185032733622923332237463801111263526900\n-121932631137021795226185032732511812222126352690100152415800\ntrue\ntrue\nfalse\ntrue\ntrue\nfalse\nring identity: 30 of 30\ncommutative sum: 30 of 30\norder laws: 30 of 30\npairs with x < y: 19\n"
    );
    let path = example_path("bigint_operators.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    let exe = temp_artifact("bigint_operators_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_bigint_rationals_match_an_external_oracle_in_both_backends() {
    // Typed exact rationals: the harmonic numbers H30, H60 and H100, a reduced negative fraction and
    // a 30-digit numerator were reproduced with JavaScript BigInt; field identities, ordering and the
    // typed zero-denominator, zero-divisor and zero-reciprocal errors hold in both backends.
    assert_eq!(
        interpreter_and_native_agree("bigint_rational.ostrin"),
        "H30 = 9304682830147/2329089562800\nH60 = 15117092380124150817026911/3230237388259077233637600\nH100 = 14466636279520351160221518043104131447711/2788815009188499086581352357412492142272\ntrue\n1/18\n1/6\ntrue\nfalse\ntrue\n-3/4\n2\n6\n1371742100137174210013717421/109739369\n0.3333333333333333\nzero denominator: rational with a zero denominator\ndivision by zero: rational division by zero\nreciprocal of zero: rational reciprocal of zero\n"
    );
    let path = example_path("bigint_rational.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    let exe = temp_artifact("bigint_rational_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_polynomial_core_matches_node_oracle_in_both_backends() {
    // 40 generated integer polynomials put through every std.polynomial operation, plus edge cases.
    // The golden file is the output of scripts/polynomial-oracle.mjs (BigInt rationals, no shared
    // code with the module); the interpreter and native binary must reproduce it exactly.
    let expected = fs::read_to_string(fixture_path("polynomial_core_oracle.txt"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(
        interpreter_and_native_agree("polynomial_core.ostrin"),
        expected
    );
    let path = example_path("polynomial_core.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn std_polynomial_factor_matches_oracle_in_both_backends() {
    // 40 generated integer polynomials (some with repeated factors) put through poly_content,
    // poly_primitive and poly_squarefree, plus edge cases. The golden file is the output of
    // scripts/polynomial-factor-oracle.mjs (BigInt, a different squarefree route than the module);
    // the interpreter and native binary must reproduce it exactly.
    let expected = fs::read_to_string(fixture_path("polynomial_factor_oracle.txt"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(
        interpreter_and_native_agree("polynomial_factor.ostrin"),
        expected
    );
    let path = example_path("polynomial_factor.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn std_viz_polynomial_roots_matches_both_backends() {
    // p(x) = (x-1)(x+2)(2x-3) over [-3, 3]; the three rational roots from std.polynomial are marked
    // with scatter points, which the viz module renders as <circle class="pt" data-viz-index="i">.
    let svg = interpreter_and_native_agree("viz_polynomial_roots.ostrin");
    assert_eq!(svg.matches("<svg").count(), 1, "{svg}");
    assert_eq!(svg.matches("</svg>").count(), 1, "{svg}");
    assert_eq!(
        svg.matches("<circle class=\"pt\" data-viz-index=").count(),
        3,
        "{svg}"
    );
    let path = example_path("viz_polynomial_roots.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn std_viz_polish_matches_both_backends() {
    // The polished style with SMIL animation: one <animate> pulses each of the three root markers and
    // one draws the curve in. Both backends must produce the same bytes, and the static frame keeps
    // every element (the curve path is present with its full dash offset of 0 in the final state).
    let svg = interpreter_and_native_agree("viz_polynomial_roots.ostrin");
    assert_eq!(svg.matches("<svg").count(), 1, "{svg}");
    assert_eq!(svg.matches("</svg>").count(), 1, "{svg}");
    assert!(svg.contains("data-ostrin-polish=\"true\""), "{svg}");
    assert_eq!(svg.matches("<animate").count(), 4, "{svg}");
    assert_eq!(
        svg.matches(
            "<animate attributeName=\"r\" values=\"5;8;5\" dur=\"2s\" repeatCount=\"indefinite\"/>"
        )
        .count(),
        3,
        "{svg}"
    );
    assert_eq!(
        svg.matches("<animate attributeName=\"stroke-dashoffset\" from=\"1\" to=\"0\" dur=\"1.2s\" fill=\"freeze\"/>")
            .count(),
        1,
        "{svg}"
    );
    assert_eq!(
        svg.matches("<circle class=\"pt\" data-viz-index=").count(),
        3,
        "{svg}"
    );
    assert!(svg.contains("<linearGradient"), "{svg}");
    assert!(svg.contains("expanded: p(x)"), "{svg}");
    // Same title, labels and series count but a different plot box: the gradient ids must differ,
    // otherwise the first figure's gradient would be used on the second page.
    let source = fs::read_to_string(example_path("viz_polynomial_roots.ostrin")).unwrap();
    let wide = source.replacen(".polished(", ".size(800, 500).polished(", 1);
    assert_ne!(wide, source, "size insertion did not apply");
    let wide_path = temp_source("viz_polynomial_roots_wide.ostrin", &wide);
    let wide_run = run(&["--run", &wide_path]);
    let _ = fs::remove_file(&wide_path);
    assert!(wide_run.status.success(), "{}", stderr(&wide_run));
    let wide_svg = stdout(&wide_run).replace("\r\n", "\n");
    let polish_id = |s: &str| {
        s.split("id=\"polish")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap_or("")
            .to_string()
    };
    assert!(!polish_id(&svg).is_empty(), "{svg}");
    assert_ne!(
        polish_id(&svg),
        polish_id(&wide_svg),
        "figures of different size share a gradient id"
    );
    let path = example_path("viz_polynomial_roots.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn std_viz_linear_system_matches_both_backends() {
    // 2x + y = 5 and x - y = 1 over [-1, 4]: both lines are drawn as series, and the exact solution
    // (2, 1) from std.solve's solve_system_2 is marked with one highlighted point and its label.
    let svg = interpreter_and_native_agree("viz_linear_system.ostrin");
    assert_eq!(svg.matches("<svg").count(), 1, "{svg}");
    assert_eq!(svg.matches("</svg>").count(), 1, "{svg}");
    assert!(svg.contains("data-ostrin-polish=\"true\""), "{svg}");
    assert_eq!(
        svg.matches("<circle class=\"pt\" data-viz-index=").count(),
        1,
        "{svg}"
    );
    assert!(svg.contains("x = 2, y = 1"), "{svg}");
    assert!(svg.contains("2x + y = 5"), "{svg}");
    assert!(svg.contains("x - y = 1"), "{svg}");
    let path = example_path("viz_linear_system.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn std_viz_autodiff_derivative_matches_both_backends() {
    // f(x) = sin(x) * exp(-x/4) over 81 samples of [0, 8], overlaid with f'(x) from reverse-mode
    // autodiff. Both backends must print the same single SVG document with two line series (the
    // polished style draws each series as one gradient-stroked path), and the example must lower
    // without an AST fallback.
    let svg = interpreter_and_native_agree("viz_autodiff_derivative.ostrin");
    assert_eq!(svg.matches("<svg").count(), 1, "{svg}");
    assert_eq!(svg.matches("</svg>").count(), 1, "{svg}");
    assert!(svg.contains("data-ostrin-polish=\"true\""), "{svg}");
    assert_eq!(
        svg.matches("fill=\"none\" stroke=\"url(#polish").count(),
        2,
        "{svg}"
    );
    assert!(svg.contains(">f'(x) (autodiff)<"), "{svg}");
    // The dashed series keeps its requested pattern in polished mode and is drawn whole, without the
    // draw-in animation that only solid polished strokes carry.
    assert_eq!(svg.matches("stroke-dasharray=\"6 4\"").count(), 2, "{svg}");
    assert_eq!(svg.matches("stroke-dasharray=\"1 1\"").count(), 1, "{svg}");
    let path = example_path("viz_autodiff_derivative.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn std_viz_polished_sine_fit_matches_both_backends() {
    // y = sin(x) over [0, 2pi] on a fixed 41-point grid; the samples are drawn as scatter markers,
    // which the viz module renders as <circle class="pt" data-viz-index="i">.
    let svg = interpreter_and_native_agree("viz_polished_sine_fit.ostrin");
    assert_eq!(svg.matches("<svg").count(), 1, "{svg}");
    assert_eq!(svg.matches("</svg>").count(), 1, "{svg}");
    assert_eq!(
        svg.matches("<circle class=\"pt\" data-viz-index=").count(),
        41,
        "{svg}"
    );
}

#[test]
fn std_viz_polished_quadratic_matches_both_backends() {
    // y = x^2 - 2x - 3 on a fixed 41-point grid over [-2, 4]; the samples are drawn as scatter markers,
    // which the viz module renders as <circle class="pt" data-viz-index="i">. The roots are vlines.
    let svg = interpreter_and_native_agree("viz_polished_quadratic.ostrin");
    assert_eq!(svg.matches("<svg").count(), 1, "{svg}");
    assert_eq!(svg.matches("</svg>").count(), 1, "{svg}");
    assert_eq!(
        svg.matches("<circle class=\"pt\" data-viz-index=").count(),
        41,
        "{svg}"
    );
}

#[test]
fn std_viz_polished_normal_matches_both_backends() {
    // f(x) = exp(-x^2/2) / sqrt(2*pi) on a fixed 41-point grid over [-4, 4]; the samples are drawn as
    // scatter markers, which the viz module renders as <circle class="pt" data-viz-index="i">.
    let svg = interpreter_and_native_agree("viz_polished_normal.ostrin");
    assert_eq!(svg.matches("<svg").count(), 1, "{svg}");
    assert_eq!(svg.matches("</svg>").count(), 1, "{svg}");
    assert_eq!(
        svg.matches("<circle class=\"pt\" data-viz-index=").count(),
        41,
        "{svg}"
    );
}

#[test]
fn std_solve_core_matches_oracle_in_both_backends() {
    // Linear, quadratic and rational-root solving over fixed cases, including the edge cases. The
    // golden file is the output of scripts/solve-oracle.mjs (no shared code with the module); the
    // interpreter and native binary must reproduce it exactly.
    let expected = fs::read_to_string(fixture_path("solve_core_oracle.txt"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(interpreter_and_native_agree("solve_core.ostrin"), expected);
    let path = example_path("solve_core.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn std_solve_systems_matches_oracle_in_both_backends() {
    // Square linear systems solved by Cramer's rule (2x2) and exact Gaussian elimination (size 1 to
    // 4), with the singular rule, hand-picked edge cases and seeded cases. The golden file is the
    // output of scripts/system-oracle.mjs (no shared code with the module); the interpreter and
    // native binary must reproduce it exactly.
    let expected = fs::read_to_string(fixture_path("solve_systems_oracle.txt"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(
        interpreter_and_native_agree("solve_systems.ostrin"),
        expected
    );
    let path = example_path("solve_systems.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn std_autodiff_reverse_matches_oracle_in_both_backends() {
    // Reverse-mode gradients of the four fixed expressions at 12 points, checked inside the example
    // against central differences, plus the non-finite and invalid-input Err cases. The golden file is
    // the output of scripts/autodiff-oracle.mjs (closed-form gradients, no shared code with the module);
    // the interpreter and native binary must reproduce it exactly.
    let expected = fs::read_to_string(fixture_path("autodiff_reverse_oracle.txt"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(
        interpreter_and_native_agree("autodiff_reverse.ostrin"),
        expected
    );
    let path = example_path("autodiff_reverse.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn record_unary_minus_and_int_reflected_operators_lower_through_ir_without_leaks() {
    // `-a` calls the record's `neg`; `2 + a`, `3 - a`, `4 * a` and `100 / a` call `radd`, `rsub`, `rmul`
    // and `rdiv`. The IR backend used to lower reflected operators only for a Float on the left and
    // not unary minus on records at all, which sent the whole function to the AST fallback (and, for
    // `-a`, leaked its temporaries).
    assert_eq!(
        interpreter_and_native_agree("native_record_unary_reflected.ostrin"),
        "-25\n27\n-22\n100\n25\n-21\n286\n12\n"
    );
    let path = example_path("native_record_unary_reflected.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("native_record_unary_reflected_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "record operators leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn symbolic_operators_build_expressions_and_verify_calculus_identities_natively() {
    // x + y, 2*x + 3*x = 5*x, -x, (x+y)(x-y) expanding to x^2 - y^2, assumption-gated ratios, and the
    // product, sum and chain rules verified by structural equality of canonical forms.
    assert_eq!(
        interpreter_and_native_agree("symbolic_operators.ostrin"),
        "x + y\n5*x\n1 - x\n-x\n0\n(x + y)*(x - y)\nx^2 - y^2\nx^0\n1\ny\nproduct rule: true\nsum rule: true\nd(x^3 + 2x) = 2 + 3*x^2\nd(f g) = -10 + 5*x^4 - 9*x^2\nchain rule: true\nquotient rule evaluates: -5.125\nnumeric check: 0\n"
    );
    let path = example_path("symbolic_operators.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_operators_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "symbolic operators leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn operator_operand_types_are_checked_against_the_operator_method_parameter() {
    // `Money + 3` (impl Add takes a Money) and the symbolic `x * x - 5` (the right operand of a symbolic
    // operator must be an Expr) used to pass the checker and fail at run time or in the generated C.
    // They are now rejected at check time with E1041 naming the operator and both types, while
    // reflected operators with a matching scalar on the left keep type-checking.
    for (file, expected) in [
        (
            "record_operator_operand_error.ostrin",
            "The '+' operator on 'Money' expects a right operand of type 'Money', got 'Int'.",
        ),
        (
            "symbolic_operator_operand_error.ostrin",
            "The '-' operator on 'std.symbolic::Expr' expects a right operand of type 'std.symbolic::Expr', got 'Int'.",
        ),
    ] {
        let path = example_path(file);
        let checked = run(&["--check", &path]);
        assert!(!checked.status.success(), "{file} should be rejected");
        let diagnostics = format!("{}{}", stdout(&checked), stderr(&checked));
        assert!(diagnostics.contains("OSTRIN-E1041"), "{file}: {diagnostics}");
        assert!(diagnostics.contains(expected), "{file}: {diagnostics}");
    }
    for file in [
        "native_record_unary_reflected.ostrin",
        "symbolic_operators.ostrin",
    ] {
        let checked = run(&["--check", &example_path(file)]);
        assert!(
            checked.status.success(),
            "{file} must keep type-checking: {}",
            stderr(&checked)
        );
    }
}

#[test]
fn std_arrays_slicing_joining_reductions_and_grids_match_an_oracle_in_both_backends() {
    // slice, slice2, take, concat, vstack, hstack, sum/mean/min/max along an axis, argmax/argmin and
    // meshgrid: the 17 numeric results were reproduced with an independent implementation (same
    // summation order); ranges, shapes, empty input and NaN return typed errors in both backends.
    assert_eq!(
        interpreter_and_native_agree("array_operations.ostrin"),
        "slice 1..4: [8, 15, 16]\nslice empty: error slice range 2..2 is empty or outside 0..6\ntake nothing: error take needs at least one index\nslice outside: error slice range 4..9 is empty or outside 0..6\nslice2 rows 0..2 cols 1..3: [[2, 3], [5, 6]]\nslice2 outside: error slice2 range is empty or outside 3x3\ntake: [42, 4, 4, 16]\ntake outside: error take index 6 is outside 0..6\nconcat: [4, 8, 15, 16, 23, 42, 0.5, 1.5]\nvstack: [[1, 2, 3], [4, 5, 6], [7, 8, 10], [0, 0, 1]]\nvstack mismatch: error vstack needs the same number of columns\nhstack: [[1, 2, 3, 9], [4, 5, 6, 9], [7, 8, 10, 9]]\nhstack mismatch: error hstack needs the same number of rows\nsum axis 0: [12, 15, 19]\nsum axis 1: [6, 15, 25]\nmean axis 0: [4, 5, 6.333333333333333]\nmean axis 1: [2, 5, 8.333333333333334]\nmin axis 0: [1, 2, 3]\nmax axis 1: [3, 6, 10]\nbad axis: error axis must be 0 (down the rows) or 1 (along the columns)\naxis on a vector: error axis reductions need a two-dimensional array\nargmax: 5\nargmin (first of ties): 1\nargmax with NaN: error argmax and argmin need an array without NaN\nmeshgrid x: [[1, 2, 3], [1, 2, 3]]\nmeshgrid y: [[10, 10, 10], [20, 20, 20]]\n"
    );
    let path = example_path("array_operations.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    let exe = temp_artifact("array_operations_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_symbolic_solve_matches_interpreter_and_native_without_leaks() {
    // Exact roots of quadratics and of cubics that split over the rationals, the sqrt form of an
    // irrational quadratic root, the repeated root listed once, a rational factorization checked by
    // identity, and the stated failures for complex, non-polynomial and symbolic-coefficient inputs.
    assert_eq!(
        interpreter_and_native_agree("symbolic_solve.ostrin"),
        "roots of x^2 - 3x + 2: 2, 1\nfactor of x^2 - 3x + 2: (-1 + x)*(-2 + x)\nroots of 2x^2 + 3x - 2: 1/2, -2\nroots of x^3 - 6x^2 + 11x - 6: 1, 2, 3\nroots of (x - 1)^2: 1\nroots of x^2 - 2: 2^(1/2), -2^(1/2)\nnumeric values: 1.414213562373095 and -1.414213562373095\nx^2 + 1: error: the discriminant is negative: the roots are complex, which is not represented\nx^3 + 1: error: a factor of degree 2 has no rational root; its exact solution is not implemented\nsin(x): error: the expression is not a polynomial in the variable\ny*x + 1: error: solving needs exact rational coefficients; a coefficient depends on another symbol\n0: error: every value is a solution: the expression is zero\nroots of 3x - 6: 2\nall solver checks passed\n"
    );
    let path = example_path("symbolic_solve.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_solve_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_symbolic_radicals_match_interpreter_and_native_without_leaks() {
    // Irrational quadratic roots in reduced radical form (2^(1/2), 2*2^(1/2), 3/4 + 1/4*17^(1/2)), each checked by
    // exact substitution, a rejected wrong candidate and a numeric value against the reference square root.
    assert_eq!(
        interpreter_and_native_agree("symbolic_radicals.ostrin"),
        "x^2 - 2: 2^(1/2), -2^(1/2)\nx^2 - 8: 2*2^(1/2), -2*2^(1/2)\nx^2 - 12: 2*3^(1/2), -2*3^(1/2)\nx^2 - 18: 3*2^(1/2), -3*2^(1/2)\nx^2 - x - 1: 1/2 + 1/2*5^(1/2), 1/2 - 1/2*5^(1/2)\n2x^2 - 3x - 1: 3/4 + 1/4*17^(1/2), 3/4 - 1/4*17^(1/2)\n3^(1/2) is rejected as a root of x^2 - 2\nstandalone radicals reduced: 16*2^(1/2)\nall radical checks passed\n"
    );
    let path = example_path("symbolic_radicals.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_radicals_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_symbolic_assumptions_match_interpreter_and_native_without_leaks() {
    // Positive symbols let a radical split over a product and remove a square; real symbols keep the same
    // radicals; the queries is_positive and is_nonzero follow the assumptions; values are checked at points.
    assert_eq!(
        interpreter_and_native_agree("symbolic_assumptions.ostrin"),
        "(x^2)^(1/2), x positive: x\n(4x^2)^(1/2), x positive: 2*x\n(x*y)^(1/2), x and y positive: x^(1/2)*y^(1/2)\n(2x)^(1/2), x positive: x^(1/2)*2^(1/2)\nreal symbols keep their radicals: (x^2)^(1/2) and (x*y)^(1/2)\nqueries: positive x true, real x false, nonzero x true\nall assumption checks passed\n"
    );
    let path = example_path("symbolic_assumptions.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_assumptions_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_symbolic_numeric_bridge_matches_interpreter_and_native_without_leaks() {
    // Symbolic derivatives against central differences, counterexamples to a true and a false identity, a sample
    // that names the point where 1/x cannot be evaluated, and a figure built from sampled values.
    assert_eq!(
        interpreter_and_native_agree("symbolic_numeric.ostrin"),
        "derivative of x^3 - 2x + 1: 0 mismatched points\nderivative of sin(x) exp(x): 0 mismatched points\nderivative of cos(x^2): 0 mismatched points\nwrong derivative 3x^2 + 1 disagrees at all 41 points\n(x + 1)^2 = x^2 + 2x + 1: 0 counterexamples\nsin^2 + cos^2 = 1: 0 counterexamples\n(x + 1)^2 = x^2 + 1: 40 counterexamples\n1/x through 0 fails: at 0: division by zero\nx + y with y free fails: at -2: no value for symbol y\nfigure of the sampled cubic is svg: true\nstep 1e-16 is refused: the step is not reliable at -0.8999999999999999: steps 0.0000000000000001 and 0.000000000000000009999999999999999 give different quotients; choose a step between them\nstep 1 is refused for cos(x^2): the step is not reliable at -2: steps 1 and 0.1 give different quotients; choose a step between them\nexp(1000) = exp(1000) is reported as a non-finite mismatch\nall numeric bridge checks passed\n"
    );
    let path = example_path("symbolic_numeric.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_numeric_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_symbolic_conditional_matches_interpreter_and_native_without_leaks() {
    // Conditional simplification under explicit contexts: the sqrt, cancellation, self-quotient and logarithm rules,
    // contradictions and intervals, each checked with the numeric bridge and with the expected status.
    assert_eq!(
        interpreter_and_native_agree("symbolic_conditional.ostrin"),
        "A. empty context: no assumptions (every symbol real)\nA. after x positive: x positive\nA. the empty context is unchanged: no assumptions (every symbol real)\nA. x > 0 and x < 0: contradictory assumptions for x: positive and negative\nA. x >= 0 and x <= 0 give x = 0: x nonnegative, x nonpositive\nA. x nonzero: positive is unknown, not false\nA. unknown kind: unknown assumption sometimes: use real, complex, positive, negative, nonnegative, nonpositive or nonzero\nA. x in (0, 3]: sign positive\nA. [2, 1]: the interval for x is empty\nB. sqrt(x^2) for real x: abs(x) (applied)\nB. abs(x) against sqrt(x*x) on the grid: largest gap 0\nB. sqrt(x^2) for x >= 0: x (applied)\nB. x against sqrt(x*x) on the grid: 20 counterexamples, all with x < 0: true\nB. sqrt(x^2) for x <= 0: -x (applied)\nB. sqrt(x^2) for complex x: refused: sqrt(x^2) = abs(x) holds for real x only, and x is not known to be real\nC. (x^2 - 1)/(x - 1) for real x: 1 + x (applied-conditional), requires 1 condition, unknown 1\nC. the original at x = 1: at 1: division by zero\nC. original against 1 + x on the grid: 0 counterexamples\nC. (x^2 - 1)/(x + 1) for x > 0: -1 + x (applied)\nC. (x + 1)/(x - 1): refused: the numerator does not vanish at the root, so nothing cancels\nD. x / x for real x: 1 (applied-conditional)\nD. x / x for nonzero x: 1 (applied)\nD. x / x when x = 0: refused: x is zero in this context, so x / x is undefined\nE. ln(x y) with x, y positive: ln(x) + ln(y) (applied)\nE. ln(x y) for real x, y: refused: ln(a b) = ln(a) + ln(b) needs a > 0 and b > 0, and the context does not establish both, so the rule is not applied\nE. ln(x) at x = -2, the factor the split needs: at -2: ln of a non-positive number\nall conditional checks passed\n"
    );
    let path = example_path("symbolic_conditional.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_conditional_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_symbolic_assumption_audit_matches_interpreter_and_native_without_leaks() {
    // Audit: a built-in assumption is combined with the context and a contradiction is refused; contexts are values; a conditional result is not an identity.
    assert_eq!(
        interpreter_and_native_agree("symbolic_assumption_audit.ostrin"),
        "A. knows positive under w negative: contradictory\nA. sqrt(w^2) under the contradiction: refused: the built-in assumption of w contradicts the context: positive and negative\nB. sign of x: positive under one context, negative under another\nC. identity for real x: true; identity under x >= 0: false\nall audit checks passed\n"
    );
    let path = example_path("symbolic_assumption_audit.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_audit_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_symbolic_abs_derivative_matches_interpreter_and_native_without_leaks() {
    // The derivative of abs is sign(x) away from 0; at 0 it has no value and the numeric check refuses a grid through 0.
    assert_eq!(
        interpreter_and_native_agree("symbolic_abs_derivative.ostrin"),
        "d abs(x)/dx = sign(x)\nat 0: sign is undefined at 0: the derivative of abs has a corner there and no value\nabs(x) against central differences away from 0: 0 mismatched points\na grid through 0 is refused: at 0: sign is undefined at 0: the derivative of abs has a corner there and no value\nd abs(2x)/dx at 1: 2\nall abs derivative checks passed\n"
    );
    let path = example_path("symbolic_abs_derivative.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_abs_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_symbolic_chain_matches_interpreter_and_native_without_leaks() {
    // Composition of conditional steps: both conditions kept, the value checked against the original at points, the
    // removable point x = 1 refused, a point outside the context refused, and wrong-context and absent-input steps refused.
    assert_eq!(
        interpreter_and_native_agree("symbolic_chain.ostrin"),
        "E = (-1 + x^2)*(-1 + x)^(-1) + (x^2)^(1/2)\nstep 1: applied-conditional, steps 1, value 1 + x + (x^2)^(1/2)\nstep 2: applied-conditional, steps 2, value 1 + x + abs(x)\nkept conditions: 1 unknown: x != 1\nE(2) by the derivation: 5 (original: 3 + 2 = 5)\nE(-2) by the derivation: 1 (original: -1 + 2 = 1)\nat x = 1: outside the domain: x != 1 fails (the expression has the value 1)\nunder x positive: applied-conditional, value 1 + 2*x, pending 1\nx = -2 under x positive: outside the context: x positive fails at x = -2\nstep under another context: refused: the step was computed under another context: x positive (the chain uses no assumptions (every symbol real))\nstep on an absent subexpression: refused: the step was computed on (-1 + x^2)*(-1 + x)^(-1), not on -1 + x\nz / z: applied-conditional, pending 1 (z != 0)\nall chain checks passed\n"
    );
    let path = example_path("symbolic_chain.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("symbolic_chain_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn interpreter_range_loops_match_native_and_keep_their_semantics() {
    // Range loops run lazily in the interpreter: continue and break, negative and zero steps, bounds evaluated once,
    // nested break and an empty range keep their meaning, and the native build agrees.
    assert_eq!(
        interpreter_and_native_agree("interp_lazy_range.ostrin"),
        "all range checks passed\n"
    );
}

#[test]
fn interpreter_calls_match_native_and_keep_their_semantics() {
    // Calls: the positional fast path, named and default arguments, recursion, methods and closures, and the
    // evaluation order of the arguments. The native build agrees.
    assert_eq!(
        interpreter_and_native_agree("interp_calls.ostrin"),
        "all call checks passed\n"
    );
}

fn interpreter_and_native_agree_from(file: &str, dir: &std::path::Path) -> String {
    // Like interpreter_and_native_agree, but the program runs from `dir`, so it can read its data by a relative path.
    let interpreted = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .current_dir(dir)
        .args(["--run", file])
        .output()
        .expect("failed to run ostrinc");
    assert!(
        interpreted.status.success(),
        "interpreter failed on {file}: {}",
        stderr(&interpreted)
    );
    let expected = stdout(&interpreted).replace("\r\n", "\n");
    let exe = temp_artifact(&format!("{file}.exe"));
    let compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .current_dir(dir)
        .args(["--compile", "--out", &exe, file])
        .output()
        .expect("failed to run ostrinc");
    if skip_if_no_c_compiler(&compile) {
        return expected;
    }
    assert!(
        compile.status.success(),
        "compile failed for {file}: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe).current_dir(dir).output().unwrap();
    let _ = fs::remove_file(&exe);
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        expected,
        "output mismatch for {file}"
    );
    expected
}

#[test]
fn std_data_engine_reads_validates_fits_and_exports_identically_in_both_backends() {
    // A CSV experiment with quoted text, NA cells and a blank line: schema checks, missing-value policy,
    // statistics, correlation, linear and quadratic regression in physical units, residuals, sorting,
    // filtering and grouping. The reference values are checked by scripts/data-engine.test.mjs.
    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("examples");
    let output = interpreter_and_native_agree_from("data_engine.ostrin", &examples_dir);
    assert!(output.contains("rows read: 36"), "{output}");
    assert!(
        output.contains("rows with a pressure value: 32"),
        "{output}"
    );
    assert!(
        output.contains("wrong kind refused: line 2, column temperature_c: not an integer: 30.23"),
        "{output}"
    );
    assert!(
        output.contains("missing column refused: the header has no column voltage"),
        "{output}"
    );
    assert!(
        output.contains("correlation temperature-response: 0.99368810255027"),
        "{output}"
    );
}

#[test]
fn std_scientific_model_agrees_in_both_backends_and_writes_its_tables() {
    // Dimensional parameters, RK4 and RK45 from std.numeric, analytic validation and the detected convergence failure.
    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("examples");
    let output = interpreter_and_native_agree_from("scientific_model.ostrin", &examples_dir);
    assert!(output.contains("decay: 1201 RK4 nodes"), "{output}");
    assert!(output.contains("convergence failure detected"), "{output}");
    assert!(output.contains("oscillator: 2401 RK4 nodes"), "{output}");
}

#[test]
fn a_dimension_mismatch_is_refused_at_compile_time() {
    // Adding a mass to a time is a type error, reported before the program can run.
    let path = temp_artifact("dimension_mismatch.ostrin");
    fs::write(
        &path,
        "fn main() -> Void {\n    x = 2.0 kg + 1.0 s\n    print(\"unreachable\")\n}\n",
    )
    .unwrap();
    let check = run(&["--check", &path]);
    let _ = fs::remove_file(&path);
    assert!(!check.status.success(), "a mismatched sum was accepted");
    let text = format!("{}{}", stdout(&check), stderr(&check));
    assert!(!text.contains("unreachable"), "{text}");
}

#[test]
fn std_data_figures_agree_in_both_backends() {
    // The figures and the table written from the computed fits. Backend agreement covers the printed summary;
    // scripts/data-figures.test.mjs checks the written files against the exact reference.
    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("examples");
    let output = interpreter_and_native_agree_from("data_figures.ostrin", &examples_dir);
    assert!(
        output.contains("wrote data/figures/calibration_table.csv with 36 rows"),
        "{output}"
    );
    assert!(output.contains("quadratic residual sum:"), "{output}");
}

#[test]
fn std_void_payload_bindings_compile_and_agree_in_both_backends_without_leaks() {
    // A Result whose Ok payload is Void: the named binding `Ok(done)`, the wildcard `Ok(_)`, and the constructor
    // `Ok(announce())`. The native backend used to fail on the named binding and on the constructor.
    assert_eq!(
        interpreter_and_native_agree("native_void_binding.ostrin"),
        "announced\nnamed binding: passed\nnamed binding: refused\nannounced\nwildcard: passed\n"
    );
    let path = example_path("native_void_binding.ostrin");
    let report = run(&["--native-type-report", &path]);
    if skip_if_no_c_compiler(&report) {
        return;
    }
    let report_text = stdout(&report);
    assert!(report_text.contains("ast-fallback: 0"), "{report_text}");
    assert!(report_text.contains("divergences: 0"), "{report_text}");
    let exe = temp_artifact("native_void_binding_leak.exe");
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &path]);
    assert!(
        compile.status.success(),
        "compile failed: {}",
        stderr(&compile)
    );
    let native = Command::new(&exe)
        .output()
        .expect("failed to run native binary");
    let _ = fs::remove_file(&exe);
    assert!(
        String::from_utf8_lossy(&native.stderr).contains("live_allocations=0"),
        "leaked: {}",
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn std_data_reader_checks_hold_in_both_backends() {
    // RFC 4180 records spanning lines, Unicode, empty text versus missing values, refused schemas and malformed
    // quotes, CSV and TSV round trips, stable sorting and filtering, and a 3000-record round trip.
    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("examples");
    let output = interpreter_and_native_agree_from("data_io_checks.ostrin", &examples_dir);
    assert!(!output.contains("FAIL"), "{output}");
    assert!(output.ends_with("all data checks passed\n"), "{output}");
    assert_eq!(output.matches("ok: ").count(), 22, "{output}");
}

/// Runs `source` in the interpreter and, compiled, natively with leak checking.
fn run_both(name: &str, source: &str) -> (std::process::Output, std::process::Output) {
    let dir = std::env::temp_dir().join(format!("ostrin_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ostrin");
    let binary = dir.join(if cfg!(windows) { "main.exe" } else { "main" });
    std::fs::write(&file, source).unwrap();
    let interpreted = run(&["--run", file.to_str().unwrap()]);
    let compiled = run(&[
        "--compile",
        "--leak-check",
        file.to_str().unwrap(),
        "--out",
        binary.to_str().unwrap(),
    ]);
    assert!(compiled.status.success(), "{}", stderr(&compiled));
    let native = std::process::Command::new(&binary).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (interpreted, native)
}

#[test]
fn int_overflow_stops_the_program_on_both_backends() {
    let cases = [
        "print(big + 1)",
        "print(-big - 2)",
        "print(big * 2)",
        "print((-big - 1) / -1)",
        "print(-(-big - 1))",
        "print([big, 1].fold(0, fn(a, x) { a + x }))",
        "print(sum([big, 1]))",
    ];
    for (index, case) in cases.iter().enumerate() {
        let source =
            format!("fn main() -> Void {{\n    big = 9223372036854775807\n    {case}\n}}\n");
        let (interpreted, native) = run_both(&format!("overflow{index}"), &source);
        for out in [interpreted, native] {
            assert!(!out.status.success(), "{case} did not stop");
            assert!(
                stderr(&out).contains("integer overflow"),
                "{case}: {}",
                stderr(&out)
            );
        }
    }
}

#[test]
fn unknown_type_names_are_rejected() {
    let sources = [
        "record R {\n    p: Missing\n}\nfn main() -> Void {\n    print(1)\n}\n",
        "enum E {\n    A(List<Missing>)\n}\nfn main() -> Void {\n    print(1)\n}\n",
        "fn f(x: Missing) -> Int {\n    1\n}\nfn main() -> Void {\n    print(1)\n}\n",
        "fn main() -> Void {\n    xs: List<Missing> = []\n    print(xs)\n}\n",
    ];
    for (index, source) in sources.iter().enumerate() {
        let path = std::env::temp_dir().join(format!(
            "ostrin_unknown_type_{index}_{}.ostrin",
            std::process::id()
        ));
        std::fs::write(&path, source).unwrap();
        let out = run(&["--check", path.to_str().unwrap()]);
        let _ = std::fs::remove_file(&path);
        assert!(!out.status.success(), "accepted: {source}");
        assert!(stderr(&out).contains("E1048"), "{}", stderr(&out));
    }
}

#[test]
fn elements_can_be_assigned_by_index_on_both_backends() {
    let source = r#"
record Holder {
    mut items: List<String>
}
fn main() -> Void {
    mut xs = [1, 2, 3]
    xs[0] = 9
    print(xs)
    mut words = ["a", "b"]
    words[1] = words[0] + "c"
    words[0] = words[0]
    print(words)
    mut grid = [[0, 0], [0, 0]]
    grid[1][0] = 5
    print(grid)
    mut holder = Holder { items: ["z"] }
    holder.items[0] = "w" + "!"
    print(holder.items)
    mut m = ["k": 1]
    m["k"] = 2
    print(m)
    mut a = zeros([3])
    a[1] = 2.5
    print(a)
}
"#;
    let expected = "[9, 2, 3]\n[a, ac]\n[[0, 0], [5, 0]]\n[w!]\n[k: 2]\n[0, 2.5, 0]\n";
    let (interpreted, native) = run_both("index_assign", source);
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn large_maps_and_sets_stay_correct_as_they_grow() {
    // Inserting used to rebuild the whole index, so these sizes took minutes.
    let source = r#"fn main() -> Void {
    mut scores = Map<String, Int>()
    mut seen = Set<Int>()
    for i in 0 until 20000 {
        scores.set("key " + i.to_string(), i)
        seen.add(i)
        seen.add(i)
    }
    for i in 0 until 20000 {
        scores.set("key " + i.to_string(), i * 2)
    }
    scores.remove("key 7")
    seen.remove(7)
    print(scores.count())
    print(seen.count())
    print(scores.get("key 19999"))
    print(scores.contains_key("key 7"))
    print(scores.contains_key("missing"))
    print(seen.contains(8))
}
"#;
    let (interpreted, native) = run_both("large_maps", source);
    let expected = "19999\n19999\nSome(39998)\nfalse\nfalse\ntrue";
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
}

#[test]
fn undefined_names_are_rejected() {
    let dir = std::env::temp_dir().join(format!("ostrin_undefined_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ostrin");
    for (body, name) in [
        ("print(missing)", "missing"),
        ("let x: Int = 1\n    print(x)", "let"),
        ("y = var\n    print(y)", "var"),
    ] {
        std::fs::write(&file, format!("fn main() -> Void {{\n    {body}\n}}\n")).unwrap();
        let out = run(&["--check", file.to_str().unwrap()]);
        let all = format!("{}{}", stdout(&out), stderr(&out));
        assert!(!out.status.success(), "{all}");
        assert!(all.contains("OSTRIN-E1049"), "{all}");
        assert!(all.contains(&format!("Undefined name '{name}'")), "{all}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_methods_on_built_in_types_are_rejected() {
    let dir = std::env::temp_dir().join(format!("ostrin_methods_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ostrin");
    for receiver in ["1", "1.5", "true", "\"a\"", "[1]", "[\"a\": 1]", "{1}"] {
        let source = format!("fn main() -> Void {{\n    x = {receiver}\n    x.nope()\n}}\n");
        std::fs::write(&file, source).unwrap();
        let out = run(&["--check", file.to_str().unwrap()]);
        let all = format!("{}{}", stdout(&out), stderr(&out));
        assert!(!out.status.success(), "{receiver}: {all}");
        assert!(all.contains("OSTRIN-E1042"), "{receiver}: {all}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn integer_arrays_compile_without_any_float_array() {
    let source = r#"fn main() -> Void {
    a = array([1, 2, 3, 4])
    print(a + a)
    print(a * 2)
    print(a.sum())
    print(a.mean())
    print(a.dot(a))
    print(a > 2)
    print(arange(0, 3))
}
"#;
    let (interpreted, native) = run_both("int_arrays", source);
    let expected = "[2, 4, 6, 8]\n[2, 4, 6, 8]\n10\n2.5\n30\n[false, false, true, true]\n[0, 1, 2]";
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
}

#[test]
fn strings_interpolate_expressions_on_both_backends() {
    let source = r#"fn main() -> Void {
    name = "Ana"
    n = 3
    xs = [1, 2]
    print("hola ${name}, ${n} y ${n * 2 + 1}")
    print("${xs} ${xs.map(fn(v) { v * 10 })} ${true}")
    print("${"anidado ${n}"}!")
    print("literal \${n} {n} $n $")
    print("${if n > 2 { "si" } else { "no" }}".length())
}
"#;
    let (interpreted, native) = run_both("interpolation", source);
    let expected = "hola Ana, 3 y 7\n[1, 2] [10, 20] true\nanidado 3!\nliteral ${n} {n} $n $\n2";
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
}

#[test]
fn native_variants_keep_the_temporary_values_they_are_built_from() {
    // The payload used to be released right after construction.
    let source = r#"enum E { W(xs: List<Int>) N }
fn main() -> Void {
    x = W([1])
    print("${x} ${x}")
    print(W([2]).to_string())
    for i in 0 until 100 {
        y = W([i])
        s = "${y} ${W([i])}"
    }
    print(x)
}
"#;
    let (interpreted, native) = run_both("variant_temporaries", source);
    let expected = "W(xs: [1]) W(xs: [1])\nW(xs: [2])\nW(xs: [1])";
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn reused_call_frames_do_not_leak_values_between_calls() {
    // A finished call's frame is reused by the next one, unless a closure still holds it.
    let source = r#"fn adder(n: Int) -> fn(Int) -> Int {
    fn(x) { x + n }
}
fn twice(n: Int) -> Int {
    if n > 0 {
        doubled = n * 2
        return doubled
    }
    0
}
fn fib(n: Int) -> Int {
    if n < 2 { return n }
    fib(n - 1) + fib(n - 2)
}
fn main() -> Void {
    one = adder(1)
    ten = adder(10)
    print(twice(4))
    print(twice(0))
    print(one(5))
    print(ten(5))
    print(fib(15))
}
"#;
    let (interpreted, native) = run_both("frame_reuse", source);
    let expected = "8\n0\n6\n15\n610";
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
}

#[test]
fn weak_references_break_cycles_on_both_backends() {
    let source = r#"record Node {
    name: String
    mut children: List<Node>
    mut parent: Option<Weak<Node>>
}
fn parent_name(n: Node) -> String {
    match n.parent.then(fn(w) { w.upgrade() }) {
        Some(p) => p.name,
        None => "none",
    }
}
fn build() -> Node {
    root = Node { name: "r", children: [], parent: None }
    child = Node { name: "c", children: [], parent: Some(Weak(root)) }
    root.children.push(child)
    print(parent_name(child))
    child
}
fn bad(n: Int) -> Result<Int, String> {
    Err("bad ${n}")
}
fn main() -> Void {
    orphan = build()
    print(parent_name(orphan))
    for i in 0 until 50 {
        a = Node { name: "a", children: [], parent: None }
        b = Node { name: "b", children: [], parent: Some(Weak(a)) }
        a.children.push(b)
    }
    keep = Node { name: "k", children: [], parent: None }
    w = Weak(keep)
    print("${w} ${w.upgrade().is_some()}")
    gone = Weak(Node { name: "t", children: [], parent: None })
    print(gone.upgrade().is_some())
    mut last = Weak(keep)
    for i in 0 until 3 {
        inner = Node { name: "i", children: [], parent: None }
        print(last.upgrade().is_some())
        last = Weak(inner)
    }
    print(w.upgrade().map(fn(n) { n.name }))
    f = fn(x) { x + 1 }
    print(f(1))
    print(f)
    failed = bad(1)
    for i in 0 until 2 {
        x = failed.map(fn(v) { v + 1 })
        print(x)
    }
    print(bad(2).then(fn(v) { bad(v) }))
}
"#;
    let (interpreted, native) = run_both("weak_refs", source);
    let expected = "r\nnone\nWeak<Node> true\nfalse\ntrue\nfalse\nfalse\nSome(k)\n2\n<function>\nErr(bad 1)\nErr(bad 1)\nErr(bad 2)";
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn weak_references_reject_misuse() {
    let source = "record N { id: Int }\nfn main() -> Void {\n    n = N { id: 1 }\n    a = Weak(1)\n    print(Weak(n) == Weak(n))\n    c = channel<Weak<N>>()\n    w = Weak(n)\n    spawn { w.upgrade() }\n    w.get()\n}\n";
    let path =
        std::env::temp_dir().join(format!("ostrin_weak_errors_{}.ostrin", std::process::id()));
    std::fs::write(&path, source).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args(["--check", path.to_str().unwrap()])
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(!out.status.success(), "{text}");
    assert_eq!(text.matches("E1058").count(), 4, "{text}");
    assert!(text.contains("no method 'get'"), "{text}");
    // Showing a weak element still reads it, so an index past the end fails on both backends.
    let source = "record N {\n    id: Int\n}\nfn main() -> Void {\n    n = N { id: 1 }\n    ws = [Weak(n)]\n    print(ws[5])\n}\n";
    let (interpreted, native) = run_both("weak_index", source);
    assert!(!interpreted.status.success());
    assert!(!native.status.success());
    assert!(
        stderr(&native).contains("index out of bounds"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn records_and_enums_that_hold_weak_references_stay_in_their_task() {
    let source = "record Node {\n    id: Int\n    parent: Option<Weak<Node>>\n}\nrecord Tree {\n    root: Node\n}\nenum Link {\n    Back(Tree)\n    Nothing\n}\nfn main() -> Void {\n    root = Node { id: 1, parent: None }\n    link = Back(Tree { root: root })\n    nodes = channel<List<Node>>()\n    links = channel<Link>()\n    seen = spawn { link }\n    made = spawn { Node { id: 2, parent: None } }\n    fine = spawn { 1 + 1 }\n}\n";
    let path =
        std::env::temp_dir().join(format!("ostrin_weak_holders_{}.ostrin", std::process::id()));
    std::fs::write(&path, source).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args(["--check", path.to_str().unwrap()])
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(!out.status.success(), "{text}");
    assert_eq!(text.matches("E1058").count(), 5, "{text}");
    assert!(text.contains("'link' holds a weak reference"), "{text}");
    assert!(text.contains("cannot be returned from 'spawn'"), "{text}");
    // A type parameter named like a record that holds a weak reference is not that record.
    let source = "record T {\n    parent: Option<Weak<T>>\n}\nrecord Box<T> {\n    value: T\n}\nenum Maybe<T> {\n    Just(T)\n    Empty\n}\nfn main() -> Void {\n    numbers = channel<Option<Int>>()\n    boxes = channel<Box<Int>>()\n    maybes = channel<Maybe<Int>>()\n    boxed = Box { value: 1 }\n    task = spawn { boxed }\n}\n";
    let (interpreted, native) = run_both("weak_generic_names", source);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert!(native.status.success(), "{}", stderr(&native));
}

#[test]
fn chars_behave_the_same_on_both_backends() {
    let source = r#"record Cell {
    mark: Char
}

enum Token {
    Letter(Char)
    End
}

fn first<T>(xs: List<T>) -> T {
    xs[0]
}

fn upper(c: Char) -> Bool {
    c >= 'A' and c <= 'Z'
}

fn main() -> Void {
    c = 'a'
    enie = 'ñ'
    print(c)
    print("letras ${c} y ${enie}")
    print(c == 'a')
    print(c != 'b')
    print('a' < 'b')
    print(enie > 'z')
    print(upper('Q'))
    letters = ['x', 'y']
    print(letters)
    print(first(letters))
    print(Cell { mark: 'z' }.mark)
    t = Letter('k')
    print(match t {
        Letter(x) => x,
        End => '.',
    })
    print(match c {
        'a' => 1,
        _ => 2,
    })
    mut seen = Set<Char>()
    seen.add('a')
    seen.add('a')
    seen.add('ñ')
    print(seen.count())
    print(seen.contains('ñ'))
    mut counts = Map<Char, Int>()
    counts.set('a', 3)
    print(counts.get('a'))
    print(hash('a') == hash('a'))
    print(hash('a'))
    ch = channel<Char>()
    ch.send('q')
    print(ch.receive())
}
"#;
    let expected = r#"a
letras a y ñ
true
true
true
true
true
[x, y]
x
z
k
1
2
true
Some(3)
true
4953267810257967366
Some(q)"#;
    let (interpreted, native) = run_both("chars", source);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn the_nul_character_is_refused_by_the_native_backend_instead_of_lost() {
    let path = std::env::temp_dir().join(format!("ostrin_nul_{}.ostrin", std::process::id()));
    std::fs::write(&path, "fn main() -> Void {\n    print('\\u{0}' < 'a')\n}\n").unwrap();
    let ostrinc = |flag: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_ostrinc"))
            .args([flag, path.to_str().unwrap()])
            .output()
            .unwrap()
    };
    let interpreted = ostrinc("--run");
    let native = ostrinc("--emit-c");
    let _ = std::fs::remove_file(&path);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim(), "true");
    assert!(!native.status.success());
    assert!(
        stderr(&native).contains("cannot represent the NUL character"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn string_chars_walk_a_text_on_both_backends() {
    let source = r#"fn shift(c: Char) -> Char {
    if c == 'a' { 'b' } else { c }
}

fn main() -> Void {
    text = "año ☀ a"
    letters = text.chars()
    print(letters)
    print(letters.length())
    for c in text.chars() {
        print(c)
    }
    mut n = 0
    for c in letters {
        if c == 'a' { n = n + 1 }
    }
    print(n)
    print(letters.join(""))
    print(letters.join("-"))
    print("".chars().length())
    print(shift(letters[0]))
}
"#;
    let expected = r#"[a, ñ, o,  , ☀,  , a]
7
a
ñ
o
 
☀
 
a
2
año ☀ a
a-ñ-o- -☀- -a
0
b"#;
    let (interpreted, native) = run_both("string_chars", source);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn read_file_accepts_and_refuses_the_same_bytes_on_both_backends() {
    let cases: [(&str, &[u8], bool); 7] = [
        ("multibyte", "h\u{e9} \u{20ac} \u{1f600}".as_bytes(), true),
        ("stray", &[0x80, 0x61, 0x62], false),
        ("overlong", &[0xC0, 0xAF], false),
        ("overlong3", &[0xE0, 0x80, 0x80], false),
        ("surrogate", &[0xED, 0xA0, 0x80], false),
        ("too_large", &[0xF4, 0x90, 0x80, 0x80], false),
        ("truncated", &[0x61, 0xE2, 0x82], false),
    ];
    for (name, bytes, valid) in cases {
        let data =
            std::env::temp_dir().join(format!("ostrin_utf8_{name}_{}.bin", std::process::id()));
        std::fs::write(&data, bytes).unwrap();
        let source = format!(
            "fn main() -> Void {{\n    print(match read_file(\"{}\") {{\n        Ok(text) => \"ok ${{text.chars().length()}}\",\n        Err(e) => \"err ${{e}}\",\n    }})\n}}\n",
            data.display().to_string().replace('\\', "/")
        );
        let (interpreted, native) = run_both(&format!("utf8_{name}"), &source);
        let _ = std::fs::remove_file(&data);
        assert!(native.status.success(), "{name}: {}", stderr(&native));
        assert_eq!(
            stdout(&interpreted),
            stdout(&native).replace("\r\n", "\n"),
            "{name}"
        );
        assert_eq!(stdout(&native).starts_with("ok "), valid, "{name}");
        assert!(
            stderr(&native).contains("live_allocations=0"),
            "{name}: {}",
            stderr(&native)
        );
    }
}

#[test]
fn native_match_on_a_named_value_leaves_it_alive() {
    let source = r#"record R { name: String }

fn make() -> Option<R> { Some(R { name: "r" + "s" }) }

fn main() -> Void {
    r: Result<Int, String> = Err("p" + "q")
    for i in 0 until 3 {
        print(match r {
            Ok(n) => "ok ${n}",
            Err(e) => "err ${e}",
        })
        print(match r {
            Ok(_) => "ok",
            Err(e) => e,
        })
        print(match make() {
            Some(v) => v,
            None => R { name: "none" },
        }.name)
        kept = "k" + "l"
        print("${kept} ${kept}")
        print(kept)
    }
}
"#;
    let (interpreted, native) = run_both("match_named_alive", source);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&interpreted), stdout(&native).replace("\r\n", "\n"));
    assert_eq!(
        stdout(&native).lines().take(5).collect::<Vec<_>>(),
        ["err pq", "pq", "rs", "kl kl", "kl"]
    );
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn native_wrapper_methods_leave_the_receiver_its_payload() {
    // The interpolation keeps `main` on the fallback generator, where these calls used to share the payload.
    let source = r#"fn mk() -> Result<String, Int> { Ok("a" + "b") }

fn main() -> Void {
    s = "s"
    print("${s}")
    r: Result<String, Int> = Ok("c" + "d")
    print(match r.ok() {
        Some(_) => 1,
        None => 0,
    })
    print(r.ok())
    print(r.unwrap())
    print(r.unwrap())
    print(r.unwrap_or("q"))
    print(mk().unwrap())
    o: Option<String> = Some("k" + "l")
    print(o.ok_or(1))
    print(o.ok_or(2))
    print(mk().ok().ok_or("e" + "f"))
    n: Option<Int> = None
    e = "g" + "h"
    print(n.ok_or(e))
    print((spawn_scope { "i" + "j" }).to_string())
    z = "y" + "z"
    print(r)
    print(o)
    print(e)
    print(z)
}
"#;
    let (interpreted, native) = run_both("wrapper_methods_keep_payload", source);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&interpreted), stdout(&native).replace("\r\n", "\n"));
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn native_runs_a_discarded_call_once() {
    // The release of an unused result used to evaluate the call again. The interpolation keeps `main`
    // on the fallback generator.
    let source = r#"fn opt() -> Option<String> {
    print("opt")
    Some("a" + "b")
}

fn res() -> Result<String, String> {
    print("res")
    Ok("c" + "d")
}

fn main() -> Void {
    q = "q"
    print("${q}")
    opt()
    res()
    print("end")
}
"#;
    let (interpreted, native) = run_both("discarded_call_once", source);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&interpreted), stdout(&native).replace("\r\n", "\n"));
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn native_releases_values_made_for_one_use() {
    let source = r#"fn s() -> String { "a" + "b" }

fn list() -> List<String> { [s(), "c" + "d"] }

fn first(q: String) -> String {
    for it in list() {
        return it + q
    }
    "none"
}

fn main() -> Void {
    q = "q"
    print("${q}")
    for it in list() {
        print(it)
        break
    }
    print(first(q))
    print(s() == s())
    print(s() != q)
    print(s() < s())
    mut m = Map<String, String>()
    m.set(s(), s())
    m.set(s(), "e" + "f")
    print(m.get(s()))
    print(m.contains_key(s()))
    print(m.remove(s()))
    mut t = Set<String>()
    t.add(s())
    print(t.contains(s()))
    t.remove(s())
    print(t.count())
}
"#;
    let (interpreted, native) = run_both("values_made_for_one_use", source);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&interpreted), stdout(&native).replace("\r\n", "\n"));
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn native_list_combinators_keep_their_own_references() {
    // The interpolation keeps `main` on the fallback generator.
    let source = r#"fn s() -> String { "a" + "b" }

fn list() -> List<String> { [s(), "c" + "d"] }

fn main() -> Void {
    q = "q"
    print("${q}")
    l = list()
    x = s() + "x"
    mut m = Map<Int, Option<String>>()
    m.set(1, l.find(fn(v) { true }))
    m.remove(1)
    print(l.find(fn(v) { true }))
    print(l.map(fn(v) { v }))
    print(l.map(fn(v) { x }))
    print(l.map(fn(v) { v + "!" }))
    print(l.fold(x, fn(a, v) { v }))
    print(l.fold(x, fn(a, v) { a }))
    print(l.fold("", fn(a, v) { a + v }))
    print(list().find(fn(v) { true }))
    print(list().map(fn(v) { v }).any(fn(v) { true }))
    w = s() + "w"
    print(l)
    print(x)
    print(w)
}
"#;
    let (interpreted, native) = run_both("combinators_keep_references", source);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&interpreted), stdout(&native).replace("\r\n", "\n"));
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn int_operators_answer_and_overflow_the_same_on_both_backends() {
    // The interpreter has a short path for two `Int`s; its answers and its errors must not change.
    let source = r#"fn show(a: Int, b: Int) -> Void {
    print("${a + b} ${a - b} ${a * b} ${a / b} ${a % b}")
    print("${a < b} ${a > b} ${a <= b} ${a >= b} ${a == b} ${a != b}")
}

fn main() -> Void {
    show(7, 3)
    show(0 - 7, 3)
    show(5, 5)
    big = 9223372036854775807
    print(big + 1)
}
"#;
    let (interpreted, native) = run_both("int_operators", source);
    assert!(!interpreted.status.success());
    assert!(!native.status.success());
    assert_eq!(stdout(&interpreted), stdout(&native).replace("\r\n", "\n"));
    assert!(
        stderr(&interpreted).contains("overflow"),
        "{}",
        stderr(&interpreted)
    );
}

/// Small blocks are recycled, so a new value can land where a released one was: it must not see old contents.
#[test]
fn recycled_native_blocks_carry_nothing_over() {
    let (interpreted, native) = run_both(
        "recycled_native_blocks",
        r#"record Small {
    a: Int
}

record Wide {
    a: Int
    b: Float
    name: String
    next: Option<Small>
}

fn small(i: Int) -> Small {
    Small { a: i }
}

fn wide(i: Int) -> Wide {
    Wide { a: i, b: 0.5, name: "n" + i.to_string(), next: Some(small(i + 1)) }
}

fn main() -> Void {
    kept = wide(7)
    mut total = 0
    for i in 0 until 5000 {
        w = wide(i)
        mut seen = Map<Int, Int>()
        seen.set(i, i)
        mut fresh = Set<String>()
        total = total + w.a + w.name.length() + seen.count() + fresh.count()
        match w.next {
            Some(s) => {
                total = total + s.a
            },
            None => print("lost"),
        }
    }
    mut many = [small(0)]
    for i in 1 until 6000 {
        many.push(small(i))
    }
    print(total)
    print(many[5999].a)
    print(kept.name)
}
"#,
    );
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(
        stdout(&native).replace("\r\n", "\n"),
        stdout(&interpreted).replace("\r\n", "\n")
    );
    assert!(stdout(&interpreted).contains("n7"));
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

/// A record literal must name a declared record and give each field once, with a value of its type.
#[test]
fn record_literals_are_checked_against_their_declaration() {
    let cases = [
        ("P { x: 1 }", "OSTRIN-E1061", "Record 'P' is missing 'z'."),
        (
            "P { x: 1, z: 2, y: 3 }",
            "OSTRIN-E1043",
            "Type 'P' has no field 'y'.",
        ),
        (
            "P { x: 1, x: 2, z: 3 }",
            "OSTRIN-E1061",
            "Field 'x' is given more than once in 'P'.",
        ),
        (
            "P { x: \"a\", z: 2 }",
            "OSTRIN-E1041",
            "Field 'P.x' expects 'Int', got 'String'.",
        ),
        (
            "P { x: 1.5, z: 2 }",
            "OSTRIN-E1041",
            "Field 'P.x' expects 'Int', got 'Float'.",
        ),
        (
            "Box<Int> { other: 1 }",
            "OSTRIN-E1061",
            "Record 'Box' is missing 'item'.",
        ),
        (
            "Missing { x: 1 }",
            "OSTRIN-E1049",
            "Undefined record 'Missing'.",
        ),
        (
            "A(n: 1, nope: 2)",
            "OSTRIN-E1061",
            "Constructor 'A' has no field 'nope'.",
        ),
        (
            "A(1, n: 2)",
            "OSTRIN-E1061",
            "Constructor 'A' receives the same field more than once.",
        ),
    ];
    for (index, (literal, code, message)) in cases.iter().enumerate() {
        let file = temp_source(
            &format!("record-literal-{index}.ostrin"),
            &format!(
                "record P {{\n    x: Int\n    z: Int\n    name: String = \"d\"\n}}\n\nrecord Box<T> {{\n    item: T\n}}\n\nenum E {{\n    A(n: Int, s: String)\n}}\n\nfn main() -> Void {{\n    value = {literal}\n    print(\"built\")\n}}\n"
            ),
        );
        let out = run(&["--check", &file]);
        let all = format!("{}{}", stdout(&out), stderr(&out));
        assert!(!out.status.success(), "{literal} was accepted");
        assert!(
            all.contains(code) && all.contains(message),
            "{literal}: {all}"
        );
        let _ = fs::remove_file(file);
    }
}

/// A default has the field's type, cannot build its own record without end, and never picks up a local variable.
#[test]
fn record_defaults_that_cannot_work_are_rejected() {
    let cases = [
        (
            "x: Int = \"a\"",
            "print(1)",
            "Default value for 'P.x' expects 'Int', got 'String'.",
        ),
        (
            "x: List<P> = [P { y: 2 }]",
            "p = P { y: 1 }",
            "builds another 'P', without end",
        ),
        (
            "x: Int = base()",
            "base = 3\n    p = P { y: base }",
            "a local variable hides",
        ),
    ];
    for (index, (field, body, message)) in cases.iter().enumerate() {
        let file = temp_source(
            &format!("record-default-{index}.ostrin"),
            &format!("record P {{\n    {field}\n    y: Int\n}}\n\nfn base() -> Int {{\n    4\n}}\n\nfn main() -> Void {{\n    {body}\n}}\n"),
        );
        let out = run(&["--check", &file]);
        let all = format!("{}{}", stdout(&out), stderr(&out));
        assert!(!out.status.success(), "{field} was accepted");
        assert!(all.contains(message), "{field}: {all}");
        let _ = fs::remove_file(file);
    }
}

/// Only a name the default leaves free can clash with a local, also in a record built by another default.
#[test]
fn record_defaults_keep_the_names_of_their_declaration() {
    let program = |body: &str| {
        r#"record Inner {
    y: Int
    x: Int = base()
}

record Outer {
    id: Int
    inner: Inner = Inner { y: 1 }
    f: fn(Int) -> Int = fn(x) { x + 1 }
}

fn base() -> Int {
    4
}

fn main() -> Void {
    {body}
}
"#
        .replace("{body}", body)
    };
    let (interpreted, native) = run_both(
        "record_defaults_own_names",
        &program("x = 5\n    o = Outer { id: x }\n    print(o.inner.x + o.id)\n    g = o.f\n    print(g(1))"),
    );
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        "9\n2\n",
        "{}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&native).replace("\r\n", "\n"), "9\n2\n");

    let file = temp_source(
        "record-default-nested.ostrin",
        &program("base = fn() { 9 }\n    o = Outer { id: base() }\n    print(o.inner.x)"),
    );
    let out = run(&["--check", &file]);
    let all = format!("{}{}", stdout(&out), stderr(&out));
    assert!(
        !out.status.success(),
        "a local took the place of a function in a default"
    );
    assert!(
        all.contains("The default of field 'Inner.x' uses 'base'"),
        "{all}"
    );
    let _ = fs::remove_file(file);
}

/// Defaults may be left out, and named constructor arguments may come in any order. The native backend used to
/// ignore defaults and leave the field zeroed.
#[test]
fn record_defaults_and_named_constructor_arguments_agree_on_both_backends() {
    let (interpreted, native) = run_both(
        "record_defaults_named_arguments",
        r#"record P {
    x: Int
    name: String = "default"
}

record Inner {
    n: Int = 4
    f: Float = 2.5
}

record Outer {
    id: Int
    b: UInt8 = 200
    tags: List<String> = [tag(), "b"]
    inner: Inner = Inner { n: 9 }
    opt: Option<Int> = None
}

record Box<T> {
    item: T
    name: String = "box"
}

enum E {
    A(n: Int, s: String)
}

fn tag() -> String {
    "a"
}

fn main() -> Void {
    p = P { x: 1 }
    print("${p.x} ${p.name}")
    q = P { name: "given", x: 2 }
    print("${q.x} ${q.name}")
    e = A(s: "text", n: 7)
    match e {
        A(n: n, s: s) => print("${n} ${s}"),
    }
    o = Outer { id: 1 }
    print("${o.b} ${o.tags} ${o.inner.n} ${o.inner.f} ${o.opt}")
    print("${Box { item: 3 }.name} ${Box<String> { item: "s" }.item}")
    print(Inner { f: 1.5, n: 2 })
}
"#,
    );
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert!(native.status.success(), "{}", stderr(&native));
    let expected =
        "1 default\n2 given\n7 text\n200 [a, b] 9 2.5 None\nbox s\nInner { n: 2, f: 1.5 }\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

/// Every fix in the JSON output can be applied as it is: doing only that must turn this program, written with
/// habits from other languages, into one that runs.
#[test]
fn json_fixes_repair_a_program_written_with_foreign_habits() {
    let file = temp_source(
        "json-fixes.ostrin",
        r#"record Person {
    name: String
    age: Int
}

fn total_age(people: List<Person>) -> Int {
    mut total = 0
    for p in people {
        total = totel + p.agee
    }
    total
}

fn main() -> Void {
    let people = [Person { nme: "Ana", age: 31 }, Persn { name: "Luis", age: 28 }]
    var words = ["b"]
    words.append("a")
    println(total_age(people))
    println(people.len())
    println("a.upper".upper())
    println(words.lenght())
}
"#,
    );
    let number = |text: &str, key: &str| -> usize {
        let from = text.find(&format!("\"{key}\":")).unwrap() + key.len() + 3;
        let digits: String = text[from..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().unwrap()
    };
    for _ in 0..3 {
        let report = stdout(&run(&["--check", "--json", &file]));
        let mut edits: Vec<(usize, usize, usize, String)> = report
            .lines()
            .filter_map(|line| line.split_once("\"fix\":"))
            .map(|(_, fix)| {
                let (_, text) = fix.split_once("\"replacement\":\"").unwrap();
                let text = text.split('"').next().unwrap().to_string();
                (
                    number(fix, "line"),
                    number(fix, "column"),
                    number(fix, "end_column"),
                    text,
                )
            })
            .collect();
        edits.sort();
        edits.dedup();
        let mut lines: Vec<String> = fs::read_to_string(&file)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        for (line, column, end, text) in edits.into_iter().rev() {
            lines[line - 1].replace_range(column - 1..end - 1, &text);
        }
        fs::write(&file, lines.join("\n") + "\n").unwrap();
    }
    let out = run(&["--run", &file]);
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert_eq!(stdout(&out).replace("\r\n", "\n"), "59\n2\nA.UPPER\n2\n");
    let _ = fs::remove_file(file);
}

/// The text output says where each error is, and only suggests a name when one is clearly meant.
#[test]
fn type_errors_show_their_place_and_unclear_names_get_no_suggestion() {
    let file = temp_source(
        "error-place.ostrin",
        "fn main() -> Void {\n    print(zebra)\n    print(1.lenght())\n}\n",
    );
    let text = stderr(&run(&["--check", &file]));
    assert!(text.contains("Undefined name 'zebra'.\n"), "{text}");
    assert!(text.contains("error-place.ostrin:2:11"), "{text}");
    assert!(!text.contains("Did you mean"), "{text}");
    let json = stdout(&run(&["--check", "--json", &file]));
    assert!(!json.contains("\"fix\""), "{json}");
    let _ = fs::remove_file(file);
}

/// The guide for language models is only useful while it is true: every program in it runs on both backends and
/// prints what the guide says. The website serves the same text.
#[test]
fn every_program_in_the_agent_guide_prints_what_it_says() {
    let out = run(&["--guide"]);
    assert!(out.status.success());
    let guide = stdout(&out).replace("\r\n", "\n");
    let site = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../website/llms.txt");
    let published = fs::read_to_string(site).unwrap().replace("\r\n", "\n");
    assert!(
        guide == published,
        "website/llms.txt and compiler/src/agent_guide.md differ"
    );

    let mut programs = 0;
    for (index, section) in guide.split("```ostrin\n").skip(1).enumerate() {
        let (source, rest) = section.split_once("```\n").unwrap();
        let (_, expected) = rest
            .split_once("Output:\n\n```text\n")
            .unwrap_or_else(|| panic!("program {index} shows no output"));
        let expected = expected.split_once("```").unwrap().0;
        let (interpreted, native) = run_both(&format!("agent_guide_{index}"), source);
        let shown = stdout(&interpreted).replace("\r\n", "\n");
        assert_eq!(shown, expected, "{source}\n{}", stderr(&interpreted));
        assert_eq!(stdout(&native).replace("\r\n", "\n"), expected, "{source}");
        programs += 1;
    }
    assert!(programs >= 6, "the guide lost its programs");
}

/// `7 as Float / 2.0` used to read `Float / 2.0` as a unit and stop at run time, after passing the check.
#[test]
fn arithmetic_goes_on_after_a_numeric_conversion() {
    let (interpreted, native) = run_both(
        "arithmetic_after_conversion",
        r#"fn main() -> Void {
    a = 7
    b = 2
    print(a as Float / 2.0)
    print(a as Float / b as Float)
    print(a + b as Float)
    print(a as Float * 2.0 + b as Float - 1.0)
    print(3.9 as Int + 1)
    print(36 km / 2 h as m/s)
    print(a as Float > 6.5 and b as Float < 3.0)
}
"#,
    );
    let expected = "3.5\n3.5\n9\n15\n4\n5 m/s\ntrue\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);

    let file = temp_source(
        "as-number.ostrin",
        "fn main() -> Void {\n    print(3 as 4)\n}\n",
    );
    let text = stderr(&run(&["--check", &file]));
    assert!(
        text.contains("'as' expects a unit or a numeric type"),
        "{text}"
    );
    let _ = fs::remove_file(file);
}

/// Talks to `ostrinc --mcp` the way a coding agent does: one JSON-RPC message per line.
#[test]
fn mcp_server_checks_runs_tests_and_formats() {
    use std::io::Write;
    let folder = std::env::temp_dir().join(format!("ostrin_mcp_test_{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let on_disk = folder.join("disk.ostrin");
    fs::write(&on_disk, "fn main() -> Void {\n    print(\"disk\")\n}\n").unwrap();
    let on_disk = on_disk.display().to_string().replace('\\', "/");
    let call = |id: usize, tool: &str, arguments: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{tool}","arguments":{arguments}}}}}"#
        )
    };
    let requests = [
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#.to_string(),
        call(2, "ostrin_check", r#"{"source":"fn main() -> Void {\n    prnt(1)\n}\n"}"#),
        call(3, "ostrin_run", r#"{"source":"fn main() -> Void {\n    print(6 * 7)\n}\n"}"#),
        call(4, "ostrin_run", r#"{"source":"fn main() -> Void {\n    while true {\n    }\n}\n","timeout_seconds":1}"#),
        call(5, "ostrin_test", r#"{"source":"fn test_no() -> Void {\n    assert(1 == 2)\n}\n"}"#),
        call(6, "ostrin_format", r#"{"source":"fn main() -> Void {\nprint(1)\n}\n"}"#),
        call(7, "ostrin_run", &format!(r#"{{"path":"{on_disk}"}}"#)),
        call(8, "ostrin_run", r#"{"path":"no-such-file.ostrin"}"#),
        call(9, "ostrin_nope", "{}"),
        call(10, "ostrin_guide", "{}"),
        "not json".to_string(),
        r#"{"jsonrpc":"2.0","id":11,"method":"resources/list"}"#.to_string(),
    ];
    let mut server = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .arg("--mcp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    server
        .stdin
        .take()
        .unwrap()
        .write_all((requests.join("\n") + "\n").as_bytes())
        .unwrap();
    let out = server.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = stdout(&out);
    let replies: Vec<&str> = text.lines().collect();
    // Everything but the notification is answered, in order.
    assert_eq!(replies.len(), requests.len() - 1, "{text}");
    let expect = |index: usize, parts: &[&str]| {
        for part in parts {
            assert!(
                replies[index].contains(part),
                "reply {index} lacks {part}: {}",
                replies[index]
            );
        }
    };
    expect(
        0,
        &["\"protocolVersion\":\"2025-03-26\"", "\"name\":\"ostrin\""],
    );
    expect(
        1,
        &[
            "ostrin_guide",
            "ostrin_check",
            "ostrin_run",
            "ostrin_test",
            "ostrin_format",
            "inputSchema",
        ],
    );
    expect(
        2,
        &[
            "Did you mean 'print'?",
            "\\\"fix\\\"",
            "\\\"file\\\":\\\"input.ostrin\\\"",
            "\"isError\":false",
        ],
    );
    expect(3, &["exit code 0", "42"]);
    expect(4, &["Stopped after 1 s"]);
    expect(5, &["exit code 1", "test_no"]);
    expect(6, &["    print(1)"]);
    expect(7, &["exit code 0", "disk"]);
    expect(8, &["there is no file", "\"isError\":true"]);
    expect(9, &["unknown tool 'ostrin_nope'", "\"error\""]);
    expect(10, &["## Work loop"]);
    expect(11, &["-32700"]);
    expect(12, &["-32601", "\"id\":11"]);
    let _ = fs::remove_dir_all(&folder);
}

/// A module's types can be written with the module's name everywhere a type or a record literal goes.
#[test]
fn types_and_records_can_name_their_module() {
    let folder = std::env::temp_dir().join(format!("ostrin_qualified_{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("geo.ostrin"),
        r#"pub enum Kind {
    Red
    Mix(n: Int)
}

pub record Box<T> {
    pub v: T
    pub n: Int = 2
}

pub record Shape {
    pub side: Int
    pub tag: String = "s"
}

pub trait Area {
    fn area(self) -> Int
}

record Secret {
    x: Int
}
"#,
    )
    .unwrap();
    let main = folder.join("main.ostrin");
    fs::write(
        &main,
        r#"import geo
import geo as g

record Mine {
    k: geo.Kind
    s: g.Shape
}

impl geo.Area for Mine {
    fn area(self) -> Int {
        self.s.side * self.s.side
    }
}

fn total<T: geo.Area>(x: T) -> Int {
    x.area()
}

fn show(d: dyn geo.Area) -> Int {
    d.area()
}

fn first(l: List<geo.Shape>) -> g.Shape {
    l[0]
}

fn main() -> Void {
    s = geo.Shape { side: 3 }
    print("${s.side} ${s.tag}")
    b = geo.Box<Int> { v: 4 }
    c = geo.Box<Int>(v: 5)
    d = g.Box<Int>(6, 7)
    print(b.v + b.n + c.v + c.n + d.v + d.n)
    mine = Mine { k: geo.Mix(8), s: s }
    print(total(mine) + show(mine))
    print(first([s, g.Shape { side: 9 }]).side)
    match mine.k {
        Mix(n) => print(n),
        Red => print(0),
    }
    if s.side < b.v {
        print("less")
    }
}
"#,
    )
    .unwrap();
    let path = main.display().to_string();
    let expected = "3 s\n26\n18\n3\n8\nless\n";
    let interpreted = run(&["--run", &path]);
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        expected,
        "{}",
        stderr(&interpreted)
    );
    let program = folder.join("main.exe").display().to_string();
    let compiled = run(&["--compile", &path, "--out", &program]);
    assert!(compiled.status.success(), "{}", stderr(&compiled));
    let native = Command::new(&program).output().unwrap();
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);

    // A bound on a method or on a trait names its module too.
    fs::write(
        &main,
        r#"import geo

record Mine {
    s: Int
}

impl geo.Area for Mine {
    fn area(self) -> Int { self.s * self.s }
}

record Meter {
    z: Int
}

impl Meter {
    fn total<T: geo.Area>(self, x: T) -> Int { x.area() + self.z }
}

trait Twice {
    fn twice<T: geo.Area>(self, x: T) -> Int { x.area() * 2 }
}

impl Twice for Meter {}

trait Weigher<T: geo.Area> {
    fn weigh(self, x: T) -> Int { x.area() * 3 }
}

impl Weigher<Mine> for Meter {}

fn main() -> Void {
    m = Meter { z: 1 }
    print(m.total(Mine { s: 3 }))
    print(m.twice(Mine { s: 3 }))
    print(m.weigh(Mine { s: 3 }))
}
"#,
    )
    .unwrap();
    let bounds = run(&["--run", &path]);
    assert_eq!(
        stdout(&bounds).replace("\r\n", "\n"),
        "10\n18\n27\n",
        "{}",
        stderr(&bounds)
    );

    for (value, message) in [
        ("nope.Shape { side: 1 }", "does not import"),
        ("geo.Nope { x: 1 }", "Module 'geo' has no 'Nope'"),
        ("geo.Secret { x: 1 }", "'Secret' is private to module 'geo'"),
    ] {
        fs::write(
            &main,
            format!("import geo\n\nfn main() -> Void {{\n    x = {value}\n}}\n"),
        )
        .unwrap();
        let out = run(&["--check", &path]);
        let all = format!("{}{}", stdout(&out), stderr(&out));
        assert!(
            !out.status.success() && all.contains(message),
            "{value}: {all}"
        );
    }
    let _ = fs::remove_dir_all(&folder);
}

/// `List<T>()` is the empty list, as `Map<K, V>()` and `Set<T>()` are for theirs.
#[test]
fn an_empty_list_can_be_written_with_its_type() {
    let (interpreted, native) = run_both(
        "empty_list_constructor",
        r#"record Bag<T> {
    items: List<T>
}

fn fresh<T>(x: T) -> List<T> {
    mut l = List<T>()
    l.push(x)
    l
}

fn squares(n: Int) -> List<Int> {
    mut out = List<Int>()
    for i in 0 until n {
        out.push(i * i)
    }
    out
}

fn main() -> Void {
    print(squares(4))
    mut names = List<String>()
    print(names.length())
    names.push("a" + "b")
    print(names)
    print(fresh("x" + "y"))
    print(fresh(2.5))
    b = Bag<Int> { items: List<Int>() }
    print(b.items.length())
    mut m = Map<String, List<Int>>()
    m["k"] = List<Int>()
    print(m.count())
    print(List<Int>().length())
    mut nested = List<List<Int>>()
    nested.push([1, 2])
    print(nested)
    // A Weak reference sends the whole function down another path of the native backend.
    bag = Bag<Int> { items: List<Int>() }
    w = Weak(bag)
    mut bags = List<Bag<Int>>()
    bags.push(bag)
    match w.upgrade() {
        Some(it) => print(it.items.length() + bags.length()),
        None => print("gone"),
    }
}
"#,
    );
    let expected = "[0, 1, 4, 9]\n0\n[ab]\n[xy]\n[2.5]\n0\n1\n0\n[[1, 2]]\n1\n";
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        expected,
        "{}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);

    let file = temp_source(
        "list-two-types.ostrin",
        "fn main() -> Void {\n    x = List<Int, Int>()\n}\n",
    );
    let text = stderr(&run(&["--check", &file]));
    assert!(text.contains("'List' expects 1 type argument"), "{text}");
    let _ = fs::remove_file(file);
}

/// Blocks move from the small ones to malloc as they grow, and many live ones share chunks: contents, weak
/// references and releases must survive both.
#[test]
fn native_blocks_keep_their_contents_as_they_grow_and_multiply() {
    let (interpreted, native) = run_both(
        "blocks_grow_and_multiply",
        r#"record Item {
    id: Int
    name: String
    tags: List<Int>
}

fn item(i: Int) -> Item {
    mut tags = List<Int>()
    for t in 0 until i % 50 {
        tags.push(t)
    }
    Item { id: i, name: "n" + i.to_string(), tags: tags }
}

fn main() -> Void {
    mut items = List<Item>()
    for i in 0 until 20000 {
        items.push(item(i))
    }
    mut total = 0
    for it in items {
        total = total + it.id + it.name.length() + it.tags.length()
    }
    print(total)
    print(items[10049].tags[48])

    mut text = ""
    mut kept = List<String>()
    for i in 0 until 40 {
        text = text + "0123456789"
        kept.push(text)
    }
    print(kept[24].length() + kept[25].length() + kept[39].length())
    print(kept[25] == text.slice(0, 260))

    w = Weak(items[7])
    match w.upgrade() {
        Some(it) => print(it.name),
        None => print("gone"),
    }
    items = List<Item>()
    match w.upgrade() {
        Some(it) => print(it.name),
        None => print("gone"),
    }
}
"#,
    );
    let shown = stdout(&interpreted).replace("\r\n", "\n");
    assert!(
        shown.ends_with("48\n910\ntrue\nn7\ngone\n"),
        "{shown}{}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&native).replace("\r\n", "\n"), shown);
}

/// `x += e` is `x = x + e` for variables, fields and elements; a target that calls something is refused, because it
/// would run twice.
#[test]
fn compound_assignment_works_on_variables_fields_and_elements() {
    let (interpreted, native) = run_both(
        "compound_assignment",
        r#"record P {
    mut n: Int
    mut v: List<Int>
}

fn main() -> Void {
    mut a = 7
    a += 3
    a -= 1
    a *= 2 + 1
    a /= 2
    a %= 10
    print(a)
    mut s = "a"
    s += "b"
    print(s)
    mut xs = [1, 2, 3]
    i = 1
    xs[i + 1] += 10
    xs[0] -= 5
    print(xs)
    mut p = P { n: 1, v: [4] }
    p.n += 2
    p.v[0] *= 3
    print("${p.n} ${p.v[0]}")
    mut t = 1.5 m
    t += 50 cm
    print(t)
    mut m = Map<String, Int>()
    m["k"] = 1
    for k in 0 until 3 {
        a += k
        if k == 1 { a -=1 }
    }
    print(a)
}
"#,
    );
    let expected = "3\nab\n[-4, 2, 13]\n3 12\n2 m\n5\n";
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        expected,
        "{}",
        stderr(&interpreted)
    );
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);

    for (body, message) in [
        ("x = 1\n    x += 1", "Cannot reassign immutable binding 'x'"),
        ("mut x = [1]\n    x[f()] += 1", "calls something"),
        ("f() += 1", "only a variable, a field or an element"),
        ("y += 1", "Undefined name 'y'"),
    ] {
        let file = temp_source(
            "compound-assignment.ostrin",
            &format!("fn f() -> Int {{\n    0\n}}\n\nfn main() -> Void {{\n    {body}\n}}\n"),
        );
        let out = run(&["--check", &file]);
        let all = format!("{}{}", stdout(&out), stderr(&out));
        assert!(
            !out.status.success() && all.contains(message),
            "{body}: {all}"
        );
        let _ = fs::remove_file(file);
    }
}

/// The interpreter runs numeric functions and loops on a register machine. These cases are the ones where it could differ
/// from the tree walker: shared variables, scopes, NaN, early exits, lists that start empty, and evaluation order.
#[test]
fn numeric_code_gives_the_same_results_on_the_register_machine() {
    let (interpreted, native) = run_both(
        "register_machine",
        r#"fn even(n: Int) -> Bool {
    if n == 0 { true } else { odd(n - 1) }
}
fn odd(n: Int) -> Bool {
    if n == 0 { false } else { even(n - 1) }
}
fn first_over(xs: List<Int>, limit: Int) -> Int {
    for x in xs {
        if x > limit { return x }
    }
    -1
}
fn total(xs: List<Float>) -> Float {
    mut sum = 0.0
    for i in 0 until xs.length() { sum = sum + xs[i] }
    sum
}
fn find(limit: Int) -> Int {
    for a in 1 until limit {
        for b in a until limit {
            if a * b == 77 and a > 1 { return a * 100 + b }
        }
    }
    0
}
fn unordered(x: Float) -> Int {
    mut seen = 0
    if x < 1.0 { seen = seen + 1 }
    if not (x < 1.0) { seen = seen + 10 }
    if x == x { seen = seen + 100 }
    if x != x { seen = seen + 1000 }
    seen
}
fn main() -> Void {
    mut squares = List<Int>()
    for i in 0 until 6 { squares.push(i * i) }
    print(squares)
    mut count = 0
    mut half = 0.5
    mut found = false
    for i in 10 to 0 step -3 {
        if i == 4 { continue }
        count = count + i
        half = half * 2.0 + (i as Float)
        inner = count * 2
        found = found or inner > 40
    }
    print("${count} ${half} ${found}")
    add: fn(Int) -> Int = fn(n) { n + count }
    while count < 100 { count = count + 7 }
    print(add(1))
    print(even(100001))
    print(first_over(squares, 5))
    print(first_over(squares, 50))
    print(total([0.5, 1.25, -2.0]))
    print(find(20))
    print(unordered(0.0 / 0.0))
    print(unordered(0.5))
    mut steps = 0
    mut n = 27
    while n != 1 {
        n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
        steps = steps + 1
        if steps > 1000 { break }
    }
    print(steps)
    mut flags = [true, true, true, true, true, true, true, true, true, true]
    for i in 2 until 10 {
        if flags[i] {
            mut j = i * i
            while j < 10 {
                flags.set(j, false)
                j = j + i
            }
        }
    }
    print(flags)
    mut order = 1
    order = order + (if order > 0 {
        order = 10
        order
    } else { 0 })
    print(order)
}
"#,
    );
    let interpreted = stdout(&interpreted);
    assert_eq!(interpreted, stdout(&native).replace("\r\n", "\n"));
    let lines: Vec<&str> = interpreted.lines().collect();
    assert_eq!(lines[0], "[0, 1, 4, 9, 16, 25]");
    assert!(lines.contains(&"711"), "{interpreted}");
    assert!(lines.contains(&"1010"), "{interpreted}");
    assert!(lines.contains(&"111"), "{interpreted}");
}

/// A `return` inside a loop leaves the variables that the loop shares with the code around it as they were.
#[test]
fn a_return_from_a_numeric_loop_keeps_the_shared_variables() {
    let source = temp_source(
        "return_from_loop",
        r#"fn pick(ys: List<Int>) -> Int {
    print("pick")
    mut xs = [1, 2]
    for i in 0 until 5 {
        xs = ys
        if i == 2 { return 99 }
    }
    0
}

fn counter(calls: List<fn(Int) -> Int>) -> Int {
    mut seen = 5
    mut shared = calls
    shared.push(fn(n) { seen + n })
    while true {
        seen = seen + 1
        if seen > 9 { return 1000 }
    }
    0
}

fn main() -> Void {
    print(pick([3, 4]))
    mut calls = List<fn(Int) -> Int>()
    print(counter(calls))
    later = calls[0]
    print(later(0))
}
"#,
    );
    let out = run(&["--run", &source]);
    assert_eq!(
        stdout(&out).replace("\r\n", "\n"),
        "pick\n99\n1000\n10\n",
        "{}",
        stderr(&out)
    );
}

/// Loops of two traits' default methods, called in turn: each one must run its own.
#[test]
fn numeric_loops_in_default_methods_are_not_mixed_up() {
    let source = temp_source(
        "default_method_loops",
        r#"trait Adds {
    fn run(self, n: Int) -> Int {
        note = "a"
        mut t = 0
        for i in 0 until n { t = t + i }
        t
    }
}
trait Doubles {
    fn run2(self, n: Int) -> Int {
        note = "b"
        mut t = 0
        for i in 0 until n { t = t + 100 }
        t
    }
}
record A {
    v: Int
}
record B {
    v: Int
}
impl Adds for A {}
impl Doubles for B {}
fn main() -> Void {
    a = A { v: 1 }
    b = B { v: 1 }
    mut out = List<Int>()
    for k in 0 until 6 {
        out.push(a.run(4))
        out.push(b.run2(4))
        s = "${k}"
    }
    print(out)
}
"#,
    );
    let out = run(&["--run", &source]);
    assert_eq!(
        stdout(&out).trim(),
        "[6, 400, 6, 400, 6, 400, 6, 400, 6, 400, 6, 400]",
        "{}",
        stderr(&out)
    );
}

/// The named fields of an enum value print in their declared order. The interpreter used to pick a different one on each
/// run.
#[test]
fn enum_fields_print_in_their_declared_order() {
    let (interpreted, native) = run_both(
        "enum_field_order",
        r#"enum Shape {
    Dot
    Rect(w: Int, h: Int, tag: String)
}
fn main() -> Void {
    print(Rect(h: 2, tag: "t", w: 1))
    print(Rect(3, 4, "u"))
    print(Dot)
}
"#,
    );
    let expected = "Rect(w: 1, h: 2, tag: t)\nRect(w: 3, h: 4, tag: u)\nDot\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);
}

/// Runs a program in the interpreter and as a native program, which must print the same and free all its memory.
fn assert_native_agrees_without_leaks(name: &str, source: &str, expected: &str) {
    let file = temp_source(name, source);
    let interpreted = run(&["--run", &file]);
    assert_eq!(
        stdout(&interpreted).replace("\r\n", "\n"),
        expected,
        "{}",
        stderr(&interpreted)
    );
    let exe = temp_artifact(&format!("{name}.exe"));
    let compile = run(&["--compile", "--leak-check", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(compile.status.success(), "{}", stderr(&compile));
    let native = Command::new(&exe).output().expect("run native program");
    let _ = fs::remove_file(&exe);
    assert_eq!(
        stdout(&native).replace("\r\n", "\n"),
        expected,
        "{}",
        stderr(&native)
    );
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

/// A variant keeps its own reference to a local stored in it. Native programs used to read freed memory.
#[test]
fn a_variant_keeps_the_locals_stored_in_it() {
    assert_native_agrees_without_leaks(
        "a_variant_keeps_the_locals_stored_in_it",
        r#"enum Msg {
    None2
    Text(body: String)
    Many(items: List<Int>)
    Wrap(inner: Msg)
}
record Box {
    mut m: Msg
}
fn show(m: Msg) -> String {
    match m {
        None2 => "none",
        Text(body) => body,
        Many(items) => items.length().to_string(),
        Wrap(inner) => "w" + show(inner),
    }
}
fn make(k: Int) -> Msg {
    s = "k" + k.to_string()
    if k == 0 { return Text(s) }
    xs = [k, k + 1]
    if k == 1 { return Many(xs) }
    m = match k {
        2 => Text(s),
        3 => Many(xs),
        _ => None2,
    }
    m
}
fn main() -> Void {
    mut keep = [make(0), make(1), make(2), make(3), make(4)]
    for i in 0 until 6 {
        t = "v" + i.to_string()
        m = match i % 3 {
            0 => Text(t),
            1 => Text(body: t),
            other => Wrap(Text(t + "!")),
        }
        b = Box { m: m }
        b2 = match m {
            Text(body) => Wrap(b.m),
            other => Wrap(other),
        }
        keep.push(b2)
        keep.push(Wrap(keep[i]))
    }
    for m in keep { print(show(m)) }
}
"#,
        "k0\n2\nk2\n2\nnone\nwv0\nwk0\nwv1\nw2\nwwv2!\nwk2\nwv3\nw2\nwv4\nwnone\nwwv5!\nwwv0\n",
    );
}

/// The same when the arms of a `match` build the new value from the old one.
#[test]
fn a_match_can_wrap_the_value_it_replaces() {
    assert_native_agrees_without_leaks(
        "a_match_can_wrap_the_value_it_replaces",
        r#"enum Tree {
    Leaf
    Num(value: Int)
    Add(left: Tree, right: Tree)
    Neg(Tree)
}
fn main() -> Void {
    mut last = Leaf
    for i in 0 until 5 {
        last = match last {
            Leaf => Num(i),
            Num(value) => if value > 1 { Add(last, Leaf) } else { Num(value + 2) },
            other => Neg(other),
        }
    }
    print(last)
}
"#,
        "Neg(Neg(Add(left: Num(value: 2), right: Leaf)))\n",
    );
}

/// Values of a generic enum are released too, and may be stored in other values.
#[test]
fn generic_enum_values_are_retained_and_released() {
    assert_native_agrees_without_leaks(
        "generic_enum_values_are_retained_and_released",
        r#"enum Tree<T> {
    Nil
    Cons(head: T, tail: Tree<T>)
}
enum Item {
    Name(String)
    Pair(a: Item, b: Item)
}
record Holder {
    name: String
    mut item: Item
}
fn count(t: Tree<String>) -> Int {
    match t {
        Nil => 0,
        Cons(head, tail) => head.length() + count(tail),
    }
}
fn text(i: Item) -> String {
    match i {
        Name(s) => s,
        Pair(a, b) => text(a) + text(b),
    }
}
fn build(n: Int) -> Tree<String> {
    mut t: Tree<String> = Nil
    for i in 0 until n {
        word = "w" + i.to_string()
        t = Cons(word, t)
        t = Cons(head: word, tail: t)
    }
    t
}
fn wrap(h: Holder) -> Item { Pair(h.item, Name(h.name)) }
fn main() -> Void {
    t = build(12)
    print(count(t))
    print(count(Cons("x", t)))
    mut h = Holder { name: "h" + 1.to_string(), item: Name("q" + 2.to_string()) }
    for i in 0 until 3 { h.item = wrap(h) }
    print(text(h.item))
    items = [wrap(h), h.item]
    print(text(Pair(items[0], items[1])))
}
"#,
        "52\n53\nq2h1h1h1\nq2h1h1h1h1q2h1h1h1\n",
    );
}

/// A declared function wins over a built-in of the same name in the checker, the interpreter and native programs.
#[test]
fn declared_functions_win_over_built_ins() {
    assert_native_agrees_without_leaks(
        "declared_functions_win_over_built_ins",
        r#"record Node {
    v: Int
}
fn abs(x: Float) -> Float { 0.0 - x }
fn pow(a: Int, b: Int) -> Int { a * 100 + b }
fn hash(s: String) -> Int { s.length() }
fn clone(n: Int) -> Int { n + 1 }
fn sum(nodes: List<Node>) -> Int {
    mut t = 0
    for n in nodes { t = t + n.v }
    t
}
fn norm_pdf(x: Float, m: Float, s: Float) -> Float { x + m + s }
fn args() -> List<String> { ["mine"] }
fn assert(ok: Bool, why: String) -> String { if ok { "fine" } else { why } }
fn main() -> Void {
    print(abs(2.5))
    print(hash("four"))
    print(sum([Node { v: 3 }, Node { v: 4 }]))
    print(norm_pdf(1.0, 2.0, 3.0))
    print(args())
    print(assert(1 > 2, "no"))
    mut t = 0
    for i in 0 until 3 { t = t + pow(i, i) + clone(i) }
    print(t)
    print([1, 2].map(fn(x) { pow(x, 0) }))
}
"#,
        "-2.5\n4\n7\n6\n[mine]\nno\n309\n[100, 200]\n",
    );
}

/// Records, enums, methods, `match` and texts inside a loop, which the interpreter runs on its register machine.
#[test]
fn records_and_enums_in_loops_agree_with_native() {
    let (interpreted, native) = run_both(
        "records_and_enums_in_loops_agree_with_native",
        r#"record Item {
    mut n: Int
    mut tag: String
    mut next: Step
}
enum Step {
    Stop
    Go(by: Int)
    Turn(Step, Int)
}
impl Item {
    fn moved(self, d: Int) -> Item { Item { n: self.n + d, tag: self.tag, next: self.next } }
    fn touch(self, d: Int) -> Int {
        mut me = self
        me.n = me.n + d
        me.n
    }
}
impl Step {
    fn weight(self) -> Int {
        match self {
            Stop => 0,
            Go(by) if by > 3 => by * 10,
            Go(by) => by,
            Turn(inner, 1) => inner.weight(),
            Turn(inner, n) => inner.weight() + n,
        }
    }
}
fn grade(n: Int) -> String {
    match n {
        0 => "zero",
        1 to 9 => "few",
        _ => "many " + n.to_string(),
    }
}
fn main() -> Void {
    mut item = Item { n: 0, tag: "a", next: Stop }
    first = item
    mut items = [item]
    mut words = ["start"]
    mut total = 0
    for i in 0 until 8 {
        item.touch(i)
        if i % 3 == 2 {
            item = item.moved(100)
            item.next = Turn(Go(i), i % 4)
        }
        items.push(item)
        total = total + item.next.weight()
        words.push(grade(item.n % 13))
        if words[i] == "few" { item.tag = item.tag + "!" }
    }
    for each in items { total = total + each.n }
    print(total)
    print(first)
    print(item)
    print(items[4].tag)
    for word in words { print(word) }
}
"#,
    );
    let expected = "1200\nItem { n: 3, tag: a, next: Stop }\nItem { n: 228, tag: a!!!!, next: Turn(Go(by: 5), 1) }\na!!\nstart\nzero\nfew\nmany 12\nfew\nfew\nfew\nzero\nfew\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);
}

/// A variant can mix fields with and without a name; each keeps its declared position.
#[test]
fn mixed_enum_fields_keep_their_positions() {
    let (interpreted, native) = run_both(
        "mixed_enum_fields_keep_their_positions",
        r#"enum E {
    V(first: Int, Int)
    W(Int, second: String, Int)
}
fn show(e: E) -> Int {
    match e {
        V(first, 2) => first,
        V(_, 7) => 70,
        V(first, other) => first * 100 + other,
        W(a, _, 3) => a,
        W(a, second, b) => a * 1000 + b,
    }
}
fn main() -> Void {
    print(show(V(1, 2)))
    print(show(V(1, 7)))
    print(show(V(4, 5)))
    print(show(W(9, "x", 3)))
    print(V(1, 2))
    mut t = 0
    for i in 0 until 9 { t = t * 3 + show(V(i, i % 4)) + show(W(i, "x", i % 4)) }
    print(t)
}
"#,
    );
    let expected = "1\n70\n405\n9\nV(first: 1, 2)\n4515304\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);
}

/// The body of a loop can change the list that the loop goes over. The interpreter used to panic.
#[test]
fn a_list_can_change_while_a_loop_goes_over_it() {
    let (interpreted, native) = run_both(
        "a_list_can_change_while_a_loop_goes_over_it",
        r#"record R {
    mut n: Int
}
fn main() -> Void {
    mut rs = [R { n: 1 }, R { n: 2 }]
    for e in rs {
        rs.set(0, R { n: e.n + 5 })
    }
    print(rs)
    rs.set(1, rs[0])
    print(rs)
}
"#,
    );
    let expected = "[R { n: 7 }, R { n: 2 }]\n[R { n: 7 }, R { n: 7 }]\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);
}

/// A pattern can give a named field by its position. In the interpreter such an arm never matched.
#[test]
fn named_enum_fields_match_by_position() {
    let (interpreted, native) = run_both(
        "named_enum_fields_match_by_position",
        r#"enum Shape {
    Dot
    Rect(w: Int, h: Int)
    Pair(a: Shape, b: Int)
}
fn f(s: Shape) -> Int {
    match s {
        Rect(w, 3) => 100 + w,
        Rect(1, h) => 200 + h,
        Pair(a: Dot, b) => 300 + b,
        Pair(a: Rect(w, h), 7) => w * h,
        _ => 0,
    }
}
fn main() -> Void {
    print(f(Rect(2, 3)))
    print(f(Rect(1, 9)))
    print(f(Rect(4, 4)))
    print(f(Pair(Dot, 5)))
    print(f(Pair(Rect(2, 5), 7)))
}
"#,
    );
    let expected = "102\n209\n0\n305\n10\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);
}

/// A complete `match` over a recursive enum with several variants is accepted; it was rejected as incomplete.
#[test]
fn a_match_over_a_large_recursive_enum_is_complete() {
    let (interpreted, native) = run_both(
        "a_match_over_a_large_recursive_enum_is_complete",
        r#"enum Tree {
    Leaf
    Num(value: Int)
    Add(left: Tree, right: Tree)
    Neg(Tree)
    Tag(String, Bool)
}
fn eval(tree: Tree) -> Int {
    match tree {
        Leaf => 0,
        Num(value) => value,
        Add(left, right: Num(0)) => eval(left),
        Add(left, right) => eval(left) + eval(right),
        Neg(inner) => 0 - eval(inner),
        Tag(name, on) => if on { 1 } else { name.length() },
    }
}
fn main() -> Void {
    print(eval(Add(Num(5), Neg(Add(Num(2), Num(0))))))
}
"#,
    );
    let expected = "3\n";
    assert_eq!(stdout(&interpreted).replace("\r\n", "\n"), expected);
    assert_eq!(stdout(&native).replace("\r\n", "\n"), expected);
}

/// A failure inside numeric code has the message it always had, and endless recursion is an error instead of a crash.
#[test]
fn numeric_code_reports_its_errors() {
    for (name, body, message) in [
        (
            "vm_overflow",
            "mut x = 1\n    while true { x = x * 3 }",
            "integer overflow: 4052555153018976267 * 3 does not fit in Int",
        ),
        (
            "vm_zero",
            "for i in 0 until 4 { q = 10 / (2 - i) }",
            "division by zero",
        ),
        (
            "vm_bounds",
            "xs = [1, 2]\n    mut s = 0\n    for i in 0 to 2 { s = s + xs[i] }",
            "index out of bounds: 2",
        ),
        (
            "vm_convert",
            "mut x = 1.0\n    for i in 0 until 20 { x = x * 1000.0\n n = x as Int }",
            "does not fit in Int",
        ),
        ("vm_endless", "print(down(1))", "stack overflow"),
    ] {
        let source = temp_source(
            name,
            &format!(
                "fn down(n: Int) -> Int {{ down(n + 1) + 1 }}\nfn main() -> Void {{\n    {body}\n}}\n"
            ),
        );
        let out = run(&["--run", &source]);
        assert!(!out.status.success(), "{name} should fail");
        assert!(stderr(&out).contains(message), "{name}: {}", stderr(&out));
    }
}

#[test]
fn std_data_calibration_case_reports_its_uncertainties() {
    // The reference numbers were computed independently from the same readings.
    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("examples");
    let output = interpreter_and_native_agree_from("beer_lambert.ostrin", &examples_dir);
    for line in [
        "slope = 6.216 +/- 0.01 per mmol/L",
        "intercept = 0.0021 +/- 0.0006",
        "molar absorptivity = 6216 L/(mol cm)",
        "detection limit = 0.78 umol/L",
        "sample = 0.04959 +/- 0.00015 mmol/L",
        "NADH in 250 mL = 8.225 mg",
    ] {
        assert!(output.contains(line), "missing '{line}' in {output}");
    }
}

#[test]
fn std_data_line_fit_rejects_data_it_cannot_judge() {
    let source = r#"import std.data

fn show(xs: Array<Float>, ys: Array<Float>) -> Void {
    match data.fit_line(xs, ys) {
        Ok(line) => print("slope ${line.slope}, error ${line.slope_error}"),
        Err(message) => print(message),
    }
}
fn main() -> Void {
    show(array([1.0, 2.0]), array([1.0, 2.0]))
    show(array([1.0, 1.0, 1.0]), array([1.0, 2.0, 3.0]))
    show(array([1.0, 2.0, 3.0]), array([1.0, 2.0]))
    show(array([0.0, 1.0, 2.0]), array([1.0, 3.0, 5.0]))
    zero = 0.0
    show(array([0.0, 1.0, 2.0]), array([1.0, zero / zero, 3.0]))
    show(array([0.0, 1.0 / zero, 2.0]), array([1.0, 2.0, 3.0]))
    line = data.fit_line(array([0.0, 1.0, 2.0]), array([1.0, 3.0, 5.0])).unwrap()
    match data.invert_line(line, zero / zero, 1) {
        Ok(estimate) => print(estimate.value),
        Err(message) => print(message),
    }
}
"#;
    let (interpreted, native) = run_both("line_fit", source);
    let expected = "fit_line needs at least 3 points to estimate its errors\nfit_line needs at least two different x values\nfit_line needs as many y values as x values\nslope 2, error 0\nfit_line needs finite samples; point 1 is not\nfit_line needs finite samples; point 1 is not\ninvert_line needs a finite signal";
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
}

#[test]
fn try_releases_locals_when_it_leaves_early() {
    // `run_both` compiles with the leak check, which fails the native run when a managed local survives the exit.
    let source = r#"record Box { name: String }
fn fail(tag: String) -> Result<Void, String> { write_file("no/such/f", tag) }
fn keep(tag: String) -> Result<Int, String> {
    words = [tag + "1"]
    kept = fail(tag)
    try kept
    Ok(words.length())
}
fn forward(tag: String) -> Result<Int, String> {
    words = [tag + "2"]
    try fail(tag) catch fn(e) { e }
    Ok(1)
}
fn replace(tag: String) -> Result<Int, String> {
    fallback = tag + "-fallback"
    try fail(tag) catch fn(e) { fallback }
    Ok(1)
}
fn wrap(tag: String) -> Result<Int, String> {
    words = [tag + "3"]
    try fail(tag) catch fn(e) { "wrapped " + e }
    Ok(1)
}
fn looped(tag: String) -> Result<Int, String> {
    outer = [tag + "4"]
    for i in 0 until 3 {
        inner = [tag + "5"]
        if i == 1 {
            try fail(tag)
        }
    }
    Ok(1)
}
fn nothing() -> Option<Int> { None }
fn first(tag: String) -> Option<Int> {
    words = [tag + "6"]
    n = try nothing()
    Some(n)
}
fn local_forward(tag: String) -> Result<Int, String> {
    words = [tag]
    kept = fail(tag)
    try kept catch fn(e) { e }
    Ok(words.length())
}
fn local_wrap(tag: String) -> Result<Int, String> {
    words = [tag]
    kept = fail(tag)
    try kept catch fn(e) { "w " + e }
    Ok(words.length())
}
fn absent(tag: String) -> Result<Void, Option<String>> { Err(Some(tag + "-boom")) }
fn unwrapped(tag: String) -> Result<Int, String> {
    try absent(tag) catch fn(e) { e.unwrap() }
    Ok(1)
}
fn defaulted(tag: String) -> Result<Int, String> {
    kept = absent(tag)
    try kept catch fn(e) { e.unwrap_or("none") }
    Ok(1)
}
fn branched(tag: String) -> Result<Int, String> {
    try absent(tag) catch fn(e) { if e.is_some() { e.unwrap() } else { "none" } }
    Ok(1)
}
fn main() -> Void {
    for i in 0 until 3 {
        print(keep("a"))
        print(forward("b"))
        print(replace("c"))
        print(wrap("d"))
        print(looped("e"))
        print(first("f"))
        print(local_forward("g"))
        print(local_wrap("h"))
        print(unwrapped("i"))
        print(defaulted("j"))
        print(branched("k"))
    }
    match read_file("no/such/file") {
        Ok(text) => print(text),
        Err(message) => print(message),
    }
}
"#;
    let (interpreted, native) = run_both("try_early_exit", source);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert!(native.status.success(), "{}", stderr(&native));
    let expected = stdout(&interpreted).replace('\r', "");
    assert_eq!(stdout(&native).replace('\r', ""), expected);
    assert!(
        expected.contains("Err(i-boom)\nErr(j-boom)\nErr(k-boom)"),
        "{expected}"
    );
    assert!(
        expected.contains("Err(wrapped No such file or directory)"),
        "{expected}"
    );
    assert!(
        expected.trim().ends_with("No such file or directory"),
        "{expected}"
    );
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

#[test]
fn std_measurements_standard_uncertainty_keeps_its_dimension() {
    let source = r#"import std.measurements

fn report() -> Result<Bool, String> {
    mmolar = 1.0 mmol / 1.0 L
    a = try measurements.from_quantity_source(2.0 * mmolar, 0.03 * mmolar, "a", "first")
    b = try measurements.from_quantity_source(1.0 * mmolar, 0.04 * mmolar, "b", "second")
    total = try measurements.add_quantity(a, b)
    combined = try measurements.standard_uncertainty(total)
    print(combined / mmolar)
    difference = try measurements.sub_quantity(a, a)
    cancelled = try measurements.standard_uncertainty(difference)
    print(cancelled / mmolar)
    exact = try measurements.exact_quantity(5.0 m)
    none = try measurements.standard_uncertainty(exact)
    print(none / (1.0 m))
    length = try measurements.from_quantity_source(3.0 m, 2.0 cm, "l", "tape")
    spread = try measurements.standard_uncertainty(length)
    print(spread)
    print(spread / (1.0 cm))
    Ok(true)
}

fn main() -> Void {
    match report() {
        Ok(_) => print("done"),
        Err(message) => print(message),
    }
}
"#;
    let (interpreted, native) = run_both("standard_uncertainty", source);
    let expected = "0.05\n0\n0\n2 cm\n2\ndone";
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
}

#[test]
fn dimension_arguments_of_generic_records_compile_and_stay_on_the_typed_backend() {
    // `Box<Length>` written by hand used to be refused by the native backend, and reading a field of an instance
    // first seen inside a generic body sent the function to the AST code generator.
    let source = r#"record Box<D> {
    n: Float
}

fn written() -> Box<Length> { Box<Length> { n: 2.0 } }
fn bound<D: Dimension>(q: Quantity<D>) -> Float {
    b = Box<D> { n: q.value() }
    b.n
}
fn inner<D: Dimension>(q: Quantity<D>) -> Box<D> { Box<D> { n: q.value() } }
fn outer<D: Dimension>(q: Quantity<D>) -> Float { inner(q).n }

fn main() -> Void {
    print(written().n)
    print(bound(3.0 m))
    print(outer(4.0 s))
}
"#;
    let (interpreted, native) = run_both("dimension_record_arguments", source);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), "2\n3\n4");
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native).trim().replace('\r', ""), "2\n3\n4");

    let file = temp_source("dimension-record-arguments.ostrin", source);
    let report = run(&["--native-type-report", &file]);
    assert!(report.status.success(), "{}", stderr(&report));
    assert!(
        stdout(&report).contains("ast-fallback: 0"),
        "{}",
        stdout(&report)
    );
}

#[test]
fn user_types_named_like_dimensions_keep_their_own_names() {
    // `enum Length` or `enum Energy` must not be taken for the dimension when a container type is named.
    let source = r#"enum Length {
    Short
    Long
}
enum Energy {
    Low(label: String)
    High
}
record Power {
    watts: Float
}

fn count(m: Map<Int, Length>) -> Int { m.count() }
fn names(m: Map<Int, Energy>) -> Int { m.count() }
fn pick(x: Option<Length>) -> List<Length> { [x.unwrap()] }
fn powers(m: Map<Int, Power>) -> Int { m.count() }

fn main() -> Void {
    mut a = Map<Int, Length>()
    a.set(1, Short)
    a.set(2, Long)
    print(count(a))
    mut b = Map<Int, Energy>()
    b.set(1, Low("a" + "b"))
    b.set(2, High)
    print(names(b))
    print(pick(Some(Long)).length())
    mut c = Map<Int, Power>()
    c.set(1, Power { watts: 2.0 })
    print(powers(c))
}
"#;
    let (interpreted, native) = run_both("types_named_like_dimensions", source);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), "2\n2\n1\n1");
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native).trim().replace('\r', ""), "2\n2\n1\n1");
}

#[test]
fn temporary_collections_and_arguments_are_released() {
    // Receivers, keys, values and elements made for one call, and the item `Set.remove` takes out.
    let receivers = r#"enum Size {
    Short
    Long
}
fn make(x: Option<Size>) -> List<Size> {
    s = x.unwrap()
    [s]
}
fn words(x: Option<Size>) -> List<String> { ["a" + "b", "c"] }
fn table(x: Option<Size>) -> Map<Int, String> {
    mut m = Map<Int, String>()
    m.set(1, "x" + "y")
    m
}
fn main() -> Void {
    print(make(Some(Long)).length())
    print(words(Some(Short)).length())
    print(table(Some(Long)).count())
    print(["q" + "r", "s"].length())
    print(words(Some(Long)).filter(fn(w) { w.length() > 1 }).length())
    print(table(Some(Long)).contains_key(1))
    o = Some(Long)
    kept = make(o)
    print(kept.length())
    print(make(o).length() + make(o).length())
}
"#;
    let arguments = r#"enum Size {
    Short
    Long
}
fn check(x: Option<Size>) -> Int {
    mut m = Map<String, String>()
    m.set("k" + "1", "v" + "1")
    m.set("k" + "1", "v" + "2")
    print(m.get("k" + "1").unwrap())
    print(m.contains_key("k" + "1"))
    print(m.remove("k" + "1").unwrap())
    mut s = Set<String>()
    s.add("a" + "b")
    s.add("a" + "b")
    print(s.contains("a" + "b"))
    s.remove("a" + "b")
    s.count()
}
fn main() -> Void { print(check(Some(Long))) }
"#;
    for (name, source, expected) in [
        (
            "temporary_receivers",
            receivers,
            "1\n2\n1\n2\n1\ntrue\n1\n2",
        ),
        ("temporary_arguments", arguments, "v2\ntrue\nv2\ntrue\n0"),
    ] {
        let (interpreted, native) = run_both(name, source);
        assert!(interpreted.status.success(), "{}", stderr(&interpreted));
        assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
        assert!(native.status.success(), "{}", stderr(&native));
        assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
        assert!(
            stderr(&native).contains("live_allocations=0"),
            "{name}: {}",
            stderr(&native)
        );
    }
}

#[test]
fn maps_keep_their_own_reference_to_options_results_and_enums() {
    // A value stored in a map must outlive the temporary or local it came from.
    let source = r#"enum Tag {
    Named(label: String)
    Empty
}
fn text(t: Tag) -> String {
    match t {
        Named(label) => label,
        Empty => "-",
    }
}
fn key() -> String { "k" + "1" }
fn make(s: String) -> Map<String, String> {
    mut m = Map<String, String>()
    m.set(key(), s)
    m
}
fn options() -> Map<Int, Option<String>> {
    mut m = Map<Int, Option<String>>()
    m.set(1, Some("a" + "b"))
    o = Some("c" + "d")
    m.set(2, o)
    m.set(2, o)
    m
}
fn tags() -> Map<Int, Tag> {
    mut m = Map<Int, Tag>()
    m.set(1, Named("e" + "f"))
    t = Named("g" + "h")
    m.set(2, t)
    m.set(2, t)
    m.set(1, Empty)
    m.set(1, Named("i" + "j"))
    m
}
fn run() -> Void {
    print(make("ostrin_fn_key()").get(key()).unwrap())
    mut m = options()
    noise = "z" + "w"
    print(m.get(1).unwrap().unwrap())
    print(m.get(2).unwrap().unwrap())
    print(m.values().length())
    gone = m.remove(1)
    print(gone.unwrap().unwrap())
    t = tags()
    print(text(t.get(1).unwrap()))
    print(text(t.get(2).unwrap()))
    mut r = Map<Int, Result<String, String>>()
    r.set(1, Ok("o" + "k"))
    r.set(2, Err("n" + "o"))
    r.set(1, Ok("y" + "es"))
    print(r.count())
    print(r.get(1).unwrap().unwrap())
    mut lists = Map<Int, List<String>>()
    lists.set(1, ["p" + "q"])
    print(lists.get(1).unwrap()[0])
    print(noise)
}
fn main() -> Void { run() }
"#;
    let expected = "ostrin_fn_key()\nab\ncd\n2\nab\nij\ngh\n2\nyes\npq\nzw";
    let (interpreted, native) = run_both("map_aggregate_values", source);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(stdout(&interpreted).trim().replace('\r', ""), expected);
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native).trim().replace('\r', ""), expected);
    assert!(
        stderr(&native).contains("live_allocations=0"),
        "{}",
        stderr(&native)
    );
}

/// The same check for the programs of the three native emitters: the main one and the two it falls back to.
fn assert_every_emitter_agrees(name: &str, source: &str, expected: &str) {
    assert_native_agrees_without_leaks(name, source, expected);
    let file = temp_source(&format!("{name}_fallback"), source);
    for (emitter, variables) in [
        ("hir", &["OSTRIN_NO_IR_CODEGEN"][..]),
        (
            "ast",
            &["OSTRIN_NO_IR_CODEGEN", "OSTRIN_NO_HIR_CODEGEN"][..],
        ),
    ] {
        let exe = temp_artifact(&format!("{name}_{emitter}.exe"));
        let compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
            .args(["--compile", "--leak-check", "--out", &exe, &file])
            .envs(variables.iter().map(|variable| (variable, "1")))
            .output()
            .expect("run ostrinc");
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(compile.status.success(), "{emitter}: {}", stderr(&compile));
        let native = Command::new(&exe).output().expect("run native program");
        let _ = fs::remove_file(&exe);
        assert_eq!(
            stdout(&native).replace("\r\n", "\n"),
            expected,
            "{emitter}: {}",
            stderr(&native)
        );
        assert!(
            stderr(&native).contains("live_allocations=0"),
            "{emitter}: {}",
            stderr(&native)
        );
    }
}

/// Native programs gave `p` the new value of `a` in `p = a; a = b` inside a loop.
#[test]
fn loop_variables_can_feed_each_other() {
    assert_every_emitter_agrees(
        "loop_variables_can_feed_each_other",
        r#"record R {
    mut n: Int
    s: String
}
fn main() -> Void {
    mut a = 0
    mut b = 1
    mut p = 7
    for i in 0 until 10 {
        p = a
        a = b
        b = p + b
    }
    print("${a} ${b} ${p}")
    mut x = 1
    mut y = 2
    mut n = 0
    while n < 3 {
        y = x
        x = n * 10
        n = n + 1
    }
    print("${x} ${y}")
    mut r = R { n: 0, s: "r" + 0.to_string() }
    mut q = r
    for i in 1 until 5 {
        q = r
        r = R { n: i, s: "r" + i.to_string() }
    }
    print(q.s + r.s)
    mut u = r
    mut v = q
    for i in 0 until 3 {
        w = u
        u = v
        v = w
    }
    print(u.s + v.s)
}
"#,
        r#"55 89 34
20 10
r3r4
r3r4
"#,
    );
}

/// C leaves the order of operands open; Ostrin does not.
#[test]
fn operands_are_evaluated_from_left_to_right() {
    assert_every_emitter_agrees(
        "operands_are_evaluated_from_left_to_right",
        r#"record R {
    mut n: Int
}
impl R {
    fn touch(self, d: Int) -> Int {
        mut me = self
        me.n = me.n + d
        me.n * 100
    }
}
fn say(k: Int) -> Int {
    print(k)
    k
}
fn three(a: Int, b: Int, c: Int) -> Int { a * 100 + b * 10 + c }
fn main() -> Void {
    x = R { n: 1 }
    print(x.touch(5) - x.n)
    print(x.n + x.touch(5))
    print(say(1) + say(2) * say(3))
    print(three(say(1), say(2), say(3)))
    print([say(4), say(5)])
    print(three(x.n, x.touch(1), x.n))
    if x.n < x.touch(1) - x.n * 99 { print("less") }
    mut total = x.n
    total = total + x.touch(1) + x.n
    print(total)
    mut xs = [1, 2, 3]
    xs[say(0)] = say(9)
    print(xs[say(1)] - say(1))
}
"#,
        r#"594
1106
1
2
3
7
1
2
3
123
4
5
[4, 5]
13112
less
1427
0
9
1
1
1
"#,
    );
}

/// The same with methods, records and collections.
#[test]
fn operands_keep_their_order_in_methods_and_literals() {
    assert_every_emitter_agrees(
        "operands_keep_their_order_in_methods_and_literals",
        r#"enum Tree {
    Leaf
    Num(value: Int)
    Add(left: Tree, right: Tree)
}
enum K {
    A
    B(Int)
}
record R {
    mut n: Int
}
impl R {
    fn touch(self, d: Int) -> Int {
        mut me = self
        me.n = me.n + d
        me.n * 100
    }
}
fn say(k: Int) -> Int {
    print(k)
    k
}
fn three(a: Int, b: Int, c: Int) -> Int { a * 100 + b * 10 + c }
fn main() -> Void {
    mut last = Num(3)
    last = match last {
        Num(value) => Add(last, Leaf),
        other => other,
    }
    print(last)
    x = R { n: 1 }
    k = match B(say(7)) { B(n) if n > 1 => n - x.touch(2), _ => 0, }
    print(k)
    print(x.touch(5) - x.n)
    print(x.n + x.touch(5))
    print(say(1) + say(2) * say(3))
    print(three(say(1), say(2), say(3)))
    print([say(4), say(5)])
    print(three(x.n, x.touch(1), x.n))
    if x.n < x.touch(1) - x.n * 99 { print("less") }
    mut total = x.n
    total = total + x.touch(1) + x.n
    print(total)
    mut xs = [1, 2, 3]
    xs[say(0)] = say(9)
    print(xs[say(1)] - say(1))
    y = R { n: x.touch(1) - x.n }
    print(y.n)
    print(x.n.to_string() + x.touch(1).to_string() + x.n.to_string())
    print("${x.n} ${x.touch(1)} ${x.n}")
    print(x.touch(1) == x.n * 100)
    m = Map<Int, Int>()
    mut mm = m
    mm.set(say(3), say(4))
    print(mm.get(3))
    print([x.n, x.touch(1), x.n])
    print(B(x.n - x.touch(1)))
}
"#,
        r#"Add(left: Num(value: 3), right: Leaf)
7
-293
792
1308
1
2
3
7
1
2
3
123
4
5
[4, 5]
15314
less
1631
0
9
1
1
1
1683
17180018
18 1900 19
true
3
4
Some(4)
[20, 2100, 21]
B(-2179)
"#,
    );
}

/// Changing the list, or the bound of a range, inside the loop does not change what the loop visits.
#[test]
fn a_loop_visits_the_elements_its_list_had_when_it_started() {
    assert_every_emitter_agrees(
        "a_loop_visits_the_elements_its_list_had_when_it_started",
        r#"record Box {
    mut items: List<String>
}
impl Box {
    fn all(self) -> List<String> { self.items }
    fn grow(self, x: String) -> Int {
        mut me = self
        me.items.push(x + "!")
        me.items.length()
    }
}
fn make(n: Int) -> List<Int> { [n, n + 1, n + 2] }
fn main() -> Void {
    b = Box { items: ["a" + 1.to_string(), "b" + 2.to_string()] }
    for x in b.all() { print(b.grow(x)) }
    for x in b.items { print(b.grow(x)) }
    print(b.items)
    mut n = 5
    mut t = 0
    for i in 0 until n {
        n = n - 1
        t = t * 10 + i
    }
    print(t)
    i = 3
    for i in i until i + 3 { print(i) }
    for x in make(2) { t = t + make(x).length() }
    print(t)
    mut grid = [[1, 2], [3, 4]]
    for row in grid {
        grid.push([row.length()])
        mut own = row
        for v in own {
            own.push(v)
            t = t + v
        }
    }
    print(grid)
    print(t)
}
"#,
        r#"3
4
5
6
7
8
[a1, b2, a1!, b2!, a1!, b2!, a1!!, b2!!]
1234
3
4
5
1243
[[1, 2, 1, 2], [3, 4, 3, 4], [2], [2]]
1253
"#,
    );
}

/// Also when an arm leaves the function or the loop.
#[test]
fn a_match_releases_the_value_made_for_it() {
    assert_every_emitter_agrees(
        "a_match_releases_the_value_made_for_it",
        r#"enum K {
    Dot
    Text(String)
    Two(K, K)
}
fn mk(i: Int) -> K { if i > 1 { Two(Text("a" + i.to_string()), Dot) } else { Text("b" + i.to_string()) } }
fn name(i: Int) -> String {
    match mk(i) { Two(Text(s), _) => s, Text(s) => s + "!", _ => "none", }
}
fn early(i: Int) -> String {
    match mk(i) {
        Text(s) => { return s },
        other => print(other),
    }
    "end"
}
fn opt(i: Int) -> Option<String> { if i > 1 { Some("o" + i.to_string()) } else { None } }
fn main() -> Void {
    for i in 0 until 4 {
        print(name(i))
        print(early(i))
        print(match opt(i) { Some(s) => s, None => "-", })
        match mk(i) { Text(s) => { if i == 1 { break } }, _ => print(i), }
    }
    print("p" + match opt(5) { Some(s) => s + "x", None => "-", })
}
"#,
        r#"b0!
b0
-
b1!
b1
-
po5x
"#,
    );
}

/// `try` lends the payload of a named value and gives away the one of a temporary.
#[test]
fn a_payload_taken_with_try_has_an_owner() {
    assert_every_emitter_agrees(
        "a_payload_taken_with_try_has_an_owner",
        r#"record R {
    s: String
}
fn mk(i: Int) -> Result<R, String> { if i > 2 { Err("bad" + i.to_string()) } else { Ok(R { s: "a" + i.to_string() }) } }
fn op(i: Int) -> Option<String> { if i > 2 { None } else { Some("o" + i.to_string()) } }
fn len(r: R) -> Int { r.s.length() }
fn slen(r: String) -> Int { r.length() }
fn a1(i: Int) -> Result<Int, String> {
    Ok(len(try mk(i)))
}
fn a2(i: Int) -> Result<R, String> {
    m = mk(i)
    x = try m
    n = len(try m)
    print(n)
    mut y = x
    y = try m
    print(y.s + x.s)
    Ok(R { s: x.s + (try m).s })
}
fn a3(i: Int) -> Option<String> {
    m = op(i)
    x = try m
    print(slen(try m) + slen(try op(i)))
    xs = [try m, x, try op(i)]
    print(xs.join(",") + (try m) + (try op(i)))
    Some(try m)
}
fn a4(i: Int) -> Option<String> {
    m = op(i)
    y = if i > 0 { try m } else { "z" }
    Some(y)
}
fn main() -> Void {
    for i in 1 until 4 {
        match a1(i) { Ok(n) => print(n), Err(e) => print(e), }
        match a2(i) { Ok(n) => print(n.s), Err(e) => print(e), }
        match a3(i) { Some(n) => print(n), None => print("none"), }
        match a4(i) { Some(n) => print(n), None => print("none"), }
    }
}
"#,
        r#"2
2
a1a1
a1a1
4
o1,o1,o1o1o1
o1
o1
2
2
a2a2
a2a2
4
o2,o2,o2o2o2
o2
o2
bad3
bad3
none
none
"#,
    );
}

/// `drop` of a parameter or of a shared value used to free memory that was still in use.
#[test]
fn drop_leaves_the_other_owners_of_a_value_alone() {
    assert_every_emitter_agrees(
        "drop_leaves_the_other_owners_of_a_value_alone",
        r#"record R {
    s: String
}
fn mk(i: Int) -> R { R { s: "a" + i.to_string() } }
fn eat(r: R) -> Int {
    n = r.s.length()
    drop(r)
    n
}
fn main() -> Void {
    a = mk(1)
    b = a
    drop(a)
    c = mk(2)
    print(b.s)
    print(eat(b))
    d = mk(3)
    print(b.s + c.s + d.s)
    print(eat(mk(4)))
    drop(c)
    e = mk(5)
    print(d.s + e.s)
}
"#,
        r#"a1
2
a1a2a3
2
a3a5
"#,
    );

    // A task that is cancelled later still releases the child it dropped: `drop` changes nothing there.
    let cancelled = |name: &str, drop: &str| -> Option<String> {
        let source = r#"fn main() -> Void {
    ready = channel<Int>()
    gate = channel<Int>()
    spawn_scope {
        parent = spawn {
            child = spawn { "child${1}" }
            DROP
            ready.send(1)
            gate.receive()
            print("must not run")
        }
        spawn {
            ready.receive()
            print(parent.cancel())
        }
        yield()
    }
}
"#
        .replace("DROP", drop);
        let file = temp_source(name, &source);
        let exe = temp_artifact(&format!("{name}.exe"));
        let compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
            .args(["--compile", "--leak-check", "--out", &exe, &file])
            .env("OSTRIN_NO_IR_CODEGEN", "1")
            .output()
            .expect("run ostrinc");
        if skip_if_no_c_compiler(&compile) {
            return None;
        }
        assert!(compile.status.success(), "{}", stderr(&compile));
        let native = Command::new(&exe).output().expect("run native program");
        let _ = fs::remove_file(&exe);
        assert_eq!(stdout(&native).trim(), "true", "{}", stderr(&native));
        let report = stderr(&native);
        let live = report
            .split_whitespace()
            .find(|word| word.starts_with("live_allocations="));
        Some(live.expect("a leak report").to_string())
    };
    assert_eq!(
        cancelled("drop_before_cancel", "drop(child)"),
        cancelled("no_drop_before_cancel", "")
    );
}

/// `unwrap_or` and `ok_or` skip their argument when they do not need it, and the result has its own reference.
#[test]
fn a_fallback_is_evaluated_only_when_there_is_no_value() {
    assert_every_emitter_agrees(
        "a_fallback_is_evaluated_only_when_there_is_no_value",
        r#"record R {
    s: String
}
fn mk(i: Int) -> Result<R, String> { if i > 2 { Err("bad" + i.to_string()) } else { Ok(R { s: "a" + i.to_string() }) } }
fn op(i: Int) -> Option<String> { if i > 2 { None } else { Some("o" + i.to_string()) } }
fn n(i: Int) -> Option<Int> { if i > 2 { None } else { Some(i) } }
fn say(s: String) -> String {
    print("say " + s)
    s
}
fn main() -> Void {
    d = R { s: "d" + 0.to_string() }
    t = "t" + 0.to_string()
    for i in 2 until 4 {
        o = op(i)
        m = mk(i)
        a = o.unwrap_or(t)
        b = o.unwrap_or("z" + a)
        c = op(i).unwrap_or(t)
        e = op(i).unwrap_or(say("y" + c))
        print(a + b + c + e + o.unwrap_or("lit") + op(i).unwrap_or("lit"))
        f = m.unwrap_or(d)
        g = mk(i).unwrap_or(d)
        h = mk(i).unwrap_or(R { s: f.s + g.s })
        print(f.s + g.s + h.s + m.unwrap_or(R { s: "q" }).s)
        r1 = o.ok_or(t)
        r2 = op(i).ok_or("e" + t)
        r3 = o.ok_or("none")
        print(r1.unwrap_or("1") + r2.unwrap_or("2") + r3.unwrap_or("3"))
        print(n(i).unwrap_or(9) + n(i).unwrap_or(n(i - 1).unwrap_or(0)))
    }
    print(t + d.s)
}
"#,
        r#"o2o2o2o2o2o2
a2a2a2a2
o2o2o2
4
say yt0
t0zt0t0yt0litlit
d0d0d0d0q
123
11
t0d0
"#,
    );
}

/// `Some(3)` matched any `Some` in native programs, and so did other literals inside a wrapper, a record or a variant.
#[test]
fn native_patterns_test_every_part() {
    assert_every_emitter_agrees(
        "native_patterns_test_every_part",
        r#"enum K {
    Dot
    Num(Int)
    Rect(w: Int, h: Int)
    Text(String)
    Two(K, K)
    May(value: Option<Int>)
    Res(Result<Int, String>)
    Box(p: P)
}
record P {
    x: Int
    s: String
    k: Option<Int>
}
enum G<T> {
    Nil
    One(T)
    Pair(a: T, b: G<T>)
}
fn opt(o: Option<Int>) -> String { match o { Some(3) => "three", Some(4 to 6) => "4-6", Some(n) if n < 0 => "neg ${n}", None => "none", Some(n) => "n${n}", } }
fn opts(o: Option<String>) -> String { match o { Some("a") => "is a", Some(s) => s, None => "none", } }
fn oopt(o: Option<Option<Int>>) -> String { match o { Some(None) => "some none", Some(Some(1)) => "one", Some(Some(n)) => "n${n}", None => "none", } }
fn res(r: Result<Int, String>) -> String { match r { Ok(1) => "ok1", Ok(n) => "ok${n}", Err("bad") => "BAD", Err(e) => e, } }
fn rec(p: P) -> String { match p { P(x: 1, s: a, k: _) => "one " + a, P(x: _, s: "z", k: _) => "z", P(x: n, s: _, k: Some(5)) => "five ${n}", P(x: _, s: _, k: None) => "nok", _ => "other", } }
fn kk(k: K) -> String {
    match k {
        Dot => "dot",
        Num(1) => "one",
        Num(n) => "num${n}",
        Rect(h: 4, w: _) => "h4",
        Rect(h: b, w: a) => "w${a} h${b}",
        Text("hi") => "HI",
        Text(t) => t,
        Two(Dot, Text("x")) => "dot x",
        Two(Num(a), Num(b)) => "sum ${a + b}",
        Two(Two(_, Dot), _) => "deep",
        Two(_, _) => "two",
        May(value: Some(2)) => "may2",
        May(value: None) => "maynone",
        May(value: Some(n)) => "may${n}",
        Res(Ok(1)) => "res1",
        Res(Err(e)) => "res " + e,
        Res(_) => "res?",
        Box(p: P(x: 1, s: _, k: _)) => "box1",
        Box(p) => "box " + p.s,
    }
}
fn g(v: G<Int>) -> String { match v { Nil => "nil", One(1) => "g1", One(n) => "g${n}", Pair(a: 1, b: Nil) => "1nil", Pair(a: a, b: One(b)) => "${a},${b}", Pair(a: _, b: _) => "pair", } }
fn text(s: String) -> Int { match s { "a" => 1, "b" => 2, _ => 0, } }
fn main() -> Void {
    for i in [3, 5, -2, 9] { print(opt(Some(i))) }
    print(opt(None))
    print(opts(Some("a")) + opts(Some("b")) + opts(None))
    print(oopt(Some(None)) + oopt(Some(Some(1))) + oopt(Some(Some(7))) + oopt(None))
    print(res(Ok(1)) + res(Ok(2)) + res(Err("bad")) + res(Err("e")))
    print(rec(P { x: 1, s: "q", k: None }) + rec(P { x: 2, s: "z", k: None }) + rec(P { x: 3, s: "q", k: Some(5) }) + rec(P { x: 3, s: "q", k: None }) + rec(P { x: 3, s: "q", k: Some(1) }))
    ks = [Dot, Num(1), Num(8), Rect(w: 4, h: 3), Rect(w: 3, h: 4), Text("hi"), Text("yo"), Two(Dot, Text("x")), Two(Dot, Text("y")), Two(Num(2), Num(5)), Two(Two(Dot, Dot), Dot), May(value: Some(2)), May(value: None), May(value: Some(6)), Res(Ok(1)), Res(Ok(3)), Res(Err("no")), Box(p: P { x: 1, s: "b", k: None }), Box(p: P { x: 2, s: "c", k: None })]
    for k in ks { print(kk(k)) }
    print(g(Nil) + g(One(1)) + g(One(4)) + g(Pair(a: 1, b: Nil)) + g(Pair(a: 2, b: One(3))) + g(Pair(a: 2, b: Nil)))
    print(text("a") + text("b") * 10 + text("c"))
}
"#,
        r#"three
4-6
neg -2
n9
none
is abnone
some noneonen7none
ok1ok2BADe
one qzfive 3nokother
dot
one
num8
w4 h3
h4
HI
yo
dot x
two
sum 7
deep
may2
maynone
may6
res1
res?
res no
box1
box c
nilg1g41nil2,3pair
21
"#,
    );
}

/// The C type of a wrapper has to come before the enum that holds it, and the other way round.
#[test]
fn enums_can_hold_options_and_results() {
    assert_every_emitter_agrees(
        "enums_can_hold_options_and_results",
        r#"enum E {
    A(Option<String>)
    B(List<Option<Int>>)
    C(Result<List<Int>, String>)
    D(Option<E>)
}
record H {
    e: E
    o: Option<E>
}
fn f(e: E) -> String {
    match e {
        A(Some("x")) => "X",
        A(Some(s)) => s,
        A(None) => "-",
        B(l) => "${l.length()}",
        C(Ok(l)) => "${l}",
        C(Err(s)) => s,
        D(Some(A(Some(s)))) => "deep " + s,
        D(Some(other)) => "D" + f(other),
        D(None) => "Dnone",
    }
}
fn main() -> Void {
    es = [A(Some("x")), A(Some("q" + 1.to_string())), A(None), B([Some(1), None]), C(Ok([1, 2])), C(Err("err")), D(Some(A(Some("w" + 2.to_string())))), D(Some(D(None))), D(None)]
    for e in es { print(f(e)) }
    h = H { e: es[1], o: Some(es[6]) }
    print(match h { H(e: A(Some(s)), o: Some(D(_))) => s, _ => "no", })
    print(match h.o { Some(e) => f(e), None => "none", })
    print(es)
}
"#,
        r#"X
q1
-
2
[1, 2]
err
deep w2
DDnone
Dnone
q1
deep w2
[A(Some(x)), A(Some(q1)), A(None), B([Some(1), None]), C(Ok([1, 2])), C(Err(err)), D(Some(A(Some(w2)))), D(Some(D(None))), D(None)]
"#,
    );
}

/// `Nil` and `None` alone do not say what they could hold.
#[test]
fn a_list_takes_its_type_from_all_its_elements() {
    assert_every_emitter_agrees(
        "a_list_takes_its_type_from_all_its_elements",
        r#"enum G<T> {
    Nil
    One(T)
    Pair(a: T, b: G<T>)
}
fn g(v: G<Int>) -> Int { match v { Nil => 0, One(n) => n, Pair(a: a, b: b) => a + g(b), } }
fn main() -> Void {
    xs = [Nil, One(1), Pair(a: 2, b: One(3))]
    mut t = 0
    for v in xs { t = t + g(v) }
    print(t)
    mut v = One(3)
    v = Nil
    print(g(v))
}
"#,
        r#"6
0
"#,
    );
}

/// The same with `Option` and `Result`.
#[test]
fn a_list_of_wrappers_takes_its_type_from_all_its_elements() {
    assert_every_emitter_agrees(
        "a_list_of_wrappers_takes_its_type_from_all_its_elements",
        r#"fn main() -> Void {
    xs = [None, Some(1), None]
    print(xs)
    ys = [Ok(1), Err("a")]
    print(ys)


    z = if xs.length() > 1 { None } else { Some("s") }
    print(z)
}
"#,
        r#"[None, Some(1), None]
[Ok(1), Err(a)]
None
"#,
    );
}

/// Ranges of integers compare exactly, however large.
#[test]
fn patterns_accept_signs_and_ranges_of_letters() {
    assert_every_emitter_agrees(
        "patterns_accept_signs_and_ranges_of_letters",
        r#"fn kind(c: Char) -> Int { match c { 'a' => 1, 'b' to 'd' => 2, _ => 0, } }
fn f(x: Float) -> String { match x { 1.5 => "a", 2.0 to 3.0 => "b", _ => "c", } }
fn s8(x: Int) -> String { match x { -1 => "m", 0 => "z", _ => "p", } }
fn main() -> Void {
    print(kind('a') + kind('c') * 10 + kind('z'))
    print(f(1.5) + f(2.5) + f(9.0))
    print(s8(-1) + s8(0) + s8(4))
    print(far(9007199254740993) + far(9007199254740992) + far(-1))
    print(word("c") + word("z"))
}
fn far(n: Int) -> String { match n { 0 to 9007199254740992 => "in", _ => "out", } }
fn word(s: String) -> String { match s { "a" to "f" => "low", _ => "high", } }
"#,
        r#"21
abc
mzp
outinout
lowhigh
"#,
    );
    // The same inside a constructor. A range with a bound that is not a number holds nothing.
    assert_every_emitter_agrees(
        "patterns_accept_signs_inside_a_constructor",
        r#"enum E {
    Num(n: Int)
    Pair(a: Int, b: Float)
    Empty
}

fn o(x: Option<Int>) -> String {
    match x {
        Some(-1) => "minus one",
        Some(-9 to -5) => "low",
        Some(n) => "n",
        None => "none",
    }
}

fn r(x: Result<Int, Int>) -> String {
    match x {
        Ok(-1) => "ok-1",
        Err(-2) => "err-2",
        _ => "other",
    }
}

fn e(x: E) -> String {
    match x {
        Num(-5 to -1) => "neg",
        Num(n) => "num",
        Pair(-1, -2.5) => "pair",
        Pair(a: -3, b: b) => "a",
        _ => "rest",
    }
}

fn place(x: Float) -> String {
    match x {
        0.0 to (0.0 / 0.0) => "up to nan",
        -1.5 to 9.0 => "inside",
        _ => "outside",
    }
}

fn main() -> Void {
    print(place(5.0))
    print(place(0.0 / 0.0))
    print(o(Some(-1)))
    print(o(Some(-6)))
    print(o(Some(1)))
    print(r(Ok(-1)))
    print(r(Err(-2)))
    print(r(Ok(1)))
    print(e(Num(-3)))
    print(e(Num(3)))
    print(e(Pair(-1, -2.5)))
    print(e(Pair(-3, 0.0)))
    print(e(Empty))
}
"#,
        "inside\noutside\nminus one\nlow\nn\nok-1\nerr-2\nother\nneg\nnum\npair\na\nrest\n",
    );
}

/// Replacing the field that holds the list, inside the loop, used to free the list that native code was reading.
#[test]
fn a_loop_keeps_the_list_whose_field_is_replaced() {
    assert_every_emitter_agrees(
        "a_loop_keeps_the_list_whose_field_is_replaced",
        r#"record Box {
    mut items: List<String>
}

fn reset(b: Box) -> Void {
    mut c = b
    c.items = ["new ${c.items.length()}"]
}

fn main() -> Void {
    mut b = Box { items: ["a${1}", "b${2}", "c${3}"] }
    for x in b.items {
        b.items = ["z${x}"]
        print(x)
    }
    mut d = Box { items: ["a${1}", "b${2}", "c${3}"] }
    for x in d.items {
        reset(d)
        print(x)
    }
    mut l = ["p${1}", "q${2}"]
    for x in l {
        l = ["w${x}"]
        print(x)
    }
    print(l)
}
"#,
        r#"a1
b2
c3
a1
b2
c3
p1
q2
[wq2]
"#,
    );
}

/// Through a method, a recursive function, a closure or the owner of the list.
#[test]
fn a_loop_copes_with_every_way_to_change_its_list() {
    assert_every_emitter_agrees(
        "a_loop_copes_with_every_way_to_change_its_list",
        r#"record Box {
    mut items: List<String>
}

trait Grow {
    fn grow(self, s: String) -> Void
    fn peek(self) -> Int
}

impl Grow for Box {
    fn grow(self, s: String) -> Void {
        mut me = self
        me.items.push("g${s}")
    }
    fn peek(self) -> Int { self.items.length() }
}

fn fresh() -> Box {
    Box { items: ["a${1}", "b${2}", "c${3}"] }
}

fn show_all(xs: List<String>, b: Box) -> Void {
    mut c = b
    for x in xs {
        c.items = ["r${x}"]
        print(x)
    }
}

fn drop_last(xs: List<String>) -> Void {
    mut ys = xs
    if ys.length() > 1 { ys.remove_at(ys.length() - 1) }
}

fn odd(n: Int, xs: List<String>) -> Bool {
    if n == 0 { return false }
    even(n - 1, xs)
}

fn even(n: Int, xs: List<String>) -> Bool {
    mut ys = xs
    if n == 0 {
        ys.push("end")
        return true
    }
    odd(n - 1, xs)
}

fn apply(f: fn(String) -> Void, s: String) -> Void {
    f(s)
}

fn main() -> Void {
    mut b = fresh()
    for x in b.items {
        b = Box { items: ["n${x}"] }
        print(x)
    }
    print(b.items)
    c = fresh()
    show_all(c.items, c)
    print(c.items)
    d = fresh()
    for x in d.items {
        d.grow(x)
        print("${x} ${d.peek()}")
    }
    e = ["1", "2", "3"]
    for x in e {
        drop_last(e)
        print(x)
    }
    print(e)
    g = ["1", "2", "3"]
    for x in g {
        print(even(4, g))
        print(x)
    }
    print(g)
    mut k = ["k${1}", "k${2}"]
    for x in k {
        apply(fn(s) { k.push(s) }, "k+${x}")
        print(x)
    }
    print(k)
    mut q = ["q${1}", "q${2}"]
    for x in q {
        q.push("p${x}")
        print("${x} ${q.length()}")
    }
    print(q)
    mut nested = [["a${1}"], ["b${2}"]]
    for row in nested {
        nested.set(0, ["z"])
        for x in row { print(x) }
    }
    print(nested)
}
"#,
        r#"a1
b2
c3
[nc3]
a1
b2
c3
[rc3]
a1 4
b2 5
c3 6
1
2
3
[1]
true
1
true
2
true
3
[1, 2, 3, end, end, end]
k1
k2
[k1, k2, k+k1, k+k2]
q1 3
q2 4
[q1, q2, pq1, pq2]
a1
b2
[[z], [b2]]
"#,
    );
}

/// Through a match, an argument, a method and a closure: each used to read freed memory in native programs.
#[test]
fn a_value_outlives_the_owner_that_replaces_it() {
    assert_every_emitter_agrees(
        "a_value_outlives_the_owner_that_replaces_it",
        r#"record Box {
    mut items: List<String>
}

trait Grow {
    fn grow(self, s: String) -> Void
    fn peek(self) -> Int
}

impl Grow for Box {
    fn grow(self, s: String) -> Void {
        mut me = self
        me.items.push("g${s}")
    }
    fn peek(self) -> Int { self.items.length() }
}

enum Holder {
    Full(xs: List<String>)
    Empty
}

fn fresh() -> Box {
    Box { items: ["a${1}", "b${2}", "c${3}"] }
}

fn show_all(xs: List<String>, b: Box) -> Void {
    mut c = b
    for x in xs {
        c.items = ["r${x}"]
        print(x)
    }
    print(xs)
}

fn drop_last(xs: List<String>) -> Void {
    mut ys = xs
    if ys.length() > 1 { ys.remove_at(ys.length() - 1) }
}

fn odd(n: Int, xs: List<String>) -> Bool {
    if n == 0 { return false }
    even(n - 1, xs)
}

fn even(n: Int, xs: List<String>) -> Bool {
    mut ys = xs
    if n == 0 {
        ys.push("end")
        return true
    }
    odd(n - 1, xs)
}

fn apply(f: fn(String) -> Void, s: String) -> Void {
    f(s)
}

fn main() -> Void {
    mut b = fresh()
    for x in b.items {
        b = Box { items: ["n${x}"] }
        print(x)
    }
    print(b.items)
    mut h = Full(["h${1}", "h${2}"])
    match h {
        Full(xs) => {
            for x in xs {
                h = Empty
                print(x)
            }
            print(xs)
        },
        Empty => print("empty"),
    }
    c = fresh()
    show_all(c.items, c)
    print(c.items)
    d = fresh()
    for x in d.items {
        d.grow(x)
        print("${x} ${d.peek()}")
    }
    e = ["1", "2", "3"]
    for x in e {
        drop_last(e)
        print(x)
    }
    print(e)
    g = ["1", "2", "3"]
    for x in g {
        print(even(4, g))
        print(x)
    }
    print(g)
    mut k = ["k${1}", "k${2}"]
    for x in k {
        apply(fn(s) { k.push(s) }, "k+${x}")
        print(x)
    }
    print(k)
    mut q = ["q${1}", "q${2}"]
    for x in q {
        q.push("p${x}")
        print("${x} ${q.length()}")
    }
    print(q)
    mut nested = [["a${1}"], ["b${2}"]]
    for row in nested {
        nested.set(0, ["z"])
        for x in row { print(x) }
    }
    print(nested)
}
"#,
        r#"a1
b2
c3
[nc3]
h1
h2
[h1, h2]
a1
b2
c3
[a1, b2, c3]
[rc3]
a1 4
b2 5
c3 6
1
2
3
[1]
true
1
true
2
true
3
[1, 2, 3, end, end, end]
k1
k2
[k1, k2, k+k1, k+k2]
q1 3
q2 4
[q1, q2, pq1, pq2]
a1
b2
[[z], [b2]]
"#,
    );
    // The names that the compiler gives to such values keep clear of the names of the program.
    assert_every_emitter_agrees(
        "held_values_have_free_names",
        r#"record P {
    mut name: String
}

fn show(a: String, b: String, p: P) -> Void {
    mut q = p
    q.name = "new${1}"
    print("${a} ${b}")
}

fn unused(p: P, ostrin_held_1: Int) -> Void {
    show(p.name, "u", p)
}

fn main() -> Void {
    p = P { name: "old${1}" }
    ostrin_held_2 = "mine${2}"
    show(p.name, ostrin_held_2, p)
    mut ostrin_held_3 = "first"
    if p.name.length() > 0 {
        ostrin_held_3 = "second${7}"
        show(p.name, ostrin_held_3, p)
    }
    print(ostrin_held_3)
    unused(P { name: "x${3}" }, 5)
}
"#,
        "old1 mine2\nnew1 second7\nsecond7\nx3 u\n",
    );
}

/// The arm, or a function that it calls, can replace the value being matched.
#[test]
fn a_matched_payload_outlives_its_enum() {
    assert_every_emitter_agrees(
        "a_matched_payload_outlives_its_enum",
        r#"record Box {
    mut items: List<String>
}

enum Holder {
    Full(xs: List<String>)
    Empty
}

record Keeper {
    mut h: Holder
    mut o: Option<List<String>>
}

fn swap(xs: List<String>, b: Box) -> Void {
    mut c = b
    c.items = ["r${xs.length()}"]
    print(xs)
}

fn clear(k: Keeper) -> Void {
    mut m = k
    m.h = Empty
    m.o = None
}

fn main() -> Void {
    mut h = Full(["h${1}", "h${2}"])
    match h {
        Full(xs) => {
            h = Empty
            print(xs)
        },
        Empty => print("empty"),
    }
    mut l = Full(["l${1}", "l${2}"])
    match l {
        Full(xs) => {
            for x in xs {
                l = Empty
                print(x)
            }
        },
        Empty => print("empty"),
    }
    c = Box { items: ["a${1}", "b${2}"] }
    swap(c.items, c)
    print(c.items)
    k = Keeper { h: Full(["k${1}"]), o: Some(["o${1}"]) }
    match k.h {
        Full(xs) => {
            clear(k)
            print(xs)
        },
        Empty => print("empty"),
    }
    k2 = Keeper { h: Full(["k${1}"]), o: Some(["o${1}"]) }
    match k2.o {
        Some(xs) => {
            clear(k2)
            print(xs)
        },
        None => print("empty"),
    }
}
"#,
        r#"[h1, h2]
l1
l2
[a1, b2]
[r2]
[k1]
[o1]
"#,
    );
    // A function value can replace the variable that is being matched.
    assert_every_emitter_agrees(
        "a_matched_payload_outlives_its_variable",
        r#"record Box {
    mut items: List<String>
}

enum Holder {
    Full(b: Box)
    Empty
}

fn swap(b: Box) -> Void {
    mut c = b
    c.items = ["s${1}"]
}

fn main() -> Void {
    mut h = Full(Box { items: ["a${1}"] })
    f = fn(n) { h = Empty }
    match h {
        Full(b) => {
            f(1)
            swap(b)
            print(b.items)
        },
        Empty => print("empty"),
    }
    k = Full(Box { items: ["k${1}"] })
    match k {
        Full(b) => {
            match b.items[0] {
                "z" => print("z"),
                s => {
                    swap(b)
                    print(s)
                },
            }
            print(b.items)
        },
        Empty => print("empty"),
    }
}
"#,
        "[s1]\nk1\n[s1]\n",
    );
}

/// `p.name + rename(p)` printed freed memory.
#[test]
fn an_operand_outlives_the_field_it_came_from() {
    assert_every_emitter_agrees(
        "an_operand_outlives_the_field_it_came_from",
        r#"record P {
    mut name: String
    mut tags: List<String>
}

record Pair {
    a: String
    b: String
}

fn rename(p: P, n: String) -> String {
    mut q = p
    q.name = "n${n}"
    q.tags = ["t${n}"]
    "done${n}"
}

fn show(name: String, p: P) -> Void {
    rename(p, "x")
    print(name)
}

fn main() -> Void {
    p = P { name: "a${1}", tags: ["g${1}"] }
    show(p.name, p)
    print(p.name + rename(p, "y"))
    print(p.name == rename(p, "z"))
    print("${p.name} ${rename(p, "w")}")
    print([p.name, rename(p, "v")])
    pair = Pair { a: p.name, b: rename(p, "u") }
    print(pair)
    print([p.tags, [rename(p, "s")]])
    print(p.name.contains(rename(p, "r")))
    list = [p]
    show(list[0].name, list[0])
    print(p)
}
"#,
        r#"a1
nxdoney
false
nz donew
[nw, donev]
Pair { a: nv, b: doneu }
[[tu], [dones]]
false
nr
P { name: nx, tags: [tx] }
"#,
    );
}

/// The same inside other calls, conditions and loops.
#[test]
fn held_operands_can_be_nested() {
    assert_every_emitter_agrees(
        "held_operands_can_be_nested",
        r#"record P {
    mut name: String
    mut tags: List<String>
}

fn mk(n: Int) -> String {
    "v${n}"
}

fn size(xs: List<String>) -> Int {
    xs.length()
}

fn show(name: String, p: P) -> String {
    mut q = p
    q.name = "new${name}"
    q.tags = [name]
    "shown${name}"
}

fn main() -> Void {
    keep = mk(0)
    p = P { name: mk(1), tags: [keep] }
    show(p.name, p)
    print(show(p.name, p).length())
    print(show(p.name, p) + show(p.name, p))
    print([show(p.name, p)].length())
    for t in p.tags {
        print(show(p.name, p) == t)
    }
    r = if show(p.name, p).contains("n") { p.name + show(p.name, p) } else { keep }
    print(r)
    print(p)
}
"#,
        r#"10
shownnewnewv1shownnewnewnewv1
1
false
newnewnewnewnewnewnewv1shownnewnewnewnewnewnewnewv1
P { name: newnewnewnewnewnewnewnewv1, tags: [newnewnewnewnewnewnewv1] }
"#,
    );
}

/// Texts, lists and options made only to be passed or compared.
#[test]
fn built_in_methods_release_the_values_made_for_them() {
    assert_every_emitter_agrees(
        "built_in_methods_release_the_values_made_for_them",
        r#"fn mk(n: Int) -> String {
    "v${n}"
}

fn ml(n: Int) -> List<String> {
    ["v${n}", "w${n}"]
}

fn main() -> Void {
    s = mk(1)
    xs = ml(1)
    print(s.contains(mk(1)))
    print(mk(1).starts_with(mk(1)))
    print(s.ends_with(mk(1)))
    print(s.split(mk(1)))
    print(s.replace(mk(1), mk(2)))
    print(xs.join(mk(1)))
    print(ml(2).join(mk(1)))
    print(ml(2).join(","))
    print(ml(1).fold(mk(9), fn(a, b) { a + b }))
    print(ml(1) == ml(1))
    print(ml(1) != xs)
    print(Some(mk(1)) == Some(mk(1)))
    print([1, 2].map(fn(x) { x + s.length() }))
}
"#,
        r#"true
true
true
[, ]
v2
v1v1w1
v2v1w2
v2,w2
v9v1w1
true
false
true
[3, 4]
"#,
    );
}

/// The last expression of a block can read the block's own values, also when its result is a number or nothing.
#[test]
fn a_block_keeps_its_values_until_its_last_expression_ends() {
    assert_every_emitter_agrees(
        "block_values_until_the_end",
        r#"record Term {
    xs: List<String>
    n: Int
}

fn count(t: Term) -> Int { t.xs.length() + t.n }

fn show(t: Term) -> Void { print(t.xs.join(",")) }

fn pick(o: Option<Int>) -> Int {
    match o {
        Some(n) => {
            t = Term { xs: ["a" + "n", "b" + "n"], n: n }
            count(t)
        },
        None => {
            xs = ["z" + "1"]
            xs[0].length()
        },
    }
}

fn tell(o: Option<Int>) -> Void {
    match o {
        Some(n) => {
            t = Term { xs: ["c" + "n"], n: n }
            show(t)
        },
        None => print("none"),
    }
}

fn nested(o: Option<Int>, p: Option<Int>) -> Bool {
    match o {
        Some(n) => {
            t = Term { xs: ["d" + "n"], n: n }
            match p {
                Some(m) => {
                    u = Term { xs: ["e" + "m"], n: m }
                    count(t) < count(u)
                },
                None => count(t) > 1,
            }
        },
        None => false,
    }
}

fn main() -> Void {
    print(pick(Some(3)))
    print(pick(None))
    tell(Some(4))
    tell(None)
    print(nested(Some(1), Some(2)))
    print(nested(Some(1), None))
    x = if pick(None) > 0 {
        s = "k" + "7"
        s.length()
    } else {
        0
    }
    print(x)
}
"#,
        "5\n2\ncn\nnone\ntrue\ntrue\n2\n",
    );
}

/// A task keeps its result: each `join` gives its own reference, and a result that nobody collects is released.
#[test]
fn a_task_can_be_joined_twice_or_never() {
    assert_every_emitter_agrees(
        "task_joined_twice",
        r#"record Item {
    name: String
}

fn main() -> Void {
    t = spawn { "text${1}" }
    a = t.join()
    b = t.join()
    print("${a} ${b}")
    r = spawn { Item { name: "item${2}" } }
    print(r.join().name)
    print(r.join().name)
    l = spawn { ["x${1}", "y${2}"] }
    print(l.join())
    print(l.join())
}
"#,
        "text1 text1\nitem2\nitem2\n[x1, y2]\n[x1, y2]\n",
    );
    assert_every_emitter_agrees(
        "task_results_by_value",
        r#"enum E {
    Full(s: String)
    Empty
}

fn main() -> Void {
    a = spawn { Some("some${1}") }
    match a.join() {
        Some(s) => print(s),
        None => print("none"),
    }
    b = spawn { Full("full${2}") }
    match b.join() {
        Full(s) => print(s),
        Empty => print("empty"),
    }
    match b.join() {
        Full(s) => print(s),
        Empty => print("empty"),
    }
    lost = spawn { Full("lost${3}") }
    other = spawn { Some("other${4}") }
    text = spawn { "text${5}" }
    yield()
    print("end")
}
"#,
        "some1\nfull2\nfull2\nend\n",
    );
}

/// A finished or cancelled task leaves the list of pending ones, so a long loop of tasks does not grow.
#[test]
fn finished_tasks_are_forgotten() {
    assert_every_emitter_agrees(
        "finished_tasks_are_forgotten",
        r#"fn work(n: Int) -> String {
    if n % 2 == 0 { yield() }
    "w${n}"
}

fn main() -> Void {
    mut total = 0
    for i in 0 until 2000 {
        spawn { work(i) }
        t = spawn { work(i) }
        total += t.join().length()
        u = spawn { "never${i}" }
        u.cancel()
        yield()
    }
    print(total)
    mut ts = List<Task<Int>>()
    for i in 0 until 50 { ts.push(spawn { i * i }) }
    mut sum = 0
    for t in ts { sum += t.join() + t.join() }
    print(sum)
}
"#,
        "8890\n80850\n",
    );
}

/// Cancelling a task releases once the children that it kept in lists and records.
#[test]
fn a_cancelled_task_can_keep_children_in_containers() {
    let source = r#"record Pool {
    mut tasks: List<Task<String>>
}

fn start(n: Int) -> Task<String> {
    spawn { "made${n}" }
}

fn keep(ts: List<Task<String>>) -> Int { ts.length() }

fn main() -> Void {
    gate = channel<Int>()
    parent = spawn {
        mut some = [spawn { "a${1}" }, spawn { "b${2}" }]
        some.push(spawn { "c${3}" })
        mut pool = Pool { tasks: [start(4)] }
        pool.tasks.push(start(5))
        first = some[0]
        some = []
        pool.tasks = [first]
        print(keep([spawn { "d${6}" }]))
        gate.receive()
        print("must not run ${pool.tasks.length()}")
    }
    stop = spawn { parent.cancel() }
    yield()
    print(stop.join())
    print("end")
}
"#;
    let file = temp_source("cancelled_children_in_containers", source);
    for variables in [
        &[][..],
        &["OSTRIN_NO_IR_CODEGEN"],
        &["OSTRIN_NO_IR_CODEGEN", "OSTRIN_NO_HIR_CODEGEN"],
    ] {
        let exe = temp_artifact("cancelled_children_in_containers.exe");
        let compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
            .args(["--compile", "--out", &exe, &file])
            .envs(variables.iter().map(|variable| (variable, "1")))
            .output()
            .expect("run ostrinc");
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(compile.status.success(), "{}", stderr(&compile));
        let native = Command::new(&exe).output().expect("run native program");
        let _ = fs::remove_file(&exe);
        assert_eq!(
            stdout(&native).replace("\r\n", "\n"),
            "1\ntrue\nend\n",
            "{}",
            stderr(&native)
        );
    }
}

/// What a `spawn` block returns belongs to the task, and its other locals are released, in every emitter.
#[test]
fn a_task_releases_its_locals_and_keeps_its_result() {
    assert_every_emitter_agrees(
        "task_locals",
        r#"record Item {
    name: String
}

fn pick(xs: List<String>) -> Option<String> { Some(xs[0]) }

fn main() -> Void {
    word = "w${1}"
    list = ["l${1}", "m${2}"]
    a = spawn { word }
    b = spawn { list }
    c = spawn {
        x = "x${3}"
        y = x
        y
    }
    d = spawn {
        it = Item { name: "n${4}" }
        it.name
    }
    e = spawn { list[1] }
    f = spawn { pick(list) }
    g = spawn {
        o = Some("o${5}")
        o
    }
    h = spawn {
        mut s = ""
        for w in list {
            t = "${w}!"
            if t.length() > 1 { s = s + t } else { continue }
        }
        s
    }
    i = spawn { if list.length() > 1 { word } else { "z${6}" } }
    j = spawn { Some(word) }
    k = spawn {
        z = ["q${7}"]
        fn() { z[0] }
    }
    print(a.join())
    print(b.join())
    print(c.join())
    print(d.join())
    print(e.join())
    print(f.join())
    print(g.join())
    print(h.join())
    print(i.join())
    print(j.join())
    q = k.join()
    print(q())
    print(word)
    print(list)
}
"#,
        "w1\n[l1, m2]\nx3\nn4\nm2\nSome(l1)\nSome(o5)\nl1!m2!\nw1\nSome(w1)\nq7\nw1\n[l1, m2]\n",
    );
}

/// A child inside `Some`, `Ok` or an enum is released once when its parent is cancelled.
#[test]
fn a_cancelled_task_can_wrap_its_children() {
    assert_every_emitter_agrees(
        "child_in_option",
        r#"record Box {
    mut t: Task<String>
}

enum Slot {
    Held(t: Task<String>)
    Free
}

fn made(n: Int) -> Task<String> {
    spawn { "m${n}" }
}

fn pack(n: Int) -> Result<Task<String>, String> {
    Ok(made(n))
}

fn main() -> Void {
    gate = channel<Int>()
    n = 1
    parent = spawn {
        if n > 0 {
        o = Some(spawn { "a${n}" })
        match o { Some(t) => print(t.join()), None => print("none"), }
        }
        gate.receive()
        print("must not run")
    }
    stop = spawn { parent.cancel() }
    yield()
    print(stop.join())
}
"#,
        "a1\ntrue\n",
    );
    assert_every_emitter_agrees(
        "child_in_result",
        r#"record Box {
    mut t: Task<String>
}

enum Slot {
    Held(t: Task<String>)
    Free
}

fn made(n: Int) -> Task<String> {
    spawn { "m${n}" }
}

fn pack(n: Int) -> Result<Task<String>, String> {
    Ok(made(n))
}

fn main() -> Void {
    gate = channel<Int>()
    n = 1
    parent = spawn {
        if n > 0 {
        o = pack(n)
        match o { Ok(t) => print(t.join()), Err(e) => print(e), }
        }
        gate.receive()
        print("must not run")
    }
    stop = spawn { parent.cancel() }
    yield()
    print(stop.join())
}
"#,
        "m1\ntrue\n",
    );
    assert_every_emitter_agrees(
        "child_in_enum",
        r#"record Box {
    mut t: Task<String>
}

enum Slot {
    Held(t: Task<String>)
    Free
}

fn made(n: Int) -> Task<String> {
    spawn { "m${n}" }
}

fn pack(n: Int) -> Result<Task<String>, String> {
    Ok(made(n))
}

fn main() -> Void {
    gate = channel<Int>()
    n = 1
    parent = spawn {
        if n > 0 {
        o = Held(spawn { "a${n}" })
        match o { Held(t) => print(t.join()), Free => print("free"), }
        }
        gate.receive()
        print("must not run")
    }
    stop = spawn { parent.cancel() }
    yield()
    print(stop.join())
}
"#,
        "a1\ntrue\n",
    );
}

/// With native threads, finished tasks are forgotten too, and tasks that outlive `main` do not touch freed memory.
#[test]
fn native_threads_forget_finished_tasks() {
    for (name, source, expected, leaks) in [
        (
            "threads_forget",
            r#"fn work(n: Int) -> String {
    if n % 2 == 0 { yield() }
    "w${n}"
}

fn main() -> Void {
    mut total = 0
    for i in 0 until 2000 {
        spawn { work(i) }
        t = spawn { work(i) }
        total += t.join().length()
        u = spawn { "never${i}" }
        u.cancel()
        yield()
    }
    print(total)
    mut ts = List<Task<Int>>()
    for i in 0 until 50 { ts.push(spawn { i * i }) }
    mut sum = 0
    for t in ts { sum += t.join() + t.join() }
    print(sum)
}
"#,
            "8890\n80850\n",
            true,
        ),
        (
            "threads_outlive_main",
            r#"fn main() -> Void {
    gate = channel<Int>()
    a = spawn {
        gate.close()
        "late${1}"
    }
    lost = spawn { "lost${2}" }
    print("end")
}
"#,
            "end\n",
            false,
        ),
    ] {
        let file = temp_source(name, source);
        let exe = temp_artifact(&format!("{name}.exe"));
        let compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
            .args([
                "--compile",
                "--native-threads",
                "--leak-check",
                "--out",
                &exe,
                &file,
            ])
            .output()
            .expect("run ostrinc");
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(compile.status.success(), "{}", stderr(&compile));
        for _ in 0..5 {
            let native = Command::new(&exe).output().expect("run native program");
            assert!(native.status.success(), "{name}: {}", stderr(&native));
            assert_eq!(stdout(&native).replace("\r\n", "\n"), expected, "{name}");
            if leaks {
                assert!(
                    stderr(&native).contains("live_allocations=0"),
                    "{name}: {}",
                    stderr(&native)
                );
            }
        }
        let _ = fs::remove_file(&exe);
    }
}

/// `join`, `receive` and `select` run only the tasks that they need, in the same order as the interpreter.
#[test]
fn native_waits_run_tasks_in_the_interpreter_order() {
    assert_every_emitter_agrees(
        "waits_in_order",
        r#"fn main() -> Void {
    ch = channel<Int>()
    a = spawn { print("a") }
    b = spawn {
        print("b")
        ch.send(1)
        "vb"
    }
    c = spawn {
        print("c")
        ch.send(2)
    }
    print(ch.receive())
    print("after receive")
    d = spawn {
        print("d")
        "vd"
    }
    print(d.join())
    print(select([ch]))
    e = spawn { print("e") }
    yield()
    print(b.join())
    print("end")
}
"#,
        "a\nb\nSome(1)\nafter receive\nd\nvd\nc\nSome(2)\ne\nvb\nend\n",
    );
    assert_every_emitter_agrees(
        "join_of_a_waiting_task",
        r#"fn main() -> Void {
    go = channel<Int>()
    work = spawn {
        go.receive()
        "worked"
    }
    waiter = spawn { work.join() }
    starter = spawn {
        yield()
        go.send(1)
    }
    print(waiter.join())
}
"#,
        "worked\n",
    );
}

/// A `receive` that nobody can answer is an error in both engines: `None` means that the channel was closed.
#[test]
fn a_native_receive_that_cannot_end_is_an_error() {
    let source = r#"fn main() -> Void {
    empty = channel<Int>()
    t = spawn { empty.receive() }
    print(t.join())
    print("end")
}
"#;
    let file = temp_source("receive_without_sender", source);
    let interpreted = run(&["--run", &file]);
    assert!(stderr(&interpreted).contains("task join would block"));
    for variables in [&[][..], &["OSTRIN_NO_IR_CODEGEN", "OSTRIN_NO_HIR_CODEGEN"]] {
        let exe = temp_artifact("receive_without_sender.exe");
        let compile = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
            .args(["--compile", "--out", &exe, &file])
            .envs(variables.iter().map(|variable| (variable, "1")))
            .output()
            .expect("run ostrinc");
        if skip_if_no_c_compiler(&compile) {
            return;
        }
        assert!(compile.status.success(), "{}", stderr(&compile));
        let native = Command::new(&exe).output().expect("run native program");
        let _ = fs::remove_file(&exe);
        assert!(!native.status.success(), "{}", stdout(&native));
        assert_eq!(stdout(&native), "");
        assert!(
            stderr(&native).contains("task join would block: no runnable task remains"),
            "{}",
            stderr(&native)
        );
    }
}

/// A cancelled task that reaches its end releases the child that it returns once.
#[test]
fn a_cancelled_task_can_return_a_child() {
    assert_every_emitter_agrees(
        "cancelled_task_returns_child",
        r#"fn main() -> Void {
    handles = channel<Task<Task<String>>>()
    parent = spawn {
        match handles.receive() {
            Some(me) => { print(me.cancel()) },
            None => { print("none") },
        }
        spawn { "child${1}" }
    }
    handles.send(parent)
    yield()
    yield()
    print("end")
}
"#,
        "true\nend\n",
    );
    assert_every_emitter_agrees(
        "cancelled_task_returns_wrapped_child",
        r#"fn main() -> Void {
    handles = channel<Task<Option<Task<String>>>>()
    parent = spawn {
        match handles.receive() {
            Some(me) => { print(me.cancel()) },
            None => { print("none") },
        }
        Some(spawn { "child${1}" })
    }
    handles.send(parent)
    yield()
    yield()
    print("end")
}
"#,
        "true\nend\n",
    );
}

/// Two tasks answer each other through channels, which needs both to stop in the middle and go on.
#[test]
fn tasks_that_wait_let_others_go_on() {
    assert_every_emitter_agrees(
        "tasks_ping_pong",
        r#"fn main() -> Void {
    ping = channel<Int>()
    pong = channel<Int>()
    a = spawn {
        for i in 0 until 3 {
            ping.send(i)
            print("a got ${pong.receive()}")
        }
    }
    b = spawn {
        for i in 0 until 3 {
            print("b got ${ping.receive()}")
            pong.send(i * 10)
        }
    }
    a.join()
    b.join()
}
"#,
        "b got Some(0)\na got Some(0)\nb got Some(1)\na got Some(10)\nb got Some(2)\na got Some(20)\n",
    );
    assert_every_emitter_agrees(
        "tasks_in_a_chain",
        r#"fn main() -> Void {
    first = channel<Int>()
    second = channel<Int>()
    done = channel<Int>()
    producer = spawn {
        for i in 1 to 4 {
            first.send(i)
            done.receive()
        }
        first.close()
    }
    middle = spawn {
        mut go = true
        while go {
            match first.receive() {
                Some(v) => { second.send(v * v) },
                None => { go = false },
            }
        }
        second.close()
    }
    last = spawn {
        mut total = 0
        mut go = true
        while go {
            match second.receive() {
                Some(v) => {
                    total += v
                    done.send(v)
                },
                None => { go = false },
            }
        }
        total
    }
    print(last.join())
}
"#,
        "30\n",
    );
    assert_every_emitter_agrees(
        "tasks_ask_a_server",
        r#"record Ask {
    question: String
    reply: Channel<String>
}

fn main() -> Void {
    asks = channel<Ask>()
    server = spawn {
        mut served = 0
        mut open = true
        while open {
            match asks.receive() {
                Some(ask) => {
                    served += 1
                    ask.reply.send("answer to ${ask.question} (${served})")
                },
                None => { open = false },
            }
        }
        served
    }
    clients = [1, 2, 3].map(fn(id) {
        spawn {
            mut last = ""
            for round in 0 until 3 {
                reply = channel<String>()
                asks.send(Ask { question: "q${id}.${round}", reply: reply })
                match reply.receive() {
                    Some(text) => { last = text },
                    None => { last = "none" },
                }
            }
            last
        }
    })
    for client in clients {
        print(client.join())
    }
    asks.close()
    print(server.join())
}
"#,
        "answer to q1.2 (9)\nanswer to q2.2 (6)\nanswer to q3.2 (7)\n9\n",
    );
    assert_every_emitter_agrees(
        "tasks_select",
        r#"fn main() -> Void {
    a = channel<Int>()
    b = channel<Int>()
    out = channel<Int>()
    adder = spawn {
        mut total = 0
        for i in 0 until 4 {
            match select([a, b]) {
                Some(v) => {
                    total += v
                    out.send(total)
                },
                None => print("closed"),
            }
        }
        total
    }
    feeder = spawn {
        for i in 1 to 4 {
            if i % 2 == 0 { a.send(i) } else { b.send(i * 10) }
            match out.receive() {
                Some(v) => print("total ${v}"),
                None => print("none"),
            }
        }
    }
    spawn_scope {
        spawn { print("in scope") }
    }
    feeder.join()
    print(adder.join())
    waiting = spawn {
        match a.receive() {
            Some(v) => print("got ${v}"),
            None => print("none"),
        }
    }
    yield()
    print(waiting.cancel())
    print("end")
}
"#,
        "in scope\ntotal 10\ntotal 12\ntotal 42\ntotal 46\n46\ntrue\nend\n",
    );
    assert_every_emitter_agrees(
        "tasks_wait_in_a_scope",
        r#"fn main() -> Void {
    ask = channel<Int>()
    answer = channel<Int>()
    helper = spawn {
        for q in ask { answer.send(q * 2) }
        "helper ended"
    }
    worker = spawn {
        spawn_scope {
            for i in 1 to 3 {
                spawn {
                    ask.send(i)
                    print("answer ${answer.receive().unwrap_or(0)}")
                }
            }
        }
        ask.close()
        "scope ended"
    }
    print(worker.join())
    print(helper.join())
}
"#,
        "answer 2\nanswer 4\nanswer 6\nscope ended\nhelper ended\n",
    );
    assert_every_emitter_agrees(
        "a_loop_over_a_channel_owns_its_records",
        r#"record Ask {
    question: String
    reply: Channel<String>
}

fn main() -> Void {
    asks = channel<Ask>()
    server = spawn {
        for ask in asks { ask.reply.send("answer to ${ask.question}") }
        "server ended"
    }
    reply = channel<String>()
    asks.send(Ask { question: "q1", reply: reply })
    match reply.receive() {
        Some(text) => print(text),
        None => print("closed"),
    }
    asks.close()
    print(server.join())
}
"#,
        "answer to q1\nserver ended\n",
    );
    assert_every_emitter_agrees(
        "many_paused_tasks",
        r#"fn main() -> Void {
    gate = channel<Int>()
    out = channel<Int>()
    mut tasks = List<Task<Void>>()
    for i in 0 until 300 {
        tasks.push(spawn {
            match gate.receive() {
                Some(v) => out.send(v + i),
                None => out.send(0),
            }
        })
    }
    yield()
    for i in 0 until 300 { gate.send(i) }
    for t in tasks { t.join() }
    mut total = 0
    for i in 0 until 300 { total += out.receive().unwrap_or(0) }
    print(total)
}
"#,
        "89700\n",
    );
}

/// Cancelling a paused task wakes it up, and the children of its scope too.
#[test]
fn a_paused_task_can_be_cancelled() {
    assert_every_emitter_agrees(
        "cancel_a_paused_task",
        r#"fn main() -> Void {
    never = channel<Int>()
    done = channel<Int>()
    parent = spawn {
        spawn_scope {
            for id in 0 until 3 {
                spawn {
                    match never.receive() {
                        Some(v) => print("child got ${v}"),
                        None => print("closed"),
                    }
                    print("child ${id} goes on")
                }
            }
        }
        print("scope ended")
    }
    other = spawn {
        match done.receive() {
            Some(v) => print("other got ${v}"),
            None => print("closed"),
        }
        "other"
    }
    yield()
    yield()
    print(parent.cancel())
    done.send(7)
    print(other.join())
    print(parent.cancel())
    left = spawn {
        never.receive()
        print("never printed")
    }
    yield()
    print("end")
}
"#,
        "true\nother got 7\nother\nfalse\nend\n",
    );
}

/// A task that is cancelled in the middle of a wait releases what all its functions hold: locals, temporaries, partly
/// built lists and records, loop variables and function values. Each program is cancelled at each of its waits.
#[test]
fn a_cancelled_task_releases_what_it_holds() {
    assert_every_emitter_agrees(
        "cancelled_at_every_wait",
        r#"record Job {
    name: String
    mut parts: List<String>
}

record Box<T> {
    item: T
    label: String
}

enum Msg {
    Text(body: String)
    Many(items: List<String>)
    Empty
}

trait Named {
    fn title(self, c: Channel<String>) -> String
}

impl Named for Job {
    fn title(self, c: Channel<String>) -> String {
        own = "t${self.name}"
        "${own}${tick(c)}"
    }
}

fn tick(c: Channel<String>) -> String {
    held = "h${1}"
    got = c.receive().unwrap_or("none")
    "${held}${got}"
}

fn maybe(c: Channel<String>, yes: Bool) -> Option<String> {
    if yes { Some(tick(c)) } else { None }
}

fn risky(c: Channel<String>, ok: Bool) -> Result<String, String> {
    note = "n${2}"
    if ok { Ok("${note}${tick(c)}") } else { Err(tick(c)) }
}

fn chain(c: Channel<String>) -> Result<Int, String> {
    before = ["b${3}"]
    a = try risky(c, true)
    b = try risky(c, false)
    Ok(a.length() + b.length() + before.length())
}

fn early(c: Channel<String>, n: Int) -> List<String> {
    mut acc = ["e${n}"]
    for i in 0 until n {
        piece = "${i}${tick(c)}"
        if i == 2 { return acc }
        if i == 0 { continue }
        acc.push(piece)
    }
    acc
}

fn text(m: Msg, c: Channel<String>) -> String {
    match m {
        Text(body) => "${body}${tick(c)}",
        Many(items) => "${items.length()}${tick(c)}${items.length()}",
        Empty => tick(c),
    }
}

fn wrap<T>(x: T, c: Channel<String>) -> Box<T> {
    Box { item: x, label: tick(c) }
}

fn apply(f: fn(String) -> String, x: String) -> String {
    kept = "k${x}"
    out = f(x)
    "${kept}${out}"
}

fn try_it(c: Channel<String>) -> Result<Int, String> {
    lines = ["l${1}"]
    for line in lines {
        w = "${line}w"
        n = try pick(c, w)
        if n > 100 { return Err("big${n}") }
    }
    Ok(lines.length())
}

fn pick(c: Channel<String>, w: String) -> Result<Int, String> {
    if tick(c).length() > 3 { Ok(w.length()) } else { Err("e${w}") }
}

fn work0(c: Channel<String>) -> Int {
    mut job = Job { name: tick(c), parts: ["a${1}", tick(c)] }
    job.parts.push(tick(c))
    job.parts = [tick(c)]
    job.name.length()
}

fn work1(c: Channel<String>) -> Int {
    mut m = Map<String, String>()
    m["x${1}"] = tick(c)
    m["y${2}"] = tick(c)
    xs = [tick(c), tick(c), "z${3}"]
    m.count() + xs.length() + "${tick(c)}${tick(c)}".length()
}

fn work2(c: Channel<String>) -> Int {
    a = early(c, 5)
    b = early(c, 2)
    a.length() + b.length()
}

fn work3(c: Channel<String>) -> Int {
    a = text(Text("q${1}"), c)
    m = Many(["w${2}"])
    b = text(m, c)
    d = text(Empty, c)
    a.length() + b.length() + d.length()
}

fn work4(c: Channel<String>) -> Int {
    names = ["a${1}", "b${2}", "c${3}"]
    ys = names.map(fn(n) { "${n}${tick(c)}" })
    zs = ys.filter(fn(n) { tick(c).length() > 0 })
    t = zs.fold("s${0}", fn(acc, n) { "${acc}${n}" })
    t.length()
}

fn work5(c: Channel<String>) -> Int {
    extra = "x${7}"
    f: fn(String) -> String = fn(s) { "${s}${extra}${tick(c)}" }
    a = apply(f, "p${1}")
    b = f("q${2}")
    a.length() + b.length()
}

fn work6(c: Channel<String>) -> Int {
    job = Job { name: "j${1}", parts: [] }
    d: dyn Named = job
    a = d.title(c)
    b = job.title(c)
    a.length() + b.length()
}

fn work7(c: Channel<String>) -> Int {
    b = wrap("v${1}", c)
    d = wrap(["v${2}"], c)
    e = maybe(c, true)
    g = maybe(c, false).unwrap_or("u${1}")
    b.label.length() + d.item.count() + e.unwrap_or("k").length() + g.length()
}

fn work8(c: Channel<String>) -> Int {
    mut s = "s${0}"
    mut n = 0
    while tick(c).length() > 0 and n < 4 {
        s = "${s}${tick(c)}"
        n = n + 1
    }
    s.length()
}

fn work9(c: Channel<String>) -> Int {
    own = ["o${1}"]
    other = channel<String>()
    r = select([c, other])
    s = "${own.length()}${r.unwrap_or("d${1}")}"
    t = select([other, c]).unwrap_or("e${2}")
    s.length() + t.length()
}

fn work10(c: Channel<String>) -> Int {
    r = risky(c, false)
    o = maybe(c, true)
    m = Text(tick(c))
    n = Many([tick(c)])
    text(m, c).length() + text(n, c).length() + r.unwrap_or("u").length() + o.unwrap_or("w").length()
}

fn work11(c: Channel<String>) -> Int {
    pipe = channel<String>()
    for i in 0 until 3 { pipe.send("p${i}") }
    pipe.close()
    mut total = 0
    for item in pipe {
        both = "${item}${tick(c)}"
        total = total + both.length()
    }
    total
}

fn work12(c: Channel<String>) -> Int {
    mut fs: List<fn(String) -> String> = []
    base = "b${1}"
    fs.push(fn(s) { "${base}${s}${tick(c)}" })
    fs.push(fn(s) { "${tick(c)}${s}" })
    mut out = "o${0}"
    for f in fs { out = apply(f, out) }
    out.length()
}

fn work13(c: Channel<String>) -> Int {
    mut job = Job { name: "j${1}", parts: ["a${1}"] }
    job = Job { name: tick(c), parts: job.parts }
    job.parts.push(job.title(c))
    boxed = wrap(job, c)
    boxed.item.parts.length() + boxed.label.length()
}

fn work14(c: Channel<String>) -> Int {
    pairs = ["b${1}", "a${1}"].map(fn(x) { Job { name: x, parts: [tick(c)] } })
    any = pairs.any(fn(p) { p.title(c).length() > 90 })
    n = if any { 1 } else { 0 }
    pairs.length() + n
}

fn work15(c: Channel<String>) -> Int {
    x = try_it(c).unwrap_or(1)
    y = match try_it(c) { Ok(n) => n + tick(c).length(), Err(e) => e.length(), }
    x + y
}

fn work(which: Int, c: Channel<String>) -> Int {
    if which == 0 { return work0(c) }
    if which == 1 { return work1(c) }
    if which == 2 { return work2(c) }
    if which == 3 { return work3(c) }
    if which == 4 { return work4(c) }
    if which == 5 { return work5(c) }
    if which == 6 { return work6(c) }
    if which == 7 { return work7(c) }
    if which == 8 { return work8(c) }
    if which == 9 { return work9(c) }
    if which == 10 { return work10(c) }
    if which == 11 { return work11(c) }
    if which == 12 { return work12(c) }
    if which == 13 { return work13(c) }
    if which == 14 { return work14(c) }
    if which == 15 { return work15(c) }
    0
}

fn main() -> Void {
    for which in 0 until 16 {
        mut line = "${which}:"
        for sent in 0 until 9 {
            gate = channel<String>()
            for i in 0 until sent { gate.send("g${i}") }
            ended = channel<Int>()
            parent = spawn { ended.send(work(which, gate)) }
            stop = spawn { parent.cancel() }
            yield()
            line = if stop.join() { "${line} -" } else { "${line} ${ended.receive().unwrap_or(0)}" }
        }
        print(line)
    }
}
"#,
        "\
0: - - - - 4 4 4 4 4\n\
1: - - - - - - 13 13 13\n\
2: - - - - - 4 4 4 4\n\
3: - - - 16 16 16 16 16 16\n\
4: - - - - - - 20 20 20\n\
5: - - 19 19 19 19 19 19 19\n\
6: - - 14 14 14 14 14 14 14\n\
7: - - - 11 11 11 11 11 11\n\
8: - - - - - - - - -\n\
9: - - 5 5 5 5 5 5 5\n\
10: - - - - - - 19 19 19\n\
11: - - - 18 18 18 18 18 18\n\
12: - - 27 27 27 27 27 27 27\n\
13: - - - 6 6 6 6 6 6\n\
14: - - - - 2 2 2 2 2\n\
15: - - - 6 6 6 6 6 6\n",
    );
}

/// Cancelling a task that waits for the children of its scope stops them all. The native program took the end of a
/// child for a failure of its parent.
#[test]
fn cancelling_a_task_that_joins_its_children_is_not_a_failure() {
    assert_every_emitter_agrees(
        "cancel_while_joining_children",
        SCOPE_CANCELLED_WHILE_JOINING,
        "0 true\n1 true\n2 true\nend\n",
    );
}

const SCOPE_CANCELLED_WHILE_JOINING: &str = r#"fn part(c: Channel<String>, name: String) -> String {
    held = "${name}!"
    got = c.receive().unwrap_or("none")
    "${held}${got}"
}

fn main() -> Void {
    for round in 0 until 3 {
        never = channel<String>()
        ready = channel<Int>()
        parent = spawn {
            own = ["o${round}"]
            all = spawn_scope {
                a = spawn { part(never, "a${1}") }
                b = spawn { part(never, "b${2}") }
                ready.send(1)
                "${a.join()}${b.join()}"
            }
            print("never printed ${all} ${own.length()}")
        }
        ready.receive()
        print("${round} ${parent.cancel()}")
    }
    print("end")
}
"#;

/// With system threads that program did not end: the parent waited for good, and two threads used the list of scopes.
#[test]
fn a_scope_can_be_cancelled_between_threads() {
    let file = temp_source(
        "scope_cancelled_between_threads",
        SCOPE_CANCELLED_WHILE_JOINING,
    );
    let exe = temp_artifact("scope_cancelled_between_threads.exe");
    let compile = run(&["--compile", "--native-threads", "--out", &exe, &file]);
    if skip_if_no_c_compiler(&compile) {
        return;
    }
    assert!(compile.status.success(), "{}", stderr(&compile));
    for _ in 0..5 {
        let native = Command::new(&exe).output().expect("run native program");
        assert!(native.status.success(), "{}", stderr(&native));
        assert_eq!(
            stdout(&native).replace("\r\n", "\n"),
            "0 true\n1 true\n2 true\nend\n"
        );
    }
    let _ = fs::remove_file(&exe);
}

/// A channel holds what its items carry, also inside an option, an enum or a result.
#[test]
fn channels_hold_what_they_carry() {
    assert_every_emitter_agrees(
        "channel_of_options_and_enums",
        r#"enum Msg {
    Text(String)
    Stop
}

fn main() -> Void {
    asks = channel<Option<String>>()
    v = Some("q${1}")
    asks.send(v)
    asks.send(Some("w${2}"))
    asks.send(Some("left${2}"))
    for i in 0 until 2 {
        match asks.receive() {
            Some(m) => { print(m.unwrap_or("nothing")) },
            None => print("none"),
        }
    }
    print(v.unwrap_or("gone"))
    msgs = channel<Msg>()
    kept = Text("t${1}")
    msgs.send(kept)
    msgs.send(Text("u${2}"))
    msgs.send(Stop)
    msgs.send(Text("left${2}"))
    for i in 0 until 3 {
        match msgs.receive() {
            Some(m) => {
                match m {
                    Text(t) => print(t),
                    Stop => print("stop"),
                }
            },
            None => print("none"),
        }
    }
    match kept {
        Text(t) => print(t),
        Stop => print("stop"),
    }
}
"#,
        "q1\nw2\nq1\nt1\nu2\nstop\nt1\n",
    );
    assert_every_emitter_agrees(
        "channel_of_results",
        r#"fn main() -> Void {
    results = channel<Result<List<Int>, String>>()
    results.send(Ok([1, 2]))
    results.send(Err("bad${1}"))
    results.send(Ok([3]))
    for i in 0 until 2 {
        match results.receive() {
            Some(r) => {
                match r {
                    Ok(l) => print(l.length()),
                    Err(e) => print(e),
                }
            },
            None => print("none"),
        }
    }
}
"#,
        "2\nbad1\n",
    );
}

/// Tasks get stacks of their own only in programs that can pause one, whatever else the program uses.
#[test]
fn only_programs_that_wait_pay_for_pausing() {
    let work = r#"
    text = " a,b ".trim().to_upper()
    speed = 36 km / 2 h
    print(text.split(",").length())
    print(speed as m/s)
    print(spawn { text.length() }.join())
"#;
    for (name, wait, pauses) in [
        ("tasks_without_waits", "", false),
        ("tasks_that_yield", "    yield()\n", true),
        (
            "tasks_that_receive",
            "    ch = channel<Int>()\n    ch.send(1)\n    print(ch.receive().unwrap_or(0))\n",
            true,
        ),
    ] {
        let file = temp_source(name, &format!("fn main() -> Void {{{work}{wait}}}\n"));
        for variables in [&[][..], &["OSTRIN_NO_IR_CODEGEN", "OSTRIN_NO_HIR_CODEGEN"]] {
            let emitted = Command::new(env!("CARGO_BIN_EXE_ostrinc"))
                .args(["--emit-c", &file])
                .envs(variables.iter().map(|variable| (variable, "1")))
                .output()
                .expect("run ostrinc");
            assert!(emitted.status.success(), "{}", stderr(&emitted));
            assert_eq!(
                stdout(&emitted).contains("#define OSTRIN_TASKS_PAUSE"),
                pauses,
                "{name}"
            );
        }
    }
}

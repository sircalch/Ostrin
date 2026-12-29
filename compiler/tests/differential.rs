//! Safety net for the compiler pipeline (Stage 0 of the architecture plan).
//!
//! * `every_example_agrees_between_interpreter_and_native` — the tree-walking
//!   interpreter is the semantic oracle; every example in `examples/` that
//!   type-checks and runs must produce byte-identical output when compiled
//!   natively. New examples are picked up automatically.
//! * `compile_fail_examples_report_their_error_code` — every `*_errors.ostrin`
//!   style example must be rejected with a stable `OSTRIN-E….` code.
//! * `mutated_sources_never_crash_the_front_end` — deterministic mutation
//!   fuzzing of the lexer/parser/checker and native lowering: bad input may
//!   produce errors but must never panic.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn ostrinc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ostrinc"))
        .args(args)
        .output()
        .expect("failed to run ostrinc")
}

fn examples() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("examples directory")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|ext| ext == "ostrin"))
        .collect();
    files.sort();
    files
}

fn name_of(path: &PathBuf) -> String {
    path.file_name().unwrap().to_string_lossy().to_string()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

fn outputs_match(name: &str, interpreted: &str, native: &str) -> bool {
    if name == "measurement_array_shape.ostrin" {
        // The interpreter prints the source-qualified nominal name while the
        // native backend prints its C identifier; compare the actual values
        // and measurement fields after normalizing only that spelling.
        let normalize = |output: &str| {
            output.replace(
                "std_measurements__Measurement",
                "std.measurements::Measurement",
            )
        };
        return normalize(interpreted) == normalize(native);
    }
    if name == "concurrency_cancel_after_drop.ostrin" {
        // The cancellation contract forbids both child and parent continuation.
        // Native scheduling may choose whether the controller prints `true`
        // before the parent gets its first time slice, so compare the
        // observable event set rather than imposing an OS-specific order.
        let normalize = |output: &str| {
            let mut lines: Vec<_> = output.lines().map(str::to_owned).collect();
            lines.sort_unstable();
            lines
        };
        return normalize(interpreted) == normalize(native)
            && native.lines().count() == 2
            && native.contains("parent-started\n")
            && native.contains("true\n")
            && !native.contains("child-must-not-run")
            && !native.contains("parent-must-not-run");
    }
    interpreted == native
}

/// Examples the native backend deliberately does not reproduce, with the
/// reason. Each entry must *fail* to compile natively — when a gap is closed
/// the assertion below fires and the entry must be deleted.
const KNOWN_NATIVE_GAPS: &[(&str, &str)] = &[];

// These examples intentionally exercise an experimental type boundary that is
// not part of the typed-core ratchet yet. Keeping them out of the aggregate
// counts prevents adding a documented frontier example from weakening the
// ratchet for the stable core.
const NON_CORE_TYPED_FIXTURES: &[&str] = &[
    "measurement_quantity_shape.ostrin",
    "measurement_quantity_native_smoke.ostrin",
    "measurement_quantity_direct_shape.ostrin",
    "measurement_lab.ostrin",
];

/// Examples that compile natively but whose output legitimately differs
/// (operating-system error text comes from `strerror` vs Rust's `io::Error`).
const KNOWN_OUTPUT_DIFFERENCES: &[(&str, &str)] =
    &[("stdlib_io.ostrin", "OS-specific error message text")];

/// Files that are syntax showcases, not runnable programs.
const NOT_PROGRAMS: &[&str] = &["newlines.ostrin", "advanced.ostrin"];

// These examples are integration fixtures for embedded standard-library
// modules. Their own interpreter/native tests are authoritative; counting
// their fallback HIR nodes in the core ratchets would measure library surface
// area rather than progress in the language front end.
const STANDARD_LIBRARY_FIXTURES: &[&str] = &[
    "json_library.ostrin",
    "std_library.ostrin",
    "std_tests.ostrin",
];

enum Comparison {
    Skipped,
    NoCompiler,
    Agreed,
    Failed(String),
}

fn compare_example(path: &PathBuf) -> Comparison {
    let name = name_of(path);
    let file = path.to_string_lossy().to_string();
    if NOT_PROGRAMS.contains(&name.as_str()) {
        return Comparison::Skipped;
    }
    if !ostrinc(&["--check", &file]).status.success() {
        return Comparison::Skipped; // a negative example: covered by the compile-fail test
    }
    let interpreted = ostrinc(&["--run", &file]);
    if !interpreted.status.success() {
        return Comparison::Skipped; // rejected at run time by design (e.g. E1101)
    }
    let exe = std::env::temp_dir().join(format!("ostrin_diff_{}_{}.exe", std::process::id(), name));
    let exe_str = exe.to_string_lossy().to_string();
    let compile = ostrinc(&["--compile", "--out", &exe_str, &file]);
    if !compile.status.success() {
        let error = text(&compile.stderr);
        if error.contains("no GNU-compatible C compiler found") {
            // CI sets OSTRIN_REQUIRE_CC so a missing compiler can't silently
            // turn this whole safety net into a no-op.
            assert!(
                std::env::var_os("OSTRIN_REQUIRE_CC").is_none(),
                "OSTRIN_REQUIRE_CC is set but no C compiler was found"
            );
            return Comparison::NoCompiler;
        }
        if KNOWN_NATIVE_GAPS.iter().any(|(n, _)| *n == name) {
            return Comparison::Skipped;
        }
        return Comparison::Failed(format!(
            "{name}: native compilation failed: {}",
            error.lines().next().unwrap_or("")
        ));
    }
    if let Some((_, why)) = KNOWN_NATIVE_GAPS.iter().find(|(n, _)| *n == name) {
        return Comparison::Failed(format!(
            "{name}: now compiles natively — remove it from KNOWN_NATIVE_GAPS (was: {why})"
        ));
    }
    let native = Command::new(&exe)
        .output()
        .expect("failed to run the compiled program");
    let _ = fs::remove_file(&exe);
    if KNOWN_OUTPUT_DIFFERENCES.iter().any(|(n, _)| *n == name) {
        return Comparison::Skipped;
    }
    if !outputs_match(
        name.as_str(),
        &text(&interpreted.stdout),
        &text(&native.stdout),
    ) {
        return Comparison::Failed(format!(
            "{name}: output differs between interpreter and native"
        ));
    }
    Comparison::Agreed
}

#[test]
fn every_example_agrees_between_interpreter_and_native() {
    // Each example is its own program with its own output file, so a few can be compiled and run at a time.
    let files = examples();
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = compare_example(path);
                    results.lock().unwrap().push(result);
                }
            });
        }
    });
    let results = results.into_inner().unwrap();
    assert_eq!(results.len(), files.len());
    let mut compared = 0usize;
    let mut failures: Vec<String> = Vec::new();
    for result in results {
        match result {
            Comparison::Skipped => {}
            Comparison::NoCompiler => {
                eprintln!("skipping the native comparison: no C compiler available");
                return;
            }
            Comparison::Agreed => compared += 1,
            Comparison::Failed(message) => failures.push(message),
        }
    }
    failures.sort();
    assert!(
        failures.is_empty(),
        "differential failures:\n  {}",
        failures.join("\n  ")
    );
    assert!(compared >= 30, "the differential test compared only {compared} examples; is the examples directory intact?");
}

#[test]
fn compile_fail_examples_report_their_error_code() {
    let mut checked = 0usize;
    for path in examples() {
        let name = name_of(&path);
        if !(name.ends_with("_error.ostrin") || name.ends_with("_errors.ostrin")) {
            continue;
        }
        let out = ostrinc(&["--check", &path.to_string_lossy()]);
        assert!(
            !out.status.success(),
            "{name} should be rejected by the checker"
        );
        let diagnostics = format!("{}{}", text(&out.stdout), text(&out.stderr));
        let has_code = diagnostics
            .split("OSTRIN-E")
            .skip(1)
            .any(|rest| rest.chars().take(4).all(|c| c.is_ascii_digit()));
        assert!(
            has_code,
            "{name} was rejected without a stable OSTRIN-E code:\n{diagnostics}"
        );
        checked += 1;
    }
    assert!(
        checked >= 15,
        "only {checked} compile-fail examples were found"
    );
}

/// Small deterministic generator (xorshift64*), so failures reproduce.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(source: &str, rng: &mut Rng) -> String {
    let chars: Vec<char> = source.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    let mut out = chars.clone();
    match rng.below(6) {
        0 => {
            // delete a random span
            let start = rng.below(out.len());
            let len = rng.below(12).min(out.len() - start);
            out.drain(start..start + len);
        }
        1 => {
            // truncate
            out.truncate(rng.below(out.len()));
        }
        2 => {
            // insert punctuation that stresses the parser
            const NOISE: &[&str] = &[
                "{", "}", "(", ")", "<", ">", "=>", "::", "fn", "match", "\"", "->", ",", ".",
                "record", "enum", "spawn",
            ];
            let at = rng.below(out.len());
            for (i, c) in NOISE[rng.below(NOISE.len())].chars().enumerate() {
                out.insert(at + i, c);
            }
        }
        3 => {
            // duplicate a random span
            let start = rng.below(out.len());
            let len = rng.below(40).min(out.len() - start);
            let piece: Vec<char> = out[start..start + len].to_vec();
            let at = rng.below(out.len());
            for (i, c) in piece.into_iter().enumerate() {
                out.insert(at + i, c);
            }
        }
        4 => {
            // swap two random characters
            let (a, b) = (rng.below(out.len()), rng.below(out.len()));
            out.swap(a, b);
        }
        _ => {
            // replace a character with a random one
            let at = rng.below(out.len());
            out[at] = ['@', '#', '\\', '`', '0', ' ', '\n', '\t', '"', '\'', '$'][rng.below(11)];
        }
    }
    out.into_iter().collect()
}

#[test]
fn mutated_sources_never_crash_the_front_end() {
    let mut rng = Rng(0x0057_5249_4E00_0001);
    let dir = std::env::temp_dir().join(format!("ostrin_fuzz_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    // `OSTRIN_FUZZ_ROUNDS=50 cargo test` for a deeper local run.
    let rounds: usize = std::env::var("OSTRIN_FUZZ_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    // The mutations are drawn here, in order, so every run tries the same cases; only the checks run at a time.
    let mut cases = Vec::new();
    for path in examples() {
        let source = fs::read_to_string(&path).unwrap();
        for round in 0..rounds {
            cases.push((name_of(&path), round, mutate(&source, &mut rng)));
        }
    }
    let next = AtomicUsize::new(0);
    let crashes = Mutex::new(Vec::<String>::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some((name, round, mutated)) =
                    cases.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let file = dir.join(format!("case_{name}_{round}.ostrin"));
                    fs::write(&file, mutated).unwrap();
                    let mut run = |mode: &str, kept_as: &str| {
                        let out = ostrinc(&[mode, &file.to_string_lossy()]);
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        if out.status.code() == Some(101)
                            || out.status.code().is_none()
                            || stderr.contains("panicked")
                        {
                            crashes.lock().unwrap().push(format!(
                                "{name} {mode} (round {round}): {}",
                                stderr.lines().next().unwrap_or("")
                            ));
                            let keep = std::env::temp_dir()
                                .join(format!("{kept_as}_{name}_{round}.ostrin"));
                            let _ = fs::copy(&file, keep);
                        }
                        out.status.success()
                    };
                    // Exercise each front-end/lowering boundary. Invalid input is
                    // expected to return diagnostics, but none of these stages may
                    // panic or abort the compiler process.
                    let mut checks = false;
                    for mode in ["--tokens", "--check", "--ast", "--hir", "--ir"] {
                        let accepted = run(mode, "ostrin_fuzz_crash");
                        checks |= mode == "--check" && accepted;
                    }
                    // A mutation that still type-checks is valid input for the native
                    // lowering boundary too. These modes may report an unsupported
                    // feature, but they must never panic or abort the compiler.
                    if checks {
                        for mode in ["--native-type-report", "--emit-c"] {
                            run(mode, "ostrin_fuzz_native_crash");
                        }
                    }
                }
            });
        }
    });
    let crashes = crashes.into_inner().unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        crashes.is_empty(),
        "the front end crashed on mutated input:\n  {}",
        crashes.join("\n  ")
    );
}

/// Ratchet for the checker's typed-expression table (Stage 1 of the
/// architecture plan): across every example that type-checks, the number of
/// expressions whose type the checker could not determine must never grow.
/// When you close a gap, lower `MAX_UNKNOWN_EXPRESSIONS` to the new value.
#[test]
fn typed_expression_table_does_not_regress() {
    const MAX_UNKNOWN_EXPRESSIONS: usize = 8;
    let (mut total, mut unknown) = (0usize, 0usize);
    for path in examples() {
        if STANDARD_LIBRARY_FIXTURES.contains(&name_of(&path).as_str())
            || NON_CORE_TYPED_FIXTURES.contains(&name_of(&path).as_str())
        {
            continue;
        }
        let file = path.to_string_lossy().to_string();
        if !ostrinc(&["--check", &file]).status.success() {
            continue;
        }
        let report = text(&ostrinc(&["--typed-report", &file]).stdout);
        for line in report.lines() {
            if let Some(n) = line.strip_prefix("expressions: ") {
                total += n.trim().parse::<usize>().unwrap();
            } else if let Some(n) = line.strip_prefix("unknown: ") {
                unknown += n.trim().parse::<usize>().unwrap();
            }
        }
    }
    assert!(
        total > 1000,
        "typed report covered only {total} expressions"
    );
    assert!(
        unknown <= MAX_UNKNOWN_EXPRESSIONS,
        "{unknown} of {total} expressions have an unknown type (limit {MAX_UNKNOWN_EXPRESSIONS})"
    );
}

/// The native backend still infers its own types (it has not yet been moved
/// onto the checker's typed-expression table). Until it is, this test keeps
/// the two honest: on every program the backend compiles, the backend's type
/// for an expression must agree with the checker's — zero divergences.
#[test]
fn native_backend_types_agree_with_the_checker() {
    let mut hir_generated = 0usize;
    let mut ir_generated = 0usize;
    let mut ast_fallback = 0usize;
    let mut native_sources: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    let mut fallback_functions = BTreeSet::new();
    let (mut agreed, mut partial, mut completed, mut unchecked, mut node_agreed, mut divergences) =
        (0usize, 0usize, 0usize, 0usize, 0usize, Vec::<String>::new());
    for path in examples() {
        if STANDARD_LIBRARY_FIXTURES.contains(&name_of(&path).as_str())
            || NON_CORE_TYPED_FIXTURES.contains(&name_of(&path).as_str())
        {
            continue;
        }
        let file = path.to_string_lossy().to_string();
        if !ostrinc(&["--check", &file]).status.success() {
            continue;
        }
        let out = ostrinc(&["--native-type-report", &file]);
        if !out.status.success() {
            continue; // not compilable natively (already covered by the differential test)
        }
        for line in text(&out.stdout).lines() {
            if let Some(n) = line.strip_prefix("agreed: ") {
                agreed += n.trim().parse::<usize>().unwrap();
            } else if let Some(n) = line.strip_prefix("node-agreed: ") {
                node_agreed += n.trim().parse::<usize>().unwrap();
            } else if let Some(n) = line.strip_prefix("partial: ") {
                partial += n.trim().parse::<usize>().unwrap();
            } else if let Some(n) = line.strip_prefix("hir-generated: ") {
                hir_generated += n.trim().parse::<usize>().unwrap();
            } else if let Some(n) = line.strip_prefix("ir-generated: ") {
                ir_generated += n.trim().parse::<usize>().unwrap();
            } else if let Some(n) = line.strip_prefix("ast-fallback: ") {
                ast_fallback += n.trim().parse::<usize>().unwrap();
            } else if let Some(function) = line.strip_prefix("ast-fallback-function: ") {
                fallback_functions.insert(function.to_string());
            } else if let Some(rest) = line.strip_prefix("native-source: ") {
                let mut fields = rest.split_whitespace();
                let source = fields.next().unwrap_or("<unknown>").to_string();
                let mut counts = (0usize, 0usize, 0usize);
                for field in fields {
                    if let Some(n) = field.strip_prefix("ir=") {
                        counts.0 = n.parse().unwrap();
                    } else if let Some(n) = field.strip_prefix("hir=") {
                        counts.1 = n.parse().unwrap();
                    } else if let Some(n) = field.strip_prefix("ast=") {
                        counts.2 = n.parse().unwrap();
                    }
                }
                let entry = native_sources.entry(source).or_default();
                entry.0 += counts.0;
                entry.1 += counts.1;
                entry.2 += counts.2;
            } else if let Some(n) = line.strip_prefix("unchecked: ") {
                unchecked += n.trim().parse::<usize>().unwrap();
            } else if let Some(n) = line.strip_prefix("completed: ") {
                completed += n.trim().parse::<usize>().unwrap();
            } else if line.starts_with("  ") {
                divergences.push(format!("{}: {}", name_of(&path), line.trim()));
            }
        }
    }
    // Migrating std.viz's generic Quantity line/scatter instances moves their
    // bodies out of the AST-only type-comparison path; the dedicated
    // viz_units regression checks their IR/native/WASI semantics directly.
    // `native_function_values::main` moved from AST to IR after function
    // closures gained list/record storage ownership, removing AST nodes
    // from this checker-comparison population. Its full output
    // and leak contract is covered by a dedicated integration regression.
    // Scoped spawn cancellation and dyn Trait default dispatch now lower
    // through IR as well. A zero AST comparison population is valid once all
    // remaining source entry points are typed; the generated-function and
    // fallback ratchets below independently verify migration progress.
    assert!(
        agreed <= 11,
        "unexpectedly large AST comparison population: {agreed}"
    );
    // The same comparison over *every* AST node (operands included), by node address.
    // The Float32 array `to_string()` migration removed the entire `arrays_3d`
    // entry point from this comparison. The generic-call HIR prepass now also
    // resolves checker-recorded instantiations before IR lowering, removing the
    // remaining generic-call entry-point bodies from the AST comparison. The
    // Float32 binding/list coercion slice, reflected Complex operators, scalar
    // boolean formatting and deterministic `pow` migration remove more entry-
    // point bodies. The scalar concrete-method prepass removes one more
    // entry-point body from this AST comparison. Composite map/set lowering
    // removes the `hash_map_composite` entry point from the AST comparison too.
    // The scalar Option/Result lowering removes `option_result` from it as well.
    // Migrating a whole entry point removes its AST nodes from this comparison
    // by design; zero is the expected current population.
    // Quantity plot bodies now use checked IR, and viz_units has a dedicated
    // native/WASI/leak regression for the migrated path.
    println!("checker AST comparisons: {agreed} expressions, {node_agreed} nodes");
    assert!(
        node_agreed <= 12,
        "unexpectedly large AST node comparison population: {node_agreed}"
    );
    // Ratchet: expressions the backend cannot compare (the checker has no type).
    // Ratchet: functions whose C is generated from the typed HIR or its
    // explicit IR lowering (the migration of the native backend).
    let native_generated = hir_generated + ir_generated;
    assert!(
        native_generated >= 8834,
        "only {native_generated} functions were generated from HIR/IR (expected at least 8834)"
    );
    println!("functions generated from HIR/IR: {native_generated} (HIR {hir_generated}, IR {ir_generated})");
    println!("functions still using AST fallback: {ast_fallback}");
    let source_ir: usize = native_sources.values().map(|counts| counts.0).sum();
    let source_hir: usize = native_sources.values().map(|counts| counts.1).sum();
    let source_ast: usize = native_sources.values().map(|counts| counts.2).sum();
    assert_eq!(
        (source_ir, source_hir, source_ast),
        (ir_generated, hir_generated, ast_fallback),
        "per-source native metrics do not add up to the global report"
    );
    assert_eq!(
        fallback_functions.len(),
        ast_fallback,
        "every AST fallback must have a stable source-qualified function identifier"
    );
    println!("native source modules measured: {}", native_sources.len());
    for (source, (ir, hir, ast)) in &native_sources {
        if *ast > 0 {
            println!("native source AST fallback: {source} ir={ir} hir={hir} ast={ast}");
        }
    }
    println!(
        "AST fallback function identifiers: {}",
        fallback_functions.len()
    );
    for function in &fallback_functions {
        println!("ast-fallback-function: {function}");
    }
    // This is intentionally the current repository-wide baseline. Lower it
    // whenever a backend family moves from AST to HIR/IR; a new example that
    // increases the total must update the limit only with an explicit reason.
    // The shared std.viz module is measured once for each importing example. Its
    // deterministic String hash helper, renderer grid scan and dark-theme field
    // stores now lower through IR/C. Generic quantity plotting instantiations
    // now lower through IR/C, with native/WASI emission and a zero-live-
    // allocation regression; list-based Quantity plots remain a
    // separate migration boundary.
    // Histogram and violin data preparation now use the typed IR/C path: the
    // native emitter covers `histogram`, `linspace` and two-argument `pow`,
    // removing 65 measured fallbacks across the shared std.viz consumers.
    // Hexbins add 120 more: bivariate binning and polygon/colorbar SVG strings
    // remain on the AST path until aggregate-heavy visualization code moves into IR.
    // Filled contours add 125 more: banded grid cells and layered isoline SVG strings
    // remain on the AST path until aggregate-heavy visualization code moves into IR.
    // Quiver adds 128 more: sampled vector-field loops, arrowhead geometry and
    // tooltip SVG strings remain on the AST path until aggregate-heavy visualization
    // code moves into IR.
    // Streamplot adds 163 more: bilinear interpolation, bidirectional integration
    // and streamline tooltip SVG strings remain on the AST path until aggregate-
    // heavy visualization code moves into IR.
    // Provenance adds 73 more: metadata records and SVG attribute construction
    // remain on the AST path until aggregate-heavy visualization code moves into IR.
    // Numeric array builtins (`zeros`/`ones`, `norm`, scalar `abs` and `sqrt`)
    // now share the IR/C lowering used by QR and Cholesky. This removes 348
    // previously measured fallback functions across the shared standard-library
    // consumers; keep the new baseline explicit until the next migration pass.
    // Scalar casts to Float/Float32 and checked casts to Int/fixed-width integers,
    // array `abs` mapping and deterministic math
    // builtins (`sin`/`cos`/`ln`/`exp`/`pi`/`eye`, among others) now use the same
    // typed IR/C path. Scalar `to_string` now uses that path too; closed record
    // arithmetic dispatch removes the repeated `Complex * Complex` fallback in
    // `std.numeric.powi`. Record and enum methods now enter the same IR/C path
    // as free functions whenever their concrete fields and ownership contract
    // are supported. `List<String>.join` now uses the same path for its freshly
    // allocated joined result and removes another 545 AST fallbacks across the
    // shared standard-library consumers. Checked integer casts unlock the
    // numeric and color helpers used by std.viz and remove 290 more fallbacks.
    // String hashing for deterministic SVG ids and the explicit renderer scan use
    // the same stable runtime helpers as the legacy emitter and remove 64 more
    // measured fallbacks in total. Field stores now transfer fresh managed strings
    // safely, which lets compatible visualization methods use IR/C; generic
    // Quantity unit_line/unit_scatter now use the same ownership-lowered path. The
    // standard-library `format_text` wrapper now lowers its `format` builtin
    // through the same IR/C path. HIR now
    // substitutes the concrete owner for `Self` in trait method signatures,
    // allowing Complex arithmetic/equality to use IR/C. Typed dyn lists and
    // indirect fold/dispatch and persistent dyn fields now use HIR/C. The verified baseline is
    // 0 AST fallbacks (8,834 HIR/IR-generated: 8,788 IR and 46 HIR functions).
    // Re-measured on Windows and Linux after the dimensional workflow split;
    // shared modules count once per importing example, not once per repository.
    // Removing the obsolete six-scalar loader removes one IR body; the direct
    // JSON-array path retains zero AST fallbacks and the same HIR population.
    // Function values stored in signature-specific lists and record fields now
    // use the IR ownership path. Remaining AST bodies include managed enum
    // payload, generic dispatch and concurrency boundaries.
    // Checker-recorded
    // generic calls are resolved before IR lowering, so ordinary callers can reference their
    // monomorphized C symbols directly. Scalar quantity `to_string()` now calls the existing
    // quantity runtime helper from IR/C, and numeric arrays can use the generated show helper
    // for `to_string()`. Enum methods with Quantity payloads remain outside IR because those
    // payloads carry managed unit labels; `arrays_3d` no longer needs the AST emitter. Plain
    // non-generic enum
    // constructors, fixed-width scalar payload bindings, unit variants, simple match tests, nested
    // by-value enum patterns and scalar literal/range predicates now use IR/C; generic enums
    // remain outside this slice. Shallow record patterns
    // with scalar fields now lower through the typed IR/C path. Numeric array selection
    // (`a[mask]`, `where`, `not`) now follows the same typed IR/C path. Trait default methods
    // now lower once per concrete impl through the same typed IR path, while
    // compound quantity-array labels have explicit ownership in the native
    // runtime. The experimental
    // `std.measurements` module contributes 21 additional IR functions and has
    // no fallback; Rng, closure-backed list combinators and nested `parse_csv`
    // lists remove six more fallbacks in the current baseline.
    // Quantity impl receivers now use the scalar Quantity HIR representation;
    // dimension-specific trait methods dispatch through the IR method table
    // and no longer force their bodies through the AST emitter.
    // Method receivers and arguments now use the same borrowed-call contract
    // as ordinary calls. This moves compatible record builders (including
    // std.viz Figure/Table/Scene3D chains) through the ownership-lowered IR
    // without changing their interpreter/native output. Generic Quantity plot
    // methods now have dimension-specialized IR instances, WASI emission and
    // zero-leak native parity evidence. Keep the new ratchet explicit until the next aggregate
    // family moves with parity evidence; complex array promotion and
    // non-linear aggregates remain pending.
    // Normal-distribution PDF/CDF calls now share the numeric IR/C path for
    // scalar and Array<Float> inputs, removing the histogram example's last
    // entry-point fallback while retaining interpreter/native/WASI parity.
    // List<Array<Int|Float|Float32|Bool>> now uses the generated pointer-backed
    // list runtime as well. `viz_orbits` removes its two entry-point fallbacks,
    // keeps interpreter/native/WASI parity and reaches zero live allocations.
    // The assertion builtins now lower through IR/C as well, covering the
    // three test helpers in both `testing.ostrin` and `testing_failure.ostrin`.
    // This removes six more fallback functions while preserving their exact
    // failure messages and leak-check behavior. Numeric array negation now
    // uses the generated `_neg` kernels too, removing the last fallback in
    // `examples/array_syntax.ostrin`.
    // Float32 arrays also accept the checker's Float scalar promotion through
    // the generated scalar kernels, removing `examples/arrays.ostrin`'s
    // entry-point fallback while preserving the legacy C ABI conversion.
    // Explicit Float32 bindings and List/Set<Float32> aggregates, reflected
    // Complex scalar operators and Bool formatting now use typed IR/C.
    const MAX_AST_FALLBACK_FUNCTIONS: usize = 0;
    assert!(
        ast_fallback == MAX_AST_FALLBACK_FUNCTIONS,
        "AST fallback grew to {ast_fallback} functions (ratchet limit {MAX_AST_FALLBACK_FUNCTIONS})"
    );
    assert!(
        unchecked <= 4,
        "{unchecked} expressions have no checker type (limit 4)"
    );
    // Every partial literal the backend meets is completed from the checker's type.
    assert_eq!(
        partial,
        completed,
        "{} partial literal(s) were not completed from the checker's type",
        partial - completed
    );
    assert!(
        divergences.is_empty(),
        "the backend and the checker disagree on types:\n  {}",
        divergences.join("\n  ")
    );
}

/// Ratchet for the HIR (Stage 2 of the architecture plan): every function of
/// every example that type-checks lowers to a typed HIR whose nodes carry
/// their types. The unknown-type count and the invariant violations
/// (`ostrinc --hir`) may only go down; lower the limits when a gap is closed.
#[test]
fn hir_covers_the_examples_with_known_types() {
    const MAX_UNKNOWN_NODES: usize = 19;
    const MAX_VIOLATIONS: usize = 0;
    let (mut nodes, mut unknown, mut violations) = (0usize, 0usize, Vec::<String>::new());
    for path in examples() {
        if STANDARD_LIBRARY_FIXTURES.contains(&name_of(&path).as_str())
            || NON_CORE_TYPED_FIXTURES.contains(&name_of(&path).as_str())
        {
            continue;
        }
        let file = path.to_string_lossy().to_string();
        if !ostrinc(&["--check", &file]).status.success() {
            continue;
        }
        let out = ostrinc(&["--hir", "--quiet", &file]);
        assert!(out.status.success(), "--hir failed on {}", name_of(&path));
        for line in text(&out.stdout).lines() {
            if let Some(n) = line.strip_prefix("hir nodes: ") {
                nodes += n.trim().parse::<usize>().unwrap();
            } else if let Some(n) = line.strip_prefix("hir unknown: ") {
                unknown += n.trim().parse::<usize>().unwrap();
            } else if line.starts_with("  ") {
                violations.push(format!("{}: {}", name_of(&path), line.trim()));
            }
        }
    }
    assert!(nodes > 4000, "the HIR covered only {nodes} nodes");
    assert!(
        unknown <= MAX_UNKNOWN_NODES,
        "{unknown} of {nodes} HIR nodes have no known type (limit {MAX_UNKNOWN_NODES})"
    );
    assert!(
        violations.len() == MAX_VIOLATIONS,
        "HIR invariant violations:\n  {}",
        violations.join("\n  ")
    );
}

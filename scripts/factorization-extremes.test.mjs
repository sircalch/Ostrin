// Dense factorizations (lu, qr, cholesky, eigen, svd) on non-finite and extreme-scale input. Before, every one of them
// accepted NaN and returned NaN factors (svd stopped with an index error), qr and svd returned NaN factors for entries
// near 1e200, svd reconstructed the zero matrix for entries near 1e-20, and lu, qr and cholesky called a perfectly
// conditioned 1e-20 matrix singular because their tolerance is absolute.
// The program prints one line per (factorization, case): Err <message>, or Ok with the relative reconstruction error.
// Run with the native compiler's interpreter; skipped when the release compiler is not built.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const binary = join(here, "..", "compiler", "target", "release", process.platform === "win32" ? "ostrinc.exe" : "ostrinc");
const skip = existsSync(binary) ? false : "the release compiler is not built (cargo build --release)";

const program = `import std.numeric

fn maxabs(a: Array<Float>) -> Float {
    s = a.shape()
    mut m = 0.0
    for i in 0 until s[0] {
        for j in 0 until s[1] {
            v = abs(a.get(i, j))
            if v != v { return v }
            if v > m { m = v }
        }
    }
    m
}

fn maxdiff(a: Array<Float>, b: Array<Float>) -> Float {
    s = a.shape()
    mut m = 0.0
    for i in 0 until s[0] {
        for j in 0 until s[1] {
            v = abs(a.get(i, j) - b.get(i, j))
            if v != v { return v }
            if v > m { m = v }
        }
    }
    m
}

fn finite(a: Array<Float>) -> Bool {
    maxabs(a) <= 1.7976931348623157e308
}

fn report(label: String, a: Array<Float>, rec: Array<Float>, parts_finite: Bool) -> Void {
    scale = maxabs(a)
    err = maxdiff(a, rec)
    rel = if scale > 0.0 and scale <= 1.7976931348623157e308 { err / scale } else { err }
    ok = if rel <= 1.0e-9 { "accurate" } else { "INACCURATE" }
    print(label + " Ok finite=" + parts_finite.to_string() + " rel=" + rel.to_string() + " " + ok)
}

fn run_lu(label: String, a: Array<Float>) -> Void {
    match numeric.lu(a) {
        Ok(f) => report(label, a, f.reconstruct(), finite(f.l) and finite(f.u)),
        Err(m) => print(label + " Err " + m),
    }
}
fn run_qr(label: String, a: Array<Float>) -> Void {
    match numeric.qr(a) {
        Ok(f) => report(label, a, f.reconstruct(), finite(f.q) and finite(f.r)),
        Err(m) => print(label + " Err " + m),
    }
}
fn run_chol(label: String, a: Array<Float>) -> Void {
    match numeric.cholesky(a) {
        Ok(f) => report(label, a, f.reconstruct(), finite(f.l)),
        Err(m) => print(label + " Err " + m),
    }
}
fn run_eigen(label: String, a: Array<Float>) -> Void {
    match numeric.eigen(a) {
        Ok(f) => report(label, a, f.reconstruct(), finite(f.vectors)),
        Err(m) => print(label + " Err " + m),
    }
}
fn run_svd(label: String, a: Array<Float>) -> Void {
    match numeric.svd(a) {
        Ok(f) => report(label, a, f.reconstruct(), finite(f.u) and finite(f.vt)),
        Err(m) => print(label + " Err " + m),
    }
}

fn all(label: String, a: Array<Float>, square: Bool, symmetric: Bool) -> Void {
    if square { run_lu("lu " + label, a) }
    run_qr("qr " + label, a)
    if symmetric {
        run_chol("cholesky " + label, a)
        run_eigen("eigen " + label, a)
    }
    run_svd("svd " + label, a)
}

fn main() -> Void {
    nan = 0.0 / 0.0
    inf = 1.0 / 0.0
    all("nan", array([[1.0, nan], [nan, 1.0]]), true, true)
    all("nan-diag", array([[nan, 0.0], [0.0, 1.0]]), true, true)
    all("inf", array([[inf, 0.0], [0.0, 1.0]]), true, true)
    all("tiny-1e-20", array([[2.0e-20, 1.0e-20], [1.0e-20, 2.0e-20]]), true, true)
    all("tiny-1e-150", array([[2.0e-150, 1.0e-150], [1.0e-150, 2.0e-150]]), true, true)
    all("huge-1e150", array([[2.0e150, 1.0e150], [1.0e150, 2.0e150]]), true, true)
    all("huge-1e200", array([[2.0e200, 1.0e200], [1.0e200, 2.0e200]]), true, true)
    all("huge-1e300", array([[2.0e300, 1.0e300], [1.0e300, 2.0e300]]), true, true)
    all("singular-1e200", array([[1.0e200, 1.0e200], [1.0e200, 1.0e200]]), true, true)
    all("singular-1e-200", array([[1.0e-200, 1.0e-200], [1.0e-200, 1.0e-200]]), true, true)
    all("elimination", array([[1.0e-300, 1.0], [1.0, 1.0]]), true, false)
    all("rect-nan", array([[1.0, 2.0], [3.0, nan], [5.0, 6.0]]), false, false)
    all("rect-ok", array([[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]]), false, false)
}
`;

const ACCURATE = / Ok finite=true rel=\S+ accurate$/;

test("factorizations refuse non-finite input and stay accurate at extreme scales", { skip }, () => {
  const dir = mkdtempSync(join(tmpdir(), "ostrin-factor-"));
  try {
    const file = join(dir, "factor.ostrin");
    writeFileSync(file, program);
    const run = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 120_000 });
    assert.equal(run.status, 0, run.stderr + run.stdout);
    const lines = run.stdout.split(/\r?\n/).filter(Boolean);
    const verdict = new Map(lines.map((l) => [l.split(" ").slice(0, 2).join(" "), l]));
    const line = (method, name) => verdict.get(method + " " + name) ?? "(no line for " + method + " " + name + ")";
    const methods = ["lu", "qr", "cholesky", "eigen", "svd"];
    // Non-finite input: every method that applies refuses it by name.
    for (const [name, which] of [["nan", methods], ["nan-diag", methods], ["inf", methods], ["rect-nan", ["qr", "svd"]]]) {
      for (const method of which) assert.match(line(method, name), /^\S+ \S+ Err \S+ needs finite entries$/, line(method, name));
    }
    // Well-conditioned matrices at any scale: every method succeeds, finite and accurate.
    for (const name of ["tiny-1e-20", "tiny-1e-150", "huge-1e150", "huge-1e200", "huge-1e300"]) {
      for (const method of methods) assert.match(line(method, name), ACCURATE, line(method, name));
    }
    for (const method of ["qr", "svd"]) assert.match(line(method, "rect-ok"), ACCURATE, line(method, "rect-ok"));
    // A singular matrix stays singular at any scale: lu, qr and cholesky refuse it; eigen and svd describe it exactly.
    for (const name of ["singular-1e200", "singular-1e-200"]) {
      for (const method of ["lu", "qr", "cholesky"]) assert.match(line(method, name), / Err /, line(method, name));
      for (const method of ["eigen", "svd"]) assert.match(line(method, name), ACCURATE, line(method, name));
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

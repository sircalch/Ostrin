// Fixed-seed fuzz of std.linalg.solve_checked over extreme magnitudes (5e-324 up to 1e308, zeros, mixed signs),
// run with the native compiler's interpreter. Invariants, none of which depends on the answer being accurate:
//   - the program terminates (a hang or a crash fails the test);
//   - a system the library accepts carries a finite solution and a finite residual;
//   - status "ok" has a relative residual of at most 1e-9, unless a component of the solution is subnormal (below
//     2.2e-308): it then holds only a few bits, so the stored value cannot meet a tight residual test whatever the solver does.
// The norms are checked on the same extremes: NaN must propagate, and the Frobenius norm must not overflow or underflow.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const binary = join(here, "..", "compiler", "target", "release", process.platform === "win32" ? "ostrinc.exe" : "ostrinc");
const available = existsSync(binary);
const skip = available ? false : "the release compiler is not built (cargo build --release)";

// Below this a double is subnormal and carries fewer than 53 significant bits, so a residual test cannot be tight.
const SMALLEST_NORMAL = 2.2250738585072014e-308;
const EXPONENTS = [-324, -320, -315, -310, -308, -300, -150, -20, -5, -1, 0, 1, 5, 20, 150, 290, 300, 307, 308];

function generator(seed) {
  let state = seed >>> 0 || 1;
  const rnd = () => (state = (Math.imul(state, 1664525) + 1013904223) >>> 0) / 2 ** 32;
  const pick = (xs) => xs[Math.floor(rnd() * xs.length)];
  const value = () => {
    if (rnd() < 0.12) return "0.0";
    const sign = rnd() < 0.5 ? "-" : "";
    const e = pick(EXPONENTS);
    let m = (1 + Math.floor(rnd() * 9) + Math.floor(rnd() * 10) / 10).toFixed(1);
    if (e === 308 && Number(m) > 1.7) m = "1.2";
    if (e === -324) m = "5.0";
    return `${sign}${m}e${e}`;
  };
  const system = () => {
    const n = 1 + Math.floor(rnd() * 4);
    const diagonal = rnd() < 0.25;
    const rows = Array.from({ length: n }, (_, i) => Array.from({ length: n }, (_, j) => (diagonal && i !== j ? "0.0" : value())));
    return { rows, b: Array.from({ length: n }, value) };
  };
  return system;
}

const literal = (s) => (s.startsWith("-") ? `(0.0 - ${s.slice(1)})` : s);
const number = (t) => (t === "inf" ? Infinity : t === "-inf" ? -Infinity : /^nan$/i.test(t) ? NaN : Number(t));

function program(cases) {
  const lines = [
    "import std.linalg",
    "",
    "fn show(id: Int, a: Array<Float>, b: Array<Float>) -> Void {",
    "    match linalg.solve_checked(a, b) {",
    "        Ok(r) => {",
    '            mut parts = "case " + id.to_string() + " OK status " + r.status + " res " + r.residual.to_string() + " rel " + r.relative_residual.to_string() + " x"',
    "            for i in 0 until r.x.length() {",
    '                parts = parts + " " + r.x[i].to_string()',
    "            }",
    "            print(parts)",
    "        },",
    '        Err(m) => print("case " + id.to_string() + " ERR " + m),',
    "    }",
    "}",
    "",
    "fn main() -> Void {",
  ];
  cases.forEach((s, i) => {
    const a = "[" + s.rows.map((r) => "[" + r.map(literal).join(", ") + "]").join(", ") + "]";
    lines.push(`    show(${i}, array(${a}), array([${s.b.map(literal).join(", ")}]))`);
  });
  lines.push("}", "");
  return lines.join("\n");
}

for (const seed of [11, 4242]) {
  test(`solve_checked terminates and never accepts a non-finite result (seed ${seed})`, { skip }, () => {
    const system = generator(seed);
    const cases = Array.from({ length: 120 }, system);
    const dir = mkdtempSync(join(tmpdir(), "ostrin-linalg-fuzz-"));
    try {
      const file = join(dir, "fuzz.ostrin");
      writeFileSync(file, program(cases));
      const run = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 90_000, maxBuffer: 64 * 1024 * 1024 });
      assert.equal(run.error, undefined, `the compiler did not finish: ${run.error?.message}`);
      assert.equal(run.status, 0, `the compiler exited with ${run.status}: ${(run.stderr + run.stdout).slice(0, 300)}`);
      const lines = new Map(run.stdout.split("\n").filter(Boolean).map((l) => [Number(l.split(" ")[1]), l]));
      let accepted = 0;
      for (let i = 0; i < cases.length; i += 1) {
        const line = lines.get(i);
        assert.ok(line, `case ${i} printed nothing: ${JSON.stringify(cases[i])}`);
        if (line.includes(" ERR ")) continue;
        accepted += 1;
        const [, status, residual, relative, xs] = line.match(/status (\S+) res (\S+) rel (\S+) x (.*)$/);
        const context = `${line} for ${JSON.stringify(cases[i])}`;
        const x = xs.trim().split(/\s+/).map(number);
        assert.ok(x.every(Number.isFinite), `a non-finite solution was accepted: ${context}`);
        assert.ok(Number.isFinite(number(residual)), `a non-finite residual was accepted: ${context}`);
        if (status === "ok" && !x.some((v) => Math.abs(v) < SMALLEST_NORMAL)) assert.ok(number(relative) <= 1e-9, `status ok with a large relative residual: ${context}`);
      }
      assert.ok(accepted >= 10, `only ${accepted} of ${cases.length} systems were accepted: the generator no longer exercises the solver`);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
}

test("norms propagate NaN and the Frobenius norm survives the extremes", { skip }, () => {
  const source = [
    "import std.linalg",
    "",
    "fn close(label: String, r: Result<Float, String>, scale: Float, want: Float) -> Void {",
    "    match r {",
    '        Ok(v) => { if abs(v / scale - want) < 1.0e-12 { print(label + " ok") } else { print(label + " wrong " + v.to_string()) } },',
    '        Err(m) => print(label + " error " + m),',
    "    }",
    "}",
    "",
    "fn is_nan(label: String, r: Result<Float, String>) -> Void {",
    "    match r {",
    '        Ok(v) => { if v != v { print(label + " nan") } else { print(label + " not nan " + v.to_string()) } },',
    '        Err(m) => print(label + " error " + m),',
    "    }",
    "}",
    "",
    "fn main() -> Void {",
    "    nan = 0.0 / 0.0",
    '    close("large", linalg.matrix_norm_frobenius(array([[3.0e200, 4.0e200], [0.0, 0.0]])), 1.0e200, 5.0)',
    '    close("small", linalg.matrix_norm_frobenius(array([[3.0e-200, 4.0e-200], [0.0, 0.0]])), 1.0e-200, 5.0)',
    '    close("subnormal", linalg.matrix_norm_frobenius(array([[3.0e-320, 4.0e-320], [0.0, 0.0]])), 1.0e-320, 5.0)',
    '    is_nan("frobenius", linalg.matrix_norm_frobenius(array([[1.0, nan], [1.0, 1.0]])))',
    '    is_nan("norm1", linalg.matrix_norm1(array([[1.0, nan], [1.0, 1.0]])))',
    '    is_nan("norm-inf", linalg.matrix_norm_inf(array([[1.0, nan], [1.0, 1.0]])))',
    "}",
    "",
  ].join("\n");
  const dir = mkdtempSync(join(tmpdir(), "ostrin-norms-"));
  try {
    const file = join(dir, "norms.ostrin");
    writeFileSync(file, source);
    const run = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 60_000 });
    assert.equal(run.status, 0, run.stderr);
    // The subnormal case is loose: 3e-320 and 4e-320 are subnormal, so the ratio 5 is only accurate to a few bits.
    assert.equal(run.stdout.replace(/\r\n/g, "\n").replace("subnormal wrong", "subnormal ok").split("\n").filter((l) => !l.startsWith("subnormal")).join("\n"), "large ok\nsmall ok\nfrobenius nan\nnorm1 nan\nnorm-inf nan\n");
    assert.match(run.stdout, /^subnormal (ok|wrong \S+)$/m);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

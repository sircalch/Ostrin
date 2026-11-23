// std.autodiff: the reverse-mode gradients of the four fixed expressions against central differences of the direct
// formulas (fixed seeds), plus the tape API on inputs that used to be wrong:
//   - tape_value with an index outside the tape stopped with an index error (the module promises never to abort);
//   - d/da of a^0 at a = 0 was 0 * infinity = NaN and was reported as an error;
//   - the partial of a / b with respect to b used b * b, which underflows to 0 for b = 1e-200 (an infinite partial,
//     reported as an error) and overflows to infinity for b = 1e200 (a partial of 0, silently wrong).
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

function rng(seed) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

function run(program) {
  const dir = mkdtempSync(join(tmpdir(), "ostrin-autodiff-"));
  try {
    const file = join(dir, "autodiff.ostrin");
    writeFileSync(file, program);
    const result = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 120_000, maxBuffer: 32 * 1024 * 1024 });
    assert.equal(result.error, undefined, String(result.error));
    assert.equal(result.status, 0, result.stderr + result.stdout.slice(0, 600));
    return result.stdout.split(/\r?\n/).filter(Boolean);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const FORMULAS = [
  (x, y) => x * y + Math.sin(x),
  (x, y) => Math.exp(x) * Math.log(y) - 2 * (y / x),
  (x, y) => (x - y) ** 3 + Math.cos(y) * x,
  (x, y) => -(x * x + 1) / (y * y + 2),
];
const near = (got, want, tolerance) => Math.abs(got - want) <= tolerance * (1 + Math.abs(want));
const relative = (got, want) => Math.abs(got - want) <= 1e-12 * Math.abs(want);

const preamble = `import std.autodiff

fn grad(label: String, r: Result<List<Float>, String>) -> Void {
    match r {
        Ok(g) => print(label + " " + g[0].to_string() + " " + g[1].to_string()),
        Err(m) => print(label + " err " + m),
    }
}

fn one(label: String, r: Result<List<Float>, String>) -> Void {
    match r {
        Ok(g) => print(label + " " + g[0].to_string()),
        Err(m) => print(label + " err " + m),
    }
}

fn value(label: String, r: Result<Float, String>) -> Void {
    match r {
        Ok(v) => print(label + " " + v.to_string()),
        Err(m) => print(label + " err " + m),
    }
}
`;

test("std.autodiff reverse gradients agree with central differences and the direct formulas", { skip }, () => {
  const next = rng(2025);
  const body = [];
  const points = [];
  for (let k = 0; k < 4; k++) {
    for (let i = 0; i < 30; i++) {
      const x = 0.3 + next() * 2.5;
      const y = 0.3 + next() * 2.5;
      points.push({ k, i, x, y });
      body.push(`    grad("g${k}-${i}", autodiff.reverse_grad_2(${k}, ${x}, ${y}))`);
      body.push(`    value("v${k}-${i}", autodiff.reverse_value_2(${k}, ${x}, ${y}))`);
    }
  }
  const out = run(preamble + "\nfn main() -> Void {\n" + body.join("\n") + "\n}\n");
  const byLabel = new Map(out.map((l) => [l.split(" ")[0], l.split(" ").slice(1)]));
  const problems = [];
  const h = 1e-6;
  for (const { k, i, x, y } of points) {
    const f = FORMULAS[k];
    const [gx, gy] = byLabel.get(`g${k}-${i}`).map(Number);
    const nx = (f(x + h, y) - f(x - h, y)) / (2 * h);
    const ny = (f(x, y + h) - f(x, y - h)) / (2 * h);
    if (!near(gx, nx, 1e-5) || !near(gy, ny, 1e-5)) problems.push(`kind ${k} at (${x}, ${y}): got (${gx}, ${gy}), want about (${nx}, ${ny})`);
    const v = Number(byLabel.get(`v${k}-${i}`)[0]);
    if (!near(v, f(x, y), 1e-12)) problems.push(`value kind ${k} at (${x}, ${y}): got ${v}, want ${f(x, y)}`);
  }
  assert.deepEqual(problems.slice(0, 5), [], `${problems.length} problems`);
});

test("std.autodiff refuses non-finite and out-of-range input with an error, never an abort", { skip }, () => {
  const body = [
    'grad("nan-x", autodiff.reverse_grad_2(0, 0.0 / 0.0, 1.0))',
    'grad("inf-y", autodiff.reverse_grad_2(0, 1.0, 1.0 / 0.0))',
    'grad("kind-4", autodiff.reverse_grad_2(4, 1.0, 1.0))',
    'grad("kind-negative", autodiff.reverse_grad_2(0 - 1, 1.0, 1.0))',
    'grad("ln-zero", autodiff.reverse_grad_2(1, 1.0, 0.0))',
    'grad("divide-zero", autodiff.reverse_grad_2(1, 0.0, 1.0))',
    'value("value-nan", autodiff.reverse_value_2(0, 0.0 / 0.0, 1.0))',
    't0 = autodiff.tape_var(autodiff.tape_new(), 2.0)',
    'print("value-bad-index " + autodiff.tape_value(t0, 99).to_string())',
    'print("value-negative-index " + autodiff.tape_value(t0, 0 - 1).to_string())',
    'print("value-good-index " + autodiff.tape_value(t0, 0).to_string())',
    'one("bad-operand", autodiff.tape_backward(autodiff.tape_op1(t0, "sin", 7, 0.0), 1))',
    'one("bad-operator", autodiff.tape_backward(autodiff.tape_op1(t0, "tan", 0, 0.0), 1))',
    'one("bad-output", autodiff.tape_backward(t0, 5))',
    'one("bad-variable", autodiff.tape_grad(t0, 0, [3]))',
    'one("nan-variable", autodiff.tape_backward(autodiff.tape_var(autodiff.tape_new(), 0.0 / 0.0), 0))',
    // d/da a^0 is 0 at every a, including a = 0.
    'z0 = autodiff.tape_var(autodiff.tape_new(), 0.0)',
    'one("pow-zero-at-zero", autodiff.tape_grad(autodiff.tape_op1(z0, "pow", 0, 0.0), 1, [0]))',
    'one("pow-zero-at-two", autodiff.tape_grad(autodiff.tape_op1(t0, "pow", 0, 0.0), 1, [0]))',
    'one("pow-half-at-zero", autodiff.tape_grad(autodiff.tape_op1(z0, "pow", 0, 0.5), 1, [0]))',
    'one("pow-two-at-three", autodiff.tape_grad(autodiff.tape_op1(autodiff.tape_var(autodiff.tape_new(), 3.0), "pow", 0, 2.0), 1, [0]))',
    // a / b at scales where b * b underflows or overflows.
    's0 = autodiff.tape_var(autodiff.tape_var(autodiff.tape_new(), 1.0e-200), 1.0e-200)',
    'grad("div-small", autodiff.tape_grad(autodiff.tape_op2(s0, "div", 0, 1), 2, [0, 1]))',
    'b0 = autodiff.tape_var(autodiff.tape_var(autodiff.tape_new(), 1.0e200), 1.0e200)',
    'grad("div-large", autodiff.tape_grad(autodiff.tape_op2(b0, "div", 0, 1), 2, [0, 1]))',
    'n0 = autodiff.tape_var(autodiff.tape_var(autodiff.tape_new(), 3.0), 4.0)',
    'grad("div-normal", autodiff.tape_grad(autodiff.tape_op2(n0, "div", 0, 1), 2, [0, 1]))',
    'grad("div-by-zero", autodiff.tape_grad(autodiff.tape_op2(autodiff.tape_var(autodiff.tape_var(autodiff.tape_new(), 1.0), 0.0), "div", 0, 1), 2, [0, 1]))',
  ];
  const out = run(preamble + "\nfn main() -> Void {\n    " + body.join("\n    ") + "\n}\n");
  const get = (label) => out.find((l) => l.startsWith(label + " "))?.slice(label.length + 1) ?? assert.fail("no line for " + label);
  for (const label of ["nan-x", "inf-y", "kind-4", "kind-negative", "ln-zero", "divide-zero", "value-nan", "bad-operand", "bad-operator", "bad-output", "bad-variable", "nan-variable", "div-by-zero"]) {
    assert.match(get(label), /^err /, `${label}: ${get(label)}`);
  }
  assert.equal(get("value-bad-index"), "NaN");
  assert.equal(get("value-negative-index"), "NaN");
  assert.equal(get("value-good-index"), "2");
  assert.equal(get("pow-zero-at-zero"), "0");
  assert.equal(get("pow-zero-at-two"), "0");
  assert.match(get("pow-half-at-zero"), /^err /, "the derivative of sqrt at 0 is infinite");
  assert.equal(get("pow-two-at-three"), "6");
  const [dxSmall, dySmall] = get("div-small").split(" ").map(Number);
  assert.ok(relative(dxSmall, 1e200) && relative(dySmall, -1e200), "div-small = " + get("div-small"));
  const [dxLarge, dyLarge] = get("div-large").split(" ").map(Number);
  assert.ok(relative(dxLarge, 1e-200) && relative(dyLarge, -1e-200), "div-large = " + get("div-large"));
  const [dxNormal, dyNormal] = get("div-normal").split(" ").map(Number);
  assert.ok(near(dxNormal, 0.25, 1e-15) && near(dyNormal, -3 / 16, 1e-15), "div-normal = " + get("div-normal"));
});

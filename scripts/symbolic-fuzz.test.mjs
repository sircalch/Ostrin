// Differential fuzz of std.symbolic against a JavaScript evaluator: random smooth expressions in x and y (sums,
// products, quotients with a denominator 1 + u^2, small integer powers, sin, cos, exp and ln of 1 + u^2) are built
// with the std.symbolic constructors, then
//   - eval agrees with the same tree evaluated in doubles;
//   - expand and subs keep the value;
//   - diff agrees with a central difference of the double evaluation.
// A second test builds exact rational expressions from constants beyond 64 bits and compares them with BigInt fractions,
// because the 64-bit to arbitrary-precision switch is where wrapping would hide.
// Fixed seeds; run with the native compiler's interpreter; skipped when the release compiler is not built.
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
  const dir = mkdtempSync(join(tmpdir(), "ostrin-symbolic-fuzz-"));
  try {
    const file = join(dir, "fuzz.ostrin");
    writeFileSync(file, program);
    // Set SYMBOLIC_FUZZ_DUMP to a path prefix to keep every generated program for debugging a failure.
    if (process.env.SYMBOLIC_FUZZ_DUMP) writeFileSync(`${process.env.SYMBOLIC_FUZZ_DUMP}-${program.length}.ostrin`, program);
    const result = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 300_000, maxBuffer: 64 * 1024 * 1024 });
    assert.equal(result.error, undefined, String(result.error));
    assert.equal(result.status, 0, result.stderr + result.stdout.slice(0, 600));
    return result.stdout.split(/\r?\n/).filter(Boolean);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

// ---- random smooth expression trees; each node carries its Ostrin source and a double evaluator.
function build(next, depth) {
  if (depth === 0 || next() < 0.2) {
    const pick = next();
    if (pick < 0.35) return { src: "x", f: (p) => p.x };
    if (pick < 0.7) return { src: "y", f: (p) => p.y };
    const n = Math.floor(next() * 9) - 4;
    const d = 1 + Math.floor(next() * 3);
    return { src: `symbolic.number(s, ${n}, ${d})`, f: () => n / d };
  }
  const kind = Math.floor(next() * 9);
  const a = build(next, depth - 1);
  const b = build(next, depth - 1);
  const positive = (u) => ({ src: `symbolic.add(symbolic.number(s, 1), symbolic.power(${u.src}, symbolic.number(s, 2)))`, f: (p) => 1 + u.f(p) ** 2 });
  switch (kind) {
    case 0: return { src: `symbolic.add(${a.src}, ${b.src})`, f: (p) => a.f(p) + b.f(p) };
    case 1: return { src: `symbolic.sub(${a.src}, ${b.src})`, f: (p) => a.f(p) - b.f(p) };
    case 2: return { src: `symbolic.mul(${a.src}, ${b.src})`, f: (p) => a.f(p) * b.f(p) };
    case 3: { const q = positive(b); return { src: `symbolic.div(${a.src}, ${q.src})`, f: (p) => a.f(p) / q.f(p) }; }
    case 4: { const k = Math.floor(next() * 4); return { src: `symbolic.power(${a.src}, symbolic.number(s, ${k}))`, f: (p) => a.f(p) ** k }; }
    case 5: return { src: `symbolic.call("sin", ${a.src})`, f: (p) => Math.sin(a.f(p)) };
    case 6: return { src: `symbolic.call("cos", ${a.src})`, f: (p) => Math.cos(a.f(p)) };
    case 7: return { src: `symbolic.call("exp", symbolic.call("sin", ${a.src}))`, f: (p) => Math.exp(Math.sin(a.f(p))) };
    default: { const q = positive(a); return { src: `symbolic.call("ln", ${q.src})`, f: (p) => Math.log(q.f(p)) }; }
  }
}

const POINTS = [
  { x: 0.7, y: 1.3 },
  { x: 2.1, y: 0.4 },
];
const near = (got, want, tolerance) => Math.abs(got - want) <= tolerance * (1 + Math.abs(want));

for (const seed of [12, 345, 9001, 77]) {
  test(`std.symbolic eval, expand, subs and diff agree with doubles (seed ${seed})`, { skip }, () => {
    const next = rng(seed);
    const lines = [];
    const checks = [];
    for (let c = 0; c < 120; c++) {
      const tree = build(next, 3);
      const values = POINTS.map((p) => tree.f(p));
      if (!values.every((v) => Number.isFinite(v) && Math.abs(v) < 1e6)) continue;
      lines.push(`    e${c} = ${tree.src}`);
      POINTS.forEach((p, i) => {
        lines.push(`    print("val${c}-${i} " + symbolic.eval_text(e${c}, ["x", "y"], [${p.x}, ${p.y}]))`);
        checks.push({ label: `val${c}-${i}`, want: values[i], tol: 1e-9, src: tree.src });
        lines.push(`    print("exp${c}-${i} " + symbolic.eval_text(symbolic.expand(e${c}), ["x", "y"], [${p.x}, ${p.y}]))`);
        checks.push({ label: `exp${c}-${i}`, want: values[i], tol: 1e-8 });
      });
      // subs: x := 3/2, then evaluate in y alone.
      const sub = tree.f({ x: 1.5, y: POINTS[0].y });
      if (Number.isFinite(sub) && Math.abs(sub) < 1e6) {
        lines.push(`    print("sub${c} " + symbolic.eval_text(symbolic.subs(e${c}, x, symbolic.number(s, 3, 2)), ["y"], [${POINTS[0].y}]))`);
        checks.push({ label: `sub${c}`, want: sub, tol: 1e-9 });
      }
      // diff against a central difference.
      const p = POINTS[0];
      const h = 1e-6;
      const numeric = (tree.f({ x: p.x + h, y: p.y }) - tree.f({ x: p.x - h, y: p.y })) / (2 * h);
      if (Number.isFinite(numeric) && Math.abs(numeric) < 1e4) {
        lines.push(`    print("dif${c} " + (match symbolic.diff(e${c}, x) { Ok(d) => symbolic.eval_text(d, ["x", "y"], [${p.x}, ${p.y}]), Err(m) => "error: " + m }))`);
        checks.push({ label: `dif${c}`, want: numeric, tol: 1e-4 });
      }
    }
    const out = run("import std.symbolic\n\nfn main() -> Void {\n    s = symbolic.store()\n    x = symbolic.symbol(s, \"x\", \"positive\")\n    y = symbolic.symbol(s, \"y\", \"positive\")\n" + lines.join("\n") + "\n}\n");
    const byLabel = new Map(out.map((l) => [l.split(" ")[0], l.slice(l.indexOf(" ") + 1)]));
    const problems = [];
    for (const { label, want, tol, src } of checks) {
      const got = byLabel.get(label);
      if (got === undefined || !near(Number(got), want, tol)) problems.push(`${label}: got ${got}, want ${want}` + (src ? ` for ${src}` : ""));
    }
    assert.ok(checks.length > 100, "too few usable expressions: " + checks.length);
    assert.deepEqual(problems.slice(0, 6), [], `${problems.length} of ${checks.length} checks failed`);
  });
}

// ---- exact arithmetic across the 64-bit boundary
const gcd = (a, b) => {
  a = a < 0n ? -a : a;
  b = b < 0n ? -b : b;
  while (b !== 0n) [a, b] = [b, a % b];
  return a;
};
const frac = (n, d = 1n) => {
  if (d < 0n) [n, d] = [-n, -d];
  const g = gcd(n, d) || 1n;
  return [n / g, d / g];
};
const BIG = [1n, 2n, 3n, 7n, 4611686018427387904n, 3037000500n, 9223372036854775807n, 2147483648n, 1000000007n, 4294967296n];

function buildExact(next, depth) {
  if (depth === 0 || next() < 0.25) {
    const n = BIG[Math.floor(next() * BIG.length)] * (next() < 0.4 ? -1n : 1n);
    const d = BIG[Math.floor(next() * BIG.length)];
    return { src: `symbolic.rational_from_text(s, "${n}", "${d}")`, v: frac(n, d) };
  }
  const a = buildExact(next, depth - 1);
  const b = buildExact(next, depth - 1);
  const kind = Math.floor(next() * 3);
  if (kind === 0) return { src: `symbolic.add(${a.src}, ${b.src})`, v: frac(a.v[0] * b.v[1] + b.v[0] * a.v[1], a.v[1] * b.v[1]) };
  if (kind === 1) return { src: `symbolic.sub(${a.src}, ${b.src})`, v: frac(a.v[0] * b.v[1] - b.v[0] * a.v[1], a.v[1] * b.v[1]) };
  return { src: `symbolic.mul(${a.src}, ${b.src})`, v: frac(a.v[0] * b.v[0], a.v[1] * b.v[1]) };
}

function ratioToNumber(n, d) {
  // A ratio of big integers as a double, without dividing two out-of-range numbers.
  const scale = 10n ** 30n;
  return Number((n * scale) / d) / 1e30;
}

test("std.symbolic exact numbers do not wrap at 64 bits", { skip }, () => {
  const next = rng(2718);
  const lines = [];
  const checks = [];
  for (let c = 0; c < 120; c++) {
    const tree = buildExact(next, 3);
    lines.push(`    print("exact${c} " + symbolic.eval_text(${tree.src}, [], []))`);
    checks.push({ label: `exact${c}`, want: ratioToNumber(tree.v[0], tree.v[1]), value: tree.v });
  }
  // Direct 64-bit products through the Int constructor, which must promote instead of wrapping.
  lines.push('    print("int-product " + symbolic.show(symbolic.mul(symbolic.number(s, 4611686018427387904), symbolic.number(s, 4611686018427387904))))');
  lines.push('    print("int-sum " + symbolic.show(symbolic.add(symbolic.number(s, 9223372036854775807), symbolic.number(s, 9223372036854775807))))');
  lines.push('    print("int-ratio " + symbolic.show(symbolic.div(symbolic.number(s, 1), symbolic.number(s, 9223372036854775807))))');
  // Int::MIN as a numerator or denominator: the sign used to be lost (gcd_int and the sign flip negate it).
  lines.push("    low = 0 - 9223372036854775807 - 1");
  lines.push('    print("min " + symbolic.show(symbolic.number(s, low)))');
  lines.push('    print("min-times-minus-one " + symbolic.show(symbolic.mul(symbolic.number(s, low), symbolic.number(s, -1))))');
  lines.push('    print("min-denominator " + symbolic.show(symbolic.number(s, 5, low)))');
  lines.push('    print("min-over-min " + symbolic.show(symbolic.number(s, low, low)))');
  lines.push('    print("min-product " + symbolic.show(symbolic.mul(symbolic.rational_from_text(s, "4294967296", "1000000007"), symbolic.rational_from_text(s, "-2147483648", "1000000007"))))');
  // The derivative of a constant power must not fail the store: 0^0 stays unevaluated, and its general power rule builds 0^-1.
  lines.push('    x = symbolic.symbol(s, "x", "positive")');
  lines.push('    constant = symbolic.call("sin", symbolic.power(symbolic.sub(x, x), symbolic.number(s, 0)))');
  lines.push('    print("constant-diff " + symbolic.diff_text(constant, x))');
  lines.push('    print("after-diff " + symbolic.eval_text(symbolic.add(x, symbolic.number(s, 1)), ["x"], [2.0]) + " status=[" + symbolic.status(s) + "]")');
  const out = run("import std.symbolic\n\nfn main() -> Void {\n    s = symbolic.store()\n" + lines.join("\n") + "\n}\n");
  const byLabel = new Map(out.map((l) => [l.split(" ")[0], l.slice(l.indexOf(" ") + 1)]));
  const problems = [];
  for (const { label, want, value } of checks) {
    const got = byLabel.get(label);
    const relative = Math.abs(want) === 0 ? 1e-300 : 1e-9 * Math.abs(want);
    if (got === undefined || !(Math.abs(Number(got) - want) <= relative)) problems.push(`${label}: got ${got}, want ${want} (${value})`);
  }
  assert.equal(byLabel.get("min"), "-9223372036854775808");
  assert.equal(byLabel.get("min-times-minus-one"), "9223372036854775808");
  assert.equal(byLabel.get("min-denominator"), "-5/9223372036854775808");
  assert.equal(byLabel.get("min-over-min"), "1");
  assert.equal(byLabel.get("min-product"), "-9223372036854775808/1000000014000000049");
  assert.equal(byLabel.get("constant-diff"), "0");
  assert.equal(byLabel.get("after-diff"), "3 status=[]");
  assert.equal(byLabel.get("int-product"), String(2n ** 124n));
  assert.equal(byLabel.get("int-sum"), String(2n * 9223372036854775807n));
  assert.equal(byLabel.get("int-ratio"), "1/9223372036854775807");
  assert.deepEqual(problems.slice(0, 6), [], `${problems.length} problems`);
});

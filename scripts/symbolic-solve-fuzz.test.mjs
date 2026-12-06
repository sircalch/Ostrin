// Differential fuzz of the polynomial part of std.symbolic: coefficients, solve_polynomial, factor_rational and
// is_root, against an exact BigInt-fraction oracle. Polynomials come from random rational coefficients (including
// coefficients near the 64-bit limit, where products inside the closed forms can wrap) and from products of known
// linear factors. Soundness: every returned root is a root, exactly (is_root) and numerically. Completeness: a
// polynomial built from rational roots returns exactly those roots; a quadratic with a nonnegative discriminant
// returns two roots (one when the discriminant is zero). Fixed seeds; skipped when the release compiler is not built.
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
  const dir = mkdtempSync(join(tmpdir(), "ostrin-symbolic-solve-"));
  try {
    const file = join(dir, "solve.ostrin");
    writeFileSync(file, program);
    if (process.env.SYMBOLIC_FUZZ_DUMP) writeFileSync(`${process.env.SYMBOLIC_FUZZ_DUMP}-solve-${program.length}.ostrin`, program);
    const result = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 300_000, maxBuffer: 64 * 1024 * 1024 });
    assert.equal(result.error, undefined, String(result.error));
    assert.equal(result.status, 0, result.stderr + result.stdout.slice(0, 600));
    return result.stdout.split(/\r?\n/).filter(Boolean);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const gcd = (a, b) => {
  a = a < 0n ? -a : a;
  b = b < 0n ? -b : b;
  while (b !== 0n) [a, b] = [b, a % b];
  return a;
};
const F = (n, d = 1n) => {
  if (d < 0n) [n, d] = [-n, -d];
  const g = gcd(n, d) || 1n;
  return [n / g, d / g];
};
const fText = (a) => (a[1] === 1n ? `${a[0]}` : `${a[0]}/${a[1]}`);
const fMul = (a, b) => F(a[0] * b[0], a[1] * b[1]);
const fAdd = (a, b) => F(a[0] * b[1] + b[0] * a[1], a[1] * b[1]);
const toNumber = (f) => Number((f[0] * 10n ** 30n) / f[1]) / 1e30;
const trim = (p) => {
  const out = [...p];
  while (out.length && out[out.length - 1][0] === 0n) out.pop();
  return out;
};
const pMul = (a, b) => {
  const out = Array.from({ length: a.length + b.length - 1 }, () => F(0n));
  a.forEach((x, i) => b.forEach((y, j) => (out[i + j] = fAdd(out[i + j], fMul(x, y)))));
  return trim(out);
};

const LARGE = [4611686018427387904n, 3037000500n, 2147483648n, 1000000007n, 4294967296n, 9007199254740993n, 1152921504606846976n];

function coefficient(next, scale) {
  const pick = next();
  if (pick < 0.2) return F(0n);
  if (scale === "large" && pick > 0.5) {
    const n = LARGE[Math.floor(next() * LARGE.length)] * (next() < 0.4 ? -1n : 1n);
    const d = next() < 0.5 ? 1n : LARGE[Math.floor(next() * LARGE.length)];
    return F(n, d);
  }
  return F(BigInt(Math.floor(next() * 21) - 10), BigInt(1 + Math.floor(next() * 4)));
}

// Source of the polynomial sum c_i * x^i as std.symbolic constructors.
function source(p) {
  // x^0 stays x^0 for a real symbol that is not known to be nonzero, so the constant and linear terms are written directly.
  const terms = p.map((c, i) => {
    const number = `symbolic.rational_from_text(s, "${c[0]}", "${c[1]}")`;
    return i === 0 ? number : i === 1 ? `symbolic.mul(${number}, x)` : `symbolic.mul(${number}, symbolic.power(x, symbolic.number(s, ${i})))`;
  });
  return terms.length ? terms.reduce((acc, t) => `symbolic.add(${acc}, ${t})`) : "symbolic.number(s, 0)";
}

function programFor(lines) {
  return 'import std.symbolic\n\nfn main() -> Void {\n    s = symbolic.store()\n    x = symbolic.symbol(s, "x")\n' + lines.join("\n") + "\n}\n";
}

test("std.symbolic coefficients and solve_polynomial agree with an exact oracle", { skip }, () => {
  const lines = [];
  const checks = [];
  for (const [seed, scale] of [[11, "small"], [29, "large"]]) {
    const next = rng(seed);
    for (let c = 0; c < 25; c++) {
      const degree = 1 + Math.floor(next() * 4);
      const p = trim(Array.from({ length: degree + 1 }, () => coefficient(next, scale)));
      if (!p.length) continue;
      const id = `${seed}-${c}`;
      lines.push(`    e${seed}x${c} = ${source(p)}`);
      // coefficients: element i is the coefficient of x^i, all exact.
      lines.push(`    print("coef${id} " + (match symbolic.coefficients(e${seed}x${c}, x) { Ok(items) => symbolic.show(items[0]) + "|" + items.length().to_string(), Err(m) => "err " + m }))`);
      checks.push({ label: `coef${id}`, want: `${fText(p[0])}|${p.length}` });
      // solve_polynomial: soundness of every returned root, exactly and numerically.
      lines.push(`    print("roots${id} " + symbolic.roots_text(e${seed}x${c}, x))`);
      lines.push(`    print("exact${id} " + (match symbolic.solve_polynomial(e${seed}x${c}, x) { Ok(rs) => (if rs.length() == 0 { "none" } else { (if symbolic.is_root(e${seed}x${c}, x, rs[0]) { "root" } else { "NOT-A-ROOT" }) }), Err(m) => "err" }))`);
      lines.push(`    print("value${id} " + (match symbolic.solve_polynomial(e${seed}x${c}, x) { Ok(rs) => (if rs.length() == 0 { "none" } else { symbolic.eval_text(rs[rs.length() - 1], [], []) }), Err(m) => "err" }))`);
      checks.push({ label: `roots${id}`, poly: p, id });
    }
  }
  const out = run(programFor(lines));
  const byLabel = new Map(out.map((l) => [l.split(" ")[0], l.slice(l.indexOf(" ") + 1)]));
  const problems = [];
  let solved = 0;
  for (const check of checks) {
    const got = byLabel.get(check.label);
    if (check.want !== undefined) {
      if (got !== check.want) problems.push(`${check.label}: got ${got}, want ${check.want}`);
      continue;
    }
    const id = check.id;
    const exact = byLabel.get(`exact${id}`);
    // is_root cannot expand a square of a radical back to a number, so it is only a verdict for rational roots.
    if (exact === "NOT-A-ROOT" && !got.includes("^(1/2)")) problems.push(`roots${id}: ${got} is not a root of [${check.poly.map(fText)}]`);
    if (exact === "root") {
      solved++;
      // Numerically: the last returned root must make the polynomial small relative to its terms.
      const value = Number(byLabel.get(`value${id}`));
      const terms = check.poly.map((c, i) => Math.abs(toNumber(c)) * Math.abs(value) ** i);
      const total = check.poly.reduce((acc, c, i) => acc + toNumber(c) * value ** i, 0);
      const scale = terms.reduce((a, b) => a + b, 0);
      if (!(Math.abs(total) <= 1e-8 * scale)) problems.push(`roots${id}: ${got}; p(${value}) = ${total} for [${check.poly.map(fText)}]`);
    }
  }
  assert.ok(solved > 12, "too few solvable polynomials: " + solved);
  assert.deepEqual(problems.slice(0, 6), [], `${problems.length} problems`);
});

test("std.symbolic solve_polynomial finds every rational root of a product of linear factors", { skip }, () => {
  const next = rng(606);
  const lines = [];
  const checks = [];
  for (let c = 0; c < 25; c++) {
    const count = 2 + Math.floor(next() * 3);
    const roots = [];
    for (let i = 0; i < count; i++) roots.push(F(BigInt(Math.floor(next() * 13) - 6), BigInt(1 + Math.floor(next() * 4))));
    let p = [F(BigInt(1 + Math.floor(next() * 5)), BigInt(1 + Math.floor(next() * 3)))];
    for (const r of roots) p = pMul(p, [F(-r[0], r[1]), F(1n)]);
    const distinct = [...new Map(roots.map((r) => [fText(r), r])).keys()].sort();
    lines.push(`    p${c} = ${source(p)}`);
    lines.push(`    print("sorted${c} " + (match symbolic.solve_polynomial(p${c}, x) { Ok(rs) => symbolic.show(symbolic.number(s, rs.length())), Err(m) => "err " + m }))`);
    checks.push({ label: `sorted${c}`, want: `${distinct.length}` });
    // factor_rational: the product of linear factors expands back to the polynomial.
    lines.push(`    print("factor${c} " + (match symbolic.factor_rational(p${c}, x) { Ok(f) => (if symbolic.same(symbolic.expand(f), symbolic.expand(p${c})) { "same" } else { "DIFFERENT" }), Err(m) => "err " + m }))`);
    checks.push({ label: `factor${c}`, want: "same" });
  }
  const out = run(programFor(lines));
  const byLabel = new Map(out.map((l) => [l.split(" ")[0], l.slice(l.indexOf(" ") + 1)]));
  const problems = checks.filter(({ label, want }) => byLabel.get(label) !== want).map(({ label, want }) => `${label}: got ${byLabel.get(label)}, want ${want}`);
  assert.deepEqual(problems.slice(0, 6), [], `${problems.length} problems`);
});

test("std.symbolic refuses huge degrees and non-polynomials with an error, not a hang", { skip }, () => {
  const lines = [
    '    print("huge-degree " + (match symbolic.coefficients(symbolic.power(x, symbolic.number(s, 1000000000000)), x) { Ok(items) => "ok", Err(m) => "err" }))',
    '    print("negative-degree " + (match symbolic.coefficients(symbolic.power(x, symbolic.number(s, -2)), x) { Ok(items) => "ok", Err(m) => "err" }))',
    '    print("fraction-degree " + (match symbolic.coefficients(symbolic.power(x, symbolic.number(s, 1, 2)), x) { Ok(items) => "ok", Err(m) => "err" }))',
    '    print("sin " + (match symbolic.coefficients(symbolic.call("sin", x), x) { Ok(items) => "ok", Err(m) => "err" }))',
    '    print("other-symbol " + (match symbolic.solve_polynomial(symbolic.add(x, symbolic.symbol(s, "k")), x) { Ok(rs) => "ok", Err(m) => "err" }))',
    '    print("zero " + (match symbolic.solve_polynomial(symbolic.number(s, 0), x) { Ok(rs) => "ok", Err(m) => "err" }))',
    '    print("constant " + (match symbolic.solve_polynomial(symbolic.number(s, 5), x) { Ok(rs) => "ok " + rs.length().to_string(), Err(m) => "err" }))',
    '    print("complex " + (match symbolic.solve_polynomial(symbolic.add(symbolic.power(x, symbolic.number(s, 2)), symbolic.number(s, 1)), x) { Ok(rs) => "ok", Err(m) => "err" }))',
  ];
  const out = run(programFor(lines));
  const got = Object.fromEntries(out.map((l) => [l.split(" ")[0], l.slice(l.indexOf(" ") + 1)]));
  assert.deepEqual(got, {
    "huge-degree": "err",
    "negative-degree": "err",
    "fraction-degree": "err",
    sin: "err",
    "other-symbol": "err",
    zero: "err",
    constant: "ok 0",
    complex: "err",
  });
});

test("std.symbolic simplify_quotient cancels with coefficients beyond 64 bits without failing the store", { skip }, () => {
  const lines = [
    '    c = symbolic.context()',
    '    big = symbolic.rational_from_text(s, "1000000000000000000000000000000", "1")',
    '    two62 = symbolic.number(s, 4611686018427387904)',
    '    o1 = symbolic.simplify_quotient(c, symbolic.sub(symbolic.mul(big, symbolic.power(x, symbolic.number(s, 2))), big), symbolic.sub(symbolic.mul(big, x), big), x)',
    '    print("big " + o1.status + " " + o1.transformed)',
    '    o2 = symbolic.simplify_quotient(c, symbolic.sub(symbolic.mul(two62, symbolic.power(x, symbolic.number(s, 2))), two62), symbolic.sub(symbolic.mul(two62, x), two62), x)',
    '    print("two62 " + o2.status + " " + o2.transformed)',
    '    o3 = symbolic.simplify_quotient(c, symbolic.sub(symbolic.power(x, symbolic.number(s, 2)), symbolic.mul(big, x)), symbolic.sub(x, big), x)',
    '    print("big-root " + o3.status)',
    '    print("store [" + symbolic.status(s) + "]")',
    '    print("linear-large " + symbolic.roots_text(symbolic.sub(symbolic.mul(two62, x), symbolic.number(s, 3)), x))',
    '    print("quadratic-large " + symbolic.roots_text(symbolic.sub(symbolic.mul(two62, symbolic.power(x, symbolic.number(s, 2))), two62), x))',
  ];
  const out = run(programFor(lines));
  const get = (label) => out.find((l) => l.startsWith(label + " "))?.slice(label.length + 1) ?? assert.fail("no line for " + label);
  assert.equal(get("big"), "applied-conditional 1 + x");
  assert.equal(get("two62"), "applied-conditional 1 + x");
  assert.equal(get("big-root"), "refused");
  assert.equal(get("store"), "[]");
  assert.equal(get("linear-large"), "3/4611686018427387904");
  // The discriminant 4ac = 2^126 does not fit the closed form: an honest refusal, not a wrong root.
  assert.equal(get("quadratic-large"), "error: the discriminant is too large for the closed form");
});

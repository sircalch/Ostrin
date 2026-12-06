// Differential fuzz of std.polynomial and std.rational (rational functions) against an exact JavaScript oracle built on
// BigInt fractions: add, subtract, multiply, divmod, gcd, derivative, evaluation, squarefree part, rational roots, and
// the rational-function operations with their domain requirements. Also malformed coefficient texts.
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

// ---- exact oracle: fractions [n, d] with d > 0 in lowest terms; polynomials are arrays of fractions, lowest degree first.
const gcdBig = (a, b) => {
  a = a < 0n ? -a : a;
  b = b < 0n ? -b : b;
  while (b !== 0n) [a, b] = [b, a % b];
  return a;
};
const F = (n, d = 1n) => {
  if (d < 0n) [n, d] = [-n, -d];
  const g = gcdBig(n, d) || 1n;
  return [n / g, d / g];
};
const fAdd = (a, b) => F(a[0] * b[1] + b[0] * a[1], a[1] * b[1]);
const fSub = (a, b) => F(a[0] * b[1] - b[0] * a[1], a[1] * b[1]);
const fMul = (a, b) => F(a[0] * b[0], a[1] * b[1]);
const fDiv = (a, b) => F(a[0] * b[1], a[1] * b[0]);
const fText = (a) => (a[1] === 1n ? `${a[0]}` : `${a[0]}/${a[1]}`);
const isZero = (a) => a[0] === 0n;
const trim = (p) => {
  const out = [...p];
  while (out.length && isZero(out[out.length - 1])) out.pop();
  return out;
};
const pAdd = (a, b) => trim(Array.from({ length: Math.max(a.length, b.length) }, (_, i) => fAdd(a[i] ?? F(0n), b[i] ?? F(0n))));
const pSub = (a, b) => trim(Array.from({ length: Math.max(a.length, b.length) }, (_, i) => fSub(a[i] ?? F(0n), b[i] ?? F(0n))));
const pMul = (a, b) => {
  if (!a.length || !b.length) return [];
  const out = Array.from({ length: a.length + b.length - 1 }, () => F(0n));
  a.forEach((x, i) => b.forEach((y, j) => (out[i + j] = fAdd(out[i + j], fMul(x, y)))));
  return trim(out);
};
const pDivmod = (a, b) => {
  let r = [...a];
  const q = Array.from({ length: Math.max(a.length - b.length + 1, 0) }, () => F(0n));
  const lead = b[b.length - 1];
  while (r.length >= b.length) {
    const k = r.length - b.length;
    const c = fDiv(r[r.length - 1], lead);
    q[k] = c;
    r = trim(pSub(r, pMul(Array.from({ length: k }, () => F(0n)).concat([c]), b)));
  }
  return { q: trim(q), r };
};
const monic = (p) => (p.length ? p.map((c) => fDiv(c, p[p.length - 1])) : p);
const pGcd = (a, b) => {
  while (b.length) [a, b] = [b, pDivmod(a, b).r];
  return monic(a);
};
const pDeriv = (p) => trim(p.slice(1).map((c, i) => fMul(c, F(BigInt(i + 1)))));
const pEval = (p, x) => p.reduceRight((acc, c) => fAdd(fMul(acc, x), c), F(0n));
const pText = (p) => p.map(fText).join(",");

function randomFraction(next, wide) {
  const pick = next();
  const small = () => BigInt(Math.floor(next() * 19) - 9);
  if (pick < 0.25) return F(0n);
  if (wide && pick > 0.85) {
    let digits = "";
    for (let i = 0; i < 25; i++) digits += Math.floor(next() * 10);
    return F(BigInt(digits) * (next() < 0.5 ? -1n : 1n), BigInt(1 + Math.floor(next() * 9)));
  }
  return F(small(), BigInt(1 + Math.floor(next() * 6)));
}

function randomPoly(next, maxDegree, wide = false) {
  const degree = Math.floor(next() * (maxDegree + 1));
  const p = [];
  for (let i = 0; i <= degree; i++) p.push(randomFraction(next, wide));
  return trim(p);
}

const lit = (p) => `polynomial.poly_from_texts([${p.map((c) => JSON.stringify(fText(c))).join(", ")}]).unwrap()`;

function run(program) {
  const dir = mkdtempSync(join(tmpdir(), "ostrin-poly-fuzz-"));
  try {
    const file = join(dir, "fuzz.ostrin");
    writeFileSync(file, program);
    const result = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 300_000, maxBuffer: 64 * 1024 * 1024 });
    assert.equal(result.error, undefined, String(result.error));
    assert.equal(result.status, 0, result.stderr + result.stdout.slice(0, 600));
    return result.stdout.split(/\r?\n/).filter(Boolean);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const preamble = `import std.polynomial
import std.rational

fn join(items: List<String>) -> String {
    mut out = ""
    for i in 0 until items.length() {
        if i > 0 {
            out = out + ","
        }
        out = out + items[i]
    }
    out
}

fn fold(r: Result<List<String>, String>) -> String {
    match r {
        Ok(v) => join(v),
        Err(m) => "err " + m,
    }
}
`;

function compare(lines, checks) {
  const byLabel = new Map(lines.map((l) => [l.split(" ")[0], l.slice(l.indexOf(" ") + 1)]));
  const problems = [];
  for (const { label, want } of checks) {
    const got = byLabel.get(label);
    if (got !== want) problems.push(`${label}: got ${got}, want ${want}`);
  }
  return problems;
}

for (const seed of [31, 777]) {
  test(`std.polynomial agrees with an exact oracle (seed ${seed})`, { skip }, () => {
    const next = rng(seed);
    const body = [];
    const checks = [];
    for (let c = 0; c < 45; c++) {
      const a = randomPoly(next, 5, c % 5 === 0);
      const b = randomPoly(next, 4, c % 7 === 0);
      const x = randomFraction(next, false);
      body.push(`    print("add${c} " + join(polynomial.poly_add(${lit(a)}, ${lit(b)}).unwrap().coeffs))`);
      checks.push({ label: `add${c}`, want: pText(pAdd(a, b)) });
      body.push(`    print("sub${c} " + join(polynomial.poly_sub(${lit(a)}, ${lit(b)}).unwrap().coeffs))`);
      checks.push({ label: `sub${c}`, want: pText(pSub(a, b)) });
      body.push(`    print("mul${c} " + join(polynomial.poly_mul(${lit(a)}, ${lit(b)}).unwrap().coeffs))`);
      checks.push({ label: `mul${c}`, want: pText(pMul(a, b)) });
      body.push(`    print("der${c} " + join(polynomial.poly_derivative(${lit(a)}).unwrap().coeffs))`);
      checks.push({ label: `der${c}`, want: pText(pDeriv(a)) });
      body.push(`    print("eval${c} " + polynomial.poly_eval(${lit(a)}, ${JSON.stringify(fText(x))}).unwrap())`);
      checks.push({ label: `eval${c}`, want: fText(pEval(a, x)) });
      if (b.length) {
        const d = pDivmod(a, b);
        body.push(`    print("quo${c} " + join(polynomial.poly_divmod(${lit(a)}, ${lit(b)}).unwrap().quotient.coeffs))`);
        checks.push({ label: `quo${c}`, want: pText(d.q) });
        body.push(`    print("rem${c} " + join(polynomial.poly_divmod(${lit(a)}, ${lit(b)}).unwrap().remainder.coeffs))`);
        checks.push({ label: `rem${c}`, want: pText(d.r) });
      }
      body.push(`    print("gcd${c} " + join(polynomial.poly_gcd(${lit(a)}, ${lit(b)}).unwrap().coeffs))`);
      checks.push({ label: `gcd${c}`, want: pText(pGcd(a, b)) });
    }
    const lines = run(preamble + "\nfn main() -> Void {\n" + body.join("\n") + "\n}\n");
    const problems = compare(lines, checks);
    assert.deepEqual(problems.slice(0, 6), [], `${problems.length} problems`);
  });
}

test("std.polynomial roots, squarefree part and content agree with the oracle", { skip }, () => {
  const next = rng(4242);
  const body = [];
  const checks = [];
  for (let c = 0; c < 30; c++) {
    // A product of linear factors with rational roots, times a factor with no rational root, with repeated roots.
    const roots = [];
    const count = 1 + Math.floor(next() * 3);
    for (let i = 0; i < count; i++) roots.push(F(BigInt(Math.floor(next() * 11) - 5), BigInt(1 + Math.floor(next() * 3))));
    if (next() < 0.4) roots.push(roots[0]);
    let p = [F(BigInt(1 + Math.floor(next() * 4)))];
    for (const r of roots) p = pMul(p, [fSub(F(0n), r), F(1n)]);
    if (next() < 0.5) p = pMul(p, [F(1n), F(0n), F(1n)]);
    const distinct = [...new Map(roots.map((r) => [fText(r), r])).values()].sort((u, v) => {
      const d = u[0] * v[1] - v[0] * u[1];
      return d < 0n ? -1 : d > 0n ? 1 : 0;
    });
    body.push(`    print("roots${c} " + fold(polynomial.poly_roots_rational(${lit(p)})))`);
    checks.push({ label: `roots${c}`, want: distinct.map(fText).join(",") });
    // Squarefree part: p / gcd(p, p'), as a primitive integer polynomial with a positive leading coefficient.
    const g = pGcd(p, pDeriv(p));
    let sf = pDivmod(p, g).q;
    const denominators = sf.reduce((acc, f) => (acc * f[1]) / gcdBig(acc, f[1]), 1n);
    let ints = sf.map((f) => f[0] * (denominators / f[1]));
    const content = ints.reduce((acc, v) => gcdBig(acc, v), 0n) || 1n;
    ints = ints.map((v) => v / content);
    if (ints[ints.length - 1] < 0n) ints = ints.map((v) => -v);
    body.push(`    print("sqf${c} " + join(polynomial.poly_squarefree(${lit(p)}).unwrap().coeffs))`);
    checks.push({ label: `sqf${c}`, want: ints.join(",") });
  }
  const lines = run(preamble + "\nfn main() -> Void {\n" + body.join("\n") + "\n}\n");
  const problems = compare(lines, checks);
  assert.deepEqual(problems.slice(0, 6), [], `${problems.length} problems`);
});

test("std.polynomial coefficient texts: canonical forms are accepted, everything else is an error", { skip }, () => {
  const cases = [
    ["2/4", "1/2"], ["+3", "3"], ["007", "7"], ["-0", "0"], ["0/5", "0"], ["6/-3", "-2"], ["-9223372036854775808", "-9223372036854775808"],
    ["1/0", "err"], ["x", "err"], ["", "err"], ["1/2/3", "err"], ["0.5", "err"], ["-", "err"], ["1/", "err"], ["/2", "err"], ["1 /2", "err"], ["1e3", "err"],
  ];
  const body = cases.map(([text], i) => `    print("t${i} " + (match polynomial.poly_from_texts([${JSON.stringify(text)}]) { Ok(p) => polynomial.poly_to_string(p), Err(m) => "err" }))`);
  const lines = run(preamble + "\nfn main() -> Void {\n" + body.join("\n") + "\n}\n");
  const mismatches = [];
  cases.forEach(([text, want], i) => {
    const got = lines[i]?.slice(lines[i].indexOf(" ") + 1);
    // A single coefficient prints as "[c]" and the zero polynomial as "0".
    const normalized = got === "err" ? "err" : got === "0" ? "0" : got?.replace(/^\[|\]$/g, "");
    if (normalized !== want) mismatches.push({ text, want, got });
  });
  assert.deepEqual(mismatches, []);
});

for (const seed of [8, 1234]) {
  test(`std.rational rational functions agree with the oracle and keep their domain (seed ${seed})`, { skip }, () => {
    const next = rng(seed);
    const body = [];
    const checks = [];
    const nonzero = () => {
      let p = randomPoly(next, 2);
      while (!p.length) p = randomPoly(next, 2);
      return p;
    };
    const listLit = (p) => "[" + p.map((c) => JSON.stringify(fText(c))).join(", ") + "]";
    const rf = (n, d) => `rational.rational_new(${listLit(n)}, ${listLit(d)}).unwrap()`;
    for (let c = 0; c < 14; c++) {
      const n1 = randomPoly(next, 2);
      const d1 = nonzero();
      const n2 = randomPoly(next, 2);
      const d2 = nonzero();
      // Lowest terms with a monic denominator.
      const reduce = (n, d) => {
        const g = pGcd(n, d);
        const nn = pDivmod(n, g).q;
        const dd = pDivmod(d, g).q;
        const lead = dd[dd.length - 1];
        return { n: nn.map((f) => fDiv(f, lead)), d: dd.map((f) => fDiv(f, lead)) };
      };
      const expectLines = (label, value) => {
        checks.push({ label: `${label}n`, want: pText(value.n) });
        checks.push({ label: `${label}d`, want: pText(value.d) });
      };
      const show = (label, expr) => {
        body.push(`    print("${label}n " + join(${expr}.numerator))`);
        body.push(`    print("${label}d " + join(${expr}.denominator))`);
      };
      const a = rf(n1, d1);
      const b = rf(n2, d2);
      show(`new${c}`, a);
      expectLines(`new${c}`, reduce(n1, d1));
      show(`add${c}`, `rational.rational_add(${a}, ${b}).unwrap()`);
      expectLines(`add${c}`, reduce(pAdd(pMul(n1, d2), pMul(n2, d1)), pMul(d1, d2)));
      show(`mul${c}`, `rational.rational_multiply(${a}, ${b}).unwrap()`);
      expectLines(`mul${c}`, reduce(pMul(n1, n2), pMul(d1, d2)));
      if (n2.length) {
        show(`div${c}`, `rational.rational_divide(${a}, ${b}).unwrap()`);
        expectLines(`div${c}`, reduce(pMul(n1, d2), pMul(d1, n2)));
      }
      // Evaluation of a sum at a point: exact where both original denominators are nonzero, an error where either
      // vanishes, even if reduction cancelled that factor.
      const x = randomFraction(next, false);
      const vanishes = isZero(pEval(d1, x)) || isZero(pEval(d2, x));
      body.push(`    print("eval${c} " + (match rational.rational_evaluate(rational.rational_add(${a}, ${b}).unwrap(), ${JSON.stringify(fText(x))}) { Ok(v) => v, Err(m) => "err" }))`);
      checks.push({
        label: `eval${c}`,
        want: vanishes ? "err" : fText(fAdd(fDiv(pEval(n1, x), pEval(d1, x)), fDiv(pEval(n2, x), pEval(d2, x)))),
      });
    }
    const lines = run(preamble + "\nfn main() -> Void {\n" + body.join("\n") + "\n}\n");
    const problems = compare(lines, checks);
    assert.deepEqual(problems.slice(0, 6), [], `${problems.length} problems`);
  });
}

test("std.polynomial and std.rational refuse zero divisors and bad points with an error, not an abort", { skip }, () => {
  const body = [
    'print("poly-divide-zero " + (match polynomial.poly_divmod(polynomial.poly_from_ints([1, 2]), polynomial.poly_from_ints([0])) { Ok(d) => "ok", Err(m) => "err" }))',
    'print("rational-zero-denominator " + (match rational.rational_new(["1"], []) { Ok(r) => "ok", Err(m) => "err" }))',
    'print("rational-zero-numerator " + (match rational.rational_new([], ["1"]) { Ok(r) => "ok", Err(m) => "err" }))',
    'print("rational-bad-point " + (match rational.rational_evaluate(rational.rational_new(["1"], ["1", "1"]).unwrap(), "x") { Ok(v) => "ok", Err(m) => "err" }))',
    'print("rational-pole " + (match rational.rational_evaluate(rational.rational_new(["1"], ["1", "1"]).unwrap(), "-1") { Ok(v) => "ok", Err(m) => "err" }))',
    'print("rational-divide-zero " + (match rational.rational_divide(rational.rational_new(["1"], ["1"]).unwrap(), rational.rational_new([], ["1"]).unwrap()) { Ok(r) => "ok", Err(m) => "err" }))',
    'print("squarefree-zero " + (match polynomial.poly_squarefree(polynomial.poly_from_ints([0])) { Ok(p) => "ok", Err(m) => "err" }))',
    'print("roots-zero " + (match polynomial.poly_roots_rational(polynomial.poly_from_ints([0])) { Ok(p) => "ok", Err(m) => "err" }))',
  ];
  const lines = run(preamble + "\nfn main() -> Void {\n    " + body.join("\n    ") + "\n}\n");
  const got = Object.fromEntries(lines.map((l) => l.split(" ")));
  assert.deepEqual(got, {
    "poly-divide-zero": "err",
    "rational-zero-denominator": "err",
    "rational-zero-numerator": "ok",
    "rational-bad-point": "err",
    "rational-pole": "err",
    "rational-divide-zero": "err",
    "squarefree-zero": "err",
    "roots-zero": "err",
  });
});

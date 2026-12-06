// Differential fuzz of std.bigint against JavaScript's BigInt: parse, to_string, add, sub, mul, divmod, gcd, compare,
// pow, to_int, to_float and the exact rational helpers, over fixed seeds, with the edge values that matter for
// base-10^9 limbs (0, +-1, 10^9 - 1, 10^9, 10^18, 2^63 and its neighbours, powers of ten, long runs of 9s).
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

const EDGES = [
  0n, 1n, -1n, 2n, 999999999n, 1000000000n, 1000000001n, 999999999999999999n, 1000000000000000000n,
  9223372036854775807n, 9223372036854775808n, -9223372036854775808n, -9223372036854775809n, 9223372036854775806n,
  10n ** 27n, 10n ** 27n - 1n, 10n ** 28n, 10n ** 45n, 10n ** 45n - 1n, 10n ** 100n + 7n,
];

function randomBig(next) {
  const pick = next();
  if (pick < 0.3) return EDGES[Math.floor(next() * EDGES.length)];
  const digits = 1 + Math.floor(next() * (pick < 0.8 ? 40 : 120));
  let text = "";
  for (let i = 0; i < digits; i++) text += pick > 0.9 && next() < 0.7 ? "9" : String(Math.floor(next() * 10));
  const value = BigInt(text);
  return next() < 0.5 ? -value : value;
}

function gcd(a, b) {
  a = a < 0n ? -a : a;
  b = b < 0n ? -b : b;
  while (b !== 0n) [a, b] = [b, a % b];
  return a;
}

const P = (x) => `bigint.parse("${x}").unwrap()`;

function buildProgram(seed, cases) {
  const next = rng(seed);
  const lines = [];
  const expected = [];
  let n = 0;
  const emit = (label, code, value) => {
    lines.push(`    print("${label} " + ${code})`);
    expected.push(`${label} ${value}`);
  };
  for (let c = 0; c < cases; c++) {
    const a = randomBig(next);
    const b = randomBig(next);
    const id = n++;
    emit(`add${id}`, `bigint.to_string(bigint.add(${P(a)}, ${P(b)}))`, a + b);
    emit(`sub${id}`, `bigint.to_string(bigint.sub(${P(a)}, ${P(b)}))`, a - b);
    emit(`mul${id}`, `bigint.to_string(bigint.mul(${P(a)}, ${P(b)}))`, a * b);
    emit(`cmp${id}`, `bigint.compare(${P(a)}, ${P(b)}).to_string()`, a < b ? -1 : a > b ? 1 : 0);
    emit(`gcd${id}`, `bigint.to_string(bigint.gcd(${P(a)}, ${P(b)}))`, gcd(a, b));
    if (b !== 0n) {
      emit(`quo${id}`, `bigint.to_string(bigint.divmod(${P(a)}, ${P(b)}).unwrap().quotient)`, a / b);
      emit(`rem${id}`, `bigint.to_string(bigint.divmod(${P(a)}, ${P(b)}).unwrap().remainder)`, a % b);
    }
    emit(`neg${id}`, `bigint.to_string(bigint.negate(${P(a)}))`, -a);
    const fits = a >= -(2n ** 63n) && a <= 2n ** 63n - 1n;
    emit(`int${id}`, `match bigint.to_int(${P(a)}) { Ok(v) => "ok " + v.to_string(), Err(m) => "err" }`, fits ? `ok ${a}` : "err");
    const e = Math.floor(next() * 6);
    emit(`pow${id}`, `match bigint.pow(${P(a)}, ${e}) { Ok(v) => bigint.to_string(v), Err(m) => m }`, a ** BigInt(e));
  }
  return { lines, expected };
}

function run(program) {
  const dir = mkdtempSync(join(tmpdir(), "ostrin-bigint-fuzz-"));
  try {
    const file = join(dir, "fuzz.ostrin");
    writeFileSync(file, program);
    const result = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 300_000, maxBuffer: 64 * 1024 * 1024 });
    assert.equal(result.error, undefined, String(result.error));
    assert.equal(result.status, 0, result.stderr + result.stdout.slice(0, 500));
    return result.stdout.split(/\r?\n/).filter(Boolean);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

for (const seed of [5, 2024]) {
  test(`bigint agrees with JavaScript BigInt (seed ${seed})`, { skip }, () => {
    const { lines, expected } = buildProgram(seed, 60);
    const out = run("import std.bigint\n\nfn main() -> Void {\n" + lines.join("\n") + "\n}\n");
    assert.equal(out.length, expected.length);
    const mismatches = [];
    for (let i = 0; i < expected.length; i++) if (out[i] !== expected[i]) mismatches.push({ got: out[i], want: expected[i] });
    assert.deepEqual(mismatches.slice(0, 5), [], `${mismatches.length} mismatches`);
  });
}

function reduceFraction(n, d) {
  const g = gcd(n, d);
  n /= g;
  d /= g;
  if (d < 0n) {
    n = -n;
    d = -d;
  }
  return d === 1n ? `${n}` : `${n}/${d}`;
}

function closeTo(got, want, relative) {
  if (want === 0) return got === 0;
  return Math.abs(got - want) <= relative * Math.abs(want);
}

for (const seed of [17, 909]) {
  test(`bigint rationals and floats agree with JavaScript (seed ${seed})`, { skip }, () => {
    const next = rng(seed);
    const lines = [];
    const checks = [];
    for (let c = 0; c < 50; c++) {
      const a = randomBig(next);
      let b = randomBig(next);
      if (b === 0n) b = 7n;
      const f = randomBig(next);
      let g = randomBig(next);
      if (g === 0n) g = 3n;
      const id = c;
      lines.push(`    print("make${id} " + bigint.rational_make("${a}", "${b}").unwrap())`);
      checks.push({ label: `make${id}`, want: reduceFraction(a, b) });
      const x = reduceFraction(a, b);
      const y = reduceFraction(f, g);
      const xn = BigInt(x.split("/")[0]);
      const xd = BigInt(x.split("/")[1] ?? "1");
      const yn = BigInt(y.split("/")[0]);
      const yd = BigInt(y.split("/")[1] ?? "1");
      lines.push(`    print("radd${id} " + bigint.rational_add("${x}", "${y}").unwrap())`);
      checks.push({ label: `radd${id}`, want: reduceFraction(xn * yd + yn * xd, xd * yd) });
      lines.push(`    print("rmul${id} " + bigint.rational_mul("${x}", "${y}").unwrap())`);
      checks.push({ label: `rmul${id}`, want: reduceFraction(xn * yn, xd * yd) });
      if (xn !== 0n) {
        lines.push(`    print("rrec${id} " + bigint.rational_reciprocal("${x}").unwrap())`);
        checks.push({ label: `rrec${id}`, want: reduceFraction(xd, xn) });
      }
      // The float of a ratio, including numerators and denominators far beyond the Float range.
      lines.push(`    print("rflt${id} " + bigint.rational_to_float("${x}").to_string())`);
      checks.push({ label: `rflt${id}`, float: Number(xn) / Number(xd), exact: [xn, xd] });
      lines.push(`    print("flt${id} " + bigint.to_float(bigint.parse("${a}").unwrap()).to_string())`);
      checks.push({ label: `flt${id}`, float: Number(a), exact: [a, 1n] });
    }
    // Ratios of huge coprime integers: (10^400 + 1) / 10^399 is about 10, not NaN (a reducible ratio would shrink first).
    for (const [n, d, want] of [[10n ** 400n + 1n, 10n ** 399n, 10], [-(10n ** 400n + 1n), 3n * 10n ** 399n, -10 / 3], [10n ** 399n + 1n, 10n ** 400n, 0.1], [7n * 10n ** 1000n + 1n, 10n ** 1000n, 7]]) {
      lines.push(`    print("huge${n.toString().length}-${d.toString().length} " + bigint.rational_to_float(bigint.rational_make("${n}", "${d}").unwrap()).to_string())`);
      checks.push({ label: `huge${n.toString().length}-${d.toString().length}`, float: want, near: 1e-12 });
    }
    const out = run("import std.bigint\n\nfn main() -> Void {\n" + lines.join("\n") + "\n}\n");
    const byLabel = new Map(out.map((l) => [l.split(" ")[0], l.slice(l.indexOf(" ") + 1)]));
    const problems = [];
    for (const check of checks) {
      const got = byLabel.get(check.label);
      if (check.want !== undefined) {
        if (got !== check.want) problems.push(`${check.label}: got ${got}, want ${check.want}`);
        continue;
      }
      const value = Number(got);
      const tolerance = check.near ?? 1e-14;
      const want = check.float;
      const finiteWant = Number.isFinite(want);
      const ok = finiteWant ? closeTo(value, want, tolerance) || (Number.isNaN(want) && Number.isNaN(value)) : value === want || (Number.isNaN(want) && !Number.isNaN(value));
      // A quotient of two out-of-range integers is NaN in JavaScript's Number(n) / Number(d); the exact answer is the reference.
      if (!ok && Number.isNaN(want) && check.exact) {
        const [n, d] = check.exact;
        const real = Number(n * 10n ** 20n / d) / 1e20;
        if (closeTo(value, real, 1e-12)) continue;
      }
      if (!ok) problems.push(`${check.label}: got ${got}, want about ${want}`);
    }
    assert.deepEqual(problems.slice(0, 6), [], `${problems.length} problems`);
  });
}

test("bigint parse accepts exactly an optional sign and decimal digits", { skip }, () => {
  const cases = [
    ["0", "0"], ["-0", "0"], ["+7", "7"], ["00012", "12"], ["-000", "0"], ["123456789012345678901234567890", "123456789012345678901234567890"],
    ["", "err"], ["-", "err"], ["+", "err"], ["1 2", "err"], [" 1", "err"], ["1 ", "err"], ["1e5", "err"], ["--1", "err"], ["+-1", "err"],
    ["0x10", "err"], ["1_000", "err"], ["1.5", "err"], ["٣", "err"], ["１２", "err"], ["12-3", "err"], ["1\n2", "err"],
  ];
  const lines = cases.map(([text], i) => `    print("p${i} " + (match bigint.parse(${JSON.stringify(text)}) { Ok(v) => bigint.to_string(v), Err(m) => "err" }))`);
  const out = run("import std.bigint\n\nfn main() -> Void {\n" + lines.join("\n") + "\n}\n");
  const mismatches = cases.map(([text, want], i) => ({ text, want, got: out[i]?.slice(out[i].indexOf(" ") + 1) })).filter((c) => c.got !== c.want);
  assert.deepEqual(mismatches, []);
});

test("bigint pow and factorial refuse results too large to ever finish", { skip }, () => {
  const lines = [
    'print("huge " + (match bigint.pow(bigint.from_int(2), 1000000000000) { Ok(v) => "ok", Err(m) => "err" }))',
    'print("huge-base " + (match bigint.pow(bigint.parse("1" + "0" + "0000000000000000000").unwrap(), 100000) { Ok(v) => "ok", Err(m) => "err" }))',
    'print("ten " + (match bigint.pow(bigint.from_int(10), 1000001) { Ok(v) => "ok", Err(m) => "err" }))',
    'print("one " + (match bigint.pow(bigint.from_int(1), 1000000000000) { Ok(v) => bigint.to_string(v), Err(m) => "err" }))',
    'print("minus-one " + (match bigint.pow(bigint.from_int(0 - 1), 1000000000001) { Ok(v) => bigint.to_string(v), Err(m) => "err" }))',
    'print("zero " + (match bigint.pow(bigint.zero(), 1000000000000) { Ok(v) => bigint.to_string(v), Err(m) => "err" }))',
    'print("small " + (match bigint.pow(bigint.from_int(2), 100) { Ok(v) => bigint.to_string(v), Err(m) => "err" }))',
    'print("fact-huge " + (match bigint.factorial(100000000) { Ok(v) => "ok", Err(m) => "err" }))',
    'print("fact " + (match bigint.factorial(25) { Ok(v) => bigint.to_string(v), Err(m) => "err" }))',
  ];
  const out = run("import std.bigint\n\nfn main() -> Void {\n    " + lines.join("\n    ") + "\n}\n");
  const get = (label) => out.find((l) => l.startsWith(label + " "))?.slice(label.length + 1);
  assert.equal(get("huge"), "err");
  assert.equal(get("huge-base"), "err");
  assert.equal(get("ten"), "err");
  assert.equal(get("one"), "1");
  assert.equal(get("minus-one"), "-1");
  assert.equal(get("zero"), "0");
  assert.equal(get("small"), String(2n ** 100n));
  assert.equal(get("fact-huge"), "err");
  assert.equal(get("fact"), "15511210043330985984000000");
});

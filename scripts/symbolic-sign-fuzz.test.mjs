// Soundness fuzz of the sign engine of std.symbolic. Random expressions over symbols with assumptions (x positive,
// y negative, z nonnegative, w nonpositive, q nonzero) are given to sign_of; whenever the engine claims a sign, the
// expression, evaluated in doubles at random points that satisfy the assumptions, must have that sign. "unknown" is
// always allowed (the engine is conservative), a claim that a point contradicts is a bug. Also checks that the rules
// that depend on signs (sqrt_of_square, expand_log_product, simplify_self_quotient) never claim "applied" against the
// numbers, and that assume_interval refuses NaN bounds. Fixed seeds; skipped when the release compiler is not built.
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
  const dir = mkdtempSync(join(tmpdir(), "ostrin-symbolic-sign-"));
  try {
    const file = join(dir, "sign.ostrin");
    writeFileSync(file, program);
    const result = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 300_000, maxBuffer: 64 * 1024 * 1024 });
    assert.equal(result.error, undefined, String(result.error));
    assert.equal(result.status, 0, result.stderr + result.stdout.slice(0, 600));
    return result.stdout.split(/\r?\n/).filter(Boolean);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const SYMBOLS = ["x", "y", "z", "w", "q"];

function randomPoint(next) {
  const between = (a, b) => a + next() * (b - a);
  return {
    x: between(0.1, 3),
    y: -between(0.1, 3),
    z: next() < 0.2 ? 0 : between(0, 3),
    w: next() < 0.2 ? 0 : -between(0, 3),
    q: (next() < 0.5 ? -1 : 1) * between(0.1, 3),
  };
}

function build(next, depth) {
  if (depth === 0 || next() < 0.25) {
    if (next() < 0.8) {
      const name = SYMBOLS[Math.floor(next() * SYMBOLS.length)];
      return { src: name, f: (p) => p[name] };
    }
    const n = Math.floor(next() * 7) - 3;
    return { src: `symbolic.number(s, ${n})`, f: () => n };
  }
  const kind = Math.floor(next() * 7);
  const a = build(next, depth - 1);
  const b = build(next, depth - 1);
  switch (kind) {
    case 0: return { src: `symbolic.add(${a.src}, ${b.src})`, f: (p) => a.f(p) + b.f(p) };
    case 1: return { src: `symbolic.sub(${a.src}, ${b.src})`, f: (p) => a.f(p) - b.f(p) };
    case 2:
    case 3: return { src: `symbolic.mul(${a.src}, ${b.src})`, f: (p) => a.f(p) * b.f(p) };
    case 4: { const k = Math.floor(next() * 4); return { src: `symbolic.power(${a.src}, symbolic.number(s, ${k}))`, f: (p) => a.f(p) ** k }; }
    case 5: return { src: `symbolic.call("exp", ${a.src})`, f: (p) => Math.exp(a.f(p)) };
    default: return { src: `symbolic.neg(${a.src})`, f: (p) => -a.f(p) };
  }
}

const header = `import std.symbolic

fn main() -> Void {
    s = symbolic.store()
    x = symbolic.symbol(s, "x")
    y = symbolic.symbol(s, "y")
    z = symbolic.symbol(s, "z")
    w = symbolic.symbol(s, "w")
    q = symbolic.symbol(s, "q")
    c0 = symbolic.context()
    c1 = symbolic.assume(c0, "x", "positive").unwrap()
    c2 = symbolic.assume(c1, "y", "negative").unwrap()
    c3 = symbolic.assume(c2, "z", "nonnegative").unwrap()
    c4 = symbolic.assume(c3, "w", "nonpositive").unwrap()
    c = symbolic.assume(c4, "q", "nonzero").unwrap()
`;

const holdsFor = {
  positive: (v) => v > 0,
  negative: (v) => v < 0,
  nonnegative: (v) => v >= 0,
  nonpositive: (v) => v <= 0,
  nonzero: (v) => v !== 0,
  // A zero claim is exact in the engine, but the doubles of (z + x) - z - x round to 1e-16.
  zero: (v) => Math.abs(v) <= 1e-9,
};

for (const seed of [404, 1999]) {
  test(`std.symbolic sign_of never claims a sign that the numbers contradict (seed ${seed})`, { skip }, () => {
    const next = rng(seed);
    const lines = [];
    const trees = [];
    for (let i = 0; i < 150; i++) {
      const tree = build(next, 3);
      trees.push(tree);
      lines.push(`    print("sign${i} " + symbolic.sign_of(c, ${tree.src}))`);
    }
    const out = run(header + lines.join("\n") + "\n}\n");
    const claims = new Map(out.map((l) => [l.split(" ")[0], l.split(" ")[1]]));
    const problems = [];
    let decided = 0;
    for (let i = 0; i < trees.length; i++) {
      const claim = claims.get(`sign${i}`);
      if (claim === "unknown" || claim === undefined) continue;
      decided++;
      const test = holdsFor[claim];
      if (!test) {
        problems.push(`sign${i}: unexpected claim ${claim}`);
        continue;
      }
      const pointRng = rng(seed * 31 + i);
      for (let k = 0; k < 8; k++) {
        const p = randomPoint(pointRng);
        const value = trees[i].f(p);
        if (!Number.isFinite(value)) continue;
        if (!test(value)) {
          problems.push(`sign${i} = ${claim} but the value is ${value} at ${JSON.stringify(p)} for ${trees[i].src}`);
          break;
        }
      }
    }
    assert.ok(decided > 40, "too few decided signs: " + decided);
    assert.deepEqual(problems.slice(0, 4), [], `${problems.length} problems`);
  });
}

test("std.symbolic sign-dependent rules and intervals", { skip }, () => {
  const lines = [
    '    print("sqrt-pos " + symbolic.sqrt_of_square(c, x).status + " " + symbolic.sqrt_of_square(c, x).transformed)',
    '    print("sqrt-neg " + symbolic.sqrt_of_square(c, y).status + " " + symbolic.sqrt_of_square(c, y).transformed)',
    '    print("sqrt-real " + symbolic.sqrt_of_square(c0, x).status + " " + symbolic.sqrt_of_square(c0, x).transformed)',
    '    print("log-both " + symbolic.expand_log_product(c, x, symbolic.add(x, symbolic.number(s, 1))).status)',
    '    print("log-negative " + symbolic.expand_log_product(c, x, y).status)',
    '    print("self-nonzero " + symbolic.simplify_self_quotient(c, q).status)',
    '    print("self-unknown " + symbolic.simplify_self_quotient(c, z).status)',
    '    print("interval-nan " + (match symbolic.assume_interval(c0, "t", 0.0 / 0.0, true, 1.0, true) { Ok(n) => "ok", Err(m) => "err" }))',
    '    print("interval-nan-upper " + (match symbolic.assume_interval(c0, "t", 0.0, true, 0.0 / 0.0, true) { Ok(n) => "ok", Err(m) => "err" }))',
    '    print("interval-ok " + (match symbolic.assume_interval(c0, "t", 1.0, true, 2.0, true) { Ok(n) => symbolic.holds(n, "t", "positive"), Err(m) => "err" }))',
    '    print("interval-empty " + (match symbolic.assume_interval(c0, "t", 2.0, true, 1.0, true) { Ok(n) => "ok", Err(m) => "err" }))',
    '    print("contradiction " + (match symbolic.assume(c, "x", "negative") { Ok(n) => "ok", Err(m) => "err" }))',
  ];
  const out = run(header + lines.join("\n") + "\n}\n");
  const get = (label) => out.find((l) => l.startsWith(label + " "))?.slice(label.length + 1) ?? assert.fail("no line for " + label);
  assert.equal(get("sqrt-pos"), "applied x");
  assert.equal(get("sqrt-neg"), "applied -y");
  assert.equal(get("sqrt-real"), "applied abs(x)");
  assert.equal(get("log-both"), "applied");
  assert.equal(get("log-negative"), "refused");
  assert.equal(get("self-nonzero"), "applied");
  assert.equal(get("self-unknown"), "applied-conditional");
  assert.equal(get("interval-nan"), "err");
  assert.equal(get("interval-nan-upper"), "err");
  assert.equal(get("interval-ok"), "true");
  assert.equal(get("interval-empty"), "err");
  assert.equal(get("contradiction"), "err");
});

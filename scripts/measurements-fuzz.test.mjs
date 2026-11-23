// Differential fuzz of std.measurements against an exact source-contribution oracle: random expressions over
// measurements that share and do not share source identities (add, sub, mul, div, scale, sum, mean), compared on value
// and standard uncertainty with sqrt(sum of squared per-source contributions), where a repeated source id contributes
// once with the accumulated coefficient (so x - x has uncertainty 0). Also the extreme scales that used to be wrong:
// contributions near 1e-200 underflowed to an uncertainty of exactly 0, and a / b with b near 1e-200 or 1e200 had an
// infinite or zero partial because b * b underflows or overflows. A variance that overflows is still refused: that
// contract is pinned by examples/measurement_quantity_direct_shape.ostrin.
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
  const dir = mkdtempSync(join(tmpdir(), "ostrin-measurements-"));
  try {
    const file = join(dir, "measurements.ostrin");
    writeFileSync(file, program);
    const result = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 300_000, maxBuffer: 64 * 1024 * 1024 });
    assert.equal(result.error, undefined, String(result.error));
    assert.equal(result.status, 0, result.stderr + result.stdout.slice(0, 600));
    return result.stdout.split(/\r?\n/).filter(Boolean);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

// A JavaScript number as an Ostrin Float literal (2 would be an Int).
const fl = (x) => (Number.isInteger(x) ? x.toFixed(1) : String(x));

const SIGMAS = { a: 0.1, b: 0.25, c: 0.05, d: 0.4 };

// A measurement in the oracle: a value and a contribution per source id.
const leaf = (value, id) => ({ v: value, c: new Map([[id, SIGMAS[id]]]) });
const exactValue = (value) => ({ v: value, c: new Map() });
function combine(left, lf, right, rf) {
  const c = new Map();
  for (const [id, x] of left.c) c.set(id, lf * x);
  for (const [id, x] of right.c) c.set(id, (c.get(id) ?? 0) + rf * x);
  return c;
}
const ops = {
  add: (a, b) => ({ v: a.v + b.v, c: combine(a, 1, b, 1) }),
  sub: (a, b) => ({ v: a.v - b.v, c: combine(a, 1, b, -1) }),
  mul: (a, b) => ({ v: a.v * b.v, c: combine(a, b.v, b, a.v) }),
  div: (a, b) => ({ v: a.v / b.v, c: combine(a, 1 / b.v, b, -a.v / (b.v * b.v)) }),
};
const sigma = (m) => Math.sqrt([...m.c.values()].reduce((acc, x) => acc + x * x, 0));

function build(next, depth) {
  if (depth === 0 || next() < 0.25) {
    const id = Object.keys(SIGMAS)[Math.floor(next() * 4)];
    const value = Math.round((next() * 8 - 4) * 100) / 100;
    if (next() < 0.1) return { src: `measurements.exact(${fl(value)})`, m: exactValue(value) };
    return { src: `measurements.from_source(${fl(value)}, ${fl(SIGMAS[id])}, "${id}", "${id}").unwrap()`, m: leaf(value, id) };
  }
  const kind = Math.floor(next() * 5);
  const a = build(next, depth - 1);
  if (kind === 4) {
    const k = Math.round((next() * 6 - 3) * 100) / 100;
    return { src: `measurements.scale(${a.src}, ${fl(k)})`, m: { v: a.m.v * k, c: new Map([...a.m.c].map(([id, x]) => [id, x * k])) } };
  }
  const b = build(next, depth - 1);
  const names = ["add", "sub", "mul", "div"];
  if (kind === 3) {
    // The divisor stays far from zero: b + 10.
    const shifted = { src: `measurements.add(${b.src}, measurements.exact(10.0)).unwrap()`, m: ops.add(b.m, exactValue(10)) };
    if (Math.abs(shifted.m.v) < 5) return a;
    return { src: `measurements.div(${a.src}, ${shifted.src}).unwrap()`, m: ops.div(a.m, shifted.m) };
  }
  return { src: `measurements.${names[kind]}(${a.src}, ${b.src}).unwrap()`, m: ops[names[kind]](a.m, b.m) };
}

const near = (got, want, tolerance) => Math.abs(got - want) <= tolerance * (1 + Math.abs(want));

const preamble = `import std.measurements

fn report(label: String, m: Measurement<Float>) -> Void {
    match measurements.uncertainty(m) {
        Ok(u) => print(label + " " + measurements.value(m).to_string() + " " + u.to_string()),
        Err(message) => print(label + " err " + message),
    }
}
`;

for (const seed of [21, 808, 4096]) {
  test(`std.measurements propagation agrees with the source oracle (seed ${seed})`, { skip }, () => {
    const next = rng(seed);
    const body = [];
    const expected = [];
    for (let i = 0; i < 60; i++) {
      const tree = build(next, 3);
      if (!Number.isFinite(tree.m.v) || Math.abs(tree.m.v) > 1e6) continue;
      body.push(`    report("m${i}", ${tree.src})`);
      expected.push({ label: `m${i}`, v: tree.m.v, u: sigma(tree.m), src: tree.src });
    }
    // Series: sum and mean keep the correlation of repeated sources.
    for (let i = 0; i < 12; i++) {
      const items = Array.from({ length: 2 + Math.floor(next() * 4) }, () => build(next, 1));
      const total = items.reduce((acc, it) => ops.add(acc, it.m), exactValue(0));
      const list = `[${items.map((it) => it.src).join(", ")}]`;
      body.push(`    report("sum${i}", measurements.sum(${list}).unwrap())`);
      expected.push({ label: `sum${i}`, v: total.v, u: sigma(total), src: list });
      const mean = { v: total.v / items.length, c: new Map([...total.c].map(([id, x]) => [id, x / items.length])) };
      body.push(`    report("mean${i}", measurements.mean(${list}).unwrap())`);
      expected.push({ label: `mean${i}`, v: mean.v, u: sigma(mean), src: list });
    }
    const out = run(preamble + "\nfn main() -> Void {\n" + body.join("\n") + "\n}\n");
    const byLabel = new Map(out.map((l) => [l.split(" ")[0], l.split(" ").slice(1)]));
    const problems = [];
    for (const { label, v, u, src } of expected) {
      const got = byLabel.get(label);
      if (!got || got[0] === "err") {
        problems.push(`${label}: ${got?.join(" ")} for ${src}`);
        continue;
      }
      if (!near(Number(got[0]), v, 1e-9) || !near(Number(got[1]), u, 1e-9)) problems.push(`${label}: got ${got.join(" ")}, want ${v} ${u} for ${src}`);
    }
    assert.ok(expected.length > 30, "too few expressions: " + expected.length);
    assert.deepEqual(problems.slice(0, 4), [], `${problems.length} problems`);
  });
}

test("std.measurements correlated cancellation is exact and unknown stays unknown", { skip }, () => {
  const body = [
    '    x = measurements.from_source(3.0, 0.5, "k", "K").unwrap()',
    '    report("self-difference", measurements.sub(x, x).unwrap())',
    '    report("self-ratio", measurements.div(x, x).unwrap())',
    '    y = measurements.from_source(5.0, 0.5, "k", "K").unwrap()',
    '    report("same-source-difference", measurements.sub(y, x).unwrap())',
    '    z = measurements.from_source(5.0, 0.7, "k", "K").unwrap()',
    '    print("source-reused-with-other-sigma " + (match measurements.sub(z, x) { Ok(m) => "ok", Err(e) => "err " + e }))',
    '    u = measurements.unknown(1.0, "not measured")',
    '    report("unknown-sum", measurements.add(x, u).unwrap())',
    '    print("divide-zero " + (match measurements.div(x, measurements.exact(0.0)) { Ok(m) => "ok", Err(e) => "err " + e }))',
  ];
  const out = run(preamble + "\nfn main() -> Void {\n" + body.join("\n") + "\n}\n");
  const get = (label) => out.find((l) => l.startsWith(label + " "))?.slice(label.length + 1) ?? assert.fail("no line for " + label);
  assert.equal(get("self-difference"), "0 0");
  assert.equal(get("self-ratio"), "1 0");
  assert.equal(get("same-source-difference"), "2 0");
  assert.match(get("unknown-sum"), /^err /);
  assert.match(get("source-reused-with-other-sigma"), /^err /);
  assert.match(get("divide-zero"), /^err /);
});

test("std.measurements stays accurate for tiny contributions and refuses a variance that overflows", { skip }, () => {
  const body = [
    '    big = measurements.standard(1.0, 1.0e200, "a").unwrap()',
    '    report("big", big)',
    '    report("small", measurements.standard(1.0, 1.0e-200, "a").unwrap())',
    '    report("big-sum", measurements.add(big, measurements.standard(1.0, 1.0e200, "b").unwrap()).unwrap())',
    '    report("small-sum", measurements.add(measurements.standard(1.0, 1.0e-200, "a").unwrap(), measurements.standard(1.0, 1.0e-200, "b").unwrap()).unwrap())',
    '    report("div-small", measurements.div(measurements.standard(1.0e-200, 1.0e-200, "a").unwrap(), measurements.standard(1.0e-200, 1.0e-200, "b").unwrap()).unwrap())',
    '    report("div-large", measurements.div(measurements.standard(1.0e200, 1.0e200, "a").unwrap(), measurements.standard(1.0e200, 1.0e200, "b").unwrap()).unwrap())',
    '    report("div-normal", measurements.div(measurements.standard(3.0, 0.3, "a").unwrap(), measurements.standard(4.0, 0.4, "b").unwrap()).unwrap())',
    '    report("scale-large", measurements.scale(measurements.standard(3.0, 1.0e100, "a").unwrap(), 1.0e150))',
    '    report("mixed", measurements.add(measurements.standard(1.0, 1.0e150, "a").unwrap(), measurements.standard(1.0, 1.0e-150, "b").unwrap()).unwrap())',
    '    report("zero", measurements.standard(1.0, 0.0, "a").unwrap())',
    '    print("quantity-large " + (match measurements.quantity_uncertainty(measurements.from_quantity_source(1.0 m, 1.0e200 m, "a", "a").unwrap()) { Ok(u) => "accepted " + u.value.to_string(), Err(e) => "err " + e }))',
    '    print("quantity-small " + measurements.quantity_uncertainty(measurements.from_quantity_source(1.0 m, 1.0e-200 m, "a", "a").unwrap()).unwrap().value.to_string())',
    '    print("quantity-normal " + measurements.quantity_uncertainty(measurements.from_quantity_source(10.0 m, 10.0 cm, "a", "a").unwrap()).unwrap().value.to_string())',
  ];
  const out = run(preamble + "\nfn main() -> Void {\n" + body.join("\n") + "\n}\n");
  const line = (label) => out.find((l) => l.startsWith(label + " "))?.split(" ").slice(1) ?? assert.fail("no line for " + label);
  const sigmaOf = (label) => Number(line(label)[1]);
  const close = (got, want) => assert.ok(Math.abs(got - want) <= 1e-12 * Math.abs(want), `${got} vs ${want}`);
  // The documented contract: a variance beyond the Float range is an error, not a clipped number.
  for (const label of ["big", "big-sum", "scale-large"]) assert.match(line(label).join(" "), /overflowed/, label);
  close(sigmaOf("small"), 1e-200);
  close(sigmaOf("small-sum"), Math.SQRT2 * 1e-200);
  close(sigmaOf("div-small"), Math.SQRT2);
  close(sigmaOf("div-large"), Math.SQRT2);
  // 3/4 with sigma 0.3 and 0.4: the relative terms are 0.1 and 0.1, so sigma = 0.75 * sqrt(0.02).
  close(sigmaOf("div-normal"), 0.75 * Math.sqrt(0.02));
  close(sigmaOf("mixed"), 1e150);
  assert.equal(sigmaOf("zero"), 0);
  assert.equal(line("quantity-large").join(" "), "err measurement uncertainty overflowed");
  close(Number(line("quantity-small")[0]), 1e-200);
  close(Number(line("quantity-normal")[0]), 0.1);
});

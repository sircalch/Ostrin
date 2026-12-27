// std.math and std.solve (through std.polynomial) on inputs that used to hang, stop or answer wrongly:
//   - pow_int looped once per unit of the exponent (pow_int(1, 10^12) ran for hours) and returned 1 for every
//     negative exponent;
//   - gcd(Int::MIN, 6) stopped with "abs of the smallest Int" although its answer, 2, is an Int;
//   - min and max gave different answers for min(NaN, 1.0) and min(1.0, NaN);
//   - solve_rational_roots([Int::MIN, 1]) returned Ok([]) for x - 2^63, which has a root, because abs(Int::MIN)
//     wraps to a negative number and slipped past the size limit.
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

const program = `import std.math
import std.solve

fn say(label: String, v: Int) -> Void {
    print(label + " " + v.to_string())
}

fn sayf(label: String, v: Float) -> Void {
    print(label + " " + v.to_string())
}

fn roots(label: String, r: Result<List<String>, String>) -> Void {
    match r {
        Ok(v) => print(label + " ok " + v.length().to_string()),
        Err(m) => print(label + " err " + m),
    }
}

fn main() -> Void {
    big = 9223372036854775807
    low = 0 - big - 1
    nan = 0.0 / 0.0
    say("gcd", math.gcd(12, 18))
    say("gcd-negative", math.gcd(0 - 12, 18))
    say("gcd-zero-left", math.gcd(0, 5))
    say("gcd-zero-zero", math.gcd(0, 0))
    say("gcd-min", math.gcd(low, 6))
    say("gcd-min-reversed", math.gcd(6, low))
    say("gcd-min-minus-one", math.gcd(low, 0 - 1))
    say("gcd-min-power", math.gcd(low, 4096))
    say("gcd-big", math.gcd(big, big - 1))
    say("lcm", math.lcm(4, 6))
    say("lcm-zero", math.lcm(0, 3))
    say("lcm-negative", math.lcm(0 - 4, 6))

    say("pow", math.pow_int(3, 4))
    say("pow-zero-exponent", math.pow_int(7, 0))
    say("pow-negative-base", math.pow_int(0 - 2, 3))
    say("pow-62", math.pow_int(2, 62))
    say("pow-huge-one", math.pow_int(1, 1000000000000))
    say("pow-huge-zero", math.pow_int(0, 1000000000000))
    say("pow-huge-minus-one", math.pow_int(0 - 1, 1000000000001))
    say("pow-negative-exponent", math.pow_int(2, 0 - 3))
    say("pow-negative-one", math.pow_int(1, 0 - 5))
    say("pow-negative-minus-one-odd", math.pow_int(0 - 1, 0 - 3))
    say("pow-negative-minus-one-even", math.pow_int(0 - 1, 0 - 2))

    say("min-int", math.min(2, 3))
    say("max-int", math.max(2, 3))
    sayf("min-nan-first", math.min(nan, 1.0))
    sayf("min-nan-second", math.min(1.0, nan))
    sayf("max-nan-first", math.max(nan, 1.0))
    sayf("max-nan-second", math.max(1.0, nan))
    sayf("min-float", math.min(1.5, 2.5))
    sayf("max-float", math.max(1.5, 2.5))
    sayf("clamp", math.clamp(5.0, 0.0, 1.0))

    roots("roots-min", solve.solve_rational_roots([low, 1]))
    roots("roots-max", solve.solve_rational_roots([0 - big, 1]))
    roots("roots-ok", solve.solve_rational_roots([0 - 6, 11, 0 - 6, 1]))
}
`;

test("std.math and std.solve handle huge exponents, Int::MIN, NaN and oversized roots", { skip }, () => {
  const dir = mkdtempSync(join(tmpdir(), "ostrin-math-"));
  try {
    const file = join(dir, "extremes.ostrin");
    writeFileSync(file, program);
    // The old pow_int never returned for an exponent of 10^12, so the timeout is part of the assertion.
    const run = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 60_000 });
    assert.equal(run.error, undefined, "the program did not finish in time: " + run.error);
    assert.equal(run.status, 0, run.stderr + run.stdout);
    const line = new Map(
      run.stdout.split(/\r?\n/).filter(Boolean).map((l) => [l.split(" ")[0], l.slice(l.indexOf(" ") + 1)]),
    );
    const get = (label) => (line.has(label) ? line.get(label) : assert.fail("no line for " + label));
    const expectInt = (label, expected) => assert.equal(get(label), String(expected), label);

    expectInt("gcd", 6);
    expectInt("gcd-negative", 6);
    expectInt("gcd-zero-left", 5);
    expectInt("gcd-zero-zero", 0);
    expectInt("gcd-min", 2);
    expectInt("gcd-min-reversed", 2);
    expectInt("gcd-min-minus-one", 1);
    expectInt("gcd-min-power", 4096);
    expectInt("gcd-big", 1);
    expectInt("lcm", 12);
    expectInt("lcm-zero", 0);
    expectInt("lcm-negative", 12);

    expectInt("pow", 81);
    expectInt("pow-zero-exponent", 1);
    expectInt("pow-negative-base", -8);
    expectInt("pow-62", 2n ** 62n);
    expectInt("pow-huge-one", 1);
    expectInt("pow-huge-zero", 0);
    expectInt("pow-huge-minus-one", -1);
    expectInt("pow-negative-exponent", 0);
    expectInt("pow-negative-one", 1);
    expectInt("pow-negative-minus-one-odd", -1);
    expectInt("pow-negative-minus-one-even", 1);

    expectInt("min-int", 2);
    expectInt("max-int", 3);
    for (const label of ["min-nan-first", "min-nan-second", "max-nan-first", "max-nan-second"]) assert.equal(get(label), "NaN", label);
    assert.equal(get("min-float"), "1.5");
    assert.equal(get("max-float"), "2.5");
    assert.equal(get("clamp"), "1");

    assert.match(get("roots-min"), /^err constant or leading coefficient too large/, get("roots-min"));
    assert.match(get("roots-max"), /^err constant or leading coefficient too large/, get("roots-max"));
    assert.equal(get("roots-ok"), "ok 3");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("math.pow_int stops on a result that does not fit in Int", { skip }, () => {
  const dir = mkdtempSync(join(tmpdir(), "ostrin-math-"));
  try {
    const file = join(dir, "overflow.ostrin");
    writeFileSync(file, "import std.math\n\nfn main() -> Void {\n    print(math.pow_int(10, 30))\n}\n");
    const run = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 60_000 });
    assert.notEqual(run.status, 0, run.stdout);
    assert.match(run.stderr, /integer overflow/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

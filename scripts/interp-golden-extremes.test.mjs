// std.numeric golden_min, interp and spline on inputs that used to hang, crash or return a wrong number:
//   - golden_min looped forever for tol = 0 or a tol below the spacing of the interval, returned the midpoint of a
//     reversed interval unsearched, searched nothing for a NaN tol, and returned an end of the interval when f was NaN;
//   - interp and spline stopped with an index error for one point or for xs and ys of different lengths, and
//     interp overflowed for xs near +-1e308 or ys near +-1e308;
//   - spline overflowed (NaN) for spacings near 1e-200 and returned a wrong value for spacings near 1e200.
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

fn quad(x: Float) -> Float { (x - 0.3) * (x - 0.3) }
fn nanf(x: Float) -> Float { 0.0 / 0.0 }
fn nan_left(x: Float) -> Float { if x < 0.5 { 0.0 / 0.0 } else { (x - 0.7) * (x - 0.7) } }
fn shifted(x: Float) -> Float { (x - 1000000.25) * (x - 1000000.25) }

fn say(label: String, v: Float) -> Void {
    print(label + " " + v.to_string())
}

fn cubic_at(scale: Float, ys_scale: Float) -> Float {
    xs = array([0.0, scale, 2.0 * scale, 3.0 * scale])
    ys = array([0.0, ys_scale, 8.0 * ys_scale, 27.0 * ys_scale])
    numeric.spline(xs, ys).at(1.5 * scale) / ys_scale
}

fn main() -> Void {
    nan = 0.0 / 0.0
    say("golden", numeric.golden_min(quad, 0.0, 1.0))
    say("golden-reversed", numeric.golden_min(quad, 1.0, 0.0))
    say("golden-tol0", numeric.golden_min(quad, 0.0, 1.0, 0.0))
    say("golden-below-resolution", numeric.golden_min(shifted, 999999.0, 1000001.0, 1.0e-14))
    say("golden-tol-nan", numeric.golden_min(quad, 0.0, 1.0, nan))
    say("golden-nan-function", numeric.golden_min(nanf, 0.0, 1.0))
    say("golden-nan-inside", numeric.golden_min(nan_left, 0.0, 1.0))
    say("golden-nan-endpoint", numeric.golden_min(quad, 0.0, nan))
    say("golden-infinite-span", numeric.golden_min(quad, -1.0e308, 1.0e308))
    say("golden-point", numeric.golden_min(quad, 0.4, 0.4))

    xs = array([0.0, 1.0, 2.0])
    ys = array([0.0, 10.0, 20.0])
    say("interp", numeric.interp(xs, ys, 1.5))
    say("interp-one-point", numeric.interp(array([1.0]), array([5.0]), 1.0))
    say("interp-mismatch", numeric.interp(xs, array([0.0, 10.0]), 1.5))
    say("interp-wide-xs", numeric.interp(array([-1.0e308, 1.0e308]), array([0.0, 4.0]), 0.5e308))
    say("interp-wide-ys", numeric.interp(array([0.0, 1.0]), array([-1.0e308, 1.0e308]), 0.5))
    say("interp-tiny-xs", numeric.interp(array([0.0, 2.0e-200]), array([0.0, 4.0]), 1.0e-200))

    say("spline", cubic_at(1.0, 1.0))
    say("spline-one-point", numeric.spline(array([1.0]), array([5.0])).at(1.0))
    say("spline-mismatch", numeric.spline(xs, array([0.0, 1.0])).at(0.5))
    say("spline-two-points", numeric.spline(array([0.0, 1.0]), array([0.0, 2.0])).at(0.25))
    say("spline-tiny-xs", cubic_at(1.0e-200, 1.0))
    say("spline-huge-xs", cubic_at(1.0e200, 1.0))
    say("spline-huge-ys", cubic_at(1.0, 1.0e300))
    say("spline-tiny-ys", cubic_at(1.0, 1.0e-300))
    say("spline-tiny-xs-tiny-ys", cubic_at(1.0e-150, 1.0e-150))
}
`;

test("golden_min, interp and spline refuse bad input and survive extreme scales", { skip }, () => {
  const dir = mkdtempSync(join(tmpdir(), "ostrin-interp-"));
  try {
    const file = join(dir, "extremes.ostrin");
    writeFileSync(file, program);
    // The old golden_min never returned for a zero tolerance, so the timeout is part of the assertion.
    const run = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 60_000 });
    assert.equal(run.error, undefined, "the program did not finish in time: " + run.error);
    assert.equal(run.status, 0, run.stderr + run.stdout);
    const value = new Map(
      run.stdout.split(/\r?\n/).filter(Boolean).map((l) => {
        const [label, text] = l.split(" ");
        return [label, Number(text)];
      }),
    );
    const get = (label) => (value.has(label) ? value.get(label) : assert.fail("no line for " + label));
    const near = (label, expected, tolerance) => assert.ok(Math.abs(get(label) - expected) <= tolerance, label + " = " + get(label));

    near("golden", 0.3, 1e-9);
    near("golden-reversed", 0.3, 1e-9);
    near("golden-tol0", 0.3, 1e-7);
    near("golden-below-resolution", 1000000.25, 1e-3);
    near("golden-point", 0.4, 0);
    for (const label of ["golden-tol-nan", "golden-nan-function", "golden-nan-inside", "golden-nan-endpoint", "golden-infinite-span"]) {
      assert.ok(Number.isNaN(get(label)), label + " = " + get(label));
    }

    near("interp", 15, 1e-12);
    near("interp-wide-xs", 3, 1e-12);
    near("interp-wide-ys", 0, 1e-12);
    near("interp-tiny-xs", 2, 1e-12);
    for (const label of ["interp-one-point", "interp-mismatch", "spline-one-point", "spline-mismatch"]) {
      assert.ok(Number.isNaN(get(label)), label + " = " + get(label));
    }

    // The natural spline of y = x^3 at the middle of the data; the same shape at any scale gives the same ratio.
    near("spline-two-points", 0.5, 1e-12);
    const reference = get("spline");
    assert.ok(Math.abs(reference / 3.375 - 0.9333333333333333) < 1e-12, "spline = " + reference);
    for (const label of ["spline-tiny-xs", "spline-huge-xs", "spline-huge-ys", "spline-tiny-ys", "spline-tiny-xs-tiny-ys"]) {
      assert.ok(Math.abs(get(label) - reference) <= 1e-12 * Math.abs(reference), label + " = " + get(label) + ", expected " + reference);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

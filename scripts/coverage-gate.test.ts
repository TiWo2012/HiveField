import { describe, expect, test } from "bun:test";
import {
  checkThresholds,
  DEFAULT_THRESHOLDS,
  summarizeLcov,
} from "./coverage-gate";

const lcov = `TN:
SF:src/a.ts
FNF:4
FNH:3
LF:10
LH:8
end_of_record
SF:src/b.ts
FNF:2
FNH:1
LF:30
LH:20
end_of_record
`;

describe("coverage-gate", () => {
  test("sums line and function counters across files", () => {
    const totals = summarizeLcov(lcov);
    expect(totals.lines).toEqual({ hit: 28, found: 40, pct: 70 });
    expect(totals.functions).toEqual({ hit: 4, found: 6, pct: (4 / 6) * 100 });
  });

  test("no coverage data counts as 100% (nothing to regress)", () => {
    const totals = summarizeLcov("");
    expect(totals.lines.pct).toBe(100);
    expect(totals.functions.pct).toBe(100);
  });

  test("reports every floor that is missed", () => {
    const totals = summarizeLcov(lcov);
    const failures = checkThresholds(totals, { lines: 90, functions: 90 });
    expect(failures).toHaveLength(2);
    expect(failures[0]).toContain("line coverage 70.00%");
    expect(failures[1]).toContain("function coverage 66.67%");
  });

  test("passes when totals meet the floors", () => {
    const totals = summarizeLcov(lcov);
    expect(checkThresholds(totals, { lines: 70, functions: 66 })).toEqual([]);
  });

  test("default floors are a sane ratchet below 100%", () => {
    expect(DEFAULT_THRESHOLDS.lines).toBeGreaterThan(0);
    expect(DEFAULT_THRESHOLDS.lines).toBeLessThanOrEqual(100);
    expect(DEFAULT_THRESHOLDS.functions).toBeGreaterThan(0);
    expect(DEFAULT_THRESHOLDS.functions).toBeLessThanOrEqual(100);
  });
});

import { describe, expect, test } from "bun:test";
import { type DemoCheck, demoStatusIcon, summarizeDemoChecks } from "./demo";

const check = (status: DemoCheck["status"]): DemoCheck => ({
  id: status,
  label: status,
  status,
  detail: "",
});

describe("summarizeDemoChecks", () => {
  test("reports a clean run", () => {
    expect(summarizeDemoChecks([check("ok"), check("ok")])).toBe(
      "All 2 compatibility checks passed.",
    );
  });

  test("counts warnings and failures", () => {
    expect(summarizeDemoChecks([check("ok"), check("warn"), check("fail"), check("fail")])).toBe(
      "1 ok, 1 warnings, 2 failed.",
    );
  });

  test("handles an empty report", () => {
    expect(summarizeDemoChecks([])).toBe("All 0 compatibility checks passed.");
  });
});

describe("demoStatusIcon", () => {
  test("maps every status to a glyph", () => {
    expect(demoStatusIcon("ok")).toBe("✓");
    expect(demoStatusIcon("warn")).toBe("!");
    expect(demoStatusIcon("fail")).toBe("×");
  });
});

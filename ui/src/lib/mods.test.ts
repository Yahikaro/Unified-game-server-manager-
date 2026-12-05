import { describe, expect, it } from "vitest";
import { dictionaries, lookup, translate } from "./i18n.svelte";
import { ISSUE_CODES, MOD_ERROR_CODES, errorMessage, isBlocked, issueMessage, sortIssues } from "./mods";

describe("mod issue texts", () => {
  it("every issue code and error code is localized in both languages", () => {
    for (const lang of ["ru", "en"] as const) {
      for (const c of ISSUE_CODES) expect(typeof lookup(dictionaries[lang], `mods.issue.${c}`), `${lang}:${c}`).toBe("string");
      for (const c of MOD_ERROR_CODES) expect(typeof lookup(dictionaries[lang], `errors.${c}`), `${lang}:${c}`).toBe("string");
    }
  });

  it("fills issue params", () => {
    const text = issueMessage("en", { level: "error", code: "missing_dependency", params: { mod: "Voice Chat", dependency: "Fabric API" } });
    expect(text).toBe("Voice Chat needs Fabric API, but it isn't installed.");
    expect(issueMessage("ru", { level: "warning", code: "load_order_violation", params: { mod: "A", after: "B" } })).toBe(
      "A должен загружаться после B.",
    );
  });

  it("every placeholder of an issue text is a known param name", () => {
    const known = new Set(["mod", "mods", "dependency", "other", "required", "installed", "after", "collection", "server", "expected", "actual", "code"]);
    for (const lang of ["ru", "en"] as const)
      for (const c of [...ISSUE_CODES, "unknown"])
        for (const m of translate(lang, `mods.issue.${c}`).matchAll(/\{(\w+)\}/g)) expect(known.has(m[1]), `${lang}:${c}:${m[1]}`).toBe(true);
  });

  it("unknown codes stay readable", () => {
    expect(issueMessage("en", { level: "info", code: "brand_new", params: {} })).toBe("Problem “brand_new”");
    expect(errorMessage("en", { code: "brand_new", message: "boom" })).toBe("Something went wrong: boom");
    expect(errorMessage("ru", "mods_hash_mismatch")).toContain("контрольной суммой");
  });

  it("orders issues by severity and blocks on errors", () => {
    const issues = [
      { level: "info" as const, code: "a", params: {} },
      { level: "error" as const, code: "b", params: {} },
      { level: "warning" as const, code: "c", params: {} },
    ];
    expect(sortIssues(issues).map((i) => i.level)).toEqual(["error", "warning", "info"]);
    expect(isBlocked(issues)).toBe(true);
    expect(isBlocked(issues.filter((i) => i.level !== "error"))).toBe(false);
  });
});

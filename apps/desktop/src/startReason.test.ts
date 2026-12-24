import { afterEach, expect, it } from "vitest";
import startRs from "../../../crates/thingmaker-supervisor/src/delegation/start.rs?raw";
import geminiRs from "../../../crates/thingmaker-supervisor/src/integrations/member_resources/gemini.rs?raw";
import resourcesRs from "../../../crates/thingmaker-supervisor/src/integrations/member_resources.rs?raw";
import { es } from "./i18n/es";
import { useLanguageForTests } from "./i18n";
import { START_REASONS, startReason } from "./startReason";

afterEach(() => useLanguageForTests("en"));

it("translates every reason, keeping what varies in it", () => {
  for (const template of START_REASONS) {
    expect(es[template], template).toBeTruthy();
    const names = (text: string) => [...text.matchAll(/\{\w+\}/g)].map(String).sort();
    expect(names(es[template]!), template).toEqual(names(template));
  }
  const reason = "Gemini needs Antigravity CLI 1.6.3 or later for custom member resources, and this computer has 1.5.9.";
  expect(startReason(reason)).toBe(reason);
  useLanguageForTests("es");
  expect(startReason(reason)).toBe("Gemini necesita Antigravity CLI 1.6.3 o posterior para usar recursos personalizados, y este equipo tiene la 1.5.9.");
  expect(startReason("Gemini would also load the project's own configuration in E:/a.b/.agents/mcp_config.json, which custom member resources cannot leave out.")).toContain("E:/a.b/.agents/mcp_config.json");
  expect(startReason("Something new.")).toBe("Something new.");
});

it("words them as the host does", () => {
  const host = (startRs + geminiRs + resourcesRs).replace(/\{\w*\}/g, "{}");
  for (const template of START_REASONS) {
    // The host fills the minimum version from a constant.
    expect(host, template).toContain(template.replace(/\{\w+\}/g, "{}"));
  }
});

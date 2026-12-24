/**
 * Why a member cannot start, in the interface's language.
 *
 * The host words the reason (`delegation/start.rs`) and some carry a name, a
 * path or a version, so a plain lookup by the whole sentence would miss them.
 */
import { t } from "./i18n";

/** The host's sentences, with what varies in each as a placeholder. */
export const START_REASONS = [
  "Custom member resources require Claude Code, Codex or Gemini. Switch provider or restore inherited resources.",
  "Gemini can use custom member resources only on Windows for now.",
  "Gemini needs Antigravity CLI {minimum} or later for custom member resources, and this computer has {version}.",
  "Gemini needs Antigravity CLI {minimum} or later for custom member resources, and its version could not be read.",
  "Gemini can use custom member resources only on the default Antigravity account.",
  "Gemini can use custom resources only as a team worker, not in a session of its own.",
  "The conversation of a Gemini worker with custom resources cannot be reopened or forked. Delegate a new job instead.",
  "Gemini would also load the project's own configuration in {path}, which custom member resources cannot leave out.",
  "ThingMaker could not read {path}, so it cannot tell which project resources Gemini would load.",
  "The selected resource {name} works only in {provider}.",
  "Gemini cannot connect to the selected MCP server {name} because it uses {transport}.",
  "ThingMaker is still checking that Gemini loads only the selected resources. Try again in a few seconds.",
  "ThingMaker could not finish checking that Gemini loads only the selected resources, and will try again: {reason}.",
  "ThingMaker could not confirm that Gemini loads only the selected resources: {reason}.",
  "Two selected skills are called {name}, and Gemini can load only one of them. Select one.",
  "Selected resource {id} is missing or disabled. Edit this member's selection.",
  "{transport} MCP transport is not supported by Gemini",
  "Works only in Codex",
] as const;

const patterns = START_REASONS.map((template) => ({
  template,
  names: [...template.matchAll(/\{(\w+)\}/g)].map((match) => match[1]!),
  pattern: new RegExp(`^${template.split(/\{\w+\}/).map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("(.+?)")}$`),
}));

export function startReason(reason: string): string {
  for (const { template, names, pattern } of patterns) {
    const match = pattern.exec(reason);
    if (match) return t(template, Object.fromEntries(names.map((name, index) => [name, match[index + 1]!])));
  }
  return t(reason);
}

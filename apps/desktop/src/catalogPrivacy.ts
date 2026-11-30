/**
 * Before a team is shared in a catalog: names, notes and prompts that point
 * at this computer or its owner. Flags absolute home and drive paths, email
 * addresses and strings shaped like API tokens. A finding is a prompt to
 * look, not a refusal: the person may keep it.
 */

export type PrivacyKind = "path" | "email" | "token";

/** A text the check reads, and how to name it to the person. `key` finds the field again. */
export type PrivacyField = { key: string; label: string; text: string };

export type PrivacyFinding = { key: string; label: string; kind: PrivacyKind; match: string; excerpt: string };

const PATTERNS: ReadonlyArray<{ kind: PrivacyKind; pattern: RegExp }> = [
  { kind: "path", pattern: /(?:\/Users\/|\/home\/)[^\s"'`<>)]*|\b[A-Za-z]:\\[^\s"'`<>)]*/g },
  { kind: "email", pattern: /[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}/g },
  { kind: "token", pattern: /\b(?:sk-[A-Za-z0-9_-]{8,}|ghp_[A-Za-z0-9]{8,}|xox[a-z]?-[A-Za-z0-9-]{6,})/g },
];

/** `…keep generated assets in /Users/…/Art…`: the match with some words either side. */
function excerpt(text: string, start: number, end: number, room = 32): string {
  const from = Math.max(0, start - room);
  const to = Math.min(text.length, end + room);
  return `${from > 0 ? "…" : ""}${text.slice(from, to).replace(/\s+/g, " ").trim()}${to < text.length ? "…" : ""}`;
}

/** Every finding in these fields, in field order, each match once. */
export function privacyFindings(fields: readonly PrivacyField[]): PrivacyFinding[] {
  const findings: PrivacyFinding[] = [];
  for (const field of fields) {
    const seen = new Set<string>();
    for (const { kind, pattern } of PATTERNS) {
      for (const match of field.text.matchAll(pattern)) {
        // A path at the end of a sentence keeps its full stop out.
        const value = kind === "path" ? match[0].replace(/[.,;:!?]+$/, "") : match[0];
        const id = `${kind}:${value}`;
        if (seen.has(id)) continue;
        seen.add(id);
        findings.push({ key: field.key, label: field.label, kind, match: value, excerpt: excerpt(field.text, match.index ?? 0, (match.index ?? 0) + value.length) });
      }
    }
  }
  return findings;
}

/** A stable id for a finding, to remember the person chose to keep it. */
export const findingId = (finding: Pick<PrivacyFinding, "key" | "kind" | "match">) => `${finding.key}|${finding.kind}|${finding.match}`;

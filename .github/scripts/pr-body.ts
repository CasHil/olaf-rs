#!/usr/bin/env node
/**
 * One check for every PR description in every repo, run before a description is
 * posted or edited and again in CI on every edit.
 *
 * Standalone (Node 22.18+, no packages), so each repo can carry the same copy.
 *
 *   node pr-body.ts <file|->     check a description; exit 1 with what to fix
 *   node pr-body.ts --event      CI: the description from $GITHUB_EVENT_PATH
 *   node pr-body.ts --hook       Claude Code PreToolUse: blocks (exit 2) a `gh api`
 *                                or `gh pr` command that creates or edits a PR
 *                                with a description that would fail
 *
 * Add --criteria or --no-criteria to force the "## Criteria" rules; without
 * either they apply when the repo's .github/pull_request_template.md has that
 * heading (cashil.dev, blog, informatica: the clips job plays them).
 *
 * The rules are the ones the merge gates, the clips job and review.cashil.dev
 * already apply, with the same limits, so a description that passes here passes
 * there:
 * - "## Summary", "## Evidence" and "## Merge Danger" (merge gates)
 * - a Summary of at most 50 words outside code blocks (review.cashil.dev
 *   review/lib/feed.ts fails the card above that)
 * - nothing about the tool that made it (check_attribution.py)
 * - a "## Criteria" section the clips job can read (cashil.dev proof/criteria.ts)
 */
import { existsSync, readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const SUMMARY_WORDS = 50;
export const SECTIONS = ["Summary", "Evidence", "Merge Danger"];
const TOOL_LINES = /Generated (with|by) \[?Claude Code|claude\.ai\/code\/(session|project)|^\s*Co-Authored-By:.*(Claude|anthropic\.com)|^\s*Claude-Session:/im;
// What cloud sessions add on their own after every post or edit. CI removes it
// (check_attribution.py), so it never counts against a description.
const ADDED = [
  /\n*(---\s*\n)?\s*(🤖 )?_?Generated (with|by) \[Claude Code\]\([^)]*\)_?\s*(\n\s*https:\/\/claude\.ai\/code\/\S*\s*)?$/,
  /^_Requested by .*\[project thread\]\(https:\/\/claude\.ai\/[^)]*\)_\s*\n/m,
];

const withoutComments = (text: string): string => text.replace(/<!--[\s\S]*?-->/g, "");

export function withoutAdded(body: string): string {
  return ADDED.reduce((text, pattern) => text.replace(pattern, ""), body.replace(/\r\n/g, "\n"));
}

function section(body: string, name: string): string | null {
  const match = new RegExp(`^##\\s*${name}\\s*\\n([\\s\\S]*?)(?=^## |$(?![\\s\\S]))`, "m").exec(body);
  return match ? withoutComments(match[1] ?? "").trim() : null;
}

/** Words in the Summary, counted as review.cashil.dev counts them. */
export function summaryWords(body: string): number {
  return (section(body, "Summary") ?? "")
    .replace(/^```[\s\S]*?^```/gm, "")
    .split(/\s+/)
    .filter((word) => /\w/.test(word)).length;
}

// The "## Criteria" grammar of cashil.dev proof/criteria.ts, which the clips job
// in cashil.dev, blog and informatica uses. Keep the two in step.
const SOFT_LIMIT = 3;
const ALLOW_MORE = "<!-- proof: allow-more -->";
const PAGE_OPTIONS = ["phone", "dark", "nl", "en", "kept"];
const GIVEN = /^(?:Page:|Given(?:\s+page)?)\s*(\S+)(?:\s*\(([^)]*)\))?\s*$/i;
const NONE = /^None[:.]\s*([^\n]+)/i;
const KEYWORD = /^(?:when|then|and)\s+/i;
const STEPS: Record<string, { args: number; example: string }> = {
  "go to": { args: 1, example: 'go to "/education"' },
  click: { args: 1, example: 'click "Copy"' },
  hover: { args: 1, example: 'hover "Copy"' },
  type: { args: 2, example: 'type "hello" into "Search"' },
  press: { args: 1, example: 'press "Enter"' },
  "scroll to": { args: 1, example: 'scroll to "Get in touch"' },
  see: { args: 1, example: 'see "Copied"' },
  "see picture": { args: 1, example: 'see picture "blog-visual-dark"' },
  "not see": { args: 1, example: 'not see "Copied"' },
  wait: { args: 0, example: "wait 1s" },
};
const quoted = (s: string): string[] => [...s.matchAll(/"([^"]*)"|“([^”]*)”/g)].map((m) => m[1] ?? m[2] ?? "");

function stepProblem(source: string): string | null {
  const s = source.trim().replace(/`/g, '"').replace(KEYWORD, "");
  const verb = Object.keys(STEPS)
    .sort((a, b) => b.length - a.length)
    .find((v) => s.toLowerCase().startsWith(v + " ") || s.toLowerCase() === v);
  if (!verb) return `Unknown step "${source}". Known: ${Object.values(STEPS).map((v) => v.example).join("; ")}.`;
  if (verb === "wait") return /\d+(?:\.\d+)?\s*(ms|s)\b/i.test(s) ? null : `"${source}": write the wait as "wait 1s" or "wait 500ms".`;
  return quoted(s.slice(verb.length)).length === STEPS[verb]!.args ? null : `"${source}": put the text in quotes, like ${STEPS[verb]!.example}.`;
}

interface Criterion { title: string; path: string | null; steps: number; error: string | null }

export function criteriaProblems(body: string): string[] {
  const text = body.replace(/\r\n/g, "\n");
  const match = text.match(/^##\s+Criteria\s*\n([\s\S]*?)(?=^##\s|(?![\s\S]))/m);
  const none = "None: <why nothing a visitor sees changes>";
  if (!match) return [`No "## Criteria" section. Add one, or write "${none}" under it when nothing a visitor sees changes.`];
  const lines = match[1] ?? "";
  if (NONE.test(lines.trim())) return [];
  const criteria: Criterion[] = [];
  for (const raw of lines.split("\n")) {
    const line = raw.trim();
    if (!line || line.startsWith("<!--")) continue;
    const title = line.match(/^\d+[.)]\s+(.*)$/);
    if (title) {
      criteria.push({ title: (title[1] ?? "").replace(/\*\*/g, "").trim(), path: null, steps: 0, error: null });
      continue;
    }
    const current = criteria.at(-1);
    if (!current) continue;
    const page = line.match(GIVEN);
    if (page) {
      current.path = (page[1] ?? "").replace(/^`|`$/g, "");
      for (const option of (page[2] || "").split(",").map((o) => o.trim().toLowerCase()).filter(Boolean)) {
        if (!PAGE_OPTIONS.includes(option)) current.error ??= `Unknown page option "${option}" (known: ${PAGE_OPTIONS.join(", ")}).`;
      }
      continue;
    }
    const step = line.match(/^[-*]\s+(.*)$/);
    if (step) {
      current.steps += 1;
      current.error ??= stepProblem(step[1] ?? "");
    }
  }
  const problems: string[] = [];
  if (criteria.length === 0) problems.push(`"## Criteria" has no numbered criteria. Number them, or write "${none}".`);
  if (criteria.length > SOFT_LIMIT && !text.includes(ALLOW_MORE)) {
    problems.push(`${criteria.length} criteria: looks like two changes, so split the PR. If it really is one change, add ${ALLOW_MORE}.`);
  }
  criteria.forEach((c, i) => {
    if (!c.path) c.error ??= 'No "Page:" line (like "Page: /" or "Given /work (phone)").';
    else if (!c.path.startsWith("/")) c.error ??= `Page "${c.path}" should be a path on the site, starting with /.`;
    if (c.steps === 0) c.error ??= 'No steps (like "- When click \\"Menu\\"" and "- Then see \\"Work\\"").';
    if (c.error) problems.push(`Criterion ${i + 1} (${c.title}): ${c.error}`);
  });
  return problems;
}

/** Everything that would fail a check, each with what to do; empty when it passes. */
export function problems(rawBody: string, { criteria = false } = {}): string[] {
  const body = withoutAdded(rawBody);
  const text = withoutComments(body);
  const found: string[] = [];
  const required = criteria ? [...SECTIONS.slice(0, 1), "Criteria", ...SECTIONS.slice(1)] : SECTIONS;
  const missing = required.filter((name) => !new RegExp(`^##\\s*${name}\\b`, "im").test(text));
  if (missing.length) found.push(`Missing ${missing.map((m) => `"## ${m}"`).join(", ")}. Use the repo's .github/pull_request_template.md.`);
  const words = summaryWords(body);
  if (words > SUMMARY_WORDS) {
    found.push(`The Summary is ${words} words; the limit is ${SUMMARY_WORDS} (a sketch in a code block doesn't count). ` +
      "Cut it to the change itself: stacking, merge order and who merges go under \"## Merge Danger\", test output under \"## Evidence\". " +
      "If it still needs more, the PR is too big: split it.");
  }
  if (TOOL_LINES.test(text)) found.push("It names the tool that made it (a \"Generated with\", Co-Authored-By or claude.ai session line). Describe the change only.");
  if (criteria && /^##\s*Criteria\b/im.test(text)) found.push(...criteriaProblems(body));
  return found;
}

function report(found: string[]): number {
  if (!found.length) {
    console.log("PR description: ok.");
    return 0;
  }
  console.error(["PR description fails the checks:", ...found.map((p) => `- ${p}`)].join("\n"));
  return 1;
}

// --- Which repos have "## Criteria" -------------------------------------------

function templateHasCriteria(template: string): boolean {
  return /^##\s*Criteria\b/m.test(template);
}

function localCriteria(dir: string): boolean {
  const file = join(dir, ".github", "pull_request_template.md");
  return existsSync(file) && templateHasCriteria(readFileSync(file, "utf8"));
}

/** Whether repo `owner/name` asks for criteria, read once a day through `gh`. */
function remoteCriteria(repo: string): boolean {
  const cache = join(tmpdir(), "pr-body-templates");
  const file = join(cache, `${repo.replace("/", "__")}-${new Date().toISOString().slice(0, 10)}.md`);
  if (!existsSync(file)) {
    let template = "";
    try {
      template = execFileSync("gh", ["api", `repos/${repo}/contents/.github/pull_request_template.md`, "-H", "Accept: application/vnd.github.raw"],
        { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: 15000 });
    } catch { /* no template: no criteria */ }
    mkdirSync(cache, { recursive: true });
    writeFileSync(file, template);
  }
  return templateHasCriteria(readFileSync(file, "utf8"));
}

// --- Finding the description in a command ------------------------------------

/** Reads one shell word starting at `i`; null when its value is only known at run time. */
function shellWord(cmd: string, i: number, cwd: string): string | null {
  let out = "";
  while (i < cmd.length && !/\s/.test(cmd[i]!)) {
    const c = cmd[i]!;
    if (c === "'") {
      const end = cmd.indexOf("'", i + 1);
      if (end < 0) return null;
      out += cmd.slice(i + 1, end);
      i = end + 1;
    } else if (c === '"') {
      let j = i + 1;
      let inner = "";
      while (j < cmd.length && cmd[j] !== '"') {
        if (cmd.startsWith("$(", j)) {
          const sub = substitution(cmd, j, cwd);
          if (!sub) return null;
          inner += sub.value;
          j = sub.end;
        } else if (cmd[j] === "\\" && j + 1 < cmd.length) {
          inner += cmd[j + 1];
          j += 2;
        } else if (cmd[j] === "$" || cmd[j] === "`") {
          return null;
        } else {
          inner += cmd[j];
          j += 1;
        }
      }
      out += inner;
      i = j + 1;
    } else if (cmd.startsWith("$(", i)) {
      const sub = substitution(cmd, i, cwd);
      if (!sub) return null;
      out += sub.value;
      i = sub.end;
    } else if (c === "$" || c === "`") {
      return null;
    } else {
      out += c === "\\" ? (cmd[++i] ?? "") : c;
      i += 1;
    }
  }
  return out;
}

/** `$(cat <<'EOF' ... EOF)` or `$(cat file)`; null for anything else. */
function substitution(cmd: string, start: number, cwd: string): { value: string; end: number } | null {
  const heredoc = /^\$\(\s*cat\s+<<-?\s*(['"]?)(\w+)\1[^\n]*\n/.exec(cmd.slice(start));
  if (heredoc) {
    const bodyStart = start + heredoc[0].length;
    const tag = heredoc[2]!;
    const close = new RegExp(`^\\s*${tag}\\s*$`, "m").exec(cmd.slice(bodyStart));
    if (!close) return null;
    const value = cmd.slice(bodyStart, bodyStart + close.index).replace(/\n$/, "");
    const end = cmd.indexOf(")", bodyStart + close.index + close[0].length);
    return end < 0 ? null : { value, end: end + 1 };
  }
  const file = /^\$\(\s*cat\s+(['"]?)([^\s'")]+)\1\s*\)/.exec(cmd.slice(start));
  if (file) {
    const value = readFrom(file[2]!, cwd);
    return value === null ? null : { value: value.replace(/\n+$/, ""), end: start + file[0].length };
  }
  return null;
}

function readFrom(path: string, cwd: string): string | null {
  const full = resolve(cwd, path.replace(/^~(?=\/)/, process.env["HOME"] ?? "~"));
  return existsSync(full) ? readFileSync(full, "utf8") : null;
}

interface Target { repo: string | null; body: string }

/** The repo and description a command would post, or null when it posts none. */
export function findDescription(cmd: string, cwd: string): Target | null {
  const api = /\bgh\s+api\b[^\n]*?\brepos\/([\w.-]+\/[\w.-]+)\/pulls(?:\/\d+)?(?=["'\s]|$)/.exec(cmd);
  if (api) {
    const field = /(-f|-F|--field|--raw-field)[\s=]+(?=['"]?body=)/.exec(cmd.slice(api.index));
    if (field) {
      const word = shellWord(cmd, api.index + field.index + field[0].length, cwd)?.replace(/^body=/, "") ?? null;
      if (word === null) return null;
      if ((field[1] === "-F" || field[1] === "--field") && word.startsWith("@")) {
        const file = readFrom(word.slice(1), cwd);
        return file === null ? null : { repo: api[1]!, body: file };
      }
      return { repo: api[1]!, body: word };
    }
    const input = /--input[\s=]+(\S+)/.exec(cmd.slice(api.index));
    if (input) {
      let json: string | null = null;
      if (input[1] === "-") {
        const heredoc = /<<-?\s*(['"]?)(\w+)\1[^\n]*\n([\s\S]*?)\n\s*\2\s*$/m.exec(cmd);
        json = heredoc ? heredoc[3]! : null;
      } else {
        json = readFrom(input[1]!.replace(/^['"]|['"]$/g, ""), cwd);
      }
      try {
        const body = json === null ? undefined : (JSON.parse(json) as { body?: unknown }).body;
        return typeof body === "string" ? { repo: api[1]!, body } : null;
      } catch {
        return null;
      }
    }
    return null;
  }
  const pr = /\bgh\s+pr\s+(create|edit)\b/.exec(cmd);
  if (!pr) return null;
  const rest = cmd.slice(pr.index);
  const repo = /(?:-R|--repo)[\s=]+([\w.-]+\/[\w.-]+)/.exec(rest)?.[1] ?? null;
  const file = /(?:--body-file|-F)[\s=]+(\S+)/.exec(rest);
  if (file) {
    const body = readFrom(file[1]!.replace(/^['"]|['"]$/g, ""), cwd);
    return body === null ? null : { repo, body };
  }
  const text = /(?:--body|-b)[\s=]+/.exec(rest);
  if (!text) return null;
  const body = shellWord(cmd, pr.index + text.index + text[0].length, cwd);
  return body === null ? null : { repo, body };
}

function hook(): number {
  let input: { tool_name?: string; tool_input?: Record<string, unknown>; cwd?: string };
  try {
    input = JSON.parse(readFileSync(0, "utf8"));
  } catch {
    return 0;
  }
  const cwd = input.cwd ?? process.cwd();
  const toolInput = input.tool_input ?? {};
  let target: Target | null = null;
  if (input.tool_name === "Bash" && typeof toolInput["command"] === "string") {
    target = findDescription(toolInput["command"], cwd);
  } else if (/pull_request/i.test(input.tool_name ?? "") && typeof toolInput["body"] === "string") {
    const owner = toolInput["owner"];
    const repo = toolInput["repo"];
    target = { repo: typeof owner === "string" && typeof repo === "string" ? `${owner}/${repo}` : null, body: toolInput["body"] };
  }
  if (!target) return 0;
  const criteria = target.repo ? remoteCriteria(target.repo) : localCriteria(cwd);
  const found = problems(target.body, { criteria });
  if (!found.length) return 0;
  console.error(["This PR description would fail the checks. Fix it, then post it again:", ...found.map((p) => `- ${p}`),
    "Check a draft with: node ~/.agents/bin/pr-body.ts <file>"].join("\n"));
  return 2;
}

function main(args: string[]): number {
  if (args.includes("--hook")) return hook();
  const forced = args.includes("--criteria") ? true : args.includes("--no-criteria") ? false : null;
  const criteria = forced ?? localCriteria(process.cwd());
  if (args.includes("--event")) {
    const event = process.env["GITHUB_EVENT_PATH"];
    const pr = event && existsSync(event) ? (JSON.parse(readFileSync(event, "utf8")) as { pull_request?: { body?: string | null } }).pull_request : undefined;
    if (!pr) {
      console.log("Not a pull request: nothing to check.");
      return 0;
    }
    return report(problems(pr.body ?? "", { criteria }));
  }
  const file = args.find((a) => !a.startsWith("--"));
  if (!file) {
    console.error("Usage: node pr-body.ts <file|-> | --event | --hook   [--criteria | --no-criteria]");
    return 2;
  }
  return report(problems(readFileSync(file === "-" ? 0 : file, "utf8"), { criteria }));
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) process.exit(main(process.argv.slice(2)));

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

export function summaryWords(body: string): number {
  return (section(body, "Summary") ?? "")
    .replace(/^```[\s\S]*?^```/gm, "")
    .split(/\s+/)
    .filter((word) => /\w/.test(word)).length;
}

// The "## Criteria" grammar: https://github.com/CasHil/doubletake/blob/main/format/criteria.ts, copied
// as it is there, without `parsePage`. Only `sectionsShown` is a shorter one that needs no packages.
const SOFT_LIMIT = 3;
const ALLOW_MORE = '<!-- doubletake: allow-more -->';
const FLAGS = ['phone', 'dark', 'kept'] as const;
type Flag = (typeof FLAGS)[number];
const isFlag = (option: string): option is Flag => FLAGS.some((known) => known === option);
const LOCALE = /^[a-z]{2}(?:-[a-z]{2})?$/i;
const GIVEN = /^(?:Page:|Given\b(?:\s+page\b)?)\s*(.*)$/i;
const PATH_AND_OPTIONS = /^(?:`([^`\s]+)`|([^`\s]*[^`\s)]))(?:\s+\(([^)]*)\))?$/;
const NONE = /^None[:.]\s*([^\n]+)/i;
const NONE_ANYWHERE = /^[ \t]*None[:.]/im;
const NONE_EXAMPLE = 'None: <why nothing a visitor sees changes>';
const PLACEHOLDER = /^<.*>$/;
const HEADING = /^##\s+Criteria\s*$/;
const NEVER_CLOSED = 'A code block (```) or a comment (<!--) in or above the criteria is never closed, so GitHub shows no list below it. Close it.';
const TITLE = /^(?:#+\s+)?(?:\*\*|__)?\d+[.)]\s+(.*)$/;
const BULLET = /^[-*+]\s+(.*)$/;
const NOT_WORDS = /^(?:<\/?[a-z]|(?:-{3,}|_{3,}|\*{3,}|={3,})$|!\[|https?:\/\/)/i;
const NON_TEXT = /^(?:(?:-{3,}|_{3,}|\*{3,}|={3,})$|!\[|https?:\/\/)/;
const TAG = /<\/?[a-z][^>]*(?:>|$)/i;
const OTHER_BLOCK = /^[#>|]/;
const DECORATION = /^[^\p{L}\p{N}/]+/u;
const IN_QUOTES = /["“”]/;
const UNREAD_PAGE = /^(?:Page:|Given\b)/i;
const KEYWORD = /^(?:when|then|and|but)\b[^\p{L}\p{N}"“`]+/iu;

type PageOptions = Partial<Record<Flag, boolean>> & { locale?: string };

interface AppPage {
  path: string | null;
  options: PageOptions;
  error: string | null;
}

interface Criterion extends AppPage {
  title: string;
  steps: Step[];
}

interface ParsedCriteria {
  criteria: Criterion[];
  problems: string[];
  none: string | null;
}

function readOption(current: AppPage, option: string): void {
  const word = option.toLowerCase();
  if (isFlag(word)) current.options[word] = true;
  else if (LOCALE.test(option)) current.options.locale = option;
  else current.error ??= `Unknown page option "${option}" (known: ${FLAGS.join(', ')}, or a language like nl or pt-BR).`;
}

function readPage(current: AppPage, written: string): void {
  const page = written.match(PATH_AND_OPTIONS);
  if (!page) {
    current.error ??= `"${written}" isn't a page Doubletake can open. Write the path, a space and then any options in brackets: /pricing (phone, dark). Put a path that has brackets of its own in backticks.`;
    return;
  }
  const path = page[1] ?? page[2] ?? '';
  if (current.path !== null) current.error ??= `A second page, "${path}". Give each criterion its own number, or open the next page with ${STEPS['go to'].example}.`;
  current.path = path;
  const options = (page[3] ?? '').split(',').map((o) => o.trim()).filter(Boolean);
  for (const option of options) readOption(current, option);
}

function readStep(current: Criterion, text: string): void {
  const parsed = parseStep(text);
  if ('error' in parsed) current.error ??= parsed.error;
  else current.steps.push(parsed);
}

const looksLikeStep = (words: string): boolean => IN_QUOTES.test(words) || KEYWORD.test(words) || verbOf(words) !== null;
const startsSomething = (line: string): boolean => [TITLE, GIVEN, BULLET, NOT_WORDS, OTHER_BLOCK].some((kind) => kind.test(line));

const namesStep = (words: string): boolean => verbOf(words.replace(KEYWORD, '')) !== null;
const startsSentence = (words: string): boolean => /^\p{Lu}/u.test(words);
const isLooseBullet = (words: string): boolean => UNREAD_PAGE.test(words) || namesStep(words) || (KEYWORD.test(words) && IN_QUOTES.test(words));

function isLooseLine(words: string): boolean {
  if (UNREAD_PAGE.test(words)) return startsSentence(words) || /\s`?\//.test(words);
  if (namesStep(words) && IN_QUOTES.test(words)) return true;
  return KEYWORD.test(words) && startsSentence(words) && (namesStep(words) || IN_QUOTES.test(words));
}

function isLoose(line: string): boolean {
  const bullet = line.match(BULLET)?.[1];
  return bullet === undefined ? isLooseLine(wordsOf(line)) : isLooseBullet(wordsOf(bullet));
}

function joinWrapped(section: string): string[] {
  const joined: string[] = [];
  let open = false;
  for (const line of section.split('\n').map((raw) => raw.trim())) {
    if (open && line !== '' && !startsSomething(line)) joined.push(`${joined.pop()} ${line}`);
    else joined.push(line);
    open = line !== '' && (BULLET.test(line) || (open && !startsSomething(line)));
  }
  return joined.filter(Boolean);
}

const wordsOf = (line: string): string => (NON_TEXT.test(line) ? '' : line.split(TAG).join('').replace(/[*_]/g, '').trim().replace(DECORATION, ''));

function readLine(current: Criterion, line: string): void {
  const page = line.match(GIVEN);
  const step = line.match(BULLET);
  const words = wordsOf(line);
  if (page) readPage(current, page[1] ?? '');
  else if (step) readStep(current, step[1] ?? '');
  else if (UNREAD_PAGE.test(words)) current.error ??= `"${line}" isn't a page Doubletake can open. Write it like Given /pricing (phone, dark).`;
  else if (looksLikeStep(words)) current.error ??= `"${line}": start each step with a dash, like - ${STEPS.see.example}.`;
}

function readCriteria(section: string): { criteria: Criterion[]; problems: string[] } {
  const criteria: Criterion[] = [];
  const loose: string[] = [];
  for (const line of joinWrapped(section)) {
    const title = line.match(TITLE);
    const current = criteria.at(-1);
    if (title) criteria.push({ title: (title[1] ?? '').replace(/\*\*|__/g, '').trim(), path: null, options: {}, steps: [], error: null });
    else if (current) readLine(current, line);
    else if (isLoose(line)) loose.push(line);
  }
  criteria.forEach(checkCriterion);
  return { criteria, problems: loose.map((line) => `"${line}" comes before the first number. Number each criterion.`) };
}

function checkPath(c: AppPage): void {
  if (!c.path) c.error ??= 'No "Given" line with the page to open.';
  else if (!c.path.startsWith('/') || c.path.startsWith('//')) c.error ??= `Page "${c.path}" should be a path in the app, starting with one /.`;
}

function checkCriterion(c: Criterion): void {
  checkPath(c);
  if (c.steps.length === 0) c.error ??= 'No steps.';
}

function countProblems(count: number, text: string): string[] {
  if (count === 0) return [`The "## Criteria" section has no numbered criteria. Number them, or write "${NONE_EXAMPLE}" when nothing a visitor sees changes.`];
  if (count > SOFT_LIMIT && !text.includes(ALLOW_MORE)) {
    return [
      `${count} criteria: looks like two changes, so split the PR. ` +
        `If it really is one change, add ${ALLOW_MORE} to the description.`,
    ];
  }
  return [];
}

const noCriteria = (problem: string): ParsedCriteria => ({ criteria: [], problems: [problem], none: null });

function readSection(section: string, text: string): ParsedCriteria {
  const { criteria, problems } = readCriteria(section);
  if (criteria.length > 0 && NONE_ANYWHERE.test(section)) return { criteria, problems: ['The "## Criteria" section has both a numbered list and a "None:" line. Remove one of them.'], none: null };
  const reason = section.trim().match(NONE)?.[1]?.trim();
  if (problems.length > 0) return { criteria, problems, none: null };
  if (reason === undefined) return { criteria, problems: countProblems(criteria.length, text), none: null };
  return PLACEHOLDER.test(reason) ? noCriteria('"None:" still has the example text. Write the reason, or write criteria.') : { criteria, problems: [], none: reason };
}

function parseCriteria(body = ''): ParsedCriteria {
  const text = body.replace(/\r\n/g, '\n');
  const { sections: [section, second], hidesRest } = sectionsShown(text);
  if (hidesRest) return noCriteria(NEVER_CLOSED);
  if (section === undefined) return noCriteria(`No "## Criteria" section in the description. Add one, or write "${NONE_EXAMPLE}" under it when nothing a visitor sees changes.`);
  if (second !== undefined) return noCriteria('The description has more than one "## Criteria" section. Put all criteria in one.');
  return readSection(section, text);
}

const QUOTED = /"((?:[^"]|(?<=[\s(]|\w[:=](?!"[,.;]))"[^"\s][^"]*")*)"|“([^”]*)”|`([^`]*)`/g;
const NAMED = '(?:the )?(?:(?:button|link|tab|text|word|field) )?_(?: (?:button|link|tab|field|icon|key))?';

const STEPS = {
  'go to': { args: 1, example: 'go to "/pricing"', shape: '(?:the )?(?:page )?_(?: page)?' },
  click: { args: 1, example: 'click "Copy"', shape: `(?:on )?${NAMED}` },
  hover: { args: 1, example: 'hover "Copy"', shape: `(?:on |over )?${NAMED}` },
  type: { args: 2, example: 'type "hello" into "Search"', shape: `_ (?:into|in) ${NAMED}` },
  choose: { args: 2, example: 'choose "Large" from "Size"', shape: `_ (?:from|in) ${NAMED}` },
  press: { args: 1, example: 'press "Enter"', shape: NAMED },
  'scroll to': { args: 1, example: 'scroll to "Get in touch"', shape: NAMED },
  see: { args: 1, example: 'see "Copied"', shape: `${NAMED}(?: on the page)?` },
  'see picture': { args: 1, example: 'see picture "hero-dark"', shape: '(?:named )?_' },
  'not see': { args: 1, example: 'not see "Copied"', shape: `${NAMED}(?: on the page)?` },
  wait: { args: 0, example: 'wait 1s', shape: '' },
} as const;

type Verb = keyof typeof STEPS;
const isVerb = (word: string): word is Verb => word in STEPS;

function verbOf(step: string): Verb | null {
  const s = step.toLowerCase();
  const verbs = Object.keys(STEPS).filter(isVerb).toSorted((a, b) => b.length - a.length);
  return verbs.find((verb) => s.startsWith(`${verb} `) || s === verb) ?? null;
}

type Step =
  | { verb: 'wait'; args: [number]; source: string }
  | { verb: Exclude<Verb, 'wait'>; args: string[]; source: string };

function readWait(text: string, source: string): Step | { error: string } {
  const m = text.match(/^(?:for )?(\d+(?:\.\d+)?)\s*(ms|s)$/i);
  if (!m) return { error: `"${source}": write the wait as "wait 1s" or "wait 500ms".` };
  const ms = Math.min(5000, Number(m[1]) * ((m[2] ?? '').toLowerCase() === 's' ? 1000 : 1));
  return { verb: 'wait', args: [ms], source };
}

function parseStep(source: string): Step | { error: string } {
  const s = source.trim().replace(KEYWORD, '');
  const verb = verbOf(s);
  if (!verb) {
    return { error: `Unknown step "${source}". Known: ${Object.values(STEPS).map((v) => v.example).join('; ')}.` };
  }
  const said = s.slice(verb.length).trim().replace(/[.,;]$/, '');
  if (verb === 'wait') return readWait(said, source);
  const { args: wanted, example, shape } = STEPS[verb];
  const args = [...said.matchAll(QUOTED)].map((m) => m[1] ?? m[2] ?? m[3] ?? '');
  if (args.length < wanted || args.slice(verb === 'type' ? 1 : 0).includes('')) {
    return { error: `"${source}": put the text in quotes, like ${example}.` };
  }
  if (args.length > wanted || !new RegExp(`^${shape}$`, 'i').test(said.replace(QUOTED, '_').replace(/\s+/g, ' '))) {
    return { error: `"${source}" says more than this step can do. Write it like ${example}, with one thing per step.` };
  }
  return { verb, args, source };
}

const HIDDEN = /^[-*+>\d.) \t]*(`{3,}(?=[^`\n]*$)|~{3,}).*\n(?:[\s\S]*?^[ \t>]*\1[`~]*[ \t]*$|(?<code>[\s\S]*))|(?<!["`])<!--[\s\S]*?-->|^[ \t]*<!--(?<comment>[\s\S]*)/gm;

function sectionsShown(text: string): { sections: string[]; hidesRest: boolean } {
  const unclosed = [...text.matchAll(HIDDEN)].map(({ groups }) => groups?.["code"] ?? groups?.["comment"]).find((rest) => rest !== undefined);
  const parts = text.replace(HIDDEN, "").split(/^(?=##\s)/m).map((part) => part.split("\n"));
  const isCriteria = ([title = ""]: string[]): boolean => HEADING.test(title);
  const hidesRest = unclosed !== undefined && (isCriteria(parts.at(-1) ?? []) || unclosed.split("\n").some((line) => HEADING.test(line)));
  return { sections: parts.filter(isCriteria).map((lines) => lines.slice(1).join("\n")), hidesRest };
}

export function criteriaProblems(body: string): string[] {
  const { criteria, problems: found } = parseCriteria(body);
  return [...found, ...criteria.flatMap(({ title, error }, i) => (error === null ? [] : [`Criterion ${i + 1} (${title}): ${error}`]))];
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

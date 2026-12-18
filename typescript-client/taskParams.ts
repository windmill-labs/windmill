// A name (any Unicode identifier) or a number literal, read as one token.
const WORD = /^(?:[\p{ID_Start}$_][\p{ID_Continue}$‌‍]*|0[xXoObB][\da-fA-F_]+n?|\d[\d_]*(?:\.[\d_]*)?(?:[eE][+-]?\d+)?n?|\.\d[\d_]*(?:[eE][+-]?\d+)?)/u;
const REGEX_AFTER_KEYWORD = new Set([
  "return", "typeof", "instanceof", "in", "new", "delete", "void", "throw",
  "case", "do", "else", "yield", "await",
]);

/**
 * The source of a function's parameter list, with comments removed and every string,
 * template and regular expression literal replaced by `""`, so that none of their
 * characters can open, close or split the list.
 */
function parameterListSource(src: string): string | undefined {
  let out = "";
  let depth = 0;
  // Whether a `/` here starts a regular expression rather than a division.
  let regexAllowed = true;
  let i = 0;
  while (i < src.length) {
    const ch = src[i];
    const next = src[i + 1];
    if (ch === "/" && next === "/") {
      const end = src.indexOf("\n", i);
      i = end === -1 ? src.length : end;
      continue;
    }
    if (ch === "/" && next === "*") {
      const end = src.indexOf("*/", i + 2);
      i = end === -1 ? src.length : end + 2;
      continue;
    }
    if (ch === "'" || ch === '"' || ch === "`") {
      i = skipQuoted(src, i, ch);
      if (depth > 0) out += '""';
      regexAllowed = false;
      continue;
    }
    if (ch === "/" && regexAllowed) {
      i = skipRegex(src, i);
      if (depth > 0) out += '""';
      regexAllowed = false;
      continue;
    }
    const word = WORD.exec(src.slice(i, i + 256))?.[0];
    if (word) {
      if (depth > 0) out += word;
      // A `/` after a name or a number divides, except after a keyword that starts an
      // expression (`return /x/`).
      regexAllowed = REGEX_AFTER_KEYWORD.has(word) && !/\.\s*$/.test(src.slice(Math.max(0, i - 64), i));
      i += word.length;
      continue;
    }
    if (ch === "(") {
      if (depth > 0) out += ch;
      depth++;
    } else if (ch === ")") {
      depth--;
      if (depth === 0) return out;
      if (depth > 0) out += ch;
    } else if (depth > 0) {
      out += ch;
    }
    if (!/\s/.test(ch)) {
      // After a closing bracket or a postfix `++`/`--` a `/` divides; after any other
      // punctuator (an operator, `(`, `,`, `=`, `[`, `{`) it starts a regular expression.
      const postfix = (ch === "+" || ch === "-") && src[i - 1] === ch;
      regexAllowed = !postfix && !/[)\]}]/.test(ch);
    }
    i++;
  }
  return undefined;
}

function skipQuoted(src: string, start: number, quote: string): number {
  let i = start + 1;
  while (i < src.length && src[i] !== quote) {
    if (src[i] === "\\") i++;
    else if (quote !== "`" && src[i] === "\n") break;
    i++;
  }
  return i + 1;
}

function skipRegex(src: string, start: number): number {
  let i = start + 1;
  let inClass = false;
  while (i < src.length && src[i] !== "\n") {
    const ch = src[i];
    if (ch === "\\") i++;
    else if (ch === "[") inClass = true;
    else if (ch === "]") inClass = false;
    else if (ch === "/" && !inClass) break;
    i++;
  }
  i++;
  while (i < src.length && /[a-z]/i.test(src[i])) i++;
  return i;
}

const ID_START = /^[\p{ID_Start}$_]$/u;
const ID_CONTINUE = /^[\p{ID_Continue}$\u200c\u200d]$/u;

/** A unicode escape in an identifier, decoded, or undefined if it is not one. */
function readUnicodeEscape(src: string, start: number): { ch: string; end: number } | undefined {
  if (src[start + 2] === "{") {
    const close = src.indexOf("}", start + 3);
    if (close === -1) return undefined;
    const hex = src.slice(start + 3, close);
    if (!/^[0-9a-fA-F]+$/.test(hex)) return undefined;
    const cp = parseInt(hex, 16);
    if (cp > 0x10ffff) return undefined;
    return { ch: String.fromCodePoint(cp), end: close + 1 };
  }
  const hex = src.slice(start + 2, start + 6);
  if (!/^[0-9a-fA-F]{4}$/.test(hex)) return undefined;
  return { ch: String.fromCharCode(parseInt(hex, 16)), end: start + 6 };
}

/** The identifier at start, with any unicode escapes decoded to the name it binds. */
function readIdentifier(
  src: string,
  start: number
): { name: string; raw: string; end: number } | undefined {
  let i = start;
  let name = "";
  while (i < src.length) {
    let ch: string;
    let width: number;
    if (src[i] === "\\" && src[i + 1] === "u") {
      const esc = readUnicodeEscape(src, i);
      if (!esc) break;
      ch = esc.ch;
      width = esc.end - i;
    } else {
      ch = String.fromCodePoint(src.codePointAt(i)!);
      width = ch.length;
    }
    if (!(name ? ID_CONTINUE : ID_START).test(ch)) break;
    name += ch;
    i += width;
  }
  if (!name) return undefined;
  return { name, raw: src.slice(start, i), end: i };
}

function skipSpaceAndBlockComments(src: string, start: number): number {
  let i = start;
  for (;;) {
    while (i < src.length && /\s/.test(src[i])) i++;
    if (src[i] === "/" && src[i + 1] === "*") {
      const end = src.indexOf("*/", i + 2);
      if (end === -1) return src.length;
      i = end + 2;
      continue;
    }
    return i;
  }
}

/**
 * The parameter name of a bare arrow (x => ...), which has no parameter parentheses
 * to scan. Block comments may sit between async, the name and the arrow, and the
 * name may be written with unicode escapes. An escaped async is a name, not the
 * keyword, so only the plain spelling introduces an async arrow.
 */
function bareArrowParam(src: string): string | undefined {
  const first = readIdentifier(src, skipSpaceAndBlockComments(src, 0));
  if (!first) return undefined;
  let i = skipSpaceAndBlockComments(src, first.end);
  if (src.startsWith("=>", i)) return first.name;
  if (first.raw !== "async") return undefined;
  const second = readIdentifier(src, i);
  if (!second) return undefined;
  i = skipSpaceAndBlockComments(src, second.end);
  return src.startsWith("=>", i) ? second.name : undefined;
}

/**
 * The names a v1 task job binds its arguments by, in order: the script parser names an
 * object pattern `anon<N>`, and an array pattern has no name (`""`).
 * @internal
 */
export function getParamNames(func: Function): string[] {
  const src = func.toString();
  const bare = bareArrowParam(src);
  if (bare !== undefined) return [bare];
  const paramStr = parameterListSource(src)?.trim();
  if (!paramStr) return [];
  // Split on commas at depth 0 (skip nested parens, brackets, braces)
  const params: string[] = [];
  let current = "";
  let d = 0;
  for (const ch of paramStr) {
    if ("({[".includes(ch)) d++;
    else if (")}]".includes(ch)) d--;
    if (ch === "," && d === 0) {
      params.push(current.trim());
      current = "";
    } else {
      current += ch;
    }
  }
  if (current.trim()) params.push(current.trim());
  let anon = 0;
  return params.map((p) => {
    p = p.replace(/^\.\.\./, "");
    if (p.startsWith("{")) return `anon${++anon}`;
    if (p.startsWith("[")) return "";
    p = p.split("=")[0];
    // Strip type annotation (e.g. "x: number" -> "x", "x?: string" -> "x")
    const colonIdx = p.indexOf(":");
    if (colonIdx !== -1) p = p.slice(0, colonIdx);
    const name = p.replace(/\?$/, "").trim();
    if (name.includes("\\")) {
      const id = readIdentifier(name, 0);
      if (id && id.end === name.length) return id.name;
    }
    return name;
  });
}

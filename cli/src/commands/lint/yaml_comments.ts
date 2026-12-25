import {
  isPair,
  isScalar,
  isSeq,
  Lexer,
  LineCounter,
  parseDocument,
  Scalar,
  visit,
} from "yaml";

// Windmill stores an item as data, not as the file's text, so a comment in an
// item file survives only until sync next writes that file (a pull, or git
// sync after a deploy). A ` #` inside an unquoted string is the costly case:
// it turns the rest of the line into a comment, so the value itself is cut.
export function yamlCommentWarnings(content: string): string[] {
  const lineCounter = new LineCounter();
  const doc = parseDocument(content, { lineCounter });

  // Comments are lexer tokens; a `#` inside a quoted or block scalar is part
  // of that scalar's token, never one of these.
  const comments: { at: number; line: number; text: string }[] = [];
  let cursor = 0;
  for (const token of new Lexer().lex(content)) {
    const at = content.indexOf(token, cursor);
    // Control tokens the lexer adds are not in the source.
    if (at < 0) continue;
    cursor = at + token.length;
    if (token.startsWith("#")) {
      comments.push({ at, line: lineCounter.linePos(at).line, text: token });
    }
  }

  const warnings: string[] = [];
  const cutValueLines = new Set<number>();
  visit(doc, {
    Scalar(_, node, path) {
      const parent = path[path.length - 1];
      const isValue =
        (isPair(parent) && parent.value === node) || isSeq(parent);
      // Only a non-empty string can have been cut short: quoting a number or
      // a boolean to keep its comment would change its type.
      if (
        !isValue ||
        !isScalar(node) ||
        node.type !== Scalar.PLAIN ||
        node.comment === undefined ||
        typeof node.value !== "string" ||
        !node.source ||
        !node.range
      ) {
        return;
      }
      // Only a comment right after the value, past nothing but spaces, cut
      // it: one after a comma or on a later line is a note, not lost text.
      const end = node.range[1];
      const cut = comments.find(
        (c) => c.at >= end && /^[ \t]*$/.test(content.slice(end, c.at)),
      );
      if (!cut) return;
      cutValueLines.add(cut.line);
      warnings.push(
        `line ${cut.line}: the value is "${node.source}" and "${cut.text}" is a comment, which sync drops; quote the value to keep it`,
      );
    },
  });

  const otherLines = comments
    .map((c) => c.line)
    .filter((l) => !cutValueLines.has(l));
  if (otherLines.length > 0) {
    warnings.push(
      `${otherLines.length === 1 ? "comment on line" : "comments on lines"} ${otherLines.join(", ")}: Windmill does not store YAML comments, so sync drops them the next time it writes this file`,
    );
  }
  return warnings;
}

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
  const commentLines: number[] = [];
  let cursor = 0;
  for (const token of new Lexer().lex(content)) {
    const at = content.indexOf(token, cursor);
    // Control tokens the lexer adds are not in the source.
    if (at < 0) continue;
    cursor = at + token.length;
    if (token.startsWith("#")) commentLines.push(lineCounter.linePos(at).line);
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
      // The comment must follow the value's last line, not sit below it.
      const line = lineCounter.linePos(
        Math.max(node.range[0], node.range[1] - 1),
      ).line;
      if (!commentLines.includes(line)) return;
      cutValueLines.add(line);
      warnings.push(
        `line ${line}: the value is "${node.source}" and "#${node.comment}" is a comment, which sync drops; quote the value to keep it`,
      );
    },
  });

  const otherLines = commentLines.filter((l) => !cutValueLines.has(l));
  if (otherLines.length > 0) {
    warnings.push(
      `${otherLines.length === 1 ? "comment on line" : "comments on lines"} ${otherLines.join(", ")}: Windmill does not store YAML comments, so sync drops them the next time it writes this file`,
    );
  }
  return warnings;
}

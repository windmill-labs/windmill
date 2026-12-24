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
// sync after a deploy). A ` #` inside an unquoted value is the costly case: it
// turns the rest of the line into a comment, so the value itself is cut short.
export function yamlCommentWarnings(content: string): string[] {
  const lineCounter = new LineCounter();
  const doc = parseDocument(content, { lineCounter });
  const warnings: string[] = [];
  const cutValueLines = new Set<number>();

  visit(doc, {
    Scalar(_, node, path) {
      const parent = path[path.length - 1];
      const isValue =
        (isPair(parent) && parent.value === node) || isSeq(parent);
      if (
        !isValue ||
        !isScalar(node) ||
        node.type !== Scalar.PLAIN ||
        node.comment === undefined ||
        !node.range
      ) {
        return;
      }
      const line = lineCounter.linePos(node.range[0]).line;
      cutValueLines.add(line);
      warnings.push(
        `line ${line}: the value is "${node.source}" and "#${node.comment}" is a comment, which sync drops; quote the value to keep it`,
      );
    },
  });

  // Comments are lexer tokens; a `#` inside a quoted or block scalar is part
  // of that scalar's token, never one of these.
  const otherLines: number[] = [];
  let cursor = 0;
  for (const token of new Lexer().lex(content)) {
    const at = content.indexOf(token, cursor);
    // Control tokens the lexer adds are not in the source.
    if (at < 0) continue;
    cursor = at + token.length;
    if (!token.startsWith("#")) continue;
    const line = lineCounter.linePos(at).line;
    if (!cutValueLines.has(line)) otherLines.push(line);
  }
  if (otherLines.length > 0) {
    warnings.push(
      `${otherLines.length === 1 ? "comment on line" : "comments on lines"} ${otherLines.join(", ")}: Windmill does not store YAML comments, so sync drops them the next time it writes this file`,
    );
  }
  return warnings;
}

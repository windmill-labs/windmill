/**
 * Run with: bun test typescript-client/tests/task_params.test.ts
 */
import { expect, test } from "bun:test";
import { getParamNames } from "../taskParams";

const cases: [string, Function, string[]][] = [
  // @ts-ignore
  ["plain", async function f(a, b) {}, ["a", "b"]],
  // @ts-ignore
  ["string default with separators", async function f(a = "x,)(", b) {}, ["a", "b"]],
  // @ts-ignore
  ["template default", async function f(a = `,)`, b) {}, ["a", "b"]],
  // @ts-ignore
  ["regex default with a paren", async function f(p = /\(/, b) {}, ["p", "b"]],
  // @ts-ignore
  ["regex default with a class", async function f(p = /[(]/, b) {}, ["p", "b"]],
  // @ts-ignore
  ["regex default ending in a slash", async function f(p = /\//, url) {}, ["p", "url"]],
  // @ts-ignore
  ["regex default with flags", async function f(p = /a,b/gi, b) {}, ["p", "b"]],
  // @ts-ignore
  ["division in a default", async function f(a = 4 / 2, b = (1) / 2, c) {}, ["a", "b", "c"]],
  // @ts-ignore
  ["regex after a keyword in a default", async function f(v = (() => { return /a+/.test("a"); })(), s) {}, ["v", "s"]],
  [
    "division after a unicode name and numbers",
    // Evaluated from a string: the test transpiler would rewrite the source.
    (0, eval)("(async function f(é = 1, a = é / 2, b = 1. / 2, c = 0x1f / 2, d) {})"),
    ["é", "a", "b", "c", "d"],
  ],
  // @ts-ignore
  ["division after a keyword-named property", async function f(a = ({ in: 4 }).in / 2, of = 1, b = of / 2, c) {}, ["a", "of", "b", "c"]],
  // @ts-ignore
  ["division after a postfix operator", async function f(a, b = a++ / 2, c = a-- / 2, d) {}, ["a", "b", "c", "d"]],
  // @ts-ignore
  ["object pattern", async function f({ x, y }, b) {}, ["anon1", "b"]],
  // @ts-ignore
  ["array pattern", async function f([x], b) {}, ["", "b"]],
  // @ts-ignore
  [
    "comments",
    // @ts-ignore
    async function f(a /* , ) */, // )
      b) {},
    ["a", "b"],
  ],
  // @ts-ignore
  ["arrow", async (a, b = [1, 2]) => {}, ["a", "b"]],
  // Evaluated from strings: the test transpiler would add the parentheses.
  ["bare arrow", (0, eval)("(async x => x * 2)"), ["x"]],
  ["bare arrow with a call in the body", (0, eval)("(async x => foo(y))"), ["x"]],
  ["bare arrow without async", (0, eval)("(x => x * 2)"), ["x"]],
  ["bare arrow named async", (0, eval)("(async => async * 2)"), ["async"]],
  ["bare arrow with block comments", (0, eval)("(async/**/x/**/=> foo(y))"), ["x"]],
  ["bare arrow with an escaped name", (0, eval)("(\\u0061 => \\u0061 * 2)"), ["a"]],
  ["escaped name in parentheses", (0, eval)("((\\u0061, b) => b)"), ["a", "b"]],
  // @ts-ignore
  ["rest", async function f(a, ...rest) {}, ["a", "rest"]],
];

for (const [name, fn, expected] of cases) {
  test(name, () => {
    expect(getParamNames(fn)).toEqual(expected);
  });
}

test("parenthesis in a regex inside the body is not read as the list", () => {
  // @ts-ignore
  expect(getParamNames(async function f(a) { return /\)/.test(a); })).toEqual(["a"]);
});

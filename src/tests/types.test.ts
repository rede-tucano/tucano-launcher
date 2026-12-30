import { readFileSync, readdirSync } from "node:fs";
import ts from "typescript";
import { expect, it } from "vitest";

it("não admite o tipo any explícito na interface ou nos adaptadores", () => {
  const violations: string[] = [];
  for (const name of readdirSync("src", { recursive: true, encoding: "utf8" })) {
    if (!/\.tsx?$/.test(name) || name.startsWith("tests")) continue;
    const source = ts.createSourceFile(name, readFileSync("src/" + name, "utf8"), ts.ScriptTarget.Latest);
    function inspect(node: ts.Node) {
      if (node.kind === ts.SyntaxKind.AnyKeyword) violations.push(name);
      ts.forEachChild(node, inspect);
    }
    inspect(source);
  }
  expect(violations).toEqual([]);
});

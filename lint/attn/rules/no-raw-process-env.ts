import { defineRule } from "@oxlint/plugins";

import type { ESTree } from "@oxlint/plugins";

function isProcessEnv(node: ESTree.Node): boolean {
  return (
    node.type === "MemberExpression" &&
    !node.computed &&
    node.object.type === "Identifier" &&
    node.object.name === "process" &&
    node.property.type === "Identifier" &&
    node.property.name === "env"
  );
}

export const noRawProcessEnvRule = defineRule({
  meta: {
    type: "problem",
    docs: { description: "Disallow spreading process.env in real-app harness scenarios." },
    messages: {
      rawProcessEnv:
        "Build child environments with instanceCliEnv(instance, extra) from ./harnessInstance.mjs instead of { ...process.env }, so inherited routing overrides never leak into the scenario.",
    },
  },
  create(context) {
    return {
      SpreadElement(node) {
        if (isProcessEnv(node.argument)) {
          context.report({ node, messageId: "rawProcessEnv" });
        }
      },
    };
  },
});

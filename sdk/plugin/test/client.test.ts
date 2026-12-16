import { afterEach, describe, expect, test } from "bun:test";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer, type Socket } from "node:net";

import {
  AttnPluginClient,
  decline,
  handled,
  type WorktreeAfterCreateParams,
} from "../src";

type JsonRpcMessage = {
  jsonrpc: "2.0";
  id: number;
  method?: string;
  params?: unknown;
  result?: unknown;
  error?: {
    code: number;
    message: string;
  };
};

const tempRoots: string[] = [];

afterEach(async () => {
  while (tempRoots.length > 0) {
    const root = tempRoots.pop();
    if (root) {
      await rm(root, { recursive: true, force: true });
    }
  }
});

describe("AttnPluginClient", () => {
  test("connects and declares registered surfaces in hello", async () => {
    const server = await startServer(async (socket, request) => {
      if (request.method === "hello") {
        socket.write(`${JSON.stringify(response(request.id, { ok: true }))}\n`);
      }
    });

    const client = new AttnPluginClient({
      socketPath: server.socketPath,
      name: "sdk-provider",
      version: "0.1.0",
    });
    client.handle<"worktree.create">("worktree.create", async () => {
      return decline();
    });
    client.handle<"worktree.after_create">("worktree.after_create", async () => {});

    await client.connect();

    expect(server.requests.map((request) => request.method)).toEqual(["hello"]);
    expect(server.requests[0]?.params).toMatchObject({
      attn_api_version: 7,
      generation: 1,
      surfaces: ["worktree.after_create", "worktree.create"],
    });
    expect(server.requests[0]?.params).not.toHaveProperty("surface_timeouts_ms");

    client.close();
    await server.close();
  });

  test("declares each handler's timeout in hello", async () => {
    const server = await startServer(async (socket, request) => {
      if (request.method === "hello") {
        socket.write(`${JSON.stringify(response(request.id, { ok: true }))}\n`);
      }
    });

    const client = new AttnPluginClient({
      socketPath: server.socketPath,
      name: "sdk-provider",
      version: "0.1.0",
    });
    client.handle("worktree.create", async () => decline(), { timeoutMs: 10 * 60_000 });
    client.handle("worktree.delete", async () => decline(), { timeoutMs: 5 * 60_000 });
    client.handle("worktree.after_create", async () => {});

    await client.connect();

    expect(server.requests[0]?.params).toMatchObject({
      surfaces: ["worktree.after_create", "worktree.create", "worktree.delete"],
    });
    expect((server.requests[0]?.params as Record<string, unknown> | undefined)?.surface_timeouts_ms).toEqual({
      "worktree.create": 600_000,
      "worktree.delete": 300_000,
    });

    client.close();
    await server.close();
  });

  test("refuses to connect handling only one of worktree.capture and worktree.restore", async () => {
    const client = new AttnPluginClient({ socketPath: "/nonexistent", name: "half", version: "0.1.0" });
    client.handle("worktree.capture", async () => handled({}));

    await expect(client.connect()).rejects.toThrow("worktree.capture and worktree.restore together");
  });

  test("declares and routes worktree.capture and worktree.restore", async () => {
    const server = await startServer(async (socket, request) => {
      if (request.method === "hello") {
        socket.write(`${JSON.stringify(response(request.id, { ok: true }))}\n`);
        socket.write(`${JSON.stringify({ jsonrpc: "2.0", id: 1, method: "worktree.capture", params: { main_repo: "/repo", path: "/repo/.worktrees/a", branch: "a", tip: "abc" } })}\n`);
        socket.write(`${JSON.stringify({ jsonrpc: "2.0", id: 2, method: "worktree.restore", params: { main_repo: "/repo", path: "/repo/.worktrees/a", branch: "a", tip: "abc", setup: { lockfile: "x" } } })}\n`);
      }
    });
    const client = new AttnPluginClient({ socketPath: server.socketPath, name: "deps", version: "0.1.0" });
    const restored: unknown[] = [];
    client.handle<"worktree.capture">("worktree.capture", async (params) =>
      handled({ setup: { lockfile: "x" }, rebuildable: [{ path: "node_modules" }, { path: ".env", from: `${params.main_repo}/.env` }] }),
    );
    client.handle<"worktree.restore">("worktree.restore", async (params) => {
      restored.push(params.setup);
      return handled({});
    });

    await client.connect();
    await waitFor(() => server.responses.length === 2);

    expect(server.requests[0]?.params).toMatchObject({ surfaces: ["worktree.capture", "worktree.restore"] });
    expect(server.responses).toContainEqual(
      response(1, { status: "handled", setup: { lockfile: "x" }, rebuildable: [{ path: "node_modules" }, { path: ".env", from: "/repo/.env" }] }),
    );
    expect(server.responses).toContainEqual(response(2, { status: "handled" }));
    expect(restored).toEqual([{ lockfile: "x" }]);

    client.close();
    await server.close();
  });

  test("resolves daemon-provided socket path and plugin name from env", async () => {
    const server = await startServer(async (socket, request) => {
      if (request.method === "hello") {
        socket.write(`${JSON.stringify(response(request.id, { ok: true }))}\n`);
      }
    });
    const previousSocketPath = process.env.ATTN_SOCKET_PATH;
    const previousPluginName = process.env.ATTN_PLUGIN_NAME;
    const previousGeneration = process.env.ATTN_PLUGIN_GENERATION;
    process.env.ATTN_SOCKET_PATH = server.socketPath;
    process.env.ATTN_PLUGIN_NAME = "sdk-env-provider";
    process.env.ATTN_PLUGIN_GENERATION = "9";

    let client: AttnPluginClient | undefined;
    try {
      client = new AttnPluginClient({
        version: "0.1.0",
      });

      await client.connect();

      expect(server.requests[0]?.params).toMatchObject({
        name: "sdk-env-provider",
        generation: 9,
      });
    } finally {
      client?.close();
      restoreEnv("ATTN_SOCKET_PATH", previousSocketPath);
      restoreEnv("ATTN_PLUGIN_NAME", previousPluginName);
      restoreEnv("ATTN_PLUGIN_GENERATION", previousGeneration);
      await server.close();
    }
  });

  test("routes daemon worktree requests to typed handlers", async () => {
    const server = await startServer(async (socket, request) => {
      if (request.method === "hello") {
        socket.write(`${JSON.stringify(response(request.id, { ok: true }))}\n`);
        socket.write(
          `${JSON.stringify({
            jsonrpc: "2.0",
            id: 99,
            method: "worktree.create",
            params: {
              main_repo: "/repo",
              branch: "feature/sdk",
              starting_from: "origin/main",
            },
          })}\n`,
        );
      }
    });

    const client = new AttnPluginClient({
      socketPath: server.socketPath,
      name: "sdk-provider",
      version: "0.1.0",
    });
    client.handle<"worktree.create">("worktree.create", async (params) => {
      return handled({
        path: `${params.main_repo}/.worktrees/feature-sdk`,
        branch: params.branch,
      });
    });

    await client.connect();
    await waitFor(() => server.responses.length === 1);

    expect(server.responses[0]).toEqual(
      response(99, {
        status: "handled",
        path: "/repo/.worktrees/feature-sdk",
        branch: "feature/sdk",
      }),
    );

    client.close();
    await server.close();
  });

  test("responds to daemon healthchecks without plugin code", async () => {
    const server = await startServer(async (socket, request) => {
      if (request.method === "hello") {
        socket.write(`${JSON.stringify(response(request.id, { ok: true }))}\n`);
        socket.write(
          `${JSON.stringify({
            jsonrpc: "2.0",
            id: 100,
            method: "attn.health",
            params: { now: "2026-05-22T00:00:00Z" },
          })}\n`,
        );
      }
    });

    const client = new AttnPluginClient({
      socketPath: server.socketPath,
      name: "sdk-health",
      version: "0.1.0",
    });

    await client.connect();
    await waitFor(() => server.responses.length === 1);

    expect(server.responses[0]).toEqual(response(100, { ok: true }));

    client.close();
    await server.close();
  });

  test("routes hook surfaces without requiring a result payload", async () => {
    const seen: WorktreeAfterCreateParams[] = [];
    const server = await startServer(async (socket, request) => {
      if (request.method === "hello") {
        socket.write(`${JSON.stringify(response(request.id, { ok: true }))}\n`);
        socket.write(
          `${JSON.stringify({
            jsonrpc: "2.0",
            id: 100,
            method: "worktree.after_create",
            params: {
              main_repo: "/repo",
              path: "/repo/.worktrees/feature-sdk",
              branch: "feature/sdk",
            },
          })}\n`,
        );
      }
    });

    const client = new AttnPluginClient({
      socketPath: server.socketPath,
      name: "sdk-hooks",
      version: "0.1.0",
    });
    client.handle<"worktree.after_create">("worktree.after_create", async (params) => {
      seen.push(params);
    });

    await client.connect();
    await waitFor(() => server.responses.length === 1);

    expect(seen).toEqual([
      {
        main_repo: "/repo",
        path: "/repo/.worktrees/feature-sdk",
        branch: "feature/sdk",
      },
    ]);
    expect(server.responses[0]).toEqual({
      jsonrpc: "2.0",
      id: 100,
    });

    client.close();
    await server.close();
  });

});

async function startServer(
  onRequest: (socket: Socket, request: JsonRpcMessage) => Promise<void> | void,
): Promise<{
  socketPath: string;
  requests: JsonRpcMessage[];
  responses: JsonRpcMessage[];
  close: () => Promise<void>;
}> {
  const root = await mkdtemp(join(tmpdir(), "attn-plugin-sdk-"));
  tempRoots.push(root);
  const socketPath = join(root, "plugin.sock");
  const requests: JsonRpcMessage[] = [];
  const responses: JsonRpcMessage[] = [];

  const server = createServer((socket) => {
    let buffer = "";
    socket.setEncoding("utf8");
    socket.on("data", async (chunk) => {
      buffer += chunk;
      for (;;) {
        const newline = buffer.indexOf("\n");
        if (newline === -1) {
          return;
        }
        const line = buffer.slice(0, newline).trim();
        buffer = buffer.slice(newline + 1);
        if (line === "") {
          continue;
        }
        const message = JSON.parse(line) as JsonRpcMessage;
        if (message.method) {
          requests.push(message);
          await onRequest(socket, message);
          continue;
        }
        responses.push(message);
      }
    });
  });

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(socketPath, () => resolve());
  });

  return {
    socketPath,
    requests,
    responses,
    close: () =>
      new Promise<void>((resolve, reject) => {
        server.close((error) => {
          if (error) {
            reject(error);
            return;
          }
          resolve();
        });
      }),
  };
}

function response(id: number, result: unknown): JsonRpcMessage {
  return {
    jsonrpc: "2.0",
    id,
    result,
  };
}

async function waitFor(predicate: () => boolean): Promise<void> {
  const deadline = Date.now() + 2_000;
  while (Date.now() < deadline) {
    if (predicate()) {
      return;
    }
    await Bun.sleep(10);
  }
  throw new Error("timed out waiting for condition");
}

function restoreEnv(name: "ATTN_SOCKET_PATH" | "ATTN_PLUGIN_NAME", value: string | undefined): void {
  if (value === undefined) {
    delete process.env[name];
    return;
  }
  process.env[name] = value;
}

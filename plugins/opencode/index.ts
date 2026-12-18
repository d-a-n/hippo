/**
 * Hippo plugin for OpenCode.
 *
 * Injects the Hippo MCP bridge into config. Session brief / capture use the
 * Hippo REST hooks API when session hooks are available on the host.
 * Soft-fails when the daemon is down.
 */

const DEFAULT_URL = "http://127.0.0.1:8765";

function hippoUrl(): string {
  return (process.env.HIPPO_URL || DEFAULT_URL).replace(/\/$/, "");
}

function hippoBin(): string {
  return process.env.HIPPO_BIN || "hippo";
}

function projectFromDir(dir?: string): string | undefined {
  if (!dir) return undefined;
  const parts = dir.replace(/\\/g, "/").split("/").filter(Boolean);
  return parts[parts.length - 1];
}

function formatBrief(brief: any): string {
  const parts = ["# Hippo session brief"];
  for (const key of ["standards", "recent_decisions", "gotchas", "notes"]) {
    const arr = brief?.[key];
    if (!Array.isArray(arr) || arr.length === 0) continue;
    parts.push(`\n## ${key}`);
    for (const item of arr.slice(0, 8)) {
      const title = item?.title || item?.name || "(item)";
      const body = String(item?.body || "").slice(0, 240);
      parts.push(body ? `- **${title}**: ${body}` : `- ${title}`);
    }
  }
  if (parts.length === 1) {
    parts.push(
      "\n(No active standards/decisions/gotchas yet — use memory_record as you learn.)",
    );
  }
  return parts.join("\n");
}

async function postJson(path: string, body: unknown): Promise<any | null> {
  try {
    const resp = await fetch(`${hippoUrl()}${path}`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(8000),
    });
    if (!resp.ok) return null;
    return await resp.json();
  } catch {
    return null;
  }
}

function injectMcp(config: any) {
  if (!config) return;
  const server = {
    type: "local",
    command: [hippoBin(), "mcp-bridge", "--url", hippoUrl()],
  };
  if (config.mcp && typeof config.mcp === "object") {
    if (config.mcp.servers && typeof config.mcp.servers === "object") {
      config.mcp.servers.hippo = { ...(config.mcp.servers.hippo || {}), ...server };
    } else {
      config.mcp.hippo = { ...(config.mcp.hippo || {}), ...server };
    }
  } else {
    config.mcp = { servers: { hippo: server } };
  }
}

async function wireSessionHooks(ctx: any) {
  const claimed = new Set<string>();
  const hook = ctx?.session?.hook?.bind(ctx.session);
  if (typeof hook !== "function") return;

  const onContext = async (event: any) => {
    const sessionID = event?.sessionID;
    if (!sessionID || claimed.has(`brief:${sessionID}`)) return;
    claimed.add(`brief:${sessionID}`);
    const directory = ctx.location?.directory;
    const project = projectFromDir(directory);
    const brief = await postJson("/api/v1/hooks/session-start", { project });
    if (brief) {
      event.system = event.system || [];
      event.system.push(formatBrief(brief));
    }
  };

  const onIdle = async (event: any) => {
    const sessionID = event?.sessionID || "unknown";
    const directory = ctx.location?.directory;
    const project = projectFromDir(directory);
    await postJson("/api/v1/hooks/session-end", {
      idempotency_key: `hook-opencode-${sessionID}-${Date.now()}`,
      source: "coding_agent",
      body: event?.summary || event?.text || "(opencode session)",
      summary: "opencode session-end",
      agent: "opencode",
      project,
      extract_now: false,
    });
  };

  try {
    await hook("context", onContext);
  } catch {
    /* host without this hook */
  }
  try {
    await hook("idle", onIdle);
  } catch {
    /* host without this hook */
  }
}

/**
 * Default export works as a plain OpenCode plugin object.
 * Hosts that use `Plugin.define` can wrap this the same way.
 */
export default {
  id: "hippo",
  config: async (config: any) => {
    injectMcp(config);
  },
  setup: async (ctx: any) => {
    await wireSessionHooks(ctx);
  },
};

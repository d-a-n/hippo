/**
 * Hippo extension for Pi (and OMP when loaded as an extension).
 *
 * - Injects a session brief on the first agent turn
 * - Captures an episode on session shutdown
 * - Registers the Hippo MCP bridge for the session
 *
 * Requires a running `hippo serve` (default http://127.0.0.1:8765).
 * Soft-fails when the daemon is unreachable.
 */

type ExtensionAPI = {
  on: (event: string, handler: (...args: any[]) => any) => void;
  registerMcpServer?: (name: string, config: Record<string, unknown>) => void;
  exec?: (
    cmd: string,
    args: string[],
  ) => Promise<{ stdout: string; stderr: string; code: number }>;
};

const DEFAULT_URL = "http://127.0.0.1:8765";

function hippoUrl(): string {
  return (process.env.HIPPO_URL || DEFAULT_URL).replace(/\/$/, "");
}

function hippoBin(): string {
  return process.env.HIPPO_BIN || "hippo";
}

function projectFromCwd(cwd?: string): string | undefined {
  if (!cwd) return undefined;
  const parts = cwd.replace(/\\/g, "/").split("/").filter(Boolean);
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

export default function (pi: ExtensionAPI) {
  let briefInjected = false;

  if (typeof pi.registerMcpServer === "function") {
    try {
      pi.registerMcpServer("hippo", {
        command: hippoBin(),
        args: ["mcp-bridge", "--url", hippoUrl()],
        description:
          "Hippo long-term memory — recall, decisions, gotchas, standards, record, dream",
      });
    } catch {
      // MCP may already be configured via mcp.json
    }
  }

  pi.on("before_agent_start", async (event: any, ctx: any) => {
    if (briefInjected || event?.messageType === "custom") return;
    briefInjected = true;
    const project =
      projectFromCwd(event?.systemPromptOptions?.cwd || ctx?.cwd) ||
      projectFromCwd(process.cwd());
    const brief = await postJson("/api/v1/hooks/session-start", { project });
    if (!brief) {
      return {
        message: {
          customType: "hippo",
          content:
            "hippo: daemon unreachable — start with `hippo serve` (memory tools need the daemon).",
          display: true,
        },
      };
    }
    return {
      message: {
        customType: "hippo",
        content: formatBrief(brief),
        display: true,
      },
    };
  });

  const capture = async (_event: any, ctx: any) => {
    const project = projectFromCwd(ctx?.cwd) || projectFromCwd(process.cwd());
    let body = "";
    try {
      const entries = ctx?.sessionManager?.getEntries?.() || [];
      const texts: string[] = [];
      for (const entry of entries.slice(-40)) {
        if (entry?.type !== "message") continue;
        const role = entry.message?.role;
        if (role !== "user" && role !== "assistant") continue;
        const content = entry.message?.content;
        if (typeof content === "string") texts.push(`${role}: ${content}`);
        else if (Array.isArray(content)) {
          const t = content
            .filter((c: any) => c?.type === "text")
            .map((c: any) => c.text)
            .join("\n");
          if (t) texts.push(`${role}: ${t}`);
        }
      }
      body = texts.join("\n\n").slice(0, 8000);
    } catch {
      body = "";
    }
    await postJson("/api/v1/hooks/session-end", {
      idempotency_key: `hook-pi-${Date.now()}`,
      source: "coding_agent",
      body: body || "(empty session)",
      summary: "pi session-end",
      agent: "pi",
      project,
      extract_now: false,
    });
  };

  pi.on("session_shutdown", capture);
  pi.on("agent_end", async (event: any, ctx: any) => {
    // Lightweight mid-session breadcrumb only when the run looks final.
    if (event?.willContinue) return;
  });
}

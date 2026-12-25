import type { ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import type { PanelState } from "../core/src/mirrors.ts";

export function promptQuery(prompt: string, token: string) {
  const text = prompt.replaceAll(token, "[redacted]").trim();

  // The Host counts Unicode scalars, not UTF-16 code units.
  return text.match(/^.{0,512}/su)?.[0];
}

export function contextMessage(content: string) {
  return { message: { customType: "athanor.context", content, display: false } };
}

export function showStatus(ctx: ExtensionContext, panel: PanelState<string>) {
  switch (panel.state) {
    case "Idle": return ctx.ui.setStatus("athanor", undefined);
    case "Loading": return ctx.ui.setStatus("athanor", "Preparing House context");
    case "Live": return ctx.ui.setStatus("athanor", `Athanor: ${panel.value}`);
    case "Failed": return ctx.ui.setStatus("athanor", panel.reason);
  }
}

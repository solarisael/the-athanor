// Shared pi-tui node acquisition and builders for Athanor message renderers.
//
// Inside the compiled OMP binary, `omp:legacy-pi-shim` rewrites static literal
// `import("@oh-my-pi/pi-tui")` calls to OMP's bundled reactive TUI module.
// When loaded through `installed-loader.ts` (dynamic import of index.ts), the
// loader acquires `@oh-my-pi/pi-tui` first and hands it here via `setPiTui`.
// Outside OMP (plain `bun test` without node_modules), `loadPiTui` settles to
// null and renderers fall back to plain ANSI rows with the same structure.

export type TspTone =
  | "neutral"
  | "accent"
  | "info"
  | "success"
  | "warning"
  | "error"
  | "pending"
  | "muted"
  | "user";

export type TspStatus = "pending" | "running" | "done" | "error" | "cancelled";

export type TspSpan =
  | string
  | {
    t: string;
    s?: string;
    href?: string;
    title?: string;
  };

export type TspSpans = string | TspSpan[];

export type TspKvItem = {
  k: TspSpans;
  v: TspSpans;
};

export type TuiNodeFactory = (kind: string, props: Record<string, unknown>) => unknown;

export type PiTuiModule = {
  jsx: TuiNodeFactory;
  isUiNode?: (value: unknown) => boolean;
};

export type RendererTheme = {
  fg?: (color: string, text: string) => string;
  status?: Partial<Record<"pending" | "running" | "success" | "error" | "warning", string>>;
};

export type CardSpec = {
  head: TspSpans;
  icon?: string;
  meta?: TspSpans;
  tone?: TspTone;
  status?: TspStatus;
  collapsible?: boolean;
  collapsed?: boolean;
  preview?: { lines: number };
  body: BodyBlock[];
};

export type BodyBlock =
  | { kind: "text"; spans: TspSpans }
  | { kind: "md"; text: string }
  | { kind: "kv"; items: TspKvItem[]; layout?: "grid" | "inline" }
  | { kind: "badge"; text: string; tone?: TspTone }
  | { kind: "col"; gap?: "none" | "xs" | "sm" | "md" | "lg"; children: BodyBlock[] };

let activePiTui: PiTuiModule | null = null;
let pendingLoad: Promise<PiTuiModule | null> | null = null;

function isPiTuiModule(value: unknown): value is PiTuiModule {
  return Boolean(value && typeof value === "object" && typeof (value as PiTuiModule).jsx === "function");
}

/** Register an already-loaded `@oh-my-pi/pi-tui` module (e.g. from installed-loader or tests). */
export function setPiTui(tui: unknown): void {
  if (isPiTuiModule(tui)) activePiTui = tui;
}

/** Current `@oh-my-pi/pi-tui` module, or null outside the compiled OMP runtime. */
export function currentPiTui(): PiTuiModule | null {
  return activePiTui;
}

/** Load OMP's bundled `@oh-my-pi/pi-tui` once via literal specifier so OMP's shim rewrites it. */
export function loadPiTui(): Promise<PiTuiModule | null> {
  if (activePiTui) return Promise.resolve(activePiTui);
  if (pendingLoad) return pendingLoad;

  pendingLoad = (async () => {
    try {
      const mod = await import("@oh-my-pi/pi-tui");

      if (isPiTuiModule(mod)) {
        activePiTui = mod;
        return mod;
      }
      return null;
    } catch {
      // Expected outside the compiled OMP binary (e.g. standalone `bun test`
      // without node_modules); callers fall back to plain rows rendering.
      return null;
    } finally {
      pendingLoad = null;
    }
  })();

  return pendingLoad;
}

/** Test seam: clear cached pi-tui module state. */
export function resetPiTui(): void {
  activePiTui = null;
  pendingLoad = null;
}

function buildBlock(h: TuiNodeFactory, block: BodyBlock): unknown {
  if (block.kind === "text") {
    return typeof block.spans === "string"
      ? h("text", { text: block.spans })
      : h("text", { spans: block.spans });
  }
  if (block.kind === "md") return h("md", { text: block.text });
  if (block.kind === "kv") {
    return h("kv", {
      items: block.items,
      ...(block.layout ? { layout: block.layout } : {}),
    });
  }
  if (block.kind === "badge") {
    return h("badge", {
      text: block.text,
      ...(block.tone ? { tone: block.tone } : {}),
    });
  }

  return h("col", {
    ...(block.gap ? { gap: block.gap } : {}),
    children: block.children.map((child) => buildBlock(h, child)),
  });
}

function spanText(spans: TspSpans | undefined): string {
  if (!spans) return "";
  if (typeof spans === "string") return spans;
  return spans.map((part) => (typeof part === "string" ? part : part.t)).join("");
}

function blockRows(block: BodyBlock): string[] {
  if (block.kind === "text") {
    const text = spanText(block.spans);

    return text ? text.split(/\r?\n/) : [];
  }
  if (block.kind === "md") {
    return block.text ? block.text.split(/\r?\n/) : [];
  }
  if (block.kind === "badge") return [`[${block.text}]`];
  if (block.kind === "col") return block.children.flatMap(blockRows);

  if (block.layout === "inline") {
    const parts = block.items
      .map((item) => `${spanText(item.k)} ${spanText(item.v)}`.trim())
      .filter(Boolean);

    return parts.length ? [parts.join(" · ")] : [];
  }

  const keyWidth = block.items.reduce((max, item) => Math.max(max, spanText(item.k).length), 0);

  return block.items.map((item) => {
    const key = spanText(item.k).padEnd(keyWidth);

    return `${key}  ${spanText(item.v)}`;
  });
}

function toneColor(tone: TspTone | undefined): string {
  if (tone === "error") return "error";
  if (tone === "warning") return "warning";
  if (tone === "success") return "success";
  if (tone === "muted") return "muted";
  if (tone === "user" || tone === "accent" || tone === "info") return "accent";
  return "borderMuted";
}

function paint(theme: RendererTheme | undefined, color: string, value: string): string {
  return theme?.fg ? theme.fg(color, value) : value;
}

function renderFallbackRows(spec: CardSpec, theme: RendererTheme | undefined): { render(width: number): string[] } {
  const title = spanText(spec.head);
  const meta = spanText(spec.meta);
  const headerColor = toneColor(spec.tone);
  const headerText = meta ? `${title} · ${meta}` : title;
  const bodyLines = spec.body.flatMap(blockRows);
  const collapsed = Boolean(spec.collapsible && spec.collapsed);
  const previewLimit = spec.preview?.lines ?? 0;

  let visible = bodyLines;
  let hidden = 0;

  if (collapsed) {
    visible = previewLimit > 0 ? bodyLines.slice(0, previewLimit) : [];
    hidden = Math.max(0, bodyLines.length - visible.length);
  }

  return {
    render(availableWidth: number): string[] {
      const width = Math.max(24, Math.min(availableWidth || 80, 112));
      const inner = width - 4;
      const chevron = spec.collapsible ? (collapsed ? "▸ " : "▾ ") : "";
      const head = `${chevron}${headerText}`.slice(0, inner);
      const topFill = "─".repeat(Math.max(1, width - head.length - 5));
      const border = (value: string) => paint(theme, headerColor, value);

      const rows = [`${border("╭─ ")}${paint(theme, headerColor, head)}${border(` ${topFill}╮`)}`];

      for (const line of visible) {
        const clipped = line.slice(0, inner);
        const pad = " ".repeat(Math.max(0, inner - clipped.length));
        rows.push(`${border("│ ")}${clipped}${pad}${border(" │")}`);
      }
      if (hidden > 0) {
        const more = `… ${hidden} more line${hidden === 1 ? "" : "s"}`;
        const pad = " ".repeat(Math.max(0, inner - more.length));
        rows.push(`${border("│ ")}${paint(theme, "dim", more)}${pad}${border(" │")}`);
      }

      rows.push(border(`╰${"─".repeat(width - 2)}╯`));
      return rows;
    },
  };
}

/**
 * Render one card spec as a real `@oh-my-pi/pi-tui` node when bundled pi-tui is
 * loaded (native Tern card + native OMP terminal card), or as bordered rows
 * when running without bundled pi-tui.
 */
export function renderCard(spec: CardSpec, theme?: RendererTheme): unknown {
  const tui = currentPiTui();

  if (!tui) return renderFallbackRows(spec, theme);

  const h = tui.jsx;
  const props: Record<string, unknown> = {
    head: spec.head,
    children: spec.body.map((block) => buildBlock(h, block)),
  };

  if (spec.icon) props.icon = spec.icon;
  if (spec.meta) props.meta = spec.meta;
  if (spec.tone) props.tone = spec.tone;
  if (spec.status) props.status = spec.status;
  if (spec.collapsible) props.collapsible = true;
  if (spec.collapsed !== undefined) props.collapsed = spec.collapsed;
  if (spec.preview) props.preview = spec.preview;

  return h("card", props);
}

/**
 * Render the `athanor-activity` below-editor widget as native pi-tui nodes when
 * bundled pi-tui is available, returning null otherwise so callers keep rows.
 */
export function renderActivityWidget(
  identity: string,
  activities: string[],
  warnings: string[],
): unknown | null {
  const tui = currentPiTui();

  if (!tui) return null;

  const h = tui.jsx;
  const hasWarnings = warnings.length > 0;
  const headChildren: unknown[] = [
    h("icon", { name: hasWarnings ? "warn" : "flame", tone: hasWarnings ? "warning" : "accent" }),
    h("text", { spans: [{ t: `The Athanor · ${identity}`, s: hasWarnings ? "warning strong" : "accent strong" }] }),
  ];

  if (activities.length > 0) {
    headChildren.push(h("text", { spans: [{ t: activities.join(" · "), s: "muted" }] }));
  }

  const children: unknown[] = [
    h("row", { gap: "sm", align: "center", wrap: true, children: headChildren }),
  ];

  for (const warning of warnings) {
    children.push(
      h("row", {
        gap: "xs",
        align: "center",
        children: [
          h("icon", { name: "warn", tone: "warning" }),
          h("text", { spans: [{ t: warning, s: "warning" }] }),
        ],
      }),
    );
  }

  return h("col", { gap: "xs", children });
}

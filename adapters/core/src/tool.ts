import type { z } from "zod/v4";

export type Surfaces = { omp: boolean; mcp: boolean; antigravity: boolean };
export const shared: Surfaces = { omp: true, mcp: true, antigravity: false };
export const context: Surfaces = { ...shared, antigravity: true };
export const ompOnly: Surfaces = { ...shared, mcp: false };

// Only immutable commands issued here can skip a second parse at the client edge.
const issued = new WeakSet<object>();

export function isIssued(value: object): boolean {
    return issued.has(value);
}

function freezeTree(root: object): void {
    const seen = new Set<object>([root]);

    // The loop also visits nodes added along the way, each once, so cycles end and depth costs no stack.
    for (const node of seen) {
        for (const child of Object.values(node)) {
            if (typeof child === "object" && child !== null) seen.add(child);
        }

        Object.freeze(node);
    }
}

// Zod types z.strictObject({}) as Record<string, never>, which would forbid the tags too.
type Command<T, S extends z.ZodObject> = T & (string extends keyof z.output<S> ? unknown : z.output<S>);

export function tool<const T extends { type: string; action?: string }, S extends z.ZodObject>(
    name: string, description: string, surfaces: Surfaces, tags: T, input: S,
) {
    const commands = new WeakMap<object, Command<T, S>>();
    const schema = input.check(({ value, issues }) => {
        if (issues.length) return;

        const command = { ...tags, ...value } as Command<T, S>;
        freezeTree(command);
        issued.add(command);
        commands.set(value, command);
    });

    function command(parsed: unknown) {
        const result = typeof parsed === "object" && parsed !== null && commands.get(parsed);

        if (!result) throw new Error(`Expected validated ${name} arguments`);

        return result;
    }

    return { name, description, surfaces, tags, schema, command };
}

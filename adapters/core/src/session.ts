// One room and one House session for a harness process, resolved the way an
// OMP spirit session resolves its home.
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { roomContext, type RoomContext } from "../../omp/house-proof/room.ts";
import { registerTopLevelSession } from "../../omp/house-proof/top-level-session-fence.ts";
import { errorText, resolveHostEnvironment, StartupRefusal } from "./env.ts";

export type ToolContext = {
  cwd: string;
  sessionId: string;
  hasUI: false;
  ui: { notify(): void; setStatus(): void; setWidget(): void };
};

export type HouseSession = {
  session: string;
  room: RoomContext;
  instructions: string | undefined;
};

export type HouseSessionOptions = {
  // Names the minted session `<sessionPrefix>-<uuid>`. Default "mcp".
  sessionPrefix?: string;
  // A session the harness already owns. It wins over sessionPrefix.
  sessionId?: string;
  log?: (message: string) => void;
};

// The ctx each House tool reads, and nothing more:
// - cwd: with no attachment, roomContext resolves homeLaunchContext(ctx.cwd) (room.ts).
// - sessionId: hostSessionIdentity (host.ts); session.ts conversationKey falls
//   back to it when there is no session file.
// - hasUI false and a silent ui: feedbackUi (feedback.ts) and every ctx.ui?.notify?.().
// No sessionManager, agent, models or modelRegistry. The tools that need them
// are excluded from house-mcp; parentContextRequest (recall.ts) sees a
// top-level agent, and orihon sends no judgment credential.
export function toolContext(roomDir: string, session: string): ToolContext {
  return {
    cwd: roomDir,
    sessionId: session,
    hasUI: false,
    ui: { notify() {}, setStatus() {}, setWidget() {} },
  };
}

// room.ts reads ATHANOR_CLIENT_ROOM_DIR first and throws when it names no
// provisioned room; without it, the launch directory must be a room.
export function resolveRoom(session: string, cwd: string = process.cwd()): RoomContext {
  const bound = process.env.ATHANOR_CLIENT_ROOM_DIR;
  let context: RoomContext | null;

  try {
    context = roomContext(toolContext(cwd, session));
  } catch (error) {
    throw new StartupRefusal(bound ? `ATHANOR_CLIENT_ROOM_DIR=${bound}: ${errorText(error)}` : errorText(error));
  }

  if (!context) {
    throw new StartupRefusal(
      `no room resolves from ${cwd}. Set ATHANOR_CLIENT_ROOM_DIR to a provisioned room directory, or launch the server inside one.`,
    );
  }

  return context;
}

export function readOrgans(houseDir: string, log?: (message: string) => void): string | undefined {
  const file = path.join(houseDir, "ORGANS.md");
  let text: string;

  try {
    text = readFileSync(file, "utf8");
  } catch (error) {
    log?.(`starting without instructions: ${file} is unreadable (${errorText(error)})`);

    return undefined;
  }

  if (!text.trim()) {
    log?.(`starting without instructions: ${file} is empty`);

    return undefined;
  }

  return text;
}

/** Resolves the Host keys and the room, and names this process's session. */
export function openHouseSession(cwd: string = process.cwd(), options: HouseSessionOptions = {}): HouseSession {
  const host = resolveHostEnvironment();

  if (host.set.length) options.log?.(`set ${host.set.join(", ")} from ${host.source}`);

  const session = options.sessionId ?? `${options.sessionPrefix ?? "mcp"}-${randomUUID()}`;
  const room = resolveRoom(session, cwd);

  // OMP adopts each spirit session as its room's top-level session on
  // session_start (adapters/omp/index.ts). Docket writes and Presence close require it.
  registerTopLevelSession(room.room, session);

  return { session, room, instructions: readOrgans(room.houseDir, options.log) };
}

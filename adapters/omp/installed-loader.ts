import { createHash } from "node:crypto";
import { existsSync, lstatSync, readFileSync, realpathSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

type ClientRoom = {
  spirit: string;
};

type ClientProjection = {
  houseId: string;
  hostToken: string;
  stateRoot: string;
  hostUrl: string;
  defaultRoom: string;
  rooms: Record<string, ClientRoom>;
};


type LoaderOptions = {
  programRoot?: string;
  userProfile?: string;
  env?: NodeJS.ProcessEnv;
  healthProbe?: (endpoint: string, expectedHostApi: number) => Promise<boolean>;
  /** Host watch period; default HOST_WATCH_INTERVAL_MS. */
  watchIntervalMs?: number;
  /** Aborting stops the Host watch. */
  signal?: AbortSignal;
};
type NativePointer = {
  version: string;
};


type Compatibility = {
  hostApi: number;
  substrateApi: number;
  deliveryApi: number;
  schemaVersion: number;
};

type ComponentPointer = {
  format: 1;
  releaseId: string;
  previousReleaseId: string | null;
};

type ComponentArtifact = {
  path: string;
  sha256: string;
  size: number;
};

type ComponentManifest = {
  format: 1;
  component: "omp-adapter";
  version: string;
  releaseId: string;
  compatibility: Compatibility;
  artifacts: ComponentArtifact[];
};

function requiredText(value: unknown, field: string): string {
  const text = String(value ?? "").trim();
  if (!text) throw new Error(`installed Athanor client projection has no ${field}`);
  return text;
}

function exactObject(
  value: unknown,
  label: string,
  requiredFields: readonly string[],
  optionalFields: readonly string[] = [],
): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`installed Athanor ${label} must be an object`);
  }
  const source = value as Record<string, unknown>;
  for (const field of requiredFields) {
    if (!Object.hasOwn(source, field)) {
      throw new Error(`installed Athanor ${label} has no ${field}`);
    }
  }
  const allowed = new Set([...requiredFields, ...optionalFields]);
  const unknown = Object.keys(source).find((field) => !allowed.has(field));
  if (unknown) {
    throw new Error(`installed Athanor ${label} has unknown field ${unknown}`);
  }
  return source;
}

type PhysicalDirectory = {
  logical: string;
  physical: string;
};

function isWithinPhysicalRoot(root: string, candidate: string): boolean {
  const relative = path.relative(root, candidate);
  return relative === ""
    || (!path.isAbsolute(relative) && relative !== ".." && !relative.startsWith(`..${path.sep}`));
}

function physicalDirectory(
  directory: string,
  label: string,
  parent?: PhysicalDirectory,
): PhysicalDirectory {
  const logical = path.resolve(directory);
  let status;
  try {
    status = lstatSync(logical);
  } catch (error) {
    throw new Error(`installed Athanor ${label} could not be inspected: ${String(error)}`);
  }
  if (status.isSymbolicLink() || !status.isDirectory()) {
    throw new Error(
      `installed Athanor ${label} must be a physical directory; symbolic links, junctions, and reparse points are refused`,
    );
  }
  let physical: string;
  try {
    physical = realpathSync(logical);
  } catch (error) {
    throw new Error(`installed Athanor ${label} physical path could not be resolved: ${String(error)}`);
  }
  if (parent && !isWithinPhysicalRoot(parent.physical, physical)) {
    throw new Error(`installed Athanor ${label} escapes its physical root`);
  }
  return { logical, physical };
}

function directoryWithin(
  root: PhysicalDirectory,
  parts: readonly string[],
  label: string,
  cache: Map<string, PhysicalDirectory> = new Map([[root.logical, root]]),
): PhysicalDirectory {
  let current = root;
  for (const part of parts) {
    const logical = path.join(current.logical, part);
    const cached = cache.get(logical);
    if (cached) {
      current = cached;
      continue;
    }
    current = physicalDirectory(logical, `${label} ancestor ${part}`, current);
    if (!isWithinPhysicalRoot(root.physical, current.physical)) {
      throw new Error(`installed Athanor ${label} ancestor ${part} escapes its physical root`);
    }
    cache.set(logical, current);
  }
  return current;
}

function regularFileWithin(
  root: PhysicalDirectory,
  relativePath: string,
  label: string,
  cache?: Map<string, PhysicalDirectory>,
): string {
  const parts = relativePath.split("/");
  const parent = directoryWithin(root, parts.slice(0, -1), label, cache);
  const file = path.join(parent.logical, parts.at(-1)!);
  let status;
  try {
    status = lstatSync(file);
  } catch (error) {
    throw new Error(`installed Athanor ${label} is missing or invalid: ${String(error)}`);
  }
  if (status.isSymbolicLink() || !status.isFile()) {
    throw new Error(
      `installed Athanor ${label} must be a regular physical file; symbolic links, junctions, and reparse points are refused`,
    );
  }
  let physical: string;
  try {
    physical = realpathSync(file);
  } catch (error) {
    throw new Error(`installed Athanor ${label} physical path could not be resolved: ${String(error)}`);
  }
  if (!isWithinPhysicalRoot(root.physical, physical)) {
    throw new Error(`installed Athanor ${label} escapes its physical root`);
  }
  return physical;
}

function readJson(file: string, label: string): unknown {
  let text: string;
  try {
    text = readFileSync(file, "utf8");
  } catch (error) {
    throw new Error(`installed Athanor ${label} could not be read: ${String(error)}`);
  }
  try {
    return JSON.parse(text);
  } catch (error) {
    throw new Error(`installed Athanor ${label} is not valid JSON: ${String(error)}`);
  }
}

function unsignedInteger(value: unknown, field: string): number {
  if (!Number.isSafeInteger(value) || Number(value) < 0) {
    throw new Error(`installed Athanor ${field} must be a nonnegative integer`);
  }
  return Number(value);
}

function unsigned32(value: unknown, field: string): number {
  const integer = unsignedInteger(value, field);
  if (integer > 0xffff_ffff) {
    throw new Error(`installed Athanor ${field} must be an unsigned 32-bit integer`);
  }
  return integer;
}

function safeVersion(value: unknown, field: string): string {
  if (typeof value !== "string"
    || value.length === 0
    || value.length > 128
    || !/^[0-9A-Za-z][0-9A-Za-z.+-]*$/.test(value)
    || value.includes("..")) {
    throw new Error(`installed Athanor ${field} is unsafe`);
  }
  return value;
}

function safeReleaseId(value: unknown, field: string): string {
  if (typeof value !== "string" || value.length < 66) {
    throw new Error(`installed Athanor ${field} is unsafe`);
  }
  const separator = value.length - 65;
  if (value[separator] !== "-" || !/^[0-9a-f]{64}$/.test(value.slice(separator + 1))) {
    throw new Error(`installed Athanor ${field} is unsafe`);
  }
  safeVersion(value.slice(0, separator), field);
  return value;
}

function asciiLower(value: string): string {
  return value.replace(/[A-Z]/g, (character) => character.toLowerCase());
}

function parseNativePointer(value: unknown): NativePointer {
  const source = exactObject(
    value,
    "current release pointer",
    ["version"],
    ["previousVersion", "rollbackBackup"],
  );
  const version = safeVersion(source.version, "current release version");
  if (source.previousVersion !== undefined && source.previousVersion !== null) {
    const previousVersion = safeVersion(source.previousVersion, "current release previousVersion");
    if (previousVersion === version) {
      throw new Error("installed Athanor current release pointer cannot name its active version as previous");
    }
  }
  if (source.rollbackBackup !== undefined
    && source.rollbackBackup !== null
    && typeof source.rollbackBackup !== "string") {
    throw new Error("installed Athanor current release rollbackBackup must be a string or null");
  }
  return { version };
}

function parsePointer(value: unknown): ComponentPointer {
  const source = exactObject(value, "OMP adapter pointer", ["format", "releaseId", "previousReleaseId"]);
  if (source.format !== 1) {
    throw new Error("installed Athanor OMP adapter pointer format is unsupported");
  }
  const releaseId = safeReleaseId(source.releaseId, "OMP adapter pointer releaseId");
  let previousReleaseId: string | null = null;
  if (source.previousReleaseId !== null) {
    previousReleaseId = safeReleaseId(source.previousReleaseId, "OMP adapter pointer previousReleaseId");
  }
  if (previousReleaseId === releaseId) {
    throw new Error("installed Athanor OMP adapter pointer cannot name its active release as previous");
  }
  return { format: 1, releaseId, previousReleaseId };
}

function parseCompatibility(value: unknown, label: string): Compatibility {
  const source = exactObject(value, label, ["hostApi", "substrateApi", "deliveryApi", "schemaVersion"]);
  return {
    hostApi: unsigned32(source.hostApi, `${label} hostApi`),
    substrateApi: unsigned32(source.substrateApi, `${label} substrateApi`),
    deliveryApi: unsigned32(source.deliveryApi, `${label} deliveryApi`),
    schemaVersion: unsigned32(source.schemaVersion, `${label} schemaVersion`),
  };
}

function safeArtifactPath(value: unknown, index: number): string {
  const label = `OMP adapter artifact ${index} path`;
  if (typeof value !== "string"
    || value.length === 0
    || value.startsWith("/")
    || value.includes("\\")
    || value.includes(":")
    || value.split("/").some((part) => !part || part === "." || part === "..")) {
    throw new Error(`installed Athanor ${label} is unsafe`);
  }
  return value;
}

function parseComponentManifest(value: unknown): ComponentManifest {
  const source = exactObject(value, "OMP adapter component manifest", [
    "format",
    "component",
    "version",
    "releaseId",
    "compatibility",
    "artifacts",
  ]);
  if (source.format !== 1) {
    throw new Error("installed Athanor OMP adapter component manifest format is unsupported");
  }
  if (source.component !== "omp-adapter") {
    throw new Error("installed Athanor OMP adapter component manifest names an unsupported component");
  }
  const version = safeVersion(source.version, "OMP adapter component version");
  const releaseId = safeReleaseId(source.releaseId, "OMP adapter component releaseId");
  const compatibility = parseCompatibility(
    source.compatibility,
    "OMP adapter component manifest compatibility",
  );
  if (!Array.isArray(source.artifacts)) {
    throw new Error("installed Athanor OMP adapter component manifest artifacts must be an array");
  }
  if (source.artifacts.length === 0) {
    throw new Error("installed Athanor OMP adapter component manifest has no artifacts");
  }
  const seen = new Set<string>();
  const artifacts = source.artifacts.map((value, index) => {
    const artifact = exactObject(value, `OMP adapter artifact ${index}`, ["path", "sha256", "size"]);
    const artifactPath = safeArtifactPath(artifact.path, index);
    const normalizedPath = asciiLower(artifactPath);
    if (seen.has(normalizedPath)) {
      throw new Error(`installed Athanor OMP adapter component manifest has duplicate artifact ${artifactPath}`);
    }
    seen.add(normalizedPath);
    if (typeof artifact.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(artifact.sha256)) {
      throw new Error(`installed Athanor OMP adapter artifact ${artifactPath} has invalid SHA-256`);
    }
    return {
      path: artifactPath,
      sha256: artifact.sha256,
      size: unsignedInteger(artifact.size, `OMP adapter artifact ${artifactPath} size`),
    };
  });
  for (let index = 1; index < artifacts.length; index += 1) {
    if (artifacts[index - 1]!.path > artifacts[index]!.path) {
      throw new Error("installed Athanor OMP adapter component manifest artifacts are not ordinally sorted");
    }
  }
  return {
    format: 1,
    component: "omp-adapter",
    version,
    releaseId,
    compatibility,
    artifacts,
  };
}

function nativeCompatibility(value: unknown, version: string): Compatibility {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("installed Athanor active native release manifest must be an object");
  }
  const source = value as Record<string, unknown>;
  if (source.format !== 1 || source.product !== "the-athanor") {
    throw new Error("installed Athanor active native release manifest identity is invalid");
  }
  const manifestVersion = safeVersion(source.version, "active native release manifest version");
  if (manifestVersion !== version) {
    throw new Error("installed Athanor active native release manifest identity is invalid");
  }
  if (source.platform !== "windows-x64") {
    throw new Error("installed Athanor active native release manifest platform is unsupported");
  }
  if (!source.compatibility || typeof source.compatibility !== "object" || Array.isArray(source.compatibility)) {
    throw new Error("installed Athanor active native release manifest has no compatibility object");
  }
  const compatibility = source.compatibility as Record<string, unknown>;
  return {
    hostApi: unsigned32(compatibility.hostApi, "active native release manifest compatibility hostApi"),
    substrateApi: unsigned32(compatibility.substrateApi, "active native release manifest compatibility substrateApi"),
    deliveryApi: unsigned32(compatibility.deliveryApi, "active native release manifest compatibility deliveryApi"),
    schemaVersion: unsigned32(source.schemaVersion, "active native release manifest schemaVersion"),
  };
}

function canonicalReleaseId(manifest: ComponentManifest): string {
  const lines = [
    "format=1",
    "component=omp-adapter",
    `version=${manifest.version}`,
    `hostApi=${manifest.compatibility.hostApi}`,
    `substrateApi=${manifest.compatibility.substrateApi}`,
    `deliveryApi=${manifest.compatibility.deliveryApi}`,
    `schemaVersion=${manifest.compatibility.schemaVersion}`,
    ...manifest.artifacts.map((artifact) => (
      `artifact=${artifact.path}\t${artifact.sha256}\t${artifact.size}`
    )),
  ];
  const identity = `${lines.join("\n")}\n`;
  return `${manifest.version}-${createHash("sha256").update(identity, "utf8").digest("hex")}`;
}

function verifyArtifacts(root: PhysicalDirectory, manifest: ComponentManifest) {
  const entrypoints = new Set(["index.ts", "hygiene.ts"]);
  const verifiedEntrypoints = new Map<string, string>();
  const directories = new Map<string, PhysicalDirectory>([[root.logical, root]]);
  for (const artifact of manifest.artifacts) {
    const file = regularFileWithin(
      root,
      artifact.path,
      `OMP adapter artifact ${artifact.path}`,
      directories,
    );
    const bytes = readFileSync(file);
    if (bytes.length !== artifact.size) {
      throw new Error(
        `installed Athanor OMP adapter artifact ${artifact.path} size mismatch: expected ${artifact.size}, got ${bytes.length}`,
      );
    }
    const digest = createHash("sha256").update(bytes).digest("hex");
    if (digest !== artifact.sha256) {
      throw new Error(`installed Athanor OMP adapter artifact ${artifact.path} SHA-256 mismatch`);
    }
    if (entrypoints.delete(artifact.path)) verifiedEntrypoints.set(artifact.path, file);
  }
  if (entrypoints.size > 0) {
    throw new Error(
      `installed Athanor OMP adapter component manifest omits entrypoint ${[...entrypoints].sort().join(", ")}`,
    );
  }
  return {
    index: verifiedEntrypoints.get("index.ts")!,
    hygiene: verifiedEntrypoints.get("hygiene.ts")!,
  };
}

function safeRoomKey(value: unknown): string {
  const room = requiredText(value, "room key");
  if (room === "house"
    || !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(room)
    || room.includes("--")) {
    throw new Error("installed Athanor client room key is unsafe");
  }
  return room;
}

function scopedHealthEndpoint(hostUrl: string, room: string): string {
  let url: URL;
  try {
    url = new URL(hostUrl);
  } catch {
    throw new Error("installed Athanor client hostUrl is unsafe");
  }
  if (url.protocol !== "ws:"
    || !["127.0.0.1", "::1", "[::1]", "localhost"].includes(url.hostname)
    || url.username
    || url.password
    || url.search
    || url.hash
    || url.pathname !== "/") {
    throw new Error("installed Athanor client hostUrl must be a loopback WebSocket base");
  }
  url.protocol = "http:";
  url.pathname = `/room/${encodeURIComponent(room)}/health`;
  return url.toString();
}

function parseClientProjection(value: unknown): ClientProjection {
  const source = exactObject(
    value,
    "client projection",
    ["format", "houseId", "hostToken", "stateRoot", "hostUrl", "defaultRoom", "rooms"],
  );
  if (source.format !== 2) throw new Error("installed Athanor client projection format is unsupported");
  const defaultRoom = safeRoomKey(source.defaultRoom);
  if (!source.rooms || typeof source.rooms !== "object" || Array.isArray(source.rooms)) {
    throw new Error("installed Athanor client projection rooms must be an object");
  }
  const roomsSource = source.rooms as Record<string, unknown>;
  const rooms: Record<string, ClientRoom> = {};
  for (const [room, identity] of Object.entries(roomsSource)) {
    const key = safeRoomKey(room);
    const identitySource = exactObject(identity, `client projection room ${key}`, ["spirit"]);
    rooms[key] = { spirit: requiredText(identitySource.spirit, `room ${key} spirit`) };
  }
  if (!Object.hasOwn(rooms, defaultRoom)) {
    throw new Error("installed Athanor client defaultRoom has no room identity");
  }
  const hostUrl = requiredText(source.hostUrl, "hostUrl");
  scopedHealthEndpoint(hostUrl, defaultRoom);
  const stateRoot = requiredText(source.stateRoot, "stateRoot");
  if (!path.isAbsolute(stateRoot)) {
    throw new Error("installed Athanor client stateRoot must be absolute");
  }
  return {
    houseId: requiredText(source.houseId, "houseId"),
    hostToken: requiredText(source.hostToken, "hostToken"),
    stateRoot,
    hostUrl,
    defaultRoom,
    rooms,
  };
}

function readClientProjection(userProfilePath: string): ClientProjection {
  const userProfile = physicalDirectory(userProfilePath, "operator profile root");
  return parseClientProjection(readJson(
    regularFileWithin(
      userProfile,
      ".omp/agent/athanor/client.json",
      "client projection",
    ),
    "client projection",
  ));
}

const HEALTH_REQUEST_TIMEOUT_MS = 500;
const HOST_WATCH_INTERVAL_MS = 30_000;

class HostApiMismatch extends Error {}

async function defaultHealthProbe(endpoint: string, expectedHostApi: number): Promise<boolean> {
  try {
    const response = await fetch(endpoint, {
      signal: AbortSignal.timeout(HEALTH_REQUEST_TIMEOUT_MS),
    });
    if (!response.ok) return false;
    const body = await response.json() as Record<string, unknown>;
    const hostApi = body.hostApi ?? 1;
    if (hostApi !== expectedHostApi) {
      throw new HostApiMismatch(
        `Athanor Host API mismatch at ${endpoint}: running ${hostApi}, selected release requires ${expectedHostApi}. Restart the matching native release.`,
      );
    }
    const url = new URL(endpoint);
    const route = url.pathname.slice(0, -"/health".length);
    return body.status === "ok"
      && body.websocket_path === `${route}/athanor/v1/ws`;
  } catch (error) {
    if (error instanceof HostApiMismatch) throw error;
    return false;
  }
}

function watchScopedHost(endpoint: string, expectedHostApi: number, options: LoaderOptions, lost: boolean): void {
  const probe = options.healthProbe ?? defaultHealthProbe;
  const intervalMs = options.watchIntervalMs ?? HOST_WATCH_INTERVAL_MS;
  let busy = false;
  const tick = async () => {
    if (busy) return;
    busy = true;
    try {
      if (await probe(endpoint, expectedHostApi)) {
        if (lost) console.warn(`Athanor Host answers scoped health again at ${endpoint}.`);
        lost = false;
        return;
      }
      if (!lost) console.warn(`Athanor Host is not running at ${endpoint}. Start the Athanor.`);
      lost = true;
    } catch (error) {
      console.warn(error instanceof Error ? error.message : String(error));
      lost = true;
    } finally {
      busy = false;
    }
  };
  const interval = setInterval(() => { void tick(); }, intervalMs);
  interval.unref();
  options.signal?.addEventListener("abort", () => clearInterval(interval), { once: true });
}

function setUnlessConfigured(env: NodeJS.ProcessEnv, key: string, value: string): boolean {
  if (String(env[key] ?? "").trim()) return false;
  env[key] = value;
  return true;
}

export function configureInstalledAthanor(options: LoaderOptions = {}) {
  const env = options.env ?? process.env;
  const loaderDir = path.dirname(fileURLToPath(import.meta.url));
  const programRoot = physicalDirectory(
    options.programRoot ?? path.join(loaderDir, ".."),
    "program root",
  );
  const userProfilePath = path.resolve(options.userProfile ?? requiredText(env.USERPROFILE, "USERPROFILE"));
  const current = parseNativePointer(readJson(
    regularFileWithin(programRoot, "current.json", "current release pointer"),
    "current release pointer",
  ));
  const version = current.version;
  const nativeRoot = directoryWithin(
    programRoot,
    ["versions", version],
    "active native release",
  );
  const nativeManifest = readJson(
    regularFileWithin(nativeRoot, "release-manifest.json", "active native release manifest"),
    "active native release manifest",
  );
  const native = nativeCompatibility(nativeManifest, version);

  const componentRoot = directoryWithin(
    programRoot,
    ["components", "omp-adapter"],
    "OMP adapter component root",
  );
  const pointer = parsePointer(readJson(
    regularFileWithin(componentRoot, "current.json", "OMP adapter pointer"),
    "OMP adapter pointer",
  ));
  const releaseRoot = directoryWithin(
    componentRoot,
    ["versions", pointer.releaseId],
    "OMP adapter release",
  );
  const manifest = parseComponentManifest(readJson(
    regularFileWithin(releaseRoot, "component-manifest.json", "OMP adapter component manifest"),
    "OMP adapter component manifest",
  ));
  if (manifest.releaseId !== pointer.releaseId) {
    throw new Error("installed Athanor OMP adapter component manifest releaseId does not match its pointer");
  }
  for (const field of ["hostApi", "substrateApi", "deliveryApi", "schemaVersion"] as const) {
    if (manifest.compatibility[field] !== native[field]) {
      throw new Error(
        `installed Athanor OMP adapter ${field} mismatch: component ${manifest.compatibility[field]}, native ${native[field]}`,
      );
    }
  }
  const expectedReleaseId = canonicalReleaseId(manifest);
  if (manifest.releaseId !== expectedReleaseId) {
    throw new Error(
      `installed Athanor OMP adapter releaseId mismatch: expected ${expectedReleaseId}, got ${manifest.releaseId}`,
    );
  }
  const entrypoints = verifyArtifacts(releaseRoot, manifest);

  const client = readClientProjection(userProfilePath);
  // The keys this loader projected, as opposed to keys the operator set. Only
  // these may be refreshed from the client projection on a later reconnect.
  const projected: string[] = [];
  for (const [key, value] of [
    ["ATHANOR_STATE_DIR", client.stateRoot],
    ["ATHANOR_HOST_HOUSE_ID", client.houseId],
    ["ATHANOR_HOST_TOKEN", client.hostToken],
    ["ATHANOR_HOST_URL", client.hostUrl],
  ] as const) {
    if (setUnlessConfigured(env, key, value)) projected.push(key);
  }

  return {
    index: pathToFileURL(entrypoints.index).href,
    hygiene: pathToFileURL(entrypoints.hygiene).href,
    releaseId: pointer.releaseId,
    previousReleaseId: pointer.previousReleaseId,
    healthEndpoint: scopedHealthEndpoint(client.hostUrl, client.defaultRoom),
    hostApi: native.hostApi,
    defaultRoom: client.defaultRoom,
    // Rereads client.json on each call so the fallback roster is never stale.
    clientRooms: () => readClientProjection(userProfilePath).rooms,
    programRoot: programRoot.logical,
    userProfile: userProfilePath,
    stateRoot: client.stateRoot,
    compatibility: manifest.compatibility,
    projected,
  };
}

// substrate/deploy-local.ps1 holds this marker open across a native install;
// crates/omp-keeper/src/cutover.rs reads the same path.
export const CUTOVER_MARKER = path.join("cutover", "cutover.json");
const COMPATIBILITY_FIELDS = ["hostApi", "substrateApi", "deliveryApi", "schemaVersion"] as const;
// A cutover may change the Host credential and address. A changed House
// identity or state root names a different House, which needs a fresh process.
const REFRESHED_KEYS = new Set(["ATHANOR_HOST_TOKEN", "ATHANOR_HOST_URL"]);

export type ReconnectRefusal = {
  code: "cutover_in_progress" | "adapter_restart_required";
  message: string;
};

// Every Host attach after load passes this gate. Code loaded into this OMP
// process cannot be replaced while it runs, so a cutover that changed the
// compatibility contract refuses the attach and names the restart. A
// compatible cutover refreshes the projected Host credential and address.
export function reconnectGate(
  loaded: ReturnType<typeof configureInstalledAthanor>,
  options: LoaderOptions = {},
): () => ReconnectRefusal | null {
  const env = options.env ?? process.env;
  const marker = path.join(loaded.stateRoot, CUTOVER_MARKER);
  const restart = (reason: string): ReconnectRefusal => ({
    code: "adapter_restart_required",
    message: `${reason}; this OMP process loaded adapter release ${loaded.releaseId}. Restart OMP to load the installed adapter, then attach again`,
  });
  let staleReleaseTold = false;

  return () => {
    if (existsSync(marker)) {
      return {
        code: "cutover_in_progress",
        message: `an Athanor cutover is in progress (${marker}); this session stays disconnected until the deployment ends`,
      };
    }

    const fresh: NodeJS.ProcessEnv = {};
    let installed: ReturnType<typeof configureInstalledAthanor>;
    try {
      installed = configureInstalledAthanor({ programRoot: loaded.programRoot, userProfile: loaded.userProfile, env: fresh });
    } catch (error) {
      return restart(`the installed Athanor release cannot be verified (${error instanceof Error ? error.message : String(error)})`);
    }

    for (const field of COMPATIBILITY_FIELDS) {
      if (installed.compatibility[field] !== loaded.compatibility[field]) {
        return restart(`the installed release requires ${field} ${installed.compatibility[field]}, not ${loaded.compatibility[field]}`);
      }
    }
    for (const key of loaded.projected) {
      if (REFRESHED_KEYS.has(key)) continue;
      if (fresh[key] !== env[key]) return restart(`the installed client projection changed ${key}`);
    }

    for (const key of loaded.projected) {
      if (REFRESHED_KEYS.has(key)) env[key] = fresh[key];
    }
    if (installed.releaseId !== loaded.releaseId && !staleReleaseTold) {
      staleReleaseTold = true;
      console.warn(`Athanor adapter release ${installed.releaseId} is installed; this OMP process runs compatible release ${loaded.releaseId} until it restarts.`);
    }
    return null;
  };
}

// OMP rewrites static literal imports inside the loader entry, not across
// dynamic `import(modules.index)`. Acquire bundled pi-tui here so row
// renderers work identically under installed-loader and direct-entry loads.
async function loadInstalledPiTui(): Promise<unknown> {
  try {
    return await import("@oh-my-pi/pi-tui");
  } catch {
    // Expected outside the compiled OMP binary (e.g. unit tests without node_modules).
    return null;
  }
}

export default async function installedAthanor(pi: unknown, options: LoaderOptions = {}) {
  const modules = configureInstalledAthanor(options);
  const absent = !await (options.healthProbe ?? defaultHealthProbe)(modules.healthEndpoint, modules.hostApi);

  if (absent) {
    console.warn(`Athanor Host is not running at ${modules.healthEndpoint}. Start the Athanor.`);
  }

  const [athanor, hygiene, tui] = await Promise.all([
    import(modules.index),
    import(modules.hygiene),
    loadInstalledPiTui(),
  ]);

  if (typeof athanor.default !== "function" || typeof hygiene.default !== "function") {
    throw new Error("installed Athanor extensions do not export OMP entrypoints");
  }

  // Pass-through, not new state: the entry receives the release this loader
  // resolved so the adapter never re-reads the pointer to name itself.
  await athanor.default(pi, {
    releaseId: modules.releaseId,
    previousReleaseId: modules.previousReleaseId,
    // The Host roster names the homes `/spirit` lists. The client.json rooms
    // stand in only while the Host cannot answer.
    defaultRoom: modules.defaultRoom,
    clientRooms: modules.clientRooms,
    reconnectGate: reconnectGate(modules, options),
    ...(tui ? { tui } : {}),
  });
  await hygiene.default(pi);
  watchScopedHost(modules.healthEndpoint, modules.hostApi, options, absent);
}

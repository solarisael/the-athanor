export { errorText, resolveHostEnvironment, StartupRefusal } from "./env.ts";
export {
  openHouseSession,
  readOrgans,
  resolveRoom,
  toolContext,
  type HouseSession,
  type HouseSessionOptions,
  type ToolContext,
} from "./session.ts";
export {
  formatPresenceContext,
  hostBinding,
  recordConversationTurn,
  requestTurnContext,
  type ConversationWindow,
  type PresenceContextOptions,
  type TurnContextRequest,
  type VisibleTurnMessage,
} from "./lifecycle.ts";
export { readJsonState, writeJsonStateAtomic } from "./state-store.ts";
export {
  assertBendNat,
  assertBool,
  assertRecallBp,
  createCast,
  decideEval,
  decodeCastState,
  encodeCastEvent,
  encodeCastState,
  EVAL_VERDICT_TAGS,
  isCastUsable,
  MAX_BEND_NAT,
  MAX_RECALL_BP,
  MODEL_HONESTY_TAGS,
  REFUSE_REASON_TAGS,
  replayCast,
  RETRY_REASON_TAGS,
  SpellGateValidationError,
  stepCast,
  type BendCastSt,
  type BendEvent,
  type BendPhase,
  type BendTag,
  type BendVerifierSt,
  type CastEvent,
  type CastPhase,
  type CastState,
  type CreateCastOptions,
  type EvalInput,
  type EvalVerdict,
  type ModelHonesty,
  type RefuseReason,
  type RetryReason,
  type VerifierState,
} from "./spell-gate.ts";
export type { PreparedContext } from "../../omp/house-proof/context.ts";
export type { ConversationCapture } from "../../omp/house-proof/conversation-log.ts";
export type { HostBinding } from "../../omp/house-proof/host.ts";
export type { RoomContext } from "../../omp/house-proof/room.ts";

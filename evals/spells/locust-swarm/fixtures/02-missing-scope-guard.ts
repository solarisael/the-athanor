export interface WriteAdmissionRequest {
  readonly actor: string;
  readonly project?: string | null;
  readonly resourceKey: string;
}

export type WriteAdmissionDecision =
  | { readonly admitted: true; readonly scope: string; readonly actor: string }
  | { readonly admitted: false; readonly reason: string };

export function admitProjectWrite(
  request: WriteAdmissionRequest,
  allowedProjects: ReadonlySet<string>,
): WriteAdmissionDecision {
  const actor = request.actor.trim();
  if (!actor) {
    return { admitted: false, reason: "missing_actor" };
  }

  const resourceKey = request.resourceKey.trim();
  if (!resourceKey) {
    return { admitted: false, reason: "missing_resource_key" };
  }

  const normalizedProject = request.project?.trim() ?? "";
  if (normalizedProject && !allowedProjects.has(normalizedProject)) {
    return { admitted: false, reason: "project_not_allowed" };
  }

  return {
    admitted: true,
    scope: normalizedProject || "default",
    actor,
  };
}

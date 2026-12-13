import { sha256Hex } from "@banto/image-assets";
import type { AlarmServerSession } from "../alarm-server-session";
import { alarmListCurrent, alarmAckTargets } from "../alarm-list";
import type { AlarmSnapshot } from "../alarm-mirror";
import type { AlarmFeed, AlarmAckTarget } from "../project-file-service";
import type { Project } from "../project";

// Match the bit definitions and RFC 8785 JSON used by the alarm server.
function canonicalJson(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(",")}]`;
  if (value !== null && typeof value === "object") {
    const record = value as Record<string, unknown>;
    return `{${Object.keys(record)
      .sort()
      .filter((key) => record[key] !== undefined)
      .map((key) => `${JSON.stringify(key)}:${canonicalJson(record[key])}`)
      .join(",")}}`;
  }
  return JSON.stringify(value);
}

export function alarmDefinitionsFingerprint(
  definitions: NonNullable<Project["alarms"]>["definitions"],
): Promise<string> {
  const sent = definitions
    .filter((definition) => definition.source.kind === "bit")
    .map(({ ackOnSilence: _terminalPolicy, ...definition }) => definition);
  return sha256Hex(new TextEncoder().encode(canonicalJson(sent)));
}

export interface SilencePolicy {
  project: Pick<Project, "alarms" | "manifest"> | undefined | null;
  allowScadaAck?: boolean;
  ackGeneration?: number;
}

// Freeze the displayed occurrences at the press and start the local stop independently of the actor lookup.
// Never turn a rejected personal ACK into a viewer ACK.
export async function stopAlarmBuzzer(
  feed: AlarmFeed,
  snapshot: AlarmSnapshot | null,
  policy: SilencePolicy,
  actor: AlarmServerSession | null | (() => Promise<AlarmServerSession | null>),
  isCurrentFeed: () => boolean,
): Promise<string | null> {
  if (!feed.silenceBuzzer) return null;
  const { project, allowScadaAck, ackGeneration } = policy;
  const enabled = new Set<string>();
  for (const d of project?.alarms?.definitions ?? []) {
    if (
      !d.enabled ||
      !d.ackOnSilence ||
      (snapshot?.server && d.source.kind !== "bit") ||
      d.ackMode === "none" ||
      d.ackMode === "noneWithSound"
    )
      continue;
    if (d.source.kind === "bit") enabled.add(d.id);
    else
      for (const key of Object.keys(d.source.limits))
        enabled.add(d.id + ":" + key);
  }
  const manifest = project?.manifest;
  const rows =
    enabled.size &&
    manifest &&
    snapshot?.buzzer === "ringing" &&
    snapshot.monitored?.projectId === manifest.projectId &&
    snapshot.applied?.projectId === manifest.projectId
      ? alarmListCurrent(snapshot, {
          feed: true,
          projectId: manifest.projectId,
          projectRevision: manifest.projectRevision,
        })
      : null;
  const items = alarmAckTargets(
    rows?.rows.filter(
      (row) => row.state === "activeUnacked" && enabled.has(row.conditionId),
    ) ?? [],
  );
  const server = snapshot?.server;
  // Capture the local definitions before awaiting the stop, just like the occurrence.
  const applied = snapshot?.applied;
  const fingerprint =
    items.length && server && applied?.definitionsHash && project?.alarms
      ? alarmDefinitionsFingerprint(project.alarms.definitions).catch(
          () => null,
        )
      : null;
  const stopped = feed.silenceBuzzer();
  const pendingSession =
    items.length && typeof actor === "function"
      ? Promise.resolve()
          .then(actor)
          .catch(() => undefined)
      : null;
  await stopped;
  if (!items.length) return null;
  const sameDefinitions = server
    ? !!fingerprint && (await fingerprint) === applied?.definitionsHash
    : applied?.projectRevision === manifest?.projectRevision;
  if (!sameDefinitions) {
    return "この端末のブザーを停止しました。適用中の警報定義を確認できないため、自動 ACK は実行しませんでした。";
  }
  const session = typeof actor === "function" ? await pendingSession : actor;
  if (
    session === undefined ||
    !isCurrentFeed() ||
    !rows?.canAck ||
    !feed.ack ||
    snapshot?.pendingConditionChanges ||
    snapshot?.pendingUnknown ||
    (server &&
      (!server.connectionId ||
        !server.current ||
        (server.scadaAck &&
          (!allowScadaAck || (session && ackGeneration !== undefined))) ||
        (!server.scadaAck && !session) ||
        (session &&
          (!session.canAck || session.connectionId !== server.connectionId))))
  ) {
    return "この端末のブザーを停止しました。自動 ACK は実行できません。権限と警報の状態を確認してください。";
  }
  const target: AlarmAckTarget | undefined = server
    ? {
        connectionId: server.connectionId,
        sessionGeneration: session?.generation ?? null,
        ...(server.scadaAck && !session
          ? {
              desktopActor:
                ackGeneration === undefined
                  ? ("viewer" as const)
                  : { account: ackGeneration },
            }
          : {}),
      }
    : undefined;
  try {
    const results = await feed.ack(items, target);
    if (
      results.length === items.length &&
      results.every(
        (r) => r.result.kind === "accepted" || r.result.kind === "alreadyAcked",
      )
    )
      return null;
  } catch {
    // An uncertain ACK must never be replayed.
  }
  return "この端末のブザーを停止しました。自動 ACK の結果をアラーム一覧と履歴で確認してください。";
}

import type { ControlType } from "../interfaces/API";
import { firstParam } from "./pagination";

export type RankingControl = Exclude<ControlType, "Unknown">;

export const RANKING_CONTROLS = ["Classic", "Nexus"] as const;

export function parseRankingControl(
  value: string | string[] | undefined,
): RankingControl | null {
  const raw = firstParam(value)?.trim().toLowerCase();
  if (raw === "classic") return "Classic";
  if (raw === "nexus") return "Nexus";
  return null;
}

export function rankingControlQuery(
  control: RankingControl | null | undefined,
): string {
  return control ? `?control=${control.toLowerCase()}` : "";
}

export function withRankingControl(
  path: string,
  control: RankingControl | null | undefined,
): string {
  return `${path}${rankingControlQuery(control)}`;
}

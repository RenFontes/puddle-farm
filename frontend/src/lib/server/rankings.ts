import "server-only";

import type { RankResponse } from "../../interfaces/API";
import type { Pagination } from "../pagination";
import type { RankingControl } from "../ranking-control";
import { normalizeRanking } from "../rankings";
import { readJson } from "./api";

export async function getLegendRanking() {
  return normalizeRanking(
    await readJson<RankResponse>("/top_legend?count=100"),
  );
}

export async function getRanking(
  { count, offset }: Pagination,
  character?: string,
  control?: RankingControl | null,
) {
  const endpoint = character
    ? `/top_char/${encodeURIComponent(character)}`
    : "/top";
  const query = new URLSearchParams({
    count: String(count),
    offset: String(offset),
  });
  if (control) query.set("control", control.toLowerCase());
  return normalizeRanking(
    await readJson<RankResponse>(`${endpoint}?${query.toString()}`),
  );
}

export async function getAggregatedRanking(
  { count, offset }: Pagination,
  control?: RankingControl | null,
) {
  const query = new URLSearchParams({
    count: String(count),
    offset: String(offset),
  });
  if (control) query.set("control", control.toLowerCase());
  return normalizeRanking(
    await readJson<RankResponse>(
      `/top_global_aggregated?${query.toString()}`,
    ),
  );
}

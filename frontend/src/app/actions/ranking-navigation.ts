"use server";

import { redirect } from "next/navigation";
import {
  parseRankingControl,
  withRankingControl,
} from "../../lib/ranking-control";
import { getCharacters } from "../../lib/server/characters";

export async function selectRankingCharacter(form: FormData): Promise<void> {
  const character = form.get("character");
  let valid = false;
  if (typeof character === "string" && character) {
    try {
      valid = Object.hasOwn(await getCharacters(), character);
    } catch {
      // Keep the global leaderboard available if the character menu cannot load.
    }
  }
  const rawControl = form.get("control");
  const control = parseRankingControl(
    typeof rawControl === "string" ? rawControl : undefined,
  );
  const path = valid
    ? withRankingControl(
        `/top/${encodeURIComponent(character as string)}`,
        control,
      )
    : withRankingControl("/top_global", control);
  redirect(path);
}

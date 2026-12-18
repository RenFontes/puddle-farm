"use client";

import { useRouter } from "next/navigation";
import { type ReactNode, useTransition } from "react";
import { selectRankingCharacter } from "../../app/actions/ranking-navigation";
import {
  type RankingControl,
  withRankingControl,
} from "../../lib/ranking-control";
import styles from "./ladder.module.css";

export function CharacterForm({
  children,
  control,
}: {
  children: ReactNode;
  control?: RankingControl | null;
}) {
  const router = useRouter();
  const [pending, startTransition] = useTransition();
  return (
    <form
      action={selectRankingCharacter}
      className={styles.controls}
      aria-busy={pending || undefined}
      onSubmit={(event) => {
        event.preventDefault();
        const character = new FormData(event.currentTarget).get("character");
        const path =
          typeof character === "string" && character
            ? withRankingControl(
                `/top/${encodeURIComponent(character)}`,
                control,
              )
            : withRankingControl("/top_global", control);
        startTransition(() => router.push(path));
      }}
    >
      {children}
      {control && (
        <input type="hidden" name="control" value={control.toLowerCase()} />
      )}
    </form>
  );
}

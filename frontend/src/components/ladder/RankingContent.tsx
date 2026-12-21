import { redirect } from "next/navigation";
import type { StatsResponse } from "../../interfaces/API";
import { getMessages } from "../../lib/i18n";
import type { Pagination } from "../../lib/pagination";
import type { RankingControl } from "../../lib/ranking-control";
import { computeShowNext } from "../../lib/rankings";
import { ApiError, readJson } from "../../lib/server/api";
import { getAggregatedRanking, getRanking } from "../../lib/server/rankings";
import type { Language } from "../../lib/site-preferences";
import { SIX_HOURS_MS } from "../../utils/time";
import { UpdateCountdown } from "../classic/UpdateCountdown";
import { CharacterSelector } from "./CharacterSelector";
import { ControlFilter } from "./ControlFilter";
import styles from "./ladder.module.css";
import { RankingHero } from "./RankingHero";
import { LadderPagination } from "./RankingPagination";
import { LadderRankingTable } from "./RankingTable";

export async function LadderRankingContent({
  pagination,
  character,
  name,
  language,
  control,
  aggregated = false,
}: {
  pagination: Pagination;
  character?: string;
  name?: string;
  language: Language;
  control?: RankingControl | null;
  aggregated?: boolean;
}) {
  const messages = getMessages(language).ladder;
  const overview = aggregated || character
    ? undefined
    : readJson<StatsResponse>("/stats").catch(() => null);
  let result: Awaited<ReturnType<typeof getRanking>> | null = null;
  try {
    result = aggregated
      ? await getAggregatedRanking(pagination, control)
      : await getRanking(pagination, character, control);
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) redirect("/");
    console.error("Could not load the leaderboard:", error);
  }
  const base = aggregated
    ? "/top_global_aggregated"
    : character
      ? `/top/${encodeURIComponent(character)}`
      : "/top_global";
  const title = aggregated
    ? messages.aggregatedTitle
    : character
      ? `${name ?? character} ${messages.characterRankings}`
      : messages.globalTitle;
  const updateSchedule = aggregated
    ? messages.aggregatedUpdateSchedule
    : character
      ? messages.characterUpdateSchedule
      : messages.globalUpdateSchedule;
  const paginationProps = {
    base,
    pagination,
    language,
    control,
    showNext: result
      ? computeShowNext(result.ranks.length, pagination.count)
      : false,
  };
  return (
    <>
      <RankingHero
        entries={result?.ranks ?? []}
        lastUpdateMs={result?.lastUpdateMs ?? null}
        language={language}
        subtitle={title}
        entryLabel={messages.pageEntries}
        available={result !== null}
        overview={await overview}
      />
      <section className={styles.content} aria-labelledby="ranking-title">
        <div className={styles.sectionHeading}>
          <p>{messages.section}</p>
          <h2 id="ranking-title" aria-label={title}>
            {character || aggregated ? (
              title
            ) : (
              <>
                {messages.globalHeading} <span>{messages.globalAccent}</span>
              </>
            )}
          </h2>
        </div>
        {!aggregated && (
          <CharacterSelector
            language={language}
            character={character}
            control={control}
          />
        )}
        <ControlFilter
          base={base}
          control={control}
          language={language}
        />
        {!result ? (
          <p className={styles.error} role="alert">
            {messages.error}
          </p>
        ) : (
          <>
            {result.lastUpdateMs != null && (
              <div className={styles.note}>
                <UpdateCountdown
                  includeHours
                  updateAt={result.lastUpdateMs + SIX_HOURS_MS}
                  renderedAt={Date.now()}
                  lastUpdateAt={result.lastUpdateMs}
                  language={language}
                  label={messages.nextUpdate}
                  lastUpdateLabel={messages.lastUpdate}
                  updating={messages.updating}
                  updatedEvery={updateSchedule}
                />
              </div>
            )}
            <LadderPagination {...paginationProps} position="top" />
            <LadderRankingTable
              rows={result.ranks}
              language={language}
              label={
                aggregated
                  ? messages.aggregatedTable
                  : character
                    ? messages.characterTable
                    : messages.globalTable
              }
              emptyMessage={messages.emptyRanking}
            />
            <LadderPagination {...paginationProps} position="bottom" />
          </>
        )}
        <p className={styles.note}>{messages.rankingNote}</p>
      </section>
    </>
  );
}

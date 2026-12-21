import { Box, Typography } from "@mui/material";
import { redirect } from "next/navigation";
import { getClassicMessages } from "../../lib/i18n/classic";
import type { Pagination } from "../../lib/pagination";
import type { RankingControl } from "../../lib/ranking-control";
import { computeShowNext } from "../../lib/rankings";
import { ApiError } from "../../lib/server/api";
import { getAggregatedRanking, getRanking } from "../../lib/server/rankings";
import { getRequestPresentation } from "../../lib/server/site-preferences";
import { SIX_HOURS_MS } from "../../utils/time";
import { ControlFilter } from "./ControlFilter";
import { RankingPagination } from "./RankingPagination";
import { RankingTable } from "./RankingTable";
import { UpdateCountdown } from "./UpdateCountdown";

export async function RankingContent({
  pagination,
  character,
  control,
  aggregated = false,
}: {
  pagination: Pagination;
  character?: string;
  control?: RankingControl | null;
  aggregated?: boolean;
}) {
  const { language } = await getRequestPresentation();
  const messages = getClassicMessages(language);
  let result: Awaited<ReturnType<typeof getRanking>>;
  try {
    result = aggregated
      ? await getAggregatedRanking(pagination, control)
      : await getRanking(pagination, character, control);
  } catch (error) {
    // Unknown characters redirect to Legend.
    if (error instanceof ApiError && error.status === 404) redirect("/");
    console.error("Could not load the leaderboard:", error);
    return (
      <Typography role="alert" color="error" align="center" sx={{ m: 3 }}>
        {messages.ladder.error}
      </Typography>
    );
  }
  const base = aggregated
    ? "/top_global_aggregated"
    : character
      ? `/top/${encodeURIComponent(character)}`
      : "/top_global";
  const paginationProps = {
    base,
    pagination,
    control,
    showNext: computeShowNext(result.ranks.length, pagination.count),
  };
  const updateSchedule = aggregated
    ? messages.ladder.aggregatedUpdateSchedule
    : character
      ? messages.ladder.characterUpdateSchedule
      : messages.ladder.globalUpdateSchedule;
  return (
    <Box sx={{ m: { xs: 1, sm: character ? 4 : 3 } }}>
      {result.lastUpdateMs !== null && (
        <UpdateCountdown
          includeHours
          updateAt={result.lastUpdateMs + SIX_HOURS_MS}
          renderedAt={Date.now()}
          lastUpdateAt={result.lastUpdateMs}
          language={language}
          label={messages.ladder.nextUpdate}
          lastUpdateLabel={messages.ladder.lastUpdate}
          updating={messages.ladder.updating}
          updatedEvery={updateSchedule}
        />
      )}
      <ControlFilter base={base} control={control} language={language} />
      <RankingPagination {...paginationProps} position="top" />
      <RankingTable ranks={result.ranks} />
      <RankingPagination {...paginationProps} position="bottom" />
    </Box>
  );
}

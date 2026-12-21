import type { Metadata } from "next";
import { PageHeading } from "../../../components/classic/PageHeading";
import { RankingContent } from "../../../components/classic/RankingContent";
import { LadderRankingContent } from "../../../components/ladder/RankingContent";
import { getPageCopy } from "../../../lib/i18n/classic";
import type { PageSearchParams } from "../../../lib/pagination";
import { parseRankingControl } from "../../../lib/ranking-control";
import { resolveRankingRoute } from "../../../lib/server/ranking-route";
import { getRequestPresentation } from "../../../lib/server/site-preferences";
import { localizedMetadata } from "../../../lib/server-metadata";

const classicMetadata: Metadata = {
  title: "Aggregated Leaderboard | Guilty Gear Strive | Komu Ranked",
  description:
    "Guilty Gear Strive aggregated rankings across all character leaderboards.",
};

export async function generateMetadata(): Promise<Metadata> {
  const presentation = await getRequestPresentation();
  const metadata = await localizedMetadata(
    getPageCopy<Metadata>(presentation, classicMetadata, (messages) => ({
      title: `${messages.ladder.aggregatedTitle} | Komu Ranked`,
      description: messages.ladder.aggregatedDescription,
    })),
  );
  return { ...metadata, robots: { index: false, follow: false } };
}

export default async function AggregatedGlobalRankingPage({
  params,
  searchParams,
}: {
  params: Promise<{ pagination?: string[] }>;
  searchParams: Promise<PageSearchParams>;
}) {
  const [route, query] = await Promise.all([params, searchParams]);
  const pagination = resolveRankingRoute(
    "/top_global_aggregated",
    route.pagination,
    query,
  );
  const control = parseRankingControl(query.control);
  const presentation = await getRequestPresentation();
  if (presentation.design === "ladder")
    return (
      <LadderRankingContent
        pagination={pagination}
        language={presentation.language}
        control={control}
        aggregated
      />
    );
  return (
    <>
      <PageHeading>{presentation.messages.ladder.aggregatedTitle}</PageHeading>
      <RankingContent pagination={pagination} control={control} aggregated />
    </>
  );
}

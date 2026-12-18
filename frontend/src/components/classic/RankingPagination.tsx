import { Box, Button, TextField } from "@mui/material";
import { getClassicMessages } from "../../lib/i18n/classic";
import { type Pagination, rankingPath } from "../../lib/pagination";
import {
  type RankingControl,
  withRankingControl,
} from "../../lib/ranking-control";
import { computePageInput, computePrevPage } from "../../lib/rankings";
import { getRequestPresentation } from "../../lib/server/site-preferences";
import { LinkButton } from "./LinkButton";

export async function RankingPagination({
  base,
  pagination,
  showNext,
  position,
  control,
}: {
  base: string;
  pagination: Pagination;
  showNext: boolean;
  position: "top" | "bottom";
  control?: RankingControl | null;
}) {
  const { language } = await getRequestPresentation();
  const messages = getClassicMessages(language);
  const { count, offset } = pagination;
  return (
    <Box
      component="nav"
      aria-label={
        language === "ja"
          ? position === "top"
            ? messages.ladder.topPagination
            : messages.ladder.bottomPagination
          : `${position} pagination`
      }
      sx={{
        display: "flex",
        flexWrap: "wrap",
        alignItems: "center",
        gap: 0.5,
        my: 2,
      }}
    >
      <LinkButton
        href={withRankingControl(
          rankingPath(base, computePrevPage(count, offset)),
          control,
        )}
      >
        {messages.ladder.prev}
      </LinkButton>
      {showNext && Number.isSafeInteger(offset + count) && (
        <LinkButton
          href={withRankingControl(
            rankingPath(base, { count, offset: offset + count }),
            control,
          )}
        >
          {messages.ladder.next}
        </LinkButton>
      )}
      <Box
        component="form"
        action={`${rankingPath(base, pagination)}`}
        method="get"
        sx={{ display: "inline-flex", alignItems: "center" }}
      >
        <TextField
          key={`${count}-${offset}`}
          id={`page-${position}`}
          name="page"
          label={messages.ladder.page}
          size="small"
          type="number"
          defaultValue={computePageInput(count, offset)}
          slotProps={{
            htmlInput: {
              min: 1,
              step: 1,
              required: true,
              "aria-label": `${messages.ladder.page} (${position})`,
            },
          }}
          sx={{ width: 80, mx: 1 }}
        />
        {control && (
          <input
            type="hidden"
            name="control"
            value={control.toLowerCase()}
          />
        )}
        <Button type="submit">{messages.ladder.go}</Button>
      </Box>
    </Box>
  );
}

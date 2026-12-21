"use client";

import Box from "@mui/material/Box";
import Typography from "@mui/material/Typography";
import { useCountdown } from "../../hooks/useCountdown";
import { formatRelativeTimeFromMs } from "../../lib/relative-time";
import type { Language } from "../../lib/site-preferences";

export function UpdateCountdown({
  updateAt,
  renderedAt,
  lastUpdateAt,
  language,
  includeHours = false,
  label = "Next update in:",
  lastUpdateLabel = "Last update:",
  updating = "Updating...",
  updatedEvery,
}: {
  updateAt: number;
  renderedAt: number;
  lastUpdateAt: number | null;
  language: Language;
  includeHours?: boolean;
  label?: string;
  lastUpdateLabel?: string;
  updating?: string;
  updatedEvery?: string;
}) {
  const { secondsLeft: seconds } = useCountdown(updateAt, renderedAt);
  const initialSeconds = Math.floor((updateAt - renderedAt) / 1000);
  const now = renderedAt + Math.max(0, initialSeconds - seconds) * 1000;
  const minutes = includeHours
    ? Math.floor((seconds % 3600) / 60)
    : Math.floor(seconds / 60);
  const display = `${includeHours ? `${Math.floor(seconds / 3600)}:` : ""}${includeHours ? String(minutes).padStart(2, "0") : minutes}:${String(seconds % 60).padStart(2, "0")}`;
  const lastUpdate =
    lastUpdateAt !== null
      ? new Date(lastUpdateAt).toISOString().replace("T", " ").slice(0, 19)
      : null;
  return (
    <Box
      component="div"
      sx={{
        display: "flex",
        flexWrap: "wrap",
        columnGap: 2,
        rowGap: 0.5,
        alignItems: "baseline",
        mb: includeHours ? 2 : 1,
      }}
    >
      {lastUpdateAt !== null && (
        <Typography align="left" component="span">
          {lastUpdateLabel}{" "}
          <time dateTime={new Date(lastUpdateAt).toISOString()} title={lastUpdate ?? undefined}>
            {formatRelativeTimeFromMs(lastUpdateAt, language, now)}
          </time>
        </Typography>
      )}
      <Typography align="left" component="span">
        {seconds > 0 ? `${label} ${display}` : updating}
      </Typography>
      {updatedEvery && (
        <Typography align="left" component="span">
          {updatedEvery}
        </Typography>
      )}
    </Box>
  );
}

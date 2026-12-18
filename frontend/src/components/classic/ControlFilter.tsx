import { Box, Typography } from "@mui/material";
import classicIcon from "../../../public/controls/classic.png";
import nexusIcon from "../../../public/controls/nexus.png";
import { getClassicMessages } from "../../lib/i18n/classic";
import type { RankingControl } from "../../lib/ranking-control";
import type { Language } from "../../lib/site-preferences";
import { LinkButton } from "./LinkButton";

export function ControlFilter({
  base,
  control,
  language,
}: {
  base: string;
  control?: RankingControl | null;
  language: Language;
}) {
  const messages = getClassicMessages(language).ladder;
  const options = [
    {
      value: "Classic" as const,
      icon: classicIcon,
      label: messages.filterClassic,
    },
    { value: "Nexus" as const, icon: nexusIcon, label: messages.filterNexus },
  ];

  return (
    <Box
      sx={{
        display: "flex",
        alignItems: "center",
        flexWrap: "wrap",
        gap: 1,
        mb: 2,
      }}
    >
      <Typography variant="overline" color="text.secondary">
        {messages.controlFilter}
      </Typography>
      <Box sx={{ display: "inline-flex", alignItems: "center", gap: 1 }}>
        {options.map((option) => {
          const active = control === option.value;
          return (
            <LinkButton
              key={option.value}
              href={
                active ? base : `${base}?control=${option.value.toLowerCase()}`
              }
              variant={active ? "contained" : "outlined"}
              size="small"
              title={option.label}
              aria-label={option.label}
              aria-pressed={active}
              sx={{ minWidth: 0, p: 0.75, lineHeight: 0 }}
            >
              {/* biome-ignore lint/performance/noImgElement: static control icon matches the existing badges. */}
              <img src={option.icon.src} alt="" width={28} height={28} />
            </LinkButton>
          );
        })}
        {control && (
          <LinkButton
            href={base}
            variant="outlined"
            size="small"
            title={messages.clearControlFilter}
            aria-label={messages.clearControlFilter}
            sx={{ minWidth: 0, px: 1.25, py: 0.5 }}
          >
            ×
          </LinkButton>
        )}
      </Box>
    </Box>
  );
}

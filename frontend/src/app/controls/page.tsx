import {
  Box,
  Paper,
  Table,
  TableBody,
  TableCell,
  TableContainer,
  TableHead,
  TableRow,
  Typography,
} from "@mui/material";
import type { Metadata } from "next";
import type { ReactNode } from "react";
import classicIcon from "../../../public/controls/classic.png";
import nexusIcon from "../../../public/controls/nexus.png";
import { PlayerDateTime } from "../../components/classic/PlayerFormatting";
import { ControlsDescription } from "../../components/ControlsDescription";
import { CharacterPortrait } from "../../components/ladder/CharacterPortrait";
import ladderStyles from "../../components/ladder/ladder.module.css";
import { StatisticsNavigation } from "../../components/ladder/StatisticsNavigation";
import statsStyles from "../../components/ladder/stats.module.css";
import type {
  ControlRecord,
  ControlRecords,
  ControlsResponse,
} from "../../interfaces/API";
import { characterLabel } from "../../lib/ladder-characters";
import { readJson } from "../../lib/server/api";
import { getRequestPresentation } from "../../lib/server/site-preferences";
import { localizedMetadata } from "../../lib/server-metadata";

function ControlHeader({
  control,
  label,
}: {
  control: "Classic" | "Nexus";
  label: string;
}) {
  const icon = control === "Classic" ? classicIcon : nexusIcon;
  return (
    <span className={statsStyles.controlHeader} title={label}>
      {/* biome-ignore lint/performance/noImgElement: small static control icon. */}
      <img src={icon.src} alt="" width={256} height={256} />
      <span>{control}</span>
    </span>
  );
}

function characterLabelWithPortrait(code: string, name: string) {
  return (
    <span className={statsStyles.characterLabel}>
      <span>{name}</span>
      <CharacterPortrait short={code} className={statsStyles.characterPortrait} />
    </span>
  );
}

function ControlsTable({
  ladder,
  headingId,
  columns,
  rows,
}: {
  ladder: boolean;
  headingId: string;
  columns?: { key: string; label: ReactNode }[];
  rows: { key: string; label: ReactNode; values: ReactNode[] }[];
}) {
  const Root = ladder ? "table" : Table;
  const Head = ladder ? "thead" : TableHead;
  const Body = ladder ? "tbody" : TableBody;
  const Row = ladder ? "tr" : TableRow;
  const DataCell = ladder ? "td" : TableCell;

  const table = (
    <Root aria-labelledby={headingId}>
      {columns && (
        <Head>
          <Row>
            {columns.map(({ key, label }, index) =>
              ladder ? (
                <th key={key} scope="col">
                  {label}
                </th>
              ) : (
                <TableCell key={key} align={index === 0 ? "left" : "right"}>
                  {label}
                </TableCell>
              ),
            )}
          </Row>
        </Head>
      )}
      <Body>
        {rows.map(({ key, label, values }) => (
          <Row key={key}>
            {ladder ? (
              <th scope="row">{label}</th>
            ) : (
              <TableCell component="th" scope="row">
                {label}
              </TableCell>
            )}
            {values.map((value, index) => (
              <DataCell
                key={columns?.[index + 1]?.key ?? `${key}-${index}`}
                align={ladder ? undefined : "right"}
              >
                {value}
              </DataCell>
            ))}
          </Row>
        ))}
      </Body>
    </Root>
  );

  return ladder ? (
    <div className={statsStyles.tableWrap}>{table}</div>
  ) : (
    <TableContainer component={Paper}>{table}</TableContainer>
  );
}

export async function generateMetadata(): Promise<Metadata> {
  const { messages } = await getRequestPresentation();
  return localizedMetadata({
    title: messages.controls.title,
    description: messages.controls.description,
  });
}

export default async function ControlsPage() {
  const [{ design, language, messages }, snapshot] = await Promise.all([
    getRequestPresentation(),
    readJson<ControlsResponse>("/controls").catch(() => null),
  ]);
  const ladder = design === "ladder";
  const copy = messages.controls;
  const data = snapshot?.data;
  const count = new Intl.NumberFormat(language);
  const percentage = new Intl.NumberFormat(language, {
    style: "percent",
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });
  const formatRecord = ({ wins, games }: ControlRecord) => {
    if (games <= 0) return "—";
    const rate = wins / games;
    const result = rate > 0.5 ? "win" : rate < 0.5 ? "loss" : "even";
    return (
      <>
        <span className={statsStyles.versusRate} data-result={result}>
          {percentage.format(rate)}
        </span>{" "}
        ({count.format(wins)}/{count.format(games)})
      </>
    );
  };
  const matchCounts = data
    ? ([
        ["Classic vs Classic", data.classic_vs_classic],
        ["Classic vs Nexus", data.classic_vs_nexus],
        ["Nexus vs Nexus", data.nexus_vs_nexus],
      ] as const)
    : [];
  const totalMatches = matchCounts.reduce((sum, [, games]) => sum + games, 0);
  const formatGameCount = (games: number) =>
    games > 0 && totalMatches > 0
      ? `${count.format(games)} (${percentage.format(games / totalMatches)})`
      : "—";
  const controlColumns = [
    {
      key: "classic",
      label: (
        <ControlHeader
          control="Classic"
          label={messages.player.classicControls}
        />
      ),
    },
    {
      key: "nexus",
      label: (
        <ControlHeader
          control="Nexus"
          label={messages.player.nexusControls}
        />
      ),
    },
  ];
  const characterColumns = [
    { key: "character", label: copy.character },
    ...controlColumns,
  ];
  const rowsFor = (records: Record<string, ControlRecords>) =>
    Object.entries(records)
      .map(([code, controlRecords]) => ({
        code,
        name: characterLabel(code, code, language),
        ...controlRecords,
      }))
      .filter(({ classic, nexus }) => classic.games > 0 || nexus.games > 0)
      .sort((a, b) => a.name.localeCompare(b.name, language));
  const characterRows = rowsFor(data?.by_character ?? {});
  const overallCharacterRows = rowsFor(data?.character_win_rates ?? {});
  const mirrorCharacterRows = rowsFor(data?.mirror.by_character ?? {});

  const content = !data ? (
    <p className={ladder ? ladderStyles.error : undefined} role="alert">
      {copy.error}
    </p>
  ) : (
    <>
      <section
        aria-labelledby="control-games-title"
        className={ladder ? statsStyles.panel : undefined}
      >
        <h2 id="control-games-title">{copy.games}</h2>
        {matchCounts.some(([, games]) => games > 0) ? (
          <ControlsTable
            ladder={ladder}
            headingId="control-games-title"
            rows={matchCounts.map(([label, games]) => ({
              key: label,
              label,
              values: [formatGameCount(games)],
            }))}
          />
        ) : (
          <p>{copy.empty}</p>
        )}
      </section>
      <section
        aria-labelledby="control-overall-title"
        className={ladder ? statsStyles.panel : undefined}
      >
        <h2 id="control-overall-title">{copy.overallWinRate}</h2>
        {overallCharacterRows.length > 0 ? (
          <>
            <p>{copy.overallWinRateNote}</p>
            <ControlsTable
              ladder={ladder}
              headingId="control-overall-title"
              columns={characterColumns}
              rows={overallCharacterRows.map(
                ({ code, name, classic, nexus }) => ({
                  key: code,
                  label: characterLabelWithPortrait(code, name),
                  values: [formatRecord(classic), formatRecord(nexus)],
                }),
              )}
            />
          </>
        ) : (
          <p>{copy.emptyOverallWinRates}</p>
        )}
      </section>
      <section
        aria-labelledby="control-win-rates-title"
        className={ladder ? statsStyles.panel : undefined}
      >
        <h2 id="control-win-rates-title">{copy.winRates}</h2>
        {data.overall.classic.games > 0 ? (
          <>
            <ControlsDescription
              summary={copy.winRateNote}
              details={copy.winRateNoteDetails}
              moreLabel={copy.showMore}
              lessLabel={copy.showLess}
              className={ladder ? ladderStyles.note : undefined}
            />
            <ControlsTable
              ladder={ladder}
              headingId="control-win-rates-title"
              columns={characterColumns}
              rows={[
                {
                  key: "overall",
                  label: copy.overall,
                  values: [
                    formatRecord(data.overall.classic),
                    formatRecord(data.overall.nexus),
                  ],
                },
                ...characterRows.map(({ code, name, classic, nexus }) => ({
                  key: code,
                  label: characterLabelWithPortrait(code, name),
                  values: [formatRecord(classic), formatRecord(nexus)],
                })),
              ]}
            />
          </>
        ) : (
          <p>{copy.emptyWinRates}</p>
        )}
      </section>
      <section
        aria-labelledby="control-mirror-title"
        className={ladder ? statsStyles.panel : undefined}
      >
        <h2 id="control-mirror-title">{copy.mirrorMatches}</h2>
        {data.mirror.games > 0 ? (
          <>
            <p>{copy.mirrorNote}</p>
            <ControlsTable
              ladder={ladder}
              headingId="control-mirror-title"
              columns={characterColumns}
              rows={[
                {
                  key: "overall",
                  label: copy.overall,
                  values: [
                    formatRecord(data.mirror.overall.classic),
                    formatRecord(data.mirror.overall.nexus),
                  ],
                },
                ...mirrorCharacterRows.map(
                  ({ code, name, classic, nexus }) => ({
                    key: code,
                    label: characterLabelWithPortrait(code, name),
                    values: [formatRecord(classic), formatRecord(nexus)],
                  }),
                ),
              ]}
            />
          </>
        ) : (
          <p>{copy.emptyMirror}</p>
        )}
      </section>
      <p className={ladder ? ladderStyles.note : undefined}>
        {messages.popularity.checked}{" "}
        <PlayerDateTime value={snapshot.timestamp} />
      </p>
    </>
  );

  if (ladder) {
    return (
      <section
        className={ladderStyles.content}
        aria-labelledby="controls-title"
      >
        <StatisticsNavigation language={language} current="controls" />
        <div className={ladderStyles.sectionHeading}>
          <h1 id="controls-title">{copy.title}</h1>
        </div>
        {content}
      </section>
    );
  }

  return (
    <Box
      sx={{
        m: { xs: 1, sm: 5 },
        maxWidth: 760,
        "& section": { mb: 4 },
        "& h2": { typography: "h6" },
      }}
    >
      <Typography component="h1" variant="h4" gutterBottom>
        {copy.title}
      </Typography>
      {content}
    </Box>
  );
}

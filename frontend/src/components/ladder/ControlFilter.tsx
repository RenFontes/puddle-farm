import classicIcon from "../../../public/controls/classic.png";
import nexusIcon from "../../../public/controls/nexus.png";
import { getMessages } from "../../lib/i18n";
import type { RankingControl } from "../../lib/ranking-control";
import type { Language } from "../../lib/site-preferences";
import { AppLink as Link } from "../AppLink";
import styles from "./ladder.module.css";

export function ControlFilter({
  base,
  control,
  language,
}: {
  base: string;
  control?: RankingControl | null;
  language: Language;
}) {
  const messages = getMessages(language).ladder;
  const options = [
    {
      value: "Classic" as const,
      icon: classicIcon,
      label: messages.filterClassic,
    },
    { value: "Nexus" as const, icon: nexusIcon, label: messages.filterNexus },
  ];

  return (
    <div className={styles.controlFilter}>
      <span className={styles.controlFilterLabel}>
        {messages.controlFilter}
      </span>
      <div className={styles.controlFilterGroup}>
        {options.map((option) => {
          const active = control === option.value;
          return (
            <Link
              key={option.value}
              href={
                active ? base : `${base}?control=${option.value.toLowerCase()}`
              }
              className={`${styles.controlFilterButton}${active ? ` ${styles.activeControl}` : ""}`}
              title={option.label}
              aria-label={option.label}
              aria-pressed={active}
            >
              {/* biome-ignore lint/performance/noImgElement: static control icon matches the existing badges. */}
              <img src={option.icon.src} alt="" width={40} height={40} />
            </Link>
          );
        })}
        {control && (
          <Link
            href={base}
            className={styles.controlFilterClear}
            title={messages.clearControlFilter}
            aria-label={messages.clearControlFilter}
          >
            ×
          </Link>
        )}
      </div>
    </div>
  );
}

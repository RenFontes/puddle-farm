"use client";

import { useState } from "react";
import styles from "./controls-description.module.css";

export function ControlsDescription({
  summary,
  details,
  moreLabel,
  lessLabel,
  className,
}: {
  summary: string;
  details: string;
  moreLabel: string;
  lessLabel: string;
  className?: string;
}) {
  const [expanded, setExpanded] = useState(false);

  return (
    <p
      className={`${styles.description}${className ? ` ${className}` : ""}`}
    >
      {summary}
      {expanded && <> {details}</>}{" "}
      <button
        type="button"
        className={styles.toggle}
        aria-expanded={expanded}
        onClick={() => setExpanded(!expanded)}
      >
        {expanded ? lessLabel : moreLabel}
      </button>
    </p>
  );
}

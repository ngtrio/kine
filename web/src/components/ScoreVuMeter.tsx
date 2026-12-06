interface ScoreVuMeterProps {
  score: number;
  passed: boolean;
  /** Optional normalization ceiling for segment count (defaults to 120 typical Kine max score) */
  scaleMax?: number;
}

/**
 * 10-segment Noir / Daylight Precision hardware VU meter bar for torrent scores.
 */
export function ScoreVuMeter({ score, passed, scaleMax = 120 }: ScoreVuMeterProps) {
  const ratio = Math.max(0, Math.min(1, score / Math.max(1, scaleMax)));
  const filled = Math.max(1, Math.min(10, Math.round(ratio * 10)));

  return (
    <div className="flex gap-[2px]" aria-hidden="true">
      {Array.from({ length: 10 }, (_, idx) => (
        <span
          key={idx}
          className={`h-1.5 w-1.5 rounded-[1px] transition-colors ${
            idx < filled
              ? !passed
                ? "bg-kine-crimson/55"
                : idx >= 8
                  ? "bg-kine-accent"
                  : "bg-kine-sage"
              : "bg-kine-track"
          }`}
        />
      ))}
    </div>
  );
}

const LEVELS = [
  ["ask", "Ask first"],
  ["view", "View"],
  ["control", "Control"],
] as const;
export type AccessLevel = (typeof LEVELS)[number][0];

/** What someone may do without being asked for at the computer. From here it only goes down. */
export function AccessChoice({
  label,
  level,
  disabled,
  onLower,
}: {
  label: string;
  level: AccessLevel;
  disabled: boolean;
  onLower: (level: "ask" | "view") => void;
}) {
  const at = LEVELS.findIndex(([one]) => one === level);
  return (
    <div>
      <span className="access-who">{label}</span>
      <div className="access-choice" role="group" aria-label={label}>
        {LEVELS.map(([one, text], index) => (
          <button
            key={one}
            type="button"
            className="secondary"
            aria-pressed={index === at}
            disabled={index > at || (disabled && index !== at)}
            title={index > at ? "Turn this on at the device itself" : undefined}
            onClick={() => {
              if (index < at && one !== "control") onLower(one);
            }}
          >
            {text}
          </button>
        ))}
      </div>
    </div>
  );
}

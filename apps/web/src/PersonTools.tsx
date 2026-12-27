import { personTool, type PersonTool } from "@beacon-remote/protocol";
import { permissionNames } from "./permission-requests.js";

export const allTools: readonly PersonTool[] = personTool.options;

/** What a person may not use, in words for the list of people; nothing when there is no limit. */
export function withheldText(tools: readonly PersonTool[] | null | undefined) {
  if (!tools) return "";
  const withheld = allTools.filter((tool) => !tools.includes(tool));
  if (withheld.length === 0) return "";
  if (withheld.length === allTools.length) return "screen only, no tools";
  return `without ${withheld
    .map((tool) =>
      tool === "ui_tree"
        ? "screen structure"
        : permissionNames[tool].toLowerCase(),
    )
    .join(", ")}`;
}

/** The tools one person may use (ADR 0077). Off here cannot be allowed later on the computer. */
export function PersonTools({
  chosen,
  onChange,
  restart,
  disabled,
}: {
  chosen: readonly PersonTool[];
  onChange: (tools: PersonTool[]) => void;
  // Whether they may restart the computer; only for someone who may control it (ADR 0083).
  restart?: { allowed: boolean; onChange: (allowed: boolean) => void };
  disabled?: boolean;
}) {
  return (
    <fieldset className="person-tools" disabled={disabled}>
      <legend>They may use</legend>
      {allTools.map((tool) => (
        <label key={tool}>
          <input
            type="checkbox"
            checked={chosen.includes(tool)}
            onChange={(event) =>
              onChange(
                allTools.filter((other) =>
                  other === tool
                    ? event.target.checked
                    : chosen.includes(other),
                ),
              )
            }
          />
          {permissionNames[tool]}
        </label>
      ))}
      {restart && (
        <label>
          <input
            type="checkbox"
            checked={restart.allowed}
            onChange={(event) => restart.onChange(event.target.checked)}
          />
          Restart the computer
        </label>
      )}
      <small>
        What is off here cannot be turned on at the computer. What is on still
        follows that computer’s own settings.
        {restart &&
          " A restart works only on a computer you trust with control."}
      </small>
    </fieldset>
  );
}

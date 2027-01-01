import { useCallback, useEffect, useState, type FormEvent } from "react";
import type { PersonTool } from "@beacon-remote/protocol";
import { api, ApiError } from "./api.js";
import { allTools, PersonTools, withheldText } from "./PersonTools.js";

type Member = {
  id: string;
  email: string;
  role: "viewer" | "technician";
  group: string | null;
  computers: number;
  // Null means no limit.
  tools: PersonTool[] | null;
  mayRestart?: boolean;
};

// The people who may help with this account's computers (ADR 0037): all of them or one group, as a viewer or a
// technician. Each computer still asks its own person, and the shares appear on each computer's own list.
export function TeamPanel() {
  const [members, setMembers] = useState<Member[] | null>(null);
  const [groups, setGroups] = useState<string[]>([]);
  const [controlEnabled, setControlEnabled] = useState(false);
  const [email, setEmail] = useState("");
  const [role, setRole] = useState<Member["role"]>("viewer");
  const [group, setGroup] = useState("");
  const [tools, setTools] = useState<readonly PersonTool[]>(allTools);
  const [mayRestart, setMayRestart] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [loadError, setLoadError] = useState(false);
  const [loading, setLoading] = useState(true);
  const [notice, setNotice] = useState("");

  const load = useCallback(async () => {
    setLoading(true);
    setLoadError(false);
    try {
      const [team, machines, config] = await Promise.all([
        api<{ members: Member[] }>("team"),
        api<{ machines: { group: string | null }[] }>("machines"),
        api<{ controlEnabled?: boolean }>("media/config"),
      ]);
      setMembers(team.members);
      setGroups(
        [
          ...new Set(
            machines.machines.map((machine) => machine.group).filter(Boolean),
          ),
        ].sort() as string[],
      );
      setControlEnabled(config.controlEnabled === true);
    } catch {
      setLoadError(true);
    } finally {
      setLoading(false);
    }
  }, []);
  useEffect(() => {
    void load();
  }, [load]);

  async function add(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await api("team", {
        email: email.trim(),
        role,
        group: group || null,
        tools,
        mayRestart: mayRestart && role === "technician",
      });
      setEmail("");
      setTools(allTools);
      setMayRestart(false);
      await load();
      // The same whether or not the address has an account, so the page never says which addresses do.
      setNotice(
        "Team access saved. If they don’t have a Beacon Remote account yet, it starts once they make one and sign in.",
      );
    } catch (caught) {
      setError(
        caught instanceof ApiError && caught.status === 403
          ? "Sign out and in again first, then try again."
          : caught instanceof ApiError && caught.status === 409
            ? "The team is full. Remove someone first."
            : caught instanceof ApiError && caught.status === 400
              ? "Check the address. You can’t add your own account."
              : "Could not save team access. Try again.",
      );
    } finally {
      setBusy(false);
    }
  }
  async function remove(id: string) {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await api(`team/${id}/remove`, {});
      await load();
      setNotice("Team access removed.");
    } catch {
      setError("Could not remove that person.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="quiet-panel">
      <h2>Team</h2>
      <p>Give a trusted account access to every device or one group.</p>
      {loadError && (
        <p className="error" role="alert">
          Couldn’t refresh team access.{" "}
          <button
            className="secondary"
            disabled={loading}
            onClick={() => void load()}
          >
            Try again
          </button>
        </p>
      )}
      {notice && (
        <p role="status" className="notice">
          {notice}
        </p>
      )}
      {loading && members === null ? (
        <p role="status">Loading team access…</p>
      ) : members?.length ? (
        <ul className="support-list">
          {members.map((member) => (
            <li key={member.id}>
              <span>
                {member.email}
                <small>
                  {member.role === "technician" ? "Technician" : "Viewer"} ·{" "}
                  {member.group ? `group ${member.group}` : "all devices"} ·{" "}
                  {member.computers}{" "}
                  {member.computers === 1 ? "device" : "devices"}
                  {withheldText(member.tools) &&
                    ` · ${withheldText(member.tools)}`}
                  {member.mayRestart && " · may restart"}
                </small>
              </span>
              <button
                className="secondary"
                disabled={busy}
                onClick={() => void remove(member.id)}
              >
                Remove
              </button>
            </li>
          ))}
        </ul>
      ) : !loadError ? (
        <p className="note">No one is on your team.</p>
      ) : null}
      <form className="support-form" onSubmit={add}>
        <label>
          Their account email
          <input
            type="email"
            value={email}
            onChange={(event) => setEmail(event.target.value)}
            required
            autoComplete="off"
          />
        </label>
        <div className="support-form-row">
          <label>
            Role
            <select
              value={role}
              onChange={(event) =>
                setRole(event.target.value as Member["role"])
              }
            >
              <option value="viewer">Viewer (watch only)</option>
              {controlEnabled && (
                <option value="technician">
                  Technician (watch and control)
                </option>
              )}
            </select>
          </label>
          <label>
            Devices
            <select
              value={group}
              onChange={(event) => setGroup(event.target.value)}
            >
              <option value="">All devices</option>
              {groups.map((name) => (
                <option key={name} value={name}>
                  Group {name}
                </option>
              ))}
            </select>
          </label>
        </div>
        <PersonTools
          chosen={tools}
          onChange={setTools}
          restart={
            role === "technician"
              ? { allowed: mayRestart, onChange: setMayRestart }
              : undefined
          }
          disabled={busy}
        />
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        <button
          type="submit"
          disabled={busy || loading || loadError || !email.trim()}
        >
          {busy ? "Saving…" : "Add to team"}
        </button>
        <p className="note">Changing a member ends their open connections.</p>
      </form>
    </div>
  );
}

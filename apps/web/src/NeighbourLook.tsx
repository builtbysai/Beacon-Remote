import { useEffect, useState } from "react";
import type { Look, Machine } from "@beacon-remote/protocol";
import { api } from "./api.js";
import { lookLine } from "./timeline.js";

/**
 * For a computer that is gone: asks another of the owner's computers on its network whether it still answers there
 * (ADR 0128), and shows the answer. Offered only where such a computer's own user allows it.
 */
export function NeighbourLook({ machine }: { machine: Machine }) {
  const [look, setLook] = useState<Look | null>(null);
  const [error, setError] = useState("");
  const [asking, setAsking] = useState(false);
  const waiting = look !== null && look.answer === null && !look.late;
  useEffect(() => {
    if (machine.online || machine.phone || machine.revokedAt) {
      setLook(null);
      return;
    }
    let disposed = false;
    const read = () =>
      api<{ look: Look | null }>(`machines/${machine.id}/look`).then(
        (found) => {
          if (!disposed) setLook(found.look);
        },
        () => undefined,
      );
    void read();
    // Until the answer comes, or the question runs out.
    const timer = waiting ? setInterval(read, 3000) : undefined;
    return () => {
      disposed = true;
      if (timer) clearInterval(timer);
    };
  }, [machine.id, machine.online, machine.phone, machine.revokedAt, waiting]);
  if (machine.online || (!machine.canLook && !look)) return null;
  const ask = async () => {
    setError("");
    setAsking(true);
    try {
      const { via } = await api<{ via: string }>(
        `machines/${machine.id}/look`,
        {},
      );
      setLook({ via, answer: null, at: new Date().toISOString(), late: false });
    } catch (failure) {
      setError((failure as Error).message);
    } finally {
      setAsking(false);
    }
  };
  return (
    <div className="inspector-look">
      {look && <p role="status">{lookLine(look)}</p>}
      {machine.canLook && !waiting && (
        <button
          type="button"
          className="secondary"
          disabled={asking}
          onClick={() => void ask()}
          title="Another of your computers there checks whether it still answers on that network"
        >
          {look ? "Ask again" : "Ask a computer there to look"}
        </button>
      )}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}

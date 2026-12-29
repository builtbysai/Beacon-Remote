import { useEffect, useState } from "react";

/** Why it takes so long, for a computer that takes connections from its own network only (ADR 0109). */
export function OwnNetworkNote() {
  const [late, setLate] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), 6000);
    return () => clearTimeout(timer);
  }, []);
  return late ? (
    <span className="own-network">
      It only accepts connections from its own network.
    </span>
  ) : null;
}

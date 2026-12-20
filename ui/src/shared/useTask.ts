import { useRef, useState } from "react";
import { RpcError } from "../api/contracts";

export function useTask() {
  const active = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<RpcError>();
  const [message, setMessage] = useState<string>();

  async function run(task: () => Promise<string | undefined>) {
    if (active.current) return;
    active.current = true;
    setBusy(true);
    setError(undefined);
    setMessage(undefined);
    try {
      setMessage(await task());
    } catch (error) {
      setError(
        error instanceof RpcError ? error : new RpcError("rpc.internal"),
      );
    } finally {
      active.current = false;
      setBusy(false);
    }
  }

  return { busy, error, message, run };
}

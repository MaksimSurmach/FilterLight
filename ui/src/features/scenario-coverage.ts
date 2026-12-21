import type { CoreClient } from "../api/client";
import { RpcError } from "../api/contracts";
import type {
  CoverageBranch,
  FilterBinding,
  Game,
} from "../generated/contracts";

export async function readCoverage(
  client: CoreClient,
  game: Game,
  path: string,
  expected?: string,
  appearance = false,
  active: () => boolean = () => true,
) {
  const rows: CoverageBranch[] = [];
  let offset = 0,
    digest = expected;
  // Bound memory independently of the transport's variable page size.
  const maxBytes = 32 * 1024 * 1024;
  let bytes = 0;
  const encoder = new TextEncoder();
  const sent: number[] = [];
  while (bytes < maxBytes) {
    // The socket closes at 50 calls in a rolling second. Leave capacity
    // for other dashboard operations when several prefetched pages are ready.
    if (sent.length >= 40) {
      const oldest = sent.shift();
      if (oldest !== undefined) {
        const delay = Math.ceil(oldest + 1001 - performance.now());
        if (delay > 0)
          await new Promise((resolve) => setTimeout(resolve, delay));
      }
    }
    if (!active()) return undefined;
    sent.push(performance.now());
    const params = { game, path, coverage: true, coverageOffset: offset };
    const current = await client
      .call("filters.inspect", {
        ...params,
        ...(appearance ? { includeAppearance: true } : {}),
      })
      .catch((error) => {
        if (
          !appearance ||
          offset !== 0 ||
          !(error instanceof RpcError) ||
          error.code !== "rpc.invalid_params"
        )
          throw error;
        appearance = false;
        return client.call("filters.inspect", params);
      });
    digest ??= current.sourceSha256;
    if (!digest || current.sourceSha256 !== digest || !current.coverage)
      return undefined;
    bytes += encoder.encode(JSON.stringify(current.coverage)).length;
    if (bytes > maxBytes) return undefined;
    rows.push(...current.coverage);
    if (current.nextCoverageOffset === undefined)
      return { rows, digest, appearance };
    if (!current.coverage.length || current.nextCoverageOffset !== rows.length)
      return undefined;
    offset = current.nextCoverageOffset;
  }
  return undefined;
}

export function projectBindings(
  rows: CoverageBranch[],
  bindings: FilterBinding[],
) {
  const events = new Map(bindings.map((b) => [b.blockId, b.eventName]));
  return rows
    .filter((r) => r.kind === "Show")
    .flatMap((branch) => {
      const ids = new Set([
        branch.blockId,
        ...branch.members.map((m) => m.blockId),
      ]);
      return Array.from(ids).flatMap((id) => {
        const event = events.get(id);
        if (!event) return [];
        const whole = branch.blockId === id;
        const names = branch.members
          .filter((m) => whole || m.blockId === id)
          .map((m) => m.name);
        return [{ id, event, branch, names, whole }];
      });
    });
}

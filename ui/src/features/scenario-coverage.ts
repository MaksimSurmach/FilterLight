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
) {
  const rows: CoverageBranch[] = [];
  let offset = 0,
    digest = expected;
  for (let count = 0; count < 64; count++) {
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
    rows.push(...current.coverage);
    if (current.nextCoverageOffset === undefined) return { rows, digest };
    if (current.nextCoverageOffset <= offset) break;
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

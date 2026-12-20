import type { CoreClient } from "../api/client";
import {
  type ConfigOperation,
  RpcError,
  schema,
  strictValidator,
} from "../api/contracts";
import type { ConfigDocument } from "../generated/contracts";

export interface ConfigActions {
  client: CoreClient;
  enabled: boolean;
  can(method: Parameters<CoreClient["call"]>[0]): boolean;
  refresh(): Promise<ConfigDocument>;
}

export async function patchConfig(
  config: ConfigActions,
  revision: number,
  patch: ConfigOperation[],
) {
  await config.client.call("config.patch", { revision, patch });
  return config.refresh();
}

export async function validateConfig(
  config: ConfigActions,
  document: ConfigDocument,
) {
  const result = strictValidator().validate(schema.config, document);
  if (!result.isValid)
    throw new RpcError(
      "rpc.invalid_params",
      result.violations.map(({ path }) => path),
    );
  await config.client.call("config.validate", { document });
}

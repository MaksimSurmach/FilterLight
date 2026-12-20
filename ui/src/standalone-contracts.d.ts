/// <reference types="vite/client" />

declare module "virtual:filterlight-strict-contracts" {
  import type { ValidateFunction } from "ajv";
  const validators: ReadonlyMap<string, ValidateFunction>;
  export default validators;
}

declare module "virtual:filterlight-output-contracts" {
  import type { ValidateFunction } from "ajv";
  const validators: ReadonlyMap<string, ValidateFunction>;
  export default validators;
}

import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import { App } from "./App";

test("renders the FilterLight heading", () => {
  expect(renderToStaticMarkup(<App />)).toContain("<h1>FilterLight</h1>");
});

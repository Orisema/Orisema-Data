import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import html from "../index.html?raw";
import metadata from "../package.json";
import App from "./App";
import { downloadCsv } from "./csv";
import { initialWorkbench, loadWorkbench, saveWorkbench } from "./workbench";

it("identifies Orisema Data in the workbench, browser and package", () => {
  const markup = renderToStaticMarkup(
    <QueryClientProvider client={new QueryClient()}>
      <App />
    </QueryClientProvider>,
  );
  expect(markup.match(/<h1>(.*?)<\/h1>/)?.[1].replace(/<[^>]+>/g, "")).toBe(
    "Orisema Data",
  );
  expect(html).toMatch(/<title>Orisema Data — SQL Client<\/title>/);
  expect(metadata.name).toBe("orisema-data-web");
  expect(metadata.license).toBe("AGPL-3.0-only");
});

it("downloads CSV with the Orisema Data prefix and a filesystem-safe UTC timestamp", () => {
  const link = { download: "", click: vi.fn() };
  vi.stubGlobal("document", { createElement: () => link });
  try {
    downloadCsv({
      columns: [],
      rows: [],
      row_count: 0,
      affected_rows: 0,
      execution_time_ms: 0,
      truncated: false,
    });
    expect(link.click).toHaveBeenCalledOnce();
    expect(link.download).toMatch(
      /^orisema-data-\d{4}-\d\d-\d\dT\d\d-\d\d-\d\d\.\d{3}Z\.csv$/,
    );
  } finally {
    vi.unstubAllGlobals();
  }
});

it("keeps reading and writing the original browser workbench", () => {
  const key = "rustdb.workbench.v1";
  const existing = initialWorkbench();
  existing.tabs[0].sql = "SELECT 42";
  const storage = new Map([[key, JSON.stringify(existing)]]);
  vi.stubGlobal("localStorage", {
    getItem: storage.get.bind(storage),
    setItem: storage.set.bind(storage),
  });
  try {
    const loaded = loadWorkbench();
    expect(loaded).toEqual(existing);
    loaded.tabs[0].sql = "SELECT 43";
    saveWorkbench(loaded);
    expect(storage.get(key)).toBe(JSON.stringify(loaded));
  } finally {
    vi.unstubAllGlobals();
  }
});

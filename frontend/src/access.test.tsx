import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import Access from "./Access";
import { api, sessionToken } from "./api";

it("keeps the workbench unmounted until session verification", () => {
  const html = renderToStaticMarkup(<Access />);
  expect(html).toContain('type="password"');
  expect(html).not.toContain("connection-controls");
});

it("sends only the current CSRF token on same-origin mutations", async () => {
  const request = vi.fn().mockImplementation(async () => new Response(null, { status: 204 }));
  vi.stubGlobal("fetch", request);
  try {
    sessionToken("first");
    await api("/connections");
    sessionToken("rotated");
    await api("/connections/example/test", "POST");
    await api("/queries/example", "DELETE");
    expect(request.mock.calls[0][1].headers).not.toHaveProperty("X-CSRF-Token");
    for (const [url, init] of request.mock.calls.slice(1)) {
      expect(init.mode).toBe("same-origin");
      expect(init.headers["X-CSRF-Token"]).toBe("rotated");
      expect(url).not.toContain("rotated");
    }
  } finally {
    sessionToken("");
    vi.unstubAllGlobals();
  }
});

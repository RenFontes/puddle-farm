import {
  parseRankingControl,
  rankingControlQuery,
  withRankingControl,
} from "../../../src/lib/ranking-control";

describe("ranking control filters", () => {
  test("parses supported controls case-insensitively", () => {
    expect(parseRankingControl("classic")).toBe("Classic");
    expect(parseRankingControl("NEXUS")).toBe("Nexus");
    expect(parseRankingControl(["Classic", "Nexus"])).toBe("Classic");
  });

  test.each([undefined, "", "unknown", "Unknown", ["bad"]])(
    "ignores unsupported control values %j",
    (value) => {
      expect(parseRankingControl(value)).toBeNull();
    },
  );

  test("builds canonical query strings and preserves other paths", () => {
    expect(rankingControlQuery("Classic")).toBe("?control=classic");
    expect(rankingControlQuery("Nexus")).toBe("?control=nexus");
    expect(rankingControlQuery(null)).toBe("");
    expect(withRankingControl("/top/SO/50/100", "Nexus")).toBe(
      "/top/SO/50/100?control=nexus",
    );
  });
});

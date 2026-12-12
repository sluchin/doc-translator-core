/**
 * Copyright (c) 2026 Tetsuya Higashi
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { describe, expect, it } from "vitest";
import { searchRoot, toResults } from "./search";

const PATTERN = /^\/([^/]+)\//;

describe("searchRoot", () => {
  it("検索しないサイトは, undefined", () => {
    expect(
      searchRoot({ pathPrefix: "/", versions: undefined }, "https://docs.example.com/a.html"),
    ).toBeUndefined();
    expect(
      searchRoot(
        { search: false, pathPrefix: "/", versions: undefined },
        "https://docs.example.com/a.html",
      ),
    ).toBeUndefined();
  });

  it("版があれば, 版のパスまでがルート", () => {
    const profile = {
      search: true,
      pathPrefix: "/",
      versions: { selector: "a", pattern: PATTERN },
    };
    expect(searchRoot(profile, "https://docs.example.com/4.4.0/kernel/index.html#x")).toBe(
      "https://docs.example.com/4.4.0/",
    );
    // 版が分からないページは, 検索しない
    expect(searchRoot(profile, "https://docs.example.com/index.html")).toBeUndefined();
    // 末尾が `/` でないパターンでも, `/` で終わる
    const loose = { ...profile, versions: { selector: "a", pattern: /^\/v([^/]+)/ } };
    expect(searchRoot(loose, "https://docs.example.com/v2/a.html")).toBe(
      "https://docs.example.com/v2/",
    );
  });

  it("版がなければ, パスの先頭がルート", () => {
    expect(
      searchRoot(
        { search: true, pathPrefix: "/docs/", versions: undefined },
        "https://docs.example.com/docs/a.html",
      ),
    ).toBe("https://docs.example.com/docs/");
  });

  it("読めない URL は, undefined", () => {
    expect(
      searchRoot({ search: true, pathPrefix: "/", versions: undefined }, "not a url"),
    ).toBeUndefined();
  });
});

describe("toResults", () => {
  it("パスを, ルートからの絶対 URL にする", () => {
    expect(
      toResults("https://docs.example.com/4.4.0/", [
        { path: "kernel/a.html#b", title: "B", page: "A", score: 100 },
        { path: "index.html", title: "Home", page: "Home", score: 1 },
      ]),
    ).toEqual([
      { url: "https://docs.example.com/4.4.0/kernel/a.html#b", title: "B", page: "A" },
      { url: "https://docs.example.com/4.4.0/index.html", title: "Home", page: "Home" },
    ]);
  });
});

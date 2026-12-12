/**
 * Copyright (c) 2026 Tetsuya Higashi
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import type { SiteProfile } from "./profile";

/** Rust 側の検索の結果 1 件 (版のルートからの相対パスで返る). */
export interface SearchHit {
  /** 版のルートからのパス (`kernel/index.html#anchor`). */
  readonly path: string;
  /** 見出し (ページの先頭なら, ページの題名). */
  readonly title: string;
  /** ページの題名. */
  readonly page: string;
  /** 点 (大きいほど, よく合う). */
  readonly score: number;
}

/** 画面に出す検索の結果 1 件. */
export interface SearchResult {
  /** ページの絶対 URL (見出しなら, アンカーつき). */
  readonly url: string;
  /** 見出し. */
  readonly title: string;
  /** ページの題名. */
  readonly page: string;
}

/**
 * 検索の索引がある, 版のルートの URL を求める (その URL に `searchindex.js` がある).
 *
 * @param profile サイトの設定 (`search` が真でなければ, 検索しない)
 * @param url 今のページの URL
 * @returns 版のルートの URL (`/` で終わる). 検索しないサイトか, 版が分からなければ undefined
 */
export function searchRoot(
  profile: Pick<SiteProfile, "search" | "versions" | "pathPrefix">,
  url: string,
): string | undefined {
  if (profile.search !== true) {
    return undefined;
  }
  try {
    const parsed = new URL(url);
    if (profile.versions === undefined) {
      return parsed.origin + profile.pathPrefix;
    }
    const match = profile.versions.pattern.exec(parsed.pathname);
    if (match === null) {
      return undefined;
    }
    const root = parsed.origin + parsed.pathname.slice(0, match.index + match[0].length);
    return root.endsWith("/") ? root : `${root}/`;
  } catch {
    return undefined;
  }
}

/**
 * 検索の結果を, 画面に出す形にする (パスを, 絶対 URL にする).
 *
 * @param root 版のルートの URL
 * @param hits Rust 側の結果
 * @returns 画面に出す結果 (同じ順)
 */
export function toResults(root: string, hits: readonly SearchHit[]): SearchResult[] {
  return hits.map((hit) => ({ url: root + hit.path, title: hit.title, page: hit.page }));
}

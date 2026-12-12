// Copyright (c) 2026 Tetsuya Higashi
//
// SPDX-License-Identifier: GPL-3.0-or-later

//! 検索 (`search.rs`)の単体テスト (索引は, テストのための作り物).

use doc_translator_core::search::*;

/// 3 ページの, 作り物の索引 (ページ 0: 概要, ページ 1: 割り込み, ページ 2: タイマ).
const INDEX: &str = r#"Search.setIndex({
  "docnames": ["index", "kernel/interrupts", "kernel/timers"],
  "titles": ["Overview", "Interrupts", "Timers"],
  "terms": {"interrupt": [1, 2], "timer": 2, "gpio": [0, 1], "stale": 9},
  "titleterms": {"interrupt": 1, "timer": 2},
  "alltitles": {
    "Overview": [[0, null]],
    "Interrupts": [[1, ""]],
    "Timers": [[2, ""]],
    "Interrupt handlers": [[1, "handlers"], [9, "gone"]],
    "Timer interrupt": [[2, "timer-interrupt"]]
  },
  "objects": {}
});"#;

fn index() -> Index {
    parse_index(INDEX).unwrap()
}

fn paths(hits: &[Hit]) -> Vec<&str> {
    hits.iter().map(|hit| hit.path.as_str()).collect()
}

#[test]
fn parse_index_rejects_other_formats() {
    assert!(parse_index("var x = 1;").is_err());
    assert!(parse_index("Search.setIndex({}").is_err());
    assert!(parse_index("Search.setIndex({});").is_err());
    assert!(parse_index("Search.setIndex(not json)").is_err());
    // 末尾の `;` と空白は, あってもなくてもよい
    assert!(parse_index(&INDEX.replace(");", ")")).is_ok());
    assert!(parse_index(&format!("\n{INDEX}\n")).is_ok());
}

#[test]
fn search_returns_nothing_for_an_empty_query() {
    assert!(index().search("", 10).is_empty());
    assert!(index().search("   ", 10).is_empty());
}

#[test]
fn search_ranks_the_headings_before_the_pages() {
    let hits = index().search("Interrupt", 10);
    assert_eq!(
        paths(&hits),
        [
            "kernel/interrupts.html",
            "kernel/interrupts.html#handlers",
            "kernel/timers.html#timer-interrupt",
            "kernel/timers.html",
        ]
    );
    assert_eq!(hits[0].title, "Interrupts");
    assert_eq!(hits[0].page, "Interrupts");
    assert_eq!(hits[1].title, "Interrupt handlers");
    assert_eq!(hits[1].page, "Interrupts");
    // ページは, 見出しとして出ていないときだけ, 本文の言葉で出る
    assert_eq!(hits[3].title, "Timers");
    assert_eq!(hits[3].score, 1);
}

#[test]
fn search_gives_a_bonus_to_the_heading_that_equals_the_query() {
    let hits = index().search("interrupts", 10);
    assert_eq!(hits[0].path, "kernel/interrupts.html");
    assert_eq!(hits[0].score, 150);
}

#[test]
fn search_finds_pages_by_the_words_of_the_body_and_requires_all_words() {
    let hits = index().search("GPIO", 10);
    assert_eq!(paths(&hits), ["index.html", "kernel/interrupts.html"]);
    assert_eq!(hits[0].title, "Overview");
    assert!(hits.iter().all(|hit| hit.score == 1));
    // 全ての言葉を含むページだけ
    assert_eq!(paths(&index().search("gpio timer", 10)), Vec::<&str>::new());
    assert_eq!(
        paths(&index().search("gpio interrupt", 10)),
        ["kernel/interrupts.html"]
    );
}

#[test]
fn search_matches_the_stem_and_the_prefix_of_long_words() {
    // 複数形は, 語尾を取った形で探す
    assert!(!index().search("timers", 10).is_empty());
    assert!(!index().search("interrupting", 10).is_empty());
    // 前方一致 (3 文字以上)
    assert!(!index().search("inter", 10).is_empty());
    // 短い言葉は, 前方一致にしない
    assert!(index().search("in", 10).iter().all(|hit| hit.score >= 100));
    assert!(index().search("zzz", 10).is_empty());
}

#[test]
fn search_limits_the_hits_and_ignores_the_unknown_pages() {
    assert_eq!(index().search("interrupt", 1).len(), 1);
    // 索引にないページ (9) は, 結果に出さない
    assert!(
        index()
            .search("stale", 10)
            .iter()
            .all(|hit| !hit.path.contains("gone"))
    );
    assert!(index().search("stale", 10).is_empty());
}

#[tokio::test]
async fn cache_loads_once_per_root_and_keeps_the_failures_out() {
    let cache = SearchCache::default();
    let first = cache
        .get_or_load("https://x/1/", async { parse_index(INDEX) })
        .await
        .unwrap();
    // 同じルートなら, 読み込む処理は動かない
    let again = cache
        .get_or_load("https://x/1/", async { Err("not called".to_string()) })
        .await
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &again));
    // ルートが変われば, 取り直す. 失敗は, 覚えない
    assert_eq!(
        cache
            .get_or_load("https://x/2/", async { Err("boom".to_string()) })
            .await
            .unwrap_err(),
        "boom"
    );
    let other = cache
        .get_or_load("https://x/2/", async { parse_index(INDEX) })
        .await
        .unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &other));
}

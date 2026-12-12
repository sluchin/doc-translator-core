// Copyright (c) 2026 Tetsuya Higashi
//
// SPDX-License-Identifier: GPL-3.0-or-later

//! ドキュメントの検索 (Sphinx の検索の索引 `searchindex.js` を読んで, ページと見出しを探す).
//!
//! 索引は大きい (数 MB から十数 MB) ので, 画面へは送らずに, ここで解析して, 覚えておく.
//! 画面へは, 検索の結果の一覧だけを返す.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// 検索の結果の, 最大の件数.
pub const MAX_HITS: usize = 50;

/// 前方一致で探す言葉の, 最小の長さ (短い言葉は, 前方一致で, 合いすぎる).
const MIN_PREFIX: usize = 3;

/// 見出しが合ったときの点.
const HEADING_SCORE: u32 = 100;

/// 検索語と見出しが, 全体で一致したときの, 追加の点.
const EXACT_BONUS: u32 = 50;

/// ページの題名の言葉に合ったときの点.
const TITLE_TERM_SCORE: u32 = 10;

/// ページの本文の言葉に合ったときの点.
const BODY_TERM_SCORE: u32 = 1;

/// 索引の JavaScript の, 前と後ろの飾り.
const PREFIX: &str = "Search.setIndex(";

/// 言葉に対する, ページの番号 (1 つか, 複数).
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Pages {
    /// 1 ページだけ.
    One(usize),
    /// 複数のページ.
    Many(Vec<usize>),
}

impl Pages {
    /// ページの番号の一覧にする.
    fn to_vec(&self) -> Vec<usize> {
        match self {
            Pages::One(page) => vec![*page],
            Pages::Many(pages) => pages.clone(),
        }
    }
}

/// 索引の JSON (使う項目だけ).
#[derive(Debug, Deserialize)]
struct RawIndex {
    /// ページの名前 (拡張子なしのパス).
    docnames: Vec<String>,
    /// ページの題名 (`docnames` と同じ順).
    titles: Vec<String>,
    /// 本文の言葉.
    terms: HashMap<String, Pages>,
    /// 題名の言葉.
    titleterms: HashMap<String, Pages>,
    /// 見出し. 言葉ごとに, ページの番号とアンカー (ページの題名は, 空か null).
    alltitles: HashMap<String, Vec<(usize, Option<String>)>>,
}

/// 見出し 1 つ.
#[derive(Debug)]
struct Heading {
    /// 小文字にした見出し (探すため).
    lower: String,
    /// 見出し.
    text: String,
    /// ページの番号.
    page: usize,
    /// アンカー (ページの先頭なら空).
    anchor: String,
}

/// 検索の結果 1 件.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    /// ページの名前から作った, 版のルートからの相対パス (`kernel/index.html#anchor`).
    pub path: String,
    /// 見出し (ページの先頭なら, ページの題名).
    pub title: String,
    /// ページの題名.
    pub page: String,
    /// 点 (大きいほど, よく合う).
    pub score: u32,
}

/// 解析した索引.
#[derive(Debug)]
pub struct Index {
    /// ページの名前.
    docnames: Vec<String>,
    /// ページの題名.
    titles: Vec<String>,
    /// 本文の言葉.
    terms: HashMap<String, Vec<usize>>,
    /// 題名の言葉.
    title_terms: HashMap<String, Vec<usize>>,
    /// 見出し.
    headings: Vec<Heading>,
}

/// 索引の JavaScript (`Search.setIndex({...})`) を解析する.
///
/// # Arguments
///
/// * `text` - `searchindex.js` の中身.
///
/// # Returns
///
/// 索引. 形が違うか, 読めなければエラー.
pub fn parse_index(text: &str) -> Result<Index, String> {
    let body = text
        .trim()
        .strip_prefix(PREFIX)
        .ok_or("The search index has an unexpected format")?
        .trim_end_matches(';')
        .strip_suffix(')')
        .ok_or("The search index has an unexpected format")?;
    let raw: RawIndex = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let pages = raw.docnames.len();
    let valid = |page: &usize| *page < pages;
    let convert = |map: HashMap<String, Pages>| -> HashMap<String, Vec<usize>> {
        map.into_iter()
            .map(|(word, list)| {
                let mut list = list.to_vec();
                list.retain(valid);
                (word, list)
            })
            .collect()
    };
    let mut headings = Vec::new();
    for (text, entries) in raw.alltitles {
        for (page, anchor) in entries.into_iter().filter(|(page, _)| valid(page)) {
            headings.push(Heading {
                lower: text.to_lowercase(),
                text: text.clone(),
                page,
                anchor: anchor.unwrap_or_default(),
            });
        }
    }
    // 結果を, 実行のたびに同じ順にするため, 並べておく
    headings.sort_by(|a, b| (a.page, &a.anchor).cmp(&(b.page, &b.anchor)));
    Ok(Index {
        titles: raw.titles,
        terms: convert(raw.terms),
        title_terms: convert(raw.titleterms),
        docnames: raw.docnames,
        headings,
    })
}

/// 検索語を, 小文字の言葉に分ける.
fn split_words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// 索引は, 英語の言葉の語尾を取った形 (複数形の `s` など) で持つので, 検索語の語尾を取った形も試す.
fn variants(word: &str) -> Vec<String> {
    let mut list = vec![word.to_string()];
    for suffix in ["ing", "es", "ed", "s"] {
        if let Some(stem) = word.strip_suffix(suffix)
            && stem.len() >= MIN_PREFIX
        {
            list.push(stem.to_string());
        }
    }
    list
}

impl Index {
    /// 言葉に合うページを, 点つきで集める (完全に一致するか, 長い言葉は前方一致).
    fn pages_for(&self, word: &str) -> HashMap<usize, u32> {
        let mut found: HashMap<usize, u32> = HashMap::new();
        for variant in variants(word) {
            for (map, score) in [
                (&self.title_terms, TITLE_TERM_SCORE),
                (&self.terms, BODY_TERM_SCORE),
            ] {
                let prefix = variant.len() >= MIN_PREFIX;
                for (key, pages) in map {
                    if *key == variant || (prefix && key.starts_with(&variant)) {
                        for page in pages {
                            let entry = found.entry(*page).or_insert(0);
                            *entry = (*entry).max(score);
                        }
                    }
                }
            }
        }
        found
    }

    /// 検索語に合うページと見出しを探す (全ての言葉を含むもの).
    ///
    /// 見出しに全ての言葉が入っているものを先に, 次に, 全ての言葉が本文か題名にあるページを返す.
    ///
    /// # Arguments
    ///
    /// * `query` - 検索語 (空白で区切った言葉. 大文字と小文字は区別しない).
    /// * `limit` - 返す件数の上限.
    ///
    /// # Returns
    ///
    /// 点の大きい順の結果. 検索語が空なら, 空.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let words = split_words(query);
        if words.is_empty() {
            return Vec::new();
        }
        let whole = words.join(" ");
        let mut hits: Vec<Hit> = Vec::new();
        let mut seen: HashSet<(usize, String)> = HashSet::new();
        for heading in &self.headings {
            if words.iter().all(|word| heading.lower.contains(word)) {
                let bonus = if heading.lower == whole {
                    EXACT_BONUS
                } else {
                    0
                };
                seen.insert((heading.page, heading.anchor.clone()));
                hits.push(self.hit(
                    heading.page,
                    &heading.anchor,
                    &heading.text,
                    HEADING_SCORE + bonus,
                ));
            }
        }
        let mut totals: Option<HashMap<usize, u32>> = None;
        for word in &words {
            let pages = self.pages_for(word);
            totals = Some(match totals {
                None => pages,
                Some(previous) => previous
                    .into_iter()
                    .filter_map(|(page, score)| pages.get(&page).map(|more| (page, score + more)))
                    .collect(),
            });
        }
        for (page, score) in totals.unwrap_or_default() {
            if seen.insert((page, String::new())) {
                hits.push(self.hit(page, "", &self.titles[page], score));
            }
        }
        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.path.len().cmp(&b.path.len()))
                .then_with(|| a.path.cmp(&b.path))
        });
        hits.truncate(limit);
        hits
    }

    /// 結果 1 件を作る.
    fn hit(&self, page: usize, anchor: &str, title: &str, score: u32) -> Hit {
        let mut path = format!("{}.html", self.docnames[page]);
        if !anchor.is_empty() {
            path.push('#');
            path.push_str(anchor);
        }
        Hit {
            path,
            title: title.to_string(),
            page: self.titles[page].clone(),
            score,
        }
    }
}

/// 解析した索引を, 1 つだけ覚えておく (版ごとの索引. 版が変われば, 取り直す).
#[derive(Debug, Default)]
pub struct SearchCache {
    /// 覚えている索引と, その版のルートの URL.
    slot: Mutex<Option<(String, Arc<Index>)>>,
}

impl SearchCache {
    /// 覚えている索引 (同じルートのとき).
    fn get(&self, root: &str) -> Option<Arc<Index>> {
        let slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        slot.as_ref()
            .filter(|(saved, _)| saved == root)
            .map(|(_, index)| Arc::clone(index))
    }

    /// 索引を覚える.
    fn set(&self, root: &str, index: &Arc<Index>) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some((root.to_string(), Arc::clone(index)));
    }

    /// 覚えている索引を返す. なければ, `load` で作って覚える.
    ///
    /// # Arguments
    ///
    /// * `root` - 版のルートの URL (これが同じなら, 同じ索引).
    /// * `load` - 索引を取得して解析する処理 (覚えていないときだけ実行する).
    ///
    /// # Returns
    ///
    /// 索引. `load` が失敗したら, そのエラー (覚えない).
    pub async fn get_or_load(
        &self,
        root: &str,
        load: impl Future<Output = Result<Index, String>>,
    ) -> Result<Arc<Index>, String> {
        if let Some(index) = self.get(root) {
            return Ok(index);
        }
        let index = Arc::new(load.await?);
        self.set(root, &index);
        Ok(index)
    }
}

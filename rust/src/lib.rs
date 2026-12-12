// Copyright (c) 2026 Tetsuya Higashi
//
// SPDX-License-Identifier: GPL-3.0-or-later

//! ドキュメントを, 開いたときに翻訳して表示するアプリの, 共通の Rust 側.
//!
//! ページの取得と翻訳の依頼 (API キーを使う通信) を受け持つ. HTML の解析と表示は, フロントエンド.
//! アプリ (`*-doc-trans`) は, [`builder`] に, サイトの設定 [`Site`] を渡して使う.

pub mod commands;
pub mod docs;
pub mod free;
pub mod logging;
pub mod plain;
pub mod search;
pub mod settings;
pub mod translate;

use std::io::Write;
use std::sync::atomic::Ordering;

use tauri::{Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_fs::{FsExt, OpenOptions};

use commands::AppState;
pub use docs::Site;
use plain::PlainTranslator;
use settings::{Update, View};

/// キャッシュを保存するまで待つ時間 (続けて翻訳したときは, まとめて 1 回だけ書く).
const SAVE_DELAY: std::time::Duration = std::time::Duration::from_secs(2);

/// ML Kit (Android のプラグイン) を, プレーンテキストの翻訳として使う.
struct MlKit {
    app: tauri::AppHandle,
}

#[cfg(not(tarpaulin_include))]
impl PlainTranslator for MlKit {
    fn translate_plain(
        &self,
        texts: &[String],
    ) -> impl std::future::Future<Output = Result<Vec<String>, String>> + Send {
        use tauri_plugin_mlkit::MlkitExt;

        let app = self.app.clone();
        let texts = texts.to_vec();

        async move {
            app.mlkit()
                .translate(texts)
                .await
                .map_err(|e| e.to_string())
        }
    }
}

/// ML Kit が使えるか (Android だけ).
const MLKIT_AVAILABLE: bool = cfg!(target_os = "android");

// 画面から呼ぶコマンド. 中身は `commands` にあり, ここでは, アプリの状態を渡すだけ.

/// ドキュメントのページの HTML を取得する.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn fetch_page(state: State<'_, AppState>, url: String) -> Result<String, String> {
    commands::fetch(&state, &url, docs::Kind::Html).await
}

/// サイトの JSON ファイル (メニューなど) を取得する.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn fetch_json(state: State<'_, AppState>, url: String) -> Result<String, String> {
    commands::fetch(&state, &url, docs::Kind::Json).await
}

/// サイトの CSS を取得する (サイトの見た目で表示するため. ホストが違えば通信しないで失敗する).
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn fetch_css(state: State<'_, AppState>, url: String) -> Result<String, String> {
    commands::fetch(&state, &url, docs::Kind::Css).await
}

/// ドキュメントを検索する (版のルートの `searchindex.js` を, 初めて使うときに取得して, 覚えておく).
///
/// `root` は, 版のルートの URL (`https://host/4.4.0/` のように, `/` で終わる).
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn search_docs(
    state: State<'_, AppState>,
    root: String,
    query: String,
) -> Result<Vec<search::Hit>, String> {
    let url = format!("{root}searchindex.js");
    let index = state
        .search
        .get_or_load(&root, async {
            let text = commands::fetch(&state, &url, docs::Kind::Script).await?;
            search::parse_index(&text)
        })
        .await?;
    Ok(index.search(&query, search::MAX_HITS))
}

/// ML Kit が動くかを確かめる (翻訳のモデルを取得して, 短い文章を翻訳する. 設定の画面から呼ぶ).
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn check_mlkit(app: tauri::AppHandle) -> Result<String, String> {
    commands::check_mlkit(&MlKit { app }, MLKIT_AVAILABLE).await
}

/// 文章 (HTML の断片) を日本語に翻訳する. 同じ文章は, キャッシュから返す.
///
/// `scope` (ドキュメントの版など) があれば, その範囲ごとに, 別のキャッシュにする. `fresh` なら,
/// キャッシュにある文章も, 翻訳し直す.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn translate(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    texts: Vec<String>,
    scope: Option<String>,
    fresh: Option<bool>,
) -> Result<Vec<String>, String> {
    let mlkit = MlKit { app: app.clone() };
    let translated = commands::translate(
        &state,
        mlkit,
        MLKIT_AVAILABLE,
        &texts,
        scope.as_deref(),
        fresh.unwrap_or(false),
    )
    .await;
    if translated.changed {
        schedule_save(&app);
    }
    translated.result
}

/// キャッシュの保存を予約する ([`SAVE_DELAY`] のあとに, 1 回だけ書く).
///
/// 依頼のたびに, キャッシュ全体 (数 MB になる) を書き直すと, 遅くなる. 続けて翻訳したときは, まとめて書く.
/// 書くのは, 別のスレッドで行う (翻訳を止めない). キャッシュが書けなくても, 翻訳は続ける.
#[cfg(not(tarpaulin_include))]
fn schedule_save(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    if state.save_pending.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SAVE_DELAY).await;
        let _ = tokio::task::spawn_blocking(move || commands::save_cache(&app.state::<AppState>()))
            .await;
    });
}

/// 書き出すファイルの名前 (サイトのホストと, 日時). 日時が数字とハイフンでなければ, 日時を付けない.
pub fn export_name(host: &str, stamp: &str) -> String {
    stamped_name(host, "cache", stamp, "json")
}

/// ログを書き出すファイルの名前 (サイトのホストと, 日時). 日時の扱いは [`export_name`] と同じ.
pub fn log_export_name(host: &str, stamp: &str) -> String {
    stamped_name(host, "log", stamp, "txt")
}

/// `<ホスト>-<種類>-<日時>.<拡張子>` の名前を作る (日時が数字とハイフンでなければ, 日時を付けない).
fn stamped_name(host: &str, kind: &str, stamp: &str, extension: &str) -> String {
    let base = format!("{}-{kind}", host.replace('.', "-"));
    if !stamp.is_empty() && stamp.chars().all(|c| c.is_ascii_digit() || c == '-') {
        format!("{base}-{stamp}.{extension}")
    } else {
        format!("{base}.{extension}")
    }
}

/// 書き出しの結果.
#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Exported {
    /// 保存の画面で, 保存した (PC).
    Saved,
    /// Google Drive のアプリ (なければ共有先の一覧) に渡した. 保存は, 利用者が Drive の画面で行う (Android).
    Shared,
    /// 保存の画面でやめた.
    Cancelled,
}

/// 翻訳のキャッシュを書き出す.
///
/// Android は, Google Drive のアプリの「ドライブに保存」の画面に渡す (Android の保存の画面は, 機種によって,
/// Drive を選べない). PC は, 保存の画面を開く (PC 版の Google Drive のフォルダも選べる).
/// 別の端末で [`import_cache`] で読み込むと, 翻訳を引き継げる.
///
/// `stamp` は, 書き出した日時 (画面が, 端末の時刻で作る. 例: `20261017-1530`). Google Drive は, 同じ名前でも
/// 上書きしないので, 名前に日時を入れて, どれが新しいか分かるようにする.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn export_cache(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    stamp: String,
) -> Result<Exported, String> {
    let snapshot = commands::cache_snapshot(&state)?;
    // ファイルの名前は, アプリ (サイト) ごとに分ける (別のアプリのキャッシュと, 取り違えない)
    let name = export_name(state.site.host, &stamp);

    export_text(&app, name, move || translate::entries_to_json(&snapshot)).await
}

/// 文章をファイルに書き出す (Android は Google Drive のアプリに渡す. PC は保存の画面を開く).
///
/// `content` は, 書き出す文章を作る関数 (大きいので別のスレッドで作る).
#[cfg(not(tarpaulin_include))]
async fn export_text(
    app: &tauri::AppHandle,
    name: String,
    content: impl FnOnce() -> String + Send + 'static,
) -> Result<Exported, String> {
    if MLKIT_AVAILABLE {
        // Android: キャッシュのディレクトリに書いて, Drive に渡す (`FileProvider` が渡せるのは, そこだけ)
        use tauri_plugin_mlkit::MlkitExt;

        let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?;
        let path = dir.join(&name);
        let file = path.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(file, content())
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        app.mlkit()
            .share_to_drive(path.to_string_lossy().into_owned())
            .await
            .map_err(|e| e.to_string())?;
        return Ok(Exported::Shared);
    }
    let dialog = app.dialog().file().set_file_name(name);
    let Some(path) = tokio::task::spawn_blocking(move || dialog.blocking_save_file())
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(Exported::Cancelled);
    };
    let fs_app = app.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        let mut file = fs_app.fs().open(path, options).map_err(|e| e.to_string())?;
        file.write_all(content().as_bytes())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(Exported::Saved)
}

/// アプリのログの末尾を返す (ローテート済みのファイルも含めて, [`logging::MAX_READ_BYTES`] まで).
///
/// 設定の画面の「ログを見る」から呼ぶ.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn read_log(state: State<'_, AppState>) -> Result<String, String> {
    commands::read_log(&state)
}

/// アプリのログを消す.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
fn clear_log(state: State<'_, AppState>) -> Result<(), String> {
    commands::clear_log(&state)
}

/// アプリのログを書き出す (書き出し方は, 翻訳のキャッシュと同じ. `stamp` は書き出した日時).
///
/// 問題が起きたときに, ログをほかの端末で見たり, 送ったりするために使う.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn export_log(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    stamp: String,
) -> Result<Exported, String> {
    let dir = state.dir.clone();
    let name = log_export_name(state.site.host, &stamp);

    export_text(&app, name, move || commands::log_for_export(&dir)).await
}

/// 書き出したキャッシュを読み込んで, 端末のキャッシュに足し合わせる (選択の画面を開く).
///
/// 返すのは, 新しく足した翻訳の数. 選ぶのをやめたら null.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
async fn import_cache(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<usize>, String> {
    let dialog = app.dialog().file();
    let Some(path) = tokio::task::spawn_blocking(move || dialog.blocking_pick_file())
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    let fs_app = app.clone();
    let text = tokio::task::spawn_blocking(move || fs_app.fs().read_to_string(path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let added = commands::merge_cache(&state, &text)?;
    if added > 0 {
        schedule_save(&app);
    }

    Ok(Some(added))
}

/// キャッシュにある翻訳を返す (通信しない. 今のサービスのキャッシュ. ない文章は, null).
///
/// 画面は, 翻訳を始める前に呼んで, 翻訳できている分を先に表示し, 残りだけを翻訳に渡す.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
fn lookup_cache(
    state: State<'_, AppState>,
    texts: Vec<String>,
    scope: Option<String>,
) -> Result<Vec<Option<String>>, String> {
    commands::lookup_cache(&state, &texts, scope.as_deref())
}

/// 設定を返す (API キーそのものは, 画面に返さない).
#[cfg(not(tarpaulin_include))]
#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Result<View, String> {
    commands::get_settings(&state, MLKIT_AVAILABLE)
}

/// 設定を変えて保存する.
#[cfg(not(tarpaulin_include))]
#[tauri::command]
fn set_settings(state: State<'_, AppState>, update: Update) -> Result<View, String> {
    commands::set_settings(&state, &update, MLKIT_AVAILABLE)
}

/// アプリの Tauri ビルダーを作る (コマンドと状態は, 設定済み).
///
/// ML Kit のプラグイン (`tauri_plugin_mlkit::init()`) は, Android のビルドが, アプリの直接の依存から
/// 見つけるので, アプリ側で `.plugin(...)` に足す. ダイアログとファイルのプラグインも, アプリの `Cargo.toml` の
/// 直接の依存に入れる (Android のプロジェクトに, プラグインを含めるため).
#[cfg(not(tarpaulin_include))]
pub fn builder(site: Site) -> tauri::Builder<tauri::Wry> {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .setup(move |app| {
            let dir = app.path().app_data_dir()?;
            logging::init_logging(&logging::log_path(&dir));
            log::info!("Started for {} ({})", site.host, env!("CARGO_PKG_VERSION"));
            app.manage(AppState::new(site, dir)?);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            logging::log_frontend_message,
            fetch_page,
            fetch_json,
            fetch_css,
            search_docs,
            translate,
            lookup_cache,
            export_cache,
            import_cache,
            read_log,
            clear_log,
            export_log,
            check_mlkit,
            get_settings,
            set_settings
        ])
}

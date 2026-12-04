//! 設定ファイルの読み書き
//!
//! 設定は `%APPDATA%\EdgeCut\settings.json` (ポータブル版は `<実行フォルダ>\data\settings.json`) に JSON で保存する。
//! 保存はディスクへの同期を伴い、保存先が遅いと時間がかかるため、`SettingsSaver` の専用スレッドで行う

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use super::state::{Settings, SharedDeadline, join_with_timeout, shutdown_deadline};
use crate::install_layout;
use crate::panic_message::catch_panic;

/// 設定ファイル名
const SETTINGS_FILE_NAME: &str = "settings.json";

/// 読み込めなかった設定ファイルの退避先の拡張子
const BACKUP_EXTENSION: &str = "json.bak";

// ======================================================================
// 保存先
// ======================================================================
/// 設定ファイルの場所
#[derive(Debug, Clone)]
pub(super) struct SettingsStore {
    /// 設定ファイル
    path: PathBuf,
}

impl SettingsStore {
    /// 既定の場所 (`%APPDATA%\EdgeCut`、ポータブル版は `<実行フォルダ>\data`) の設定ファイルを扱う
    ///
    /// # Returns
    /// * `Option<Self>` - 保存先を決められない場合は `None` (設定を保存しない)
    pub(super) fn locate() -> Option<Self> {
        Some(Self::in_dir(&install_layout::settings_dir()?))
    }

    /// 指定フォルダの設定ファイルを扱う
    ///
    /// # Arguments
    /// * `dir` - 設定ファイルを置くフォルダ
    ///
    /// # Returns
    /// * `Self` - `dir` 配下を読み書きする `SettingsStore`
    pub(super) fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join(SETTINGS_FILE_NAME),
        }
    }

    /// 保存済みの設定を読み込む
    ///
    /// 設定ファイルが無い場合は既定の設定を返す。
    /// 設定ファイルが読めない・壊れている場合も既定の設定を返す (保存データの不備で起動できなく
    /// ならないようにする) が、次の保存で上書きされないよう `.bak` へ退避し、理由を通知文で返す
    ///
    /// # Returns
    /// * `(Settings, Option<String>)` - 読み込んだ設定 (正規化前) と、利用者へ知らせる通知文
    pub(super) fn load(&self) -> (Settings, Option<String>) {
        match fs::read_to_string(&self.path) {
            Ok(text) => match parse_settings(&text) {
                Some(settings) => (settings, None),
                None => (Settings::default(), Some(self.set_aside())),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Settings::default(), None),
            Err(_) => (Settings::default(), Some(self.set_aside())),
        }
    }

    /// 読み込めなかった設定ファイルを `.bak` へ退避する
    ///
    /// 既存の `.bak` は置き換える
    ///
    /// # Returns
    /// * `String` - 退避の結果を伝える通知文
    fn set_aside(&self) -> String {
        let backup = self.path.with_extension(BACKUP_EXTENSION);
        match fs::rename(&self.path, &backup) {
            Ok(()) => format!(
                "設定ファイルを読み込めなかったため、初期値で起動した (元のファイルは {} に退避)",
                backup.display()
            ),
            Err(_) => "設定ファイルを読み込めなかったため、初期値で起動した".into(),
        }
    }

    /// 設定を保存する
    ///
    /// 書きかけのファイルが残らないよう、一時ファイルへ書いてディスクへ同期してから置き換える
    ///
    /// # Arguments
    /// * `settings` - 保存する設定
    ///
    /// # Errors
    /// フォルダの作成・書き込み・同期・置き換えに失敗した場合
    pub(super) fn save(&self, settings: &Settings) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
        let tmp = self.path.with_extension("json.tmp");
        let written = fs::File::create(&tmp).and_then(|mut file| {
            file.write_all(json.as_bytes())?;
            file.sync_all()
        });
        let result = written.and_then(|()| fs::rename(&tmp, &self.path));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}

// ======================================================================
// 保存スレッド
// ======================================================================
/// 設定を専用スレッドで保存する
///
/// 依頼した順に保存し、保存中に届いた依頼は最後のものだけを書く。保存の失敗は標準エラーへ出力する。
/// 破棄時は依頼済みの保存の完了を、共有された期限まで待つ
pub(super) struct SettingsSaver {
    /// 保存する設定の送信側 (破棄を始めると `None`)
    tx: Option<Sender<Settings>>,
    /// 保存スレッド (破棄を始めると `None`)
    thread: Option<JoinHandle<()>>,
    /// 終了時の待機期限 (`BatchState` / `IoState` と共有する)
    deadline: SharedDeadline,
}

impl SettingsSaver {
    /// 保存スレッドを起動する
    ///
    /// # Arguments
    /// * `store` - 保存先の設定ファイル
    /// * `deadline` - 終了時の待機期限の共有先
    ///
    /// # Returns
    /// * `Self` - 保存を受け付ける `SettingsSaver`
    pub(super) fn spawn(store: SettingsStore, deadline: SharedDeadline) -> Self {
        let (tx, rx) = mpsc::channel::<Settings>();
        let thread = thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                // 書き込みが遅い場合に古い内容を順に書かないよう、最新の依頼まで読み飛ばす
                let settings = rx.try_iter().last().unwrap_or(first);
                match catch_panic(|| store.save(&settings)) {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => eprintln!("設定の保存に失敗: {e}"),
                    Err(msg) => eprintln!("設定の保存中にエラーが発生: {msg}"),
                }
            }
        });
        Self {
            tx: Some(tx),
            thread: Some(thread),
            deadline,
        }
    }

    /// 設定の保存を依頼する (完了を待たない)
    ///
    /// # Arguments
    /// * `settings` - 保存する設定
    pub(super) fn save(&self, settings: Settings) {
        let sent = self.tx.as_ref().is_some_and(|tx| tx.send(settings).is_ok());
        if !sent {
            eprintln!("設定の保存に失敗: 保存スレッドが終了している");
        }
    }
}

impl Drop for SettingsSaver {
    /// 送信側を閉じ、残りの保存の完了を共有された期限まで待つ
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(thread) = self.thread.take() {
            join_with_timeout(thread, shutdown_deadline(&self.deadline));
        }
    }
}

// ======================================================================
// 解析
// ======================================================================
/// 設定ファイル (JSON) を解析する
///
/// # Arguments
/// * `text` - 設定ファイルの内容
///
/// # Returns
/// * `Option<Settings>` - 解析できなければ `None`
pub(super) fn parse_settings(text: &str) -> Option<Settings> {
    serde_json::from_str(text).ok()
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use super::*;

    /// 保存した設定を読み戻せること
    #[test]
    fn save_then_load_round_trips() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SettingsStore::in_dir(&tmp.path().join("EdgeCut"));
        let settings = Settings {
            tolerance: 12,
            panel_width: 400,
            ..Settings::default()
        };
        store.save(&settings).unwrap();

        let (loaded, notice) = store.load();
        assert!(notice.is_none());
        assert_eq!(loaded.tolerance, 12);
        assert_eq!(loaded.panel_width, 400);
    }

    /// 保存スレッドを破棄すると、最後に依頼した設定まで書き終えていること
    #[test]
    fn saver_writes_latest_settings_before_drop_returns() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SettingsStore::in_dir(tmp.path());
        let saver = SettingsSaver::spawn(store.clone(), SharedDeadline::default());
        for tolerance in 1..=20 {
            saver.save(Settings {
                tolerance,
                ..Settings::default()
            });
        }
        drop(saver);

        let (loaded, notice) = store.load();
        assert!(notice.is_none());
        assert_eq!(loaded.tolerance, 20);
    }

    /// 保存データが無い場合は通知なしで既定の設定になること
    #[test]
    fn load_without_files_returns_default_silently() {
        let tmp = tempfile::tempdir().unwrap();
        let (loaded, notice) = SettingsStore::in_dir(tmp.path()).load();
        assert_eq!(loaded.tolerance, Settings::default().tolerance);
        assert!(notice.is_none());
    }

    /// 壊れた設定ファイルは `.bak` へ退避し、通知付きで既定の設定になること
    ///
    /// 一部の値だけが範囲外の場合も同様に扱い、退避後の保存で元の内容を失わない
    #[test]
    fn load_sets_aside_broken_file() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SettingsStore::in_dir(tmp.path());
        let path = tmp.path().join(SETTINGS_FILE_NAME);
        let backup = tmp.path().join("settings.json.bak");
        let broken = r#"{"tolerance": 5, "jpeg_quality": 300}"#;
        fs::write(&path, broken).unwrap();

        let (loaded, notice) = store.load();
        // 既定値になり、利用者へ知らせる
        assert_eq!(loaded.tolerance, Settings::default().tolerance);
        assert!(notice.is_some());
        // 元の内容は退避先に残り、設定ファイルは無くなる
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(&backup).unwrap(), broken);

        // 続けて保存しても退避したファイルは変わらない
        store.save(&loaded).unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), broken);
        assert!(store.load().1.is_none());
    }
}

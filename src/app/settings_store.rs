//! 設定ファイルの読み書き
//!
//! 設定は `%APPDATA%\EdgeCut\settings.json` (ポータブル版は `<実行フォルダ>\data\settings.json`) に JSON で保存する。
//! 保存はディスクへの同期を伴い、保存先が遅いと時間がかかるため、`SettingsSaver` の専用スレッドで行う

use std::fmt::Display;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use serde::Deserialize;
use serde_json::{Map, Value};

use super::state::{Settings, SharedDeadline, join_with_timeout, shutdown_deadline};
use super::waker::Waker;
use crate::install_layout;
use crate::panic_message::catch_panic;

/// 設定ファイル名
const SETTINGS_FILE_NAME: &str = "settings.json";

/// 読み込めなかった設定ファイルの退避先の拡張子
const BACKUP_EXTENSION: &str = "json.bak";

// ======================================================================
// 読み込み結果
// ======================================================================
/// 設定の読み込み結果
#[derive(Default)]
pub(super) struct LoadedSettings {
    /// 読み込んだ設定 (正規化前)
    pub settings: Settings,
    /// 利用者へ知らせる通知文
    pub notice: Option<String>,
    /// 不正な項目を直した設定の書き直しに失敗した理由
    pub save_error: Option<String>,
}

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
    /// ならないようにする) が、次の保存で上書きされないよう `.bak` へ退避し、理由を通知文で返す。
    /// 一部の項目だけが不正な場合は、その項目のみ既定値にして残りを読み込む。
    /// このとき元のファイルは `.bak` へ複製し、通知文で返す。
    /// 読み込めた内容での書き直しに失敗した場合は、保存の失敗も返す
    ///
    /// # Returns
    /// * `LoadedSettings` - 読み込んだ設定と、利用者へ知らせる内容
    pub(super) fn load(&self) -> LoadedSettings {
        let loaded = |settings, notice| LoadedSettings {
            settings,
            notice,
            save_error: None,
        };
        match fs::read_to_string(&self.path) {
            Ok(text) => match parse_settings(&text) {
                Some((settings, rejected)) if rejected.is_empty() => loaded(settings, None),
                Some((settings, rejected)) => self.back_up_and_repair(settings, &rejected),
                None => loaded(Settings::default(), Some(self.set_aside())),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => loaded(Settings::default(), None),
            Err(_) => loaded(Settings::default(), Some(self.set_aside())),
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

    /// 不正な項目を含む設定ファイルを `.bak` へ複製し、読み込めた内容で書き直す
    ///
    /// 既存の `.bak` は置き換える。複製できない場合はここでは書き直さないが、
    /// 以降の保存で元の内容が上書きされるため、通知文で知らせる
    ///
    /// # Arguments
    /// * `settings` - 読み込めた設定
    /// * `rejected` - 既定値にした項目名
    ///
    /// # Returns
    /// * `LoadedSettings` - 読み込めた設定と、既定値にした項目・退避の結果を伝える通知文
    fn back_up_and_repair(&self, settings: Settings, rejected: &[String]) -> LoadedSettings {
        let notice = format!(
            "設定ファイルの不正な項目を初期値にした: {}",
            rejected.join(", ")
        );
        let backup = self.path.with_extension(BACKUP_EXTENSION);
        if fs::copy(&self.path, &backup).is_err() {
            return LoadedSettings {
                settings,
                notice: Some(format!(
                    "{notice} (元のファイルを退避できなかったため、次の保存で元の値は失われる)"
                )),
                save_error: None,
            };
        }
        // 書き直して、次の起動で同じ通知が出ないようにする
        // 失敗は再試行で解消しうるため、通知文には含めず `save_error` で返す
        let save_error = self.save(&settings).err().map(|e| self.save_failure(&e));
        LoadedSettings {
            settings,
            notice: Some(format!(
                "{notice} (元のファイルは {} に退避)",
                backup.display()
            )),
            save_error,
        }
    }

    /// 保存の失敗を利用者へ伝える文を作る
    ///
    /// # Arguments
    /// * `reason` - 失敗の理由
    ///
    /// # Returns
    /// * `String` - 保存先と理由を含むメッセージ
    fn save_failure(&self, reason: &dyn Display) -> String {
        format!("設定を保存できない: {} ({reason})", self.path.display())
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
/// 依頼した順に保存し、保存中に届いた依頼は最後のものだけを書く。保存の結果は `poll` で受け取る。
/// 破棄時は依頼済みの保存の完了を、共有された期限まで待つ
pub(super) struct SettingsSaver {
    /// 保存する設定の送信側 (破棄を始めると `None`)
    tx: Option<Sender<Settings>>,
    /// 保存結果の受信側 (失敗時は利用者へ知らせる文)
    results: Receiver<Result<(), String>>,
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
    /// * `waker` - 保存の完了時にイベントループを起こす通知
    ///
    /// # Returns
    /// * `Self` - 保存を受け付ける `SettingsSaver`
    pub(super) fn spawn(store: SettingsStore, deadline: SharedDeadline, waker: Waker) -> Self {
        let (tx, rx) = mpsc::channel::<Settings>();
        let (result_tx, results) = mpsc::channel();
        let thread = thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                // 書き込みが遅い場合に古い内容を順に書かないよう、最新の依頼まで読み飛ばす
                let settings = rx.try_iter().last().unwrap_or(first);
                let result = match catch_panic(|| store.save(&settings)) {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(e)) => Err(store.save_failure(&e)),
                    Err(msg) => Err(store.save_failure(&msg)),
                };
                // 待機期限を過ぎて切り離された後は受信側が無いため、送信の失敗は無視する
                if result_tx.send(result).is_ok() {
                    waker.wake();
                }
            }
        });
        Self {
            tx: Some(tx),
            results,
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

impl SettingsSaver {
    /// 依頼済みの保存の完了を共有された期限まで待ち、最後の保存の結果を返す
    ///
    /// # Returns
    /// * `Result<(), String>` - 失敗した場合と期限内に終わらなかった場合は、利用者へ知らせる文
    pub(super) fn finish(mut self) -> Result<(), String> {
        drop(self.tx.take());
        if let Some(thread) = self.thread.take()
            && !join_with_timeout(thread, shutdown_deadline(&self.deadline))
        {
            return Err("設定の保存が時間内に終わりませんでした".into());
        }
        self.poll().unwrap_or(Ok(()))
    }

    /// 完了した保存のうち最新の結果を取り出す
    ///
    /// # Returns
    /// * `Option<Result<(), String>>` - 前回の呼び出し以降に保存していなければ `None`。
    ///   失敗した場合は利用者へ知らせる文
    pub(super) fn poll(&self) -> Option<Result<(), String>> {
        self.results.try_iter().last()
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
/// 項目ごとに検証し、不正な項目があっても残りの項目は読み込む。
/// 型の範囲を超える整数は型の範囲へ収め、有効範囲への丸めは `Settings::normalize` に任せる
///
/// # Arguments
/// * `text` - 設定ファイルの内容
///
/// # Returns
/// * `Option<(Settings, Vec<String>)>` - 読み込んだ設定と、既定値にした項目名。
///   JSON のオブジェクトとして解析できなければ `None`
pub(super) fn parse_settings(text: &str) -> Option<(Settings, Vec<String>)> {
    let fields: Map<String, Value> = serde_json::from_str(text).ok()?;
    let mut rejected = Vec::new();
    let mut accepted = Map::new();
    for (name, value) in fields {
        let accepts = |value: &Value| Settings::deserialize(single_field(&name, value)).is_ok();
        if let Some(value) = repair_value(&name, value, &accepts, &mut rejected) {
            accepted.insert(name, value);
        }
    }
    let settings = Settings::deserialize(Value::Object(accepted)).ok()?;
    Some((settings, rejected))
}

/// 1 項目だけを持つ JSON オブジェクトを作る
///
/// # Arguments
/// * `name` - 項目名
/// * `value` - 項目の値
///
/// # Returns
/// * `Value` - `{name: value}`
fn single_field(name: &str, value: &Value) -> Value {
    Value::Object(Map::from_iter([(name.to_owned(), value.clone())]))
}

/// 読み込める形へ項目の値を直す
///
/// 整数は型の範囲へ収め、オブジェクトは中の項目ごとに直す
///
/// # Arguments
/// * `name` - 項目名 (入れ子は `.` でつなぐ)
/// * `value` - 保存されていた値
/// * `accepts` - 値を読み込めるかの判定
/// * `rejected` - 既定値にする項目名の追加先
///
/// # Returns
/// * `Option<Value>` - 読み込める値。直せない場合は `None`
fn repair_value(
    name: &str,
    value: Value,
    accepts: &dyn Fn(&Value) -> bool,
    rejected: &mut Vec<String>,
) -> Option<Value> {
    if accepts(&value) {
        return Some(value);
    }
    match value {
        Value::Number(number) => {
            let limits: &[u32] = if number.as_i64().is_some_and(|n| n < 0) {
                &[0]
            } else if number.is_u64() {
                &[u32::MAX, u8::MAX.into()]
            } else {
                &[]
            };
            if let Some(limit) = limits.iter().map(|&n| Value::from(n)).find(|v| accepts(v)) {
                return Some(limit);
            }
        }
        Value::Object(fields) => {
            let mut inner_rejected = Vec::new();
            let mut kept = Map::new();
            for (key, value) in fields {
                let path = format!("{name}.{key}");
                let accepts_inner = |value: &Value| accepts(&single_field(&key, value));
                if let Some(value) = repair_value(&path, value, &accepts_inner, &mut inner_rejected)
                {
                    kept.insert(key, value);
                }
            }
            let kept = Value::Object(kept);
            // 全項目が揃わないと読めない値 (`window`) は、まとめて既定値にする
            if accepts(&kept) {
                rejected.append(&mut inner_rejected);
                return Some(kept);
            }
        }
        _ => {}
    }
    rejected.push(name.to_owned());
    None
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::consts::{JPEG_QUALITY_MAX, PADDING_MAX, PADDING_MIN, TOL_MIN};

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

        let LoadedSettings {
            settings: loaded,
            notice,
            ..
        } = store.load();
        assert!(notice.is_none());
        assert_eq!(loaded.tolerance, 12);
        assert_eq!(loaded.panel_width, 400);
    }

    /// 保存スレッドを破棄すると、最後に依頼した設定まで書き終えていること
    #[test]
    fn saver_writes_latest_settings_before_drop_returns() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SettingsStore::in_dir(tmp.path());
        let saver = SettingsSaver::spawn(store.clone(), SharedDeadline::default(), Waker::noop());
        for tolerance in 1..=20 {
            saver.save(Settings {
                tolerance,
                ..Settings::default()
            });
        }
        drop(saver);

        let LoadedSettings {
            settings: loaded,
            notice,
            ..
        } = store.load();
        assert!(notice.is_none());
        assert_eq!(loaded.tolerance, 20);
    }

    /// 保存スレッドが保存の失敗と成功を返すこと
    #[test]
    fn saver_reports_save_results() {
        let tmp = tempfile::tempdir().unwrap();
        // 保存先のフォルダと同名のファイルを置いて保存を失敗させる
        let dir = tmp.path().join("EdgeCut");
        fs::write(&dir, "").unwrap();
        let (woken_tx, woken) = mpsc::channel();
        let waker = Waker::new(move || {
            let _ = woken_tx.send(());
        });
        let saver = SettingsSaver::spawn(
            SettingsStore::in_dir(&dir),
            SharedDeadline::default(),
            waker,
        );
        let save_and_wait = || {
            saver.save(Settings::default());
            woken.recv_timeout(Duration::from_secs(10)).unwrap();
            saver.poll().unwrap()
        };

        // 失敗は保存先を含む文で返る
        let message = save_and_wait().unwrap_err();
        assert!(message.contains(SETTINGS_FILE_NAME), "{message}");
        // 取り出した結果は残らない
        assert!(saver.poll().is_none());
        // 原因が無くなれば成功を返す
        fs::remove_file(&dir).unwrap();
        assert!(save_and_wait().is_ok());
    }

    /// 終了時に最後の保存の失敗を返すこと
    #[test]
    fn saver_finish_returns_last_failure() {
        let tmp = tempfile::tempdir().unwrap();
        // 保存先のフォルダと同名のファイルを置いて保存を失敗させる
        let dir = tmp.path().join("EdgeCut");
        fs::write(&dir, "").unwrap();
        let saver = SettingsSaver::spawn(
            SettingsStore::in_dir(&dir),
            SharedDeadline::default(),
            Waker::noop(),
        );
        saver.save(Settings::default());

        let message = saver.finish().unwrap_err();

        assert!(message.contains(SETTINGS_FILE_NAME), "{message}");
    }

    /// 保存データが無い場合は通知なしで既定の設定になること
    #[test]
    fn load_without_files_returns_default_silently() {
        let tmp = tempfile::tempdir().unwrap();
        let LoadedSettings {
            settings: loaded,
            notice,
            ..
        } = SettingsStore::in_dir(tmp.path()).load();
        assert_eq!(loaded.tolerance, Settings::default().tolerance);
        assert!(notice.is_none());
    }

    /// 壊れた設定ファイルは `.bak` へ退避し、通知付きで既定の設定になること
    #[test]
    fn load_sets_aside_broken_file() {
        for broken in [r#"{"tolerance": 5,"#, "[]"] {
            let tmp = tempfile::tempdir().unwrap();
            let store = SettingsStore::in_dir(tmp.path());
            let path = tmp.path().join(SETTINGS_FILE_NAME);
            let backup = tmp.path().join("settings.json.bak");
            fs::write(&path, broken).unwrap();

            let LoadedSettings {
                settings: loaded,
                notice,
                ..
            } = store.load();
            // 既定値になり、利用者へ知らせる
            assert_eq!(loaded.tolerance, Settings::default().tolerance);
            assert!(notice.is_some());
            // 元の内容は退避先に残り、設定ファイルは無くなる
            assert!(!path.exists());
            assert_eq!(fs::read_to_string(&backup).unwrap(), broken);

            // 続けて保存しても退避したファイルは変わらない
            store.save(&loaded).unwrap();
            assert_eq!(fs::read_to_string(&backup).unwrap(), broken);
            assert!(store.load().notice.is_none());
        }
    }

    /// 不正な項目だけを既定値にし、元のファイルを `.bak` へ残すこと
    #[test]
    fn load_resets_only_invalid_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SettingsStore::in_dir(tmp.path());
        let original = r#"{
            "tolerance": 5,
            "theme": "Unknown",
            "preview_mode": "Unknown",
            "margins": {"top": "x", "left": 3},
            "window": {"x": 1}
        }"#;
        fs::write(tmp.path().join(SETTINGS_FILE_NAME), original).unwrap();

        let LoadedSettings {
            settings: loaded,
            notice,
            ..
        } = store.load();
        // 正しい項目は残り、不正な項目は既定値になる
        assert_eq!((loaded.tolerance, loaded.margins.left), (5, 3));
        assert_eq!(loaded.margins.top, 0);
        assert_eq!(loaded.theme, Settings::default().theme);
        assert_eq!(loaded.preview_mode, Settings::default().preview_mode);
        assert!(loaded.window.is_none());
        // 既定値にした項目を知らせ、元の内容を残す
        let notice = notice.unwrap();
        for name in ["theme", "preview_mode", "margins.top", "window"] {
            assert!(notice.contains(name), "{name}: {notice}");
        }
        let backup = tmp.path().join("settings.json.bak");
        assert_eq!(fs::read_to_string(backup).unwrap(), original);
        // 書き直したファイルは通知なしで読める
        let LoadedSettings {
            settings: reloaded,
            notice,
            ..
        } = store.load();
        assert!(notice.is_none());
        assert_eq!(reloaded.tolerance, 5);
    }

    /// 元のファイルを複製できない場合は、書き直さずに通知文で知らせること
    #[test]
    fn load_reports_backup_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SettingsStore::in_dir(tmp.path());
        let path = tmp.path().join(SETTINGS_FILE_NAME);
        let original = r#"{"tolerance": 5, "theme": "Unknown"}"#;
        fs::write(&path, original).unwrap();
        // 退避先と同名のフォルダを置いて複製を失敗させる
        fs::create_dir(tmp.path().join("settings.json.bak")).unwrap();

        let LoadedSettings {
            settings: loaded,
            notice,
            ..
        } = store.load();
        assert_eq!(loaded.tolerance, 5);
        assert!(notice.unwrap().contains("退避できなかった"));
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    /// 不正な項目を直した設定を書き直せない場合は、保存の失敗を返すこと
    #[test]
    fn load_reports_repair_save_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SettingsStore::in_dir(tmp.path());
        fs::write(
            tmp.path().join(SETTINGS_FILE_NAME),
            r#"{"theme": "Unknown"}"#,
        )
        .unwrap();
        // 一時ファイルと同名のフォルダを置いて書き込みを失敗させる
        fs::create_dir(tmp.path().join("settings.json.tmp")).unwrap();

        let loaded = store.load();
        let error = loaded.save_error.unwrap();
        assert!(error.contains(SETTINGS_FILE_NAME), "{error}");
        // 通知文には再試行で解消しうる失敗を含めない
        assert!(!loaded.notice.unwrap().contains(&error));
    }

    /// 型の範囲を超える数値は通知なしで有効範囲へ丸めること
    #[test]
    fn parse_clamps_numbers_outside_type_range() {
        let json = r#"{"jpeg_quality": 300, "tolerance": -1, "padding": 5000000000,
            "margins": {"top": -2}}"#;
        let (settings, rejected) = parse_settings(json).unwrap();
        let settings = settings.normalize();
        assert_eq!(rejected, Vec::<String>::new());
        assert_eq!(settings.jpeg_quality, JPEG_QUALITY_MAX);
        assert_eq!(settings.tolerance, TOL_MIN);
        assert_eq!(settings.padding, PADDING_MAX);
        assert_eq!(settings.margins.top, PADDING_MIN);
    }
}

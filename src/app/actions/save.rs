//! トリミング後の画像の手動保存・自動保存

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;

use image::DynamicImage;

use crate::app::state::{App, AutoSaveKey, DialogResult, IoMsg, SaveKind, SaveRequest};
use crate::consts::is_supported_image_extension;
use crate::image_output::{self, OutputFormat, SaveOptions};
use crate::panic_message::catch_panic;
use crate::trim::{TrimInfo, apply_trim_with_icc, detect_trim_with_options};

// ======================================================================
// 保存
// ======================================================================
impl App {
    /// ファイルダイアログを開いてトリミング後の画像をバックグラウンドで保存する
    ///
    /// 既定のファイル名と形式は自動保存・一括トリミングと同じ規則 (`trimmed_file_name`) で決め、
    /// ダイアログで入力された拡張子があればそれに従う
    /// 拡張子を補った後の名前が既存ファイルと重なる場合は、上書きするかを確認する
    /// 保存対象はダイアログを開いた時点の内容とし、選択後は `poll_io` 経由で保存を開始する
    /// 元画像の切り出しも保存スレッドで行う
    ///
    /// # Arguments
    pub(in crate::app) fn save_image(&mut self) {
        if self.reject_file_work_while_updating() {
            return;
        }
        // 数値欄の確定直後は再計算中になるため、要求を捨てずに完了後へ回す
        if self.trim_worker.is_busy() {
            self.trim_worker.pending_output.save = true;
            return;
        }
        self.open_save_dialog();
    }

    /// 現在のトリミング結果を対象に保存ダイアログを開く
    ///
    /// 更新の適用中かは確かめない。予約した保存は、予約後に適用が始まっても実行する
    pub(super) fn open_save_dialog(&mut self) {
        let Some((original, info)) = self.current_trim_target() else {
            return;
        };
        let source = self.image.source_name.clone().unwrap_or_default();
        let format = self.prefs.output_format;
        // 形式は読み込み時に判定済みのものを使い、UI スレッドでファイルを開かない
        let ext = format.resolve_extension(&source, self.image.source_format);
        let file_name = format!("{}.{ext}", image_output::trimmed_file_stem(&source));
        let source_dir = self.image.source_dir.clone();
        let request = SaveRequest {
            original,
            info,
            icc_profile: self.image.icc_profile.clone(),
            dpi: self.image.dpi,
            ext,
        };
        let confirm_dialog = self.io.message_template.clone();
        let opened = self.spawn_dialog(move |dialog| {
            let mut dialog = dialog.set_file_name(file_name);
            // 元画像のフォルダが分かる場合はそこを初期位置にする
            if let Some(dir) = source_dir {
                dialog = dialog.set_directory(dir);
            }
            for f in save_dialog_formats(OutputFormat::from_extension(&request.ext)) {
                dialog = dialog.add_filter(f.label(), f.extensions());
            }
            let path = dialog.save_file().and_then(|path| {
                resolve_save_path(&path, &request.ext, |target| {
                    confirm_overwrite(confirm_dialog, target)
                })
            });
            DialogResult::SaveImage { request, path }
        });
        if opened {
            self.io.save_dialog_open = true;
        }
    }

    /// 選択された保存先へトリミング後の画像をバックグラウンドで保存する
    ///
    /// 保存ダイアログを開いた後に更新の適用が始まっても保存する (終了は保存の完了を待つ)
    ///
    /// # Arguments
    /// * `request` - 保存対象
    /// * `path` - 拡張子の補完と上書き確認を済ませた保存先
    pub(super) fn start_manual_save(&mut self, request: SaveRequest, path: PathBuf) {
        let options = self.save_options();
        self.spawn_save(SaveKind::Manual, move || {
            let (img, icc_profile) = apply_trim_with_icc(
                &request.original,
                &request.info,
                request.icc_profile.as_deref(),
            );
            image_output::save_image_with(&img, icc_profile, request.dpi, &path, options)
                .map_err(|e| format!("{e} (保存先: {})", path.display()))?;
            Ok(Some(path))
        });
    }

    /// 現在の設定から保存時のエンコード設定を作る
    pub(super) fn save_options(&self) -> SaveOptions {
        SaveOptions {
            jpeg_quality: self.prefs.jpeg_quality,
            webp_quality: self.prefs.webp_quality,
            gif_speed: self.prefs.gif_speed,
            png_compression: self.prefs.png_compression,
            overwrite: self.prefs.overwrite_output,
        }
    }

    /// 自動保存が有効な場合にトリミング後の画像を保存先フォルダへバックグラウンドで保存する
    ///
    /// ファイル名は `{元画像名}_trimmed.{出力形式の拡張子}` とし、既存ファイルは連番で回避する (上書き設定が有効なときは上書きする)
    /// 直前の自動保存と同じ画像・矩形・形式・保存先なら保存しない
    /// 成功時は既存のステータスメッセージに追記し、エラー時のみ上書きする
    ///
    /// # Arguments
    pub(super) fn auto_save_if_enabled(&mut self) {
        // 更新の適用中は手動保存と同じく書き込みを始めない (自動実行のためステータスは変えない)
        if !self.prefs.auto_save || self.update.is_applying() {
            return;
        }
        let Some((original, info)) = self.current_trim_target() else {
            return;
        };
        let key = self.auto_save_key(info);
        // 自動保存の OFF→ON などで同じ結果を連番ファイルとして増やさない
        if self.io.last_auto_save.as_ref() == Some(&key) {
            return;
        }
        // 実行中の重複保存を防ぐため開始時に記録し、失敗時は結果の受信側で消す
        self.io.last_auto_save = Some(key.clone());
        let write = self.auto_save_writer(original);
        self.spawn_save(SaveKind::Auto(Some(key)), move || write(info).map(Some));
    }

    /// 別の画像へ差し替える前に、再計算の完了を待っていた自動保存を引き継ぐ
    ///
    /// プレビューの再計算結果は差し替えで破棄されるため、保存スレッドで検出し直して保存する。
    /// 元画像と設定は呼び出し時点のものを使う
    pub(super) fn auto_save_replaced_image(&mut self) {
        if !self.prefs.auto_save || self.update.is_applying() {
            return;
        }
        let Some(original) = self.image.original.clone() else {
            return;
        };
        let options = self.prefs.trim_options();
        // 矩形以外が直前の自動保存と同じなら、検出した矩形も同じ場合は保存しない
        let saved_info = self
            .io
            .last_auto_save
            .as_ref()
            .filter(|last| **last == self.auto_save_key(last.info))
            .map(|last| last.info);
        let name = self.image.source_name.clone().unwrap_or_default();
        let write = self.auto_save_writer(Arc::clone(&original));
        self.spawn_save(SaveKind::Auto(None), move || {
            let info = detect_trim_with_options(&original, &options).info;
            if saved_info == Some(info) {
                return Ok(None);
            }
            write(info)
                .map(Some)
                .map_err(|msg| format!("前の画像 ({}) の{msg}", name.display()))
        });
    }

    /// 表示中の画像と現在の出力設定から、自動保存の内容を識別するキーを作る
    ///
    /// # Arguments
    /// * `info` - 保存するトリミング矩形
    ///
    /// # Returns
    /// * `AutoSaveKey` - 自動保存の内容を識別するキー
    fn auto_save_key(&self, info: TrimInfo) -> AutoSaveKey {
        AutoSaveKey {
            load_request_id: self.image.load_request_id,
            info,
            format: self.prefs.output_format,
            jpeg_quality: self.prefs.jpeg_quality,
            webp_quality: self.prefs.webp_quality,
            gif_speed: self.prefs.gif_speed,
            png_compression: self.prefs.png_compression,
            overwrite: self.prefs.overwrite_output,
            dir: self.prefs.auto_save_dir.clone(),
        }
    }

    /// 表示中の画像を自動保存先フォルダへ書き込む処理を作る
    ///
    /// 画像の情報と設定は呼び出し時点のものを持たせ、書き込みは保存スレッドで行う
    ///
    /// # Arguments
    /// * `original` - 切り出し元の画像
    ///
    /// # Returns
    /// * `impl FnOnce(TrimInfo) -> Result<PathBuf, String>` - 矩形を受け取り、保存先パスか失敗時のステータスメッセージを返す処理
    fn auto_save_writer(
        &self,
        original: Arc<DynamicImage>,
    ) -> impl FnOnce(TrimInfo) -> Result<PathBuf, String> + Send + 'static {
        let dir = self.prefs.auto_save_dir.clone();
        let icc_profile = self.image.icc_profile.clone();
        let dpi = self.image.dpi;
        let source = self.image.source_name.clone().unwrap_or_default();
        let stem = image_output::trimmed_file_stem(&source);
        // 形式は読み込み時に判定済みのものを使い、保存時にファイルを開き直さない
        let ext = self
            .prefs
            .output_format
            .resolve_extension(&source, self.image.source_format);
        let options = self.save_options();
        move |info| {
            fs::create_dir_all(&dir).map_err(|e| format!("自動保存フォルダの作成に失敗: {e}"))?;
            let (img, icc_profile) = apply_trim_with_icc(&original, &info, icc_profile.as_deref());
            let (path, _) = image_output::save_image_unique_with(
                &img,
                icc_profile,
                dpi,
                &dir,
                &stem,
                &ext,
                options,
            )
            .map_err(|e| format!("自動保存エラー: {}", e.cause_message()))?;
            Ok(path)
        }
    }

    /// 自動保存先フォルダを選ぶダイアログを開く
    ///
    /// ダイアログは現在の保存先を初期位置にして別スレッドで開き、選択後は `poll_io` で設定を更新する
    ///
    /// # Arguments
    pub(in crate::app) fn pick_auto_save_dir(&mut self) {
        let current = self.prefs.auto_save_dir.clone();
        self.spawn_dialog(move |dialog| {
            let dir = dialog.set_directory(current).pick_folder();
            DialogResult::AutoSaveDir(dir)
        });
    }

    /// 自動保存を要求する。再計算の待ち中・処理中なら完了後に保存する
    ///
    /// # Arguments
    pub(in crate::app) fn request_auto_save(&mut self) {
        if self.trim_worker.is_busy() {
            self.trim_worker.auto_save_after = true;
        } else {
            self.auto_save_if_enabled();
        }
    }

    /// 保存処理をワーカースレッドで実行し、完了を `IoMsg::Saved` で通知する
    ///
    /// 保存処理が panic した場合も失敗として通知する
    /// 自動保存は先に開始した自動保存の完了を待ってから実行し、
    /// 同じ出力先へ古い内容が後から書き込まれないようにする
    ///
    /// # Arguments
    /// * `kind` - 保存処理の種別
    /// * `job` - 保存先パス (保存を省いた場合は `None`)、または失敗時のステータスメッセージを返す保存処理
    fn spawn_save<F>(&mut self, kind: SaveKind, job: F)
    where
        F: FnOnce() -> Result<Option<PathBuf>, String> + Send + 'static,
    {
        let tx = self.io.tx.clone();
        let waker = self.waker.clone();
        let turn = matches!(kind, SaveKind::Auto(_)).then(|| {
            let (done_tx, done_rx) = mpsc::channel::<()>();
            (self.io.auto_save_done.replace(done_rx), done_tx)
        });
        let handle = thread::spawn(move || {
            // 完了通知まで送信側を保持し、結果の受信順も開始順にする
            let _done = turn.map(|(previous, done)| {
                if let Some(previous) = previous {
                    // 値は送られず、送信側の破棄でエラーが返るまで待つ
                    let _ = previous.recv();
                }
                done
            });
            let result = catch_panic(job)
                .unwrap_or_else(|msg| Err(format!("保存中にエラーが発生しました: {msg}")));
            let _ = tx.send(IoMsg::Saved { kind, result });
            waker.wake();
        });
        self.io.save_handles.push(handle);
        self.io.pending_saves += 1;
    }
}

/// 保存先に対応画像の拡張子がなければ既定の拡張子を末尾に補う
///
/// 拡張子なしや `image v1.2` のように対応外の拡張子で終わる名前は形式を判定できないため、
/// 入力された名前を保ったまま `.{ext}` を付け足す
///
/// # Arguments
/// * `path` - ダイアログで入力された保存先
/// * `ext` - 補う拡張子 (ドットなし)
///
/// # Returns
/// * `PathBuf` - 対応画像の拡張子を持つ保存先
fn with_default_extension(path: PathBuf, ext: &str) -> PathBuf {
    let supported = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| is_supported_image_extension(&e.to_ascii_lowercase()));
    if supported {
        return path;
    }
    let mut name = path.into_os_string();
    name.push(".");
    name.push(ext);
    PathBuf::from(name)
}

/// ダイアログで入力された保存先から実際の保存先を決める
///
/// 保存ダイアログの上書き確認は入力された名前が対象のため、
/// 拡張子を補って名前が変わり、その名前のファイルが存在する場合は改めて確認する
///
/// # Arguments
/// * `path` - ダイアログで入力された保存先
/// * `ext` - 補う拡張子 (ドットなし)
/// * `confirm` - 渡された既存ファイルを上書きしてよいかを返す処理
///
/// # Returns
/// * `Option<PathBuf>` - 保存先。上書きを断られた場合は `None`
fn resolve_save_path<F>(path: &Path, ext: &str, confirm: F) -> Option<PathBuf>
where
    F: FnOnce(&Path) -> bool,
{
    let target = with_default_extension(path.to_path_buf(), ext);
    if target != path && target.exists() && !confirm(&target) {
        return None;
    }
    Some(target)
}

/// 既存ファイルを上書きするかをメッセージボックスで確認する
///
/// # Arguments
/// * `dialog` - 親ウィンドウを設定済みのメッセージボックス
/// * `target` - 上書きされる既存ファイル
///
/// # Returns
/// * `bool` - 「はい」が選ばれた場合は `true`
fn confirm_overwrite(dialog: rfd::MessageDialog, target: &Path) -> bool {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let answer = dialog
        .set_level(rfd::MessageLevel::Warning)
        .set_title("上書きの確認")
        .set_description(format!("{name} は既に存在します。\n上書きしますか?"))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    answer == rfd::MessageDialogResult::Yes
}

/// 保存ダイアログのファイル種類フィルタに並べる形式を返す
///
/// 既定で選択される先頭のフィルタを `first` とし、残りは `OutputFormat::ALL` の順に並べる
///
/// # Arguments
/// * `first` - 先頭に置く形式。`None` のときは `OutputFormat::ALL` の順
fn save_dialog_formats(first: Option<OutputFormat>) -> Vec<OutputFormat> {
    let mut formats: Vec<OutputFormat> = OutputFormat::ALL
        .into_iter()
        .filter(|f| *f != OutputFormat::Original)
        .collect();
    if let Some(i) = formats.iter().position(|f| Some(*f) == first) {
        let f = formats.remove(i);
        formats.insert(0, f);
    }
    formats
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread;
    use std::time::Duration;

    use image::{DynamicImage, RgbImage};

    use super::{resolve_save_path, save_dialog_formats, with_default_extension};
    use crate::app::actions::test_helpers::{
        make_test_image, poll_io_until, poll_trim_until_idle, trimmed_image_state,
    };
    use crate::app::state::{App, ImageState, PendingOutput, SaveKind, Settings, UpdateUiPhase};
    use crate::app::waker::Waker;
    use crate::image_output::OutputFormat;
    use crate::trim::TrimInfo;

    // ======================================================================
    // 保存中の状態
    // ======================================================================
    /// 完了通知を受信した時点で、保存スレッドの終了前でも保存中を解除すること
    #[test]
    fn saving_ends_on_completion_before_thread_exits() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        // 完了通知の後、解放されるまで保存スレッドを終了させない
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        app.waker = Waker::new(move || {
            let _ = release_rx.lock().map(|rx| rx.recv());
        });

        app.auto_save_if_enabled();
        assert!(app.io.is_saving());

        assert!(poll_io_until(&mut app, |a| a.status.contains("自動保存")));
        assert!(!app.io.is_saving());

        // App の破棄で保存スレッドの完了を待つため、先に解放する
        drop(release_tx);
    }

    // ======================================================================
    // auto_save_if_enabled()
    // ======================================================================
    /// `auto_save_if_enabled()` が自動保存が無効な場合に何もしないこと
    #[test]
    fn auto_save_skips_when_disabled() {
        let mut app = App {
            prefs: Settings {
                auto_save: false,
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        let status_before = app.status.clone();
        app.auto_save_if_enabled();
        // 保存スレッドを起動しないこと
        assert!(!app.io.is_saving());
        assert_eq!(app.status, status_before);
    }

    /// `auto_save_if_enabled()` が更新の適用中に保存を開始しないこと
    #[test]
    fn auto_save_skips_while_updating() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        app.update.phase = UpdateUiPhase::Exiting;
        let status_before = app.status.clone();

        app.auto_save_if_enabled();

        // 保存スレッドを起動せず、ステータスも変えないこと
        assert!(!app.io.is_saving());
        assert_eq!(app.status, status_before);
        assert!(app.io.last_auto_save.is_none());
    }

    /// `auto_save_if_enabled()` がトリミング後の画像がない場合に何もしないこと
    #[test]
    fn auto_save_skips_when_no_trimmed_image() {
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                ..Settings::default()
            },
            ..App::default()
        };
        let status_before = app.status.clone();
        app.auto_save_if_enabled();
        assert!(!app.io.is_saving());
        assert_eq!(app.status, status_before);
    }

    /// `auto_save_if_enabled()` が自動保存が有効でトリミング後の画像がある場合に PNG ファイルを保存すること
    #[test]
    fn auto_save_writes_png_file_to_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        app.auto_save_if_enabled();

        // ステータスが自動保存パスを含むこと
        let done = poll_io_until(&mut app, |a| a.status.contains("自動保存"));
        assert!(done, "status = {}", app.status);

        // 実際にファイルが生成されていること
        let saved_files: Vec<_> = fs::read_dir(tmp.path())
            .map_or_default(|rd| rd.filter_map(std::result::Result::ok).collect());
        assert!(
            !saved_files.is_empty(),
            "自動保存フォルダにファイルが存在しない"
        );
    }

    /// 読み込み中に表示中の画像を自動保存しても、読み込み後の画像の自動保存を飛ばさないこと
    ///
    /// 2 つの画像の矩形と設定が同じ場合を対象とする
    #[test]
    fn auto_save_during_load_does_not_skip_loaded_image() {
        let input = tempfile::tempdir().unwrap();
        let next = input.path().join("next.png");
        make_test_image().save(&next).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::default();
        app.prefs.auto_save_dir = tmp.path().to_path_buf();
        app.set_original_image(
            make_test_image(),
            None,
            None,
            String::new(),
            "shown.png".into(),
        );
        assert!(poll_trim_until_idle(&mut app));

        // 次の画像の読み込み中に自動保存を有効にし、表示中の画像を保存する
        app.load_image_from_path(&next);
        app.prefs.auto_save = true;
        app.request_auto_save();
        let shown = tmp.path().join("shown_trimmed.png");
        assert!(poll_io_until(&mut app, |a| shown.is_file()
            && a.image.source_name.as_deref()
                == Some(Path::new("next.png"))));

        // 読み込んだ画像も保存する
        assert!(poll_trim_until_idle(&mut app));
        let loaded = tmp.path().join("next_trimmed.png");
        assert!(poll_io_until(&mut app, |_| loaded.is_file()));
    }

    /// 自動保存が元画像名でファイルを作成し、2 回目は上書きせず連番を付けること
    #[test]
    fn auto_save_uses_source_name_and_avoids_overwrite() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            image: ImageState {
                source_name: Some("photo.png".into()),
                ..trimmed_image_state()
            },
            ..App::default()
        };

        // 1 回目は `{元画像名}_trimmed.png`
        app.auto_save_if_enabled();
        let first = tmp.path().join("photo_trimmed.png");
        assert!(poll_io_until(&mut app, |_| first.is_file()));

        // 別の画像を同名で読み込んだ場合は既存ファイルを残したまま連番で保存する
        app.image.load_request_id += 1;
        app.auto_save_if_enabled();
        let second = tmp.path().join("photo_trimmed_2.png");
        assert!(poll_io_until(&mut app, |_| second.is_file()));
        assert!(first.is_file());
    }

    /// 自動保存が出力形式の設定に従い、`Original` では元画像の形式を維持すること
    #[test]
    fn auto_save_follows_output_format() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            image: ImageState {
                source_name: Some("photo.JPG".into()),
                ..trimmed_image_state()
            },
            ..App::default()
        };

        // `Original` は元の拡張子 (小文字化) で保存する
        app.auto_save_if_enabled();
        let original = tmp.path().join("photo_trimmed.jpg");
        assert!(poll_io_until(&mut app, |_| original.is_file()));

        // 形式を指定するとその形式で保存する
        app.prefs.output_format = OutputFormat::Webp;
        app.auto_save_if_enabled();
        let webp = tmp.path().join("photo_trimmed.webp");
        assert!(poll_io_until(&mut app, |_| webp.is_file()));
    }

    /// 自動保存が `Original` で、読み込み時に判定した形式が拡張子と食い違う場合は判定した形式で保存すること
    ///
    /// `source_name` はファイル名だけで、カレントディレクトリに実ファイルは存在しない
    #[test]
    fn auto_save_original_uses_detected_source_format() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            image: ImageState {
                source_name: Some("photo.jpg".into()),
                source_format: Some(OutputFormat::Png),
                ..trimmed_image_state()
            },
            ..App::default()
        };

        app.auto_save_if_enabled();
        let saved = tmp.path().join("photo_trimmed.png");
        assert!(poll_io_until(&mut app, |_| saved.is_file()));
        assert!(!tmp.path().join("photo_trimmed.jpg").exists());
    }

    /// `auto_save_if_enabled()` がディレクトリ作成に失敗した場合にエラーステータスを設定すること
    #[test]
    fn auto_save_error_status_when_dir_creation_fails() {
        // 既存ファイルをディレクトリとして扱おうとすると create_dir_all が失敗する
        let blocker = tempfile::NamedTempFile::new().expect("テスト用ファイルの作成に失敗");
        let existing_file = blocker.path();

        // ファイルのパス配下にサブディレクトリを作ろうとするので失敗する
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: existing_file.join("subdir_cannot_exist"),
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        app.auto_save_if_enabled();
        let done = poll_io_until(&mut app, |a| {
            a.status.contains("失敗") || a.status.contains("エラー")
        });

        assert!(done, "エラーメッセージを期待したが: {}", app.status);
    }

    /// 自動保存の失敗は利用者向けの原因の説明を表示すること
    #[test]
    fn auto_save_error_status_shows_save_error_cause() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                output_format: OutputFormat::Webp,
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        // ロッシー WebP の上限を超える画像を、余白の無いトリミング結果として持たせる
        app.image.original = Some(Arc::new(DynamicImage::ImageRgb8(RgbImage::new(16_384, 1))));
        app.image.info = Some(TrimInfo {
            orig_w: 16_384,
            orig_h: 1,
            trim_w: 16_384,
            trim_h: 1,
            offset_x: 0,
            offset_y: 0,
            extend_left: 0,
            extend_top: 0,
            extend_right: 0,
            extend_bottom: 0,
            fill: [255, 255, 255, 255],
        });

        app.auto_save_if_enabled();
        assert!(poll_io_until(&mut app, |a| a.status.contains("エラー")));
        assert_eq!(
            app.status,
            "自動保存エラー: ロッシー WebP は幅・高さとも 16383 px までのため保存できません \
             (現在 16384 x 1 px)。ロスレス (品質最大) か別の形式を選んでください"
        );
    }

    /// 自動保存に失敗した後は、同じ条件でも再度保存できること
    #[test]
    fn auto_save_retries_same_key_after_failure() {
        let blocker = tempfile::NamedTempFile::new().expect("テスト用ファイルの作成に失敗");
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: blocker.path().join("subdir_cannot_exist"),
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        app.auto_save_if_enabled();
        assert!(poll_io_until(&mut app, |a| a.status.contains("失敗")
            || a.status.contains("エラー")));

        // 失敗した内容は記録に残らず、同じ条件で再度保存を始めること
        assert!(app.io.last_auto_save.is_none());
        app.auto_save_if_enabled();
        assert!(app.io.last_auto_save.is_some());
    }

    /// `spawn_save()` が保存処理の panic を失敗として通知すること
    #[test]
    fn spawn_save_reports_panic_as_failure() {
        let mut app = App {
            status: "初期".into(),
            ..App::default()
        };

        app.spawn_save(SaveKind::Manual, || panic!("テスト用の panic"));
        let done = poll_io_until(&mut app, |a| a.status != "初期");

        assert!(done, "失敗の通知を期待したが: {}", app.status);
        assert!(app.status.contains("保存中にエラー"), "{}", app.status);
        assert!(app.status.contains("テスト用の panic"), "{}", app.status);
    }

    /// 再計算の待ち中に自動保存を有効にした場合、完了後の結果で保存すること
    #[test]
    fn request_auto_save_waits_for_pending_trim() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        app.image.cache_key = Some(app.prefs.trim_options());
        app.prefs.tolerance = 1;
        app.schedule_trim(true, false, false);

        // 待ち中は保存せず、完了後の保存として予約する
        app.request_auto_save();
        assert!(!app.io.is_saving());
        assert!(app.trim_worker.auto_save_after);

        // 完了後に新しい設定の結果で保存される
        assert!(poll_trim_until_idle(&mut app));
        assert_eq!(app.image.cache_key, Some(app.prefs.trim_options()));
        let done = poll_io_until(&mut app, |a| a.status.contains("自動保存"));
        assert!(done, "status = {}", app.status);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    /// 再計算中に要求した保存は、完了後に保存ダイアログを開く段階へ進むこと
    #[test]
    fn save_image_waits_for_pending_trim() {
        let mut app = App {
            image: trimmed_image_state(),
            ..App::default()
        };
        // 実際のダイアログを開かないよう表示中にしておき、到達はステータスで確かめる
        app.io.dialog_open = true;
        app.status = "初期".into();
        app.prefs.tolerance = 1;
        app.schedule_trim(false, false, false);

        app.save_image();
        assert!(app.trim_worker.pending_output.save);
        assert_eq!(app.status, "初期");

        assert!(poll_trim_until_idle(&mut app));
        assert_eq!(app.trim_worker.pending_output, PendingOutput::default());
        assert_eq!(app.status, "ファイルダイアログを表示中です");
    }

    /// 予約した保存は、完了前に更新の適用が始まっても保存ダイアログを開く段階へ進むこと
    #[test]
    fn pending_save_runs_while_exiting() {
        let mut app = App {
            image: trimmed_image_state(),
            ..App::default()
        };
        // 実際のダイアログを開かないよう表示中にしておき、到達はステータスで確かめる
        app.io.dialog_open = true;
        app.prefs.tolerance = 1;
        app.schedule_trim(false, false, false);
        app.save_image();

        app.update.phase = UpdateUiPhase::Exiting;

        assert!(poll_trim_until_idle(&mut app));
        assert_eq!(app.status, "ファイルダイアログを表示中です");
    }

    /// 保存の予約は、別の画像を読み込んだら取り消すこと
    #[test]
    fn pending_save_is_dropped_by_new_image() {
        let mut app = App {
            image: trimmed_image_state(),
            ..App::default()
        };
        app.io.dialog_open = true;
        app.prefs.tolerance = 1;
        app.schedule_trim(true, false, false);
        app.save_image();

        app.set_original_image(
            make_test_image(),
            None,
            None,
            "新しい画像".into(),
            "b.png".into(),
        );

        assert_eq!(app.trim_worker.pending_output, PendingOutput::default());
        assert!(poll_trim_until_idle(&mut app));
        assert_ne!(app.status, "ファイルダイアログを表示中です");
    }

    /// 再計算中に別の画像を読み込んでも、前の画像を自動保存すること
    #[test]
    fn auto_save_keeps_replaced_image_during_trim() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            ..App::default()
        };
        for name in ["a.png", "b.png"] {
            app.set_original_image(make_test_image(), None, None, name.into(), name.into());
        }

        // 両方の画像が保存される
        assert!(poll_trim_until_idle(&mut app));
        assert!(poll_io_until(&mut app, |a| !a.io.is_saving()));
        assert!(tmp.path().join("a_trimmed.png").exists());
        assert!(tmp.path().join("b_trimmed.png").exists());
    }

    /// 自動保存は、先に開始した自動保存の完了後に書き込むこと
    #[test]
    fn auto_saves_run_in_start_order() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("out.txt");
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let mut app = App::default();

        // 先の保存は合図があるまで書き込まない
        let first = path.clone();
        app.spawn_save(SaveKind::Auto(None), move || {
            release_rx.recv().unwrap();
            fs::write(&first, "first").unwrap();
            Ok(None)
        });
        let second = path.clone();
        app.spawn_save(SaveKind::Auto(None), move || {
            fs::write(&second, "second").unwrap();
            Ok(None)
        });

        // 後の保存が追い越せる時間を置いてから、先の保存を進める
        thread::sleep(Duration::from_millis(100));
        assert!(!path.exists());
        release_tx.send(()).unwrap();

        assert!(poll_io_until(&mut app, |a| !a.io.is_saving()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
    }

    /// 上書き設定で同じ出力名の画像に差し替えた場合、後の画像が残ること
    #[test]
    fn replaced_image_does_not_overwrite_newer_one() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                overwrite_output: true,
                ..Settings::default()
            },
            ..App::default()
        };
        // 先の画像を大きくして、保存に時間がかかるようにする
        for size in [1024, 4] {
            app.set_original_image(
                DynamicImage::new_rgba8(size, size),
                None,
                None,
                "読み込み完了".into(),
                "clipboard".into(),
            );
        }

        assert!(poll_trim_until_idle(&mut app));
        assert!(poll_io_until(&mut app, |a| !a.io.is_saving()));
        let saved = image::open(tmp.path().join("clipboard_trimmed.png")).unwrap();
        assert_eq!(saved.width(), 4);
    }

    /// 差し替え前の画像が保存済みの結果と同じ場合は、連番ファイルを増やさないこと
    #[test]
    fn auto_save_skips_replaced_image_with_saved_result() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            ..App::default()
        };
        app.set_original_image(make_test_image(), None, None, "a".into(), "a.png".into());
        assert!(poll_trim_until_idle(&mut app));
        assert!(poll_io_until(&mut app, |a| !a.io.is_saving()));

        app.auto_save_replaced_image();

        assert!(poll_io_until(&mut app, |a| !a.io.is_saving()));
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    /// 同じ結果で自動保存を繰り返し要求しても、連番ファイルを増やさないこと
    #[test]
    fn auto_save_skips_same_result() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        app.status = "読み込み完了: a.png".into();

        app.request_auto_save();
        assert!(poll_io_until(&mut app, |a| a.status.contains("自動保存")));
        let status_after_first = app.status.clone();

        // 2 回目は保存を開始せず、ステータスも変えない
        app.request_auto_save();
        assert!(!app.io.is_saving());
        assert_eq!(app.status, status_after_first);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    /// 自動保存を繰り返しても、ステータスへの追記が重ならないこと
    #[test]
    fn auto_save_status_does_not_accumulate() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            prefs: Settings {
                auto_save: true,
                auto_save_dir: tmp.path().to_path_buf(),
                ..Settings::default()
            },
            image: trimmed_image_state(),
            ..App::default()
        };
        app.status = "読み込み完了: a.png".into();

        app.auto_save_if_enabled();
        assert!(poll_io_until(&mut app, |a| a.status.contains("自動保存")));

        // 形式を変えて再保存すると、前回の追記を置き換える
        app.prefs.output_format = OutputFormat::Webp;
        app.auto_save_if_enabled();
        assert!(poll_io_until(&mut app, |a| a.status.contains(".webp")));
        assert!(app.status.starts_with("読み込み完了: a.png  (自動保存: "));
        assert_eq!(
            app.status.matches("自動保存").count(),
            1,
            "status = {}",
            app.status
        );

        // 別のメッセージが表示された後は、そのメッセージに追記する
        app.status = "クリップボードへコピーしました".into();
        app.prefs.output_format = OutputFormat::Png;
        app.auto_save_if_enabled();
        assert!(poll_io_until(&mut app, |a| a.status.contains("自動保存")));
        assert!(
            app.status
                .starts_with("クリップボードへコピーしました  (自動保存: ")
        );
    }

    /// 保存先に対応画像の拡張子がない場合だけ既定の拡張子を末尾に補うこと
    ///
    /// `image v1.2` のように対応外の拡張子で終わる名前は置き換えず付け足す
    #[test]
    fn with_default_extension_appends_only_when_unsupported() {
        let append = |name: &str| with_default_extension(PathBuf::from(name), "png");

        // 拡張子なしと対応外の拡張子は末尾に補う
        assert_eq!(append("out"), PathBuf::from("out.png"));
        assert_eq!(append("image v1.2"), PathBuf::from("image v1.2.png"));
        assert_eq!(append("report.pdf"), PathBuf::from("report.pdf.png"));

        // 対応画像の拡張子は大文字小文字を問わずそのまま使う
        assert_eq!(append("out.jpg"), PathBuf::from("out.jpg"));
        assert_eq!(append("out.WEBP"), PathBuf::from("out.WEBP"));
    }

    /// 拡張子を補った名前が既存ファイルと重なる場合だけ上書きを確認すること
    #[test]
    fn resolve_save_path_confirms_only_for_completed_existing_name() {
        let tmp = tempfile::tempdir().unwrap();
        let existing = tmp.path().join("v1.2.png");
        fs::write(&existing, b"old").unwrap();
        let typed = tmp.path().join("v1.2");

        // 承諾すれば補った名前を返し、断れば保存先なしになる
        assert_eq!(
            resolve_save_path(&typed, "png", |p| p == existing),
            Some(existing.clone())
        );
        assert_eq!(resolve_save_path(&typed, "png", |_| false), None);

        // 名前が変わらない場合はダイアログ側で確認済みのため尋ねない
        assert_eq!(
            resolve_save_path(&existing, "png", |_| unreachable!()),
            Some(existing)
        );

        // 補った名前が存在しない場合は尋ねない
        assert_eq!(
            resolve_save_path(&tmp.path().join("new"), "png", |_| unreachable!()),
            Some(tmp.path().join("new.png"))
        );
    }

    /// 保存ダイアログのフィルタが指定形式を先頭に、`Original` を除く全形式を並べること
    #[test]
    fn save_dialog_formats_puts_selected_first() {
        let formats = save_dialog_formats(Some(OutputFormat::Webp));
        assert_eq!(formats.first(), Some(&OutputFormat::Webp));
        assert_eq!(formats.len(), OutputFormat::ALL.len() - 1);
        assert!(!formats.contains(&OutputFormat::Original));

        // 指定なしは `ALL` の順
        assert_eq!(save_dialog_formats(None).first(), Some(&OutputFormat::Png));
    }
}

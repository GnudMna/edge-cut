//! 終了時の後始末と、完了できなかった処理の報告

use std::mem;
use std::thread;
use std::time::Instant;

use crate::app::state::{App, IoMsg, SHUTDOWN_POLL_INTERVAL, UpdateUiPhase};
use crate::batch_trim::BatchProgress;

/// メッセージに並べる失敗の上限 (超えた分は件数だけを示す)
const MAX_LISTED_FAILURES: usize = 10;

// ======================================================================
// 終了時の後始末
// ======================================================================
/// 終了時に完了できなかった処理
#[derive(Debug, Default)]
pub(in crate::app) struct ExitReport {
    /// 保存・コピーの失敗の説明
    failures: Vec<String>,
    /// 期限内に終わらなかった保存の件数
    unfinished_saves: usize,
    /// 一括トリミングが期限内に終わらなかったか
    unfinished_batch: bool,
    /// コピーが期限内に終わらなかったか
    unfinished_copy: bool,
}

impl ExitReport {
    /// 後始末の後で分かった失敗を、一覧の先頭に加える
    ///
    /// # Arguments
    /// * `message` - 失敗の説明
    pub(in crate::app) fn add_failure(&mut self, message: String) {
        // 上限を超えて省略されないよう先頭に置く
        self.failures.insert(0, message);
    }

    /// 利用者へ知らせる文を作る
    ///
    /// # Returns
    /// * `Option<String>` - 知らせる内容がなければ `None`
    pub(in crate::app) fn message(&self) -> Option<String> {
        let mut lines: Vec<String> = self
            .failures
            .iter()
            .take(MAX_LISTED_FAILURES)
            .cloned()
            .collect();
        let omitted = self.failures.len().saturating_sub(MAX_LISTED_FAILURES);
        if omitted > 0 {
            lines.push(format!("ほか {omitted} 件の失敗"));
        }
        if self.unfinished_saves > 0 {
            lines.push(format!(
                "{} 件の保存が時間内に終わりませんでした",
                self.unfinished_saves
            ));
        }
        if self.unfinished_batch {
            lines.push("一括トリミングの保存が時間内に終わりませんでした".into());
        }
        if self.unfinished_copy {
            lines.push("クリップボードへのコピーが時間内に終わりませんでした".into());
        }
        // 切り離したスレッドはプロセスの終了まで動くため、打ち切る時点を伝える
        if self.unfinished_saves > 0 || self.unfinished_batch || self.unfinished_copy {
            lines.push("このメッセージを閉じると、残りの処理を打ち切ります".into());
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

impl App {
    /// 再計算・一括トリミング・保存・コピーの完了を待ち、失敗と打ち切りをまとめる
    ///
    /// イベントループを抜けた後に呼ぶ。まだ取り込んでいないワーカーの結果もここで確認する
    ///
    /// # Arguments
    /// * `deadline` - 待つのをやめる時刻 (保存が続けて完了する間は `IoState::shutdown` が延ばす)
    ///
    /// # Returns
    /// * `ExitReport` - 完了できなかった処理
    pub(in crate::app) fn finish_pending_work(&mut self, deadline: Instant) -> ExitReport {
        // 再計算を待っていた自動保存とコピーは、以降の保存・コピーの待機より先に開始する
        let trim_failure = self.finish_pending_trim(deadline);
        let unfinished_batch = !self.batch.shutdown(deadline);
        let unfinished_saves = self.io.shutdown(deadline);
        let unfinished_copy = self
            .clipboard
            .as_ref()
            .is_some_and(|worker| !worker.wait_for_copies(deadline));

        let mut failures = mem::take(&mut self.io.exit_failures);
        failures.extend(trim_failure);
        while let Ok(msg) = self.io.rx.try_recv() {
            match msg {
                IoMsg::Saved {
                    result: Err(msg), ..
                }
                | IoMsg::Copied { result: Err(msg) } => failures.push(msg),
                _ => {}
            }
        }
        self.collect_batch_failures(&mut failures);

        ExitReport {
            failures,
            unfinished_saves,
            unfinished_batch,
            unfinished_copy,
        }
    }

    /// 再計算の完了を待っていた自動保存とコピーを実行する
    ///
    /// 予約した手動保存は、ウィンドウを閉じた後に保存先を選ばせないため実行せずに知らせる
    ///
    /// # Arguments
    /// * `deadline` - 再計算を待つのをやめる時刻
    ///
    /// # Returns
    /// * `Option<String>` - 実行できなかった出力の説明
    fn finish_pending_trim(&mut self, deadline: Instant) -> Option<String> {
        if mem::take(&mut self.trim_worker.pending_output.save) {
            // 自動保存とコピーは続けて実行するため、説明だけを先に作る
            let skipped = "再計算中に終了したため、画像を保存していません".to_string();
            return Some(match self.finish_pending_trim(deadline) {
                Some(other) => format!("{skipped}\n{other}"),
                None => skipped,
            });
        }
        let auto_save = self.trim_worker.auto_save_after && self.prefs.auto_save;
        let output = match (auto_save, self.trim_worker.pending_output.copy) {
            (true, true) => "自動保存とコピー",
            (true, false) => "自動保存",
            (false, true) => "コピー",
            (false, false) => return None,
        };
        while self.trim_worker.is_busy() {
            if Instant::now() >= deadline {
                return Some(format!(
                    "再計算が時間内に終わらず、{output}を実行していません"
                ));
            }
            thread::sleep(SHUTDOWN_POLL_INTERVAL);
            self.poll_trim_work();
        }
        // 再計算に失敗すると結果が破棄され、理由がステータスに入る
        self.image
            .info
            .is_none()
            .then(|| format!("{} ({output}を実行していません)", self.status))
    }

    /// 利用者がまだ確認できていない一括トリミングの失敗を集める
    ///
    /// # Arguments
    /// * `failures` - 失敗の説明の追加先
    fn collect_batch_failures(&mut self, failures: &mut Vec<String>) {
        if let Some(rx) = self.batch.rx.take() {
            for progress in rx.try_iter() {
                if let BatchProgress::Finished(result) = progress {
                    failures.extend(result.fatal_error);
                    failures.extend(result.errors);
                }
            }
        } else if self.batch.errors_open && matches!(self.update.phase, UpdateUiPhase::Exiting) {
            // 更新のための終了では、完了時に開いた一覧を読む前にウィンドウが閉じる
            failures.append(&mut self.batch.last_error_details);
        }
    }
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Mutex, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{ExitReport, MAX_LISTED_FAILURES};
    use crate::app::actions::test_helpers::trimmed_image_state;
    use crate::app::clipboard_worker::{ClipboardJob, ClipboardWorkerHandle};
    use crate::app::state::{App, IoMsg, SaveKind, TrimWorkerResult, UpdateUiPhase};
    use crate::app::waker::Waker;
    use crate::batch_trim::{BatchProgress, BatchTrimResult};

    /// 十分に先の待機期限を返す
    fn later() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    /// 終了の間際に失敗した保存を、完了を待ってから報告すること
    #[test]
    fn reports_save_failure_completing_during_exit() {
        let mut app = App::default();
        let tx = app.io.tx.clone();
        app.io.save_handles.push(thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            let _ = tx.send(IoMsg::Saved {
                kind: SaveKind::Manual,
                result: Err("保存エラー: 容量不足".into()),
            });
        }));

        let report = app.finish_pending_work(later());

        assert_eq!(report.message().as_deref(), Some("保存エラー: 容量不足"));
    }

    /// 期限内に終わらない保存は、件数と打ち切る時点を報告すること
    #[test]
    fn reports_unfinished_save() {
        let mut app = App::default();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        app.io.save_handles.push(thread::spawn(move || {
            let _ = release_rx.recv();
        }));

        let message = app.finish_pending_work(Instant::now()).message().unwrap();

        assert!(message.contains("1 件の保存"), "{message}");
        assert!(message.contains("打ち切ります"), "{message}");
        drop(release_tx);
    }

    /// 更新の終了待ち中に取り込んだ失敗も報告すること
    #[test]
    fn reports_failure_received_while_exiting_for_update() {
        let mut app = App::default();
        app.update.phase = UpdateUiPhase::Exiting;
        app.io
            .tx
            .send(IoMsg::Saved {
                kind: SaveKind::Manual,
                result: Err("保存エラー: test".into()),
            })
            .unwrap();
        app.poll_io();

        let report = app.finish_pending_work(later());

        assert_eq!(report.message().as_deref(), Some("保存エラー: test"));
    }

    /// 中止した一括トリミングの失敗を報告すること
    #[test]
    fn reports_batch_errors() {
        let mut app = App::default();
        let (tx, rx) = mpsc::channel();
        app.batch.rx = Some(rx);
        let mut result = BatchTrimResult::fatal(PathBuf::from("out"), "");
        result.fatal_error = None;
        result.errors = vec!["a.png: 容量不足".into()];
        tx.send(BatchProgress::Finished(result)).unwrap();

        let report = app.finish_pending_work(later());

        assert_eq!(report.message().as_deref(), Some("a.png: 容量不足"));
    }

    /// 再計算中に終了しても、完了を待っていた自動保存を実行すること
    #[test]
    fn runs_auto_save_waiting_for_trim() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App {
            image: trimmed_image_state(),
            ..App::default()
        };
        app.prefs.auto_save = true;
        app.prefs.auto_save_dir = tmp.path().to_path_buf();
        app.prefs.tolerance = 1;
        app.schedule_trim(true, false, false);
        app.request_auto_save();

        let report = app.finish_pending_work(later());

        assert_eq!(report.message(), None);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    /// 再計算中に終了しても、予約したコピーを依頼すること
    #[test]
    fn submits_copy_waiting_for_trim() {
        let mut app = App {
            image: trimmed_image_state(),
            ..App::default()
        };
        let (handle, jobs) = ClipboardWorkerHandle::capturing();
        app.clipboard = Some(handle);
        app.prefs.tolerance = 1;
        app.schedule_trim(true, false, false);
        app.copy_trimmed_to_clipboard();

        app.finish_pending_work(later());

        assert!(matches!(jobs.try_recv(), Ok(ClipboardJob::Copy { .. })));
    }

    /// 再計算に失敗した場合は、自動保存を実行していないことを理由とともに報告すること
    #[test]
    fn reports_trim_failure_during_exit() {
        let mut app = App {
            image: trimmed_image_state(),
            ..App::default()
        };
        app.prefs.auto_save = true;
        let (tx, rx) = mpsc::channel();
        app.trim_worker.result_rx = rx;
        app.trim_worker.in_flight = true;
        app.trim_worker.auto_save_after = true;
        tx.send(TrimWorkerResult {
            request_id: app.trim_worker.request_id,
            outcome: Err("boom".into()),
            orig_color: None,
        })
        .unwrap();

        let message = app.finish_pending_work(later()).message().unwrap();

        assert!(message.contains("boom"), "{message}");
        assert!(message.contains("自動保存を実行していません"), "{message}");
        assert!(!app.io.is_saving());
    }

    /// 再計算が期限内に終わらない場合は、コピーを実行していないことを報告すること
    #[test]
    fn reports_trim_timeout_during_exit() {
        let mut app = App {
            image: trimmed_image_state(),
            ..App::default()
        };
        // 結果が届かない再計算を模す
        let (_tx, rx) = mpsc::channel();
        app.trim_worker.result_rx = rx;
        app.trim_worker.in_flight = true;
        app.trim_worker.pending_output.copy = true;

        let message = app.finish_pending_work(Instant::now()).message().unwrap();

        assert!(message.contains("コピーを実行していません"), "{message}");
    }

    /// 期限内に終わらないコピーは、打ち切る時点とともに報告すること
    #[test]
    fn reports_unfinished_copy() {
        let mut app = App::default();
        let handle = ClipboardWorkerHandle::spawn(app.io.tx.clone());
        // 解放するまでジョブを完了させない
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let waker = Waker::new(move || {
            let _ = release_rx.lock().map(|rx| rx.recv());
        });
        assert!(handle.submit(ClipboardJob::Probe { waker }).is_ok());
        app.clipboard = Some(handle);

        let message = app.finish_pending_work(Instant::now()).message().unwrap();

        assert!(message.contains("コピーが時間内"), "{message}");
        assert!(message.contains("打ち切ります"), "{message}");
        drop(release_tx);
    }

    /// 更新のための終了では、未確認の一括トリミングのエラー一覧を報告すること
    #[test]
    fn reports_unread_batch_errors_while_exiting_for_update() {
        let mut app = App::default();
        app.update.phase = UpdateUiPhase::Exiting;
        app.batch.errors_open = true;
        app.batch.last_error_details = vec!["a.png: 容量不足".into()];

        let report = app.finish_pending_work(later());

        assert_eq!(report.message().as_deref(), Some("a.png: 容量不足"));
    }

    /// 予約した手動保存は、保存していないことを報告すること
    #[test]
    fn reports_dropped_manual_save() {
        let mut app = App::default();
        app.trim_worker.pending_output.save = true;

        let message = app.finish_pending_work(later()).message().unwrap();

        assert!(message.contains("保存していません"), "{message}");
    }

    /// 失敗も打ち切りもなければ何も知らせないこと
    #[test]
    fn reports_nothing_on_success() {
        let mut app = App::default();
        app.io.tx.send(IoMsg::Copied { result: Ok(()) }).unwrap();

        assert_eq!(app.finish_pending_work(later()).message(), None);
    }

    /// 失敗が多い場合は上限まで並べ、残りは件数で示すこと
    #[test]
    fn long_failure_list_is_truncated() {
        let report = ExitReport {
            failures: vec!["失敗".into(); MAX_LISTED_FAILURES + 3],
            ..ExitReport::default()
        };

        let message = report.message().unwrap();

        assert_eq!(message.lines().count(), MAX_LISTED_FAILURES + 1);
        assert!(message.ends_with("ほか 3 件の失敗"), "{message}");
    }
}

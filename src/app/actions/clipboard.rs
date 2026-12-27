//! クリップボードへのコピー・貼り付け

use crate::app::clipboard_worker::{ClipboardJob, ClipboardWorkerHandle};
use crate::app::state::App;

// ======================================================================
// クリップボード
// ======================================================================
impl App {
    /// クリップボード操作用ワーカーを返す。未起動ならここで起動する
    fn clipboard_worker(&mut self) -> &ClipboardWorkerHandle {
        let tx = self.io.tx.clone();
        self.clipboard
            .get_or_insert_with(|| ClipboardWorkerHandle::spawn(tx))
    }

    /// クリップボード操作をワーカーへ送る
    ///
    /// 通常はジョブ内で panic を捕捉するため、送信に失敗するのはワーカー自体の異常終了時のみ
    /// その場合はワーカーを起動し直して再送し、再送も失敗したらステータスに失敗を表示する
    ///
    /// # Arguments
    /// * `job` - ワーカーへ送るクリップボード操作
    fn submit_clipboard_job(&mut self, job: ClipboardJob) {
        let Err(job) = self.clipboard_worker().submit(job) else {
            return;
        };
        self.clipboard = None;
        if self.clipboard_worker().submit(job).is_err() {
            self.status = "クリップボード処理が異常終了しました".into();
        }
    }

    /// トリミング後の画像をバックグラウンドでクリップボードへコピーする
    ///
    /// 再計算中なら完了後の結果をコピーする。完了後は `poll_io` でステータスを更新する
    ///
    /// # Arguments
    pub(in crate::app) fn copy_trimmed_to_clipboard(&mut self) {
        if self.trim_worker.is_busy() {
            self.trim_worker.pending_output.copy = true;
            return;
        }
        let Some((image, info)) = self.current_trim_target() else {
            return;
        };
        self.status = "クリップボードへコピー中…".into();
        let waker = self.waker.clone();
        let icc_profile = self.image.icc_profile.clone();
        self.submit_clipboard_job(ClipboardJob::Copy {
            image,
            info,
            icc_profile,
            waker,
        });
    }

    /// クリップボードの画像をバックグラウンドで読み込む
    ///
    /// 完了後は `poll_io` で元画像として設定する
    /// 読み込み中のファイルは、貼り付けが成功した時点で破棄する
    /// 貼り付けが失敗した場合 (クリップボードが空など) は読み込みを継続する
    ///
    /// # Arguments
    pub(in crate::app) fn paste_from_clipboard(&mut self) {
        // 連続して貼り付けた場合は、後の要求の結果だけを使う
        self.io.paste_request_id = self.io.paste_request_id.wrapping_add(1);
        let request_id = self.io.paste_request_id;
        self.status = "クリップボードから貼り付け中…".into();
        self.submit_clipboard_job(ClipboardJob::Paste {
            request_id,
            waker: self.waker.clone(),
        });
    }
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use image::DynamicImage;

    use crate::app::actions::test_helpers::{
        poll_io_until, poll_trim_until_idle, trimmed_image_state,
    };
    use crate::app::clipboard_worker::{ClipboardJob, ClipboardWorkerHandle};
    use crate::app::state::{App, IoMsg};
    use crate::app::waker::Waker;

    /// 再計算中に要求したコピーは、完了後の結果で行うこと
    #[test]
    fn copy_waits_for_pending_trim() {
        let mut app = App {
            image: trimmed_image_state(),
            ..App::default()
        };
        app.image.cache_key = Some(app.prefs.trim_options());
        app.status = "初期".into();

        // スライダー操作直後 (デバウンス待ち) の状態にする
        app.prefs.tolerance = 1;
        app.schedule_trim(true, false, false);
        assert!(app.current_trim_target().is_none());

        // 実クリップボードを書き換えないよう、送られたジョブを受け取る
        let (handle, jobs) = ClipboardWorkerHandle::capturing();
        app.clipboard = Some(handle);

        // 前回の矩形ではコピーしない
        app.copy_trimmed_to_clipboard();
        assert_eq!(app.status, "初期");
        assert!(jobs.try_recv().is_err());

        // 完了後に 1 回だけコピーする
        assert!(poll_trim_until_idle(&mut app));
        assert!(matches!(jobs.try_recv(), Ok(ClipboardJob::Copy { .. })));
        assert!(jobs.try_recv().is_err());
    }

    /// 続けて貼り付けた場合、後の貼り付けの結果を使うこと
    #[test]
    fn later_paste_wins() {
        let mut app = App::default();
        // 実クリップボードを読まないよう、送られたジョブを受け取る
        let (handle, jobs) = ClipboardWorkerHandle::capturing();
        app.clipboard = Some(handle);

        app.paste_from_clipboard();
        app.paste_from_clipboard();
        let ids: Vec<u64> = jobs
            .try_iter()
            .filter_map(|job| match job {
                ClipboardJob::Paste { request_id, .. } => Some(request_id),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), 2);

        // 先の結果は捨て、後の結果を元画像にする
        for (request_id, size) in ids.into_iter().zip([2, 3]) {
            let result = Ok(DynamicImage::new_rgba8(size, size));
            app.io
                .tx
                .send(IoMsg::Pasted { request_id, result })
                .unwrap();
        }
        app.poll_io();
        assert_eq!(app.image.original.as_ref().map(|i| i.width()), Some(3));
    }

    /// クリップボードのワーカーが終了していた場合、起動し直して再送すること
    ///
    /// 実クリップボードに依存しないよう、固定結果を返す `Probe` ジョブを使う
    #[test]
    fn submit_clipboard_job_restarts_terminated_worker() {
        let mut app = App {
            status: "初期".into(),
            clipboard: Some(ClipboardWorkerHandle::terminated()),
            ..App::default()
        };

        app.submit_clipboard_job(ClipboardJob::Probe {
            waker: Waker::noop(),
        });

        // 失敗扱いにならず、起動し直したワーカーが結果を返す
        assert_ne!(app.status, "クリップボード処理が異常終了しました");
        let done = poll_io_until(&mut app, |a| a.status != "初期");
        assert!(done, "再送されたジョブの結果を期待したが: {}", app.status);
        assert_eq!(app.status, "クリップボードへコピーしました");
    }
}

//! プレビュートリミングのワーカー状態と結果

use std::sync::mpsc;
use std::time::Instant;

use image::RgbaImage;

use crate::app::trim_worker::TrimWorkerHandle;
use crate::trim::{AspectSkip, TrimInfo, TrimOptions};

/// トリミング結果を決めるパラメータ (トリミングの設定そのもの)
pub(in crate::app) type TrimParams = TrimOptions;

/// バックグラウンドのプレビュートリミング結果
pub(in crate::app) struct TrimWorkerResult {
    pub request_id: u64,
    /// 検出結果。処理中に panic した場合は `Err(panic メッセージ)`
    pub outcome: Result<TrimPreview, String>,
    /// 元画像のプレビュー画像。要求があり生成できた場合のみ `Some`
    ///
    /// 検出が失敗した場合でも元画像を表示できるよう、`outcome` とは独立して返す
    pub orig_color: Option<RgbaImage>,
}

/// プレビュートリミングの検出結果
pub(in crate::app) struct TrimPreview {
    /// このジョブで使ったパラメータ。受信時点の UI の値とは異なりうる
    pub params: TrimParams,
    pub info: TrimInfo,
    pub background: [u8; 4],
    /// アスペクト比の固定が適用されなかった理由
    pub aspect_skip: Option<AspectSkip>,
}

/// 再計算中に要求され、完了後に実行する出力
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct PendingOutput {
    /// 保存ダイアログを開く
    pub save: bool,
    /// クリップボードへコピーする
    pub copy: bool,
}

/// プレビュートリミングのバックグラウンド処理
pub(in crate::app) struct TrimWorkerState {
    /// 専用ワーカースレッドへのジョブ送信
    pub(in crate::app) handle: TrimWorkerHandle,
    /// ワーカーからの結果受信チャネル
    pub(in crate::app) result_rx: mpsc::Receiver<TrimWorkerResult>,
    /// 要求 ID。古い結果を無視するために使用する
    pub request_id: u64,
    /// バックグラウンドで実行中かどうか
    pub in_flight: bool,
    /// デバウンス後にトリミングを開始する時刻
    pub debounce_until: Option<Instant>,
    /// 元画像テクスチャも再生成するか。再生成したテクスチャを反映するまで `true` のまま
    pub refresh_orig_tex: bool,
    /// 次回完了後に自動保存するか
    pub auto_save_after: bool,
    /// 次回完了後に実行する手動の保存・コピー
    pub pending_output: PendingOutput,
    /// アスペクト比の未適用を表示する前のステータスと、表示した文
    pub aspect_notice: Option<(String, &'static str)>,
}

impl TrimWorkerState {
    /// 専用ワーカースレッド付きの初期状態を生成する
    pub(in crate::app) fn new() -> Self {
        let (result_tx, result_rx) = mpsc::channel();
        Self {
            handle: TrimWorkerHandle::spawn(result_tx),
            result_rx,
            request_id: 0,
            in_flight: false,
            debounce_until: None,
            refresh_orig_tex: false,
            auto_save_after: false,
            pending_output: PendingOutput::default(),
            aspect_notice: None,
        }
    }

    /// プレビュートリミングが進行中かどうか
    pub(in crate::app) fn is_busy(&self) -> bool {
        self.in_flight || self.debounce_until.is_some()
    }

    /// ワーカースレッドを起動し直し、処理中のジョブを打ち切る
    ///
    /// ワーカーが終了して結果チャネルが切断された場合に呼ぶ
    pub(in crate::app) fn restart(&mut self) {
        let (result_tx, result_rx) = mpsc::channel();
        self.handle = TrimWorkerHandle::spawn(result_tx);
        self.result_rx = result_rx;
        self.in_flight = false;
    }

    /// 進行中の処理を打ち切り、古い結果を無視する
    pub(in crate::app) fn abort(&mut self) {
        self.request_id = self.request_id.wrapping_add(1);
        self.in_flight = false;
        self.debounce_until = None;
        self.refresh_orig_tex = false;
        self.auto_save_after = false;
        self.pending_output = PendingOutput::default();
    }
}

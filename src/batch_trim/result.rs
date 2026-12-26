//! 一括トリミングの設定・進捗・集計結果

use std::path::PathBuf;

use crate::image_output::{OutputFormat, SaveOptions};
use crate::trim::TrimOptions;

// ======================================================================
// パラメータ・結果
// ======================================================================
/// 一括トリミングのトリム設定
#[derive(Debug, Clone, Copy)]
pub struct BatchTrimParams {
    /// トリミングの設定 (許容度・辺ごとの余白・除去する辺・アスペクト比・背景色)
    pub trim: TrimOptions,
    /// 出力形式
    pub format: OutputFormat,
    /// 保存時のエンコード設定
    pub save_options: SaveOptions,
}

/// バックグラウンド一括処理の進捗通知
#[derive(Debug, Clone)]
pub enum BatchProgress {
    /// 処理中 (`processed` は完了したファイル数)
    Working {
        /// 処理済みファイル数
        processed: usize,
        /// 対象ファイル総数
        total: usize,
    },
    /// 完了
    Finished(BatchTrimResult),
}

/// 一括トリミングの集計結果
#[derive(Debug, Clone)]
pub struct BatchTrimResult {
    /// 正常に保存したファイル数
    pub saved: usize,
    /// 連番サフィックスで衝突回避した保存数
    pub renamed: usize,
    /// 失敗したファイルごとのメッセージ (`{入力パス}: {理由}`)
    pub errors: Vec<String>,
    /// アスペクト比の固定を適用せずに保存したファイルごとのメッセージ (`{入力パス}: {理由}`)
    ///
    /// 対象のファイルは `saved` にも含む
    pub aspect_skipped: Vec<String>,
    /// アニメーション・複数ページのうち先頭の 1 フレームだけを保存したファイルごとのメッセージ (`{入力パス}: {理由}`)
    ///
    /// 対象のファイルは `saved` にも含む
    pub extra_frames_dropped: Vec<String>,
    /// ユーザーにより途中キャンセルされたか
    pub cancelled: bool,
    /// 対象ファイル総数
    pub total: usize,
    /// 出力先ディレクトリ
    pub out_dir: PathBuf,
    /// 出力フォルダ作成など、バッチ全体の失敗メッセージ
    pub fatal_error: Option<String>,
}

impl BatchTrimResult {
    /// 出力フォルダ作成失敗など、処理開始前の致命的エラーの結果を生成する
    ///
    /// # Arguments
    /// * `out_dir` - 出力先ディレクトリ
    /// * `message` - ステータスバーに表示する失敗メッセージ
    ///
    /// # Returns
    /// * `Self` - 処理件数が 0 で `fatal_error` を設定した結果
    #[must_use]
    pub fn fatal(out_dir: PathBuf, message: impl Into<String>) -> Self {
        Self {
            saved: 0,
            renamed: 0,
            errors: Vec::new(),
            aspect_skipped: Vec::new(),
            extra_frames_dropped: Vec::new(),
            cancelled: false,
            total: 0,
            out_dir,
            fatal_error: Some(message.into()),
        }
    }

    /// ステータスバー向けの要約メッセージ (1 行) を生成する
    ///
    /// # Arguments
    /// * `self` - 一括処理の結果
    ///
    /// # Returns
    /// * `String` - 致命的エラーがあればそのメッセージ、なければ件数と出力先の要約
    #[must_use]
    pub fn summary(&self) -> String {
        if let Some(msg) = &self.fatal_error {
            return msg.clone();
        }

        let dest = self.out_dir.display();
        // 保存はできたが指定どおりでない件数を、件数の後ろに続けて示す
        let mut notes = Vec::new();
        if self.renamed > 0 {
            notes.push(format!("{} 件は連番回避", self.renamed));
        }
        if !self.aspect_skipped.is_empty() {
            notes.push(format!(
                "{} 件はアスペクト比を固定できず",
                self.aspect_skipped.len()
            ));
        }
        if !self.extra_frames_dropped.is_empty() {
            notes.push(format!(
                "{} 件は先頭の 1 フレームのみ保存",
                self.extra_frames_dropped.len()
            ));
        }
        let trailing_notes = notes
            .iter()
            .fold(String::new(), |acc, note| acc + "、" + note);

        if self.cancelled {
            return format!(
                "一括トリミングをキャンセルしました ({saved}/{total} 保存済み{trailing_notes}) → {dest}",
                saved = self.saved,
                total = self.total,
            );
        }

        let error_count = self.errors.len();
        if error_count == 0 {
            let notes = if notes.is_empty() {
                String::new()
            } else {
                format!(" ({})", notes.join("、"))
            };
            return format!(
                "一括トリミング完了: {saved}/{total} ファイルを保存{notes} → {dest}",
                saved = self.saved,
                total = self.total,
            );
        }

        let first = self.errors.first().map_or("", String::as_str);
        if error_count == 1 {
            format!(
                "一括トリミング完了: {saved}/{total} 成功、1 件エラー{trailing_notes} → {dest} ({first})",
                saved = self.saved,
                total = self.total,
            )
        } else {
            format!(
                "一括トリミング完了: {saved}/{total} 成功、{error_count} 件エラー{trailing_notes} → {dest} (先頭: {first})",
                saved = self.saved,
                total = self.total,
            )
        }
    }
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use super::*;

    /// `summary()` がエラー件数を 1 行に要約すること
    #[test]
    fn summary_omits_full_error_list() {
        let result = BatchTrimResult {
            saved: 1,
            renamed: 0,
            errors: vec!["a.png: err1".into(), "b.png: err2".into()],
            aspect_skipped: Vec::new(),
            extra_frames_dropped: Vec::new(),
            cancelled: false,
            total: 3,
            out_dir: PathBuf::from("/out"),
            fatal_error: None,
        };
        let msg = result.summary();
        assert!(msg.contains("2 件エラー"));
        assert!(msg.contains("先頭: a.png: err1"));
        assert!(!msg.contains("b.png: err2"));
    }

    /// 先頭の 1 フレームだけを保存した件数を要約に含めること
    #[test]
    fn summary_reports_extra_frames_dropped_count() {
        let mut result = BatchTrimResult::fatal(PathBuf::from("/out"), "");
        result.fatal_error = None;
        result.saved = 1;
        result.total = 1;
        result.extra_frames_dropped = vec!["a.gif: 理由".into()];
        assert!(result.summary().contains("1 件は先頭の 1 フレームのみ保存"));
    }

    /// アスペクト比を適用できなかった件数を、完了・エラー・キャンセルのいずれの要約にも含めること
    #[test]
    fn summary_reports_aspect_skipped_count() {
        let mut result = BatchTrimResult::fatal(PathBuf::from("/out"), "");
        result.fatal_error = None;
        result.saved = 2;
        result.total = 2;
        result.aspect_skipped = vec!["a.png: 理由".into()];
        let note = "1 件はアスペクト比を固定できず";
        assert!(result.summary().contains(note));

        result.errors = vec!["b.png: err".into()];
        assert!(result.summary().contains(note));

        result.cancelled = true;
        assert!(result.summary().contains(note));
    }
}

//! 一括トリミングの実行
//!
//! ファイル単位の並列処理・キャンセル・集計を担う。

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread;

use image::ColorType;

use super::error::BatchFileError;
use super::memory_budget::MemoryBudget;
use super::result::{BatchTrimParams, BatchTrimResult};
use crate::consts::{
    BATCH_MAX_CONCURRENCY, BATCH_MEMORY_BUDGET_BYTES, BATCH_PEAK_MEMORY_FACTOR, MAX_IMAGE_HEIGHT,
    MAX_IMAGE_PIXELS, MAX_IMAGE_WIDTH, PADDING_MAX,
};
use crate::image_load::{LoadedImage, open_image_with_icc_reserving};
use crate::image_output::{save_image_unique_with, save_trimmed_output_with, trimmed_file_stem};
use crate::panic_message::catch_panic;
use crate::trim::{
    AspectFit, AspectRatio, AspectSkip, apply_trim_with_icc, detect_trim_with_options,
    widened_color,
};

/// 先頭の 1 フレームだけを保存したファイルの一覧に示す理由
const EXTRA_FRAMES_REASON: &str =
    "アニメーションまたは複数ページのため、2 枚目以降は保存していません";

// ======================================================================
// 一括処理
// ======================================================================
/// 複数画像をトリミングして `out_dir` へ保存する
///
/// ファイル単位で最大 `BATCH_MAX_CONCURRENCY` 枚を並列に処理する
/// 出力名が重なりうる入力 (拡張子を除くファイル名が同じもの) は並列にせず、パス順に 1 枚ずつ処理する
/// そのため連番の割り当ては、処理の完了順や `paths` の並びに依存しない
/// 同時に処理するファイルの見積もりメモリの合計は `BATCH_MEMORY_BUDGET_BYTES` までに抑える
/// 各ファイルの処理開始前にキャンセルフラグを確認し、処理中のファイルは完了まで続ける
/// 出力パスが既存ファイルと衝突する場合は連番サフィックスで回避する
/// アスペクト比の固定を適用できないファイルは適用せずに保存し、`aspect_skipped` に記録する
/// アニメーション・複数ページのファイルは先頭の 1 フレームだけを保存し、`extra_frames_dropped` に記録する
/// 上書き設定が有効でも、入力ファイルは上書きしない
/// 1 ファイルの処理が panic した場合はそのファイルを `BatchFileError::Panic` として集計し、残りを続ける
///
/// # Arguments
/// * `paths`        - 入力ファイルパス列
/// * `out_dir`      - 出力先ディレクトリ (呼び出し側で作成済みであること)
/// * `params`       - トリム設定
/// * `cancel`       - `true` になると未着手のファイルを処理せずに打ち切る
/// * `on_progress`  - 各ファイル完了後に `(処理済み数, 総数)` で呼ばれる (呼び出し元スレッドで実行)
///
/// # Returns
/// * `BatchTrimResult` - 保存件数・連番回避件数・失敗一覧・アスペクト比の未適用一覧・先頭フレームのみの保存一覧・キャンセル有無
#[must_use]
pub fn run_batch_trim(
    paths: &[PathBuf],
    out_dir: &Path,
    params: BatchTrimParams,
    cancel: &AtomicBool,
    on_progress: impl FnMut(usize, usize),
) -> BatchTrimResult {
    let workers = thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(BATCH_MAX_CONCURRENCY);
    run_batch_trim_with_workers(paths, out_dir, params, cancel, on_progress, workers)
}

/// 並列数を指定して一括トリミングを行う
///
/// ワーカーは `group_by_output_name` のまとまりを 1 つずつ取り出して処理し、結果をチャネルで返す
/// 集計と `on_progress` の呼び出しは呼び出し元スレッドで行う
/// 並列数が 1 のときはスレッドを起こさず呼び出し元スレッドで逐次処理する
/// 各ファイルはデコード前に見積もったメモリを `MemoryBudget` から確保してから処理する
///
/// # Arguments
/// * `workers` - 同時に処理するファイル数の上限 (0 は 1 として扱う)
pub(super) fn run_batch_trim_with_workers(
    paths: &[PathBuf],
    out_dir: &Path,
    params: BatchTrimParams,
    cancel: &AtomicBool,
    on_progress: impl FnMut(usize, usize),
    workers: usize,
) -> BatchTrimResult {
    let budget = MemoryBudget::new(BATCH_MEMORY_BUDGET_BYTES);
    let written = Mutex::new(HashMap::new());
    // 出力で置き換えないよう、書き込みを始める前に入力の実体パスを集める
    // 正規化できない入力はファイルが存在せず、上書きされることもない
    let inputs: HashSet<PathBuf> = if params.save_options.overwrite {
        paths
            .iter()
            .filter_map(|p| fs::canonicalize(p).ok())
            .collect()
    } else {
        HashSet::new()
    };
    run_batch_with(paths, out_dir, cancel, on_progress, workers, |path| {
        process_one(path, out_dir, params, &budget, &written, &inputs)
    })
}

/// 保存に成功した 1 ファイル分の結果
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SavedFile {
    /// 連番サフィックスで衝突回避したか
    pub renamed: bool,
    /// アスペクト比の固定を適用せずに保存した場合の理由
    pub aspect_skip: Option<AspectSkip>,
    /// 2 枚目以降のフレーム (ページ) があり、先頭の 1 枚だけを保存したか
    pub extra_frames_dropped: bool,
}

/// 1 ファイル分の処理を差し替えて一括処理する
///
/// `process` の panic は `catch_unwind` で捕捉し、そのファイルのエラーとして集計する
/// (捕捉しないと `thread::scope` が panic を呼び出し元へ伝え、完了を通知できなくなる)
///
/// # Arguments
/// * `process` - 1 ファイル分の処理。保存できたら `SavedFile` を返す
pub(super) fn run_batch_with(
    paths: &[PathBuf],
    out_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
    workers: usize,
    process: impl Fn(&Path) -> Result<SavedFile, BatchFileError> + Sync,
) -> BatchTrimResult {
    let total = paths.len();
    let groups = group_by_output_name(paths);
    let workers = workers.clamp(1, groups.len().max(1));
    let queue = JobQueue {
        groups: &groups,
        cancel,
        next: AtomicUsize::new(0),
        skipped: AtomicBool::new(false),
    };
    let mut tally = Tally::default();

    if workers == 1 {
        while let Some(group) = queue.claim() {
            for &index in group {
                if queue.stop_if_cancelled() {
                    break;
                }
                tally.record(index, process_guarded(&process, &paths[index]));
                on_progress(tally.processed(), total);
            }
        }
    } else {
        thread::scope(|s| {
            let (tx, rx) = mpsc::channel::<(usize, Result<SavedFile, BatchFileError>)>();
            for _ in 0..workers {
                let tx = tx.clone();
                let queue = &queue;
                let process = &process;
                s.spawn(move || {
                    while let Some(group) = queue.claim() {
                        for &index in group {
                            if queue.stop_if_cancelled() {
                                return;
                            }
                            let result = process_guarded(process, &paths[index]);
                            if tx.send((index, result)).is_err() {
                                return;
                            }
                        }
                    }
                });
            }
            // 全ワーカーの終了で受信ループを抜けるため、手元の送信側を先に破棄する
            drop(tx);

            for (index, result) in rx {
                tally.record(index, result);
                on_progress(tally.processed(), total);
            }
        });
    }

    let errors = label_by_input(paths, tally.errors);
    let aspect_skipped = label_by_input(paths, tally.aspect_skipped);

    let extra_frames_dropped = label_by_input(paths, tally.extra_frames_dropped);

    BatchTrimResult {
        saved: tally.saved,
        renamed: tally.renamed,
        errors,
        aspect_skipped,
        extra_frames_dropped,
        cancelled: queue.skipped.into_inner(),
        total,
        out_dir: out_dir.to_path_buf(),
        fatal_error: None,
    }
}

/// `(インデックス, 理由)` の列を、入力順の `{入力パス}: {理由}` にする
///
/// 完了順に依存しないよう入力順に並べる
/// 別フォルダの同名ファイルを区別し、一覧から元のファイルを探せるよう入力パスで示す
fn label_by_input(paths: &[PathBuf], mut entries: Vec<(usize, String)>) -> Vec<String> {
    entries.sort_unstable_by_key(|(index, _)| *index);
    entries
        .into_iter()
        .map(|(index, reason)| format!("{}: {reason}", paths[index].display()))
        .collect()
}

/// 出力名が重なりうる入力をまとめる
///
/// 出力名は拡張子を除くファイル名から決まるため、それが同じ入力を 1 つのまとまりにする
/// Windows のファイル名は大文字小文字を区別しないため、小文字にそろえて比べる
/// 拡張子が違って実際には重ならない組 (出力形式が `Original` のとき) もまとめる
///
/// # Arguments
/// * `paths` - 入力ファイルパス列
///
/// # Returns
/// * `Vec<Vec<usize>>` - `paths` のインデックスのまとまり。まとまりは最初の入力の順、中身はパス順
fn group_by_output_name(paths: &[PathBuf]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    for (index, path) in paths.iter().enumerate() {
        match positions.entry(trimmed_file_stem(path).to_lowercase()) {
            Entry::Occupied(entry) => groups[*entry.get()].push(index),
            Entry::Vacant(entry) => {
                entry.insert(groups.len());
                groups.push(vec![index]);
            }
        }
    }
    // ファイル選択の並びは操作によって変わるため、まとまりの中はパス順にする
    for group in &mut groups {
        group.sort_by(|&a, &b| paths[a].cmp(&paths[b]));
    }
    groups
}

/// ワーカー間で共有する未着手ファイルの払い出し口
struct JobQueue<'a> {
    /// `group_by_output_name` でまとめた入力のインデックス
    groups: &'a [Vec<usize>],
    /// キャンセルフラグ
    cancel: &'a AtomicBool,
    /// 次に払い出すまとまりの位置
    next: AtomicUsize,
    /// キャンセルにより未着手のファイルを残したか
    skipped: AtomicBool,
}

impl<'a> JobQueue<'a> {
    /// 次に処理するまとまりを払い出す
    ///
    /// 全件払い出し済みの場合は `None` を返す
    fn claim(&self) -> Option<&'a [usize]> {
        let position = self.next.fetch_add(1, Ordering::Relaxed);
        self.groups.get(position).map(Vec::as_slice)
    }

    /// キャンセル済みかを返し、キャンセル済みなら未着手のファイルを残したと記録する
    ///
    /// ファイルの処理を始める直前に呼ぶ
    fn stop_if_cancelled(&self) -> bool {
        let cancelled = self.cancel.load(Ordering::Relaxed);
        if cancelled {
            self.skipped.store(true, Ordering::Relaxed);
        }
        cancelled
    }
}

/// 呼び出し元スレッドで集計する処理結果
#[derive(Default)]
struct Tally {
    /// 正常に保存したファイル数
    saved: usize,
    /// 連番サフィックスで衝突回避した保存数
    renamed: usize,
    /// 失敗したファイルの `(インデックス, 理由)`
    errors: Vec<(usize, String)>,
    /// アスペクト比の固定を適用せずに保存したファイルの `(インデックス, 理由)`
    aspect_skipped: Vec<(usize, String)>,
    /// 先頭の 1 フレームだけを保存したファイルの `(インデックス, 理由)`
    extra_frames_dropped: Vec<(usize, String)>,
}

impl Tally {
    /// 1 ファイル分の結果を加算する
    fn record(&mut self, index: usize, result: Result<SavedFile, BatchFileError>) {
        match result {
            Ok(file) => {
                self.saved += 1;
                if file.renamed {
                    self.renamed += 1;
                }
                if let Some(skip) = file.aspect_skip {
                    self.aspect_skipped.push((index, skip.message().into()));
                }
                if file.extra_frames_dropped {
                    self.extra_frames_dropped
                        .push((index, EXTRA_FRAMES_REASON.into()));
                }
            }
            Err(e) => self.errors.push((index, e.to_string())),
        }
    }

    /// 処理済みファイル数 (成功 + 失敗)
    fn processed(&self) -> usize {
        self.saved + self.errors.len()
    }
}

/// 1 ファイル分の処理を実行し、panic をエラーに変換する
///
/// # Arguments
/// * `process` - 1 ファイル分の処理
/// * `path` - 処理するファイル
///
/// # Returns
/// * `Result<SavedFile, BatchFileError>` - `process` の結果。panic した場合は `BatchFileError::Panic`
fn process_guarded(
    process: &impl Fn(&Path) -> Result<SavedFile, BatchFileError>,
    path: &Path,
) -> Result<SavedFile, BatchFileError> {
    // 共有状態は払い出し口のアトミック変数のみで、panic 後も不整合にならない
    catch_panic(|| process(path)).unwrap_or_else(|msg| Err(BatchFileError::Panic(msg)))
}

/// 1 ファイル分の読み込み・トリム・保存
///
/// ヘッダから見積もったピークメモリを `budget` から確保し、保存し終えるまで保持する
/// 出力サイズはトリム結果を待たず、ヘッダの寸法と設定から求めた上限で見積もる
/// (確保後に増やすと、待つ間に元画像が残ったまま他のワーカーがデコードして予算を超えるため)
/// 上書き設定が有効でも、この実行で同じ出力名になる入力同士は連番で分け、互いに上書きしないようにする
/// 出力名が入力ファイルを指す場合も連番で避ける
///
/// # Arguments
/// * `written` - この実行で割り当てた出力名ごとの連番 (上書き設定が有効なときだけ使う)
/// * `inputs` - 正規化した入力ファイルパス (上書き設定が有効なときだけ使う)
fn process_one(
    path: &Path,
    out_dir: &Path,
    params: BatchTrimParams,
    budget: &MemoryBudget,
    written: &Mutex<HashMap<String, usize>>,
    inputs: &HashSet<PathBuf>,
) -> Result<SavedFile, BatchFileError> {
    // ヘッダの検証後、デコード前に見積もり分を確保する
    let (
        LoadedImage {
            image,
            icc_profile,
            dpi,
            source_format,
            has_extra_frames,
        },
        _permit,
    ) = open_image_with_icc_reserving(path, |width, height, decoded_bytes, color| {
        let output_bytes = max_output_bytes(
            width,
            height,
            output_color_bytes(width, height, color, params.trim.bg_override),
            params.trim.aspect.as_ref(),
        );
        budget.acquire(estimate_peak_bytes(decoded_bytes, output_bytes))
    })?;
    let bounds = detect_trim_with_options(&image, &params.trim);
    let (trimmed, icc_profile) = apply_trim_with_icc(&image, &bounds.info, icc_profile.as_deref());
    // エンコード中のピークを見積もり内に収めるため、元画像は切り出し後すぐに解放する
    drop(image);
    if params.save_options.overwrite {
        let stem = trimmed_file_stem(path);
        let ext = params.format.resolve_extension(path, source_format);
        // この実行で同じ出力名になる入力は、2 件目から `_2`, `_3`, ... の名前で上書きする
        // 番号はロック中に割り当てるため、並列でも互いの出力を上書きしない
        // Windows のファイル名は大文字小文字を区別しないため、小文字にそろえて数える
        let key = out_dir
            .join(format!("{stem}.{ext}"))
            .to_string_lossy()
            .to_lowercase();
        let numbered = |n: usize| {
            if n == 1 {
                stem.clone()
            } else {
                format!("{stem}_{n}")
            }
        };
        // 大文字小文字や表記の違いを吸収するため、実体パスで入力と照合する
        let is_input = |n: usize| {
            fs::canonicalize(out_dir.join(format!("{}.{ext}", numbered(n))))
                .is_ok_and(|p| inputs.contains(&p))
        };
        let nth = {
            let mut counts = written.lock().unwrap_or_else(PoisonError::into_inner);
            let count = counts.entry(key).or_insert(0_usize);
            *count += 1;
            while is_input(*count) {
                *count += 1;
            }
            *count
        };
        let stem = numbered(nth);
        save_image_unique_with(
            &trimmed,
            icc_profile,
            dpi,
            out_dir,
            &stem,
            &ext,
            params.save_options,
        )?;
        return Ok(SavedFile {
            renamed: nth > 1,
            aspect_skip: bounds.aspect_skip,
            extra_frames_dropped: has_extra_frames,
        });
    }
    let (_, file_renamed) = save_trimmed_output_with(
        &trimmed,
        icc_profile,
        dpi,
        path,
        out_dir,
        params.format,
        source_format,
        params.save_options,
    )?;
    Ok(SavedFile {
        renamed: file_renamed,
        aspect_skip: bounds.aspect_skip,
        extra_frames_dropped: has_extra_frames,
    })
}

/// デコード前の寸法から、トリム後の出力画像のバイト数の上限を求める
///
/// 余白は各辺 `PADDING_MAX` までのため、出力の矩形は `(w + 2 * PADDING_MAX)` x
/// `(h + 2 * PADDING_MAX)` に収まる。アスペクト比を余白で合わせる場合は、
/// 長い方に合わせて短い方を足した寸法も上限に含める
/// 結果は `MAX_IMAGE_*` を超えない。向きの補正で幅と高さが入れ替わる場合も含める
///
/// # Arguments
/// * `width` - 向きの補正前の幅 (px)
/// * `height` - 向きの補正前の高さ (px)
/// * `decoded_bytes` - デコード後の画像のバイト数
/// * `aspect` - 固定するアスペクト比
///
/// # Returns
/// * `u64` - 出力画像のバイト数の上限
pub(super) fn max_output_bytes(
    width: u32,
    height: u32,
    decoded_bytes: u64,
    aspect: Option<&AspectRatio>,
) -> u64 {
    let pixels = u64::from(width) * u64::from(height);
    let bytes_per_pixel = (decoded_bytes / pixels.max(1)).max(1);
    let max_pixels = |w: u32, h: u32| -> u64 {
        let pad = u64::from(PADDING_MAX) * 2;
        let (w, h) = (u64::from(w) + pad, u64::from(h) + pad);
        let (w, h) = match aspect {
            Some(ratio) if ratio.fit == AspectFit::Expand => {
                let (aw, ah) = (u64::from(ratio.w.max(1)), u64::from(ratio.h.max(1)));
                (w.max((h * aw).div_ceil(ah)), h.max((w * ah).div_ceil(aw)))
            }
            _ => (w, h),
        };
        let (w, h) = (
            w.min(u64::from(MAX_IMAGE_WIDTH)),
            h.min(u64::from(MAX_IMAGE_HEIGHT)),
        );
        (w * h).min(MAX_IMAGE_PIXELS)
    };
    max_pixels(width, height)
        .max(max_pixels(height, width))
        .saturating_mul(bytes_per_pixel)
}

/// 元画像と同じ大きさの画像を、出力の色形式で持つ場合のバイト数
///
/// 手動指定の背景色を元の色形式で表せない場合は、透過ありやカラーの形式で出力する
///
/// # Arguments
/// * `width` - 元画像の幅 (px)
/// * `height` - 元画像の高さ (px)
/// * `color` - デコード後の色形式
/// * `bg_override` - 手動指定の背景色。自動検出の色は元の色形式で表せる
///
/// # Returns
/// * `u64` - バイト数
pub(super) fn output_color_bytes(
    width: u32,
    height: u32,
    color: ColorType,
    bg_override: Option<[u8; 4]>,
) -> u64 {
    let color = bg_override.map_or(color, |fill| widened_color(color, fill));
    u64::from(width) * u64::from(height) * u64::from(color.bytes_per_pixel())
}

/// 1 ファイルのピークメモリを見積もる
///
/// 次の最大値とする
/// * 保存時: 出力画像・エンコード向けの色変換・エンコード結果で出力の `BATCH_PEAK_MEMORY_FACTOR` 倍
/// * 切り出し時: 元画像・切り出した画像 (元画像以下)・出力キャンバスの合計
///
/// # Arguments
/// * `decoded_bytes` - デコード後の画像のバイト数
/// * `output_bytes` - 余白の追加を含む出力画像のバイト数
///
/// # Returns
/// * `u64` - 見積もったピークメモリ (バイト)
pub(super) fn estimate_peak_bytes(decoded_bytes: u64, output_bytes: u64) -> u64 {
    let save = output_bytes.saturating_mul(BATCH_PEAK_MEMORY_FACTOR);
    let crop = decoded_bytes.saturating_mul(2).saturating_add(output_bytes);
    decoded_bytes
        .saturating_mul(BATCH_PEAK_MEMORY_FACTOR)
        .max(save)
        .max(crop)
}

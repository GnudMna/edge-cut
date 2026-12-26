//! 余白の矩形検出
//!
//! 色形式ごとに生バッファから画素を読み出し、背景色との差から内容の最小矩形を求める。

use image::{DynamicImage, GenericImageView};
use rayon::prelude::*;

use super::aspect::{Rect, fit_aspect};
use super::background::detect_background_with;
use super::options::TrimOptions;
use super::types::{TrimBounds, TrimInfo};
use crate::consts::{
    ALPHA_TRANSPARENT_THRESHOLD, MAX_IMAGE_HEIGHT, MAX_IMAGE_PIXELS, MAX_IMAGE_WIDTH,
    MAX_RGB_SQ_DIST, PADDING_MAX, SPECK_MAX, TOL_MAX, TOL_SCALE_DENOM, TRIM_PARALLEL_MIN_PIXELS,
    TRIM_ROW_BLOCK_PIXELS,
};

// ======================================================================
// 矩形検出
// ======================================================================
/// 画像を切り出さずにトリミング矩形と背景色だけを求める
///
/// 四辺共通の余白で、四辺すべてを除去する。判定規則は [`super::trim`] と同じ
/// 辺ごとの余白・辺の指定・アスペクト比は [`detect_trim_with_options`] で指定する
///
/// # Arguments
/// * `img`         - トリミング元の画像
/// * `tol`         - 余白検出の許容度 (0–100)
/// * `padding`     - トリミング後に残す余白ピクセル数
/// * `bg_override` - 手動指定の背景色。`None` のとき四辺から自動検出する
///
/// # Returns
/// * `TrimBounds` - トリミング情報と使用した背景色
#[must_use]
pub fn detect_trim(
    img: &DynamicImage,
    tol: u32,
    padding: u32,
    bg_override: Option<[u8; 4]>,
) -> TrimBounds {
    detect_trim_with_options(img, &TrimOptions::new(tol, padding, bg_override))
}

/// 設定に従って、画像を切り出さずにトリミング矩形と背景色だけを求める
///
/// プレビューのように矩形だけが必要な場面で切り抜き画像の複製を省くために使う
///
/// # Arguments
/// * `img`  - トリミング元の画像
/// * `opts` - トリミングの設定
///
/// # Returns
/// * `TrimBounds` - トリミング情報と使用した背景色
#[must_use]
pub fn detect_trim_with_options(img: &DynamicImage, opts: &TrimOptions) -> TrimBounds {
    let (w, h) = (img.width(), img.height());

    // 0x0 画像は演算がアンダーフローするため全体を対象とする
    if w == 0 || h == 0 {
        let background = opts.bg_override.unwrap_or([255, 255, 255, 255]);
        return TrimBounds {
            info: full_info(w, h, background),
            background,
            aspect_skip: None,
        };
    }

    // 画像全体を RGBA8 へ変換すると大きな画像で操作ごとに巨大な確保が走るため、
    // 色形式ごとに生バッファから直接読み、画素単位で RGBA8 へ変換して判定する
    macro_rules! detect_raw {
        ($buf:expr, $channels:literal, $to_rgba8:expr) => {{
            let raw = $buf.as_raw();
            detect_trim_with(w, h, opts, |x, y| {
                $to_rgba8(raw_pixel::<_, $channels>(raw, w, x, y))
            })
        }};
    }
    match img {
        DynamicImage::ImageRgba8(buf) => detect_raw!(buf, 4, |p: [u8; 4]| p),
        DynamicImage::ImageRgb8(buf) => {
            detect_raw!(buf, 3, |[r, g, b]: [u8; 3]| [r, g, b, u8::MAX])
        }
        DynamicImage::ImageLuma8(buf) => detect_raw!(buf, 1, |[v]: [u8; 1]| [v, v, v, u8::MAX]),
        DynamicImage::ImageLumaA8(buf) => detect_raw!(buf, 2, |[v, a]: [u8; 2]| [v, v, v, a]),
        DynamicImage::ImageRgba16(buf) => {
            detect_raw!(buf, 4, |p: [u16; 4]| p.map(u16_to_u8))
        }
        DynamicImage::ImageRgb16(buf) => {
            detect_raw!(buf, 3, |[r, g, b]: [u16; 3]| [
                u16_to_u8(r),
                u16_to_u8(g),
                u16_to_u8(b),
                u8::MAX
            ])
        }
        DynamicImage::ImageLuma16(buf) => {
            detect_raw!(buf, 1, |[v]: [u16; 1]| {
                let v = u16_to_u8(v);
                [v, v, v, u8::MAX]
            })
        }
        DynamicImage::ImageLumaA16(buf) => {
            detect_raw!(buf, 2, |[v, a]: [u16; 2]| {
                let v = u16_to_u8(v);
                [v, v, v, u16_to_u8(a)]
            })
        }
        DynamicImage::ImageRgba32F(buf) => {
            detect_raw!(buf, 4, |p: [f32; 4]| p.map(f32_to_u8))
        }
        DynamicImage::ImageRgb32F(buf) => {
            detect_raw!(buf, 3, |[r, g, b]: [f32; 3]| {
                [f32_to_u8(r), f32_to_u8(g), f32_to_u8(b), u8::MAX]
            })
        }
        other => detect_trim_with(w, h, opts, |x, y| other.get_pixel(x, y).0),
    }
}

/// 生バッファから `N` チャネルの画素を読み出す
fn raw_pixel<T: Copy + Default, const N: usize>(raw: &[T], w: u32, x: u32, y: u32) -> [T; N] {
    let start = (y as usize * w as usize + x as usize) * N;
    let mut pixel = [T::default(); N];
    pixel.copy_from_slice(&raw[start..start + N]);
    pixel
}

/// 16bit の成分を 8bit へ丸めて変換する
///
/// `image` クレートの `DynamicImage::get_pixel` と同じ `round(c * 255 / 65535)` になる
#[expect(clippy::cast_possible_truncation, reason = "結果は 255 以下に収まる")]
pub(super) fn u16_to_u8(c: u16) -> u8 {
    // 最大でも (65535 + 128) / 257 = 255 に収まる
    ((u32::from(c) + 128) / 257) as u8
}

/// 浮動小数点の成分 (0.0–1.0) を 8bit へ丸めて変換する
///
/// 範囲外は 0.0–1.0 に丸め、NaN は白 (1.0) として扱う。`image` クレートの変換に合わせる
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0.0–1.0 に丸めた値なので 0–255 に収まる"
)]
pub(super) fn f32_to_u8(c: f32) -> u8 {
    let clamped = if c < 1.0 { c.max(0.0) } else { 1.0 };
    // clamped は 0.0–1.0 なので 0–255 に収まる
    (clamped * f32::from(u8::MAX)).round() as u8
}
/// 画像全体を対象とするトリミング情報
fn full_info(w: u32, h: u32, fill: [u8; 4]) -> TrimInfo {
    TrimInfo {
        orig_w: w,
        orig_h: h,
        trim_w: w,
        trim_h: h,
        offset_x: 0,
        offset_y: 0,
        extend_left: 0,
        extend_top: 0,
        extend_right: 0,
        extend_bottom: 0,
        fill,
    }
}

/// 背景以外のピクセルが存在する矩形境界
struct ContentBounds {
    top: u32,
    bottom: u32,
    left: u32,
    right: u32,
}

/// 背景以外の画素が `ignore` 個を超える行・列を内容として最小矩形を走査する
///
/// `ignore` が 0 のときは早期終了する走査で、1 画素でも内容とする
/// 1 以上のときは行と列を同じ規則で判定するため、画像の縦横を入れ替えると結果も入れ替わる
///
/// 1. 画像全体で数えて、画素数が `ignore` を超える行・列を候補にする
/// 2. 行は候補の列の中だけ、列は候補の行の中だけで数え直す。基準は `ignore` と
///    (相手の候補の数 - 1) の小さい方を超える画素数とし、細い線だけの画像でも線が残る
/// 3. 数え直した結果を採用し、本体から離れた細い線の分の余白を残さない。
///    候補と 1 つも重ならない場合 (交わらない細い線同士など) は両方を合わせる
///
/// どの行または列も内容とならない場合は `None`
fn find_content_bounds(
    w: u32,
    h: u32,
    parallel: bool,
    ignore: u32,
    is_bg: impl Fn(u32, u32) -> bool + Sync,
) -> Option<ContentBounds> {
    if ignore == 0 {
        return find_any_content_bounds(w, h, parallel, is_bg);
    }
    let block_rows = usize::try_from(TRIM_ROW_BLOCK_PIXELS / u64::from(w))
        .unwrap_or(usize::MAX)
        .max(1);
    let is_content_pixel = |x: u32, y: u32| !is_bg(x, y);
    let over = |counts: Vec<u32>, limit: u32| -> Vec<bool> {
        counts.into_iter().map(|count| count > limit).collect()
    };
    let relaxed = |other: &[bool]| {
        let len = other.iter().filter(|&&selected| selected).count();
        ignore.min(u32::try_from(len.saturating_sub(1)).unwrap_or(u32::MAX))
    };

    let all_rows = vec![true; h as usize];
    let rows = over(
        count_rows(w, h, parallel, block_rows, is_content_pixel),
        ignore,
    );
    let cols = over(
        count_cols(w, parallel, block_rows, &all_rows, is_content_pixel),
        ignore,
    );
    let recounted_rows = over(
        count_rows(w, h, parallel, block_rows, |x, y| {
            cols[x as usize] && is_content_pixel(x, y)
        }),
        relaxed(&cols),
    );
    let recounted_cols = over(
        count_cols(w, parallel, block_rows, &rows, is_content_pixel),
        relaxed(&rows),
    );

    let (top, bottom) = content_span(&rows, &recounted_rows)?;
    let (left, right) = content_span(&cols, &recounted_cols)?;
    Some(ContentBounds {
        top,
        bottom,
        left,
        right,
    })
}

/// 行ごとに `is_target` を満たす画素数を数える
fn count_rows(
    w: u32,
    h: u32,
    parallel: bool,
    block_rows: usize,
    is_target: impl Fn(u32, u32) -> bool + Sync,
) -> Vec<u32> {
    let mut rows = vec![0u32; h as usize];
    let count_block = |(i, chunk): (usize, &mut [u32])| {
        for (j, row_count) in chunk.iter_mut().enumerate() {
            let y = u32::try_from(i * block_rows + j).unwrap_or(u32::MAX);
            *row_count = (0..w)
                .filter(|&x| is_target(x, y))
                .count()
                .try_into()
                .unwrap_or(u32::MAX);
        }
    };
    if parallel {
        rows.par_chunks_mut(block_rows)
            .enumerate()
            .for_each(count_block);
    } else {
        rows.chunks_mut(block_rows)
            .enumerate()
            .for_each(count_block);
    }
    rows
}

/// `rows` が `true` の行だけを対象に、列ごとに `is_target` を満たす画素数を数える
///
/// 列方向の走査はキャッシュに不利なため、行方向に走査して列ごとに加算する
fn count_cols(
    w: u32,
    parallel: bool,
    block_rows: usize,
    rows: &[bool],
    is_target: impl Fn(u32, u32) -> bool + Sync,
) -> Vec<u32> {
    let width = w as usize;
    let count_block = |mut cols: Vec<u32>, (i, chunk): (usize, &[bool])| {
        for (j, &selected) in chunk.iter().enumerate() {
            if !selected {
                continue;
            }
            let y = u32::try_from(i * block_rows + j).unwrap_or(u32::MAX);
            for x in 0..w {
                if is_target(x, y) {
                    cols[x as usize] += 1;
                }
            }
        }
        cols
    };
    if parallel {
        rows.par_chunks(block_rows)
            .enumerate()
            .fold(|| vec![0u32; width], count_block)
            .reduce(
                || vec![0u32; width],
                |mut a, b| {
                    a.iter_mut().zip(b).for_each(|(x, y)| *x += y);
                    a
                },
            )
    } else {
        rows.chunks(block_rows)
            .enumerate()
            .fold(vec![0u32; width], count_block)
    }
}

/// 内容の行 (列) の最初と最後の位置を返す
///
/// `recounted` が `candidates` と重なる場合は `recounted` を、重ならない場合は両方を合わせて使う
/// どちらにも内容がない場合は `None`
fn content_span(candidates: &[bool], recounted: &[bool]) -> Option<(u32, u32)> {
    let overlaps = candidates.iter().zip(recounted).any(|(&a, &b)| a && b);
    let is_content = |i: usize| recounted[i] || (!overlaps && candidates[i]);
    let first = (0..recounted.len()).find(|&i| is_content(i))?;
    let last = (0..recounted.len()).rfind(|&i| is_content(i))?;
    Some((u32::try_from(first).ok()?, u32::try_from(last).ok()?))
}

/// 背景以外の画素が 1 つでもある行・列を内容とし、最小矩形を走査する
fn find_any_content_bounds(
    w: u32,
    h: u32,
    parallel: bool,
    is_bg: impl Fn(u32, u32) -> bool + Sync,
) -> Option<ContentBounds> {
    // 行内は逐次に走査し、並列化は複数行をまとめたブロック単位で行う
    let row_has_content = |y: u32| (0..w).any(|x| !is_bg(x, y));
    let block_rows = usize::try_from(TRIM_ROW_BLOCK_PIXELS / u64::from(w))
        .unwrap_or(usize::MAX)
        .max(1);

    // 上端を先に求め、下端は上端以降だけを探す (全面背景の画像は上端の走査 1 回で終わる)
    // 上端行は内容を持つため、下端探索は必ず見つかる
    let (top, bottom) = if parallel {
        let top = (0..h)
            .into_par_iter()
            .with_min_len(block_rows)
            .find_first(|&y| row_has_content(y))?;
        let bottom = (top..h)
            .into_par_iter()
            .with_min_len(block_rows)
            .find_last(|&y| row_has_content(y))?;
        (top, bottom)
    } else {
        let top = (0..h).find(|&y| row_has_content(y))?;
        let bottom = (top..h).rev().find(|&y| row_has_content(y))?;
        (top, bottom)
    };

    // 左右端は行ごとに両端から走査して最小・最大の x を集める (列方向の走査はキャッシュに不利)
    let row_extent = |y: u32| -> Option<(u32, u32)> {
        let l = (0..w).find(|&x| !is_bg(x, y))?;
        let r = (l..w).rev().find(|&x| !is_bg(x, y))?;
        Some((l, r))
    };
    let merge = |a: (u32, u32), b: (u32, u32)| (a.0.min(b.0), a.1.max(b.1));

    // 上端行は内容を持つため、実際には必ず更新される
    let (left, right) = if parallel {
        (top..=bottom)
            .into_par_iter()
            .filter_map(row_extent)
            .reduce(|| (w - 1, 0), merge)
    } else {
        (top..=bottom)
            .filter_map(row_extent)
            .fold((w - 1, 0), merge)
    };

    Some(ContentBounds {
        top,
        bottom,
        left,
        right,
    })
}

/// 画素読み出し関数を使って余白トリミング境界を求める
///
/// # Arguments
/// * `w`, `h` - 画像の幅と高さ (px)。いずれも 1 以上
/// * `opts`   - トリミングの設定
/// * `pixel`  - 座標 `(x, y)` の RGBA8 値を返す関数
///
/// # Returns
/// * `TrimBounds` - トリミング情報と使用した背景色
fn detect_trim_with(
    w: u32,
    h: u32,
    opts: &TrimOptions,
    pixel: impl Fn(u32, u32) -> [u8; 4] + Sync,
) -> TrimBounds {
    let tol = opts.tolerance;
    let bg = opts
        .bg_override
        .unwrap_or_else(|| detect_background_with(w, h, &pixel));
    // ほぼ透明な背景色は最頻の実際の色 (例: [0,0,0,3]) になりうるため、余白は完全透明で塗る
    let fill = if bg[3] < ALPHA_TRANSPARENT_THRESHOLD {
        [bg[0], bg[1], bg[2], 0]
    } else {
        bg
    };

    // RGBA 各チャネルの差の二乗和がこの値以下なら背景とみなす
    // 尺度は RGB の最大二乗距離基準のままとし、不透明画像の結果を従来と揃える
    let sq_thresh =
        u32::try_from(u64::from(tol) * u64::from(tol) * MAX_RGB_SQ_DIST / TOL_SCALE_DENOM)
            .unwrap_or(u32::MAX);
    // 透明な背景ではアルファ差がこの値以下なら背景とみなす
    // RGB の距離と同じく許容度に比例させ、許容度最大で全アルファ (0–255) を覆う
    let alpha_thresh = u64::from(tol) * u64::from(u8::MAX) / u64::from(TOL_MAX);
    let parallel = u64::from(w) * u64::from(h) >= TRIM_PARALLEL_MIN_PIXELS;

    let is_bg = |x: u32, y: u32| -> bool {
        let p = pixel(x, y);
        // ほぼ完全に透明なピクセル → 背景とみなす
        if p[3] < ALPHA_TRANSPARENT_THRESHOLD {
            return true;
        }
        // ほぼ完全に透明なキャンバス → 透明な画素の RGB は見えないためアルファ差だけで判定する
        // 半透明の影やアンチエイリアスのにじみを許容度で削れるようにする
        if bg[3] < ALPHA_TRANSPARENT_THRESHOLD {
            return u64::from(p[3].abs_diff(bg[3])) <= alpha_thresh;
        }
        // 不透明な背景上の半透明ピクセルを背景と誤判定しないようアルファ差も加える
        let sq_dist: u32 = p
            .iter()
            .zip(bg)
            .map(|(&channel, bg_channel)| {
                let diff = u32::from(channel.abs_diff(bg_channel));
                diff * diff
            })
            .sum();
        sq_dist <= sq_thresh
    };

    // 許容度最大はアルファ差を含めすべてのピクセルを背景とみなすため走査を省く
    // 除去する辺がなければ内容の位置は不要なので、走査を省く
    let bounds = if tol >= TOL_MAX || !opts.sides.any() {
        None
    } else {
        find_content_bounds(w, h, parallel, opts.ignore_pixels.min(SPECK_MAX), is_bg)
    };
    // 背景しかない → 画像全体を対象とする
    let rect = bounds.map_or_else(|| full_rect(w, h), |b| content_rect(&b, w, h, opts));
    let (rect, aspect_skip) = match opts.aspect {
        Some(ratio) => fit_aspect(rect, ratio, opts.sides, w, h),
        None => (rect, None),
    };
    TrimBounds {
        info: info_from_rect(rect, w, h, fill),
        background: bg,
        aspect_skip,
    }
}

/// 画像全体の矩形
fn full_rect(w: u32, h: u32) -> Rect {
    Rect {
        x0: 0,
        y0: 0,
        x1: i64::from(w),
        y1: i64::from(h),
    }
}

/// 内容の矩形に辺ごとの余白を加えた矩形を求める
///
/// 除去しない辺は元画像の端を使い、余白も加えない
/// 余白により元画像の端を越える分は、範囲外の矩形として残す
/// 公開 API から上限を超える余白が渡されても、`PADDING_MAX` に収めて巨大な確保を防ぐ
fn content_rect(bounds: &ContentBounds, w: u32, h: u32, opts: &TrimOptions) -> Rect {
    let (m, sides) = (opts.margins, opts.sides);
    let edge = |enabled: bool, content: u32, margin: u32, image_edge: u32, sign: i64| -> i64 {
        if enabled {
            i64::from(content) + sign * i64::from(margin.min(PADDING_MAX))
        } else {
            i64::from(image_edge)
        }
    };
    let rect = Rect {
        x0: edge(sides.left, bounds.left, m.left, 0, -1),
        y0: edge(sides.top, bounds.top, m.top, 0, -1),
        x1: edge(sides.right, bounds.right + 1, m.right, w, 1),
        y1: edge(sides.bottom, bounds.bottom + 1, m.bottom, h, 1),
    };
    limit_output_size(rect, w, h)
}

/// 余白を加えた矩形が出力サイズの上限を超えないように、範囲外へ広げた分を削る
///
/// 幅・高さが `MAX_IMAGE_WIDTH` / `MAX_IMAGE_HEIGHT` を超える軸は、範囲外の余白を左右 (上下) から
/// 均等に削る。画素数が `MAX_IMAGE_PIXELS` を超える場合は範囲外の余白をすべて削る
/// 保存後に再読み込みできない画像を作らないための制限で、元画像が上限内なら必ず収まる
///
/// # Arguments
/// * `rect` - 余白を加えた矩形
/// * `w`    - 元画像の幅 (px)
/// * `h`    - 元画像の高さ (px)
///
/// # Returns
/// * `Rect` - 上限内に収めた矩形
fn limit_output_size(rect: Rect, w: u32, h: u32) -> Rect {
    let (x0, x1) = shrink_axis(rect.x0, rect.x1, i64::from(MAX_IMAGE_WIDTH), i64::from(w));
    let (y0, y1) = shrink_axis(rect.y0, rect.y1, i64::from(MAX_IMAGE_HEIGHT), i64::from(h));
    let limited = Rect { x0, y0, x1, y1 };
    let pixels = (x1 - x0) * (y1 - y0);
    if pixels > i64::try_from(MAX_IMAGE_PIXELS).unwrap_or(i64::MAX) {
        return Rect {
            x0: limited.x0.max(0),
            y0: limited.y0.max(0),
            x1: limited.x1.min(i64::from(w)),
            y1: limited.y1.min(i64::from(h)),
        };
    }
    limited
}

/// 1 軸の区間 `[lo, hi)` が `limit` を超える分を、範囲 `[0, size)` の外側から削る
fn shrink_axis(lo: i64, hi: i64, limit: i64, size: i64) -> (i64, i64) {
    let excess = hi - lo - limit;
    if excess <= 0 {
        return (lo, hi);
    }
    let (out_lo, out_hi) = ((-lo).max(0), (hi - size).max(0));
    // 先に小さい側の余白を削り、残りを反対側から削る
    let cut_lo = (excess / 2).min(out_lo);
    let cut_hi = (excess - cut_lo).min(out_hi);
    let cut_lo = (excess - cut_hi).min(out_lo);
    (lo + cut_lo, hi - cut_hi)
}

/// 元画像の座標系の矩形を、切り出し位置と範囲外へ拡張する余白に分けて `TrimInfo` にする
///
/// `rect` が元画像と重ならない場合は画像全体を対象とする
fn info_from_rect(rect: Rect, w: u32, h: u32, fill: [u8; 4]) -> TrimInfo {
    let (img_w, img_h) = (i64::from(w), i64::from(h));
    let (cx0, cy0) = (rect.x0.max(0), rect.y0.max(0));
    let (cx1, cy1) = (rect.x1.min(img_w), rect.y1.min(img_h));
    if cx0 >= cx1 || cy0 >= cy1 {
        return full_info(w, h, fill);
    }
    // 矩形の大きさは上限サイズ内か、元画像と余白 (各 PADDING_MAX) の和なので u32 に収まる
    let to_u32 = |v: i64| u32::try_from(v).unwrap_or(u32::MAX);
    TrimInfo {
        orig_w: w,
        orig_h: h,
        trim_w: to_u32(rect.x1 - rect.x0),
        trim_h: to_u32(rect.y1 - rect.y0),
        offset_x: to_u32(cx0),
        offset_y: to_u32(cy0),
        extend_left: to_u32(cx0 - rect.x0),
        extend_top: to_u32(cy0 - rect.y0),
        extend_right: to_u32(rect.x1 - cx1),
        extend_bottom: to_u32(rect.y1 - cy1),
        fill,
    }
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::*;
    use crate::test_helpers::bordered_rgba;
    use crate::trim::options::Margins;
    use crate::trim::trim;

    /// `detect_trim` が `trim` と同じ矩形と背景色を返すこと
    #[test]
    fn detect_trim_matches_trim() {
        let img = bordered_rgba(20, 16, 3, [255, 255, 255, 255], [0, 0, 255, 255]);
        for (tol, padding) in [(0, 0), (10, 2), (100, 0)] {
            let bounds = detect_trim(&img, tol, padding, None);
            let result = trim(&img, tol, padding, None);
            assert_eq!(bounds.info, result.info);
            assert_eq!(bounds.background, result.background);
        }
    }

    /// 行・列あたりの画素数が閾値以下のゴミを無視して矩形を求めること
    ///
    /// 逐次走査と並列走査の両方で同じ結果になる
    #[test]
    fn detect_trim_ignores_specks_up_to_threshold() {
        for (w, h) in [(40, 30), (3000, 2000)] {
            let mut img = RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]));
            // 内容 (10x10) とは離れた位置の孤立したゴミ 1 画素
            for y in 10..20 {
                for x in 10..20 {
                    img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                }
            }
            img.put_pixel(2, 3, Rgba([0, 0, 0, 255]));
            let img = DynamicImage::ImageRgba8(img);
            let rect = |ignore_pixels| {
                let b = detect_trim_with_options(
                    &img,
                    &TrimOptions {
                        ignore_pixels,
                        ..TrimOptions::new(0, 0, None)
                    },
                )
                .info;
                (b.offset_x, b.offset_y, b.trim_w, b.trim_h)
            };
            // 0 ではゴミも内容として残り、1 以上では内容だけに絞られる
            assert_eq!(rect(0), (2, 3, 18, 17), "{w}x{h}");
            assert_eq!(rect(1), (10, 10, 10, 10), "{w}x{h}");
            // 内容の行・列の画素数 (10) 以上を指定すると内容も無視される
            assert_eq!(rect(10), (0, 0, w, h), "{w}x{h}");
        }
    }

    /// 高さ 1 px の横線だけの画像でもノイズ除外を指定して線を内容として残すこと
    #[test]
    fn detect_trim_keeps_one_pixel_line_with_ignore() {
        let mut img = RgbaImage::from_pixel(40, 30, Rgba([255, 255, 255, 255]));
        for x in 5..35 {
            img.put_pixel(x, 12, Rgba([0, 0, 0, 255]));
        }
        let b = detect_trim_with_options(
            &DynamicImage::ImageRgba8(img),
            &TrimOptions {
                ignore_pixels: 1,
                ..TrimOptions::new(0, 0, None)
            },
        )
        .info;
        assert_eq!((b.offset_x, b.offset_y, b.trim_w, b.trim_h), (5, 12, 30, 1));
    }

    /// ノイズ除外の画素数より細い線も、縦横どちらの向きでも内容として残すこと
    ///
    /// 線から離れた孤立したゴミは無視する。逐次走査と並列走査の両方で同じ結果になる
    #[test]
    fn detect_trim_keeps_thin_lines_in_both_directions() {
        for (w, h) in [(300, 300), (3000, 2000)] {
            for (line_w, line_h) in [(1, 200), (3, 200), (200, 1), (200, 3)] {
                let mut img = RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]));
                for y in 40..40 + line_h {
                    for x in 50..50 + line_w {
                        img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                    }
                }
                img.put_pixel(2, 3, Rgba([0, 0, 0, 255]));
                let b = detect_trim_with_options(
                    &DynamicImage::ImageRgba8(img),
                    &TrimOptions {
                        ignore_pixels: 5,
                        ..TrimOptions::new(0, 0, None)
                    },
                )
                .info;
                assert_eq!(
                    (b.offset_x, b.offset_y, b.trim_w, b.trim_h),
                    (50, 40, line_w, line_h),
                    "{w}x{h} line={line_w}x{line_h}"
                );
            }
        }
    }

    /// ノイズ除外を指定しても、画像の縦横を入れ替えると矩形も入れ替わること
    #[test]
    fn detect_trim_with_ignore_is_symmetric_between_axes() {
        // (x, y, 幅, 高さ) の塗りつぶし矩形の組と、期待するトリミング矩形
        type Area = (u32, u32, u32, u32);
        let cases: [(&[Area], Area); 5] = [
            // 本体と重ならない細い線は余白ごと除去する
            (&[(100, 100, 20, 20), (150, 20, 100, 3)], (100, 100, 20, 20)),
            // 本体の幅と重なる細い線は、その位置まで残す
            (&[(100, 100, 20, 20), (50, 20, 200, 3)], (100, 20, 20, 100)),
            // 細い L 字は全体を残す
            (&[(50, 50, 200, 3), (50, 50, 3, 150)], (50, 50, 200, 150)),
            // 交わらない細い線同士は両方を残す
            (&[(100, 20, 150, 3), (20, 100, 3, 150)], (20, 20, 230, 230)),
            // 本体より細いはみ出しは除去する
            (&[(100, 100, 20, 20), (108, 40, 3, 60)], (100, 100, 20, 20)),
        ];
        let transpose = |(x, y, w, h): Area| (y, x, h, w);
        let detect = |areas: &[Area]| {
            let mut img = RgbaImage::from_pixel(300, 300, Rgba([255, 255, 255, 255]));
            for &(x0, y0, w, h) in areas {
                for y in y0..y0 + h {
                    for x in x0..x0 + w {
                        img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                    }
                }
            }
            let b = detect_trim_with_options(
                &DynamicImage::ImageRgba8(img),
                &TrimOptions {
                    ignore_pixels: 5,
                    ..TrimOptions::new(0, 0, None)
                },
            )
            .info;
            (b.offset_x, b.offset_y, b.trim_w, b.trim_h)
        };
        for (areas, expected) in cases {
            assert_eq!(detect(areas), expected, "{areas:?}");
            let transposed: Vec<Area> = areas.iter().map(|&a| transpose(a)).collect();
            assert_eq!(detect(&transposed), transpose(expected), "{transposed:?}");
        }
    }

    /// RGBA8 以外の画像でも `detect_trim` が矩形を求めること
    #[test]
    fn detect_trim_handles_non_rgba8_image() {
        let mut rgb = image::RgbImage::from_pixel(10, 8, image::Rgb([255, 255, 255]));
        rgb.put_pixel(4, 3, image::Rgb([0, 0, 0]));
        let bounds = detect_trim(&DynamicImage::ImageRgb8(rgb), 0, 0, None);
        assert_eq!(
            (
                bounds.info.offset_x,
                bounds.info.offset_y,
                bounds.info.trim_w,
                bounds.info.trim_h
            ),
            (4, 3, 1, 1)
        );
    }

    /// 上限を超える余白は `PADDING_MAX` に収めて矩形を求めること
    ///
    /// `u32::MAX` を渡しても巨大な確保にならず、上限値を指定した場合と同じ結果になる
    #[test]
    fn detect_trim_clamps_margins_to_padding_max() {
        let img = bordered_rgba(20, 16, 3, [255, 255, 255, 255], [0, 0, 255, 255]);
        let clamped = detect_trim_with_options(
            &img,
            &TrimOptions {
                margins: Margins::uniform(u32::MAX),
                ..TrimOptions::new(0, 0, None)
            },
        );
        let expected = detect_trim(&img, 0, PADDING_MAX, None);
        assert_eq!(clamped, expected);
        // 内容 (14x10) の四辺に PADDING_MAX ずつ足した大きさになる
        assert_eq!(clamped.info.trim_w, 14 + PADDING_MAX * 2);
        assert_eq!(clamped.info.trim_h, 10 + PADDING_MAX * 2);
    }

    /// 余白を加えた矩形が幅・高さ・画素数の上限を超えないこと
    #[test]
    fn limit_output_size_keeps_rect_within_limits() {
        let max_w = i64::from(MAX_IMAGE_WIDTH);
        // 幅が上限ちょうどの画像に余白を足しても上限内へ戻る
        let r = Rect {
            x0: -10,
            y0: 0,
            x1: max_w + 10,
            y1: 10,
        };
        let limited = limit_output_size(r, MAX_IMAGE_WIDTH, 10);
        assert_eq!((limited.x0, limited.x1), (0, max_w));
        assert_eq!((limited.y0, limited.y1), (0, 10));

        // 片側だけ余白がある場合はその側から削る
        let r = Rect {
            x0: 0,
            y0: 0,
            x1: max_w + 10,
            y1: 10,
        };
        assert_eq!(limit_output_size(r, MAX_IMAGE_WIDTH, 10).x1, max_w);

        // 画素数が上限を超える場合は範囲外の余白をすべて削る
        let r = Rect {
            x0: -5,
            y0: -5,
            x1: max_w + 5,
            y1: max_w + 5,
        };
        let limited = limit_output_size(r, MAX_IMAGE_WIDTH, MAX_IMAGE_HEIGHT);
        assert_eq!((limited.x0, limited.y0), (0, 0));
        assert_eq!((limited.x1, limited.y1), (max_w, max_w));
    }

    /// 各色形式で RGBA8 へ一括変換した画像と同じ矩形・背景色を返すこと
    #[test]
    fn detect_trim_matches_rgba8_conversion_for_all_color_types() {
        // 半透明の縁と、背景と僅かに異なる色の内容を持つ画像を各色形式へ変換する
        let mut base = RgbaImage::from_pixel(24, 18, Rgba([250, 248, 246, 255]));
        for y in 5..12 {
            for x in 6..17 {
                base.put_pixel(x, y, Rgba([40, 120, 200, 180]));
            }
        }
        base.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
        let base = DynamicImage::ImageRgba8(base);
        let variants = [
            base.clone(),
            DynamicImage::ImageRgb8(base.to_rgb8()),
            DynamicImage::ImageLuma8(base.to_luma8()),
            DynamicImage::ImageLumaA8(base.to_luma_alpha8()),
            DynamicImage::ImageRgb16(base.to_rgb16()),
            DynamicImage::ImageRgba16(base.to_rgba16()),
            DynamicImage::ImageLuma16(base.to_luma16()),
            DynamicImage::ImageLumaA16(base.to_luma_alpha16()),
            DynamicImage::ImageRgb32F(base.to_rgb32f()),
            DynamicImage::ImageRgba32F(base.to_rgba32f()),
        ];
        for img in &variants {
            let expected_src = DynamicImage::ImageRgba8(img.to_rgba8());
            for (tol, padding, bg_override) in [
                (0, 0, None),
                (5, 3, None),
                (30, 30, None),
                (10, 2, Some([250, 248, 246, 255])),
            ] {
                let actual = detect_trim(img, tol, padding, bg_override);
                let expected = detect_trim(&expected_src, tol, padding, bg_override);
                assert_eq!(actual, expected, "{:?} tol={tol}", img.color());
            }
        }
    }

    /// 16bit・浮動小数点の成分変換が `image` クレートの RGBA8 変換と一致すること
    ///
    /// 16bit は全値、浮動小数点は範囲外・NaN・丸め境界を含めて比較する
    #[test]
    fn component_conversions_match_image_crate() {
        let all_u16: Vec<u16> = (0..=u16::MAX).collect();
        let luma16 = image::ImageBuffer::<image::Luma<u16>, _>::from_raw(65536, 1, all_u16)
            .expect("バッファサイズが一致する");
        let expected = DynamicImage::ImageLuma16(luma16).to_rgba8();
        for (c, px) in (0..=u16::MAX).zip(expected.pixels()) {
            assert_eq!(u16_to_u8(c), px[0], "u16={c}");
        }

        let floats = [
            -1.0,
            0.0,
            0.001,
            0.5,
            0.5 / 255.0,
            1.5 / 255.0,
            0.999,
            1.0,
            2.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        let rgb32 = image::ImageBuffer::<image::Rgb<f32>, _>::from_raw(
            u32::try_from(floats.len()).expect("要素数は u32 に収まる"),
            1,
            floats.iter().flat_map(|&f| [f, f, f]).collect::<Vec<f32>>(),
        )
        .expect("バッファサイズが一致する");
        let expected = DynamicImage::ImageRgb32F(rgb32).to_rgba8();
        for (f, px) in floats.iter().zip(expected.pixels()) {
            assert_eq!(f32_to_u8(*f), px[0], "f32={f}");
        }
    }
}

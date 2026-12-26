//! ICC プロファイルに基づく sRGB への色変換
//!
//! プロファイルを扱えない出力先 (プレビュー・クリップボード・BMP / GIF) へ渡す前の画素を変換する。

use image::{RgbImage, RgbaImage};
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};

/// 一度に変換する画素数
///
/// 画像全体と同じ大きさの作業バッファを確保しないように区切る
const CHUNK_PIXELS: usize = 4096;

// ======================================================================
// 色変換
// ======================================================================
/// RGBA8 画像を ICC プロファイルの色空間から sRGB へ変換する
///
/// RGB と GRAY 以外のプロファイルや壊れたプロファイル、変換の失敗時は画像を変更しない
///
/// # Arguments
/// * `rgba` - 変換する画像 (その場で書き換える)
/// * `icc` - 元画像の ICC プロファイル
///
/// # Returns
/// * `bool` - 変換した場合は `true`
pub(crate) fn convert_to_srgb(rgba: &mut RgbaImage, icc: &[u8]) -> bool {
    let Ok(src) = ColorProfile::new_from_slice(icc) else {
        return false;
    };
    match src.color_space {
        DataColorSpace::Rgb => convert_rgb_in_place(rgba, Layout::Rgba, &src),
        DataColorSpace::Gray => {
            let Some(table) = gray_table(&src) else {
                return false;
            };
            for px in rgba.pixels_mut() {
                let l = table[usize::from(px[0])];
                px.0[..3].fill(l);
            }
            true
        }
        _ => false,
    }
}

/// RGB8 画像を RGB プロファイルの色空間から sRGB へ変換する
///
/// RGB 以外のプロファイルや壊れたプロファイル、変換の失敗時は画像を変更しない
///
/// # Arguments
/// * `rgb` - 変換する画像 (その場で書き換える)
/// * `icc` - 元画像の ICC プロファイル
///
/// # Returns
/// * `bool` - 変換した場合は `true`
pub(crate) fn convert_rgb_to_srgb(rgb: &mut RgbImage, icc: &[u8]) -> bool {
    match ColorProfile::new_from_slice(icc) {
        Ok(src) if src.color_space == DataColorSpace::Rgb => {
            convert_rgb_in_place(rgb, Layout::Rgb, &src)
        }
        _ => false,
    }
}

/// GRAY プロファイルの 8bit 輝度を sRGB の輝度へ対応付ける表を作る
///
/// グレースケール画像を RGB へ展開せずに変換するために使う
///
/// # Arguments
/// * `icc` - 元画像の ICC プロファイル
///
/// # Returns
/// * `Option<[u8; 256]>` - 変換前の輝度を添字とする表。GRAY 以外や変換できないプロファイルは `None`
pub(crate) fn gray_to_srgb_table(icc: &[u8]) -> Option<[u8; 256]> {
    let src = ColorProfile::new_from_slice(icc).ok()?;
    if src.color_space != DataColorSpace::Gray {
        return None;
    }
    gray_table(&src)
}

/// RGB の画素列を RGB プロファイルの色空間から sRGB へ区切りながら変換する
///
/// # Arguments
/// * `pixels` - `layout` の並びの画素列 (その場で書き換える)
/// * `layout` - `Layout::Rgb` か `Layout::Rgba`
/// * `src` - 元画像の RGB プロファイル
///
/// # Returns
/// * `bool` - 変換した場合は `true`
fn convert_rgb_in_place(pixels: &mut [u8], layout: Layout, src: &ColorProfile) -> bool {
    let Ok(transform) = src.create_transform_8bit(
        layout,
        &ColorProfile::new_srgb(),
        layout,
        TransformOptions::default(),
    ) else {
        return false;
    };
    let mut converted = [0u8; CHUNK_PIXELS * 4];
    for chunk in pixels.chunks_mut(CHUNK_PIXELS * layout.channels()) {
        let dst = &mut converted[..chunk.len()];
        // 失敗は変換の組み合わせとバッファ長で決まるため、途中の区切りだけが失敗することはない
        if transform.transform(chunk, dst).is_err() {
            return false;
        }
        chunk.copy_from_slice(dst);
    }
    true
}

/// GRAY プロファイルのガンマから sRGB への対応表を作る
///
/// # Arguments
/// * `src` - 元画像の GRAY プロファイル
///
/// # Returns
/// * `Option<[u8; 256]>` - 変換前の輝度を添字とする表。変換できない場合は `None`
fn gray_table(src: &ColorProfile) -> Option<[u8; 256]> {
    let transform = src
        .create_transform_8bit(
            Layout::Gray,
            &ColorProfile::new_srgb(),
            Layout::Rgb,
            TransformOptions::default(),
        )
        .ok()?;
    let levels: [u8; 256] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(u8::MAX));
    let mut rgb = [0u8; 256 * 3];
    transform.transform(&levels, &mut rgb).ok()?;
    Some(std::array::from_fn(|i| rgb[i * 3]))
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use super::*;

    /// 区切りをまたぐ大きさの画像でも全画素を同じ結果に変換すること
    #[test]
    fn every_chunk_is_converted() {
        let profiles = [
            ColorProfile::new_display_p3(),
            ColorProfile::new_gray_with_gamma(1.0),
        ];
        for profile in profiles {
            let icc = profile.encode().unwrap();
            let width = u32::try_from(CHUNK_PIXELS).unwrap() + 3;
            let mut img = RgbaImage::from_pixel(width, 2, image::Rgba([200, 100, 50, 128]));
            assert!(convert_to_srgb(&mut img, &icc));
            let first = *img.get_pixel(0, 0);
            assert_ne!(first.0, [200, 100, 50, 128]);
            assert!(img.pixels().all(|px| *px == first));
        }
    }
}

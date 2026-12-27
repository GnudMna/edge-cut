//! プレビュー用の画像変換

use image::{DynamicImage, RgbaImage};

use crate::color::{convert_to_srgb, is_gray_profile};
use crate::consts::PREVIEW_MAX_DIMENSION;
use crate::trim::is_gray_color;

// ======================================================================
// 画像変換
// ======================================================================
/// `DynamicImage` をプレビュー用の sRGB の RGBA 画像へ変換する
///
/// 長辺が [`PREVIEW_MAX_DIMENSION`] を超える画像は縮小してから変換し、
/// UI へ渡すデータ量とメモリ使用量を抑える。
/// RGB / GRAY の ICC プロファイルがあれば sRGB へ変換し、広色域の画像の色を実際の見え方に近づける
///
/// # Arguments
/// * `img` - 変換元の画像
/// * `icc_profile` - 元画像の ICC プロファイル。`None` や変換できないプロファイルは sRGB として扱う
///
/// # Returns
/// * `RgbaImage` - プレビュー用の画像 (アルファは乗算しない)
pub(super) fn to_preview_image(img: &DynamicImage, icc_profile: Option<&[u8]>) -> RgbaImage {
    let mut rgba = if img.width() <= PREVIEW_MAX_DIMENSION && img.height() <= PREVIEW_MAX_DIMENSION
    {
        img.to_rgba8()
    } else {
        img.thumbnail(PREVIEW_MAX_DIMENSION, PREVIEW_MAX_DIMENSION)
            .to_rgba8()
    };
    if let Some(icc) = icc_profile {
        convert_to_srgb(&mut rgba, icc);
    }
    rgba
}

/// 余白の塗り色を画像本体と同じ ICC 変換でプレビュー用の sRGB へ変換する
///
/// GRAY のプロファイルに対する有彩色は sRGB の指定とみなし、保存結果と同じく変換しない
///
/// # Arguments
/// * `fill` - 変換前の RGBA 塗り色
/// * `icc_profile` - 元画像の ICC プロファイル。`None` や変換できないプロファイルは変換しない
///
/// # Returns
/// * `[u8; 4]` - プレビューで塗る RGBA 色
pub(super) fn to_preview_fill(fill: [u8; 4], icc_profile: Option<&[u8]>) -> [u8; 4] {
    let Some(icc) = icc_profile else {
        return fill;
    };
    if is_gray_profile(icc) && !is_gray_color(fill) {
        return fill;
    }
    let mut px = RgbaImage::from_pixel(1, 1, image::Rgba(fill));
    convert_to_srgb(&mut px, icc);
    px.get_pixel(0, 0).0
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use moxcms::ColorProfile;

    use super::*;
    use crate::test_helpers::solid_rgba;

    /// サイズが元画像と一致すること
    #[test]
    fn color_image_size_matches_source() {
        let img = solid_rgba(4, 3, [255, 0, 0, 255]);
        let ci = to_preview_image(&img, None);
        assert_eq!(ci.dimensions(), (4, 3));
    }

    /// ピクセル数が幅×高さと一致すること
    #[test]
    fn color_image_pixel_count_equals_width_times_height() {
        let img = solid_rgba(5, 7, [0, 0, 0, 255]);
        let ci = to_preview_image(&img, None);
        assert_eq!(ci.as_raw().len(), 5 * 7 * 4);
    }

    /// RGBA 値が正しく変換されていること
    #[test]
    fn color_image_pixel_values_match_source() {
        let img = solid_rgba(2, 2, [100, 150, 200, 255]);
        let ci = to_preview_image(&img, None);
        assert!(ci.pixels().all(|p| p.0 == [100, 150, 200, 255]));
    }

    /// 完全に透明なピクセルが正しく変換されていること
    #[test]
    fn color_image_transparent_pixel_preserved() {
        let img = solid_rgba(1, 1, [0, 0, 0, 0]);
        let ci = to_preview_image(&img, None);
        assert_eq!(ci.get_pixel(0, 0).0, [0, 0, 0, 0]);
    }

    /// 長辺上限を超える画像はプレビュー用に縮小されること
    #[test]
    fn preview_downscales_oversized_image() {
        let img = solid_rgba(PREVIEW_MAX_DIMENSION + 100, 100, [255, 0, 0, 255]);
        let ci = to_preview_image(&img, None);
        assert!(ci.width() <= PREVIEW_MAX_DIMENSION);
        assert!(ci.height() <= 100);
    }

    /// Display P3 のプロファイルを指定すると sRGB へ変換され、アルファは保たれること
    #[test]
    fn wide_gamut_profile_is_converted_to_srgb() {
        let icc = ColorProfile::new_display_p3().encode().unwrap();
        let img = solid_rgba(2, 2, [200, 100, 50, 128]);
        let plain = to_preview_image(&img, None);
        let converted = to_preview_image(&img, Some(&icc));
        assert_ne!(converted.get_pixel(0, 0).0, plain.get_pixel(0, 0).0);
        assert_eq!(converted.get_pixel(0, 0).0[3], plain.get_pixel(0, 0).0[3]);
    }

    /// 余白の塗り色が画像本体と同じ ICC 変換を受けること
    #[test]
    fn preview_fill_matches_converted_image_pixel() {
        let icc = ColorProfile::new_display_p3().encode().unwrap();
        let fill = [200, 100, 50, 255];
        let body = to_preview_image(&solid_rgba(1, 1, fill), Some(&icc))
            .get_pixel(0, 0)
            .0;
        assert_eq!(to_preview_fill(fill, Some(&icc)), body);
        // プロファイルが無い場合は変換しない
        assert_eq!(to_preview_fill(fill, None), fill);
        // GRAY プロファイルでは有彩色を変換しない
        let gray = ColorProfile::new_gray_with_gamma(1.0).encode().unwrap();
        assert_eq!(to_preview_fill(fill, Some(&gray)), fill);
    }

    /// リニアな GRAY プロファイルを指定すると sRGB へ変換され、明るくなること
    ///
    /// アルファは保たれ、R = G = B のグレーのままであること
    #[test]
    fn linear_gray_profile_is_converted_to_srgb() {
        let icc = ColorProfile::new_gray_with_gamma(1.0).encode().unwrap();
        let opaque = solid_rgba(2, 2, [128, 128, 128, 255]);
        let px = to_preview_image(&opaque, Some(&icc)).get_pixel(0, 0).0;
        // リニア 0.5 は sRGB で約 188 になる
        assert!(px[0] > 128 + 40, "r = {}", px[0]);
        assert_eq!((px[0], px[0]), (px[1], px[2]));

        // 半透明でもアルファは変わらない
        let translucent = solid_rgba(2, 2, [128, 128, 128, 200]);
        let px = to_preview_image(&translucent, Some(&icc)).get_pixel(0, 0).0;
        assert_eq!(px[3], 200);
    }

    /// 壊れた ICC プロファイルでは色を変換しないこと
    #[test]
    fn invalid_profile_leaves_colors_unchanged() {
        let img = solid_rgba(2, 2, [200, 100, 50, 255]);
        let plain = to_preview_image(&img, None);
        let converted = to_preview_image(&img, Some(&[1, 2, 3]));
        assert_eq!(converted.as_raw(), plain.as_raw());
    }

    /// 切り詰めた・破損させた ICC プロファイルでも panic せず、画像の寸法を保つこと
    ///
    /// 正常なプロファイルを 1 バイトずつ切り詰めた全長と、1 バイトずつ反転した全位置を試す
    #[test]
    fn truncated_or_corrupted_profile_never_panics() {
        let icc = ColorProfile::new_display_p3().encode().unwrap();
        let img = solid_rgba(2, 2, [200, 100, 50, 255]);

        for len in 0..icc.len() {
            let ci = to_preview_image(&img, Some(&icc[..len]));
            assert_eq!(ci.dimensions(), (2, 2), "{len} バイトで切り詰め");
        }
        for at in 0..icc.len() {
            let mut broken = icc.clone();
            broken[at] ^= 0xFF;
            let ci = to_preview_image(&img, Some(&broken));
            assert_eq!(ci.dimensions(), (2, 2), "{at} バイト目を反転");
        }
    }

    /// 巨大なゼロ埋めのプロファイルでも色を変換せずに返ること
    #[test]
    fn oversized_zero_profile_leaves_colors_unchanged() {
        let img = solid_rgba(2, 2, [200, 100, 50, 255]);
        let plain = to_preview_image(&img, None);
        let converted = to_preview_image(&img, Some(&vec![0u8; 16 * 1024 * 1024]));
        assert_eq!(converted.as_raw(), plain.as_raw());
    }
}

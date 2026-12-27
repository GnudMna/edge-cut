//! トリミング情報に従った画像の切り出し

use image::{ColorType, DynamicImage, ImageBuffer, Pixel, Rgba, RgbaImage, imageops};

use super::types::TrimInfo;
use crate::color::{image_to_srgb, is_gray_profile};

// ======================================================================
// 切り出し
// ======================================================================
/// トリミング情報に従って画像を切り出す
///
/// 矩形が画像全体のときは切り出さずに複製を返す
/// 範囲外へ拡張する余白があれば、キャンバスを `info.fill` で塗って追加する
/// キャンバスは元画像と同じ色形式とし、塗り色を表せない場合はカラーや透過ありへ広げる
/// `info` が別の画像のものでも、`crop_imm` が画像範囲へクランプするためパニックしない
///
/// # Arguments
/// * `img`  - 切り出し元の画像 (`info` を求めた画像)
/// * `info` - [`super::detect_trim`] で求めたトリミング情報
///
/// # Returns
/// * `DynamicImage` - 切り出した画像
#[must_use]
pub fn apply_trim(img: &DynamicImage, info: &TrimInfo) -> DynamicImage {
    let (crop_w, crop_h) = (info.crop_w(), info.crop_h());
    let cropped = if info.offset_x == 0
        && info.offset_y == 0
        && crop_w == img.width()
        && crop_h == img.height()
    {
        img.clone()
    } else {
        img.crop_imm(info.offset_x, info.offset_y, crop_w, crop_h)
    };
    if info.is_extended() {
        extend_canvas(cropped, info)
    } else {
        cropped
    }
}

/// 切り出した画像を `info.fill` で塗ったキャンバスへ配置し、範囲外の余白を追加する
///
/// 16bit や浮動小数点の画像も精度を落とさないよう、チャンネル幅は元画像のまま保つ
/// 塗り色は RGBA8 から各色形式へ変換する (アルファのない形式では不透明として扱う)
fn extend_canvas(src: DynamicImage, info: &TrimInfo) -> DynamicImage {
    // 変換した場合は変換前の画像をここで解放し、キャンバスと同時に保持しない
    let src = widen_for_fill(src, info.fill);
    let fill = DynamicImage::ImageRgba8(RgbaImage::from_pixel(1, 1, Rgba(info.fill)));
    macro_rules! extend {
        ($variant:ident, $buf:expr, $convert:ident) => {
            DynamicImage::$variant(extend_buffer($buf, *fill.$convert().get_pixel(0, 0), info))
        };
    }
    match &src {
        DynamicImage::ImageLuma8(buf) => extend!(ImageLuma8, buf, to_luma8),
        DynamicImage::ImageLumaA8(buf) => extend!(ImageLumaA8, buf, to_luma_alpha8),
        DynamicImage::ImageRgb8(buf) => extend!(ImageRgb8, buf, to_rgb8),
        DynamicImage::ImageLuma16(buf) => extend!(ImageLuma16, buf, to_luma16),
        DynamicImage::ImageLumaA16(buf) => extend!(ImageLumaA16, buf, to_luma_alpha16),
        DynamicImage::ImageRgb16(buf) => extend!(ImageRgb16, buf, to_rgb16),
        DynamicImage::ImageRgba16(buf) => extend!(ImageRgba16, buf, to_rgba16),
        DynamicImage::ImageRgb32F(buf) => extend!(ImageRgb32F, buf, to_rgb32f),
        DynamicImage::ImageRgba32F(buf) => extend!(ImageRgba32F, buf, to_rgba32f),
        DynamicImage::ImageRgba8(buf) => extend!(ImageRgba8, buf, to_rgba8),
        other => extend!(ImageRgba8, &other.to_rgba8(), to_rgba8),
    }
}

/// 塗り色を表せるカラーモデルへ画像を変換する
fn widen_for_fill(img: DynamicImage, fill: [u8; 4]) -> DynamicImage {
    let target = widened_color(img.color(), fill);
    if target == img.color() {
        return img;
    }
    match target {
        ColorType::La8 => DynamicImage::ImageLumaA8(img.to_luma_alpha8()),
        ColorType::Rgb8 => DynamicImage::ImageRgb8(img.to_rgb8()),
        ColorType::Rgba8 => DynamicImage::ImageRgba8(img.to_rgba8()),
        ColorType::La16 => DynamicImage::ImageLumaA16(img.to_luma_alpha16()),
        ColorType::Rgb16 => DynamicImage::ImageRgb16(img.to_rgb16()),
        ColorType::Rgba16 => DynamicImage::ImageRgba16(img.to_rgba16()),
        ColorType::Rgb32F => DynamicImage::ImageRgb32F(img.to_rgb32f()),
        ColorType::Rgba32F => DynamicImage::ImageRgba32F(img.to_rgba32f()),
        _ => img,
    }
}

/// 余白を `fill` で塗るキャンバスの色形式を返す
///
/// グレースケール画像に有彩色を塗る場合はカラーに、透過の無い画像に半透明の色を塗る場合は透過ありにする
/// チャンネル幅は元の色形式のまま保つ
pub(crate) fn widened_color(source: ColorType, fill: [u8; 4]) -> ColorType {
    let color = source.has_color() || !is_gray_color(fill);
    let alpha = source.has_alpha() || fill[3] < u8::MAX;
    if color == source.has_color() && alpha == source.has_alpha() {
        return source;
    }
    // 浮動小数点のグレースケール形式は無いため、4 バイト幅はカラーだけになる
    match (
        source.bytes_per_pixel() / source.channel_count(),
        color,
        alpha,
    ) {
        (1, false, _) => ColorType::La8,
        (1, true, false) => ColorType::Rgb8,
        (1, true, true) => ColorType::Rgba8,
        (2, false, _) => ColorType::La16,
        (2, true, false) => ColorType::Rgb16,
        (2, true, true) => ColorType::Rgba16,
        (_, _, false) => ColorType::Rgb32F,
        (_, _, true) => ColorType::Rgba32F,
    }
}

/// 塗り色が無彩色 (R = G = B) か判定する
pub(crate) fn is_gray_color([r, g, b, _]: [u8; 4]) -> bool {
    r == g && g == b
}

/// `apply_trim` を行い、結果の画像に対応する ICC プロファイルとともに返す
///
/// GRAY のプロファイルを持つ画像へ有彩色の余白を足す場合、プロファイルのままでは余白が灰色になる
/// この場合は画素を sRGB へ変換してから余白を追加し、プロファイルを外す
///
/// # Arguments
/// * `img`         - 切り出し元の画像
/// * `info`        - トリミング情報
/// * `icc_profile` - 元画像の ICC プロファイル
///
/// # Returns
/// * `(DynamicImage, Option<&[u8]>)` - 切り出した画像と、保存やコピーに使うプロファイル
pub(crate) fn apply_trim_with_icc<'a>(
    img: &DynamicImage,
    info: &TrimInfo,
    icc_profile: Option<&'a [u8]>,
) -> (DynamicImage, Option<&'a [u8]>) {
    match icc_profile {
        Some(icc) if info.is_extended() && is_gray_profile(icc) && !is_gray_color(info.fill) => {
            (apply_trim(&image_to_srgb(img, icc), info), None)
        }
        _ => (apply_trim(img, info), icc_profile),
    }
}

/// `fill` で塗った出力サイズのバッファへ `src` を余白分ずらして配置する
fn extend_buffer<P: Pixel>(
    src: &ImageBuffer<P, Vec<P::Subpixel>>,
    fill: P,
    info: &TrimInfo,
) -> ImageBuffer<P, Vec<P::Subpixel>> {
    let mut canvas = ImageBuffer::from_pixel(info.trim_w, info.trim_h, fill);
    imageops::replace(
        &mut canvas,
        src,
        i64::from(info.extend_left),
        i64::from(info.extend_top),
    );
    canvas
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{bordered_rgba, solid_rgba};
    use crate::trim::{detect_trim, sample_pixel};

    /// `apply_trim` が矩形どおりの位置・サイズで切り出すこと
    #[test]
    fn apply_trim_crops_to_info() {
        let img = bordered_rgba(10, 10, 2, [255, 255, 255, 255], [255, 0, 0, 255]);
        let bounds = detect_trim(&img, 0, 1, None);
        let cropped = apply_trim(&img, &bounds.info);
        assert_eq!(cropped.width(), bounds.info.trim_w);
        assert_eq!(cropped.height(), bounds.info.trim_h);
        // padding 1px 分の背景が左上に残り、その内側から内容が始まる
        assert_eq!(sample_pixel(&cropped, 0, 0), Some([255, 255, 255, 255]));
        assert_eq!(sample_pixel(&cropped, 1, 1), Some([255, 0, 0, 255]));
    }

    /// 画像全体の矩形では内容を変えずに返すこと
    #[test]
    fn apply_trim_full_rect_returns_same_image() {
        let img = solid_rgba(6, 4, [10, 20, 30, 255]);
        let bounds = detect_trim(&img, 0, 0, None);
        assert_eq!(apply_trim(&img, &bounds.info), img);
    }

    /// 元の色形式で表せない塗り色でも、指定した色の余白を追加すること
    #[test]
    fn extended_margin_keeps_fill_color() {
        let gray = DynamicImage::ImageLuma8(image::GrayImage::from_pixel(4, 4, image::Luma([90])));
        let gray16 = DynamicImage::ImageLuma16(gray.to_luma16());
        let rgb = DynamicImage::ImageRgb8(gray.to_rgb8());

        for img in [&gray, &gray16, &rgb] {
            // 有彩色と透明の塗り色
            for fill in [[255, 0, 0, 255], [0, 0, 0, 0]] {
                let mut info = detect_trim(img, 0, 0, None).info;
                (info.extend_left, info.trim_w, info.fill) = (1, info.trim_w + 1, fill);
                let out = apply_trim(img, &info);
                assert_eq!(sample_pixel(&out, 0, 0), Some(fill), "{:?}", img.color());
                assert_eq!(sample_pixel(&out, 1, 0), Some([90, 90, 90, 255]));
            }
        }
    }

    /// GRAY プロファイルの画像へ有彩色の余白を足す場合は、sRGB へ変換してプロファイルを外すこと
    #[test]
    fn colored_margin_drops_gray_profile() {
        let icc = moxcms::ColorProfile::new_gray_with_gamma(1.0)
            .encode()
            .unwrap();
        let img = DynamicImage::ImageLuma8(image::GrayImage::from_pixel(4, 4, image::Luma([128])));
        let mut info = detect_trim(&img, 0, 0, None).info;
        (info.extend_left, info.trim_w, info.fill) = (1, info.trim_w + 1, [255, 0, 0, 255]);

        let (out, out_icc) = apply_trim_with_icc(&img, &info, Some(&icc));
        assert_eq!(out_icc, None);
        assert_eq!(sample_pixel(&out, 0, 0), Some(info.fill));
        assert_eq!(
            sample_pixel(&out, 1, 0),
            sample_pixel(&image_to_srgb(&img, &icc), 0, 0)
        );

        // 無彩色の余白ではプロファイルを保つ
        info.fill = [0, 0, 0, 255];
        assert_eq!(
            apply_trim_with_icc(&img, &info, Some(&icc)).1,
            Some(&icc[..])
        );
    }
}

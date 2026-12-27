use std::fs;
use std::path::Path;

use image::{ColorType, DynamicImage, ImageFormat, Luma, LumaA, Rgba, RgbaImage};

use super::*;
use crate::consts::{
    GIF_SPEED_DEFAULT, GIF_SPEED_MAX, GIF_SPEED_MIN, JPEG_QUALITY_DEFAULT, JPEG_QUALITY_MAX,
    JPEG_QUALITY_MIN, WEBP_QUALITY_DEFAULT, WEBP_QUALITY_MAX, WEBP_QUALITY_MIN,
};
use crate::dpi::Dpi;
use crate::image_load::open_image_with_icc;

/// 左半分が完全透明、右半分が不透明な赤の RGBA 画像
fn half_transparent_image() -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_fn(8, 8, |x, _| {
        if x < 4 {
            Rgba([0, 0, 0, 0])
        } else {
            Rgba([255, 0, 0, 255])
        }
    }))
}

/// 指定した色空間をヘッダに持つ ICC プロファイル風のバイト列
///
/// 埋め込み・取り出しの検証用で、プロファイルとしての妥当性は問わない
fn fake_icc(color_space: [u8; 4]) -> Vec<u8> {
    let mut icc = vec![0u8; 132];
    icc[0..4].copy_from_slice(&132u32.to_be_bytes());
    icc[16..20].copy_from_slice(&color_space);
    icc[36..40].copy_from_slice(b"acsp");
    icc
}

// ======================================================================
// JPEG 変換

/// 透過を含む画像を JPEG で保存でき、透明部分が白になること
#[test]
fn save_image_flattens_alpha_for_jpeg() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("out.jpg");
    save_image(&half_transparent_image(), None, None, &path).expect("JPEG 保存");

    // 透明だった左側は白、不透明だった右側は赤として再読み込みされる
    let reloaded = image::open(&path).expect("再読み込み").to_rgb8();
    let left = reloaded.get_pixel(1, 4).0;
    let right = reloaded.get_pixel(6, 4).0;
    assert!(left.iter().all(|&c| c > 240), "left = {left:?}");
    assert!(
        right[0] > 200 && right[1] < 60 && right[2] < 60,
        "right = {right:?}"
    );
}

/// JPEG 品質が出力サイズに反映され、範囲外の値は丸められること
#[test]
fn save_image_with_applies_jpeg_quality() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // ノイズを含む画像で品質差をファイルサイズに出す
    let noisy = RgbaImage::from_fn(64, 64, |x, y| {
        Rgba([
            u8::try_from((x * 37 + y * 11) % 256).unwrap(),
            u8::try_from((x * 5 + y * 53) % 256).unwrap(),
            u8::try_from((x * y) % 256).unwrap(),
            255,
        ])
    });
    let img = DynamicImage::ImageRgba8(noisy);
    let size_at = |quality: u8| {
        let path = dir.join(format!("q{quality}.jpg"));
        save_image_with(
            &img,
            None,
            None,
            &path,
            SaveOptions {
                jpeg_quality: quality,
                ..SaveOptions::default()
            },
        )
        .expect("JPEG 保存");
        fs::metadata(&path).expect("metadata").len()
    };

    // 品質が高いほどサイズが大きい
    assert!(size_at(20) < size_at(95));
    // 範囲外の値は有効範囲の端と同じ結果になる
    assert_eq!(size_at(0), size_at(JPEG_QUALITY_MIN));
    assert_eq!(size_at(200), size_at(JPEG_QUALITY_MAX));
}

/// WebP 品質が出力サイズに反映され、最大値だけがロスレスになり、範囲外の値は丸められること
#[test]
fn save_image_with_applies_webp_quality() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // ノイズを含む画像で品質差をファイルサイズに出す
    let noisy = RgbaImage::from_fn(64, 64, |x, y| {
        Rgba([
            u8::try_from((x * 37 + y * 11) % 256).unwrap(),
            u8::try_from((x * 5 + y * 53) % 256).unwrap(),
            u8::try_from((x * y) % 256).unwrap(),
            255,
        ])
    });
    let img = DynamicImage::ImageRgba8(noisy.clone());
    let save_at = |quality: u8| {
        let path = dir.join(format!("q{quality}.webp"));
        save_image_with(
            &img,
            None,
            None,
            &path,
            SaveOptions {
                webp_quality: quality,
                ..SaveOptions::default()
            },
        )
        .expect("WebP 保存");
        path
    };
    let size_at = |quality: u8| fs::metadata(save_at(quality)).expect("metadata").len();

    // 品質が高いほどサイズが大きい
    assert!(size_at(20) < size_at(90));
    assert!(size_at(90) < size_at(WEBP_QUALITY_MAX));
    // 範囲外の値は有効範囲の端と同じ結果になる
    assert_eq!(size_at(0), size_at(WEBP_QUALITY_MIN));
    assert_eq!(size_at(200), size_at(WEBP_QUALITY_MAX));

    // 最大値は画素が完全に一致するロスレス、それ未満は一致しない
    let lossless = image::open(save_at(WEBP_QUALITY_MAX)).expect("再読み込み");
    assert_eq!(lossless.to_rgba8(), noisy);
    let lossy = image::open(save_at(90)).expect("再読み込み");
    assert_ne!(lossy.to_rgba8(), noisy);
}

/// PNG の圧縮レベルが出力サイズに反映され、どのレベルでも画素が変わらないこと
#[test]
fn save_image_with_applies_png_compression() {
    let dir = tempfile::tempdir().unwrap();
    let img = DynamicImage::ImageRgb8(image::RgbImage::from_fn(256, 256, |x, y| {
        let v = u8::try_from((x * x + y * 3) % 256).unwrap();
        image::Rgb([v, v.wrapping_mul(7), v / 3])
    }));
    let save = |png_compression| {
        let path = dir.path().join(format!("{png_compression:?}.png"));
        let options = SaveOptions {
            png_compression,
            ..SaveOptions::default()
        };
        save_image_with(&img, None, None, &path, options).unwrap();
        assert_eq!(image::open(&path).unwrap().to_rgb8(), img.to_rgb8());
        std::fs::metadata(&path).unwrap().len()
    };

    let fast = save(PngCompression::Fast);
    assert!(save(PngCompression::Balanced) < fast);
    assert!(save(PngCompression::High) < fast);
}

/// GIF の速度が出力に反映され、範囲外の値は丸められること
#[test]
fn save_image_with_applies_gif_speed() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // 256 色を超える画像にして減色を起こす
    let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(64, 64, |x, y| {
        Rgba([
            u8::try_from(x * 4).unwrap(),
            u8::try_from(y * 4).unwrap(),
            u8::try_from((x * y) % 256).unwrap(),
            255,
        ])
    }));
    let bytes_at = |speed: u8| {
        let path = dir.join(format!("s{speed}.gif"));
        save_image_with(
            &img,
            None,
            None,
            &path,
            SaveOptions {
                gif_speed: speed,
                ..SaveOptions::default()
            },
        )
        .expect("GIF 保存");
        fs::read(path).expect("再読み込み")
    };

    // 速度で減色結果が変わる
    assert_ne!(bytes_at(GIF_SPEED_MIN), bytes_at(GIF_SPEED_MAX));
    // 範囲外の値は有効範囲の端と同じ結果になる
    assert_eq!(bytes_at(0), bytes_at(GIF_SPEED_MIN));
    assert_eq!(bytes_at(200), bytes_at(GIF_SPEED_MAX));
}

/// 既定のオプションが各品質の既定値で、`save_image` と同じ出力になること
#[test]
fn save_options_default_matches_save_image() {
    assert_eq!(SaveOptions::default().jpeg_quality, JPEG_QUALITY_DEFAULT);
    assert_eq!(SaveOptions::default().webp_quality, WEBP_QUALITY_DEFAULT);
    assert_eq!(SaveOptions::default().gif_speed, GIF_SPEED_DEFAULT);

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (a, b) = (dir.join("a.jpg"), dir.join("b.jpg"));
    save_image(&half_transparent_image(), None, None, &a).expect("save_image");
    save_image_with(
        &half_transparent_image(),
        None,
        None,
        &b,
        SaveOptions::default(),
    )
    .expect("save_image_with");
    assert_eq!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
}

/// 16bit 画像も JPEG で保存できること
#[test]
fn save_image_converts_16bit_for_jpeg() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("out.jpeg");
    let img = DynamicImage::ImageRgba16(image::ImageBuffer::from_pixel(
        4,
        4,
        Rgba([65535u16, 0, 0, 65535]),
    ));
    save_image(&img, None, None, &path).expect("16bit 画像の JPEG 保存");
    assert!(path.is_file());
}

/// `.jfif` には JPEG として保存し、元の形式の維持でも拡張子を引き継ぐこと
#[test]
fn save_image_writes_jpeg_to_jfif() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let img = half_transparent_image();
    let source = dir.join("photo.jfif");
    save_image(&img, None, None, &source).expect("JFIF 保存");

    // 中身は JPEG
    let bytes = fs::read(&source).expect("read");
    assert_eq!(
        image::guess_format(&bytes).expect("推定"),
        ImageFormat::Jpeg
    );
    // 元の形式で出力すると拡張子は `.jfif` のまま
    let (saved, _) = save_trimmed_output(&img, None, None, &source, dir, OutputFormat::Original)
        .expect("元の形式で保存");
    assert_eq!(saved, dir.join("photo_trimmed.jfif"));
}

/// 全出力形式で各カラータイプの画像を保存・再読み込みできること
#[test]
fn save_image_supports_all_formats_and_color_types() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let rgba = half_transparent_image();
    let images = [
        DynamicImage::ImageLuma8(rgba.to_luma8()),
        DynamicImage::ImageLumaA8(rgba.to_luma_alpha8()),
        DynamicImage::ImageRgb8(rgba.to_rgb8()),
        rgba.clone(),
        DynamicImage::ImageLuma16(rgba.to_luma16()),
        DynamicImage::ImageLumaA16(rgba.to_luma_alpha16()),
        DynamicImage::ImageRgb16(rgba.to_rgb16()),
        DynamicImage::ImageRgba16(rgba.to_rgba16()),
        DynamicImage::ImageRgb32F(rgba.to_rgb32f()),
        DynamicImage::ImageRgba32F(rgba.to_rgba32f()),
    ];
    for format in OutputFormat::ALL {
        if format == OutputFormat::Original {
            continue;
        }
        for img in &images {
            let path = dir.join(format!(
                "{:?}_{:?}.{}",
                format,
                img.color(),
                format.output_extension(Path::new(""))
            ));
            save_image(img, None, None, &path)
                .unwrap_or_else(|e| panic!("{format:?} / {:?}: {e}", img.color()));
            let reloaded = image::open(&path).expect("再読み込み");
            assert_eq!((reloaded.width(), reloaded.height()), (8, 8));
        }
    }
}

/// 拡張子から形式を判定できない場合はエラーとなり、既存ファイルを壊さないこと
#[test]
fn save_image_unknown_extension_keeps_existing_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("out.xyz");
    fs::write(&path, b"keep").expect("placeholder");

    let result = save_image(&half_transparent_image(), None, None, &path);
    assert!(matches!(result, Err(SaveError::Encode(_))));
    assert_eq!(fs::read(&path).expect("read"), b"keep");
}

/// ロッシー WebP の寸法超過は対処の案内を含むエラーになること
#[test]
fn save_image_lossy_webp_too_large_keeps_guidance() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("wide.webp");
    let img = DynamicImage::ImageRgb8(image::RgbImage::new(16_384, 1));

    let error = save_image(&img, None, None, &path).expect_err("寸法超過");
    assert_eq!(
        error.to_string(),
        "保存エラー: ロッシー WebP は幅・高さとも 16383 px までのため保存できません \
         (現在 16384 x 1 px)。ロスレス (品質最大) か別の形式を選んでください"
    );
    assert!(!path.exists());
}

/// 既存ファイルを新しい内容で上書きし、一時ファイルを残さないこと
#[test]
fn save_image_overwrites_without_leaving_temp_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("out.png");
    fs::write(&path, b"old").expect("placeholder");

    save_image(&half_transparent_image(), None, None, &path).expect("上書き保存");
    assert!(image::open(&path).is_ok());
    // ディレクトリには保存先のファイルだけが残る
    assert_eq!(fs::read_dir(dir).expect("read_dir").count(), 1);
}

/// 置き換えに失敗した場合はエラーとなり、一時ファイルを残さないこと
#[test]
fn save_image_replace_failure_cleans_up_temp_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // 保存先がディレクトリのため rename が失敗する
    let path = dir.join("out.png");
    fs::create_dir(&path).expect("blocking dir");

    let result = save_image(&half_transparent_image(), None, None, &path);
    assert!(matches!(result, Err(SaveError::Io(_))));
    assert!(path.is_dir());
    assert_eq!(fs::read_dir(dir).expect("read_dir").count(), 1);
}

// ======================================================================
// ICC プロファイル
// ======================================================================
/// ICC 対応形式で保存すると元のプロファイルがそのまま埋め込まれること
#[test]
fn save_image_embeds_icc_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let icc = fake_icc(*b"RGB ");
    let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(2, 2, Rgba([255, 0, 0, 255])));
    for ext in ["png", "jpg", "tif", "webp"] {
        let path = dir.join(format!("out.{ext}"));
        save_image(&img, Some(&icc), None, &path).expect("保存");

        // 再読み込みで同じバイト列が取り出せる
        let loaded = open_image_with_icc(&path).expect("再読み込み");
        assert_eq!(loaded.icc_profile.as_deref(), Some(icc.as_slice()), "{ext}");
    }
}

/// ICC プロファイル未指定なら埋め込まないこと
#[test]
fn save_image_without_icc_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("out.png");
    save_image(&half_transparent_image(), None, None, &path).expect("保存");
    assert!(
        open_image_with_icc(&path)
            .expect("再読み込み")
            .icc_profile
            .is_none()
    );
}

/// CMYK プロファイルは RGB 画像に埋め込まないこと
#[test]
fn save_image_skips_mismatched_icc_color_space() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("out.jpg");
    save_image(
        &half_transparent_image(),
        Some(&fake_icc(*b"CMYK")),
        None,
        &path,
    )
    .expect("保存");
    assert!(
        open_image_with_icc(&path)
            .expect("再読み込み")
            .icc_profile
            .is_none()
    );
}

/// グレー + アルファ画像を TIFF で保存すると RGBA になり、GRAY プロファイルは埋め込まれないこと
///
/// TIFF エンコーダが GRAY + アルファを書けないための仕様
#[test]
fn save_image_skips_gray_icc_for_gray_alpha_tiff() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("out.tif");
    let img = DynamicImage::ImageLumaA8(image::ImageBuffer::from_pixel(2, 2, LumaA([10, 128])));
    save_image(&img, Some(&fake_icc(*b"GRAY")), None, &path).expect("保存");
    let loaded = open_image_with_icc(&path).expect("再読み込み");
    assert_eq!(loaded.image.color(), ColorType::Rgba8);
    assert!(loaded.icc_profile.is_none());
}

/// グレースケールのプロファイルは、JPEG 化で RGB になった画像には埋め込まないこと
#[test]
fn save_image_skips_gray_icc_after_rgb_conversion() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("out.jpg");
    save_image(
        &half_transparent_image(),
        Some(&fake_icc(*b"GRAY")),
        None,
        &path,
    )
    .expect("保存");
    assert!(
        open_image_with_icc(&path)
            .expect("再読み込み")
            .icc_profile
            .is_none()
    );
}

/// グレースケール画像は JPEG でもグレースケールのまま保存し、GRAY プロファイルを引き継ぐこと
#[test]
fn save_image_keeps_gray_icc_for_grayscale_jpeg() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let icc = fake_icc(*b"GRAY");
    let images = [
        DynamicImage::ImageLuma8(image::ImageBuffer::from_pixel(4, 4, Luma([128]))),
        DynamicImage::ImageLumaA8(image::ImageBuffer::from_pixel(4, 4, LumaA([128, 255]))),
        DynamicImage::ImageLuma16(image::ImageBuffer::from_pixel(4, 4, Luma([32896]))),
        DynamicImage::ImageLumaA16(image::ImageBuffer::from_pixel(4, 4, LumaA([32896, 65535]))),
    ];
    for img in &images {
        let path = dir.join(format!("{:?}.jpg", img.color()));
        save_image(img, Some(&icc), None, &path).expect("JPEG 保存");

        // 8bit グレースケールとして保存され、プロファイルも埋め込まれる
        let loaded = open_image_with_icc(&path).expect("再読み込み");
        assert_eq!(loaded.image.color(), ColorType::L8, "{:?}", img.color());
        assert_eq!(
            loaded.icc_profile.as_deref(),
            Some(icc.as_slice()),
            "{:?}",
            img.color()
        );
    }
}

/// グレースケールの透過画像を JPEG で保存すると、透明部分が背景色に合成されること
#[test]
fn save_image_flattens_gray_alpha_for_jpeg() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("out.jpg");
    // 左半分は透明な黒、右半分は不透明な黒
    let img = DynamicImage::ImageLumaA8(image::ImageBuffer::from_fn(8, 8, |x, _| {
        LumaA([0, if x < 4 { 0 } else { 255 }])
    }));
    save_image(&img, None, None, &path).expect("JPEG 保存");

    let reloaded = image::open(&path).expect("再読み込み").to_luma8();
    let left = reloaded.get_pixel(1, 4).0[0];
    let right = reloaded.get_pixel(6, 4).0[0];
    assert!(left > 240, "left = {left}");
    assert!(right < 15, "right = {right}");
}

/// BMP / GIF は ICC プロファイルに従って画素を sRGB へ変換して保存すること
///
/// プロファイルを埋め込める PNG の画素は変換しない
#[test]
fn save_image_converts_pixels_to_srgb_for_bmp_and_gif() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let icc = moxcms::ColorProfile::new_display_p3()
        .encode()
        .expect("プロファイル");
    let source = [200, 100, 50, 255];
    let img = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(8, 8, image::Rgba(source)));
    let mut expected = img.to_rgba8();
    assert!(crate::color::convert_to_srgb(&mut expected, &icc));
    let expected = expected.get_pixel(0, 0).0;
    assert_ne!(expected, source);

    for (name, pixel) in [
        ("out.bmp", expected),
        ("out.gif", expected),
        ("out.png", source),
    ] {
        let path = dir.path().join(name);
        save_image(&img, Some(&icc), None, &path).expect("保存");
        let loaded = open_image_with_icc(&path).expect("再読み込み");
        assert_eq!(loaded.image.to_rgba8().get_pixel(0, 0).0, pixel, "{name}");
    }
}

/// グレースケール画像は sRGB へ変換しても 8bit グレーの BMP で保存すること
#[test]
fn save_image_keeps_gray_bmp_after_srgb_conversion() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let icc = moxcms::ColorProfile::new_gray_with_gamma(1.0)
        .encode()
        .expect("プロファイル");
    let img = DynamicImage::ImageLuma8(image::GrayImage::from_pixel(8, 8, image::Luma([128])));

    let path = dir.path().join("out.bmp");
    save_image(&img, Some(&icc), None, &path).expect("保存");

    // ビット深度は BMP ヘッダで確認する
    let bytes = std::fs::read(&path).expect("読み込み");
    assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]), 8);
    // リニア 0.5 は sRGB で約 188 になる
    let loaded = open_image_with_icc(&path).expect("再読み込み");
    let value = loaded.image.to_luma8().get_pixel(0, 0).0[0];
    assert!(value > 128 + 40, "value = {value}");
}

/// グレースケール画像の RGB プロファイルでは BMP / GIF の画素を変換しないこと
#[test]
fn save_image_keeps_pixels_for_rgb_icc_on_grayscale_in_bmp_and_gif() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let rgb_icc = moxcms::ColorProfile::new_display_p3()
        .encode()
        .expect("プロファイル");
    let gray = DynamicImage::ImageLuma8(image::GrayImage::from_pixel(8, 8, image::Luma([128])));

    for name in ["out.bmp", "out.gif"] {
        let path = dir.path().join(name);
        save_image(&gray, Some(&rgb_icc), None, &path).expect("保存");
        let loaded = open_image_with_icc(&path).expect("再読み込み");
        assert_eq!(loaded.image.to_rgba8(), gray.to_rgba8(), "{name}");
    }
}

/// GRAY プロファイルを持つカラー画像は、保存し直しても sRGB へ変換した色になること
///
/// ロスレス WebP のグレースケール画像は、読み込むと GRAY プロファイルを持つカラー画像になる
#[test]
fn save_image_converts_gray_icc_on_color_image() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let icc = moxcms::ColorProfile::new_gray_with_gamma(1.0)
        .encode()
        .expect("プロファイル");
    let img = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 8, image::Rgb([128; 3])));

    for name in ["out.png", "out.bmp", "out.jpg", "out.tif", "out.webp"] {
        let path = dir.path().join(name);
        save_image(&img, Some(&icc), None, &path).expect("保存");
        let loaded = open_image_with_icc(&path).expect("再読み込み");
        assert_eq!(loaded.icc_profile, None, "{name}");
        // リニア 0.5 は sRGB で約 188 になる
        let value = loaded.image.to_rgb8().get_pixel(0, 0).0[0];
        assert!(value > 128 + 40, "{name}: value = {value}");
    }
}

/// ICC 非対応形式ではプロファイルを破棄して保存に成功すること
#[test]
fn save_image_ignores_icc_for_unsupported_format() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("out.bmp");
    save_image(
        &half_transparent_image(),
        Some(&fake_icc(*b"RGB ")),
        None,
        &path,
    )
    .expect("保存");
    assert!(path.is_file());
}
// ======================================================================
// 連番保存
// ======================================================================
/// 同名ファイルが無いときは指定名のまま保存すること
#[test]
fn save_unique_uses_base_name_when_not_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (path, renamed) =
        save_image_unique(&half_transparent_image(), None, None, dir, "photo", "png")
            .expect("保存");
    assert_eq!(path, dir.join("photo.png"));
    assert!(!renamed);
    assert!(path.is_file());
}

/// 既存ファイルを上書きせず連番サフィックスで回避すること
#[test]
fn save_unique_appends_suffix_without_overwriting() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let existing = dir.join("photo.png");
    fs::write(&existing, b"x").expect("placeholder");

    let (path, renamed) =
        save_image_unique(&half_transparent_image(), None, None, dir, "photo", "png")
            .expect("保存");
    assert_eq!(path, dir.join("photo_2.png"));
    assert!(renamed);
    // 既存ファイルの内容は変わらない
    assert_eq!(fs::read(&existing).expect("read"), b"x");
}

/// 上書き設定が有効なときは連番を付けず既存ファイルを置き換えること
#[test]
fn save_unique_overwrites_when_enabled() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let existing = dir.join("photo.png");
    fs::write(&existing, b"x").expect("placeholder");

    let options = SaveOptions {
        overwrite: true,
        ..SaveOptions::default()
    };
    let (path, renamed) = save_image_unique_with(
        &half_transparent_image(),
        None,
        None,
        dir,
        "photo",
        "png",
        options,
    )
    .expect("保存");
    assert_eq!(path, existing);
    assert!(!renamed);
    // 中身が画像に置き換わり、連番ファイルや一時ファイルは増えない
    assert_ne!(fs::read(&existing).expect("read"), b"x");
    assert_eq!(fs::read_dir(dir).expect("read_dir").count(), 1);
}

/// 連番で回避した場合も一時ファイルを残さないこと
#[test]
fn save_unique_leaves_no_temp_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let img = half_transparent_image();
    save_image_unique(&img, None, None, dir, "photo", "png").expect("1 回目");
    save_image_unique(&img, None, None, dir, "photo", "png").expect("2 回目");

    let mut names: Vec<_> = fs::read_dir(dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["photo.png", "photo_2.png"]);
}
/// トリミング結果が `{名前}_trimmed.{拡張子}` で保存され、2 回目は連番になること
#[test]
fn save_trimmed_output_names_and_suffixes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let img = half_transparent_image();
    let src = Path::new("in/photo.JPG");

    let (first, renamed_first) =
        save_trimmed_output(&img, None, None, src, dir, OutputFormat::Original).expect("1 回目");
    assert_eq!(first, dir.join("photo_trimmed.jpg"));
    assert!(!renamed_first);

    let (second, renamed_second) =
        save_trimmed_output(&img, None, None, src, dir, OutputFormat::Original).expect("2 回目");
    assert_eq!(second, dir.join("photo_trimmed_2.jpg"));
    assert!(renamed_second);

    // 形式を指定すると元の拡張子に関係なくその形式で保存する
    let (webp, _) =
        save_trimmed_output(&img, None, None, src, dir, OutputFormat::Webp).expect("WebP 保存");
    assert_eq!(webp, dir.join("photo_trimmed.webp"));
    assert_eq!(
        ImageFormat::from_path(&webp).expect("形式"),
        image::guess_format(&fs::read(&webp).expect("read")).expect("推定")
    );
}

// ======================================================================
// 解像度 (DPI)
// ======================================================================
/// PNG / JPEG / TIFF で保存すると解像度が書き込まれ、再読み込みで同じ値を得られること
#[test]
fn save_image_embeds_dpi() {
    let tmp = tempfile::tempdir().unwrap();
    let dpi = Dpi::new(300.0, 600.0).unwrap();
    let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(16, 16, Rgba([255, 0, 0, 255])));
    for ext in ["png", "jpg", "tif"] {
        let path = tmp.path().join(format!("out.{ext}"));
        save_image(&img, None, Some(dpi), &path).expect("保存");
        let loaded = open_image_with_icc(&path).expect("再読み込み");
        assert_eq!(loaded.dpi, Some(dpi), "{ext}");
    }
}

/// 解像度と ICC プロファイルを同時に指定しても両方が残ること
#[test]
fn save_image_keeps_dpi_with_icc_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let dpi = Dpi::new(300.0, 300.0).unwrap();
    let icc = fake_icc(*b"RGB ");
    let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(64, 64, Rgba([255, 0, 0, 255])));
    for ext in ["png", "jpg", "tif"] {
        let path = tmp.path().join(format!("out.{ext}"));
        save_image(&img, Some(&icc), Some(dpi), &path).expect("保存");
        let loaded = open_image_with_icc(&path).expect("再読み込み");
        assert_eq!(loaded.dpi, Some(dpi), "{ext}");
        assert_eq!(loaded.icc_profile.as_deref(), Some(icc.as_slice()), "{ext}");
    }
}

/// 解像度未指定なら書き込まず、記録のない形式でもエラーにならないこと
#[test]
fn save_image_without_dpi_or_unsupported_format() {
    let tmp = tempfile::tempdir().unwrap();
    let dpi = Dpi::new(300.0, 300.0).unwrap();
    let img = half_transparent_image();

    let png = tmp.path().join("plain.png");
    save_image(&img, None, None, &png).expect("保存");
    assert_eq!(open_image_with_icc(&png).unwrap().dpi, None);

    // WebP / BMP / GIF には書き込まない
    for ext in ["webp", "bmp", "gif"] {
        let path = tmp.path().join(format!("out.{ext}"));
        save_image(&img, None, Some(dpi), &path).expect("保存");
        assert_eq!(open_image_with_icc(&path).unwrap().dpi, None, "{ext}");
    }
}

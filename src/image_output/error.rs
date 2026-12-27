//! 画像保存時のエラー型

use std::error::Error;
use std::fmt;
use std::io;

use image::ImageError;

use super::webp_lossy::WEBP_LOSSY_MAX_DIMENSION;
use crate::image_load::image_error_message;

// ======================================================================
// エラー型
// ======================================================================
/// 画像保存時のエラー
#[derive(Debug)]
pub enum SaveError {
    /// 形式の判定またはエンコードのエラー
    Encode(ImageError),
    /// ファイルの作成・書き込みエラー
    Io(io::Error),
    /// ロッシー WebP の寸法上限を超える画像。保存せずに失敗する
    WebpLossyTooLarge {
        /// 画像の幅 (px)
        width: u32,
        /// 画像の高さ (px)
        height: u32,
    },
}

impl SaveError {
    /// 「保存エラー」の接頭辞を除いた、利用者向けの原因の説明
    ///
    /// 呼び出し側が独自の接頭辞を付ける場合に使う
    pub(crate) fn cause_message(&self) -> String {
        match self {
            Self::Encode(e) => image_error_message(e),
            Self::Io(e) => e.to_string(),
            Self::WebpLossyTooLarge { width, height } => format!(
                "ロッシー WebP は幅・高さとも {WEBP_LOSSY_MAX_DIMENSION} px までのため保存できません \
                 (現在 {width} x {height} px)。ロスレス (品質最大) か別の形式を選んでください"
            ),
        }
    }
}

impl From<ImageError> for SaveError {
    fn from(value: ImageError) -> Self {
        Self::Encode(value)
    }
}

impl From<io::Error> for SaveError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "保存エラー: {}", self.cause_message())
    }
}

impl Error for SaveError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Encode(e) => Some(e),
            Self::Io(e) => Some(e),
            Self::WebpLossyTooLarge { .. } => None,
        }
    }
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    /// `SaveError` が元の `ImageError` を `source()` で返すこと
    #[test]
    fn save_error_source_returns_encode_inner() {
        use std::error::Error;

        use image::ImageError;
        use image::error::{ParameterError, ParameterErrorKind};

        let inner = ImageError::Parameter(ParameterError::from_kind(
            ParameterErrorKind::DimensionMismatch,
        ));
        let err = super::SaveError::Encode(inner);
        assert!(Error::source(&err).is_some());
    }
}

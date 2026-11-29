//! 自動保存先の既定パスの決定
//!
//! Windows のピクチャフォルダ (`FOLDERID_Pictures`) を優先し、取得できない場合は
//! `%USERPROFILE%\Pictures` → 実行ファイル隣の `output` の順に代替する。

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use known_folders::{KnownFolder, get_known_folder_path};

/// ピクチャフォルダ配下の作成先フォルダ名
const SAVE_DIR_NAME: &str = "EdgeCut";

/// ピクチャフォルダを決められないときの作成先フォルダ名
const FALLBACK_DIR_NAME: &str = "output";

// ======================================================================
// 既定パスの決定
// ======================================================================
/// 自動保存先の既定パスを決定する
///
/// # Returns
/// * `PathBuf` - `<ピクチャフォルダ>/EdgeCut`。ピクチャフォルダも `%USERPROFILE%\Pictures` も
///   決められない場合は実行ファイル隣の `output`
pub(super) fn default_auto_save_dir() -> PathBuf {
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    resolve_save_dir(pictures_dir(), exe_dir)
}

/// 見つかったフォルダから自動保存先を決める
///
/// # Arguments
/// * `pictures` - ピクチャフォルダ (決められなければ `None`)
/// * `exe_dir` - 実行ファイルのあるフォルダ (決められなければ `None`)
///
/// # Returns
/// * `PathBuf` - `<ピクチャフォルダ>/EdgeCut`、無ければ `<実行ファイルのフォルダ>/output`、
///   どちらも無ければ相対パスの `output`
fn resolve_save_dir(pictures: Option<PathBuf>, exe_dir: Option<PathBuf>) -> PathBuf {
    pictures
        .map(|p| p.join(SAVE_DIR_NAME))
        .or_else(|| exe_dir.map(|p| p.join(FALLBACK_DIR_NAME)))
        .unwrap_or_else(|| PathBuf::from(FALLBACK_DIR_NAME))
}

/// ピクチャフォルダを返す
///
/// `OneDrive` へのリダイレクトやユーザーによる移動を反映するため、環境変数ではなく既知のフォルダを優先し、
/// 取得できない場合はユーザープロファイル直下の `Pictures` とする
fn pictures_dir() -> Option<PathBuf> {
    get_known_folder_path(KnownFolder::Pictures)
        .or_else(|| home_pictures_dir(env::var_os("USERPROFILE")))
}

/// ユーザープロファイル直下の `Pictures` を返す
///
/// # Arguments
/// * `profile` - `%USERPROFILE%` の値 (未設定なら `None`)
fn home_pictures_dir(profile: Option<OsString>) -> Option<PathBuf> {
    profile.map(|h| PathBuf::from(h).join("Pictures"))
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use super::*;

    /// 既定の保存先が `EdgeCut` フォルダを指すこと
    #[test]
    fn default_dir_ends_with_app_folder_or_output() {
        let dir = default_auto_save_dir();
        assert!(dir.ends_with(SAVE_DIR_NAME) || dir.ends_with(FALLBACK_DIR_NAME));
    }

    /// ピクチャフォルダがあるときは配下の `EdgeCut` を返すこと
    #[test]
    fn pictures_dir_takes_priority() {
        let dir = resolve_save_dir(
            Some(PathBuf::from("C:/Users/u/Pictures")),
            Some(PathBuf::from("C:/app")),
        );
        assert_eq!(dir, PathBuf::from("C:/Users/u/Pictures").join("EdgeCut"));
    }

    /// ピクチャフォルダが無いときは実行ファイル隣の `output` を返すこと
    #[test]
    fn falls_back_to_exe_dir_output() {
        let dir = resolve_save_dir(None, Some(PathBuf::from("C:/app")));
        assert_eq!(dir, PathBuf::from("C:/app").join("output"));
    }

    /// どのフォルダも決められないときは相対パスの `output` を返すこと
    #[test]
    fn falls_back_to_relative_output() {
        assert_eq!(resolve_save_dir(None, None), PathBuf::from("output"));
    }

    /// `%USERPROFILE%` 直下の `Pictures` を返し、未設定なら `None` を返すこと
    #[test]
    fn home_pictures_is_under_profile() {
        assert_eq!(
            home_pictures_dir(Some(OsString::from("C:/Users/u"))),
            Some(PathBuf::from("C:/Users/u").join("Pictures"))
        );
        assert_eq!(home_pictures_dir(None), None);
    }
}

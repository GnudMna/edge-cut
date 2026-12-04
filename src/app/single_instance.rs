//! 多重起動の防止
//!
//! 利用者ごとに 1 つの排他ロックファイルを開いたままにして、同時に動く本体を 1 つに限る。
//! 設定の保存・更新プログラムによる終了依頼・更新用の作業フォルダの掃除は、いずれも
//! 本体が 1 つであることを前提にしている。ロックはプロセスの終了 (異常終了を含む) で OS が解放する

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::PathBuf;

/// ロックファイル名 (`%TEMP%` に置く)
const LOCK_FILE_NAME: &str = "EdgeCut.instance.lock";

/// 本体のウィンドウクラス名
///
/// タイトルだけでは同名の別ウィンドウ (`EdgeCut` フォルダを開いたエクスプローラーなど) と
/// 区別できないため、本体のウィンドウに固有の名前を付けて探す
pub(super) const WINDOW_CLASS_NAME: &str = "EdgeCut.MainWindow";

/// 起動中の本体が持つロック (破棄すると解放する)
#[derive(Debug)]
pub(super) struct InstanceGuard {
    /// 排他ロックを保持するファイル (閉じるとロックも解ける)
    _file: File,
}

/// ロックファイルのパスを返す
///
/// # Returns
/// * `PathBuf` - `%TEMP%` 直下のロックファイル
fn lock_path() -> PathBuf {
    std::env::temp_dir().join(LOCK_FILE_NAME)
}

/// 本体の起動権を取得する
///
/// # Returns
/// * `io::Result<Option<InstanceGuard>>` - 取得できたら `Some`、別のウィンドウが起動中なら `None`
///
/// # Errors
/// ロックファイルを開けない場合、またはロックの取得で想定外のエラーになった場合
pub(super) fn acquire() -> io::Result<Option<InstanceGuard>> {
    acquire_at(&lock_path())
}

/// 指定したロックファイルで起動権を取得する
///
/// # Arguments
/// * `path` - ロックファイルのパス
///
/// # Returns
/// * `io::Result<Option<InstanceGuard>>` - 取得できたら `Some`、既に誰かが持っていれば `None`
///
/// # Errors
/// ファイルを開けない場合、またはロックの取得で想定外のエラーになった場合
fn acquire_at(path: &std::path::Path) -> io::Result<Option<InstanceGuard>> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(InstanceGuard { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(err)) => Err(err),
    }
}

// ======================================================================
// 起動済みのウィンドウを前面に出す
// ======================================================================
/// 起動済みの本体のウィンドウを探して前面に出す (最小化していれば元に戻す)
///
/// # Returns
/// * `bool` - ウィンドウが見つかって前面に出せたら `true` (起動直後でまだ作られていないなどは `false`)
pub(super) fn activate_existing_window() -> bool {
    win32::activate_window(WINDOW_CLASS_NAME, crate::consts::APP_NAME)
}

/// ウィンドウの前面化に使う Win32 API
///
/// 追加の依存を増やさないよう `user32` の関数を直接宣言する。`unsafe` はこのモジュールに限る
#[expect(
    unsafe_code,
    reason = "他プロセスのウィンドウを前面に出すには Win32 API (user32) の直接呼び出しが必要で、安全なラッパーが無い"
)]
mod win32 {
    use std::os::windows::ffi::OsStrExt;

    /// `ShowWindow` の `SW_RESTORE` (最小化・最大化を元の大きさに戻す)
    const SW_RESTORE: i32 = 9;

    #[link(name = "user32")]
    unsafe extern "system" {
        /// クラス名・タイトルが一致する最上位ウィンドウを探す (見つからなければ 0)
        fn FindWindowW(class_name: *const u16, window_name: *const u16) -> isize;
        /// ウィンドウが最小化されているか
        fn IsIconic(hwnd: isize) -> i32;
        /// ウィンドウの表示状態を変える
        fn ShowWindow(hwnd: isize, cmd_show: i32) -> i32;
        /// ウィンドウを前面に出す
        fn SetForegroundWindow(hwnd: isize) -> i32;
    }

    /// 文字列を NUL 終端の UTF-16 に変換する
    fn to_wide(text: &str) -> Vec<u16> {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// クラス名とタイトルが一致する最上位ウィンドウを前面に出す
    ///
    /// # Arguments
    /// * `class_name` - ウィンドウクラス名
    /// * `title` - ウィンドウのタイトル
    ///
    /// # Returns
    /// * `bool` - ウィンドウが見つかったら `true`
    pub(super) fn activate_window(class_name: &str, title: &str) -> bool {
        let wide_class = to_wide(class_name);
        let wide_title = to_wide(title);
        // SAFETY: `wide_class` と `wide_title` は NUL 終端の UTF-16 文字列で、呼び出しの間は有効
        let hwnd = unsafe { FindWindowW(wide_class.as_ptr(), wide_title.as_ptr()) };
        if hwnd == 0 {
            return false;
        }
        // SAFETY: `hwnd` は直前に取得したウィンドウハンドル。無効になっていても
        // これらの API は失敗を返すだけで、メモリ安全性には影響しない
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
        true
    }

    // ======================================================================
    // テスト
    // ======================================================================
    /// 検索対象にする非表示のウィンドウ (破棄すると閉じる)
    #[cfg(test)]
    pub(super) struct HiddenWindow(isize);

    #[cfg(test)]
    #[link(name = "user32")]
    unsafe extern "system" {
        /// ウィンドウを作る (失敗すれば 0)
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: isize,
            menu: isize,
            instance: isize,
            param: *const std::ffi::c_void,
        ) -> isize;
        /// ウィンドウを破棄する
        fn DestroyWindow(hwnd: isize) -> i32;
    }

    #[cfg(test)]
    impl HiddenWindow {
        /// 登録済みのクラスで非表示の最上位ウィンドウを作る
        ///
        /// # Arguments
        /// * `class_name` - ウィンドウクラス名
        /// * `title` - ウィンドウのタイトル
        ///
        /// # Returns
        /// * `HiddenWindow` - 作ったウィンドウ
        pub(super) fn new(class_name: &str, title: &str) -> Self {
            let wide_class = to_wide(class_name);
            let wide_title = to_wide(title);
            // SAFETY: 文字列は NUL 終端の UTF-16 で呼び出しの間は有効。
            // 親・メニュー・インスタンス・追加データは省略 (0 / null) できる
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    wide_class.as_ptr(),
                    wide_title.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null(),
                )
            };
            assert_ne!(hwnd, 0, "テスト用のウィンドウを作れなかった");
            Self(hwnd)
        }
    }

    #[cfg(test)]
    impl Drop for HiddenWindow {
        fn drop(&mut self) {
            // SAFETY: `self.0` は同じスレッドで作ったウィンドウのハンドル
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    use std::thread;

    use super::*;

    /// 子プロセスにロックファイルの場所を渡す環境変数
    const CHILD_LOCK_ENV: &str = "EDGE_CUT_TEST_CHILD_LOCK";

    /// 保持中は 2 つ目を取得できず、解放後は取得できること
    #[test]
    fn second_acquire_is_refused_until_released() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("test.lock");

        let first = acquire_at(&path).expect("first").expect("guard");
        assert!(acquire_at(&path).expect("second").is_none());

        drop(first);
        assert!(acquire_at(&path).expect("third").is_some());
    }

    /// ロックファイルは `%TEMP%` 直下の決まった名前であること
    #[test]
    fn lock_file_is_in_temp_dir() {
        let path = lock_path();
        assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some(LOCK_FILE_NAME)
        );
    }

    /// ロックファイルを開けない場合は、呼び出し側へエラーを返すこと
    #[test]
    fn unopenable_lock_file_is_an_error() {
        let tmp = tempfile::tempdir().expect("tempdir");
        // 存在しないフォルダの中は開けない
        assert!(acquire_at(&tmp.path().join("missing").join("x.lock")).is_err());
        // フォルダはファイルとして開けない
        assert!(acquire_at(tmp.path()).is_err());
    }

    /// ロックファイルの既存の内容を消さず、解放後もファイルを残すこと
    #[test]
    fn lock_file_is_kept_and_not_truncated() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("test.lock");
        std::fs::write(&path, b"keep").expect("write");

        let guard = acquire_at(&path).expect("acquire").expect("guard");
        drop(guard);

        assert_eq!(std::fs::read(&path).expect("read"), b"keep");
    }

    /// 同時に取得しようとしても、保持できるのは 1 つだけであること
    #[test]
    fn only_one_of_concurrent_acquires_wins() {
        const THREADS: usize = 8;
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = Arc::new(tmp.path().join("test.lock"));
        let barrier = Arc::new(Barrier::new(THREADS));
        let winners = Arc::new(AtomicUsize::new(0));

        let handles: Vec<_> = (0..THREADS)
            .map(|_| {
                let (path, barrier, winners) = (path.clone(), barrier.clone(), winners.clone());
                thread::spawn(move || {
                    barrier.wait();
                    let guard = acquire_at(&path).expect("acquire");
                    if guard.is_some() {
                        winners.fetch_add(1, Ordering::SeqCst);
                    }
                    // 全員の判定が終わるまで勝者はロックを保持し続ける
                    barrier.wait();
                    guard
                })
            })
            .collect();
        let held: Vec<_> = handles
            .into_iter()
            .map(|h| h.join().expect("join"))
            .collect();

        assert_eq!(winners.load(Ordering::SeqCst), 1);
        assert_eq!(held.iter().flatten().count(), 1);
    }

    /// 別プロセスがロックを持つ間は取得できず、そのプロセスが終わると取得できること
    ///
    /// 実際の二重起動と同じく、ロックを持つ側を別プロセス (このテストバイナリ) で動かす
    #[test]
    fn lock_held_by_another_process_blocks_until_it_exits() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("test.lock");

        // クレート名を除いたテスト名で、子プロセスに保持役のテストだけを実行させる
        let module = module_path!().split_once("::").map_or("", |(_, rest)| rest);
        let mut child = Command::new(std::env::current_exe().expect("exe"))
            .args([
                "--exact",
                &format!("{module}::child_holds_lock"),
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD_LOCK_ENV, &path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn child");

        // 子がロックを取り終えるまで待つ
        let stdout = child.stdout.take().expect("stdout");
        let locked = BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .any(|line| line.contains("LOCKED"));
        assert!(locked, "子プロセスがロックを取得できなかった");

        // 子が持っている間は取得できない
        assert!(acquire_at(&path).expect("while held").is_none());

        // 標準入力を閉じると子が終了してロックが解ける
        drop(child.stdin.take());
        child.wait().expect("wait");
        assert!(acquire_at(&path).expect("after exit").is_some());
    }

    /// 二重起動の検証で、別プロセス側としてロックを保持すること
    ///
    /// 環境変数が無いとき (通常のテスト実行) は何もしない
    #[test]
    fn child_holds_lock() {
        let Some(path) = std::env::var_os(CHILD_LOCK_ENV) else {
            return;
        };
        let _guard = acquire_at(std::path::Path::new(&path))
            .expect("acquire")
            .expect("guard");
        println!("LOCKED");
        std::io::stdout().flush().expect("flush");
        // 親が標準入力を閉じるまで保持する
        let mut sink = String::new();
        let _ = std::io::stdin().read_line(&mut sink);
    }

    /// 該当するウィンドウが無いときは `false` を返し、何も操作しないこと
    #[test]
    fn activating_missing_window_returns_false() {
        assert!(!win32::activate_window(
            WINDOW_CLASS_NAME,
            "EdgeCut-test-no-such-window-3f9c1d7a"
        ));
    }

    /// タイトルが同じでもクラス名が異なるウィンドウは対象にしないこと
    #[test]
    fn window_with_other_class_is_ignored() {
        let title = "EdgeCut-test-other-class-8b2e4c10";
        let _window = win32::HiddenWindow::new("STATIC", title);

        // 同じタイトルのウィンドウがあっても、クラス名が違えば見つからない
        assert!(!win32::activate_window(WINDOW_CLASS_NAME, title));
        // クラス名も一致すれば見つかる
        assert!(win32::activate_window("STATIC", title));
    }
}

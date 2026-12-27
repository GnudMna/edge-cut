use super::*;
use crate::app::settings_store::parse_settings;
use crate::consts::{JPEG_QUALITY_DEFAULT, PADDING_MAX, TOL_MAX, WEBP_QUALITY_DEFAULT};

/// `App::default()` が画像なしで初期化されること
#[test]
fn new_has_no_images() {
    let app = App::default();
    assert!(app.image.original.is_none());
    assert!(app.image.preview.is_none());
    assert!(app.image.info.is_none());
    assert!(app.image.trim_target().is_none());
}

/// `App::default()` が許容度と余白をゼロで初期化すること
#[test]
fn new_default_tolerance_and_padding_are_zero() {
    let app = App::default();
    assert_eq!(app.prefs.tolerance, 0);
    assert_eq!(app.prefs.padding, 0);
}

/// `App::default()` がテーマを Windows の設定に合わせること
#[test]
fn new_theme_follows_system_by_default() {
    let app = App::default();
    assert_eq!(app.prefs.theme, ThemeMode::System);
}

/// `App::default()` が自動保存モードをデフォルトで無効にすること
#[test]
fn new_auto_save_disabled_by_default() {
    let app = App::default();
    assert!(!app.prefs.auto_save);
}

/// `App::default()` がプレビューを範囲表示から始めること
#[test]
fn new_preview_mode_is_range_by_default() {
    let app = App::default();
    assert_eq!(app.prefs.preview_mode, PreviewMode::Range);
}

/// `App::default()` がステータスメッセージを適切に初期化すること
#[test]
fn new_status_message_is_not_empty() {
    let app = App::default();
    assert_ne!(app.status, "");
}

/// `App::default()` が自動保存ディレクトリを適切に初期化すること
#[test]
fn new_auto_save_dir_is_non_empty_path() {
    let app = App::default();
    assert!(!app.prefs.auto_save_dir.as_os_str().is_empty());
}
/// `settings_to_save` が範囲外の値を保存前に正規化すること
#[test]
fn save_settings_clamps_out_of_range_values() {
    let app = App {
        prefs: Settings {
            tolerance: 500,
            padding: 500,
            ..Settings::default()
        },
        ..App::default()
    };
    let s = save_and_load(&app);
    assert_eq!(s.tolerance, TOL_MAX);
    assert_eq!(s.padding, PADDING_MAX);
}
/// `settings_to_save` が手動背景色を保存しないこと
#[test]
fn save_settings_excludes_bg_override() {
    let app = App {
        prefs: Settings {
            bg_override: Some([10, 20, 30, 255]),
            ..Settings::default()
        },
        ..App::default()
    };
    let s = save_and_load(&app);
    assert_eq!(s.bg_override, None);
}

/// 保存データに手動背景色があっても、起動時は自動検出から始まること
#[test]
fn app_new_ignores_saved_bg_override() {
    let app = app_from_json(r#"{"tolerance":5,"bg_override":[40,50,60,200]}"#);
    assert_eq!(app.prefs.tolerance, 5);
    assert_eq!(app.prefs.bg_override, None);
    assert_eq!(app.background.bg_color, None);
}

/// 保存データに一部のフィールドしかなくても、残りを既定値で補って読み込めること
#[test]
fn app_new_fills_missing_settings_fields_with_defaults() {
    let app = app_from_json(r#"{"tolerance":42,"preview_mode":"Result"}"#);
    let defaults = Settings::default();
    // 保存データにあるフィールドは復元される
    assert_eq!(app.prefs.tolerance, 42);
    assert_eq!(app.prefs.preview_mode, PreviewMode::Result);
    // 無いフィールドは既定値になる
    assert_eq!(app.prefs.padding, defaults.padding);
    assert_eq!(app.prefs.theme, defaults.theme);
    assert_eq!(app.prefs.jpeg_quality, JPEG_QUALITY_DEFAULT);
    assert_eq!(app.prefs.webp_quality, WEBP_QUALITY_DEFAULT);
}

/// 保存データに未知のフィールドがあっても、他の設定を読み込めること
#[test]
fn app_new_ignores_unknown_settings_fields() {
    let app = app_from_json(r#"{"tolerance":7,"removed_field":1}"#);
    assert_eq!(app.prefs.tolerance, 7);
}
// ======================================================================
// ヘルパー
// ======================================================================
/// 設定ファイル (JSON) の内容から `App` を作る
fn app_from_json(text: &str) -> App {
    let prefs = parse_settings(text).expect("設定を読める").0;
    App::new(prefs, Waker::noop())
}

/// `settings_to_save` で保存した設定をそのまま読み戻す
fn save_and_load(app: &App) -> Settings {
    let json = serde_json::to_string(&app.settings_to_save()).expect("設定を書き出せる");
    parse_settings(&json).expect("保存済みの設定").0
}

/// 完了しないスレッドは上限で待つのをやめ、完了済みのスレッドは待てること
#[test]
fn join_with_timeout_gives_up_on_stuck_thread() {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let stuck = std::thread::spawn(move || {
        let _ = rx.recv();
    });
    assert!(!join_with_timeout(
        stuck,
        Instant::now() + Duration::from_millis(50)
    ));
    // 解放してスレッドを終わらせる
    drop(tx);

    let done = std::thread::spawn(|| {});
    assert!(join_with_timeout(
        done,
        Instant::now() + Duration::from_secs(5)
    ));
}

/// 詰まった保存スレッドが複数あっても、共通の期限内に終了処理が戻ること
#[test]
fn shutdown_shares_one_deadline_across_stuck_threads() {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
    // `App::new` は一括トリミングと保存で期限を共有する
    let mut app = App::default();
    for _ in 0..3 {
        let rx = std::sync::Arc::clone(&rx);
        app.io.save_handles.push(std::thread::spawn(move || {
            let _ = rx.lock().map(|rx| rx.recv());
        }));
    }
    let batch_rx = std::sync::Arc::clone(&rx);
    app.batch.handle = Some(std::thread::spawn(move || {
        let _ = batch_rx.lock().map(|rx| rx.recv());
    }));

    let start = Instant::now();
    app.batch
        .shutdown_deadline
        .set(start + Duration::from_millis(200))
        .expect("期限は未設定");
    drop(app);
    // 4 本それぞれに 200ms ずつ待つと 800ms 以上かかる
    assert!(start.elapsed() < Duration::from_millis(500));

    // 解放してスレッドを終わらせる
    drop(tx);
}

/// 順に進む保存は、合計が最初の期限を超えても完了を待つこと
#[test]
fn shutdown_extends_deadline_while_saves_progress() {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let mut app = App::default();
    // 2 件目は 1 件目の完了後に始まり、合計は最初の期限を超える
    app.io.save_handles.push(std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(tx);
    }));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    app.io.save_handles.push(std::thread::spawn(move || {
        let _ = rx.recv();
        std::thread::sleep(Duration::from_millis(150));
        let _ = done_tx.send(());
    }));

    app.io.shutdown(Instant::now() + Duration::from_millis(200));
    assert!(done_rx.try_recv().is_ok());
}

/// 終了処理の前に完了した保存があれば、期限切れでも後ろの保存の完了を待つこと
///
/// 一括トリミングの終了を待つ間に、先の保存が完了して期限が過ぎた状況にあたる
#[test]
fn shutdown_extends_deadline_after_already_finished_save() {
    let mut app = App::default();
    let finished = std::thread::spawn(|| {});
    while !finished.is_finished() {
        std::thread::yield_now();
    }
    app.io.save_handles.push(finished);
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    app.io.save_handles.push(std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        let _ = done_tx.send(());
    }));

    app.io.shutdown(Instant::now());
    assert!(done_rx.try_recv().is_ok());
}

/// 保存の失敗は最初だけステータスに表示し、成功で解除すること
#[test]
fn settings_save_result_updates_status_once() {
    let mut app = App::default();
    app.apply_settings_save_result(Err("失敗 1".into()));
    assert_eq!(app.status, "失敗 1");
    // 失敗の理由が表示されたままなら、新しい理由へ置き換える
    app.apply_settings_save_result(Err("失敗 1b".into()));
    assert_eq!(app.status, "失敗 1b");

    // 失敗が続く間はほかのメッセージを上書きせず、理由だけを更新する
    app.status = "保存完了".into();
    app.apply_settings_save_result(Err("失敗 2".into()));
    assert_eq!(app.status, "保存完了");
    assert_eq!(app.settings_save_error.as_deref(), Some("失敗 2"));

    // 成功で解除し、ほかのメッセージは残す
    app.apply_settings_save_result(Ok(()));
    assert!(app.settings_save_error.is_none());
    assert_eq!(app.status, "保存完了");

    // 失敗の理由が表示されたままなら置き換える
    app.apply_settings_save_result(Err("失敗 3".into()));
    app.apply_settings_save_result(Ok(()));
    assert_eq!(app.status, "設定を保存した");
}

//! ウィンドウ・`WebView` の生成とイベントループ
//!
//! UI からのコマンド・ドラッグ & ドロップ・ワーカーの完了通知を 1 本のイベントループで受け、
//! `App` へ反映してから画面状態を UI へ送る。ウィンドウは枠なしで、タイトルバーは UI が描く

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopWindowTarget};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::platform::windows::WindowBuilderExtWindows;
use tao::window::{ResizeDirection, Theme, Window, WindowBuilder};
use wry::{
    DragDropEvent, NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
};

use super::icon;
use super::ipc::{
    BundledView, Command, Effect, ResizeEdge, WindowAction, WindowView, parse_command,
};
use super::protocol::{self, PreviewSlot};
use super::settings_store::{LoadedSettings, SettingsSaver, SettingsStore};
use super::single_instance;
use super::state::{App, CloseConfirm, Settings, ThemeMode, WindowGeometry, shutdown_deadline};
use super::waker::Waker;
use crate::consts::{
    APP_NAME, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH,
};
use crate::install_layout;

/// ダークテーマの背景色 (UI の読み込み前に見える色。UI の `--bg-app` と揃える)
const DARK_BACKGROUND: (u8, u8, u8, u8) = (0x16, 0x17, 0x1a, 0xff);

/// ライトテーマの背景色 (UI の `--bg-app` と揃える)
const LIGHT_BACKGROUND: (u8, u8, u8, u8) = (0xf3, 0xf4, 0xf6, 0xff);

/// 設定の保存に失敗してから、保存し直すまでの間隔
const SAVE_RETRY_INTERVAL: Duration = Duration::from_secs(5);

// ======================================================================
// イベント
// ======================================================================
/// ほかのスレッドからイベントループへ送るイベント
#[derive(Debug)]
enum UserEvent {
    /// ワーカーの完了通知 (結果はチャネルから取り込む)
    Wake,
    /// UI からのコマンド (JSON)
    Ipc(String),
    /// ファイルのドラッグ & ドロップ
    DragDrop(DragDropEvent),
}

// ======================================================================
// 起動
// ======================================================================
/// ウィンドウと `WebView` を作り、閉じられるまでイベントループを回す
///
/// # Returns
/// * `Result<(), Box<dyn std::error::Error>>` - 正常終了、または初期化エラー
pub(super) fn run() -> Result<(), Box<dyn std::error::Error>> {
    let store = SettingsStore::locate();
    let LoadedSettings {
        settings: prefs,
        notice: load_notice,
        save_error,
    } = store
        .as_ref()
        .map_or_else(LoadedSettings::default, SettingsStore::load);

    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let wake_proxy = Mutex::new(proxy.clone());
    let waker = Waker::new(move || {
        if let Ok(proxy) = wake_proxy.lock() {
            let _ = proxy.send_event(UserEvent::Wake);
        }
    });

    let mut app = App::new(prefs, waker);
    let save_retry_at = save_error
        .as_ref()
        .map(|_| Instant::now() + SAVE_RETRY_INTERVAL);
    if let Some(error) = save_error {
        app.apply_settings_save_result(Err(error));
    }
    // 保存の失敗は警告の表示で伝わるため、ステータスは通知文を優先する
    if let Some(notice) = load_notice {
        app.status = notice;
    }
    // 前回終了時の位置と大きさは、いずれかのモニターに収まっているときだけ復元する
    let restored = app
        .prefs
        .window
        .filter(|g| fits_any_monitor(&event_loop, g));
    let window = build_window(&event_loop, app.prefs.theme, restored)?;
    app.set_dialog_parent(&window);

    let preview = PreviewSlot::default();
    let mut web_context = WebContext::new(webview_data_dir());
    let webview = build_webview(&window, &mut web_context, &preview, &proxy, &app.prefs)?;

    let saver = store.map(|store| {
        let deadline = Arc::clone(&app.batch.shutdown_deadline);
        SettingsSaver::spawn(store, deadline, app.waker.clone())
    });

    let mut state = LoopState {
        app,
        window,
        webview,
        preview,
        saver,
        bundled: BundledView::locate(),
        drag_hover: false,
        ready: false,
        live_edit: false,
        last_sent: String::new(),
        last_saved: None,
        save_retry_at,
        geometry: restored,
    };
    state.remember_geometry();

    event_loop.run_return(|event, _, control_flow| state.handle(event, control_flow));

    // 先に WebView とウィンドウを破棄し、画面から消えた状態で保存とコピーの完了を待つ
    let LoopState {
        mut app,
        window,
        webview,
        saver,
        ..
    } = state;
    drop(webview);
    // `tao` のウィンドウの破棄は依頼を投函するだけで、保存を待つ間は非表示のまま残る。
    // 2 つ目の起動が起動中の本体とみなして何も表示せずに終了しないよう、タイトルを外して検索の対象から外す
    window.set_title("");
    drop(window);
    let deadline = shutdown_deadline(&app.batch.shutdown_deadline);
    let mut report = app.finish_pending_work(deadline);
    drop(app);
    if let Some(Err(error)) = saver.map(SettingsSaver::finish) {
        report.add_failure(error);
    }
    // ウィンドウは閉じた後のため、失敗はメッセージボックスで知らせる
    if let Some(message) = report.message() {
        rfd::MessageDialog::new()
            .set_title(APP_NAME)
            .set_level(rfd::MessageLevel::Error)
            .set_description(message)
            .show();
    }
    Ok(())
}

/// 枠なしのウィンドウを作る
///
/// UI の読み込みが終わるまで表示しない (白い画面がちらつかないようにする)
///
/// # Arguments
/// * `event_loop` - イベントループ
/// * `theme` - 設定のテーマ
/// * `restored` - 復元する位置と大きさ (`None` は既定の大きさ)
///
/// # Returns
/// * `Result<Window, tao::error::OsError>` - 作ったウィンドウ
fn build_window(
    event_loop: &EventLoop<UserEvent>,
    theme: ThemeMode,
    restored: Option<WindowGeometry>,
) -> Result<Window, tao::error::OsError> {
    let mut builder = WindowBuilder::new()
        .with_title(APP_NAME)
        .with_window_classname(single_instance::WINDOW_CLASS_NAME)
        .with_inner_size(LogicalSize::new(
            DEFAULT_WINDOW_WIDTH,
            DEFAULT_WINDOW_HEIGHT,
        ))
        .with_min_inner_size(LogicalSize::new(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT))
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_visible(false)
        .with_theme(window_theme(theme))
        .with_window_icon(icon::load_icon());
    if let Some(geometry) = restored {
        builder = builder
            .with_position(PhysicalPosition::new(geometry.x, geometry.y))
            .with_inner_size(PhysicalSize::new(geometry.width, geometry.height))
            .with_maximized(geometry.maximized);
    }
    builder.build(event_loop)
}

/// ウィンドウを動かせるとみなすために、タイトルバー領域がモニター内に必要な幅 (物理 px)
const MIN_VISIBLE_TITLE_WIDTH: i64 = 120;

/// 同じく、タイトルバー領域がモニター内に必要な高さ (物理 px)
const MIN_VISIBLE_TITLE_HEIGHT: i64 = 32;

/// タイトルバーの領域がいずれかのモニターに一定以上入っているか
///
/// 前回使ったモニターが外された場合や配置が変わった場合に、つかんで動かせない位置へ
/// ウィンドウを出さないために使う
fn fits_any_monitor(event_loop: &EventLoopWindowTarget<UserEvent>, g: &WindowGeometry) -> bool {
    event_loop.available_monitors().any(|m| {
        let (pos, size) = (m.position(), m.size());
        title_bar_visible(g, (pos.x, pos.y, size.width, size.height))
    })
}

/// タイトルバーの領域 (ウィンドウ上端の帯) がモニターと十分に重なるか
///
/// # Arguments
/// * `g` - 復元するウィンドウの位置と大きさ
/// * `monitor` - モニターの左上の x・y 座標と幅・高さ (物理 px)
///
/// # Returns
/// * `bool` - 重なりが幅・高さとも必要量以上 (ウィンドウが小さい場合はその大きさ) なら `true`
fn title_bar_visible(g: &WindowGeometry, monitor: (i32, i32, u32, u32)) -> bool {
    let (mx, my, mw, mh) = monitor;
    let left = i64::from(g.x).max(i64::from(mx));
    let right = (i64::from(g.x) + i64::from(g.width)).min(i64::from(mx) + i64::from(mw));
    let top = i64::from(g.y).max(i64::from(my));
    let bottom = (i64::from(g.y) + MIN_VISIBLE_TITLE_HEIGHT).min(i64::from(my) + i64::from(mh));
    right - left >= MIN_VISIBLE_TITLE_WIDTH.min(i64::from(g.width))
        && bottom - top >= MIN_VISIBLE_TITLE_HEIGHT
}

/// 終了時に保存するウィンドウの位置と大きさを、現在の状態で更新する
///
/// 最大化中は最大化したことだけを記録し、元の位置と大きさを保つ。最小化中は何も変えない
/// (`tao` は最小化すると最大化のフラグを下ろすため、最小化する前の状態を使う)
///
/// # Arguments
/// * `current` - これまでに記録した位置と大きさ
/// * `observed` - 現在のウィンドウの位置と大きさ
/// * `minimized` - 最小化しているか
///
/// # Returns
/// * `Option<WindowGeometry>` - 更新後の位置と大きさ。元の大きさが分からない場合は `None`
fn next_geometry(
    current: Option<WindowGeometry>,
    observed: WindowGeometry,
    minimized: bool,
) -> Option<WindowGeometry> {
    if minimized {
        current
    } else if observed.maximized {
        current.map(|g| WindowGeometry {
            maximized: true,
            ..g
        })
    } else {
        Some(observed)
    }
}

/// 画面の辺の指定を `tao` のリサイズ方向にする
fn resize_direction(edge: ResizeEdge) -> ResizeDirection {
    match edge {
        ResizeEdge::North => ResizeDirection::North,
        ResizeEdge::NorthEast => ResizeDirection::NorthEast,
        ResizeEdge::NorthWest => ResizeDirection::NorthWest,
    }
}

/// 読み込み前の `WebView` の背景色を決める
///
/// # Arguments
/// * `theme` - 設定のテーマ
/// * `system_dark` - OS がダークテーマか (`System` のときだけ使う)
fn background_color(theme: ThemeMode, system_dark: bool) -> (u8, u8, u8, u8) {
    let dark = match theme {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => system_dark,
    };
    if dark {
        DARK_BACKGROUND
    } else {
        LIGHT_BACKGROUND
    }
}

/// 画面状態 (JSON) を UI へ渡すスクリプトにする
fn snapshot_script(json: &str) -> String {
    format!("window.__edgecut&&window.__edgecut.receive({json})")
}

/// ドラッグ & ドロップのイベントを反映する
///
/// # Arguments
/// * `hover` - イベント前の「ファイルを重ねているか」
/// * `event` - ドラッグ & ドロップのイベント
///
/// # Returns
/// * `(bool, Option<Vec<PathBuf>>)` - イベント後の重ねているか、ドロップされたパス (ドロップ以外は `None`)
fn apply_drag_drop(hover: bool, event: DragDropEvent) -> (bool, Option<Vec<PathBuf>>) {
    match event {
        DragDropEvent::Enter { .. } => (true, None),
        DragDropEvent::Leave => (false, None),
        DragDropEvent::Drop { paths, .. } => (false, Some(paths)),
        _ => (hover, None),
    }
}

/// 閉じる要求に対して確認ダイアログを出して閉じずにおくか
///
/// 一括トリミングの実行中で、まだ中止を承諾していないときだけ `true`
fn needs_close_confirm(batch_running: bool, close_confirm: CloseConfirm) -> bool {
    batch_running && close_confirm != CloseConfirm::Confirmed
}

/// 2 つの期限のうち早い方を返す (どちらも無ければ `None`)
fn earliest(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    a.into_iter().chain(b).min()
}

/// 次のイベントまでの待ち方を決める
///
/// # Arguments
/// * `deadline` - 次に処理を始める期限
/// * `now` - 現在時刻
fn next_control_flow(deadline: Option<Instant>, now: Instant) -> ControlFlow {
    match deadline {
        Some(until) if until > now => ControlFlow::WaitUntil(until),
        Some(_) => ControlFlow::Poll,
        None => ControlFlow::Wait,
    }
}

/// 設定の保存で行うこと
#[derive(Debug, PartialEq, Eq)]
enum SaveAction {
    /// 何もしない (前回保存した内容と同じ)
    Skip,
    /// 書かずに内容だけ覚える (起動直後で、読み込んだ内容と同じ)
    Remember,
    /// ファイルへ書く
    Write,
}

/// 設定を保存するか決める
///
/// # Arguments
/// * `last_saved` - 直近に保存 (または読み込み) した設定 (JSON)
/// * `json` - 現在の設定 (JSON)
/// * `force` - 変わっていなくても保存する (終了時)
fn settings_save_action(last_saved: Option<&str>, json: &str, force: bool) -> SaveAction {
    if force {
        return SaveAction::Write;
    }
    match last_saved {
        Some(last) if last == json => SaveAction::Skip,
        // 初回は読み込んだ内容と同じなら書かない (起動しただけで設定ファイルを作らない)
        None => SaveAction::Remember,
        Some(_) => SaveAction::Write,
    }
}

/// テーマの指定をウィンドウのテーマにする (`System` は OS に任せる)
fn window_theme(theme: ThemeMode) -> Option<Theme> {
    match theme {
        ThemeMode::Dark => Some(Theme::Dark),
        ThemeMode::Light => Some(Theme::Light),
        ThemeMode::System => None,
    }
}

/// `WebView2` のユーザーデータを置くフォルダ (`%LOCALAPPDATA%\EdgeCut\WebView2`)
///
/// 既定では実行ファイルの隣に作られ、インストール先に書き込めない場合に起動できないため指定する
/// ポータブル版は `<実行フォルダ>\data\WebView2` に置く
fn webview_data_dir() -> Option<PathBuf> {
    Some(install_layout::local_data_dir()?.join("WebView2"))
}

/// UI を表示する `WebView` を作る
///
/// UI のオリジン以外への遷移と新しいウィンドウは開かせない。コマンドも UI のオリジンからのものだけ受け付ける
///
/// # Arguments
/// * `window` - 載せるウィンドウ
/// * `web_context` - `WebView2` のユーザーデータの場所
/// * `preview` - カスタムプロトコルが返すプレビュー画像
/// * `proxy` - イベントループへイベントを送る
/// * `prefs` - 設定 (読み込み前の背景色に使う)
///
/// # Returns
/// * `wry::Result<WebView>` - 作った `WebView`
fn build_webview(
    window: &Window,
    web_context: &mut WebContext,
    preview: &PreviewSlot,
    proxy: &tao::event_loop::EventLoopProxy<UserEvent>,
    prefs: &Settings,
) -> wry::Result<WebView> {
    let background = background_color(prefs.theme, window.theme() == Theme::Dark);
    let preview = preview.clone();
    let ipc_proxy = proxy.clone();
    let drop_proxy = proxy.clone();
    WebViewBuilder::new_with_web_context(web_context)
        .with_custom_protocol(protocol::SCHEME.into(), move |_id, request| {
            protocol::respond(&preview, &request)
        })
        .with_url(protocol::START_URL)
        .with_background_color(background)
        .with_ipc_handler(move |request| {
            if protocol::is_ui_origin(&request.uri().to_string()) {
                let _ = ipc_proxy.send_event(UserEvent::Ipc(request.into_body()));
            }
        })
        .with_drag_drop_handler(move |event| {
            let _ = drop_proxy.send_event(UserEvent::DragDrop(event));
            true
        })
        .with_navigation_handler(|url| protocol::is_ui_origin(&url))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_devtools(cfg!(debug_assertions))
        .with_hotkeys_zoom(false)
        .with_browser_accelerator_keys(false)
        .with_default_context_menus(cfg!(debug_assertions))
        .build(window)
}

// ======================================================================
// イベントループ
// ======================================================================
/// イベントループが持つ状態
struct LoopState {
    app: App,
    window: Window,
    webview: WebView,
    /// カスタムプロトコルへ渡すプレビュー画像
    preview: PreviewSlot,
    /// 設定の保存スレッド (保存先を決められない場合は `None`)
    saver: Option<SettingsSaver>,
    /// 同梱の文書の有無
    bundled: BundledView,
    /// ファイルをドラッグして重ねているか
    drag_hover: bool,
    /// UI の初期化が終わったか (終わるまで画面状態を送らない)
    ready: bool,
    /// スライダーのドラッグ中など、設定を続けて変えている途中か (終わるまで保存しない)
    live_edit: bool,
    /// 直近に UI へ送った画面状態 (JSON)
    last_sent: String,
    /// 直近に保存した設定 (JSON)
    last_saved: Option<String>,
    /// 失敗した設定の保存をやり直す時刻
    save_retry_at: Option<Instant>,
    /// 終了時に保存する位置と大きさ (最大化中も、位置と大きさは元のサイズのものを持つ)
    geometry: Option<WindowGeometry>,
}

impl LoopState {
    /// イベントを 1 つ処理する
    ///
    /// # Arguments
    /// * `event` - イベント
    /// * `control_flow` - 次のイベントまでの待ち方
    fn handle(&mut self, event: Event<'_, UserEvent>, control_flow: &mut ControlFlow) {
        match event {
            Event::NewEvents(StartCause::Init) => *control_flow = ControlFlow::Wait,
            Event::UserEvent(UserEvent::Ipc(json)) => self.handle_ipc(&json, control_flow),
            Event::UserEvent(UserEvent::DragDrop(event)) => self.handle_drag_drop(event),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => self.request_close(control_flow),
            Event::MainEventsCleared => self.tick(control_flow),
            _ => {}
        }
    }

    /// UI からのコマンドを処理する
    fn handle_ipc(&mut self, json: &str, control_flow: &mut ControlFlow) {
        let command = match parse_command(json) {
            Ok(command) => command,
            Err(message) => {
                eprintln!("{message}");
                return;
            }
        };
        self.live_edit = matches!(command, Command::SetTrim { live: true, .. });
        match self.app.handle_command(command) {
            Effect::None => {}
            Effect::Ready => {
                self.ready = true;
                // 再読み込み後も最新の状態を送り直す
                self.last_sent.clear();
                self.window.set_visible(true);
                self.window.set_focus();
                let _ = self.webview.focus();
            }
            Effect::Window(action) => self.handle_window_action(action, control_flow),
        }
        // テーマはウィンドウ (タイトルバーの無い影の色など) にも反映する
        self.window.set_theme(window_theme(self.app.prefs.theme));
    }

    /// ウィンドウを操作する
    fn handle_window_action(&mut self, action: WindowAction, control_flow: &mut ControlFlow) {
        match action {
            WindowAction::Minimize => self.window.set_minimized(true),
            WindowAction::ToggleMaximize => {
                self.window.set_maximized(!self.window.is_maximized());
            }
            WindowAction::Close => self.request_close(control_flow),
            WindowAction::Drag => {
                let _ = self.window.drag_window();
            }
            WindowAction::Resize { edge } => {
                let _ = self.window.drag_resize_window(resize_direction(edge));
            }
        }
    }

    /// ドラッグ & ドロップを処理する
    fn handle_drag_drop(&mut self, event: DragDropEvent) {
        let (hover, dropped) = apply_drag_drop(self.drag_hover, event);
        self.drag_hover = hover;
        if let Some(paths) = dropped {
            self.app.handle_dropped_paths(paths);
        }
    }

    /// ウィンドウを閉じる要求を処理する
    ///
    /// 一括トリミングの実行中は確認ダイアログを出して閉じない。閉じるときは先にウィンドウを隠し、
    /// 設定の保存を依頼してからイベントループを終える (保存の完了は `run` の後始末で待つ)
    fn request_close(&mut self, control_flow: &mut ControlFlow) {
        if needs_close_confirm(self.app.batch.running, self.app.batch.close_confirm) {
            self.app.batch.close_confirm = CloseConfirm::Asking;
            return;
        }
        self.remember_geometry();
        self.app.prefs.window = self.geometry;
        self.window.set_visible(false);
        self.save_settings(true);
        *control_flow = ControlFlow::Exit;
    }

    /// ウィンドウの位置と大きさを記録する
    ///
    /// `Moved` の処理中には呼ばない。OS 側の操作 (Win+↑ など) で最大化すると、`tao` は最大化の
    /// フラグを更新する前に `Moved` を送るため、最大化した寸法を元のサイズとして記録してしまう
    fn remember_geometry(&mut self) {
        let Ok(pos) = self.window.outer_position() else {
            return;
        };
        let size = self.window.inner_size();
        let observed = WindowGeometry {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
            maximized: self.window.is_maximized(),
        };
        self.geometry = next_geometry(self.geometry, observed, self.window.is_minimized());
    }

    /// ワーカーの結果を取り込み、画面状態を UI へ送る
    ///
    /// イベントをまとめて処理した後に 1 回だけ呼ぶ
    fn tick(&mut self, control_flow: &mut ControlFlow) {
        if *control_flow == ControlFlow::Exit {
            return;
        }
        self.remember_geometry();
        let app = &mut self.app;
        app.poll_batch_result();
        app.poll_io();
        app.poll_trim_work();
        app.poll_update();
        if let Some(result) = self.saver.as_ref().and_then(SettingsSaver::poll) {
            self.save_retry_at = result
                .is_err()
                .then(|| Instant::now() + SAVE_RETRY_INTERVAL);
            app.apply_settings_save_result(result);
        }
        if app.close_requested {
            app.close_requested = false;
            self.request_close(control_flow);
            if *control_flow == ControlFlow::Exit {
                return;
            }
        }

        self.sync_preview();
        self.send_snapshot();
        if !self.live_edit {
            self.save_settings(false);
        }

        // 内容が変わらなくても書き、失敗の原因が無くなれば警告が消えるようにする
        if self.save_retry_at.is_some_and(|at| at <= Instant::now()) {
            self.save_retry_at = None;
            self.save_settings(true);
        }

        // デバウンス中の再計算と保存のやり直しは期限で起きて開始する
        let deadline = earliest(self.app.trim_worker.debounce_until, self.save_retry_at);
        *control_flow = next_control_flow(deadline, Instant::now());
    }

    /// カスタムプロトコルが返すプレビュー画像を最新にする
    fn sync_preview(&self) {
        let image = &self.app.image;
        let id = image.preview.as_ref().map(|_| image.preview_id);
        if self.preview.id() != id {
            self.preview.set(image.preview_id, image.preview.clone());
        }
    }

    /// 画面状態が変わっていれば UI へ送る
    fn send_snapshot(&mut self) {
        if !self.ready {
            return;
        }
        let window = WindowView {
            maximized: self.window.is_maximized(),
            drag_hover: self.drag_hover,
        };
        let snapshot = self.app.snapshot(self.bundled, window);
        let Ok(json) = serde_json::to_string(&snapshot) else {
            return;
        };
        if json == self.last_sent {
            return;
        }
        if self
            .webview
            .evaluate_script(&snapshot_script(&json))
            .is_ok()
        {
            self.last_sent = json;
        }
    }

    /// 設定が変わっていればファイルへ保存する
    ///
    /// # Arguments
    /// * `force` - 変わっていなくても保存する (終了時)
    fn save_settings(&mut self, force: bool) {
        let Some(saver) = &self.saver else {
            return;
        };
        let settings = self.app.settings_to_save();
        let Ok(json) = serde_json::to_string(&settings) else {
            return;
        };
        match settings_save_action(self.last_saved.as_deref(), &json, force) {
            SaveAction::Skip => return,
            SaveAction::Remember => {}
            SaveAction::Write => saver.save(settings),
        }
        self.last_saved = Some(json);
    }
}

// ======================================================================
// テスト
// ======================================================================
#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const MONITOR: (i32, i32, u32, u32) = (0, 0, 1920, 1080);

    fn geometry(x: i32, y: i32) -> WindowGeometry {
        WindowGeometry {
            x,
            y,
            width: 1200,
            height: 720,
            maximized: false,
        }
    }

    /// モニター内に収まる位置は復元すること
    #[test]
    fn window_inside_monitor_is_restored() {
        assert!(title_bar_visible(&geometry(100, 100), MONITOR));
    }

    /// 左上が画面内でも、大半が右へはみ出してつかめない位置は復元しないこと
    #[test]
    fn window_mostly_off_right_edge_is_rejected() {
        assert!(!title_bar_visible(&geometry(1900, 100), MONITOR));
    }

    /// タイトルバーが画面の上へはみ出す位置は復元しないこと
    #[test]
    fn window_above_monitor_is_rejected() {
        assert!(!title_bar_visible(&geometry(100, -40), MONITOR));
    }

    /// 左へ大きくはみ出しても、タイトルバーが十分見えていれば復元すること
    #[test]
    fn window_partly_off_left_edge_is_restored() {
        assert!(title_bar_visible(&geometry(-1000, 100), MONITOR));
    }

    /// 下端の外にあるウィンドウは復元しないこと
    #[test]
    fn window_below_monitor_is_rejected() {
        assert!(!title_bar_visible(&geometry(100, 1070), MONITOR));
    }

    // ======================================================================
    // UI との境界
    // ======================================================================
    /// 画面状態を UI の受信関数を呼ぶスクリプトにすること
    #[test]
    fn snapshot_script_calls_receive_when_bridge_exists() {
        assert_eq!(
            snapshot_script(r#"{"a":1}"#),
            r#"window.__edgecut&&window.__edgecut.receive({"a":1})"#
        );
    }

    /// 窓の辺の指定を同じ向きのリサイズ方向にすること
    #[test]
    fn resize_edge_maps_to_same_direction() {
        assert_eq!(resize_direction(ResizeEdge::North), ResizeDirection::North);
        assert_eq!(
            resize_direction(ResizeEdge::NorthEast),
            ResizeDirection::NorthEast
        );
        assert_eq!(
            resize_direction(ResizeEdge::NorthWest),
            ResizeDirection::NorthWest
        );
    }

    /// テーマの指定をウィンドウのテーマにし、システムは OS に任せること
    #[test]
    fn window_theme_follows_setting() {
        assert_eq!(window_theme(ThemeMode::Dark), Some(Theme::Dark));
        assert_eq!(window_theme(ThemeMode::Light), Some(Theme::Light));
        assert_eq!(window_theme(ThemeMode::System), None);
    }

    /// 読み込み前の背景色を設定のテーマで決め、システムのときだけ OS に合わせること
    #[test]
    fn background_color_follows_theme() {
        assert_eq!(background_color(ThemeMode::Dark, false), DARK_BACKGROUND);
        assert_eq!(background_color(ThemeMode::Light, true), LIGHT_BACKGROUND);
        assert_eq!(background_color(ThemeMode::System, true), DARK_BACKGROUND);
        assert_eq!(background_color(ThemeMode::System, false), LIGHT_BACKGROUND);
    }

    // ======================================================================
    // ドラッグ & ドロップ
    // ======================================================================
    /// ドラッグの出入りで重ね表示を切り替え、ドロップしたパスを返すこと
    #[test]
    fn drag_drop_updates_hover_and_returns_dropped_paths() {
        let paths = vec![PathBuf::from("a.png"), PathBuf::from("b.png")];
        let enter = DragDropEvent::Enter {
            paths: paths.clone(),
            position: (0, 0),
        };
        assert_eq!(apply_drag_drop(false, enter), (true, None));
        assert_eq!(apply_drag_drop(true, DragDropEvent::Leave), (false, None));

        // 重ねている間の移動は状態を変えない
        let over = DragDropEvent::Over { position: (5, 5) };
        assert_eq!(apply_drag_drop(true, over), (true, None));
        let over = DragDropEvent::Over { position: (5, 5) };
        assert_eq!(apply_drag_drop(false, over), (false, None));

        // ドロップで重ね表示を解除し、パスを渡す
        let drop = DragDropEvent::Drop {
            paths: paths.clone(),
            position: (0, 0),
        };
        assert_eq!(apply_drag_drop(true, drop), (false, Some(paths)));
    }

    // ======================================================================
    // 閉じる・待ち方・保存
    // ======================================================================
    /// 一括トリミング中で中止を承諾していないときだけ閉じる前に確認すること
    #[test]
    fn close_is_confirmed_only_while_batch_runs_unconfirmed() {
        assert!(needs_close_confirm(true, CloseConfirm::None));
        assert!(needs_close_confirm(true, CloseConfirm::Asking));
        assert!(!needs_close_confirm(true, CloseConfirm::Confirmed));
        assert!(!needs_close_confirm(false, CloseConfirm::None));
        assert!(!needs_close_confirm(false, CloseConfirm::Asking));
    }

    /// 期限に応じて待ち方を切り替えること
    #[test]
    fn control_flow_depends_on_deadline() {
        let now = Instant::now();
        let later = now + Duration::from_millis(100);
        assert_eq!(next_control_flow(None, now), ControlFlow::Wait);
        assert_eq!(
            next_control_flow(Some(later), now),
            ControlFlow::WaitUntil(later)
        );
        // 期限に達したら待たずに再計算を始める
        assert_eq!(next_control_flow(Some(now), now), ControlFlow::Poll);
        assert_eq!(next_control_flow(Some(now), later), ControlFlow::Poll);
    }

    /// 期限が複数ある場合は早い方を使うこと
    #[test]
    fn earliest_deadline_is_chosen() {
        let now = Instant::now();
        let later = now + Duration::from_millis(100);
        assert_eq!(earliest(Some(later), Some(now)), Some(now));
        // 片方だけならその期限を使う
        assert_eq!(earliest(None, Some(later)), Some(later));
        assert_eq!(earliest(Some(later), None), Some(later));
        assert_eq!(earliest(None, None), None);
    }

    /// 起動直後は書かずに覚え、変更があったときだけ書くこと
    #[test]
    fn settings_are_written_only_when_changed() {
        // 初回は読み込んだ内容と同じなので書かない
        assert_eq!(
            settings_save_action(None, "{}", false),
            SaveAction::Remember
        );
        assert_eq!(
            settings_save_action(Some("{}"), "{}", false),
            SaveAction::Skip
        );
        assert_eq!(
            settings_save_action(Some("{}"), r#"{"a":1}"#, false),
            SaveAction::Write
        );
    }

    /// 終了時は変わっていなくても設定を書くこと
    #[test]
    fn settings_are_always_written_on_exit() {
        assert_eq!(settings_save_action(None, "{}", true), SaveAction::Write);
        assert_eq!(
            settings_save_action(Some("{}"), "{}", true),
            SaveAction::Write
        );
    }

    // ======================================================================
    // ウィンドウ位置の境界
    // ======================================================================
    /// ウィンドウが小さい場合は必要な幅をウィンドウの幅までに緩めること
    #[test]
    fn narrow_window_needs_only_its_own_width() {
        let g = WindowGeometry {
            width: 80,
            ..geometry(100, 100)
        };
        assert!(title_bar_visible(&g, MONITOR));
    }

    /// 重なりが必要量ちょうどなら復元し、1 px 足りなければ復元しないこと
    #[test]
    fn title_bar_overlap_threshold_is_inclusive() {
        let exact_x = 1920 - i32::try_from(MIN_VISIBLE_TITLE_WIDTH).expect("i32");
        assert!(title_bar_visible(&geometry(exact_x, 100), MONITOR));
        assert!(!title_bar_visible(&geometry(exact_x + 1, 100), MONITOR));
        let exact_y = 1080 - i32::try_from(MIN_VISIBLE_TITLE_HEIGHT).expect("i32");
        assert!(title_bar_visible(&geometry(100, exact_y), MONITOR));
        assert!(!title_bar_visible(&geometry(100, exact_y + 1), MONITOR));
    }

    /// モニターが原点以外にあっても判定できること
    #[test]
    fn secondary_monitor_with_offset_is_supported() {
        let second = (1920, 0, 1920, 1080);
        assert!(title_bar_visible(&geometry(2000, 100), second));
        assert!(!title_bar_visible(&geometry(100, 100), second));
    }

    // ======================================================================
    // ウィンドウ位置の記録
    // ======================================================================
    /// 最大化したウィンドウの実寸 (枠の分だけモニターからはみ出す)
    const MAXIMIZED: WindowGeometry = WindowGeometry {
        x: -8,
        y: -8,
        width: 1936,
        height: 1048,
        maximized: true,
    };

    /// 通常表示では現在の位置と大きさを記録し、最大化の記録を解除すること
    #[test]
    fn normal_window_geometry_is_recorded() {
        let observed = geometry(300, 200);
        assert_eq!(next_geometry(None, observed, false), Some(observed));
        let maximized = WindowGeometry {
            maximized: true,
            ..geometry(100, 100)
        };
        assert_eq!(
            next_geometry(Some(maximized), observed, false),
            Some(observed)
        );
    }

    /// 最大化しても元の位置と大きさを保ち、最大化したことだけを記録すること
    #[test]
    fn maximized_window_keeps_original_geometry() {
        let expected = WindowGeometry {
            maximized: true,
            ..geometry(100, 100)
        };
        // 通常表示から最大化した場合
        assert_eq!(
            next_geometry(Some(geometry(100, 100)), MAXIMIZED, false),
            Some(expected)
        );
        // 最大化で起動した場合 (復元した値が初期値になる)
        assert_eq!(
            next_geometry(Some(expected), MAXIMIZED, false),
            Some(expected)
        );
    }

    /// 最小化しても、最小化する前の位置・大きさと最大化の状態を保つこと
    #[test]
    fn minimized_window_keeps_previous_state() {
        let minimized = WindowGeometry {
            width: 0,
            height: 0,
            ..geometry(-32000, -32000)
        };
        let maximized = WindowGeometry {
            maximized: true,
            ..geometry(100, 100)
        };
        for current in [geometry(100, 100), maximized] {
            assert_eq!(next_geometry(Some(current), minimized, true), Some(current));
        }
    }

    /// 元の位置と大きさが分からないうちは、最大化・最小化の寸法を記録しないこと
    #[test]
    fn unknown_geometry_is_not_filled_from_maximized_or_minimized() {
        assert_eq!(next_geometry(None, MAXIMIZED, false), None);
        assert_eq!(next_geometry(None, geometry(-32000, -32000), true), None);
        // 最大化したまま最小化した場合
        assert_eq!(next_geometry(None, MAXIMIZED, true), None);
    }
}

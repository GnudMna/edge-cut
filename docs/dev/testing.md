# テストと品質チェック

## 品質チェック

`scripts/windows/check.ps1` で UI (TypeScript) の型検査・静的解析・テスト・ライセンス・脆弱性監査と、fmt / clippy / doc / 許可リスト同期 / deny / test / doctest を一括実行する。変更後はこれが通ることを確認する。cargo のコマンドは `--locked` 付きで実行し、`Cargo.lock` の更新漏れもエラーにする。

個別に実行する場合 (`check.ps1` は整形を `--check` で検査だけ行い、ファイルを書き換えない。失敗したら `cargo fmt --all` で整形する):

```bash
cargo fmt --all --check                   # 整形の検査 (check.ps1・pre-commit フックと同じ)
cargo fmt --all                           # 整形 (ファイルを書き換える)
cargo clippy --all-targets -- -D warnings # 静的解析 (警告はエラー扱い)
cargo deny check                          # 依存の脆弱性・ライセンス監査
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --document-private-items # rustdoc のリンク切れ検出
cargo test --all-targets                  # ユニット・統合テスト
cargo test --doc                          # doctest
cargo test <テスト名>                      # 単一テスト

pnpm --dir ui run typecheck               # UI の型検査
pnpm --dir ui run lint                    # UI の静的解析 (ESLint)
pnpm --dir ui test                        # UI のテスト (Vitest)
pnpm --dir ui run licenses:check          # UI に同梱する npm パッケージのライセンス検証
pnpm --dir ui audit --prod                # UI に同梱する npm パッケージの脆弱性監査
```

| スクリプト | 説明 |
| :--- | :--- |
| `windows/check.ps1` | 一括チェック (UI の型検査・静的解析・テスト・ライセンス・監査 / fmt / clippy / doc / 許可リスト同期 / deny / test / doctest) |
| `windows/test.ps1` | Rust のテスト (`cargo test --all-targets` と doctest)。UI のテストは含まない |
| `windows/clippy.ps1` | Clippy による静的解析 (`--all-targets`、警告はエラー扱い) |
| `windows/format.ps1` | `cargo fmt` で整形する (検査だけなら `cargo fmt --check`) |
| `windows/install-hooks.ps1` | Git フック (`scripts/git/hooks/`) を有効にする (`core.hooksPath` を設定) |
| `windows/check-pre-commit.ps1` | pre-commit フックから呼ばれる軽量チェック (`cargo fmt --check`) |
| `windows/uninstall-hooks.ps1` | `install-hooks.ps1` で有効にした Git フックを無効にする |

### Git フック

コミット・プッシュ時に品質チェックを自動実行する Git フックをリポジトリ同梱している。クローン後に一度だけ有効化する:

```powershell
./scripts/windows/install-hooks.ps1
```

| フック | 実行内容 | 所要時間の目安 |
| :--- | :--- | :--- |
| `pre-commit` | `cargo fmt --check` (`check-pre-commit.ps1`) | 数秒 |
| `pre-push` | `check.ps1` ([品質チェック](#品質チェック)) | 数分 |

無効化:

```powershell
./scripts/windows/uninstall-hooks.ps1
```

一時的なスキップ:

| 方法 | 用途 |
| :--- | :--- |
| `git commit --no-verify` | pre-commit のみスキップ |
| `git push --no-verify` | pre-push のみスキップ |
| `EDGE_CUT_SKIP_HOOK=1` | 両フックをスキップ |

`core.hooksPath` はローカル Git 設定 (`git config core.hooksPath`) に保存される。フック本体は `scripts/git/hooks/` に置き、バージョン管理する。フックは push するコミットではなく作業ツリーの内容を検査する。

### 静的解析と整形の設定

- `clippy::pedantic` を warn で有効化し、`unsafe_code` は deny (理由付きの `#[expect(unsafe_code, reason = ...)]` で許可するのは `src/app/single_instance.rs` の `win32` モジュールだけ)。`clippy::undocumented_unsafe_blocks` も warn で有効化し、`unsafe` ブロックには `// SAFETY:` コメントを必須とする。`clippy::unwrap_used` / `clippy::expect_used` も warn で有効化し、本体コードでは `unwrap` / `expect` を使わない (テストは `clippy.toml` で対象外。`build.rs` は理由付きの `#![expect]` で許可)
- rustfmt の `max_width` は 100
- doctest は Clippy の対象外のため、`src/lib.rs` の `#![doc(test(attr(deny(warnings))))]` で警告をエラーにする

## テスト構成

| 場所 | 内容 |
| :--- | :--- |
| 各モジュールの `#[cfg(test)]` | ユニットテスト |
| `tests/` | lib クレートの公開 API に対する統合テスト |
| `tests/malformed_image_test.rs` | 壊れた画像 (切り詰め・ランダム破損・寸法偽装・不正な ICC) を `open_image_with_icc` に通し、panic せず上限を守ることを確認する |
| `src/update/tests/` | 更新フローの結合テスト。ローカルの HTTP サーバーを GitHub の代わりに立て、最新リリース API から SHA-256・minisign 署名の検証までを通す (`msiexec` は起動しない)。更新プログラムの進行 (`flow`) の単体テストは `src/update/flow/tests.rs` |
| `tests/common/` | 画像生成ヘルパー。`src/test_helpers.rs` が `include!` してユニットテストでも共有する |
| `ui/src/**/*.test.{ts,tsx}` | UI のテスト (Vitest)。ズーム・パンの計算、表示用の文字列、ショートカットの判定、ライセンス式の判定。コンポーネントのテスト (`.test.tsx`、入力部品・ダイアログ・設定パネル・タイトルバー・ステータスバー・プレビューの操作・ショートカット・更新画面。canvas の描画結果は対象外) は React Testing Library を使い (共有ヘルパーは `ui/src/test/`)、ファイル先頭の `// @vitest-environment jsdom` で DOM を用意する (それ以外は Node 環境) |

## 依存関係の監査

[`deny.toml`](../../deny.toml) で依存関係の脆弱性・ライセンス・取得元を検証する。Windows (`x86_64-pc-windows-msvc`) のみを対象にする。

依存を追加する場合は `deny.toml` の許可ライセンス (パーミッシブのみ) に収まるか確認し、`about.toml` の許可リストも同じ内容に揃える。許可ライセンスとターゲットの差分は `scripts/common/license-allowlist-check.ps1` が検出し、`check.ps1` から呼び出される。

UI に同梱する npm パッケージ (`ui/package.json` の `dependencies` とその依存) も同じ許可リストで検証する (`ui/scripts/check-licenses.mjs` が `deny.toml` の `allow` を読む)。ビルド時だけ使う `devDependencies` は配布物に含まれないため対象外とする。脆弱性は `pnpm audit --prod` で監査する。

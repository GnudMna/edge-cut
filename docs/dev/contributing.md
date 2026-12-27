# 開発への参加

ブランチ・コミットの規約、コーディング規約、ドキュメントの配置ルールをまとめる。

## Git 運用

### ブランチ

- 作業ブランチは最新の `origin/develop` から切り、Pull Request の向き先も `develop` にする。`main` へはリリースのときだけ、`release/v{version}` から取り込む ([ブランチの流れ](#ブランチの流れ))
- upstream は `develop` (`main`) にしない。`origin/develop` を起点にブランチを作ると、既定では upstream が `origin/develop` になるため、`--no-track` を付ける
- 1 ブランチ 1 目的にする。無関係な修正は別ブランチに分ける
- ブランチ名は `<prefix>/<kebab-case>`。後半は内容が分かる英小文字・数字・ハイフンで書く (例: `fix/update-signature-check`, `refactor/split-large-files`)
- prefix は次から選ぶ。新機能と既存機能の変更はどちらも `feature` を使う (`feat` / `update` は使わない)

| prefix | 用途 | コミットの Type |
| :--- | :--- | :--- |
| `feature` | 新機能・既存機能の変更 | `Feat` / `Update` |
| `fix` | 不具合修正 | `Fix` |
| `refactor` | 挙動を変えない内部の整理 | `Refactor` |
| `perf` | パフォーマンス改善 | `Perf` |
| `chore` | ビルド・依存・設定・開発環境 | `Chore` |
| `docs` | ドキュメント | `Docs` |
| `test` | テストの追加・修正 | `Test` |
| `security` | 脆弱性・防御の強化 | `Security` |
| `release` | `release/v{version}` の形式 | `Release` |

### ブランチの流れ

```text
feature/* (fix/* など)
  ↓ Squash
develop
  ↓ ブランチを切る
release/v{version}
  ↓ Merge Commit
main
  ↓ Merge Commit
develop
```

| 向き | マージ方法 | 内容 |
| :--- | :--- | :--- |
| 作業ブランチ → `develop` | Squash | 通常の変更。1 Pull Request が 1 コミットになる |
| `develop` → `release/v{version}` | ブランチを切る | リリース準備。バージョン更新と署名までをここで行う |
| `release/v{version}` → `main` | Merge Commit | リリースの取り込み。`main` はリリース済みの状態だけを持つ |
| `main` → `develop` | Merge Commit | `release/v{version}` のコミットと `main` の履歴を `develop` へ戻す |

- `release/v{version}` は `main` へ取り込んだ後に削除する。手順は [リリース](release.md) に従う
- `main` へ直接コミットしない。`develop` と `main` の差はリリース時の取り込みだけにする

### worktree

`git worktree` で作ったブランチは `<ユーザー名>/<作業名>` のような自動の名前が付く。そのまま使わず、最初のコミットの前に規約の名前へ改める。

```powershell
git fetch origin develop

# 新しくブランチを切る (develop を checkout しない)
git switch --no-track -c <prefix>/<kebab-case> origin/develop

# 自動命名のブランチを使う (origin/develop より進んでいないことを確認する)
git branch -m <prefix>/<kebab-case>
```

- `develop` は別の worktree が checkout していることがあるため、worktree 内で `develop` を切り替えて `git pull` しない。常に `git fetch` して `origin/develop` を起点にする
- 起点が古いときは、未 push に限り `git rebase origin/develop` で取り込む

### コミット

- コミットメッセージは `<Type>: <日本語の要約>`。Type は上表の `Feat` / `Update` / `Fix` / `Refactor` / `Perf` / `Test` / `Docs` / `Chore` / `Security` (リリースは `Release: v{version}`)
- 要約は体言止めで、不具合は症状と修正を書く (例: `Fix: 更新確認で署名の検証に失敗する問題を修正`)。句点は付けない
- 1 コミット 1 目的にする。コードを変えたら、対応するテストとドキュメントを同じコミットに含める
- 利用者に影響する変更は [CHANGELOG.md](../../CHANGELOG.md) の `Unreleased` に同じコミットで追記する ([CHANGELOG の書き方](#changelog-の書き方))
- [Git フック](testing.md#git-フック) を有効にしておく。`--no-verify` や `EDGE_CUT_SKIP_HOOK` でのスキップは、原因が分かっていて Pull Request に理由を書けるときだけにする

### CHANGELOG の書き方

[CHANGELOG.md](../../CHANGELOG.md) は利用者が読む文書で、配布物にも同梱する。書き方の規約は CHANGELOG.md には書かず、ここに置く。形式は [Keep a Changelog](https://keepachangelog.com/ja/1.1.0/)、バージョン番号は [Semantic Versioning](https://semver.org/lang/ja/) に従う。

各リリースは次の節で、この順に分類する。該当が無い節は省略する。

| 節 | 内容 |
| :--- | :--- |
| **Breaking changes** | 互換性のない操作・動作の変更と移行方法 |
| **Added** | 新機能 |
| **Changed** | 既存機能の変更 |
| **Fixed** | 不具合修正 |
| **Security** | 脆弱性・防御の強化 |
| **Removed** | 削除した機能 |

- 利用者に影響する変更だけを書く。テスト・リファクタリング・開発用スクリプト・ドキュメント整理・依存更新など、利用者から見えない変更は書かない (セキュリティ修正の依存更新は除く)
- ライブラリクレート `edge_cut` は利用者向けに提供していないため、公開 API の変更 (構造体のフィールド追加など) は書かない
- 1 項目 1 文で、100 字程度までにする。補足は入れ子の箇条書きにする
- 文末は「〜した」とせず、「〜を追加」「〜を修正」のように体言止めにする (動詞は「〜する」の形)
- 利用者から見た症状と、変更後の挙動を書く。原因や内部実装の説明は書かない
- 識別子・キー名・ファイル名の列挙は避け、必要なものだけ書く
- `release.ps1` が `Unreleased` 節を読むため、`## Unreleased` とその下の `###` 見出しの構造を崩さない。既存のバージョン節は編集しない

### Pull Request

- 作成前に [品質チェック](testing.md#品質チェック) を通す。通せなかった項目は本文に書く
- 向き先は `develop`。リリースのときだけ [ブランチの流れ](#ブランチの流れ) の向きに従う
- タイトルはコミットメッセージと同じ `<Type>: <日本語の要約>` にする。`develop` への Squash で、タイトルとその参照番号がコミットの件名、本文がコミットの本文になる。テンプレート (`.gitea/default_merge_message/SQUASH_TEMPLATE.md`) は件名だけを定める。本文は Gitea が Pull Request の本文と `Co-authored-by:` から組み立てるため、テンプレートに `${PullRequestDescription}` を入れると本文が二重になる。リリースの Merge Commit は `MERGE_TEMPLATE.md` が件名と本文 (Pull Request の本文) を定める
- 本文は [テンプレート](../../.gitea/PULL_REQUEST_TEMPLATE.md) に沿って書く。項目は次のとおり

| 項目 | 内容 |
| :--- | :--- |
| 概要 | 何を変えたか。不具合修正なら症状と原因 |
| 変更内容 | 具体的な変えた内容 |
| 動作確認 | 実行した品質チェックと手動確認の内容 |
| 備考 | 見送ったこと・未確認の点・レビューで見てほしい点など (無ければ空でよい) |

- 本文がそのままコミットの本文になるため、Squash 後も履歴として読める内容にする

## コーディング規約

規約は `.claude/rules/` に置く (Claude Code では対象ファイルを扱うときに自動で読み込まれる)。

| ファイル | 対象 | 内容 |
| :--- | :--- | :--- |
| `comments.md` | `*.rs` | コメントの文体 (常体・句点・半角括弧)、セクション区切り、`///` の構成 (`pub fn` は必須)、テストの記述 (`〜すること`) |
| `imports.md` | `*.rs` | `use` 文のグループ順 (`std` → 外部クレート → `super` / `crate`)・空行・アルファベット順 |
| `docs.md` | ドキュメント (`docs/`・`README.md`・`CHANGELOG.md` など) | 文体・文書ごとの書き分け |

Claude Code 向けには、品質チェック (`/check`) と CHANGELOG 追記 (`/changelog`) のスキルを `.claude/skills/` に、共有の権限設定を `.claude/settings.json` に置く。個人用の上書きは `.claude/settings.local.json` (Git 管理外) に置く。

## ドキュメントの配置

ドキュメントは読み手ごとに分け、同じ説明は 1 か所にだけ書く。ほかの文書からはリンクで参照する。

| 置き場所 | 読み手 | 書くこと |
| :--- | :--- | :--- |
| `README.md` | 初めて使う人 | 概要・主な機能・動作要件とインストール・クイックスタート・ドキュメント索引 |
| `docs/user/introduction.md` | 利用者 | 同梱ドキュメントの表紙 (概要・はじめて使う手順・ページ一覧) |
| `docs/user/usage.md` | 利用者 | 基本操作 (画面構成・基本的な流れ・プレビュー・メニュー・ショートカット・更新) |
| `docs/user/adjust.md` | 利用者 | 仕上がりの調整 (トリミングの細かい設定・背景色) |
| `docs/user/output.md` | 利用者 | 保存と一括処理 (出力形式・出力ファイル名・自動保存・一括トリミング) |
| `docs/user/how-it-works.md` | 利用者 | 背景色の検出・余白の判定・トリミングの仕組み |
| `docs/user/formats.md` | 利用者 | 対応形式・保存時の変換・ICC / EXIF の扱い・読み込み上限 |
| `docs/user/troubleshooting.md` | 利用者 | 症状別の確認事項 |
| `docs/dev/` | 開発者 | 環境構築・テスト・アーキテクチャ・リリース・開発規約 (CHANGELOG の書き方を含む) |
| `CHANGELOG.md` | 利用者 | バージョンごとの変更。書き方の規約は書かない (`release.ps1` が `Unreleased` 節を読むため移動しない) |
| `CLAUDE.md` | Claude Code | コマンド・構成の要約・間違えやすい点・規約への参照 |

- 操作・表示が変わる変更では、該当する `docs/user/` のページも同じ変更で更新する
- `docs/user/` は配布物に HTML で同梱するため、開発者向けの記述 (内部名・実装詳細・ビルド手順) を書かない。相対リンクは `docs/user/` 内のページに限る (外を指す相対リンクはリンク検証で失敗する)

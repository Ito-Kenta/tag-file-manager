# Tag File Manager

macOS 向けのローカルフォルダブラウザです。既存のフォルダ構成は変えず、画像と動画をグリッドで閲覧できます。

## できること

- フォルダ選択ダイアログからフォルダを開く
- 左サイドバー、中央グリッド、右インスペクタの3ペインで閲覧する。ペイン幅はドラッグで変更でき、次回起動時に復元する
- ツールバーのパンくず、サムネイルサイズ、並び替え（名前・更新日時・サイズ）を使う
- 左サイドバーでフォルダ階層を辿り、メイン領域で直下のフォルダとファイルをグリッド表示する
- フォルダを開く / 上の階層へ戻る
- JPEG / PNG / GIF / WebP / HEIC などの画像と、MP4 / MOV などの動画サムネイルを非同期表示する
- 画像、または MP4 / MOV をダブルクリックしてプレビューする（動画は再生・一時停止・シーク、Esc で閉じる）
- 隠しファイルは既定で表示しない
- 元ファイルのコピー・移動・変更はしない

ファイル操作と横断検索は対象外です。選択したファイルのタグ、ノート、評価、参照元URLはインスペクタから編集し、中央の SQLite に保存します。元ファイルには書き込みません。

## メタ情報の既知の制約

この段階のメタ情報DBでは、誤って別ファイルへタグを移すより、新しい行として扱い古いメタ情報を missing で残す方を優先します。

1. Preview や Photoshop などの置き換え保存では、タグは新しいファイルに引き継がれません。古いタグは missing として残ります。
2. APFS 以外のボリュームでは、ファイルIDによる自動追従をしません。
3. 既存行の作成日時は埋められません。
4. 迷うケースの確定は次のカードで扱います。

## 必要な環境

- macOS 11 以降
- Xcode Command Line Tools（`xcode-select --install`）
- Rust **1.101.0**（`rust-toolchain.toml` で固定。`rustup` 利用時はリポジトリ内で自動選択されます）
  - 依存クレート（`cargo-platform` 0.3.5 など）の都合で、最低でも **Rust 1.97** が必要です（`src-tauri/Cargo.toml` の `rust-version`）
- Node.js **22.12 以降**（22.x または 24.x を推奨。Vitest の要件）

Tauri 2 の前提は [公式ドキュメント](https://v2.tauri.app/start/prerequisites/) を参照してください。

## セットアップ

```bash
# Rust（未導入なら）
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 固定ツールチェーンの確認（rust-toolchain.toml に従い 1.101.0 が入ります）
rustup show
rustc --version

# Node.js 22.12 以降を用意したうえで依存関係を入れる
node --version
npm install
```

## 起動手順（macOS）

```bash
# 開発起動（ネイティブウィンドウが開きます）
npm run tauri dev

# リリースビルド
npm run tauri build
```

起動後、「フォルダを開く」から閲覧したいフォルダを選んでください。

サムネイルは Quick Look（`QLThumbnailGenerator`）で生成し、`~/Library/Caches/com.tagfilemanager.app/thumbnails` に保存します。iCloud などの dataless / placeholder ファイルは、サムネイル生成のための自動ダウンロードを避けるためスキップします。

## 開発用コマンド

```bash
# フロントエンド
npm run lint
npm run typecheck
npm test
npm run build

# Rust
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Pull Request と `main` への push では、GitHub Actions が上記の lint / 型チェック / テストに加え、macOS 上での Objective-C / Quick Look 連携コードのコンパイルと clippy を実行します。

## 権限

Tauri の capability はダイアログ操作に限定しています。ファイル一覧とサムネイル生成は Rust 側で行い、asset protocol の静的許可はアプリ専用キャッシュ（`$APPCACHE`）だけです。プレビュー用の media protocol は、いま選択しているフォルダだけを配信します。参照元URLは http/https のみ許可し、既定のブラウザで開く処理も Rust 側のコマンドに閉じます。

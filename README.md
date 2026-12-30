# Tag File Manager

macOS 向けのローカルフォルダブラウザです。既存のフォルダ構成は変えず、画像と動画をグリッドで閲覧できます。

## できること

- フォルダ選択ダイアログからフォルダを開く
- 左サイドバーでフォルダ階層を辿り、メイン領域で直下のフォルダとファイルをグリッド表示する
- フォルダを開く / 上の階層へ戻る
- JPEG / PNG / GIF / WebP / HEIC などの画像と、MP4 / MOV などの動画サムネイルを非同期表示する
- 画像、または MP4 / MOV をダブルクリックしてプレビューする（動画は再生・一時停止・シーク、Esc で閉じる）
- 隠しファイルは既定で表示しない
- 元ファイルのコピー・移動・変更はしない

タグ、ノート、ファイル操作、監視、横断検索は対象外です。将来メタ情報を中央の SQLite に置く場合でも、一覧行にはサイズ・更新日時・inode を載せてあるので、パス以外の識別子へ移行できます。

## 必要な環境

- macOS 11 以降
- Xcode Command Line Tools（`xcode-select --install`）
- Rust（stable）
- Node.js 20 以降

Tauri 2 の前提は [公式ドキュメント](https://v2.tauri.app/start/prerequisites/) を参照してください。

## 起動手順（macOS）

```bash
# 依存関係
npm install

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

## 権限

Tauri の capability はダイアログ操作に限定しています。ファイル一覧とサムネイル生成は Rust 側で行い、asset protocol の静的許可はアプリ専用キャッシュ（`$APPCACHE`）だけです。プレビュー用の media protocol は、いま選択しているフォルダだけを配信します。

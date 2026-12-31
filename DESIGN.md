# デザイン方針

Eagle に近い、密で走査しやすい 3 ペインの資産ブラウザ。サムネイルと動画が主役で、装飾は最小限にする。ライト / ダークは同じトークン名で切り替える。

## パレット

| 役割 | Light | Dark |
| --- | --- | --- |
| 背景 `--bg` | `#f4f5f7` | `#1b1d22` |
| サイドバー `--bg-sidebar` | `#eceef2` | `#20232a` |
| インスペクタ `--bg-inspector` | `#f7f8fa` | `#20232a` |
| 本文 `--fg` | `#1c1f26` | `#eef1f6` |
| 補助文字 `--fg-muted` | `#545d6e` | `#b4bccb` |
| アクセント `--accent` | `#2454d6` | `#8aabff` |
| 入力面 `--bg-field` | `#dde1e8` | `#323844` |
| 入力枠 `--border-control` | `#868e9e` | `#6b7384` |
| ペイン境界 `--pane-divider` | `#b7becc` | `#5a6272` |
| 選択面 `--bg-selected` | `#e4ebfb` | `#2a3658` |

補助文字は通常面・ホバー面・選択面でおよそ 4.5:1 以上。入力は静止時に `--bg-field` で識別し、ホバー時の枠とフォーカスリングで境界をおよそ 3:1 にする。`--bg-sidebar` は不透明。macOS の sidebar vibrancy との見え方は実機確認が必要。

ダーク値は `--dark-*` に一度だけ置き、`prefers-color-scheme` と `:root[data-theme="dark"]` から参照する。

## トークン

- 余白: `--space-1` 4 / `--space-1-5` 6 / `--space-2` 8 / `--space-3` 12 / `--space-4` 16 / `--space-5` 24 / `--space-6` 32。グリッド padding 16px、カード padding 8px・内側 gap 6px は仮想スクロールの行高計算と一致させる。
- 文字: `--font-size-sm` 11 / `--font-size-md` 12 / `--font-size` 13 / `--font-size-lg` 15 / `--font-size-xl` 18。
- 角丸: `--radius-sm` 4 / `--radius` 6 / `--radius-lg` 8 / `--radius-pill` 999。カードを大きな角丸や影で浮かさない。
- 影はウェルカムとタグ候補だけ。グリッドカードには付けない。
- ペインのドラッグ当たり判定は `--pane-gap` 8px のまま。見た目は中央 1px の `--pane-divider`。

## ボタン 3 階層

1. **primary** … 薄いアクセント面。主操作（フォルダを開く）だけ。
2. **normal** … 通常は文字のみ。ホバー時だけ薄い背景と枠。
3. **icon** … アイコンのみ。ホバー時だけ背景。

ボタンを太い枠や強い塗りで目立たせない。

## 選択とフォーカス

選択は背景色だけに頼らない。

- グリッドカード: カード全面の塗りは使わない。サムネイル内側の 1.5px アクセントリングと、ファイル名の semibold で示す。
- サイドバー項目: 選択面、アクセント文字、左 2px のアクセントバー、semibold。
- キーボードフォーカス: `--focus-ring`（2px）。プレビューのシークバーも含む。

## モーション

120ms。変化させるのは color / background-color / border-color / opacity / outline / 小さな box-shadow のみ。`prefers-reduced-motion: reduce` では実質無効。レイアウトを動かすアニメーション、大きな影、blur / backdrop-filter は使わない。

## パフォーマンスと幅

1 万件の仮想スクロールを前提に、カード寸法（padding / gap / ファイル名 2 行 / 種類行）は変えない。最小ウィンドウ幅は 880px。980px 以下ではツールバーの補助ラベルを `--font-size-sm` にする。

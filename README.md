# Shizuku

ガラスのように屈折するUIを持つ、ネイティブのWebブラウザです。ElectronやHTML製のUIは使っていません。
名前、アイコン、画面構成は独自のもので、Apple社とは関係ありません。

| OS | 言語 | エンジン | ガラス |
|---|---|---|---|
| Windows / macOS / Linux | Rust | Chromium（CEF 158） | `wgpu`の自作シェーダー |
| Android 11以降 | Kotlin + Rust共通部 | 標準WebView（Chromium系） | 自作シェーダー（13以降。12はぼかし、11は半透明） |
| iOS / iPadOS 26以降 | Swift + Rust共通部 | WebKit | OS標準の`glassEffect` |

iOS版がWebKitなのは、Appleの規則で他のエンジンを使える地域と条件が限られるためです。

## 入手

GitHub Actionsの`build`の実行結果から、各OS版をダウンロードできます。署名はしていないため、初回起動時にOSの警告が出ます。
iOS版は署名なしの`.ipa`なので、実機に入れるには自分の証明書での署名が必要です。

## 構成

- `design/tokens.json` 全OSで共通の見た目と動きの数値
- `crates/core` URL判定、履歴、ブックマーク、設定、タブの保存、バネ
- `crates/glass` 屈折、色のにじみ、融合、縁の光を描くシェーダー
- `apps/desktop`, `apps/android`, `apps/ios` 各アプリ

## ビルド（PC版）

Rust、CMake、Ninja、Python 3が必要です。WindowsではVisual StudioのC++ツールも必要です。Chromiumは初回に自動でダウンロードされます。

```sh
python3 scripts/package.py   # dist/ に完成品ができる
cargo test                   # 共通部とガラスのテスト
```

Linuxで動かすには`libxkbcommon-x11`とVulkanドライバーが必要です。

環境変数: `SHIZUKU_DATA`（データの保存先）、`SHIZUKU_SOFTWARE_PAINT=1`（表示が乱れるとき、GPUでの画像共有を止める）、`SHIZUKU_FPS=120`（描画の最大fpsを固定する。通常は画面のリフレッシュレートに自動で合わせる）

## できないこと

- Chrome拡張機能
- Netflixなどの保護された動画
- 端末間の同期
- PC版: ページ内のドラッグ＆ドロップ、HTTP認証、ダウンロード履歴の保存

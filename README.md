# Shizuku

ガラスのように屈折するUIを持つ、ネイティブのWebブラウザです。ElectronやHTML製のUIは使っていません。
名前、アイコン、画面構成は独自のもので、Apple社とは関係ありません。

| OS | 言語 | エンジン | ガラス |
|---|---|---|---|
| Windows / macOS / Linux | Rust | Chromium（CEF 158） | `wgpu`の自作シェーダー |
| Android 11以降 | Kotlin + Rust共通部 | 標準WebView（Chromium系） | 自作シェーダー（13以降。12はぼかし、11は半透明） |
| iOS / iPadOS 26以降 | Swift + Rust共通部 | WebKit | OS標準の`glassEffect` |

iOS版がWebKitなのは、Appleの規則で他のエンジンを使える地域と条件が限られるためです。

見た目は「Liquid Glass」と「M3 Expressive」を設定で切り替えられます。macOS 26以降とiOSのガラスはOS標準、AndroidのM3 ExpressiveはGoogleのCompose部品です。
それ以外のガラスは自作で、iOS 26のシミュレーターの写真から測った色・屈折・ぼかし・影・バネの数値に合わせています（`scripts/measure.py`、照合は`crates/glass/tests/render.rs`）。

## 主な機能

- 広告・追跡ブロック（EasyList、EasyPrivacyなど。サイトごとに停止可）
- Chrome拡張機能（PC版、Manifest V3）と、全OS共通のShizuku拡張機能
- 他のブラウザからの移行（ブックマークなど）、既定のブラウザへの設定（PC版とAndroid版）
- AIによる操作（下記）

### AI

- **内蔵のAI**: 自分のAnthropic APIキーを設定に入れ、アドレス欄に頼みたいことを書いて「AIに頼む」を選びます。キーは端末の鍵保管庫に入ります。料金はAnthropicから自分に請求されます。
- **外部のAI**（PC版）: 「AIの設定」で「ほかのAIに操作を許可」をオンにし、「接続設定をコピー」を使うAIのMCP設定に貼ります（中身は`shizuku --mcp`）。
- **PCのAIからスマホを操作**: PCの「AIの設定」→「スマホとつなぐ」で「スマホの操作」をオンにし、「スマホを追加」に出るQRコードを、スマホのShizuku（AIの設定→「PCや外のAIとつなぐ」）で読み取ります。同じWi-Fiの中だけで、暗号化して直接つながります。PCのAIには、道具の`device`にスマホの番号が出ます。Windowsでは初回にファイアウォールの確認が出るので、プライベートネットワークで許可してください。
- **外のClaudeアプリから操作**: Claudeのスマホアプリは、インターネット上のMCPサーバーしか使えません。そこで、自分のCloudflareアカウントに中継（`relay/`）を作り、Shizukuがそこにつなぎにいきます。Cloudflareの無料枠で動く想定です。手順は下にあります。Androidでは、同じスマホのClaudeアプリからも操作できます（試作。通知を出して裏で動き続けますが、省電力機能で止められることがあります）。iPhoneはShizukuを画面に出している間だけ操作できます。
- 画面の画像ではなく、文字の要約と番号でページを操作します。成功した手順は保存して、次からAIなしで実行できます。
- AIは専用のタブと専用のCookieで動きます。ログイン済みのサイトを使うとき、購入・送信・削除の前、端末内のアドレスを開くときは確認が出ます。
- ページに書かれた偽の指示にAIがだまされる危険は、完全には無くせません。大事な操作の確認は必ず読んでください。
- **確認なしで全部まかせる**（AIの設定。最初はオフ）: オンにすると確認が一切出なくなり、AIのタブは利用者と同じログイン状態・履歴の普通のタブになります。AIは、開いているすべてのタブ、プライベートタブ、ブックマーク、履歴、設定、拡張機能、ダウンロード、ファイルの添付、ページの確認画面への答えまで操作できます。保存したログインとカードはShizukuが直接入力し、値はAIに見せません。「止める」と操作の記録は残り、このスイッチだけはAIからは変えられません。悪意のあるページがAIをだました場合も確認なしで実行されるので、分かったうえで使ってください。
- 添付できるファイルは、PCではダウンロード・書類・ピクチャ・ビデオ・デスクトップの中、AndroidではShizukuでダウンロードしたものと写真（許可した場合）、iPhoneでは「ファイル」のShizukuフォルダーの中だけです。
- どちらの接続も最初はオフで、機器ごとに取り消せます。確認は、操作される側の画面に出ます。中継は内容を保存しませんが、AIが読んだページの内容が通ります。
- 内蔵AIの既定モデルは、Anthropic側で30日間のデータ保持が必要です。モデルが断った依頼は、自動で別のモデルに回ることがあります。

#### 中継の作り方

1. Shizukuの「スマホとつなぐ」（スマホでは「PCや外のAIとつなぐ」）で「① 中継の鍵をコピー」を押します。
2. 「② 自分の中継を作る」でCloudflareの画面を開き、ログインして、`DEVICE_KEY`に鍵を貼り付けて作成します。リポジトリを選ぶ画面になったら、このリポジトリのコピー（フォーク）を選び、Root directory（Path）を`relay`、Deploy commandを`npx wrangler deploy`にして作成し、できたWorkerの「Settings」→「Variables and Secrets」に`DEVICE_KEY`をSecretとして追加します。画面から作れないときは、このリポジトリの`relay`フォルダーで`npm install`、`npx wrangler login`、`npx wrangler secret put DEVICE_KEY`、`npx wrangler deploy`の順に実行します。
3. できたアドレス（`https://shizuku-relay.○○.workers.dev`）を「③ 中継のアドレスを入れる」に入れます。
4. Claudeの設定でカスタムコネクタを追加し、アドレスに`/mcp`を付けて入れます。開いたページに「④ ログイン番号を出す」の番号を入れます。

スマホも中継につなぐときは、中継を設定したPCのQRコードを読み取ると、アドレスと鍵がスマホに入ります。オンにするのはスマホ側です。

### Shizuku拡張機能

`extension.json`とJavaScript、CSSを入れたフォルダーです。見本は`extensions/`にあります。`python3 scripts/pack.py フォルダー`で1つの`.shizuku`ファイルになり、全OSで追加できます。

| `extension.json` | 内容 |
|---|---|
| `id`, `name`, `version`, `description` | `id`は英小文字・数字・`-` |
| `permissions` | `storage`（保存）、`tabs`（新しいタブ）、`copy`、`notify` |
| `scripts` | `matches`、`exclude`、`js`、`css`、`at`（`start`か`end`） |
| `block` | 止める通信の宛先（例 `*://*.example.com/*`） |
| `commands` | メニューに出る操作。`id`、`title`、`key`（例 `Ctrl+Shift+L`） |

JavaScriptからは`shizuku.storage.get/set/remove`、`shizuku.onCommand`、`shizuku.openTab`、`shizuku.copy`、`shizuku.notify`を使えます。

## 入手

GitHub Actionsの`build`の実行結果から、各OS版をダウンロードできます。`v`で始まるタグを付けると`release`が全OS版をまとめて公開します。
Ubuntu 24.04以降では`.deb`を使ってください。`.tar.gz`版はChromiumの安全機構がUbuntuに止められるため起動しません。
署名はしていないため、初回起動時にOSの警告が出ます。Android版は毎回同じ鍵で署名するので、上書きで更新できます。この鍵は公開しているため、署名は配布元の証明になりません。APKはこのリポジトリからだけ入れてください。iOS版は署名なしの`.ipa`なので、実機に入れるには自分の証明書での署名が必要です。

## 構成

- `design/tokens.json` 全OSで共通の見た目と動きの数値
- `crates/core` URL判定、履歴、ブックマーク、設定、タブの保存、バネ、広告ブロック、拡張機能、AI、スマホや中継との接続
- `relay` 外のAIとつなぐ中継（Cloudflare Workers）
- `crates/glass` 屈折、ぼかし、融合、縁の光を描くシェーダー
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

- Netflixなどの保護された動画（Googleとの契約が必要）と、配布版ChromiumにないH.264/AACの動画（PC版）。自分でこれらを有効にして作ったCEFがあれば、`CEF_PATH`で指定して組み込めます（特許の使用料は配る人の責任になります）
- Manifest V2の拡張機能（現在のChromeも非対応）、スマホ版でのChrome拡張機能
- 一部のChrome拡張機能の機能（`userScripts`を使うTampermonkeyなど、タブのグループ、Googleアカウントの`getAuthToken`）
- `activeTab`を「押したときだけ」に限ること。そのため、追加時に「すべてのサイト」の許可として確認します
- Googleアカウントでの同期（クラウドドライブ内のフォルダーを使う同期はPC版にあります）
- iPhoneの既定のブラウザにすること（Appleの承認が必要）

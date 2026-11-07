# kjr-browser

ブラウザの仕組みを理解するために、レンダリングエンジンをフルスクラッチで作る学習プロジェクト。

URL を受け取ってからピクセルを画面に描くまでの全工程を、Rust で自分の手で実装する。
OS の WebView やブラウザエンジンは一切使わない。

```text
URL → [Network] → HTML → [Parser] → DOM → [Style] → スタイルツリー
    → [Layout] → レイアウトツリー → ディスプレイリスト → [Paint] → ピクセル
```

計画の全体像は [docs/learning-plan.md](docs/learning-plan.md) を参照。

## 進捗

| Phase | テーマ | 状態 |
|-------|-------|------|
| 1 | 画面に描画する (ウィンドウ・矩形・テキスト) | ✅ 完了 |
| 2 | HTML → DOM → 画面 | ✅ 完了 |
| 3 | CSS スタイル適用 | ✅ 完了 |
| 4 | レイアウトエンジン | ✅ 完了 |
| 5 | ネットワーク | 未着手 |
| 6 | インタラクション | 未着手 |

## ディレクトリ構成

```text
├── engine/              トイレンダリングエンジン
│   └── src/
│       ├── main.rs          イベントループ・ウィンドウ・スクロール (Phase 1)
│       ├── html.rs          HTML パーサ: テキスト → DOM (Phase 2)
│       ├── dom.rs           DOM ツリーの定義 (Phase 2)
│       ├── css.rs           CSS パーサ: テキスト → スタイルシート (Phase 3)
│       ├── style.rs         スタイル解決: DOM + CSS → スタイルツリー (Phase 3)
│       ├── layout.rs        レイアウト: スタイルツリー → 位置と大きさを持つ箱 (Phase 4)
│       ├── display_list.rs  レイアウトツリー → 描画コマンドの列
│       ├── paint.rs         ラスタライズ (描画コマンド → ピクセル)
│       └── text.rs          フォント処理 (文字の幅を測る・グリフを描く)
└── docs/
    └── learning-plan.md     フェーズ別の学習計画
```

モジュール名はレンダリングパイプラインの工程名に揃えてある。
Phase が進むごとに `net.rs` (HTTP) などが engine/src/ に増えていき、
ディレクトリ一覧がそのままパイプライン図になる。

## 技術スタック

| クレート | 用途 |
|---------|------|
| winit | クロスプラットフォームのウィンドウ管理とイベントループ |
| softbuffer | ウィンドウへのピクセル書き込み (GPU 不使用) |
| tiny-skia | CPU ラスタライザ (図形 → ピクセル) |
| fontdue | フォントラスタライザ (文字 → グリフ画像) |

## ビルド・実行

```bash
cd engine
cargo run
```

起動すると、パースした DOM ツリーと、`<style>` から取り出した CSS が
標準出力にダンプされる。表示するページは `engine/src/main.rs` の
`SAMPLE_HTML` を書き換えて試せる (HTML も CSS もその場で反映される)。

手元の HTML ファイルを開くこともできる:

```bash
cargo run -- path/to/page.html
```

ホイール・矢印キー・Space・PageUp/PageDown・Home/End でスクロールできる。
ウィンドウの幅を変えると、レイアウトがやり直されて折り返し位置が追従する。

Linux で必要なパッケージ:

```bash
# winit がキーボード処理のために実行時にロードする
sudo apt install libxkbcommon-x11-0
# 描画に使うフォント (1 つも見つからないと起動時にエラーで終了する)
sudo apt install fonts-dejavu-core fonts-ipafont-gothic
```

フォントはバンドルせず、実行環境のシステムフォントを探して使う。
探索パスは `engine/src/text.rs` の `FONT_PATHS` にあり、
日本語は先頭のフォントに無い字を後続のフォントで補う (フォントフォールバック)。
別の環境で「フォントが見つからない」と出た場合は、この一覧にパスを追加する。

## テスト

```bash
cd engine
cargo test
```

## 参考資料

- [Let's build a browser engine!](https://limpet.net/mbrubeck/2014/08/08/toy-layout-engine-1.html) - Matt Brubeck による Rust 製トイブラウザチュートリアル
- [Web Browser Engineering](https://browser.engineering/) - ブラウザの仕組みを体系的に解説する教科書
- [Robinson](https://github.com/mbrubeck/robinson) - 上記チュートリアルの参考実装
- [Servo](https://github.com/servo/servo) - Mozilla の Rust 製ブラウザエンジン

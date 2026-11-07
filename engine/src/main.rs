//! kjr-engine のエントリーポイント: ウィンドウとイベントループ。
//!
//! GUI アプリケーションの正体は「イベントを待つ → 処理する → 必要なら描き直す」
//! を繰り返す無限ループ (イベントループ)。ブラウザも例外ではなく、
//! Chrome のメッセージループも構造はこれと同じ。
//!
//! Phase 4 までのパイプライン:
//!
//! ```text
//!   SAMPLE_HTML (テキスト)
//!        ↓ html::parse()                   … パース (文字列 → 構造)
//!   DOM ツリー          + CSS (UA スタイル + <style> の中身)
//!        ↓ style::style_tree()             … セレクタマッチング・カスケード・算出値
//!   スタイルツリー (各ノードに確定済みスタイル)
//!        ↓ layout::layout_tree()           … ボックスモデル・行の折り返し
//!   レイアウトツリー (すべての箱と文字の位置が確定)
//!        ↓ display_list::build_display_list()
//!   ディスプレイリスト (描画コマンドの列)
//!        ↓ paint::paint()                  … ラスタライズ (図形 → ピクセル)
//!   ピクセルバッファ
//!        ↓ softbuffer                      … OS への転送
//!   画面
//! ```
//!
//! モジュール構成 (レンダリングパイプラインの工程名に対応):
//! - html.rs         … HTML パーサ (テキスト → DOM)
//! - dom.rs          … DOM ツリーの定義
//! - css.rs          … CSS パーサ (テキスト → スタイルシート)
//! - style.rs        … スタイル解決 (DOM + CSS → スタイルツリー)
//! - layout.rs       … レイアウト (スタイルツリー → レイアウトツリー)
//! - display_list.rs … 描画コマンドの定義と生成 (レイアウトツリー → ディスプレイリスト)
//! - paint.rs        … ラスタライズ (描画コマンド → ピクセル)
//! - text.rs         … フォント処理 (文字の幅を測る・文字をピクセルにする)

mod css;
mod display_list;
mod dom;
mod html;
mod layout;
mod paint;
mod style;
mod text;

use std::num::NonZeroU32;
use std::rc::Rc;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

use css::Stylesheet;
use display_list::{Color, DisplayCommand};
use dom::{Node, NodeType};
use text::FontStack;

/// Phase 4 のデモページ。この文字列が HTML+CSS → DOM+スタイル → レイアウト →
/// 描画コマンド → ピクセル と姿を変えて画面に届く。書き換えて cargo run すれば反映される
const SAMPLE_HTML: &str = r#"<!DOCTYPE html>
<html>
<head>
<title>kjr-engine Phase 4</title>
<style>
  body { background-color: #eef1f7; color: #2f3340; font-size: 17px; line-height: 1.7; margin: 0; }
  .page { max-width: 44rem; margin: 0 auto; padding: 2rem 1.5rem 3rem; }
  h1 { color: #b3003b; font-size: 2.2rem; line-height: 1.25; margin: 0 0 0.4em; }
  .lead { color: #59617a; font-size: 1.05rem; }
  .card {
    background-color: #ffffff;
    border: 1px solid #d3d8e5;
    border-left: 4px solid #0b7285;
    padding: 0.4rem 1.25rem;
    margin: 1.5rem 0;
  }
  .card h2 { color: #0b7285; font-size: 1.15rem; margin: 0.8em 0 0.3em; }
  .card p { margin: 0 0 0.8em; }
  code { background-color: #e3e7f0; }
  pre { background-color: #1e2230; color: #e7e9f0; padding: 0.8rem 1rem; font-size: 0.85rem; line-height: 1.5; }
  .note { text-align: center; color: #8a91a6; font-size: 0.85rem; }
</style>
</head>
<body>
<div class="page">
  <h1>kjr-engine Phase 4</h1>
  <p class="lead">レイアウトエンジンが入り、ボックスモデルと行の折り返しで本文を組めるようになった。ウィンドウの幅を変えると、この段落の折り返し位置がその場で追従する。</p>

  <div class="card">
    <h2>ボックスモデル</h2>
    <p>このカードは <code>border</code>・<code>padding</code>・<code>margin</code> を持つ箱。本文の列は <code>max-width: 44rem</code> と <code>margin: 0 auto</code> で中央に寄せている。</p>
  </div>

  <div class="card">
    <h2>日本語の折り返し</h2>
    <p>日本語は単語を空白で区切らないので、文字と文字の間で改行してよい。ただし「。」や「、」を行頭に置かない、開き括弧を行末に置かない、といった<mark>禁則処理</mark>が要る。英単語 <strong>layout</strong> の途中では改行しない。</p>
  </div>

  <div class="card">
    <h2>リスト</h2>
    <ul>
      <li>マーカーは content の外側に置かれる</li>
      <li>入れ子のリストは <a>UA スタイルシート</a> の <code>li ul</code> で余白が消える
        <ol><li>番号付きのリスト</li><li><code>list-style-type</code> は継承される</li></ol>
      </li>
    </ul>
  </div>

<pre>// white-space: pre では空白と改行がそのまま残る
fn main() {
    println!("hello, kjr-engine");
}</pre>

  <p class="note">ホイール・矢印キー・Space / PageUp / PageDown / Home / End でスクロールできる</p>
</div>
</body>
</html>"#;

/// レイアウトの結果。ウィンドウの幅が変わったときだけ作り直す。
/// スクロールは描く位置をずらすだけなので、レイアウトし直す必要はない
struct Page {
    /// レイアウトしたときの幅 (論理ピクセル)
    width: f32,
    commands: Vec<DisplayCommand>,
    background: Color,
    /// 文書全体の高さ (スクロールできる範囲)
    height: f32,
}

/// アプリの状態。ウィンドウや描画先はイベントループ開始後に
/// 作られる (resumed で初期化される) ため Option で持つ
struct App {
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    fonts: FontStack,
    /// 表示中のページの DOM
    dom: Node,
    /// ブラウザ内蔵のデフォルトスタイル
    ua_stylesheet: Stylesheet,
    /// ページが持ち込んだスタイル (`<style>` の中身)
    author_stylesheet: Stylesheet,
    /// ウィンドウのタイトル (`<title>` の中身)
    title: String,
    page: Option<Page>,
    /// 文書の上端から、画面の上端までの距離 (論理ピクセル)
    scroll_y: f32,
}

impl App {
    /// 指定した幅でレイアウトしたページを用意する (幅が同じなら前回の結果を使う)
    fn ensure_page(&mut self, width: f32) {
        if self.page.as_ref().is_some_and(|page| page.width == width) {
            return;
        }
        // 1. DOM に CSS を当ててスタイルツリーを作る。
        //    スタイルシートは優先度の低い順 (UA → 著者) に渡す
        let styled = style::style_tree(&self.dom, &[&self.ua_stylesheet, &self.author_stylesheet]);
        // 2. 位置と大きさを決める。文字の幅はフォントで測る
        let root = layout::layout_tree(&styled, width, &self.fonts);
        // 3. 描画コマンドに変換する
        self.page = Some(Page {
            width,
            commands: display_list::build_display_list(&root),
            background: display_list::canvas_background(&root),
            height: root.document_height(),
        });
    }

    /// 画面を描き直す。「毎回まっさらなピクセル配列を作って丸ごと転送する」
    /// という素朴な方式 (本物のブラウザは変わった部分だけ描き直して省力化している)
    fn redraw(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return; // 最小化などで大きさが 0 のときは描かない
        };
        // レイアウトは論理ピクセル (CSS の px) で行い、描くときに scale 倍する
        let scale = window.scale_factor() as f32;
        let view_width = size.width as f32 / scale;
        let view_height = size.height as f32 / scale;
        self.ensure_page(view_width);
        let page = self.page.as_ref().expect("page is laid out");

        // スクロールできる範囲に収める
        self.scroll_y = self
            .scroll_y
            .clamp(0.0, (page.height - view_height).max(0.0));

        // 4. ディスプレイリストをラスタライズしてピクセル画像を得る
        let viewport = paint::Viewport {
            width: size.width,
            height: size.height,
            scale,
            scroll_y: self.scroll_y,
        };
        let pixmap = paint::paint(&page.commands, &self.fonts, page.background, &viewport);

        // 5. ウィンドウのピクセルバッファへ転送する
        let surface = self.surface.as_mut().expect("surface is created");
        surface.resize(w, h).expect("surface resize");
        let mut buffer = surface.buffer_mut().expect("get frame buffer");
        paint::copy_to_buffer(&pixmap, &mut buffer);
        buffer.present().expect("present frame");
    }

    /// 表示領域の高さ (論理ピクセル)
    fn view_height(&self) -> f32 {
        self.window
            .as_ref()
            .map(|w| w.inner_size().height as f32 / w.scale_factor() as f32)
            .unwrap_or(600.0)
    }

    /// スクロールして描き直しを依頼する (範囲外への補正は redraw で行う)
    fn scroll_by(&mut self, dy: f32) {
        self.scroll_y += dy;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

impl ApplicationHandler for App {
    /// イベントループが始まった (またはモバイルで復帰した) ときに 1 度呼ばれる。
    /// ウィンドウはここで作るのが winit 0.30 の流儀
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let window = Rc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(format!("{} - kjr-engine", self.title))
                        .with_inner_size(LogicalSize::new(900.0, 600.0)),
                )
                .expect("create window"),
        );
        // softbuffer: GPU を使わずウィンドウにピクセルを書き込むための道具。
        // Context がディスプレイへの接続、Surface がウィンドウ 1 枚ぶんの描画先
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let surface =
            softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");
        self.window = Some(window);
        self.surface = Some(surface);
    }

    /// ウィンドウに何かが起きるたびに呼ばれる (クリック、リサイズ、再描画要求…)。
    /// ここが「イベントを待つ → 処理する」の本体
    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            // 閉じるボタン → ループを抜けてアプリ終了
            WindowEvent::CloseRequested => event_loop.exit(),
            // リサイズ → OS に「描き直したい」と伝える (直接は描かない)。
            // 幅が変わっていれば、redraw の中でレイアウトし直す
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            // マウスホイール・トラックパッド
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, lines) => -lines * 48.0,
                    MouseScrollDelta::PixelDelta(pos) => {
                        let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                        -(pos.y / scale) as f32
                    }
                };
                self.scroll_by(dy);
            }
            // キーボードでのスクロール
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let page = self.view_height() * 0.9;
                let dy = match event.logical_key.as_ref() {
                    Key::Named(NamedKey::ArrowDown) => 40.0,
                    Key::Named(NamedKey::ArrowUp) => -40.0,
                    Key::Named(NamedKey::PageDown) | Key::Named(NamedKey::Space) => page,
                    Key::Named(NamedKey::PageUp) => -page,
                    Key::Named(NamedKey::Home) => f32::NEG_INFINITY,
                    Key::Named(NamedKey::End) => f32::INFINITY,
                    _ => return,
                };
                self.scroll_by(dy);
            }
            // OS からの「今描いてよい」の合図。描画は必ずここで行う
            WindowEvent::RedrawRequested => self.redraw(),
            _ => {}
        }
    }
}

/// 文字列の先頭 `max_chars` 文字を返す。
/// `&s[..400]` のようにバイト位置で切ると、日本語 (UTF-8 で 3 バイト) の
/// 途中で切れたときに panic する。Rust の文字列は UTF-8 のバイト列なので、
/// 「n 文字目」と「n バイト目」は一致しない
fn preview(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// `<title>` の中身。無ければ None
fn document_title(node: &Node) -> Option<String> {
    if node.tag_name() == Some("title") {
        let text: String = node
            .children
            .iter()
            .filter_map(|c| match &c.node_type {
                NodeType::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        return Some(text.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    node.children.iter().find_map(document_title)
}

/// DOM ツリーを標準出力に出す。大きなページでは先頭だけにする
fn print_dom_summary(dom: &Node) {
    let dump = dom.dump(0);
    let lines: Vec<&str> = dump.lines().collect();
    if lines.len() <= 60 {
        println!("--- DOM ツリー ---\n{dump}");
    } else {
        println!("--- DOM ツリー ({} ノード、先頭 30 行) ---", lines.len());
        for line in lines.iter().take(30) {
            println!("{line}");
        }
        println!("  ...");
    }
}

fn main() {
    // 引数で HTML ファイルを指定できる (`cargo run -- page.html`)。
    // 省略時は SAMPLE_HTML を表示する
    let source = match std::env::args().nth(1) {
        Some(path) => {
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path} を読み込めない: {e}"))
        }
        None => SAMPLE_HTML.to_string(),
    };

    // パース結果の DOM ツリーを標準出力にダンプする。
    // HTML がどう木になったかを目で確認できる (Phase 2 の学習ポイント)
    let dom = html::parse(&source);
    print_dom_summary(&dom);

    // <style> の中身を取り出して、どんな CSS が当たるのか確認する (Phase 3 の学習ポイント)
    let author_css = style::extract_inline_styles(&dom);
    println!(
        "--- 著者スタイルシート ({} 文字) ---",
        author_css.chars().count()
    );
    println!("{}", preview(&author_css, 200));

    let fonts = FontStack::load_system_fonts().expect("load fonts");
    let event_loop = EventLoop::new().expect("create event loop");
    // Wait = イベントが来るまで眠る (アニメーションしないなら CPU を使わない)
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App {
        window: None,
        surface: None,
        fonts,
        title: document_title(&dom).unwrap_or_else(|| "無題".into()),
        dom,
        ua_stylesheet: css::parse(style::USER_AGENT_CSS),
        author_stylesheet: css::parse(&author_css),
        page: None,
        scroll_y: 0.0,
    };
    event_loop.run_app(&mut app).expect("run event loop");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 日本語を含む文字列を、文字の途中で切らずに先頭だけ取り出せること。
    /// バイト位置で切ると「あ」(3 バイト) の途中で panic する
    #[test]
    fn preview_does_not_split_multibyte_chars() {
        let s = "あいうえお";
        assert_eq!(preview(s, 2), "あい");
        assert_eq!(preview(s, 99), "あいうえお");
        // 旧実装と同じ切り方をすると panic することの確認
        assert!(std::panic::catch_unwind(|| s[..4].to_string()).is_err());
    }

    /// `<title>` の中身がウィンドウのタイトルとして取り出せること
    #[test]
    fn extracts_document_title() {
        let dom = html::parse("<html><head><title>\n  見出し &amp; 本文 </title></head></html>");
        assert_eq!(document_title(&dom).as_deref(), Some("見出し & 本文"));
    }
}

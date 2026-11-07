//! ディスプレイリスト: 「何を描くか」の中間表現。
//!
//! ブラウザのレンダリングパイプラインは、最終的に
//! 「この矩形をこの色で塗れ」「この文字をここに描け」という
//! 単純な描画コマンドの列 (= ディスプレイリスト) に行き着く。
//!
//!   HTML → DOM → スタイルツリー → レイアウトツリー → **ディスプレイリスト** → ピクセル
//!
//! レイアウトが終わった時点で、すべての箱と文字の位置は確定している。
//! ここでの仕事は、それを「描く順番」に並べ直すことだけ。
//! この型が「パース・レイアウトの世界」と「描画の世界」の接続点になる。

use crate::layout::{BoxType, LayoutBox, Rect, TextFragment};
use crate::style::StyledNode;

/// 不透明な RGB 色。CSS の `#rrggbb` に相当
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// 何も指定が無いときのキャンバスの色
pub const WHITE: Color = Color {
    r: 0xff,
    g: 0xff,
    b: 0xff,
};

/// 描画コマンド 1 件。ブラウザはどんな複雑なページも
/// 最終的にこの程度の単純な命令の列に分解する
#[derive(Debug, PartialEq)]
pub enum DisplayCommand {
    /// 単色の矩形 (背景色、ボーダー、下線の正体)
    SolidRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Color,
    },
    /// テキスト 1 行。`y` はベースライン (文字が「座る」線) の位置
    Text {
        text: String,
        x: f32,
        y: f32,
        size: f32,
        color: Color,
        bold: bool,
    },
}

/// レイアウトツリーをたどって、描画コマンドの列を作る。
///
/// 描く順番は「背景 → ボーダー → 文字 → 子」。後から描いたものが上に重なるので、
/// この順番がそのまま重なり順になる (CSS 仕様の「描画順序」をごく簡略化したもの)
pub fn build_display_list(root: &LayoutBox) -> Vec<DisplayCommand> {
    let mut list = Vec::new();
    let body_paints_canvas = root
        .style()
        .and_then(|s| s.color("background-color"))
        .is_none();
    render_box(&mut list, root, body_paints_canvas);
    list
}

/// ページの地の色 (キャンバスの背景)。
/// ルート要素 (`<html>`) に背景色があればそれ、無ければ `<body>` の背景色を使う。
/// body に指定した背景色がウィンドウ全体に広がるのは、この「伝播」の決まりのおかげ
pub fn canvas_background(root: &LayoutBox) -> Color {
    root.style()
        .and_then(|s| s.color("background-color"))
        .or_else(|| find_body(root).and_then(|s| s.color("background-color")))
        .unwrap_or(WHITE)
}

fn find_body<'a>(b: &LayoutBox<'a>) -> Option<&'a StyledNode<'a>> {
    if let Some(style) = b.style() {
        if style.tag_name() == Some("body") {
            return Some(style);
        }
    }
    b.children.iter().find_map(find_body)
}

fn render_box(list: &mut Vec<DisplayCommand>, b: &LayoutBox, body_paints_canvas: bool) {
    if let BoxType::Block(style) = b.box_type {
        // キャンバスに伝播した背景は、箱としては描かない (二重に塗らない)
        let propagated = match style.tag_name() {
            Some("html") => true,
            Some("body") => body_paints_canvas,
            _ => false,
        };
        if !propagated {
            if let Some(color) = style.color("background-color") {
                push_rect(list, b.dimensions.border_box(), color);
            }
        }
        render_borders(list, b, style);
    }
    for fragment in &b.fragments {
        render_fragment(list, fragment);
    }
    if let Some(marker) = &b.marker {
        render_fragment(list, marker);
    }
    for child in &b.children {
        render_box(list, child, body_paints_canvas);
    }
}

/// ボーダーは 4 本の細長い矩形として描く
fn render_borders(list: &mut Vec<DisplayCommand>, b: &LayoutBox, style: &StyledNode) {
    let d = b.dimensions;
    let border_box = d.border_box();
    let sides = [
        (
            "top",
            Rect {
                height: d.border.top,
                ..border_box
            },
        ),
        (
            "bottom",
            Rect {
                y: border_box.bottom() - d.border.bottom,
                height: d.border.bottom,
                ..border_box
            },
        ),
        (
            "left",
            Rect {
                width: d.border.left,
                ..border_box
            },
        ),
        (
            "right",
            Rect {
                x: border_box.x + border_box.width - d.border.right,
                width: d.border.right,
                ..border_box
            },
        ),
    ];
    for (side, rect) in sides {
        if rect.width <= 0.0 || rect.height <= 0.0 {
            continue;
        }
        if let Some(color) = style.color(&format!("border-{side}-color")) {
            push_rect(list, rect, color);
        }
    }
}

/// 文字の断片を描く。インライン要素の背景色は文字の後ろに、下線は文字の下に敷く
fn render_fragment(list: &mut Vec<DisplayCommand>, f: &TextFragment) {
    let size = f.style.font_size;
    if let Some(background) = f.style.background {
        // 文字の上端から下端まで (ベースラインの上 0.9 文字・下 0.25 文字くらい)
        push_rect(
            list,
            Rect {
                x: f.x,
                y: f.baseline - size * 0.9,
                width: f.width,
                height: size * 1.15,
            },
            background,
        );
    }
    list.push(DisplayCommand::Text {
        text: f.text.clone(),
        x: f.x,
        y: f.baseline,
        size,
        color: f.style.color,
        bold: f.style.bold,
    });
    if f.style.underline {
        push_rect(
            list,
            Rect {
                x: f.x,
                y: f.baseline + size * 0.12,
                width: f.width,
                height: (size / 16.0).max(1.0),
            },
            f.style.color,
        );
    }
}

fn push_rect(list: &mut Vec<DisplayCommand>, r: Rect, color: Color) {
    list.push(DisplayCommand::SolidRect {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
        color,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{layout_tree, TextMeasure};
    use crate::{css, html, style};

    struct MonoMeasure;
    impl TextMeasure for MonoMeasure {
        fn width(&self, text: &str, font_size: f32) -> f32 {
            text.chars().count() as f32 * font_size * 0.5
        }
    }

    /// HTML と CSS から、ディスプレイリストとキャンバスの色を作る
    fn render_page(html_src: &str, css_src: &str) -> (Vec<DisplayCommand>, Color) {
        let dom = html::parse(html_src);
        let ua = css::parse(style::USER_AGENT_CSS);
        let author = css::parse(css_src);
        let styled = style::style_tree(&dom, &[&ua, &author]);
        let root = layout_tree(&styled, 800.0, &MonoMeasure);
        (build_display_list(&root), canvas_background(&root))
    }

    fn texts(commands: &[DisplayCommand]) -> Vec<String> {
        commands
            .iter()
            .filter_map(|c| match c {
                DisplayCommand::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn rects(commands: &[DisplayCommand]) -> Vec<(f32, f32, f32, f32, Color)> {
        commands
            .iter()
            .filter_map(|c| match c {
                DisplayCommand::SolidRect {
                    x,
                    y,
                    width,
                    height,
                    color,
                } => Some((*x, *y, *width, *height, *color)),
                _ => None,
            })
            .collect()
    }

    const RED: Color = Color {
        r: 0xff,
        g: 0,
        b: 0,
    };
    const BLUE: Color = Color {
        r: 0,
        g: 0,
        b: 0xff,
    };

    /// CSS で指定した文字色・サイズ・太字が、描画コマンドに反映されること。
    /// 見た目の決定権が Rust のコードではなく CSS にあることの確認
    #[test]
    fn applies_css_to_text() {
        let (list, _) = render_page(
            "<p>x</p>",
            "p { color: #ff0000; font-size: 42px; font-weight: 700; }",
        );
        let text = list
            .iter()
            .find(|c| matches!(c, DisplayCommand::Text { .. }))
            .unwrap();
        let DisplayCommand::Text {
            color, size, bold, ..
        } = text
        else {
            unreachable!()
        };
        assert_eq!((*color, *size, *bold), (RED, 42.0, true));
    }

    /// 詳細度の高いルールが、パース → スタイル解決 → レイアウト → 描画まで通して効くこと
    #[test]
    fn specificity_affects_rendering() {
        let (list, _) = render_page(
            r#"<p id="main">x</p>"#,
            "p { font-size: 10px; } #main { font-size: 60px; }",
        );
        assert!(list
            .iter()
            .any(|c| matches!(c, DisplayCommand::Text { size, .. } if *size == 60.0)));
    }

    /// display: none の要素は、自分も子孫も描かれないこと。
    /// `<head>` や `<style>` が描かれないのも、UA スタイルシートの display: none のおかげ
    #[test]
    fn hides_display_none() {
        let (list, _) = render_page(
            r#"<head><style>p { color: red; }</style><title>t</title></head><p>見える</p><p class="x">消える<b>子も</b></p>"#,
            ".x { display: none; }",
        );
        assert_eq!(texts(&list), vec!["見える"]);
    }

    /// 背景色は border の外側までの矩形として、文字より先に描かれること
    #[test]
    fn paints_background_before_text() {
        let (list, _) = render_page(
            "<div>x</div>",
            "div { background-color: blue; padding: 10px; }",
        );
        let bg = list
            .iter()
            .position(|c| matches!(c, DisplayCommand::SolidRect { color, .. } if *color == BLUE))
            .expect("背景の矩形が無い");
        let text = list
            .iter()
            .position(|c| matches!(c, DisplayCommand::Text { .. }))
            .unwrap();
        assert!(bg < text, "背景は文字より先 (下) に描く");
    }

    /// ボーダーは四辺の細長い矩形として描かれること
    #[test]
    fn paints_four_border_edges() {
        let (list, _) = render_page(
            "<div></div>",
            "body { margin: 0; } div { height: 10px; border: 2px solid red; }",
        );
        let edges: Vec<_> = rects(&list).into_iter().filter(|r| r.4 == RED).collect();
        assert_eq!(edges.len(), 4);
        assert!(edges.contains(&(0.0, 0.0, 800.0, 2.0, RED)), "上辺");
        assert!(edges.contains(&(0.0, 12.0, 800.0, 2.0, RED)), "下辺");
    }

    /// body の背景色はキャンバス全体の色になり、body の箱としては描かないこと
    #[test]
    fn propagates_body_background_to_canvas() {
        let (list, canvas) =
            render_page("<body><p>x</p></body>", "body { background-color: red; }");
        assert_eq!(canvas, RED);
        assert!(rects(&list).iter().all(|r| r.4 != RED), "二重に塗らない");
    }

    /// リンクには下線が引かれること (UA スタイルシートの text-decoration: underline)
    #[test]
    fn underlines_links() {
        let (list, _) = render_page("<p><a>link</a></p>", "");
        let link_color = Color {
            r: 0,
            g: 0,
            b: 0xee,
        };
        assert!(
            rects(&list).iter().any(|r| r.4 == link_color),
            "下線の矩形が無い"
        );
    }

    /// インライン要素の背景色が、文字の後ろに敷かれること
    #[test]
    fn paints_inline_background() {
        let (list, _) = render_page("<p>a<mark>b</mark></p>", "");
        let yellow = Color {
            r: 0xff,
            g: 0xff,
            b: 0,
        };
        let bg = list
            .iter()
            .position(|c| matches!(c, DisplayCommand::SolidRect { color, .. } if *color == yellow))
            .expect("mark の背景が無い");
        let b = list
            .iter()
            .position(|c| matches!(c, DisplayCommand::Text { text, .. } if text == "b"))
            .unwrap();
        assert!(bg < b);
    }
}

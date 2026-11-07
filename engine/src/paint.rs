//! ペイント: ディスプレイリスト → ピクセルバッファ。
//!
//! 「ラスタライズ」と呼ばれる工程。図形の数学的な定義 (座標とサイズ) を、
//! 実際のピクセルの色の並びに変換する。矩形は tiny-skia に任せ、
//! テキストは text モジュールで自前ブレンドする。
//!
//! 出力の Pixmap は幅 x 高さ x 4 バイト (RGBA) のただの配列。
//! 画面とは「この配列を毎フレーム作り直して転送するもの」でしかない、
//! というのが Phase 1 の一番大事な体感ポイント。
//!
//! スクロールは、ここで描く位置を上にずらすだけで実現できる。
//! レイアウトをやり直す必要はない (文書の中での位置は変わらないから)。

use tiny_skia::{Paint, Pixmap, Rect, Transform};

use crate::display_list::{Color, DisplayCommand};
use crate::text::FontStack;

/// 描画の条件。`scroll_y` と各座標は CSS の px (論理ピクセル) 単位で、
/// `scale` 倍すると画面の実ピクセルになる。高解像度ディスプレイ (Retina など) では
/// scale が 2 になり、同じレイアウトを 2 倍の細かさで描く
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub scroll_y: f32,
}

/// ディスプレイリストを実行して、ウィンドウ 1 枚ぶんのピクセル画像を作る
pub fn paint(
    commands: &[DisplayCommand],
    fonts: &FontStack,
    background: Color,
    view: &Viewport,
) -> Pixmap {
    let mut pixmap = Pixmap::new(view.width.max(1), view.height.max(1)).expect("pixmap allocation");
    // まずキャンバス全体を地の色で塗る (文書が画面より短くても下が黒くならないように)
    pixmap.fill(tiny_skia::Color::from_rgba8(
        background.r,
        background.g,
        background.b,
        255,
    ));

    let s = view.scale;
    let visible_height = view.height as f32 / s;

    // コマンドは「奥から手前」の順に並んでいる前提で、単純に上書きしていく
    // (ペインターズアルゴリズム: 後から描いたものが上に載る)
    for command in commands {
        match command {
            DisplayCommand::SolidRect {
                x,
                y,
                width,
                height,
                color,
            } => {
                let y = y - view.scroll_y;
                // 画面の外にあるものは描かない (カリング)。長いページでも描画が重くならない
                if y + height < 0.0 || y > visible_height {
                    continue;
                }
                if let Some(rect) = Rect::from_xywh(x * s, y * s, width * s, height * s) {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(color.r, color.g, color.b, 255);
                    // 境界をぼかさない (1px のボーダーがにじまないように)
                    paint.anti_alias = false;
                    pixmap.fill_rect(rect, &paint, Transform::identity(), None);
                }
            }
            DisplayCommand::Text {
                text,
                x,
                y,
                size,
                color,
                bold,
            } => {
                let y = y - view.scroll_y;
                if y + size * 0.5 < 0.0 || y - size * 1.2 > visible_height {
                    continue;
                }
                fonts.draw_text(&mut pixmap, text, x * s, y * s, size * s, *color, *bold);
            }
        }
    }
    pixmap
}

/// tiny-skia の RGBA バイト列を、softbuffer が要求する
/// 0x00RRGGBB 形式の u32 に変換して転送する。
/// 「同じピクセルでもライブラリごとにメモリ上の並びが違う」ことがよくあり、
/// グラフィックスプログラミングではこの手の変換が頻出する
pub fn copy_to_buffer(pixmap: &Pixmap, buffer: &mut [u32]) {
    for (i, pixel) in pixmap.pixels().iter().enumerate() {
        let r = pixel.red() as u32;
        let g = pixel.green() as u32;
        let b = pixel.blue() as u32;
        buffer[i] = (r << 16) | (g << 8) | b;
    }
}

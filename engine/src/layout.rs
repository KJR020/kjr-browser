//! レイアウト: スタイルツリー → レイアウトツリー。
//!
//! スタイル解決で「各要素が何色で、何 px の余白を持つか」は決まったが、
//! 「画面のどこに、どの大きさで置くか」はまだ決まっていない。それを決めるのがレイアウト。
//!
//! 中心になる考え方は 2 つ:
//!
//! - **ボックスモデル**: すべての要素は入れ子になった 4 つの矩形でできている。
//!   内側から content → padding → border → margin
//! - **通常フロー**: ブロック要素は上から下へ縦に積み、
//!   インラインの中身 (文字) は左から右へ並べて、行末で折り返す
//!
//! 幅は「親から子へ」決まる (親の幅が分からないと子の幅が分からない)。
//! 高さは「子から親へ」決まる (子を並べ終わらないと親の高さが分からない)。
//! この 2 方向の流れが、そのまま `layout` の再帰の形になっている。

use crate::css::{Unit, Value};
use crate::display_list::Color;
use crate::dom::NodeType;
use crate::html::is_html_whitespace;
use crate::style::StyledNode;

/// 文字列の幅を測る道具。本物のフォントで測るのは text.rs の FontStack だが、
/// テストでは「1 文字 = 文字サイズの半分」のような単純な測り方に差し替えられる。
/// レイアウトがフォントの実体を知らずに済むように、間にこのトレイトを挟んでいる
pub trait TextMeasure {
    fn width(&self, text: &str, font_size: f32) -> f32;
}

// ---- ボックスモデル ----

/// 矩形。x, y は左上の座標
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    /// 四辺をそれぞれ外側に広げた矩形
    pub fn expanded_by(self, edge: EdgeSizes) -> Rect {
        Rect {
            x: self.x - edge.left,
            y: self.y - edge.top,
            width: self.width + edge.left + edge.right,
            height: self.height + edge.top + edge.bottom,
        }
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

/// 上下左右の太さ (padding / border / margin の幅)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdgeSizes {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// ボックスモデル。content の矩形と、その外側に重なる 3 層の太さ
#[derive(Clone, Copy, Debug, Default)]
pub struct Dimensions {
    pub content: Rect,
    pub padding: EdgeSizes,
    pub border: EdgeSizes,
    pub margin: EdgeSizes,
}

impl Dimensions {
    /// content + padding の矩形 (背景色が塗られる範囲の内側)
    pub fn padding_box(&self) -> Rect {
        self.content.expanded_by(self.padding)
    }

    /// padding + border の矩形 (背景色が塗られる範囲)
    pub fn border_box(&self) -> Rect {
        self.padding_box().expanded_by(self.border)
    }

    /// border + margin の矩形 (他の要素を押しのける範囲)
    pub fn margin_box(&self) -> Rect {
        self.border_box().expanded_by(self.margin)
    }
}

// ---- レイアウトツリー ----

/// レイアウトツリーの箱の種類
pub enum BoxType<'a> {
    /// ブロック要素の箱
    Block(&'a StyledNode<'a>),
    /// 匿名ブロック。ブロックの中にインラインの中身とブロック要素が混在しているとき、
    /// 連続するインラインの中身をまとめて包むために CSS が作る箱。
    /// HTML には対応する要素が無い。中身は所属するブロック (この参照) の設定で並べる
    Anonymous(&'a StyledNode<'a>),
}

/// レイアウトツリーのノード
pub struct LayoutBox<'a> {
    pub dimensions: Dimensions,
    pub box_type: BoxType<'a>,
    pub children: Vec<LayoutBox<'a>>,
    /// 匿名ブロックが包んでいるインラインの中身
    inline_nodes: Vec<&'a StyledNode<'a>>,
    /// インラインレイアウトの結果 (行に並べた文字の断片)
    pub fragments: Vec<TextFragment>,
    /// リストの項目番号や「•」の文字 (レイアウト前)
    marker_text: Option<String>,
    /// リストマーカー (レイアウト後)
    pub marker: Option<TextFragment>,
}

/// 文字の見た目。同じ見た目が続く文字は 1 つの断片にまとめる
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub font_size: f32,
    pub color: Color,
    pub bold: bool,
    pub underline: bool,
    /// インライン要素 (`<mark>` `<code>` など) の背景色
    pub background: Option<Color>,
    /// 行の高さ (px)
    pub line_height: f32,
}

/// 行の中に置かれた文字の断片
#[derive(Clone, Debug, PartialEq)]
pub struct TextFragment {
    pub text: String,
    pub x: f32,
    /// ベースライン (文字が「座る」線) の y 座標
    pub baseline: f32,
    pub width: f32,
    pub style: TextStyle,
}

impl<'a> LayoutBox<'a> {
    fn new(box_type: BoxType<'a>) -> LayoutBox<'a> {
        LayoutBox {
            dimensions: Dimensions::default(),
            box_type,
            children: Vec::new(),
            inline_nodes: Vec::new(),
            fragments: Vec::new(),
            marker_text: None,
            marker: None,
        }
    }

    /// ブロック要素ならそのスタイル
    pub fn style(&self) -> Option<&'a StyledNode<'a>> {
        match self.box_type {
            BoxType::Block(style) => Some(style),
            BoxType::Anonymous(_) => None,
        }
    }

    /// 文書全体の高さ (スクロールできる範囲)。
    /// 高さを固定した要素から中身がはみ出している場合も含めるため、子孫まで見る
    pub fn document_height(&self) -> f32 {
        let d = &self.dimensions;
        let own = d.margin_box().bottom();
        let text = self
            .fragments
            .iter()
            .map(|f| f.baseline + f.style.font_size * 0.3)
            .fold(0.0, f32::max);
        let children = self
            .children
            .iter()
            .map(LayoutBox::document_height)
            .fold(0.0, f32::max);
        own.max(text).max(children)
    }
}

/// スタイルツリーをレイアウトし、位置と大きさが確定したレイアウトツリーを返す。
/// `viewport_width` は画面 (ウィンドウ) の幅。ルート要素はこの幅を親の幅として使う
pub fn layout_tree<'a>(
    root: &'a StyledNode<'a>,
    viewport_width: f32,
    measure: &dyn TextMeasure,
) -> LayoutBox<'a> {
    let mut root_box = build_layout_tree(root);
    let mut viewport = Dimensions::default();
    viewport.content.width = viewport_width;
    root_box.layout(&viewport, 0.0, 0.0, measure);
    root_box
}

// ---- 箱の木を作る ----

/// 要素の表示形式。CSS の display プロパティのうち、ここで区別するもの
#[derive(PartialEq)]
enum Display {
    Block,
    Inline,
    None,
}

fn display(node: &StyledNode) -> Display {
    match node.node.node_type {
        NodeType::Text(_) => Display::Inline,
        NodeType::Element(_) => match node.keyword("display") {
            Some("none") => Display::None,
            None | Some("inline") => Display::Inline,
            Some(k) if k.starts_with("inline") => Display::Inline,
            // block / list-item はもちろん、flex / grid / table なども
            // 「縦に積むブロック」として近似する
            Some(_) => Display::Block,
        },
    }
}

/// スタイルツリーから箱の木を作る。この時点ではまだ位置も大きさも決まっていない
fn build_layout_tree<'a>(styled: &'a StyledNode<'a>) -> LayoutBox<'a> {
    let mut block = LayoutBox::new(BoxType::Block(styled));
    let mut list_index = 0;
    for child in &styled.children {
        match display(child) {
            Display::Block => {
                let mut child_box = build_layout_tree(child);
                if child.keyword("display") == Some("list-item") {
                    list_index += 1;
                    child_box.marker_text = list_marker(child, list_index);
                }
                block.children.push(child_box);
            }
            Display::Inline => {
                // 直前が匿名ブロックならそこに足し、そうでなければ新しく作る
                if !matches!(block.children.last(), Some(c) if matches!(c.box_type, BoxType::Anonymous(_)))
                {
                    block
                        .children
                        .push(LayoutBox::new(BoxType::Anonymous(styled)));
                }
                block.children.last_mut().unwrap().inline_nodes.push(child);
            }
            Display::None => {}
        }
    }
    // ソースの改行やインデントだけから生まれた匿名ブロックは捨てる
    let preserve = preserves_whitespace(styled);
    block.children.retain(|c| {
        !(matches!(c.box_type, BoxType::Anonymous(_))
            && !preserve
            && c.inline_nodes.iter().all(|n| is_blank_inline(n)))
    });
    block
}

/// 空白しか含まないインラインの中身か (`<br>` は改行を生むので空白扱いしない)
fn is_blank_inline(node: &StyledNode) -> bool {
    match &node.node.node_type {
        NodeType::Text(text) => text.chars().all(is_html_whitespace),
        NodeType::Element(e) => {
            display(node) == Display::None
                || (e.tag_name != "br" && node.children.iter().all(|c| is_blank_inline(c)))
        }
    }
}

/// リストマーカーの文字。`list-style-type` は継承されるので、
/// `ol` に `decimal` を指定すれば中の `li` に伝わる
fn list_marker(li: &StyledNode, index: usize) -> Option<String> {
    match li.keyword("list-style-type") {
        Some("none") => None,
        Some("decimal") => Some(format!("{index}.")),
        Some("circle") => Some("◦".into()),
        Some("square") => Some("▪".into()),
        _ => Some("•".into()),
    }
}

/// `white-space: pre` のように、空白や改行をそのまま残す設定か
fn preserves_whitespace(styled: &StyledNode) -> bool {
    matches!(
        styled.keyword("white-space"),
        Some("pre") | Some("pre-wrap")
    )
}

// ---- ブロックレイアウト ----

/// 長さを px に解決する。% は `base` (多くは親の幅) に対する割合。
/// `auto` や未対応の値は None
fn resolve(value: Option<&Value>, base: f32) -> Option<f32> {
    match value? {
        Value::Length(v, Unit::Px) => Some(*v),
        Value::Length(v, Unit::Percent) => Some(v / 100.0 * base),
        _ => None,
    }
}

/// 上下に隣り合ったマージンの相殺 (margin collapsing)。
/// 縦に並んだ 2 つのブロックの間は、マージンの「合計」ではなく「大きいほう」になる。
/// `p { margin: 1em 0 }` が続いても段落の間が 2em に広がらないのはこのため
fn collapse_margins(a: f32, b: f32) -> f32 {
    if a >= 0.0 && b >= 0.0 {
        a.max(b)
    } else if a < 0.0 && b < 0.0 {
        a.min(b)
    } else {
        a + b
    }
}

impl<'a> LayoutBox<'a> {
    /// この箱をレイアウトする。
    /// `top` は直前の兄弟のボーダーの下端 (先頭の子なら親の content の上端)、
    /// `margin_above` は直前の兄弟の下マージン (相殺の計算に使う)
    fn layout(
        &mut self,
        containing: &Dimensions,
        top: f32,
        margin_above: f32,
        measure: &dyn TextMeasure,
    ) {
        // 1. 幅 (親から子へ): 親の幅をもとに、自分の幅と左右の余白を決める
        self.calculate_width(containing.content.width);
        self.calculate_vertical_edges(containing.content.width);

        // 2. 位置: 親の content の左端と、直前の兄弟の下から決める
        let d = &mut self.dimensions;
        d.content.x = containing.content.x + d.margin.left + d.border.left + d.padding.left;
        let margin_top = collapse_margins(margin_above, d.margin.top);
        d.content.y = top + margin_top + d.border.top + d.padding.top;

        // 3. 中身を並べる (子が先に高さを決める)
        match self.box_type {
            BoxType::Block(_) => self.layout_block_children(measure),
            BoxType::Anonymous(_) => self.layout_inline(measure),
        }

        // 4. 高さ (子から親へ): 中身の高さか、指定された高さ
        self.calculate_height();
        self.place_marker(measure);
    }

    /// 幅と左右の余白を決める (CSS 2.1 §10.3.3 の計算)。
    ///
    /// 決まりはひとつだけ: **margin + border + padding + width の合計は親の幅に一致する**。
    /// 足りない・余る分を、`auto` の部分が吸収する。
    /// - width が auto → 余りはすべて width へ (ブロックが横いっぱいに広がる理由)
    /// - 左右の margin が auto → 余りを半分ずつ (`margin: 0 auto` で中央寄せできる理由)
    fn calculate_width(&mut self, containing_width: f32) {
        let Some(style) = self.style() else {
            // 匿名ブロックは余白なしで親の幅いっぱい
            self.dimensions.content.width = containing_width;
            return;
        };
        let length = |name: &str| resolve(style.value(name), containing_width);
        let padding_left = length("padding-left").unwrap_or(0.0);
        let padding_right = length("padding-right").unwrap_or(0.0);
        let border_left = style.px("border-left-width", 0.0);
        let border_right = style.px("border-right-width", 0.0);
        let fixed = padding_left + padding_right + border_left + border_right;

        // box-sizing: border-box なら、width は border の外側までを含めた幅
        let border_box_sizing = style.keyword("box-sizing") == Some("border-box");
        let to_content = |w: f32| {
            if border_box_sizing {
                (w - fixed).max(0.0)
            } else {
                w
            }
        };
        let width = length("width").map(to_content);
        let max_width = length("max-width").map(to_content);

        let auto_left = style.keyword("margin-left") == Some("auto");
        let auto_right = style.keyword("margin-right") == Some("auto");
        let margin_left = length("margin-left").unwrap_or(0.0);
        let margin_right = length("margin-right").unwrap_or(0.0);

        let solve = |width: Option<f32>| -> (f32, f32, f32) {
            let mut left = if auto_left { 0.0 } else { margin_left };
            let mut right = if auto_right { 0.0 } else { margin_right };
            match width {
                None => {
                    let rest = containing_width - left - right - fixed;
                    if rest >= 0.0 {
                        (rest, left, right)
                    } else {
                        (0.0, left, right + rest)
                    }
                }
                Some(width) => {
                    let underflow = containing_width - (width + left + right + fixed);
                    match (auto_left, auto_right) {
                        // どれも auto でなければ制約過剰。右マージンで帳尻を合わせる
                        (false, false) => right += underflow,
                        (true, false) => left = underflow,
                        (false, true) => right = underflow,
                        (true, true) if underflow >= 0.0 => {
                            left = underflow / 2.0;
                            right = underflow / 2.0;
                        }
                        (true, true) => right = underflow,
                    }
                    (width, left, right)
                }
            }
        };
        let (mut content_width, mut left, mut right) = solve(width);
        // max-width を超えたら、width にその値を指定したものとして計算し直す
        if let Some(max) = max_width {
            if content_width > max {
                (content_width, left, right) = solve(Some(max));
            }
        }

        let d = &mut self.dimensions;
        d.content.width = content_width;
        d.padding.left = padding_left;
        d.padding.right = padding_right;
        d.border.left = border_left;
        d.border.right = border_right;
        d.margin.left = left;
        d.margin.right = right;
    }

    /// 上下の余白を決める。上下の padding / margin の % も、
    /// 高さではなく「親の幅」が基準になる (CSS の少し意外な決まり)
    fn calculate_vertical_edges(&mut self, containing_width: f32) {
        let Some(style) = self.style() else { return };
        let length = |name: &str| resolve(style.value(name), containing_width).unwrap_or(0.0);
        let d = &mut self.dimensions;
        d.padding.top = length("padding-top");
        d.padding.bottom = length("padding-bottom");
        d.border.top = style.px("border-top-width", 0.0);
        d.border.bottom = style.px("border-bottom-width", 0.0);
        d.margin.top = length("margin-top");
        d.margin.bottom = length("margin-bottom");
    }

    /// 子のブロックを上から順に積む
    fn layout_block_children(&mut self, measure: &dyn TextMeasure) {
        let parent = self.dimensions;
        let mut cursor = parent.content.y;
        let mut margin_above = 0.0;
        for child in &mut self.children {
            child.layout(&parent, cursor, margin_above, measure);
            cursor = child.dimensions.border_box().bottom();
            margin_above = child.dimensions.margin.bottom;
        }
        // 最後の子の下マージンまでが中身の高さ
        self.dimensions.content.height = (cursor + margin_above - parent.content.y).max(0.0);
    }

    /// height が指定されていればそれを使う。中身がはみ出しても、子の配置はそのまま
    /// (overflow: visible)。以前は高さ指定のある要素の中身を描いていなかった
    fn calculate_height(&mut self) {
        let Some(style) = self.style() else { return };
        if let Some(height) = style.value("height").and_then(Value::to_px) {
            let d = &mut self.dimensions;
            d.content.height = if style.keyword("box-sizing") == Some("border-box") {
                (height - d.padding.top - d.padding.bottom - d.border.top - d.border.bottom)
                    .max(0.0)
            } else {
                height
            };
        }
    }

    /// リストマーカーを、最初の行のベースラインに揃えて content の左外側に置く
    fn place_marker(&mut self, measure: &dyn TextMeasure) {
        let (Some(text), Some(style)) = (self.marker_text.clone(), self.style()) else {
            return;
        };
        let mut marker_style = text_style(style, None, false);
        marker_style.bold = false;
        let baseline = self
            .first_fragment()
            .map(|f| f.baseline)
            .unwrap_or(self.dimensions.content.y + baseline_offset(&marker_style));
        let width = measure.width(&text, marker_style.font_size);
        self.marker = Some(TextFragment {
            x: self.dimensions.content.x - width - marker_style.font_size * 0.4,
            text,
            baseline,
            width,
            style: marker_style,
        });
    }

    fn first_fragment(&self) -> Option<&TextFragment> {
        self.fragments
            .first()
            .or_else(|| self.children.iter().find_map(LayoutBox::first_fragment))
    }
}

// ---- インラインレイアウト (行の折り返し) ----

/// 行に並べる前の、見た目付きの文字列。インライン要素の入れ子を平らにしたもの
enum Run {
    Text(String, TextStyle),
    /// `<br>` による強制改行
    Break(TextStyle),
}

/// 折り返しの最小単位 (アトム)
#[derive(Debug)]
struct Atom {
    text: String,
    width: f32,
    style: TextStyle,
    kind: AtomKind,
    /// 直前のアトムとの間で改行してはいけない。
    /// 英単語の途中や、禁則文字 (「。」を行頭に置かない等) の前で立つ
    glue: bool,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum AtomKind {
    Word,
    Space,
    Break,
}

/// 要素の算出済みスタイルから、文字の見た目を作る
fn text_style(node: &StyledNode, background: Option<Color>, underline: bool) -> TextStyle {
    let font_size = node.font_size();
    let line_height = match node.value("line-height") {
        // 単位なしは文字サイズに対する倍率
        Some(Value::Length(v, Unit::None)) => v * font_size,
        Some(v) => v.to_px().unwrap_or(font_size * 1.2),
        // normal ≈ 1.2 倍
        None => font_size * 1.2,
    };
    let bold = match node.value("font-weight") {
        Some(Value::Keyword(k)) => k == "bold" || k == "bolder",
        Some(Value::Length(v, Unit::None)) => *v >= 600.0,
        _ => false,
    };
    TextStyle {
        font_size,
        color: node.color("color").unwrap_or(Color { r: 0, g: 0, b: 0 }),
        bold,
        underline,
        background,
        line_height,
    }
}

/// インラインの中身をたどって、見た目付きの文字列 (ラン) の列にする。
/// 背景色と下線は CSS では継承されないが、インライン要素の中の文字には
/// 見た目として及ぶので、ここで子孫に引き渡していく
fn collect_runs(
    node: &StyledNode,
    background: Option<Color>,
    underline: bool,
    runs: &mut Vec<Run>,
) {
    if display(node) == Display::None {
        return;
    }
    match &node.node.node_type {
        NodeType::Text(text) => runs.push(Run::Text(
            text.clone(),
            text_style(node, background, underline),
        )),
        NodeType::Element(element) => {
            if element.tag_name == "br" {
                runs.push(Run::Break(text_style(node, background, underline)));
                return;
            }
            let background = node.color("background-color").or(background);
            let underline = underline || node.keyword("text-decoration") == Some("underline");
            for child in &node.children {
                collect_runs(child, background, underline, runs);
            }
        }
    }
}

/// 日本語・中国語・韓国語の文字か。これらは単語を空白で区切らないので、
/// 原則として 1 文字ごとに改行してよい
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x303F   // 和文の記号・句読点 (全角スペースを含む)
        | 0x3040..=0x30FF // ひらがな・カタカナ
        | 0x3400..=0x4DBF // 漢字 (拡張 A)
        | 0x4E00..=0x9FFF // 漢字
        | 0xAC00..=0xD7AF // ハングル
        | 0xF900..=0xFAFF // 互換漢字
        | 0xFF00..=0xFFEF // 全角英数・半角カナ
    )
}

/// 行頭に置いてはいけない文字 (行頭禁則)。閉じ括弧や句読点、小書きの仮名など
fn is_no_break_before(c: char) -> bool {
    "、。，．・：；？！ー…‥々ゝゞヽヾ）］｝」』】〉》〕’”ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ)]},.!?:;"
        .contains(c)
}

/// 行末に置いてはいけない文字 (行末禁則)。開き括弧など
fn is_no_break_after(c: char) -> bool {
    "（［｛「『【〈《〔‘“([{".contains(c)
}

/// ランを折り返しの単位 (アトム) に分ける。ここで空白の畳み込みも行う。
///
/// 空白を畳むのはパーサではなくここ (行を組み立てる直前) の仕事。
/// `white-space: pre` のように「畳まない」設定は要素ごとにスタイルで決まるので、
/// スタイルが確定する前のパーサでは判断できない
fn tokenize(runs: &[Run], preserve: bool, measure: &dyn TextMeasure) -> Vec<Atom> {
    let mut atoms: Vec<Atom> = Vec::new();
    let new_atom = |text: String, style: &TextStyle, kind: AtomKind, glue: bool| Atom {
        text,
        width: 0.0,
        style: style.clone(),
        kind,
        glue,
    };
    let mut after_space = true; // 行頭の空白は捨てるので、最初は「空白の直後」扱い
    let mut in_word = false; // CJK 以外の単語の途中か
    let mut glue_next = false; // 直前が開き括弧 (行末禁則) か

    for run in runs {
        let (text, style) = match run {
            Run::Break(style) => {
                atoms.push(new_atom(String::new(), style, AtomKind::Break, false));
                after_space = true;
                in_word = false;
                glue_next = false;
                continue;
            }
            Run::Text(text, style) => (text, style),
        };
        for c in text.chars() {
            if preserve {
                // pre では改行は改行のまま、空白も文字として残し、行内では折り返さない
                if c == '\n' {
                    atoms.push(new_atom(String::new(), style, AtomKind::Break, false));
                    continue;
                }
                let piece = if c == '\t' {
                    "    ".to_string()
                } else {
                    c.to_string()
                };
                match atoms.last_mut() {
                    Some(last) if last.kind == AtomKind::Word && last.style == *style => {
                        last.text.push_str(&piece)
                    }
                    _ => atoms.push(new_atom(piece, style, AtomKind::Word, true)),
                }
                continue;
            }
            if is_html_whitespace(c) {
                // 連続する空白は 1 個に畳む (要素の境目をまたいでも畳む)
                if !after_space {
                    atoms.push(new_atom(" ".into(), style, AtomKind::Space, false));
                    after_space = true;
                }
                in_word = false;
                glue_next = false;
                continue;
            }
            let cjk = is_cjk(c);
            let glue = glue_next || (!after_space && is_no_break_before(c)) || (in_word && !cjk);
            match atoms.last_mut() {
                // 英単語の続きで見た目も同じなら、同じアトムに足す
                Some(last)
                    if in_word && !cjk && last.kind == AtomKind::Word && last.style == *style =>
                {
                    last.text.push(c)
                }
                _ => atoms.push(new_atom(c.to_string(), style, AtomKind::Word, glue)),
            }
            in_word = !cjk;
            after_space = false;
            glue_next = is_no_break_after(c);
        }
    }
    for atom in &mut atoms {
        atom.width = measure.width(&atom.text, atom.style.font_size);
    }
    atoms
}

/// アトムを行に詰める (貪欲法: 入る限り詰め、入らなくなったら改行)。
/// 戻り値は行ごとのアトムの添字。行末の `<br>` も、空行の高さを決めるために含める
fn break_lines(atoms: &[Atom], max_width: f32, wrap: bool) -> Vec<Vec<usize>> {
    let mut lines = Vec::new();
    let mut line: Vec<usize> = Vec::new();
    let mut x = 0.0;
    let mut pending_space: Option<usize> = None;
    let mut i = 0;
    while i < atoms.len() {
        match atoms[i].kind {
            AtomKind::Break => {
                line.push(i);
                lines.push(std::mem::take(&mut line));
                x = 0.0;
                pending_space = None;
                i += 1;
            }
            AtomKind::Space => {
                // 空白はすぐには置かず、次の単語が同じ行に入るときだけ置く。
                // こうすると行末の空白が自然に消える
                if !line.is_empty() {
                    pending_space = Some(i);
                }
                i += 1;
            }
            AtomKind::Word => {
                // 改行してはいけないアトムが続く範囲を、1 つの塊として扱う
                let mut j = i + 1;
                while j < atoms.len() && atoms[j].kind == AtomKind::Word && atoms[j].glue {
                    j += 1;
                }
                let width: f32 = atoms[i..j].iter().map(|a| a.width).sum();
                let space = pending_space.map_or(0.0, |s| atoms[s].width);
                if wrap && !line.is_empty() && x + space + width > max_width + 0.01 {
                    lines.push(std::mem::take(&mut line));
                    x = 0.0;
                } else if let Some(s) = pending_space {
                    line.push(s);
                    x += space;
                }
                pending_space = None;
                line.extend(i..j);
                x += width;
                i = j;
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// 行の上端からベースラインまでの距離。
/// 行の高さと文字サイズの差の半分 (ハーフレディング) + 文字の上端からベースラインまで (約 0.8 文字分)
fn baseline_offset(style: &TextStyle) -> f32 {
    (style.line_height - style.font_size) / 2.0 + style.font_size * 0.8
}

impl LayoutBox<'_> {
    /// 匿名ブロックの中身を行に並べる
    fn layout_inline(&mut self, measure: &dyn TextMeasure) {
        let BoxType::Anonymous(container) = self.box_type else {
            return;
        };
        let content = self.dimensions.content;
        let preserve = preserves_whitespace(container);
        let wrap = !matches!(
            container.keyword("white-space"),
            Some("pre") | Some("nowrap")
        );
        let text_align = container.keyword("text-align").unwrap_or("left");

        let mut runs = Vec::new();
        for node in &self.inline_nodes {
            collect_runs(node, None, false, &mut runs);
        }
        let atoms = tokenize(&runs, preserve, measure);
        let lines = break_lines(&atoms, content.width, wrap);

        let mut y = content.y;
        let mut fragments: Vec<TextFragment> = Vec::new();
        for line in lines {
            let line_atoms: Vec<&Atom> = line.iter().map(|&i| &atoms[i]).collect();
            // 文字サイズが混在する行では、いちばん高い位置にベースラインがある文字に合わせる
            let baseline = line_atoms
                .iter()
                .map(|a| baseline_offset(&a.style))
                .fold(0.0, f32::max);
            let height = line_atoms
                .iter()
                .map(|a| baseline - baseline_offset(&a.style) + a.style.line_height)
                .fold(0.0, f32::max);
            let line_width: f32 = line_atoms.iter().map(|a| a.width).sum();
            let free = (content.width - line_width).max(0.0);
            let mut x = content.x
                + match text_align {
                    "center" => free / 2.0,
                    "right" | "end" => free,
                    _ => 0.0,
                };
            let line_start = fragments.len();
            for atom in line_atoms {
                if atom.kind == AtomKind::Break {
                    continue;
                }
                // 同じ見た目が続くアトムは 1 つの断片にまとめる
                let on_this_line = fragments.len() > line_start;
                match fragments.last_mut() {
                    Some(last) if on_this_line && last.style == atom.style => {
                        last.text.push_str(&atom.text);
                        last.width += atom.width;
                    }
                    _ => fragments.push(TextFragment {
                        text: atom.text.clone(),
                        x,
                        baseline: y + baseline,
                        width: atom.width,
                        style: atom.style.clone(),
                    }),
                }
                x += atom.width;
            }
            y += height;
        }
        self.fragments = fragments;
        self.dimensions.content.height = y - content.y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{css, html, style};

    /// テスト用の等幅フォント: 英数字は文字サイズの半分、CJK は文字サイズと同じ幅
    struct MonoMeasure;
    impl TextMeasure for MonoMeasure {
        fn width(&self, text: &str, font_size: f32) -> f32 {
            text.chars()
                .map(|c| {
                    if is_cjk(c) {
                        font_size
                    } else {
                        font_size * 0.5
                    }
                })
                .sum()
        }
    }

    /// HTML と CSS をレイアウトして、結果をクロージャで検査する。
    /// UA スタイルシートも適用するが、body の既定の margin は 0 にして計算を簡単にする
    fn with_layout(html_src: &str, css_src: &str, width: f32, check: impl FnOnce(&LayoutBox)) {
        let dom = html::parse(html_src);
        let ua = css::parse(style::USER_AGENT_CSS);
        let author = css::parse(&format!("body {{ margin: 0; }} {css_src}"));
        let styled = style::style_tree(&dom, &[&ua, &author]);
        let root = layout_tree(&styled, width, &MonoMeasure);
        check(&root);
    }

    /// 指定した id を持つ要素の箱を探す
    fn find<'b, 'a>(b: &'b LayoutBox<'a>, id: &str) -> &'b LayoutBox<'a> {
        fn walk<'b, 'a>(b: &'b LayoutBox<'a>, id: &str) -> Option<&'b LayoutBox<'a>> {
            if let Some(style) = b.style() {
                if let NodeType::Element(e) = &style.node.node_type {
                    if e.attributes.get("id").map(String::as_str) == Some(id) {
                        return Some(b);
                    }
                }
            }
            b.children.iter().find_map(|c| walk(c, id))
        }
        walk(b, id).unwrap_or_else(|| panic!("#{id} が見つからない"))
    }

    /// 文書中の文字の断片をすべて (文書順に) 集める
    fn fragments<'b>(b: &'b LayoutBox) -> Vec<&'b TextFragment> {
        let mut out: Vec<&TextFragment> = b.fragments.iter().collect();
        for c in &b.children {
            out.extend(fragments(c));
        }
        out
    }

    /// 行ごとのテキスト (同じベースラインの断片を連結したもの)
    fn lines(b: &LayoutBox) -> Vec<String> {
        let mut out: Vec<(f32, String)> = Vec::new();
        for f in fragments(b) {
            match out.last_mut() {
                Some((baseline, text)) if (*baseline - f.baseline).abs() < 0.01 => {
                    text.push_str(&f.text)
                }
                _ => out.push((f.baseline, f.text.clone())),
            }
        }
        out.into_iter().map(|(_, t)| t).collect()
    }

    // ---- ボックスモデル ----

    /// width が auto のブロックは、親の幅いっぱいに広がること
    #[test]
    fn auto_width_fills_container() {
        with_layout(r#"<div id="a"></div>"#, "", 800.0, |root| {
            assert_eq!(find(root, "a").dimensions.content.width, 800.0);
        });
    }

    /// padding・border・margin の分だけ content が内側に寄り、幅が縮むこと
    #[test]
    fn edges_shrink_content_box() {
        let css = "#a { margin: 5px; border: 2px solid red; padding: 10px; }";
        with_layout(r#"<div id="a"></div>"#, css, 800.0, |root| {
            let d = find(root, "a").dimensions;
            assert_eq!(d.content.x, 17.0);
            assert_eq!(d.content.y, 17.0);
            assert_eq!(d.content.width, 800.0 - 34.0);
            assert_eq!(d.border_box().width, 800.0 - 10.0);
        });
    }

    /// 幅を指定して左右の margin を auto にすると、中央に寄ること
    #[test]
    fn auto_margins_center_the_box() {
        with_layout(
            r#"<div id="a"></div>"#,
            "#a { width: 200px; margin: 0 auto; }",
            800.0,
            |root| {
                let d = find(root, "a").dimensions;
                assert_eq!(d.content.x, 300.0);
                assert_eq!(d.margin.left, 300.0);
                assert_eq!(d.margin.right, 300.0);
            },
        );
    }

    /// max-width を超える幅にはならず、auto マージンで中央に寄ること
    /// (よくある「本文を最大幅で中央寄せ」のレイアウト)
    #[test]
    fn max_width_limits_and_centers() {
        with_layout(
            r#"<div id="a"></div>"#,
            "#a { max-width: 400px; margin: 0 auto; }",
            800.0,
            |root| {
                let d = find(root, "a").dimensions;
                assert_eq!(d.content.width, 400.0);
                assert_eq!(d.content.x, 200.0);
            },
        );
        with_layout(
            r#"<div id="a"></div>"#,
            "#a { max-width: 400px; margin: 0 auto; }",
            300.0,
            |root| {
                assert_eq!(
                    find(root, "a").dimensions.content.width,
                    300.0,
                    "画面が狭ければ縮む"
                );
            },
        );
    }

    /// 幅の % は親の content の幅が基準になること
    #[test]
    fn percent_width_uses_parent_width() {
        let css = "#p { padding: 0 50px; } #c { width: 50%; }";
        with_layout(
            r#"<div id="p"><div id="c"></div></div>"#,
            css,
            800.0,
            |root| {
                assert_eq!(
                    find(root, "c").dimensions.content.width,
                    350.0,
                    "(800 - 100) × 50%"
                );
            },
        );
    }

    /// box-sizing: border-box では、width が padding と border を含むこと
    #[test]
    fn border_box_sizing_includes_padding() {
        let css = "#a { box-sizing: border-box; width: 200px; padding: 10px; border: 5px solid; }";
        with_layout(r#"<div id="a"></div>"#, css, 800.0, |root| {
            let d = find(root, "a").dimensions;
            assert_eq!(d.content.width, 170.0);
            assert_eq!(d.border_box().width, 200.0);
        });
    }

    /// ブロックは縦に積まれ、隣り合う上下マージンは大きいほうに相殺されること
    #[test]
    fn stacks_blocks_and_collapses_margins() {
        let css = "div { height: 50px; } #a { margin-bottom: 20px; } #b { margin-top: 30px; }";
        with_layout(
            r#"<div id="a"></div><div id="b"></div>"#,
            css,
            800.0,
            |root| {
                let a = find(root, "a").dimensions;
                let b = find(root, "b").dimensions;
                assert_eq!(a.content.y, 0.0);
                assert_eq!(b.content.y, 50.0 + 30.0, "20 + 30 ではなく max(20, 30)");
            },
        );
    }

    /// 高さを指定した要素でも、中身はちゃんと配置されること (はみ出しても描く)。
    /// 以前は height があると中身のテキストを描いていなかった
    #[test]
    fn explicit_height_keeps_content() {
        with_layout(
            r#"<div id="a">text</div>"#,
            "#a { height: 5px; }",
            800.0,
            |root| {
                assert_eq!(find(root, "a").dimensions.content.height, 5.0);
                assert_eq!(lines(root), vec!["text"]);
            },
        );
    }

    /// ブロックの中にテキストとブロックが混在しても、前後のテキストが消えないこと。
    /// 連続するインラインの中身は匿名ブロックに包まれ、縦に積まれる
    #[test]
    fn wraps_mixed_content_in_anonymous_boxes() {
        with_layout(
            "<div>before<p>para</p>after</div>",
            "p { margin: 0; }",
            800.0,
            |root| {
                assert_eq!(lines(root), vec!["before", "para", "after"]);
            },
        );
    }

    /// ソースのインデントや改行だけの部分から、空の行が生まれないこと
    #[test]
    fn ignores_whitespace_between_blocks() {
        with_layout(
            "<div id=\"a\">\n  <p>x</p>\n  <p>y</p>\n</div>",
            "",
            800.0,
            |root| {
                assert_eq!(find(root, "a").children.len(), 2);
            },
        );
    }

    // ---- 行の折り返し ----

    /// 幅に収まらない単語は次の行へ送られ、行末の空白は消えること。
    /// (文字サイズ 16 なので英字 1 文字 8px。"aaaa bbbb" = 72px)
    #[test]
    fn wraps_words_at_container_width() {
        with_layout("<p>aaaa bbbb cccc</p>", "p { margin: 0; }", 80.0, |root| {
            assert_eq!(lines(root), vec!["aaaa bbbb", "cccc"]);
        });
    }

    /// 日本語は単語を空白で区切らないので、文字と文字の間で折り返すこと (1 文字 16px)
    #[test]
    fn breaks_japanese_between_characters() {
        with_layout(
            "<p>あいうえおかきくけこ</p>",
            "p { margin: 0; }",
            80.0,
            |root| {
                assert_eq!(lines(root), vec!["あいうえお", "かきくけこ"]);
            },
        );
    }

    /// 行頭禁則: 「。」は行頭に置かず、直前の文字と一緒に次の行へ送ること
    #[test]
    fn does_not_start_line_with_period() {
        with_layout(
            "<p>あいうえお。</p>",
            "p { margin: 0; }",
            80.0,
            |root| {
                assert_eq!(lines(root), vec!["あいうえ", "お。"]);
            },
        );
    }

    /// 行末禁則: 開き括弧は行末に置かず、次の文字と一緒に送ること
    #[test]
    fn does_not_end_line_with_open_bracket() {
        with_layout(
            "<p>あいうえ「か」</p>",
            "p { margin: 0; }",
            80.0,
            |root| {
                assert_eq!(lines(root), vec!["あいうえ", "「か」"]);
            },
        );
    }

    /// 要素の境目をまたいでも、空白の無いところでは英単語を分割しないこと
    #[test]
    fn does_not_split_word_across_elements() {
        with_layout("<p>aaaa<b>bbbb</b></p>", "p { margin: 0; }", 40.0, |root| {
            assert_eq!(lines(root), vec!["aaaabbbb"], "はみ出しても分割しない");
        });
    }

    /// 空白の畳み込みは要素の境目をまたいで行われ、句読点の前に空白が入り込まないこと
    #[test]
    fn collapses_whitespace_across_elements() {
        let check = |src: &str, expected: &str| {
            with_layout(src, ".x { display: none; }", 800.0, |root| {
                assert_eq!(lines(root), vec![expected.to_string()], "入力: {src}");
            });
        };
        check("<p>Hello, <strong>world</strong>!</p>", "Hello, world!");
        check("<p>foo<strong>bar</strong>baz</p>", "foobarbaz");
        check("<p><b>a</b> <b>b</b></p>", "a b");
        check("<p>a   \n\t  b</p>", "a b");
        check(r#"<p>a <span class="x">隠す</span> b</p>"#, "a b");
    }

    /// 全角スペースは HTML の空白ではないので、畳まれずに残ること
    #[test]
    fn keeps_ideographic_spaces() {
        with_layout("<p>\u{3000}\u{3000}字下げ</p>", "", 800.0, |root| {
            assert_eq!(lines(root), vec!["\u{3000}\u{3000}字下げ"]);
        });
    }

    /// `<br>` で強制的に改行されること
    #[test]
    fn breaks_line_at_br() {
        with_layout("<p>a<br>b</p>", "", 800.0, |root| {
            assert_eq!(lines(root), vec!["a", "b"]);
        });
    }

    /// `<pre>` では空白と改行がそのまま残り、折り返さないこと
    #[test]
    fn preserves_whitespace_in_pre() {
        with_layout("<pre>a  b\nc</pre>", "", 10.0, |root| {
            assert_eq!(lines(root), vec!["a  b", "c"]);
        });
    }

    /// text-align: center で、行の余白が左右に等分されること
    #[test]
    fn centers_text() {
        with_layout(
            "<p>abcd</p>",
            "p { margin: 0; text-align: center; }",
            100.0,
            |root| {
                let f = fragments(root)[0];
                assert_eq!(f.x, (100.0 - 32.0) / 2.0);
            },
        );
    }

    /// 行の高さは line-height で決まり、2 行目は 1 行目の真下に来ること
    #[test]
    fn stacks_lines_by_line_height() {
        with_layout(
            "<p>a<br>b</p>",
            "p { margin: 0; font-size: 10px; line-height: 2; }",
            800.0,
            |root| {
                let f = fragments(root);
                assert_eq!(f[1].baseline - f[0].baseline, 20.0);
            },
        );
    }

    /// 太字・背景色・下線は、インライン要素の中の文字に引き継がれること
    #[test]
    fn carries_inline_styles_to_text() {
        with_layout(
            "<p>a<mark>b<strong>c</strong></mark> <a>d</a></p>",
            "",
            800.0,
            |root| {
                let f = fragments(root);
                let get = |t: &str| f.iter().find(|x| x.text == t).unwrap();
                assert!(get("b").style.background.is_some());
                assert!(get("c").style.bold && get("c").style.background.is_some());
                assert!(get("d").style.underline);
                assert!(get("a").style.background.is_none());
            },
        );
    }

    /// リストの項目に、ul なら「•」、ol なら番号のマーカーが付くこと
    #[test]
    fn adds_list_markers() {
        let src = r#"<ul><li id="u">x</li></ul><ol><li>y</li><li id="o">z</li></ol><ul style="list-style: none"><li id="n">w</li></ul>"#;
        with_layout(src, "", 800.0, |root| {
            assert_eq!(find(root, "u").marker.as_ref().unwrap().text, "•");
            assert_eq!(find(root, "o").marker.as_ref().unwrap().text, "2.");
            assert!(find(root, "n").marker.is_none());
            let marker = find(root, "u").marker.as_ref().unwrap();
            assert!(
                marker.x < find(root, "u").dimensions.content.x,
                "マーカーは左の外側に置く"
            );
        });
    }

    /// 文書の高さには、ブロックの下マージンまでが含まれること
    #[test]
    fn measures_document_height() {
        with_layout(
            r#"<div id="a"></div>"#,
            "#a { height: 100px; margin-bottom: 20px; }",
            800.0,
            |root| {
                assert_eq!(root.document_height(), 120.0);
            },
        );
    }
}

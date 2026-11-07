//! スタイル解決: DOM + CSS → スタイルツリー。
//!
//! ブラウザは DOM の各ノードについて「結局このプロパティはどの値になるのか」を
//! 決定する必要がある。同じ要素に複数のルールが当たることがあるからだ。
//! その決定は 4 つの仕組みで行われる:
//!
//! 1. **セレクタマッチング** — そのルールはこの要素に当たるか?
//!    (`.card p` なら、自分が p で、祖先のどこかに .card があるか)
//! 2. **カスケード** — 複数当たったとき、どれを優先するか?
//!    (オリジンの順 → 詳細度の順 → 記述順)
//! 3. **継承** — 指定が無いプロパティを親から受け継ぐか?
//! 4. **算出値の計算** — `2em` や `1.5rem` のような相対値を px に確定させる。
//!    `em` は親の文字サイズに依存するので、親から順に確定させていく必要がある
//!
//! 結果は「DOM と同じ形をしていて、各ノードに確定済みスタイルが付いた木」
//! = スタイルツリー になる。レイアウト (layout.rs) はこの木を入力に取る。

use std::collections::HashMap;

use crate::css::{
    Combinator, Rule, Selector, SimpleSelector, Specificity, Stylesheet, Unit, Value,
};
use crate::display_list::Color;
use crate::dom::{ElementData, Node, NodeType};

/// ブラウザ内蔵のデフォルトスタイル (UA = User Agent スタイルシート)。
///
/// `<h1>` が大きく表示されるのは HTML の機能ではなく、
/// ブラウザがこういう CSS を内部に持っているからである。
/// 値は実際のブラウザ (Chrome / Firefox) の UA スタイルシートにほぼ合わせてある。
/// 例えば h1 の `font-size: 2em` と `margin: 0.67em 0` はどちらも em だが、
/// 前者は「親の」文字サイズ、後者は「自分の」文字サイズが基準になる
pub const USER_AGENT_CSS: &str = "
html, body, div, p, h1, h2, h3, h4, h5, h6, ul, ol, dl, dt, dd, pre, blockquote, hr,
header, footer, main, nav, article, section, aside, figure, figcaption, address,
details, summary, form, fieldset, table { display: block; }
li { display: list-item; }
head, style, script, title, meta, link, template, noscript { display: none; }
html { color: black; line-height: 1.2; }
body { margin: 8px; }
h1 { font-size: 2em; margin: 0.67em 0; font-weight: bold; }
h2 { font-size: 1.5em; margin: 0.83em 0; font-weight: bold; }
h3 { font-size: 1.17em; margin: 1em 0; font-weight: bold; }
h4 { margin: 1.33em 0; font-weight: bold; }
h5 { font-size: 0.83em; margin: 1.67em 0; font-weight: bold; }
h6 { font-size: 0.67em; margin: 2.33em 0; font-weight: bold; }
p, dl, pre, blockquote, figure { margin: 1em 0; }
blockquote, figure { margin-left: 40px; margin-right: 40px; }
ul, ol { margin: 1em 0; padding-left: 40px; }
li ul, li ol { margin: 0; }
ol { list-style-type: decimal; }
dd { margin-left: 40px; }
pre { white-space: pre; }
hr { margin: 0.5em auto; border: 1px inset gray; }
strong, b, th { font-weight: bold; }
a { color: #0000ee; text-decoration: underline; }
mark { background-color: yellow; color: black; }
";

/// ルート要素の文字サイズ。`rem` の基準であり、何も指定が無いときの文字サイズ
pub const ROOT_FONT_SIZE: f32 = 16.0;

/// プロパティ名 → 確定した値
pub type PropertyMap = HashMap<String, Value>;

/// スタイルツリーのノード。DOM ノードへの参照と、確定済みスタイルを持つ
pub struct StyledNode<'a> {
    pub node: &'a Node,
    pub specified_values: PropertyMap,
    pub children: Vec<StyledNode<'a>>,
}

impl StyledNode<'_> {
    /// プロパティの値を引く
    pub fn value(&self, name: &str) -> Option<&Value> {
        self.specified_values.get(name)
    }

    /// 長さプロパティを px で引く (未指定、または % など px に確定していなければ default)
    pub fn px(&self, name: &str, default: f32) -> f32 {
        self.value(name).and_then(|v| v.to_px()).unwrap_or(default)
    }

    /// 色プロパティを引く
    pub fn color(&self, name: &str) -> Option<Color> {
        self.value(name).and_then(|v| v.to_color())
    }

    /// キーワードプロパティを引く
    pub fn keyword(&self, name: &str) -> Option<&str> {
        self.value(name).and_then(|v| v.as_keyword())
    }

    /// 算出済みの文字サイズ (px)
    pub fn font_size(&self) -> f32 {
        self.px("font-size", ROOT_FONT_SIZE)
    }

    /// この要素のタグ名
    pub fn tag_name(&self) -> Option<&str> {
        self.node.tag_name()
    }
}

/// 親から子へ受け継がれるプロパティ。
/// `color` を body に指定するだけで文書全体の文字色が変わるのは、
/// この継承の仕組みがあるから。逆に `margin` は継承されない
/// (継承したら入れ子のたびに余白が増えてしまう)
const INHERITED_PROPERTIES: &[&str] = &[
    "color",
    "font-size",
    "font-weight",
    "line-height",
    "text-align",
    "white-space",
    "list-style-type",
];

/// DOM ツリーとスタイルシートからスタイルツリーを作る。
/// `stylesheets` は優先度の低い順に渡す (UA スタイル → 著者スタイル)。
/// CSS ではオリジンの優先順位が詳細度より強いので、この順番自体が意味を持つ
pub fn style_tree<'a>(root: &'a Node, stylesheets: &[&Stylesheet]) -> StyledNode<'a> {
    let mut ancestors = Vec::new();
    style_node(root, stylesheets, &PropertyMap::new(), &mut ancestors)
}

/// `chain` は自分を含む祖先の列 (末尾が自分)。子孫セレクタの判定に使う
fn style_node<'a>(
    node: &'a Node,
    stylesheets: &[&Stylesheet],
    parent_values: &PropertyMap,
    chain: &mut Vec<&'a ElementData>,
) -> StyledNode<'a> {
    let is_element = if let NodeType::Element(element) = &node.node_type {
        chain.push(element);
        true
    } else {
        false
    };
    let specified_values = if is_element {
        specified_values(chain, stylesheets, parent_values)
    } else {
        // テキストノードにはセレクタが当たらない。親から継承プロパティだけを受け継ぐ
        // (display や margin まで受け継ぐと、テキストが親と同じ箱のように扱われてしまう)
        inherited_only(parent_values)
    };
    let children = node
        .children
        .iter()
        .map(|child| style_node(child, stylesheets, &specified_values, chain))
        .collect();
    if is_element {
        chain.pop();
    }
    StyledNode {
        node,
        specified_values,
        children,
    }
}

/// 継承されるプロパティだけを取り出す
fn inherited_only(parent_values: &PropertyMap) -> PropertyMap {
    let mut values = PropertyMap::new();
    for name in INHERITED_PROPERTIES {
        if let Some(value) = parent_values.get(*name) {
            values.insert(name.to_string(), value.clone());
        }
    }
    values
}

/// 1 要素ぶんのスタイルを確定する (カスケードの本体)
fn specified_values(
    chain: &[&ElementData],
    stylesheets: &[&Stylesheet],
    parent_values: &PropertyMap,
) -> PropertyMap {
    // 1. まず親から継承プロパティを引き継ぐ (最も弱い)
    let mut values = inherited_only(parent_values);

    // 2. スタイルシートを優先度の低い順に適用する。
    //    同じオリジン内では詳細度の低い順に適用するので、
    //    強いルールが後から上書きすることになる (sort は安定なので、
    //    詳細度が同じなら記述順が保たれ、後に書いたものが勝つ)
    for stylesheet in stylesheets {
        let mut rules = matching_rules(chain, stylesheet);
        rules.sort_by_key(|(specificity, _)| *specificity);
        for (_, rule) in rules {
            for declaration in &rule.declarations {
                values.insert(declaration.name.clone(), declaration.value.clone());
            }
        }
    }

    // 3. style 属性 (インラインスタイル) は、どのセレクタよりも強い
    if let Some(inline) = chain
        .last()
        .and_then(|element| element.attributes.get("style"))
    {
        for declaration in crate::css::parse_inline_style(inline) {
            values.insert(declaration.name, declaration.value);
        }
    }

    // 4. 相対値を確定させる
    compute_values(&mut values, parent_values);
    values
}

/// 算出値 (computed value) の計算。カスケードで決まった値のうち、
/// 親や自分の文字サイズに依存するものを px に確定させる。
/// `%` は基準 (親の幅など) がレイアウトするまで分からないので、ここでは残す
fn compute_values(values: &mut PropertyMap, parent_values: &PropertyMap) {
    // `inherit` / `initial` / `unset` を解決する
    let names: Vec<String> = values.keys().cloned().collect();
    for name in names {
        let inherited = INHERITED_PROPERTIES.contains(&name.as_str());
        match values[&name].as_keyword() {
            Some("inherit") => match parent_values.get(&name) {
                Some(v) => {
                    values.insert(name, v.clone());
                }
                None => {
                    values.remove(&name);
                }
            },
            Some("unset") if inherited => match parent_values.get(&name) {
                Some(v) => {
                    values.insert(name, v.clone());
                }
                None => {
                    values.remove(&name);
                }
            },
            Some("initial") | Some("unset") => {
                values.remove(&name);
            }
            _ => {}
        }
    }

    // font-size を先に確定させる。他の em はこれを基準にするため
    let parent_font_size = parent_values
        .get("font-size")
        .and_then(Value::to_px)
        .unwrap_or(ROOT_FONT_SIZE);
    let font_size = match values.get("font-size") {
        Some(Value::Length(v, Unit::Px)) => *v,
        // font-size に使う em と % は「親の」文字サイズが基準
        Some(Value::Length(v, Unit::Em)) => v * parent_font_size,
        Some(Value::Length(v, Unit::Percent)) => v / 100.0 * parent_font_size,
        Some(Value::Length(v, Unit::Rem)) => v * ROOT_FONT_SIZE,
        Some(Value::Keyword(k)) => keyword_font_size(k, parent_font_size),
        _ => parent_font_size,
    };
    values.insert("font-size".into(), Value::px(font_size));

    // それ以外の em は「自分の」文字サイズが基準
    for (name, value) in values.iter_mut() {
        if let Value::Length(v, unit) = *value {
            match unit {
                Unit::Em => *value = Value::px(v * font_size),
                Unit::Rem => *value = Value::px(v * ROOT_FONT_SIZE),
                Unit::Percent if name == "line-height" => *value = Value::px(v / 100.0 * font_size),
                // line-height: 1.5 のような単位なしの倍率は、そのまま継承させる。
                // px にしてしまうと、子の文字サイズが違っても親の行の高さを引き継いでしまう
                _ => {}
            }
        }
    }

    // ボーダー: 線種が none (または未指定) なら幅は 0 になる、というのが CSS の決まり。
    // 色の指定が無ければ文字色 (currentcolor) を使う
    for side in ["top", "right", "bottom", "left"] {
        let width_key = format!("border-{side}-width");
        let style = values
            .get(&format!("border-{side}-style"))
            .and_then(Value::as_keyword);
        let width = match style {
            None | Some("none") | Some("hidden") => 0.0,
            Some(_) => match values.get(&width_key) {
                Some(Value::Keyword(k)) if k == "thin" => 1.0,
                Some(Value::Keyword(k)) if k == "thick" => 5.0,
                Some(v) => v.to_px().unwrap_or(3.0),
                None => 3.0,
            },
        };
        values.insert(width_key, Value::px(width));
        let color_key = format!("border-{side}-color");
        let has_color = values
            .get(&color_key)
            .is_some_and(|v| v.to_color().is_some() || v.as_keyword() == Some("transparent"));
        if !has_color {
            let current =
                values
                    .get("color")
                    .cloned()
                    .unwrap_or(Value::Color(Color { r: 0, g: 0, b: 0 }));
            values.insert(color_key, current);
        }
    }
}

/// `small` `large` などのキーワードで指定された文字サイズ
fn keyword_font_size(keyword: &str, parent: f32) -> f32 {
    match keyword {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "smaller" => parent / 1.2,
        "larger" => parent * 1.2,
        _ => parent,
    }
}

/// この要素にマッチするルールを、詳細度付きで集める
fn matching_rules<'a>(
    chain: &[&ElementData],
    stylesheet: &'a Stylesheet,
) -> Vec<(Specificity, &'a Rule)> {
    stylesheet
        .rules
        .iter()
        .filter_map(|rule| match_rule(chain, rule))
        .collect()
}

/// ルールのセレクタのうち 1 つでも当たれば、その詳細度とともに返す。
/// セレクタは詳細度の高い順に並べてあるので、最初に当たったものが最大
fn match_rule<'a>(chain: &[&ElementData], rule: &'a Rule) -> Option<(Specificity, &'a Rule)> {
    rule.selectors
        .iter()
        .find(|selector| matches(chain, selector))
        .map(|selector| (selector.specificity(), rule))
}

/// セレクタが要素に当たるか判定する。`chain` の末尾が判定対象の要素。
///
/// 結合子を含むセレクタは**右から左へ**読む。`.card p` なら、まず自分が `p` かを見て、
/// 当たったら祖先をさかのぼって `.card` を探す。左から読むと「すべての .card の
/// すべての子孫」を調べることになるので、ブラウザも右から左に照合している
fn matches(chain: &[&ElementData], selector: &Selector) -> bool {
    // まず対象 (いちばん右の単純セレクタ) をこの要素に当て、残りを祖先側へ見ていく
    let last = selector.parts.len() - 1;
    let pos = chain.len() - 1;
    matches_simple(chain[pos], selector.subject()) && matches_rest(chain, selector, last, pos)
}

/// `parts[k]` が `chain[pos]` に当たっているとき、それより左の部分も当たるか。
/// 子孫結合子では「どの祖先で当てるか」に複数の候補がありうるので、順に試す
fn matches_rest(chain: &[&ElementData], selector: &Selector, k: usize, pos: usize) -> bool {
    if k == 0 {
        return true;
    }
    let prev = &selector.parts[k - 1];
    match selector.combinators[k - 1] {
        Combinator::Child => {
            pos > 0
                && matches_simple(chain[pos - 1], prev)
                && matches_rest(chain, selector, k - 1, pos - 1)
        }
        Combinator::Descendant => (0..pos)
            .rev()
            .any(|p| matches_simple(chain[p], prev) && matches_rest(chain, selector, k - 1, p)),
    }
}

/// 単純セレクタが要素に当たるか。指定された条件を「すべて」満たす必要がある (AND 条件)
fn matches_simple(element: &ElementData, selector: &SimpleSelector) -> bool {
    // タグ名の指定があり、一致しない
    if let Some(tag) = &selector.tag_name {
        if element.tag_name != *tag {
            return false;
        }
    }
    // ID の指定があり、一致しない
    if let Some(id) = &selector.id {
        if element.attributes.get("id") != Some(id) {
            return false;
        }
    }
    // class の指定があり、要素が持っていないものがある
    if !selector.classes.is_empty() {
        let element_classes: Vec<&str> = element
            .attributes
            .get("class")
            .map(|c| c.split_whitespace().collect())
            .unwrap_or_default();
        if !selector
            .classes
            .iter()
            .all(|c| element_classes.contains(&c.as_str()))
        {
            return false;
        }
    }
    true
}

/// DOM から `<style>` 要素の中身をすべて集めて 1 本の CSS 文字列にする。
/// 本物のブラウザは外部 CSS (`<link rel="stylesheet">`) も取得して同様に扱うが、
/// それはネットワークが入る Phase 5 以降の話
pub fn extract_inline_styles(node: &Node) -> String {
    let mut css = String::new();
    collect_styles(node, &mut css);
    css
}

fn collect_styles(node: &Node, out: &mut String) {
    if node.tag_name() == Some("style") {
        for child in &node.children {
            if let NodeType::Text(text) = &child.node_type {
                out.push_str(text);
                out.push('\n');
            }
        }
        return;
    }
    for child in &node.children {
        collect_styles(child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{css, html};

    /// HTML と CSS からスタイルツリーを作り、`path` で指定した子孫のスタイルを取り出す。
    /// path は html 要素から見た子のインデックスの列
    fn style_at(html_src: &str, css_src: &str, path: &[usize]) -> PropertyMap {
        let dom = html::parse(html_src);
        let sheet = css::parse(css_src);
        let tree = style_tree(&dom, &[&sheet]);
        let mut node = &tree;
        for &i in path {
            node = &node.children[i];
        }
        node.specified_values.clone()
    }

    fn px_of(values: &PropertyMap, name: &str) -> Option<f32> {
        values.get(name).and_then(Value::to_px)
    }

    /// 要素セレクタが当たり、宣言が確定値として取り込まれること
    #[test]
    fn matches_element_selector() {
        let v = style_at("<html><p>x</p></html>", "p { font-size: 20px; }", &[0]);
        assert_eq!(px_of(&v, "font-size"), Some(20.0));
    }

    /// class セレクタが当たること。class 属性は複数の名前を空白区切りで持てるので、
    /// そのうち 1 つに一致すればマッチする
    #[test]
    fn matches_class_selector() {
        let v = style_at(
            r#"<html><p class="a card">x</p></html>"#,
            ".card { font-size: 9px; }",
            &[0],
        );
        assert_eq!(px_of(&v, "font-size"), Some(9.0));
    }

    /// ID セレクタが当たること
    #[test]
    fn matches_id_selector() {
        let v = style_at(
            r#"<html><p id="main">x</p></html>"#,
            "#main { font-size: 7px; }",
            &[0],
        );
        assert_eq!(px_of(&v, "font-size"), Some(7.0));
    }

    /// 単純セレクタの条件は AND であること。
    /// `.card` を持たない要素には `p.card` は当たらない (文字サイズは既定の 16px のまま)
    #[test]
    fn requires_all_conditions_to_match() {
        let v = style_at("<html><p>x</p></html>", "p.card { font-size: 99px; }", &[0]);
        assert_eq!(px_of(&v, "font-size"), Some(ROOT_FONT_SIZE));
    }

    /// 子孫結合子: 祖先のどこかに .card があれば当たり、無ければ当たらないこと
    #[test]
    fn matches_descendant_combinator() {
        let html = r#"<html><div class="card"><section><p>x</p></section></div><p>y</p></html>"#;
        let css = ".card p { font-size: 30px; }";
        assert_eq!(
            px_of(&style_at(html, css, &[0, 0, 0]), "font-size"),
            Some(30.0)
        );
        assert_eq!(px_of(&style_at(html, css, &[1]), "font-size"), Some(16.0));
    }

    /// 子結合子: 直接の親でなければ当たらないこと
    #[test]
    fn matches_child_combinator() {
        let html = r#"<html><ul><li>a</li></ul><div><ul><li>b</li></ul></div></html>"#;
        let css = "html > ul > li { font-size: 30px; }";
        assert_eq!(
            px_of(&style_at(html, css, &[0, 0]), "font-size"),
            Some(30.0)
        );
        assert_eq!(
            px_of(&style_at(html, css, &[1, 0, 0]), "font-size"),
            Some(16.0)
        );
    }

    /// 子孫結合子の照合で、近い祖先が当たっても左側が失敗するときは、
    /// より遠い祖先を試すこと (`.a > .b p` で、近い .b の親が .a でない場合)
    #[test]
    fn backtracks_over_ancestors() {
        let html = r#"<html><div class="a"><div class="b"><div class="b"><p>x</p></div></div></div></html>"#;
        let v = style_at(html, ".a > .b p { font-size: 30px; }", &[0, 0, 0, 0]);
        assert_eq!(px_of(&v, "font-size"), Some(30.0));
    }

    /// 詳細度による競合解決。同じプロパティを 3 つのルールが指定していても、
    /// 最も詳細度の高い ID セレクタの値が採用される (記述順は問わない)
    #[test]
    fn resolves_conflict_by_specificity() {
        let v = style_at(
            r#"<html><p id="main" class="card">x</p></html>"#,
            "#main { font-size: 30px; } p { font-size: 10px; } .card { font-size: 20px; }",
            &[0],
        );
        assert_eq!(px_of(&v, "font-size"), Some(30.0));
    }

    /// 詳細度が同じ場合は、後に書かれたルールが勝つこと
    #[test]
    fn later_rule_wins_on_equal_specificity() {
        let v = style_at(
            "<html><p>x</p></html>",
            "p { font-size: 10px; } p { font-size: 40px; }",
            &[0],
        );
        assert_eq!(px_of(&v, "font-size"), Some(40.0));
    }

    /// オリジンの優先順位が詳細度より強いこと。
    /// UA スタイルシートの ID セレクタより、著者スタイルの要素セレクタが勝つ
    #[test]
    fn author_origin_beats_user_agent_origin() {
        let dom = html::parse(r#"<html><p id="main">x</p></html>"#);
        let ua = css::parse("#main { font-size: 50px; }");
        let author = css::parse("p { font-size: 12px; }");
        let tree = style_tree(&dom, &[&ua, &author]);
        assert_eq!(tree.children[0].font_size(), 12.0);
    }

    /// 継承されるプロパティ (color) は、指定の無い子要素に親から伝わること
    #[test]
    fn inherits_color_to_descendants() {
        let v = style_at(
            "<html><body><p>x</p></body></html>",
            "body { color: red; }",
            &[0, 0],
        );
        assert_eq!(
            v.get("color").and_then(Value::to_color),
            Some(Color {
                r: 0xff,
                g: 0,
                b: 0
            })
        );
    }

    /// 継承されないプロパティ (margin-top) は子に伝わらないこと。
    /// 継承してしまうと入れ子のたびに余白が増えてしまう
    #[test]
    fn does_not_inherit_margin() {
        let v = style_at(
            "<html><body><p>x</p></body></html>",
            "body { margin-top: 40px; }",
            &[0, 0],
        );
        assert!(!v.contains_key("margin-top"));
    }

    /// `inherit` を書けば、継承しないプロパティでも親の値を使うこと
    #[test]
    fn resolves_inherit_keyword() {
        let v = style_at(
            "<html><body><p>x</p></body></html>",
            "body { margin-top: 40px; } p { margin-top: inherit; }",
            &[0, 0],
        );
        assert_eq!(px_of(&v, "margin-top"), Some(40.0));
    }

    /// font-size の em は「親の」文字サイズが基準になること。入れ子にすると掛け算で効く
    #[test]
    fn computes_em_font_size_from_parent() {
        let html = "<html><div><p>x</p></div></html>";
        let css = "div { font-size: 20px; } p { font-size: 1.5em; }";
        assert_eq!(
            px_of(&style_at(html, css, &[0, 0]), "font-size"),
            Some(30.0)
        );
        let nested = style_at(
            html,
            "div { font-size: 2em; } p { font-size: 2em; }",
            &[0, 0],
        );
        assert_eq!(px_of(&nested, "font-size"), Some(64.0), "16 × 2 × 2");
    }

    /// rem は常にルートの文字サイズ (16px) が基準で、親に影響されないこと
    #[test]
    fn computes_rem_from_root() {
        let v = style_at(
            "<html><div><p>x</p></div></html>",
            "div { font-size: 40px; } p { font-size: 0.75rem; }",
            &[0, 0],
        );
        assert_eq!(px_of(&v, "font-size"), Some(12.0));
    }

    /// font-size 以外の em は「自分の」文字サイズが基準になること。
    /// h1 の `margin: 0.67em` が h1 の大きな文字に比例するのはこのため
    #[test]
    fn computes_other_em_from_own_font_size() {
        let v = style_at(
            "<html><p>x</p></html>",
            "p { font-size: 20px; margin-top: 0.5em; }",
            &[0],
        );
        assert_eq!(px_of(&v, "margin-top"), Some(10.0));
    }

    /// 幅の % は親の幅が分かるまで確定できないので、レイアウトに持ち越すこと
    #[test]
    fn keeps_percent_width_for_layout() {
        let v = style_at("<html><p>x</p></html>", "p { width: 50%; }", &[0]);
        assert_eq!(v.get("width"), Some(&Value::Length(50.0, Unit::Percent)));
    }

    /// ボーダーの線種が無ければ幅は 0 になり、線種があって幅が無ければ medium (3px)。
    /// 色の指定が無ければ文字色を使う
    #[test]
    fn computes_border_widths_and_color() {
        let v = style_at(
            "<html><p>x</p></html>",
            "p { color: red; border-top-width: 5px; border-left-style: solid; }",
            &[0],
        );
        assert_eq!(
            px_of(&v, "border-top-width"),
            Some(0.0),
            "線種が無いので幅 0"
        );
        assert_eq!(
            px_of(&v, "border-left-width"),
            Some(3.0),
            "幅の既定は medium"
        );
        assert_eq!(
            v.get("border-left-color").and_then(Value::to_color),
            Some(Color {
                r: 0xff,
                g: 0,
                b: 0
            })
        );
    }

    /// `<style>` 要素の中身が CSS 文字列として取り出せること
    #[test]
    fn extracts_inline_style_element() {
        let dom = html::parse("<html><head><style>p { color: red; }</style></head></html>");
        let css_text = extract_inline_styles(&dom);
        assert!(
            css_text.contains("p { color: red; }"),
            "取り出した CSS: {css_text}"
        );
    }

    /// style 属性はどのセレクタ (ID を含む) よりも優先されること
    #[test]
    fn inline_style_beats_selectors() {
        let v = style_at(
            r#"<html><p id="x" style="font-size: 11px; margin: 0 2px">x</p></html>"#,
            "#x { font-size: 50px; }",
            &[0],
        );
        assert_eq!(px_of(&v, "font-size"), Some(11.0));
        assert_eq!(
            px_of(&v, "margin-right"),
            Some(2.0),
            "ショートハンドも展開される"
        );
    }
}

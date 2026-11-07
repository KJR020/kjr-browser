//! CSS パーサ: テキスト → スタイルシート。
//!
//! CSS の構造は HTML よりずっと単純で、「ルール」の並びでできている:
//!
//! ```text
//! .card p, h1 { color: red; margin: 0 auto; }
//! ~~~~~~~~~~~   ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~
//! セレクタ列     宣言ブロック (プロパティ: 値 の並び)
//! ```
//!
//! パーサの書き方は html.rs と同じ「1 文字ずつ読み進める」方式。
//!
//! 対応しているもの:
//! - セレクタ: 要素・class・ID・全称 (`*`) と、子孫結合子 (`a b`)・子結合子 (`a > b`)
//! - 値: 長さ (px / em / rem / % など)、色 (`#rgb` `#rrggbb` `rgb()` 色名)、キーワード
//! - ショートハンド: `margin` `padding` `border` などを個別のプロパティに展開する
//!
//! 対応していないもの (読み飛ばす): 擬似クラス (`:hover`)、属性セレクタ (`[x]`)、
//! 兄弟結合子 (`+` `~`)、`@media` などの at ルール、カスタムプロパティ (`--x`)、
//! `!important` (書いてあっても通常の宣言として扱う)。

use crate::display_list::Color;

/// スタイルシート 1 枚 = ルールの並び
pub struct Stylesheet {
    pub rules: Vec<Rule>,
}

/// ルール 1 個 = 「どれに」(セレクタ) + 「何を」(宣言)
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}

/// 単純セレクタ: `div.card#main` のように、1 つの要素に対する条件の組。
/// フィールドがすべて空なら `*` (すべての要素に当たる)
#[derive(Debug, Default)]
pub struct SimpleSelector {
    pub tag_name: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
}

/// 結合子: 単純セレクタ同士の関係
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Combinator {
    /// `a b` — b が a の子孫 (間に何階層挟まってもよい)
    Descendant,
    /// `a > b` — b が a の直接の子
    Child,
}

/// セレクタ: 単純セレクタを結合子でつないだもの。
/// `ul > li .note` なら parts = [ul, li, .note]、combinators = [Child, Descendant]。
/// 最後の単純セレクタ (ここでは `.note`) が、スタイルを当てる対象 (subject) になる
#[derive(Debug)]
pub struct Selector {
    pub parts: Vec<SimpleSelector>,
    pub combinators: Vec<Combinator>,
}

/// 詳細度 (specificity)。(ID の数, class の数, 要素名の数) の 3 つ組で表す。
/// タプルの比較は左から順に行われるので、これだけで CSS の優先順位が決まる:
/// ID 1 個はどんなに class を並べたルールより強い
pub type Specificity = (usize, usize, usize);

impl Selector {
    /// スタイルを当てる対象の単純セレクタ (いちばん右)
    pub fn subject(&self) -> &SimpleSelector {
        self.parts.last().expect("selector has at least one part")
    }

    /// 詳細度は、結合子でつないだすべての単純セレクタの合計
    pub fn specificity(&self) -> Specificity {
        self.parts.iter().fold((0, 0, 0), |(a, b, c), part| {
            (
                a + part.id.iter().count(),
                b + part.classes.len(),
                c + part.tag_name.iter().count(),
            )
        })
    }
}

/// 宣言 1 個 = `color: red` のようなプロパティと値の組
#[derive(Debug)]
pub struct Declaration {
    pub name: String,
    pub value: Value,
}

/// 長さの単位。単位は「何を基準にした長さか」を表しており、
/// px 以外は何かとの掛け算をしないと実際の大きさが決まらない:
/// - `em`: その要素の font-size (font-size 自身に使うときは親の font-size)
/// - `rem`: ルート要素の font-size (16px)
/// - `%`: プロパティごとに基準が違う (width なら親の幅、font-size なら親の font-size)
/// - 単位なし: `line-height: 1.5` のような倍率や、`font-weight: 700` のような数値
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    Px,
    Em,
    Rem,
    Percent,
    None,
}

/// CSS の値。型を分けておくと、描画側で「px なのか色なのか」を
/// 取り違えずに扱える
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `block`, `none`, `auto` など (小文字に正規化済み)
    Keyword(String),
    /// 数値と単位
    Length(f32, Unit),
    /// `#fff` `rgb(0, 0, 0)` `red` など
    Color(Color),
}

impl Value {
    /// px の長さを作る
    pub fn px(v: f32) -> Value {
        Value::Length(v, Unit::Px)
    }

    /// px の長さとして取り出す。em や % は基準が決まるまで px にできないので None
    pub fn to_px(&self) -> Option<f32> {
        match self {
            Value::Length(v, Unit::Px) => Some(*v),
            _ => None,
        }
    }

    /// 色として取り出す
    pub fn to_color(&self) -> Option<Color> {
        match self {
            Value::Color(c) => Some(*c),
            _ => None,
        }
    }

    /// キーワードとして取り出す
    pub fn as_keyword(&self) -> Option<&str> {
        match self {
            Value::Keyword(k) => Some(k),
            _ => None,
        }
    }
}

/// CSS 文字列をパースしてスタイルシートを返す
pub fn parse(source: &str) -> Stylesheet {
    let mut parser = Parser {
        pos: 0,
        input: strip_comments(source),
    };
    Stylesheet {
        rules: parser.parse_rules(),
    }
}

/// `style="color: red; margin: 0"` 属性の中身 (宣言だけの並び) をパースする
pub fn parse_inline_style(source: &str) -> Vec<Declaration> {
    let mut parser = Parser {
        pos: 0,
        input: format!("{{{}}}", strip_comments(source)),
    };
    parser.parse_declarations()
}

/// コメント `/* … */` を取り除く。CSS の仕様でもコメントは字句解析の段階で消え、
/// 構文解析には一切現れない。ここで落としておけば、セレクタの前・宣言の間・値の中の
/// どこにコメントがあっても後段は気にしなくてよい。
/// 文字列 (`"…"` / `'…'`) の中の `/*` はコメントではないので残す
fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                out.push(c);
                if c == q {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                out.push(c);
            }
            None if c == '/' && chars.peek() == Some(&'*') => {
                chars.next();
                // `*/` まで読み飛ばす (閉じていなければ末尾まで)
                let mut prev = '\0';
                for c in chars.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
                // コメントは空白 1 個と同じ扱い (`a/**/b` が `ab` にならないように)
                out.push(' ');
            }
            None => out.push(c),
        }
    }
    out
}

/// CSS の空白文字
fn is_css_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

/// 識別子 (タグ名・class 名・プロパティ名など) に使える文字
fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

struct Parser {
    pos: usize,
    input: String,
}

impl Parser {
    // ---- html.rs と同じ、1 文字単位の読み取り道具 ----

    fn next_char(&self) -> char {
        self.input[self.pos..].chars().next().unwrap()
    }

    fn eof(&self) -> bool {
        self.pos >= self.input.len()
    }

    fn consume_char(&mut self) -> char {
        let c = self.next_char();
        self.pos += c.len_utf8();
        c
    }

    fn consume_while(&mut self, test: impl Fn(char) -> bool) -> String {
        let mut result = String::new();
        while !self.eof() && test(self.next_char()) {
            result.push(self.consume_char());
        }
        result
    }

    /// 空白を読み飛ばし、1 文字でも読んだかを返す (子孫結合子の判定に使う)
    fn consume_whitespace(&mut self) -> bool {
        !self.consume_while(is_css_whitespace).is_empty()
    }

    fn parse_identifier(&mut self) -> String {
        self.consume_while(is_ident_char)
    }

    // ---- ルール ----

    fn parse_rules(&mut self) -> Vec<Rule> {
        let mut rules = Vec::new();
        loop {
            self.consume_whitespace();
            if self.eof() {
                break;
            }
            if self.next_char() == '@' {
                self.skip_at_rule();
                continue;
            }
            // 壊れたルールや未対応のセレクタだけのルールは None (読み飛ばす)
            if let Some(rule) = self.parse_rule() {
                rules.push(rule);
            }
        }
        rules
    }

    /// `@media (…) { … }` のようなブロック付きのものと、`@import …;` のような
    /// 文の形のものがある。どちらも未対応なので丸ごと読み飛ばす。
    /// (メディアクエリの中のルールも無視されるので、ダークモード用の指定などは効かない)
    fn skip_at_rule(&mut self) {
        self.consume_while(|c| c != '{' && c != ';');
        if self.eof() {
            return;
        }
        if self.next_char() == ';' {
            self.consume_char();
        } else {
            self.skip_block();
        }
    }

    /// `{` から対応する `}` までを読み飛ばす (入れ子も数える)
    fn skip_block(&mut self) {
        let mut depth = 0;
        while !self.eof() {
            match self.consume_char() {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
    }

    fn parse_rule(&mut self) -> Option<Rule> {
        let selectors = self.parse_selectors();
        if self.eof() {
            return None;
        }
        // セレクタが全部未対応でも、宣言ブロックは読んで捨てる必要がある
        let declarations = self.parse_declarations();
        if selectors.is_empty() {
            None
        } else {
            Some(Rule {
                selectors,
                declarations,
            })
        }
    }

    // ---- セレクタ ----

    /// カンマ区切りのセレクタ列を読む。`{` の手前まで。
    /// 未対応のセレクタ (`a:hover` など) はその 1 つだけを捨て、残りは生かす
    fn parse_selectors(&mut self) -> Vec<Selector> {
        let mut selectors = Vec::new();
        loop {
            self.consume_whitespace();
            if self.eof() || self.next_char() == '{' {
                break;
            }
            if self.next_char() == ',' {
                self.consume_char();
                continue;
            }
            let start = self.pos;
            match self.parse_selector() {
                Some(selector) => selectors.push(selector),
                None => {
                    self.consume_while(|c| c != ',' && c != '{');
                }
            }
            if self.pos == start {
                // 1 文字も読めなかったら進めて無限ループを避ける
                self.consume_char();
            }
        }
        // 詳細度の高い順に並べておくと、後で最も強いものを取り出しやすい
        selectors.sort_by_key(|s| std::cmp::Reverse(s.specificity()));
        selectors
    }

    /// 結合子を含むセレクタ 1 個。`ul > li .note` など
    fn parse_selector(&mut self) -> Option<Selector> {
        let mut parts = Vec::new();
        let mut combinators = Vec::new();
        loop {
            parts.push(self.parse_simple_selector()?);
            let had_space = self.consume_whitespace();
            if self.eof() {
                break;
            }
            match self.next_char() {
                ',' | '{' => break,
                '>' => {
                    self.consume_char();
                    self.consume_whitespace();
                    combinators.push(Combinator::Child);
                }
                // 隣接兄弟 `+`・一般兄弟 `~` は未対応
                '+' | '~' => return None,
                // 空白だけで区切られていれば子孫結合子
                _ if had_space => combinators.push(Combinator::Descendant),
                _ => return None,
            }
        }
        Some(Selector { parts, combinators })
    }

    /// 単純セレクタ 1 個。`div` `.card` `#main` `*` `div.card#main` など
    fn parse_simple_selector(&mut self) -> Option<SimpleSelector> {
        let start = self.pos;
        let mut selector = SimpleSelector::default();
        while !self.eof() {
            match self.next_char() {
                '#' => {
                    self.consume_char();
                    selector.id = Some(self.parse_identifier());
                }
                '.' => {
                    self.consume_char();
                    selector.classes.push(self.parse_identifier());
                }
                // 全称セレクタ: 何も条件を足さない
                '*' => {
                    self.consume_char();
                }
                // 擬似クラス・擬似要素・属性セレクタは未対応。
                // `*::before` を `*` として扱ってしまわないよう、セレクタごと捨てる
                ':' | '[' => return None,
                // HTML のタグ名は大文字小文字を区別しない
                c if is_ident_char(c) => {
                    selector.tag_name = Some(self.parse_identifier().to_ascii_lowercase());
                }
                _ => break,
            }
        }
        if self.pos == start {
            None
        } else {
            Some(selector)
        }
    }

    // ---- 宣言 ----

    /// 宣言ブロック `{ prop: value; ... }` を読む
    fn parse_declarations(&mut self) -> Vec<Declaration> {
        let mut declarations = Vec::new();
        self.consume_whitespace();
        if self.eof() || self.next_char() != '{' {
            return declarations;
        }
        self.consume_char(); // '{'
        loop {
            self.consume_whitespace();
            if self.eof() {
                break;
            }
            match self.next_char() {
                '}' => {
                    self.consume_char();
                    break;
                }
                ';' => {
                    self.consume_char();
                    continue;
                }
                _ => {}
            }
            let start = self.pos;
            match self.parse_declaration() {
                Some(mut expanded) => declarations.append(&mut expanded),
                None => {
                    // 読めない宣言は次の ; か } まで飛ばす
                    self.read_value_text();
                }
            }
            if self.pos == start {
                self.consume_char();
            }
        }
        declarations
    }

    /// 宣言 1 個。ショートハンドは個別のプロパティに展開されるので、複数返ることがある
    fn parse_declaration(&mut self) -> Option<Vec<Declaration>> {
        let name = self.parse_identifier().to_ascii_lowercase();
        if name.is_empty() {
            return None;
        }
        self.consume_whitespace();
        if self.eof() || self.next_char() != ':' {
            return None;
        }
        self.consume_char(); // ':'
        let raw = self.read_value_text();
        if !self.eof() && self.next_char() == ';' {
            self.consume_char();
        }
        let raw = strip_important(raw.trim());
        if raw.is_empty() {
            return None;
        }
        // カスタムプロパティ (`--x: …`) は未対応。値ごと読み捨てる
        if name.starts_with("--") {
            return Some(Vec::new());
        }
        let values: Vec<Value> = split_components(raw)
            .iter()
            .map(|t| parse_component(t))
            .collect();
        Some(expand_shorthand(&name, &values))
    }

    /// 値の部分を `;` か `}` の手前まで生の文字列として読む。
    /// `rgb(0, 0, 0)` の括弧の中や、`"a;b"` のような文字列の中の `;` では止まらない
    fn read_value_text(&mut self) -> String {
        let mut out = String::new();
        let mut depth = 0i32;
        let mut quote: Option<char> = None;
        while !self.eof() {
            let c = self.next_char();
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
            } else {
                match c {
                    '"' | '\'' => quote = Some(c),
                    '(' => depth += 1,
                    ')' => depth = (depth - 1).max(0),
                    ';' | '}' if depth == 0 => break,
                    _ => {}
                }
            }
            out.push(self.consume_char());
        }
        out
    }
}

/// `!important` を取り除く。優先度の引き上げ自体は未対応なので、
/// 通常の宣言として扱う
fn strip_important(raw: &str) -> &str {
    match raw.rfind('!') {
        Some(i) if raw[i + 1..].trim().eq_ignore_ascii_case("important") => raw[..i].trim_end(),
        _ => raw,
    }
}

/// 値の文字列を空白で区切って成分に分ける。`0 auto` → [`0`, `auto`]。
/// 括弧の中 (`rgb(30, 34, 48)`) と文字列の中では区切らない
fn split_components(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for c in raw.chars() {
        match quote {
            Some(q) => {
                current.push(c);
                if c == q {
                    quote = None;
                }
                continue;
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '(' => depth += 1,
            None if c == ')' => depth = (depth - 1).max(0),
            None if depth == 0 && is_css_whitespace(c) => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
                continue;
            }
            None => {}
        }
        current.push(c);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// 値の成分 1 つを解釈する。先頭の文字で種類を見分ける
fn parse_component(token: &str) -> Value {
    if let Some(hex) = token.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    let lower = token.to_ascii_lowercase();
    if lower.starts_with("rgb(") || lower.starts_with("rgba(") {
        return parse_rgb(&lower);
    }
    let mut chars = lower.chars();
    let first = chars.next().unwrap_or(' ');
    let second = chars.next().unwrap_or(' ');
    let numeric = first.is_ascii_digit()
        || first == '.'
        || ((first == '-' || first == '+') && (second.is_ascii_digit() || second == '.'));
    if numeric {
        return parse_length(&lower);
    }
    match named_color(&lower) {
        Some(color) => Value::Color(color),
        None => Value::Keyword(lower),
    }
}

/// `16px` `1.5em` `50%` `0` `1.85` のような数値と単位
fn parse_length(token: &str) -> Value {
    let split = token
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || (i == 0 && (c == '-' || c == '+'))))
        .map(|(i, _)| i)
        .unwrap_or(token.len());
    let Ok(number) = token[..split].parse::<f32>() else {
        return Value::Keyword(token.to_string());
    };
    match &token[split..] {
        "px" => Value::Length(number, Unit::Px),
        "em" => Value::Length(number, Unit::Em),
        "rem" => Value::Length(number, Unit::Rem),
        "%" => Value::Length(number, Unit::Percent),
        // 絶対単位は px に換算できる (CSS では 1in = 96px と決まっている)
        "pt" => Value::px(number * 96.0 / 72.0),
        "pc" => Value::px(number * 16.0),
        "in" => Value::px(number * 96.0),
        "cm" => Value::px(number * 96.0 / 2.54),
        "mm" => Value::px(number * 96.0 / 25.4),
        // ex と ch はおおよそ 0.5em とみなす
        "ex" | "ch" => Value::Length(number * 0.5, Unit::Em),
        // 単位なしの 0 は長さの 0 として扱ってよい (CSS の決まり)
        "" if number == 0.0 => Value::px(0.0),
        "" => Value::Length(number, Unit::None),
        // vh / vw などは未対応
        _ => Value::Keyword(token.to_string()),
    }
}

/// `#fff` `#ffffff` と、透明度付きの `#ffff` `#ffffffff`。
/// 透明度は扱えないので無視するが、完全に透明 (アルファ 0) なら `transparent` にする
fn parse_hex_color(hex: &str) -> Value {
    let digits: Vec<u8> = hex
        .chars()
        .filter_map(|c| c.to_digit(16))
        .map(|d| d as u8)
        .collect();
    if digits.len() != hex.len() {
        return Value::Keyword(format!("#{hex}"));
    }
    let (r, g, b, a) = match digits.len() {
        // 3 桁・4 桁は各桁を 2 回繰り返す (#f00 → #ff0000)
        3 | 4 => (
            digits[0] * 17,
            digits[1] * 17,
            digits[2] * 17,
            digits.get(3).map_or(255, |d| d * 17),
        ),
        6 | 8 => (
            digits[0] * 16 + digits[1],
            digits[2] * 16 + digits[3],
            digits[4] * 16 + digits[5],
            if digits.len() == 8 {
                digits[6] * 16 + digits[7]
            } else {
                255
            },
        ),
        _ => return Value::Keyword(format!("#{hex}")),
    };
    if a == 0 {
        Value::Keyword("transparent".into())
    } else {
        Value::Color(Color { r, g, b })
    }
}

/// `rgb(255, 0, 0)` `rgba(0, 0, 0, .5)` `rgb(100% 0% 0% / 50%)`。
/// 透明度は `#rrggbbaa` と同じく、0 のときだけ `transparent` にする
fn parse_rgb(lower: &str) -> Value {
    let inner = lower
        .split_once('(')
        .map(|(_, rest)| rest.trim_end_matches(')'))
        .unwrap_or("");
    let numbers: Vec<f32> = inner
        .split(|c: char| c == ',' || c == '/' || is_css_whitespace(c))
        .filter(|s| !s.is_empty())
        .map(|s| match s.strip_suffix('%') {
            Some(p) => p.parse::<f32>().map(|v| v / 100.0 * 255.0).unwrap_or(0.0),
            None => s.parse::<f32>().unwrap_or(0.0),
        })
        .collect();
    if numbers.len() < 3 {
        return Value::Keyword(lower.to_string());
    }
    if numbers.get(3) == Some(&0.0) {
        return Value::Keyword("transparent".into());
    }
    let channel = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    Value::Color(Color {
        r: channel(numbers[0]),
        g: channel(numbers[1]),
        b: channel(numbers[2]),
    })
}

/// 名前付きの色。本物の CSS には 140 種以上あるが、ここでは代表的なものだけ
fn named_color(name: &str) -> Option<Color> {
    let (r, g, b) = match name {
        "black" => (0x00, 0x00, 0x00),
        "white" => (0xff, 0xff, 0xff),
        "red" => (0xff, 0x00, 0x00),
        "green" => (0x00, 0x80, 0x00),
        "blue" => (0x00, 0x00, 0xff),
        "yellow" => (0xff, 0xff, 0x00),
        "gray" | "grey" => (0x80, 0x80, 0x80),
        "silver" => (0xc0, 0xc0, 0xc0),
        "lightgray" | "lightgrey" => (0xd3, 0xd3, 0xd3),
        "darkgray" | "darkgrey" => (0xa9, 0xa9, 0xa9),
        "whitesmoke" => (0xf5, 0xf5, 0xf5),
        "navy" => (0x00, 0x00, 0x80),
        "teal" => (0x00, 0x80, 0x80),
        "maroon" => (0x80, 0x00, 0x00),
        "purple" => (0x80, 0x00, 0x80),
        "olive" => (0x80, 0x80, 0x00),
        "lime" => (0x00, 0xff, 0x00),
        "aqua" | "cyan" => (0x00, 0xff, 0xff),
        "fuchsia" | "magenta" => (0xff, 0x00, 0xff),
        "orange" => (0xff, 0xa5, 0x00),
        "crimson" => (0xdc, 0x14, 0x3c),
        "gold" => (0xff, 0xd7, 0x00),
        "pink" => (0xff, 0xc0, 0xcb),
        "brown" => (0xa5, 0x2a, 0x2a),
        _ => return None,
    };
    Some(Color { r, g, b })
}

// ---- ショートハンドの展開 ----

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

/// ボーダーの線種として認識するキーワード
const BORDER_STYLES: &[&str] = &[
    "none", "hidden", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset",
];

fn declaration(name: impl Into<String>, value: Value) -> Declaration {
    Declaration {
        name: name.into(),
        value,
    }
}

/// ショートハンドを個別のプロパティ (ロングハンド) に展開する。
/// 展開をパースの段階で済ませておくと、カスケードは「同じ名前のプロパティを
/// 後勝ちで上書きする」だけで済む。`margin: 0` の後に `margin-top: 8px` を書けば
/// 上だけが 8px になる、という CSS の挙動もこれで自然に再現できる
fn expand_shorthand(name: &str, values: &[Value]) -> Vec<Declaration> {
    match name {
        "margin" | "padding" => four_sides(values)
            .into_iter()
            .map(|(side, v)| declaration(format!("{name}-{side}"), v))
            .collect(),
        "border-width" | "border-style" | "border-color" => {
            let part = &name["border-".len()..];
            four_sides(values)
                .into_iter()
                .map(|(side, v)| declaration(format!("border-{side}-{part}"), v))
                .collect()
        }
        "border" => SIDES
            .iter()
            .flat_map(|side| border_side(side, values))
            .collect(),
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            border_side(&name["border-".len()..], values)
        }
        "background" => values
            .iter()
            .find(|v| matches!(v, Value::Color(_)) || v.as_keyword() == Some("transparent"))
            .map(|v| vec![declaration("background-color", v.clone())])
            .unwrap_or_default(),
        "list-style" => values
            .iter()
            .filter_map(|v| v.as_keyword())
            .find(|k| matches!(*k, "none" | "disc" | "circle" | "square" | "decimal"))
            .map(|k| {
                vec![declaration(
                    "list-style-type",
                    Value::Keyword(k.to_string()),
                )]
            })
            .unwrap_or_default(),
        // ショートハンドでなければそのまま (値が複数あっても先頭だけを使う)
        _ => values
            .first()
            .map(|v| vec![declaration(name, v.clone())])
            .unwrap_or_default(),
    }
}

/// 上下左右を 1〜4 個の値で指定する書き方を展開する。
/// 1 個: 全部 / 2 個: 上下・左右 / 3 個: 上・左右・下 / 4 個: 上・右・下・左 (時計回り)
fn four_sides(values: &[Value]) -> Vec<(&'static str, Value)> {
    let [top, right, bottom, left] = match values {
        [a] => [a, a, a, a],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d, ..] => [a, b, c, d],
        [] => return Vec::new(),
    };
    vec![
        ("top", top.clone()),
        ("right", right.clone()),
        ("bottom", bottom.clone()),
        ("left", left.clone()),
    ]
}

/// `border: 1px solid #ccc` の 1 辺ぶん。成分の順番は自由なので、型で見分ける。
/// 省略した成分は初期値に戻る (幅 medium・線種 none・色 currentcolor)。
/// 線種の初期値が none なので、`border: 1px #ccc` と書いても線は出ない
fn border_side(side: &str, values: &[Value]) -> Vec<Declaration> {
    let mut width = Value::Keyword("medium".into());
    let mut style = Value::Keyword("none".into());
    let mut color = Value::Keyword("currentcolor".into());
    for value in values {
        match value {
            Value::Length(..) => width = value.clone(),
            Value::Color(_) => color = value.clone(),
            Value::Keyword(k) if matches!(k.as_str(), "thin" | "medium" | "thick") => {
                width = value.clone()
            }
            Value::Keyword(k) if BORDER_STYLES.contains(&k.as_str()) => style = value.clone(),
            Value::Keyword(k) if k == "currentcolor" || k == "transparent" => color = value.clone(),
            Value::Keyword(_) => {}
        }
    }
    vec![
        declaration(format!("border-{side}-width"), width),
        declaration(format!("border-{side}-style"), style),
        declaration(format!("border-{side}-color"), color),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 宣言の一覧を (名前, 値) で取り出すヘルパー
    fn decls(css: &str) -> Vec<(String, Value)> {
        parse(css)
            .rules
            .into_iter()
            .flat_map(|r| r.declarations)
            .map(|d| (d.name, d.value))
            .collect()
    }

    /// 最小のルール `h1 { color: red; }` がセレクタと宣言に分解されること。
    /// 名前付きの色がパース時点で RGB 値に変換されることも確認する
    #[test]
    fn parses_simple_rule() {
        let sheet = parse("h1 { color: red; }");
        assert_eq!(sheet.rules.len(), 1);
        let rule = &sheet.rules[0];
        assert_eq!(rule.selectors[0].subject().tag_name.as_deref(), Some("h1"));
        assert_eq!(rule.declarations[0].name, "color");
        assert_eq!(
            rule.declarations[0].value.to_color(),
            Some(Color {
                r: 0xff,
                g: 0,
                b: 0
            })
        );
    }

    /// 3 種類の単純セレクタ (要素・class・ID) がそれぞれ正しい場所に格納されること
    #[test]
    fn parses_selector_kinds() {
        let sheet = parse("div.card#main { color: black; }");
        let selector = sheet.rules[0].selectors[0].subject();
        assert_eq!(selector.tag_name.as_deref(), Some("div"));
        assert_eq!(selector.id.as_deref(), Some("main"));
        assert_eq!(selector.classes, vec!["card"]);
    }

    /// 詳細度が (ID 数, class 数, 要素数) として数えられること。
    /// タプルの比較順がそのまま CSS の優先順位になる
    #[test]
    fn computes_specificity() {
        let spec = |css: &str| parse(css).rules[0].selectors[0].specificity();
        let id = spec("#main { color: red; }");
        let class = spec(".card { color: red; }");
        let tag = spec("p { color: red; }");
        assert_eq!(id, (1, 0, 0));
        assert_eq!(class, (0, 1, 0));
        assert_eq!(tag, (0, 0, 1));
        assert!(id > class && class > tag, "ID > class > 要素 の順に強い");
    }

    /// 結合子でつないだセレクタの詳細度は、各部分の合計になること
    #[test]
    fn sums_specificity_across_combinators() {
        let sheet = parse("#nav ul > li.item a { color: red; }");
        assert_eq!(sheet.rules[0].selectors[0].specificity(), (1, 1, 3));
    }

    /// カンマ区切りで複数のセレクタを 1 ルールに書けること
    #[test]
    fn parses_selector_list() {
        let sheet = parse("h1, h2, .title { color: navy; }");
        assert_eq!(sheet.rules[0].selectors.len(), 3);
    }

    /// 空白は「子孫」、`>` は「子」の結合子として読まれること。
    /// 以前は `.card p` が `.card, p` (2 つの別々のセレクタ) と誤解釈されていた
    #[test]
    fn parses_combinators() {
        let sheet = parse(".card p { color: red; } ul > li { color: red; }");
        let descendant = &sheet.rules[0].selectors;
        assert_eq!(descendant.len(), 1, ".card p は 1 つのセレクタ");
        assert_eq!(descendant[0].parts.len(), 2);
        assert_eq!(descendant[0].combinators, vec![Combinator::Descendant]);
        assert_eq!(
            sheet.rules[1].selectors[0].combinators,
            vec![Combinator::Child]
        );
    }

    /// 未対応の擬似クラス・擬似要素・属性セレクタを含むセレクタは、そのセレクタだけ捨てること。
    /// `*::before` を `*` として扱うと、すべての要素に誤って当たってしまう
    #[test]
    fn drops_unsupported_selectors_only() {
        let sheet = parse("*::before, a:hover, input[type=text], p { color: red; }");
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.rules[0].selectors.len(), 1);
        assert_eq!(
            sheet.rules[0].selectors[0].subject().tag_name.as_deref(),
            Some("p")
        );
        assert!(parse(":root { color: red; }").rules.is_empty());
    }

    /// `@media` などの at ルールは、ブロックごと読み飛ばされること。
    /// 中のルールが外に漏れたり、後続のルールが壊れたりしてはいけない
    #[test]
    fn skips_at_rules() {
        let sheet = parse(
            "@import url(x.css); @media (max-width: 10px) { p { color: red; } } h1 { color: blue; }",
        );
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(
            sheet.rules[0].selectors[0].subject().tag_name.as_deref(),
            Some("h1")
        );
    }

    /// 16 進カラーが 3/4/6/8 桁で読めること。3 桁は各桁を 2 回繰り返した色になり、
    /// 完全に透明な色は `transparent` になる
    #[test]
    fn parses_hex_colors() {
        let d = decls("a { color: #f00; } b { color: #00ff80; } c { color: #0000; }");
        assert_eq!(
            d[0].1.to_color(),
            Some(Color {
                r: 0xff,
                g: 0,
                b: 0
            })
        );
        assert_eq!(
            d[1].1.to_color(),
            Some(Color {
                r: 0,
                g: 0xff,
                b: 0x80
            })
        );
        assert_eq!(d[2].1.as_keyword(), Some("transparent"));
    }

    /// `rgb()` / `rgba()` の関数記法で色が書けること (括弧の中の空白やカンマで分割しない)
    #[test]
    fn parses_rgb_function() {
        let d = decls("a { color: rgb(255, 128, 0); background-color: rgba(0, 0, 0, 0); }");
        assert_eq!(
            d[0].1.to_color(),
            Some(Color {
                r: 255,
                g: 128,
                b: 0
            })
        );
        assert_eq!(d[1].1.as_keyword(), Some("transparent"));
    }

    /// 単位ごとに区別して保持されること。以前は単位を捨てて `0.72rem` を 0.72px にしていた
    #[test]
    fn keeps_length_units() {
        let d = decls("p { font-size: 0.72rem; width: 50%; margin-top: 1.5em; line-height: 1.85; top: 12pt; }");
        assert_eq!(d[0].1, Value::Length(0.72, Unit::Rem));
        assert_eq!(d[1].1, Value::Length(50.0, Unit::Percent));
        assert_eq!(d[2].1, Value::Length(1.5, Unit::Em));
        assert_eq!(d[3].1, Value::Length(1.85, Unit::None));
        assert_eq!(d[4].1, Value::px(16.0), "pt は px に換算できる");
    }

    /// 色でも長さでもない値はキーワードとして、小文字で保持されること
    #[test]
    fn parses_keyword_values() {
        let d = decls("p { display: NONE; }");
        assert_eq!(d[0].1.as_keyword(), Some("none"));
    }

    /// margin / padding の 1〜4 値指定が、上・右・下・左に展開されること
    #[test]
    fn expands_box_shorthands() {
        let d = decls("a { margin: 0 auto; padding: 1px 2px 3px; }");
        let get = |name: &str| {
            d.iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
                .unwrap()
        };
        assert_eq!(get("margin-top"), Value::px(0.0));
        assert_eq!(get("margin-right"), Value::Keyword("auto".into()));
        assert_eq!(get("margin-left"), Value::Keyword("auto".into()));
        assert_eq!(get("padding-top"), Value::px(1.0));
        assert_eq!(get("padding-left"), Value::px(2.0));
        assert_eq!(get("padding-bottom"), Value::px(3.0));
    }

    /// `border` の成分は順不同で、型によって幅・線種・色に振り分けられること。
    /// 省略した成分は初期値に戻る
    #[test]
    fn expands_border_shorthand() {
        let d = decls("a { border: #ccc solid 2px; } b { border-top: 1px; }");
        let get = |name: &str| {
            d.iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
                .unwrap()
        };
        assert_eq!(get("border-left-width"), Value::px(2.0));
        assert_eq!(get("border-left-style"), Value::Keyword("solid".into()));
        assert_eq!(
            get("border-left-color").to_color(),
            Some(Color {
                r: 0xcc,
                g: 0xcc,
                b: 0xcc
            })
        );
        // b は線種を省略したので none (= 線は出ない)
        let b_style = d
            .iter()
            .rev()
            .find(|(n, _)| n == "border-top-style")
            .unwrap();
        assert_eq!(b_style.1, Value::Keyword("none".into()));
    }

    /// `!important` は外して通常の宣言として読むこと
    #[test]
    fn strips_important() {
        let d = decls("a { color: red !important; }");
        assert_eq!(
            d[0].1.to_color(),
            Some(Color {
                r: 0xff,
                g: 0,
                b: 0
            })
        );
    }

    /// 壊れた宣言があっても、そのルール内の後続の宣言は生き残ること
    /// (CSS の「読めない部分だけ無視する」というエラー処理)
    #[test]
    fn skips_malformed_declaration() {
        let d = decls("p { color; font-size: 20px; }");
        let names: Vec<&str> = d.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["font-size"]);
    }

    /// コメントがセレクタの前・宣言の間・値の中のどこにあっても無視されること。
    /// 中に `{` `}` を含むコメントでルールの区切りを見失わないことも確認する
    #[test]
    fn ignores_comments_everywhere() {
        let sheet = parse(
            "/* ヘッダー { 見出し } */ h1 /* x */ { color: red; /* c */ font-size: 10px /* d */; }",
        );
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(
            sheet.rules[0].selectors[0].subject().tag_name.as_deref(),
            Some("h1")
        );
        let names: Vec<_> = sheet.rules[0]
            .declarations
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert_eq!(names, vec!["color", "font-size"]);
        assert_eq!(sheet.rules[0].declarations[1].value.to_px(), Some(10.0));
    }

    /// 文字列の中の `/*` はコメントとして扱わないこと
    #[test]
    fn keeps_comment_marker_inside_strings() {
        assert_eq!(
            strip_comments(r#"a { content: "/* x */"; }"#),
            r#"a { content: "/* x */"; }"#
        );
    }

    /// 全称セレクタ `*` が「すべての要素に当たるセレクタ」として残ること。
    /// 何も指定しないセレクタなので、以前は「読めなかった」と誤認して捨てていた
    #[test]
    fn keeps_universal_selector() {
        let sheet = parse("* { color: red; }");
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.rules[0].selectors[0].specificity(), (0, 0, 0));
    }
}

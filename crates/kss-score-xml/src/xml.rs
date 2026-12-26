//! 外部依存なしの最小 XML パーサ（MusicXML のサブセット取込に必要な範囲）。
//!
//! 宣言・DOCTYPE・コメント・CDATA・実体参照（`&amp;` 等と数値参照）を扱い、
//! 要素の順序と属性を保持する。名前空間接頭辞は名前の一部としてそのまま保持する。

use crate::XmlError;

/// XML ノード。
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// 直下のテキスト（実体参照を復号済み）を連結したもの。
    pub text: String,
}

impl Node {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
    pub fn has_child(&self, name: &str) -> bool {
        self.child(name).is_some()
    }
    /// 前後の空白を除いたテキスト。
    pub fn text_trimmed(&self) -> &str {
        self.text.trim()
    }
    /// 子要素のテキスト（無ければ空）。
    pub fn child_text(&self, name: &str) -> &str {
        self.child(name).map(|c| c.text_trimmed()).unwrap_or("")
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn peek2(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }
    fn starts_with(&self, s: &str) -> bool {
        let n = s.chars().count();
        self.chars.len().saturating_sub(self.pos) >= n
            && self
                .chars
                .iter()
                .skip(self.pos)
                .zip(s.chars())
                .all(|(a, b)| *a == b)
    }
    fn err(&self, msg: &str) -> XmlError {
        XmlError::Parse(format!("{msg} (at character {})", self.pos))
    }
    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.pos += 1;
        }
    }

    /// 宣言・DOCTYPE・コメントなどの雑多部分を読み飛ばす。
    fn skip_misc(&mut self) -> Result<(), XmlError> {
        loop {
            self.skip_ws();
            if self.starts_with("<?") {
                self.skip_until("?>")?;
            } else if self.starts_with("<!--") {
                self.skip_until("-->")?;
            } else if self.starts_with("<!DOCTYPE") || self.starts_with("<!doctype") {
                self.skip_doctype()?;
            } else if self.starts_with("<!") {
                self.skip_until(">")?;
            } else {
                return Ok(());
            }
        }
    }

    fn skip_until(&mut self, terminator: &str) -> Result<(), XmlError> {
        while self.pos < self.chars.len() {
            if self.starts_with(terminator) {
                self.pos += terminator.chars().count();
                return Ok(());
            }
            self.pos += 1;
        }
        Err(self.err(&format!("unterminated construct, expected {terminator:?}")))
    }

    fn skip_doctype(&mut self) -> Result<(), XmlError> {
        // 内部サブセット [ ... ] の中の '>' を終端と誤認しない。
        let mut depth = 0i32;
        while let Some(c) = self.bump() {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                '>' if depth <= 0 => return Ok(()),
                _ => {}
            }
        }
        Err(self.err("unterminated DOCTYPE"))
    }

    fn parse_name(&mut self) -> Result<String, XmlError> {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_alphanumeric() || matches!(c, '_'|'-'|'.'|':'))
        {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.err("expected element/attribute name"));
        }
        Ok(self.chars[start..self.pos].iter().collect())
    }

    fn decode_entities(&self, raw: &str) -> Result<String, XmlError> {
        if !raw.contains('&') {
            return Ok(raw.to_string());
        }
        let mut out = String::with_capacity(raw.len());
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '&' {
                out.push(c);
                continue;
            }
            let mut ent = String::new();
            let mut terminated = false;
            for e in chars.by_ref() {
                if e == ';' {
                    terminated = true;
                    break;
                }
                ent.push(e);
                if ent.len() > 16 {
                    break;
                }
            }
            if !terminated {
                return Err(self.err("unterminated entity reference"));
            }
            match ent.as_str() {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ => {
                    let code = if let Some(hex) =
                        ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X"))
                    {
                        u32::from_str_radix(hex, 16)
                    } else if let Some(dec) = ent.strip_prefix('#') {
                        dec.parse::<u32>()
                    } else {
                        return Err(XmlError::Parse(format!(
                            "unsupported entity reference &{ent};"
                        )));
                    };
                    let code = code.map_err(|_| {
                        XmlError::Parse(format!("invalid character reference &{ent};"))
                    })?;
                    out.push(char::from_u32(code).ok_or_else(|| {
                        XmlError::Parse(format!("invalid character reference &{ent};"))
                    })?);
                }
            }
        }
        Ok(out)
    }

    fn parse_cdata(&mut self) -> Result<String, XmlError> {
        // "<![CDATA[" は消費済みとして呼ぶ。
        let start = self.pos;
        while self.pos < self.chars.len() && !self.starts_with("]]>") {
            self.pos += 1;
        }
        if self.pos >= self.chars.len() {
            return Err(self.err("unterminated CDATA section"));
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        self.pos += 3;
        Ok(text)
    }

    fn parse_element(&mut self) -> Result<Node, XmlError> {
        if self.bump() != Some('<') {
            return Err(self.err("expected '<'"));
        }
        let name = self.parse_name()?;
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('>') => {
                    self.bump();
                    break;
                }
                Some('/') if self.peek2() == Some('>') => {
                    self.bump();
                    self.bump();
                    self_closing = true;
                    break;
                }
                Some(_) => {
                    let aname = self.parse_name()?;
                    self.skip_ws();
                    if self.bump() != Some('=') {
                        return Err(self.err("expected '=' after attribute name"));
                    }
                    self.skip_ws();
                    let quote = self
                        .bump()
                        .ok_or_else(|| self.err("expected quoted attribute value"))?;
                    if quote != '"' && quote != '\'' {
                        return Err(self.err("attribute value must be quoted"));
                    }
                    let start = self.pos;
                    while let Some(c) = self.peek() {
                        if c == quote {
                            break;
                        }
                        self.pos += 1;
                    }
                    let raw: String = self.chars[start..self.pos].iter().collect();
                    if self.bump() != Some(quote) {
                        return Err(self.err("unterminated attribute value"));
                    }
                    attrs.push((aname, self.decode_entities(&raw)?));
                }
                None => return Err(self.err("unterminated start tag")),
            }
        }
        let mut node = Node {
            name: name.clone(),
            attrs,
            children: Vec::new(),
            text: String::new(),
        };
        if self_closing {
            return Ok(node);
        }
        loop {
            if self.pos >= self.chars.len() {
                return Err(self.err(&format!("unterminated element <{name}>")));
            }
            if self.starts_with("</") {
                self.pos += 2;
                let close = self.parse_name()?;
                self.skip_ws();
                if self.bump() != Some('>') {
                    return Err(self.err("expected '>' in end tag"));
                }
                if close != name {
                    return Err(XmlError::Parse(format!(
                        "mismatched end tag </{close}> for <{name}>"
                    )));
                }
                return Ok(node);
            } else if self.starts_with("<!--") {
                self.skip_until("-->")?;
            } else if self.starts_with("<![CDATA[") {
                self.pos += 9;
                let text = self.parse_cdata()?;
                node.text.push_str(&text);
            } else if self.starts_with("<?") {
                self.skip_until("?>")?;
            } else if self.peek() == Some('<') {
                let child = self.parse_element()?;
                node.children.push(child);
            } else {
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c == '<' {
                        break;
                    }
                    self.pos += 1;
                }
                let raw: String = self.chars[start..self.pos].iter().collect();
                node.text.push_str(&self.decode_entities(&raw)?);
            }
        }
    }
}

/// XML 文字列をルートノードへ変換する。
pub fn parse(input: &str) -> Result<Node, XmlError> {
    let mut p = Parser {
        chars: input.chars().collect(),
        pos: 0,
    };
    p.skip_misc()?;
    let root = p.parse_element()?;
    p.skip_misc()?;
    if p.pos < p.chars.len() {
        return Err(p.err("trailing content after root element"));
    }
    Ok(root)
}

/// テキストをエスケープする。
pub fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// 属性値をエスケープする。
pub fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

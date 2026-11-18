//! Leitor simples e tolerante de HTML/XHTML (páginas das publicações em EPUB).

pub enum Token {
    Open { name: String, attrs: Vec<(String, String)>, self_closing: bool },
    Close(String),
    Text(String),
}

pub fn attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(end) = rest[..rest.len().min(12)].find(';') {
            let ent = &rest[1..end];
            let ch = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "hellip" => Some('…'),
                "lsquo" => Some('‘'),
                "rsquo" => Some('’'),
                "ldquo" => Some('“'),
                "rdquo" => Some('”'),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                }
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(c) = ch {
                out.push(c);
                rest = &rest[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &rest[1..];
    }
    out.push_str(rest);
    out
}

/// Tira as marcas de HTML e decodifica entidades (para títulos vindos da internet).
pub fn plain(s: &str) -> String {
    let mut out = String::new();
    for t in tokenize(s) {
        if let Token::Text(t) = t {
            out.push_str(&t);
        }
    }
    out.replace('\u{a0}', " ").trim().to_string()
}

pub fn tokenize(src: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    let n = b.len();
    while i < n {
        if b[i] == b'<' {
            // comentários, declarações e CDATA
            if src[i..].starts_with("<!--") {
                i = src[i..].find("-->").map(|e| i + e + 3).unwrap_or(n);
                continue;
            }
            if src[i..].starts_with("<!") || src[i..].starts_with("<?") {
                i = src[i..].find('>').map(|e| i + e + 1).unwrap_or(n);
                continue;
            }
            let end = match find_tag_end(b, i + 1) {
                Some(e) => e,
                None => break,
            };
            let inner = &src[i + 1..end];
            i = end + 1;
            if let Some(name) = inner.strip_prefix('/') {
                out.push(Token::Close(local(name.trim()).to_ascii_lowercase()));
                continue;
            }
            let self_closing = inner.ends_with('/');
            let inner = inner.trim_end_matches('/');
            let (name, rest) = match inner.find(|c: char| c.is_whitespace()) {
                Some(p) => (&inner[..p], &inner[p..]),
                None => (inner, ""),
            };
            let name = local(name).to_ascii_lowercase();
            let attrs = parse_attrs(rest);
            out.push(Token::Open { name, attrs, self_closing });
        } else {
            let start = i;
            while i < n && b[i] != b'<' {
                i += 1;
            }
            let t = &src[start..i];
            if !t.is_empty() {
                out.push(Token::Text(decode_entities(t)));
            }
        }
    }
    out
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn find_tag_end(b: &[u8], mut i: usize) -> Option<usize> {
    let mut quote: u8 = 0;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < c.len() {
        while i < c.len() && c[i].is_whitespace() {
            i += 1;
        }
        let ks = i;
        while i < c.len() && !c[i].is_whitespace() && c[i] != '=' {
            i += 1;
        }
        if ks == i {
            i += 1;
            continue;
        }
        let key: String = c[ks..i].iter().collect();
        let key = local(&key).to_ascii_lowercase();
        while i < c.len() && c[i].is_whitespace() {
            i += 1;
        }
        let mut val = String::new();
        if i < c.len() && c[i] == '=' {
            i += 1;
            while i < c.len() && c[i].is_whitespace() {
                i += 1;
            }
            if i < c.len() && (c[i] == '"' || c[i] == '\'') {
                let q = c[i];
                i += 1;
                let vs = i;
                while i < c.len() && c[i] != q {
                    i += 1;
                }
                val = c[vs..i].iter().collect();
                i += 1;
            } else {
                let vs = i;
                while i < c.len() && !c[i].is_whitespace() {
                    i += 1;
                }
                val = c[vs..i].iter().collect();
            }
        }
        out.push((key, decode_entities(&val)));
    }
    out
}

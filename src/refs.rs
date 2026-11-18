//! Referências dentro dos textos: versículos, notas de rodapé, citações de outras publicações e vídeos.
//!
//! Formatos vistos nos arquivos abertos do servidor:
//! - EPUB: `#citationN` / `#footnoteN` (nota no mesmo arquivo), `X-extracted.xhtml#pcitationN`
//!   (trecho de outra publicação), `#linkN` (âncora no mesmo texto);
//! - RTF e EPUB: `https://www.jw.org/finder?...&bible=LLCCCVVV[-LLCCCVVV]`, `docid=N[&par=P]`,
//!   `lank=pub-<símbolo>_<faixa>_VIDEO`.

use crate::doc::{Block, Kind, Span};
use crate::epub::Epub;

#[derive(Clone, Debug, PartialEq)]
pub enum Ref {
    /// nota no próprio texto (id do alvo)
    Note(String),
    /// trecho citado em outro arquivo do mesmo EPUB
    Extracted { file: String, id: String },
    /// âncora no mesmo texto
    Anchor(String),
    /// versículos: (livro, capítulo, versículo) de início e fim; capítulo/versículo 0 = inteiro
    Bible { book: i64, ch1: i64, v1: i64, ch2: i64, v2: i64 },
    /// documento de outra publicação (número MEPS) e parágrafos (de, até)
    Doc { docid: i64, par: Option<(u32, u32)> },
    /// vídeo/áudio pela chave do original (lank): pub-SÍMBOLO_[EDIÇÃO_]FAIXA_VIDEO ou docid-N_FAIXA_VIDEO
    Video { pub_sym: Option<String>, docid: Option<i64>, issue: Option<i64>, track: Option<i64> },
    /// livro da Bíblia (pub + book)
    BibleBook { book: i64 },
    /// tela de reuniões ou texto diário numa data (alias=meetings|daily-text, date=AAAA-MM-DD)
    Meetings(chrono::NaiveDate),
    DailyText(chrono::NaiveDate),
    /// publicação (pub [+ issue])
    Publication { pub_sym: String, issue: Option<i64> },
    Web(String),
}

fn query_param<'a>(url: &'a str, key: &str) -> Option<&'a str> {
    let q = url.split('?').nth(1)?;
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        if k.eq_ignore_ascii_case(key) { Some(v) } else { None }
    })
}

/// Versículo LLCCCVVV como no original (`Lmb/k;->m`): com 7 dígitos ganha um 0 na frente; precisa de 8;
/// capítulo ou versículo 0/999 = "nenhum" (capítulo/livro inteiro), aqui representado por 0.
fn bible_id(s: &str) -> Option<(i64, i64, i64)> {
    let mut s = s.trim().to_string();
    if s.len() == 7 && !s.starts_with('0') {
        s = format!("0{s}");
    }
    if s.len() != 8 || !s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let book: i64 = s[0..2].parse().ok()?;
    let mut ch: i64 = s[2..5].parse().ok()?;
    let mut v: i64 = s[5..].parse().ok()?;
    if ch == 999 {
        ch = 0;
    }
    if v == 999 {
        v = 0;
    }
    Some((book, ch, v))
}

/// Chave de mídia (lank) → partes para GETPUBMEDIALINKS.
fn parse_lank(l: &str) -> Option<Ref> {
    let l = l.trim_end_matches("_VIDEO").trim_end_matches("_AUDIO");
    if let Some(rest) = l.strip_prefix("docid-") {
        let mut it = rest.split('_');
        let docid = it.next()?.parse().ok()?;
        let track = it.next().and_then(|t| t.parse().ok());
        return Some(Ref::Video { pub_sym: None, docid: Some(docid), issue: None, track });
    }
    let rest = l.strip_prefix("pub-")?;
    let parts: Vec<&str> = rest.split('_').collect();
    let sym = parts.first()?.to_string();
    let (issue, track) = match parts.len() {
        1 => (None, None),
        2 => (None, parts[1].parse().ok()),
        _ => (parts[1].parse().ok(), parts[2].parse().ok()),
    };
    Some(Ref::Video { pub_sym: Some(sym), docid: None, issue, track })
}

pub fn parse(href: &str) -> Ref {
    let h = crate::html::decode_entities(href);
    if let Some(id) = h.strip_prefix('#') {
        // notas do EPUB e as notas tiradas do texto RTF (`inserts.rs`: rtf-nota-, rtf-ref-, rtf-texto-)
        if id.starts_with("citation") || id.starts_with("footnote") || id.starts_with("pcitation") || id.starts_with("rtf-") {
            return Ref::Note(id.to_string());
        }
        return Ref::Anchor(id.to_string());
    }
    if h.starts_with("http") {
        // mesma ordem do original (`Lmb/k;->g`): lank, docid, pub+book, bible, alias+date, pub[+issue]
        if let Some(r) = query_param(&h, "lank").and_then(parse_lank) {
            return r;
        }
        if let Some(d) = query_param(&h, "docid").and_then(|d| d.parse::<i64>().ok()) {
            let par = query_param(&h, "par").and_then(|p| {
                let mut it = p.split('-');
                let a: u32 = it.next()?.parse().ok()?;
                let b: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(a);
                Some((a, b))
            });
            return Ref::Doc { docid: d, par };
        }
        if let Some(book) = query_param(&h, "book").and_then(|b| b.parse::<i64>().ok()) {
            return Ref::BibleBook { book };
        }
        if let Some(b) = query_param(&h, "bible") {
            let mut parts = b.split('-');
            if let Some((book, ch1, v1)) = parts.next().and_then(bible_id) {
                let (_, ch2, v2) = parts.next().and_then(bible_id).unwrap_or((book, ch1, v1));
                if book > 0 {
                    return Ref::Bible { book, ch1, v1, ch2, v2 };
                }
            }
        }
        if let (Some(alias), Some(date)) = (query_param(&h, "alias"), query_param(&h, "date")) {
            let d = date.replace('-', "");
            if let Ok(day) = chrono::NaiveDate::parse_from_str(&d, "%Y%m%d") {
                match alias {
                    "meetings" => return Ref::Meetings(day),
                    "daily-text" => return Ref::DailyText(day),
                    _ => {}
                }
            }
        }
        if let Some(p) = query_param(&h, "pub") {
            if !h.contains("bible=") {
                let issue = query_param(&h, "issue").and_then(|i| i.parse::<i64>().ok());
                return Ref::Publication { pub_sym: p.to_string(), issue };
            }
        }
        return Ref::Web(h);
    }
    // outro arquivo do EPUB: "arquivo.xhtml#id"
    if let Some((file, id)) = h.split_once('#') {
        if file.ends_with(".xhtml") || file.ends_with(".html") {
            return Ref::Extracted { file: file.to_string(), id: id.to_string() };
        }
    }
    Ref::Web(h)
}

/// Endereço público equivalente (para abrir no navegador quando não há como mostrar aqui).
pub fn web_url(r: &Ref, lang: &str) -> Option<String> {
    match r {
        Ref::Bible { book, ch1, v1, ch2, v2 } => Some(format!(
            "https://www.jw.org/finder?wtlocale={lang}&bible={:02}{:03}{:03}-{:02}{:03}{:03}&pub=nwtsty",
            book, ch1, v1, book, ch2, v2
        )),
        Ref::Doc { docid, par } => Some(match par {
            Some((a, b)) => format!("https://www.jw.org/finder?wtlocale={lang}&docid={docid}&par={a}-{b}"),
            None => format!("https://www.jw.org/finder?wtlocale={lang}&docid={docid}"),
        }),
        Ref::Video { pub_sym: Some(p), track, .. } => Some(format!("https://www.jw.org/finder?wtlocale={lang}&lank=pub-{p}_{}_VIDEO", track.unwrap_or(0))),
        Ref::Web(u) => Some(u.clone()),
        _ => None,
    }
}

/// Os versículos pedidos, tirados da Bíblia baixada: (título, blocos, livro, capítulo, versículo).
pub fn bible_passage(ep: &Epub, book: i64, ch1: i64, v1: i64, ch2: i64, v2: i64) -> Option<(String, Vec<Block>)> {
    let b = ep.books.get((book - 1) as usize)?;
    // capítulo 0 = livro inteiro; versículo 0 = capítulo inteiro (regra do original)
    let (ch1, ch2) = if ch1 == 0 { (1, b.chapters.len() as i64) } else { (ch1, if ch2 == 0 { b.chapters.len() as i64 } else { ch2 }) };
    let (v1, v2) = (if v1 == 0 { 1 } else { v1 }, if v2 == 0 { 999 } else { v2 });
    let mut blocks: Vec<Block> = Vec::new();
    for ch in ch1..=ch2.max(ch1) {
        let href = b.chapters.get((ch - 1) as usize)?;
        let doc = ep.document(href);
        let from = if ch == ch1 { v1 } else { 1 };
        let to = if ch == ch2 { v2.max(from) } else { 999 };
        if ch2 > ch1 {
            blocks.push(Block {
                kind: Kind::Heading(3),
                spans: vec![Span { text: format!("{} {}", b.name, ch), bold: true, italic: false, sup: false, unit: 0, link: 0 }],
            });
        }
        for blk in &doc.blocks {
            let spans: Vec<Span> = blk
                .spans
                .iter()
                .filter(|s| (s.unit as i64) >= from && (s.unit as i64) <= to)
                .map(|s| Span { link: 0, ..s.clone() })
                .collect();
            if spans.iter().any(|s| !s.text.trim().is_empty()) {
                blocks.push(Block { kind: blk.kind, spans });
            }
        }
    }
    let title = if v1 == 1 && v2 == 999 && ch2 > ch1 {
        format!("{} {}–{}", b.name, ch1, ch2)
    } else if v1 == 1 && v2 == 999 {
        format!("{} {}", b.name, ch1)
    } else if ch2 > ch1 {
        format!("{} {}:{}–{}:{}", b.name, ch1, v1, ch2, v2)
    } else if v2 > v1 {
        format!("{} {}:{}-{}", b.name, ch1, v1, v2)
    } else {
        format!("{} {}:{}", b.name, ch1, v1)
    };
    if blocks.is_empty() { None } else { Some((title, blocks)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tipos_de_referencia() {
        assert_eq!(
            parse("https://www.jw.org/finder?wtlocale=T&prefer=lang&bible=27003019-27003028&pub=nwtsty"),
            Ref::Bible { book: 27, ch1: 3, v1: 19, ch2: 3, v2: 28 }
        );
        assert_eq!(parse("https://www.jw.org/finder?wtlocale=T&docid=2025646&srcid=share"), Ref::Doc { docid: 2025646, par: None });
        assert_eq!(
            parse("https://www.jw.org/finder?srcid=share&wtlocale=T&lank=pub-sjjm_503_VIDEO"),
            Ref::Video { pub_sym: Some("sjjm".into()), docid: None, issue: None, track: Some(503) }
        );
        assert_eq!(parse("https://www.jw.org/finder?lank=pub-jwbai_201906_1_VIDEO"), Ref::Video { pub_sym: Some("jwbai".into()), docid: None, issue: Some(201906), track: Some(1) });
        assert_eq!(parse("https://www.jw.org/finder?lank=docid-1112024020_1_VIDEO"), Ref::Video { pub_sym: None, docid: Some(1112024020), issue: None, track: Some(1) });
        // 7 dígitos ganham 0; 999 = capítulo inteiro (Lmb/k;->m)
        assert_eq!(parse("https://www.jw.org/finder?bible=1003999"), Ref::Bible { book: 1, ch1: 3, v1: 0, ch2: 3, v2: 0 });
        assert_eq!(parse("https://www.jw.org/finder?docid=123&par=4-6"), Ref::Doc { docid: 123, par: Some((4, 6)) });
        assert_eq!(parse("https://www.jw.org/finder?alias=meetings&date=2026-11-09"), Ref::Meetings(chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()));
        // lank vem antes de docid, como no original
        assert!(matches!(parse("https://www.jw.org/finder?docid=5&lank=pub-x_1_VIDEO"), Ref::Video { .. }));
        assert_eq!(parse("#citation1"), Ref::Note("citation1".into()));
        assert_eq!(parse("#rtf-ref-2"), Ref::Note("rtf-ref-2".into()));
        assert_eq!(parse("1102021322-extracted.xhtml#pcitation1"), Ref::Extracted { file: "1102021322-extracted.xhtml".into(), id: "pcitation1".into() });
        assert_eq!(parse("https://www.jw.org/finder?docID=502017181&amp;prefer=content&amp;wtlocale=T"), Ref::Doc { docid: 502017181, par: None });
    }
}

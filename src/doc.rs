//! O texto que o leitor mostra: blocos (títulos, parágrafos) com trechos formatados.
//! Cada trecho pertence a uma "unidade" que pode ser marcada: o versículo na Bíblia,
//! o parágrafo nas publicações. Trechos podem ser referências (links) para versículos,
//! notas, outras publicações ou vídeos.

use crate::html::{self, Token};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Heading(u8),
    Para,
    Small,
    /// foto do .jwpub no lugar original (índice em JwDoc::images)
    Figure(u16),
}

#[derive(Clone, Debug)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub sup: bool,
    pub unit: u32,
    /// 0 = sem link; senão índice+1 em `Document::links`
    pub link: u32,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub kind: Kind,
    pub spans: Vec<Span>,
}

impl Block {
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect::<String>()
    }
    pub fn units(&self) -> Vec<u32> {
        let mut v: Vec<u32> = Vec::new();
        for s in &self.spans {
            if s.unit != 0 && !v.contains(&s.unit) {
                v.push(s.unit);
            }
        }
        v
    }
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub title: String,
    pub blocks: Vec<Block>,
    /// Bíblia: unidade = versículo. Outros: unidade = parágrafo.
    pub verses: bool,
    pub doc_id: Option<i64>,
    /// destinos dos links (href ou endereço)
    pub links: Vec<String>,
    /// notas, citações de versículos e trechos citados, pelo id do alvo (ex.: "citation1", "footnote13")
    pub notes: HashMap<String, Vec<Block>>,
    /// âncoras internas (id → unidade), para links "#..." dentro do mesmo texto
    pub anchors: HashMap<String, u32>,
}

impl Document {
    pub fn unit_text(&self, unit: u32) -> String {
        let mut s = String::new();
        for b in &self.blocks {
            for sp in &b.spans {
                if sp.unit == unit {
                    s.push_str(&sp.text);
                }
            }
        }
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }
    pub fn word_count(&self, unit: u32) -> i64 {
        self.unit_text(unit).split_whitespace().count() as i64
    }
    pub fn link(&self, id: u32) -> Option<&str> {
        if id == 0 { None } else { self.links.get(id as usize - 1).map(|s| s.as_str()) }
    }
}

#[derive(Default, Clone, Copy)]
struct Style {
    bold: u32,
    italic: u32,
    sup: u32,
}

struct Builder {
    doc: Document,
    cur: Option<Block>,
    style: Style,
    unit: u32,
    link: u32,
    next_pid: u32,
    skip_depth: u32,
}

impl Builder {
    fn start(&mut self, kind: Kind, pid: Option<u32>) {
        self.flush();
        if !self.doc.verses {
            self.unit = pid.unwrap_or_else(|| {
                self.next_pid += 1;
                10_000 + self.next_pid
            });
        }
        self.cur = Some(Block { kind, spans: Vec::new() });
    }
    fn flush(&mut self) {
        if let Some(b) = self.cur.take() {
            if !b.text().trim().is_empty() {
                self.doc.blocks.push(b);
            }
        }
    }
    fn text(&mut self, t: &str) {
        if self.skip_depth > 0 {
            return;
        }
        let t = t.replace(['\n', '\r', '\t'], " ");
        if t.trim().is_empty() && self.cur.as_ref().map(|b| b.spans.is_empty()).unwrap_or(true) {
            return;
        }
        if self.cur.is_none() {
            self.start(Kind::Para, None);
        }
        let st = self.style;
        let unit = self.unit;
        let link = self.link;
        let b = self.cur.as_mut().unwrap();
        if let Some(last) = b.spans.last_mut() {
            if last.unit == unit
                && last.link == link
                && last.bold == (st.bold > 0)
                && last.italic == (st.italic > 0)
                && last.sup == (st.sup > 0)
            {
                last.text.push_str(&t);
                return;
            }
        }
        b.spans.push(Span { text: t, bold: st.bold > 0, italic: st.italic > 0, sup: st.sup > 0, unit, link });
    }
}

fn is_block(name: &str) -> Option<Kind> {
    match name {
        "h1" => Some(Kind::Heading(1)),
        "h2" => Some(Kind::Heading(2)),
        "h3" | "h4" | "h5" | "h6" => Some(Kind::Heading(3)),
        "p" | "li" | "dt" | "dd" | "blockquote" | "tr" => Some(Kind::Para),
        "figcaption" | "footer" => Some(Kind::Small),
        _ => None,
    }
}

/// Elementos que guardam notas/citações (não aparecem no texto corrido; abrem na lateral).
fn is_note_container(name: &str, class: &str, ty: &str) -> bool {
    name == "aside" || ty == "footnote" || class.contains("extScrpCite") || class.contains("extPubRef")
}

/// Converte uma página XHTML de EPUB em documento.
pub fn from_xhtml(src: &str, verses: bool) -> Document {
    let mut b = Builder {
        doc: Document { verses, ..Default::default() },
        cur: None,
        style: Style::default(),
        unit: 0,
        link: 0,
        next_pid: 0,
        skip_depth: 0,
    };
    let mut in_title = false;
    let mut in_body = false;
    let mut small_depth = 0u32;
    // pilha de elementos abertos: (nome, abriu link?, abriu nota?)
    let mut stack: Vec<(String, bool, bool)> = Vec::new();
    // nota sendo lida: (profundidade na pilha, início em doc.blocks, id)
    let mut note: Option<(usize, usize, Option<String>)> = None;
    for tok in html::tokenize(src) {
        match tok {
            Token::Open { name, attrs, self_closing } => {
                if name == "title" {
                    in_title = true;
                    continue;
                }
                if name == "body" {
                    in_body = true;
                    continue;
                }
                if !in_body {
                    continue;
                }
                let class = html::attr(&attrs, "class").unwrap_or("");
                let ty = html::attr(&attrs, "type").unwrap_or("");
                // navegação interna do EPUB, scripts e estilos ficam de fora
                if name == "script" || name == "style" || class.contains("w_navigation") {
                    if !self_closing {
                        b.skip_depth += 1;
                        stack.push((name, false, false));
                    }
                    continue;
                }
                if b.skip_depth > 0 {
                    if !self_closing {
                        b.skip_depth += 1;
                        stack.push((name, false, false));
                    }
                    continue;
                }
                if let Some(id) = html::attr(&attrs, "id") {
                    if let Some(n) = note.as_mut() {
                        if n.2.is_none() {
                            n.2 = Some(id.to_string());
                        }
                    } else {
                        if verses {
                            if let Some(v) = id.split("_verse").nth(1) {
                                if let Ok(v) = v.parse::<u32>() {
                                    b.unit = v;
                                }
                            }
                        }
                        if b.unit != 0 {
                            b.doc.anchors.insert(id.to_string(), b.unit);
                        }
                    }
                }
                let mut opened_note = false;
                if note.is_none() && !self_closing && is_note_container(&name, class, ty) {
                    b.flush();
                    note = Some((stack.len(), b.doc.blocks.len(), None));
                    opened_note = true;
                }
                if name == "br" {
                    b.text(" ");
                    continue;
                }
                if name == "img" {
                    if let Some(alt) = html::attr(&attrs, "alt") {
                        if !alt.trim().is_empty() {
                            b.start(Kind::Small, None);
                            b.text(&format!("[Imagem] {}", alt.trim()));
                            b.flush();
                        }
                    }
                    continue;
                }
                let mut opened_link = false;
                if name == "a" && !self_closing {
                    if let Some(h) = html::attr(&attrs, "href") {
                        // links de volta (dentro das notas) e para o próprio rodapé não viram referência
                        if !h.is_empty() && !h.contains("source") {
                            b.doc.links.push(h.to_string());
                            b.link = b.doc.links.len() as u32;
                            opened_link = true;
                        }
                    }
                }
                if let Some(kind) = is_block(&name) {
                    let kind = if (small_depth > 0 || note.is_some()) && kind == Kind::Para { Kind::Small } else { kind };
                    if kind == Kind::Small && !self_closing {
                        small_depth += 1;
                    }
                    let pid = html::attr(&attrs, "data-pid").and_then(|p| p.parse::<u32>().ok());
                    if !self_closing {
                        b.start(kind, if note.is_some() { None } else { pid });
                        stack.push((name, opened_link, opened_note));
                    }
                    continue;
                }
                if self_closing {
                    continue;
                }
                match name.as_str() {
                    "strong" | "b" => b.style.bold += 1,
                    "em" | "i" => b.style.italic += 1,
                    "sup" => b.style.sup += 1,
                    "td" | "th" => b.text(" "),
                    _ => {}
                }
                stack.push((name, opened_link, opened_note));
            }
            Token::Close(name) => {
                if name == "title" {
                    in_title = false;
                    continue;
                }
                // fechar o elemento correspondente na pilha
                let Some(pos) = stack.iter().rposition(|(n, _, _)| *n == name) else { continue };
                let closed: Vec<(String, bool, bool)> = stack.drain(pos..).collect();
                if b.skip_depth > 0 {
                    b.skip_depth = b.skip_depth.saturating_sub(closed.len() as u32);
                    continue;
                }
                for (n, opened_link, opened_note) in closed.into_iter().rev() {
                    if opened_link {
                        b.link = 0;
                    }
                    if let Some(kind) = is_block(&n) {
                        if (kind == Kind::Small || note.is_some()) && small_depth > 0 {
                            small_depth -= 1;
                        }
                        b.flush();
                    }
                    match n.as_str() {
                        "strong" | "b" => b.style.bold = b.style.bold.saturating_sub(1),
                        "em" | "i" => b.style.italic = b.style.italic.saturating_sub(1),
                        "sup" => b.style.sup = b.style.sup.saturating_sub(1),
                        "div" | "section" | "table" => b.flush(),
                        _ => {}
                    }
                    if opened_note {
                        b.flush();
                        if let Some((_, start, id)) = note.take() {
                            let blocks: Vec<Block> = b.doc.blocks.drain(start..).collect();
                            if let Some(id) = id {
                                b.doc.notes.insert(id, blocks);
                            }
                        }
                    }
                }
            }
            Token::Text(t) => {
                if in_title {
                    b.doc.title.push_str(t.trim());
                } else if in_body {
                    b.text(&t);
                }
            }
        }
    }
    b.flush();
    for blk in &mut b.doc.blocks {
        if let Some(f) = blk.spans.first_mut() {
            let t = f.text.trim_start().to_string();
            f.text = t;
        }
    }
    b.doc
}

/// Um trecho de RTF: (texto, negrito, itálico, link 0 = nenhum / índice+1 em `links`).
pub type Run = (String, bool, bool, u32);

/// Constrói um documento a partir de parágrafos já separados (RTF).
pub fn from_paragraphs(title: &str, paras: Vec<(Kind, Vec<Run>)>, links: Vec<String>) -> Document {
    let mut doc = Document { title: title.to_string(), links, ..Default::default() };
    for (i, (kind, runs)) in paras.into_iter().enumerate() {
        let unit = i as u32 + 1;
        let spans: Vec<Span> = runs
            .into_iter()
            .map(|(text, bold, italic, link)| Span { text, bold, italic, sup: false, unit, link })
            .collect();
        let blk = Block { kind, spans };
        if !blk.text().trim().is_empty() {
            doc.blocks.push(blk);
        }
    }
    doc
}

#[cfg(test)]
mod tests {
    #[test]
    fn citacoes_viram_links_e_notas() {
        let src = r##"<html><body><p data-pid="5">Leia (<a epub:type="noteref" href="#citation1">João 3:16</a>) hoje.</p>
        <aside epub:type="footnote"><div class="extScrpCite" id="citation1"><p><a href="#citationsource1">^ <strong>João 3:16</strong></a> Porque Deus amou</p></div></aside></body></html>"##;
        let d = super::from_xhtml(src, false);
        assert_eq!(d.blocks.len(), 1);
        let link = d.blocks[0].spans.iter().find(|s| s.link != 0).unwrap();
        assert_eq!(link.text, "João 3:16");
        assert_eq!(d.link(link.link), Some("#citation1"));
        assert!(d.notes["citation1"][0].text().contains("Porque Deus amou"));
    }
}

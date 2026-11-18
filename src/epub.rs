//! Abre publicações EPUB baixadas: índice, páginas e (para a Bíblia) livros e capítulos.

use crate::doc::{self, Document};
use crate::html::{self, Token};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct TocEntry {
    pub title: String,
    pub href: String,
    pub depth: usize,
}

#[derive(Clone, Debug)]
pub struct BibleBook {
    pub number: i64,
    pub short: String,
    pub name: String,
    pub chapters: Vec<String>,
}

pub struct Epub {
    pub path: PathBuf,
    pub title: String,
    pub spine: Vec<String>,
    pub toc: Vec<TocEntry>,
    pub books: Vec<BibleBook>,
}

fn join(base: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or("");
    let mut parts: Vec<&str> = if base.is_empty() { Vec::new() } else { base.split('/').collect() };
    for p in href.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            x => parts.push(x),
        }
    }
    parts.join("/")
}

fn dir_of(p: &str) -> String {
    match p.rfind('/') {
        Some(i) => p[..i].to_string(),
        None => String::new(),
    }
}

/// Os links (texto, destino) de uma página, na ordem.
fn links(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut cur: Option<(String, String)> = None;
    for t in html::tokenize(src) {
        match t {
            Token::Open { name, attrs, .. } if name == "a" => {
                cur = Some((String::new(), html::attr(&attrs, "href").unwrap_or("").to_string()));
            }
            Token::Text(s) => {
                if let Some(c) = cur.as_mut() {
                    c.0.push_str(&s);
                }
            }
            Token::Close(name) if name == "a" => {
                if let Some((t, h)) = cur.take() {
                    out.push((t.replace('\u{a0}', " ").trim().to_string(), h));
                }
            }
            _ => {}
        }
    }
    out
}

impl Epub {
    pub fn read(&self, name: &str) -> Option<String> {
        let f = std::fs::File::open(&self.path).ok()?;
        let mut z = zip::ZipArchive::new(f).ok()?;
        let mut e = z.by_name(name).ok()?;
        let mut s = String::new();
        e.read_to_string(&mut s).ok()?;
        Some(s)
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let mut ep = Epub { path: path.to_path_buf(), title: String::new(), spine: Vec::new(), toc: Vec::new(), books: Vec::new() };
        let container = ep.read("META-INF/container.xml").ok_or("Arquivo EPUB inválido")?;
        let mut opf_path = String::new();
        for t in html::tokenize(&container) {
            if let Token::Open { name, attrs, .. } = t {
                if name == "rootfile" {
                    opf_path = html::attr(&attrs, "full-path").unwrap_or("").to_string();
                }
            }
        }
        let opf = ep.read(&opf_path).ok_or("EPUB sem índice")?;
        let base = dir_of(&opf_path);
        let mut items: Vec<(String, String, String)> = Vec::new(); // id, href, properties
        let mut spine_ids: Vec<String> = Vec::new();
        let mut ncx_id = String::new();
        let mut in_title = false;
        for t in html::tokenize(&opf) {
            match t {
                Token::Open { name, attrs, .. } => match name.as_str() {
                    "item" => items.push((
                        html::attr(&attrs, "id").unwrap_or("").to_string(),
                        html::attr(&attrs, "href").unwrap_or("").to_string(),
                        html::attr(&attrs, "properties").unwrap_or("").to_string(),
                    )),
                    "itemref" => spine_ids.push(html::attr(&attrs, "idref").unwrap_or("").to_string()),
                    "spine" => ncx_id = html::attr(&attrs, "toc").unwrap_or("").to_string(),
                    "title" => in_title = ep.title.is_empty(),
                    _ => {}
                },
                Token::Text(s) if in_title => ep.title.push_str(&s),
                Token::Close(name) if name == "title" => in_title = false,
                _ => {}
            }
        }
        ep.title = ep.title.trim().to_string();
        for id in &spine_ids {
            if let Some(it) = items.iter().find(|i| &i.0 == id) {
                ep.spine.push(join(&base, &it.1));
            }
        }
        // Bíblia: navegação de livros e capítulos
        let book_nav = join(&base, "biblebooknav.xhtml");
        if let Some(src) = ep.read(&book_nav) {
            let book_links: Vec<(String, String)> =
                links(&src).into_iter().filter(|(t, h)| !t.is_empty() && h.ends_with(".xhtml") && !h.contains("biblebooknav")).collect();
            for (i, (short, href)) in book_links.into_iter().enumerate() {
                let nav = join(&base, &href);
                let mut book = BibleBook { number: i as i64 + 1, short: short.clone(), name: short.clone(), chapters: Vec::new() };
                if !href.contains("biblechapternav") {
                    // livro de um capítulo só (Obadias, Filêmon, 2 e 3 João, Judas): o link vai direto ao texto
                    if let Some(page) = ep.read(&nav) {
                        let t = crate::html::plain(page.split("<title>").nth(1).and_then(|s| s.split("</title>").next()).unwrap_or(""));
                        if !t.is_empty() {
                            book.name = t;
                        }
                    }
                    book.chapters.push(nav);
                    ep.books.push(book);
                    continue;
                }
                if let Some(cs) = ep.read(&nav) {
                    let ls = links(&cs);
                    if let Some(first) = ls.iter().find(|(_, h)| h.contains("biblebooknav")) {
                        if !first.0.is_empty() {
                            book.name = first.0.clone();
                        }
                    }
                    for (_, h) in ls.into_iter().filter(|(t, h)| !h.contains("nav") && t.chars().all(|c| c.is_ascii_digit())) {
                        book.chapters.push(join(&dir_of(&nav), &h));
                    }
                }
                ep.books.push(book);
            }
        }
        // Índice: documento "nav" do EPUB 3, ou toc.ncx, ou a lista de páginas
        if let Some(nav) = items.iter().find(|i| i.2.split_whitespace().any(|p| p == "nav")) {
            let nav_path = join(&base, &nav.1);
            if let Some(src) = ep.read(&nav_path) {
                let mut depth = 0usize;
                let mut in_toc = false;
                let mut nav_depth = 0usize;
                let mut cur: Option<(String, String)> = None;
                for t in html::tokenize(&src) {
                    match t {
                        Token::Open { name, attrs, self_closing } => {
                            if name == "nav" {
                                nav_depth += 1;
                                let ty = html::attr(&attrs, "type").unwrap_or("");
                                in_toc = ty == "toc" || (ep.toc.is_empty() && ty.is_empty());
                            } else if name == "ol" && !self_closing {
                                depth += 1;
                            } else if name == "a" && in_toc {
                                cur = Some((String::new(), html::attr(&attrs, "href").unwrap_or("").to_string()));
                            }
                        }
                        Token::Close(name) => {
                            if name == "nav" {
                                nav_depth = nav_depth.saturating_sub(1);
                                in_toc = false;
                            } else if name == "ol" {
                                depth = depth.saturating_sub(1);
                            } else if name == "a" {
                                if let Some((t, h)) = cur.take() {
                                    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
                                    if !t.is_empty() && !h.is_empty() {
                                        ep.toc.push(TocEntry { title: t, href: join(&dir_of(&nav_path), &h), depth: depth.max(1) - 1 });
                                    }
                                }
                            }
                        }
                        Token::Text(s) => {
                            if let Some(c) = cur.as_mut() {
                                c.0.push_str(&s);
                            }
                        }
                    }
                }
            }
        }
        if ep.toc.is_empty() {
            if let Some(ncx) = items.iter().find(|i| i.0 == ncx_id || i.1.ends_with(".ncx")) {
                let ncx_path = join(&base, &ncx.1);
                if let Some(src) = ep.read(&ncx_path) {
                    let mut depth = 0usize;
                    let mut label = String::new();
                    let mut in_text = false;
                    for t in html::tokenize(&src) {
                        match t {
                            Token::Open { name, attrs, .. } => match name.as_str() {
                                "navpoint" => {
                                    depth += 1;
                                    label.clear();
                                }
                                "text" => in_text = true,
                                "content" => {
                                    let h = html::attr(&attrs, "src").unwrap_or("");
                                    ep.toc.push(TocEntry {
                                        title: label.trim().to_string(),
                                        href: join(&dir_of(&ncx_path), h),
                                        depth: depth.max(1) - 1,
                                    });
                                }
                                _ => {}
                            },
                            Token::Close(name) => match name.as_str() {
                                "navpoint" => depth = depth.saturating_sub(1),
                                "text" => in_text = false,
                                _ => {}
                            },
                            Token::Text(s) if in_text => label.push_str(&s),
                            _ => {}
                        }
                    }
                }
            }
        }
        if ep.toc.is_empty() {
            for (i, s) in ep.spine.iter().enumerate() {
                ep.toc.push(TocEntry { title: format!("Parte {}", i + 1), href: s.clone(), depth: 0 });
            }
        }
        // páginas de navegação da Bíblia não entram no índice comum
        ep.toc.retain(|t| !t.href.contains("biblechapternav") && !t.href.contains("bibleversenav"));
        Ok(ep)
    }

    /// Nota/trecho `id` que fica noutro arquivo do EPUB (`file` relativo à página `base`).
    pub fn note_in(&self, base: &str, file: &str, id: &str) -> Option<Vec<crate::doc::Block>> {
        let path = join(&dir_of(base), file);
        let src = self.read(&path)?;
        let d = doc::from_xhtml(&src, false);
        d.notes.get(id).cloned()
    }

    pub fn is_bible(&self) -> bool {
        !self.books.is_empty()
    }

    pub fn document(&self, href: &str) -> Document {
        let verses = self.is_bible() && self.chapter_of(href).is_some();
        match self.read(href) {
            Some(src) => {
                let mut d = doc::from_xhtml(&src, verses);
                d.doc_id = doc_id_of(&src);
                if d.title.is_empty() {
                    d.title = self.title.clone();
                }
                d
            }
            None => Document { title: "Página não encontrada".into(), ..Default::default() },
        }
    }

    /// (livro, capítulo) de uma página da Bíblia.
    pub fn chapter_of(&self, href: &str) -> Option<(i64, i64)> {
        for b in &self.books {
            if let Some(i) = b.chapters.iter().position(|c| c == href) {
                return Some((b.number, i as i64 + 1));
            }
        }
        None
    }

    pub fn spine_pos(&self, href: &str) -> Option<usize> {
        self.spine.iter().position(|s| s == href)
    }
}

fn doc_id_of(src: &str) -> Option<i64> {
    let i = src.find("docId-")?;
    let digits: String = src[i + 6..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn biblia_de_teste() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/biblioteca-linux/publicacoes/T/nwt.epub");
        let ep = super::Epub::open(&p).unwrap();
        assert_eq!(ep.books.len(), 66);
        assert_eq!(ep.books[30].chapters.len(), 1); // Obadias
        assert_eq!(ep.books[42].chapters.len(), 21); // João
        let d = ep.document(&ep.books[42].chapters[2]);
        assert!(d.verses);
        assert!(d.unit_text(16).contains("amou"));
        println!("{} | {}", ep.books[30].name, d.unit_text(16));
    }
}

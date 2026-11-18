//! Publicações no formato do app do celular (.jwpub).
//!
//! Um .jwpub é um zip com `manifest.json` e `contents` (outro zip) que guarda um banco SQLite
//! e as imagens. O índice (documentos, títulos), as fotos e as legendas ficam abertos e são
//! mostrados aqui. O texto dos artigos (coluna Document.Content) é protegido pelo editor e NÃO é
//! decifrado: o texto de cada artigo vem da versão aberta da mesma publicação (EPUB ou RTF),
//! baixada do mesmo servidor e casada pelo número do documento (EPUB) ou pelo título (RTF).

use crate::doc::{Document, Kind};
use crate::epub::Epub;
use crate::{net, rtf};
use rusqlite::{Connection, OpenFlags};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Categorias de imagem do original (enum `Pa.z`, `LPa/z;-><clinit>`).
pub const IMAGE_CNT: i64 = 8; // foto do texto
pub const IMAGE_SQR: i64 = 9; // miniatura quadrada
pub const IMAGE_SQS: i64 = 10; // miniatura quadrada pequena
pub const IMAGE_CVR: i64 = 15; // capa

#[derive(Clone, Debug)]
pub struct JwImage {
    pub path: PathBuf,
    pub caption: String,
    pub label: String,
    /// parágrafo onde a foto fica (DocumentMultimedia.BeginParagraphOrdinal); None = foto de abertura
    pub ordinal: Option<i64>,
    /// número impresso desse parágrafo (DocumentParagraph.ParagraphNumberLabel), ex.: "15"
    pub para_label: Option<String>,
    /// Multimedia.SizeConstraint: "both" (inteira), "height" (pela altura); vazio = pela largura
    pub size_constraint: String,
    /// Multimedia.SuppressZoom: a imagem não abre ampliada
    pub suppress_zoom: bool,
}

#[derive(Clone, Debug)]
pub struct JwDoc {
    pub meps_doc_id: i64,
    pub class: i64,
    pub title: String,
    pub context: String,
    pub images: Vec<JwImage>,
    /// quantidade de parágrafos do documento (Document.ParagraphCount)
    pub para_count: i64,
    /// miniatura do índice: a primeira SQS; sem ela, a primeira SQR (`LOrg/jw/meps/common/jwpub/A$a;->c`)
    pub thumb: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct JwPub {
    pub file: PathBuf,
    pub dir: PathBuf,
    pub title: String,
    pub symbol: String,
    pub undated_symbol: String,
    /// IssueTagNumber (AAAAMMDD, ex.: 20260900); 0 para livros
    pub issue: i64,
    pub meps: i64,
    pub cover: Option<PathBuf>,
    pub docs: Vec<JwDoc>,
    /// banco SQLite extraído do .jwpub
    pub db: PathBuf,
}

fn read_entry(z: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<Vec<u8>> {
    let mut e = z.by_name(name).ok()?;
    let mut v = Vec::new();
    e.read_to_end(&mut v).ok()?;
    Some(v)
}

impl JwPub {
    /// Documento da semana de uma data (AAAAMMDD), pela tabela DatedText, como o original
    /// (`org.jw.meps.common.jwpub.y`, consulta "SELECT doc.* FROM DatedText dt JOIN DocumentInternalLink dil …
    /// JOIN InternalLink il … JOIN Document doc ON doc.MepsDocumentId = il.MepsDocumentId"): em A Sentinela a data
    /// aponta para o índice e o artigo vem do link interno daquele trecho; na apostila aponta direto para a semana.
    pub fn doc_for_date(&self, ymd: i64) -> Option<usize> {
        let conn = Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        let (dt_doc, begin, end): (i64, Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT DocumentId, BeginParagraphOrdinal, EndParagraphOrdinal FROM DatedText
                 WHERE FirstDateOffset <= ?1 AND LastDateOffset >= ?1 ORDER BY FirstDateOffset DESC LIMIT 1",
                [ymd],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok()?;
        let linked: Option<i64> = match (begin, end) {
            (Some(b), Some(e)) => conn
                .query_row(
                    "SELECT il.MepsDocumentId FROM DocumentInternalLink dil JOIN InternalLink il ON il.InternalLinkId = dil.InternalLinkId
                     WHERE dil.DocumentId = ?1 AND dil.BeginParagraphOrdinal BETWEEN ?2 AND ?3 ORDER BY dil.BeginParagraphOrdinal LIMIT 1",
                    [dt_doc, b, e],
                    |r| r.get(0),
                )
                .ok(),
            _ => None,
        };
        let meps = match linked {
            Some(m) => m,
            None => conn.query_row("SELECT MepsDocumentId FROM Document WHERE DocumentId = ?1", [dt_doc], |r| r.get(0)).ok()?,
        };
        self.docs.iter().position(|d| d.meps_doc_id == meps)
    }

    /// Abre um .jwpub, extraindo-o uma vez para `cache_root/<nome>/`.
    pub fn open(file: &Path, cache_root: &Path) -> Result<Self, String> {
        let f = std::fs::File::open(file).map_err(|e| e.to_string())?;
        let mut z = zip::ZipArchive::new(f).map_err(|_| "Este arquivo não é um .jwpub válido.".to_string())?;
        let manifest = read_entry(&mut z, "manifest.json").ok_or("O .jwpub não tem manifest.json.")?;
        let m: serde_json::Value = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
        let p = &m["publication"];
        let db_name = p["fileName"].as_str().ok_or("manifest.json sem o nome do banco")?.to_string();
        let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "jwpub".into());
        let dir = cache_root.join(crate::store::safe_name(&stem));
        let hash = m["hash"].as_str().unwrap_or("").to_string();
        let stamp = dir.join(".hash");
        let fresh = std::fs::read_to_string(&stamp).map(|h| h == hash).unwrap_or(false) && dir.join(&db_name).exists();
        if !fresh {
            let contents = read_entry(&mut z, "contents").ok_or("O .jwpub não tem o conteúdo.")?;
            let _ = std::fs::create_dir_all(&dir);
            let mut inner = zip::ZipArchive::new(std::io::Cursor::new(contents)).map_err(|e| e.to_string())?;
            for i in 0..inner.len() {
                let mut e = inner.by_index(i).map_err(|e| e.to_string())?;
                let Some(name) = e.enclosed_name() else { continue };
                if e.is_dir() {
                    continue;
                }
                let out = dir.join(name.file_name().unwrap_or_default());
                let mut o = std::fs::File::create(&out).map_err(|e| e.to_string())?;
                std::io::copy(&mut e, &mut o).map_err(|e| e.to_string())?;
            }
            let _ = std::fs::write(&stamp, &hash);
        }
        let conn = Connection::open_with_flags(dir.join(&db_name), OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
        let mut jp = JwPub {
            db: dir.join(&db_name),
            file: file.to_path_buf(),
            dir: dir.clone(),
            title: p["title"].as_str().unwrap_or(&stem).to_string(),
            symbol: p["symbol"].as_str().unwrap_or("").to_string(),
            undated_symbol: p["undatedSymbol"].as_str().unwrap_or("").to_string(),
            issue: p["issueId"].as_i64().unwrap_or(0),
            meps: p["language"].as_i64().unwrap_or(0),
            cover: None,
            docs: Vec::new(),
        };
        // documentos (índice), na ordem da publicação
        let mut st = conn
            .prepare(&format!(
                "SELECT DocumentId, MepsDocumentId, CAST(Class AS INTEGER), IFNULL(Title,''), IFNULL(ContextTitle,''), {} FROM Document ORDER BY DocumentId",
                if has_column(&conn, "Document", "ParagraphCount") { "IFNULL(ParagraphCount,0)" } else { "0" }
            ))
            .map_err(|e| e.to_string())?;
        let rows: Vec<(i64, i64, i64, String, String, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();
        // imagens de cada documento (CategoryType 8 = imagem do texto, 15 = capa; 9 = miniatura quadrada)
        // como no original (Publication.h0 em org/jw/meps/common/jwpub/y): cada foto uma vez por documento,
        // na menor posição (GROUP BY dm.DocumentId, m.MultimediaId ORDER BY min(dm.BeginParagraphOrdinal));
        // o número visível do parágrafo só existe quando a publicação tem a coluna (Publication.Z0)
        let label_sql = if has_column(&conn, "DocumentParagraph", "ParagraphNumberLabel") {
            "(SELECT CAST(dp.ParagraphNumberLabel AS TEXT) FROM DocumentParagraph dp
               WHERE dp.DocumentId = x.doc AND dp.ParagraphIndex = x.ord)"
        } else {
            "NULL"
        };
        // colunas que só existem em publicações mais novas
        let sc_sql = if has_column(&conn, "Multimedia", "SizeConstraint") { "IFNULL(CAST(m.SizeConstraint AS TEXT),'')" } else { "''" };
        let sz_sql = if has_column(&conn, "Multimedia", "SuppressZoom") { "IFNULL(m.SuppressZoom,0)" } else { "0" };
        let mut img = conn
            .prepare(&format!(
                "SELECT x.fp, x.cap, x.lab, x.cat, x.ord, {label_sql}, x.sc, x.sz
                 FROM (SELECT m.FilePath AS fp, IFNULL(m.Caption,'') AS cap, IFNULL(m.Label,'') AS lab, m.CategoryType AS cat,
                              {sc_sql} AS sc, {sz_sql} AS sz,
                              dm.DocumentId AS doc, min(dm.BeginParagraphOrdinal) AS ord, min(dm.DocumentMultimediaId) AS dmid
                       FROM DocumentMultimedia dm
                       JOIN Multimedia m ON m.MultimediaId = dm.MultimediaId
                       WHERE dm.DocumentId = ?1 AND m.FilePath <> '' AND m.MimeType LIKE 'image/%'
                       GROUP BY dm.DocumentId, m.MultimediaId) x
                 ORDER BY IFNULL(x.ord, -1), x.dmid"
            ))
            .map_err(|e| e.to_string())?;
        for (id, meps_doc_id, class, title, context, para_count) in rows {
            let mut images = Vec::new();
            let (mut sqs, mut sqr): (Option<PathBuf>, Option<PathBuf>) = (None, None);
            type Row = (String, String, String, i64, Option<i64>, Option<String>, String, i64);
            let list: Vec<Row> = img
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();
            for (fp, caption, label, cat, ordinal, para_label, size_constraint, suppress) in list {
                let path = dir.join(&fp);
                if !path.exists() {
                    continue;
                }
                if cat == IMAGE_CVR && jp.cover.is_none() {
                    jp.cover = Some(path.clone());
                }
                if cat == IMAGE_SQS {
                    sqs.get_or_insert(path);
                    continue;
                }
                if cat == IMAGE_SQR {
                    sqr.get_or_insert(path);
                    continue;
                }
                let _ = IMAGE_CNT;
                images.push(JwImage { path, caption, label, ordinal, para_label, size_constraint: size_constraint.to_lowercase(), suppress_zoom: suppress != 0 });
            }
            jp.docs.push(JwDoc { meps_doc_id, class, title, context, images, para_count, thumb: sqs.or(sqr) });
        }
        if jp.cover.is_none() {
            if let Some(c) = m["publication"]["images"].as_array().and_then(|a| a.iter().find(|i| i["type"] == "c")) {
                let path = dir.join(c["fileName"].as_str().unwrap_or(""));
                if path.is_file() {
                    jp.cover = Some(path);
                }
            }
        }
        Ok(jp)
    }

    /// Nome e edição usados nos servidores (revista: símbolo sem data + AAAAMM).
    pub fn api_pub(&self) -> (String, Option<i64>) {
        if self.issue > 0 && !self.undated_symbol.is_empty() {
            (self.undated_symbol.clone(), Some(self.issue / 100))
        } else {
            (self.symbol.clone(), None)
        }
    }

    pub fn key_symbol(&self) -> String {
        if self.undated_symbol.is_empty() { self.symbol.clone() } else { self.undated_symbol.clone() }
    }
}

/// Símbolo e primeiro número de uma referência a publicação: "jr 29" e "jr pág. 29" → ("jr", 29);
/// "w17.10 23 parágrafos 9 a 10" e "w17 outubro pág. 23" → ("w17", 23).
fn extract_key(s: &str) -> Option<(String, i64)> {
    let s = s.replace('\u{a0}', " ");
    let mut words = s.split_whitespace();
    let first = words.next()?;
    let sym: String = first.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    if sym.is_empty() || !sym.chars().next()?.is_ascii_lowercase() {
        return None;
    }
    let num = words.find_map(|w| {
        let d: String = w.chars().take_while(|c| c.is_ascii_digit()).collect();
        d.parse::<i64>().ok()
    })?;
    Some((sym, num))
}

/// Títulos dos trechos de outras publicações (notas `#rtf-ref-N` de `inserts.rs`) como o original mostra:
/// local e título da tabela Extract do .jwpub (`Caption` = `<span class="eloc">jr pág. 29</span>
/// <span class="etitle">…</span>`), na ordem de DocumentExtract.SortPosition, casados pelo símbolo e número.
pub fn title_extracts(doc: &mut Document, jp: &JwPub, d: &JwDoc) {
    let Ok(conn) = Connection::open_with_flags(&jp.db, OpenFlags::SQLITE_OPEN_READ_ONLY) else { return };
    type Row = (Option<String>, Option<i64>, Option<i64>, Option<i64>);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT e.Caption, e.RefMepsDocumentId, e.RefBeginParagraphOrdinal, e.RefEndParagraphOrdinal
             FROM DocumentExtract de JOIN Extract e ON e.ExtractId = de.ExtractId
             JOIN Document doc ON doc.DocumentId = de.DocumentId
             WHERE doc.MepsDocumentId = ?1 ORDER BY de.SortPosition",
        )
        .and_then(|mut st| st.query_map([d.meps_doc_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map(|it| it.flatten().collect()))
        .unwrap_or_default();
    let targets: Vec<(Option<i64>, Option<i64>, Option<i64>)> = rows.iter().map(|r| (r.1, r.2, r.3)).collect();
    let caps: Vec<String> = rows.into_iter().map(|r| r.0.unwrap_or_default()).collect();
    let lang = crate::store::code_for_meps(jp.meps).unwrap_or("E").to_string();
    let parsed: Vec<(String, String, Option<(String, i64)>)> = caps
        .iter()
        .map(|c| {
            let part = |cls: &str| -> String {
                c.split(&format!("class=\"{cls}\">")).nth(1).and_then(|x| x.split("</span>").next()).map(|x| crate::html::plain(x)).unwrap_or_default()
            };
            let loc = part("eloc");
            let key = extract_key(&loc);
            (loc, part("etitle"), key)
        })
        .collect();
    let mut used = vec![false; parsed.len()];
    let mut ids: Vec<String> = doc.notes.keys().filter(|k| k.starts_with("rtf-ref-")).cloned().collect();
    ids.sort_by_key(|k| k.rsplit('-').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0));
    for id in ids {
        let Some(blocks) = doc.notes.get_mut(&id) else { continue };
        let Some(first) = blocks.first_mut() else { continue };
        let Some(key) = extract_key(&first.text()) else { continue };
        if let Some(i) = (0..parsed.len()).find(|&i| !used[i] && parsed[i].2.as_ref() == Some(&key)) {
            used[i] = true;
            let (loc, title, _) = &parsed[i];
            let t = if title.is_empty() { loc.clone() } else { format!("{loc} — {title}") };
            if let Some(sp) = first.spans.first_mut() {
                sp.text = t;
                sp.bold = true;
            }
            first.spans.truncate(1);
            // como o Link do Extract no original (`p/T:2008449/12-15`): abrir o ponto exato da publicação de origem
            if let (Some(docid), b, e) = targets[i] {
                let href = match (b, e) {
                    (Some(b), Some(e)) => format!("https://www.jw.org/finder?wtlocale={lang}&docid={docid}&par={b}-{e}"),
                    _ => format!("https://www.jw.org/finder?wtlocale={lang}&docid={docid}"),
                };
                doc.links.push(href);
                let link = doc.links.len() as u32;
                let unit = blocks.last().and_then(|b| b.spans.last()).map(|s| s.unit).unwrap_or(0) + 1;
                // logo abaixo do título, para não precisar rolar o painel
                blocks.insert(1.min(blocks.len()), crate::doc::Block {
                    kind: Kind::Small,
                    spans: vec![crate::doc::Span { text: "Abrir na publicação ›".into(), bold: false, italic: false, sup: false, unit, link }],
                });
            }
        }
    }
}

/// "9-15 de novembro" e "9 a 15 de novembro" ficam iguais (o .jwpub usa traço; os títulos do servidor, "a").
fn dashes(s: &str) -> String {
    s.replace(['–', '—'], " a ").replace(|c: char| c == '-', " a ")
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// O texto aberto de um documento do .jwpub, com as fotos no lugar original.
pub fn fetch_text(jp: &JwPub, index: usize, lang: &str, progress: &dyn Fn(u64, u64)) -> Result<Document, String> {
    let doc = fetch_text_raw(jp, index, lang, progress)?;
    let mut doc = place_images(doc, &jp.docs[index]);
    title_extracts(&mut doc, jp, &jp.docs[index]);
    Ok(doc)
}

/// Põe cada foto no lugar dela dentro do texto aberto:
/// 1) no marcador "[Imagem…]" do texto que tem a mesma descrição (Multimedia.Label);
/// 2) senão, antes do parágrafo com o mesmo número impresso (DocumentParagraph.ParagraphNumberLabel
///    do parágrafo DocumentMultimedia.BeginParagraphOrdinal);
/// 3) senão, na mesma posição proporcional (BeginParagraphOrdinal / Document.ParagraphCount).
/// Fotos sem parágrafo (abertura do artigo) ficam no topo. Marcadores "[Imagem…]" que sobrarem saem do texto.
/// A tabela tem essa coluna? (publicações antigas não têm ParagraphCount/ParagraphNumberLabel)
fn has_column(conn: &rusqlite::Connection, table: &str, col: &str) -> bool {
    conn.prepare(&format!("SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1"))
        .and_then(|mut st| st.exists([col]))
        .unwrap_or(false)
}

pub fn place_images(mut doc: Document, d: &JwDoc) -> Document {
    if d.images.is_empty() {
        return doc;
    }
    let is_marker = |t: &str| t.contains("[Imagem");
    let texts: Vec<String> = doc.blocks.iter().map(|b| b.text()).collect();
    let n = doc.blocks.len();
    let mut used = vec![false; n];
    // (posição no texto, substitui o bloco?, foto)
    let mut places: Vec<(usize, bool, usize)> = Vec::new();
    for (i, im) in d.images.iter().enumerate() {
        let Some(ordinal) = im.ordinal else { continue };
        let want: String = norm(&im.label).chars().take(40).collect();
        if let Some(bi) = (0..n).find(|&bi| !used[bi] && is_marker(&texts[bi]) && (want.is_empty() || norm(&texts[bi]).contains(&want))) {
            used[bi] = true;
            places.push((bi, true, i));
            continue;
        }
        if let Some(l) = im.para_label.as_deref().filter(|l| !l.is_empty()) {
            let pre = format!("{l} ");
            if let Some(bi) = (0..n).find(|&bi| texts[bi].trim_start().starts_with(&pre)) {
                places.push((bi, false, i));
                continue;
            }
        }
        let frac = if d.para_count > 0 { ordinal as f64 / d.para_count as f64 } else { 0.0 };
        places.push((((frac * n as f64).round() as usize).min(n), false, i));
    }
    places.sort_by_key(|p| (p.0, p.2));
    let old = std::mem::take(&mut doc.blocks);
    let mut out = Vec::with_capacity(old.len() + places.len());
    let figure = |i: usize| crate::doc::Block { kind: Kind::Figure(i as u16), spans: Vec::new() };
    // a linha "Legenda: …" logo depois da marca da foto repete a legenda que já aparece embaixo dela
    let mut after_marker = false;
    for (bi, blk) in old.into_iter().enumerate() {
        let mut replaced = false;
        for p in places.iter().filter(|p| p.0 == bi) {
            out.push(figure(p.2));
            replaced |= p.1;
        }
        let marker = is_marker(&texts[bi]);
        let caption_line = after_marker && texts[bi].trim_start().starts_with("Legenda");
        if !replaced && !marker && !caption_line {
            out.push(blk);
        }
        after_marker = marker || (after_marker && caption_line);
    }
    for p in places.iter().filter(|p| p.0 >= n) {
        out.push(figure(p.2));
    }
    doc.blocks = out;
    doc
}

/// O texto aberto de um documento do .jwpub (EPUB pelo número do documento; senão RTF pelo título).
fn fetch_text_raw(jp: &JwPub, index: usize, lang: &str, progress: &dyn Fn(u64, u64)) -> Result<Document, String> {
    let d = jp.docs.get(index).ok_or("Documento não encontrado")?;
    let (sym, issue) = jp.api_pub();
    let epub_path = jp.dir.join("texto.epub");
    // 1) EPUB guardado antes
    if epub_path.exists() {
        if let Some(doc) = from_epub(&epub_path, d.meps_doc_id) {
            return Ok(doc);
        }
    }
    // 2) RTF guardado antes
    let rtf_cache = jp.dir.join(format!("texto-{}.rtf", d.meps_doc_id));
    if rtf_cache.exists() {
        let bytes = std::fs::read(&rtf_cache).map_err(|e| e.to_string())?;
        return Ok(trim(rtf::to_document(&d.title, &bytes)));
    }
    let links = net::pub_links(lang, &sym, issue, "EPUB,RTF")?;
    if let Some(f) = links.main("EPUB") {
        net::download(&f.url, &epub_path, progress)?;
        if let Some(doc) = from_epub(&epub_path, d.meps_doc_id) {
            return Ok(doc);
        }
    }
    let rtfs: Vec<&net::PubFile> = links.of("RTF").into_iter().filter(|f| !f.url.ends_with(".zip")).collect();
    let want = norm(&dashes(&d.title));
    // semanas da apostila (Document.Class 106): a k-ésima semana é a faixa k do RTF
    let week_track = (d.class == 106).then(|| jp.docs[..index].iter().filter(|x| x.class == 106).count() as i64);
    let pick = rtfs
        .iter()
        .find(|f| !want.is_empty() && norm(&dashes(&f.title)).contains(&want))
        .or_else(|| week_track.and_then(|k| rtfs.iter().find(|f| f.track == k)))
        .or_else(|| if index <= 1 { rtfs.iter().find(|f| f.track == 0) } else { None });
    match pick {
        Some(f) => {
            net::download(&f.url, &rtf_cache, progress)?;
            let bytes = std::fs::read(&rtf_cache).map_err(|e| e.to_string())?;
            Ok(trim(rtf::to_document(&d.title, &bytes)))
        }
        None => Err("A versão aberta do texto deste documento não está disponível no servidor.".into()),
    }
}

fn from_epub(path: &Path, meps_doc_id: i64) -> Option<Document> {
    let ep = Epub::open(path).ok()?;
    for h in &ep.spine {
        let d = ep.document(h);
        if d.doc_id == Some(meps_doc_id) {
            return Some(d);
        }
    }
    None
}

/// Tira a página de rosto que alguns RTF trazem antes do primeiro título.
fn trim(mut doc: Document) -> Document {
    if let Some(first) = doc.blocks.iter().position(|b| matches!(b.kind, Kind::Heading(_))) {
        if first > 0 && first < doc.blocks.len() / 2 {
            doc.blocks.drain(..first);
        }
    }
    doc
}

#[cfg(test)]
mod tests {
    /// Abre o exemplo que a pessoa deixou na pasta do projeto (se existir).
    #[test]
    fn chave_das_referencias() {
        assert_eq!(super::extract_key("jr\u{a0}29"), Some(("jr".into(), 29)));
        assert_eq!(super::extract_key("jr pág. 29"), Some(("jr".into(), 29)));
        assert_eq!(super::extract_key("w17.10 23 parágrafos 9 a 10"), Some(("w17".into(), 23)));
        assert_eq!(super::extract_key("w17 outubro pág. 23"), Some(("w17".into(), 23)));
        assert_eq!(super::extract_key("Matéria de referência"), None);
    }

    #[test]
    fn exemplo_da_pessoa() {
        let f = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../w_T_202609.jwpub");
        if !f.exists() {
            return;
        }
        let cache = std::env::temp_dir().join(format!("jwpub-test-{}", std::process::id()));
        let jp = super::JwPub::open(&f, &cache).unwrap();
        assert_eq!(jp.api_pub(), ("w".to_string(), Some(202609)));
        assert_eq!(jp.docs.len(), 8);
        assert!(jp.cover.is_some());
        assert_eq!(jp.docs[2].images.len(), 2);
        assert!(jp.docs[2].images[0].caption.contains("parágrafo 15"));
        assert!(jp.docs[2].thumb.as_ref().unwrap().ends_with("2026560_univ_sqr.jpg"));
        let _ = std::fs::remove_dir_all(&cache);
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;
    use crate::doc::{Block, Span};
    fn blk(t: &str) -> Block {
        Block { kind: Kind::Para, spans: vec![Span { text: t.into(), bold: false, italic: false, sup: false, unit: 1, link: 0 }] }
    }
    #[test]
    fn fotos_no_lugar_original() {
        let im = |label: &str, ord: Option<i64>, pl: Option<&str>| JwImage {
            path: PathBuf::new(),
            caption: String::new(),
            label: label.into(),
            ordinal: ord,
            para_label: pl.map(|s| s.to_string()),
            size_constraint: String::new(),
            suppress_zoom: false,
        };
        let d = JwDoc {
            meps_doc_id: 1,
            class: 40,
            title: "t".into(),
            context: String::new(),
            images: vec![im("Capa", None, None), im("Uma irmã estudando", Some(24), Some("15")), im("Sem marcador", Some(30), Some("20"))],
            para_count: 40,
            thumb: None,
        };
        let doc = Document {
            blocks: vec![blk("Título"), blk("14 texto"), blk("[Imagem:] Uma irmã estudando"), blk("Legenda: Uma irmã estudando"), blk("15 texto"), blk("20 texto"), blk("21 fim")],
            ..Default::default()
        };
        let out = place_images(doc, &d);
        let kinds: Vec<String> = out.blocks.iter().map(|b| match b.kind { Kind::Figure(i) => format!("F{i}"), _ => b.text() }).collect();
        assert_eq!(kinds, vec!["Título", "14 texto", "F1", "15 texto", "F2", "20 texto", "21 fim"]);
    }
}

//! Referências dentro das marcações dos vídeos em língua de sinais.
//!
//! O .jwpub de uma publicação em língua de sinais (o mesmo que o app original baixa) traz no banco
//! de dados, fora do texto protegido, a ligação entre o vídeo e o texto:
//! `Multimedia` (vídeo da parte, KeySymbol + Track) → `VideoMarker` (marcações, StartTimeTicks em
//! unidades de 100 ns) → `VideoMarkerParagraphLocation` → `DocumentParagraph` (documento + parágrafo).
//! As referências de um parágrafo saem de `BibleCitation` (→ `Hyperlink.Link` "jwpub://b/NWTR/l:c:v-l:c:v")
//! e de `DocumentInternalLink` (→ `InternalLink`, outro documento da mesma publicação, parágrafo inicial),
//! `DocumentExtract` (→ `Extract` + `ExtractMultimedia`: trecho de outra publicação, com o vídeo dela em
//! sinais e as marcações em `ExtractVideoMarker`), `DocumentMultimedia` (fotos e vídeos citados, como cânticos
//! e introduções) e `DocumentHyperlink` (→ `Hyperlink`: versículos e vídeos por KeySymbol + Track).
//! Só o banco é baixado: o .jwpub guarda `contents` sem compressão, então o banco é lido por pedaços
//! (cabeçalho HTTP Range), cerca de 1 MB em vez do arquivo inteiro. O conteúdo protegido não é lido.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Para onde leva uma referência.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// versículo da Bíblia em língua de sinais (vídeo do capítulo, marcação do versículo)
    Bible { book: i64, chapter: i64, verse: i64 },
    /// outra parte da mesma publicação (faixa do vídeo) no ponto do parágrafo citado
    Track { track: i64, start: f32 },
    /// vídeo de outra publicação ou mídia (símbolo, faixa, edição AAAAMM ou 0) no ponto citado;
    /// `para` = número do parágrafo citado, para achar a marcação quando o banco não traz o ponto
    Media { sym: String, track: i64, issue: i64, start: f32, para: Option<String> },
    /// foto do .jwpub (arquivo dentro dele) com a descrição
    Image { file: String, caption: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ref {
    pub label: String,
    pub target: Target,
}

/// Unidades de `StartTimeTicks` por segundo (100 ns, como no .NET).
pub const TICKS_PER_SECOND: f64 = 10_000_000.0;

/// Leitor de um arquivo da internet por pedaços (HTTP Range), com cache de blocos.
struct RangeReader {
    url: String,
    len: u64,
    pos: u64,
    blocks: std::collections::HashMap<u64, Vec<u8>>,
}

const BLOCK: u64 = 256 * 1024;

impl RangeReader {
    fn open(url: &str) -> Result<Self, String> {
        let resp = crate::net::agent_pub().head(url).call().map_err(|e| format!("Sem conexão: {e}"))?;
        if resp.status().as_u16() >= 400 {
            return Err(format!("Erro {} no servidor", resp.status().as_u16()));
        }
        let len = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .ok_or("O servidor não disse o tamanho do arquivo.")?;
        Ok(Self { url: url.to_string(), len, pos: 0, blocks: Default::default() })
    }

    fn block(&mut self, n: u64) -> std::io::Result<&Vec<u8>> {
        if !self.blocks.contains_key(&n) {
            let start = n * BLOCK;
            let end = (start + BLOCK).min(self.len) - 1;
            let mut resp = crate::net::agent_pub()
                .get(&self.url)
                .header("Range", &format!("bytes={start}-{end}"))
                .call()
                .map_err(std::io::Error::other)?;
            if resp.status().as_u16() != 206 {
                return Err(std::io::Error::other(format!("o servidor respondeu {}", resp.status().as_u16())));
            }
            let data = resp.body_mut().with_config().limit(BLOCK + 1).read_to_vec().map_err(std::io::Error::other)?;
            self.blocks.insert(n, data);
        }
        Ok(&self.blocks[&n])
    }
}

impl Read for RangeReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let n = self.pos / BLOCK;
        let off = (self.pos % BLOCK) as usize;
        let b = self.block(n)?;
        let k = (b.len().saturating_sub(off)).min(buf.len());
        buf[..k].copy_from_slice(&b[off..off + k]);
        self.pos += k as u64;
        Ok(k)
    }
}

impl Seek for RangeReader {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let p = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::End(d) => self.len as i64 + d,
            SeekFrom::Current(d) => self.pos as i64 + d,
        };
        if p < 0 {
            return Err(std::io::Error::other("posição negativa"));
        }
        self.pos = p as u64;
        Ok(self.pos)
    }
}

/// Uma fatia (início, tamanho) de outro leitor, vista como arquivo à parte.
struct Slice<R> {
    inner: R,
    start: u64,
    len: u64,
    pos: u64,
}

impl<R: Read + Seek> Read for Slice<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let k = ((self.len - self.pos) as usize).min(buf.len());
        self.inner.seek(SeekFrom::Start(self.start + self.pos))?;
        let n = self.inner.read(&mut buf[..k])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for Slice<R> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let p = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::End(d) => self.len as i64 + d,
            SeekFrom::Current(d) => self.pos as i64 + d,
        };
        if p < 0 {
            return Err(std::io::Error::other("posição negativa"));
        }
        self.pos = p as u64;
        Ok(self.pos)
    }
}

/// Tira o banco (.db) de dentro de um .jwpub, lendo do arquivo local ou da internet só o necessário.
fn extract_db<R: Read + Seek>(r: R, dest: &Path) -> Result<(), String> {
    let mut outer = zip::ZipArchive::new(r).map_err(|e| format!("Arquivo .jwpub inválido: {e}"))?;
    let (start, len, stored) = {
        let f = outer.by_name("contents").map_err(|_| "O .jwpub não tem conteúdo.".to_string())?;
        (f.data_start().unwrap_or(0), f.compressed_size(), f.compression() == zip::CompressionMethod::Stored)
    };
    let bytes = if stored {
        let inner = outer.into_inner();
        read_db(Slice { inner, start, len, pos: 0 })?
    } else {
        let mut buf = Vec::new();
        outer.by_name("contents").map_err(|e| e.to_string())?.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        read_db(std::io::Cursor::new(buf))?
    };
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension("part");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

fn read_db<R: Read + Seek>(r: R) -> Result<Vec<u8>, String> {
    let mut inner = zip::ZipArchive::new(r).map_err(|e| format!("Conteúdo inválido: {e}"))?;
    let name = (0..inner.len())
        .filter_map(|i| inner.name_for_index(i).and_then(|r| r.ok()).map(|n| n.to_string()))
        .find(|n| n.ends_with(".db"))
        .ok_or("O .jwpub não tem banco de dados.")?;
    let mut buf = Vec::new();
    inner.by_name(&name).map_err(|e| e.to_string())?.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Onde fica guardado o banco de uma publicação em língua de sinais.
pub fn db_path(lang: &str, sym: &str, issue: i64) -> PathBuf {
    crate::store::data_dir().join("sinais").join(format!("{sym}_{issue}_{lang}.db"))
}

/// O banco da publicação: do cache, de um .jwpub já baixado, ou lido por pedaços do servidor.
pub fn ensure_db(lang: &str, sym: &str, issue: Option<i64>) -> Result<PathBuf, String> {
    let dest = db_path(lang, sym, issue.unwrap_or(0));
    if dest.exists() {
        return Ok(dest);
    }
    let links = crate::net::pub_links(lang, sym, issue, "JWPUB")?;
    let f = links.of("JWPUB").into_iter().next().ok_or("Esta publicação não tem .jwpub nesta língua.")?;
    extract_db(RangeReader::open(&f.url)?, &dest)?;
    // o endereço fica ao lado, para buscar as fotos depois
    let _ = std::fs::write(dest.with_extension("url"), &f.url);
    Ok(dest)
}

/// Uma foto de dentro do .jwpub da publicação (lida por pedaços), guardada em `sinais/fotos/`.
pub fn fetch_image(lang: &str, sym: &str, issue: Option<i64>, file: &str) -> Result<PathBuf, String> {
    let safe: String = file.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' { c } else { '_' }).collect();
    let dest = crate::store::data_dir().join("sinais").join("fotos").join(format!("{sym}_{}_{lang}_{safe}", issue.unwrap_or(0)));
    if dest.exists() {
        return Ok(dest);
    }
    if let Some((_, p)) = fetch_images(lang, sym, issue, &[file.to_string()]).into_iter().next() {
        return Ok(p);
    }
    let db = ensure_db(lang, sym, issue)?;
    let url = match std::fs::read_to_string(db.with_extension("url")) {
        Ok(u) => u,
        Err(_) => {
            let links = crate::net::pub_links(lang, sym, issue, "JWPUB")?;
            let u = links.of("JWPUB").into_iter().next().ok_or("Esta publicação não tem .jwpub nesta língua.")?.url.clone();
            let _ = std::fs::write(db.with_extension("url"), &u);
            u
        }
    };
    let mut outer = zip::ZipArchive::new(RangeReader::open(url.trim())?).map_err(|e| format!("Arquivo .jwpub inválido: {e}"))?;
    let (start, len) = {
        let f = outer.by_name("contents").map_err(|_| "O .jwpub não tem conteúdo.".to_string())?;
        (f.data_start().unwrap_or(0), f.compressed_size())
    };
    let mut inner = zip::ZipArchive::new(Slice { inner: outer.into_inner(), start, len, pos: 0 }).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    inner.by_name(file).map_err(|_| "A foto não está no .jwpub.".to_string())?.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&dest, buf).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// "jwpub://b/NWTR/26:36:23-26:36:25" → (livro, capítulo, versículo, fim (capítulo, versículo) no mesmo livro).
pub fn parse_bible_link(link: &str) -> Option<(i64, i64, i64, Option<(i64, i64)>)> {
    let rest = link.rsplit('/').next()?;
    let (a, b) = rest.split_once('-').unwrap_or((rest, rest));
    let p = |s: &str| -> Option<(i64, i64, i64)> {
        let mut it = s.split(':').map(|x| x.parse::<i64>().ok());
        Some((it.next()??, it.next()??, it.next()??))
    };
    let (bk, ch, v) = p(a)?;
    let end = p(b).filter(|&(b2, c2, v2)| b2 == bk && (c2, v2) > (ch, v)).map(|x| (x.1, x.2));
    Some((bk, ch, v, end))
}

/// "Ezequiel 36:23", "Mateus 4:8-9" ou "Lamentações 1:1–2:22".
pub fn bible_label(book: i64, chapter: i64, verse: i64, end: Option<(i64, i64)>) -> String {
    let name = crate::booknames::PT.get((book - 1).max(0) as usize).copied().unwrap_or("?");
    match end {
        Some((c, l)) if c == chapter => format!("{name} {chapter}:{verse}-{l}"),
        Some((c, l)) => format!("{name} {chapter}:{verse}–{c}:{l}"),
        None => format!("{name} {chapter}:{verse}"),
    }
}

/// Número do parágrafo citado num localizador: "w24.08 35:7-9" → "7", "lmd 9:4-4b" → "4", "sjj 28" → nada.
pub fn cited_paragraph(eloc: &str) -> Option<String> {
    let after = eloc.rsplit_once(':')?.1;
    let n: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    (!n.is_empty()).then_some(n)
}

/// A marcação de um parágrafo pelo rótulo ("§ 7", "¶ 7", "§ 7a"): a exata primeiro, depois a primeira parte.
pub fn paragraph_marker(labels: &[(String, f32)], para: &str) -> Option<f32> {
    let num = |l: &str| l.trim_start_matches(['§', '¶', ' ']).trim().to_string();
    labels
        .iter()
        .find(|(l, _)| num(l) == para)
        .or_else(|| labels.iter().find(|(l, _)| {
            let n = num(l);
            n.len() == para.len() + 1 && n.starts_with(para) && n.chars().last().is_some_and(|c| c.is_ascii_lowercase())
        }))
        .map(|x| x.1)
}

/// As marcações (início em segundos) do vídeo `sym` faixa `track` com as referências de cada uma.
pub fn refs_for(db: &Path, sym: &str, track: i64) -> Result<Vec<(f32, Vec<Ref>)>, String> {
    let con = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
    let e = |e: rusqlite::Error| e.to_string();
    let mm: i64 = con
        .query_row(
            "SELECT MultimediaId FROM Multimedia WHERE KeySymbol = ?1 AND Track = ?2 AND MimeType LIKE 'video%' ORDER BY CategoryType DESC LIMIT 1",
            rusqlite::params![sym, track],
            |r| r.get(0),
        )
        .map_err(|_| "Este vídeo não está no banco da publicação.".to_string())?;
    // marcações e os parágrafos de cada uma
    let mut st = con
        .prepare(
            "SELECT vm.VideoMarkerId, vm.StartTimeTicks, dp.DocumentId, dp.ParagraphIndex FROM VideoMarker vm \
             LEFT JOIN VideoMarkerParagraphLocation l ON l.VideoMarkerId = vm.VideoMarkerId \
             LEFT JOIN DocumentParagraph dp ON dp.DocumentParagraphId = l.DocumentParagraphId \
             WHERE vm.MultimediaId = ?1 ORDER BY vm.StartTimeTicks, vm.VideoMarkerId, dp.ParagraphIndex",
        )
        .map_err(e)?;
    let rows: Vec<(i64, i64, Option<i64>, Option<i64>)> = st
        .query_map([mm], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(e)?
        .filter_map(Result::ok)
        .collect();
    let mut cache: std::collections::HashMap<(i64, i64), Vec<Ref>> = Default::default();
    let mut out: Vec<(i64, f32, Vec<Ref>)> = Vec::new();
    for (id, ticks, doc, para) in rows {
        if out.last().map(|l| l.0) != Some(id) {
            out.push((id, (ticks as f64 / TICKS_PER_SECOND) as f32, Vec::new()));
        }
        let (Some(doc), Some(para)) = (doc, para) else { continue };
        if !cache.contains_key(&(doc, para)) {
            let r = paragraph_refs(&con, doc, para, sym, mm)?;
            cache.insert((doc, para), r);
        }
        let refs = &mut out.last_mut().unwrap().2;
        for r in &cache[&(doc, para)] {
            if !refs.iter().any(|x| same(x, r)) {
                refs.push(r.clone());
            }
        }
    }
    Ok(out.into_iter().map(|(_, s, r)| (s, r)).collect())
}

/// Duas referências levam ao mesmo lugar? (o cântico aparece como trecho "sjj 28" e como vídeo "sjjm" 28)
fn same(a: &Ref, b: &Ref) -> bool {
    let base = |s: &str| s.trim_end_matches('m').to_string();
    match (&a.target, &b.target) {
        (Target::Media { sym: s1, track: t1, issue: i1, .. }, Target::Media { sym: s2, track: t2, issue: i2, .. }) => base(s1) == base(s2) && t1 == t2 && i1 == i2,
        (x, y) => x == y || (a.label == b.label && !a.label.is_empty()),
    }
}

/// Edição de `IssueTagNumber` (20240800) no formato dos servidores (202408); 0 = sem edição.
fn issue_of(tag: i64) -> i64 {
    if tag > 0 { tag / 100 } else { 0 }
}

/// Todas as referências de um parágrafo, na ordem: trechos de outras publicações, vídeos e fotos citados,
/// versículos e links (para outras partes da mesma publicação e para vídeos).
fn paragraph_refs(con: &rusqlite::Connection, doc: i64, para: i64, sym: &str, main_mm: i64) -> Result<Vec<Ref>, String> {
    let e = |e: rusqlite::Error| e.to_string();
    let mut out: Vec<Ref> = Vec::new();
    let mut add = |out: &mut Vec<Ref>, r: Ref| {
        if !out.iter().any(|x| same(x, &r)) {
            out.push(r);
        }
    };
    // 1. trechos de outras publicações, com o vídeo deles em sinais (ExtractMultimedia) e o ponto citado
    let mut st = con
        .prepare(
            "SELECT e.ExtractId, e.Caption, em.ExtractMultimediaId, em.KeySymbol, em.Track, em.IssueTagNumber FROM DocumentExtract de \
             JOIN Extract e ON e.ExtractId = de.ExtractId \
             LEFT JOIN ExtractMultimedia em ON em.ExtractId = e.ExtractId AND em.MimeType LIKE 'video%' \
             WHERE de.DocumentId = ?1 AND de.BeginParagraphOrdinal <= ?2 AND de.EndParagraphOrdinal >= ?2 \
             ORDER BY de.SortPosition, de.DocumentExtractId",
        )
        .map_err(e)?;
    let ex: Vec<(i64, Option<String>, Option<i64>, Option<String>, Option<i64>, Option<i64>)> = st
        .query_map(rusqlite::params![doc, para], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .map_err(e)?
        .filter_map(Result::ok)
        .collect();
    for (exid, cap, emid, ksym, ktrack, ktag) in ex {
        let cap = cap.unwrap_or_default();
        let label = crate::html::plain(&cap.replace("</span> <span", "</span> — <span")).trim().to_string();
        let (Some(emid), Some(ksym)) = (emid, ksym) else { continue };
        let eloc = label.split(" — ").next().unwrap_or("").to_string();
        let para_no = cited_paragraph(&eloc);
        // ponto: o intervalo de marcações do trecho, senão a marcação do parágrafo citado
        let ranged: Option<i64> = con
            .query_row(
                "SELECT MIN(evm.StartTimeTicks) FROM ExtractVideoMarkerRange r JOIN ExtractVideoMarker evm ON evm.ExtractVideoMarkerId = r.FirstExtractVideoMarkerId WHERE r.ExtractId = ?1",
                [exid],
                |r| r.get(0),
            )
            .ok()
            .flatten();
        let start = match ranged {
            Some(t) => (t as f64 / TICKS_PER_SECOND) as f32,
            None => {
                let mut ms = con.prepare("SELECT Label, StartTimeTicks FROM ExtractVideoMarker WHERE ExtractMultimediaId = ?1 ORDER BY StartTimeTicks").map_err(e)?;
                let labels: Vec<(String, f32)> = ms
                    .query_map([emid], |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), (r.get::<_, i64>(1)? as f64 / TICKS_PER_SECOND) as f32)))
                    .map_err(e)?
                    .filter_map(Result::ok)
                    .collect();
                para_no.as_deref().and_then(|p| paragraph_marker(&labels, p)).unwrap_or(0.0)
            }
        };
        add(&mut out, Ref { label, target: Target::Media { sym: ksym, track: ktrack.unwrap_or(0), issue: issue_of(ktag.unwrap_or(0)), start, para: para_no } });
    }
    // 2. vídeos e fotos ligados ao parágrafo (o próprio vídeo da parte fica de fora)
    let mut st = con
        .prepare(
            "SELECT m.MultimediaId, m.MimeType, m.CategoryType, m.KeySymbol, m.Track, m.IssueTagNumber, m.Label, m.Caption, m.FilePath FROM DocumentMultimedia dm \
             JOIN Multimedia m ON m.MultimediaId = dm.MultimediaId \
             WHERE dm.DocumentId = ?1 AND dm.BeginParagraphOrdinal <= ?2 AND dm.EndParagraphOrdinal >= ?2 ORDER BY dm.DocumentMultimediaId",
        )
        .map_err(e)?;
    let mm: Vec<(i64, String, i64, Option<String>, Option<i64>, Option<i64>, Option<String>, Option<String>, Option<String>)> = st
        .query_map(rusqlite::params![doc, para], |r| {
            Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get::<_, Option<i64>>(2)?.unwrap_or(-1), r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))
        })
        .map_err(e)?
        .filter_map(Result::ok)
        .collect();
    for (id, mime, cat, ksym, ktrack, ktag, label, caption, file) in mm {
        if id == main_mm {
            continue;
        }
        let text = label.filter(|l| !l.trim().is_empty()).or(caption.filter(|c| !c.trim().is_empty())).unwrap_or_default();
        if mime.starts_with("image/") && mime != "image/svg+xml" {
            let Some(file) = file.filter(|f| !f.is_empty()) else { continue };
            add(&mut out, Ref { label: format!("Foto — {}", text.trim()).trim_end_matches(" — ").to_string(), target: Target::Image { file, caption: text } });
        } else if mime.starts_with("video") && cat != 1 {
            let Some(ksym) = ksym.filter(|k| !k.is_empty()) else { continue };
            let label = if text.is_empty() { String::new() } else { format!("Vídeo — {}", text.trim_start_matches("Vídeo:").trim()) };
            add(&mut out, Ref { label, target: Target::Media { sym: ksym, track: ktrack.unwrap_or(0), issue: issue_of(ktag.unwrap_or(0)), start: 0.0, para: None } });
        }
    }
    // 3. versículos (BibleCitation e links da Bíblia no parágrafo)
    let mut st = con
        .prepare(
            "SELECT h.Link FROM BibleCitation bc JOIN Hyperlink h ON h.HyperlinkId = bc.HyperlinkId \
             WHERE bc.DocumentId = ?1 AND bc.ParagraphOrdinal = ?2 ORDER BY bc.SortPosition, bc.BibleCitationId",
        )
        .map_err(e)?;
    let mut links: Vec<String> = st.query_map(rusqlite::params![doc, para], |r| r.get::<_, String>(0)).map_err(e)?.filter_map(Result::ok).collect();
    // 4. links do parágrafo: Bíblia e vídeos por símbolo + faixa
    let mut st = con
        .prepare(
            "SELECT h.Link, h.KeySymbol, h.Track, h.IssueTagNumber FROM DocumentHyperlink dh JOIN Hyperlink h ON h.HyperlinkId = dh.HyperlinkId \
             WHERE dh.DocumentId = ?1 AND dh.BeginParagraphOrdinal <= ?2 AND dh.EndParagraphOrdinal >= ?2 ORDER BY dh.SortPosition",
        )
        .map_err(e)?;
    let hl: Vec<(String, Option<String>, Option<i64>, Option<i64>)> = st
        .query_map(rusqlite::params![doc, para], |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(e)?
        .filter_map(Result::ok)
        .collect();
    let mut videos: Vec<Ref> = Vec::new();
    for (link, ksym, ktrack, ktag) in hl {
        if link.starts_with("jwpub://b/") {
            if !links.contains(&link) {
                links.push(link);
            }
        } else if let Some(k) = ksym.filter(|k| !k.is_empty()) {
            videos.push(Ref { label: String::new(), target: Target::Media { sym: k, track: ktrack.unwrap_or(0), issue: issue_of(ktag.unwrap_or(0)), start: 0.0, para: None } });
        }
    }
    for v in videos {
        add(&mut out, v);
    }
    for link in links {
        if let Some((b, c, v, end)) = parse_bible_link(&link) {
            add(&mut out, Ref { label: bible_label(b, c, v, end), target: Target::Bible { book: b, chapter: c, verse: v } });
        }
    }
    // 5. outras partes da mesma publicação
    let mut st = con
        .prepare(
            "SELECT il.Caption, il.MepsDocumentId, il.BeginParagraphOrdinal FROM DocumentInternalLink dil \
             JOIN InternalLink il ON il.InternalLinkId = dil.InternalLinkId \
             WHERE dil.DocumentId = ?1 AND dil.BeginParagraphOrdinal <= ?2 AND dil.EndParagraphOrdinal >= ?2 ORDER BY dil.SortPosition",
        )
        .map_err(e)?;
    let found: Vec<(String, i64, Option<i64>)> = st
        .query_map(rusqlite::params![doc, para], |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get(1)?, r.get(2)?)))
        .map_err(e)?
        .filter_map(Result::ok)
        .collect();
    for (cap, mdoc, bp) in found {
        let Ok((t, tmm)) = con.query_row(
            "SELECT m.Track, m.MultimediaId FROM Document d JOIN DocumentMultimedia dm ON dm.DocumentId = d.DocumentId \
             JOIN Multimedia m ON m.MultimediaId = dm.MultimediaId \
             WHERE d.MepsDocumentId = ?1 AND m.KeySymbol = ?2 AND m.MimeType LIKE 'video%' AND m.CategoryType = 1 LIMIT 1",
            rusqlite::params![mdoc, sym],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        ) else {
            continue;
        };
        let start = bp
            .and_then(|bp| {
                con.query_row(
                    "SELECT MIN(vm.StartTimeTicks) FROM VideoMarker vm JOIN VideoMarkerParagraphLocation l ON l.VideoMarkerId = vm.VideoMarkerId \
                     JOIN DocumentParagraph dp ON dp.DocumentParagraphId = l.DocumentParagraphId JOIN Document d ON d.DocumentId = dp.DocumentId \
                     WHERE vm.MultimediaId = ?1 AND d.MepsDocumentId = ?2 AND dp.ParagraphIndex = ?3",
                    rusqlite::params![tmm, mdoc, bp],
                    |r| r.get::<_, Option<i64>>(0),
                )
                .ok()
                .flatten()
            })
            .map(|t| (t as f64 / TICKS_PER_SECOND) as f32)
            .unwrap_or(0.0);
        let label = crate::html::plain(&cap.replace("</span> <span", "</span> — <span"));
        add(&mut out, Ref { label: label.trim().to_string(), target: Target::Track { track: t, start } });
    }
    Ok(out)
}

/// Dá nome aos vídeos citados sem título no banco (cânticos, introduções): o título que o servidor dá a eles.
pub fn fill_titles(lang: &str, refs: &mut [(f32, Vec<Ref>)]) {
    let mut names: std::collections::HashMap<(String, i64, i64), String> = Default::default();
    for (_, rs) in refs.iter_mut() {
        for r in rs.iter_mut() {
            let Target::Media { sym, track, issue, .. } = &r.target else { continue };
            if !r.label.is_empty() {
                continue;
            }
            let key = (sym.clone(), *track, *issue);
            if !names.contains_key(&key) {
                let t = crate::net::media_links(lang, Some(sym), None, (*issue > 0).then_some(*issue), Some(*track), "MP4")
                    .ok()
                    .and_then(|l| l.of("MP4").first().map(|f| f.title.clone()))
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| format!("{sym} {track}"));
                names.insert(key.clone(), t);
            }
            r.label = format!("Vídeo — {}", names[&key]);
        }
    }
}

/// Uma aba do índice da publicação (ex.: "ÍNDICE", "QUADROS").
#[derive(Clone, Debug)]
pub struct TocTab {
    pub title: String,
    pub items: Vec<TocItem>,
}

#[derive(Clone, Debug)]
pub enum TocItem {
    /// separação ("INTRODUÇÃO", "SEÇÃO 1")
    Section(String),
    /// documento: linha de contexto ("CAPÍTULO 1"), título, faixa do vídeo em sinais e a capa (arquivo no .jwpub)
    Doc { context: String, title: String, track: Option<i64>, thumb: Option<String> },
}

/// O índice como o app original mostra: `PublicationViewItem` (pai -1 = aba; com documento = linha;
/// sem documento e com filhos = separação), cada linha com `Document.ContextTitle`/`Title`, a faixa do
/// vídeo da parte (`Multimedia` CategoryType 1 ligada ao documento) e a capa quadrada (CategoryType 9).
pub fn toc(db: &Path, sym: &str) -> Result<Vec<TocTab>, String> {
    let con = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
    let e = |e: rusqlite::Error| e.to_string();
    let mut st = con
        .prepare("SELECT PublicationViewItemId, ParentPublicationViewItemId, Title, DefaultDocumentId FROM PublicationViewItem ORDER BY PublicationViewItemId")
        .map_err(e)?;
    let items: Vec<(i64, i64, String, i64)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(-1), r.get::<_, Option<String>>(2)?.unwrap_or_default(), r.get::<_, Option<i64>>(3)?.unwrap_or(-1))))
        .map_err(e)?
        .filter_map(Result::ok)
        .collect();
    let doc_info = |doc: i64| -> (String, String, Option<i64>, Option<String>) {
        let (ctx, title): (String, String) = con
            .query_row("SELECT ContextTitle, Title FROM Document WHERE DocumentId = ?1", [doc], |r| {
                Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, Option<String>>(1)?.unwrap_or_default()))
            })
            .unwrap_or_default();
        let track: Option<i64> = con
            .query_row(
                "SELECT m.Track FROM DocumentMultimedia dm JOIN Multimedia m ON m.MultimediaId = dm.MultimediaId \
                 WHERE dm.DocumentId = ?1 AND m.MimeType LIKE 'video%' AND m.CategoryType = 1 AND m.KeySymbol = ?2 \
                 ORDER BY dm.BeginParagraphOrdinal IS NOT NULL, dm.DocumentMultimediaId LIMIT 1",
                rusqlite::params![doc, sym],
                |r| r.get(0),
            )
            .ok();
        let thumb: Option<String> = con
            .query_row(
                "SELECT m.FilePath FROM DocumentMultimedia dm JOIN Multimedia m ON m.MultimediaId = dm.MultimediaId \
                 WHERE dm.DocumentId = ?1 AND m.MimeType LIKE 'image/%' AND m.CategoryType = 9 LIMIT 1",
                [doc],
                |r| r.get(0),
            )
            .ok();
        let ctx = ctx.replace('\u{a0}', " ");
        let ctx = if ctx.trim() == title.trim() { String::new() } else { ctx };
        (ctx, title, track, thumb)
    };
    fn walk(parent: i64, items: &[(i64, i64, String, i64)], out: &mut Vec<TocItem>, info: &dyn Fn(i64) -> (String, String, Option<i64>, Option<String>)) {
        for (id, _, title, doc) in items.iter().filter(|x| x.1 == parent) {
            let has_children = items.iter().any(|x| x.1 == *id);
            if *doc >= 0 {
                let (context, t, track, thumb) = info(*doc);
                out.push(TocItem::Doc { context, title: if t.is_empty() { title.clone() } else { t }, track, thumb });
            } else if has_children {
                out.push(TocItem::Section(title.replace('\u{a0}', " ")));
            }
            if has_children {
                walk(*id, items, out, info);
            }
        }
    }
    let mut tabs = Vec::new();
    for (id, parent, title, _) in &items {
        if *parent != -1 {
            continue;
        }
        let mut v = Vec::new();
        walk(*id, &items, &mut v, &doc_info);
        if !v.is_empty() {
            tabs.push(TocTab { title: title.clone(), items: v });
        }
    }
    if tabs.is_empty() {
        return Err("A publicação não tem índice.".into());
    }
    Ok(tabs)
}

/// Várias fotos de dentro do .jwpub de uma vez (uma só leitura por pedaços); devolve arquivo → caminho.
pub fn fetch_images(lang: &str, sym: &str, issue: Option<i64>, files: &[String]) -> Vec<(String, PathBuf)> {
    let dir = crate::store::data_dir().join("sinais").join("fotos");
    let dest_of = |file: &str| {
        let safe: String = file.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' { c } else { '_' }).collect();
        dir.join(format!("{sym}_{}_{lang}_{safe}", issue.unwrap_or(0)))
    };
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut missing: Vec<&String> = Vec::new();
    for f in files {
        let d = dest_of(f);
        if d.exists() { out.push((f.clone(), d)) } else { missing.push(f) }
    }
    if missing.is_empty() {
        return out;
    }
    let Ok(db) = ensure_db(lang, sym, issue) else { return out };
    let url = match std::fs::read_to_string(db.with_extension("url")) {
        Ok(u) => u,
        Err(_) => {
            let Some(u) = crate::net::pub_links(lang, sym, issue, "JWPUB").ok().and_then(|l| l.of("JWPUB").first().map(|f| f.url.clone())) else { return out };
            let _ = std::fs::write(db.with_extension("url"), &u);
            u
        }
    };
    let Ok(rr) = RangeReader::open(url.trim()) else { return out };
    let Ok(mut outer) = zip::ZipArchive::new(rr) else { return out };
    let Some((start, len)) = outer.by_name("contents").ok().map(|f| (f.data_start().unwrap_or(0), f.compressed_size())) else { return out };
    let Ok(mut inner) = zip::ZipArchive::new(Slice { inner: outer.into_inner(), start, len, pos: 0 }) else { return out };
    let _ = std::fs::create_dir_all(&dir);
    for f in missing {
        let mut buf = Vec::new();
        if inner.by_name(f).ok().and_then(|mut z| z.read_to_end(&mut buf).ok()).is_some() {
            let d = dest_of(f);
            if std::fs::write(&d, buf).is_ok() {
                out.push((f.clone(), d));
            }
        }
    }
    out
}

/// Referências de cada marcação mostrada (as do servidor), juntando as do banco que começam no mesmo ponto.
pub fn align(markers: &[crate::player::Marker], refs: &[(f32, Vec<Ref>)]) -> Vec<Vec<Ref>> {
    markers
        .iter()
        .map(|m| {
            let mut v: Vec<Ref> = Vec::new();
            for (s, rs) in refs {
                if (s - m.start).abs() <= ALIGN_TOLERANCE_S {
                    for r in rs {
                        if !v.contains(r) {
                            v.push(r.clone());
                        }
                    }
                }
            }
            v
        })
        .collect()
}

/// Diferença aceita entre o início de uma marcação do servidor (ms) e do banco (100 ns): 2,001 × 2,002 s.
pub const ALIGN_TOLERANCE_S: f32 = 0.1;

/// Ponto do vídeo do capítulo onde começa o versículo: a marcação cujo rótulo termina em ":<v>".
pub fn verse_start(markers: &[crate::player::Marker], verse: i64) -> f32 {
    let suf = format!(":{verse}");
    markers.iter().find(|m| m.label.trim_end().ends_with(&suf)).map(|m| m.start).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_da_biblia() {
        assert_eq!(parse_bible_link("jwpub://b/NWTR/26:36:23-26:36:23"), Some((26, 36, 23, None)));
        assert_eq!(parse_bible_link("jwpub://b/NWTR/40:4:8-40:4:9"), Some((40, 4, 8, Some((4, 9)))));
        assert_eq!(bible_label(25, 1, 1, Some((2, 22))), "Lamentações 1:1–2:22");
        assert_eq!(cited_paragraph("w24.08 35:7-9").as_deref(), Some("7"));
        assert_eq!(cited_paragraph("lmd 9:4-4b").as_deref(), Some("4"));
        assert_eq!(cited_paragraph("sjj 28"), None);
        let ls = vec![("Título".to_string(), 0.0), ("§ 7a".to_string(), 5.0), ("§ 7".to_string(), 9.0), ("§ 8a".to_string(), 12.0)];
        assert_eq!(paragraph_marker(&ls, "7"), Some(9.0));
        assert_eq!(paragraph_marker(&ls, "8"), Some(12.0));
        assert_eq!(paragraph_marker(&ls, "9"), None);
        assert_eq!(parse_bible_link("jwpub://b/NWTR/40:4:8-41:1:2"), Some((40, 4, 8, None)));
        assert_eq!(bible_label(26, 36, 23, None), "Ezequiel 36:23");
        assert_eq!(bible_label(40, 4, 8, Some((4, 9))), "Mateus 4:8-9");
    }

    #[test]
    fn alinhar_marcacoes() {
        let m = |s: f32| crate::player::Marker { label: format!("João 3:{}", s as i32), start: s, duration: 1.0 };
        let ms = vec![m(2.001), m(37.3)];
        let r = Ref { label: "x".into(), target: Target::Track { track: 1, start: 0.0 } };
        let refs = vec![(2.002, vec![r.clone()]), (2.002, vec![r.clone()]), (90.0, vec![r.clone()])];
        let a = align(&ms, &refs);
        assert_eq!(a[0].len(), 1);
        assert!(a[1].is_empty());
        assert_eq!(verse_start(&ms, 37), 37.3);
        assert_eq!(verse_start(&ms, 99), 0.0);
    }

    #[test]
    #[ignore]
    fn banco_pela_internet() {
        let dir = std::env::temp_dir().join("biblioteca-sinais-teste");
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join("rr.db");
        if !dest.exists() {
            let links = crate::net::pub_links("LSB", "rr", None, "JWPUB").unwrap();
            let f = links.of("JWPUB")[0].clone();
            extract_db(RangeReader::open(&f.url).unwrap(), &dest).unwrap();
        }
        let r = refs_for(&dest, "rr", 3).unwrap();
        let with: Vec<_> = r.iter().filter(|x| !x.1.is_empty()).collect();
        for (s, rs) in with.iter().take(6) {
            eprintln!("{s:.1}: {:?}", rs.iter().map(|x| (&x.label, &x.target)).collect::<Vec<_>>());
        }
        assert!(with.len() > 5);
    }

    #[test]
    #[ignore]
    fn apostila_pela_internet() {
        let dir = std::env::temp_dir().join("biblioteca-sinais-teste");
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join("mwb202611.db");
        if !dest.exists() {
            let links = crate::net::pub_links("LSB", "mwb", Some(202611), "JWPUB").unwrap();
            let f = links.of("JWPUB")[0].clone();
            extract_db(RangeReader::open(&f.url).unwrap(), &dest).unwrap();
        }
        let mut r = refs_for(&dest, "mwb", 3).unwrap();
        fill_titles("LSB", &mut r);
        for (s, rs) in r.iter().take(14) {
            eprintln!("{s:.1}: {:?}", rs.iter().map(|x| x.label.as_str()).collect::<Vec<_>>());
        }
        assert!(r.iter().any(|x| x.1.iter().any(|r| matches!(r.target, Target::Image { .. }))));
    }
}

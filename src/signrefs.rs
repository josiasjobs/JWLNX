//! Referências dentro das marcações dos vídeos em língua de sinais.
//!
//! O .jwpub de uma publicação em língua de sinais (o mesmo que o app original baixa) traz no banco
//! de dados, fora do texto protegido, a ligação entre o vídeo e o texto:
//! `Multimedia` (vídeo da parte, KeySymbol + Track) → `VideoMarker` (marcações, StartTimeTicks em
//! unidades de 100 ns) → `VideoMarkerParagraphLocation` → `DocumentParagraph` (documento + parágrafo).
//! As referências de um parágrafo saem de `BibleCitation` (→ `Hyperlink.Link` "jwpub://b/NWTR/l:c:v-l:c:v")
//! e de `DocumentInternalLink` (→ `InternalLink`, outro documento da mesma publicação, parágrafo inicial).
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
    Ok(dest)
}

/// "jwpub://b/NWTR/26:36:23-26:36:25" → (livro, capítulo, versículo, último versículo se for o mesmo capítulo).
pub fn parse_bible_link(link: &str) -> Option<(i64, i64, i64, Option<i64>)> {
    let rest = link.rsplit('/').next()?;
    let (a, b) = rest.split_once('-').unwrap_or((rest, rest));
    let p = |s: &str| -> Option<(i64, i64, i64)> {
        let mut it = s.split(':').map(|x| x.parse::<i64>().ok());
        Some((it.next()??, it.next()??, it.next()??))
    };
    let (bk, ch, v) = p(a)?;
    let last = p(b).filter(|&(b2, c2, v2)| b2 == bk && c2 == ch && v2 > v).map(|x| x.2);
    Some((bk, ch, v, last))
}

/// "Ezequiel 36:23" (ou "Ezequiel 36:23-25").
pub fn bible_label(book: i64, chapter: i64, verse: i64, last: Option<i64>) -> String {
    let name = crate::booknames::PT.get((book - 1).max(0) as usize).copied().unwrap_or("?");
    match last {
        Some(l) => format!("{name} {chapter}:{verse}-{l}"),
        None => format!("{name} {chapter}:{verse}"),
    }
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
             WHERE vm.MultimediaId = ?1 ORDER BY vm.StartTimeTicks, vm.VideoMarkerId",
        )
        .map_err(e)?;
    let rows: Vec<(i64, i64, Option<i64>, Option<i64>)> = st
        .query_map([mm], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(e)?
        .filter_map(Result::ok)
        .collect();
    let mut cites = con
        .prepare(
            "SELECT h.Link FROM BibleCitation bc JOIN Hyperlink h ON h.HyperlinkId = bc.HyperlinkId \
             WHERE bc.DocumentId = ?1 AND bc.ParagraphOrdinal = ?2 ORDER BY bc.SortPosition, bc.BibleCitationId",
        )
        .map_err(e)?;
    let mut links = con
        .prepare(
            "SELECT il.Caption, il.MepsDocumentId, il.BeginParagraphOrdinal FROM DocumentInternalLink dil \
             JOIN InternalLink il ON il.InternalLinkId = dil.InternalLinkId \
             WHERE dil.DocumentId = ?1 AND dil.BeginParagraphOrdinal <= ?2 AND dil.EndParagraphOrdinal >= ?2 \
             ORDER BY dil.SortPosition",
        )
        .map_err(e)?;
    // parte (faixa) e início do parágrafo citado de outro documento da publicação
    let mut target_track = con
        .prepare(
            "SELECT m.Track, m.MultimediaId FROM Document d JOIN DocumentMultimedia dm ON dm.DocumentId = d.DocumentId \
             JOIN Multimedia m ON m.MultimediaId = dm.MultimediaId \
             WHERE d.MepsDocumentId = ?1 AND m.KeySymbol = ?2 AND m.MimeType LIKE 'video%' AND m.CategoryType = 1 LIMIT 1",
        )
        .map_err(e)?;
    let mut target_start = con
        .prepare(
            "SELECT MIN(vm.StartTimeTicks) FROM VideoMarker vm JOIN VideoMarkerParagraphLocation l ON l.VideoMarkerId = vm.VideoMarkerId \
             JOIN DocumentParagraph dp ON dp.DocumentParagraphId = l.DocumentParagraphId \
             JOIN Document d ON d.DocumentId = dp.DocumentId \
             WHERE vm.MultimediaId = ?1 AND d.MepsDocumentId = ?2 AND dp.ParagraphIndex = ?3",
        )
        .map_err(e)?;

    let mut out: Vec<(i64, f32, Vec<Ref>)> = Vec::new();
    for (id, ticks, doc, para) in rows {
        if out.last().map(|l| l.0) != Some(id) {
            out.push((id, (ticks as f64 / TICKS_PER_SECOND) as f32, Vec::new()));
        }
        let (Some(doc), Some(para)) = (doc, para) else { continue };
        let refs = &mut out.last_mut().unwrap().2;
        let mut add = |r: Ref| {
            if !refs.iter().any(|x| x.label == r.label) {
                refs.push(r);
            }
        };
        for link in cites.query_map(rusqlite::params![doc, para], |r| r.get::<_, String>(0)).map_err(e)?.filter_map(Result::ok) {
            if let Some((b, c, v, last)) = parse_bible_link(&link) {
                add(Ref { label: bible_label(b, c, v, last), target: Target::Bible { book: b, chapter: c, verse: v } });
            }
        }
        let found: Vec<(String, i64, Option<i64>)> = links
            .query_map(rusqlite::params![doc, para], |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get(1)?, r.get(2)?)))
            .map_err(e)?
            .filter_map(Result::ok)
            .collect();
        for (cap, mdoc, bp) in found {
            let Ok((t, tmm)) = target_track.query_row(rusqlite::params![mdoc, sym], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))) else { continue };
            let start = bp
                .and_then(|bp| target_start.query_row(rusqlite::params![tmm, mdoc, bp], |r| r.get::<_, Option<i64>>(0)).ok().flatten())
                .map(|t| (t as f64 / TICKS_PER_SECOND) as f32)
                .unwrap_or(0.0);
            let label = crate::html::plain(&cap.replace("</span> <span", "</span> — <span"));
            add(Ref { label: label.trim().to_string(), target: Target::Track { track: t, start } });
        }
    }
    Ok(out.into_iter().map(|(_, s, r)| (s, r)).collect())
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
        assert_eq!(parse_bible_link("jwpub://b/NWTR/40:4:8-40:4:9"), Some((40, 4, 8, Some(9))));
        assert_eq!(parse_bible_link("jwpub://b/NWTR/40:4:8-41:1:2"), Some((40, 4, 8, None)));
        assert_eq!(bible_label(26, 36, 23, None), "Ezequiel 36:23");
        assert_eq!(bible_label(40, 4, 8, Some(9)), "Mateus 4:8-9");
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
}

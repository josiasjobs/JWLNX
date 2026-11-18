//! Conversa com os servidores públicos (mesmos endereços que o app original usa; ver MECHANICS.md).

use crate::html;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

/// Servidor do original (a9.a.<init>: "https://app.jw-cdn.org").
pub const HOST: &str = "https://app.jw-cdn.org";
/// org.jw.pubmedia.e$a.c: HOST + "/apis/pub-media/GETPUBMEDIALINKS"
pub const PUB_MEDIA: &str = "https://app.jw-cdn.org/apis/pub-media/GETPUBMEDIALINKS";
/// org.jw.mediator.data.i.q: HOST + "/apis/mediator/v1/categories/"
pub const MEDIATOR: &str = "https://app.jw-cdn.org/apis/mediator/v1/categories/";
pub const CATALOG_MANIFEST: &str = "https://app.jw-cdn.org/catalogs/publications/v4/manifest.json";
pub const CATALOG_BASE: &str = "https://app.jw-cdn.org/catalogs/publications/v4/";

/// O cliente HTTP do app (para outros módulos).
pub fn agent_pub() -> ureq::Agent {
    agent()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .http_status_as_error(false)
        .user_agent("biblioteca-linux/0.1")
        .build()
        .into()
}

pub fn get_text(url: &str) -> Result<String, String> {
    let mut resp = agent().get(url).call().map_err(|e| format!("Sem conexão: {e}"))?;
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    if status >= 400 {
        return Err(format!("Não encontrado no servidor (código {status})"));
    }
    Ok(body)
}

pub fn get_json(url: &str) -> Result<Value, String> {
    let t = get_text(url)?;
    serde_json::from_str(&t).map_err(|e| format!("Resposta inválida: {e}"))
}

/// Baixa um arquivo para `dest`, chamando `progress(baixado, total)`.
pub fn download(url: &str, dest: &Path, progress: &dyn Fn(u64, u64)) -> Result<(), String> {
    download_cancelable(url, dest, progress, &std::sync::atomic::AtomicBool::new(false))
}

/// Mensagem de quando a pessoa cancela um download.
pub const CANCELED: &str = "Download cancelado.";

/// Igual a `download`, parando (e apagando o pedaço baixado) quando `cancel` vira true.
pub fn download_cancelable(url: &str, dest: &Path, progress: &dyn Fn(u64, u64), cancel: &std::sync::atomic::AtomicBool) -> Result<(), String> {
    let resp = agent().get(url).call().map_err(|e| format!("Sem conexão: {e}"))?;
    if resp.status().as_u16() >= 400 {
        return Err(format!("Erro {} ao baixar", resp.status().as_u16()));
    }
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let mut reader = resp.into_body().into_reader();
    if let Some(p) = dest.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let tmp = dest.with_extension("parcial");
    let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            drop(f);
            let _ = std::fs::remove_file(&tmp);
            return Err(CANCELED.into());
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done, total);
    }
    drop(f);
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct PubFile {
    pub format: String,
    pub title: String,
    pub url: String,
    pub size: u64,
    pub track: i64,
    pub label: String,
    pub mime: String,
    /// documento ao qual o arquivo pertence (MepsDocumentId; 0 = nenhum)
    pub docid: i64,
    /// livro da Bíblia (0 = não é da Bíblia); com `track` = capítulo
    pub booknum: i64,
    /// marcações do vídeo (versículos/partes): vêm em `markers.markers` de só alguns arquivos do mesmo vídeo
    pub markers: Vec<crate::player::Marker>,
    /// duração em segundos (0 = não informada)
    pub duration: f32,
}

/// "00:01:02.500" → 62,5 s.
fn hms(s: &str) -> f32 {
    s.split(':').fold(0.0, |acc, p| acc * 60.0 + p.parse::<f32>().unwrap_or(0.0))
}

/// Marcações do servidor; ele repete a mesma marcação uma vez por parágrafo que ela cobre
/// (ex.: "Título" quatro vezes, mepsParagraphId 1 a 4), então as repetidas (mesmo rótulo e início) viram uma só.
fn parse_markers(v: &Value) -> Vec<crate::player::Marker> {
    let mut out: Vec<crate::player::Marker> = Vec::new();
    for m in parse_markers_raw(v) {
        if !out.iter().any(|o| o.label == m.label && (o.start - m.start).abs() < 0.01) {
            out.push(m);
        }
    }
    out
}

fn parse_markers_raw(v: &Value) -> Vec<crate::player::Marker> {
    v["markers"]["markers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let start = hms(m["startTime"].as_str()?);
            Some(crate::player::Marker {
                label: m["label"].as_str().unwrap_or("").to_string(),
                start,
                duration: hms(m["duration"].as_str().unwrap_or("0")),
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct PubLinks {
    pub name: String,
    pub files: Vec<PubFile>,
}

impl PubLinks {
    pub fn of(&self, format: &str) -> Vec<&PubFile> {
        self.files.iter().filter(|f| f.format == format).collect()
    }
    /// O arquivo inteiro de um formato (ignora o "baixar tudo" em ZIP).
    pub fn main(&self, format: &str) -> Option<&PubFile> {
        self.of(format).into_iter().find(|f| !f.url.ends_with(".zip"))
    }
    pub fn formats(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for f in &self.files {
            if !v.contains(&f.format) {
                v.push(f.format.clone());
            }
        }
        v
    }
}

/// Arquivos de uma mídia citada (lank): por símbolo [+ edição] + faixa, ou por documento + faixa.
pub fn media_links(lang: &str, pub_sym: Option<&str>, docid: Option<i64>, issue: Option<i64>, track: Option<i64>, formats: &str) -> Result<PubLinks, String> {
    match (pub_sym, docid) {
        (Some(p), _) => pub_links_inner(lang, p, issue, track, formats),
        (None, Some(d)) => pub_links_inner(lang, &format!("&docid={d}"), None, track, formats),
        _ => Err("Mídia não identificada.".into()),
    }
}

/// Áudio (MP3) de um documento ou capítulo aberto: na Bíblia, o arquivo com `booknum` = livro e
/// `track` = capítulo; nas outras publicações, o arquivo com `docid` = MepsDocumentId.
pub fn audio_for<'a>(links: &'a PubLinks, doc_id: Option<i64>, book: Option<i64>, chapter: Option<i64>) -> Option<&'a PubFile> {
    let mp3 = links.of("MP3").into_iter().filter(|f| !f.url.ends_with(".zip"));
    match (book, chapter, doc_id) {
        (Some(b), Some(c), _) => mp3.into_iter().find(|f| f.booknum == b && f.track == c),
        (_, _, Some(d)) if d > 0 => mp3.into_iter().find(|f| f.docid == d),
        _ => None,
    }
}

pub fn pub_links(lang: &str, pub_sym: &str, issue: Option<i64>, formats: &str) -> Result<PubLinks, String> {
    pub_links_inner(lang, pub_sym, issue, None, formats)
}

fn pub_links_inner(lang: &str, pub_sym: &str, issue: Option<i64>, track: Option<i64>, formats: &str) -> Result<PubLinks, String> {
    // txtCMSLang só vai quando o idioma é "univ" ou vazio (org.jw.pubmedia.e$a.c)
    let pub_part = if pub_sym.starts_with('&') { pub_sym[1..].to_string() } else { format!("pub={pub_sym}") };
    let mut url = format!("{PUB_MEDIA}?output=json&{pub_part}&fileformat={}&alllangs=0&langwritten={lang}", formats);
    if lang.is_empty() || lang.eq_ignore_ascii_case("univ") {
        url.push_str(&format!("&txtCMSLang={lang}"));
    }
    if let Some(i) = issue {
        if i > 0 {
            url.push_str(&format!("&issue={i}"));
        }
    }
    if let Some(t) = track {
        url.push_str(&format!("&track={t}"));
    }
    let v = get_json(&url)?;
    let mut out = PubLinks { name: html::plain(v["pubName"].as_str().unwrap_or(pub_sym)), files: Vec::new() };
    if let Some(map) = v["files"][lang].as_object() {
        for (fmt, arr) in map {
            for f in arr.as_array().into_iter().flatten() {
                out.files.push(PubFile {
                    format: fmt.clone(),
                    title: html::plain(f["title"].as_str().unwrap_or("")),
                    url: f["file"]["url"].as_str().unwrap_or("").to_string(),
                    size: f["filesize"].as_u64().unwrap_or(0),
                    track: f["track"].as_i64().unwrap_or(0),
                    label: f["label"].as_str().unwrap_or("").to_string(),
                    mime: f["mimetype"].as_str().unwrap_or("").to_string(),
                    docid: f["docid"].as_i64().unwrap_or(0),
                    booknum: f["booknum"].as_i64().unwrap_or(0),
                    markers: parse_markers(f),
                    duration: f["duration"].as_f64().unwrap_or(0.0) as f32,
                });
            }
        }
    }
    if out.files.is_empty() {
        return Err("Esta publicação não tem arquivos neste idioma.".into());
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct MediaItem {
    pub title: String,
    pub duration: String,
    pub published: String,
    pub files: Vec<(String, String, u64)>, // (rótulo, endereço, tamanho)
    /// miniatura: horizontal (lsr) para vídeo, quadrada (sqr) para áudio
    pub image: String,
}

#[derive(Clone, Debug, Default)]
pub struct Category {
    pub key: String,
    pub name: String,
    pub description: String,
    pub subcats: Vec<(String, String)>,
    /// imagens de cada subcategoria, na mesma ordem: (larga "wss", panorâmica "pnr")
    pub sub_images: Vec<(String, String)>,
    pub media: Vec<MediaItem>,
}

/// Primeiro endereço de imagem de um tipo (ex.: "wss") nos tamanhos dados, em ordem de preferência.
fn image_of(images: &Value, kind: &str, sizes: &[&str]) -> String {
    sizes.iter().find_map(|s| images[kind][*s].as_str()).unwrap_or("").to_string()
}

fn media_items(arr: &Value) -> Vec<MediaItem> {
    let mut out = Vec::new();
    for m in arr.as_array().into_iter().flatten() {
        let mut files: Vec<(String, String, u64)> = Vec::new();
        for f in m["files"].as_array().into_iter().flatten() {
            let url = f["progressiveDownloadURL"].as_str().unwrap_or("").to_string();
            if url.is_empty() {
                continue;
            }
            let label = f["label"].as_str().unwrap_or("").to_string();
            let label = if label.is_empty() { "MP3".to_string() } else { label };
            files.push((label, url, f["filesize"].as_u64().unwrap_or(0)));
        }
        out.push(MediaItem {
            title: m["title"].as_str().unwrap_or("").to_string(),
            duration: m["durationFormattedMinSec"].as_str().unwrap_or("").to_string(),
            published: m["firstPublished"].as_str().unwrap_or("").chars().take(10).collect(),
            files,
            image: {
                let im = &m["images"];
                let v = image_of(im, "lsr", &["sm", "md", "xs", "lg"]);
                let v = if v.is_empty() { image_of(im, "wss", &["sm", "md", "lg"]) } else { v };
                if v.is_empty() { image_of(im, "sqr", &["md", "sm", "lg"]) } else { v }
            },
        });
    }
    out
}

pub fn category(lang: &str, key: &str) -> Result<Category, String> {
    // detailed=0 já traz as subcategorias com imagens e os vídeos com arquivos; detailed=1 junta todos os
    // vídeos de todas as subcategorias e pode levar quase um minuto na primeira vez
    let v = get_json(&format!("{MEDIATOR}{lang}/{key}?detailed=0&clientType=www"))?;
    let c = &v["category"];
    let mut out = Category {
        key: c["key"].as_str().unwrap_or(key).to_string(),
        name: c["name"].as_str().unwrap_or(key).to_string(),
        description: c["description"].as_str().unwrap_or("").to_string(),
        subcats: Vec::new(),
        sub_images: Vec::new(),
        media: media_items(&c["media"]),
    };
    for s in c["subcategories"].as_array().into_iter().flatten() {
        out.subcats.push((
            s["key"].as_str().unwrap_or("").to_string(),
            s["name"].as_str().unwrap_or("").to_string(),
        ));
        out.sub_images.push((image_of(&s["images"], "wss", &["sm", "md", "lg"]), image_of(&s["images"], "pnr", &["lg", "md", "sm"])));
    }
    Ok(out)
}

/// Catálogo de mídia do original: `https://app.jw-cdn.org/catalogs/media/<idioma>.json.gz` (uma linha JSON por
/// registro: category, media-item…; `org.jw.mediator.data.i.r()` + `languages.json.gz`/`<idioma>.json.gz`). Daqui sai a
/// lista de categorias de uma raiz (ex.: "Audio", com 20 categorias e imagens quadradas `sqs`); o conteúdo de cada
/// categoria continua vindo de `category`. Guardado em `cache` e baixado de novo depois de 24 h.
pub fn media_catalog_category(lang: &str, key: &str, cache: &Path) -> Result<Category, String> {
    use std::io::BufRead;
    let file = cache.join(format!("catalogo-{lang}.json.gz"));
    let old = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().map(|e| e.as_secs() > MEDIA_CATALOG_MAX_AGE_S).unwrap_or(true))
        .unwrap_or(true);
    if old {
        download(&format!("{HOST}/catalogs/media/{lang}.json.gz"), &file, &|_, _| {})?;
    }
    let f = std::fs::File::open(&file).map_err(|e| e.to_string())?;
    let rd = std::io::BufReader::new(flate2::read::GzDecoder::new(f));
    for line in rd.lines() {
        let line = line.map_err(|e| format!("Catálogo de mídia corrompido: {e}"))?;
        if !line.contains("\"type\":\"category\"") {
            continue;
        }
        let v: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        let c = &v["o"];
        if c["key"].as_str() != Some(key) {
            continue;
        }
        let mut out = Category {
            key: key.to_string(),
            name: c["name"].as_str().unwrap_or(key).to_string(),
            ..Default::default()
        };
        for s in c["subcategories"].as_array().into_iter().flatten() {
            out.subcats.push((s["key"].as_str().unwrap_or("").to_string(), s["name"].as_str().unwrap_or("").to_string()));
            // (quadrada "sqs", panorâmica "pnr")
            out.sub_images.push((image_of(&s["images"], "sqs", &["md", "sm", "lg"]), image_of(&s["images"], "pnr", &["sm", "md", "lg"])));
        }
        return Ok(out);
    }
    Err(format!("A categoria {key} não está no catálogo de mídia."))
}

/// Idade máxima do catálogo de mídia guardado (escolha deste app).
pub const MEDIA_CATALOG_MAX_AGE_S: u64 = 24 * 3600;

/// Lista do "Assistir agora" (como o original: `/apis/mediator/v1/watch-now/<idioma>/?clientType=jwlibrary`,
/// `org.jw.mediator.data.i.s()` + método da linha 1756), na ordem em que vem.
pub fn watch_now(lang: &str) -> Result<Vec<MediaItem>, String> {
    let v = get_json(&format!("{}{lang}/?clientType=jwlibrary", MEDIATOR.replace("/categories/", "/watch-now/")))?;
    Ok(media_items(&v["media"]))
}

/// Baixa o catálogo de publicações (manifest → catalog.db.gz) e o descompacta.
pub fn update_catalog(dest: &Path, progress: &dyn Fn(u64, u64)) -> Result<(), String> {
    let m = get_json(CATALOG_MANIFEST)?;
    let cur = m["current"].as_str().ok_or("Catálogo indisponível")?;
    let gz = dest.with_extension("db.gz");
    download(&format!("{CATALOG_BASE}{cur}/catalog.db.gz"), &gz, progress)?;
    let f = std::fs::File::open(&gz).map_err(|e| e.to_string())?;
    let mut dec = flate2::read::GzDecoder::new(f);
    let tmp = dest.with_extension("novo");
    let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    std::io::copy(&mut dec, &mut out).map_err(|e| format!("Catálogo corrompido: {e}"))?;
    drop(out);
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&gz);
    Ok(())
}

/// Abre um vídeo/áudio/PDF no programa do sistema.
pub fn open_external(target: &str) {
    let players = ["vlc", "totem", "celluloid", "mpv"];
    let is_media = [".mp4", ".m4v", ".mp3", ".m4a"].iter().any(|e| target.to_lowercase().ends_with(e));
    if is_media {
        for p in players {
            if which(p) {
                let _ = std::process::Command::new(p).arg(target).spawn();
                return;
            }
        }
    }
    let _ = std::process::Command::new("xdg-open").arg(target).spawn();
}

fn which(prog: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
        .unwrap_or(false)
}

/// Abre no reprodutor do sistema (opção "↗" do reprodutor interno).
pub fn open_external_player(target: &str) {
    open_external(target)
}

/// É um arquivo/endereço de áudio ou vídeo?
pub fn is_media(target: &str) -> bool {
    let t = target.to_lowercase();
    [".mp4", ".m4v", ".mp3", ".m4a", ".aac", ".ogg", ".webm"].iter().any(|e| t.split('?').next().unwrap_or("").ends_with(e))
}

/// É vídeo (e não só áudio)?
pub fn is_video(target: &str) -> bool {
    let t = target.to_lowercase();
    [".mp4", ".m4v", ".webm"].iter().any(|e| t.split('?').next().unwrap_or("").ends_with(e))
}

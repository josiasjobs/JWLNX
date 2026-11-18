//! A janela: barra lateral com as seções e o conteúdo de cada uma.

use crate::catalog::{self, Catalog, PubRow};
use crate::doc::Document;
use crate::epub::Epub;
use crate::jwpub::JwPub;
use crate::meetings;
use crate::net::{self, Category, PubLinks};
use crate::reader::{self, NoteEdit, Reader, ReaderAction, RefAction, RefView};
use crate::refs::{self, Ref};
use crate::rtf;
use crate::store::{self, Settings};
use crate::theme;
use crate::userdata::{self, Loc, UserData};
use chrono::{Datelike, Duration, NaiveDate};
use eframe::egui::{self, Align, Color32, FontId, RichText, Sense};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq)]
pub enum Section {
    Home,
    Bible,
    Publications,
    Media,
    Meetings,
    Study,
    Search,
    Settings,
}

/// Faixa de navegação à esquerda, como no original: Início, Bíblia, Biblioteca, Reuniões, Estudo pessoal
/// (Vídeo e Áudio ficam em abas da Biblioteca; Pesquisa e Configurações nos ícones do cabeçalho).
const SECTIONS: [(Section, &str, &str); 5] = [
    (Section::Home, "🏠", "Início"),
    (Section::Bible, "📖", "Bíblia"),
    (Section::Publications, "📚", "Biblioteca"),
    (Section::Meetings, "👥", "Reuniões"),
    (Section::Study, "📝", "Estudo pessoal"),
];

/// Abas da Biblioteca (como no original: PUBLICAÇÕES, VÍDEO, ÁUDIO, BAIXADOS).
const LIB_TABS: [&str; 4] = ["PUBLICAÇÕES", "VÍDEO", "ÁUDIO", "BAIXADOS"];
const STUDY_TABS: [&str; 4] = ["NOTAS", "ETIQUETAS", "FAVORITOS", "BACKUP"];

/// Uma publicação baixada neste computador.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct LocalPub {
    pub lang: String,
    pub sym: String,
    pub issue: i64,
    pub title: String,
    pub file: String,
    pub format: String,
}

#[derive(Clone)]
enum Purpose {
    Bible,
    Pub(LocalPub),
}

enum Msg {
    Progress { key: String, done: u64, total: u64 },
    Done { key: String },
    Error { key: String, msg: String },
    Catalog,
    Links { key: String, res: Result<PubLinks, String> },
    /// .jwpub da edição da reunião baixado (ou o erro)
    MeetingJwpub { res: Result<LocalPub, String> },
    /// partes em vídeo de uma publicação em língua de sinais (chave = símbolo:edição)
    SignParts { key: String, res: Result<Vec<SignPart>, String> },
    /// índice da publicação em sinais (abas, separações, capítulos) e as capas já baixadas
    SignToc { key: String, res: Result<Vec<crate::signrefs::TocTab>, String> },
    SignThumbs { key: String, files: Vec<(String, std::path::PathBuf)> },
    /// referências das marcações do vídeo `src` (do banco do .jwpub em sinais)
    SignRefs { src: String, refs: Vec<(f32, Vec<crate::signrefs::Ref>)> },
    /// vídeo de uma referência pronto para tocar (capítulo da Bíblia em sinais, no versículo)
    RefVideo { res: Result<(String, String, Vec<crate::player::Marker>, f32), String>, ctx: Option<SignCtx> },
    /// foto citada numa marcação, já baixada do .jwpub: (arquivo, descrição)
    RefImage { res: Result<(std::path::PathBuf, String), String> },
    /// vídeo da reunião (língua de sinais)
    MeetingVideo { key: String, files: Vec<(String, String, u64)>, markers: Vec<crate::player::Marker>, title: String },
    /// vídeos de um livro da Bíblia em língua de sinais
    SignBook { book: i64, res: Result<Vec<(i64, Vec<(String, String, u64)>, Vec<crate::player::Marker>)>, String> },
    /// arquivos de áudio de uma publicação (None = não tem ou não deu para saber)
    AudioLinks { key: String, links: Option<PubLinks> },
    Downloaded { local: LocalPub, then_open: bool },
    Epub { purpose: Purpose, res: Result<Arc<Epub>, String> },
    Daily { date: NaiveDate, res: Result<Document, String> },
    Meeting { key: String, res: Result<(Document, Loc), String> },
    OpenText { doc: Document, loc: Loc },
    Play { src: String, title: String },
    Jwpub { res: Result<Arc<JwPub>, String> },
    JwpubText { dir: PathBuf, index: usize, res: Result<Document, String> },
    RefReady { token: u64, view: RefView },
    Registered { local: LocalPub },
    Category { res: Result<Category, String>, push: bool },
}

// Abas VÍDEO/ÁUDIO, medidas nas fotos da versão Windows (escala 1,25): blocos 441×125 px → ~100 pt de altura,
// espaço de 5 px entre eles, fundo dos blocos de vídeo #1c1a1c, dos de áudio #fcfbfd com texto #4b4a4c,
// botão "Assistir agora" #805daa.
const MEDIA_TILE_H: f32 = 100.0;
const MEDIA_TILE_MIN: f32 = 260.0;
const MEDIA_GAP: f32 = 5.0;
const VIDEO_TILE_BG: Color32 = Color32::from_rgb(0x1c, 0x1a, 0x1c);
const AUDIO_TILE_BG: Color32 = Color32::from_rgb(0xfc, 0xfb, 0xfd);
const AUDIO_TILE_TEXT: Color32 = Color32::from_rgb(0x4b, 0x4a, 0x4c);
const WATCH_NOW: Color32 = Color32::from_rgb(0x80, 0x5d, 0xaa);

/// Uma parte em vídeo de uma publicação em língua de sinais: faixa, título, arquivos (qualidade, endereço, tamanho)
/// e marcações.
/// Vídeo em língua de sinais tocando agora, com a origem dele (para ler as referências das marcações):
/// (idioma, símbolo, edição, faixa).
type SignCtx = (String, String, Option<i64>, i64);

/// Vídeo deixado para trás ao abrir uma referência: (endereço, título, marcações, referências, ponto, origem).
type BackEntry = (String, String, Vec<crate::player::Marker>, Vec<Vec<crate::signrefs::Ref>>, f32, Option<SignCtx>);

/// Parte em vídeo de uma publicação em sinais: (faixa, título, arquivos (resolução, endereço, tamanho), marcações, duração s).
type SignPart = (i64, String, Vec<(String, String, u64)>, Vec<crate::player::Marker>, f32);

/// O que foi feito num cartão de publicação.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Tap {
    None,
    /// clique: abrir (ou baixar o .jwpub, se ainda não tem)
    Open,
    /// clique direito: mais opções (formatos, áudio, favoritos)
    More,
}

struct Job {
    label: String,
    done: u64,
    total: u64,
}

struct Detail {
    row: PubRow,
    links: Option<Result<PubLinks, String>>,
}

pub struct App {
    ctx: egui::Context,
    settings: Settings,
    ud: UserData,
    catalog: Option<Catalog>,
    section: Section,
    reader: Option<Reader>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    jobs: HashMap<String, Job>,
    test_heard: bool,
    /// áudios por publicação (e por livro, na Bíblia), já perguntados ao servidor
    audio_links: HashMap<String, Option<PubLinks>>,
    /// sinal de cancelar de cada download de publicação em andamento
    cancels: HashMap<String, Arc<std::sync::atomic::AtomicBool>>,
    toast: Option<(String, f64)>,
    local: Vec<LocalPub>,
    // início
    day: NaiveDate,
    daily: Option<(NaiveDate, Result<Document, String>)>,
    // bíblia
    bible: Option<Arc<Epub>>,
    bible_book: Option<usize>,
    // publicações
    pub_cat: i64,
    pub_rows: Option<(i64, i64, Vec<PubRow>)>,
    pub_filter: String,
    detail: Option<Detail>,
    // mídia
    media: Vec<Category>,
    // reuniões
    week: NaiveDate,
    meet_tab: usize,
    meet: HashMap<String, Result<(Document, Loc), String>>,
    // estudo pessoal
    study_tab: usize,
    note_query: String,
    tag_filter: Option<i64>,
    new_tag: String,
    note_edit: Option<NoteEdit>,
    // pesquisa
    search_q: String,
    search_results: Vec<PubRow>,
    search_notes: Vec<userdata::Note>,
    // foto da tela
    shot: Option<PathBuf>,
    frames: u32,
    shot_sent: bool,
    shot_done: Arc<Mutex<bool>>,
    pending_chapter: Option<(usize, usize)>,
    pending_doc: Option<usize>,
    /// reunião sendo aberta pelo .jwpub: a data da semana (AAAAMMDD) e o texto simples para o caso de falhar
    pending_meeting_date: Option<i64>,
    /// seletor de idioma: só línguas de sinais
    lang_sign_only: bool,
    /// Bíblia em língua de sinais: vídeos de cada livro (número do livro → capítulos com seus arquivos)
    sign_autoplay: Option<i64>,
    /// publicação aberta em língua de sinais (na própria aba): a publicação e as partes em vídeo
    sign_pub: Option<(PubRow, Option<Result<Vec<SignPart>, String>>)>,
    /// origem do vídeo em sinais que está tocando e a pilha de vídeos para o botão Voltar
    sign_ctx: Option<SignCtx>,
    video_back: Vec<BackEntry>,
    /// índice da publicação em sinais aberta: (chave, índice), aba escolhida e capas (arquivo → caminho)
    sign_toc: Option<(String, Option<Result<Vec<crate::signrefs::TocTab>, String>>)>,
    sign_tab: usize,
    sign_thumbs: HashMap<String, std::path::PathBuf>,
    /// foto de uma referência aberta por cima do vídeo (que fica pausado): arquivo e descrição
    ref_image: Option<(std::path::PathBuf, String)>,
    ref_image_view: crate::player::ImageViewState,
    ref_textures: HashMap<std::path::PathBuf, Option<egui::TextureHandle>>,
    /// reuniões em língua de sinais: vídeo da semana (chave "símbolo:edição:faixa" → arquivos, marcações, título)
    meet_video: HashMap<String, (Vec<(String, String, u64)>, Vec<crate::player::Marker>, String)>,
    sign_bible: HashMap<i64, Result<Vec<(i64, Vec<(String, String, u64)>, Vec<crate::player::Marker>)>, String>>,
    test_meeting_done: bool,
    meeting_fallback: Option<(Document, Loc)>,
    ref_token: u64,
    /// ao abrir uma publicação por referência: página e parágrafo de início
    pending_href: Option<(String, Option<u32>)>,
    pending_follow: Option<usize>,
    /// última referência bíblica aberta sem a Bíblia (é refeita quando a Bíblia abrir)
    bible_ref_waiting: Option<String>,
    player: crate::player::Player,
    images: crate::images::Images,
    rail_open: bool,
    lib_tab: usize,
    /// Kit de Ensino e Novidades do catálogo, por idioma
    home_lists: Option<(i64, Vec<PubRow>, Vec<PubRow>)>,
    lang_filter: String,
}

fn index_path() -> PathBuf {
    store::pubs_dir().join("index.json")
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<PathBuf>, start: &str, read: Option<(usize, usize)>, open_file: Option<String>, open_doc: Option<usize>) -> Self {
        let mut settings = Settings::load();
        // teste: usar outro idioma só nesta execução (não é gravado) e já filtrar a lista de idiomas
        if let Ok(l) = std::env::var("BIBLIOTECA_TESTE_IDIOMA") {
            settings.lang = l;
        }
        theme::install_fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx, settings.dark);
        let ud = UserData::open(&store::userdata_path())
            .or_else(|_| UserData::open(&std::env::temp_dir().join("biblioteca-userData.db")))
            .expect("não foi possível criar o banco de dados do usuário");
        let (tx, rx) = channel();
        let local: Vec<LocalPub> = std::fs::read_to_string(index_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut app = App {
            ctx: cc.egui_ctx.clone(),
            catalog: Catalog::open(&store::catalog_path()),
            settings,
            ud,
            section: Section::Home,
            reader: None,
            tx,
            rx,
            jobs: HashMap::new(),
            test_heard: false,
            audio_links: HashMap::new(),
            cancels: HashMap::new(),
            toast: None,
            local,
            day: today(),
            daily: None,
            bible: None,
            bible_book: None,
            pub_cat: 0,
            pub_rows: None,
            pub_filter: String::new(),
            detail: None,
            media: Vec::new(),
            week: meetings::monday_of(today()),
            meet_tab: 0,
            meet: HashMap::new(),
            study_tab: 0,
            note_query: String::new(),
            tag_filter: None,
            new_tag: String::new(),
            note_edit: None,
            search_q: String::new(),
            search_results: Vec::new(),
            search_notes: Vec::new(),
            shot,
            frames: 0,
            shot_sent: false,
            shot_done: Arc::new(Mutex::new(false)),
            pending_chapter: read,
            pending_doc: open_doc,
            pending_meeting_date: None,
            lang_sign_only: std::env::var("BIBLIOTECA_TESTE_SO_SINAIS").is_ok(),
            sign_bible: HashMap::new(),
            sign_autoplay: None,
            sign_pub: None,
            sign_ctx: None,
            video_back: Vec::new(),
            sign_toc: None,
            sign_tab: 0,
            sign_thumbs: HashMap::new(),
            ref_image: None,
            ref_image_view: Default::default(),
            ref_textures: HashMap::new(),
            meet_video: HashMap::new(),
            test_meeting_done: false,
            meeting_fallback: None,
            ref_token: 0,
            pending_href: None,
            pending_follow: None,
            bible_ref_waiting: None,
            player: crate::player::Player::default(),
            images: crate::images::Images::default(),
            rail_open: false,
            lib_tab: 0,
            home_lists: None,
            lang_filter: String::new(),
        };
        app.local.retain(|l| std::path::Path::new(&l.file).exists());
        app.open_bible_if_local();
        app.load_daily(app.day);
        app.section = match start {
            "biblia" | "bible" => Section::Bible,
            "publicacoes" | "publications" => Section::Publications,
            "midia" | "media" | "video" | "audio" => Section::Media,
            "reunioes" | "meetings" => Section::Meetings,
            "estudo" | "study" => Section::Study,
            "pesquisa" | "search" => Section::Search,
            "configuracoes" | "settings" => Section::Settings,
            _ => Section::Home,
        };
        if app.section == Section::Meetings {
            app.load_meeting(0);
        }
        if app.section == Section::Media {
            // abas VÍDEO (1) e ÁUDIO (2) da Biblioteca
            app.lib_tab = if start == "audio" { 2 } else { 1 };
        }
        if let Some(f) = open_file {
            app.open_file(PathBuf::from(f));
        }
        if app.section == Section::Media {
            app.load_category(if app.lib_tab == 2 { "Audio" } else { "VideoOnDemand" }, false);
        }
        if app.section == Section::Publications && app.catalog.is_some() {
            app.pub_cat = 2;
        }
        app
    }

    /// Toca áudio/vídeo dentro do app (VLC embutido); sem VLC, abre no reprodutor do sistema.
    pub fn play_media(&mut self, src: &str, title: &str) {
        self.video_back.clear();
        self.sign_ctx = None;
        let ctx = self.ctx.clone();
        let video = net::is_video(src);
        let rate = if video { self.settings.video_speed } else { self.settings.audio_speed };
        if let Err(e) = self.player.play(&ctx, src, title, video, rate) {
            self.notify(format!("{e} Abrindo no reprodutor do sistema."));
            net::open_external(src);
        }
    }

    /// Toca sem esquecer a pilha do Voltar (referências e volta), começando em `start`.
    fn play_keep(&mut self, src: &str, title: &str, markers: Vec<crate::player::Marker>, refs: Vec<Vec<crate::signrefs::Ref>>, start: f32, ctx: Option<SignCtx>) {
        let rate = self.settings.video_speed;
        if let Err(e) = self.player.play(&self.ctx.clone(), src, title, true, rate) {
            self.notify(e);
            return;
        }
        self.player.markers = markers;
        self.player.marker_refs = refs;
        if start > 0.05 {
            self.player.pending_seek = Some(start);
        }
        self.sign_ctx = ctx.clone();
        if let Some(c) = ctx {
            if self.player.marker_refs.is_empty() {
                self.load_sign_refs(c);
            }
        }
    }

    /// Lê (em segundo plano) as referências das marcações do vídeo em sinais que está tocando.
    fn load_sign_refs(&mut self, c: SignCtx) {
        let src = self.player.source.clone();
        let (lang, sym, issue, track) = c;
        self.spawn(&format!("sinais-refs:{src}"), "Lendo as referências do vídeo", move |tx, _| {
            // sem banco ou sem referências: as marcações ficam sem a seta, sem aviso
            if let Ok(db) = crate::signrefs::ensure_db(&lang, &sym, issue) {
                if let Ok(mut refs) = crate::signrefs::refs_for(&db, &sym, track) {
                    crate::signrefs::fill_titles(&lang, &mut refs);
                    let _ = tx.send(Msg::SignRefs { src, refs });
                }
            }
            Ok(())
        });
    }

    /// Clique numa referência da lista lateral: guarda o vídeo atual (para o Voltar) e abre o citado no ponto exato.
    fn open_sign_ref(&mut self, rf: crate::signrefs::Ref) {
        let pos = self.player.times().0;
        self.video_back.push((
            self.player.source.clone(),
            self.player.title.clone(),
            self.player.markers.clone(),
            self.player.marker_refs.clone(),
            pos,
            self.sign_ctx.clone(),
        ));
        let lang = self.lang();
        let pref = self.settings.video_res.clone();
        match rf.target {
            crate::signrefs::Target::Track { track, start } => {
                let part = self.sign_pub.as_ref().and_then(|(_, p)| p.as_ref()).and_then(|p| p.as_ref().ok()).and_then(|l| l.iter().find(|p| p.0 == track).cloned());
                let ctx = self.sign_ctx.clone().map(|(l, s, i, _)| (l, s, i, track));
                match part {
                    Some((_, title, files, marks, _)) => {
                        if let Some(f) = files.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| files.last()) {
                            self.play_keep(&f.1, &title, marks, Vec::new(), start, ctx);
                        }
                    }
                    None => {
                        // fora da lista aberta (ex.: reunião): busca a parte no servidor
                        let Some((l, s, i, t)) = ctx else {
                            self.video_back.pop();
                            return;
                        };
                        let ctx2 = (l.clone(), s.clone(), i, t);
                        self.spawn(&format!("ref-parte:{s}:{t}"), "Abrindo a referência", move |tx, _| {
                            let res = net::media_links(&l, Some(&s), None, i, Some(t), "MP4").and_then(|links| {
                                let files = links.of("MP4");
                                let f = files.iter().find(|f| f.label.eq_ignore_ascii_case(&pref)).or_else(|| files.last()).ok_or("Esta parte não tem vídeo.")?;
                                let marks = files.iter().find(|f| !f.markers.is_empty()).map(|f| f.markers.clone()).unwrap_or_default();
                                Ok((f.url.clone(), f.title.clone(), marks, start))
                            });
                            let _ = tx.send(Msg::RefVideo { res, ctx: None });
                            let _ = ctx2;
                            Ok(())
                        });
                    }
                }
            }
            crate::signrefs::Target::Image { file, caption } => {
                // a foto não troca de vídeo: não entra na pilha do Voltar
                self.video_back.pop();
                let Some((l, s, i, _)) = self.sign_ctx.clone() else { return };
                self.spawn(&format!("ref-foto:{s}:{file}"), "Abrindo a foto", move |tx, _| {
                    let res = crate::signrefs::fetch_image(&l, &s, i, &file).map(|p| (p, caption));
                    let _ = tx.send(Msg::RefImage { res });
                    Ok(())
                });
            }
            crate::signrefs::Target::Media { sym, track, issue, start, para } => {
                let label = rf.label.clone();
                let ctx: SignCtx = (lang.clone(), sym.clone(), (issue > 0).then_some(issue), track);
                self.spawn(&format!("ref-midia:{sym}:{issue}:{track}"), "Abrindo a referência", move |tx, _| {
                    let res = net::media_links(&lang, Some(&sym), None, (issue > 0).then_some(issue), Some(track), "MP4").and_then(|links| {
                        let files: Vec<_> = links.of("MP4").into_iter().filter(|f| !f.url.ends_with(".zip")).collect();
                        let f = files
                            .iter()
                            .find(|f| f.label.eq_ignore_ascii_case(&pref))
                            .or_else(|| files.last())
                            .ok_or_else(|| format!("{label}: ainda sem vídeo nesta língua de sinais."))?;
                        let marks = files.iter().find(|f| !f.markers.is_empty()).map(|f| f.markers.clone()).unwrap_or_default();
                        let at = if start > 0.05 {
                            start
                        } else {
                            let labels: Vec<(String, f32)> = marks.iter().map(|m| (m.label.clone(), m.start)).collect();
                            para.as_deref().and_then(|p| crate::signrefs::paragraph_marker(&labels, p)).unwrap_or(0.0)
                        };
                        Ok((f.url.clone(), f.title.clone(), marks, at))
                    });
                    let _ = tx.send(Msg::RefVideo { res, ctx: Some(ctx) });
                    Ok(())
                });
            }
            crate::signrefs::Target::Bible { book, chapter, verse } => {
                let label = rf.label.clone();
                self.spawn(&format!("ref-biblia:{book}:{chapter}:{verse}"), "Abrindo o versículo", move |tx, _| {
                    let res = net::media_links(&lang, Some(&format!("nwt&booknum={book}")), None, None, Some(chapter), "MP4").and_then(|links| {
                        let files: Vec<_> = links.of("MP4").into_iter().filter(|f| f.booknum == book && f.track == chapter && !f.url.ends_with(".zip")).collect();
                        let f = files
                            .iter()
                            .find(|f| f.label.eq_ignore_ascii_case(&pref))
                            .or_else(|| files.last())
                            .ok_or_else(|| format!("{label} ainda não tem vídeo nesta língua de sinais."))?;
                        let marks = files.iter().find(|f| !f.markers.is_empty()).map(|f| f.markers.clone()).unwrap_or_default();
                        let start = crate::signrefs::verse_start(&marks, verse);
                        Ok((f.url.clone(), format!("{} {chapter}", crate::booknames::PT[(book - 1).clamp(0, 65) as usize]), marks, start))
                    });
                    let _ = tx.send(Msg::RefVideo { res, ctx: None });
                    Ok(())
                });
            }
        }
    }

    /// Botão Voltar do vídeo: o anterior, no ponto em que parou.
    fn video_go_back(&mut self) {
        if let Some((src, title, markers, refs, pos, ctx)) = self.video_back.pop() {
            self.play_keep(&src, &title, markers, refs, pos, ctx);
            // volta parado no ponto em que estava; a pessoa decide quando continuar
            self.player.pause_when_ready = true;
        }
    }

    pub fn set_follow(&mut self, n: Option<usize>) {
        self.pending_follow = n;
    }

    fn lang(&self) -> String {
        self.settings.lang.clone()
    }
    fn meps(&self) -> i64 {
        store::meps_for(&self.settings.lang)
    }

    /// Idioma das consultas ao catálogo de publicações: o próprio, ou, numa língua de sinais, o idioma escrito
    /// associado a ela (`Language.AssociatedTextLanguageId`; LSB → português). As publicações são as mesmas; o
    /// clique abre a versão em vídeo na língua de sinais.
    fn catalog_meps(&self) -> i64 {
        store::meps_for(&store::text_language(&self.settings.lang))
    }

    fn notify(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), self.ctx.input(|i| i.time) + 4.0));
    }

    fn save_index(&self) {
        if let Ok(s) = serde_json::to_string_pretty(&self.local) {
            let _ = std::fs::write(index_path(), s);
        }
    }

    /// Roda um trabalho demorado em outra linha de execução.
    fn spawn<F>(&mut self, key: &str, label: &str, f: F)
    where
        F: FnOnce(&Sender<Msg>, &dyn Fn(u64, u64)) -> Result<(), String> + Send + 'static,
    {
        if self.jobs.contains_key(key) {
            return;
        }
        self.jobs.insert(key.to_string(), Job { label: label.to_string(), done: 0, total: 0 });
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let key = key.to_string();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let ctx2 = ctx.clone();
            let k2 = key.clone();
            let progress = move |done: u64, total: u64| {
                let _ = tx2.send(Msg::Progress { key: k2.clone(), done, total });
                ctx2.request_repaint();
            };
            match f(&tx, &progress) {
                Ok(()) => {
                    let _ = tx.send(Msg::Done { key });
                }
                Err(msg) => {
                    let _ = tx.send(Msg::Error { key, msg });
                }
            }
            ctx.request_repaint();
        });
    }

    fn local_path(&self, sym: &str, issue: i64, ext: &str) -> PathBuf {
        let d = store::pubs_dir().join(&self.settings.lang);
        let _ = std::fs::create_dir_all(&d);
        let name = if issue > 0 { format!("{}_{}.{}", sym, issue, ext) } else { format!("{}.{}", sym, ext) };
        d.join(store::safe_name(&name))
    }

    fn find_local(&self, sym: &str, issue: i64, format: &str) -> Option<LocalPub> {
        self.local
            .iter()
            .find(|l| l.lang == self.settings.lang && l.sym == sym && l.issue == issue && l.format == format)
            .cloned()
    }

    // ---------------- trabalhos ----------------

    fn open_bible_if_local(&mut self) {
        if let Some(l) = self.find_local("nwt", 0, "EPUB") {
            self.open_epub(Purpose::Bible, l.file.clone());
        }
    }

    fn open_epub(&mut self, purpose: Purpose, file: String) {
        let key = format!("abrir:{file}");
        self.spawn(&key, "Abrindo publicação", move |tx, _| {
            let res = Epub::open(std::path::Path::new(&file)).map(Arc::new);
            let _ = tx.send(Msg::Epub { purpose, res });
            Ok(())
        });
    }

    fn download_bible(&mut self) {
        let lang = self.lang();
        let dest = self.local_path("nwt", 0, "epub");
        self.spawn("biblia", "Baixando a Bíblia", move |tx, progress| {
            let links = net::pub_links(&lang, "nwt", None, "EPUB")?;
            let f = links.main("EPUB").ok_or("A Bíblia não está disponível em EPUB neste idioma.")?;
            net::download(&f.url, &dest, progress)?;
            let local = LocalPub {
                lang,
                sym: "nwt".into(),
                issue: 0,
                title: links.name.clone(),
                file: dest.to_string_lossy().to_string(),
                format: "EPUB".into(),
            };
            let _ = tx.send(Msg::Downloaded { local, then_open: true });
            Ok(())
        });
    }

    fn update_catalog(&mut self) {
        self.spawn("catalogo", "Baixando o catálogo", move |tx, progress| {
            net::update_catalog(&store::catalog_path(), progress)?;
            let _ = tx.send(Msg::Catalog);
            Ok(())
        });
    }

    fn fetch_links(&mut self, row: &PubRow) {
        let (sym, issue) = row.api_pub();
        let lang = self.lang();
        let key = format!("links:{sym}:{}", issue.unwrap_or(0));
        let k2 = key.clone();
        self.spawn(&key, "Procurando arquivos", move |tx, _| {
            let res = net::pub_links(&lang, &sym, issue, "EPUB,JWPUB,PDF,RTF,MP3,MP4");
            let _ = tx.send(Msg::Links { key: k2, res });
            Ok(())
        });
    }

    /// Chave do trabalho que baixa o .jwpub de uma publicação.
    fn pub_job_key(sym: &str, issue: i64) -> String {
        format!("jwpub:{sym}:{issue}")
    }

    /// Andamento do download de uma publicação do catálogo (None = não está baixando).
    fn pub_progress(&self, row: &PubRow) -> Option<f32> {
        let (sym, issue) = row.api_pub();
        self.jobs.get(&Self::pub_job_key(&sym, issue.unwrap_or(0))).map(|j| if j.total > 0 { j.done as f32 / j.total as f32 } else { -1.0 })
    }

    /// Clique numa publicação do catálogo, como no app original: já baixada, abre; senão baixa o
    /// .jwpub ali mesmo (barra no cartão), sem janela de formatos. `more` (clique direito) mostra
    /// a janela com os outros formatos, áudio e favoritos.
    fn tap_pub(&mut self, row: PubRow, more: bool) {
        // língua de sinais: a mesma publicação em vídeo, aberta na própria aba (sem janela separada)
        if store::is_sign(&self.settings.lang) && !more {
            let (sym, issue) = row.api_pub();
            let lang = self.lang();
            let key = format!("{sym}:{}", issue.unwrap_or(0));
            let k2 = key.clone();
            let row_sym = sym.clone();
            self.sign_pub = Some((row, None));
            self.section = Section::Publications;
            self.lib_tab = 0;
            self.spawn(&format!("sinais-pub:{key}"), "Procurando os vídeos", move |tx, _| {
                let res = net::pub_links(&lang, &sym, issue, "MP4").map(|links| {
                    let mut by: std::collections::BTreeMap<i64, SignPart> = std::collections::BTreeMap::new();
                    for f in links.of("MP4") {
                        if f.url.ends_with(".zip") {
                            continue;
                        }
                        let e = by.entry(f.track).or_insert_with(|| (f.track, f.title.clone(), Vec::new(), Vec::new(), f.duration));
                        e.2.push((f.label.clone(), f.url.clone(), f.size));
                        if e.3.is_empty() && !f.markers.is_empty() {
                            e.3 = f.markers.clone();
                        }
                    }
                    by.into_values().collect::<Vec<_>>()
                });
                let _ = tx.send(Msg::SignParts { key: k2, res });
                Ok(())
            });
            // o índice como no original (abas, separações e capas), do banco do .jwpub em sinais
            self.sign_toc = Some((key.clone(), None));
            self.sign_tab = 0;
            let (sym2, lang2, k3) = (row_sym, self.lang(), key.clone());
            self.spawn(&format!("sinais-indice:{key}"), "Lendo o índice", move |tx, _| {
                let res = crate::signrefs::ensure_db(&lang2, &sym2, issue).and_then(|db| crate::signrefs::toc(&db, &sym2));
                let thumbs: Vec<String> = res
                    .as_ref()
                    .map(|tabs| {
                        tabs.iter()
                            .flat_map(|t| t.items.iter())
                            .filter_map(|i| if let crate::signrefs::TocItem::Doc { thumb: Some(f), .. } = i { Some(f.clone()) } else { None })
                            .collect()
                    })
                    .unwrap_or_default();
                let _ = tx.send(Msg::SignToc { key: k3.clone(), res });
                if !thumbs.is_empty() {
                    let files = crate::signrefs::fetch_images(&lang2, &sym2, issue, &thumbs);
                    let _ = tx.send(Msg::SignThumbs { key: k3, files });
                }
                Ok(())
            });
            return;
        }
        if more {
            self.fetch_links(&row);
            self.detail = Some(Detail { row, links: None });
            return;
        }
        let (sym, issue) = row.api_pub();
        let issue0 = issue.unwrap_or(0);
        if let Some(lp) = self.find_local(&sym, issue0, "JWPUB").or_else(|| self.find_local(&sym, issue0, "EPUB")) {
            self.open_local(&lp);
            return;
        }
        let key = Self::pub_job_key(&sym, issue0);
        if self.jobs.contains_key(&key) {
            // tocar de novo durante o download cancela (LibraryItemViewModel.m1 → PublicationDownloader.a)
            if let Some(c) = self.cancels.get(&key) {
                c.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            return;
        }
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let jobs = &self.jobs;
        self.cancels.retain(|k, _| jobs.contains_key(k));
        self.cancels.insert(key.clone(), cancel.clone());
        let lang = self.lang();
        let dest_jwpub = self.local_path(&sym, issue0, "jwpub");
        let dest_epub = self.local_path(&sym, issue0, "epub");
        let title = row.display();
        self.spawn(&key, &format!("Baixando {}", reader::short(&title, 28)), move |tx, progress| {
            let links = net::pub_links(&lang, &sym, issue, "JWPUB,EPUB")?;
            // sempre o .jwpub; só sem ele (raro) a versão EPUB
            let (f, dest) = match (links.main("JWPUB"), links.main("EPUB")) {
                (Some(f), _) => (f.clone(), dest_jwpub),
                (None, Some(f)) => (f.clone(), dest_epub),
                _ => return Err(format!("“{}” não tem arquivo para baixar neste idioma.", reader::short(&title, 40))),
            };
            net::download_cancelable(&f.url, &dest, progress, &cancel)?;
            let local = LocalPub { lang, sym, issue: issue0, title, file: dest.to_string_lossy().to_string(), format: f.format.clone() };
            let _ = tx.send(Msg::Downloaded { local, then_open: false });
            Ok(())
        });
    }

    /// Procura (uma vez por publicação) o áudio do documento ou capítulo aberto no leitor e
    /// deixa o fone no cabeçalho quando ele existe.
    fn update_reader_audio(&mut self) {
        let Some(r) = self.reader.as_ref() else { return };
        let loc = r.loc.clone();
        if loc.key_symbol.is_empty() || loc.kind != 0 {
            if let Some(r) = self.reader.as_mut() {
                r.audio = None;
            }
            return;
        }
        // idioma do próprio texto (o .jwpub pode ser de outro idioma); sem ele, o do app
        let lang = if loc.meps > 0 { store::code_for_meps(loc.meps).map(str::to_string) } else { None }.unwrap_or_else(|| self.lang());
        let bible = loc.book.is_some() && loc.chapter.is_some();
        // como o original (org.jw.pubmedia.e$b): por documento `docid=<MepsDocumentId>` (método f);
        // na Bíblia `pub=nwt&booknum=<livro>&track=<capítulo>` (método com e$b$c)
        let (key, query): (String, Option<(Option<String>, Option<i64>, Option<i64>)>) = match (bible, loc.doc_id) {
            (true, _) => {
                let (b, c) = (loc.book.unwrap_or(0), loc.chapter.unwrap_or(0));
                (format!("audio:{lang}:nwt:{b}:{c}"), Some((Some(format!("nwt&booknum={b}")), None, Some(c))))
            }
            (false, Some(d)) if d > 0 => (format!("audio:{lang}:doc:{d}"), Some((None, Some(d), None))),
            _ => (String::new(), None),
        };
        let audio = match (self.audio_links.get(&key), query) {
            (_, None) => None,
            (Some(Some(links)), _) => net::audio_for(links, loc.doc_id, loc.book, loc.chapter).map(|f| {
                // na Bíblia o arquivo se chama "Capítulo N"; o título do texto (ex.: "João 3") diz mais
                let title = if bible || f.title.is_empty() { loc.title.clone() } else { f.title.clone() };
                (f.url.clone(), title)
            }),
            (Some(None), _) => None,
            (None, Some((pub_part, docid, track))) => {
                let k2 = key.clone();
                self.spawn(&key, "Procurando áudio", move |tx, _| {
                    let links = net::media_links(&lang, pub_part.as_deref(), docid, None, track, "MP3").ok();
                    let _ = tx.send(Msg::AudioLinks { key: k2, links });
                    Ok(())
                });
                None
            }
        };
        // teste (BIBLIOTECA_TESTE_OUVIR=1, com --screenshot): clica no fone assim que ele aparece
        if self.shot.is_some() && !self.player.active() && std::env::var("BIBLIOTECA_TESTE_OUVIR").is_ok() {
            if let Some((url, title)) = audio.clone() {
                if !self.test_heard {
                    self.test_heard = true;
                    self.play_media(&url, &title);
                }
            }
        }
        if let Some(r) = self.reader.as_mut() {
            r.audio = audio;
        }
    }

    fn download_pub(&mut self, sym: String, issue: i64, title: String, file: net::PubFile, then_open: bool) {
        let ext = match file.format.as_str() {
            "EPUB" => "epub",
            "PDF" => "pdf",
            "RTF" => "rtf",
            "MP3" => "mp3",
            "MP4" => "mp4",
            "JWPUB" => "jwpub",
            _ => "bin",
        };
        let dest = self.local_path(&sym, issue, ext);
        let lang = self.lang();
        let key = format!("baixar:{sym}:{issue}:{}", file.format);
        self.spawn(&key, &format!("Baixando {}", reader::short(&title, 28)), move |tx, progress| {
            net::download(&file.url, &dest, progress)?;
            let local = LocalPub { lang, sym, issue, title, file: dest.to_string_lossy().to_string(), format: file.format.clone() };
            let _ = tx.send(Msg::Downloaded { local, then_open });
            Ok(())
        });
    }

    fn load_daily(&mut self, date: NaiveDate) {
        let lang = self.lang();
        let sym = format!("es{:02}", date.year() % 100);
        let month = date.month();
        let cache = self.local_path(&format!("{sym}_{month:02}"), 0, "rtf");
        let key = format!("diario:{date}");
        self.spawn(&key, "Texto diário", move |tx, progress| {
            let res = (|| -> Result<Document, String> {
                if !cache.exists() {
                    let links = net::pub_links(&lang, &sym, None, "RTF")?;
                    let suffix = format!("_{month:02}.rtf");
                    let f = links
                        .of("RTF")
                        .into_iter()
                        .find(|f| f.url.ends_with(&suffix))
                        .ok_or("O texto diário deste mês ainda não está disponível.")?;
                    net::download(&f.url, &cache, progress)?;
                }
                let bytes = std::fs::read(&cache).map_err(|e| e.to_string())?;
                rtf::daily_text(&bytes, date.day()).ok_or_else(|| "Não achei o texto deste dia.".to_string())
            })();
            let _ = tx.send(Msg::Daily { date, res });
            Ok(())
        });
    }

    fn meet_key(&self, tab: usize) -> String {
        format!("{}:{}:{}", if tab == 0 { "mwb" } else { "w" }, self.week, self.settings.lang)
    }

    fn load_meeting(&mut self, tab: usize) {
        let key = self.meet_key(tab);
        if self.meet.contains_key(&key) {
            return;
        }
        let kind = if tab == 0 { "mwb" } else { "w" };
        // Como o original: a edição vem da tabela DatedText do catálogo (classe 106 ou 68).
        // Sem catálogo, usa a regra estimada da primeira segunda-feira (meetings.rs).
        let class = if tab == 0 { catalog::CLASS_MEETING_SCHEDULE } else { catalog::CLASS_WATCHTOWER_TOC };
        let from_catalog = self.catalog.as_ref().and_then(|c| c.dated(self.catalog_meps(), class, kind, &self.week.format("%Y-%m-%d").to_string()));
        let (issue, idx) = match from_catalog {
            Some((tag, start)) => {
                let start = NaiveDate::parse_from_str(&start, "%Y-%m-%d").unwrap_or(self.week);
                let week = (self.week - meetings::monday_of(start)).num_days() / 7;
                // na apostila a faixa 0 é a 1.ª semana; em A Sentinela a faixa 0 é "Nesta revista"
                (tag / 100, if tab == 0 { week } else { week + 1 })
            }
            None => if tab == 0 { meetings::workbook(self.week) } else { meetings::study(self.week) },
        };
        let lang = self.lang();
        let meps = self.meps();
        // língua de sinais: a matéria é um vídeo por semana (apostila: faixa = semana, a 1.ª é 1) ou por artigo
        // (A Sentinela: faixa = artigo de estudo, igual ao índice usado no RTF, onde 0 é "Nesta revista")
        if store::is_sign(&lang) {
            let track = if tab == 0 { idx + 1 } else { idx };
            let k2 = key.clone();
            self.spawn(&format!("reuniao:{key}"), "Reunião da semana", move |tx, _| {
                let res = (|| -> Result<(Document, Loc), String> {
                    let links = net::pub_links(&lang, kind, Some(issue), "MP4")?;
                    let files: Vec<&net::PubFile> = links.of("MP4").into_iter().filter(|f| f.track == track && !f.url.ends_with(".zip")).collect();
                    let first = files.first().ok_or("O vídeo desta semana ainda não está disponível.")?;
                    let title = first.title.clone();
                    let markers = files.iter().find(|f| !f.markers.is_empty()).map(|f| f.markers.clone()).unwrap_or_default();
                    let list: Vec<(String, String, u64)> = files.iter().map(|f| (f.label.clone(), f.url.clone(), f.size)).collect();
                    let vkey = format!("{kind}:{}:{track}", issue * 100);
                    let _ = tx.send(Msg::MeetingVideo { key: vkey, files: list, markers, title: title.clone() });
                    let doc = crate::doc::from_paragraphs(&title, vec![(crate::doc::Kind::Para, vec![("Vídeo em língua de sinais".to_string(), false, false, 0)])], Vec::new());
                    let loc = Loc { key_symbol: kind.into(), meps, issue: issue * 100, track: Some(track), kind: 0, title, ..Default::default() };
                    Ok((doc, loc))
                })();
                let _ = tx.send(Msg::Meeting { key: k2, res });
                Ok(())
            });
            return;
        }
        let cache = self.local_path(&format!("{kind}_{issue}_{idx:02}"), 0, "rtf");
        let k2 = key.clone();
        self.spawn(&format!("reuniao:{key}"), "Reunião da semana", move |tx, progress| {
            let res = (|| -> Result<(Document, Loc), String> {
                let title_file = cache.with_extension("titulo");
                if !cache.exists() {
                    let links = net::pub_links(&lang, kind, Some(issue), "RTF")?;
                    let suffix = format!("_{idx:02}.rtf");
                    let f = links
                        .of("RTF")
                        .into_iter()
                        .find(|f| f.url.ends_with(&suffix))
                        .ok_or("A matéria desta semana ainda não está disponível.")?;
                    net::download(&f.url, &cache, progress)?;
                    let _ = std::fs::write(&title_file, &f.title);
                }
                let title = std::fs::read_to_string(&title_file).unwrap_or_default();
                let bytes = std::fs::read(&cache).map_err(|e| e.to_string())?;
                let mut doc = rtf::to_document(&title, &bytes);
                if let Some(first) = doc.blocks.iter().position(|b| matches!(b.kind, crate::doc::Kind::Heading(_))) {
                    doc.blocks.drain(..first);
                }
                let loc = Loc { key_symbol: kind.into(), meps, issue: issue * 100, track: Some(idx), kind: 0, title, ..Default::default() };
                Ok((doc, loc))
            })();
            let _ = tx.send(Msg::Meeting { key: k2, res });
            Ok(())
        });
    }

    fn load_category(&mut self, key: &str, push: bool) {
        let lang = self.lang();
        let k = key.to_string();
        let cache = store::media_dir();
        self.spawn(&format!("midia:{key}"), "Carregando mídia", move |tx, _| {
            // a raiz de ÁUDIO vem do catálogo de mídia, como no original (20 categorias, imagens quadradas);
            // se ele falhar, o mediator (8 categorias)
            let res = if k == "Audio" {
                net::media_catalog_category(&lang, &k, &cache).or_else(|_| net::category(&lang, &k))
            } else {
                net::category(&lang, &k)
            };
            let _ = tx.send(Msg::Category { res, push });
            Ok(())
        });
    }

    fn handle_messages(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Progress { key, done, total } => {
                    if let Some(j) = self.jobs.get_mut(&key) {
                        j.done = done;
                        j.total = total;
                    }
                }
                Msg::Done { key } => {
                    self.jobs.remove(&key);
                    self.cancels.remove(&key);
                }
                Msg::Error { key, msg } => {
                    self.jobs.remove(&key);
                    self.cancels.remove(&key);
                    self.notify(msg);
                }
                Msg::Catalog => {
                    self.catalog = Catalog::open(&store::catalog_path());
                    self.pub_rows = None;
                    self.home_lists = None;
                    self.notify("Catálogo atualizado.");
                }
                Msg::AudioLinks { key, links } => {
                    self.audio_links.insert(key, links);
                }
                Msg::Links { key, res } => {
                    if let Some(d) = self.detail.as_mut() {
                        let (sym, issue) = d.row.api_pub();
                        if key == format!("links:{sym}:{}", issue.unwrap_or(0)) {
                            d.links = Some(res);
                        }
                    }
                }
                Msg::Downloaded { local, then_open } => {
                    self.local.retain(|l| !(l.lang == local.lang && l.sym == local.sym && l.issue == local.issue && l.format == local.format));
                    self.local.push(local.clone());
                    self.save_index();
                    if then_open {
                        match local.format.as_str() {
                            "EPUB" if local.sym == "nwt" => self.open_epub(Purpose::Bible, local.file.clone()),
                            "EPUB" => self.open_epub(Purpose::Pub(local.clone()), local.file.clone()),
                            "JWPUB" => self.open_jwpub(local.file.clone()),
                            _ if net::is_media(&local.file) => self.play_media(&local.file, &local.title),
                            _ => net::open_external(&local.file),
                        }
                    } else {
                        self.notify(format!("Baixado: {}", local.title));
                    }
                }
                Msg::Epub { purpose, res } => match res {
                    Ok(ep) => match purpose {
                        Purpose::Bible => {
                            self.bible = Some(ep);
                            if let Some(h) = self.bible_ref_waiting.take() {
                                if let Some(mut r) = self.reader.take() {
                                    self.resolve_link(&mut r, &h);
                                    self.reader = Some(r);
                                }
                            }
                            if let Some((b, c)) = self.pending_chapter.take() {
                                self.open_chapter(b.saturating_sub(1), c.saturating_sub(1));
                            }
                        }
                        Purpose::Pub(lp) => self.open_reader_pub(ep, &lp, None),
                    },
                    Err(e) => self.notify(e),
                },
                Msg::Daily { date, res } => {
                    if date == self.day {
                        self.daily = Some((date, res));
                    }
                }
                Msg::Meeting { key, res } => {
                    self.meet.insert(key, res);
                }
                Msg::OpenText { doc, loc } => self.open_plain(doc, loc),
                Msg::Play { src, title } => self.play_media(&src, &title),
                Msg::RefReady { token, view } => {
                    if let Some(r) = self.reader.as_mut() {
                        if r.reference.as_ref().map(|v| v.token == token).unwrap_or(false) {
                            r.reference = Some(view);
                        }
                    }
                }
                Msg::Registered { local } => {
                    if !self.local.iter().any(|l| l.file == local.file) {
                        self.local.push(local);
                        self.save_index();
                    }
                }
                Msg::SignToc { key, res } => {
                    if let Some((k, toc)) = self.sign_toc.as_mut() {
                        if *k == key {
                            *toc = Some(res);
                        }
                    }
                }
                Msg::SignThumbs { key, files } => {
                    if self.sign_toc.as_ref().is_some_and(|(k, _)| *k == key) {
                        self.sign_thumbs.extend(files);
                    }
                }
                Msg::SignParts { key, res } => {
                    if let Some((row, parts)) = self.sign_pub.as_mut() {
                        let (sym, issue) = row.api_pub();
                        if key == format!("{sym}:{}", issue.unwrap_or(0)) {
                            *parts = Some(res);
                        }
                    }
                }
                Msg::SignRefs { src, refs } => {
                    if self.player.source == src {
                        self.player.marker_refs = crate::signrefs::align(&self.player.markers, &refs);
                    }
                }
                Msg::RefImage { res } => match res {
                    Ok((path, caption)) => {
                        if self.player.state() == crate::player::State::Playing {
                            self.player.toggle_pause();
                        }
                        self.ref_image = Some((path, caption));
                    }
                    Err(e) => self.notify(e),
                },
                Msg::RefVideo { res, ctx } => match res {
                    Ok((src, title, markers, start)) => self.play_keep(&src, &title, markers, Vec::new(), start, ctx),
                    Err(e) => {
                        // não abriu: continua no vídeo de antes
                        self.video_back.pop();
                        self.notify(e);
                    }
                },
                Msg::MeetingVideo { key, files, markers, title } => {
                    self.meet_video.insert(key, (files, markers, title));
                }
                Msg::SignBook { book, res } => {
                    self.sign_bible.insert(book, res);
                }
                Msg::MeetingJwpub { res } => match res {
                    Ok(local) => {
                        self.local.retain(|l| !(l.lang == local.lang && l.sym == local.sym && l.issue == local.issue && l.format == local.format));
                        self.local.push(local.clone());
                        self.save_index();
                        self.open_jwpub(local.file.clone());
                    }
                    Err(e) => {
                        self.pending_meeting_date = None;
                        if let Some((d, l)) = self.meeting_fallback.take() {
                            self.open_plain(d, l);
                        } else {
                            self.notify(e);
                        }
                    }
                },
                Msg::Jwpub { res } => match res {
                    Ok(jp) => {
                        // reunião: o documento da semana (DatedText); senão o pedido em --doc
                        let i = match self.pending_meeting_date.take() {
                            Some(d) => jp.doc_for_date(d),
                            None => Some(self.pending_doc.take().unwrap_or(0)),
                        };
                        match (i, self.meeting_fallback.take()) {
                            (Some(i), _) => self.open_jw_doc(jp, i),
                            (None, Some((d, l))) => self.open_plain(d, l),
                            (None, None) => self.open_jw_doc(jp, 0),
                        }
                    }
                    Err(e) => {
                        if let Some((d, l)) = self.meeting_fallback.take() {
                            self.pending_meeting_date = None;
                            self.open_plain(d, l);
                        } else {
                            self.notify(e);
                        }
                    }
                },
                Msg::JwpubText { dir, index, res } => {
                    if let Some(r) = self.reader.as_mut() {
                        if r.jwpub.as_ref().map(|j| j.dir == dir).unwrap_or(false) && r.jw_index == index {
                            r.loading_text = false;
                            match res {
                                Ok(mut d) => {
                                    if let Some(jd) = r.jwpub.as_ref().and_then(|j| j.docs.get(index)) {
                                        if d.title.is_empty() {
                                            d.title = jd.title.clone();
                                        }
                                    }
                                    r.doc = d;
                                    r.text_error = None;
                                }
                                Err(e) => r.text_error = Some(e),
                            }
                            r.reload(&self.ud);
                        }
                    }
                }
                Msg::Category { res, push } => match res {
                    Ok(c) => {
                        if !push {
                            self.media.clear();
                        }
                        self.media.push(c);
                    }
                    Err(e) => self.notify(e),
                },
            }
        }
    }

    // ---------------- leitor ----------------

    fn pub_loc(&self, sym: &str, issue: i64, title: &str) -> Loc {
        Loc { key_symbol: sym.to_string(), meps: self.meps(), issue: issue * 100, kind: 1, title: title.to_string(), ..Default::default() }
    }

    fn loc_for(&self, ep: &Epub, pub_loc: &Loc, href: &str, doc: &Document) -> Loc {
        if let Some((b, c)) = ep.chapter_of(href) {
            return Loc {
                key_symbol: pub_loc.key_symbol.clone(),
                meps: pub_loc.meps,
                book: Some(b),
                chapter: Some(c),
                kind: 0,
                title: doc.title.clone(),
                ..Default::default()
            };
        }
        Loc {
            key_symbol: pub_loc.key_symbol.clone(),
            meps: pub_loc.meps,
            issue: pub_loc.issue,
            doc_id: doc.doc_id,
            track: if doc.doc_id.is_none() { ep.spine_pos(href).map(|i| i as i64) } else { None },
            kind: 0,
            title: doc.title.clone(),
            ..Default::default()
        }
    }

    fn open_href(&mut self, ep: Arc<Epub>, pub_loc: Loc, href: String) {
        let doc = ep.document(&href);
        let loc = self.loc_for(&ep, &pub_loc, &href, &doc);
        self.reader = Some(Reader::new(Some(ep), href, doc, loc, pub_loc, &self.ud));
    }

    fn open_reader_pub(&mut self, ep: Arc<Epub>, lp: &LocalPub, href: Option<String>) {
        let pub_loc = self.pub_loc(&lp.sym, lp.issue, &lp.title);
        let mut scroll: Option<u32> = None;
        let href = href.or_else(|| {
            self.pending_href.take().map(|(h, u)| {
                scroll = u;
                h
            })
        });
        let href = href.or_else(|| self.pending_doc.take().and_then(|n| ep.toc.get(n).map(|t| t.href.clone())));
        let start = href.or_else(|| {
            // primeira página do índice que tenha texto
            ep.toc.iter().map(|t| t.href.clone()).chain(ep.spine.iter().cloned()).find(|h| !ep.document(h).blocks.is_empty())
        });
        match start {
            Some(h) => {
                self.open_href(ep, pub_loc, h);
                if let Some(r) = self.reader.as_mut() {
                    r.show_toc = scroll.is_none();
                    r.scroll_to_unit = scroll;
                    r.selected = scroll;
                }
            }
            None => self.notify("Esta publicação não tem páginas de texto."),
        }
    }

    fn open_chapter(&mut self, book: usize, chapter: usize) {
        let Some(ep) = self.bible.clone() else { return };
        let Some(href) = ep.books.get(book).and_then(|b| b.chapters.get(chapter)).cloned() else { return };
        let title = ep.title.clone();
        let pub_loc = self.pub_loc("nwt", 0, &title);
        self.open_href(ep, pub_loc, href);
    }

    fn open_plain(&mut self, doc: Document, loc: Loc) {
        let pub_loc = Loc { kind: 1, track: None, ..loc.clone() };
        self.reader = Some(Reader::new(None, format!("doc:{}", loc.title), doc, loc, pub_loc, &self.ud));
    }

    /// Abre um .jwpub: índice, capa, fotos e legendas do arquivo; o texto vem da versão aberta (jwpub.rs).
    fn open_jwpub(&mut self, file: String) {
        let cache = store::pubs_dir().join("jwpub");
        self.spawn(&format!("abrir-jwpub:{file}"), "Abrindo publicação", move |tx, _| {
            let res = JwPub::open(std::path::Path::new(&file), &cache).map(Arc::new);
            let _ = tx.send(Msg::Jwpub { res });
            Ok(())
        });
    }

    fn open_jw_doc(&mut self, jp: Arc<JwPub>, index: usize) {
        let Some(d) = jp.docs.get(index).cloned() else { return };
        let key = jp.key_symbol();
        let pub_loc = Loc { key_symbol: key.clone(), meps: jp.meps, issue: jp.issue, kind: 1, title: jp.title.clone(), ..Default::default() };
        // Location igual à do original: documento = MepsDocumentId
        let loc = Loc { key_symbol: key, meps: jp.meps, issue: jp.issue, doc_id: Some(d.meps_doc_id), kind: 0, title: d.title.clone(), ..Default::default() };
        let doc = Document { title: d.title.clone(), ..Default::default() };
        let keep_toc = self.reader.as_ref().map(|r| r.jwpub.is_some() && r.show_toc).unwrap_or(true);
        let mut r = Reader::new(None, format!("jwpub:{}:{}", jp.dir.display(), index), doc, loc, pub_loc, &self.ud);
        r.jwpub = Some(jp.clone());
        r.jw_index = index;
        r.show_toc = keep_toc;
        r.loading_text = true;
        self.reader = Some(r);
        let lang = store::code_for_meps(jp.meps).map(|c| c.to_string()).unwrap_or_else(|| self.lang());
        let dir = jp.dir.clone();
        self.spawn(&format!("jwtexto:{}:{index}", dir.display()), "Buscando o texto", move |tx, progress| {
            let res = crate::jwpub::fetch_text(&jp, index, &lang, progress);
            let _ = tx.send(Msg::JwpubText { dir, index, res });
            Ok(())
        });
    }

    /// Abre um arquivo do computador (.jwpub ou .epub) e o guarda na lista de baixadas.
    fn open_file(&mut self, p: PathBuf) {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let format = if ext == "jwpub" { "JWPUB" } else { "EPUB" };
        let lp = LocalPub {
            lang: self.lang(),
            sym: store::safe_name(&p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()),
            issue: 0,
            title: p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            file: p.to_string_lossy().to_string(),
            format: format.into(),
        };
        self.local.retain(|l| l.file != lp.file);
        self.local.push(lp.clone());
        self.save_index();
        self.open_local(&lp);
    }

    fn open_local(&mut self, lp: &LocalPub) {
        match lp.format.as_str() {
            "EPUB" if lp.sym == "nwt" => {
                self.section = Section::Bible;
                if self.bible.is_none() {
                    self.open_epub(Purpose::Bible, lp.file.clone());
                }
            }
            "EPUB" => self.open_epub(Purpose::Pub(lp.clone()), lp.file.clone()),
            "JWPUB" => self.open_jwpub(lp.file.clone()),
            _ if net::is_media(&lp.file) => self.play_media(&lp.file, &lp.title),
            _ => net::open_external(&lp.file),
        }
    }

    fn open_favorite(&mut self, l: &Loc) {
        let issue = l.issue / 100;
        if let Some(lp) = self.find_local(&l.key_symbol, issue, "EPUB") {
            self.open_local(&lp);
        } else {
            if let Some(lp) = self.find_local(&l.key_symbol, issue, "JWPUB") {
                self.open_local(&lp);
                return;
            }
            self.section = Section::Publications;
            let row = PubRow {
                symbol: l.key_symbol.clone(),
                key_symbol: l.key_symbol.clone(),
                title: l.title.clone(),
                short_title: l.title.clone(),
                issue_title: String::new(),
                year: 0,
                issue: l.issue,
                kind: 0,
                ..Default::default()
            };
            self.tap_pub(row, false);
        }
    }

    // ---------------- referências ----------------

    /// Resolve um link que o leitor não consegue abrir sozinho (versículo, outra publicação, vídeo).
    fn resolve_link(&mut self, r: &mut Reader, href: &str) {
        let lang = self.lang();
        let r0 = refs::parse(href);
        let web = refs::web_url(&r0, &lang);
        self.ref_token += 1;
        let token = self.ref_token;
        match r0 {
            Ref::Bible { book, ch1, v1, ch2, v2 } => {
                let view = match self.bible.as_ref().and_then(|ep| refs::bible_passage(ep, book, ch1, v1, ch2, v2)) {
                    Some((title, blocks)) => RefView {
                        title,
                        blocks,
                        actions: vec![("📖 Abrir na Bíblia".into(), RefAction::OpenBible { book, chapter: ch1, verse: v1 })],
                        token,
                        ..Default::default()
                    },
                    None => {
                        let mut actions = Vec::new();
                        if self.bible.is_none() {
                            self.bible_ref_waiting = Some(href.to_string());
                            actions.push(("⬇ Baixar a Bíblia".to_string(), RefAction::DownloadBible));
                        }
                        if let Some(u) = web.clone() {
                            actions.push(("🌐 Abrir no navegador".to_string(), RefAction::OpenUrl(u)));
                        }
                        RefView {
                            title: "Texto bíblico".into(),
                            error: Some("Baixe a Bíblia para ver os versículos aqui, sem internet.".into()),
                            actions,
                            token,
                            ..Default::default()
                        }
                    }
                };
                r.reference = Some(view);
            }
            Ref::Doc { docid, par } => {
                let row = self.catalog.as_ref().and_then(|c| c.by_docid(self.catalog_meps(), docid));
                let Some(row) = row else {
                    let mut actions = Vec::new();
                    if let Some(u) = web.clone() {
                        actions.push(("🌐 Abrir no navegador".to_string(), RefAction::OpenUrl(u)));
                    }
                    r.reference = Some(RefView {
                        title: "Outra publicação".into(),
                        error: Some(if self.catalog.is_none() {
                            "Baixe o catálogo (em Publicações) para abrir referências a outras publicações aqui.".into()
                        } else {
                            "Esta publicação não está no catálogo deste idioma.".into()
                        }),
                        actions,
                        token,
                        ..Default::default()
                    });
                    return;
                };
                r.reference = Some(RefView { title: row.display(), loading: true, token, ..Default::default() });
                let (sym, issue) = row.api_pub();
                let issue = issue.unwrap_or(0);
                let dest = self.local_path(&sym, issue, "epub");
                let title = row.display();
                self.spawn(&format!("ref:{token}"), "Abrindo referência", move |tx, progress| {
                    let view = (|| -> Result<RefView, String> {
                        if !dest.exists() {
                            let links = net::pub_links(&lang, &sym, if issue > 0 { Some(issue) } else { None }, "EPUB,JWPUB")?;
                            let Some(f) = links.main("EPUB") else {
                                // sem EPUB: o .jwpub da edição dá o índice e as fotos, e o texto vem do RTF (jwpub.rs)
                                let f = links.main("JWPUB").ok_or("Esta publicação não tem versão para mostrar aqui.")?;
                                let jdest = dest.with_extension("jwpub");
                                if !jdest.exists() {
                                    net::download(&f.url, &jdest, progress)?;
                                    let local = LocalPub { lang: lang.clone(), sym: sym.clone(), issue, title: title.clone(), file: jdest.to_string_lossy().to_string(), format: "JWPUB".into() };
                                    let _ = tx.send(Msg::Registered { local });
                                }
                                let jp = JwPub::open(&jdest, &store::pubs_dir().join("jwpub"))?;
                                let idx = jp.docs.iter().position(|d| d.meps_doc_id == docid).ok_or("Não achei este artigo na edição.")?;
                                let d = crate::jwpub::fetch_text(&jp, idx, &lang, progress)?;
                                let mut blocks = d.blocks.clone();
                                for b in &mut blocks {
                                    for s in &mut b.spans {
                                        s.link = 0;
                                    }
                                }
                                return Ok(RefView {
                                    title: jp.docs[idx].title.clone(),
                                    blocks,
                                    actions: vec![("📚 Abrir a publicação".into(), RefAction::OpenJwpub { file: jdest.to_string_lossy().to_string(), index: idx })],
                                    token,
                                    ..Default::default()
                                });
                            };
                            net::download(&f.url, &dest, progress)?;
                            let local = LocalPub { lang: lang.clone(), sym: sym.clone(), issue, title: title.clone(), file: dest.to_string_lossy().to_string(), format: "EPUB".into() };
                            let _ = tx.send(Msg::Registered { local });
                        }
                        let ep = Epub::open(&dest)?;
                        for h in &ep.spine {
                            let d = ep.document(h);
                            if d.doc_id == Some(docid) {
                                let mut blocks = d.blocks.clone();
                                // par=a-b (Lmb/k;->g): só os parágrafos pedidos, quando existirem
                                if let Some((a, b)) = par {
                                    let sel: Vec<_> = blocks.iter().filter(|bl| bl.units().iter().any(|u| *u >= a && *u <= b)).cloned().collect();
                                    if !sel.is_empty() {
                                        blocks = sel;
                                    }
                                }
                                for b in &mut blocks {
                                    for s in &mut b.spans {
                                        s.link = 0;
                                    }
                                }
                                let doc_title = if d.title.is_empty() { title.clone() } else { d.title.clone() };
                                return Ok(RefView {
                                    title: doc_title.clone(),
                                    blocks,
                                    actions: vec![(
                                        "📚 Abrir a publicação".into(),
                                        RefAction::OpenEpub { file: dest.to_string_lossy().to_string(), href: h.clone(), unit: par.map(|p| p.0), sym: sym.clone(), issue, title: title.clone() },
                                    )],
                                    token,
                                    ..Default::default()
                                });
                            }
                        }
                        Err("Não achei este trecho na publicação.".into())
                    })();
                    let view = view.unwrap_or_else(|e| RefView {
                        title: title.clone(),
                        error: Some(e),
                        actions: web.clone().map(|u| vec![("🌐 Abrir no navegador".to_string(), RefAction::OpenUrl(u))]).unwrap_or_default(),
                        token,
                        ..Default::default()
                    });
                    let _ = tx.send(Msg::RefReady { token, view });
                    Ok(())
                });
            }
            Ref::Video { pub_sym, docid, issue, track } => {
                r.reference = Some(RefView { title: "Vídeo".into(), loading: true, token, ..Default::default() });
                let pref = self.settings.video_res.clone();
                self.spawn(&format!("ref:{token}"), "Procurando o vídeo", move |tx, _| {
                    let view = match net::media_links(&lang, pub_sym.as_deref(), docid, issue, track, "MP4") {
                        Ok(l) => {
                            let files = l.of("MP4");
                            let best = files.iter().find(|f| f.label.eq_ignore_ascii_case(&pref)).or_else(|| files.last()).map(|f| (*f).clone());
                            match best {
                                Some(f) => RefView {
                                    title: f.title.clone(),
                                    actions: vec![(format!("▶ Tocar ({})", f.label), RefAction::Play(f.url.clone()))],
                                    token,
                                    ..Default::default()
                                },
                                None => RefView { title: "Vídeo".into(), error: Some("Vídeo indisponível.".into()), token, ..Default::default() },
                            }
                        }
                        Err(e) => RefView {
                            title: "Vídeo".into(),
                            error: Some(e),
                            actions: web.clone().map(|u| vec![("🌐 Abrir no navegador".to_string(), RefAction::OpenUrl(u))]).unwrap_or_default(),
                            token,
                            ..Default::default()
                        },
                    };
                    let _ = tx.send(Msg::RefReady { token, view });
                    Ok(())
                });
            }
            Ref::BibleBook { book } => {
                let name = self.bible.as_ref().and_then(|ep| ep.books.get((book - 1).max(0) as usize)).map(|b| b.name.clone());
                r.reference = Some(RefView {
                    title: name.unwrap_or_else(|| "Livro da Bíblia".into()),
                    actions: vec![("📖 Abrir na Bíblia".into(), RefAction::OpenBible { book, chapter: 1, verse: 1 })],
                    token,
                    ..Default::default()
                });
            }
            Ref::Meetings(d) => {
                r.reference = Some(RefView {
                    title: format!("Reuniões — semana de {}", meetings::week_label(meetings::monday_of(d))),
                    actions: vec![("👥 Abrir Reuniões".into(), RefAction::OpenMeetings(d))],
                    token,
                    ..Default::default()
                });
            }
            Ref::DailyText(d) => {
                r.reference = Some(RefView {
                    title: format!("Texto diário — {}", d.format("%d/%m/%Y")),
                    actions: vec![("📅 Abrir o texto diário".into(), RefAction::OpenDailyText(d))],
                    token,
                    ..Default::default()
                });
            }
            Ref::Publication { pub_sym, issue } => {
                r.reference = Some(RefView {
                    title: format!("Publicação {pub_sym}{}", issue.map(|i| format!(" ({i})")).unwrap_or_default()),
                    actions: vec![("📚 Ver a publicação".into(), RefAction::OpenPublication { pub_sym, issue })],
                    token,
                    ..Default::default()
                });
            }
            Ref::Web(u) => net::open_external(&u),
            _ => {}
        }
    }

    /// Botões do cartão de referência.
    fn ref_action(&mut self, r: Reader, a: RefAction) {
        match a {
            RefAction::OpenBible { book, chapter, verse } => {
                self.reader = Some(r);
                self.open_chapter((book - 1).max(0) as usize, (chapter - 1).max(0) as usize);
                if let Some(n) = self.reader.as_mut() {
                    n.scroll_to_unit = Some(verse as u32);
                    n.selected = Some(verse as u32);
                }
            }
            RefAction::DownloadBible => {
                self.download_bible();
                self.reader = Some(r);
            }
            RefAction::OpenUrl(u) => {
                net::open_external(&u);
                self.reader = Some(r);
            }
            RefAction::Play(u) => {
                let title = r.reference.as_ref().map(|v| v.title.clone()).unwrap_or_else(|| "Vídeo".into());
                self.reader = Some(r);
                self.play_media(&u, &title);
            }
            RefAction::OpenMeetings(d) => {
                self.reader = None;
                self.section = Section::Meetings;
                self.week = meetings::monday_of(d);
                self.load_meeting(self.meet_tab);
            }
            RefAction::OpenDailyText(d) => {
                self.reader = None;
                self.section = Section::Home;
                self.day = d;
                self.daily = None;
                self.load_daily(d);
            }
            RefAction::OpenPublication { pub_sym, issue } => {
                self.reader = Some(r);
                let row = PubRow {
                    symbol: pub_sym.clone(),
                    key_symbol: pub_sym.clone(),
                    title: pub_sym.clone(),
                    short_title: pub_sym,
                    issue_title: String::new(),
                    year: 0,
                    // a edição do link é AAAAMM; aqui guardamos como IssueTagNumber (AAAAMM00)
                    issue: issue.map(|i| if i < 1_000_000 { i * 100 } else { i }).unwrap_or(0),
                    kind: 0,
                    ..Default::default()
                };
                self.fetch_links(&row);
                self.detail = Some(Detail { row, links: None });
            }
            RefAction::OpenJwpub { file, index } => {
                self.reader = Some(r);
                self.pending_doc = Some(index);
                self.open_jwpub(file);
            }
            RefAction::OpenEpub { file, href, unit, sym, issue, title } => {
                self.reader = Some(r);
                self.pending_href = Some((href, unit));
                let lp = LocalPub { lang: self.lang(), sym, issue, title, file: file.clone(), format: "EPUB".into() };
                self.open_epub(Purpose::Pub(lp), file);
            }
        }
    }

    // ---------------- interface ----------------

    /// Barra roxa no topo, como a barra de título do original.
    fn title_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("titlebar")
            .exact_size(26.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::title_bar()).inner_margin(egui::Margin::symmetric(10, 4)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("Biblioteca").size(12.0).color(Color32::WHITE));
                });
            });
    }

    fn go(&mut self, s: Section) {
        self.section = s;
        self.reader = None;
        if s == Section::Meetings {
            self.load_meeting(self.meet_tab);
        }
        if s == Section::Publications && self.lib_tab == 1 {
            self.lib_tab = 0;
        }
    }

    /// Faixa estreita de ícones à esquerda; o ☰ abre com os nomes.
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        let w = if self.rail_open { 220.0 } else { 48.0 };
        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(w)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::rail(dark)).inner_margin(egui::Margin::symmetric(0, 6)))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let row = |ui: &mut egui::Ui, icon: &str, name: &str, sel: bool, open: bool| -> egui::Response {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha(18));
                    }
                    if sel {
                        ui.painter().rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 6.0), egui::vec2(3.0, 28.0)), 0.0, theme::accent(dark));
                    }
                    let col = if sel { theme::accent(dark) } else { theme::muted(dark) };
                    ui.painter().text(egui::pos2(rect.min.x + 24.0, rect.center().y), egui::Align2::CENTER_CENTER, icon, FontId::proportional(18.0), col);
                    if open {
                        let tc = if sel { theme::accent(dark) } else { theme::text(dark) };
                        ui.painter().text(egui::pos2(rect.min.x + 50.0, rect.center().y), egui::Align2::LEFT_CENTER, name, FontId::proportional(14.5), tc);
                    }
                    if open { resp } else { resp.on_hover_text(name) }
                };
                if row(ui, "☰", "Menu", false, self.rail_open).clicked() {
                    self.rail_open = !self.rail_open;
                }
                ui.add_space(4.0);
                for (s, icon, name) in SECTIONS {
                    let sel = self.reader.is_none()
                        && (self.section == s || (s == Section::Publications && self.section == Section::Media));
                    if row(ui, icon, name, sel, self.rail_open).clicked() {
                        self.go(s);
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(Align::LEFT), |ui| {
                    let jobs: Vec<(String, u64, u64)> = {
                        let mut v: Vec<(&String, &Job)> = self.jobs.iter().collect();
                        v.sort_by(|a, b| a.0.cmp(b.0));
                        v.into_iter().map(|(_, j)| (j.label.clone(), j.done, j.total)).collect()
                    };
                    if !jobs.is_empty() {
                        if self.rail_open {
                            for (label, done, total) in &jobs {
                                ui.horizontal(|ui| {
                                    ui.add_space(8.0);
                                    if *total > 0 {
                                        let frac = *done as f32 / *total as f32;
                                        ui.add(egui::ProgressBar::new(frac).desired_width(196.0).text(RichText::new(format!("{label} {}", store::human_size(*done))).small()));
                                    } else {
                                        ui.spinner();
                                        ui.label(RichText::new(label).small());
                                    }
                                });
                            }
                        } else {
                            let tip = jobs.iter().map(|j| j.0.clone()).collect::<Vec<_>>().join("\n");
                            ui.horizontal(|ui| {
                                ui.add_space(14.0);
                                ui.spinner().on_hover_text(tip);
                            });
                        }
                    }
                });
            });
    }

    /// Cabeçalho da tela: título, idioma embaixo, ícones à direita e, quando houver, as abas.
    fn page_header(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        let lang = store::lang_name(&self.settings.lang).to_string();
        let (title, sub): (String, String) = match self.section {
            Section::Home => ("Início".into(), String::new()),
            Section::Bible => (self.bible.as_ref().map(|b| b.title.clone()).unwrap_or_else(|| "Bíblia".into()), lang.clone()),
            Section::Publications | Section::Media => ("Biblioteca".into(), lang.clone()),
            Section::Meetings => ("Reuniões".into(), lang.clone()),
            Section::Study => ("Estudo pessoal".into(), String::new()),
            Section::Search => ("Pesquisa".into(), lang.clone()),
            Section::Settings => ("Configurações".into(), String::new()),
        };
        let mut goto: Option<Section> = None;
        egui::Panel::top("header")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::bg(dark)).inner_margin(egui::Margin { left: 14, right: 10, top: 6, bottom: 6 }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new(&title).font(FontId::new(15.0, theme::bold())));
                        if !sub.is_empty() {
                            ui.label(RichText::new(&sub).size(12.5).color(theme::muted(dark)));
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let icon = |ui: &mut egui::Ui, t: &str, tip: &str| ui.add(egui::Button::new(RichText::new(t).size(17.0)).frame(false).min_size(egui::vec2(34.0, 30.0))).on_hover_text(tip);
                        if icon(ui, "⚙", "Configurações").clicked() {
                            goto = Some(Section::Settings);
                        }
                        if icon(ui, "🔍", "Pesquisa").clicked() {
                            goto = Some(Section::Search);
                        }
                    });
                });
            });
        let tabs: Option<(&[&str], usize)> = match self.section {
            Section::Publications | Section::Media => Some((&LIB_TABS, self.lib_tab)),
            Section::Study => Some((&STUDY_TABS, self.study_tab)),
            Section::Bible if self.bible.is_some() => Some((&["LIVROS"], 0)),
            _ => None,
        };
        let mut picked: Option<usize> = None;
        if let Some((names, cur)) = tabs {
            egui::Panel::top("tabs")
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(theme::card(dark)).inner_margin(egui::Margin { left: 10, right: 10, top: 0, bottom: 0 }))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (i, n) in names.iter().enumerate() {
                            let sel = i == cur;
                            let font = if sel { FontId::new(13.5, theme::bold()) } else { FontId::proportional(13.5) };
                            let col = if sel { theme::accent(dark) } else { theme::text(dark) };
                            let galley = ui.painter().layout_no_wrap(n.to_string(), font, col);
                            let size = egui::vec2(galley.size().x + 16.0, 32.0);
                            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                            ui.painter().galley(egui::pos2(rect.min.x + 8.0, rect.center().y - galley.size().y / 2.0), galley, col);
                            if sel {
                                ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(rect.min.x + 8.0, rect.max.y - 3.0), egui::pos2(rect.max.x - 8.0, rect.max.y)), 0.0, theme::accent(dark));
                            }
                            if resp.clicked() {
                                picked = Some(i);
                            }
                        }
                    });
                });
        }
        if let Some(i) = picked {
            match self.section {
                Section::Publications | Section::Media => {
                    self.lib_tab = i;
                    match i {
                        1 => {
                            self.section = Section::Media;
                            self.load_category("VideoOnDemand", false);
                        }
                        2 => {
                            self.section = Section::Media;
                            self.load_category("Audio", false);
                        }
                        3 => {
                            self.section = Section::Publications;
                            self.pub_cat = 0;
                        }
                        _ => {
                            self.section = Section::Publications;
                            if self.pub_cat == 0 {
                                self.pub_cat = 2;
                            }
                        }
                    }
                }
                Section::Study => self.study_tab = i,
                _ => {}
            }
        }
        if let Some(s) = goto {
            self.go(s);
        }
    }

    /// O título fica no cabeçalho (page_header); aqui só a linha de ajuda, quando houver.
    fn page_title(ui: &mut egui::Ui, _title: &str, sub: &str, dark: bool) {
        if !sub.is_empty() {
            ui.label(RichText::new(sub).size(13.0).color(theme::muted(dark)));
            ui.add_space(6.0);
        }
    }

    fn card<R>(ui: &mut egui::Ui, dark: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        egui::Frame::new()
            .fill(theme::card(dark))
            .corner_radius(2)
            .inner_margin(16)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical(|ui| add(ui)).inner
            })
            .inner
    }

    /// Título de seção da tela inicial, com um texto à direita (ex.: o idioma), como no original.
    fn section_title(ui: &mut egui::Ui, dark: bool, title: &str, right: &str) -> bool {
        let mut clicked = false;
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).font(FontId::new(19.0, theme::bold())));
            if !right.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    clicked = ui.add(egui::Label::new(RichText::new(right).size(13.5).color(theme::accent(dark))).sense(Sense::click())).clicked();
                });
            }
        });
        ui.add_space(4.0);
        clicked
    }

    /// Ladrilho com imagem e legenda embaixo (Kit de Ensino, Favoritos).
    #[allow(clippy::too_many_arguments)]
    fn image_tile(ui: &mut egui::Ui, dark: bool, images: &mut crate::images::Images, url: &str, caption: &str, seed: &str, progress: Option<f32>) -> Tap {
        let w = 78.0;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, w + 34.0), Sense::click());
        if !ui.is_rect_visible(rect) {
            return Tap::None;
        }
        let img = egui::Rect::from_min_size(rect.min, egui::vec2(w, w));
        let _ = seed;
        match images.get(ui.ctx(), url) {
            Some(t) => crate::images::paint_cover(ui, img, &t),
            None if url.is_empty() || images.failed(url) => {
                ui.painter().rect_filled(img, 0.0, Color32::from_gray(0x9e));
                ui.painter().text(img.center(), egui::Align2::CENTER_CENTER, "📖", FontId::proportional(26.0), Color32::WHITE);
            }
            None => {
                ui.painter().rect_filled(img, 0.0, if dark { Color32::from_gray(0x3a) } else { Color32::from_gray(0xdd) });
            }
        }
        if resp.hovered() {
            ui.painter().rect_filled(img, 0.0, Color32::from_white_alpha(30));
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let job = egui::text::LayoutJob::simple(caption.to_string(), FontId::proportional(11.0), theme::text(dark), w);
        let galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
        let clip = egui::Rect::from_min_max(egui::pos2(img.min.x, img.max.y + 2.0), rect.max);
        ui.painter().with_clip_rect(clip).galley(egui::pos2(img.min.x, img.max.y + 3.0), galley, theme::text(dark));
        if let Some(f) = progress {
            Self::paint_download_bar(ui, img, f, dark);
        }
        let resp = resp.on_hover_text(caption);
        if resp.secondary_clicked() {
            Tap::More
        } else if resp.clicked() {
            Tap::Open
        } else {
            Tap::None
        }
    }

    /// Barra de download embaixo da foto de uma publicação (`f` 0..1; < 0 = tamanho ainda desconhecido).
    fn paint_download_bar(ui: &egui::Ui, thumb: egui::Rect, f: f32, dark: bool) {
        let p = ui.painter();
        let bar = egui::Rect::from_min_max(egui::pos2(thumb.min.x, thumb.max.y - 4.0), thumb.max);
        p.rect_filled(thumb, 0.0, Color32::from_black_alpha(70));
        p.rect_filled(bar, 0.0, Color32::from_white_alpha(120));
        let fill = if f >= 0.0 {
            egui::Rect::from_min_max(bar.min, egui::pos2(bar.min.x + bar.width() * f.clamp(0.0, 1.0), bar.max.y))
        } else {
            // um pedaço que corre de um lado ao outro
            let t = (ui.input(|i| i.time) as f32 * 0.8).fract();
            let w = bar.width() * 0.3;
            let x = bar.min.x + (bar.width() + w) * t - w;
            egui::Rect::from_min_max(egui::pos2(x.max(bar.min.x), bar.min.y), egui::pos2((x + w).min(bar.max.x), bar.max.y))
        };
        p.rect_filled(fill, 0.0, theme::accent(dark));
        p.text(thumb.center(), egui::Align2::CENTER_CENTER, "⬇", FontId::proportional(24.0), Color32::WHITE);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }

    fn days_ago(date: &str) -> String {
        let d = NaiveDate::parse_from_str(date.get(..10).unwrap_or(""), "%Y-%m-%d");
        match d {
            Ok(d) => match (today() - d).num_days() {
                n if n <= 0 => "hoje".into(),
                1 => "1 dia atrás".into(),
                n => format!("{n} dias atrás"),
            },
            Err(_) => String::new(),
        }
    }

    fn home(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        let wd = ["Segunda-feira", "Terça-feira", "Quarta-feira", "Quinta-feira", "Sexta-feira", "Sábado", "Domingo"];
        let months = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
        let d = self.day;
        let date_text = format!("{}, {} de {}", wd[d.weekday().num_days_from_monday() as usize], d.day(), months[d.month0() as usize]);
        // faixa branca com a data e o tema do texto diário
        let mut change: Option<i64> = None;
        let mut open_daily = false;
        egui::Frame::new().fill(theme::card(dark)).inner_margin(egui::Margin::symmetric(20, 16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.horizontal(|ui| {
                    let date_w = ui.ctx().fonts_mut(|f| f.layout_no_wrap(format!("📅 {date_text} ›"), FontId::new(19.0, theme::bold()), Color32::WHITE).size().x);
                    ui.add_space(((ui.available_width() - date_w - 70.0) / 2.0).max(0.0));
                    if ui.add(egui::Button::new(RichText::new("‹").size(18.0).color(theme::muted(dark))).frame(false)).on_hover_text("Dia anterior").clicked() {
                        change = Some(-1);
                    }
                    let r = ui.add(egui::Label::new(RichText::new(format!("📅 {date_text} ›")).font(FontId::new(19.0, theme::bold())).color(theme::accent(dark))).sense(Sense::click()));
                    if r.on_hover_text("Abrir o texto diário").clicked() {
                        open_daily = true;
                    }
                    if ui.add(egui::Button::new(RichText::new("›").size(18.0).color(theme::muted(dark))).frame(false)).on_hover_text("Dia seguinte").clicked() {
                        change = Some(1);
                    }
                });
                match &self.daily {
                    Some((_, Ok(doc))) => {
                        let theme_line = doc.blocks.first().map(|b| b.text()).unwrap_or_default();
                        ui.label(RichText::new(reader::short(&theme_line, 160)).size(14.0));
                    }
                    Some((_, Err(e))) => {
                        ui.label(RichText::new(e).size(13.0).color(theme::muted(dark)));
                        if ui.small_button("Tentar de novo").clicked() {
                            change = Some(99);
                        }
                    }
                    None => {
                        ui.spinner();
                    }
                }
                if d != today() && ui.small_button("Hoje").clicked() {
                    change = Some(0);
                }
            });
        });
        if let Some(c) = change {
            self.day = match c {
                0 => today(),
                99 => self.day,
                n => self.day + Duration::days(n),
            };
            self.daily = None;
            self.load_daily(self.day);
        }
        if open_daily {
            if let Some((d, Ok(doc))) = &self.daily {
                let loc = Loc {
                    key_symbol: format!("es{:02}", d.year() % 100),
                    meps: self.meps(),
                    track: Some(d.month() as i64 * 100 + d.day() as i64),
                    kind: 0,
                    title: doc.title.clone(),
                    ..Default::default()
                };
                let doc = doc.clone();
                self.open_plain(doc, loc);
                return;
            }
        }
        let lang = store::lang_name(&self.settings.lang).to_string();
        let meps = self.catalog_meps();
        let (toolbox, news) = match &self.catalog {
            Some(c) => {
                if !matches!(&self.home_lists, Some((m, _, _)) if *m == meps) {
                    self.home_lists = Some((meps, c.curated(meps, catalog::LIST_TEACHING_TOOLBOX), c.whats_new(meps, 60)));
                }
                let h = self.home_lists.as_ref().unwrap();
                (h.1.clone(), h.2.clone())
            }
            None => (Vec::new(), Vec::new()),
        };
        let favs = self.ud.favorites();
        let mut open_fav: Option<Loc> = None;
        let mut pick: Option<(PubRow, bool)> = None;
        let mut go_lang = false;
        let mut get_catalog = false;
        let mut open_url: Option<&str> = None;
        egui::Frame::new().inner_margin(egui::Margin { left: 28, right: 20, top: 0, bottom: 20 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            // Favoritos
            Self::section_title(ui, dark, "Favoritos", "");
            if favs.is_empty() {
                let (r, _) = ui.allocate_exact_size(egui::vec2(128.0, 84.0), Sense::hover());
                ui.painter().rect_stroke(r, 0.0, egui::Stroke::new(1.0, theme::muted(dark).gamma_multiply(0.4)), egui::StrokeKind::Inside);
                let job = egui::text::LayoutJob::simple("Suas publicações favoritas serão exibidas aqui.".into(), FontId::proportional(11.5), theme::muted(dark), 110.0);
                let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
                ui.painter().galley(r.center() - g.size() / 2.0, g, theme::muted(dark));
            } else {
                ui.horizontal_wrapped(|ui| {
                    for f in &favs {
                        let title = if f.title.is_empty() { f.key_symbol.clone() } else { f.title.clone() };
                        let url = self.catalog.as_ref().and_then(|c| c.thumb_for(meps, &f.key_symbol, f.issue / 100)).unwrap_or_default();
                        if Self::image_tile(ui, dark, &mut self.images, &url, &title, &f.key_symbol, None) == Tap::Open {
                            open_fav = Some(f.clone());
                        }
                    }
                });
            }
            // Kit de Ensino (lista 2 do catálogo)
            if Self::section_title(ui, dark, "Kit de Ensino", &lang) {
                go_lang = true;
            }
            if self.catalog.is_none() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Baixe o catálogo para ver o Kit de Ensino e as Novidades.").color(theme::muted(dark)));
                    if self.jobs.contains_key("catalogo") {
                        ui.spinner();
                    } else if ui.button("⬇ Baixar o catálogo").clicked() {
                        get_catalog = true;
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    for r in &toolbox {
                        let cap = if r.short_title.is_empty() { r.display() } else { r.short_title.clone() };
                        let prog = self.pub_progress(r);
                        match Self::image_tile(ui, dark, &mut self.images, &r.image_url(), &cap, &r.key_symbol, prog) {
                            Tap::Open => pick = Some((r.clone(), false)),
                            Tap::More => pick = Some((r.clone(), true)),
                            Tap::None => {}
                        }
                    }
                });
            }
            // Novidades
            if !news.is_empty() {
                if Self::section_title(ui, dark, "Novidades", &lang) {
                    go_lang = true;
                }
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                ui.horizontal_wrapped(|ui| {
                    for r in &news {
                        let sub = format!("{} • {}", reader::short(&lang, 10), Self::days_ago(&r.cataloged));
                        let right = if r.size > 0 { store::human_size(r.size as u64) } else { String::new() };
                        let kind = if r.issue > 0 { r.title.clone() } else { r.kind_name().to_string() };
                        let prog = self.pub_progress(r);
                        match Self::pub_card_ex(ui, dark, &mut self.images, &r.image_url(), &kind, &r.display(), &sub, &right, &r.key_symbol, prog) {
                            Tap::Open => pick = Some((r.clone(), false)),
                            Tap::More => pick = Some((r.clone(), true)),
                            Tap::None => {}
                        }
                    }
                });
            }
            // On-line (atalhos para os sites oficiais; ícones simples, sem os logotipos)
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 8.0);
            Self::section_title(ui, dark, "On-line", "");
            ui.horizontal_wrapped(|ui| {
                for (icon, name, url, col) in [
                    ("🌐", "Site oficial", "https://www.jw.org", Color32::from_rgb(0x48, 0x6c, 0xa0)),
                    ("📺", "Broadcasting", "https://tv.jw.org", Color32::from_rgb(0x98, 0x98, 0x98)),
                    ("📚", "Biblioteca On-line", "https://wol.jw.org", Color32::from_rgb(0x78, 0x9c, 0xc8)),
                    ("💝", "Donativos", "https://donate.jw.org", Color32::from_rgb(0x48, 0x6c, 0xa0)),
                    ("❓", "Ajuda", "https://www.jw.org/finder?docid=1011214", Color32::from_rgb(0xb4, 0xb4, 0xb4)),
                ] {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(64.0, 84.0), Sense::click());
                    let sq = egui::Rect::from_min_size(rect.min, egui::vec2(64.0, 64.0));
                    ui.painter().rect_filled(sq, 0.0, if resp.hovered() { col.gamma_multiply(0.85) } else { col });
                    ui.painter().text(sq.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(26.0), Color32::WHITE);
                    ui.painter().text(egui::pos2(sq.min.x, sq.max.y + 3.0), egui::Align2::LEFT_TOP, name, FontId::proportional(11.0), theme::text(dark));
                    if resp.on_hover_text(url).clicked() {
                        open_url = Some(url);
                    }
                }
            });
        });
        if let Some(f) = open_fav {
            self.open_favorite(&f);
        }
        if let Some((r, more)) = pick {
            self.tap_pub(r, more);
        }
        if go_lang {
            self.go(Section::Settings);
        }
        if get_catalog {
            self.update_catalog();
        }
        if let Some(u) = open_url {
            net::open_external(u);
        }
    }

    /// Bíblia em língua de sinais: só existe em vídeo (GETPUBMEDIALINKS `pub=nwt&booknum=B`, MP4 por capítulo).
    /// Mesmos blocos de livros (nomes em português do mepsunit.db); ao escolher um livro aparecem os capítulos
    /// que já existem em vídeo; clicar toca o capítulo na qualidade escolhida nas Configurações.
    fn sign_bible_ui(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        let lang = self.lang();
        // --read <livro> <capítulo>: abre o livro (a lista de capítulos em vídeo)
        if let Some((b, c)) = self.pending_chapter.take() {
            self.bible_book = Some(b.saturating_sub(1).min(65));
            self.sign_autoplay = Some(c as i64);
        }
        match self.bible_book {
            None => {
                ui.label(RichText::new("Em língua de sinais, a Bíblia é em vídeo: escolha o livro e o capítulo.").color(theme::muted(dark)));
                ui.add_space(4.0);
                let mut pick: Option<usize> = None;
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for (title, range, cols) in [("ESCRITURAS HEBRAICO-ARAMAICAS", 0..39, 4usize), ("ESCRITURAS GREGAS CRISTÃS", 39..66, 4)] {
                        ui.label(RichText::new(title).font(FontId::new(17.0, theme::bold())));
                        ui.add_space(4.0);
                        let w = ui.available_width().min(900.0);
                        let tw = (w - (cols as f32 - 1.0) * 2.0) / cols as f32;
                        for r in 0..range.len().div_ceil(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                                for c in 0..cols {
                                    let i = range.start + r * cols + c;
                                    if i >= range.end {
                                        break;
                                    }
                                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(tw, 46.0), Sense::click());
                                    let base = theme::bible_tile(i + 1);
                                    ui.painter().rect_filled(rect, 0.0, if resp.hovered() { base.lerp_to_gamma(Color32::WHITE, 0.15) } else { base });
                                    ui.painter().text(egui::pos2(rect.min.x + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, crate::booknames::PT[i], FontId::proportional(13.5), Color32::WHITE);
                                    if resp.clicked() {
                                        pick = Some(i);
                                    }
                                }
                            });
                            ui.add_space(2.0);
                        }
                        ui.add_space(14.0);
                    }
                });
                if let Some(i) = pick {
                    self.bible_book = Some(i);
                }
            }
            Some(bi) => {
                let book = bi as i64 + 1;
                let mut back = false;
                ui.horizontal(|ui| {
                    if ui.button("‹ Livros").clicked() {
                        back = true;
                    }
                    ui.label(RichText::new(crate::booknames::PT[bi]).font(FontId::new(20.0, theme::bold())));
                });
                if back {
                    self.bible_book = None;
                    return;
                }
                let key = format!("sinais-biblia:{lang}:{book}");
                if !self.sign_bible.contains_key(&book) && !self.jobs.contains_key(&key) {
                    let l2 = lang.clone();
                    self.spawn(&key, "Procurando os vídeos do livro", move |tx, _| {
                        let res = net::media_links(&l2, Some(&format!("nwt&booknum={book}")), None, None, None, "MP4").map(|links| {
                            // marcações dos versículos: vêm só em alguns arquivos do capítulo (ex.: o de 720p); valem para todos
                            let mut by: std::collections::BTreeMap<i64, (Vec<(String, String, u64)>, Vec<crate::player::Marker>)> = std::collections::BTreeMap::new();
                            for f in links.of("MP4") {
                                if f.track > 0 && !f.url.ends_with(".zip") {
                                    let e = by.entry(f.track).or_default();
                                    e.0.push((f.label.clone(), f.url.clone(), f.size));
                                    if e.1.is_empty() && !f.markers.is_empty() {
                                        e.1 = f.markers.clone();
                                    }
                                }
                            }
                            by.into_iter().map(|(t, (files, marks))| (t, files, marks)).collect::<Vec<_>>()
                        });
                        let _ = tx.send(Msg::SignBook { book, res });
                        Ok(())
                    });
                }
                let pref = self.settings.video_res.clone();
                let mut play: Option<(String, String, Vec<crate::player::Marker>)> = None;
                match self.sign_bible.get(&book) {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Procurando os vídeos…").color(theme::muted(dark)));
                        });
                    }
                    Some(Err(_)) => {
                        ui.label(RichText::new("Este livro ainda não está disponível em vídeo nesta língua de sinais.").color(theme::muted(dark)));
                    }
                    Some(Ok(chs)) if chs.is_empty() => {
                        ui.label(RichText::new("Este livro ainda não está disponível em vídeo nesta língua de sinais.").color(theme::muted(dark)));
                    }
                    Some(Ok(chs)) => {
                        ui.label(RichText::new("Capítulos em vídeo").color(theme::muted(dark)));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                            // --read <livro> <capítulo>: toca o capítulo assim que a lista chega
                            if let Some(want) = self.sign_autoplay.take() {
                                if let Some((ch, files, marks)) = chs.iter().find(|c| c.0 == want) {
                                    if let Some(f) = files.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| files.last()) {
                                        play = Some((f.1.clone(), format!("{} {ch}", crate::booknames::PT[bi]), marks.clone()));
                                    }
                                }
                            }
                            for (ch, files, marks) in chs {
                                let (rect, resp) = ui.allocate_exact_size(egui::vec2(56.0, 56.0), Sense::click());
                                let base = theme::bible_tile(bi + 1);
                                ui.painter().rect_filled(rect, 0.0, if resp.hovered() { base.lerp_to_gamma(Color32::WHITE, 0.15) } else { base });
                                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, format!("{ch}"), FontId::proportional(16.0), Color32::WHITE);
                                if resp.on_hover_text("Tocar o vídeo deste capítulo").clicked() {
                                    let f = files.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| files.last());
                                    if let Some(f) = f {
                                        play = Some((f.1.clone(), format!("{} {ch}", crate::booknames::PT[bi]), marks.clone()));
                                    }
                                }
                            }
                        });
                    }
                }
                if let Some((src, title, marks)) = play {
                    self.play_media(&src, &title);
                    self.player.markers = marks;
                }
            }
        }
    }

    fn bible_ui(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        // língua de sinais: a Bíblia é em vídeo
        if store::is_sign(&self.settings.lang) {
            self.sign_bible_ui(ui);
            return;
        }
        let Some(ep) = self.bible.clone() else {
            Self::page_title(ui, "Bíblia", "", dark);
            let busy = self.jobs.contains_key("biblia") || self.jobs.keys().any(|k| k.starts_with("abrir:"));
            let mut start = false;
            Self::card(ui, dark, |ui| {
                ui.label(RichText::new("A Bíblia ainda não foi baixada neste computador.").size(16.0));
                ui.label(RichText::new("Ela fica guardada para ler sem internet, com marcações e notas por versículo.").color(theme::muted(dark)));
                ui.add_space(6.0);
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Preparando a Bíblia…");
                    });
                } else if ui.button(RichText::new("⬇  Baixar a Bíblia").size(16.0)).clicked() {
                    start = true;
                }
            });
            if start {
                self.download_bible();
            }
            return;
        };
        match self.bible_book {
            None => {
                // Como no original: duas colunas, nomes completos em blocos coloridos por grupo de livros
                let mut pick: Option<usize> = None;
                let avail = ui.available_width();
                let side_by_side = avail > 820.0;
                let gap = 24.0;
                let colw = if side_by_side { (avail - gap) * 4.0 / 7.0 } else { avail };
                let colw2 = if side_by_side { avail - gap - colw } else { avail };
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let mut group = |ui: &mut egui::Ui, title: &str, range: std::ops::Range<usize>, cols: usize, width: f32| {
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.label(RichText::new(title).font(FontId::new(17.0, theme::bold())));
                            ui.add_space(4.0);
                            let tw = (width - (cols as f32 - 1.0) * 2.0) / cols as f32;
                            let rows = range.len().div_ceil(cols);
                            for r in 0..rows {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                                    for c in 0..cols {
                                        let i = range.start + r * cols + c;
                                        if i >= range.end {
                                            break;
                                        }
                                        let Some(b) = ep.books.get(i) else { continue };
                                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(tw, 46.0), Sense::click());
                                        let base = theme::bible_tile(i + 1);
                                        let fill = if resp.hovered() { base.lerp_to_gamma(Color32::WHITE, 0.15) } else { base };
                                        ui.painter().rect_filled(rect, 0.0, fill);
                                        let name = reader::short(&b.name, ((tw - 14.0) / 7.2) as usize);
                                        ui.painter().text(egui::pos2(rect.min.x + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, name, FontId::proportional(13.5), Color32::WHITE);
                                        if resp.on_hover_text(&b.name).clicked() {
                                            pick = Some(i);
                                        }
                                    }
                                });
                                ui.add_space(2.0);
                            }
                        });
                    };
                    if side_by_side {
                        ui.horizontal_top(|ui| {
                            group(ui, "ESCRITURAS HEBRAICO-ARAMAICAS", 0..39, 4, colw);
                            ui.add_space(gap - 8.0);
                            group(ui, "ESCRITURAS GREGAS CRISTÃS", 39..66, 3, colw2);
                        });
                    } else {
                        group(ui, "ESCRITURAS HEBRAICO-ARAMAICAS", 0..39, 4, colw);
                        ui.add_space(16.0);
                        group(ui, "ESCRITURAS GREGAS CRISTÃS", 39..66, 3, colw2);
                    }
                });
                if let Some(p) = pick {
                    if ep.books[p].chapters.len() == 1 {
                        self.open_chapter(p, 0);
                    } else {
                        self.bible_book = Some(p);
                    }
                }
            }
            Some(bi) => {
                let book = ep.books[bi].clone();
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("‹ Livros").size(14.0)).frame(false)).clicked() {
                        self.bible_book = None;
                    }
                    ui.label(RichText::new(book.name.to_uppercase()).font(FontId::new(17.0, theme::bold())));
                });
                ui.add_space(6.0);
                let mut pick: Option<usize> = None;
                let base = theme::bible_tile(bi + 1);
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                    ui.horizontal_wrapped(|ui| {
                        for c in 0..book.chapters.len() {
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(64.0, 52.0), Sense::click());
                            let fill = if resp.hovered() { base.lerp_to_gamma(Color32::WHITE, 0.15) } else { base };
                            ui.painter().rect_filled(rect, 0.0, fill);
                            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, format!("{}", c + 1), FontId::proportional(16.0), Color32::WHITE);
                            if resp.clicked() {
                                pick = Some(c);
                            }
                        }
                    });
                });
                if let Some(c) = pick {
                    self.open_chapter(bi, c);
                }
            }
        }
    }

    /// Cartão de publicação como na Biblioteca do original: miniatura quadrada à esquerda,
    /// título, linha de detalhes embaixo (ano • idioma) e tamanho à direita.
    #[allow(clippy::too_many_arguments)]
    fn pub_card(ui: &mut egui::Ui, dark: bool, images: &mut crate::images::Images, url: &str, kind: &str, title: &str, sub: &str, right: &str, seed: &str) -> bool {
        Self::pub_card_ex(ui, dark, images, url, kind, title, sub, right, seed, None) == Tap::Open
    }

    /// Igual a `pub_card`, com a barra de download embaixo da foto (`progress`: 0..1, ou < 0 enquanto
    /// ainda não se sabe o tamanho) e o clique direito para "mais opções".
    #[allow(clippy::too_many_arguments)]
    fn pub_card_ex(ui: &mut egui::Ui, dark: bool, images: &mut crate::images::Images, url: &str, kind: &str, title: &str, sub: &str, right: &str, seed: &str, progress: Option<f32>) -> Tap {
        // largura: quantos cartões de ~292 px cabem na linha, ocupando a linha toda
        let avail = ui.max_rect().width();
        let n = ((avail + 6.0) / 298.0).floor().max(1.0);
        let size = egui::vec2(((avail - (n - 1.0) * 6.0) / n).floor() - 0.5, 84.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if !ui.is_rect_visible(rect) {
            return Tap::None;
        }
        let p = ui.painter();
        p.rect_filled(rect, 0.0, theme::card(dark));
        if resp.hovered() {
            p.rect_filled(rect, 0.0, Color32::from_black_alpha(10));
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let thumb = egui::Rect::from_min_size(rect.min, egui::vec2(84.0, 84.0));
        let _ = seed;
        match images.get(ui.ctx(), url) {
            Some(t) => crate::images::paint_cover(ui, thumb, &t),
            None if url.is_empty() || images.failed(url) => {
                // sem imagem: bloco cinza com ícone, como o original
                p.rect_filled(thumb, 0.0, Color32::from_gray(0x9e));
                p.text(thumb.center(), egui::Align2::CENTER_CENTER, "📖", FontId::proportional(28.0), Color32::WHITE);
            }
            None => {
                p.rect_filled(thumb, 0.0, if dark { Color32::from_gray(0x3a) } else { Color32::from_gray(0xdd) });
            }
        }
        let tx = thumb.max.x + 10.0;
        let tw = rect.max.x - tx - 8.0;
        let mut y = rect.min.y + 6.0;
        if !kind.is_empty() {
            p.text(egui::pos2(tx, y), egui::Align2::LEFT_TOP, reader::short(kind, 40), FontId::proportional(11.5), theme::muted(dark));
            y += 15.0;
        }
        let job = egui::text::LayoutJob::simple(title.to_string(), FontId::proportional(13.5), theme::text(dark), tw);
        let galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
        let clip = egui::Rect::from_min_max(egui::pos2(tx, y), egui::pos2(rect.max.x - 6.0, y + 17.5 * 2.0));
        ui.painter().with_clip_rect(clip).galley(egui::pos2(tx, y), galley, theme::text(dark));
        let p = ui.painter();
        p.text(egui::pos2(tx, rect.max.y - 6.0), egui::Align2::LEFT_BOTTOM, reader::short(sub, 34), FontId::proportional(11.5), theme::muted(dark));
        let right = match progress {
            Some(f) if f >= 0.0 => format!("{:.0}%", f * 100.0),
            Some(_) => "…".to_string(),
            None => right.to_string(),
        };
        if !right.is_empty() {
            p.text(egui::pos2(rect.max.x - 8.0, rect.max.y - 6.0), egui::Align2::RIGHT_BOTTOM, right, FontId::proportional(11.5), theme::muted(dark));
        }
        if let Some(f) = progress {
            Self::paint_download_bar(ui, thumb, f, dark);
        }
        if resp.secondary_clicked() {
            Tap::More
        } else if resp.clicked() {
            Tap::Open
        } else {
            Tap::None
        }
    }

    /// Publicação em língua de sinais aberta na própria aba: capa e título (do catálogo do idioma escrito) e a lista
    /// das partes em vídeo (GETPUBMEDIALINKS `pub=<símbolo>` na língua de sinais); clicar toca a parte.
    fn sign_pub_view(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        let Some((row, parts)) = self.sign_pub.clone() else { return };
        let lang = self.lang();
        let mut back = false;
        let mut play: Option<(String, String, Vec<crate::player::Marker>, i64)> = None;
        ui.horizontal(|ui| {
            if ui.button("‹ Publicações").clicked() {
                back = true;
            }
        });
        let pref = self.settings.video_res.clone();
        let toc = self.sign_toc.as_ref().and_then(|t| t.1.clone()).and_then(|r| r.ok());
        let parts_ok: Vec<SignPart> = parts.as_ref().and_then(|p| p.as_ref().ok()).cloned().unwrap_or_default();
        if let (Some(tabs), false) = (toc.as_ref(), parts_ok.is_empty()) {
            // como no original: título grande, abas (ÍNDICE, QUADROS…), separações e linhas com capa e duração
            ui.add_space(4.0);
            ui.label(RichText::new(row.display()).font(FontId::new(26.0, theme::bold())).color(theme::text(dark)));
            ui.label(RichText::new(format!("Em vídeo em {}", store::lang_name(&lang))).color(theme::muted(dark)));
            ui.add_space(6.0);
            if tabs.len() > 1 {
                ui.horizontal(|ui| {
                    for (i, t) in tabs.iter().enumerate() {
                        let sel = self.sign_tab == i;
                        let g = ui.painter().layout_no_wrap(t.title.to_uppercase(), FontId::new(15.0, theme::bold()), Color32::WHITE);
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(g.size().x + 28.0, 40.0), Sense::click());
                        let c = if sel { theme::text(dark) } else { theme::muted(dark) };
                        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, t.title.to_uppercase(), FontId::new(15.0, theme::bold()), c);
                        if sel {
                            ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(r.min.x + 10.0, r.max.y - 3.0), egui::pos2(r.max.x - 10.0, r.max.y)), 1.5, theme::accent(dark));
                        }
                        if resp.clicked() {
                            self.sign_tab = i;
                        }
                    }
                });
                ui.add_space(6.0);
            }
            let tab = tabs.get(self.sign_tab.min(tabs.len() - 1)).cloned();
            let mut download: Option<(String, String)> = None;
            if let Some(tab) = tab {
                let mut area = egui::ScrollArea::vertical().id_salt(("sinais-indice", self.sign_tab)).auto_shrink([false, false]);
                // teste: BIBLIOTECA_TESTE_ROLAR=N rola o índice N pontos para baixo
                if let Some(y) = std::env::var("BIBLIOTECA_TESTE_ROLAR").ok().and_then(|v| v.parse::<f32>().ok()) {
                    area = area.vertical_scroll_offset(y);
                }
                area.show(ui, |ui| {
                    ui.set_max_width(1000.0);
                    for item in &tab.items {
                        match item {
                            crate::signrefs::TocItem::Section(t) => {
                                ui.add_space(16.0);
                                ui.label(RichText::new(t.to_uppercase()).font(FontId::new(22.0, theme::bold())).color(theme::text(dark)));
                                ui.add_space(8.0);
                            }
                            crate::signrefs::TocItem::Doc { context, title, track, thumb } => {
                                let part = track.and_then(|t| parts_ok.iter().find(|p| p.0 == t));
                                let file = part.and_then(|p| p.2.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| p.2.last()));
                                let w = ui.available_width();
                                let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, SIGN_ROW_H), if part.is_some() { Sense::click() } else { Sense::hover() });
                                let thumb_r = egui::Rect::from_min_size(rect.min, egui::vec2(SIGN_THUMB, SIGN_THUMB));
                                let tex = thumb.as_ref().and_then(|f| self.sign_thumbs.get(f).cloned()).and_then(|p| reader::load_texture(&mut self.ref_textures, ui.ctx(), &p));
                                let p = ui.painter();
                                if resp.hovered() && part.is_some() {
                                    p.rect_filled(rect.expand(3.0), 4.0, theme::card(dark));
                                }
                                match &tex {
                                    Some(t) => crate::images::paint_cover(ui, thumb_r, t),
                                    None => {
                                        p.rect_filled(thumb_r, 0.0, Color32::from_gray(0x4a));
                                    }
                                }
                                // duração no canto da capa: "▷ 21:45"
                                if let Some(d) = part.map(|p| p.4).filter(|d| *d > 0.0) {
                                    let txt = format!("▷ {}", crate::player::mmss(d));
                                    let g = p.layout_no_wrap(txt, FontId::proportional(13.0), Color32::WHITE);
                                    let br = egui::Rect::from_min_size(egui::pos2(thumb_r.min.x, thumb_r.max.y - g.size().y - 8.0), g.size() + egui::vec2(10.0, 8.0));
                                    p.rect_filled(br, 0.0, Color32::from_black_alpha(170));
                                    p.galley(br.min + egui::vec2(5.0, 4.0), g, Color32::WHITE);
                                }
                                // contexto ("CAPÍTULO 1") e título na cor dos links
                                let tx = thumb_r.max.x + 16.0;
                                let tw = (rect.max.x - tx - if part.is_some() { 64.0 } else { 12.0 }).max(80.0);
                                let mut y = rect.min.y + 2.0;
                                if !context.is_empty() {
                                    let g = p.layout(context.clone(), FontId::proportional(14.0), theme::text(dark), tw);
                                    let h = g.size().y;
                                    p.galley(egui::pos2(tx, y), g, theme::text(dark));
                                    y += h + 2.0;
                                }
                                let g = p.layout(title.clone(), FontId::proportional(17.0), theme::link(dark), tw);
                                p.galley(egui::pos2(tx, y), g, theme::link(dark));
                                // baixar o vídeo (nuvem com seta); baixado = ✓
                                if let Some(f) = file {
                                    let local = store::media_dir().join(store::safe_name(f.1.rsplit('/').next().unwrap_or("video.mp4")));
                                    let c = egui::pos2(rect.max.x - 32.0, rect.min.y + 26.0);
                                    let dr = egui::Rect::from_center_size(c, egui::vec2(40.0, 40.0));
                                    let dresp = ui.interact(dr, ui.id().with(("sinais-baixar", f.1.as_str())), Sense::click());
                                    let p = ui.painter();
                                    let col = theme::link(dark);
                                    if self.jobs.contains_key(&format!("baixar-midia:{}", f.1)) {
                                        p.text(c, egui::Align2::CENTER_CENTER, "…", FontId::proportional(20.0), col);
                                    } else if local.exists() {
                                        p.text(c, egui::Align2::CENTER_CENTER, "✓", FontId::proportional(20.0), col);
                                    } else {
                                        if dresp.hovered() {
                                            p.circle_filled(c, 19.0, theme::card(dark));
                                        }
                                        draw_cloud(p, c, col, if dresp.hovered() { theme::card(dark) } else { ui.visuals().panel_fill });
                                        if dresp.on_hover_text("Baixar o vídeo").clicked() {
                                            download = Some((f.1.clone(), title.clone()));
                                        }
                                    }
                                }
                                if resp.on_hover_text("Tocar").clicked() {
                                    if let (Some(pt), Some(f)) = (part, file) {
                                        let local = store::media_dir().join(store::safe_name(f.1.rsplit('/').next().unwrap_or("video.mp4")));
                                        let src = if local.exists() { local.to_string_lossy().to_string() } else { f.1.clone() };
                                        play = Some((src, pt.1.clone(), pt.3.clone(), pt.0));
                                    }
                                }
                                ui.add_space(SIGN_ROW_GAP);
                            }
                        }
                    }
                });
            }
            if let Some((url, title)) = download {
                let name = url.rsplit('/').next().unwrap_or("video.mp4").to_string();
                let dest = store::media_dir().join(store::safe_name(&name));
                self.spawn(&format!("baixar-midia:{url}"), &format!("Baixando {}", reader::short(&title, 24)), move |_, p| net::download(&url, &dest, p));
            }
            // teste: BIBLIOTECA_TESTE_FAIXA=N toca a parte N assim que o índice aparece
            static FAIXA_I: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if let Some(n) = std::env::var("BIBLIOTECA_TESTE_FAIXA").ok().and_then(|v| v.parse::<i64>().ok()) {
                if !FAIXA_I.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    if let Some((track, title, files, marks, _)) = parts_ok.iter().find(|p| p.0 == n) {
                        if let Some(f) = files.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| files.last()) {
                            play = Some((f.1.clone(), title.clone(), marks.clone(), *track));
                        }
                    }
                }
            }
            if back {
                self.sign_pub = None;
                self.sign_toc = None;
            }
            if let Some((src, title, marks, track)) = play {
                self.play_media(&src, &title);
                self.player.markers = marks;
                let (sym, issue) = row.api_pub();
                let c = (lang.clone(), sym, issue, track);
                self.sign_ctx = Some(c.clone());
                self.load_sign_refs(c);
            }
            return;
        }
        // sem o índice (ainda lendo ou a publicação não tem): a lista simples das partes
        ui.add_space(4.0);
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(120.0, 120.0), Sense::hover());
            match self.images.get(ui.ctx(), &row.image_url()) {
                Some(t) => crate::images::paint_cover(ui, rect, &t),
                None => {
                    ui.painter().rect_filled(rect, 0.0, Color32::from_gray(0x9e));
                }
            }
            ui.vertical(|ui| {
                ui.label(RichText::new(row.display()).font(FontId::new(20.0, theme::bold())));
                ui.label(RichText::new(format!("Em vídeo em {}", store::lang_name(&lang))).color(theme::muted(dark)));
            });
        });
        ui.add_space(8.0);
        let index_loading = self.sign_toc.as_ref().is_some_and(|t| t.1.is_none());
        match &parts {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Procurando os vídeos…").color(theme::muted(dark)));
                });
            }
            Some(Ok(list)) if index_loading && !list.is_empty() => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Lendo o índice…").color(theme::muted(dark)));
                });
            }
            Some(Err(_)) => {
                ui.label(RichText::new(format!("Esta publicação ainda não tem versão em {}.", store::lang_name(&lang))).color(theme::muted(dark)));
            }
            Some(Ok(list)) if list.is_empty() => {
                ui.label(RichText::new(format!("Esta publicação ainda não tem vídeos em {}.", store::lang_name(&lang))).color(theme::muted(dark)));
            }
            Some(Ok(list)) => {
                // teste: BIBLIOTECA_TESTE_FAIXA=N toca a parte N assim que a lista aparece
                static FAIXA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                if let Some(n) = std::env::var("BIBLIOTECA_TESTE_FAIXA").ok().and_then(|v| v.parse::<i64>().ok()) {
                    if !FAIXA.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        if let Some((track, title, files, marks, _)) = list.iter().find(|p| p.0 == n) {
                            if let Some(f) = files.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| files.last()) {
                                play = Some((f.1.clone(), title.clone(), marks.clone(), *track));
                            }
                        }
                    }
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_max_width(900.0);
                    for (track, title, files, marks, _) in list {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), Sense::click());
                        let p = ui.painter();
                        p.rect_filled(rect, 0.0, if resp.hovered() { theme::card(dark).gamma_multiply(0.9) } else { theme::card(dark) });
                        let num = egui::Rect::from_min_size(rect.min, egui::vec2(52.0, 52.0));
                        p.rect_filled(num, 0.0, theme::accent(dark));
                        p.text(num.center(), egui::Align2::CENTER_CENTER, if resp.hovered() { "▶".to_string() } else { track.to_string() }, FontId::proportional(16.0), Color32::WHITE);
                        p.text(egui::pos2(num.max.x + 12.0, rect.center().y), egui::Align2::LEFT_CENTER, reader::short(title, 90), FontId::proportional(15.0), theme::text(dark));
                        if !marks.is_empty() {
                            p.text(egui::pos2(rect.max.x - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, format!("{} marcações", marks.len()), FontId::proportional(12.0), theme::muted(dark));
                        }
                        if resp.clicked() {
                            if let Some(f) = files.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| files.last()) {
                                play = Some((f.1.clone(), title.clone(), marks.clone(), *track));
                            }
                        }
                        ui.add_space(3.0);
                    }
                });
            }
        }
        if back {
            self.sign_pub = None;
            self.sign_toc = None;
        }
        if let Some((src, title, marks, track)) = play {
            self.play_media(&src, &title);
            self.player.markers = marks;
            let (sym, issue) = row.api_pub();
            let c = (lang.clone(), sym, issue, track);
            self.sign_ctx = Some(c.clone());
            self.load_sign_refs(c);
        }
    }

    fn publications(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        if store::is_sign(&self.settings.lang) && self.lib_tab != 3 && self.sign_pub.is_some() {
            self.sign_pub_view(ui);
            return;
        }
        if store::is_sign(&self.settings.lang) && self.lib_tab != 3 {
            // língua de sinais: o catálogo do idioma escrito associado; o clique abre os vídeos em sinais
            ui.label(RichText::new(format!("Mesmas publicações de {}, em vídeo em {}.", store::lang_name(&store::text_language(&self.settings.lang)), store::lang_name(&self.settings.lang))).color(theme::muted(dark)));
        }
        Self::page_title(ui, "Publicações", "", dark);
        let mut pick_file = false;
        ui.horizontal_wrapped(|ui| {
            if self.lib_tab != 3 && self.pub_cat == 0 {
                self.pub_cat = 2;
            }
            for (k, name) in catalog::CATEGORIES.iter().copied().filter(|_| self.lib_tab != 3) {
                if ui.selectable_label(self.pub_cat == k, name).clicked() {
                    self.pub_cat = k;
                }
            }
            ui.separator();
            if ui.button("📂 Abrir arquivo do computador (.jwpub, .epub)…").clicked() {
                pick_file = true;
            }
        });
        if pick_file {
            if let Some(p) = rfd::FileDialog::new().add_filter("Publicações", &["jwpub", "epub"]).pick_file() {
                self.open_file(p);
            }
        }
        ui.add(egui::TextEdit::singleline(&mut self.pub_filter).hint_text("Filtrar por título…").desired_width(320.0));
        ui.add_space(6.0);
        let filter = self.pub_filter.to_lowercase();
        if self.lib_tab == 3 || self.pub_cat == 0 {
            let list: Vec<LocalPub> = self.local.iter().filter(|l| l.lang == self.settings.lang).cloned().collect();
            // miniaturas pelo catálogo (mesma publicação/edição)
            let meps = self.catalog_meps();
            let thumbs: HashMap<(String, i64), String> = match &self.catalog {
                Some(c) => list.iter().filter_map(|l| c.thumb_for(meps, &l.sym, l.issue).map(|u| ((l.sym.clone(), l.issue), u))).collect(),
                None => HashMap::new(),
            };
            let mut open: Option<LocalPub> = None;
            let mut remove: Option<LocalPub> = None;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if list.is_empty() {
                    Self::card(ui, dark, |ui| {
                        ui.label("Nenhuma publicação baixada ainda.");
                        ui.label(RichText::new("Escolha uma categoria acima para ver o catálogo e baixar.").color(theme::muted(dark)));
                    });
                }
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                ui.horizontal_wrapped(|ui| {
                    for l in list.iter().filter(|l| filter.is_empty() || l.title.to_lowercase().contains(&filter)) {
                        let lang = store::lang_name(&l.lang);
                        let size = std::fs::metadata(&l.file).map(|m| store::human_size(m.len())).unwrap_or_default();
                        let url = thumbs.get(&(l.sym.clone(), l.issue)).cloned().unwrap_or_default();
                        if Self::pub_card(ui, dark, &mut self.images, &url, &l.format, &l.title, lang, &size, &l.sym) {
                            open = Some(l.clone());
                        }
                    }
                });
                if !list.is_empty() {
                    ui.add_space(8.0);
                    ui.collapsing("Apagar publicações baixadas", |ui| {
                        for l in &list {
                            ui.horizontal(|ui| {
                                ui.label(format!("{} ({})", l.title, l.format));
                                if ui.small_button("Apagar").clicked() {
                                    remove = Some(l.clone());
                                }
                            });
                        }
                    });
                }
            });
            if let Some(l) = open {
                self.open_local(&l);
            }
            if let Some(l) = remove {
                if l.file.starts_with(&store::data_dir().to_string_lossy().to_string()) {
                    let _ = std::fs::remove_file(&l.file);
                }
                if l.sym == "nwt" {
                    self.bible = None;
                }
                self.local.retain(|x| x != &l);
                self.save_index();
            }
            return;
        }
        if self.catalog.is_none() {
            let busy = self.jobs.contains_key("catalogo");
            let mut start = false;
            Self::card(ui, dark, |ui| {
                ui.label(RichText::new("O catálogo de publicações ainda não foi baixado.").size(16.0));
                ui.label(RichText::new("É a mesma lista que o app do celular usa (cerca de 58 MB, baixado uma vez).").color(theme::muted(dark)));
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Baixando o catálogo…");
                    });
                } else if ui.button("⬇  Baixar o catálogo").clicked() {
                    start = true;
                }
            });
            if start {
                self.update_catalog();
            }
            return;
        }
        let meps = self.catalog_meps();
        let need = !matches!(&self.pub_rows, Some((m, c, _)) if *m == meps && *c == self.pub_cat);
        if need {
            let rows = self.catalog.as_ref().map(|c| c.by_type(meps, self.pub_cat)).unwrap_or_default();
            self.pub_rows = Some((meps, self.pub_cat, rows));
        }
        let rows = self.pub_rows.as_ref().map(|r| r.2.clone()).unwrap_or_default();
        let mut pick: Option<(PubRow, bool)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if rows.is_empty() {
                ui.label(RichText::new("Nada nesta categoria para este idioma.").color(theme::muted(dark)));
            }
            let lang = store::lang_name(&self.settings.lang);
            let have: HashSet<(String, i64)> = self.local.iter().map(|l| (l.sym.clone(), l.issue)).collect();
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            ui.horizontal_wrapped(|ui| {
                for r in rows.iter().filter(|r| filter.is_empty() || r.display().to_lowercase().contains(&filter)).take(600) {
                    let (sym, issue) = r.api_pub();
                    let got = have.contains(&(sym, issue.unwrap_or(0)));
                    let sub = if r.year > 0 { format!("{} • {lang}", r.year) } else { lang.to_string() };
                    // língua de sinais: o tamanho e o ✔ seriam do arquivo em português; não mostra
                    let right = if store::is_sign(&self.settings.lang) { String::new() } else if got { "✔".to_string() } else if r.size > 0 { store::human_size(r.size as u64) } else { String::new() };
                    let kind = if r.issue > 0 { r.title.clone() } else { String::new() };
                    let prog = self.pub_progress(r);
                    match Self::pub_card_ex(ui, dark, &mut self.images, &r.image_url(), &kind, &r.display(), &sub, &right, &r.key_symbol, prog) {
                        Tap::Open => pick = Some((r.clone(), false)),
                        Tap::More => pick = Some((r.clone(), true)),
                        Tap::None => {}
                    }
                }
            });
        });
        if let Some((r, more)) = pick {
            self.tap_pub(r, more);
        }
    }

    fn detail_window(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.detail else { return };
        let dark = self.settings.dark;
        let row = d.row.clone();
        let links = d.links.clone();
        let mut open = true;
        let mut action: Option<(net::PubFile, bool)> = None;
        let mut fav_toggle = false;
        let mut play: Option<(String, String)> = None;
        let (sym, issue) = row.api_pub();
        let issue = issue.unwrap_or(0);
        let pub_loc = self.pub_loc(&sym, issue, &row.display());
        let fav = self.ud.is_favorite(&pub_loc);
        let have_epub = self.find_local(&sym, issue, "EPUB").is_some();
        let have_jwpub = self.find_local(&sym, issue, "JWPUB").is_some();
        egui::Window::new(reader::short(&row.display(), 60))
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(RichText::new(&row.title).font(FontId::new(17.0, theme::bold())));
                ui.label(
                    RichText::new(format!("Símbolo: {}{}", row.symbol, if row.year > 0 { format!(" · {}", row.year) } else { String::new() }))
                        .color(theme::muted(dark)),
                );
                if ui.selectable_label(fav, if fav { "★ Nos favoritos" } else { "☆ Adicionar aos favoritos" }).clicked() {
                    fav_toggle = true;
                }
                ui.separator();
                match &links {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Procurando os arquivos…");
                        });
                    }
                    Some(Err(e)) => {
                        ui.label(e);
                    }
                    Some(Ok(l)) => {
                        if let Some(f) = l.main("EPUB") {
                            let label = if have_epub { "📖 Ler".to_string() } else { format!("📖 Baixar e ler ({})", store::human_size(f.size)) };
                            if ui.button(RichText::new(label).size(16.0)).clicked() {
                                action = Some((f.clone(), true));
                            }
                        } else {
                            ui.label(
                                RichText::new("Esta publicação não tem versão EPUB aberta (só no formato protegido do celular). Use o texto, o PDF ou o áudio.")
                                    .color(theme::muted(dark)),
                            );
                        }
                        if let Some(f) = l.main("JWPUB") {
                            let label = if have_jwpub {
                                "📦 Abrir JWPUB (índice, fotos e texto)".to_string()
                            } else {
                                format!("📦 Baixar JWPUB — índice, fotos e texto ({})", store::human_size(f.size))
                            };
                            if ui.button(RichText::new(label).size(16.0)).clicked() {
                                action = Some((f.clone(), true));
                            }
                        }
                        if let Some(f) = l.main("PDF") {
                            if ui.button(format!("📄 PDF ({})", store::human_size(f.size))).clicked() {
                                action = Some((f.clone(), true));
                            }
                        }
                        let rtfs: Vec<&net::PubFile> = l.of("RTF").into_iter().filter(|f| !f.url.ends_with(".zip")).collect();
                        if !rtfs.is_empty() && l.main("EPUB").is_none() {
                            ui.collapsing(format!("📃 Texto ({} partes)", rtfs.len()), |ui| {
                                for f in rtfs {
                                    if ui.button(reader::short(&f.title, 70)).clicked() {
                                        action = Some((f.clone(), true));
                                    }
                                }
                            });
                        }
                        for fmt in ["MP3", "MP4"] {
                            let items: Vec<&net::PubFile> = l.of(fmt).into_iter().filter(|f| !f.url.ends_with(".zip")).collect();
                            if !items.is_empty() {
                                ui.collapsing(format!("{} ({})", if fmt == "MP3" { "🎧 Áudio" } else { "🎬 Vídeo" }, items.len()), |ui| {
                                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                                        for f in items {
                                            ui.horizontal(|ui| {
                                                if ui.small_button("▶").on_hover_text("Tocar").clicked() {
                                                    play = Some((f.url.clone(), f.title.clone()));
                                                }
                                                ui.label(reader::short(&format!("{} {}", f.title, f.label), 60));
                                            });
                                        }
                                    });
                                });
                            }
                        }
                    }
                }
            });
        if fav_toggle {
            self.ud.toggle_favorite(&pub_loc);
        }
        if let Some((src, title)) = play {
            self.play_media(&src, &title);
        }
        if let Some((f, then_open)) = action {
            if f.format == "RTF" {
                // texto RTF: baixa e abre no leitor
                let dest = self.local_path(&format!("{}_{}_{}", sym, issue, f.track), 0, "rtf");
                let title = f.title.clone();
                let meps = self.meps();
                let url = f.url.clone();
                let (s2, i2, t2) = (sym.clone(), issue, f.track);
                self.spawn(&format!("rtf:{url}"), "Baixando texto", move |tx, progress| {
                    if !dest.exists() {
                        net::download(&url, &dest, progress)?;
                    }
                    let bytes = std::fs::read(&dest).map_err(|e| e.to_string())?;
                    let doc = rtf::to_document(&title, &bytes);
                    let loc = Loc { key_symbol: s2, meps, issue: i2 * 100, track: Some(t2), kind: 0, title, ..Default::default() };
                    let _ = tx.send(Msg::OpenText { doc, loc });
                    Ok(())
                });
            } else if let Some(lp) = self.find_local(&sym, issue, &f.format) {
                self.open_local(&lp);
            } else {
                self.download_pub(sym.clone(), issue, row.display(), f, then_open);
            }
            if then_open {
                open = false;
            }
        }
        if !open {
            self.detail = None;
        }
    }

    /// Abas VÍDEO e ÁUDIO, como na versão Windows do original (fotos da pessoa): em VÍDEO o botão
    /// "Assistir agora" e as categorias em blocos largos escuros com a imagem à direita; em ÁUDIO blocos
    /// claros com a imagem quadrada à esquerda. Quatro por linha, 100 pt de altura.
    fn media_ui(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        let audio = self.lib_tab == 2;
        let root_key = if audio { "Audio" } else { "VideoOnDemand" };
        let loading = self.jobs.keys().any(|k| k.starts_with("midia:"));
        if self.media.is_empty() && !loading {
            self.load_category(root_key, false);
        }
        if self.media.is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Carregando…").color(theme::muted(dark)));
            });
            return;
        }
        // dentro de uma categoria: voltar + caminho (na raiz não há trilha, como no original)
        let mut go_back_to: Option<usize> = None;
        if self.media.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                if ui.button("‹ Voltar").clicked() {
                    go_back_to = Some(self.media.len() - 1);
                }
                for (i, c) in self.media.iter().enumerate().skip(1) {
                    if i > 1 {
                        ui.label(RichText::new("›").color(theme::muted(dark)));
                    }
                    let last = i + 1 == self.media.len();
                    let t = RichText::new(&c.name).size(16.0);
                    if ui.add(egui::Button::new(if last { t.strong() } else { t }).frame(false)).clicked() && !last {
                        go_back_to = Some(i + 1);
                    }
                }
            });
            ui.add_space(4.0);
        }
        if let Some(n) = go_back_to {
            self.media.truncate(n.max(1));
            return;
        }
        let cat = self.media.last().cloned().unwrap_or_default();
        let root = self.media.len() == 1;
        let mut open_sub: Option<String> = None;
        let mut dl: Option<(String, String)> = None;
        let mut play: Option<(String, String)> = None;
        let mut watch_now = false;
        let pref = self.settings.video_res.clone();
        let watching = self.jobs.contains_key("assistir-agora");
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(MEDIA_GAP, MEDIA_GAP);
            if root && !audio {
                // botão roxo centralizado
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let w = 160.0;
                    ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                    let txt = RichText::new(if watching { "  Carregando…" } else { "🖵  Assistir agora" }).size(15.0).color(Color32::WHITE);
                    let b = egui::Button::new(txt).fill(WATCH_NOW).min_size(egui::vec2(w, 38.0)).corner_radius(0);
                    if ui.add_enabled(!watching, b).clicked() {
                        watch_now = true;
                    }
                });
                ui.add_space(14.0);
            }
            if !cat.description.is_empty() && !root {
                ui.label(RichText::new(&cat.description).color(theme::muted(dark)));
            }
            let avail = ui.available_width();
            let cols = ((avail + MEDIA_GAP) / (MEDIA_TILE_MIN + MEDIA_GAP)).floor().clamp(1.0, 4.0);
            let tw = ((avail - (cols - 1.0) * MEDIA_GAP) / cols).floor() - 0.5;
            if !cat.subcats.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for (i, (k, n)) in cat.subcats.iter().enumerate() {
                        let (wide, pnr) = cat.sub_images.get(i).cloned().unwrap_or_default();
                        let clicked = if audio {
                            // a imagem larga (wss) é pequena e carrega logo; recortada no quadrado
                            Self::audio_tile(ui, dark, &mut self.images, if wide.is_empty() { &pnr } else { &wide }, n, tw)
                        } else {
                            Self::video_tile(ui, &mut self.images, if wide.is_empty() { &pnr } else { &wide }, n, tw)
                        };
                        if clicked {
                            open_sub = Some(k.clone());
                        }
                    }
                });
            }
            if !cat.media.is_empty() {
                if !cat.subcats.is_empty() {
                    ui.add_space(10.0);
                }
                ui.horizontal_wrapped(|ui| {
                    for m in &cat.media {
                        let best = m.files.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| m.files.last()).cloned();
                        let r = if audio {
                            Self::audio_item_tile(ui, dark, &mut self.images, &m.image, &m.title, &m.duration, tw)
                        } else {
                            Self::video_item_tile(ui, dark, &mut self.images, &m.image, &m.title, &m.duration, tw)
                        };
                        if let Some(f) = best {
                            let r = r.on_hover_text(format!("{} — clique para tocar; botão direito para baixar ({}, {})", m.title, f.0, store::human_size(f.2)));
                            if r.clicked() {
                                play = Some((f.1.clone(), m.title.clone()));
                            }
                            r.context_menu(|ui| {
                                if ui.button(format!("⬇ Baixar ({}, {})", f.0, store::human_size(f.2))).clicked() {
                                    dl = Some((f.1.clone(), m.title.clone()));
                                    ui.close();
                                }
                            });
                        }
                    }
                });
            }
            if cat.media.is_empty() && cat.subcats.is_empty() {
                ui.label(RichText::new("Nada aqui.").color(theme::muted(dark)));
            }
        });
        if watch_now {
            self.watch_now();
        }
        if let Some((url, title)) = dl {
            let name = url.rsplit('/').next().unwrap_or("midia").to_string();
            let dest = store::media_dir().join(store::safe_name(&name));
            self.spawn(&format!("baixar-midia:{url}"), &format!("Baixando {}", reader::short(&title, 24)), move |tx, p| {
                net::download(&url, &dest, p)?;
                let _ = tx.send(Msg::Play { src: dest.to_string_lossy().to_string(), title });
                Ok(())
            });
        }
        if let Some(k) = open_sub {
            self.load_category(&k, true);
        }
        if let Some((src, title)) = play {
            self.play_media(&src, &title);
        }
    }

    /// "Assistir agora": pede a lista do servidor (`net::watch_now`, o mesmo endereço do original) e toca o
    /// primeiro vídeo dela (o original toca a lista em sequência; aqui ainda não há fila).
    fn watch_now(&mut self) {
        let lang = self.lang();
        let pref = self.settings.video_res.clone();
        self.spawn("assistir-agora", "Assistir agora", move |tx, _| {
            let list = net::watch_now(&lang)?;
            let m = list.iter().find(|m| !m.files.is_empty()).ok_or("Nenhum vídeo para assistir agora.")?;
            let f = m.files.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| m.files.last()).ok_or("Nenhum vídeo novo agora.")?;
            let _ = tx.send(Msg::Play { src: f.1.clone(), title: m.title.clone() });
            Ok(())
        });
    }

    /// Bloco de categoria de vídeo: fundo escuro, imagem larga encostada à direita que se funde no fundo,
    /// título branco à esquerda.
    fn video_tile(ui: &mut egui::Ui, images: &mut crate::images::Images, url: &str, title: &str, w: f32) -> bool {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, MEDIA_TILE_H), Sense::click());
        if !ui.is_rect_visible(rect) {
            return resp.clicked();
        }
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, 0.0, VIDEO_TILE_BG);
        if let Some(t) = images.get(ui.ctx(), url) {
            let s = t.size_vec2();
            let iw = (rect.height() * s.x / s.y.max(1.0)).min(rect.width());
            let img = egui::Rect::from_min_max(egui::pos2(rect.max.x - iw, rect.min.y), rect.max);
            crate::images::paint_cover(ui, img, &t);
            // a parte esquerda da imagem some no fundo escuro
            let fade = egui::Rect::from_min_max(img.min, egui::pos2(img.min.x + iw * 0.45, img.max.y));
            let mut m = egui::Mesh::default();
            m.colored_vertex(fade.left_top(), VIDEO_TILE_BG);
            m.colored_vertex(fade.right_top(), Color32::TRANSPARENT);
            m.colored_vertex(fade.left_bottom(), VIDEO_TILE_BG);
            m.colored_vertex(fade.right_bottom(), Color32::TRANSPARENT);
            m.add_triangle(0, 1, 2);
            m.add_triangle(1, 3, 2);
            p.add(m);
        }
        if resp.hovered() {
            p.rect_filled(rect, 0.0, Color32::from_white_alpha(18));
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let job = egui::text::LayoutJob::simple(title.to_string(), FontId::proportional(16.0), Color32::WHITE, rect.width() * 0.62);
        let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
        p.galley(egui::pos2(rect.min.x + 20.0, rect.center().y - g.size().y / 2.0), g, Color32::WHITE);
        resp.clicked()
    }

    /// Bloco de categoria de áudio: fundo claro, imagem quadrada à esquerda, título cinza-escuro.
    fn audio_tile(ui: &mut egui::Ui, dark: bool, images: &mut crate::images::Images, url: &str, title: &str, w: f32) -> bool {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, MEDIA_TILE_H), Sense::click());
        if !ui.is_rect_visible(rect) {
            return resp.clicked();
        }
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, 0.0, if dark { theme::card(dark) } else { AUDIO_TILE_BG });
        let sq = egui::Rect::from_min_size(rect.min, egui::vec2(rect.height(), rect.height()));
        match images.get(ui.ctx(), url) {
            Some(t) => crate::images::paint_cover(ui, sq, &t),
            None if url.is_empty() || images.failed(url) => {
                p.rect_filled(sq, 0.0, Color32::from_gray(0x9e));
                p.text(sq.center(), egui::Align2::CENTER_CENTER, "🎧", FontId::proportional(26.0), Color32::WHITE);
            }
            None => {
                p.rect_filled(sq, 0.0, if dark { Color32::from_gray(0x3a) } else { Color32::from_gray(0xdd) });
            }
        }
        if resp.hovered() {
            p.rect_filled(rect, 0.0, Color32::from_black_alpha(10));
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let col = if dark { theme::text(dark) } else { AUDIO_TILE_TEXT };
        let job = egui::text::LayoutJob::simple(title.to_string(), FontId::proportional(16.0), col, rect.max.x - sq.max.x - 22.0);
        let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
        p.galley(egui::pos2(sq.max.x + 12.0, rect.center().y - g.size().y / 2.0), g, col);
        resp.clicked()
    }

    /// Vídeo de uma categoria: miniatura 16:9 com a duração no canto e o título embaixo.
    fn video_item_tile(ui: &mut egui::Ui, dark: bool, images: &mut crate::images::Images, url: &str, title: &str, dur: &str, w: f32) -> egui::Response {
        let ih = (w * 9.0 / 16.0).floor();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, ih + 46.0), Sense::click());
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, 0.0, theme::card(dark));
        let img = egui::Rect::from_min_size(rect.min, egui::vec2(w, ih));
        match images.get(ui.ctx(), url) {
            Some(t) => crate::images::paint_cover(ui, img, &t),
            None => {
                p.rect_filled(img, 0.0, VIDEO_TILE_BG);
            }
        }
        if !dur.is_empty() {
            let g = ui.ctx().fonts_mut(|f| f.layout_no_wrap(dur.to_string(), FontId::proportional(11.5), Color32::WHITE));
            let r = egui::Rect::from_min_size(img.right_bottom() - g.size() - egui::vec2(12.0, 8.0), g.size() + egui::vec2(8.0, 4.0));
            p.rect_filled(r, 2.0, Color32::from_black_alpha(170));
            p.galley(r.min + egui::vec2(4.0, 2.0), g, Color32::WHITE);
        }
        if resp.hovered() {
            p.rect_filled(img, 0.0, Color32::from_white_alpha(20));
            p.text(img.center(), egui::Align2::CENTER_CENTER, "▶", FontId::proportional(34.0), Color32::WHITE);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let job = egui::text::LayoutJob::simple(title.to_string(), FontId::proportional(13.5), theme::text(dark), w - 16.0);
        let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
        p.galley(egui::pos2(rect.min.x + 8.0, img.max.y + 6.0), g, theme::text(dark));
        resp
    }

    /// Áudio de uma categoria: no mesmo bloco claro das categorias, com a duração embaixo do título.
    fn audio_item_tile(ui: &mut egui::Ui, dark: bool, images: &mut crate::images::Images, url: &str, title: &str, dur: &str, w: f32) -> egui::Response {
        let h = 72.0;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, 0.0, if dark { theme::card(dark) } else { AUDIO_TILE_BG });
        let sq = egui::Rect::from_min_size(rect.min, egui::vec2(h, h));
        match images.get(ui.ctx(), url) {
            Some(t) => crate::images::paint_cover(ui, sq, &t),
            None => {
                p.rect_filled(sq, 0.0, Color32::from_gray(0x9e));
            }
        }
        if resp.hovered() {
            p.rect_filled(sq, 0.0, Color32::from_black_alpha(90));
            p.text(sq.center(), egui::Align2::CENTER_CENTER, "▶", FontId::proportional(24.0), Color32::WHITE);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let col = if dark { theme::text(dark) } else { AUDIO_TILE_TEXT };
        let job = egui::text::LayoutJob::simple(title.to_string(), FontId::proportional(14.0), col, rect.max.x - sq.max.x - 20.0);
        let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
        let clip = egui::Rect::from_min_max(egui::pos2(sq.max.x + 10.0, rect.min.y + 8.0), egui::pos2(rect.max.x - 6.0, rect.max.y - 20.0));
        p.with_clip_rect(clip).galley(clip.min, g, col);
        p.text(egui::pos2(sq.max.x + 10.0, rect.max.y - 6.0), egui::Align2::LEFT_BOTTOM, dur, FontId::proportional(11.5), theme::muted(dark));
        resp
    }

    fn meetings_ui(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        // seletor de semana no centro, como no original: ‹ 9-15 de novembro · Esta semana ›
        let months = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
        let (a, b) = (self.week, self.week + Duration::days(6));
        let mut label = if a.month() == b.month() {
            format!("{}-{} de {}", a.day(), b.day(), months[a.month0() as usize])
        } else {
            format!("{} de {} – {} de {}", a.day(), months[a.month0() as usize], b.day(), months[b.month0() as usize])
        };
        let this_week = self.week == meetings::monday_of(today());
        if this_week {
            label.push_str(" · Esta semana");
        }
        let mut changed = false;
        ui.horizontal(|ui| {
            let w = ui.ctx().fonts_mut(|f| f.layout_no_wrap(label.clone(), FontId::proportional(14.0), Color32::WHITE).size().x) + 70.0;
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            if ui.add(egui::Button::new(RichText::new("‹").size(20.0)).frame(false)).on_hover_text("Semana anterior").clicked() {
                self.week -= Duration::days(7);
                changed = true;
            }
            ui.label(RichText::new(&label).size(14.0));
            if ui.add(egui::Button::new(RichText::new("›").size(20.0)).frame(false)).on_hover_text("Próxima semana").clicked() {
                self.week += Duration::days(7);
                changed = true;
            }
            if !this_week && ui.small_button("Esta semana").clicked() {
                self.week = meetings::monday_of(today());
                changed = true;
            }
        });
        for tab in [0usize, 1] {
            if !self.meet.contains_key(&self.meet_key(tab)) && !self.jobs.contains_key(&format!("reuniao:{}", self.meet_key(tab))) {
                self.load_meeting(tab);
            }
        }
        if changed {
            self.load_meeting(0);
            self.load_meeting(1);
        }
        let meps = self.catalog_meps();
        let lang = store::lang_name(&self.settings.lang).to_string();
        let mut open: Option<(Document, Loc)> = None;
        let mut retry: Option<String> = None;
        let mut pick: Option<(PubRow, bool)> = None;
        let others = self.catalog.as_ref().map(|c| c.curated(meps, catalog::LIST_MEETINGS)).unwrap_or_default();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(900.0);
            for (tab, name) in [(0usize, "Vida e Ministério"), (1, "Estudo de A Sentinela")] {
                Self::section_title(ui, dark, name, "");
                let key = self.meet_key(tab);
                match self.meet.get(&key) {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Carregando…").color(theme::muted(dark)));
                        });
                    }
                    Some(Err(e)) => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(e).color(theme::muted(dark)));
                            if ui.small_button("Tentar de novo").clicked() {
                                retry = Some(key.clone());
                            }
                        });
                    }
                    Some(Ok((doc, loc))) => {
                        // teste: abrir a matéria assim que carregar (BIBLIOTECA_TESTE_REUNIAO=0 apostila, 1 A Sentinela)
                        if !self.test_meeting_done && std::env::var("BIBLIOTECA_TESTE_REUNIAO").ok().and_then(|v| v.parse::<usize>().ok()) == Some(tab) {
                            self.test_meeting_done = true;
                            open = Some((doc.clone(), loc.clone()));
                        }
                        let sym = if tab == 0 { "mwb" } else { "w" };
                        // língua de sinais: o catálogo não tem a edição; usa a capa em português
                        let cover_meps = if store::is_sign(&self.settings.lang) { store::meps_for(store::DEVICE_LANGUAGE) } else { meps };
                        let url = self.catalog.as_ref().and_then(|c| c.thumb_for(cover_meps, sym, loc.issue / 100)).unwrap_or_default();
                        let pub_name = if tab == 0 { "Apostila Vida e Ministério" } else { "A Sentinela (Estudo)" };
                        let title = if doc.title.is_empty() { loc.title.clone() } else { doc.title.clone() };
                        let sub = lang.clone();
                        if Self::pub_card(ui, dark, &mut self.images, &url, pub_name, &title, &sub, "", sym) {
                            open = Some((doc.clone(), loc.clone()));
                        }
                    }
                }
            }
            if !others.is_empty() {
                Self::section_title(ui, dark, "Outras publicações usadas nas reuniões", "");
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                ui.horizontal_wrapped(|ui| {
                    for r in &others {
                        let sub = if r.year > 0 { format!("{} • {}", r.year, reader::short(&lang, 12)) } else { lang.clone() };
                        let right = if r.size > 0 { store::human_size(r.size as u64) } else { String::new() };
                        let prog = self.pub_progress(r);
                        match Self::pub_card_ex(ui, dark, &mut self.images, &r.image_url(), r.kind_name(), &r.display(), &sub, &right, &r.key_symbol, prog) {
                            Tap::Open => pick = Some((r.clone(), false)),
                            Tap::More => pick = Some((r.clone(), true)),
                            Tap::None => {}
                        }
                    }
                });
            }
        });
        if let Some(k) = retry {
            self.meet.remove(&k);
            self.load_meeting(0);
            self.load_meeting(1);
        }
        if let Some((r, more)) = pick {
            self.tap_pub(r, more);
        }
        if let Some((d, l)) = open {
            self.open_meeting(d, l);
        }
    }

    /// Abre a matéria da semana como o original: pelo .jwpub da edição (capa, índice, fotos no lugar), na semana
    /// escolhida (`JwPub::doc_for_date`, tabela DatedText). Baixa o .jwpub se ainda não estiver no computador; se não
    /// der, abre o texto simples (RTF) da semana.
    fn open_meeting(&mut self, fallback: Document, loc: Loc) {
        // língua de sinais: toca o vídeo da semana (com as marcações, quando o servidor as tem)
        let vkey = format!("{}:{}:{}", loc.key_symbol, loc.issue, loc.track.unwrap_or(0));
        if let Some((files, markers, title)) = self.meet_video.get(&vkey).cloned() {
            let pref = self.settings.video_res.clone();
            if let Some(f) = files.iter().find(|f| f.0.eq_ignore_ascii_case(&pref)).or_else(|| files.last()) {
                self.play_media(&f.1, &title);
                self.player.markers = markers;
                let c = (self.lang(), loc.key_symbol.clone(), Some(loc.issue / 100), loc.track.unwrap_or(0));
                self.sign_ctx = Some(c.clone());
                self.load_sign_refs(c);
            }
            return;
        }
        let sym = loc.key_symbol.clone();
        let issue = loc.issue / 100;
        let ymd: i64 = self.week.format("%Y%m%d").to_string().parse().unwrap_or(0);
        self.pending_meeting_date = Some(ymd);
        if let Some(lp) = self.find_local(&sym, issue, "JWPUB") {
            self.meeting_fallback = Some((fallback, loc));
            self.open_jwpub(lp.file.clone());
            return;
        }
        let lang = self.lang();
        let dest = self.local_path(&sym, issue, "jwpub");
        self.meeting_fallback = Some((fallback, loc));
        self.spawn(&format!("jwpub:{sym}:{issue}"), "Baixando a matéria da reunião", move |tx, progress| {
            let res = (|| -> Result<LocalPub, String> {
                let links = net::pub_links(&lang, &sym, Some(issue), "JWPUB")?;
                let f = links.main("JWPUB").ok_or("Esta edição não tem .jwpub no servidor.")?.clone();
                net::download(&f.url, &dest, progress)?;
                Ok(LocalPub { lang, sym, issue, title: links.name.clone(), file: dest.to_string_lossy().to_string(), format: "JWPUB".into() })
            })();
            let _ = tx.send(Msg::MeetingJwpub { res });
            Ok(())
        });
    }

    fn study_ui(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        let _ = dark;
        match self.study_tab {
            0 => {
                let tags = self.ud.tags();
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.note_query).hint_text("🔍 Procurar nas notas").desired_width(260.0));
                    let cur = self
                        .tag_filter
                        .and_then(|t| tags.iter().find(|x| x.0 == t))
                        .map(|x| x.1.clone())
                        .unwrap_or_else(|| "Todas as etiquetas".into());
                    egui::ComboBox::from_id_salt("tagf").selected_text(cur).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.tag_filter, None, "Todas as etiquetas");
                        for (id, name, _) in &tags {
                            ui.selectable_value(&mut self.tag_filter, Some(*id), name);
                        }
                    });
                    if ui.button("➕ Nova nota").clicked() {
                        self.note_edit = Some(NoteEdit { id: None, unit: None, title: String::new(), content: String::new(), ..Default::default() });
                    }
                });
                let notes = self.ud.all_notes(&self.note_query, self.tag_filter);
                if notes.is_empty() {
                    ui.label(RichText::new("Nenhuma nota. Abra um texto, clique num versículo ou parágrafo e escolha “Nota”.").color(theme::muted(dark)));
                }
                let mut del = None;
                let mut toggle: Option<(i64, i64)> = None;
                let mut edit: Option<NoteEdit> = None;
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for n in &notes {
                        Self::card(ui, dark, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(if n.title.is_empty() { "(sem título)" } else { &n.title }).font(FontId::new(16.0, theme::bold())));
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("Apagar").clicked() {
                                        del = Some(n.id);
                                    }
                                    if ui.small_button("Editar").clicked() {
                                        edit = Some(NoteEdit { id: Some(n.id), unit: None, title: n.title.clone(), content: n.content.clone(), ..Default::default() });
                                    }
                                    ui.menu_button("🏷", |ui| {
                                        for (id, name, _) in &tags {
                                            let has = n.tags.contains(name);
                                            if ui.selectable_label(has, name).clicked() {
                                                toggle = Some((n.id, *id));
                                            }
                                        }
                                        if tags.is_empty() {
                                            ui.label("Crie etiquetas na aba Etiquetas.");
                                        }
                                    });
                                });
                            });
                            ui.label(&n.content);
                            let mut info = String::new();
                            if !n.where_title.is_empty() {
                                info.push_str(&format!("📍 {}  ", n.where_title));
                            }
                            info.push_str(&n.modified.replace('T', " ").replace('Z', ""));
                            if !n.tags.is_empty() {
                                info.push_str(&format!("   🏷 {}", n.tags.join(", ")));
                            }
                            ui.label(RichText::new(info).small().color(theme::muted(dark)));
                        });
                        ui.add_space(4.0);
                    }
                });
                if let Some(e) = edit {
                    self.note_edit = Some(e);
                }
                if let Some(id) = del {
                    self.ud.delete_note(id);
                }
                if let Some((n, t)) = toggle {
                    self.ud.toggle_note_tag(n, t);
                }
            }
            1 => {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.new_tag).hint_text("Nome da etiqueta").desired_width(240.0));
                    if ui.button("➕ Criar").clicked() && !self.new_tag.trim().is_empty() {
                        self.ud.add_tag(&self.new_tag);
                        self.new_tag.clear();
                    }
                });
                let mut del = None;
                let mut show = None;
                for (id, name, count) in self.ud.tags() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("🏷 {name}")).size(16.0));
                        ui.label(RichText::new(format!("{count} item(ns)")).color(theme::muted(dark)));
                        if ui.small_button("Ver notas").clicked() {
                            show = Some(id);
                        }
                        if ui.small_button("Apagar").clicked() {
                            del = Some(id);
                        }
                    });
                }
                if let Some(id) = del {
                    self.ud.delete_tag(id);
                }
                if let Some(id) = show {
                    self.tag_filter = Some(id);
                    self.study_tab = 0;
                }
            }
            2 => {
                let favs = self.ud.favorites();
                if favs.is_empty() {
                    ui.label(RichText::new("Nenhum favorito ainda.").color(theme::muted(dark)));
                }
                let mut open = None;
                let mut rem = None;
                for f in &favs {
                    ui.horizontal(|ui| {
                        if ui.button(format!("★ {}", if f.title.is_empty() { &f.key_symbol } else { &f.title })).clicked() {
                            open = Some(f.clone());
                        }
                        if ui.small_button("Tirar").clicked() {
                            rem = Some(f.clone());
                        }
                    });
                }
                if let Some(f) = open {
                    self.open_favorite(&f);
                }
                if let Some(f) = rem {
                    self.ud.toggle_favorite(&f);
                }
            }
            _ => {
                let (n, m, b, t) = self.ud.counts();
                let last = self.ud.last_modified();
                Self::card(ui, dark, |ui| {
                    ui.label(RichText::new("Seus dados de estudo").font(FontId::new(17.0, theme::bold())));
                    ui.label(format!("{n} nota(s) · {m} marcação(ões) · {b} favorito(s) numerado(s) · {t} etiqueta(s)"));
                    ui.label(RichText::new(format!("Última mudança: {last}")).small().color(theme::muted(dark)));
                });
                ui.add_space(8.0);
                let mut do_export = false;
                let mut do_import = false;
                Self::card(ui, dark, |ui| {
                    ui.label(RichText::new("Backup compatível com o app do celular").font(FontId::new(17.0, theme::bold())));
                    ui.label(
                        RichText::new("O arquivo .jwlibrary leva notas, marcações, favoritos e etiquetas. Restaure no celular ou traga do celular para cá.")
                            .color(theme::muted(dark)),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("💾 Criar backup…").clicked() {
                            do_export = true;
                        }
                        if ui.button("📥 Restaurar backup…").clicked() {
                            do_import = true;
                        }
                    });
                });
                if do_export {
                    let name = userdata::backup_file_name(&self.settings.device_name, &chrono::Local::now().format("%Y-%m-%d").to_string());
                    if let Some(p) = rfd::FileDialog::new().set_file_name(&name).add_filter("Backup", &["jwlibrary"]).save_file() {
                        match userdata::export_backup(&self.ud, &p, &self.settings.device_name) {
                            Ok(()) => self.notify(format!("Backup salvo em {}", p.display())),
                            Err(e) => self.notify(e),
                        }
                    }
                }
                if do_import {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Backup", &["jwlibrary"]).pick_file() {
                        self.restore(&p);
                    }
                }
            }
        }
    }

    fn restore(&mut self, p: &std::path::Path) {
        match userdata::read_backup(p) {
            Ok((db, info)) => {
                let cur = store::userdata_path();
                let keep = store::data_dir().join(format!("userData-antes-de-restaurar-{}.db", chrono::Local::now().format("%Y%m%d-%H%M%S")));
                let _ = self.ud.conn.execute("VACUUM INTO ?1", [keep.to_string_lossy().to_string()]);
                // soltar o banco atual antes de trocar o arquivo
                if let Ok(ph) = UserData::open(&std::env::temp_dir().join("biblioteca-vazio.db")) {
                    self.ud = ph;
                }
                match std::fs::copy(&db, &cur) {
                    Ok(_) => match UserData::open(&cur) {
                        Ok(u) => {
                            self.ud = u;
                            self.notify(format!("Backup restaurado ({info}). Os dados anteriores foram guardados."));
                        }
                        Err(e) => self.notify(e),
                    },
                    Err(e) => self.notify(e.to_string()),
                }
                let _ = std::fs::remove_file(&db);
                if let Some(r) = self.reader.as_mut() {
                    r.reload(&self.ud);
                }
            }
            Err(e) => self.notify(e),
        }
    }

    /// Editor de nota do Estudo pessoal, no painel da direita (o mesmo do leitor, gravando sozinho).
    fn note_edit_panel(&mut self, ui: &mut egui::Ui) {
        let Some(mut ed) = self.note_edit.clone() else { return };
        let dark = self.settings.dark;
        let act = egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| reader::note_editor(ui, &mut ed, None, dark)).inner;
        let close = matches!(act, reader::NoteEditorAction::Close);
        let pending = ed.dirty_at.is_some() && (matches!(act, reader::NoteEditorAction::Save) || close);
        if pending && (ed.id.is_some() || !ed.title.trim().is_empty() || !ed.content.trim().is_empty()) {
            match ed.id {
                Some(id) => self.ud.update_note(id, &ed.title, &ed.content),
                None => ed.id = Some(self.ud.add_note(None, 0, None, &ed.title, &ed.content)),
            }
            ed.dirty_at = None;
        }
        self.note_edit = if close { None } else { Some(ed) };
    }

    fn search_ui(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        Self::page_title(ui, "Pesquisa", "Procure publicações pelo título e nas suas notas.", dark);
        let r = ui.add(egui::TextEdit::singleline(&mut self.search_q).hint_text("Digite e tecle Enter").desired_width(420.0).font(FontId::proportional(17.0)));
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if enter || ui.button("Pesquisar").clicked() {
            let q = self.search_q.trim().to_string();
            self.search_results = match &self.catalog {
                Some(c) if !q.is_empty() => c.search(self.catalog_meps(), &q),
                _ => Vec::new(),
            };
            self.search_notes = if q.is_empty() { Vec::new() } else { self.ud.all_notes(&q, None) };
        }
        if self.catalog.is_none() {
            ui.label(RichText::new("Dica: baixe o catálogo em Publicações para pesquisar todos os títulos.").color(theme::muted(dark)));
        }
        let mut pick = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if !self.search_results.is_empty() {
                ui.label(RichText::new(format!("Publicações ({})", self.search_results.len())).font(FontId::new(17.0, theme::bold())));
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                ui.horizontal_wrapped(|ui| {
                    for r in &self.search_results {
                        let sub = if r.year > 0 { format!("{} • {}", r.year, r.kind_name()) } else { r.kind_name().to_string() };
                        let right = if r.size > 0 { store::human_size(r.size as u64) } else { String::new() };
                        let prog = self.pub_progress(r);
                        match Self::pub_card_ex(ui, dark, &mut self.images, &r.image_url(), "", &r.display(), &sub, &right, &r.key_symbol, prog) {
                            Tap::Open => pick = Some((r.clone(), false)),
                            Tap::More => pick = Some((r.clone(), true)),
                            Tap::None => {}
                        }
                    }
                });
            }
            if !self.search_notes.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new(format!("Notas ({})", self.search_notes.len())).font(FontId::new(17.0, theme::bold())));
                for n in &self.search_notes {
                    Self::card(ui, dark, |ui| {
                        ui.label(RichText::new(&n.title).font(FontId::new(15.0, theme::bold())));
                        ui.label(reader::short(&n.content, 240));
                    });
                }
            }
        });
        if let Some((r, more)) = pick {
            self.tap_pub(r, more);
        }
    }

    /// Escolha do idioma: campo para digitar (nome no idioma, em inglês ou código; sem precisar de acentos),
    /// filtro "Línguas de sinais" e a lista dos que combinam. As 1453 línguas da tabela Language do original,
    /// incluindo as de sinais (IsSignLanguage), que são marcadas.
    fn language_picker(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        let cur = self.settings.lang.clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new(store::lang_name(&cur)).strong());
            if store::is_sign(&cur) {
                ui.label(RichText::new("língua de sinais").small().color(theme::accent(dark)));
            }
            ui.label(RichText::new(format!("({cur})")).small().color(theme::muted(dark)));
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.lang_filter).hint_text("🔍 Digite o idioma: português, Libras, LSB, inglês…").desired_width(320.0));
            ui.selectable_value(&mut self.lang_sign_only, false, "Todos");
            ui.selectable_value(&mut self.lang_sign_only, true, "Línguas de sinais");
        });
        // como o original (`LanguageChooserListAdapter`): "Recomendados" (os 4 mais usados) e depois "Mais idiomas"
        // em ordem alfabética; a busca ignora acentos e maiúsculas e olha o nome no idioma e em inglês
        let f = store::fold(self.lang_filter.trim());
        let rec = store::recommended_languages(&self.settings.lang_usage);
        let mut list: Vec<&(i64, &str, &str, &str, bool)> = crate::langs::ALL
            .iter()
            .filter(|l| !self.lang_sign_only || l.4)
            .filter(|l| f.is_empty() || store::fold(l.2).contains(&f) || store::fold(l.3).contains(&f) || l.1.to_lowercase() == f || store::iso3(l.1) == f)
            .collect();
        list.sort_by(|a, b| {
            let (ra, rb) = (rec.iter().position(|c| c == a.1), rec.iter().position(|c| c == b.1));
            match (ra, rb) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                // nome no idioma; sem ele (alguns idiomas da tabela), o nome em inglês
                _ => store::fold(if a.2.is_empty() { a.3 } else { a.2 }).cmp(&store::fold(if b.2.is_empty() { b.3 } else { b.2 })),
            }
        });
        ui.label(RichText::new(format!("{} idioma(s)", list.len())).small().color(theme::muted(dark)));
        let mut pick: Option<String> = None;
        egui::ScrollArea::vertical().id_salt("lang-list").max_height(240.0).min_scrolled_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.set_width(460.0);
            let mut shown_more = false;
            if list.first().is_some_and(|l| rec.iter().any(|c| c == l.1)) {
                ui.label(RichText::new("Recomendados").small().strong().color(theme::muted(dark)));
            }
            for (_, code, vern, eng, sign) in list.iter().take(400) {
                if !shown_more && !rec.iter().any(|c| c == code) {
                    shown_more = true;
                    ui.label(RichText::new("Mais idiomas").small().strong().color(theme::muted(dark)));
                }
                let name = if vern.is_empty() { format!("{eng} · {code}") } else { format!("{vern}  ({eng}) · {code}") };
                let label = if *sign { format!("✋ {name}") } else { name };
                if ui.selectable_label(cur == *code, label).clicked() {
                    pick = Some(code.to_string());
                }
            }
        });
        if let Some(c) = pick {
            *self.settings.lang_usage.entry(c.clone()).or_insert(0) += 1;
            self.settings.lang = c;
            self.lang_filter.clear();
        }
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let dark = self.settings.dark;
        Self::page_title(ui, "Configurações", "", dark);
        let before = self.settings.clone();
        Self::card(ui, dark, |ui| {
            egui::Grid::new("cfg").num_columns(2).spacing(egui::vec2(18.0, 12.0)).show(ui, |ui| {
                ui.label("Idioma das publicações");
                ui.vertical(|ui| self.language_picker(ui));
                ui.end_row();
                ui.label("Tema");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.settings.dark, false, "☀ Claro");
                    ui.selectable_value(&mut self.settings.dark, true, "🌙 Escuro");
                });
                ui.end_row();
                ui.label("Tamanho do texto");
                ui.horizontal(|ui| {
                    ui.add(egui::Slider::new(&mut self.settings.font_level, 0..=store::FONT_LEVEL_PERCENT.len() - 1).show_value(false));
                    ui.label(format!("{}%", store::font_percent(self.settings.font_level)));
                });
                ui.end_row();
                ui.label("Qualidade de vídeo");
                egui::ComboBox::from_id_salt("res").selected_text(self.settings.video_res.clone()).show_ui(ui, |ui| {
                    for r in store::VIDEO_RESOLUTIONS {
                        ui.selectable_value(&mut self.settings.video_res, r.to_string(), r);
                    }
                });
                ui.end_row();
                ui.label("Nome deste computador (backup)");
                ui.text_edit_singleline(&mut self.settings.device_name);
                ui.end_row();
            });
        });
        ui.add_space(8.0);
        let mut upd = false;
        let count = self.catalog.as_ref().map(|c| c.count(self.catalog_meps()));
        Self::card(ui, dark, |ui| {
            ui.label(RichText::new("Catálogo e arquivos").font(FontId::new(17.0, theme::bold())));
            match count {
                Some(c) => ui.label(format!("Catálogo: {c} publicações neste idioma.")),
                None => ui.label("Catálogo ainda não baixado."),
            };
            ui.horizontal(|ui| {
                if ui.button("🔄 Atualizar catálogo").clicked() {
                    upd = true;
                }
                if ui.button("📂 Abrir a pasta dos dados").clicked() {
                    net::open_external(&store::data_dir().to_string_lossy());
                }
            });
            ui.label(RichText::new(store::data_dir().to_string_lossy()).small().color(theme::muted(dark)));
        });
        if upd {
            self.update_catalog();
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new("Os textos, áudios e vídeos vêm dos servidores públicos oficiais. Arquivos no formato protegido do celular (.jwpub) não são abertos.")
                .small()
                .color(theme::muted(dark)),
        );
        if self.settings.lang != before.lang {
            self.sign_bible.clear();
            self.meet_video.clear();
            self.sign_pub = None;
            self.bible_book = None;
            self.pub_rows = None;
            self.media.clear();
            self.meet.clear();
            self.daily = None;
            self.bible = None;
            self.open_bible_if_local();
            self.load_daily(self.day);
        }
        if self.settings.dark != before.dark {
            theme::apply(&self.ctx, self.settings.dark);
        }
        if self.settings.lang != before.lang
            || self.settings.dark != before.dark
            || self.settings.font_level != before.font_level
            || self.settings.video_res != before.video_res
            || self.settings.device_name != before.device_name
        {
            self.settings.save();
        }
    }

    fn screenshot_tick(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else { return };
        self.frames += 1;
        ctx.request_repaint();
        // com mídia tocando, a foto espera alguns segundos de reprodução
        let playing_early = (self.player.active() && (self.player.times().0 < 6.0 || self.player.waiting_picture()) || (std::env::var("BIBLIOTECA_TESTE_VOLTAR").is_ok() && !self.video_back.is_empty()) || (self.player.active() && std::env::var("BIBLIOTECA_TESTE_REF").is_ok() && self.player.times().0 <= 4.5)) && self.frames < 1500;
        // teste (BIBLIOTECA_TESTE_BAIXAR=N): clica no N-ésimo cartão do catálogo e fotografa no meio do download
        let test_tap: Option<usize> = std::env::var("BIBLIOTECA_TESTE_BAIXAR").ok().and_then(|v| v.parse().ok());
        if let Some(n) = test_tap {
            // BIBLIOTECA_TESTE_CANCELAR: um segundo clique no mesmo cartão (cancela o download)
            let again = self.frames == 90 && std::env::var("BIBLIOTECA_TESTE_CANCELAR").is_ok();
            if self.frames == 60 || again {
                if let Some(r) = self.pub_rows.as_ref().and_then(|r| r.2.get(n)).cloned() {
                    self.tap_pub(r, false);
                }
            }
        }
        let waiting = self.jobs.keys().any(|k| test_tap.is_none() || !k.starts_with("jwpub:")) || playing_early || self.images.pending() > 0;
        if !self.shot_sent && self.frames >= 120 && (!waiting || self.frames >= 900) {
            self.shot_sent = true;
            let done = self.shot_done.clone();
            let c2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.size;
                let mut bytes = Vec::with_capacity(w * h * 4);
                for p in &img.pixels {
                    let [r, g, b, a] = p.to_array();
                    bytes.extend_from_slice(&[r, g, b, a]);
                }
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if let Err(e) = image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8) {
                    eprintln!("não consegui salvar a foto: {e}");
                }
                *done.lock().unwrap() = true;
                c2.request_repaint();
            });
        }
        if *self.shot_done.lock().unwrap() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_messages();
        if !self.jobs.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        let dark = self.settings.dark;
        self.images.poll(&ctx);
        // vídeo aberto: ocupa toda a área ao lado da faixa de ícones (em tela cheia, a janela toda)
        let video = self.player.video_visible();
        let zoomed = self.reader.as_ref().is_some_and(|r| r.is_zoomed());
        let video_full = (video || zoomed) && ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if !video_full {
            self.title_bar(ui);
            self.sidebar(ui);
        }
        if self.reader.is_none() && !video {
            self.page_header(ui);
        }
        if !video {
            self.player.ui(ui, dark);
        }
        if let Some((video, r)) = self.player.speed_changed.take() {
            if video { self.settings.video_speed = r } else { self.settings.audio_speed = r }
            self.settings.save();
        }
        self.update_reader_audio();
        // teste: BIBLIOTECA_TESTE_REF=N abre a N-ésima referência da 1ª marcação que tem referências;
        // BIBLIOTECA_TESTE_VOLTAR=1 aperta Voltar quando o vídeo da referência já está no ponto
        {
            static REF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            static VOLTAR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            use std::sync::atomic::Ordering::Relaxed;
            // "N" = N-ésima referência da 1ª marcação com referências; "M,N" = da marcação M
            let want: Option<(Option<usize>, usize)> = std::env::var("BIBLIOTECA_TESTE_REF").ok().and_then(|v| match v.split_once(',') {
                Some((m, n)) => Some((m.trim().parse().ok(), n.trim().parse().ok()?)),
                None => Some((None, v.trim().parse().ok()?)),
            });
            if let Some((m, n)) = want {
                if !REF.load(Relaxed) && self.player.times().0 > 4.0 {
                    let list = match m {
                        Some(m) => self.player.marker_refs.get(m).filter(|r| !r.is_empty()),
                        None => self.player.marker_refs.iter().find(|r| !r.is_empty()),
                    };
                    if let Some(r) = list.and_then(|r| r.get(n).or(r.last())) {
                        REF.store(true, Relaxed);
                        self.player.picked_ref = Some(r.clone());
                    }
                }
                if REF.load(Relaxed) && std::env::var("BIBLIOTECA_TESTE_VOLTAR").is_ok() && !self.video_back.is_empty() && self.player.pending_seek.is_none() && self.player.times().1 > 0.0 {
                    if VOLTAR.fetch_add(1, Relaxed) == 30 {
                        self.player.back_clicked = true;
                    }
                }
            }
        }
        if let Some(rf) = self.player.picked_ref.take() {
            self.open_sign_ref(rf);
        }
        if std::mem::take(&mut self.player.back_clicked) {
            self.video_go_back();
        }
        if !self.player.active() {
            self.video_back.clear();
            self.ref_image = None;
        }
        self.player.can_back = !self.video_back.is_empty();
        if video && self.ref_image.is_some() {
            // foto citada numa marcação: no lugar do vídeo, com o layout do visualizador; fechar volta ao vídeo
            let (path, caption) = self.ref_image.clone().unwrap();
            let tex = crate::reader::load_texture(&mut self.ref_textures, ui.ctx(), &path);
            let title = self.player.title.clone();
            let act = crate::player::image_view(ui, tex.as_ref(), &title, &caption, "", 0, 1, &mut self.ref_image_view);
            if act.close {
                self.ref_image = None;
                self.ref_image_view = Default::default();
                if self.player.state() == crate::player::State::Paused {
                    self.player.toggle_pause();
                }
            }
        } else if video {
            // o vídeo fica na própria janela do app, no lugar do conteúdo
            self.player.video_view(ui);
            if let Some((v, r)) = self.player.speed_changed.take() {
                if v { self.settings.video_speed = r } else { self.settings.audio_speed = r }
                self.settings.save();
            }
        } else if let Some(mut r) = self.reader.take() {
            let mut size = self.settings.font_level;
            let act = r.ui(ui, &self.ud, dark, &mut size);
            if let Some(n) = self.pending_follow {
                if !r.loading_text && !r.doc.links.is_empty() && !self.jobs.keys().any(|k| k.starts_with("abrir:")) {
                    self.pending_follow = None;
                    if let Some(h) = r.doc.links.get(n.min(r.doc.links.len() - 1)).cloned() {
                        r.follow_link(&h);
                    }
                }
            }
            if let Some(h) = r.pending_link.take() {
                self.resolve_link(&mut r, &h);
            }
            if size != self.settings.font_level {
                self.settings.font_level = size;
                self.settings.save();
            }
            let pending_open = r.message.take().and_then(|m| m.strip_prefix("open:").map(|s| s.to_string()));
            let scroll_to = r.scroll_to_unit;
            match act {
                ReaderAction::Close => {}
                ReaderAction::PlayAudio(url, title) => {
                    self.reader = Some(r);
                    self.play_media(&url, &title);
                }
                ReaderAction::Ref(a) => self.ref_action(r, a),
                ReaderAction::OpenDoc(i) => {
                    if let Some(jp) = r.jwpub.clone() {
                        self.reader = Some(r);
                        self.open_jw_doc(jp, i);
                    }
                }
                ReaderAction::Open(href) => {
                    if let Some(ep) = r.epub.clone() {
                        let pl = r.pub_loc.clone();
                        let show_toc = r.show_toc;
                        self.open_href(ep, pl, href);
                        if let Some(n) = self.reader.as_mut() {
                            n.show_toc = show_toc;
                        }
                    }
                }
                ReaderAction::None => {
                    if let (Some(href), Some(ep)) = (pending_open, r.epub.clone()) {
                        let pl = r.pub_loc.clone();
                        self.open_href(ep, pl, href);
                        if let Some(n) = self.reader.as_mut() {
                            n.scroll_to_unit = scroll_to;
                            n.selected = scroll_to;
                        }
                    } else {
                        self.reader = Some(r);
                    }
                }
            }
        } else {
            // nota em edição (Estudo pessoal): no painel da direita, na mesma janela
            if self.note_edit.is_some() {
                egui::Panel::right("app-note-editor")
                    .resizable(true)
                    .default_size(340.0)
                    .show_separator_line(false)
                    .frame(egui::Frame::new().fill(theme::side(dark)).inner_margin(12))
                    .show(ui, |ui| self.note_edit_panel(ui));
            }
            egui::CentralPanel::default_margins()
                .frame(egui::Frame::new().fill(theme::bg(dark)).inner_margin(if self.section == Section::Home { egui::Margin::ZERO } else { egui::Margin { left: 28, right: 20, top: 12, bottom: 10 } }))
                .show(ui, |ui| match self.section {
                    Section::Home => {
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            self.home(ui);
                        });
                    }
                    Section::Bible => self.bible_ui(ui),
                    Section::Publications => self.publications(ui),
                    Section::Media => self.media_ui(ui),
                    Section::Meetings => self.meetings_ui(ui),
                    Section::Study => self.study_ui(ui),
                    Section::Search => self.search_ui(ui),
                    Section::Settings => {
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            ui.set_max_width(760.0);
                            self.settings_ui(ui);
                        });
                    }
                });
        }
        self.detail_window(&ctx);
        // aviso rápido
        if let Some((msg, until)) = self.toast.clone() {
            if ctx.input(|i| i.time) > until {
                self.toast = None;
            } else {
                egui::Area::new(egui::Id::new("toast"))
                    .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -24.0))
                    .show(&ctx, |ui| {
                        egui::Frame::new()
                            .fill(Color32::from_rgb(0x30, 0x31, 0x36))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(16, 10))
                            .show(ui, |ui| ui.label(RichText::new(msg).color(Color32::WHITE)));
                    });
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
        self.screenshot_tick(&ctx);
    }
}

/// Linhas do índice de uma publicação em sinais (como no original): capa quadrada de 96 pt e 10 pt entre linhas.
const SIGN_THUMB: f32 = 96.0;
const SIGN_ROW_H: f32 = 96.0;
const SIGN_ROW_GAP: f32 = 10.0;

/// Ícone de baixar do original: nuvem em contorno com uma seta para baixo. `bg` apaga os arcos de dentro.
fn draw_cloud(p: &egui::Painter, c: egui::Pos2, col: Color32, bg: Color32) {
    let st = egui::Stroke::new(1.6, col);
    let parts = [(egui::vec2(-7.0, -1.0), 5.5), (egui::vec2(1.0, -5.0), 7.0), (egui::vec2(8.0, 0.0), 5.0)];
    for (d, r) in parts {
        p.circle_stroke(c + d, r, st);
    }
    for (d, r) in parts {
        p.circle_filled(c + d, r - 0.9, bg);
    }
    p.rect_filled(egui::Rect::from_min_max(c + egui::vec2(-7.0, -1.0), c + egui::vec2(8.0, 4.2)), 0.0, bg);
    // seta
    p.line_segment([c + egui::vec2(0.5, -2.0), c + egui::vec2(0.5, 11.0)], st);
    p.line_segment([c + egui::vec2(-3.5, 7.0), c + egui::vec2(0.5, 11.0)], st);
    p.line_segment([c + egui::vec2(4.5, 7.0), c + egui::vec2(0.5, 11.0)], st);
}

//! O leitor: mostra um documento, deixa marcar versículos/parágrafos com as 6 cores,
//! escrever notas, usar os 10 favoritos numerados e procurar no texto.

use crate::doc::{Block, Document, Kind};
use crate::epub::Epub;
use crate::theme;
use crate::userdata::{Loc, Note, UserData};
use eframe::egui::{self, Align, Color32, FontFamily, FontId, RichText, Sense, text::LayoutJob, TextFormat};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub struct Reader {
    pub epub: Option<Arc<Epub>>,
    pub href: String,
    pub doc: Document,
    /// onde ficam as marcações deste texto
    pub loc: Loc,
    /// a publicação inteira (favoritos numerados)
    pub pub_loc: Loc,
    /// cor de cada unidade com alguma marcação (para as notas e a contagem)
    pub marks: HashMap<u32, i64>,
    /// marcações trecho por trecho (palavras), como gravadas em BlockRange
    pub mark_ranges: Vec<crate::userdata::MarkRange>,
    /// seleção com o mouse: (bloco, letra) onde começou e onde está
    sel_anchor: Option<(usize, usize)>,
    sel_focus: Option<(usize, usize)>,
    selecting: bool,
    /// onde mostrar as cores depois de soltar o botão
    palette_at: Option<egui::Pos2>,
    /// as cores foram abertas por um clique numa marcação existente (UserMarkId): trocar a cor ou apagá-la inteira
    palette_mark: Option<i64>,
    /// palavras de cada unidade, calculadas uma vez por texto
    tok_cache: Option<((usize, usize), Arc<HashMap<u32, Vec<(usize, usize, usize)>>>)>,
    /// teste: selecionar (bloco, letra)–(bloco, letra) e abrir as cores (BIBLIOTECA_TESTE_SELECAO="b,l,b,l")
    test_sel: Option<((usize, usize), (usize, usize))>,
    pub notes: Vec<Note>,
    pub selected: Option<u32>,
    pub find: String,
    pub show_toc: bool,
    pub scroll_top: bool,
    pub scroll_to_unit: Option<u32>,
    /// Teste: rolar até a N-ésima foto do texto (variável BIBLIOTECA_TESTE_FOTO).
    scroll_to_figure: Option<usize>,
    pub editing: Option<NoteEdit>,
    pub message: Option<String>,
    /// publicação .jwpub aberta (índice, fotos e legendas)
    pub jwpub: Option<Arc<crate::jwpub::JwPub>>,
    pub jw_index: usize,
    pub loading_text: bool,
    pub text_error: Option<String>,
    textures: HashMap<std::path::PathBuf, Option<egui::TextureHandle>>,
    zoom: Option<usize>,
    /// último movimento do mouse sobre a imagem ampliada (os controles somem depois de 5 s)
    zoom_view: crate::player::ImageViewState,
    /// teste: ampliar a imagem N assim que o .jwpub abrir (variável BIBLIOTECA_TESTE_AMPLIAR)
    test_zoom: Option<usize>,
    /// referência aberta no painel lateral
    pub reference: Option<RefView>,
    /// link que o app precisa resolver (versículo, outra publicação, vídeo)
    pub pending_link: Option<String>,
    ref_action: Option<RefAction>,
    /// painel de estudo aberto (o botão redondo roxo alterna)
    pub show_study: bool,
    show_find: bool,
    /// áudio do documento/capítulo aberto (endereço, título), quando o servidor tem um
    pub audio: Option<(String, String)>,
}

/// O que aparece na lateral quando se clica numa referência.
#[derive(Clone, Default)]
pub struct RefView {
    pub title: String,
    pub blocks: Vec<Block>,
    pub loading: bool,
    pub error: Option<String>,
    pub actions: Vec<(String, RefAction)>,
    /// para casar a resposta de uma busca em segundo plano
    pub token: u64,
    /// os links dos blocos apontam para `doc.links` deste texto (notas do próprio documento): podem ser clicados
    pub own_links: bool,
}

#[derive(Clone, Debug)]
pub enum RefAction {
    OpenBible { book: i64, chapter: i64, verse: i64 },
    DownloadBible,
    OpenUrl(String),
    Play(String),
    OpenEpub { file: String, href: String, unit: Option<u32>, sym: String, issue: i64, title: String },
    OpenJwpub { file: String, index: usize },
    OpenMeetings(chrono::NaiveDate),
    OpenDailyText(chrono::NaiveDate),
    OpenPublication { pub_sym: String, issue: Option<i64> },
}

#[derive(Clone, Default)]
pub struct NoteEdit {
    pub id: Option<i64>,
    pub unit: Option<u32>,
    pub title: String,
    pub content: String,
    /// quando mudou pela última vez sem ter sido gravada (segundos do egui)
    pub dirty_at: Option<f64>,
    /// o cursor já foi posto no campo certo ao abrir
    pub focused: bool,
}

#[derive(Clone)]
pub enum ReaderAction {
    None,
    Close,
    Open(String),
    OpenDoc(usize),
    Ref(RefAction),
    /// tocar o áudio do documento/capítulo aberto (endereço, título)
    PlayAudio(String, String),
}

impl Reader {
    pub fn new(epub: Option<Arc<Epub>>, href: String, doc: Document, loc: Loc, pub_loc: Loc, ud: &UserData) -> Self {
        let mut r = Reader {
            epub,
            href,
            doc,
            loc,
            pub_loc,
            marks: HashMap::new(),
            mark_ranges: Vec::new(),
            sel_anchor: None,
            sel_focus: None,
            selecting: false,
            palette_at: None,
            palette_mark: None,
            tok_cache: None,
            test_sel: std::env::var("BIBLIOTECA_TESTE_SELECAO").ok().and_then(|v| {
                let n: Vec<usize> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                (n.len() == 4).then(|| ((n[0], n[1]), (n[2], n[3])))
            }),
            notes: Vec::new(),
            selected: None,
            find: String::new(),
            show_toc: false,
            scroll_top: true,
            scroll_to_unit: None,
            scroll_to_figure: std::env::var("BIBLIOTECA_TESTE_FOTO").ok().and_then(|v| v.parse().ok()),
            // teste: abrir o editor de nota da unidade N (variável BIBLIOTECA_TESTE_NOTA)
            editing: std::env::var("BIBLIOTECA_TESTE_NOTA").ok().and_then(|v| v.parse().ok()).map(|u| NoteEdit { id: None, unit: Some(u), title: String::new(), content: String::new(), ..Default::default() }),
            message: None,
            jwpub: None,
            jw_index: 0,
            loading_text: false,
            text_error: None,
            textures: HashMap::new(),
            zoom: None,
            zoom_view: Default::default(),
            test_zoom: std::env::var("BIBLIOTECA_TESTE_AMPLIAR").ok().and_then(|v| v.parse().ok()),
            reference: None,
            pending_link: None,
            ref_action: None,
            show_study: true,
            show_find: false,
            audio: None,
        };
        r.reload(ud);
        r
    }

    pub fn block_type(&self) -> i64 {
        if self.doc.verses { 2 } else { 1 }
    }

    pub fn reload(&mut self, ud: &UserData) {
        self.mark_ranges = ud.mark_ranges(&self.loc, self.block_type());
        self.marks = HashMap::new();
        for m in &self.mark_ranges {
            self.marks.entry(m.unit).or_insert(m.color);
        }
        self.notes = ud.notes_for(&self.loc);
    }

    /// Palavras de cada unidade do texto aberto (guardadas enquanto o texto não muda).
    fn tokens(&mut self) -> Arc<HashMap<u32, Vec<(usize, usize, usize)>>> {
        let key = (self.doc.blocks.as_ptr() as usize, self.doc.blocks.len());
        if let Some((k, t)) = &self.tok_cache {
            if *k == key {
                return t.clone();
            }
        }
        let t = Arc::new(unit_tokens(&self.doc));
        self.tok_cache = Some((key, t.clone()));
        t
    }

    /// Trechos a pintar num bloco: as marcações (por palavra) e, por cima, a seleção.
    fn block_highlights(&self, tokens: &HashMap<u32, Vec<(usize, usize, usize)>>, bi: usize, blk: &Block, dark: bool) -> Vec<(usize, usize, Color32)> {
        let mut out = Vec::new();
        for m in &self.mark_ranges {
            let Some(list) = tokens.get(&m.unit) else { continue };
            if list.is_empty() {
                continue;
            }
            let last = list.len() as i64 - 1;
            let (s, e) = (m.start.unwrap_or(0).clamp(0, last) as usize, m.end.unwrap_or(last).clamp(0, last) as usize);
            let words: Vec<&(usize, usize, usize)> = list[s.min(e)..=e.max(s)].iter().filter(|w| w.0 == bi).collect();
            if let (Some(a), Some(b)) = (words.first(), words.last()) {
                out.push((a.1, b.2, theme::mark_color(m.color, dark)));
            }
        }
        if let Some((a, b)) = self.selection() {
            let len = block_len(blk);
            if a.0 <= bi && bi <= b.0 {
                let from = if bi == a.0 { a.1 } else { 0 };
                let to = if bi == b.0 { b.1 } else { len };
                if to > from {
                    out.push((from, to, SELECTION_COLOR));
                }
            }
        }
        out
    }

    /// A seleção em ordem (começo, fim), se houver alguma letra selecionada.
    fn selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, b) = (self.sel_anchor?, self.sel_focus?);
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        (a != b).then_some((a, b))
    }

    /// Arrastar com o botão esquerdo seleciona o texto; ao soltar, aparecem as cores.
    fn update_selection(&mut self, ctx: &egui::Context, hover: Option<(usize, usize)>) {
        if !self.doc.blocks.is_empty() && !self.loading_text {
            if let Some((a, b)) = self.test_sel.take() {
                self.sel_anchor = Some(a);
                self.sel_focus = Some(b);
                self.palette_at = Some(egui::pos2(640.0, 330.0));
            }
        }
        let (pressed, down, released) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released()));
        if pressed {
            if let Some(h) = hover {
                // começar outra seleção (um clique fora das cores também fecha a anterior)
                if self.palette_at.is_none() || !self.palette_contains(ctx) {
                    self.sel_anchor = Some(h);
                    self.sel_focus = Some(h);
                    self.selecting = true;
                    self.palette_at = None;
                }
            } else if !self.palette_contains(ctx) {
                self.clear_selection();
            }
        }
        if self.selecting && down {
            if let Some(h) = hover {
                self.sel_focus = Some(h);
            }
        }
        if self.selecting && released {
            self.selecting = false;
            if self.selection().is_some() {
                self.palette_at = ctx.input(|i| i.pointer.interact_pos());
                self.palette_mark = None;
            } else {
                // clique sem arrastar numa marcação: as cores dessa marcação (como tocar numa marcação no original)
                let hit = self.sel_anchor.and_then(|a| self.mark_at(a));
                self.sel_anchor = None;
                self.sel_focus = None;
                if let Some(id) = hit {
                    self.palette_mark = Some(id);
                    self.palette_at = ctx.input(|i| i.pointer.interact_pos());
                }
            }
        }
    }

    fn palette_contains(&self, ctx: &egui::Context) -> bool {
        let Some(p) = ctx.input(|i| i.pointer.interact_pos()) else { return false };
        ctx.memory(|m| m.area_rect(egui::Id::new("mark-palette"))).is_some_and(|r| r.contains(p))
    }

    fn clear_selection(&mut self) {
        self.sel_anchor = None;
        self.sel_focus = None;
        self.selecting = false;
        self.palette_at = None;
        self.palette_mark = None;
    }

    /// A seleção em palavras: (unidade, primeira, última, última palavra da unidade) para cada unidade tocada.
    fn selection_tokens(&mut self) -> Vec<(u32, i64, i64, i64)> {
        let Some((a, b)) = self.selection() else { return Vec::new() };
        let tokens = self.tokens();
        let mut out: Vec<(u32, i64, i64, i64)> = Vec::new();
        for (u, list) in tokens.iter() {
            let hit: Vec<usize> = list
                .iter()
                .enumerate()
                .filter(|(_, w)| (w.0, w.2) > a && (w.0, w.1) < b)
                .map(|(i, _)| i)
                .collect();
            if let (Some(f), Some(l)) = (hit.first(), hit.last()) {
                out.push((*u, *f as i64, *l as i64, list.len() as i64 - 1));
            }
        }
        out.sort_by_key(|x| x.0);
        out
    }

    /// Onde fica uma marcação no texto: (bloco, letra) do começo e do fim, juntando todos os seus trechos.
    fn mark_span(&self, tokens: &HashMap<u32, Vec<(usize, usize, usize)>>, mark_id: i64) -> Option<((usize, usize), (usize, usize))> {
        let mut span: Option<((usize, usize), (usize, usize))> = None;
        for m in self.mark_ranges.iter().filter(|m| m.mark_id == mark_id) {
            let Some(list) = tokens.get(&m.unit).filter(|l| !l.is_empty()) else { continue };
            let last = list.len() as i64 - 1;
            let (s, e) = (m.start.unwrap_or(0).clamp(0, last) as usize, m.end.unwrap_or(last).clamp(0, last) as usize);
            let (a, b) = ((list[s.min(e)].0, list[s.min(e)].1), (list[e.max(s)].0, list[e.max(s)].2));
            span = Some(match span {
                None => (a, b),
                Some((x, y)) => (x.min(a), y.max(b)),
            });
        }
        span
    }

    /// A marcação sob uma letra do texto, se houver (a mais nova por cima).
    fn mark_at(&mut self, at: (usize, usize)) -> Option<i64> {
        let tokens = self.tokens();
        let ids: Vec<i64> = self.mark_ranges.iter().map(|m| m.mark_id).rev().collect();
        ids.into_iter().find(|id| self.mark_span(&tokens, *id).is_some_and(|(a, b)| a <= at && at < b))
    }

    /// O texto selecionado (para copiar).
    fn selection_text(&self) -> String {
        match self.selection() {
            Some(span) => self.span_text(span),
            None => String::new(),
        }
    }

    fn span_text(&self, (a, b): ((usize, usize), (usize, usize))) -> String {
        let mut out = String::new();
        for bi in a.0..=b.0 {
            let Some(blk) = self.doc.blocks.get(bi) else { break };
            let t: Vec<char> = blk.spans.iter().flat_map(|s| s.text.chars()).collect();
            let from = if bi == a.0 { a.1 } else { 0 };
            let to = if bi == b.0 { b.1.min(t.len()) } else { t.len() };
            if from < to {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.extend(&t[from..to]);
            }
        }
        out.trim().to_string()
    }

    /// As cores, perto de onde a seleção terminou: marcar, tirar a marcação, nota, copiar.
    fn mark_palette(&mut self, ctx: &egui::Context, ud: &UserData, dark: bool) {
        let Some(at) = self.palette_at else { return };
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.clear_selection();
            return;
        }
        let mut pick: Option<Option<i64>> = None;
        let mut note = false;
        let mut copy = false;
        let current = self.palette_mark.and_then(|id| self.mark_ranges.iter().find(|m| m.mark_id == id).map(|m| m.color));
        let default_color = DEFAULT_MARK_COLOR.load(std::sync::atomic::Ordering::Relaxed);
        if self.palette_mark.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            pick = Some(Some(default_color));
        }
        egui::Area::new(egui::Id::new("mark-palette"))
            .order(egui::Order::Foreground)
            .fixed_pos(at + egui::vec2(-120.0, 14.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::card(dark))
                    .stroke(egui::Stroke::new(1.0, Color32::from_black_alpha(40)))
                    .corner_radius(8)
                    .shadow(egui::Shadow { offset: [0, 3], blur: 12, spread: 0, color: Color32::from_black_alpha(60) })
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for c in 1..=6i64 {
                                let (rect, resp) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), Sense::click());
                                ui.painter().circle_filled(rect.center(), 11.0, theme::mark_solid(c, dark));
                                // a cor desta marcação (ou a padrão, ao marcar) fica com um anel
                                if current.unwrap_or(default_color) == c {
                                    ui.painter().circle_stroke(rect.center(), 13.5, egui::Stroke::new(2.0, theme::accent(dark)));
                                }
                                if resp.hovered() {
                                    ui.painter().circle_stroke(rect.center(), 13.0, egui::Stroke::new(1.5, theme::text(dark)));
                                }
                                if resp.on_hover_text(format!("Marcar de {}", theme::MARK_NAMES[(c - 1) as usize].to_lowercase())).clicked() {
                                    pick = Some(Some(c));
                                }
                            }
                            ui.separator();
                            let tip = if self.palette_mark.is_some() { "Apagar esta marcação" } else { "Tirar a marcação do trecho" };
                            if ui.add(egui::Button::new(RichText::new("Tirar").small()).frame(false)).on_hover_text(tip).clicked() {
                                pick = Some(None);
                            }
                            if ui.add(egui::Button::new("📝").frame(false)).on_hover_text("Nota").clicked() {
                                note = true;
                            }
                            if ui.add(egui::Button::new("📋").frame(false)).on_hover_text("Copiar").clicked() {
                                copy = true;
                            }
                        });
                    });
            });
        if let (Some(id), Some(color)) = (self.palette_mark, pick) {
            match color {
                Some(c) => {
                    ud.set_mark_color(id, c);
                    DEFAULT_MARK_COLOR.store(c, std::sync::atomic::Ordering::Relaxed);
                }
                None => ud.delete_mark(id),
            }
            self.reload(ud);
            self.clear_selection();
            return;
        }
        if self.palette_mark.is_some() && (copy || note) {
            let tokens = self.tokens();
            let id = self.palette_mark.unwrap_or(0);
            if let Some(span) = self.mark_span(&tokens, id) {
                self.sel_anchor = Some(span.0);
                self.sel_focus = Some(span.1);
            }
        }
        if let Some(color) = pick {
            if let Some(c) = color {
                DEFAULT_MARK_COLOR.store(c, std::sync::atomic::Ordering::Relaxed);
            }
            let ranges = self.selection_tokens();
            if !ranges.is_empty() {
                ud.paint_marks(&self.loc, self.block_type(), &ranges, color);
                self.reload(ud);
            }
            self.clear_selection();
        } else if copy {
            ctx.copy_text(self.selection_text());
            self.clear_selection();
        } else if note {
            let unit = self.selection_tokens().first().map(|r| r.0);
            let quote = self.selection_text();
            self.editing = Some(NoteEdit { id: None, unit, title: String::new(), content: if quote.is_empty() { String::new() } else { format!("“{}”\n\n", short(&quote, 300)) }, dirty_at: (!quote.is_empty()).then_some(0.0), ..Default::default() });
            self.clear_selection();
        }
    }

    fn unit_label(&self, u: u32) -> String {
        if self.doc.verses { format!("versículo {u}") } else { "parágrafo".to_string() }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, ud: &UserData, dark: bool, font_level: &mut usize) -> ReaderAction {
        let mut action = ReaderAction::None;
        if self.jwpub.is_some() {
            if let Some(n) = self.test_zoom.take() {
                self.zoom = Some(n);
            }
        }
        // imagem ampliada: no lugar do leitor, na mesma janela (como o vídeo)
        if self.zoom.is_some() {
            self.image_viewer(ui);
            return action;
        }
        // barra superior, como a do original: voltar, índice, título e publicação, ícones à direita
        let subtitle = match &self.jwpub {
            Some(j) => j.title.clone(),
            None => self.pub_loc.title.clone(),
        };
        let has_toc = self.epub.is_some() || self.jwpub.is_some();
        egui::Panel::top("reader-bar")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::bg(dark)).inner_margin(egui::Margin { left: 8, right: 10, top: 5, bottom: 5 }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let icon = |ui: &mut egui::Ui, t: &str, tip: &str, on: bool| {
                        let txt = RichText::new(t).size(17.0).color(if on { theme::accent(dark) } else { theme::text(dark) });
                        ui.add(egui::Button::new(txt).frame(false).min_size(egui::vec2(32.0, 30.0))).on_hover_text(tip)
                    };
                    if icon(ui, "←", "Voltar", false).clicked() {
                        action = ReaderAction::Close;
                    }
                    if has_toc && icon(ui, "☰", "Índice", self.show_toc).clicked() {
                        self.show_toc = !self.show_toc;
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add(egui::Label::new(RichText::new(&self.doc.title).font(FontId::new(14.5, theme::bold()))).truncate());
                        if !subtitle.is_empty() && subtitle != self.doc.title {
                            ui.add(egui::Label::new(RichText::new(&subtitle).size(12.0).color(theme::muted(dark))).truncate());
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if icon(ui, "A+", "Aumentar o texto", false).clicked() {
                            *font_level = (*font_level + 1).min(crate::store::FONT_LEVEL_PERCENT.len() - 1);
                        }
                        if icon(ui, "A−", "Diminuir o texto", false).clicked() {
                            *font_level = font_level.saturating_sub(1);
                        }
                        let has_fav = ud.is_favorite(&self.pub_loc);
                        if icon(ui, if has_fav { "★" } else { "☆" }, "Favoritos", has_fav).clicked() {
                            ud.toggle_favorite(&self.pub_loc);
                        }
                        self.bookmark_menu(ui, ud);
                        if icon(ui, "🔍", "Procurar no texto", self.show_find).clicked() {
                            self.show_find = !self.show_find;
                            if !self.show_find {
                                self.find.clear();
                            }
                        }
                        if let Some((url, title)) = &self.audio {
                            if icon(ui, "🎧", "Ouvir este capítulo", false).clicked() {
                                action = ReaderAction::PlayAudio(url.clone(), title.clone());
                            }
                        }
                        if self.show_find {
                            ui.add(egui::TextEdit::singleline(&mut self.find).hint_text("Procurar no texto").desired_width(180.0));
                        }
                    });
                });
            });
        // anterior / próximo (setas nas laterais do texto)
        let (prev_act, next_act): (Option<ReaderAction>, Option<ReaderAction>) = if let Some(jp) = &self.jwpub {
            let i = self.jw_index;
            (if i > 0 { Some(ReaderAction::OpenDoc(i - 1)) } else { None }, if i + 1 < jp.docs.len() { Some(ReaderAction::OpenDoc(i + 1)) } else { None })
        } else if self.epub.is_some() {
            let (p, n) = self.neighbours();
            (p.map(ReaderAction::Open), n.map(ReaderAction::Open))
        } else {
            (None, None)
        };

        // índice
        if self.show_toc {
            if let Some(ep) = self.epub.clone() {
                egui::Panel::left("toc")
                    .resizable(true)
                    .default_size(280.0)
                    .size_range(200.0..=380.0)
                    .frame(egui::Frame::new().fill(theme::side(dark)).inner_margin(10))
                    .show(ui, |ui| {
                        ui.label(RichText::new("Índice").font(FontId::new(17.0, theme::bold())));
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            for t in &ep.toc {
                                ui.horizontal(|ui| {
                                    ui.add_space(t.depth as f32 * 14.0);
                                    if ui.add(egui::Button::selectable(t.href == self.href, &t.title).wrap()).clicked() {
                                        action = ReaderAction::Open(t.href.clone());
                                    }
                                });
                            }
                        });
                    });
            }
        }

        if self.show_toc {
            if let Some(jp) = self.jwpub.clone() {
                egui::Panel::left("toc-jwpub")
                    .resizable(true)
                    .default_size(300.0)
                    .size_range(220.0..=420.0)
                    .frame(egui::Frame::new().fill(theme::side(dark)).inner_margin(10))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            if let Some(c) = jp.cover.clone() {
                                if let Some(t) = self.texture(ui.ctx(), &c) {
                                    let w = ui.available_width().min(200.0);
                                    let s = t.size_vec2();
                                    ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(w, w * s.y / s.x.max(1.0))).corner_radius(6));
                                }
                            }
                            ui.add(egui::Label::new(RichText::new(&jp.title).font(FontId::new(15.0, theme::bold()))).wrap());
                            ui.add_space(6.0);
                            for (i, d) in jp.docs.iter().enumerate() {
                                let label = if d.context.is_empty() { d.title.clone() } else { format!("{}\n{}", d.context, d.title) };
                                ui.horizontal(|ui| {
                                    // miniatura do documento, como no índice do original
                                    match d.thumb.clone().and_then(|t| self.texture(ui.ctx(), &t)) {
                                        Some(t) => {
                                            ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(44.0, 44.0)).corner_radius(4));
                                        }
                                        None => {
                                            ui.add_space(48.0);
                                        }
                                    }
                                    if ui.add(egui::Button::selectable(i == self.jw_index, label).wrap()).clicked() {
                                        action = ReaderAction::OpenDoc(i);
                                    }
                                });
                            }
                        });
                    });
            }
        }

        // painel de estudo (direita); a nota em edição fica nele
        if self.editing.is_some() {
            self.show_study = true;
        }
        if self.show_study || self.reference.is_some() {
            egui::Panel::right("study")
                .resizable(true)
                .default_size(320.0)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(theme::side(dark)).inner_margin(12))
                .show(ui, |ui| self.study_pane(ui, ud, dark));
        }

        // texto
        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(theme::card(dark))).show(ui, |ui| {
            let area = ui.max_rect();
            let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(&self.href);
            if self.scroll_top {
                sa = sa.vertical_scroll_offset(0.0);
                self.scroll_top = false;
            }
            sa.show(ui, |ui| {
                let avail = ui.available_width();
                let w = (avail - 48.0).clamp(200.0, 760.0);
                let pad = ((avail - w) / 2.0).max(16.0);
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.vertical(|ui| {
                        ui.set_max_width(w);
                        ui.add_space(18.0);
                        self.jwpub_header(ui, dark);
                        let noted: HashSet<u32> = self.notes.iter().filter_map(|n| n.block.map(|b| b as u32)).collect();
                        let mut clicked: Option<u32> = None;
                        let mut link_clicked: Option<u32> = None;
                        let figures: Vec<crate::jwpub::JwImage> = self.jwpub.as_ref().and_then(|j| j.docs.get(self.jw_index)).map(|d| d.images.clone()).unwrap_or_default();
                        let mut zoom_to: Option<usize> = None;
                        let tokens = self.tokens();
                        let mut hover: Option<(usize, usize)> = None;
                        for (bi, blk) in self.doc.blocks.iter().enumerate() {
                            if let Kind::Figure(fi) = blk.kind {
                                if let Some(im) = figures.get(fi as usize) {
                                    let top = ui.cursor().min;
                                    // Multimedia.SuppressZoom: essa imagem não abre ampliada
                                    if draw_figure(ui, &mut self.textures, im, dark) && !im.suppress_zoom {
                                        zoom_to = Some(fi as usize);
                                    }
                                    if self.scroll_to_figure.is_some_and(|n| n == fi as usize) {
                                        ui.scroll_to_rect(egui::Rect::from_min_max(top - egui::vec2(0.0, 160.0), ui.cursor().min), Some(Align::TOP));
                                        self.scroll_to_figure = None;
                                    }
                                }
                                continue;
                            }
                            let hl = self.block_highlights(&tokens, bi, blk, dark);
                            let r = draw_block(ui, blk, crate::store::font_px(*font_level), dark, &hl, self.selected, &noted, &self.find, self.doc.verses);
                            if let Some(c) = r.hover_char {
                                hover = Some((bi, c));
                            }
                            if let Some((u, link)) = r.clicked {
                                if link != 0 {
                                    link_clicked = Some(link);
                                } else {
                                    clicked = Some(u);
                                }
                            }
                            if let (Some(target), Some(rect)) = (self.scroll_to_unit, r.rect) {
                                if blk.units().contains(&target) {
                                    ui.scroll_to_rect(rect, Some(Align::TOP));
                                    self.scroll_to_unit = None;
                                }
                            }
                        }
                        if self.loading_text {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("Buscando o texto deste artigo…").color(theme::muted(dark)));
                            });
                        } else if let Some(e) = &self.text_error {
                            ui.label(RichText::new(e).color(theme::muted(dark)));
                        } else if self.doc.blocks.is_empty() {
                            ui.label(RichText::new("Esta página não tem texto.").color(theme::muted(dark)));
                        }
                        ui.add_space(70.0);
                        self.update_selection(ui.ctx(), hover);
                        if let Some(u) = clicked.filter(|_| self.sel_anchor.is_none()) {
                            self.selected = if self.selected == Some(u) { None } else { Some(u) };
                        }
                        if zoom_to.is_some() {
                            self.zoom = zoom_to;
                        }
                        if let Some(l) = link_clicked {
                            if let Some(h) = self.doc.link(l).map(|s| s.to_string()) {
                                self.follow_link(&h);
                            }
                        }
                    });
                });
            });
            // setas ‹ › nas laterais, no meio da altura (como no original)
            let arrow = |ui: &mut egui::Ui, x: f32, t: &str, enabled: bool| -> bool {
                let r = egui::Rect::from_center_size(egui::pos2(x, area.center().y), egui::vec2(26.0, 44.0));
                let b = egui::Button::new(RichText::new(t).size(20.0).color(theme::muted(dark))).frame(false);
                ui.put(r, b).on_hover_text(if t == "‹" { "Anterior" } else { "Próximo" }).clicked() && enabled
            };
            if prev_act.is_some() && arrow(ui, area.min.x + 14.0, "‹", true) {
                action = prev_act.clone().unwrap_or(ReaderAction::None);
            }
            if next_act.is_some() && arrow(ui, area.max.x - 16.0, "›", true) {
                action = next_act.clone().unwrap_or(ReaderAction::None);
            }
            // botão redondo roxo: abre/fecha o painel de estudo
            let c = egui::pos2(area.max.x - 34.0, area.max.y - 34.0);
            let fr = egui::Rect::from_center_size(c, egui::vec2(42.0, 42.0));
            let resp = ui.interact(fr, ui.id().with("fab"), Sense::click());
            ui.painter().circle_filled(c, 21.0, if resp.hovered() { theme::accent(dark).gamma_multiply(0.85) } else { theme::accent(dark) });
            ui.painter().text(c, egui::Align2::CENTER_CENTER, if self.show_study { "»" } else { "«" }, FontId::proportional(18.0), Color32::WHITE);
            if resp.on_hover_text("Painel de estudo").clicked() {
                self.show_study = !self.show_study;
            }
        });

        self.mark_palette(ui.ctx(), ud, dark);
        if let Some(a) = self.ref_action.take() {
            if matches!(action, ReaderAction::None) {
                action = ReaderAction::Ref(a);
            }
        }
        action
    }

    /// Segue um link do texto: notas e trechos do próprio EPUB abrem aqui; o resto o app resolve.
    pub fn follow_link(&mut self, href: &str) {
        match crate::refs::parse(href) {
            crate::refs::Ref::Note(id) => {
                if let Some(blocks) = self.doc.notes.get(&id).cloned() {
                    let title = note_title(&blocks);
                    let mut blocks = strip_backlink(blocks);
                    // as notas tiradas do RTF começam com o próprio título (ex.: "jr 29"): não repetir
                    if blocks.first().is_some_and(|b| b.text().trim() == title.trim()) {
                        blocks.remove(0);
                    }
                    self.reference = Some(RefView { title, blocks, own_links: true, ..Default::default() });
                } else {
                    self.reference = Some(RefView { title: "Nota".into(), error: Some("Esta nota não está no texto.".into()), ..Default::default() });
                }
            }
            crate::refs::Ref::Extracted { file, id } => {
                let blocks = self.epub.as_ref().and_then(|ep| ep.note_in(&self.href, &file, &id));
                self.reference = Some(match blocks {
                    Some(b) => RefView { title: note_title(&b), blocks: strip_backlink(b), ..Default::default() },
                    None => RefView { title: "Referência".into(), error: Some("Não achei este trecho na publicação.".into()), ..Default::default() },
                });
            }
            crate::refs::Ref::Anchor(id) => {
                if let Some(u) = self.doc.anchors.get(&id) {
                    self.scroll_to_unit = Some(*u);
                    self.selected = Some(*u);
                }
            }
            _ => self.pending_link = Some(href.to_string()),
        }
    }

    fn reference_card(&mut self, ui: &mut egui::Ui, dark: bool) {
        let Some(rv) = self.reference.clone() else { return };
        let mut close = false;
        let mut follow: Option<String> = None;
        egui::Frame::new().fill(theme::card(dark)).corner_radius(8).inner_margin(10).stroke(egui::Stroke::new(1.0, theme::accent(dark).gamma_multiply(0.4))).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                // o título quebra antes do botão de fechar (títulos longos, como os dos trechos de publicações)
                let w = (ui.available_width() - 34.0).max(60.0);
                ui.allocate_ui_with_layout(egui::vec2(w, 0.0), egui::Layout::top_down(Align::LEFT), |ui| {
                    ui.set_max_width(w);
                    ui.add(egui::Label::new(RichText::new(&rv.title).font(FontId::new(15.5, theme::bold())).color(theme::accent(dark))).wrap());
                });
                ui.with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
                    if ui.small_button("✖").on_hover_text("Fechar").clicked() {
                        close = true;
                    }
                });
            });
            if rv.loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Buscando…").color(theme::muted(dark)));
                });
            }
            if let Some(e) = &rv.error {
                ui.label(RichText::new(e).color(theme::muted(dark)));
            }
            let empty_marks: Vec<(usize, usize, Color32)> = Vec::new();
            let empty_notes = HashSet::new();
            egui::ScrollArea::vertical().id_salt("ref-scroll").max_height(420.0).show(ui, |ui| {
                for b in &rv.blocks {
                    let r = draw_block(ui, b, 15.0, dark, &empty_marks, None, &empty_notes, "", true);
                    // links dentro do trecho (ex.: "Abrir na publicação ›", versículos citados)
                    if let Some((_, l)) = r.clicked.filter(|c| c.1 != 0 && rv.own_links) {
                        follow = self.doc.link(l).map(|s| s.to_string());
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                for (label, a) in &rv.actions {
                    if ui.button(label).clicked() {
                        self.ref_action = Some(a.clone());
                    }
                }
            });
        });
        if close {
            self.reference = None;
        }
        if let Some(h) = follow {
            self.follow_link(&h);
        }
        ui.add_space(8.0);
    }

    /// Carrega (uma vez) uma foto do .jwpub como textura, reduzida a no máximo 1400 px.
    fn texture(&mut self, ctx: &egui::Context, path: &std::path::Path) -> Option<egui::TextureHandle> {
        load_texture(&mut self.textures, ctx, path)
    }

    /// Título da semana e fotos (com legenda) do documento do .jwpub.
    fn jwpub_header(&mut self, ui: &mut egui::Ui, dark: bool) {
        let Some(jp) = self.jwpub.clone() else { return };
        let Some(d) = jp.docs.get(self.jw_index) else { return };
        if !d.context.is_empty() {
            ui.label(RichText::new(&d.context).small().color(theme::accent(dark)));
        }
        if self.doc.blocks.is_empty() || self.loading_text {
            ui.label(RichText::new(&d.title).font(FontId::new(24.0, theme::bold())));
        }
        if d.images.is_empty() {
            return;
        }
        // fotos já colocadas no texto não se repetem aqui; enquanto o texto carrega, só a de abertura
        let placed: HashSet<usize> = self.doc.blocks.iter().filter_map(|b| if let Kind::Figure(i) = b.kind { Some(i as usize) } else { None }).collect();
        let waiting = self.loading_text || self.doc.blocks.is_empty();
        let head: Vec<usize> = (0..d.images.len())
            .filter(|i| !placed.contains(i) && (!waiting || d.images[*i].ordinal.is_none()) && (self.text_error.is_some() || !self.doc.blocks.is_empty() || d.images[*i].ordinal.is_none()))
            .collect();
        if head.is_empty() {
            return;
        }
        ui.add_space(6.0);
        let w = ui.available_width();
        let mut open: Option<usize> = None;
        for i in head {
            let im = &d.images[i];
            if let Some(t) = self.texture(ui.ctx(), &im.path) {
                let s = t.size_vec2();
                let tw = if i == 0 { w } else { (w * 0.8).min(s.x) };
                let r = ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(tw, tw * s.y / s.x.max(1.0))).corner_radius(8).sense(Sense::click()));
                if !im.suppress_zoom && r.on_hover_text("Clique para ampliar").clicked() {
                    open = Some(i);
                }
            }
            if !im.caption.is_empty() {
                ui.label(RichText::new(&im.caption).small().color(theme::muted(dark)));
            }
            ui.add_space(10.0);
        }
        if open.is_some() {
            self.zoom = open;
        }
        ui.separator();
    }

    /// A imagem ampliada ocupa a área do leitor, com o mesmo layout do player de vídeo (`player::image_view`).
    pub fn is_zoomed(&self) -> bool {
        self.zoom.is_some()
    }

    fn image_viewer(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.zoom else { return };
        let images: Vec<crate::jwpub::JwImage> = self.jwpub.as_ref().and_then(|j| j.docs.get(self.jw_index)).map(|d| d.images.clone()).unwrap_or_default();
        let Some(im) = images.get(i).cloned() else {
            self.zoom = None;
            return;
        };
        let tex = self.texture(ui.ctx(), &im.path);
        let title = if im.label.is_empty() { self.doc.title.clone() } else { im.label.clone() };
        let act = crate::player::image_view(ui, tex.as_ref(), &title, &im.caption, &im.size_constraint, i, images.len(), &mut self.zoom_view);
        if act.close {
            self.zoom = None;
            self.zoom_view = Default::default();
        } else if act.prev && i > 0 {
            self.zoom = Some(i - 1);
        } else if act.next && i + 1 < images.len() {
            self.zoom = Some(i + 1);
        }
    }

    fn neighbours(&self) -> (Option<String>, Option<String>) {
        let Some(ep) = &self.epub else { return (None, None) };
        // Bíblia: capítulo anterior/seguinte, atravessando livros
        if let Some((b, c)) = ep.chapter_of(&self.href) {
            let all: Vec<&String> = ep.books.iter().flat_map(|bk| bk.chapters.iter()).collect();
            let book = &ep.books[(b - 1) as usize];
            let cur = &book.chapters[(c - 1) as usize];
            let i = all.iter().position(|h| *h == cur).unwrap_or(0);
            return (
                if i > 0 { Some(all[i - 1].clone()) } else { None },
                all.get(i + 1).map(|s| (*s).clone()),
            );
        }
        match ep.spine_pos(&self.href) {
            Some(i) => (
                if i > 0 { ep.spine.get(i - 1).cloned() } else { None },
                ep.spine.get(i + 1).cloned(),
            ),
            None => (None, ep.spine.first().cloned()),
        }
    }

    fn bookmark_menu(&mut self, ui: &mut egui::Ui, ud: &UserData) {
        let marks = ud.bookmarks(&self.pub_loc);
        ui.menu_button(RichText::new("🔖").size(17.0), |ui| {
            ui.label(RichText::new("Guarde até 10 posições nesta publicação").small());
            for slot in 0..crate::userdata::BOOKMARK_SLOTS as i64 {
                let existing = marks.iter().find(|b| b.slot == slot);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{}", slot + 1)).font(FontId::new(15.0, theme::bold())));
                    match existing {
                        Some(b) => {
                            let label = if b.snippet.is_empty() { b.title.clone() } else { format!("{} — {}", b.title, short(&b.snippet, 40)) };
                            if ui.button(label).on_hover_text("Ir para esta posição").clicked() {
                                if let Some(l) = ud.location_by_id(b.loc_id) {
                                    if let Some(ep) = &self.epub {
                                        let target = match (l.book, l.chapter) {
                                            (Some(bk), Some(ch)) if bk > 0 => ep
                                                .books
                                                .get((bk - 1) as usize)
                                                .and_then(|x| x.chapters.get((ch - 1) as usize))
                                                .cloned(),
                                            _ => l.track.and_then(|t| ep.spine.get(t as usize).cloned()),
                                        };
                                        if let Some(t) = target {
                                            self.message = Some(format!("open:{t}"));
                                            self.scroll_to_unit = b.block.map(|x| x as u32);
                                        }
                                    }
                                }
                                ui.close();
                            }
                            if ui.small_button("✖").on_hover_text("Apagar").clicked() {
                                ud.remove_bookmark(&self.pub_loc, slot);
                            }
                        }
                        None => {
                            if ui.button("Guardar aqui").clicked() {
                                let snippet = self.selected.map(|u| self.doc.unit_text(u)).unwrap_or_default();
                                ud.set_bookmark(
                                    &self.pub_loc,
                                    &self.loc,
                                    slot,
                                    &self.doc.title,
                                    &short(&snippet, 120),
                                    self.block_type(),
                                    self.selected,
                                );
                                ui.close();
                            }
                        }
                    }
                });
            }
        });
    }

    fn study_pane(&mut self, ui: &mut egui::Ui, ud: &UserData, dark: bool) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            self.note_panel(ui, ud, dark);
            self.reference_card(ui, dark);
            match self.selected {
                Some(u) => {
                    ui.label(RichText::new(format!("Selecionado: {}", self.unit_label(u))).font(FontId::new(15.0, theme::bold())));
                    ui.label(RichText::new(short(&self.doc.unit_text(u), 160)).color(theme::muted(dark)).small());
                    ui.add_space(4.0);
                    ui.label(RichText::new("Para marcar com cor, selecione o trecho com o mouse (clique e arraste) e escolha a cor.").small().color(theme::muted(dark)));
                    ui.horizontal(|ui| {
                        if self.marks.contains_key(&u) && ui.button("Tirar a marcação").clicked() {
                            ud.clear_mark(&self.loc, self.block_type(), u);
                            self.reload(ud);
                        }
                        if ui.button("📝 Nota").clicked() {
                            self.editing = Some(NoteEdit { id: None, unit: Some(u), title: String::new(), content: String::new(), ..Default::default() });
                        }
                        if ui.button("📋 Copiar").clicked() {
                            ui.ctx().copy_text(self.doc.unit_text(u));
                        }
                    });
                }
                None => {
                    if self.reference.is_none() && self.notes.is_empty() {
                        // como no original, quando não há nada no painel
                        ui.add_space(4.0);
                        ui.vertical_centered(|ui| ui.label(RichText::new("Nenhum conteúdo de estudo").size(13.0).color(theme::muted(dark))));
                        ui.add_space(10.0);
                    }
                    ui.label(
                        RichText::new(if self.doc.verses {
                            "Selecione o texto com o mouse para marcar com cor. Clique num versículo para escrever uma nota ou copiar."
                        } else {
                            "Selecione o texto com o mouse para marcar com cor. Clique num parágrafo para escrever uma nota ou copiar."
                        })
                        .size(12.5)
                        .color(theme::muted(dark)),
                    );
                    if ui.button("📝 Nota sobre esta página").clicked() {
                        self.editing = Some(NoteEdit { id: None, unit: None, title: self.doc.title.clone(), content: String::new(), ..Default::default() });
                    }
                }
            }
            ui.separator();
            ui.label(RichText::new(format!("Notas nesta página ({})", self.notes.len())).font(FontId::new(15.0, theme::bold())));
            let mut del: Option<i64> = None;
            for n in &self.notes {
                let note_color = n.block.and_then(|b| self.marks.get(&(b as u32)).copied()).unwrap_or(0);
                egui::Frame::new().fill(theme::note_bg(note_color, dark)).corner_radius(2).inner_margin(8).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if !n.title.is_empty() {
                        ui.label(RichText::new(&n.title).font(FontId::new(14.5, theme::bold())));
                    }
                    ui.label(short(&n.content, 300));
                    ui.horizontal(|ui| {
                        if let Some(b) = n.block {
                            if ui.small_button(if self.doc.verses { format!("v. {b}") } else { "ir ao parágrafo".into() }).clicked() {
                                self.selected = Some(b as u32);
                                self.scroll_to_unit = Some(b as u32);
                            }
                        }
                        if ui.small_button("Editar").clicked() {
                            self.editing = Some(NoteEdit { id: Some(n.id), unit: n.block.map(|b| b as u32), title: n.title.clone(), content: n.content.clone(), ..Default::default() });
                        }
                        if ui.small_button("Apagar").clicked() {
                            del = Some(n.id);
                        }
                    });
                });
            }
            if let Some(id) = del {
                ud.delete_note(id);
                self.reload(ud);
            }
            let marked = self.marks.len();
            if marked > 0 {
                ui.separator();
                ui.label(RichText::new(format!("{marked} marcação(ões) nesta página")).color(theme::muted(dark)));
            }
        });
    }

    /// Editor da nota no painel da direita (no lugar da janela separada), gravando sozinho.
    fn note_panel(&mut self, ui: &mut egui::Ui, ud: &UserData, dark: bool) {
        let Some(mut ed) = self.editing.clone() else { return };
        let quote = ed.unit.map(|u| short(&self.doc.unit_text(u), 160));
        let act = note_editor(ui, &mut ed, quote.as_deref(), dark);
        let close = matches!(act, NoteEditorAction::Close);
        // grava quando o tempo passa ou ao fechar com mudanças pendentes; nota vazia nova não é criada
        let pending = ed.dirty_at.is_some() && (matches!(act, NoteEditorAction::Save) || close);
        if pending && (ed.id.is_some() || !ed.title.trim().is_empty() || !ed.content.trim().is_empty()) {
            match ed.id {
                Some(id) => ud.update_note(id, &ed.title, &ed.content),
                None => ed.id = Some(ud.add_note(Some(&self.loc), self.block_type(), ed.unit, &ed.title, &ed.content)),
            }
            ed.dirty_at = None;
            self.reload(ud);
        }
        self.editing = if close { None } else { Some(ed) };
    }
}

/// O que a pessoa fez no editor de nota.
pub enum NoteEditorAction {
    None,
    /// gravar agora e continuar editando (1 s depois da última mudança)
    Save,
    /// gravar o que faltar e fechar
    Close,
}

/// Gravação automática do editor do original (`NoteEditor.bundle.js`: `_delayMilliseconds = 1e3`,
/// `_schedulePersistence` a cada mudança).
pub const NOTE_SAVE_DELAY_S: f64 = 1.0;

/// Editor de nota para o painel da direita (leitor e Estudo pessoal), como o do original: grava sozinho
/// 1 s depois da última mudança; Enter no título passa para o texto (`_onTitleKeyPress`); ao abrir, o cursor
/// vai para o título se estiver vazio, senão para o texto (`setFocus`); "Pronto"/Esc/Ctrl+Enter grava o que
/// faltar e fecha (`persistCurrentNoteContent`). `quote` = o trecho do texto a que a nota se refere.
pub fn note_editor(ui: &mut egui::Ui, ed: &mut NoteEdit, quote: Option<&str>, dark: bool) -> NoteEditorAction {
    let mut act = NoteEditorAction::None;
    let now = ui.input(|i| i.time);
    let title_id = egui::Id::new("note-editor-title");
    let content_id = egui::Id::new("note-editor-content");
    egui::Frame::new()
        .fill(theme::note_bg(0, dark))
        .stroke(egui::Stroke::new(1.0, theme::accent(dark).gamma_multiply(0.6)))
        .corner_radius(4)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(if ed.id.is_some() { "Editar nota" } else { "Nova nota" }).font(FontId::new(15.0, theme::bold())));
            if let Some(q) = quote.filter(|q| !q.is_empty()) {
                ui.label(RichText::new(q).small().italics().color(theme::muted(dark)));
            }
            ui.add_space(4.0);
            let t = ui.add(egui::TextEdit::singleline(&mut ed.title).id(title_id).hint_text("Título").desired_width(f32::INFINITY));
            if t.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                ui.memory_mut(|m| m.request_focus(content_id));
            }
            let c = ui.add(egui::TextEdit::multiline(&mut ed.content).id(content_id).hint_text("Escreva sua nota…").desired_rows(10).desired_width(f32::INFINITY));
            if !ed.focused {
                ed.focused = true;
                ui.memory_mut(|m| m.request_focus(if ed.title.is_empty() { title_id } else { content_id }));
            }
            if t.changed() || c.changed() {
                ed.dirty_at = Some(now);
            }
            if c.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command) {
                act = NoteEditorAction::Close;
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let done = egui::Button::new(RichText::new("Pronto").color(Color32::WHITE)).fill(theme::accent(dark));
                if ui.add(done).on_hover_text("Grava e fecha (Esc ou Ctrl+Enter)").clicked() {
                    act = NoteEditorAction::Close;
                }
                let state = if ed.dirty_at.is_some() { "Gravando…" } else if ed.id.is_some() { "Gravada" } else { "" };
                ui.label(RichText::new(state).small().color(theme::muted(dark)));
            });
        });
    if matches!(act, NoteEditorAction::None) {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            act = NoteEditorAction::Close;
        } else if let Some(t) = ed.dirty_at {
            if now - t >= NOTE_SAVE_DELAY_S {
                act = NoteEditorAction::Save;
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(NOTE_SAVE_DELAY_S - (now - t) + 0.02));
            }
        }
    }
    ui.add_space(10.0);
    act
}

/// Título de uma nota/citação: o primeiro trecho em negrito (ex.: "João 3:16"), sem o "^".
fn note_title(blocks: &[Block]) -> String {
    for b in blocks {
        for s in &b.spans {
            let t = s.text.trim().trim_start_matches('^').trim();
            if s.bold && !t.is_empty() {
                return t.trim_matches('*').trim().to_string();
            }
        }
    }
    "Nota".into()
}

/// Tira o "^ Título" do começo (é o link de volta da nota).
fn strip_backlink(mut blocks: Vec<Block>) -> Vec<Block> {
    if let Some(b) = blocks.first_mut() {
        let mut cut = 0;
        for (i, s) in b.spans.iter().enumerate() {
            let t = s.text.trim();
            if t.is_empty() || t == "^" || (s.bold && i <= 2) {
                cut = i + 1;
            } else {
                break;
            }
        }
        if cut < b.spans.len() {
            b.spans.drain(..cut);
        }
    }
    blocks
}

/// Carrega (uma vez) uma foto como textura, reduzida a no máximo 1400 px.
pub(crate) fn load_texture(cache: &mut HashMap<std::path::PathBuf, Option<egui::TextureHandle>>, ctx: &egui::Context, path: &std::path::Path) -> Option<egui::TextureHandle> {
    if let Some(t) = cache.get(path) {
        return t.clone();
    }
    let t = image::open(path).ok().map(|img| {
        let img = if img.width() > 1400 { img.resize(1400, 1400 * img.height() / img.width().max(1), image::imageops::FilterType::Triangle) } else { img };
        let rgba = img.to_rgba8();
        let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
        ctx.load_texture(path.to_string_lossy(), ci, egui::TextureOptions::LINEAR)
    });
    cache.insert(path.to_path_buf(), t.clone());
    t
}

/// Foto do .jwpub no meio do texto, com a legenda embaixo. Devolve true quando clicada (ampliar).
fn draw_figure(ui: &mut egui::Ui, cache: &mut HashMap<std::path::PathBuf, Option<egui::TextureHandle>>, im: &crate::jwpub::JwImage, dark: bool) -> bool {
    let mut clicked = false;
    ui.add_space(6.0);
    if let Some(t) = load_texture(cache, ui.ctx(), &im.path) {
        let s = t.size_vec2();
        let w = ui.available_width().min(s.x.max(320.0));
        let r = ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(w, w * s.y / s.x.max(1.0))).corner_radius(4).sense(Sense::click()));
        clicked = !im.suppress_zoom && r.on_hover_text("Clique para ampliar").clicked();
    }
    if !im.caption.is_empty() {
        ui.label(RichText::new(&im.caption).size(12.5).color(theme::muted(dark)));
    }
    ui.add_space(12.0);
    clicked
}

pub fn short(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// Cor padrão da marcação: começa em amarelo (`defaultColor = UserMarkColor.Yellow` no `PrimaryPane.bundle.js`)
/// e passa a ser a última cor usada (`CREATE_USER_MARK_FROM_SELECTED_TEXT`/`SET_USER_MARK_COLOR` mudam
/// `defaultColor`). Enter marca com ela.
static DEFAULT_MARK_COLOR: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);

/// Fundo do texto selecionado com o mouse: cinza translúcido, diferente das 6 cores de marcação.
const SELECTION_COLOR: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 46);

/// O que aconteceu num bloco desenhado.
pub struct BlockResp {
    /// (unidade, link) clicados
    pub clicked: Option<(u32, u32)>,
    pub rect: Option<egui::Rect>,
    /// letra (posição no texto do bloco) sob o ponteiro, para selecionar arrastando
    pub hover_char: Option<usize>,
}

/// As três partes da apostila Nossa Vida e Ministério Cristão, como o leitor do original (`PrimaryPane.bundle.js`,
/// classes `treasures--rev2021`, `ministry--rev2021`, `christianLiving--rev2021` com `mwbHeadingIcon`):
/// (cor do quadrado do ícone, cor do título, ícone). Português, inglês e espanhol.
fn mwb_section(text: &str) -> Option<(Color32, Color32, u8)> {
    let t = text.trim().to_lowercase().replace('’', "'");
    match t.as_str() {
        // Tesouros: quadrado e título #626262, ícone joia ( `dc-icon--gem`)
        "tesouros da palavra de deus" | "treasures from god's word" | "tesoros de la biblia" => Some((Color32::from_rgb(0x62, 0x62, 0x62), Color32::from_rgb(0x62, 0x62, 0x62), 0)),
        // Ministério: quadrado #c48430, título #9d5d07 (amber-700), ícone trigo ( `dc-icon--wheat`)
        "faça seu melhor no ministério" | "apply yourself to the field ministry" | "seamos mejores maestros" => Some((Color32::from_rgb(0xc4, 0x84, 0x30), Color32::from_rgb(0x9d, 0x5d, 0x07), 1)),
        // Vida cristã: quadrado e título #942926 (maroon-600), ícone ovelha ( `dc-icon--sheep`)
        "nossa vida cristã" | "living as christians" | "nuestra vida cristiana" => Some((Color32::from_rgb(0x94, 0x29, 0x26), Color32::from_rgb(0x94, 0x29, 0x26), 2)),
        _ => None,
    }
}

/// Título de parte da apostila: quadrado de 56 px na cor da parte com o ícone branco (40 px), 16 px de espaço e o
/// título na cor da parte, em negrito (`.mwbHeadingIcon::before{height:56px;width:56px;font-size:40px;margin-right:16px}`).
fn draw_section_band(ui: &mut egui::Ui, title: &str, size: f32, box_col: Color32, text_col: Color32, icon: u8) -> BlockResp {
    ui.add_space(16.0);
    let w = ui.available_width();
    let h = 56.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), Sense::hover());
    let p = ui.painter();
    let sq = egui::Rect::from_min_size(rect.min, egui::vec2(56.0, 56.0));
    p.rect_filled(sq, 0.0, box_col);
    let c = sq.center();
    let k = 1.8; // ícone de ~40 px
    let v = |x: f32, y: f32| c + egui::vec2(x * k, y * k);
    let white = Color32::WHITE;
    let st = egui::Stroke::new(2.0, white);
    match icon {
        0 => {
            p.add(egui::Shape::closed_line(vec![v(-10.0, -3.0), v(-5.0, -9.0), v(5.0, -9.0), v(10.0, -3.0), v(0.0, 10.0)], st));
            p.line_segment([v(-10.0, -3.0), v(10.0, -3.0)], st);
            p.line(vec![v(-5.0, -9.0), v(-3.0, -3.0), v(0.0, 10.0), v(3.0, -3.0), v(5.0, -9.0)], st);
        }
        1 => {
            p.line_segment([v(0.0, 10.0), v(0.0, -10.0)], st);
            for i in 0..4 {
                let y = -7.0 + i as f32 * 4.5;
                p.line_segment([v(0.0, y + 3.0), v(-5.0, y)], st);
                p.line_segment([v(0.0, y + 3.0), v(5.0, y)], st);
            }
        }
        _ => {
            for (dx, dy) in [(-5.0, -2.0), (0.0, -4.0), (5.0, -2.0), (-3.0, 2.0), (3.0, 2.0)] {
                p.circle_stroke(v(dx, dy), 4.0 * k, st);
            }
            p.circle_filled(v(10.0, -4.0), 3.0 * k, white);
            p.line_segment([v(-4.0, 6.0), v(-4.0, 10.0)], st);
            p.line_segment([v(4.0, 6.0), v(4.0, 10.0)], st);
        }
    }
    let job = egui::text::LayoutJob::simple(title.trim().to_string(), FontId::new(size * 1.25, theme::bold()), text_col, w - 72.0);
    let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
    p.galley(egui::pos2(sq.max.x + 16.0, rect.center().y - g.size().y / 2.0), g, text_col);
    ui.add_space(10.0);
    BlockResp { clicked: None, rect: Some(rect), hover_char: None }
}

/// Quantas letras o texto de um bloco tem (sem os ícones de nota).
pub fn block_len(blk: &Block) -> usize {
    blk.spans.iter().map(|s| s.text.chars().count()).sum()
}

/// Desenha um bloco de texto. `hl` pinta trechos (início, fim, cor) contados em letras do texto do bloco:
/// marcações e a seleção (os últimos da lista ficam por cima).
#[allow(clippy::too_many_arguments)]
pub fn draw_block(
    ui: &mut egui::Ui,
    blk: &Block,
    size: f32,
    dark: bool,
    hl: &[(usize, usize, Color32)],
    selected: Option<u32>,
    noted: &HashSet<u32>,
    find: &str,
    verses: bool,
) -> BlockResp {
    let (scale, family_bold, top, bottom) = match blk.kind {
        Kind::Heading(1) => (1.55, true, 14.0, 8.0),
        Kind::Heading(2) => (1.25, true, 12.0, 6.0),
        Kind::Heading(_) => (1.1, true, 10.0, 4.0),
        Kind::Para => (1.0, false, 0.0, size * 0.7),
        Kind::Small => (0.82, false, 0.0, size * 0.5),
        Kind::Figure(_) => return BlockResp { clicked: None, rect: None, hover_char: None },
    };
    if let Some((box_col, text_col, icon)) = mwb_section(&blk.text()) {
        return draw_section_band(ui, &blk.text(), size, box_col, text_col, icon);
    }
    ui.add_space(top);
    let base = size * scale;
    let text_col = if blk.kind == Kind::Small { theme::muted(dark) } else { theme::text(dark) };
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    // (início no galley, fim no galley, unidade, link, início no texto)
    let mut ranges: Vec<(usize, usize, u32, u32, Option<usize>)> = Vec::new();
    let mut chars = 0usize;
    let mut tpos = 0usize;
    let find_l = find.trim().to_lowercase();
    for sp in &blk.spans {
        let bold = sp.bold || family_bold;
        let fam: FontFamily = match (bold, sp.italic) {
            (true, true) => theme::bold_italic(),
            (true, false) => theme::bold(),
            (false, true) => theme::italic(),
            _ => FontFamily::Proportional,
        };
        // número de versículo: mesmo tamanho do texto, em negrito (`.jwac .verseNum{font-size:1em;font-weight:700}`)
        let verse_num = sp.sup && verses;
        let fam = if verse_num { theme::bold() } else { fam };
        let fsize = if sp.sup && !verse_num { base * 0.62 } else { base };
        let is_link = sp.link != 0;
        // números de versículo e links: #4a6da7 (`.jwac a` no leitor do original)
        let color = if (sp.sup && verses) || is_link { theme::link(dark) } else { text_col };
        let fmt = TextFormat {
            font_id: FontId::new(fsize, fam),
            color,
            background: Color32::TRANSPARENT,
            line_height: Some(base * 1.5),
            valign: if sp.sup && !verse_num { Align::TOP } else { Align::BOTTOM },
            underline: if !is_link && selected == Some(sp.unit) && sp.unit != 0 { egui::Stroke::new(1.5, theme::accent(dark)) } else { egui::Stroke::NONE },
            ..Default::default()
        };
        // fundo de cada letra: marcações/seleção (hl) e, por cima, o que se procura
        let cs: Vec<(usize, char)> = sp.text.char_indices().collect();
        let n = cs.len();
        let mut bgs: Vec<Color32> = vec![Color32::TRANSPARENT; n];
        for &(a, b, c) in hl {
            let (a, b) = (a.max(tpos), b.min(tpos + n));
            for k in a..b.max(a) {
                bgs[k - tpos] = c;
            }
        }
        if !find_l.is_empty() {
            let lower: Vec<char> = sp.text.to_lowercase().chars().collect();
            let pat: Vec<char> = find_l.chars().collect();
            if lower.len() == n && pat.len() <= n {
                let mut k = 0;
                while k + pat.len() <= n {
                    if lower[k..k + pat.len()] == pat[..] {
                        for x in k..k + pat.len() {
                            bgs[x] = theme::search_color();
                        }
                        k += pat.len();
                    } else {
                        k += 1;
                    }
                }
            }
        }
        if bgs.iter().all(|c| *c == Color32::TRANSPARENT) {
            job.append(&sp.text, 0.0, fmt);
        } else {
            let mut k = 0;
            while k < n {
                let mut e = k + 1;
                while e < n && bgs[e] == bgs[k] {
                    e += 1;
                }
                let (bs, be) = (cs[k].0, if e < n { cs[e].0 } else { sp.text.len() });
                let mut f = fmt.clone();
                f.background = bgs[k];
                job.append(&sp.text[bs..be], 0.0, f);
                k = e;
            }
        }
        ranges.push((chars, chars + n, sp.unit, sp.link, Some(tpos)));
        chars += n;
        tpos += n;
        if sp.unit != 0 && noted.contains(&sp.unit) && blk.spans.iter().rev().find(|x| x.unit == sp.unit).map(|x| std::ptr::eq(x, sp)).unwrap_or(false) {
            let f = TextFormat {
                font_id: FontId::new(base * 0.8, FontFamily::Proportional),
                color: theme::accent(dark),
                line_height: Some(base * 1.5),
                ..Default::default()
            };
            job.append(" 📝", 0.0, f);
            ranges.push((chars, chars + 2, sp.unit, 0, None));
            chars += 2;
        }
    }
    let galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
    ui.painter().galley(rect.min, galley.clone(), text_col);
    let mut clicked = None;
    let mut hover_char = None;
    if let Some(p) = ui.ctx().pointer_hover_pos().filter(|p| rect.expand2(egui::vec2(0.0, 4.0)).contains(*p) && ui.is_rect_visible(rect)) {
        let gi = galley.cursor_from_pos(p - rect.min).index.0;
        // posição no texto (no fim de um trecho conta como o fim dele)
        hover_char = ranges.iter().find(|r| gi >= r.0 && gi <= r.1 && r.4.is_some()).map(|r| r.4.unwrap_or(0) + (gi - r.0).min(r.1 - r.0));
        let over = ranges.iter().find(|r| gi >= r.0 && gi < r.1);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(if over.map(|r| r.3 != 0).unwrap_or(false) { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Text });
        }
    }
    if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let c = galley.cursor_from_pos(p - rect.min);
            let idx = c.index.0;
            let hit = ranges.iter().find(|r| idx >= r.0 && idx < r.1).or_else(|| ranges.last());
            if let Some(&(_, _, unit, link, _)) = hit {
                if unit != 0 || link != 0 {
                    clicked = Some((unit, link));
                }
            }
        }
    }
    ui.add_space(bottom);
    BlockResp { clicked, rect: Some(rect), hover_char }
}

/// Pontuação (categoria Unicode P, como `\p{P}` no leitor do original).
fn is_punct(c: char) -> bool {
    matches!(c, '!' | '"' | '#' | '%' | '&' | '\'' | '(' | ')' | '*' | ',' | '-' | '.' | '/' | ':' | ';' | '?' | '@' | '[' | '\\' | ']' | '_' | '{' | '}')
        || matches!(c, '\u{a1}' | '\u{a7}' | '\u{ab}' | '\u{b6}' | '\u{b7}' | '\u{bb}' | '\u{bf}' | '\u{37e}' | '\u{387}')
        || ('\u{2010}'..='\u{2027}').contains(&c)
        || ('\u{2030}'..='\u{2043}').contains(&c)
        || ('\u{2045}'..='\u{2051}').contains(&c)
        || ('\u{2053}'..='\u{205e}').contains(&c)
        || ('\u{3001}'..='\u{3003}').contains(&c)
        || ('\u{3008}'..='\u{3011}').contains(&c)
        || ('\u{3014}'..='\u{301f}').contains(&c)
        || ('\u{ff01}'..='\u{ff0f}').contains(&c) && !matches!(c, '\u{ff04}' | '\u{ff0b}')
        || matches!(c, '\u{ff1a}' | '\u{ff1b}' | '\u{ff1f}' | '\u{ff20}' | '\u{ff3b}' | '\u{ff3c}' | '\u{ff3d}' | '\u{ff3f}' | '\u{ff5b}' | '\u{ff5d}')
        || ('\u{ff5f}'..='\u{ff65}').contains(&c)
}

/// Sinais que dividem uma palavra no meio (regex `h` do `MepsBlaster.blast`): travessões e aspas
/// ‒-‘, ‚-⁞, pontuação CJK e de largura total, e ! ( ) ; ? [ ] { } :
fn is_inner_split(c: char) -> bool {
    ('\u{2012}'..='\u{2018}').contains(&c)
        || ('\u{201a}'..='\u{205e}').contains(&c)
        || ('\u{3000}'..='\u{3020}').contains(&c)
        || ('\u{ff01}'..='\u{ff0f}').contains(&c)
        || ('\u{ff1a}'..='\u{ff20}').contains(&c)
        || ('\u{ff3b}'..='\u{ff40}').contains(&c)
        || ('\u{ff5b}'..='\u{ff65}').contains(&c)
        || ('\u{ffe0}'..='\u{ffee}').contains(&c)
        || matches!(c, '!' | '(' | ')' | ';' | '?' | '[' | ']' | '{' | '}' | ':')
}

/// Espaço que separa pedaços (`[\p{Z}​]` no original).
fn is_space_z(c: char) -> bool {
    c == '\u{200b}' || c == ' ' || c == '\u{a0}' || c == '\u{1680}' || ('\u{2000}'..='\u{200a}').contains(&c) || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}')
}

/// Tokens de um pedaço sem espaços, como o `MepsBlaster.blast` do leitor do original (`PrimaryPane.bundle.js`):
/// cada sinal de pontuação do começo e do fim é um token; o meio é dividido nos sinais de `is_inner_split`,
/// que também viram tokens. Devolve (início, fim) dentro do pedaço.
pub fn chunk_tokens(c: &[char]) -> Vec<(usize, usize)> {
    let n = c.len();
    let mut lead = 0;
    while lead < n && is_punct(c[lead]) {
        lead += 1;
    }
    let mut trail = n;
    while trail > lead && is_punct(c[trail - 1]) {
        trail -= 1;
    }
    let mut out: Vec<(usize, usize)> = (0..lead).map(|i| (i, i + 1)).collect();
    let mut start = lead;
    for i in lead..trail {
        if is_inner_split(c[i]) {
            if i > start {
                out.push((start, i));
            }
            out.push((i, i + 1));
            start = i + 1;
        }
    }
    if trail > start {
        out.push((start, trail));
    }
    out.extend((trail.max(lead)..n).map(|i| (i, i + 1)));
    out
}

/// Tokens de cada unidade (versículo/parágrafo) no documento todo: (bloco, primeira letra, letra depois da
/// última), na ordem. A posição de um token nessa lista é o que fica em BlockRange.StartToken/EndToken.
/// Regra do original (`MepsBlaster.blast`): o texto é dividido nos espaços e a pontuação vira tokens próprios
/// (`chunk_tokens`). Sobrescritos e marcas de nota não contam.
pub fn unit_tokens(doc: &Document) -> HashMap<u32, Vec<(usize, usize, usize)>> {
    let mut out: HashMap<u32, Vec<(usize, usize, usize)>> = HashMap::new();
    for (bi, blk) in doc.blocks.iter().enumerate() {
        if matches!(blk.kind, Kind::Figure(_)) {
            continue;
        }
        // (posição no bloco, letra, unidade) só do texto que conta
        let mut chunk: Vec<(usize, char)> = Vec::new();
        let mut chunk_unit = 0u32;
        let mut flush = |chunk: &mut Vec<(usize, char)>, unit: u32, out: &mut HashMap<u32, Vec<(usize, usize, usize)>>| {
            if chunk.is_empty() {
                return;
            }
            let cs: Vec<char> = chunk.iter().map(|x| x.1).collect();
            let list = out.entry(unit).or_default();
            for (a, b) in chunk_tokens(&cs) {
                list.push((bi, chunk[a].0, chunk[b - 1].0 + 1));
            }
            chunk.clear();
        };
        let mut t = 0usize;
        for sp in &blk.spans {
            // fora da contagem, como no original (`skippedTagNamesRegex = /^(sup|rt)$/`,
            // `skippedClassesRegex` = fn|en|cl|vl|m|…): sobrescritos (número do versículo) e as marcas de nota (*, +)
            let note_marker = sp.link != 0 && !sp.text.trim().is_empty() && sp.text.trim().chars().all(|c| c == '*' || c == '+');
            let skip = sp.unit == 0 || sp.sup || note_marker;
            for ch in sp.text.chars() {
                if skip || is_space_z(ch) || ch.is_whitespace() || sp.unit != chunk_unit {
                    flush(&mut chunk, chunk_unit, &mut out);
                    chunk_unit = sp.unit;
                }
                if !skip && !is_space_z(ch) && !ch.is_whitespace() {
                    chunk.push((t, ch));
                }
                t += 1;
            }
        }
        flush(&mut chunk, chunk_unit, &mut out);
    }
    out
}

#[cfg(test)]
mod token_tests {
    use super::chunk_tokens;

    fn toks(s: &str) -> Vec<String> {
        let c: Vec<char> = s.chars().collect();
        chunk_tokens(&c).into_iter().map(|(a, b)| c[a..b].iter().collect()).collect()
    }

    #[test]
    fn como_o_original() {
        assert_eq!(toks("“Porque"), vec!["“", "Porque"]);
        assert_eq!(toks("mundo,"), vec!["mundo", ","]);
        assert_eq!(toks("eterna.”"), vec!["eterna", ".", "”"]);
        assert_eq!(toks("disse:"), vec!["disse", ":"]);
        assert_eq!(toks("Deus—e"), vec!["Deus", "—", "e"]);
        assert_eq!(toks("d’água"), vec!["d’água"]);
        assert_eq!(toks("palavra-chave"), vec!["palavra-chave"]);
        assert_eq!(toks("—"), vec!["—"]);
    }
}

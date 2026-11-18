//! Reprodutor de áudio e vídeo dentro do app.
//!
//! Usa a biblioteca do VLC já instalada no sistema (libvlc.so.5), carregada só na hora de tocar.
//! O som sai pelo sistema; os quadros do vídeo chegam por callbacks e viram uma textura do egui.
//! Sem libvlc, quem chama cai no reprodutor externo (net::open_external).

use eframe::egui;
use libloading::Library;
use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

type Ptr = *mut c_void;
type LockCb = unsafe extern "C" fn(Ptr, *mut Ptr) -> Ptr;
type UnlockCb = unsafe extern "C" fn(Ptr, Ptr, *const Ptr);
type DisplayCb = unsafe extern "C" fn(Ptr, Ptr);
type SetupCb = unsafe extern "C" fn(*mut Ptr, *mut c_char, *mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint) -> c_uint;
type CleanupCb = unsafe extern "C" fn(Ptr);

/// Largura máxima dos quadros pedidos ao VLC (ele reduz vídeos maiores).
const MAX_VIDEO_W: u32 = 1280;

struct Vlc {
    _lib: Library,
    new: unsafe extern "C" fn(c_int, *const *const c_char) -> Ptr,
    media_new_location: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    media_new_path: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    media_release: unsafe extern "C" fn(Ptr),
    mp_new_from_media: unsafe extern "C" fn(Ptr) -> Ptr,
    mp_release: unsafe extern "C" fn(Ptr),
    mp_play: unsafe extern "C" fn(Ptr) -> c_int,
    mp_set_pause: unsafe extern "C" fn(Ptr, c_int),
    mp_stop: unsafe extern "C" fn(Ptr),
    mp_get_time: unsafe extern "C" fn(Ptr) -> i64,
    mp_get_length: unsafe extern "C" fn(Ptr) -> i64,
    mp_set_time: unsafe extern "C" fn(Ptr, i64),
    mp_get_state: unsafe extern "C" fn(Ptr) -> c_int,
    audio_set_volume: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    mp_set_rate: unsafe extern "C" fn(Ptr, f32) -> c_int,
    video_set_callbacks: unsafe extern "C" fn(Ptr, Option<LockCb>, Option<UnlockCb>, Option<DisplayCb>, Ptr),
    video_set_format_callbacks: unsafe extern "C" fn(Ptr, Option<SetupCb>, Option<CleanupCb>),
}

impl Vlc {
    fn load() -> Result<Self, String> {
        unsafe {
            let lib = ["libvlc.so.5", "libvlc.so"]
                .iter()
                .find_map(|n| Library::new(n).ok())
                .ok_or("O VLC não está instalado (biblioteca libvlc).")?;
            macro_rules! sym {
                ($name:literal) => {
                    *lib.get(concat!($name, "\0").as_bytes()).map_err(|e| format!("{}: {e}", $name))?
                };
            }
            Ok(Vlc {
                new: sym!("libvlc_new"),
                media_new_location: sym!("libvlc_media_new_location"),
                media_new_path: sym!("libvlc_media_new_path"),
                media_release: sym!("libvlc_media_release"),
                mp_new_from_media: sym!("libvlc_media_player_new_from_media"),
                mp_release: sym!("libvlc_media_player_release"),
                mp_play: sym!("libvlc_media_player_play"),
                mp_set_pause: sym!("libvlc_media_player_set_pause"),
                mp_stop: sym!("libvlc_media_player_stop"),
                mp_get_time: sym!("libvlc_media_player_get_time"),
                mp_get_length: sym!("libvlc_media_player_get_length"),
                mp_set_time: sym!("libvlc_media_player_set_time"),
                mp_get_state: sym!("libvlc_media_player_get_state"),
                audio_set_volume: sym!("libvlc_audio_set_volume"),
                mp_set_rate: sym!("libvlc_media_player_set_rate"),
                video_set_callbacks: sym!("libvlc_video_set_callbacks"),
                video_set_format_callbacks: sym!("libvlc_video_set_format_callbacks"),
                _lib: lib,
            })
        }
    }
}

/// Quadros que o VLC escreve (thread dele) e a interface lê.
struct VideoShared {
    back: Mutex<Vec<u8>>,
    front: Mutex<Vec<u8>>,
    width: AtomicU32,
    height: AtomicU32,
    fresh: AtomicBool,
    ctx: egui::Context,
}

unsafe extern "C" fn cb_setup(opaque: *mut Ptr, chroma: *mut c_char, w: *mut c_uint, h: *mut c_uint, pitches: *mut c_uint, lines: *mut c_uint) -> c_uint {
    unsafe {
        let shared = &*(*opaque as *const VideoShared);
        let (mut ww, mut hh) = (*w, *h);
        if ww > MAX_VIDEO_W && ww > 0 {
            hh = (hh as u64 * MAX_VIDEO_W as u64 / ww as u64) as u32;
            ww = MAX_VIDEO_W;
        }
        let ww = ww.max(2) & !1;
        let hh = hh.max(2) & !1;
        *w = ww;
        *h = hh;
        // RV32: 4 bytes por pixel, na memória B, G, R, X
        for (i, c) in b"RV32".iter().enumerate() {
            *chroma.add(i) = *c as c_char;
        }
        *pitches = ww * 4;
        *lines = hh;
        shared.width.store(ww, Ordering::SeqCst);
        shared.height.store(hh, Ordering::SeqCst);
        let n = (ww * hh * 4) as usize + 64;
        if let Ok(mut b) = shared.back.lock() {
            b.clear();
            b.resize(n, 0);
        }
        if let Ok(mut f) = shared.front.lock() {
            f.clear();
            f.resize(n, 0);
        }
        1
    }
}

unsafe extern "C" fn cb_cleanup(_opaque: Ptr) {}

unsafe extern "C" fn cb_lock(opaque: Ptr, planes: *mut Ptr) -> Ptr {
    unsafe {
        let shared = &*(opaque as *const VideoShared);
        // o VLC só escreve no buffer de trás, sempre na thread dele, entre lock e unlock
        if let Ok(mut b) = shared.back.lock() {
            *planes = b.as_mut_ptr() as Ptr;
        }
        std::ptr::null_mut()
    }
}

unsafe extern "C" fn cb_unlock(_opaque: Ptr, _picture: Ptr, _planes: *const Ptr) {}

unsafe extern "C" fn cb_display(opaque: Ptr, _picture: Ptr) {
    unsafe {
        let shared = &*(opaque as *const VideoShared);
        if let (Ok(b), Ok(mut f)) = (shared.back.lock(), shared.front.lock()) {
            let n = b.len().min(f.len());
            f[..n].copy_from_slice(&b[..n]);
        }
        shared.fresh.store(true, Ordering::SeqCst);
        shared.ctx.request_repaint();
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Opening,
    Playing,
    Paused,
    Stopped,
    Ended,
    Error,
}

pub struct Player {
    vlc: Option<Vlc>,
    instance: Ptr,
    mp: Ptr,
    shared: Option<Arc<VideoShared>>,
    texture: Option<egui::TextureHandle>,
    pub title: String,
    pub source: String,
    pub volume: i32,
    pub show_video: bool,
    pub error: Option<String>,
    seek_to: Option<f32>,
    /// marcações do vídeo aberto (versículos, partes) e se a lista lateral está aberta
    pub markers: Vec<Marker>,
    /// referências dentro de cada marcação (mesma ordem de `markers`; vazio = nenhuma)
    pub marker_refs: Vec<Vec<crate::signrefs::Ref>>,
    /// marcação com as referências abertas na lista lateral
    ref_open: Option<usize>,
    /// última marcação para a qual a lista lateral rolou (rola de novo quando a atual muda)
    scrolled_to: Option<usize>,
    /// referência escolhida na lista (o app abre o vídeo dela)
    pub picked_ref: Option<crate::signrefs::Ref>,
    /// há um vídeo anterior para voltar (mostra o botão Voltar) e se a pessoa clicou nele
    pub can_back: bool,
    pub back_clicked: bool,
    /// ir para este ponto assim que o vídeo souber a duração (ao abrir uma referência ou voltar)
    pub pending_seek: Option<f32>,
    /// pausar assim que o vídeo mostrar a imagem no ponto (ao voltar de uma referência)
    pub pause_when_ready: bool,
    /// quadros novos desde o último salto (para pausar já com a imagem certa)
    frames_since_seek: u32,
    show_markers: bool,
    /// pediram o reprodutor do sistema (menu de ajustes da barra)
    want_external: bool,
    /// volume antes de desligar o som (para religar no mesmo nível)
    volume_before_mute: i32,
    /// última vez (segundos do egui) que o mouse mexeu em cima do vídeo
    last_move: f64,
    /// velocidade atual (0,6 a 2,0) e se a mídia é vídeo (cada tipo guarda a sua)
    pub rate: f32,
    pub is_video: bool,
    /// a pessoa mudou a velocidade: (é vídeo?, nova velocidade), para o app guardar
    pub speed_changed: Option<(bool, f32)>,
    /// aviso rápido por cima do vídeo (texto, hora em que apareceu), ex.: "1.2×" ao mudar a velocidade pelo teclado
    notice: Option<(String, f64)>,
    /// teclas de teste de BIBLIOTECA_TESTE_TECLAS já usadas
    test_keys: usize,
}

// Os ponteiros do VLC só são usados pela linha da interface.
unsafe impl Send for Player {}

impl Default for Player {
    fn default() -> Self {
        Player {
            vlc: None,
            instance: std::ptr::null_mut(),
            mp: std::ptr::null_mut(),
            shared: None,
            texture: None,
            title: String::new(),
            source: String::new(),
            volume: 80,
            show_video: true,
            last_move: 0.0,
            volume_before_mute: 0,
            markers: Vec::new(),
            marker_refs: Vec::new(),
            ref_open: None,
            scrolled_to: None,
            picked_ref: None,
            can_back: false,
            back_clicked: false,
            pending_seek: None,
            pause_when_ready: false,
            frames_since_seek: 0,
            show_markers: true,
            want_external: false,
            error: None,
            seek_to: None,
            rate: 1.0,
            is_video: false,
            speed_changed: None,
            notice: None,
            test_keys: 0,
        }
    }
}

impl Player {
    pub fn active(&self) -> bool {
        !self.mp.is_null()
    }

    /// Toca um arquivo do computador ou um endereço da internet. Erro = sem VLC (use o externo).
    pub fn play(&mut self, ctx: &egui::Context, source: &str, title: &str, is_video: bool, rate: f32) -> Result<(), String> {
        self.stop();
        if self.vlc.is_none() {
            self.vlc = Some(Vlc::load()?);
        }
        let vlc = self.vlc.as_ref().unwrap();
        unsafe {
            if self.instance.is_null() {
                let args = [c"--quiet", c"--no-video-title-show", c"--no-stats"];
                let argv: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
                self.instance = (vlc.new)(argv.len() as c_int, argv.as_ptr());
                if self.instance.is_null() {
                    return Err("O VLC não iniciou.".into());
                }
            }
            let c = CString::new(source).map_err(|e| e.to_string())?;
            let media = if source.contains("://") { (vlc.media_new_location)(self.instance, c.as_ptr()) } else { (vlc.media_new_path)(self.instance, c.as_ptr()) };
            if media.is_null() {
                return Err("Não consegui abrir esta mídia.".into());
            }
            let mp = (vlc.mp_new_from_media)(media);
            (vlc.media_release)(media);
            if mp.is_null() {
                return Err("Não consegui criar o reprodutor.".into());
            }
            let shared = Arc::new(VideoShared {
                back: Mutex::new(Vec::new()),
                front: Mutex::new(Vec::new()),
                width: AtomicU32::new(0),
                height: AtomicU32::new(0),
                fresh: AtomicBool::new(false),
                ctx: ctx.clone(),
            });
            let opaque = Arc::as_ptr(&shared) as Ptr;
            (vlc.video_set_callbacks)(mp, Some(cb_lock), Some(cb_unlock), Some(cb_display), opaque);
            (vlc.video_set_format_callbacks)(mp, Some(cb_setup), Some(cb_cleanup));
            (vlc.audio_set_volume)(mp, self.volume);
            (vlc.mp_play)(mp);
            (vlc.mp_set_rate)(mp, rate);
            self.mp = mp;
            self.shared = Some(shared);
        }
        self.texture = None;
        self.title = title.to_string();
        self.source = source.to_string();
        self.error = None;
        self.show_video = true;
        self.last_move = 0.0;
        self.markers.clear();
        self.marker_refs.clear();
        self.ref_open = None;
        self.scrolled_to = None;
        self.pending_seek = None;
        self.pause_when_ready = false;
        self.frames_since_seek = 0;
        self.show_markers = true;
        self.is_video = is_video;
        self.rate = rate;
        Ok(())
    }

    pub fn stop(&mut self) {
        if let (Some(vlc), false) = (self.vlc.as_ref(), self.mp.is_null()) {
            unsafe {
                (vlc.mp_stop)(self.mp);
                (vlc.mp_release)(self.mp);
            }
        }
        self.mp = std::ptr::null_mut();
        // o VLC já parou: os callbacks não usam mais os buffers
        self.shared = None;
        self.texture = None;
    }

    pub fn state(&self) -> State {
        let Some(vlc) = self.vlc.as_ref().filter(|_| !self.mp.is_null()) else { return State::Stopped };
        match unsafe { (vlc.mp_get_state)(self.mp) } {
            0 | 1 | 2 => State::Opening,
            3 => State::Playing,
            4 => State::Paused,
            6 => State::Ended,
            7 => State::Error,
            _ => State::Stopped,
        }
    }

    pub fn toggle_pause(&mut self) {
        let Some(vlc) = self.vlc.as_ref().filter(|_| !self.mp.is_null()) else { return };
        unsafe {
            match self.state() {
                State::Playing => (vlc.mp_set_pause)(self.mp, 1),
                State::Ended | State::Stopped => {
                    (vlc.mp_stop)(self.mp);
                    (vlc.mp_play)(self.mp);
                }
                _ => (vlc.mp_set_pause)(self.mp, 0),
            }
        }
    }

    /// (posição, duração) em segundos.
    /// Aplica o `pending_seek` quando o vídeo já tem duração.
    fn apply_pending_seek(&mut self) {
        if let Some(t) = self.pending_seek {
            let (_, len) = self.times();
            if len > 0.0 {
                self.pending_seek = None;
                self.seek(t.min(len - 0.5).max(0.0));
                self.frames_since_seek = 0;
            }
        }
        // voltar de uma referência: fica pausado no ponto, já com a imagem
        if self.pause_when_ready && self.pending_seek.is_none() && self.frames_since_seek >= PAUSE_AFTER_FRAMES && self.state() == State::Playing {
            self.pause_when_ready = false;
            self.toggle_pause();
        }
    }

    pub fn times(&self) -> (f32, f32) {
        let Some(vlc) = self.vlc.as_ref().filter(|_| !self.mp.is_null()) else { return (0.0, 0.0) };
        unsafe { ((vlc.mp_get_time)(self.mp).max(0) as f32 / 1000.0, (vlc.mp_get_length)(self.mp).max(0) as f32 / 1000.0) }
    }

    pub fn seek(&mut self, secs: f32) {
        if let Some(vlc) = self.vlc.as_ref().filter(|_| !self.mp.is_null()) {
            unsafe { (vlc.mp_set_time)(self.mp, (secs * 1000.0) as i64) };
        }
    }

    pub fn set_volume(&mut self, v: i32) {
        self.volume = v.clamp(0, 100);
        if let Some(vlc) = self.vlc.as_ref().filter(|_| !self.mp.is_null()) {
            unsafe { (vlc.audio_set_volume)(self.mp, self.volume) };
        }
    }

    pub fn set_rate(&mut self, r: f32) {
        self.rate = r;
        if let Some(vlc) = self.vlc.as_ref().filter(|_| !self.mp.is_null()) {
            unsafe { (vlc.mp_set_rate)(self.mp, r) };
        }
    }

    pub fn has_video(&self) -> bool {
        self.shared.as_ref().map(|s| s.width.load(Ordering::SeqCst) > 0).unwrap_or(false)
    }

    /// Atualiza a textura com o quadro mais novo (chamar a cada quadro da interface).
    pub fn frame(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let shared = self.shared.clone()?;
        if shared.fresh.swap(false, Ordering::SeqCst) {
            self.frames_since_seek = self.frames_since_seek.saturating_add(1);
            let (w, h) = (shared.width.load(Ordering::SeqCst) as usize, shared.height.load(Ordering::SeqCst) as usize);
            if w > 0 && h > 0 {
                if let Ok(f) = shared.front.lock() {
                    if f.len() >= w * h * 4 {
                        let pixels: Vec<egui::Color32> = f[..w * h * 4].chunks_exact(4).map(|p| egui::Color32::from_rgb(p[2], p[1], p[0])).collect();
                        let img = egui::ColorImage::new([w, h], pixels);
                        match self.texture.as_mut() {
                            Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                            None => self.texture = Some(ctx.load_texture("video", img, egui::TextureOptions::LINEAR)),
                        }
                    }
                }
            }
        }
        self.texture.clone()
    }

    /// O vídeo está aparecendo na área principal do app?
    /// Vídeo aberto que ainda não mostrou o primeiro quadro (ou que vai pular para um ponto): para a foto de teste esperar.
    pub fn waiting_picture(&self) -> bool {
        self.active() && self.is_video && self.show_video && (self.texture.is_none() || self.pending_seek.is_some() || (self.show_markers && self.scrolled_to != marker_at(&self.markers, self.times().0)))
    }

    pub fn video_visible(&self) -> bool {
        self.active() && self.show_video && self.has_video() && self.texture.is_some()
    }

    /// O vídeo dentro da própria janela do app, como na versão Windows do original (reference/picture-1.png):
    /// a imagem ocupa toda a área ao lado da faixa de ícones (fundo preto); por cima, em cima o título,
    /// ⌄ minimizar e os ícones de compartilhar e mais opções; embaixo a linha do tempo roxa de ponta a ponta,
    /// "Em exibição · título" com o tempo à direita e os controles (pausar, −5 s, +15 s, do começo, som;
    /// à direita ajustes e tela cheia). Os controles somem 5 s depois do último movimento.
    pub fn video_view(&mut self, ui: &mut egui::Ui) {
        use egui::{Color32, Pos2, Rect, Sense, Stroke, pos2, vec2};
        let ctx = ui.ctx().clone();
        let _ = self.frame(&ctx);
        self.apply_pending_seek();
        let Some(t) = self.texture.clone() else { return };
        let state = self.state();
        if matches!(state, State::Playing | State::Opening) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        let mut minimize = false;
        let mut close = false;
        let mut external = false;
        let mut new_rate: Option<f32> = None;
        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(Color32::BLACK)).show(ui, |ui| {
            let area = ui.max_rect();
            let size = t.size_vec2();
            let scale = (area.width() / size.x.max(1.0)).min(area.height() / size.y.max(1.0)).max(0.05);
            let img = Rect::from_center_size(area.center(), size * scale);
            let bg = ui.interact(area, ui.id().with("video-area"), Sense::click());
            let p = ui.painter().clone();
            p.image(t.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            if let Some((txt, at)) = self.notice.clone() {
                let age = ctx.input(|i| i.time) - at;
                if age < NOTICE_S {
                    let g = p.layout_no_wrap(txt, egui::FontId::new(18.0, crate::theme::bold()), Color32::WHITE);
                    let r = Rect::from_center_size(pos2(area.center().x, area.min.y + 110.0), g.size() + vec2(28.0, 14.0));
                    p.rect_filled(r, 8.0, Color32::from_black_alpha(170));
                    p.galley(r.center() - g.size() / 2.0, g, Color32::WHITE);
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(NOTICE_S - age + 0.02));
                } else {
                    self.notice = None;
                }
            }

            // mostrar ou esconder os controles
            let now = ctx.input(|i| i.time);
            if self.last_move <= 0.0 {
                self.last_move = now;
            }
            let moved = ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_down());
            if moved && ctx.input(|i| i.pointer.hover_pos()).is_some_and(|h| area.contains(h)) {
                self.last_move = now;
            }
            let keep = std::env::var("BIBLIOTECA_TESTE_CONTROLES").is_ok();
            let recent = now - self.last_move < CONTROLS_TIMEOUT_S;
            let show = keep || recent || state != State::Playing;
            if recent {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(CONTROLS_TIMEOUT_S - (now - self.last_move) + 0.05));
            }
            if bg.clicked() {
                self.toggle_pause();
            }
            if bg.double_clicked() {
                let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
            }
            if !show {
                if bg.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::None);
                }
                return;
            }

            let white = Color32::WHITE;
            let line = Stroke::new(1.7, white);
            // sombras para o texto branco ler bem sobre o vídeo
            gradient(&p, Rect::from_min_max(area.min, pos2(area.max.x, area.min.y + 90.0)), Color32::from_black_alpha(150), Color32::TRANSPARENT);
            gradient(&p, Rect::from_min_max(pos2(area.min.x, area.max.y - 120.0), area.max), Color32::TRANSPARENT, Color32::from_black_alpha(190));

            // botão: área de clique + desenho
            let mut button = |ui: &mut egui::Ui, id: &str, c: Pos2, tip: &str| -> egui::Response {
                let r = ui.interact(Rect::from_center_size(c, vec2(34.0, 32.0)), ui.id().with(id), Sense::click());
                if r.hovered() {
                    p.circle_filled(c, 17.0, Color32::from_white_alpha(28));
                }
                r.on_hover_text(tip)
            };

            // em cima: título, minimizar, compartilhar e mais opções
            let top_y = area.min.y + 26.0;
            p.text(pos2(area.min.x + 12.0, top_y), egui::Align2::LEFT_CENTER, crate::reader::short(&self.title, 80), egui::FontId::new(15.0, crate::theme::bold()), white);
            let chev = pos2(area.min.x + 24.0, area.min.y + 64.0);
            if button(ui, "min", chev, "Minimizar (o som continua)").clicked() {
                minimize = true;
            }
            p.line(vec![chev + vec2(-8.0, -4.0), chev + vec2(0.0, 4.0), chev + vec2(8.0, -4.0)], line);
            // depois de abrir uma referência: voltar ao vídeo anterior no ponto em que parou
            if self.can_back {
                let g = p.layout_no_wrap("‹  Voltar".into(), egui::FontId::proportional(14.0), white);
                let br = Rect::from_min_size(pos2(chev.x + 24.0, chev.y - 15.0), vec2(g.size().x + 24.0, 30.0));
                let r = ui.interact(br, ui.id().with("video-back"), Sense::click());
                p.rect_filled(br, 15.0, Color32::from_white_alpha(if r.hovered() { 60 } else { 36 }));
                p.galley(br.center() - g.size() / 2.0, g, white);
                if r.on_hover_text("Voltar ao vídeo anterior, no ponto em que parou").clicked() {
                    self.back_clicked = true;
                }
            }
            let more = pos2(area.max.x - 24.0, top_y);
            let more_r = button(ui, "more", more, "Mais opções");
            for dx in [-7.0, 0.0, 7.0] {
                p.circle_filled(more + vec2(dx, 0.0), 1.8, white);
            }
            egui::Popup::menu(&more_r).show(|ui| {
                if ui.button("🔗 Copiar o link do vídeo").clicked() {
                    ui.ctx().copy_text(self.source.clone());
                }
                if ui.button("↗ Abrir no reprodutor do sistema").clicked() {
                    external = true;
                }
                if ui.button("✖ Fechar o vídeo").clicked() {
                    close = true;
                }
            });
            let share = pos2(area.max.x - 84.0, top_y);
            if button(ui, "share", share, "Copiar o link do vídeo").clicked() {
                ctx.copy_text(self.source.clone());
            }
            draw_share(&p, share, line);
            if !self.markers.is_empty() {
                // marcação atual ao lado do título (ex.: "Êxodo 2:1") e o botão da lista lateral
                let (pos, _) = self.times();
                if let Some(i) = marker_at(&self.markers, pos) {
                    let tw = ctx.fonts_mut(|f| f.layout_no_wrap(crate::reader::short(&self.title, 80), egui::FontId::new(15.0, crate::theme::bold()), white).size().x);
                    p.text(pos2(area.min.x + 30.0 + tw, top_y), egui::Align2::LEFT_CENTER, &self.markers[i].label, egui::FontId::new(15.0, crate::theme::bold()), Color32::from_white_alpha(150));
                }
                let lst = pos2(area.max.x - 144.0, top_y);
                if button(ui, "markers", lst, if self.show_markers { "Esconder as marcações" } else { "Mostrar as marcações" }).clicked() {
                    self.show_markers = !self.show_markers;
                }
                for k in 0..4 {
                    let y = -7.0 + k as f32 * 4.5;
                    p.line_segment([lst + vec2(-9.0, y), lst + vec2(if k == 3 { 2.0 } else { 9.0 }, y)], line);
                }
                if self.show_markers {
                    // lista lateral à direita, como no original: rótulo e duração; a atual com um traço branco
                    let panel = Rect::from_min_max(pos2(area.max.x - 300.0, area.min.y + 52.0), pos2(area.max.x, area.max.y - 104.0));
                    p.rect_filled(panel, 0.0, Color32::from_rgba_unmultiplied(40, 40, 44, 215));
                    let cur = marker_at(&self.markers, pos);
                    if self.ref_open.is_none() && std::env::var("BIBLIOTECA_TESTE_REFS").is_ok() {
                        self.ref_open = self.marker_refs.iter().position(|r| !r.is_empty());
                    }
                    let mut jump: Option<f32> = None;
                    let markers = self.markers.clone();
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(panel).layout(egui::Layout::top_down(egui::Align::LEFT)));
                    egui::ScrollArea::vertical().id_salt("marker-list").auto_shrink([false, false]).show(&mut child, |ui| {
                        let all_refs = self.marker_refs.clone();
                        let mut toggle: Option<usize> = None;
                        let mut picked: Option<crate::signrefs::Ref> = None;
                        for (i, m) in markers.iter().enumerate() {
                            let refs = all_refs.get(i).filter(|r| !r.is_empty());
                            let (r, resp) = ui.allocate_exact_size(vec2(panel.width(), 58.0), Sense::click());
                            // seta à direita: abre/fecha as referências desta marcação
                            let arrow = refs.map(|_| {
                                let ar = Rect::from_min_max(pos2(r.max.x - 44.0, r.min.y), r.max);
                                (ar, ui.interact(ar, ui.id().with(("marker-refs", i)), Sense::click()))
                            });
                            let pp = ui.painter();
                            if resp.hovered() || arrow.as_ref().is_some_and(|a| a.1.hovered()) {
                                pp.rect_filled(r, 0.0, Color32::from_white_alpha(18));
                            }
                            if cur == Some(i) {
                                pp.rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 0.0, white);
                            }
                            let lw = panel.width() - if refs.is_some() { 60.0 } else { 24.0 };
                            let g = pp.layout(m.label.clone(), egui::FontId::proportional(15.0), white, lw);
                            pp.galley(pos2(r.min.x + 14.0, r.min.y + 19.0 - g.rows[0].height() / 2.0), g, white);
                            pp.text(pos2(r.min.x + 14.0, r.min.y + 40.0), egui::Align2::LEFT_CENTER, mmss(m.duration), egui::FontId::proportional(13.0), Color32::from_white_alpha(200));
                            let open = self.ref_open == Some(i);
                            if let Some((ar, a)) = arrow {
                                let c = ar.center();
                                if a.hovered() {
                                    pp.circle_filled(c, 15.0, Color32::from_white_alpha(28));
                                }
                                let d = if open { -1.0 } else { 1.0 };
                                pp.add(egui::Shape::line(vec![c + vec2(-6.0, -3.0 * d), c + vec2(0.0, 3.0 * d), c + vec2(6.0, -3.0 * d)], Stroke::new(1.7, white)));
                                if a.on_hover_text(if open { "Esconder as referências" } else { "Mostrar as referências" }).clicked() {
                                    toggle = Some(i);
                                }
                            }
                            if cur == Some(i) && self.scrolled_to != cur && self.pending_seek.is_none() {
                                resp.scroll_to_me(Some(egui::Align::Center));
                                self.scrolled_to = cur;
                            }
                            if resp.on_hover_text("Ir para esta marcação").clicked() {
                                jump = Some(m.start);
                            }
                            if open {
                                for (k, rf) in refs.into_iter().flatten().enumerate() {
                                    let (rr, rresp) = ui.allocate_exact_size(vec2(panel.width(), 36.0), Sense::click());
                                    let pp = ui.painter();
                                    pp.rect_filled(rr, 0.0, Color32::from_white_alpha(if rresp.hovered() { 26 } else { 10 }));
                                    let icon = match rf.target { crate::signrefs::Target::Bible { .. } => "📖", crate::signrefs::Target::Image { .. } => "🖼", _ => "▶" };
                                    pp.text(pos2(rr.min.x + 26.0, rr.center().y), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(13.0), REF_COLOR);
                                    let g = pp.layout_no_wrap(crate::reader::short(&rf.label, 34), egui::FontId::proportional(14.0), REF_COLOR);
                                    pp.galley(pos2(rr.min.x + 46.0, rr.center().y - g.size().y / 2.0), g, REF_COLOR);
                                    let _ = k;
                                    if rresp.on_hover_text(format!("Abrir {} no ponto citado", rf.label)).clicked() {
                                        picked = Some(rf.clone());
                                    }
                                }
                            }
                        }
                        if let Some(i) = toggle {
                            self.ref_open = if self.ref_open == Some(i) { None } else { Some(i) };
                        }
                        if picked.is_some() {
                            self.picked_ref = picked;
                        }
                    });
                    if let Some(t) = jump {
                        self.seek(t);
                    }
                }
            }

            if let Some(r) = self.bottom_controls(ui, &p, area, false, true) {
                new_rate = Some(r);
            }
            let cy = area.max.y - 24.0;
            let c = pos2(area.max.x - 20.0, cy);
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            if button(ui, "full", c, if full { "Sair da tela cheia" } else { "Tela cheia" }).clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
            }
            draw_fullscreen(&p, c, line);
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Space)) && !ctx.egui_wants_keyboard_input() {
            self.toggle_pause();
        }
        if let Some(r) = self.keyboard(&ctx) {
            new_rate = Some(r);
        }
        if let Some(r) = new_rate {
            self.set_rate(r);
            // teclas de teste não gravam a velocidade da pessoa
            if std::env::var("BIBLIOTECA_TESTE_TECLAS").is_err() {
                self.speed_changed = Some((self.is_video, r));
            }
        }
        if minimize {
            self.show_video = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        if close || external {
            let src = self.source.clone();
            self.stop();
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            if external {
                crate::net::open_external_player(&src);
            }
        }
    }

    /// Parte de baixo dos controles, igual no vídeo (por cima da imagem) e na barra de áudio/vídeo minimizado:
    /// linha do tempo de ponta a ponta a 90 pt do fim de `area`, "Em exibição · título" e o tempo a 53 pt,
    /// e a fileira de botões a 24 pt (pausar, −5 s, +15 s, do começo, som; ajustes a 60 pt da direita).
    /// Os 20 pt da direita ficam para quem chama (tela cheia, fechar…). Devolve a velocidade escolhida.
    /// `scrubber` false = como o reprodutor minimizado do original (`MinimizedMediaPlayerView`:
    /// `DefaultTimeBar.i(true)` esconde a bolinha e `setEnabled(false)` não deixa arrastar a linha).
    fn bottom_controls(&mut self, ui: &mut egui::Ui, p: &egui::Painter, area: egui::Rect, with_external: bool, scrubber: bool) -> Option<f32> {
        use egui::{Color32, Rect, Sense, Stroke, pos2, vec2};
        let ctx = ui.ctx().clone();
        let state = self.state();
        let white = Color32::WHITE;
        let line = Stroke::new(1.7, white);
        let mut new_rate: Option<f32> = None;
        // linha do tempo de ponta a ponta (roxa até onde já tocou)
        let (pos, len) = self.times();
        let bar_y = area.max.y - 90.0;
        let bar = Rect::from_min_max(pos2(area.min.x, bar_y - 1.5), pos2(area.max.x, bar_y + 1.5));
        let seek_r = ui.interact(bar.expand2(vec2(0.0, 8.0)), ui.id().with("seek"), if scrubber { Sense::click_and_drag() } else { Sense::hover() });
        let mut shown = self.seek_to.unwrap_or(pos);
        if len > 0.0 && scrubber {
            if let Some(h) = seek_r.interact_pointer_pos() {
                shown = ((h.x - bar.min.x) / bar.width()).clamp(0.0, 1.0) * len;
                if seek_r.dragged() {
                    self.seek_to = Some(shown);
                }
            }
            if seek_r.drag_stopped() || seek_r.clicked() {
                self.seek(shown);
                self.seek_to = None;
            }
        }
        let frac = if len > 0.0 { (shown / len).clamp(0.0, 1.0) } else { 0.0 };
        let played_x = bar.min.x + bar.width() * frac;
        p.rect_filled(bar, 0.0, PROGRESS_REST);
        p.rect_filled(Rect::from_min_max(bar.min, pos2(played_x, bar.max.y)), 0.0, PROGRESS_PLAYED);
        if scrubber {
            p.circle_filled(pos2(played_x, bar_y), if seek_r.hovered() || seek_r.dragged() { 7.5 } else { 6.5 }, PROGRESS_PLAYED);
        }

        // "Em exibição · título" e o tempo
        let info_y = area.max.y - 53.0;
        // ícone de transmissão só quando vem da internet (MediaPlayerControls.ShowStreamingIndicator)
        let streaming = self.source.contains("://");
        if streaming {
            draw_live(&p, pos2(area.min.x + 21.0, info_y), white);
        }
        p.text(pos2(area.min.x + if streaming { 38.0 } else { 12.0 }, info_y), egui::Align2::LEFT_CENTER, format!("Em exibição · {}", crate::reader::short(&self.title, 70)), egui::FontId::proportional(13.5), white);
        let time = match state {
            State::Opening => "carregando…".to_string(),
            State::Error => "não foi possível tocar".to_string(),
            _ => format!("{}/{}", mmss(shown), mmss(len)),
        };
        p.text(pos2(area.max.x - 10.0, info_y), egui::Align2::RIGHT_CENTER, time, egui::FontId::proportional(13.5), white);

        // controles
        let cy = area.max.y - 24.0;
        let at = |dx: f32| pos2(area.min.x + dx, cy);
        let c = at(20.0);
        if ctrl_button(ui, p, "play", c, if state == State::Playing { "Pausar" } else { "Tocar" }).clicked() {
            self.toggle_pause();
        }
        if state == State::Playing {
            p.line_segment([c + vec2(-4.0, -9.0), c + vec2(-4.0, 9.0)], Stroke::new(2.0, white));
            p.line_segment([c + vec2(4.0, -9.0), c + vec2(4.0, 9.0)], Stroke::new(2.0, white));
        } else {
            p.add(egui::Shape::closed_line(vec![c + vec2(-6.0, -9.0), c + vec2(8.0, 0.0), c + vec2(-6.0, 9.0)], line));
        }
        let c = at(60.0);
        if ctrl_button(ui, p, "back", c, "Voltar 5 segundos").clicked() && len > 0.0 {
            self.seek((pos - SEEK_BACK_S).max(0.0));
        }
        draw_skip(&p, c, false, "5", line);
        let c = at(100.0);
        if ctrl_button(ui, p, "fwd", c, "Avançar 15 segundos").clicked() && len > 0.0 {
            self.seek((pos + SEEK_FORWARD_S).min(len));
        }
        draw_skip(&p, c, true, "15", line);
        let c = at(141.0);
        let has_markers = !self.markers.is_empty();
        if ctrl_button(ui, p, "start", c, if has_markers { "Marcação anterior (←)" } else { "Do começo" }).clicked() {
            let to = if has_markers { marker_target(&self.markers, pos, false).unwrap_or(0.0) } else { 0.0 };
            self.seek(to);
        }
        p.line_segment([c + vec2(-7.0, -8.0), c + vec2(-7.0, 8.0)], line);
        p.add(egui::Shape::closed_line(vec![c + vec2(7.0, -8.0), c + vec2(-4.0, 0.0), c + vec2(7.0, 8.0)], line));
        // com marcações (vídeos em língua de sinais): ▷| vai para a próxima marcação
        let mut vol_x = 181.0;
        if has_markers {
            let c = at(181.0);
            if ctrl_button(ui, p, "next-marker", c, "Próxima marcação (→)").clicked() {
                if let Some(to) = marker_target(&self.markers, pos, true) {
                    self.seek(to);
                }
            }
            p.line_segment([c + vec2(7.0, -8.0), c + vec2(7.0, 8.0)], line);
            p.add(egui::Shape::closed_line(vec![c + vec2(-7.0, -8.0), c + vec2(4.0, 0.0), c + vec2(-7.0, 8.0)], line));
            vol_x = 221.0;
        }
        let c = at(vol_x);
        // como na versão Windows (MediaPlayerControls.ToggleMuteCommand): clique liga/desliga o som;
        // a rodinha do mouse em cima ajusta o volume
        let vol_r = ctrl_button(ui, p, "vol", c, &format!("Som: {}% (clique para {}; rodinha ajusta)", self.volume, if self.volume == 0 { "ligar" } else { "desligar" }));
        draw_speaker(&p, c, self.volume == 0, line);
        if vol_r.clicked() {
            if self.volume == 0 {
                let v = if self.volume_before_mute > 0 { self.volume_before_mute } else { 80 };
                self.set_volume(v);
            } else {
                self.volume_before_mute = self.volume;
                self.set_volume(0);
            }
        }
        if vol_r.hovered() {
            let scroll = ctx.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                self.set_volume((self.volume + if scroll > 0.0 { 5 } else { -5 }).clamp(0, 100));
            }
        }
        let c = pos2(area.max.x - 60.0, cy);
        let gear_r = ctrl_button(ui, p, "gear", c, "Ajustes");
        p.text(c, egui::Align2::CENTER_CENTER, "⚙", egui::FontId::proportional(21.0), white);
        egui::Popup::menu(&gear_r).show(|ui| {
            ui.label(egui::RichText::new("Velocidade").strong());
            for s in crate::store::PLAYBACK_SPEEDS {
                if ui.selectable_label((s - self.rate).abs() < 0.001, format!("{s:.1}×")).clicked() {
                    new_rate = Some(s);
                }
            }
            if with_external {
                ui.separator();
                if ui.button("↗ Abrir no reprodutor do sistema").clicked() {
                    self.want_external = true;
                }
            }
        });
        new_rate
    }

    /// Barra do reprodutor embaixo da janela (áudio, ou vídeo minimizado), com o mesmo layout dos controles
    /// do vídeo: fundo escuro, linha do tempo roxa de ponta a ponta, "Em exibição · título" com o tempo e a
    /// fileira de botões. À direita: ✖ fechar (o reprodutor minimizado do original tem botão fechar,
    /// `MinimizedMediaPlayerView.closeButton`) e, para vídeo, ⤢ mostrar o vídeo de novo.
    /// Devolve true quando a pessoa pede o reprodutor externo.
    pub fn ui(&mut self, ui: &mut egui::Ui, _dark: bool) -> bool {
        use egui::{Stroke, pos2, vec2};
        if !self.active() {
            return false;
        }
        let ctx = ui.ctx().clone();
        let _ = self.frame(&ctx);
        self.apply_pending_seek();
        let state = self.state();
        if matches!(state, State::Playing | State::Opening) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        let mut close = false;
        let mut new_rate: Option<f32> = None;
        egui::Panel::bottom("player")
            .exact_size(BAR_HEIGHT)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(BAR_BG))
            .show(ui, |ui| {
                let area = ui.max_rect();
                let p = ui.painter().clone();
                new_rate = self.bottom_controls(ui, &p, area, true, false);
                let line = Stroke::new(1.7, egui::Color32::WHITE);
                let cy = area.max.y - 24.0;
                let c = pos2(area.max.x - 20.0, cy);
                if ctrl_button(ui, &p, "close", c, "Fechar").clicked() {
                    close = true;
                }
                p.line_segment([c + vec2(-7.0, -7.0), c + vec2(7.0, 7.0)], line);
                p.line_segment([c + vec2(-7.0, 7.0), c + vec2(7.0, -7.0)], line);
                if self.has_video() {
                    let c = pos2(area.max.x - 100.0, cy);
                    if ctrl_button(ui, &p, "show", c, "Mostrar o vídeo").clicked() {
                        self.show_video = true;
                    }
                    draw_fullscreen(&p, c, line);
                }
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Space)) && !ctx.egui_wants_keyboard_input() {
            self.toggle_pause();
        }
        if let Some(r) = self.keyboard(&ctx) {
            new_rate = Some(r);
        }
        if let Some(r) = new_rate {
            self.set_rate(r);
            // teclas de teste não gravam a velocidade da pessoa
            if std::env::var("BIBLIOTECA_TESTE_TECLAS").is_err() {
                self.speed_changed = Some((self.is_video, r));
            }
        }
        let external = std::mem::take(&mut self.want_external);
        if close || external {
            let src = self.source.clone();
            self.stop();
            if external {
                crate::net::open_external_player(&src);
            }
        }
        external
    }
}

/// Marcação de um vídeo (ex.: um versículo num vídeo em língua de sinais): rótulo, início e duração em segundos.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub label: String,
    pub start: f32,
    pub duration: f32,
}

impl Player {
    /// Atalhos de teclado do vídeo: ← / → marcação anterior / próxima (só com marcações),
    /// ↑ / ↓ velocidade seguinte / anterior da lista. Devolve a nova velocidade, se mudou.
    fn keyboard(&mut self, ctx: &egui::Context) -> Option<f32> {
        if !self.is_video || ctx.egui_wants_keyboard_input() {
            return None;
        }
        // teste: BIBLIOTECA_TESTE_TECLAS="cima,cima,direita" aperta uma tecla por quadro quando o vídeo já tem duração
        let mut fake: Option<String> = None;
        if let Ok(v) = std::env::var("BIBLIOTECA_TESTE_TECLAS") {
            if self.times().1 > 0.0 {
                fake = v.split(',').nth(self.test_keys).map(str::to_string);
                if fake.is_some() {
                    self.test_keys += 1;
                }
            }
        }
        let key = |k: egui::Key| {
            let name = match k { egui::Key::ArrowLeft => "esquerda", egui::Key::ArrowRight => "direita", egui::Key::ArrowUp => "cima", _ => "baixo" };
            fake.as_deref() == Some(name) || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k))
        };
        let now = ctx.input(|i| i.time);
        if !self.markers.is_empty() {
            let back = key(egui::Key::ArrowLeft);
            let fwd = key(egui::Key::ArrowRight);
            if back || fwd {
                let pos = self.times().0;
                let to = marker_target(&self.markers, pos, fwd).or(if back { Some(0.0) } else { None });
                if let Some(to) = to {
                    self.seek(to);
                    if let Some(i) = marker_at(&self.markers, to) {
                        self.notice = Some((self.markers[i].label.clone(), now));
                    }
                }
            }
        }
        let up = key(egui::Key::ArrowUp);
        let down = key(egui::Key::ArrowDown);
        if up || down {
            let r = speed_step(self.rate, up);
            self.notice = Some((format!("{r:.1}×"), now));
            if (r - self.rate).abs() > 0.001 {
                return Some(r);
            }
        }
        None
    }
}

/// Próxima (ou anterior) velocidade da lista do original; para nas pontas (0,6× e 2,0×).
pub fn speed_step(rate: f32, up: bool) -> f32 {
    let speeds = crate::store::PLAYBACK_SPEEDS;
    let i = speeds.iter().position(|s| (s - rate).abs() < 0.001);
    let i = match (i, up) {
        (Some(i), true) => (i + 1).min(speeds.len() - 1),
        (Some(i), false) => i.saturating_sub(1),
        (None, true) => speeds.iter().position(|s| *s > rate).unwrap_or(speeds.len() - 1),
        (None, false) => speeds.iter().rposition(|s| *s < rate).unwrap_or(0),
    };
    speeds[i]
}


/// Índice da marcação em que o vídeo está (a última que já começou).
pub fn marker_at(markers: &[Marker], pos: f32) -> Option<usize> {
    markers.iter().rposition(|m| m.start <= pos + 0.05)
}

/// Para onde vão os botões |◁ e ▷| com marcações, como o player do original (ExoPlayer embutido, descompilado):
/// `seekToPrevious` (`AbstractC2230e.i()`) vai ao item anterior se existe e a posição ≤ `getMaxSeekToPreviousPosition()`
/// (`K.P()` = 3000 ms fixo), senão volta ao começo do item atual; `seekToNext` vai ao próximo.
pub const MARKER_RESTART_S: f32 = 3.0;
/// Quadros mostrados depois do salto antes de pausar ao voltar de uma referência (estimado: a imagem já é a do ponto).
pub const PAUSE_AFTER_FRAMES: u32 = 2;
/// Cor das referências na lista lateral (a mesma dos links do leitor no tema escuro, #9fb9e3).
pub const REF_COLOR: egui::Color32 = egui::Color32::from_rgb(0x9f, 0xb9, 0xe3);
pub fn marker_target(markers: &[Marker], pos: f32, forward: bool) -> Option<f32> {
    let i = marker_at(markers, pos);
    if forward {
        let next = i.map(|i| i + 1).unwrap_or(0);
        markers.get(next).map(|m| m.start)
    } else {
        match i {
            Some(i) if pos - markers[i].start > MARKER_RESTART_S => Some(markers[i].start),
            Some(i) if i > 0 => Some(markers[i - 1].start),
            _ => Some(0.0),
        }
    }
}

/// O que a pessoa fez no visualizador de imagens.
#[derive(Default)]
pub struct ImageViewAction {
    pub close: bool,
    pub prev: bool,
    pub next: bool,
}

/// Estado do visualizador de imagens entre um quadro e outro.
#[derive(Default)]
pub struct ImageViewState {
    /// ampliação da pessoa, de 1 a IMAGE_MAX_ZOOM (0 = ainda não iniciado)
    pub zoom: f32,
    /// deslocamento do centro da imagem em relação ao centro da área
    pub offset: egui::Vec2,
    /// controles escondidos (clique na imagem alterna)
    pub hide_controls: bool,
    /// imagem a que o estado se refere (outra imagem recomeça do zero)
    pub for_index: Option<usize>,
}

/// Ampliação máxima: o visualizador do original (`ImageDisplay.bundle.js`, `setViewportAttributes`)
/// usa `minimum-scale=1.0, maximum-scale=10.0`.
pub const IMAGE_MAX_ZOOM: f32 = 10.0;

/// Visualizador de imagens com o mesmo layout do player de vídeo (reference/picture-1.png), na área ao lado
/// da faixa de ícones, fundo preto. Regras do visualizador do original (`ImageDisplay.bundle.js`):
/// - ajuste inicial por `Multimedia.SizeConstraint` (`_setImageSizeConstraint`): "both" = imagem inteira,
///   "height" = pela altura, qualquer outro = pela largura (imagens altas começam no topo e rolam);
/// - ampliação de 1× a 10× (rodinha do mouse, em volta do ponteiro), arrastar move a imagem ampliada;
/// - clique na imagem mostra/esconde os controles (`_onImageClicked` → `NATIVE_EVENT_PRIMARY_IMAGE_TAPPED`).
///
/// Controles: em cima o título e ⌄ fechar; embaixo a legenda, "Imagem i de n", ‹ › e tela cheia.
#[allow(clippy::too_many_arguments)]
pub fn image_view(ui: &mut egui::Ui, tex: Option<&egui::TextureHandle>, title: &str, caption: &str, constraint: &str, index: usize, count: usize, st: &mut ImageViewState) -> ImageViewAction {
    use egui::{Color32, Rect, Sense, Stroke, pos2, vec2};
    let ctx = ui.ctx().clone();
    let mut act = ImageViewAction::default();
    egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(Color32::BLACK)).show(ui, |ui| {
        let area = ui.max_rect();
        let bg = ui.interact(area, ui.id().with("image-area"), Sense::click_and_drag());
        let p = ui.painter().with_clip_rect(area);
        match tex {
            Some(t) => {
                let s = t.size_vec2();
                let (fw, fh) = (area.width() / s.x.max(1.0), area.height() / s.y.max(1.0));
                let base = match constraint {
                    "both" => fw.min(fh),
                    "height" => fh,
                    _ => fw,
                };
                if st.for_index != Some(index) || st.zoom <= 0.0 {
                    let d = s * base;
                    // começa centralizada; se for mais alta que a área, mostra o topo
                    *st = ImageViewState { zoom: 1.0, offset: vec2(0.0, ((d.y - area.height()) / 2.0).max(0.0)), hide_controls: st.hide_controls, for_index: Some(index) };
                }
                // rodinha: amplia em volta do ponteiro
                if bg.hovered() {
                    let scroll = ctx.input(|i| i.smooth_scroll_delta.y + i.zoom_delta().ln() * 400.0);
                    if scroll.abs() > 0.1 {
                        let old = st.zoom;
                        let z = (old * (scroll * 0.0025).exp()).clamp(1.0, IMAGE_MAX_ZOOM);
                        if let Some(h) = ctx.input(|i| i.pointer.hover_pos()) {
                            let pnt = h - (area.center() + st.offset);
                            st.offset = h - area.center() - pnt * (z / old);
                        }
                        st.zoom = z;
                    }
                }
                if bg.dragged() {
                    st.offset += bg.drag_delta();
                }
                let d = s * base * st.zoom;
                let lim = vec2(((d.x - area.width()) / 2.0).max(0.0), ((d.y - area.height()) / 2.0).max(0.0));
                st.offset = vec2(st.offset.x.clamp(-lim.x, lim.x), st.offset.y.clamp(-lim.y, lim.y));
                let r = Rect::from_center_size(area.center() + st.offset, d);
                p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                if bg.hovered() && (lim.x > 0.0 || lim.y > 0.0) {
                    ctx.set_cursor_icon(if bg.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
                }
            }
            None => {
                p.text(area.center(), egui::Align2::CENTER_CENTER, "Não foi possível abrir a imagem.", egui::FontId::proportional(15.0), Color32::GRAY);
            }
        }
        if bg.clicked() {
            st.hide_controls = !st.hide_controls;
        }
        if bg.double_clicked() {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
        if st.hide_controls && std::env::var("BIBLIOTECA_TESTE_CONTROLES").is_err() {
            return;
        }
        let white = Color32::WHITE;
        let line = Stroke::new(1.7, white);
        gradient(&p, Rect::from_min_max(area.min, pos2(area.max.x, area.min.y + 90.0)), Color32::from_black_alpha(150), Color32::TRANSPARENT);
        gradient(&p, Rect::from_min_max(pos2(area.min.x, area.max.y - 150.0), area.max), Color32::TRANSPARENT, Color32::from_black_alpha(200));
        // em cima: título e ⌄ fechar
        let top_y = area.min.y + 26.0;
        p.text(pos2(area.min.x + 12.0, top_y), egui::Align2::LEFT_CENTER, crate::reader::short(title, 90), egui::FontId::new(15.0, crate::theme::bold()), white);
        let chev = pos2(area.min.x + 24.0, area.min.y + 64.0);
        if ctrl_button(ui, &p, "img-close", chev, "Fechar (Esc)").clicked() {
            act.close = true;
        }
        p.line(vec![chev + vec2(-8.0, -4.0), chev + vec2(0.0, 4.0), chev + vec2(8.0, -4.0)], line);
        // embaixo: legenda (até 3 linhas), "Imagem i de n" e os botões
        let info_y = area.max.y - 53.0;
        if !caption.is_empty() {
            let job = egui::text::LayoutJob::simple(caption.to_string(), egui::FontId::proportional(14.0), white, area.width() - 24.0);
            let g = ctx.fonts_mut(|f| f.layout_job(job));
            let h = g.size().y.min(60.0);
            p.with_clip_rect(Rect::from_min_max(pos2(area.min.x, info_y - 14.0 - h), pos2(area.max.x, info_y - 12.0)))
                .galley(pos2(area.min.x + 12.0, info_y - 14.0 - h), g, white);
        }
        let zoom_txt = if st.zoom > 1.01 { format!("  ·  {:.0}%", st.zoom * 100.0) } else { String::new() };
        if count > 1 || !zoom_txt.is_empty() {
            let what = if count > 1 { format!("Imagem {} de {}", index + 1, count) } else { String::new() };
            p.text(pos2(area.min.x + 12.0, info_y), egui::Align2::LEFT_CENTER, format!("{what}{zoom_txt}").trim_start_matches("  ·  ").to_string(), egui::FontId::proportional(13.5), white);
        }
        let cy = area.max.y - 24.0;
        if count > 1 {
            let c = pos2(area.min.x + 20.0, cy);
            if ctrl_button(ui, &p, "img-prev", c, "Imagem anterior (←)").clicked() {
                act.prev = true;
            }
            p.line(vec![c + vec2(4.0, -8.0), c + vec2(-4.0, 0.0), c + vec2(4.0, 8.0)], line);
            let c = pos2(area.min.x + 60.0, cy);
            if ctrl_button(ui, &p, "img-next", c, "Próxima imagem (→)").clicked() {
                act.next = true;
            }
            p.line(vec![c + vec2(-4.0, -8.0), c + vec2(4.0, 0.0), c + vec2(-4.0, 8.0)], line);
        }
        let c = pos2(area.max.x - 20.0, cy);
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if ctrl_button(ui, &p, "img-full", c, if full { "Sair da tela cheia" } else { "Tela cheia" }).clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
        draw_fullscreen(&p, c, line);
        if st.zoom > 1.01 {
            let c = pos2(area.max.x - 60.0, cy);
            if ctrl_button(ui, &p, "img-fit", c, "Voltar ao tamanho inicial").clicked() {
                st.zoom = 0.0;
            }
            p.rect_stroke(Rect::from_center_size(c, vec2(16.0, 12.0)), 1.0, line, egui::StrokeKind::Middle);
        }
    });
    let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        if full {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        } else {
            act.close = true;
        }
    }
    if !ctx.egui_wants_keyboard_input() {
        act.prev |= ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft));
        act.next |= ctx.input(|i| i.key_pressed(egui::Key::ArrowRight));
    }
    if act.close && full {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    }
    act
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Os controles sobre o vídeo somem depois de 5 s sem mexer (StyledPlayerView do ExoPlayer usado pelo
/// original: `controller_show_timeout` padrão 5000 ms).
pub const CONTROLS_TIMEOUT_S: f64 = 5.0;
/// Quanto tempo o aviso de velocidade/marcação fica na tela (estimado).
pub const NOTICE_S: f64 = 1.2;
/// Voltar 5 s / avançar 15 s (PlayerControlView do original: padrões 5000 ms e 15000 ms).
pub const SEEK_BACK_S: f32 = 5.0;
pub const SEEK_FORWARD_S: f32 = 15.0;

/// Botão redondo e transparente dos controles (área de clique + realce ao passar o mouse); o desenho é de quem chama.
pub fn ctrl_button(ui: &mut egui::Ui, p: &egui::Painter, id: &str, c: egui::Pos2, tip: &str) -> egui::Response {
    let r = ui.interact(egui::Rect::from_center_size(c, egui::vec2(34.0, 32.0)), ui.id().with(id), egui::Sense::click());
    if r.hovered() {
        p.circle_filled(c, 17.0, egui::Color32::from_white_alpha(28));
    }
    r.on_hover_text(tip)
}

/// Fundo da barra de áudio / vídeo minimizado: o mesmo escuro dos blocos de vídeo.
const BAR_BG: egui::Color32 = egui::Color32::from_rgb(0x1c, 0x1a, 0x1c);
/// Altura da barra: a parte de baixo dos controles do vídeo (linha a 90 pt do fim) + 10 pt.
pub const BAR_HEIGHT: f32 = 100.0;

/// Linha do tempo sobre o vídeo: parte tocada #926ebe e o resto #d8d7d8 (medidos em reference/picture-1.png).
const PROGRESS_PLAYED: egui::Color32 = egui::Color32::from_rgb(0x92, 0x6e, 0xbe);
const PROGRESS_REST: egui::Color32 = egui::Color32::from_rgb(0xd8, 0xd7, 0xd8);

/// Faixa com cor que vai de `top` a `bottom` (sombra sobre o vídeo).
pub fn gradient(p: &egui::Painter, r: egui::Rect, top: egui::Color32, bottom: egui::Color32) {
    let mut m = egui::Mesh::default();
    m.colored_vertex(r.left_top(), top);
    m.colored_vertex(r.right_top(), top);
    m.colored_vertex(r.left_bottom(), bottom);
    m.colored_vertex(r.right_bottom(), bottom);
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 3, 2);
    p.add(m);
}

/// Pontos de um arco (ângulos em graus, 0 = direita, sentido horário na tela).
fn arc(c: egui::Pos2, r: f32, from: f32, to: f32) -> Vec<egui::Pos2> {
    (0..=24).map(|i| {
        let a = (from + (to - from) * i as f32 / 24.0).to_radians();
        c + egui::vec2(a.cos(), a.sin()) * r
    }).collect()
}

/// Seta circular com o número de segundos dentro (voltar 5 / avançar 15).
fn draw_skip(p: &egui::Painter, c: egui::Pos2, forward: bool, n: &str, s: egui::Stroke) {
    let (from, to) = if forward { (-60.0, 230.0) } else { (240.0, -50.0) };
    let pts = arc(c, 10.0, from, to);
    let tip = pts[0];
    p.line(pts, s);
    let d = if forward { egui::vec2(-5.0, -1.5) } else { egui::vec2(5.0, -1.5) };
    p.line(vec![tip + d, tip, tip + egui::vec2(d.x * 0.3, 4.5)], s);
    p.text(c + egui::vec2(0.0, 0.5), egui::Align2::CENTER_CENTER, n, egui::FontId::proportional(8.5), s.color);
}

/// Alto-falante (com ondas, ou com um X quando sem som).
fn draw_speaker(p: &egui::Painter, c: egui::Pos2, muted: bool, s: egui::Stroke) {
    let o = c + egui::vec2(-4.0, 0.0);
    p.add(egui::Shape::closed_line(
        vec![o + egui::vec2(-6.0, -3.5), o + egui::vec2(-2.0, -3.5), o + egui::vec2(4.0, -9.0), o + egui::vec2(4.0, 9.0), o + egui::vec2(-2.0, 3.5), o + egui::vec2(-6.0, 3.5)],
        s,
    ));
    if muted {
        p.line_segment([c + egui::vec2(4.0, -4.0), c + egui::vec2(11.0, 4.0)], s);
        p.line_segment([c + egui::vec2(4.0, 4.0), c + egui::vec2(11.0, -4.0)], s);
    } else {
        p.line(arc(o, 8.0, -45.0, 45.0), s);
        p.line(arc(o, 12.5, -50.0, 50.0), s);
    }
}

/// Seta de compartilhar (curva para a direita).
fn draw_share(p: &egui::Painter, c: egui::Pos2, s: egui::Stroke) {
    p.line(vec![c + egui::vec2(-9.0, 8.0), c + egui::vec2(-8.0, 1.0), c + egui::vec2(-3.0, -2.5), c + egui::vec2(8.0, -2.5)], s);
    p.line(vec![c + egui::vec2(3.0, -8.0), c + egui::vec2(9.0, -2.5), c + egui::vec2(3.0, 3.0)], s);
}

/// Duas setas em diagonal (tela cheia).
pub fn draw_fullscreen(p: &egui::Painter, c: egui::Pos2, s: egui::Stroke) {
    let a = c + egui::vec2(-8.0, 8.0);
    let b = c + egui::vec2(8.0, -8.0);
    p.line_segment([a, b], s);
    p.line(vec![b + egui::vec2(-6.0, 0.0), b, b + egui::vec2(0.0, 6.0)], s);
    p.line(vec![a + egui::vec2(6.0, 0.0), a, a + egui::vec2(0.0, -6.0)], s);
}

/// Ícone de "ao vivo / em exibição": ponto com ondas dos dois lados.
fn draw_live(p: &egui::Painter, c: egui::Pos2, col: egui::Color32) {
    let s = egui::Stroke::new(1.3, col);
    p.circle_filled(c, 2.0, col);
    p.line(arc(c, 5.5, -45.0, 45.0), s);
    p.line(arc(c, 5.5, 135.0, 225.0), s);
    p.line(arc(c, 9.0, -45.0, 45.0), s);
    p.line(arc(c, 9.0, 135.0, 225.0), s);
}

fn state_is_paused(s: State) -> bool {
    s == State::Paused
}

pub fn mmss(s: f32) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::{Marker, marker_at, marker_target, speed_step};

    #[test]
    fn velocidade_pelo_teclado() {
        assert_eq!(speed_step(1.0, true), 1.1);
        assert_eq!(speed_step(1.2, true), 1.4);
        assert_eq!(speed_step(2.0, true), 2.0);
        assert_eq!(speed_step(0.6, false), 0.6);
        assert_eq!(speed_step(1.4, false), 1.2);
        assert_eq!(speed_step(1.3, true), 1.4);
        assert_eq!(speed_step(1.3, false), 1.2);
    }

    #[test]
    fn pular_marcacoes() {
        let m = |s: f32| Marker { label: String::new(), start: s, duration: 0.0 };
        let ms = vec![m(2.0), m(13.7), m(28.9)];
        assert_eq!(marker_at(&ms, 0.5), None);
        assert_eq!(marker_at(&ms, 14.0), Some(1));
        assert_eq!(marker_target(&ms, 14.0, true), Some(28.9));
        assert_eq!(marker_target(&ms, 0.5, true), Some(2.0));
        assert_eq!(marker_target(&ms, 30.0, true), None);
        // anterior: no começo da marcação volta à anterior; depois de 3 s volta ao começo dela
        assert_eq!(marker_target(&ms, 14.5, false), Some(2.0));
        assert_eq!(marker_target(&ms, 20.0, false), Some(13.7));
    }
}

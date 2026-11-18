//! Capas e miniaturas das publicações: baixadas uma vez do servidor do catálogo
//! (`https://app.jw-cdn.org/catalogs/publications/` + `ImageAsset.NameFragment`, como no original)
//! e guardadas na pasta de dados. Até `MAX_PARALLEL` downloads ao mesmo tempo.

use eframe::egui;
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};

pub const IMAGE_BASE: &str = "https://app.jw-cdn.org/catalogs/publications/";
const MAX_PARALLEL: usize = 6;
const MAX_SIDE: u32 = 600;

enum State {
    Queued,
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

pub struct Images {
    map: HashMap<String, State>,
    queue: VecDeque<String>,
    running: usize,
    tx: Sender<(String, Option<egui::ColorImage>)>,
    rx: Receiver<(String, Option<egui::ColorImage>)>,
}

impl Default for Images {
    fn default() -> Self {
        let (tx, rx) = channel();
        Images { map: HashMap::new(), queue: VecDeque::new(), running: 0, tx, rx }
    }
}

fn cache_path(url: &str) -> std::path::PathBuf {
    let d = crate::store::data_dir().join("imagens");
    let _ = std::fs::create_dir_all(&d);
    let name = url.rsplit('/').next().unwrap_or("img");
    let h = url.bytes().fold(1469598103934665603u64, |a, b| (a ^ b as u64).wrapping_mul(1099511628211));
    d.join(format!("{h:016x}-{}", crate::store::safe_name(name)))
}

fn load(url: &str) -> Option<egui::ColorImage> {
    let path = cache_path(url);
    if !path.exists() {
        if url.starts_with("http") {
            crate::net::download(url, &path, &|_, _| {}).ok()?;
        } else {
            std::fs::copy(url, &path).ok()?;
        }
    }
    let img = image::open(&path).ok()?;
    let img = if img.width() > MAX_SIDE || img.height() > MAX_SIDE { img.thumbnail(MAX_SIDE, MAX_SIDE) } else { img };
    let rgba = img.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

impl Images {
    /// Endereço completo a partir do caminho do catálogo.
    pub fn catalog_url(fragment: &str) -> String {
        format!("{IMAGE_BASE}{}", fragment.trim_start_matches('/'))
    }

    /// A textura, se já estiver pronta; senão pede e devolve None.
    /// Imagens ainda na fila ou baixando (a foto da tela espera por elas).
    pub fn pending(&self) -> usize {
        self.queue.len() + self.running
    }

    pub fn get(&mut self, ctx: &egui::Context, url: &str) -> Option<egui::TextureHandle> {
        if url.is_empty() {
            return None;
        }
        self.poll(ctx);
        match self.map.get(url) {
            Some(State::Ready(t)) => return Some(t.clone()),
            Some(_) => return None,
            None => {}
        }
        self.map.insert(url.to_string(), State::Queued);
        self.queue.push_back(url.to_string());
        self.pump(ctx);
        None
    }

    fn pump(&mut self, ctx: &egui::Context) {
        while self.running < MAX_PARALLEL {
            let Some(url) = self.queue.pop_front() else { break };
            self.map.insert(url.clone(), State::Loading);
            self.running += 1;
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let img = load(&url);
                let _ = tx.send((url, img));
                ctx.request_repaint();
            });
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let mut got = false;
        while let Ok((url, img)) = self.rx.try_recv() {
            self.running = self.running.saturating_sub(1);
            got = true;
            let st = match img {
                Some(ci) => State::Ready(ctx.load_texture(&url, ci, egui::TextureOptions::LINEAR)),
                None => State::Failed,
            };
            self.map.insert(url, st);
        }
        if got {
            self.pump(ctx);
        }
    }

    pub fn busy(&self) -> bool {
        self.running > 0 || !self.queue.is_empty()
    }

    pub fn failed(&self, url: &str) -> bool {
        matches!(self.map.get(url), Some(State::Failed))
    }
}

/// Desenha uma imagem preenchendo o retângulo (corta o que sobra, como as capas do original).
pub fn paint_cover(ui: &egui::Ui, rect: egui::Rect, tex: &egui::TextureHandle) {
    let s = tex.size_vec2();
    let (rw, rh) = (rect.width(), rect.height());
    let scale = (rw / s.x).max(rh / s.y);
    let (w, h) = (s.x * scale, s.y * scale);
    let u = ((w - rw) / 2.0 / w).max(0.0);
    let v = ((h - rh) / 2.0 / h).max(0.0);
    let uv = egui::Rect::from_min_max(egui::pos2(u, v), egui::pos2(1.0 - u, 1.0 - v));
    ui.painter().image(tex.id(), rect, uv, egui::Color32::WHITE);
}

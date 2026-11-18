//! Biblioteca — leitor de Bíblia e publicações para Linux.
//! Uso: biblioteca-linux [--screenshot arquivo.png]

mod app;
mod bibleref;
mod booknames;
mod catalog;
mod doc;
mod epub;
mod html;
mod images;
mod inserts;
mod jwpub;
mod langs;
mod meetings;
mod net;
mod player;
mod reader;
mod refs;
mod rtf;
mod signrefs;
mod store;
mod theme;
mod userdata;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let mut shot: Option<PathBuf> = None;
    let mut section = String::new();
    let mut read: Option<(usize, usize)> = None;
    let mut open_file: Option<String> = None;
    let mut open_doc: Option<usize> = None;
    let mut follow: Option<usize> = None;
    let mut play: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            shot = args.next().map(PathBuf::from);
        } else if a == "--read" {
            // abrir direto num capítulo da Bíblia: --read <livro> <capítulo>
            let b = args.next().and_then(|x| x.parse().ok()).unwrap_or(1usize);
            let c = args.next().and_then(|x| x.parse().ok()).unwrap_or(1usize);
            read = Some((b, c));
        } else if a == "--play" {
            // tocar um arquivo ou endereço de áudio/vídeo ao iniciar
            play = args.next();
        } else if a == "--follow" {
            // teste: seguir o N-ésimo link do texto aberto (0 = o primeiro)
            follow = args.next().and_then(|x| x.parse().ok());
        } else if a == "--doc" {
            // com --open de um .jwpub: abrir direto o documento N (0 = o primeiro)
            open_doc = args.next().and_then(|x| x.parse().ok());
        } else if a == "--open" {
            // abrir um arquivo .jwpub ou .epub ao iniciar
            open_file = args.next();
        } else if a == "--section" {
            section = args.next().unwrap_or_default();
        } else if let Some(p) = a.strip_prefix("--screenshot=") {
            shot = Some(PathBuf::from(p));
        }
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Biblioteca")
            .with_app_id("biblioteca-linux")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 600.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("Biblioteca", options, Box::new(move |cc| Ok(Box::new({
            let mut a = app::App::new(cc, shot, &section, read, open_file, open_doc);
            a.set_follow(follow);
            if let Some(p) = play.clone() {
                a.play_media(&p, "Teste");
            }
            a
        }))))
}

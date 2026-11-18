//! Cores e fontes do app.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

// Cores medidas na versão Windows do original (vídeo de demonstração e CSS do leitor; ver MECHANICS.md).
/// Roxo da barra de título, do item escolhido, da linha das abas e do botão redondo.
pub const PURPLE: Color32 = Color32::from_rgb(0x58, 0x31, 0x83);
pub const PURPLE_DARK: Color32 = Color32::from_rgb(0xa9, 0x8c, 0xd1);

pub fn accent(dark: bool) -> Color32 {
    if dark { PURPLE_DARK } else { PURPLE }
}

/// Barra de título roxa (igual nos dois temas).
pub fn title_bar() -> Color32 {
    PURPLE
}

/// Fundo das telas (#efefef no original).
pub fn bg(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(0x1b, 0x1b, 0x1d) } else { Color32::from_rgb(0xef, 0xef, 0xef) }
}

/// Cartões, faixa da data na tela inicial, área do texto.
pub fn card(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(0x26, 0x26, 0x29) } else { Color32::WHITE }
}

/// Faixa de ícones à esquerda (#d6d6d6 no original).
pub fn rail(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(0x2c, 0x2c, 0x30) } else { Color32::from_rgb(0xd6, 0xd6, 0xd6) }
}

/// Painel de estudo à direita (#f4f4f4 no original).
pub fn side(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(0x21, 0x21, 0x24) } else { Color32::from_rgb(0xf4, 0xf4, 0xf4) }
}

/// Texto: #292929 no leitor do original (`.jwac{color:#292929}`).
pub fn text(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(0xe4, 0xe4, 0xe6) } else { Color32::from_rgb(0x29, 0x29, 0x29) }
}

pub fn muted(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(0x9a, 0x9b, 0xa3) } else { Color32::from_rgb(0x6b, 0x6b, 0x6b) }
}

/// Links e números de versículo: #4a6da7 (`.jwac a`); no escuro, #9fb9e3.
pub fn link(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(0x9f, 0xb9, 0xe3) } else { Color32::from_rgb(0x4a, 0x6d, 0xa7) }
}

/// Blocos dos livros da Bíblia por grupo (tabela BibleBookGroup do mepsunit.db; cores medidas no vídeo).
pub fn bible_tile(book: usize) -> Color32 {
    // grupos por livro (1..66): 0 Pentateuco, 1 históricos, 2 poéticos, 3 proféticos,
    // 4 Evangelhos, 5 Atos, 6 cartas, 7 Apocalipse
    let g = match book {
        1..=5 => 0,
        6..=17 => 1,
        18..=22 => 2,
        23..=39 => 3,
        40..=43 => 4,
        44 => 5,
        45..=65 => 6,
        _ => 7,
    };
    match g {
        1 | 5 => Color32::from_rgb(0x71, 0x67, 0x82),
        2 | 6 => Color32::from_rgb(0x52, 0x48, 0x60),
        _ => Color32::from_rgb(0x3a, 0x33, 0x44),
    }
}

/// Fundo das notas pela cor da marcação (mapa "note-*" do leitor do original).
pub fn note_bg(index: i64, dark: bool) -> Color32 {
    let (l, d) = match index {
        1 => ((0xff, 0xfc, 0xe6), (0x49, 0x40, 0x0e)),
        2 => ((0xef, 0xfb, 0xe6), (0x23, 0x33, 0x15)),
        3 => ((0xe6, 0xf7, 0xff), (0x20, 0x36, 0x46)),
        4 => ((0xff, 0xe6, 0xf0), (0x40, 0x1f, 0x2c)),
        5 => ((0xff, 0xf0, 0xe6), (0x49, 0x29, 0x0e)),
        6 => ((0xf1, 0xea, 0xfa), (0x2d, 0x24, 0x38)),
        _ => ((0xf1, 0xf1, 0xf1), (0x29, 0x29, 0x29)),
    };
    let (r, g, b) = if dark { d } else { l };
    Color32::from_rgb(r, g, b)
}

/// Cores das marcações, como no app original (ColorIndex 1..6; ver MECHANICS.md).
fn mark_rgb(index: i64, dark: bool) -> (u8, u8, u8) {
    match (index, dark) {
        (1, false) => (255, 243, 122),
        (2, false) => (183, 228, 146),
        (3, false) => (152, 216, 255),
        (4, false) => (246, 152, 188),
        (5, false) => (255, 186, 138),
        (6, false) => (193, 167, 226),
        (1, true) => (250, 217, 41),
        (2, true) => (129, 189, 79),
        (3, true) => (95, 180, 239),
        (4, true) => (219, 93, 141),
        (5, true) => (255, 134, 46),
        (6, true) => (146, 111, 189),
        _ => (200, 200, 200),
    }
}

pub fn mark_color(index: i64, dark: bool) -> Color32 {
    let (r, g, b) = mark_rgb(index, dark);
    // alfa 0.5 do original
    Color32::from_rgba_unmultiplied(r, g, b, 128)
}

/// A mesma cor, opaca (para os botões de escolha).
pub fn mark_solid(index: i64, dark: bool) -> Color32 {
    let (r, g, b) = mark_rgb(index, dark);
    Color32::from_rgb(r, g, b)
}

pub const MARK_NAMES: [&str; 6] = ["Amarelo", "Verde", "Azul", "Rosa", "Laranja", "Roxo"];

pub fn search_color() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 185, 46, 204)
}

/// Pequenas cores para as capas genéricas (sem imagens do original).
pub fn cover_color(seed: &str) -> Color32 {
    let palette = [
        (0x5b, 0x6e, 0xae),
        (0x3f, 0x8a, 0x7c),
        (0xa0, 0x5a, 0x7a),
        (0xb5, 0x7b, 0x37),
        (0x6a, 0x5a, 0xa8),
        (0x3e, 0x7c, 0xb0),
        (0x7a, 0x8a, 0x3c),
        (0x9a, 0x4f, 0x4f),
    ];
    let h = seed.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let (r, g, b) = palette[(h as usize) % palette.len()];
    Color32::from_rgb(r, g, b)
}

const REGULAR: [&str; 4] = [
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
];
const BOLD: [&str; 4] = [
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
];
const ITALIC: [&str; 3] = [
    "/usr/share/fonts/truetype/noto/NotoSans-Italic.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Italic.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf",
];
const BOLD_ITALIC: [&str; 2] = [
    "/usr/share/fonts/truetype/noto/NotoSans-BoldItalic.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-BoldItalic.ttf",
];
const CJK: [&str; 3] = [
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansJP-Regular.otf",
];

fn first(paths: &[&str]) -> Option<Vec<u8>> {
    paths.iter().find_map(|p| std::fs::read(p).ok())
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}
pub fn italic() -> FontFamily {
    FontFamily::Name("italic".into())
}
pub fn bold_italic() -> FontFamily {
    FontFamily::Name("bolditalic".into())
}

/// Usa as fontes instaladas no sistema (Noto/Liberation/DejaVu) com negrito e itálico de verdade.
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    let fallback: Vec<String> = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut add = |defs: &mut FontDefinitions, name: &str, data: Option<Vec<u8>>| -> Option<String> {
        data.map(|d| {
            defs.font_data.insert(name.to_string(), Arc::new(FontData::from_owned(d)));
            name.to_string()
        })
    };
    let reg = add(&mut defs, "sys-regular", first(&REGULAR));
    let b = add(&mut defs, "sys-bold", first(&BOLD));
    let i = add(&mut defs, "sys-italic", first(&ITALIC));
    let bi = add(&mut defs, "sys-bolditalic", first(&BOLD_ITALIC));
    let cjk = add(&mut defs, "sys-cjk", first(&CJK));
    let chain = |main: &Option<String>| -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        if let Some(m) = main {
            v.push(m.clone());
        }
        if let Some(r) = &reg {
            if !v.contains(r) {
                v.push(r.clone());
            }
        }
        v.extend(fallback.iter().cloned());
        if let Some(c) = &cjk {
            v.push(c.clone());
        }
        v
    };
    defs.families.insert(FontFamily::Proportional, chain(&reg));
    defs.families.insert(bold(), chain(&b));
    defs.families.insert(italic(), chain(&i));
    defs.families.insert(bold_italic(), chain(if bi.is_some() { &bi } else { &b }));
    ctx.set_fonts(defs);
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = bg(dark);
    v.window_fill = card(dark);
    v.extreme_bg_color = if dark { Color32::from_rgb(0x2a, 0x2b, 0x30) } else { Color32::WHITE };
    v.selection.bg_fill = accent(dark).gamma_multiply(0.35);
    v.hyperlink_color = link(dark);
    v.widgets.inactive.weak_bg_fill = if dark { Color32::from_rgb(0x34, 0x34, 0x38) } else { Color32::from_rgb(0xe2, 0xe2, 0xe2) };
    v.widgets.inactive.corner_radius = egui::CornerRadius::same(2);
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(2);
    v.widgets.active.corner_radius = egui::CornerRadius::same(2);
    v.window_corner_radius = egui::CornerRadius::same(4);
    v.override_text_color = Some(text(dark));
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(22.0, bold()));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.5));
    });
}

//! Onde o app guarda tudo e as preferências da pessoa.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Idiomas na tabela Language do mepsunit.db da versão Windows (src/langs.rs é gerado dela).
#[cfg(test)]
pub const LANGUAGE_COUNT: usize = 1453;

/// Número MEPS de um idioma pelo código dos servidores (tabela Language do mepsunit.db).
pub fn meps_for(code: &str) -> i64 {
    crate::langs::ALL.iter().find(|l| l.1 == code).map(|l| l.0).unwrap_or(0)
}

/// Código dos servidores pelo número MEPS.
pub fn code_for_meps(meps: i64) -> Option<&'static str> {
    crate::langs::ALL.iter().find(|l| l.0 == meps).map(|l| l.1)
}

/// É língua de sinais? (coluna IsSignLanguage da tabela Language do mepsunit.db)
pub fn is_sign(code: &str) -> bool {
    crate::langs::ALL.iter().any(|l| l.1 == code && l.4)
}

/// Código ISO 639-3 do idioma (ex.: LSB → "bzs").
pub fn iso3(code: &str) -> &'static str {
    let meps = meps_for(code);
    crate::langs::EXTRA.iter().find(|e| e.0 == meps).map(|e| e.1).unwrap_or("")
}

/// Idioma escrito de uma língua de sinais (`AssociatedTextLanguageId`): LSB → "T"; os outros idiomas, ele mesmo.
pub fn text_language(code: &str) -> String {
    if !is_sign(code) {
        return code.to_string();
    }
    let meps = meps_for(code);
    crate::langs::EXTRA
        .iter()
        .find(|e| e.0 == meps)
        .and_then(|e| code_for_meps(e.2))
        .unwrap_or(code)
        .to_string()
}

/// Texto sem acentos e em minúsculas, para procurar ("portugues" acha "Português").
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            x => x,
        })
        .collect()
}

/// Quantos idiomas aparecem em "Recomendados" no seletor (`jb.c.b(4)` no original).
pub const RECOMMENDED_LANGUAGES: usize = 4;
/// Idioma padrão deste app (o do aparelho, no original), que entra nos recomendados se faltar.
pub const DEVICE_LANGUAGE: &str = "T";

/// Idiomas recomendados, como o original (`jb.c.b`): os mais usados (soma do uso, depois o código), até 4;
/// se forem menos de 4 e o idioma do aparelho não estiver entre eles, ele entra no fim.
pub fn recommended_languages(usage: &std::collections::HashMap<String, u32>) -> Vec<String> {
    let mut v: Vec<(&String, &u32)> = usage.iter().filter(|(_, n)| **n > 0).collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let mut out: Vec<String> = v.into_iter().take(RECOMMENDED_LANGUAGES).map(|x| x.0.clone()).collect();
    if out.len() < RECOMMENDED_LANGUAGES && !out.iter().any(|c| c == DEVICE_LANGUAGE) {
        out.push(DEVICE_LANGUAGE.to_string());
    }
    out
}

/// Nome do idioma no próprio idioma (ex.: "Português (Brasil)").
pub fn lang_name(code: &str) -> &'static str {
    crate::langs::ALL.iter().find(|l| l.1 == code).map(|l| l.2).unwrap_or("?")
}

/// Níveis do tamanho do texto, em %, do Min ao Max (C9.g$b.c + mapa C9.g$a.<clinit>).
pub const FONT_LEVEL_PERCENT: [u32; 10] = [69, 83, 100, 121, 143, 175, 211, 254, 306, 369];
/// Nível padrão: "Three" (C9.D.f é chamado com C9.g$b.Three).
pub const FONT_LEVEL_DEFAULT: usize = 3;
/// Em telas largas (flag_document_reader_is_static = 1 a partir de w600dp) o original usa ×0,83 (C9.g$b.d).
pub const WIDE_SCREEN_FACTOR: f32 = 0.83;
/// Base do leitor: html{font-size:1em} no PrimaryPane.bundle.js = 16 px do navegador.
pub const READER_BASE_PX: f32 = 16.0;

/// Porcentagem efetiva de um nível numa janela de computador (sempre larga).
pub fn font_percent(level: usize) -> u32 {
    let p = FONT_LEVEL_PERCENT[level.min(FONT_LEVEL_PERCENT.len() - 1)];
    (p as f32 * WIDE_SCREEN_FACTOR) as u32
}

/// Tamanho do texto do leitor em pontos para um nível.
pub fn font_px(level: usize) -> f32 {
    READER_BASE_PX * font_percent(level) as f32 / 100.0
}

/// Qualidades de vídeo do original e a padrão (W8.c$a.c: "preferred_streaming_resolution", padrão "360p";
/// opções em MediaControlsHelper: 240P, 360P, 480P, 720P, 1080P).
pub const VIDEO_RESOLUTIONS: [&str; 5] = ["240p", "360p", "480p", "720p", "1080p"];
pub const VIDEO_RES_DEFAULT: &str = "360p";

/// Velocidades de reprodução do original (MediaControlsHelper: setPreferredPlaybackSpeed 0.6 … 2.0).
pub const PLAYBACK_SPEEDS: [f32; 11] = [0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.4, 1.6, 1.8, 2.0];
/// Padrão 1.0, guardado separado para áudio e vídeo (W8.c$a.b: "preferred_audio_playback_speed" / "preferred_video_playback_speed").
pub const PLAYBACK_SPEED_DEFAULT: f32 = 1.0;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub lang: String,
    pub dark: bool,
    pub font_level: usize,
    pub video_res: String,
    pub device_name: String,
    pub audio_speed: f32,
    pub video_speed: f32,
    /// quantas vezes cada idioma foi usado (como PopularNavigations no original), para os "Recomendados"
    pub lang_usage: std::collections::HashMap<String, u32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lang: "T".into(),
            dark: false,
            font_level: FONT_LEVEL_DEFAULT,
            video_res: VIDEO_RES_DEFAULT.into(),
            device_name: "Linux".into(),
            audio_speed: PLAYBACK_SPEED_DEFAULT,
            video_speed: PLAYBACK_SPEED_DEFAULT,
            lang_usage: std::collections::HashMap::new(),
        }
    }
}

pub fn data_dir() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local/share")
    });
    let d = base.join("biblioteca-linux");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn pubs_dir() -> PathBuf {
    let d = data_dir().join("publicacoes");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn media_dir() -> PathBuf {
    let d = data_dir().join("midia");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn catalog_path() -> PathBuf {
    data_dir().join("catalog.db")
}

pub fn userdata_path() -> PathBuf {
    data_dir().join("userData.db")
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(settings_path(), s);
        }
    }
}

/// Nome de arquivo seguro a partir de um texto qualquer.
pub fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect()
}

pub fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{} B", bytes)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn idiomas_recomendados() {
        let mut u = std::collections::HashMap::new();
        assert_eq!(super::recommended_languages(&u), vec!["T".to_string()]);
        u.insert("E".to_string(), 5);
        u.insert("LSB".to_string(), 9);
        assert_eq!(super::recommended_languages(&u), vec!["LSB".to_string(), "E".to_string(), "T".to_string()]);
        for (c, n) in [("S", 3), ("F", 2), ("X", 1)] {
            u.insert(c.to_string(), n);
        }
        assert_eq!(super::recommended_languages(&u), vec!["LSB", "E", "S", "F"].iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(super::fold("Português"), "portugues");
        assert_eq!(super::text_language("LSB"), "T");
        assert_eq!(super::text_language("ASL"), "E");
        assert_eq!(super::text_language("T"), "T");
        assert_eq!(super::iso3("LSB"), "bzs");
    }

    #[test]
    fn tabela_de_idiomas() {
        assert_eq!(crate::langs::ALL.len(), super::LANGUAGE_COUNT);
        assert_eq!(super::meps_for("T"), 5);
        assert_eq!(super::code_for_meps(0), Some("E"));
        assert_eq!(super::lang_name("T"), "Português (Brasil)");
    }
}

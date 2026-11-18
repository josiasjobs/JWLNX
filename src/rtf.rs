//! Leitor de RTF (texto diário, apostila da reunião e artigos de estudo).
//! Devolve parágrafos com trechos (texto, negrito, itálico) e se o parágrafo é título.

use crate::doc::{self, Document, Kind};

#[derive(Clone, Copy, Default)]
struct State {
    bold: bool,
    italic: bool,
    skip: bool,
    uc: usize,
    /// link do trecho (0 = nenhum; índice+1 na lista de links)
    link: u32,
    /// lendo a instrução de um campo (HYPERLINK "...")
    capture: bool,
}

const SKIP_DEST: [&str; 12] = [
    "fonttbl", "colortbl", "stylesheet", "info", "pict", "themedata", "header", "footer",
    "listtable", "listoverridetable", "rsidtbl", "generator",
];

fn cp1252(b: u8) -> char {
    const HI: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013,
        0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    if (0x80..0xA0).contains(&b) {
        char::from_u32(HI[(b - 0x80) as usize] as u32).unwrap_or('?')
    } else {
        b as char
    }
}

pub type Para = (Kind, Vec<doc::Run>);

/// Parágrafos e a lista de links (campos HYPERLINK) do RTF.
pub fn parse(src: &[u8]) -> (Vec<Para>, Vec<String>) {
    let mut links: Vec<String> = Vec::new();
    let mut fld = String::new();
    let mut pending_link: u32 = 0;
    let mut paras: Vec<Para> = Vec::new();
    let mut runs: Vec<doc::Run> = Vec::new();
    let mut stack: Vec<State> = Vec::new();
    let mut st = State { uc: 1, ..Default::default() };
    let mut style_num: i32 = 0;
    let mut centered = false;
    let mut skip_chars = 0usize;
    let mut i = 0;
    let n = src.len();

    let push_char = |runs: &mut Vec<doc::Run>, st: &State, c: char| {
        if st.skip {
            return;
        }
        if let Some(last) = runs.last_mut() {
            if last.1 == st.bold && last.2 == st.italic && last.3 == st.link {
                last.0.push(c);
                return;
            }
        }
        runs.push((c.to_string(), st.bold, st.italic, st.link));
    };
    let end_para = |paras: &mut Vec<Para>, runs: &mut Vec<doc::Run>, style: i32, centered: bool| {
        let r = std::mem::take(runs);
        let text: String = r.iter().map(|x| x.0.as_str()).collect();
        if text.trim().is_empty() {
            return;
        }
        let all_bold = r.iter().filter(|x| !x.0.trim().is_empty()).all(|x| x.1);
        let kind = if style == 2 || (style == 1 && centered) {
            Kind::Heading(1)
        } else if style >= 1 && style <= 4 {
            Kind::Heading(2)
        } else if all_bold && centered {
            Kind::Heading(2)
        } else {
            Kind::Para
        };
        paras.push((kind, r));
    };

    while i < n {
        let c = src[i];
        match c {
            b'{' => {
                stack.push(st);
                i += 1;
            }
            b'}' => {
                let was = st;
                st = stack.pop().unwrap_or(st);
                if was.capture && !st.capture {
                    // fim da instrução do campo: HYPERLINK "endereço"
                    if let Some(rest) = fld.split("HYPERLINK").nth(1) {
                        let url: String = rest.trim().trim_start_matches('"').chars().take_while(|c| *c != '"').collect();
                        if !url.is_empty() {
                            links.push(url);
                            pending_link = links.len() as u32;
                        }
                    }
                    fld.clear();
                }
                i += 1;
            }
            b'\\' => {
                i += 1;
                if i >= n {
                    break;
                }
                let c2 = src[i];
                if c2.is_ascii_alphabetic() {
                    let ws = i;
                    while i < n && src[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = std::str::from_utf8(&src[ws..i]).unwrap_or("");
                    let ns = i;
                    if i < n && (src[i] == b'-' || src[i].is_ascii_digit()) {
                        i += 1;
                        while i < n && src[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                    let param: Option<i64> = std::str::from_utf8(&src[ns..i]).ok().and_then(|s| s.parse().ok());
                    if i < n && src[i] == b' ' {
                        i += 1;
                    }
                    if SKIP_DEST.contains(&word) {
                        st.skip = true;
                        continue;
                    }
                    match word {
                        "field" => pending_link = 0,
                        "fldinst" => {
                            st.skip = true;
                            st.capture = true;
                            fld.clear();
                        }
                        "fldrslt" => {
                            st.link = pending_link;
                        }
                        "par" => {
                            if !st.skip {
                                end_para(&mut paras, &mut runs, style_num, centered);
                            }
                        }
                        "line" => push_char(&mut runs, &st, ' '),
                        "tab" => push_char(&mut runs, &st, ' '),
                        "pard" => {
                            style_num = 0;
                            centered = false;
                        }
                        "plain" => {
                            st.bold = false;
                            st.italic = false;
                        }
                        "s" => {
                            if !st.skip {
                                style_num = param.unwrap_or(0) as i32;
                            }
                        }
                        "qc" => centered = true,
                        "ql" | "qj" | "qr" => centered = false,
                        "b" => st.bold = param.unwrap_or(1) != 0,
                        "i" => st.italic = param.unwrap_or(1) != 0,
                        "uc" => st.uc = param.unwrap_or(1).max(0) as usize,
                        "u" => {
                            let mut v = param.unwrap_or(0);
                            if v < 0 {
                                v += 65536;
                            }
                            // símbolos da fonte própria do original (área de uso privado, ex.: U+F40A na lista
                            // de perguntas) não existem nas fontes do sistema: viram marcador de lista
                            let v = if (0xE000..=0xF8FF).contains(&v) { '•' as i64 } else { v };
                            if let Some(ch) = char::from_u32(v as u32) {
                                push_char(&mut runs, &st, ch);
                            }
                            skip_chars = st.uc;
                        }
                        "emdash" => push_char(&mut runs, &st, '—'),
                        "endash" => push_char(&mut runs, &st, '–'),
                        "lquote" => push_char(&mut runs, &st, '‘'),
                        "rquote" => push_char(&mut runs, &st, '’'),
                        "ldblquote" => push_char(&mut runs, &st, '“'),
                        "rdblquote" => push_char(&mut runs, &st, '”'),
                        "bullet" => push_char(&mut runs, &st, '•'),
                        _ => {}
                    }
                } else {
                    i += 1;
                    match c2 {
                        b'\'' => {
                            if i + 2 <= n {
                                let h = std::str::from_utf8(&src[i..i + 2]).unwrap_or("3f");
                                let v = u8::from_str_radix(h, 16).unwrap_or(b'?');
                                i += 2;
                                if skip_chars > 0 {
                                    skip_chars -= 1;
                                } else {
                                    push_char(&mut runs, &st, cp1252(v));
                                }
                            }
                        }
                        b'*' => st.skip = true,
                        b'~' => push_char(&mut runs, &st, '\u{a0}'),
                        b'\\' | b'{' | b'}' => push_char(&mut runs, &st, c2 as char),
                        b'\n' | b'\r' => {
                            if !st.skip {
                                end_para(&mut paras, &mut runs, style_num, centered);
                            }
                        }
                        _ => {}
                    }
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                // texto comum (pode ser UTF-8 em alguns arquivos)
                let start = i;
                while i < n && !matches!(src[i], b'{' | b'}' | b'\\' | b'\r' | b'\n') {
                    i += 1;
                }
                let chunk = String::from_utf8_lossy(&src[start..i]).to_string();
                if st.capture {
                    fld.push_str(&chunk);
                    continue;
                }
                for ch in chunk.chars() {
                    if skip_chars > 0 {
                        skip_chars -= 1;
                        continue;
                    }
                    push_char(&mut runs, &st, ch);
                }
            }
        }
        if c != b'\\' && c != b'{' && c != b'}' {
            // skip_chars só se aplica aos caracteres logo após \uN
        }
    }
    end_para(&mut paras, &mut runs, style_num, centered);
    // referências bíblicas por extenso ("Mateus capítulo 6 versículo 33") no formato impresso ("Mateus 6:33")
    for (_, runs) in paras.iter_mut() {
        crate::bibleref::compact_runs(runs);
    }
    (paras, links)
}

pub fn to_document(title: &str, src: &[u8]) -> Document {
    let (mut paras, mut links) = parse(src);
    let notes = crate::inserts::fold(&mut paras, &mut links);
    with_notes(doc::from_paragraphs(title, paras, links), notes)
}

/// Junta ao documento as notas tiradas do corpo (trechos de publicações, notas de rodapé), que abrem no
/// painel lateral pelos links `#rtf-…`.
fn with_notes(mut d: Document, notes: Vec<(String, Vec<Para>)>) -> Document {
    for (id, paras) in notes {
        let nd = doc::from_paragraphs("", paras, Vec::new());
        d.notes.insert(id, nd.blocks);
    }
    d
}

/// Texto diário: o trecho do dia `day` dentro do arquivo do mês.
/// Cada dia começa num título com o número do dia (ver MECHANICS.md).
pub fn daily_text(src: &[u8], day: u32) -> Option<Document> {
    let (mut paras, mut links) = parse(src);
    let notes = crate::inserts::fold(&mut paras, &mut links);
    let first_num = |runs: &Vec<doc::Run>| -> Option<u32> {
        let t: String = runs.iter().map(|r| r.0.as_str()).collect();
        let digits: String = t
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if t.chars().count() > 60 {
            return None;
        }
        digits.parse().ok()
    };
    let mut out: Vec<Para> = Vec::new();
    let mut title = String::new();
    let mut inside = false;
    for (kind, runs) in paras {
        let is_head = matches!(kind, Kind::Heading(_));
        if is_head {
            let num = first_num(&runs);
            if inside && num.is_some() {
                break;
            }
            if num == Some(day) {
                inside = true;
                title = runs.iter().map(|r| r.0.as_str()).collect::<String>().trim().to_string();
                continue;
            }
        }
        if inside {
            out.push((kind, runs));
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(with_notes(doc::from_paragraphs(&title, out, links), notes))
    }
}

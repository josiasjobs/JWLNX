//! Trechos "inseridos" no texto aberto (RTF) dos artigos.
//!
//! O RTF que o servidor manda é a versão para leitores de tela: ela traz, no meio do artigo, o texto dos
//! versículos citados ("[Texto inserido:] … [Fim do texto.]", "[Leitura do texto de] … [Fim da leitura.]"),
//! as notas de rodapé ("[Nota] (*) … [Fim da nota.]") e os trechos de outras publicações citadas
//! ("jr 29" + parágrafos + "[Fim da matéria de referência.]"). No app original e na publicação impressa nada
//! disso aparece no corpo: só abre no painel lateral quando se clica na referência. Aqui:
//! - textos bíblicos inseridos saem do corpo (a referência ao versículo já é um link que abre a Bíblia);
//! - notas e trechos de publicações viram notas internas do documento (`#rtf-nota-N`, `#rtf-ref-N`),
//!   ligadas ao "(*)" ou ao rótulo da publicação no parágrafo que os cita;
//! - "[Quadro] Título" vira um subtítulo (nível 4, que não interrompe um trecho) e "[Fim do quadro.]" sai.

use crate::doc::{Kind, Run};

pub type Para = (Kind, Vec<Run>);

fn text(p: &Para) -> String {
    p.1.iter().map(|r| r.0.as_str()).collect()
}

fn clean(s: &str) -> String {
    s.replace('\u{a0}', " ")
}

const START_TEXT: [&str; 4] = ["[Texto inserido:]", "[Textos inseridos:]", "[Leitura do texto de]", "[Leitura dos textos de]"];
const END_TEXT: [&str; 3] = ["[Fim do texto.]", "[Fim dos textos.]", "[Fim da leitura.]"];
const END_REF: &str = "[Fim da matéria de referência.]";

/// Rótulo de publicação citada: símbolo em minúsculas (+ ano/número) e um número. Ex.: "jr 29",
/// "w17.10 23 parágrafos 9 a 10", "jr 167 parágrafo 25", "lmd lição 11".
fn pub_label_at(s: &str) -> Option<usize> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < c.len() && c[i].is_ascii_lowercase() {
        i += 1;
    }
    if i == 0 || i > 6 {
        return None;
    }
    while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
        i += 1;
    }
    if i < c.len() && c[i] == ' ' {
        let rest: String = c[i + 1..].iter().collect();
        if rest.chars().next().is_some_and(|x| x.is_ascii_digit()) || rest.starts_with("lição") || rest.starts_with("lesson") || rest.starts_with("cap") {
            return Some(i);
        }
    }
    None
}

fn is_label_para(t: &str) -> bool {
    let t = clean(t);
    let t = t.trim();
    t.chars().count() <= 80 && pub_label_at(t).is_some() && !t.ends_with('.')
}

/// Referências a publicações dentro de parênteses: "(Jeremias 52:1, 2; jr 29)" → ["jr 29"].
fn paren_pub_refs(t: &str) -> Vec<String> {
    let t = clean(t);
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for ch in t.chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.clear();
            }
            ')' if depth > 0 => {
                depth -= 1;
                for part in cur.split(';') {
                    let p = part.trim();
                    if pub_label_at(p).is_some() {
                        out.push(p.to_string());
                    }
                }
                cur.clear();
            }
            _ if depth > 0 => cur.push(ch),
            _ => {}
        }
    }
    out
}

/// Liga o primeiro trecho `needle` (sem links) do parágrafo ao link `link` (índice + 1). Devolve se achou.
fn link_text(runs: &mut Vec<Run>, needle: &str, link: u32) -> bool {
    let needle: Vec<char> = clean(needle).chars().collect();
    if needle.is_empty() {
        return false;
    }
    // letras do parágrafo com (trecho, posição em bytes)
    let mut chars: Vec<(char, usize, usize)> = Vec::new();
    for (ri, r) in runs.iter().enumerate() {
        for (bi, ch) in r.0.char_indices() {
            chars.push((if ch == '\u{a0}' { ' ' } else { ch }, ri, bi));
        }
    }
    let n = needle.len();
    let Some(start) = (0..chars.len().saturating_sub(n - 1)).find(|&i| {
        (0..n).all(|k| chars[i + k].0 == needle[k]) && (0..n).all(|k| runs[chars[i + k].1].3 == 0)
    }) else {
        return false;
    };
    let (r0, b0) = (chars[start].1, chars[start].2);
    let (r1, last_b) = (chars[start + n - 1].1, chars[start + n - 1].2);
    if r0 != r1 {
        // atravessa trechos: liga todos eles inteiros (raro)
        for r in runs.iter_mut().take(r1 + 1).skip(r0) {
            r.3 = link;
        }
        return true;
    }
    let run = runs[r0].clone();
    let end_b = last_b + run.0[last_b..].chars().next().map(|c| c.len_utf8()).unwrap_or(0);
    let mut parts: Vec<Run> = Vec::new();
    if b0 > 0 {
        parts.push((run.0[..b0].to_string(), run.1, run.2, run.3));
    }
    parts.push((run.0[b0..end_b].to_string(), run.1, run.2, link));
    if end_b < run.0.len() {
        parts.push((run.0[end_b..].to_string(), run.1, run.2, run.3));
    }
    runs.splice(r0..=r0, parts);
    true
}

fn strip_markers(runs: &mut Vec<Run>, markers: &[&str]) {
    for r in runs.iter_mut() {
        for m in markers {
            r.0 = r.0.replace(m, "");
        }
    }
    if let Some(f) = runs.first_mut() {
        f.0 = f.0.trim_start().to_string();
    }
    runs.retain(|r| !r.0.is_empty());
}

/// Tira do corpo os trechos inseridos e devolve as notas novas (id, parágrafos), já ligadas no texto.
pub fn fold(paras: &mut Vec<Para>, links: &mut Vec<String>) -> Vec<(String, Vec<Para>)> {
    let mut notes: Vec<(String, Vec<Para>)> = Vec::new();
    let mut out: Vec<Para> = Vec::new();
    let mut i = 0;
    let src = std::mem::take(paras);
    let texts: Vec<String> = src.iter().map(text).collect();
    while i < src.len() {
        let t = texts[i].trim().to_string();
        // 1) textos bíblicos inseridos: saem do corpo e viram nota ligada à referência do parágrafo
        //    ("Jeremias 52:1, 2"); se a referência já for link (ex.: "Leia Salmo 91:1, 2"), só saem
        if START_TEXT.iter().any(|m| t.starts_with(m)) {
            let mut j = i;
            while j < src.len() && !END_TEXT.iter().any(|m| texts[j].contains(m)) {
                j += 1;
            }
            if j < src.len() {
                let mut body: Vec<Para> = src[i..=j].to_vec();
                let mut marks: Vec<&str> = START_TEXT.to_vec();
                marks.extend(END_TEXT);
                for p in body.iter_mut() {
                    strip_markers(&mut p.1, &marks);
                }
                body.retain(|p| !text(p).trim().is_empty());
                // rótulo de cada versículo: o que vem antes de ": " ("Jeremias 51:6, 7")
                let labels: Vec<String> = body.iter().filter_map(|p| clean(&text(p)).split_once(": ").map(|x| x.0.trim().to_string())).collect();
                if let (Some(first), Some(prev)) = (labels.first().cloned(), out.last_mut()) {
                    let id = format!("rtf-texto-{}", notes.len() + 1);
                    links.push(format!("#{id}"));
                    let li = links.len() as u32;
                    // o rótulo exato; senão "Livro capítulo:" até o próximo ";" ou ")" ("Jeremias 51:6, 7, 36")
                    let mut ok = labels.iter().any(|l| link_text(&mut prev.1, l, li));
                    if !ok {
                        if let Some((bc, _)) = first.rsplit_once(':') {
                            let pt = clean(&text(prev));
                            if let Some(a) = pt.find(&format!("{bc}:")) {
                                let rest = &pt[a..];
                                let end = rest.find([';', ')']).unwrap_or(rest.len());
                                ok = link_text(&mut prev.1, rest[..end].trim_end(), li);
                            }
                        }
                    }
                    if ok {
                        let mut note = vec![(Kind::Para, vec![(first.clone(), true, false, 0u32)])];
                        note.extend(body);
                        notes.push((id, note));
                    } else {
                        links.pop();
                    }
                }
                i = j + 1;
                continue;
            }
        }
        // 2) nota de rodapé: vira nota ligada ao "(*)" do parágrafo anterior que o tem
        if t.starts_with("[Nota]") {
            let mut j = i;
            while j < src.len() && !texts[j].contains("[Fim da nota.]") {
                j += 1;
            }
            if j < src.len() {
                let id = format!("rtf-nota-{}", notes.len() + 1);
                let mut body: Vec<Para> = src[i..=j].to_vec();
                for p in body.iter_mut() {
                    strip_markers(&mut p.1, &["[Nota]", "[Fim da nota.]"]);
                }
                body.retain(|p| !text(p).trim().is_empty());
                links.push(format!("#{id}"));
                let li = links.len() as u32;
                let marker = body.first().map(text).and_then(|s| s.trim().split_whitespace().next().map(|x| x.to_string())).filter(|m| m.starts_with('(') && m.ends_with(')')).unwrap_or("(*)".into());
                let linked = out.iter_mut().rev().take(6).any(|p| link_text(&mut p.1, &marker, li));
                if linked {
                    let mut note = vec![(Kind::Para, vec![(format!("Nota {marker}"), true, false, 0u32)])];
                    note.extend(body);
                    notes.push((id, note));
                    i = j + 1;
                    continue;
                }
                links.pop();
            }
        }
        // 3) trecho de outra publicação: do fim ("[Fim da matéria de referência.]") para trás até o parágrafo que o cita
        if texts[i].contains(END_REF) {
            // trecho = parágrafos já postos em `out` desde a citação
            let mut k = out.len();
            while k > 0 {
                let pt = text(&out[k - 1]);
                let ptt = pt.trim();
                let stop = matches!(out[k - 1].0, Kind::Heading(1..=3))
                    || ptt.starts_with("[Imagem")
                    || (!is_label_para(ptt) && !paren_pub_refs(ptt).is_empty() && !ptt.chars().next().is_some_and(|c| c.is_ascii_digit()));
                if stop {
                    break;
                }
                k -= 1;
            }
            if k > 0 && k < out.len() {
                let region: Vec<Para> = out.drain(k..).collect();
                let anchor_refs = paren_pub_refs(&text(&out[k - 1]));
                // dividir pelos rótulos ("jr 29", "w17.10 23 parágrafos 9 a 10")
                let mut items: Vec<(String, Vec<Para>)> = Vec::new();
                for p in region {
                    let pt = clean(&text(&p)).trim().to_string();
                    if is_label_para(&pt) {
                        items.push((pt, Vec::new()));
                    } else {
                        if items.is_empty() {
                            items.push((anchor_refs.last().cloned().unwrap_or_else(|| "Matéria de referência".into()), Vec::new()));
                        }
                        let mut p = p;
                        strip_markers(&mut p.1, &["[Fim do quadro.]"]);
                        if let Some(rest) = text(&p).trim().strip_prefix("[Quadro]") {
                            p = (Kind::Heading(4), vec![(rest.trim().to_string(), true, false, 0)]);
                        }
                        if !text(&p).trim().is_empty() {
                            items.last_mut().unwrap().1.push(p);
                        }
                    }
                }
                for (label, body) in items {
                    let id = format!("rtf-ref-{}", notes.len() + 1);
                    links.push(format!("#{id}"));
                    let li = links.len() as u32;
                    let anchor = &mut out[k - 1].1;
                    // o rótulo inteiro, ou sem o símbolo ("167 parágrafo 25" em "jr 165 …; 167 parágrafo 25")
                    let short = label.split_once(' ').map(|x| x.1.to_string()).unwrap_or_default();
                    if !link_text(anchor, &label, li) && (short.is_empty() || !link_text(anchor, &short, li)) {
                        anchor.push((format!(" ⟨{label}⟩"), false, false, li));
                    }
                    let mut note = vec![(Kind::Para, vec![(label.clone(), true, false, 0u32)])];
                    note.extend(body);
                    notes.push((id, note));
                }
                i += 1;
                continue;
            }
            i += 1;
            continue;
        }
        // 4) quadros do próprio artigo: "[Quadro] Título" vira subtítulo; "[Fim do quadro.]" sai
        let mut p = src[i].clone();
        if let Some(rest) = t.strip_prefix("[Quadro]") {
            p = (Kind::Heading(4), vec![(rest.trim().to_string(), true, false, 0)]);
        } else if t.contains("[Fim do quadro.]") {
            strip_markers(&mut p.1, &["[Fim do quadro.]"]);
        }
        if !text(&p).trim().is_empty() {
            out.push(p);
        }
        i += 1;
    }
    *paras = out;
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Para {
        (Kind::Para, vec![(s.to_string(), false, false, 0)])
    }

    #[test]
    fn trechos_saem_do_corpo() {
        let mut paras = vec![
            p("Zedequias não fez o que era certo. (Jeremias 52:1, 2; jr\u{a0}29)"),
            p("[Texto inserido:] Jeremias 52:1, 2: Zedequias tinha 21 anos. [Fim do texto.]"),
            p("jr\u{a0}29"),
            p("[Quadro] Zedequias — o último rei"),
            p("Zedequias era um rei medroso. [Fim do quadro.]"),
            p("[Fim da matéria de referência.]"),
            p("Daí a fera (*) acabará com as religiões."),
            p("[Nota] (*) Veja “Perguntas dos Leitores”. [Fim da nota.]"),
            p("[Quadro] Objetivo"),
            p("Ter certeza da proteção. [Fim do quadro.]"),
        ];
        let mut links = Vec::new();
        let notes = fold(&mut paras, &mut links);
        let body: Vec<String> = paras.iter().map(text).collect();
        assert_eq!(body, vec![
            "Zedequias não fez o que era certo. (Jeremias 52:1, 2; jr\u{a0}29)",
            "Daí a fera (*) acabará com as religiões.",
            "Objetivo",
            "Ter certeza da proteção. ",
        ]);
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0].0, "rtf-texto-1");
        assert!(text(&notes[0].1[1]).contains("21 anos"));
        assert_eq!(notes[1].0, "rtf-ref-2");
        let jer: Vec<&Run> = paras[0].1.iter().filter(|r| r.3 != 0).collect();
        assert_eq!(jer[0].0, "Jeremias 52:1, 2");
        assert!(text(&notes[1].1[2]).contains("medroso"));
        // "jr 29" no parágrafo virou link para a nota
        let linked: Vec<&Run> = paras[0].1.iter().filter(|r| r.3 != 0).collect();
        assert_eq!(linked[1].0, "jr\u{a0}29");
        assert_eq!(links[(linked[1].3 - 1) as usize], "#rtf-ref-2");
        let star: Vec<&Run> = paras[1].1.iter().filter(|r| r.3 != 0).collect();
        assert_eq!(star[0].0, "(*)");
    }

    /// Mostra os links de um RTF de verdade (testdata): `cargo test listar_links -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn listar_links() {
        let f = std::env::var("RTF").unwrap_or_else(|_| "testdata/biblioteca-linux/publicacoes/jwpub/mwb_T_202611/texto-202026402.rtf".into());
        let Ok(bytes) = std::fs::read(&f) else { return };
        let d = crate::rtf::to_document("t", &bytes);
        for (i, l) in d.links.iter().enumerate().filter(|(_, l)| l.starts_with("#rtf-")) {
            println!("link {i} {l}");
        }
        println!("notas: {}", d.notes.len());
    }
}

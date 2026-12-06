//! Referências bíblicas no formato impresso.
//!
//! O texto aberto (RTF) que o servidor manda é a versão para leitores de tela e escreve as
//! referências por extenso: "Mateus capítulo 6 versículo 33", "Primeira Pedro capítulo 5
//! versículos 1 a 3", "Salmo 91 versículos 1, 2". As publicações impressas e o app original
//! mostram "Mateus 6:33", "1 Pedro 5:1-3", "Salmo 91:1, 2". Aqui o texto é convertido para
//! o formato impresso sem mexer nos links (que às vezes começam no meio da referência).
//! Separadores do original para português (tabela `BibleCluesInfo` do `mepsunit.db` da versão Windows,
//! LanguageId 5): capítulo:versículo ":", lista ",", intervalo "-", capítulos diferentes ";". Nomes dos livros
//! (`BibleBookName`): "1 Pedro", "2 Crônicas"… e "Salmo" no singular.

use crate::doc::Run;

/// Palavras por idioma (português, inglês, espanhol).
const CHAPTER: [&str; 4] = ["capítulo", "chapter", "capitulo", "cap."];
const CHAPTERS: [&str; 2] = ["capítulos", "chapters"];
const VERSE: [&str; 4] = ["versículo", "versículos", "verse", "verses"];
const RANGE: [&str; 2] = ["a", "to"];
const AND: [&str; 3] = ["e", "and", "y"];
const ORDINALS: [(&str, &str); 14] = [
    ("primeira", "1"),
    ("primeiro", "1"),
    ("segunda", "2"),
    ("segundo", "2"),
    ("terceira", "3"),
    ("terceiro", "3"),
    ("first", "1"),
    ("second", "2"),
    ("third", "3"),
    ("primera", "1"),
    ("primero", "1"),
    ("tercera", "3"),
    ("tercero", "3"),
    ("1.ª", "1"),
];
/// Livros de um só capítulo: "Judas versículo 21" → "Judas 21".
const ONE_CHAPTER: [&str; 6] = ["judas", "obadias", "filêmon", "jude", "obadiah", "philemon"];
/// Livros (português) para "Rute capítulo 2" → "Rute 2" quando não há versículo.
const BOOKS_PT: [&str; 62] = [
    "gênesis", "êxodo", "levítico", "números", "deuteronômio", "josué", "juízes", "rute", "samuel", "reis", "crônicas",
    "esdras", "neemias", "ester", "jó", "salmo", "salmos", "provérbios", "eclesiastes", "salomão", "isaías", "jeremias",
    "lamentações", "ezequiel", "daniel", "oseias", "joel", "amós", "obadias", "jonas", "miqueias", "naum", "habacuque",
    "sofonias", "ageu", "zacarias", "malaquias", "mateus", "marcos", "lucas", "joão", "atos", "romanos", "coríntios",
    "gálatas", "efésios", "filipenses", "colossenses", "tessalonicenses", "timóteo", "tito", "filêmon", "hebreus", "tiago",
    "pedro", "judas", "revelação", "apocalipse", "cânticos", "cântico", "lamentação", "oséias",
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum T {
    Word,
    Num,
    Space,
    Other,
}

struct Tok {
    kind: T,
    start: usize,
    end: usize,
}

fn tokens(s: &str) -> Vec<Tok> {
    let mut out: Vec<Tok> = Vec::new();
    for (i, c) in s.char_indices() {
        let k = if c.is_alphabetic() {
            T::Word
        } else if c.is_ascii_digit() {
            T::Num
        } else if c == ' ' || c == '\u{a0}' {
            T::Space
        } else {
            T::Other
        };
        match out.last_mut() {
            Some(t) if t.kind == k && k != T::Other => t.end = i + c.len_utf8(),
            _ => out.push(Tok { kind: k, start: i, end: i + c.len_utf8() }),
        }
    }
    out
}

struct Ref<'a> {
    s: &'a str,
    t: Vec<Tok>,
}

impl<'a> Ref<'a> {
    fn txt(&self, i: usize) -> &'a str {
        &self.s[self.t[i].start..self.t[i].end]
    }
    fn kind(&self, i: usize) -> Option<T> {
        self.t.get(i).map(|t| t.kind)
    }
    fn is_word(&self, i: usize, set: &[&str]) -> bool {
        self.kind(i) == Some(T::Word) && set.iter().any(|w| self.txt(i).eq_ignore_ascii_case(w) || self.txt(i).to_lowercase() == *w)
    }
    fn is_space(&self, i: usize) -> bool {
        self.kind(i) == Some(T::Space)
    }
    fn is_num(&self, i: usize) -> bool {
        self.kind(i) == Some(T::Num)
    }

    /// Lista de versículos a partir de `j` (um número): "14 a 16", "1, 2", "5, 6, 10 a 12", "21,24 a 26", "5 e 6".
    /// Devolve (índice depois da lista, texto impresso).
    fn verses(&self, mut j: usize) -> Option<(usize, String)> {
        if !self.is_num(j) {
            return None;
        }
        let mut out = String::new();
        loop {
            out.push_str(self.txt(j));
            j += 1;
            // intervalo "N a M"
            if self.is_space(j) && self.is_word(j + 1, &RANGE) && self.is_space(j + 2) && self.is_num(j + 3) {
                out.push('-');
                out.push_str(self.txt(j + 3));
                j += 4;
            }
            // próximo item: ", N" / ",N" / " e N"
            if self.kind(j) == Some(T::Other) && self.txt(j) == "," {
                let k = if self.is_space(j + 1) { j + 2 } else { j + 1 };
                if self.is_num(k) {
                    out.push_str(", ");
                    j = k;
                    continue;
                }
            }
            if self.is_space(j) && self.is_word(j + 1, &AND) && self.is_space(j + 2) && self.is_num(j + 3) {
                out.push_str(", ");
                j += 3;
                continue;
            }
            return Some((j, out));
        }
    }

    /// Troca "Primeira"/"Segundo"… pelo número quando vem logo antes do livro (palavra em `book`).
    fn ordinal_edit(&self, book: usize) -> Option<(usize, usize, String)> {
        if book >= 2 && self.is_space(book - 1) {
            let w = self.txt(book - 2).to_lowercase();
            if let Some((_, n)) = ORDINALS.iter().find(|(o, _)| *o == w) {
                return Some((self.t[book - 2].start, self.t[book - 2].end, n.to_string()));
            }
        }
        None
    }
}

/// Trocas (início, fim, texto novo), em bytes de `s`, em ordem.
pub fn edits(s: &str) -> Vec<(usize, usize, String)> {
    let r = Ref { s, t: tokens(s) };
    let n = r.t.len();
    let mut out: Vec<(usize, usize, String)> = Vec::new();
    let mut i = 0;
    while i < n {
        // "<livro> capítulo N [versículo(s) LISTA]" / "<livro> capítulos N a M"
        if i >= 2 && r.is_space(i - 1) && r.kind(i - 2) == Some(T::Word) && !r.is_word(i - 2, &AND) && r.is_space(i + 1) && r.is_num(i + 2) {
            let book = i - 2;
            let is_book = r.is_word(book, &BOOKS_PT);
            if r.is_word(i, &CHAPTER) {
                let ch = r.txt(i + 2);
                if r.is_space(i + 3) && r.is_word(i + 4, &VERSE) && r.is_space(i + 5) {
                    if let Some((end, vs)) = r.verses(i + 6) {
                        out.extend(r.ordinal_edit(book));
                        out.push((r.t[i - 1].start, r.t[end - 1].end, format!(" {ch}:{vs}")));
                        i = end;
                        continue;
                    }
                }
                if is_book {
                    out.extend(r.ordinal_edit(book));
                    out.push((r.t[i - 1].start, r.t[i + 2].end, format!(" {ch}")));
                    i += 3;
                    continue;
                }
            }
            if is_book && r.is_word(i, &CHAPTERS) {
                if let Some((end, list)) = r.verses(i + 2) {
                    out.extend(r.ordinal_edit(book));
                    out.push((r.t[i - 1].start, r.t[end - 1].end, format!(" {list}")));
                    i = end;
                    continue;
                }
            }
        }
        // outro capítulo do mesmo livro: "…3; capítulo 6 versículo 2" ou "…3 e capítulo 6 versículo 2" → "…3; 6:2"
        // (separador entre capítulos ";" = BibleCluesInfo.NonconsecutiveChapterListSeparator do mepsunit.db, pt)
        if r.is_word(i, &CHAPTER) && i >= 2 && r.is_space(i - 1) && r.is_space(i + 1) && r.is_num(i + 2) && r.is_space(i + 3) && r.is_word(i + 4, &VERSE) && r.is_space(i + 5) {
            let after_list = (r.kind(i - 2) == Some(T::Other) && r.txt(i - 2) == ";") || (r.is_word(i - 2, &AND) && i >= 4 && r.is_space(i - 3) && r.is_num(i - 4));
            if after_list {
                if let Some((end, vs)) = r.verses(i + 6) {
                    let ch = r.txt(i + 2);
                    let from = if r.txt(i - 2) == ";" { r.t[i].start } else { r.t[i - 3].start };
                    let lead = if r.txt(i - 2) == ";" { "" } else { "; " };
                    out.push((from, r.t[end - 1].end, format!("{lead}{ch}:{vs}")));
                    i = end;
                    continue;
                }
            }
        }
        // "Salmo 91 versículo 9" → "Salmo 91:9"; "Judas versículo 21" → "Judas 21"
        if r.is_word(i, &VERSE) && i >= 2 && r.is_space(i - 1) && r.is_space(i + 1) {
            if let Some((end, vs)) = r.verses(i + 2) {
                if r.is_num(i - 2) && i >= 4 && r.is_space(i - 3) && r.kind(i - 4) == Some(T::Word) {
                    out.extend(r.ordinal_edit(i - 4));
                    out.push((r.t[i - 1].start, r.t[end - 1].end, format!(":{vs}")));
                    i = end;
                    continue;
                }
                if r.is_word(i - 2, &ONE_CHAPTER) {
                    out.extend(r.ordinal_edit(i - 2));
                    out.push((r.t[i - 1].start, r.t[end - 1].end, format!(" {vs}")));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Aplica as trocas a um texto inteiro (só usado nos testes).
#[cfg(test)]
pub fn compact(s: &str) -> String {
    let mut out = s.to_string();
    for (a, b, t) in edits(s).into_iter().rev() {
        out.replace_range(a..b, &t);
    }
    out
}

/// Aplica as trocas a um parágrafo dividido em trechos (negrito, itálico, links). O texto novo vai para
/// o trecho com link dentro da referência (o RTF às vezes liga só o fim dela: "versículo 1" + link "7"),
/// assim a referência inteira fica clicável; sem link, para o primeiro trecho. O resto sai dos outros.
pub fn compact_runs(runs: &mut Vec<Run>) {
    let full: String = runs.iter().map(|r| r.0.as_str()).collect();
    let ed = edits(&full);
    if ed.is_empty() {
        return;
    }
    for (a, b, new) in ed.into_iter().rev() {
        let mut pos = 0usize;
        let mut hit: Vec<(usize, usize, usize)> = Vec::new();
        for (k, run) in runs.iter().enumerate() {
            let (rs, re) = (pos, pos + run.0.len());
            pos = re;
            if re > a && rs < b {
                hit.push((k, rs, re));
            }
        }
        let Some(first) = hit.first() else { continue };
        let target = hit.iter().find(|(k, ..)| runs[*k].3 != 0).unwrap_or(first).0;
        for &(k, rs, re) in hit.iter().rev() {
            let (from, to) = (a.max(rs) - rs, b.min(re) - rs);
            runs[k].0.replace_range(from..to, if k == target { new.as_str() } else { "" });
        }
    }
    runs.retain(|r| !r.0.is_empty());
}

#[cfg(test)]
mod tests {
    use super::compact;

    #[test]
    fn formato_impresso() {
        assert_eq!(compact("Mateus capítulo 6 versículo 33"), "Mateus 6:33");
        assert_eq!(compact("(Ezequiel capítulo 38 versículos 14 a 16)"), "(Ezequiel 38:14-16)");
        assert_eq!(compact("Leia Primeira Pedro capítulo 5 versículos 1 a 3."), "Leia 1 Pedro 5:1-3.");
        assert_eq!(compact("Salmo 91 versículos 1, 2: Quem"), "Salmo 91:1, 2: Quem");
        assert_eq!(compact("Salmo 106 versículos 21,24 a 26"), "Salmo 106:21, 24-26");
        assert_eq!(compact("Segundo Crônicas capítulo 20 versículos 5, 6, 10 a 12"), "2 Crônicas 20:5, 6, 10-12");
        assert_eq!(compact("Isaías capítulo 32 versículo 2 e Primeira Pedro capítulo 5 versículos 1 a 3"), "Isaías 32:2 e 1 Pedro 5:1-3");
        assert_eq!(compact("Salmo 106 versículo 7 e a nota"), "Salmo 106:7 e a nota");
        assert_eq!(compact("Rute capítulo 2"), "Rute 2");
        assert_eq!(compact("Judas versículo 21"), "Judas 21");
        assert_eq!(compact("Mateus capítulos 5 a 7"), "Mateus 5-7");
        assert_eq!(compact("Mateus capítulo 5 versículo 3; capítulo 6 versículo 2"), "Mateus 5:3; 6:2");
        assert_eq!(compact("Mateus capítulo 5 versículo 3 e capítulo 6 versículo 2"), "Mateus 5:3; 6:2");
        // frases comuns não mudam
        assert_eq!(compact("Nos versículos seguintes, o salmista"), "Nos versículos seguintes, o salmista");
        assert_eq!(compact("no capítulo 3 deste livro"), "no capítulo 3 deste livro");
        assert_eq!(compact("Ouvir este capítulo"), "Ouvir este capítulo");
    }

    #[test]
    fn trechos_com_link_no_meio() {
        let mut runs = vec![
            ("Veja Apocalipse capítulo 17 versículo 1".to_string(), false, false, 0),
            ("7".to_string(), false, false, 3),
            (" e mais.".to_string(), false, false, 0),
        ];
        super::compact_runs(&mut runs);
        let all: String = runs.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(all, "Veja Apocalipse 17:17 e mais.");
        // a referência fica no trecho com link
        assert_eq!(runs[1].0, " 17:17");
        assert_eq!(runs[1].3, 3);
    }
}

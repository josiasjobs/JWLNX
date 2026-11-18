//! O catálogo de publicações (mesmo arquivo catalog.db que o app original baixa).

use rusqlite::{Connection, OpenFlags, params};
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct PubRow {
    pub symbol: String,
    pub key_symbol: String,
    pub title: String,
    pub short_title: String,
    pub issue_title: String,
    pub year: i64,
    pub issue: i64,
    pub kind: i64,
    /// tamanho do arquivo da publicação (bytes)
    pub size: i64,
    /// quando entrou no catálogo (AAAA-MM-DD...)
    pub cataloged: String,
    /// caminho da miniatura quadrada no servidor do catálogo (ImageAsset.NameFragment)
    pub image: Option<String>,
}

impl PubRow {
    /// O nome usado nos servidores e a edição (AAAAMM) quando for revista.
    pub fn api_pub(&self) -> (String, Option<i64>) {
        if self.issue > 0 {
            (self.key_symbol.clone(), Some(self.issue / 100))
        } else {
            (self.symbol.clone(), None)
        }
    }
    /// Nome do tipo, como os grupos da Biblioteca.
    pub fn kind_name(&self) -> &'static str {
        kind_name(self.kind)
    }

    /// Endereço da miniatura (ou vazio).
    pub fn image_url(&self) -> String {
        self.image.as_deref().map(crate::images::Images::catalog_url).unwrap_or_default()
    }

    pub fn display(&self) -> String {
        if !self.issue_title.is_empty() {
            self.issue_title.clone()
        } else {
            self.title.clone()
        }
    }
}

/// Categorias da tela Publicações (PublicationTypeId observado no catálogo).
pub const CATEGORIES: [(i64, &str); 6] = [
    (1, "Bíblias"),
    (2, "Livros"),
    (4, "Brochuras"),
    (14, "Revistas"),
    (10, "Folhetos e convites"),
    (17, "Programas e formulários"),
];

pub fn kind_name(kind: i64) -> &'static str {
    match kind {
        1 => "Bíblias",
        2 => "Livros",
        4 => "Brochuras e Livretos",
        10 => "Folhetos e Convites",
        14 => "Revistas",
        17 => "Programas e Formulários",
        _ => "Publicações",
    }
}

/// Listas fixas do catálogo (CuratedAsset.ListType): 0 = publicações usadas nas reuniões,
/// 2 = Kit de Ensino (consulta "AND pub.MepsLanguageId = ? AND ca.ListType = ?" no JWLibrary.dll).
pub const LIST_MEETINGS: i64 = 0;

/// Janela das Novidades: entradas do catálogo dos últimos 45 dias (JWLibrary.dll, texto em 0x184bccd88).
pub const WHATS_NEW_DAYS: i64 = 45;
pub const LIST_TEACHING_TOOLBOX: i64 = 2;

/// Classes da tabela DatedText (org.jw.meps.common.unit.DocumentClassification).
pub const CLASS_DAILY_TEXT: i64 = 4; // DailyText(4)
pub const CLASS_WATCHTOWER_TOC: i64 = 68; // WatchtowerTOC(68): A Sentinela de estudo
pub const CLASS_MEETING_SCHEDULE: i64 = 106; // CongMeetingSchedule(106): apostila

pub struct Catalog {
    conn: Connection,
}

impl Catalog {
    pub fn open(path: &Path) -> Option<Self> {
        if !path.exists() {
            return None;
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        // conferir que é mesmo um catálogo
        conn.query_row("SELECT count(*) FROM Publication", [], |r| r.get::<_, i64>(0)).ok()?;
        Some(Self { conn })
    }

    fn rows(&self, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Vec<PubRow> {
        let mut out = Vec::new();
        let Ok(mut st) = self.conn.prepare(sql) else { return out };
        let it = st.query_map(p, |r| {
            Ok(PubRow {
                symbol: r.get(0)?,
                key_symbol: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                title: r.get(2)?,
                short_title: r.get(3)?,
                issue_title: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                year: r.get(5)?,
                issue: r.get(6)?,
                kind: r.get(7)?,
                size: r.get::<_, Option<i64>>(8)?.unwrap_or(0),
                cataloged: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                image: r.get::<_, Option<String>>(10)?,
            })
        });
        if let Ok(it) = it {
            out.extend(it.flatten());
        }
        out
    }

    /// Colunas comuns. A miniatura segue a consulta de imagens do original (JWLibrary.dll):
    /// ImageAsset ligado ao PublicationAsset, sem `generic_tile`, `km_tile` nem capas `_cvr.`;
    /// aqui fica a quadrada (`sqr`) mais perto de 270 px.
    const COLS: &'static str = "p.Symbol, p.KeySymbol, p.Title, p.ShortTitle, p.IssueTitle, p.Year, p.IssueTagNumber, p.PublicationTypeId,
        a.Size, a.CatalogedOn,
        (SELECT i.NameFragment FROM ImageAsset i JOIN PublicationAssetImageMap m ON m.ImageAssetId = i.Id
          WHERE m.PublicationAssetId = a.Id AND i.NameFragment NOT LIKE '%generic_tile%' AND i.NameFragment NOT LIKE '%km_tile%'
            AND i.NameFragment NOT LIKE '%_cvr.%' AND i.NameFragment LIKE '%sqr%'
          ORDER BY ABS(i.Width - 270) LIMIT 1)";
    /// Só publicações liberadas, como no original ("AND pub.Reserved <= 1").
    const FROM: &'static str = "FROM Publication p LEFT JOIN PublicationAsset a ON a.PublicationId = p.Id WHERE p.Reserved <= 1";

    /// Lista por tipo, com o filtro do original (JWLibrary.dll função 0x1867dbeb0, texto 0x184bcdeb0):
    /// `pub.Reserved <= 1 AND pub.PublicationTypeId = ? AND pub.MepsLanguageId = ?
    ///  AND (asset.GenerallyAvailableDate IS NULL OR asset.GenerallyAvailableDate <= date('now'))`.
    /// O original não põe ORDER BY nessa consulta; a ordem (título; revistas da mais nova) é deste app.
    pub fn by_type(&self, meps: i64, kind: i64) -> Vec<PubRow> {
        let order = if kind == 14 { "p.IssueTagNumber DESC" } else { "p.Title COLLATE NOCASE" };
        let sql = format!(
            "SELECT {} {} AND p.MepsLanguageId=?1 AND p.PublicationTypeId=?2
             AND (a.GenerallyAvailableDate IS NULL OR a.GenerallyAvailableDate <= date('now')) ORDER BY {order} LIMIT 2000",
            Self::COLS,
            Self::FROM
        );
        self.rows(&sql, params![meps, kind])
    }

    pub fn search(&self, meps: i64, q: &str) -> Vec<PubRow> {
        let like = format!("%{}%", q.trim());
        let sql = format!(
            "SELECT {} {} AND p.MepsLanguageId=?1 AND (p.Title LIKE ?2 OR p.IssueTitle LIKE ?2 OR p.Symbol LIKE ?2) ORDER BY p.PublicationTypeId, p.Title LIMIT 300",
            Self::COLS,
            Self::FROM
        );
        self.rows(&sql, params![meps, like])
    }

    /// Lista fixa do catálogo (Kit de Ensino, publicações das reuniões), na ordem do catálogo.
    pub fn curated(&self, meps: i64, list_type: i64) -> Vec<PubRow> {
        let sql = format!(
            "SELECT {} {} AND p.MepsLanguageId=?1 AND a.Id IN (SELECT PublicationAssetId FROM CuratedAsset WHERE ListType=?2)
             ORDER BY (SELECT MIN(SortOrder) FROM CuratedAsset ca WHERE ca.PublicationAssetId = a.Id AND ca.ListType=?2) LIMIT 200",
            Self::COLS,
            Self::FROM
        );
        self.rows(&sql, params![meps, list_type])
    }

    /// Novidades, com o filtro do original (JWLibrary.dll, função 0x1867da5b0, texto em 0x184bccd88):
    /// `AND pub.MepsLanguageId IN (…) AND asset.GenerallyAvailableDate IS NULL
    ///  AND asset.CatalogedOn >= date('now', '-45 days')`.
    /// A consulta do original não tem ORDER BY (a cláusula de ordem passada ao montador 0x1867d9cf0 é nula);
    /// aqui a lista é mostrada da mais recente para a mais antiga, como aparece no vídeo do original.
    pub fn whats_new(&self, meps: i64, limit: i64) -> Vec<PubRow> {
        let sql = format!(
            "SELECT {} {} AND p.MepsLanguageId IN (?1) AND a.GenerallyAvailableDate IS NULL
             AND a.CatalogedOn >= date('now', '-{WHATS_NEW_DAYS} days')
             ORDER BY a.CatalogedOn DESC LIMIT ?2",
            Self::COLS,
            Self::FROM
        );
        self.rows(&sql, params![meps, limit])
    }

    /// Edição em vigor numa data, como o original (Catalog: "WHERE dt.Start <= ? AND dt.End >= ? AND dt.Class = ?").
    /// Devolve (IssueTagNumber, primeiro dia da edição).
    pub fn dated(&self, meps: i64, class: i64, key_symbol: &str, date: &str) -> Option<(i64, String)> {
        self.conn
            .query_row(
                "SELECT p.IssueTagNumber, dt.Start FROM DatedText dt JOIN Publication p ON p.Id = dt.PublicationId
                 WHERE p.MepsLanguageId = ?1 AND dt.Class = ?2 AND p.KeySymbol = ?3 AND dt.Start <= ?4 AND dt.End >= ?4
                 ORDER BY dt.Start DESC LIMIT 1",
                params![meps, class, key_symbol, date],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok()
    }

    /// Publicação que contém um documento (tabela PublicationDocument do catálogo).
    pub fn by_docid(&self, meps: i64, docid: i64) -> Option<PubRow> {
        let sql = format!(
            "SELECT {} {} AND p.MepsLanguageId=?1 AND p.Id IN (SELECT PublicationId FROM PublicationDocument WHERE DocumentId=?2) ORDER BY p.IssueTagNumber DESC LIMIT 1",
            Self::COLS,
            Self::FROM
        );
        self.rows(&sql, params![meps, docid]).into_iter().next()
    }

    /// Miniatura de uma publicação já conhecida (símbolo + edição AAAAMM ou 0).
    pub fn thumb_for(&self, meps: i64, sym: &str, issue_yyyymm: i64) -> Option<String> {
        let sql = format!(
            "SELECT {} {} AND p.MepsLanguageId=?1 AND (p.Symbol=?2 OR p.KeySymbol=?2) AND (?3 = 0 OR p.IssueTagNumber=?3 * 100) ORDER BY p.IssueTagNumber DESC LIMIT 1",
            Self::COLS,
            Self::FROM
        );
        self.rows(&sql, params![meps, sym, issue_yyyymm]).into_iter().next().map(|r| r.image_url()).filter(|u| !u.is_empty())
    }

    pub fn count(&self, meps: i64) -> i64 {
        self.conn
            .query_row("SELECT count(*) FROM Publication WHERE MepsLanguageId=?1", params![meps], |r| r.get(0))
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    /// Baixa o catálogo real para a pasta de teste e confere as consultas (usa a internet).
    #[test]
    #[ignore]
    fn catalogo_online() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/biblioteca-linux/catalog.db");
        if !p.exists() {
            crate::net::update_catalog(&p, &|_, _| {}).unwrap();
        }
        let c = super::Catalog::open(&p).expect("catálogo");
        let livros = c.by_type(5, 2);
        let revistas = c.by_type(5, 14);
        println!("pt: {} pubs, {} livros, {} revistas", c.count(5), livros.len(), revistas.len());
        println!("{:?}", livros.iter().take(3).map(|r| (r.symbol.clone(), r.title.clone())).collect::<Vec<_>>());
        println!("{:?}", revistas.iter().take(2).map(|r| (r.api_pub(), r.display())).collect::<Vec<_>>());
        assert!(!livros.is_empty());
        // datas reais do catálogo (classe 106 = apostila, 68 = A Sentinela de estudo)
        assert_eq!(c.dated(5, super::CLASS_MEETING_SCHEDULE, "mwb", "2026-11-09").map(|x| x.0), Some(20261100));
        assert_eq!(c.dated(5, super::CLASS_WATCHTOWER_TOC, "w", "2026-08-31"), Some((20260600, "2026-08-10".to_string())));
        let s = c.search(5, "Feliz");
        println!("busca: {:?}", s.iter().take(3).map(|r| r.symbol.clone()).collect::<Vec<_>>());
    }

    #[test]
    #[ignore]
    fn livro_epub() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/biblioteca-linux/publicacoes/T");
        let p = dir.join("lff.epub");
        if !p.exists() {
            let l = crate::net::pub_links("T", "lff", None, "EPUB").unwrap();
            crate::net::download(&l.main("EPUB").unwrap().url, &p, &|_, _| {}).unwrap();
        }
        let ep = crate::epub::Epub::open(&p).unwrap();
        println!("{} | índice: {} | páginas: {}", ep.title, ep.toc.len(), ep.spine.len());
        for t in ep.toc.iter().take(6) {
            println!("  {}{}", "  ".repeat(t.depth), t.title);
        }
        let d = ep.document(&ep.toc[3].href);
        println!("{} blocos, doc {:?}: {}", d.blocks.len(), d.doc_id, d.blocks.first().map(|b| b.text()).unwrap_or_default());
        assert!(!ep.is_bible());
    }
}

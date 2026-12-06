//! Notas, marcações, favoritos e etiquetas, no mesmo formato de banco (esquema 16) que o app
//! do celular usa, para que o backup (.jwlibrary) funcione nos dois sentidos.

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: i64 = 16;
pub const BOOKMARK_SLOTS: usize = 10;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS LastModified(LastModified TEXT NOT NULL);
INSERT INTO LastModified(LastModified) SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now') WHERE NOT EXISTS (SELECT 1 FROM LastModified);
CREATE TABLE IF NOT EXISTS Location(
  LocationId INTEGER NOT NULL PRIMARY KEY, BookNumber INTEGER, ChapterNumber INTEGER, DocumentId INTEGER,
  Track INTEGER, IssueTagNumber INTEGER NOT NULL DEFAULT 0, KeySymbol TEXT, MepsLanguage INTEGER,
  Type INTEGER NOT NULL, Title TEXT, Specialty TEXT, Edition TEXT,
  UNIQUE(BookNumber, ChapterNumber, KeySymbol, MepsLanguage, Type));
CREATE TABLE IF NOT EXISTS UserMark(
  UserMarkId INTEGER NOT NULL PRIMARY KEY, ColorIndex INTEGER NOT NULL, LocationId INTEGER NOT NULL,
  StyleIndex INTEGER NOT NULL, UserMarkGuid TEXT NOT NULL UNIQUE, Version INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS BlockRange(
  BlockRangeId INTEGER NOT NULL PRIMARY KEY, BlockType INTEGER NOT NULL, Identifier INTEGER NOT NULL,
  StartToken INTEGER, EndToken INTEGER, UserMarkId INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS Bookmark(
  BookmarkId INTEGER NOT NULL PRIMARY KEY, LocationId INTEGER NOT NULL, PublicationLocationId INTEGER NOT NULL,
  Slot INTEGER NOT NULL, Title TEXT NOT NULL, Snippet TEXT, BlockType INTEGER NOT NULL DEFAULT 0, BlockIdentifier INTEGER,
  CONSTRAINT PublicationLocationId_Slot UNIQUE (PublicationLocationId, Slot));
CREATE TABLE IF NOT EXISTS Note(
  NoteId INTEGER NOT NULL PRIMARY KEY, Guid TEXT NOT NULL UNIQUE, UserMarkId INTEGER, LocationId INTEGER,
  Title TEXT, Content TEXT,
  LastModified TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%SZ','now')),
  Created TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%SZ','now')),
  BlockType INTEGER NOT NULL DEFAULT 0, BlockIdentifier INTEGER);
CREATE TABLE IF NOT EXISTS Tag(TagId INTEGER NOT NULL PRIMARY KEY, Type INTEGER NOT NULL, Name TEXT NOT NULL, UNIQUE(Type, Name));
CREATE TABLE IF NOT EXISTS TagMap(
  TagMapId INTEGER NOT NULL PRIMARY KEY, PlaylistItemId INTEGER, LocationId INTEGER, NoteId INTEGER,
  TagId INTEGER NOT NULL, Position INTEGER NOT NULL,
  CONSTRAINT TagId_Position UNIQUE(TagId, Position), CONSTRAINT TagId_NoteId UNIQUE(TagId, NoteId),
  CONSTRAINT TagId_LocationId UNIQUE(TagId, LocationId), CONSTRAINT TagId_PlaylistItemId UNIQUE(TagId, PlaylistItemId));
CREATE TABLE IF NOT EXISTS InputField(LocationId INTEGER NOT NULL, TextTag TEXT NOT NULL, Value TEXT NOT NULL,
  CONSTRAINT LocationId_TextTag PRIMARY KEY (LocationId, TextTag));
CREATE TABLE IF NOT EXISTS IndependentMedia(IndependentMediaId INTEGER NOT NULL PRIMARY KEY, OriginalFilename TEXT NOT NULL,
  FilePath TEXT NOT NULL UNIQUE, MimeType TEXT NOT NULL, Hash TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS PlaylistItemAccuracy(PlaylistItemAccuracyId INTEGER NOT NULL PRIMARY KEY, Description TEXT NOT NULL UNIQUE);
INSERT OR IGNORE INTO PlaylistItemAccuracy VALUES (1,'Accurate'),(2,'NeedsUserVerification');
CREATE TABLE IF NOT EXISTS PlaylistItem(PlaylistItemId INTEGER NOT NULL PRIMARY KEY, Label TEXT NOT NULL,
  StartTrimOffsetTicks INTEGER, EndTrimOffsetTicks INTEGER, Accuracy INTEGER NOT NULL, EndAction INTEGER NOT NULL, ThumbnailFilePath TEXT);
CREATE TABLE IF NOT EXISTS PlaylistItemIndependentMediaMap(PlaylistItemId INTEGER NOT NULL, IndependentMediaId INTEGER NOT NULL,
  DurationTicks INTEGER NOT NULL, PRIMARY KEY(PlaylistItemId, IndependentMediaId)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS PlaylistItemLocationMap(PlaylistItemId INTEGER NOT NULL, LocationId INTEGER NOT NULL,
  MajorMultimediaType INTEGER NOT NULL, BaseDurationTicks INTEGER, PRIMARY KEY(PlaylistItemId, LocationId)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS PlaylistItemMarker(PlaylistItemMarkerId INTEGER NOT NULL PRIMARY KEY, PlaylistItemId INTEGER NOT NULL,
  Label TEXT NOT NULL, StartTimeTicks INTEGER NOT NULL, DurationTicks INTEGER NOT NULL, EndTransitionDurationTicks INTEGER NOT NULL,
  UNIQUE(PlaylistItemId, StartTimeTicks));
CREATE TABLE IF NOT EXISTS PlaylistItemMarkerBibleVerseMap(PlaylistItemMarkerId INTEGER NOT NULL, VerseId INTEGER NOT NULL,
  PRIMARY KEY(PlaylistItemMarkerId, VerseId)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS PlaylistItemMarkerParagraphMap(PlaylistItemMarkerId INTEGER NOT NULL, MepsDocumentId INTEGER NOT NULL,
  ParagraphIndex INTEGER NOT NULL, MarkerIndexWithinParagraph INTEGER NOT NULL,
  PRIMARY KEY(PlaylistItemMarkerId, MepsDocumentId, ParagraphIndex, MarkerIndexWithinParagraph)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS IX_BlockRange_UserMarkId ON BlockRange(UserMarkId);
CREATE INDEX IF NOT EXISTS IX_UserMark_LocationId ON UserMark(LocationId);
CREATE INDEX IF NOT EXISTS IX_Note_LocationId_BlockIdentifier ON Note(LocationId, BlockIdentifier);
CREATE INDEX IF NOT EXISTS IX_TagMap_TagId ON TagMap(TagId);
"#;

/// Onde fica um texto: capítulo da Bíblia, documento de uma publicação, ou a publicação inteira.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loc {
    pub key_symbol: String,
    pub meps: i64,
    pub issue: i64,
    pub book: Option<i64>,
    pub chapter: Option<i64>,
    pub doc_id: Option<i64>,
    pub track: Option<i64>,
    /// 0 = documento ou capítulo; 1 = a publicação inteira (favoritos, favoritos numerados)
    pub kind: i64,
    pub title: String,
}

/// Um trecho marcado (BlockRange) com a cor da sua marcação (UserMark).
#[derive(Clone, Debug)]
pub struct MarkRange {
    pub range_id: i64,
    pub mark_id: i64,
    pub color: i64,
    pub unit: u32,
    /// primeira e última palavra (0 = a primeira); None = desde o começo / até o fim
    pub start: Option<i64>,
    pub end: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub content: String,
    pub block: Option<i64>,
    pub modified: String,
    pub where_title: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Bookmark {
    pub slot: i64,
    pub title: String,
    pub snippet: String,
    pub loc_id: i64,
    pub block: Option<i64>,
}

pub struct UserData {
    pub conn: Connection,
    pub path: PathBuf,
}

fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn guid() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl UserData {
    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap_or(0);
        if v == 0 {
            let _ = conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"));
        }
        Ok(Self { conn, path: path.to_path_buf() })
    }

    fn touch(&self) {
        let _ = self.conn.execute("UPDATE LastModified SET LastModified=?1", params![now()]);
    }

    pub fn last_modified(&self) -> String {
        self.conn
            .query_row("SELECT LastModified FROM LastModified", [], |r| r.get(0))
            .unwrap_or_else(|_| now())
    }

    pub fn find_location(&self, l: &Loc) -> Option<i64> {
        let sql = "SELECT LocationId FROM Location WHERE Type=?1 AND IFNULL(KeySymbol,'')=?2 AND IFNULL(MepsLanguage,-1)=?3
                   AND IssueTagNumber=?4 AND IFNULL(BookNumber,0)=?5 AND IFNULL(ChapterNumber,0)=?6
                   AND IFNULL(DocumentId,0)=?7 AND IFNULL(Track,-1)=?8 LIMIT 1";
        self.conn
            .query_row(
                sql,
                params![
                    l.kind,
                    l.key_symbol,
                    l.meps,
                    l.issue,
                    l.book.unwrap_or(0),
                    l.chapter.unwrap_or(0),
                    l.doc_id.unwrap_or(0),
                    l.track.unwrap_or(-1)
                ],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn location(&self, l: &Loc) -> i64 {
        if let Some(id) = self.find_location(l) {
            return id;
        }
        let _ = self.conn.execute(
            "INSERT INTO Location(BookNumber, ChapterNumber, DocumentId, Track, IssueTagNumber, KeySymbol, MepsLanguage, Type, Title)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![l.book, l.chapter, l.doc_id, l.track, l.issue, l.key_symbol, l.meps, l.kind, l.title],
        );
        self.conn.last_insert_rowid()
    }

    /// Marcações de um texto: unidade (versículo/parágrafo) → cor (1..6) (só usado nos testes).
    #[cfg(test)]
    pub fn marks(&self, l: &Loc, block_type: i64) -> HashMap<u32, i64> {
        let mut out = HashMap::new();
        let Some(loc) = self.find_location(l) else { return out };
        if let Ok(mut st) = self.conn.prepare(
            "SELECT b.Identifier, u.ColorIndex FROM UserMark u JOIN BlockRange b ON b.UserMarkId=u.UserMarkId
             WHERE u.LocationId=?1 AND b.BlockType=?2",
        ) {
            if let Ok(rows) = st.query_map(params![loc, block_type], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))) {
                for (u, c) in rows.flatten() {
                    out.insert(u as u32, c);
                }
            }
        }
        out
    }

    /// Marcações de um texto, trecho por trecho: cada BlockRange com a cor do seu UserMark.
    /// StartToken/EndToken NULL = a unidade inteira (`isEncompassingWholeBlock` no leitor do original).
    pub fn mark_ranges(&self, l: &Loc, block_type: i64) -> Vec<MarkRange> {
        let Some(loc) = self.find_location(l) else { return Vec::new() };
        self.conn
            .prepare(
                "SELECT b.BlockRangeId, u.UserMarkId, u.ColorIndex, b.Identifier, b.StartToken, b.EndToken
                 FROM UserMark u JOIN BlockRange b ON b.UserMarkId=u.UserMarkId
                 WHERE u.LocationId=?1 AND b.BlockType=?2 ORDER BY u.UserMarkId",
            )
            .and_then(|mut st| {
                st.query_map(params![loc, block_type], |r| {
                    Ok(MarkRange { range_id: r.get(0)?, mark_id: r.get(1)?, color: r.get(2)?, unit: r.get::<_, i64>(3)? as u32, start: r.get(4)?, end: r.get(5)? })
                })
                .map(|it| it.flatten().collect())
            })
            .unwrap_or_default()
    }

    /// Pinta (`color` Some) ou apaga (`None`) palavras: para cada (unidade, primeira, última, última palavra da
    /// unidade). As marcações que já cobriam essas palavras são aparadas (ou divididas em duas), como quando
    /// se marca por cima no app original; depois uma marcação nova cobre tudo o que foi pedido.
    pub fn paint_marks(&self, l: &Loc, block_type: i64, ranges: &[(u32, i64, i64, i64)], color: Option<i64>) {
        let loc = match color {
            Some(_) => self.location(l),
            None => match self.find_location(l) {
                Some(x) => x,
                None => return,
            },
        };
        for &(unit, s, e, last) in ranges {
            let rows: Vec<(i64, i64, i64, Option<i64>, Option<i64>)> = self
                .conn
                .prepare(
                    "SELECT b.BlockRangeId, u.UserMarkId, u.ColorIndex, b.StartToken, b.EndToken
                     FROM UserMark u JOIN BlockRange b ON b.UserMarkId=u.UserMarkId
                     WHERE u.LocationId=?1 AND b.BlockType=?2 AND b.Identifier=?3",
                )
                .and_then(|mut st| {
                    st.query_map(params![loc, block_type, unit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                        .map(|it| it.flatten().collect())
                })
                .unwrap_or_default();
            for (rid, _mid, col, rs, re) in rows {
                let (es, ee) = (rs.unwrap_or(0), re.unwrap_or(last));
                if ee < s || es > e {
                    continue;
                }
                let left = (es < s).then_some((es, s - 1));
                let right = (ee > e).then_some((e + 1, ee));
                match (left, right) {
                    (None, None) => {
                        let _ = self.conn.execute("DELETE FROM BlockRange WHERE BlockRangeId=?1", params![rid]);
                    }
                    (Some((a, b)), r) => {
                        let _ = self.conn.execute("UPDATE BlockRange SET StartToken=?1, EndToken=?2 WHERE BlockRangeId=?3", params![a, b, rid]);
                        if let Some((a, b)) = r {
                            // o pedaço da direita vira outra marcação da mesma cor
                            let _ = self.conn.execute(
                                "INSERT INTO UserMark(ColorIndex, LocationId, StyleIndex, UserMarkGuid, Version) VALUES (?1,?2,0,?3,1)",
                                params![col, loc, guid()],
                            );
                            let um = self.conn.last_insert_rowid();
                            let _ = self.conn.execute(
                                "INSERT INTO BlockRange(BlockType, Identifier, StartToken, EndToken, UserMarkId) VALUES (?1,?2,?3,?4,?5)",
                                params![block_type, unit as i64, a, b, um],
                            );
                        }
                    }
                    (None, Some((a, b))) => {
                        let _ = self.conn.execute("UPDATE BlockRange SET StartToken=?1, EndToken=?2 WHERE BlockRangeId=?3", params![a, b, rid]);
                    }
                }
            }
        }
        if let Some(c) = color {
            let _ = self.conn.execute(
                "INSERT INTO UserMark(ColorIndex, LocationId, StyleIndex, UserMarkGuid, Version) VALUES (?1,?2,0,?3,1)",
                params![c, loc, guid()],
            );
            let um = self.conn.last_insert_rowid();
            for &(unit, s, e, _) in ranges {
                let _ = self.conn.execute(
                    "INSERT INTO BlockRange(BlockType, Identifier, StartToken, EndToken, UserMarkId) VALUES (?1,?2,?3,?4,?5)",
                    params![block_type, unit as i64, s, e, um],
                );
            }
        }
        // marcações que ficaram sem nenhum trecho
        let _ = self.conn.execute(
            "UPDATE Note SET UserMarkId=NULL WHERE UserMarkId IN (SELECT UserMarkId FROM UserMark WHERE LocationId=?1 AND UserMarkId NOT IN (SELECT UserMarkId FROM BlockRange))",
            params![loc],
        );
        let _ = self.conn.execute(
            "DELETE FROM UserMark WHERE LocationId=?1 AND UserMarkId NOT IN (SELECT UserMarkId FROM BlockRange)",
            params![loc],
        );
        self.touch();
    }

    /// Troca a cor de uma marcação inteira (`SET_USER_MARK_COLOR` no leitor do original).
    pub fn set_mark_color(&self, mark_id: i64, color: i64) {
        let _ = self.conn.execute("UPDATE UserMark SET ColorIndex=?1 WHERE UserMarkId=?2", params![color, mark_id]);
        self.touch();
    }

    /// Apaga uma marcação inteira, com todos os seus trechos (`REMOVE_USER_MARK` no leitor do original).
    pub fn delete_mark(&self, mark_id: i64) {
        let _ = self.conn.execute("DELETE FROM BlockRange WHERE UserMarkId=?1", params![mark_id]);
        let _ = self.conn.execute("UPDATE Note SET UserMarkId=NULL WHERE UserMarkId=?1", params![mark_id]);
        let _ = self.conn.execute("DELETE FROM UserMark WHERE UserMarkId=?1", params![mark_id]);
        self.touch();
    }

    #[cfg(test)]
    pub fn set_mark(&self, l: &Loc, block_type: i64, unit: u32, color: i64, words: i64) {
        let loc = self.location(l);
        self.clear_mark_inner(loc, block_type, unit);
        let _ = self.conn.execute(
            "INSERT INTO UserMark(ColorIndex, LocationId, StyleIndex, UserMarkGuid, Version) VALUES (?1,?2,0,?3,1)",
            params![color, loc, guid()],
        );
        let um = self.conn.last_insert_rowid();
        // Bloco inteiro = sem posição inicial/final (isEncompassingWholeBlock no leitor original).
        let _ = words;
        let _ = self.conn.execute(
            "INSERT INTO BlockRange(BlockType, Identifier, StartToken, EndToken, UserMarkId) VALUES (?1,?2,NULL,NULL,?3)",
            params![block_type, unit as i64, um],
        );
        self.touch();
    }

    fn clear_mark_inner(&self, loc: i64, block_type: i64, unit: u32) {
        let ids: Vec<i64> = self
            .conn
            .prepare(
                "SELECT u.UserMarkId FROM UserMark u JOIN BlockRange b ON b.UserMarkId=u.UserMarkId
                 WHERE u.LocationId=?1 AND b.BlockType=?2 AND b.Identifier=?3",
            )
            .and_then(|mut st| {
                st.query_map(params![loc, block_type, unit as i64], |r| r.get(0))
                    .map(|it| it.flatten().collect())
            })
            .unwrap_or_default();
        for id in ids {
            let _ = self.conn.execute("DELETE FROM BlockRange WHERE UserMarkId=?1", params![id]);
            let _ = self.conn.execute("UPDATE Note SET UserMarkId=NULL WHERE UserMarkId=?1", params![id]);
            let _ = self.conn.execute("DELETE FROM UserMark WHERE UserMarkId=?1", params![id]);
        }
    }

    pub fn clear_mark(&self, l: &Loc, block_type: i64, unit: u32) {
        if let Some(loc) = self.find_location(l) {
            self.clear_mark_inner(loc, block_type, unit);
            self.touch();
        }
    }

    fn note_rows(&self, where_sql: &str, p: &[&dyn rusqlite::ToSql]) -> Vec<Note> {
        let sql = format!(
            "SELECT n.NoteId, IFNULL(n.Title,''), IFNULL(n.Content,''), n.BlockIdentifier, n.LastModified,
                    IFNULL(l.Title, IFNULL(l.KeySymbol,''))
             FROM Note n LEFT JOIN Location l ON l.LocationId=n.LocationId {where_sql} ORDER BY n.LastModified DESC"
        );
        let mut out: Vec<Note> = Vec::new();
        if let Ok(mut st) = self.conn.prepare(&sql) {
            if let Ok(rows) = st.query_map(p, |r| {
                Ok(Note {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    content: r.get(2)?,
                    block: r.get(3)?,
                    modified: r.get(4)?,
                    where_title: r.get(5)?,
                    tags: Vec::new(),
                })
            }) {
                out.extend(rows.flatten());
            }
        }
        for n in &mut out {
            n.tags = self.note_tags(n.id);
        }
        out
    }

    pub fn notes_for(&self, l: &Loc) -> Vec<Note> {
        match self.find_location(l) {
            Some(loc) => self.note_rows("WHERE n.LocationId=?1", params![loc]),
            None => Vec::new(),
        }
    }

    pub fn all_notes(&self, query: &str, tag: Option<i64>) -> Vec<Note> {
        let like = format!("%{}%", query.trim());
        match tag {
            Some(t) => self.note_rows(
                "WHERE (n.Title LIKE ?1 OR n.Content LIKE ?1) AND n.NoteId IN (SELECT NoteId FROM TagMap WHERE TagId=?2)",
                params![like, t],
            ),
            None => self.note_rows("WHERE (IFNULL(n.Title,'') LIKE ?1 OR IFNULL(n.Content,'') LIKE ?1)", params![like]),
        }
    }

    pub fn add_note(&self, l: Option<&Loc>, block_type: i64, block: Option<u32>, title: &str, content: &str) -> i64 {
        let loc = l.map(|l| self.location(l));
        let (bt, bid) = match (loc, block) {
            (Some(_), Some(b)) => (block_type, Some(b as i64)),
            _ => (0, None),
        };
        let t = now();
        let _ = self.conn.execute(
            "INSERT INTO Note(Guid, LocationId, Title, Content, LastModified, Created, BlockType, BlockIdentifier)
             VALUES (?1,?2,?3,?4,?5,?5,?6,?7)",
            params![guid(), loc, title, content, t, bt, bid],
        );
        self.touch();
        self.conn.last_insert_rowid()
    }

    pub fn update_note(&self, id: i64, title: &str, content: &str) {
        let _ = self.conn.execute(
            "UPDATE Note SET Title=?1, Content=?2, LastModified=?3 WHERE NoteId=?4",
            params![title, content, now(), id],
        );
        self.touch();
    }

    pub fn delete_note(&self, id: i64) {
        let _ = self.conn.execute("DELETE FROM TagMap WHERE NoteId=?1", params![id]);
        let _ = self.conn.execute("DELETE FROM Note WHERE NoteId=?1", params![id]);
        self.touch();
    }

    // ---------- favoritos numerados (10 posições por publicação) ----------

    pub fn bookmarks(&self, publication: &Loc) -> Vec<Bookmark> {
        let Some(p) = self.find_location(publication) else { return Vec::new() };
        let mut out = Vec::new();
        if let Ok(mut st) = self.conn.prepare(
            "SELECT Slot, Title, IFNULL(Snippet,''), LocationId, BlockIdentifier FROM Bookmark WHERE PublicationLocationId=?1 ORDER BY Slot",
        ) {
            if let Ok(rows) = st.query_map(params![p], |r| {
                Ok(Bookmark { slot: r.get(0)?, title: r.get(1)?, snippet: r.get(2)?, loc_id: r.get(3)?, block: r.get(4)? })
            }) {
                out.extend(rows.flatten());
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_bookmark(&self, publication: &Loc, at: &Loc, slot: i64, title: &str, snippet: &str, block_type: i64, block: Option<u32>) {
        let p = self.location(publication);
        let l = self.location(at);
        let (bt, bid) = match block {
            Some(b) => (block_type, Some(b as i64)),
            None => (0, None),
        };
        let _ = self.conn.execute("DELETE FROM Bookmark WHERE PublicationLocationId=?1 AND Slot=?2", params![p, slot]);
        let _ = self.conn.execute(
            "INSERT INTO Bookmark(LocationId, PublicationLocationId, Slot, Title, Snippet, BlockType, BlockIdentifier) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![l, p, slot, title, snippet, bt, bid],
        );
        self.touch();
    }

    pub fn remove_bookmark(&self, publication: &Loc, slot: i64) {
        if let Some(p) = self.find_location(publication) {
            let _ = self.conn.execute("DELETE FROM Bookmark WHERE PublicationLocationId=?1 AND Slot=?2", params![p, slot]);
            self.touch();
        }
    }

    pub fn location_by_id(&self, id: i64) -> Option<Loc> {
        self.conn
            .query_row(
                "SELECT IFNULL(KeySymbol,''), IFNULL(MepsLanguage,0), IssueTagNumber, BookNumber, ChapterNumber, DocumentId, Track, Type, IFNULL(Title,'')
                 FROM Location WHERE LocationId=?1",
                params![id],
                |r| {
                    Ok(Loc {
                        key_symbol: r.get(0)?,
                        meps: r.get(1)?,
                        issue: r.get(2)?,
                        book: r.get(3)?,
                        chapter: r.get(4)?,
                        doc_id: r.get(5)?,
                        track: r.get(6)?,
                        kind: r.get(7)?,
                        title: r.get(8)?,
                    })
                },
            )
            .ok()
    }

    // ---------- etiquetas e favoritos ----------

    fn tag_id(&self, kind: i64, name: &str) -> i64 {
        if let Ok(id) = self.conn.query_row("SELECT TagId FROM Tag WHERE Type=?1 AND Name=?2", params![kind, name], |r| r.get(0)) {
            return id;
        }
        let _ = self.conn.execute("INSERT INTO Tag(Type, Name) VALUES (?1,?2)", params![kind, name]);
        self.touch();
        self.conn.last_insert_rowid()
    }

    pub fn tags(&self) -> Vec<(i64, String, i64)> {
        self.conn
            .prepare("SELECT t.TagId, t.Name, (SELECT count(*) FROM TagMap m WHERE m.TagId=t.TagId) FROM Tag t WHERE t.Type=1 ORDER BY t.Name COLLATE NOCASE")
            .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|it| it.flatten().collect()))
            .unwrap_or_default()
    }

    pub fn add_tag(&self, name: &str) -> i64 {
        self.tag_id(1, name.trim())
    }

    pub fn delete_tag(&self, id: i64) {
        let _ = self.conn.execute("DELETE FROM TagMap WHERE TagId=?1", params![id]);
        let _ = self.conn.execute("DELETE FROM Tag WHERE TagId=?1 AND Type=1", params![id]);
        self.touch();
    }

    fn next_pos(&self, tag: i64) -> i64 {
        self.conn
            .query_row("SELECT IFNULL(MAX(Position),-1)+1 FROM TagMap WHERE TagId=?1", params![tag], |r| r.get(0))
            .unwrap_or(0)
    }

    pub fn note_tags(&self, note: i64) -> Vec<String> {
        self.conn
            .prepare("SELECT t.Name FROM TagMap m JOIN Tag t ON t.TagId=m.TagId WHERE m.NoteId=?1 ORDER BY t.Name")
            .and_then(|mut st| st.query_map(params![note], |r| r.get(0)).map(|it| it.flatten().collect()))
            .unwrap_or_default()
    }

    pub fn toggle_note_tag(&self, note: i64, tag: i64) {
        let n = self
            .conn
            .execute("DELETE FROM TagMap WHERE NoteId=?1 AND TagId=?2", params![note, tag])
            .unwrap_or(0);
        if n == 0 {
            let pos = self.next_pos(tag);
            let _ = self.conn.execute("INSERT INTO TagMap(NoteId, TagId, Position) VALUES (?1,?2,?3)", params![note, tag, pos]);
        }
        self.touch();
    }

    /// Favoritos (etiqueta de tipo 0, como no original).
    pub fn is_favorite(&self, l: &Loc) -> bool {
        let Some(loc) = self.find_location(l) else { return false };
        self.conn
            .query_row(
                "SELECT count(*) FROM TagMap m JOIN Tag t ON t.TagId=m.TagId WHERE t.Type=0 AND m.LocationId=?1",
                params![loc],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            > 0
    }

    pub fn toggle_favorite(&self, l: &Loc) {
        let tag = self.tag_id(0, "Favorite");
        let loc = self.location(l);
        let n = self
            .conn
            .execute("DELETE FROM TagMap WHERE LocationId=?1 AND TagId=?2", params![loc, tag])
            .unwrap_or(0);
        if n == 0 {
            let pos = self.next_pos(tag);
            let _ = self.conn.execute("INSERT INTO TagMap(LocationId, TagId, Position) VALUES (?1,?2,?3)", params![loc, tag, pos]);
        }
        self.touch();
    }

    pub fn favorites(&self) -> Vec<Loc> {
        let ids: Vec<i64> = self
            .conn
            .prepare("SELECT m.LocationId FROM TagMap m JOIN Tag t ON t.TagId=m.TagId WHERE t.Type=0 AND m.LocationId IS NOT NULL ORDER BY m.Position")
            .and_then(|mut st| st.query_map([], |r| r.get(0)).map(|it| it.flatten().collect()))
            .unwrap_or_default();
        ids.into_iter().filter_map(|id| self.location_by_id(id)).collect()
    }

    pub fn counts(&self) -> (i64, i64, i64, i64) {
        let q = |sql: &str| self.conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
        (
            q("SELECT count(*) FROM Note"),
            q("SELECT count(*) FROM UserMark"),
            q("SELECT count(*) FROM Bookmark"),
            q("SELECT count(*) FROM Tag WHERE Type=1"),
        )
    }
}

fn sha256_file(p: &Path) -> String {
    let mut h = Sha256::new();
    if let Ok(mut f) = std::fs::File::open(p) {
        let mut buf = vec![0u8; 64 * 1024];
        while let Ok(n) = f.read(&mut buf) {
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Caracteres que o original troca por "_" no nome do backup (sb.g.f48667g).
const BACKUP_FORBIDDEN: &str = "\\<>*?/:'\"‘’“” #~`^$%!@&()+=][{}|;";

/// Nome do arquivo de backup (sb.c$a.b): "UserdataBackup_" + data + "_" + aparelho, com os
/// caracteres proibidos virando "_", e ".jwlibrary" no fim.
pub fn backup_file_name(device: &str, date: &str) -> String {
    let raw = format!("UserdataBackup_{date}_{device}");
    let clean: String = raw.chars().map(|c| if BACKUP_FORBIDDEN.contains(c) { '_' } else { c }).collect();
    format!("{clean}.jwlibrary")
}

pub const MANIFEST_VERSION: i64 = 1; // sb.g: campo fixo d = 1
pub const BACKUP_TYPE_BACKUP: i64 = 0; // enum sb.h: Backup(0), Playlist(1)

/// Cria um arquivo de backup .jwlibrary (zip com manifest.json + userData.db), como sb.g.h.
pub fn export_backup(ud: &UserData, dest: &Path, device: &str) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("biblioteca-backup-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    ud.conn
        .execute("VACUUM INTO ?1", params![tmp.to_string_lossy()])
        .map_err(|e| format!("Não consegui copiar os dados: {e}"))?;
    let hash = sha256_file(&tmp); // sb.e.f: SHA-256 em hexadecimal minúsculo
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let schema: i64 = ud.conn.query_row("PRAGMA user_version;", [], |r| r.get(0)).unwrap_or(SCHEMA_VERSION); // Eb.a$a.h
    let manifest = serde_json::json!({
        "name": backup_file_name(device, &today),
        "creationDate": today,
        "version": MANIFEST_VERSION,
        "type": BACKUP_TYPE_BACKUP,
        "userDataBackup": {
            "lastModifiedDate": ud.last_modified(), // Eb.a$a.d: SELECT LastModified FROM LastModified
            "deviceName": device,
            "databaseName": "userData.db",
            "hash": hash,
            "schemaVersion": schema
        }
    });
    let f = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut z = zip::ZipWriter::new(f);
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    z.start_file("manifest.json", opt).map_err(|e| e.to_string())?;
    z.write_all(manifest.to_string().as_bytes()).map_err(|e| e.to_string())?;
    z.start_file("userData.db", opt).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(&tmp).map_err(|e| e.to_string())?;
    z.write_all(&bytes).map_err(|e| e.to_string())?;
    z.finish().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&tmp);
    Ok(())
}

/// Lê um backup .jwlibrary e devolve o caminho de um userData.db pronto para usar,
/// mais a descrição (aparelho, data).
pub fn read_backup(src: &Path) -> Result<(PathBuf, String), String> {
    let f = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| "Este arquivo não é um backup válido.".to_string())?;
    let mut info = String::new();
    if let Ok(mut m) = z.by_name("manifest.json") {
        let mut s = String::new();
        let _ = m.read_to_string(&mut s);
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
            info = format!(
                "{} — {}",
                v["userDataBackup"]["deviceName"].as_str().unwrap_or("?"),
                v["creationDate"].as_str().unwrap_or("?")
            );
        }
    }
    let mut db = z.by_name("userData.db").map_err(|_| "O backup não tem o arquivo de dados.".to_string())?;
    let out = std::env::temp_dir().join(format!("biblioteca-restaurar-{}.db", std::process::id()));
    let mut o = std::fs::File::create(&out).map_err(|e| e.to_string())?;
    std::io::copy(&mut db, &mut o).map_err(|e| e.to_string())?;
    // conferir que abre e tem as tabelas
    let c = Connection::open(&out).map_err(|e| e.to_string())?;
    c.query_row("SELECT count(*) FROM Location", [], |r| r.get::<_, i64>(0))
        .map_err(|_| "O backup não tem o formato esperado.".to_string())?;
    Ok((out, info))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joao3() -> Loc {
        Loc { key_symbol: "nwt".into(), meps: 5, book: Some(43), chapter: Some(3), kind: 0, title: "João 3".into(), ..Default::default() }
    }

    #[test]
    fn marcar_por_palavras() {
        let dir = std::env::temp_dir().join(format!("bibl-pal-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let ud = UserData::open(&dir.join("userData.db")).unwrap();
        let l = joao3();
        // palavras 2..=8 do versículo 16 (de 0..=24) em amarelo
        ud.paint_marks(&l, 2, &[(16, 2, 8, 24)], Some(1));
        let r = ud.mark_ranges(&l, 2);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].unit, r[0].start, r[0].end, r[0].color), (16, Some(2), Some(8), 1));
        // verde no meio divide o amarelo em dois pedaços
        ud.paint_marks(&l, 2, &[(16, 4, 5, 24)], Some(2));
        let mut r: Vec<(i64, Option<i64>, Option<i64>)> = ud.mark_ranges(&l, 2).iter().map(|m| (m.color, m.start, m.end)).collect();
        r.sort_by_key(|x| x.1);
        assert_eq!(r, vec![(1, Some(2), Some(3)), (2, Some(4), Some(5)), (1, Some(6), Some(8))]);
        // trocar a cor de uma marcação inteira e apagar outra inteira (clique numa marcação)
        let verde = ud.mark_ranges(&l, 2).into_iter().find(|m| m.color == 2).unwrap();
        ud.set_mark_color(verde.mark_id, 5);
        assert!(ud.mark_ranges(&l, 2).iter().any(|m| m.mark_id == verde.mark_id && m.color == 5));
        ud.delete_mark(verde.mark_id);
        assert_eq!(ud.mark_ranges(&l, 2).len(), 2);
        // apagar um trecho que pega dois versículos
        ud.paint_marks(&l, 2, &[(16, 0, 24, 24), (17, 0, 3, 20)], None);
        assert!(ud.mark_ranges(&l, 2).is_empty());
        let n: i64 = ud.conn.query_row("SELECT count(*) FROM UserMark", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn marcacoes_notas_backup() {
        let dir = std::env::temp_dir().join(format!("bibl-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let ud = UserData::open(&dir.join("userData.db")).unwrap();
        let l = joao3();
        ud.set_mark(&l, 2, 16, 1, 30);
        ud.set_mark(&l, 2, 16, 3, 30); // trocar a cor substitui
        assert_eq!(ud.marks(&l, 2).get(&16), Some(&3));
        let id = ud.add_note(Some(&l), 2, Some(16), "Amor", "Deus amou o mundo");
        assert_eq!(ud.notes_for(&l).len(), 1);
        let tag = ud.add_tag("Estudo");
        ud.toggle_note_tag(id, tag);
        assert_eq!(ud.note_tags(id), vec!["Estudo".to_string()]);
        let publ = Loc { key_symbol: "nwt".into(), meps: 5, kind: 1, title: "Bíblia".into(), ..Default::default() };
        ud.set_bookmark(&publ, &l, 0, "João 3", "versículo 16", 2, Some(16));
        assert_eq!(ud.bookmarks(&publ).len(), 1);
        ud.toggle_favorite(&publ);
        assert!(ud.is_favorite(&publ));
        let v: i64 = ud.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 16);
        let bk = dir.join("teste.jwlibrary");
        export_backup(&ud, &bk, "Teste").unwrap();
        assert_eq!(backup_file_name("Meu PC (casa)", "2026-11-08"), "UserdataBackup_2026-11-08_Meu_PC__casa_.jwlibrary");
        let (db, info) = read_backup(&bk).unwrap();
        assert!(info.starts_with("Teste"));
        let ud2 = UserData::open(&db).unwrap();
        assert_eq!(ud2.marks(&l, 2).get(&16), Some(&3));
        assert_eq!(ud2.counts().0, 1);
        ud.clear_mark(&l, 2, 16);
        assert!(ud.marks(&l, 2).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Prepara dados de exemplo na pasta de teste (para fotos da tela).
    #[test]
    #[ignore]
    fn semear_pasta_de_teste() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/biblioteca-linux/userData.db");
        let ud = UserData::open(&p).unwrap();
        let l = joao3();
        ud.set_mark(&l, 2, 16, 1, 30);
        ud.set_mark(&l, 2, 3, 3, 20);
        ud.set_mark(&l, 2, 17, 2, 25);
        if ud.notes_for(&l).is_empty() {
            ud.add_note(Some(&l), 2, Some(16), "O amor de Deus", "Deus deu o seu Filho para que tenhamos vida eterna.");
        }
    }
}

//! Qual edição e semana usar nas reuniões (regras observadas; ver MECHANICS.md).

use chrono::{Datelike, Duration, NaiveDate, Weekday};

pub fn monday_of(d: NaiveDate) -> NaiveDate {
    d - Duration::days(d.weekday().num_days_from_monday() as i64)
}

pub fn first_monday(y: i32, m: u32) -> NaiveDate {
    let mut d = NaiveDate::from_ymd_opt(y, m, 1).unwrap_or_default();
    while d.weekday() != Weekday::Mon {
        d += Duration::days(1);
    }
    d
}

fn prev_month(y: i32, m: u32) -> (i32, u32) {
    if m == 1 { (y - 1, 12) } else { (y, m - 1) }
}

/// Apostila (mwb): edições em meses ímpares; devolve (AAAAMM, semana desde 0).
pub fn workbook(d: NaiveDate) -> (i64, i64) {
    let mon = monday_of(d);
    let (mut y, mut m) = (mon.year(), mon.month());
    for _ in 0..4 {
        if m % 2 == 1 && first_monday(y, m) <= mon {
            let w = (mon - first_monday(y, m)).num_days() / 7;
            return (y as i64 * 100 + m as i64, w);
        }
        (y, m) = prev_month(y, m);
    }
    (mon.year() as i64 * 100 + mon.month() as i64, 0)
}

/// A Sentinela de estudo (w): a edição do mês M é estudada a partir da 1.ª segunda-feira de M+2.
/// Devolve (AAAAMM da edição, faixa do artigo; a faixa 0 é "Nesta revista").
pub fn study(d: NaiveDate) -> (i64, i64) {
    let mon = monday_of(d);
    let (mut y, mut m) = (mon.year(), mon.month());
    if first_monday(y, m) > mon {
        (y, m) = prev_month(y, m);
    }
    let w = (mon - first_monday(y, m)).num_days() / 7;
    let (iy, im) = prev_month(prev_month(y, m).0, prev_month(y, m).1);
    (iy as i64 * 100 + im as i64, w + 1)
}

pub fn week_label(mon: NaiveDate) -> String {
    let sun = mon + Duration::days(6);
    format!("{} a {}", mon.format("%d/%m"), sun.format("%d/%m/%Y"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regras() {
        let d = NaiveDate::from_ymd_opt(2026, 11, 8).unwrap();
        assert_eq!(workbook(d), (202611, 0));
        assert_eq!(study(d), (202609, 1));
        let d = NaiveDate::from_ymd_opt(2026, 9, 2).unwrap(); // semana de 31/ago
        assert_eq!(workbook(d), (202607, 8));
        let d = NaiveDate::from_ymd_opt(2026, 9, 9).unwrap();
        assert_eq!(workbook(d), (202609, 0));
        assert_eq!(study(NaiveDate::from_ymd_opt(2026, 9, 9).unwrap()), (202607, 1));
    }
}

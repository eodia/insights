//! Ce que `Intl` écrit dans un envoi (`Intl.NumberFormat`, `toLocaleDateString`) pour les trois
//! langues de l'interface — fr, en, es — à l'identique de l'ICU de Node ; une autre langue s'écrit
//! comme le français (la langue par défaut du processus Node, `fr-FR`).

use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Fr,
    En,
    Es,
}

pub fn lang_of(locale: &str) -> Lang {
    let tag = locale.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    match tag.as_str() {
        "en" => Lang::En,
        "es" => Lang::Es,
        _ => Lang::Fr,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Style {
    Decimal,
    Currency(String),
    Percent,
}

/// `new Intl.NumberFormat(locale, { style, maximumFractionDigits, minimumFractionDigits })`.
#[derive(Clone, Debug)]
pub struct NumberFormat {
    pub lang: Lang,
    pub style: Style,
    pub min: usize,
    pub max: usize,
}

fn currency_digits(code: &str) -> usize {
    match code {
        "JPY" | "KRW" | "XOF" | "XAF" | "CLP" | "ISK" | "VND" | "PYG" | "UGX" | "XPF" | "KMF" | "RWF" | "DJF" | "GNF" | "VUV" | "BIF" => 0,
        "BHD" | "KWD" | "OMR" | "JOD" | "TND" | "LYD" | "IQD" => 3,
        _ => 2,
    }
}

fn symbol(lang: Lang, code: &str) -> String {
    let s = match (lang, code) {
        (_, "EUR") => "€",
        (Lang::Fr, "USD") => "$US",
        (Lang::Fr, "GBP") => "£GB",
        (Lang::Fr, "CAD") => "$CA",
        (Lang::Fr | Lang::En, "XOF") => "F\u{202f}CFA",
        (Lang::En, "USD") => "$",
        (Lang::En, "GBP") => "£",
        (Lang::En, "JPY") => "¥",
        (Lang::En, "CAD") => "CA$",
        (Lang::Es, "USD") => "US$",
        _ => code,
    };
    s.to_string()
}

impl NumberFormat {
    /// The options as `Intl` completes them: `minimumFractionDigits` absent is the style's own
    /// (a currency's digits, else 0), never above the maximum.
    pub fn new(locale: &str, style: Style, min: Option<usize>, max: usize) -> Self {
        let default_min = match &style {
            Style::Currency(c) => currency_digits(c),
            _ => 0,
        };
        let min = min.unwrap_or(default_min.min(max));
        Self { lang: lang_of(locale), style, min, max: max.max(min) }
    }

    pub fn format(&self, n: f64) -> String {
        if n.is_nan() {
            return "NaN".into();
        }
        let negative = n.is_sign_negative();
        let body = if n.is_infinite() { "∞".to_string() } else { self.digits(n.abs()) };
        let sign = if negative { "-" } else { "" };
        match (&self.style, self.lang) {
            (Style::Decimal, _) => format!("{sign}{body}"),
            (Style::Percent, Lang::En) => format!("{sign}{body}%"),
            (Style::Percent, _) => format!("{sign}{body}\u{a0}%"),
            (Style::Currency(code), Lang::En) => {
                let sym = symbol(self.lang, code);
                let alpha = sym.chars().last().is_some_and(char::is_alphabetic);
                format!("{sign}{sym}{}{body}", if alpha { "\u{a0}" } else { "" })
            }
            (Style::Currency(code), _) => format!("{sign}{body}\u{a0}{}", symbol(self.lang, code)),
        }
    }

    fn digits(&self, n: f64) -> String {
        // ICU reads a double by its shortest decimal form, then rounds it half away from zero.
        let shortest = format!("{n}");
        let (int, frac) = shortest.split_once('.').unwrap_or((&shortest, ""));
        let mut digits: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
        let mut point = int.len();
        if self.style == Style::Percent {
            point += 2;
            while digits.len() < point {
                digits.push(0);
            }
        }
        // Rounded to `max` decimals.
        let keep = point + self.max;
        if digits.len() > keep {
            let up = digits[keep] >= 5;
            digits.truncate(keep);
            if up {
                let mut i = keep;
                loop {
                    if i == 0 {
                        digits.insert(0, 1);
                        point += 1;
                        break;
                    }
                    i -= 1;
                    if digits[i] == 9 {
                        digits[i] = 0;
                    } else {
                        digits[i] += 1;
                        break;
                    }
                }
            }
        }
        let mut int_digits: Vec<u8> = digits[..point.min(digits.len())].to_vec();
        let mut frac_digits: Vec<u8> = digits.get(point..).map(<[u8]>::to_vec).unwrap_or_default();
        while int_digits.len() > 1 && int_digits[0] == 0 {
            int_digits.remove(0);
        }
        if int_digits.is_empty() {
            int_digits.push(0);
        }
        while frac_digits.len() > self.min && frac_digits.last() == Some(&0) {
            frac_digits.pop();
        }
        while frac_digits.len() < self.min {
            frac_digits.push(0);
        }
        let (group, decimal, min_grouping) = match self.lang {
            Lang::Fr => ("\u{202f}", ",", 1),
            Lang::En => (",", ".", 1),
            Lang::Es => (".", ",", 2),
        };
        let int_text: String = int_digits.iter().map(|d| char::from(b'0' + d)).collect();
        let grouped = if int_text.len() >= 4 + (min_grouping - 1) {
            let mut out = String::new();
            for (i, c) in int_text.chars().enumerate() {
                if i > 0 && (int_text.len() - i).is_multiple_of(3) {
                    out.push_str(group);
                }
                out.push(c);
            }
            out
        } else {
            int_text
        };
        if frac_digits.is_empty() {
            grouped
        } else {
            let f: String = frac_digits.iter().map(|d| char::from(b'0' + d)).collect();
            format!("{grouped}{decimal}{f}")
        }
    }
}

const MONTHS_FR: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
const MONTHS_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MONTHS_ES: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"];

fn month(lang: Lang, m: u32) -> &'static str {
    let i = (m.clamp(1, 12) - 1) as usize;
    match lang {
        Lang::Fr => MONTHS_FR[i],
        Lang::En => MONTHS_EN[i],
        Lang::Es => MONTHS_ES[i],
    }
}

/// `{ day: 'numeric', month: 'short', year: 'numeric' }` (and `dateStyle: 'medium'`).
pub fn day_short(locale: &str, d: NaiveDate) -> String {
    let lang = lang_of(locale);
    match lang {
        Lang::En => format!("{} {}, {}", month(lang, d.month()), d.day(), d.year()),
        _ => format!("{} {} {}", d.day(), month(lang, d.month()), d.year()),
    }
}

/// `{ month: 'short', year: 'numeric' }`.
pub fn month_short(locale: &str, d: NaiveDate) -> String {
    format!("{} {}", month(lang_of(locale), d.month()), d.year())
}

/// `{ dateStyle: 'medium', timeStyle: 'short' }`.
pub fn date_time_medium(locale: &str, t: NaiveDateTime) -> String {
    let lang = lang_of(locale);
    let (h, m) = (t.hour(), t.minute());
    let time = match lang {
        Lang::Fr => format!("{h:02}:{m:02}"),
        Lang::Es => format!("{h}:{m:02}"),
        Lang::En => format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }),
    };
    format!("{}, {time}", day_short(locale, t.date()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(locale: &str, style: Style, min: Option<usize>, max: usize, v: f64) -> String {
        NumberFormat::new(locale, style, min, max).format(v)
    }

    #[test]
    fn formats_numbers_as_node_intl() {
        assert_eq!(n("fr", Style::Decimal, None, 2, 1234.5), "1\u{202f}234,5");
        assert_eq!(n("fr", Style::Decimal, None, 2, 0.125), "0,13");
        assert_eq!(n("fr", Style::Decimal, None, 2, 1.005), "1,01");
        assert_eq!(n("fr", Style::Decimal, None, 2, -0.001), "-0");
        assert_eq!(n("fr", Style::Decimal, None, 2, 1e21), "1\u{202f}000\u{202f}000\u{202f}000\u{202f}000\u{202f}000\u{202f}000\u{202f}000");
        assert_eq!(n("fr", Style::Currency("EUR".into()), None, 2, 1234.0), "1\u{202f}234,00\u{a0}€");
        assert_eq!(n("fr", Style::Currency("USD".into()), Some(0), 0, 1234.5), "1\u{202f}235\u{a0}$US");
        assert_eq!(n("fr", Style::Currency("EUR".into()), None, 0, 5.5), "6\u{a0}€");
        assert_eq!(n("fr", Style::Percent, Some(1), 1, 12345.678), "1\u{202f}234\u{202f}567,8\u{a0}%");
        assert_eq!(n("fr", Style::Percent, None, 0, 0.07), "7\u{a0}%");
        assert_eq!(n("en", Style::Decimal, None, 2, -9876543.21), "-9,876,543.21");
        assert_eq!(n("en", Style::Currency("EUR".into()), None, 2, -9876543.21), "-€9,876,543.21");
        assert_eq!(n("en", Style::Currency("CHF".into()), None, 2, -1234.5), "-CHF\u{a0}1,234.50");
        assert_eq!(n("en", Style::Percent, None, 2, 0.12345), "12.35%");
        assert_eq!(n("es", Style::Decimal, None, 2, 1234.5), "1234,5");
        assert_eq!(n("es", Style::Decimal, None, 2, 12345.678), "12.345,68");
        assert_eq!(n("es", Style::Currency("USD".into()), None, 2, -1234.5), "-1234,50\u{a0}US$");
        assert_eq!(n("es", Style::Currency("JPY".into()), None, 2, -1234.5), "-1234,5\u{a0}JPY");
    }

    #[test]
    fn writes_dates_as_node_intl() {
        let d = NaiveDate::from_ymd_opt(2024, 1, 3).unwrap();
        assert_eq!(day_short("fr", d), "3 janv. 2024");
        assert_eq!(day_short("en", d), "Jan 3, 2024");
        assert_eq!(day_short("es", d), "3 ene 2024");
        assert_eq!(month_short("fr", d), "janv. 2024");
        let t = NaiveDate::from_ymd_opt(2024, 5, 3).unwrap().and_hms_opt(9, 5, 0).unwrap();
        assert_eq!(date_time_medium("fr", t), "3 mai 2024, 09:05");
        assert_eq!(date_time_medium("en", t), "May 3, 2024, 9:05 AM");
        assert_eq!(date_time_medium("es", t), "3 may 2024, 9:05");
    }
}

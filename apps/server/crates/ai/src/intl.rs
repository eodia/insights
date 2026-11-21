//! `Intl.NumberFormat('fr', …)` as the explanations write their figures: a decimal comma, a narrow
//! no-break space between thousands, rounded half away from zero on the shortest decimal form.

/// `new Intl.NumberFormat('fr', { maximumFractionDigits }).format(n)`.
pub fn fr_number(n: f64, max_fraction: usize) -> String {
    format_fr(n, 0, max_fraction, "")
}

/// `new Intl.NumberFormat('fr', { style: 'percent', maximumFractionDigits }).format(n)`.
pub fn fr_percent(n: f64, max_fraction: usize) -> String {
    format_fr(n, 2, max_fraction, "\u{a0}%")
}

fn format_fr(n: f64, shift: usize, max_fraction: usize, suffix: &str) -> String {
    if n.is_nan() {
        return format!("NaN{suffix}");
    }
    let sign = if n.is_sign_negative() { "-" } else { "" };
    if n.is_infinite() {
        return format!("{sign}∞{suffix}");
    }
    // Rust's `Display` is the shortest decimal that reads back the same, never in exponent form.
    let text = format!("{}", n.abs());
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
    let mut point = int.len() + shift;
    while digits.len() < point {
        digits.push(0);
    }
    let keep = point + max_fraction;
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
    let int_digits: String = digits[..point].iter().map(|d| char::from(b'0' + d)).collect();
    let int_digits = int_digits.trim_start_matches('0');
    let int_digits = if int_digits.is_empty() { "0" } else { int_digits };
    let frac_digits: String = digits[point..].iter().map(|d| char::from(b'0' + d)).collect();
    let frac_digits = frac_digits.trim_end_matches('0');
    let mut grouped = String::new();
    for (i, c) in int_digits.chars().enumerate() {
        if i > 0 && (int_digits.len() - i) % 3 == 0 {
            grouped.push('\u{202f}');
        }
        grouped.push(c);
    }
    let frac = if frac_digits.is_empty() { String::new() } else { format!(",{frac_digits}") };
    format!("{sign}{grouped}{frac}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_intl_fr() {
        let f = |n: f64| fr_number(n, if n.abs() >= 100.0 { 0 } else { 2 });
        assert_eq!(f(0.0), "0");
        assert_eq!(f(-0.0), "-0");
        assert_eq!(f(1234567.5), "1\u{202f}234\u{202f}568");
        assert_eq!(f(99.995), "100");
        assert_eq!(f(-0.004), "-0");
        assert_eq!(f(12.345), "12,35");
        assert_eq!(f(999.5), "1\u{202f}000");
        assert_eq!(fr_number(1234.5, 2), "1\u{202f}234,5");
        assert_eq!(fr_percent(-1.2345, 1), "-123,5\u{a0}%");
        assert_eq!(fr_percent(0.5, 1), "50\u{a0}%");
        assert_eq!(fr_percent(-12.345, 1), "-1\u{202f}234,5\u{a0}%");
        assert_eq!(fr_percent(0.0, 1), "0\u{a0}%");
    }
}

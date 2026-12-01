use crate::win_ocr::{is_clean_translatable_prose, recognize_blocks_fast, LocalOcrBlock};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartSuggestion {
    pub id: String,
    pub label: String,
    pub subtitle: Option<String>,
    pub icon: String,
    pub accent: String,
    pub action_type: String,
    pub payload: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionContextResponse {
    pub category_id: String,
    pub category_label: String,
    pub entity_preview: Option<String>,
    pub ocr_snippet: String,
    pub suggestions: Vec<SmartSuggestion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IcsEventPayload {
    pub title: String,
    pub start_iso: String, // YYYYMMDDTHHMMSS
    pub end_iso: String,   // YYYYMMDDTHHMMSS
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub description: String,
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{:02X}", other)),
        }
    }
    out
}

/// Howard Hinnant civil-from-days algorithm in local +08:00 / UTC fallback for default year/date.
fn current_local_ymd() -> (i32, u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(1_767_225_600);
    // Use local-friendly +8h offset when system timezone isn't queried
    let z = (secs + 8 * 3600).div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i32 + era as i32 * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d)
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let clean = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (i, ch) in clean.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// Computes sampled color variance (0.0 .. ~100.0) across a 32x32 grid to distinguish rich photos/art from plain text.
fn estimate_visual_richness(img: &RgbaImage) -> f64 {
    let w = img.width();
    let h = img.height();
    if w < 16 || h < 16 {
        return 0.0;
    }
    let cols = 24u32.min(w);
    let rows = 24u32.min(h);
    let step_x = (w / cols).max(1);
    let step_y = (h / rows).max(1);

    let mut sat_sum = 0.0;
    let mut lum_vals = Vec::with_capacity((cols * rows) as usize);
    let mut count = 0usize;

    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x < w {
            let p = img.get_pixel(x, y);
            let r = p[0] as f64;
            let g = p[1] as f64;
            let b = p[2] as f64;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            sat_sum += max_c - min_c;
            lum_vals.push(0.299 * r + 0.587 * g + 0.114 * b);
            count += 1;
            x += step_x;
        }
        y += step_y;
    }

    if count == 0 {
        return 0.0;
    }
    let avg_sat = sat_sum / (count as f64);
    let mean_lum = lum_vals.iter().sum::<f64>() / (count as f64);
    let std_lum = (lum_vals
        .iter()
        .map(|v| (v - mean_lum) * (v - mean_lum))
        .sum::<f64>()
        / (count as f64))
        .sqrt();

    avg_sat * 0.6 + std_lum * 0.4
}

fn extract_first_url_or_paper(text: &str) -> Option<(String, String, bool)> {
    // Returns (display_entity, normalized_url, is_academic)
    let lower = text.to_lowercase();
    if let Some(pos) = lower.find("arxiv:") {
        let rest = &text[pos + 6..].trim_start();
        let id: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == 'v' || *c == 'V')
            .collect();
        if id.contains('.') && id.len() >= 7 {
            let url = format!("https://arxiv.org/abs/{id}");
            return Some((format!("arXiv:{id}"), url, true));
        }
    }

    for token in text.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| {
            matches!(
                c,
                '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';' | '。' | '，'
            )
        });
        let tl = cleaned.to_ascii_lowercase();
        if (tl.starts_with("https://") || tl.starts_with("http://")) && cleaned.len() > 10 {
            let clean_end = cleaned.trim_end_matches('.');
            let is_paper = tl.contains("arxiv.org") || tl.contains("doi.org") || tl.contains("ieee");
            return Some((clean_end.to_string(), clean_end.to_string(), is_paper));
        }
        if tl.starts_with("www.") && cleaned.contains('.') && cleaned.len() > 8 {
            let clean_end = cleaned.trim_end_matches('.');
            return Some((clean_end.to_string(), format!("https://{clean_end}"), false));
        }
        if tl.starts_with("github.com/") && cleaned.len() > 12 {
            let clean_end = cleaned.trim_end_matches('.');
            return Some((clean_end.to_string(), format!("https://{clean_end}"), false));
        }
    }

    None
}

fn is_valid_email_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-' | '@')
}

fn extract_email_or_phone(text: &str) -> (Option<String>, Option<String>) {
    let mut email = None;
    let mut phone = None;

    for token in text.split(|c: char| !is_valid_email_char(c)) {
        let clean = token.trim_matches('.');
        if let Some(at) = clean.find('@') {
            let (local, rest) = clean.split_at(at);
            let dom = &rest[1..];
            if !local.is_empty()
                && !dom.is_empty()
                && !dom.contains('@')
                && dom.contains('.')
                && !dom.starts_with('.')
                && !dom.ends_with('.')
                && clean.len() <= 80
            {
                email = Some(clean.to_string());
                break;
            }
        }
    }

    // Look for Taiwan mobile (09xx-xxx-xxx) or +886 / tel patterns
    for line in text.lines() {
        let digits: String = line.chars().filter(|c| c.is_ascii_digit()).collect();
        if (digits.starts_with("09") && digits.len() == 10)
            || (digits.starts_with("8869") && digits.len() == 12)
        {
            phone = Some(if digits.starts_with("886") {
                format!("+{}", digits)
            } else {
                format!("{}-{}-{}", &digits[0..4], &digits[4..7], &digits[7..10])
            });
            break;
        }
    }

    (email, phone)
}

fn parse_two_nums_after(s: &str, sep: char) -> Option<(u32, u32, usize)> {
    let idx = s.find(sep)?;
    let left_digits: String = s[..idx]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let right_digits: String = s[idx + sep.len_utf8()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if left_digits.is_empty() || right_digits.is_empty() {
        return None;
    }
    let a = left_digits.parse::<u32>().ok()?;
    let b = right_digits.parse::<u32>().ok()?;
    Some((a, b, idx + sep.len_utf8() + right_digits.len()))
}

#[derive(Debug, Clone)]
struct ParsedSchedule {
    title: String,
    year: i32,
    month: u32,
    day: u32,
    start_hour: u32,
    start_min: u32,
    location: String,
}

fn extract_schedule(text: &str) -> Option<ParsedSchedule> {
    let (cur_y, _cur_m, _cur_d) = current_local_ymd();
    let mut found_date: Option<(i32, u32, u32)> = None;

    // 1. YYYY/MM/DD or YYYY-MM-DD or MM/DD
    for sep in ['/', '-'] {
        let mut cursor = 0usize;
        while cursor < text.len() {
            let slice = &text[cursor..];
            let Some((a, b, adv)) = parse_two_nums_after(slice, sep) else {
                break;
            };
            let after_b = &slice[adv..];
            if a >= 2020 && a <= 2039 && (1..=12).contains(&b) && after_b.starts_with(sep) {
                let d_str: String = after_b[1..].chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(d) = d_str.parse::<u32>() {
                    if (1..=31).contains(&d) {
                        found_date = Some((a as i32, b, d));
                        break;
                    }
                }
            } else if (1..=12).contains(&a) && (1..=31).contains(&b) {
                // Verify context isn't a version number like "1.2" or score "10/10" without schedule hints
                let lower = text.to_lowercase();
                let has_schedule_cue = lower.contains("會議")
                    || lower.contains("活動")
                    || lower.contains("截止")
                    || lower.contains("deadline")
                    || lower.contains("時間")
                    || lower.contains("地點")
                    || lower.contains("meeting")
                    || lower.contains("schedule")
                    || lower.contains("報名")
                    || lower.contains(':');
                if has_schedule_cue {
                    found_date = Some((cur_y, a, b));
                    break;
                }
            }
            cursor += adv.max(1);
        }
        if found_date.is_some() {
            break;
        }
    }

    // 2. Chinese date pattern: e.g. "2026年12月5日" or "12月5日"
    if found_date.is_none() {
        if let Some(m_pos) = text.find('月') {
            let before_m = &text[..m_pos];
            let m_digits: String = before_m
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            let after_m = &text[m_pos + '月'.len_utf8()..];
            let d_digits: String = after_m.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let (Ok(m), Ok(d)) = (m_digits.parse::<u32>(), d_digits.parse::<u32>()) {
                if (1..=12).contains(&m) && (1..=31).contains(&d) {
                    let mut year = cur_y;
                    if let Some(y_pos) = before_m.rfind('年') {
                        let y_digits: String = before_m[..y_pos]
                            .chars()
                            .rev()
                            .take_while(|c| c.is_ascii_digit())
                            .collect::<String>()
                            .chars()
                            .rev()
                            .collect();
                        if let Ok(y) = y_digits.parse::<i32>() {
                            if (2020..=2039).contains(&y) {
                                year = y;
                            }
                        }
                    }
                    found_date = Some((year, m, d));
                }
            }
        }
    }

    let (year, month, day) = found_date?;

    // Extract time HH:MM
    let mut start_hour = 9u32;
    let mut start_min = 0u32;
    if let Some((h, m, adv)) = parse_two_nums_after(text, ':') {
        if h <= 23 && m <= 59 {
            start_hour = h;
            start_min = m;
            let tail_lower = text[adv..].trim_start().to_ascii_lowercase();
            let prefix_lower = text[..text.find(':').unwrap_or(0)].to_lowercase();
            if (tail_lower.starts_with("pm") || prefix_lower.ends_with("下午")) && start_hour < 12
            {
                start_hour += 12;
            }
        }
    }

    // Extract title & optional location
    let mut title = String::new();
    let mut location = String::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let lower = t.to_lowercase();
        if (lower.starts_with("地點") || lower.starts_with("location") || t.contains("會議室"))
            && location.is_empty()
        {
            location = t
                .trim_start_matches("地點")
                .trim_start_matches("Location")
                .trim_start_matches(':')
                .trim_start_matches('：')
                .trim()
                .to_string();
            continue;
        }
        if title.is_empty() && t.chars().count() >= 3 && !t.chars().all(|c| c.is_ascii_digit() || c == '/' || c == '-' || c == ':') {
            title = truncate_preview(t, 44);
        }
    }
    if title.is_empty() {
        title = format!("行程活動 ({year}/{month:02}/{day:02})");
    }

    Some(ParsedSchedule {
        title,
        year,
        month,
        day,
        start_hour,
        start_min,
        location,
    })
}

fn format_ics_dt(year: i32, month: u32, day: u32, hour: u32, min: u32) -> String {
    format!("{year:04}{month:02}{day:02}T{hour:02}{min:02}00")
}

#[derive(Debug, Clone)]
struct ParsedPrice {
    currency: String, // "TWD" | "USD" | "JPY" | "EUR" | "KRW"
    display: String,  // e.g. "NT$ 2,980"
    amount: f64,
    is_foreign: bool,
}

fn parse_number_prefix(s: &str) -> Option<(f64, String)> {
    let trimmed = s.trim_start();
    let mut raw = String::new();
    let mut has_dot = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_digit() {
            raw.push(ch);
        } else if ch == ',' && !raw.is_empty() {
            // thousand separator
        } else if ch == '.' && !has_dot && !raw.is_empty() {
            has_dot = true;
            raw.push('.');
        } else {
            break;
        }
    }
    if raw.is_empty() {
        return None;
    }
    let val = raw.parse::<f64>().ok()?;
    if val <= 0.0 || val > 100_000_000.0 {
        return None;
    }
    Some((val, raw))
}

fn extract_product_and_price(text: &str) -> Option<(String, ParsedPrice)> {
    let lower = text.to_lowercase();
    let mut price: Option<ParsedPrice> = None;

    let prefixes: &[(&str, &str, bool)] = &[
        ("nt$", "TWD", false),
        ("twd", "TWD", false),
        ("us$", "USD", true),
        ("usd", "USD", true),
        ("jpy", "JPY", true),
        ("krw", "KRW", true),
        ("eur", "EUR", true),
        ("hk$", "HKD", true),
        ("$", "USD", true),
        ("¥", "JPY", true),
        ("￥", "JPY", true),
        ("€", "EUR", true),
    ];

    for (pat, curr, foreign) in prefixes {
        if let Some(pos) = lower.find(pat) {
            let after = &text[pos + pat.len()..];
            if let Some((amt, _raw)) = parse_number_prefix(after) {
                let is_foreign = if *pat == "$" && (lower.contains("蝦皮") || lower.contains("pchome") || lower.contains("momo") || lower.contains("台幣") || amt >= 400.0 && lower.contains("元")) {
                    false
                } else {
                    *foreign
                };
                let resolved_curr = if !is_foreign && *curr == "USD" {
                    "TWD"
                } else {
                    curr
                };
                price = Some(ParsedPrice {
                    currency: resolved_curr.to_string(),
                    display: format!("{pat} {amt:.0}"),
                    amount: amt,
                    is_foreign,
                });
                break;
            }
        }
    }

    let shopping_cues = [
        "蝦皮", "shopee", "momo", "pchome", "amazon", "原價屋", "比價", "現貨",
        "免運", "加入購物車", "立即購買", "折價券", "特價", "售價", "原價", "優惠價",
    ];
    let has_shopping_cue = shopping_cues.iter().any(|c| lower.contains(c));

    // Also detect "...元" prices when shopping cues exist
    if price.is_none() && has_shopping_cue {
        if let Some(pos) = text.find('元') {
            let rev_digits: String = text[..pos]
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit() || *c == ',')
                .collect();
            let clean: String = rev_digits.chars().rev().filter(|c| *c != ',').collect();
            if let Ok(amt) = clean.parse::<f64>() {
                if amt >= 10.0 {
                    price = Some(ParsedPrice {
                        currency: "TWD".to_string(),
                        display: format!("NT$ {amt:.0}"),
                        amount: amt,
                        is_foreign: false,
                    });
                }
            }
        }
    }

    let p = price?;
    // Pick best descriptive line as product query
    let mut best_line = String::new();
    for line in text.lines() {
        let t = line.trim();
        let tl = t.to_lowercase();
        if t.chars().count() < 4 {
            continue;
        }
        if tl.starts_with("nt$")
            || tl.starts_with('$')
            || tl.starts_with('¥')
            || tl == "加入購物車"
            || tl == "立即購買"
        {
            continue;
        }
        if t.chars().count() > best_line.chars().count() {
            best_line = t.to_string();
        }
    }
    if best_line.is_empty() {
        best_line = truncate_preview(text, 36);
    } else {
        best_line = truncate_preview(&best_line, 44);
    }

    Some((best_line, p))
}

fn extract_unit_conversion(text: &str) -> Option<(String, String)> {
    // Only run on concise snippets so long articles aren't falsely flagged as unit conversion
    if text.lines().count() > 4 || text.chars().count() > 140 {
        return None;
    }
    let lower = text.to_lowercase();
    let unit_rules: &[(&str, &str, fn(f64) -> (String, String))] = &[
        ("°f", "°F", |v| {
            let c = (v - 32.0) * 5.0 / 9.0;
            (format!("{v:.1} °F → {c:.1} °C"), format!("{c:.1} °C"))
        }),
        ("inch", "inch", |v| {
            let cm = v * 2.54;
            (format!("{v} inch → {cm:.1} cm"), format!("{cm:.1} cm"))
        }),
        ("lbs", "lbs", |v| {
            let kg = v * 0.453592;
            (format!("{v} lbs → {kg:.2} kg"), format!("{kg:.2} kg"))
        }),
        ("lb", "lb", |v| {
            let kg = v * 0.453592;
            (format!("{v} lb → {kg:.2} kg"), format!("{kg:.2} kg"))
        }),
        ("oz", "oz", |v| {
            let g = v * 28.3495;
            (format!("{v} oz → {g:.1} g"), format!("{g:.1} g"))
        }),
        ("mile", "mile", |v| {
            let km = v * 1.60934;
            (format!("{v} mi → {km:.2} km"), format!("{km:.2} km"))
        }),
        ("ft", "ft", |v| {
            let m = v * 0.3048;
            (format!("{v} ft → {m:.2} m"), format!("{m:.2} m"))
        }),
    ];

    for (pat, _lbl, conv) in unit_rules {
        if let Some(pos) = lower.find(pat) {
            let rev: String = lower[..pos]
                .trim_end()
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                .collect();
            let num_str: String = rev.chars().rev().collect();
            if let Ok(val) = num_str.parse::<f64>() {
                return Some(conv(val));
            }
        }
    }
    None
}

fn extract_address(text: &str) -> Option<String> {
    let tw_cities = [
        "台北", "臺北", "新北", "桃園", "台中", "臺中", "台南", "臺南", "高雄",
        "基隆", "新竹", "嘉義", "苗栗", "彰化", "南投", "雲林", "屏東", "宜蘭",
        "花蓮", "台東", "臺東", "澎湖", "金門",
    ];
    let road_tokens = ["路", "街", "大道", "段", "巷", "弄", "號"];

    for line in text.lines() {
        let t = line.trim();
        let has_city_or_dist =
            tw_cities.iter().any(|c| t.contains(c)) || (t.contains('區') && t.chars().count() >= 6);
        let road_hits = road_tokens.iter().filter(|r| t.contains(*r)).count();
        if (has_city_or_dist && road_hits >= 1) || (road_hits >= 2 && t.contains('號')) {
            return Some(truncate_preview(t, 52));
        }

        let tl = t.to_lowercase();
        if (tl.contains(" st,") || tl.contains(" ave,") || tl.contains(" rd,") || tl.contains(" blvd"))
            && t.chars().any(|c| c.is_ascii_digit())
        {
            return Some(truncate_preview(t, 52));
        }
    }
    None
}

fn detect_math_formula(text: &str) -> bool {
    let math_syms = [
        '∫', '∑', '∏', '√', '∂', '∇', '∞', '≈', '≠', '≤', '≥', '±', '∈', '∉', '∀', '∃',
        '→', '⇒', '⇔', 'π', 'θ', 'λ', 'Ω', 'Δ', 'α', 'β', 'γ', 'σ', 'μ', 'φ',
    ];
    let sym_hits = text.chars().filter(|c| math_syms.contains(c)).count();
    let lower = text.to_lowercase();
    let func_hits = ["lim", "sin(", "cos(", "tan(", "log(", "ln(", "dx", "dt", "matrix"]
        .iter()
        .filter(|k| lower.contains(*k))
        .count();
    let op_hits = text
        .chars()
        .filter(|c| matches!(c, '=' | '^' | '+' | '−' | '×' | '÷'))
        .count();

    sym_hits >= 2 || (sym_hits >= 1 && op_hits >= 1) || (func_hits >= 1 && op_hits >= 2)
}

fn detect_code_or_error(text: &str) -> (bool, bool) {
    // Returns (is_code_or_error, is_error_specifically)
    let lower = text.to_lowercase();
    let error_markers = [
        "error:", "error[", "exception", "traceback", "panic", "fatal:", "failed",
        "err_", "undefined is not", "nullpointer", "segfault", "cannot find",
        "syntaxerror", "typeerror", "referenceerror", "exit code",
    ];
    let err_hits = error_markers.iter().filter(|m| lower.contains(*m)).count();

    let code_markers = [
        "fn ", "def ", "function ", "const ", "let ", "class ", "import ",
        "export ", "return ", "#include", "=>", "::", "pub ", "async ",
        "always @", "endmodule", "select ", "from ",
    ];
    let code_hits = code_markers.iter().filter(|m| lower.contains(*m)).count();
    let brace_hits = text.chars().filter(|c| matches!(c, '{' | '}' | ';')).count();

    let is_err = err_hits >= 1 && (brace_hits >= 1 || lower.contains("line ") || text.lines().count() >= 2);
    let is_code = is_err || code_hits >= 2 || (code_hits >= 1 && brace_hits >= 2);
    (is_code, is_err)
}

fn detect_table_data(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.len() < 3 {
        return false;
    }
    let numeric_lines = lines
        .iter()
        .filter(|l| {
            let num_tokens = l
                .split_whitespace()
                .filter(|w| w.chars().any(|c| c.is_ascii_digit()))
                .count();
            num_tokens >= 2
        })
        .count();
    numeric_lines >= 3
}

/// Deterministic context & intent classifier returning tailored actionable suggestions.
pub fn classify_context_from_text(
    text: &str,
    blocks: &[LocalOcrBlock],
    visual_richness: f64,
) -> SelectionContextResponse {
    let trimmed = text.trim();
    let snippet = truncate_preview(trimmed, 80);

    // 1. Check Calendar / Schedule Event
    if let Some(sched) = extract_schedule(trimmed) {
        let start_iso = format_ics_dt(
            sched.year,
            sched.month,
            sched.day,
            sched.start_hour,
            sched.start_min,
        );
        let end_hour = (sched.start_hour + 1).min(23);
        let end_iso = format_ics_dt(sched.year, sched.month, sched.day, end_hour, sched.start_min);

        let gcal_url = format!(
            "https://calendar.google.com/calendar/render?action=TEMPLATE&text={}&dates={}/{}&details={}&location={}",
            percent_encode(&sched.title),
            start_iso,
            end_iso,
            percent_encode(trimmed),
            percent_encode(&sched.location)
        );
        let ics_json = serde_json::to_string(&IcsEventPayload {
            title: sched.title.clone(),
            start_iso: start_iso.clone(),
            end_iso,
            location: sched.location.clone(),
            description: trimmed.to_string(),
        })
        .unwrap_or_default();

        return SelectionContextResponse {
            category_id: "schedule".to_string(),
            category_label: "日程活動".to_string(),
            entity_preview: Some(format!(
                "{:04}/{:02}/{:02} {:02}:{:02} · {}",
                sched.year, sched.month, sched.day, sched.start_hour, sched.start_min, sched.title
            )),
            ocr_snippet: snippet,
            suggestions: vec![
                SmartSuggestion {
                    id: "gcal".to_string(),
                    label: "加入 Google 日曆".to_string(),
                    subtitle: Some("自動填入時間與標題".to_string()),
                    icon: "calendar".to_string(),
                    accent: "sky".to_string(),
                    action_type: "open_url".to_string(),
                    payload: gcal_url,
                },
                SmartSuggestion {
                    id: "ics".to_string(),
                    label: "匯出 .ics 行事曆".to_string(),
                    subtitle: Some("開啟本機行事曆".to_string()),
                    icon: "ics".to_string(),
                    accent: "emerald".to_string(),
                    action_type: "export_ics".to_string(),
                    payload: ics_json,
                },
                SmartSuggestion {
                    id: "ai-sched".to_string(),
                    label: "AI 整理行程重點".to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "purple".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: "請幫我從這張截圖萃取出完整的活動時間、地點、截止期限與待辦事項清單。".to_string(),
                },
            ],
        };
    }

    // 2. Check Product / E-Commerce / Price
    if let Some((product_name, price)) = extract_product_and_price(trimmed) {
        let mut suggestions = vec![
            SmartSuggestion {
                id: "shop-compare".to_string(),
                label: "購物比價搜尋".to_string(),
                subtitle: Some(product_name.clone()),
                icon: "shopping".to_string(),
                accent: "amber".to_string(),
                action_type: "open_side_url".to_string(),
                payload: format!(
                    "https://www.google.com/search?tbm=shop&q={}",
                    percent_encode(&product_name)
                ),
            },
            SmartSuggestion {
                id: "ai-review".to_string(),
                label: "查評價與競品比較".to_string(),
                subtitle: None,
                icon: "sparkles".to_string(),
                accent: "sky".to_string(),
                action_type: "ask_ai".to_string(),
                payload: format!(
                    "請幫我評估圖中的商品「{}」（標價 {}）：分析規格亮點、常見缺點、價格是否合理，以及推薦的同級替代品。",
                    product_name, price.display
                ),
            },
        ];

        if price.is_foreign {
            suggestions.push(SmartSuggestion {
                id: "fx-twd".to_string(),
                label: format!("換算 {} → 台幣", price.currency),
                subtitle: None,
                icon: "convert".to_string(),
                accent: "emerald".to_string(),
                action_type: "open_side_url".to_string(),
                payload: format!(
                    "https://www.google.com/search?q={}+{}+to+TWD",
                    price.amount, price.currency
                ),
            });
        } else {
            suggestions.push(SmartSuggestion {
                id: "lens-item".to_string(),
                label: "以圖找同款".to_string(),
                subtitle: None,
                icon: "search".to_string(),
                accent: "indigo".to_string(),
                action_type: "google_lens".to_string(),
                payload: String::new(),
            });
        }

        return SelectionContextResponse {
            category_id: "product".to_string(),
            category_label: "商品與價格".to_string(),
            entity_preview: Some(format!("{} · {}", price.display, product_name)),
            ocr_snippet: snippet,
            suggestions,
        };
    }

    // 3. Instant Unit / Temperature Conversion
    if let Some((preview, copy_val)) = extract_unit_conversion(trimmed) {
        return SelectionContextResponse {
            category_id: "unit".to_string(),
            category_label: "單位換算".to_string(),
            entity_preview: Some(preview.clone()),
            ocr_snippet: snippet,
            suggestions: vec![
                SmartSuggestion {
                    id: "copy-conv".to_string(),
                    label: format!("複製 {copy_val}"),
                    subtitle: Some(preview),
                    icon: "convert".to_string(),
                    accent: "emerald".to_string(),
                    action_type: "copy_text".to_string(),
                    payload: copy_val,
                },
                SmartSuggestion {
                    id: "ai-unit".to_string(),
                    label: "詳細單位與背景說明".to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "sky".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: "請將圖中的數值與單位換算成台灣常用公制單位，並說明其意義。".to_string(),
                },
            ],
        };
    }

    // 4. URL / GitHub / arXiv Paper
    if let Some((disp, url, is_paper)) = extract_first_url_or_paper(trimmed) {
        return SelectionContextResponse {
            category_id: if is_paper { "paper" } else { "link" }.to_string(),
            category_label: if is_paper { "學術論文 / arXiv" } else { "網址連結" }.to_string(),
            entity_preview: Some(truncate_preview(&disp, 48)),
            ocr_snippet: snippet,
            suggestions: vec![
                SmartSuggestion {
                    id: "open-link".to_string(),
                    label: if is_paper { "開啟論文頁面" } else { "直接開啟網址" }.to_string(),
                    subtitle: Some(truncate_preview(&disp, 32)),
                    icon: "link".to_string(),
                    accent: "sky".to_string(),
                    action_type: "open_url".to_string(),
                    payload: url.clone(),
                },
                SmartSuggestion {
                    id: "ai-link".to_string(),
                    label: if is_paper { "論文核心摘要" } else { "解析內容重點" }.to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "purple".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: if is_paper {
                        format!("請分析這篇論文或研究 ({disp}) 的核心貢獻、方法架構與限制。")
                    } else {
                        "請重點解析圖片中顯示的網頁／專案內容與核心功能。".to_string()
                    },
                },
                SmartSuggestion {
                    id: "copy-link".to_string(),
                    label: "複製網址".to_string(),
                    subtitle: None,
                    icon: "copy".to_string(),
                    accent: "emerald".to_string(),
                    action_type: "copy_text".to_string(),
                    payload: url,
                },
            ],
        };
    }

    // 5. Address / Location -> Maps
    if let Some(addr) = extract_address(trimmed) {
        return SelectionContextResponse {
            category_id: "location".to_string(),
            category_label: "地點與地址".to_string(),
            entity_preview: Some(addr.clone()),
            ocr_snippet: snippet,
            suggestions: vec![
                SmartSuggestion {
                    id: "maps-nav".to_string(),
                    label: "Google Maps 導航".to_string(),
                    subtitle: Some(addr.clone()),
                    icon: "map".to_string(),
                    accent: "emerald".to_string(),
                    action_type: "open_url".to_string(),
                    payload: format!(
                        "https://www.google.com/maps/search/?api=1&query={}",
                        percent_encode(&addr)
                    ),
                },
                SmartSuggestion {
                    id: "copy-addr".to_string(),
                    label: "複製地址".to_string(),
                    subtitle: None,
                    icon: "copy".to_string(),
                    accent: "sky".to_string(),
                    action_type: "copy_text".to_string(),
                    payload: addr.clone(),
                },
                SmartSuggestion {
                    id: "ai-place".to_string(),
                    label: "查周邊資訊與評價".to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "amber".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: format!("請查詢地點「{}」的相關資訊、交通方式與評價重點。", addr),
                },
            ],
        };
    }

    // 6. Code or Error Stack Trace
    let (is_code, is_error) = detect_code_or_error(trimmed);
    if is_code {
        return SelectionContextResponse {
            category_id: if is_error { "error" } else { "code" }.to_string(),
            category_label: if is_error { "錯誤訊息" } else { "程式碼" }.to_string(),
            entity_preview: None,
            ocr_snippet: snippet,
            suggestions: vec![
                SmartSuggestion {
                    id: "ai-code-primary".to_string(),
                    label: if is_error { "診斷錯誤與修復方式" } else { "解釋程式邏輯" }.to_string(),
                    subtitle: None,
                    icon: "code".to_string(),
                    accent: if is_error { "rose" } else { "sky" }.to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: if is_error {
                        "請診斷圖片中的錯誤訊息與堆疊追蹤：指出根本原因並給出明確的修復程式碼或步驟。".to_string()
                    } else {
                        "請用簡潔結構解釋這段程式碼的用途、輸入輸出與關鍵邏輯。".to_string()
                    },
                },
                SmartSuggestion {
                    id: "ai-code-review".to_string(),
                    label: "檢查邊界條件與優化".to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "purple".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: "請從資深工程師角度檢查這段程式碼的潛在 bug、效能瓶頸或邊界條件。".to_string(),
                },
                SmartSuggestion {
                    id: "ocr-code".to_string(),
                    label: "逐字複製程式碼".to_string(),
                    subtitle: None,
                    icon: "ocr".to_string(),
                    accent: "emerald".to_string(),
                    action_type: "run_ocr".to_string(),
                    payload: String::new(),
                },
            ],
        };
    }

    // 7. Math Formula
    if detect_math_formula(trimmed) {
        return SelectionContextResponse {
            category_id: "formula".to_string(),
            category_label: "數學公式".to_string(),
            entity_preview: None,
            ocr_snippet: snippet,
            suggestions: vec![
                SmartSuggestion {
                    id: "copy-latex".to_string(),
                    label: "複製 LaTeX / KaTeX".to_string(),
                    subtitle: Some("即時渲染與多格式複製".to_string()),
                    icon: "formula".to_string(),
                    accent: "purple".to_string(),
                    action_type: "run_latex".to_string(),
                    payload: String::new(),
                },
                SmartSuggestion {
                    id: "derive-math".to_string(),
                    label: "逐步推導與物理意義".to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "sky".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: "請逐步推導圖片中的數學公式（使用標準 LaTeX），解釋每個變數意義與邊界條件。".to_string(),
                },
            ],
        };
    }

    // 8. Email / Phone Contact
    let (email, phone) = extract_email_or_phone(trimmed);
    if email.is_some() || phone.is_some() {
        let mut suggestions = Vec::new();
        if let Some(ref em) = email {
            suggestions.push(SmartSuggestion {
                id: "mailto".to_string(),
                label: "寄信給此聯絡人".to_string(),
                subtitle: Some(em.clone()),
                icon: "mail".to_string(),
                accent: "sky".to_string(),
                action_type: "open_url".to_string(),
                payload: format!("mailto:{em}"),
            });
            suggestions.push(SmartSuggestion {
                id: "copy-em".to_string(),
                label: "複製 Email".to_string(),
                subtitle: None,
                icon: "copy".to_string(),
                accent: "emerald".to_string(),
                action_type: "copy_text".to_string(),
                payload: em.clone(),
            });
        }
        if let Some(ref ph) = phone {
            suggestions.push(SmartSuggestion {
                id: "copy-ph".to_string(),
                label: format!("複製電話 {ph}"),
                subtitle: None,
                icon: "copy".to_string(),
                accent: "emerald".to_string(),
                action_type: "copy_text".to_string(),
                payload: ph.clone(),
            });
        }
        suggestions.push(SmartSuggestion {
            id: "ai-draft-mail".to_string(),
            label: "AI 代擬禮貌回覆".to_string(),
            subtitle: None,
            icon: "sparkles".to_string(),
            accent: "purple".to_string(),
            action_type: "ask_ai".to_string(),
            payload: "請根據這張截圖的聯絡與背景資訊，幫我草擬一封簡潔得體的回覆信件（中／英皆可）。".to_string(),
        });

        return SelectionContextResponse {
            category_id: "contact".to_string(),
            category_label: "聯絡資訊".to_string(),
            entity_preview: email.or(phone),
            ocr_snippet: snippet,
            suggestions,
        };
    }

    // 9. Tabular Data
    if detect_table_data(trimmed) {
        return SelectionContextResponse {
            category_id: "table".to_string(),
            category_label: "數據 / 表格".to_string(),
            entity_preview: None,
            ocr_snippet: snippet,
            suggestions: vec![
                SmartSuggestion {
                    id: "to-md-table".to_string(),
                    label: "轉為 Markdown 表格".to_string(),
                    subtitle: None,
                    icon: "table".to_string(),
                    accent: "emerald".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: "請將圖片中的數據與表格精準轉成乾淨的 Markdown 表格，保留所有數值與單位。".to_string(),
                },
                SmartSuggestion {
                    id: "analyze-data".to_string(),
                    label: "解讀數據趨勢與異常".to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "sky".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: "請分析圖片中的數據或比較結果，指出關鍵結論、最大差異與異常值。".to_string(),
                },
            ],
        };
    }

    // 10. Foreign Language Text (Japanese Kana / Korean Hangul / Clean English Prose)
    let has_kana = trimmed
        .chars()
        .any(|c| ('\u{3040}'..='\u{30FF}').contains(&c));
    let has_hangul = trimmed
        .chars()
        .any(|c| ('\u{AC00}'..='\u{D7AF}').contains(&c));
    if has_kana || has_hangul || is_clean_translatable_prose(blocks) {
        return SelectionContextResponse {
            category_id: "foreign".to_string(),
            category_label: "外語內容".to_string(),
            entity_preview: None,
            ocr_snippet: snippet,
            suggestions: vec![
                SmartSuggestion {
                    id: "ar-translate".to_string(),
                    label: "原地覆蓋翻譯".to_string(),
                    subtitle: None,
                    icon: "translate".to_string(),
                    accent: "sky".to_string(),
                    action_type: "run_ar_translate".to_string(),
                    payload: String::new(),
                },
                SmartSuggestion {
                    id: "ai-vocab".to_string(),
                    label: "重點翻譯與單字解析".to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "purple".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: "請將圖片內容翻譯成流暢繁體中文（台灣用語），並補充關鍵專有名詞或重要片語解釋。".to_string(),
                },
                SmartSuggestion {
                    id: "ocr-select".to_string(),
                    label: "逐字反白複製".to_string(),
                    subtitle: None,
                    icon: "ocr".to_string(),
                    accent: "emerald".to_string(),
                    action_type: "run_ocr".to_string(),
                    payload: String::new(),
                },
            ],
        };
    }

    // 11. Pure Visual / Photo / Object (very little text + rich pixel variance)
    let text_len = trimmed.chars().filter(|c| !c.is_whitespace()).count();
    if text_len < 10 && visual_richness >= 22.0 {
        return SelectionContextResponse {
            category_id: "visual".to_string(),
            category_label: "視覺圖像".to_string(),
            entity_preview: None,
            ocr_snippet: snippet,
            suggestions: vec![
                SmartSuggestion {
                    id: "visual-lens".to_string(),
                    label: "視覺以圖搜圖".to_string(),
                    subtitle: Some("尋找來源或相似物品".to_string()),
                    icon: "search".to_string(),
                    accent: "sky".to_string(),
                    action_type: "google_lens".to_string(),
                    payload: String::new(),
                },
                SmartSuggestion {
                    id: "identify-obj".to_string(),
                    label: "辨識圖中物體／出處".to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "purple".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: "請辨識這張圖片中的主要物體、品牌型號、場景或可能出處，並說明重點特徵。".to_string(),
                },
                SmartSuggestion {
                    id: "describe-prompt".to_string(),
                    label: "提取圖像描述／風格".to_string(),
                    subtitle: None,
                    icon: "sparkles".to_string(),
                    accent: "amber".to_string(),
                    action_type: "ask_ai".to_string(),
                    payload: "請詳細描述這張圖片的構圖、配色、視覺風格與細節元素。".to_string(),
                },
            ],
        };
    }

    // 12. General Text / Document Fallback
    SelectionContextResponse {
        category_id: "general".to_string(),
        category_label: "智慧偵測".to_string(),
        entity_preview: None,
        ocr_snippet: snippet,
        suggestions: vec![
            SmartSuggestion {
                id: "gen-summary".to_string(),
                label: "重點條列摘要".to_string(),
                subtitle: None,
                icon: "sparkles".to_string(),
                accent: "sky".to_string(),
                action_type: "ask_ai".to_string(),
                payload: "請幫我精簡條列整理這個畫面的核心重點與結論。".to_string(),
            },
            SmartSuggestion {
                id: "gen-obsidian".to_string(),
                label: "轉為結構化筆記".to_string(),
                subtitle: None,
                icon: "table".to_string(),
                accent: "purple".to_string(),
                action_type: "ask_ai".to_string(),
                payload: "請將畫面中的知識與重點整理成乾淨的 Markdown 筆記結構（含關鍵術語與小結）。".to_string(),
            },
            SmartSuggestion {
                id: "gen-ocr".to_string(),
                label: "逐字選取複製".to_string(),
                subtitle: None,
                icon: "ocr".to_string(),
                accent: "emerald".to_string(),
                action_type: "run_ocr".to_string(),
                payload: String::new(),
            },
        ],
    }
}

pub fn analyze_image_context(img: &RgbaImage) -> SelectionContextResponse {
    let richness = estimate_visual_richness(img);
    let ocr_out = recognize_blocks_fast(img, true).ok();
    let (blocks, combined_text) = match ocr_out {
        Some(out) => {
            let txt = out
                .blocks
                .iter()
                .map(|b| b.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (out.blocks, txt)
        }
        None => (Vec::new(), String::new()),
    };
    classify_context_from_text(&combined_text, &blocks, richness)
}

fn escape_ics_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\r' => {}
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

fn sanitize_ics_dt(raw: &str) -> Result<String, String> {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if clean.len() == 15 && clean.as_bytes()[8] == b'T' {
        Ok(clean)
    } else {
        Err("無效的行事曆時間格式".to_string())
    }
}

pub fn export_and_open_ics_file(app: &AppHandle, json_payload: &str) -> Result<String, String> {
    let ev: IcsEventPayload = serde_json::from_str(json_payload)
        .map_err(|e| format!("解析行事曆事件資料失敗: {e}"))?;
    let dt_start = sanitize_ics_dt(&ev.start_iso)?;
    let dt_end = sanitize_ics_dt(&ev.end_iso)?;

    let dir = std::env::temp_dir().join("CircleToGemini");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建立行事曆暫存目錄失敗: {e}"))?;

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let file_path = dir.join(format!("event_{ts}.ics"));
    let uid = format!("{ts}@circle-to-gemini.local");

    let ics_content = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Circle to Gemini//Smart Schedule//ZH\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:{dt_start}\r\nDTSTART:{dt_start}\r\nDTEND:{dt_end}\r\nSUMMARY:{}\r\nLOCATION:{}\r\nDESCRIPTION:{}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        escape_ics_text(&ev.title),
        escape_ics_text(&ev.location),
        escape_ics_text(&ev.description)
    );

    std::fs::write(&file_path, ics_content.as_bytes())
        .map_err(|e| format!("寫入 .ics 檔案失敗: {e}"))?;

    app.opener()
        .open_path(file_path.to_string_lossy().as_ref(), None::<&str>)
        .map_err(|e| format!("無法以系統行事曆開啟 .ics 檔案: {e}"))?;

    Ok(file_path.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_product_with_foreign_currency() {
        let txt = "Sony WH-1000XM5 Wireless Headphones\nUS$ 298\nAdd to Cart Amazon";
        let res = classify_context_from_text(txt, &[], 15.0);
        assert_eq!(res.category_id, "product");
        assert!(res.suggestions.iter().any(|s| s.id == "shop-compare"));
        assert!(res.suggestions.iter().any(|s| s.id == "fx-twd"));
    }

    #[test]
    fn classifies_schedule_and_generates_gcal_and_ics() {
        let txt = "系統架構期中報告截止\n時間：2026/12/15 14:30\n地點：工程四館 204 室";
        let res = classify_context_from_text(txt, &[], 5.0);
        assert_eq!(res.category_id, "schedule");
        assert!(res
            .suggestions
            .iter()
            .any(|s| s.id == "gcal" && s.payload.contains("20261215T143000")));
        let ics = res.suggestions.iter().find(|s| s.id == "ics").unwrap();
        let parsed: IcsEventPayload = serde_json::from_str(&ics.payload).unwrap();
        assert_eq!(parsed.start_iso, "20261215T143000");
        assert_eq!(parsed.location, "工程四館 204 室");
    }

    #[test]
    fn classifies_taiwan_address_to_google_maps() {
        let txt = "好喝手搖飲\n新竹市東區大學路1001號";
        let res = classify_context_from_text(txt, &[], 10.0);
        assert_eq!(res.category_id, "location");
        assert!(res
            .suggestions
            .iter()
            .any(|s| s.id == "maps-nav" && s.payload.contains("google.com/maps/search")));
    }

    #[test]
    fn computes_unit_conversion_locally() {
        let txt = "350°F";
        let res = classify_context_from_text(txt, &[], 5.0);
        assert_eq!(res.category_id, "unit");
        assert_eq!(res.suggestions[0].action_type, "copy_text");
        assert!(res.suggestions[0].payload.contains("176.7"));
    }

    #[test]
    fn classifies_math_formula_and_error_trace() {
        let math_txt = "∫_0^∞ e^{-x^2} dx = √π / 2";
        let math_res = classify_context_from_text(math_txt, &[], 5.0);
        assert_eq!(math_res.category_id, "formula");
        assert_eq!(math_res.suggestions[0].action_type, "run_latex");

        let err_txt = "TypeError: Cannot read properties of undefined\nline 42; { foo(); }";
        let err_res = classify_context_from_text(err_txt, &[], 5.0);
        assert_eq!(err_res.category_id, "error");
        assert_eq!(err_res.suggestions[0].accent, "rose");
    }

    #[test]
    fn classifies_arxiv_and_email_and_pure_photo() {
        let arxiv_res = classify_context_from_text("See arXiv:2501.01234v2 for details", &[], 5.0);
        assert_eq!(arxiv_res.category_id, "paper");
        assert!(arxiv_res.suggestions[0].payload.contains("https://arxiv.org/abs/2501.01234v2"));

        let email_res = classify_context_from_text("聯絡信箱：prof.wang@nycu.edu.tw", &[], 5.0);
        assert_eq!(email_res.category_id, "contact");
        assert_eq!(email_res.suggestions[0].payload, "mailto:prof.wang@nycu.edu.tw");

        let photo_res = classify_context_from_text("", &[], 45.0);
        assert_eq!(photo_res.category_id, "visual");
        assert_eq!(photo_res.suggestions[0].action_type, "google_lens");
    }

    #[test]
    fn escapes_ics_special_characters() {
        assert_eq!(
            escape_ics_text("Room A, B; C\nLine\\2"),
            "Room A\\, B\\; C\\nLine\\\\2"
        );
    }
}

use image::RgbaImage;
use serde::Serialize;

#[derive(Debug, Clone)]
pub struct LocalOcrBlock {
    pub box_2d: [f64; 4], // [ymin, xmin, ymax, xmax] normalized 0..1000
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWordBox {
    #[serde(rename = "box_2d")]
    pub box_2d: [f64; 4], // [ymin, xmin, ymax, xmax] normalized 0..1000
    pub text: String,
    pub line_idx: usize,
    pub is_cjk: bool,
}

#[derive(Debug, Clone)]
pub struct LocalOcrOutput {
    pub blocks: Vec<LocalOcrBlock>,
    pub words: Vec<OcrWordBox>,
}

#[derive(Debug, Clone)]
struct RawWord {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    text: String,
}

#[derive(Debug, Clone)]
struct RawLine {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    h: f64,
    text: String,
    words: Vec<RawWord>,
}

#[cfg(target_os = "windows")]
fn run_engine_on_bitmap(
    engine: &windows::Media::Ocr::OcrEngine,
    bitmap: &windows::Graphics::Imaging::SoftwareBitmap,
) -> Result<Vec<RawLine>, String> {
    let result = engine
        .RecognizeAsync(bitmap)
        .map_err(|e| format!("OcrEngine::RecognizeAsync 失敗: {e}"))?
        .get()
        .map_err(|e| format!("OcrEngine 等待結果失敗: {e}"))?;

    let lines = result
        .Lines()
        .map_err(|e| format!("取得 OCR Lines 失敗: {e}"))?;

    let mut out = Vec::new();
    let count = lines.Size().unwrap_or(0);
    for i in 0..count {
        let Ok(line) = lines.GetAt(i) else { continue };
        let text = line
            .Text()
            .map(|h| h.to_string_lossy())
            .unwrap_or_default()
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }
        let Ok(words) = line.Words() else { continue };
        let wcount = words.Size().unwrap_or(0);
        if wcount == 0 {
            continue;
        }

        let mut x1 = f64::INFINITY;
        let mut y1 = f64::INFINITY;
        let mut x2 = f64::NEG_INFINITY;
        let mut y2 = f64::NEG_INFINITY;
        let mut line_words = Vec::with_capacity(wcount as usize);
        for j in 0..wcount {
            if let Ok(word) = words.GetAt(j) {
                let wtext = word
                    .Text()
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_default();
                if let Ok(r) = word.BoundingRect() {
                    let wx1 = r.X as f64;
                    let wy1 = r.Y as f64;
                    let wx2 = wx1 + r.Width as f64;
                    let wy2 = wy1 + r.Height as f64;
                    if wx1 < x1 {
                        x1 = wx1;
                    }
                    if wy1 < y1 {
                        y1 = wy1;
                    }
                    if wx2 > x2 {
                        x2 = wx2;
                    }
                    if wy2 > y2 {
                        y2 = wy2;
                    }
                    if !wtext.is_empty() && wx2 > wx1 && wy2 > wy1 {
                        line_words.push(RawWord {
                            x1: wx1,
                            y1: wy1,
                            x2: wx2,
                            y2: wy2,
                            text: wtext,
                        });
                    }
                }
            }
        }
        if x1.is_finite() && y1.is_finite() && x2 > x1 && y2 > y1 {
            out.push(RawLine {
                x1,
                y1,
                x2,
                y2,
                h: y2 - y1,
                text,
                words: line_words,
            });
        }
    }
    Ok(out)
}

/// Runs hardware-accelerated Windows native WinRT OCR in ~30–60ms directly on an in-memory RgbaImage.
/// Automatically groups closely spaced lines of the same paragraph into clean non-overlapping blocks.
#[cfg(target_os = "windows")]
pub fn recognize_blocks_fast(
    img: &RgbaImage,
    prefer_cjk_source: bool,
) -> Result<LocalOcrOutput, String> {
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let w = img.width();
    let h = img.height();
    if w < 8 || h < 8 {
        return Ok(LocalOcrOutput {
            blocks: Vec::new(),
            words: Vec::new(),
        });
    }

    let writer = DataWriter::new().map_err(|e| format!("DataWriter 建立失敗: {e}"))?;
    writer
        .WriteBytes(img.as_raw())
        .map_err(|e| format!("寫入像素緩衝失敗: {e}"))?;
    let buf = writer
        .DetachBuffer()
        .map_err(|e| format!("DetachBuffer 失敗: {e}"))?;

    let rgba_bmp = SoftwareBitmap::CreateCopyFromBuffer(
        &buf,
        BitmapPixelFormat::Rgba8,
        w as i32,
        h as i32,
    )
    .map_err(|e| format!("建立 SoftwareBitmap 失敗: {e}"))?;

    let bgra_bmp = SoftwareBitmap::Convert(&rgba_bmp, BitmapPixelFormat::Bgra8)
        .unwrap_or(rgba_bmp);

    // Pick best installed recognizer language:
    // Note: Windows `ja` OCR handles Japanese Kana + Kanji + English simultaneously!
    let preferred_tags: &[&str] = if prefer_cjk_source {
        &["zh-Hant-TW", "ja", "zh-Hans-CN", "en-US"]
    } else {
        &["ja", "en-US", "zh-Hant-TW"]
    };

    let mut engine: Option<OcrEngine> = None;
    let mut used_tag = "";
    for tag in preferred_tags {
        if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(*tag)) {
            if OcrEngine::IsLanguageSupported(&lang).unwrap_or(false) {
                if let Ok(eng) = OcrEngine::TryCreateFromLanguage(&lang) {
                    engine = Some(eng);
                    used_tag = tag;
                    break;
                }
            }
        }
    }
    if engine.is_none() {
        engine = OcrEngine::TryCreateFromUserProfileLanguages().ok();
    }

    let Some(eng) = engine else {
        return Err("未安裝可用的 Windows OCR 語言套件".to_string());
    };

    let mut raw_lines = run_engine_on_bitmap(&eng, &bgra_bmp)?;

    // If `ja` ran on a pure English page or found nothing, fallback to `en-US` / `zh-Hant-TW`
    if raw_lines.is_empty() && used_tag != "en-US" {
        if let Ok(lang) = Language::CreateLanguage(&HSTRING::from("en-US")) {
            if let Ok(alt) = OcrEngine::TryCreateFromLanguage(&lang) {
                if let Ok(alt_lines) = run_engine_on_bitmap(&alt, &bgra_bmp) {
                    raw_lines = alt_lines;
                }
            }
        }
    }
    if raw_lines.is_empty() && used_tag != "zh-Hant-TW" {
        if let Ok(lang) = Language::CreateLanguage(&HSTRING::from("zh-Hant-TW")) {
            if let Ok(alt) = OcrEngine::TryCreateFromLanguage(&lang) {
                if let Ok(alt_lines) = run_engine_on_bitmap(&alt, &bgra_bmp) {
                    raw_lines = alt_lines;
                }
            }
        }
    }

    if raw_lines.is_empty() {
        return Ok(LocalOcrOutput {
            blocks: Vec::new(),
            words: Vec::new(),
        });
    }

    // Sort top-to-bottom, then left-to-right
    raw_lines.sort_by(|a, b| {
        a.y1.partial_cmp(&b.y1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.x1.partial_cmp(&b.x1).unwrap_or(std::cmp::Ordering::Equal))
    });

    let wf = w as f64;
    let hf = h as f64;

    // Build exact word-level boxes in reading order for direct drag selection
    let mut word_boxes: Vec<OcrWordBox> = Vec::new();
    for (line_idx, line) in raw_lines.iter().enumerate() {
        for wd in &line.words {
            let is_cjk = wd.text.chars().any(|c| {
                ('\u{3040}'..='\u{30FF}').contains(&c)
                    || ('\u{4E00}'..='\u{9FFF}').contains(&c)
                    || ('\u{3000}'..='\u{303F}').contains(&c)
                    || ('\u{FF00}'..='\u{FFEF}').contains(&c)
            });
            word_boxes.push(OcrWordBox {
                box_2d: [
                    ((wd.y1 / hf) * 1000.0).clamp(0.0, 1000.0),
                    ((wd.x1 / wf) * 1000.0).clamp(0.0, 1000.0),
                    ((wd.y2 / hf) * 1000.0).clamp(0.0, 1000.0),
                    ((wd.x2 / wf) * 1000.0).clamp(0.0, 1000.0),
                ],
                text: wd.text.clone(),
                line_idx,
                is_cjk,
            });
        }
    }

    // Group adjacent lines into natural paragraphs for coherent translation & clean visual blocks
    struct Para {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        last_y2: f64,
        last_x1: f64,
        avg_h: f64,
        line_count: usize,
        lines: Vec<String>,
    }

    let mut paras: Vec<Para> = Vec::new();
    for line in raw_lines {
        let mut merged = false;
        for p in paras.iter_mut().rev().take(4) {
            let v_gap = line.y1 - p.last_y2;
            let h_ratio = line.h / p.avg_h.max(1.0);
            let left_aligned = (line.x1 - p.last_x1).abs() <= (p.avg_h * 2.4).max(40.0);
            let horiz_overlap = line.x1 < p.x2 && line.x2 > p.x1;

            if v_gap >= -p.avg_h * 0.35
                && v_gap <= p.avg_h * 1.15
                && (0.65..=1.55).contains(&h_ratio)
                && (left_aligned || horiz_overlap)
            {
                p.x1 = p.x1.min(line.x1);
                p.y1 = p.y1.min(line.y1);
                p.x2 = p.x2.max(line.x2);
                p.y2 = p.y2.max(line.y2);
                p.last_y2 = line.y2;
                p.last_x1 = line.x1;
                p.avg_h = (p.avg_h * (p.line_count as f64) + line.h) / ((p.line_count + 1) as f64);
                p.line_count += 1;
                p.lines.push(line.text.clone());
                merged = true;
                break;
            }
        }
        if !merged {
            paras.push(Para {
                x1: line.x1,
                y1: line.y1,
                x2: line.x2,
                y2: line.y2,
                last_y2: line.y2,
                last_x1: line.x1,
                avg_h: line.h,
                line_count: 1,
                lines: vec![line.text],
            });
        }
    }

    let blocks = paras
        .into_iter()
        .map(|p| {
            let joined = p.lines.join("\n");
            LocalOcrBlock {
                box_2d: [
                    ((p.y1 / hf) * 1000.0).clamp(0.0, 1000.0),
                    ((p.x1 / wf) * 1000.0).clamp(0.0, 1000.0),
                    ((p.y2 / hf) * 1000.0).clamp(0.0, 1000.0),
                    ((p.x2 / wf) * 1000.0).clamp(0.0, 1000.0),
                ],
                text: joined,
            }
        })
        .collect();

    Ok(LocalOcrOutput {
        blocks,
        words: word_boxes,
    })
}

#[cfg(not(target_os = "windows"))]
pub fn recognize_blocks_fast(
    _img: &RgbaImage,
    _prefer_cjk_source: bool,
) -> Result<LocalOcrOutput, String> {
    Ok(LocalOcrOutput {
        blocks: Vec::new(),
        words: Vec::new(),
    })
}

/// Checks whether local Windows OCR extracted meaningful English or Japanese prose.
/// Uses strict English stopword verification so Japanese/Korean pages with a few ASCII handles
/// or URLs (e.g. `@ASMR-listener`, `youtube.com`) NEVER falsely trigger en-US OCR!
pub fn is_clean_translatable_prose(blocks: &[LocalOcrBlock]) -> bool {
    if blocks.is_empty() {
        return false;
    }

    const EN_STOPWORDS: &[&str] = &[
        "the", "and", "is", "to", "of", "in", "for", "that", "with", "this", "you", "are",
        "have", "was", "from", "not", "but", "can", "will", "what", "how", "about", "just",
        "like", "your", "when", "more", "some", "into", "than", "been", "very", "also",
    ];

    let mut kana_chars = 0usize;
    let mut weird_glyphs = 0usize;
    let mut stopword_hits = 0usize;
    let mut alpha_words = 0usize;

    for b in blocks {
        for ch in b.text.chars() {
            if ('\u{3040}'..='\u{30FF}').contains(&ch) {
                kana_chars += 1;
            } else if matches!(ch, 'Æ' | 'æ' | 'Ø' | 'ø' | 'ß' | '§' | '¤' | '¦' | '¬') {
                weird_glyphs += 1;
            }
        }
        for raw_w in b.text.split_whitespace() {
            let clean: String = raw_w
                .chars()
                .filter(|c| c.is_ascii_alphabetic())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            if clean.len() >= 2 {
                alpha_words += 1;
                if EN_STOPWORDS.contains(&clean.as_str()) {
                    stopword_hits += 1;
                }
            }
        }
    }

    // Valid Japanese prose (when ja-JP Windows OCR is installed) OR genuine English sentences
    let has_clean_japanese = kana_chars >= 6 && weird_glyphs == 0;
    let has_clean_english = stopword_hits >= 3 && alpha_words >= 8 && weird_glyphs == 0;
    has_clean_japanese || has_clean_english
}

/// Fast concurrent translation of extracted OCR blocks via MyMemory public API (~0.8–1.4s).
pub async fn translate_blocks_fast_http(
    texts: &[String],
    target_lang: &str,
) -> Result<Vec<String>, String> {
    use futures_util::future::join_all;
    use serde_json::Value;

    let tl = if target_lang.contains("English") {
        "en"
    } else if target_lang.contains("日本") || target_lang.contains("Japanese") {
        "ja"
    } else {
        "zh-TW"
    };

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(7))
        .build()
        .map_err(|e| format!("建立 HTTP 用戶端失敗: {e}"))?;

    let futs = texts.iter().map(|orig| {
        let client = client.clone();
        let text = orig.trim().to_string();
        let tl = tl.to_string();
        async move {
            if text.is_empty() {
                return Ok(String::new());
            }
            let total_chars = text.chars().count().max(1);
            let kana_chars = text
                .chars()
                .filter(|c| ('\u{3040}'..='\u{30FF}').contains(c))
                .count();
            let cjk_chars = text
                .chars()
                .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
                .count();
            let ascii_alpha = text.chars().filter(|c| c.is_ascii_alphabetic()).count();

            let is_japanese = kana_chars >= 1;
            let is_chinese = !is_japanese && (cjk_chars as f64 / total_chars as f64) > 0.25;

            // Skip numbers / pure symbols / URLs / single short tokens
            if !is_japanese && !is_chinese && ascii_alpha < 3 {
                return Ok(text);
            }
            if tl == "zh-TW" && is_chinese {
                return Ok(text);
            }
            if tl == "en" && !is_chinese && !is_japanese {
                return Ok(text);
            }
            if tl == "ja" && is_japanese {
                return Ok(text);
            }

            let sl = if is_japanese {
                "ja"
            } else if is_chinese {
                "zh-TW"
            } else {
                "en"
            };
            let langpair = format!("{sl}|{tl}");

            let chunks = split_for_query(&text, 420);
            let mut translated_parts = Vec::with_capacity(chunks.len());
            for chunk in chunks {
                let resp = client
                    .get("https://api.mymemory.translated.net/get")
                    .query(&[("q", chunk.as_str()), ("langpair", langpair.as_str())])
                    .send()
                    .await
                    .map_err(|e| format!("翻譯連線失敗: {e}"))?;

                let val: Value = resp
                    .json()
                    .await
                    .map_err(|e| format!("解析翻譯回應失敗: {e}"))?;

                let status = val
                    .get("responseStatus")
                    .and_then(|s| s.as_i64())
                    .unwrap_or(200);
                if status != 200 {
                    return Err(format!("翻譯服務回傳狀態 {status}"));
                }

                let translated = val
                    .pointer("/responseData/translatedText")
                    .and_then(|t| t.as_str())
                    .unwrap_or(&chunk)
                    .to_string();
                translated_parts.push(translated);
            }

            Ok(translated_parts.join(" "))
        }
    });

    let results = join_all(futs).await;
    let mut out = Vec::with_capacity(results.len());
    for r in results {
        out.push(r?);
    }
    Ok(out)
}

fn split_for_query(text: &str, max_bytes: usize) -> Vec<String> {
    if text.len() <= max_bytes {
        return vec![text.to_string()];
    }
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() && cur.len() + word.len() + 1 > max_bytes {
            chunks.push(cur);
            cur = String::new();
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

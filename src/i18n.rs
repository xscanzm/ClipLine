#[inline]
pub fn t<'a>(is_zh: bool, zh: &'a str, en: &'a str) -> &'a str {
    if is_zh { zh } else { en }
}

pub fn format_auto_clear_label(hours: u32, is_zh: bool) -> String {
    if hours == 0 {
        return t(is_zh, "已关闭", "Off").to_string();
    }
    match (hours, is_zh) {
        (24, true) => "24 小时".to_string(),
        (24, false) => "24h".to_string(),
        (48, true) => "48 小时".to_string(),
        (48, false) => "48h".to_string(),
        (168, true) => "7 天".to_string(),
        (168, false) => "7d".to_string(),
        (h, true) if h > 48 && h % 24 == 0 => format!("{} 天", h / 24),
        (h, false) if h > 48 && h % 24 == 0 => format!("{}d", h / 24),
        (h, true) => format!("{h} 小时"),
        (h, false) => format!("{h}h"),
    }
}

pub fn format_time_ago(diff_secs: f64, is_zh: bool) -> String {
    let diff = diff_secs.max(0.0);
    if diff < 60.0 {
        t(is_zh, "刚刚", "now").to_string()
    } else if diff < 3600.0 {
        format!("{}m", (diff / 60.0) as u64)
    } else if diff < 86400.0 {
        format!("{}h", (diff / 3600.0) as u64)
    } else {
        format!("{}d", (diff / 86400.0) as u64)
    }
}

pub fn memo_color_name(idx: u8, is_zh: bool) -> &'static str {
    match (idx % 4, is_zh) {
        (0, true) => "暖米白",
        (0, false) => "Warm Ivory",
        (1, true) => "薄荷绿",
        (1, false) => "Soft Mint",
        (2, true) => "淡樱粉",
        (2, false) => "Soft Blush",
        (_, true) => "柔薰衣草",
        (_, false) => "Soft Lavender",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilingual_helpers_and_labels() {
        assert_eq!(format_time_ago(12.0, true), "刚刚");
        assert_eq!(format_time_ago(12.0, false), "now");
        assert_eq!(format_time_ago(125.0, false), "2m");
        assert_eq!(format_auto_clear_label(0, true), "已关闭");
        assert_eq!(format_auto_clear_label(0, false), "Off");
        assert_eq!(format_auto_clear_label(72, true), "3 天");
        assert_eq!(format_auto_clear_label(72, false), "3d");
    }
}

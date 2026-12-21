//! Translation direction defaults.

/// Chinese text is translated to English; everything else defaults to Chinese.
///
/// ponytail: Han characters are a heuristic, not language detection; use a
/// detector if Japanese or mixed-language input needs accurate classification.
pub fn target_language(text: &str) -> &'static str {
    if text.chars().any(|c| {
        matches!(c as u32,
        0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff |
        0x20000..=0x2fa1f | 0x30000..=0x323af)
    }) {
        "en"
    } else {
        "zh"
    }
}

#[cfg(test)]
mod tests {
    use super::target_language;

    #[test]
    fn defaults_to_the_opposite_language() {
        assert_eq!(target_language("你好，世界"), "en");
        assert_eq!(target_language("English"), "zh");
        assert_eq!(target_language("𠀀"), "en");
        assert_eq!(target_language(""), "zh");
    }
}

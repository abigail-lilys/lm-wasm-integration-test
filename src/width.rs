//! CrySirror-compatible Japanese narrow/wide character conversion.

const NARROW: &str = "｡｢｣､･ｦｧｨｩｪｫｬｭｮｯｰｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝﾞﾟ";

const WIDE: &str =
    "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゛゜";

const MARKED: &[(char, char, char)] = &[
    ('ｦ', 'ﾞ', 'ヺ'),
    ('ｳ', 'ﾞ', 'ヴ'),
    ('ｶ', 'ﾞ', 'ガ'),
    ('ｷ', 'ﾞ', 'ギ'),
    ('ｸ', 'ﾞ', 'グ'),
    ('ｹ', 'ﾞ', 'ゲ'),
    ('ｺ', 'ﾞ', 'ゴ'),
    ('ｻ', 'ﾞ', 'ザ'),
    ('ｼ', 'ﾞ', 'ジ'),
    ('ｽ', 'ﾞ', 'ズ'),
    ('ｾ', 'ﾞ', 'ゼ'),
    ('ｿ', 'ﾞ', 'ゾ'),
    ('ﾀ', 'ﾞ', 'ダ'),
    ('ﾁ', 'ﾞ', 'ヂ'),
    ('ﾂ', 'ﾞ', 'ヅ'),
    ('ﾃ', 'ﾞ', 'デ'),
    ('ﾄ', 'ﾞ', 'ド'),
    ('ﾊ', 'ﾞ', 'バ'),
    ('ﾊ', 'ﾟ', 'パ'),
    ('ﾋ', 'ﾞ', 'ビ'),
    ('ﾋ', 'ﾟ', 'ピ'),
    ('ﾌ', 'ﾞ', 'ブ'),
    ('ﾌ', 'ﾟ', 'プ'),
    ('ﾍ', 'ﾞ', 'ベ'),
    ('ﾍ', 'ﾟ', 'ペ'),
    ('ﾎ', 'ﾞ', 'ボ'),
    ('ﾎ', 'ﾟ', 'ポ'),
    ('ﾜ', 'ﾞ', 'ヷ'),
];

pub fn convert(text: &str, wide: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        if wide {
            if let Some(&next) = chars.peek() {
                if let Some((_, _, composed)) = MARKED
                    .iter()
                    .copied()
                    .find(|(base, mark, _)| *base == c && *mark == next)
                {
                    chars.next();
                    out.push(composed);
                    continue;
                }
            }

            let converted = match c {
                ' ' => '　',
                '!'..='~' => char::from_u32(c as u32 + 0xFEE0).unwrap(),
                '｡'..='ﾟ' => WIDE.chars().nth((c as u32 - 0xFF61) as usize).unwrap(),
                _ => c,
            };
            out.push(converted);
        } else if let Some((base, mark, _)) = MARKED
            .iter()
            .copied()
            .find(|(_, _, composed)| *composed == c)
        {
            out.push(base);
            out.push(mark);
        } else {
            let converted = match c {
                '　' => ' ',
                '！'..='～' => char::from_u32(c as u32 - 0xFEE0).unwrap(),
                _ => WIDE
                    .chars()
                    .zip(NARROW.chars())
                    .find(|(wide_char, _)| *wide_char == c)
                    .map_or(c, |(_, narrow_char)| narrow_char),
            };
            out.push(converted);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_punctuation_and_voiced_kana_round_trip() {
        let narrow = "今日は2月15日! ｶﾞｯﾂﾎﾟｰｽﾞ｡①";
        let wide = "今日は２月１５日！　ガッツポーズ。①";
        assert_eq!(convert(narrow, true), wide);
        assert_eq!(convert(wide, false), narrow);
    }

    #[test]
    fn marked_kana_pairs() {
        assert_eq!(convert("ｳﾞｶﾞﾊﾟ", true), "ヴガパ");
        assert_eq!(convert("ヴガパ", false), "ｳﾞｶﾞﾊﾟ");
    }

    #[test]
    fn only_width_variants_change() {
        assert_eq!(convert("①漢字ABC", true), "①漢字ＡＢＣ");
        assert_eq!(convert("①漢字ＡＢＣ", false), "①漢字ABC");
    }
}

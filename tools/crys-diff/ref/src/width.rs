// SPDX-License-Identifier: MPL-2.0
//! Japanese width pairs. Only width variants change; other compatibility
//! characters in the same string keep their original spelling.
const NARROW: &str = "｡｢｣､･ｦｧｨｩｪｫｬｭｮｯｰｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝﾞﾟ";
const WIDE: &str = "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゛゜";
const MARKED: &[(char,char,char)] = &[
    ('ｦ','ﾞ','ヺ'),
    ('ｳ','ﾞ','ヴ'),
    ('ｶ','ﾞ','ガ'),
    ('ｷ','ﾞ','ギ'),
    ('ｸ','ﾞ','グ'),
    ('ｹ','ﾞ','ゲ'),
    ('ｺ','ﾞ','ゴ'),
    ('ｻ','ﾞ','ザ'),
    ('ｼ','ﾞ','ジ'),
    ('ｽ','ﾞ','ズ'),
    ('ｾ','ﾞ','ゼ'),
    ('ｿ','ﾞ','ゾ'),
    ('ﾀ','ﾞ','ダ'),
    ('ﾁ','ﾞ','ヂ'),
    ('ﾂ','ﾞ','ヅ'),
    ('ﾃ','ﾞ','デ'),
    ('ﾄ','ﾞ','ド'),
    ('ﾊ','ﾞ','バ'),
    ('ﾊ','ﾟ','パ'),
    ('ﾋ','ﾞ','ビ'),
    ('ﾋ','ﾟ','ピ'),
    ('ﾌ','ﾞ','ブ'),
    ('ﾌ','ﾟ','プ'),
    ('ﾍ','ﾞ','ベ'),
    ('ﾍ','ﾟ','ペ'),
    ('ﾎ','ﾞ','ボ'),
    ('ﾎ','ﾟ','ポ'),
    ('ﾜ','ﾞ','ヷ'),
];

pub fn convert(text: &str, wide: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if wide {
            if let Some(&mark) = chars.peek()
                && let Some(&(_,_,composed)) = MARKED.iter().find(|&&(base,m,_)| base == c && m == mark)
            {
                chars.next();
                out.push(composed);
                continue;
            }
            out.push(match c {
                ' ' => '　',
                '!'..='~' => char::from_u32(c as u32 + 0xfee0).unwrap(),
                '｡'..='ﾟ' => WIDE.chars().nth((c as u32 - 0xff61) as usize).unwrap(),
                _ => c,
            });
        } else if let Some(&(base,mark,_)) = MARKED.iter().find(|&&(_,_,composed)| composed == c) {
            out.extend([base,mark]);
        } else {
            out.push(match c {
                '　' => ' ',
                '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap(),
                _ => WIDE.chars().zip(NARROW.chars()).find(|&(w,_)| w == c).map_or(c,|(_,n)| n),
            });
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
        assert_eq!(convert(narrow,true),wide);
        assert_eq!(convert(wide,false),narrow);
    }
}

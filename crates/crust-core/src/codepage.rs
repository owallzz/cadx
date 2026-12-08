//! AutoCAD drawing codepages and text encoding utilities.

use encoding_rs::Encoding;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Character encoding codepage used by pre-R2007 DWG/DXF drawings (`$DWGCODEPAGE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u16)]
pub enum CodePage {
    Undefined = 0,
    Ascii = 1,
    Iso8859_1 = 2,
    Iso8859_2 = 3,
    Iso8859_3 = 4,
    Iso8859_4 = 5,
    Iso8859_5 = 6,
    Iso8859_6 = 7,
    Iso8859_7 = 8,
    Iso8859_8 = 9,
    Iso8859_9 = 10,
    Dos437 = 11,
    Dos850 = 12,
    Dos852 = 13,
    Dos855 = 14,
    Dos857 = 15,
    Dos860 = 16,
    Dos861 = 17,
    Dos863 = 18,
    Dos864 = 19,
    Dos865 = 20,
    Dos869 = 21,
    Dos932 = 22,
    MacRoman = 23,
    Big5 = 24,
    Ksc5601 = 25,
    Johab = 26,
    Dos866 = 27,
    Ansi1250 = 28,
    Ansi1251 = 29,
    #[default]
    Ansi1252 = 30,
    Gb2312 = 31,
    Ansi1253 = 32,
    Ansi1254 = 33,
    Ansi1255 = 34,
    Ansi1256 = 35,
    Ansi1257 = 36,
    Ansi874 = 37,
    Ansi932 = 38,
    Ansi936 = 39,
    Ansi949 = 40,
    Ansi950 = 41,
    Ansi1361 = 42,
    Utf16 = 43,
    Ansi1258 = 45,
    Utf8 = 65001,
}

impl CodePage {
    /// Converts a DWG numeric codepage identifier (`u16` in header) to [`CodePage`].
    pub const fn from_dwg_id(id: u16) -> Self {
        match id {
            0 => Self::Undefined,
            1 => Self::Ascii,
            2 => Self::Iso8859_1,
            3 => Self::Iso8859_2,
            4 => Self::Iso8859_3,
            5 => Self::Iso8859_4,
            6 => Self::Iso8859_5,
            7 => Self::Iso8859_6,
            8 => Self::Iso8859_7,
            9 => Self::Iso8859_8,
            10 => Self::Iso8859_9,
            11 => Self::Dos437,
            12 => Self::Dos850,
            13 => Self::Dos852,
            14 => Self::Dos855,
            15 => Self::Dos857,
            16 => Self::Dos860,
            17 => Self::Dos861,
            18 => Self::Dos863,
            19 => Self::Dos864,
            20 => Self::Dos865,
            21 => Self::Dos869,
            22 => Self::Dos932,
            23 => Self::MacRoman,
            24 => Self::Big5,
            25 => Self::Ksc5601,
            26 => Self::Johab,
            27 => Self::Dos866,
            28 => Self::Ansi1250,
            29 => Self::Ansi1251,
            30 => Self::Ansi1252,
            31 => Self::Gb2312,
            32 => Self::Ansi1253,
            33 => Self::Ansi1254,
            34 => Self::Ansi1255,
            35 => Self::Ansi1256,
            36 => Self::Ansi1257,
            37 => Self::Ansi874,
            38 => Self::Ansi932,
            39 => Self::Ansi936,
            40 => Self::Ansi949,
            41 => Self::Ansi950,
            42 => Self::Ansi1361,
            43 => Self::Utf16,
            45 => Self::Ansi1258,
            65001 => Self::Utf8,
            // Some writers embed Windows codepage numbers directly:
            1250 => Self::Ansi1250,
            1251 => Self::Ansi1251,
            1252 => Self::Ansi1252,
            1253 => Self::Ansi1253,
            1254 => Self::Ansi1254,
            1255 => Self::Ansi1255,
            1256 => Self::Ansi1256,
            1257 => Self::Ansi1257,
            1258 => Self::Ansi1258,
            932 => Self::Ansi932,
            936 => Self::Ansi936,
            949 => Self::Ansi949,
            950 => Self::Ansi950,
            874 => Self::Ansi874,
            437 => Self::Dos437,
            850 => Self::Dos850,
            866 => Self::Dos866,
            _ => Self::Ansi1252,
        }
    }

    /// Returns the numeric DWG header codepage ID.
    pub const fn to_dwg_id(self) -> u16 {
        self as u16
    }

    /// Parses a DXF `$DWGCODEPAGE` string (e.g. `"ANSI_1252"`, `"UTF-8"`, `"dos437"`).
    pub fn from_dxf_name(name: &str) -> Self {
        let norm = name.trim().to_ascii_uppercase().replace('-', "_");
        match norm.as_str() {
            "ASCII" => Self::Ascii,
            "ISO8859_1" | "ISO_8859_1" => Self::Iso8859_1,
            "ISO8859_2" | "ISO_8859_2" => Self::Iso8859_2,
            "ISO8859_3" | "ISO_8859_3" => Self::Iso8859_3,
            "ISO8859_4" | "ISO_8859_4" => Self::Iso8859_4,
            "ISO8859_5" | "ISO_8859_5" => Self::Iso8859_5,
            "ISO8859_6" | "ISO_8859_6" => Self::Iso8859_6,
            "ISO8859_7" | "ISO_8859_7" => Self::Iso8859_7,
            "ISO8859_8" | "ISO_8859_8" => Self::Iso8859_8,
            "ISO8859_9" | "ISO_8859_9" => Self::Iso8859_9,
            "DOS437" | "CP437" => Self::Dos437,
            "DOS850" | "CP850" => Self::Dos850,
            "DOS852" | "CP852" => Self::Dos852,
            "DOS855" | "CP855" => Self::Dos855,
            "DOS857" | "CP857" => Self::Dos857,
            "DOS860" | "CP860" => Self::Dos860,
            "DOS861" | "CP861" => Self::Dos861,
            "DOS863" | "CP863" => Self::Dos863,
            "DOS864" | "CP864" => Self::Dos864,
            "DOS865" | "CP865" => Self::Dos865,
            "DOS869" | "CP869" => Self::Dos869,
            "DOS866" | "CP866" => Self::Dos866,
            "DOS932" | "CP932" | "ANSI_932" | "SHIFT_JIS" => Self::Ansi932,
            "MAC_ROMAN" | "MACINTOSH" => Self::MacRoman,
            "BIG5" | "ANSI_950" | "CP950" => Self::Ansi950,
            "KSC5601" | "ANSI_949" | "CP949" => Self::Ansi949,
            "JOHAB" | "ANSI_1361" => Self::Ansi1361,
            "ANSI_1250" | "CP1250" | "WINDOWS_1250" => Self::Ansi1250,
            "ANSI_1251" | "CP1251" | "WINDOWS_1251" => Self::Ansi1251,
            "ANSI_1252" | "CP1252" | "WINDOWS_1252" => Self::Ansi1252,
            "GB2312" | "ANSI_936" | "CP936" => Self::Ansi936,
            "ANSI_1253" | "CP1253" | "WINDOWS_1253" => Self::Ansi1253,
            "ANSI_1254" | "CP1254" | "WINDOWS_1254" => Self::Ansi1254,
            "ANSI_1255" | "CP1255" | "WINDOWS_1255" => Self::Ansi1255,
            "ANSI_1256" | "CP1256" | "WINDOWS_1256" => Self::Ansi1256,
            "ANSI_1257" | "CP1257" | "WINDOWS_1257" => Self::Ansi1257,
            "ANSI_1258" | "CP1258" | "WINDOWS_1258" => Self::Ansi1258,
            "ANSI_874" | "CP874" | "WINDOWS_874" => Self::Ansi874,
            "UTF_8" | "UTF8" => Self::Utf8,
            _ => Self::Ansi1252,
        }
    }

    /// Returns the canonical DXF `$DWGCODEPAGE` string.
    pub const fn to_dxf_name(self) -> &'static str {
        match self {
            Self::Undefined => "ANSI_1252",
            Self::Ascii => "ASCII",
            Self::Iso8859_1 => "ISO8859_1",
            Self::Iso8859_2 => "ISO8859_2",
            Self::Iso8859_3 => "ISO8859_3",
            Self::Iso8859_4 => "ISO8859_4",
            Self::Iso8859_5 => "ISO8859_5",
            Self::Iso8859_6 => "ISO8859_6",
            Self::Iso8859_7 => "ISO8859_7",
            Self::Iso8859_8 => "ISO8859_8",
            Self::Iso8859_9 => "ISO8859_9",
            Self::Dos437 => "dos437",
            Self::Dos850 => "dos850",
            Self::Dos852 => "dos852",
            Self::Dos855 => "dos855",
            Self::Dos857 => "dos857",
            Self::Dos860 => "dos860",
            Self::Dos861 => "dos861",
            Self::Dos863 => "dos863",
            Self::Dos864 => "dos864",
            Self::Dos865 => "dos865",
            Self::Dos869 => "dos869",
            Self::Dos932 => "dos932",
            Self::MacRoman => "mac-roman",
            Self::Big5 => "big5",
            Self::Ksc5601 => "ksc5601",
            Self::Johab => "johab",
            Self::Dos866 => "dos866",
            Self::Ansi1250 => "ANSI_1250",
            Self::Ansi1251 => "ANSI_1251",
            Self::Ansi1252 => "ANSI_1252",
            Self::Gb2312 => "gb2312",
            Self::Ansi1253 => "ANSI_1253",
            Self::Ansi1254 => "ANSI_1254",
            Self::Ansi1255 => "ANSI_1255",
            Self::Ansi1256 => "ANSI_1256",
            Self::Ansi1257 => "ANSI_1257",
            Self::Ansi874 => "ANSI_874",
            Self::Ansi932 => "ANSI_932",
            Self::Ansi936 => "ANSI_936",
            Self::Ansi949 => "ANSI_949",
            Self::Ansi950 => "ANSI_950",
            Self::Ansi1361 => "ANSI_1361",
            Self::Utf16 => "ANSI_1252",
            Self::Ansi1258 => "ANSI_1258",
            Self::Utf8 => "UTF-8",
        }
    }

    /// Maps this codepage to the closest `encoding_rs::Encoding`.
    pub fn encoding(self) -> &'static Encoding {
        match self {
            Self::Utf8 => encoding_rs::UTF_8,
            Self::Iso8859_1 | Self::Undefined | Self::Ascii | Self::Ansi1252 | Self::Utf16 => {
                encoding_rs::WINDOWS_1252
            }
            Self::Iso8859_2 => encoding_rs::ISO_8859_2,
            Self::Iso8859_3 => encoding_rs::ISO_8859_3,
            Self::Iso8859_4 => encoding_rs::ISO_8859_4,
            Self::Iso8859_5 => encoding_rs::ISO_8859_5,
            Self::Iso8859_6 => encoding_rs::ISO_8859_6,
            Self::Iso8859_7 => encoding_rs::ISO_8859_7,
            Self::Iso8859_8 => encoding_rs::ISO_8859_8,
            Self::Iso8859_9 => encoding_rs::WINDOWS_1254,
            Self::Dos866 => encoding_rs::IBM866,
            Self::MacRoman => encoding_rs::MACINTOSH,
            Self::Dos932 | Self::Ansi932 => encoding_rs::SHIFT_JIS,
            Self::Big5 | Self::Ansi950 => encoding_rs::BIG5,
            Self::Ksc5601 | Self::Ansi949 | Self::Johab | Self::Ansi1361 => encoding_rs::EUC_KR,
            Self::Gb2312 | Self::Ansi936 => encoding_rs::GBK,
            Self::Ansi1250 | Self::Dos852 => encoding_rs::WINDOWS_1250,
            Self::Ansi1251 | Self::Dos855 => encoding_rs::WINDOWS_1251,
            Self::Ansi1253 | Self::Dos869 => encoding_rs::WINDOWS_1253,
            Self::Ansi1254 | Self::Dos857 => encoding_rs::WINDOWS_1254,
            Self::Ansi1255 => encoding_rs::WINDOWS_1255,
            Self::Ansi1256 | Self::Dos864 => encoding_rs::WINDOWS_1256,
            Self::Ansi1257 => encoding_rs::WINDOWS_1257,
            Self::Ansi1258 => encoding_rs::WINDOWS_1258,
            Self::Ansi874 => encoding_rs::WINDOWS_874,
            // Legacy OEM codepages not directly in WHATWG fallback cleanly to windows-1252
            // for ASCII/Latin compatibility unless handled explicitly below.
            Self::Dos437
            | Self::Dos850
            | Self::Dos860
            | Self::Dos861
            | Self::Dos863
            | Self::Dos865 => encoding_rs::WINDOWS_1252,
        }
    }

    /// Decodes a byte slice encoded in this codepage into a UTF-8 `String`,
    /// also unescaping AutoCAD `\U+XXXX` sequences if `unescape` is `true`.
    pub fn decode_bytes(self, bytes: &[u8]) -> String {
        if self == Self::Dos437 {
            return decode_dos437(bytes);
        }
        let (cow, _, _) = self.encoding().decode(bytes);
        cow.into_owned()
    }

    /// Encodes a UTF-8 string into bytes for this codepage.
    /// Characters unrepresentable in an ANSI codepage are emitted as `\U+XXXX` when
    /// `escape_unrepresentable` is true (standard AutoCAD DXF/DWG pre-R2007 behavior).
    pub fn encode_str(self, s: &str, escape_unrepresentable: bool) -> Vec<u8> {
        if self == Self::Utf8 {
            return s.as_bytes().to_vec();
        }
        if self == Self::Dos437 {
            return encode_dos437(s, escape_unrepresentable);
        }
        let enc = self.encoding();
        let mut out = Vec::with_capacity(s.len());
        let mut start = 0usize;
        for (idx, ch) in s.char_indices() {
            let slice = &s[idx..idx + ch.len_utf8()];
            let (_, _, had_unmappable) = enc.encode(slice);
            if had_unmappable && escape_unrepresentable {
                if start < idx {
                    let (bytes, _, _) = enc.encode(&s[start..idx]);
                    out.extend_from_slice(&bytes);
                }
                for unit in ch.encode_utf16(&mut [0u16; 2]) {
                    out.extend_from_slice(format!("\\U+{unit:04X}").as_bytes());
                }
                start = idx + ch.len_utf8();
            }
        }
        if start < s.len() {
            let (bytes, _, _) = enc.encode(&s[start..]);
            out.extend_from_slice(&bytes);
        }
        out
    }
}

impl fmt::Display for CodePage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.to_dxf_name())
    }
}

/// Decodes AutoCAD `\U+XXXX` Unicode escape sequences in a string.
pub fn unescape_autocad_unicode(input: &str) -> String {
    if !input.contains("\\U+") && !input.contains("\\u+") {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 7 <= bytes.len()
            && bytes[i] == b'\\'
            && (bytes[i + 1] == b'U' || bytes[i + 1] == b'u')
            && bytes[i + 2] == b'+'
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 3..i + 7])
            && let Ok(code) = u16::from_str_radix(hex, 16)
        {
            if let Some(ch) = char::from_u32(u32::from(code)) {
                out.push(ch);
                i += 7;
                continue;
            }
            // Check for UTF-16 surrogate pair: \U+D800..\U+DBFF followed by \U+DC00..\U+DFFF
            if (0xD800..=0xDBFF).contains(&code)
                && i + 14 <= bytes.len()
                && bytes[i + 7] == b'\\'
                && (bytes[i + 8] == b'U' || bytes[i + 8] == b'u')
                && bytes[i + 9] == b'+'
                && let Ok(low_hex) = std::str::from_utf8(&bytes[i + 10..i + 14])
                && let Ok(low) = u16::from_str_radix(low_hex, 16)
                && (0xDC00..=0xDFFF).contains(&low)
            {
                let cp = 0x10000 + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                if let Some(ch) = char::from_u32(cp) {
                    out.push(ch);
                    i += 14;
                    continue;
                }
            }
        }
        // Advance one UTF-8 char
        let s = &input[i..];
        if let Some(ch) = s.chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

const DOS437_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ',
    'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú',
    'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡',
    '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟',
    '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘',
    '┌', '█', '▄', '▌', '▐', '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ',
    '∞', 'φ', 'ε', '∩', '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²',
    '■', '\u{00A0}',
];

fn decode_dos437(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b < 0x80 {
            out.push(char::from(b));
        } else {
            out.push(DOS437_HIGH[(b - 0x80) as usize]);
        }
    }
    out
}

fn encode_dos437(s: &str, escape: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for ch in s.chars() {
        if (ch as u32) < 0x80 {
            out.push(ch as u8);
        } else if let Some(pos) = DOS437_HIGH.iter().position(|&c| c == ch) {
            out.push(0x80 + pos as u8);
        } else if escape {
            for unit in ch.encode_utf16(&mut [0u16; 2]) {
                out.extend_from_slice(format!("\\U+{unit:04X}").as_bytes());
            }
        } else {
            out.push(b'?');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codepage_roundtrip_and_escapes() {
        assert_eq!(CodePage::from_dwg_id(30), CodePage::Ansi1252);
        assert_eq!(CodePage::from_dxf_name("ANSI_1252"), CodePage::Ansi1252);
        assert_eq!(
            unescape_autocad_unicode("Diam \\U+00D8 10mm \\U+03A9"),
            "Diam Ø 10mm Ω"
        );
        let encoded = CodePage::Ansi1252.encode_str("AΩB", true);
        assert_eq!(encoded, b"A\\U+03A9B");
        let decoded = CodePage::Ansi1252.decode_bytes(&encoded);
        assert_eq!(unescape_autocad_unicode(&decoded), "AΩB");
    }
}

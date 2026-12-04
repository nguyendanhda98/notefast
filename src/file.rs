//! Reading and writing text files without changing their encoding or line endings.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Enc {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl Enc {
    pub fn label(self) -> &'static str {
        match self {
            Enc::Utf8 => "UTF-8",
            Enc::Utf8Bom => "UTF-8 with BOM",
            Enc::Utf16Le => "UTF-16 LE",
            Enc::Utf16Be => "UTF-16 BE",
        }
    }
}

/// Why a file can't be edited safely.
#[derive(Clone, Copy)]
pub enum Issue {
    Binary,
    NotUtf8,
}

pub struct Loaded {
    /// UTF-16 with CRLF line breaks, as the edit control wants it.
    pub text: Vec<u16>,
    /// The file used CRLF (new files do, like Notepad).
    pub crlf: bool,
    pub enc: Enc,
    pub read_only: bool,
}

impl Loaded {
    pub fn empty() -> Self {
        Loaded { text: Vec::new(), crlf: true, enc: Enc::Utf8, read_only: false }
    }
}

pub fn decode(bytes: &[u8]) -> (Loaded, Option<Issue>) {
    let utf8 = |b: &[u8]| match String::from_utf8(b.to_vec()) {
        Ok(t) => (t, None),
        Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), Some(Issue::NotUtf8)),
    };
    let (enc, text, issue) = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        let (t, i) = utf8(rest);
        (Enc::Utf8Bom, t, i)
    } else if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let le = bytes[0] == 0xFF;
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        let issue = (bytes.len() % 2 != 0).then_some(Issue::NotUtf8);
        (if le { Enc::Utf16Le } else { Enc::Utf16Be }, String::from_utf16_lossy(&units), issue)
    } else if bytes.iter().take(8192).any(|&b| b == 0) {
        (Enc::Utf8, String::from_utf8_lossy(bytes).into_owned(), Some(Issue::Binary))
    } else {
        let (t, i) = utf8(bytes);
        (Enc::Utf8, t, i)
    };
    let crlf = text.contains("\r\n");
    let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    (Loaded { text: text.encode_utf16().collect(), crlf, enc, read_only: false }, issue)
}

/// `text` is the edit control's UTF-16 (CRLF) content.
pub fn encode(text: &[u16], crlf: bool, enc: Enc) -> Vec<u8> {
    let mut s = String::from_utf16_lossy(text);
    if !crlf {
        s = s.replace("\r\n", "\n");
    }
    let mut out = Vec::with_capacity(s.len() + 3);
    match enc {
        Enc::Utf8 => out.extend_from_slice(s.as_bytes()),
        Enc::Utf8Bom => {
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(s.as_bytes());
        }
        Enc::Utf16Le | Enc::Utf16Be => {
            let le = enc == Enc::Utf16Le;
            out.extend_from_slice(if le { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
            for u in s.encode_utf16() {
                out.extend_from_slice(&if le { u.to_le_bytes() } else { u.to_be_bytes() });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(bytes: &[u8]) {
        let (l, issue) = decode(bytes);
        assert!(issue.is_none());
        assert_eq!(encode(&l.text, l.crlf, l.enc), bytes);
    }

    #[test]
    fn round_trips() {
        roundtrip("héllo\nworld\n".as_bytes());
        roundtrip("héllo\r\nworld\r\n".as_bytes());
        roundtrip("Việt\nNam".as_bytes());
        roundtrip(b"\xEF\xBB\xBFabc\r\ndef");
        roundtrip(b"\xFF\xFEa\0\r\0\n\0b\0");
        roundtrip(b"\xFE\xFF\0a\0\n\0b");
        roundtrip(b"");
    }

    #[test]
    fn flags_unsafe_files() {
        assert!(matches!(decode(&[1, 0, 2]).1, Some(Issue::Binary)));
        assert!(matches!(decode(&[0x48, 0xE9]).1, Some(Issue::NotUtf8)));
    }
}

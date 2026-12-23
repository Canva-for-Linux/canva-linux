//! Finds the PNG images in an Apple icon file.

const TYPES: [(&[u8; 4], u32); 8] =
    [(b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024), (b"ic11", 32), (b"ic12", 64), (b"ic13", 256), (b"ic14", 512)];

/// (pixel size, PNG data) for each size, at most one of each.
pub fn pngs(data: &[u8]) -> Vec<(u32, &[u8])> {
    let mut out: Vec<(u32, &[u8])> = Vec::new();
    if data.get(..4) != Some(b"icns") {
        return out;
    }
    let mut rest = data.get(8..).unwrap_or(&[]);
    while let (Some(kind), Some(len)) = (rest.get(..4), rest.get(4..8)) {
        let len = u32::from_be_bytes(len.try_into().unwrap()) as usize;
        let Some(body) = rest.get(8..len) else { break };
        if let Some((_, size)) = TYPES.iter().find(|(t, _)| t.as_slice() == kind) {
            if body.starts_with(b"\x89PNG\r\n\x1a\n") && !out.iter().any(|(s, _)| s == size) {
                out.push((*size, body));
            }
        }
        rest = &rest[len..];
    }
    out.sort_by_key(|(s, _)| *s);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: &[u8], body: &[u8]) -> Vec<u8> {
        [kind, &(body.len() as u32 + 8).to_be_bytes(), body].concat()
    }

    #[test]
    fn reads_only_whole_pngs() {
        let png = b"\x89PNG\r\n\x1a\nrest";
        let body = [entry(b"ic08", png), entry(b"ic07", b"jpeg2000"), entry(b"TOC ", b"x"), entry(b"ic13", png)].concat();
        let file = [b"icns".as_slice(), &(body.len() as u32 + 8).to_be_bytes(), &body].concat();
        assert_eq!(pngs(&file), vec![(256, png.as_slice())]);
        assert_eq!(pngs(&file[..20]), vec![]);
        assert_eq!(pngs(b"nope"), vec![]);
        // a length of zero must not loop
        assert_eq!(pngs(b"icns\0\0\0\x10ic07\0\0\0\0"), vec![]);
    }
}

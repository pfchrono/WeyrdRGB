//! 48 kHz WAV files: reads 16-bit and float, the first channel; writes 16-bit mono.

pub fn read(path: &str) -> Result<Vec<f32>, String> {
    let b = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let u16at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as usize;
    let u32at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
    if b.len() < 44 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err(format!("{path}: not a WAV file"));
    }
    let (mut at, mut fmt) = (12, None);
    while at + 8 <= b.len() {
        let (id, len) = (&b[at..at + 4], u32at(at + 4));
        let end = (at + 8 + len).min(b.len());
        if id == b"fmt " && end - at >= 24 {
            fmt = Some((u16at(at + 10), u32at(at + 12), u16at(at + 22)));
        } else if id == b"data" {
            let Some((ch, 48000, bits @ (16 | 32))) = fmt else { return Err(format!("{path}: needs 48 kHz, 16-bit or float")) };
            let size = bits / 8;
            return Ok(b[at + 8..end]
                .chunks_exact(size * ch.max(1))
                .map(|f| if bits == 16 { i16::from_le_bytes([f[0], f[1]]) as f32 / 32768.0 } else { f32::from_le_bytes([f[0], f[1], f[2], f[3]]) })
                .collect());
        }
        at = end + (len & 1);
    }
    Err(format!("{path}: no sound in it"))
}

pub fn write(path: &std::path::Path, x: &[f32]) -> std::io::Result<()> {
    let n = x.len() as u32 * 2;
    let mut b = Vec::with_capacity(44 + n as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + n).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    b.extend_from_slice(&48000u32.to_le_bytes());
    b.extend_from_slice(&96000u32.to_le_bytes());
    b.extend_from_slice(b"\x02\0\x10\0data");
    b.extend_from_slice(&n.to_le_bytes());
    for v in x {
        b.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b)
}

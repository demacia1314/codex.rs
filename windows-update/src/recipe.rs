//! A bounded sequence of literal data and unique component IDs. The recipe
//! cannot supply file paths, sizes of components or commands to execute.
use anyhow::{Result, ensure};
use std::io::{self, Read, Write};

pub const LITERAL: u8 = 255;
pub const MAX_DELTA: u64 = 64 << 20;

pub fn render<R: Read>(
    bytes: &[u8],
    size: u64,
    out: &mut impl Write,
    mut source: impl FnMut(usize) -> Result<(u64, R)>,
) -> Result<()> {
    ensure!((1..=crate::MAX_SIZE).contains(&size));
    ensure!((1..=MAX_DELTA).contains(&(bytes.len() as u64)));
    let mut stream = flate2::bufread::GzDecoder::new(bytes);
    let mut header = [0; 4];
    stream.read_exact(&mut header)?;
    ensure!(&header == b"CRD1");
    let mut remaining = size;
    let mut used = 0u64;
    for _ in 0..64 {
        let mut id = [0; 1];
        stream.read_exact(&mut id)?;
        if id[0] == LITERAL {
            stream.read_exact(&mut header)?;
            let count = u64::from(u32::from_le_bytes(header));
            ensure!(count > 0 && count <= remaining);
            ensure!(io::copy(&mut (&mut stream).take(count), out)? == count);
            remaining -= count;
        } else {
            let index = usize::from(id[0]);
            ensure!(index < 64 && used & (1 << index) == 0);
            used |= 1 << index;
            let (count, component) = source(index)?;
            ensure!(count > 0 && count <= remaining);
            ensure!(io::copy(&mut component.take(count), out)? == count);
            remaining -= count;
        }
        if remaining == 0 {
            ensure!(stream.read(&mut id)? == 0 && stream.into_inner().is_empty());
            return Ok(());
        }
    }
    anyhow::bail!("incomplete update")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn encode(content: &[u8]) -> Vec<u8> {
        let mut writer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        writer.write_all(content).unwrap();
        writer.finish().unwrap()
    }

    #[test]
    fn old_components_cannot_expand_or_repeat() {
        let raw = b"CRD1\xff\x02\0\0\0MZ\x00\x01";
        let pieces: [&[u8]; 2] = [b"one", b"two"];
        let render_to = |bytes: &[u8], size: u64| -> Result<Vec<u8>> {
            let mut result = Vec::new();
            render(bytes, size, &mut result, |id| {
                let piece = pieces
                    .get(id)
                    .ok_or_else(|| anyhow::anyhow!("unknown component"))?;
                Ok((3, *piece))
            })?;
            Ok(result)
        };
        let mut compressed = encode(raw);
        assert_eq!(render_to(&compressed, 8).unwrap(), b"MZonetwo");
        for size in [0, 1, 7, 9, crate::MAX_SIZE + 1] {
            assert!(render_to(&compressed, size).is_err());
        }
        for invalid in [
            b"CRD1\x00\x00".as_slice(),
            b"CRD1\x00\x02",
            b"CRD1\x00\x40",
            b"CRD2\x01\x00",
            b"CRD1\xff\xff\xff\xff\xff",
        ] {
            assert!(render_to(&encode(invalid), 6).is_err());
        }
        compressed.push(0);
        assert!(render_to(&compressed, 8).is_err());
        compressed.truncate(compressed.len() - 4);
        assert!(render_to(&compressed, 8).is_err());
        assert!(
            render(&encode(b"CRD1\0"), 5, &mut io::sink(), |_| Ok((
                5,
                &b"1234"[..]
            )))
            .is_err()
        );
    }
}

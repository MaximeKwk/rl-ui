//! Lecture / écriture de fichiers .zip (sans dépendance au-delà de `flate2`) pour installer et partager les thèmes.
//! Comme la v2 : répertoire central lu depuis la fin, dossiers ignorés, `\` ramenés à `/`, limites anti « zip bomb ».

use crate::tr;
use flate2::Compression;
use std::io::{Read, Write};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    pub name: String,
    pub data: Vec<u8>,
}

impl ZipEntry {
    pub fn new(name: impl Into<String>, data: impl Into<Vec<u8>>) -> ZipEntry {
        ZipEntry { name: name.into(), data: data.into() }
    }
}

/// Limites de lecture : nombre de fichiers, taille totale décompressée (tailles annoncées).
#[derive(Clone, Copy, Debug)]
pub struct ZipLimits {
    pub max_files: usize,
    pub max_total: u64,
}

impl Default for ZipLimits {
    fn default() -> Self {
        ZipLimits { max_files: 500, max_total: 60 * 1024 * 1024 }
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[n] = c;
        n += 1;
    }
    t
};

pub fn crc32(buf: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in buf {
        c = CRC_TABLE[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
    }
    c ^ 0xffff_ffff
}

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize)
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// `readZip(buf)` avec les limites par défaut (500 fichiers, 60 Mo).
pub fn read_zip(buf: &[u8]) -> Result<Vec<ZipEntry>, String> {
    read_zip_with(buf, ZipLimits::default())
}

pub fn read_zip_with(buf: &[u8], limits: ZipLimits) -> Result<Vec<ZipEntry>, String> {
    // fin du répertoire central : cherchée en partant de la fin (commentaire de 65 535 octets au plus)
    let mut eocd = None;
    if buf.len() >= 22 {
        let lowest = buf.len().saturating_sub(65_557);
        let mut i = buf.len() - 22;
        loop {
            if u32_at(buf, i) == Some(0x0605_4b50) {
                eocd = Some(i);
                break;
            }
            if i == lowest {
                break;
            }
            i -= 1;
        }
    }
    let eocd = eocd.ok_or_else(|| tr!("s.zipInvalid"))?;
    let corrupt = || tr!("s.zipCorrupt");
    let count = u16_at(buf, eocd + 10).ok_or_else(corrupt)?;
    let mut off = u32_at(buf, eocd + 16).ok_or_else(corrupt)? as usize;
    if count > limits.max_files {
        return Err(tr!("s.zipTooMany"));
    }
    let mut out = Vec::new();
    let mut total: u64 = 0;
    for _ in 0..count {
        if u32_at(buf, off) != Some(0x0201_4b50) {
            return Err(corrupt());
        }
        let method = u16_at(buf, off + 10).ok_or_else(corrupt)?;
        let csize = u32_at(buf, off + 20).ok_or_else(corrupt)? as usize;
        let usize_ = u32_at(buf, off + 24).ok_or_else(corrupt)? as usize;
        let nlen = u16_at(buf, off + 28).ok_or_else(corrupt)?;
        let elen = u16_at(buf, off + 30).ok_or_else(corrupt)?;
        let clen = u16_at(buf, off + 32).ok_or_else(corrupt)?;
        let local = u32_at(buf, off + 42).ok_or_else(corrupt)? as usize;
        let raw_name = buf.get(off + 46..(off + 46 + nlen).min(buf.len())).unwrap_or(&[]);
        let name = String::from_utf8_lossy(raw_name).replace('\\', "/");
        off += 46 + nlen + elen + clen;
        if name.ends_with('/') {
            continue;
        }
        total += usize_ as u64;
        if total > limits.max_total {
            return Err(tr!("s.zipTooBig"));
        }
        let start = local + 30 + u16_at(buf, local + 26).ok_or_else(corrupt)? + u16_at(buf, local + 28).ok_or_else(corrupt)?;
        let raw = buf.get(start.min(buf.len())..(start + csize).min(buf.len())).unwrap_or(&[]);
        let data = match method {
            0 => raw.to_vec(),
            8 => {
                // (comme maxOutputLength en v2 : jamais plus que la taille annoncée + 1 Ko)
                let max = usize_.max(1) + 1024;
                let mut data = Vec::with_capacity(usize_.min(max));
                flate2::read::DeflateDecoder::new(raw).take(max as u64 + 1).read_to_end(&mut data).map_err(|_| corrupt())?;
                if data.len() > max {
                    return Err(corrupt());
                }
                data
            }
            _ => return Err(tr!("s.zipMethod", n = name)),
        };
        out.push(ZipEntry { name, data });
    }
    Ok(out)
}

/// Date et heure DOS (heure locale) d'un fichier écrit maintenant.
fn dos_now() -> (u16, u16) {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    let time = (now.hour() << 11) | (now.minute() << 5) | (now.second() >> 1);
    let date = (((now.year() - 1980).max(0) as u32) << 9) | (now.month() << 5) | now.day();
    (time as u16, date as u16)
}

/// `writeZip(files)` : chaque fichier compressé (deflate), noms en UTF-8.
pub fn write_zip(files: &[ZipEntry]) -> Vec<u8> {
    let (dos_time, dos_date) = dos_now();
    let mut out = Vec::new();
    let mut central = Vec::new();
    for f in files {
        let name = f.name.replace('\\', "/").into_bytes();
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), Compression::default());
        let _ = enc.write_all(&f.data);
        let comp = enc.finish().unwrap_or_default();
        let crc = crc32(&f.data);
        let offset = out.len() as u32;
        // en-tête local
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend(20u16.to_le_bytes());
        out.extend(0x0800u16.to_le_bytes()); // noms en UTF-8
        out.extend(8u16.to_le_bytes());
        out.extend(dos_time.to_le_bytes());
        out.extend(dos_date.to_le_bytes());
        out.extend(crc.to_le_bytes());
        out.extend((comp.len() as u32).to_le_bytes());
        out.extend((f.data.len() as u32).to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(&name);
        out.extend(&comp);
        // entrée du répertoire central
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        central.extend(0x0800u16.to_le_bytes());
        central.extend(8u16.to_le_bytes());
        central.extend(dos_time.to_le_bytes());
        central.extend(dos_date.to_le_bytes());
        central.extend(crc.to_le_bytes());
        central.extend((comp.len() as u32).to_le_bytes());
        central.extend((f.data.len() as u32).to_le_bytes());
        central.extend((name.len() as u16).to_le_bytes());
        central.extend([0u8; 12]); // extra, commentaire, disque, attributs internes et externes
        central.extend(offset.to_le_bytes());
        central.extend(&name);
    }
    let cd_offset = out.len() as u32;
    let cd_len = central.len() as u32;
    out.extend(central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend(cd_len.to_le_bytes());
    out.extend(cd_offset.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecriture_puis_relecture_a_l_identique() {
        let files = vec![ZipEntry::new("a/theme.json", br#"{"name":"A"}"#.to_vec()), ZipEntry::new("a\\images/fond.svg", "<svg/>".repeat(500))];
        let back = read_zip(&write_zip(&files)).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0], files[0]);
        assert_eq!(back[1].name, "a/images/fond.svg");
        assert_eq!(back[1].data, files[1].data);
    }

    #[test]
    fn pas_un_zip_refuse() {
        crate::i18n::set_thread_lang(Some(crate::i18n::Lang::En));
        assert!(read_zip(b"pas un zip du tout").is_err());
        assert!(read_zip(b"").is_err());
        // répertoire central annoncé hors du fichier : erreur, pas de panique
        let z = write_zip(&[ZipEntry::new("x.txt", b"hello".to_vec())]);
        let mut cut = z.clone();
        let n = cut.len();
        cut[n - 6..n - 2].copy_from_slice(&999_999u32.to_le_bytes());
        assert!(read_zip(&cut).is_err());
        assert!(read_zip_with(&z, ZipLimits { max_files: 0, max_total: 10 }).is_err());
        assert!(read_zip_with(&z, ZipLimits { max_files: 5, max_total: 2 }).is_err());
        crate::i18n::set_thread_lang(None);
    }

    #[test]
    fn crc32_connu() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }
}

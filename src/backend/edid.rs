//! What a monitor says about itself. Programs that arrange monitors recognise them by it.

use std::fs;

/// Where the names of all makers are, if they are installed.
const MAKERS: &str = "/usr/share/hwdata/pnp.ids";
const UNKNOWN: &str = "Unknown";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub make: String,
    pub model: String,
    pub serial: String,
}

impl Default for Identity {
    fn default() -> Self {
        Self {
            make: UNKNOWN.into(),
            model: UNKNOWN.into(),
            serial: UNKNOWN.into(),
        }
    }
}

impl Identity {
    /// Reads the first block of an EDID, which has all of this. What is missing or makes no
    /// sense gets the same names as elsewhere, so that a kanshi configuration fits.
    pub fn parse(edid: &[u8]) -> Self {
        let Some(edid) = edid.first_chunk::<128>().filter(|edid| is_sound(edid)) else {
            return Self::default();
        };
        let code = u16::from_be_bytes([edid[8], edid[9]]);
        let letter = |shift: u16| (b'@' + ((code >> shift) & 0x1f) as u8) as char;
        let code: String = [10, 5, 0].map(letter).iter().collect();
        let make = match code.chars().all(|letter| letter.is_ascii_uppercase()) {
            true => maker(&code).unwrap_or(code),
            false => UNKNOWN.into(),
        };
        let product = u16::from_le_bytes([edid[10], edid[11]]);
        let serial = u32::from_le_bytes([edid[12], edid[13], edid[14], edid[15]]);
        Self {
            make,
            model: text(edid, 0xfc).unwrap_or_else(|| format!("0x{product:04X}")),
            serial: text(edid, 0xff).unwrap_or_else(|| match serial {
                0 => UNKNOWN.into(),
                serial => format!("0x{serial:08X}"),
            }),
        }
    }
}

fn is_sound(edid: &[u8; 128]) -> bool {
    let sum = edid.iter().fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    edid.starts_with(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]) && sum == 0
}

/// One of the four descriptors, if it is a text of this kind.
fn text(edid: &[u8; 128], kind: u8) -> Option<String> {
    let mut descriptors = edid[54..126].as_chunks::<18>().0.iter();
    let found = descriptors.find(|it| it[..3] == [0, 0, 0] && it[3] == kind)?;
    let line = found[5..].split(|byte| *byte == b'\n').next()?;
    let line: String = (line.iter())
        .map(|byte| char::from(*byte))
        .filter(|letter| !letter.is_control())
        .collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// The name behind the three letters that stand for a maker.
fn maker(code: &str) -> Option<String> {
    let makers = fs::read(MAKERS).ok()?;
    let makers = String::from_utf8_lossy(&makers);
    let mut names = makers.lines().filter_map(|line| line.split_once('\t'));
    let (_, name) = names.find(|(other, _)| *other == code)?;
    Some(name.trim().to_owned()).filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edid(name: Option<&[u8]>, serial: u32) -> Vec<u8> {
        let mut edid = vec![0; 128];
        edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
        // Three letters that belong to nobody.
        let [a, b, c] = *b"QZX";
        let letter = |it: u8, shift: u16| u16::from(it - b'@') << shift;
        let code = letter(a, 10) | letter(b, 5) | letter(c, 0);
        edid[8..10].copy_from_slice(&code.to_be_bytes());
        edid[10..12].copy_from_slice(&0x40a9_u16.to_le_bytes());
        edid[12..16].copy_from_slice(&serial.to_le_bytes());
        if let Some(name) = name {
            edid[72..77].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
            edid[77..90].fill(b' ');
            edid[77..77 + name.len()].copy_from_slice(name);
        }
        let sum = edid.iter().fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
        edid[127] = sum.wrapping_neg();
        edid
    }

    #[test]
    fn a_monitor_has_a_name() {
        let monitor = Identity::parse(&edid(Some(b"Wide 27\n"), 0x4d2));
        assert_eq!(monitor.make, "QZX");
        assert_eq!(monitor.model, "Wide 27");
        assert_eq!(monitor.serial, "0x000004D2");
        let nameless = Identity::parse(&edid(None, 0));
        assert_eq!(nameless.model, "0x40A9");
        assert_eq!(nameless.serial, "Unknown");
    }

    #[test]
    fn nonsense_is_nobody() {
        let mut broken = edid(Some(b"\x1b[31mred\n"), 1);
        assert_eq!(Identity::parse(&broken).model, "[31mred");
        broken[90] ^= 1;
        for nonsense in [&[][..], &[0; 128], &[0xff; 300], &broken, &broken[..60]] {
            assert_eq!(Identity::parse(nonsense), Identity::default());
        }
    }
}

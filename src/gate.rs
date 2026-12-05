//! Safety gate for USB IDs we have not tested ourselves.
//!
//! The app only writes to a dongle other than 04F3:809F if the mouse's own
//! "report descriptor" (the list of messages the USB device says it understands)
//! has the same vendor channels, report numbers and sizes as the SM809 Pro we
//! developed against. This file only reads and compares bytes; it never talks
//! to hardware, so it can be tested without a mouse.
//!
//! What the real SM809 Pro (04F3:809F) descriptor contains on its control
//! interface, all on HID usage page 0x0A (vendor channel):
//!   input   report 4    : 31 data bytes  (live status)
//!   feature report 5    : 31 data bytes  (status request)
//!   feature report 6    : 31 data bytes  (settings command + "got it" answer)
//!   feature report 0xBC :  7 data bytes
//!   feature reports 0xBD, 0xBE, 0xBF : 135 data bytes each
//! The largest feature report is 135 bytes + 1 id byte = 136, which is the
//! buffer size Windows requires for these calls (HidP FeatureReportByteLength),
//! and the largest input report is 31 + 1 = 32 (InputReportByteLength).

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Input,
    Output,
    Feature,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Input => "input",
            Kind::Output => "output",
            Kind::Feature => "feature",
        }
    }
}

/// One report the descriptor declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub kind: Kind,
    pub id: u8,
    /// data bytes, not counting the report id byte
    pub bytes: usize,
    /// usage page of the top-level collection this report sits in
    pub page: u16,
}

/// What the gate requires: (kind, report id, data bytes). All must be on usage page 0x0A.
pub const REQUIRED: &[(Kind, u8, usize)] = &[
    (Kind::Input, 4, 31),
    (Kind::Feature, 5, 31),
    (Kind::Feature, 6, 31),
    (Kind::Feature, 0xBC, 7),
    (Kind::Feature, 0xBD, 135),
    (Kind::Feature, 0xBE, 135),
    (Kind::Feature, 0xBF, 135),
];
pub const REQUIRED_PAGE: u16 = 0x0A;
/// Windows buffer sizes (report id byte included).
pub const FEATURE_BUFFER: usize = 136;
pub const INPUT_BUFFER: usize = 32;

/// Read a HID report descriptor into the list of reports it declares.
pub fn parse(desc: &[u8]) -> Vec<Report> {
    let mut map: BTreeMap<(Kind, u8), (usize, u16)> = BTreeMap::new();
    let mut page: u16 = 0;
    let mut size: usize = 0;
    let mut count: usize = 0;
    let mut id: u8 = 0;
    let mut stack: Vec<(u16, usize, usize, u8)> = Vec::new();
    let mut depth: usize = 0;
    let mut top_page: u16 = 0;
    let mut i = 0;
    while i < desc.len() {
        let b = desc[i];
        if b == 0xFE {
            // long item: [0xFE, length, tag, data...]
            let len = *desc.get(i + 1).unwrap_or(&0) as usize;
            i += 3 + len;
            continue;
        }
        let sz = match b & 3 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        if i + 1 + sz > desc.len() {
            break;
        }
        let mut v: u32 = 0;
        for k in 0..sz {
            v |= (desc[i + 1 + k] as u32) << (8 * k);
        }
        match b & 0xFC {
            0x04 => page = v as u16,
            0x74 => size = v as usize,
            0x94 => count = v as usize,
            0x84 => id = v as u8,
            0xA4 => stack.push((page, size, count, id)),
            0xB4 => {
                if let Some((p, s, c, r)) = stack.pop() {
                    page = p;
                    size = s;
                    count = c;
                    id = r;
                }
            }
            0xA0 => {
                if depth == 0 {
                    top_page = page;
                }
                depth += 1;
            }
            0xC0 => depth = depth.saturating_sub(1),
            t @ (0x80 | 0x90 | 0xB0) => {
                let kind = match t {
                    0x80 => Kind::Input,
                    0x90 => Kind::Output,
                    _ => Kind::Feature,
                };
                let e = map.entry((kind, id)).or_insert((0, top_page));
                e.0 += size * count;
            }
            _ => {}
        }
        i += 1 + sz;
    }
    map.into_iter().map(|((kind, id), (bits, page))| Report { kind, id, bytes: bits.div_ceil(8), page }).collect()
}

/// Verdict of the descriptor check.
#[derive(Debug, PartialEq, Eq)]
pub struct Match {
    pub feature_buffer: usize,
    pub input_buffer: usize,
}

/// Compare one or more descriptors (Windows hands them out one per collection;
/// Linux gives one for the whole interface) against what the SM809 Pro has.
/// Returns Err with a plain-language reason when anything differs.
pub fn check(descs: &[Vec<u8>]) -> Result<Match, String> {
    let mut merged: BTreeMap<(Kind, u8), Report> = BTreeMap::new();
    for d in descs {
        for r in parse(d) {
            merged
                .entry((r.kind, r.id))
                .and_modify(|e| {
                    if r.bytes > e.bytes {
                        *e = r.clone();
                    }
                })
                .or_insert(r);
        }
    }
    if merged.is_empty() {
        return Err("the mouse gave no readable report list".into());
    }
    for (kind, id, bytes) in REQUIRED {
        match merged.get(&(*kind, *id)) {
            None => {
                return Err(format!("the {} report 0x{:02X} the SM809 uses is missing", kind.name(), id));
            }
            Some(r) if r.bytes != *bytes => {
                return Err(format!(
                    "the {} report 0x{:02X} is {} bytes long, the SM809 uses {}",
                    kind.name(),
                    id,
                    r.bytes,
                    bytes
                ));
            }
            Some(r) if r.page != REQUIRED_PAGE => {
                return Err(format!(
                    "the {} report 0x{:02X} is on usage page 0x{:02X}, the SM809 uses 0x{:02X}",
                    kind.name(),
                    id,
                    r.page,
                    REQUIRED_PAGE
                ));
            }
            Some(_) => {}
        }
    }
    let feature_buffer = merged.values().filter(|r| r.kind == Kind::Feature && r.page == REQUIRED_PAGE).map(|r| r.bytes + 1).max().unwrap_or(0);
    let input_buffer = merged.values().filter(|r| r.kind == Kind::Input && r.page == REQUIRED_PAGE).map(|r| r.bytes + 1).max().unwrap_or(0);
    if feature_buffer != FEATURE_BUFFER {
        return Err(format!("the largest settings message is {feature_buffer} bytes, the SM809 uses {FEATURE_BUFFER}"));
    }
    if input_buffer != INPUT_BUFFER {
        return Err(format!("the status message is {input_buffer} bytes, the SM809 uses {INPUT_BUFFER}"));
    }
    Ok(Match { feature_buffer, input_buffer })
}

/// Plain hex dump, 16 bytes per line.
pub fn hex_dump(d: &[u8]) -> String {
    let mut s = String::new();
    for (n, chunk) in d.chunks(16).enumerate() {
        s.push_str(&format!("  {:04X}: ", n * 16));
        s.push_str(&chunk.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
        s.push('\n');
    }
    s
}

/// One line per report, for `--dump`.
pub fn summary(d: &[u8]) -> String {
    let mut s = String::new();
    for r in parse(d) {
        s.push_str(&format!("  {} report 0x{:02X}: {} data bytes, usage page 0x{:02X}\n", r.kind.name(), r.id, r.bytes, r.page));
    }
    if s.is_empty() {
        s.push_str("  (no reports found)\n");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// Control interface (interface 1) of the real SM809 Pro, 04F3:809F, 189 bytes.
    const REAL_IF1: &str = "05010906a1018501050719e029e71500250175019508810295067508150026ff00050719002aff008100c0050c0901a101850219002a9c031500269c03950175108100c005010980a101850305012501150075010a81000a82000a83009503810295058101c0050a0900a1010901850419002900150025007508951f8102c0050a0900a10109018505150026ff007508951fb10209018506951fb102090185bc9507b102090185bd9587b102090185be9587b102090185bf9587b102c0";
    /// Boot-mouse interface (interface 0) of the same dongle, 73 bytes.
    const REAL_IF0: &str = "05010902a1010901a1000509190129051500250195057501810295017503810105010930093116018026ff7f75109502810609381581257f750895018106050c0a380295018106c0c0";

    #[test]
    fn real_809f_passes() {
        let d = unhex(REAL_IF1);
        assert_eq!(d.len(), 189);
        let m = check(&[d]).unwrap();
        assert_eq!(m, Match { feature_buffer: 136, input_buffer: 32 });
    }

    #[test]
    fn real_809f_reports_are_what_the_notes_say() {
        let r = parse(&unhex(REAL_IF1));
        let f = |k, id| r.iter().find(|x| x.kind == k && x.id == id).unwrap().clone();
        assert_eq!(f(Kind::Input, 4).bytes, 31);
        assert_eq!(f(Kind::Feature, 6).bytes, 31);
        assert_eq!(f(Kind::Feature, 6).page, 0x0A);
        assert_eq!(f(Kind::Feature, 0xBD).bytes, 135);
    }

    #[test]
    fn plain_mouse_interface_is_refused() {
        let e = check(&[unhex(REAL_IF0)]).unwrap_err();
        assert!(e.contains("missing"), "{e}");
    }

    #[test]
    fn empty_or_garbage_is_refused() {
        assert!(check(&[]).is_err());
        assert!(check(&[vec![]]).is_err());
        assert!(check(&[vec![0x05, 0x01, 0x09]]).is_err());
    }

    #[test]
    fn windows_style_split_into_collections_passes() {
        // Windows gives one descriptor per collection: COL04 (status in) and COL05 (features).
        let d = unhex(REAL_IF1);
        let mark = unhex("050a0900a101");
        let starts: Vec<usize> = (0..d.len() - 6).filter(|&i| d[i..i + 6] == mark[..]).collect();
        assert_eq!(starts.len(), 2);
        let col04 = d[starts[0]..starts[1]].to_vec();
        let col05 = d[starts[1]..].to_vec();
        assert!(check(&[col04.clone(), col05.clone()]).is_ok());
        // one half alone is not enough
        assert!(check(&[col04]).is_err());
        assert!(check(&[col05]).is_err());
    }

    fn mutate(from: &str, to: &str) -> Vec<u8> {
        let s = REAL_IF1.replace(from, to);
        assert_ne!(s, REAL_IF1, "mutation did not apply");
        unhex(&s)
    }

    #[test]
    fn wrong_command_report_length_is_refused() {
        // feature report 6 declared 32 bytes instead of 31
        let e = check(&[mutate("09018506951fb102", "090185069520b102")]).unwrap_err();
        assert!(e.contains("0x06"), "{e}");
    }

    #[test]
    fn missing_command_report_is_refused() {
        // report 6 renumbered to 7
        let e = check(&[mutate("09018506951fb102", "09018507951fb102")]).unwrap_err();
        assert!(e.contains("0x06") && e.contains("missing"), "{e}");
    }

    #[test]
    fn wrong_status_report_is_refused() {
        // status input report renumbered 4 -> 9
        assert!(check(&[mutate("0901850419002900", "0901850919002900")]).is_err());
    }

    #[test]
    fn wrong_usage_page_is_refused() {
        // vendor channel moved from page 0x0A to 0xFF00-ish (0x05ff)
        assert!(check(&[mutate("050a0900a101090185051500", "05ff0900a101090185051500")]).is_err());
    }

    #[test]
    fn different_big_report_size_is_refused() {
        assert!(check(&[mutate("090185bf9587b102", "090185bf9588b102")]).is_err());
    }

    #[test]
    fn hex_dump_formats() {
        assert_eq!(hex_dump(&[1, 2, 255]), "  0000: 01 02 FF\n");
    }
}

//! Tells from its bytes alone which program an `opengl32.dll` belongs to.
//! Nothing is loaded or run. Every read is bounds-checked, because the file can
//! be anything.

/// The DLL of rtZwift keeps the name it was built as in its export directory,
/// whatever the file is called afterwards.
const BUILT_AS: &[u8] = b"rtzwift.dll";
/// Start of `BUILD` in `src/logging.rs`: `rtZwift v0.1.0 (0123456789ab)`.
const BUILD_MARK: &[u8] = b"rtZwift v";

const MACHINE_X64: u16 = 0x8664;
const PE32_PLUS: u16 = 0x20B;
const SECTION_HEADER_LEN: usize = 40;
/// Longest text looked at after a build mark: a version, a full Git hash and
/// `-dirty` fit. A limit keeps a file full of false marks quick to read.
const BUILD_TEXT_LEN: usize = 80;

#[derive(Debug, PartialEq, Eq)]
pub enum Dll {
    RtZwift {
        /// `None` if the build did not know it.
        revision: Option<String>,
    },
    /// A DLL, but not rtZwift's.
    Other,
    /// For another kind of processor. The 64-bit Zwift cannot load it.
    Not64Bit,
    /// Not a DLL, or only a part of one.
    Damaged,
}

pub fn identify(file: &[u8]) -> Dll {
    let Some(headers) = Headers::read(file) else {
        return Dll::Damaged;
    };
    if !headers.is_64_bit {
        return Dll::Not64Bit;
    }
    if headers.built_as(file).is_some_and(|name| name == BUILT_AS) {
        Dll::RtZwift {
            revision: revision(file),
        }
    } else {
        Dll::Other
    }
}

struct Headers {
    is_64_bit: bool,
    /// `None` unless this is a 64-bit DLL with a list of exports.
    export_directory: Option<u32>,
    sections: Vec<Section>,
}

struct Section {
    address: u32,
    offset: u32,
    len: u32,
}

impl Headers {
    /// `None` if the headers are not those of a Windows program, or if the file
    /// ends before the content they announce.
    fn read(file: &[u8]) -> Option<Self> {
        if !file.starts_with(b"MZ") {
            return None;
        }
        let pe = u32_at(file, 0x3C)? as usize;
        if bytes_at(file, pe, 4)? != b"PE\0\0" {
            return None;
        }
        let machine = u16_at(file, pe.checked_add(4)?)?;
        let section_count = u16_at(file, pe.checked_add(6)?)? as usize;
        let optional_len = u16_at(file, pe.checked_add(20)?)? as usize;
        let optional = pe.checked_add(24)?;
        let magic = u16_at(file, optional)?;

        let is_64_bit = machine == MACHINE_X64 && magic == PE32_PLUS;
        let export_directory = is_64_bit
            .then(|| u32_at(file, optional + 112))
            .flatten()
            .filter(|address| *address != 0);

        let first = optional.checked_add(optional_len)?;
        let sections = (0..section_count)
            .map(|n| {
                let header = first + n * SECTION_HEADER_LEN;
                let section = Section {
                    address: u32_at(file, header + 12)?,
                    len: u32_at(file, header + 16)?,
                    offset: u32_at(file, header + 20)?,
                };
                bytes_at(file, section.offset as usize, section.len as usize)?;
                Some(section)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            is_64_bit,
            export_directory,
            sections,
        })
    }

    /// The name given to the DLL when it was linked.
    fn built_as<'a>(&self, file: &'a [u8]) -> Option<&'a [u8]> {
        let directory = self.offset(self.export_directory?)?;
        let name = self.offset(u32_at(file, directory.checked_add(12)?)?)?;
        file.get(name..)?.split(|byte| *byte == 0).next()
    }

    /// Where the content loaded at `address` is in the file.
    fn offset(&self, address: u32) -> Option<usize> {
        self.sections.iter().find_map(|section| {
            let inside = address.checked_sub(section.address)?;
            (inside < section.len).then_some(section.offset as usize + inside as usize)
        })
    }
}

/// The revision in the first complete build mark. Only a Git revision is
/// accepted, so that no other text from the file is ever repeated.
fn revision(file: &[u8]) -> Option<String> {
    file.windows(BUILD_MARK.len())
        .enumerate()
        .filter(|(_, window)| *window == BUILD_MARK)
        .find_map(|(at, _)| {
            let rest = &file[at + BUILD_MARK.len()..];
            let rest = &rest[..rest.len().min(BUILD_TEXT_LEN)];
            let version_len = rest
                .iter()
                .take_while(|b| b.is_ascii_digit() || **b == b'.')
                .count();
            let rest = rest[version_len..].strip_prefix(b" (")?;
            let text = rest.split(|byte| *byte == b')').next()?;
            let text = std::str::from_utf8(text).ok()?;
            let hash = text.strip_suffix("-dirty").unwrap_or(text);
            let is_hash =
                (7..=40).contains(&hash.len()) && hash.bytes().all(|b| b.is_ascii_hexdigit());
            is_hash.then(|| text.to_owned())
        })
}

fn bytes_at(file: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    file.get(at..at.checked_add(len)?)
}

fn u16_at(file: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes_at(file, at, 2)?.try_into().ok()?))
}

fn u32_at(file: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes_at(file, at, 4)?.try_into().ok()?))
}

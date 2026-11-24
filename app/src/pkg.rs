// Reading the original package: a WinZip self-extractor whose ZIP lives in a
// PE section called "_winzip_". Nothing here runs the original program.

use flate2::read::DeflateDecoder;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use zip::{CompressionMethod, ZipArchive};

#[derive(Clone, Debug)]
pub struct PkgEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

/// The stub's own description of the archive: the block it writes into itself
/// at 0x407918 ("NMC\x01sfx\x02" + six dwords + the ready word at +0x2A). These
/// values are global variables the stub reads directly (0x403858 uses
/// DAT_00407928, 0x402511 uses DAT_0040792c, 0x403fb4 seeks to DAT_00407924,
/// 0x403218 tests DAT_00407942), not a separate record.
/// Every field below is read from the original file, and the CRC is recomputed
/// the way 0x4036af does it.
#[derive(Clone, Debug)]
pub struct SfxHeader {
    /// File offset of the block itself.
    pub block_offset: usize,
    /// Dword at block+8: the CRC the stub compares against (0x407920).
    pub crc_stored: u32,
    /// Recalculated CRC over the stub, see `stub_crc`.
    pub crc_computed: u32,
    /// Dword at block+0x0c (0x407924): bytes covered by the CRC; the ZIP starts here.
    pub header_len: usize,
    /// Dword at block+0x10 (0x407928): start of the `_winzip_` payload section.
    pub payload_start: usize,
    /// Dword at block+0x14 (0x40792c): where the ZIP end-of-directory sits.
    pub eocd_offset: usize,
    /// Dword at block+0x18 (0x407930): sum of the uncompressed sizes the stub
    /// divides by for its progress percentage (0x4015a5).
    pub unpacked_total: u64,
    /// Dword at block+0x1c (0x407934): behaviour bits tested all over the stub.
    pub flags: u32,
    /// Dword at 0x40794e: the entry-point RVA the stub expects. 0x403178 reads
    /// the DOS header (0x40 bytes), seeks to e_lfanew, reads 0xF8 bytes of PE
    /// headers and compares PE+0x28 (AddressOfEntryPoint) with this value.
    pub expected_entry_rva: u32,
    /// AddressOfEntryPoint from this file's PE header (PE+0x28 = e_lfanew+0x28).
    pub entry_rva: u32,
    /// Word at block+0x2A (0x407942): 0xFFFF means the stub's header block is
    /// complete. WinMain (0x403218) tests this word before opening the main
    /// dialog; when it is zero the stub only shows message 0, "This is an
    /// incomplete self-extractor; please re-create the file and try again."
    pub header_ready: u16,
}

impl SfxHeader {
    /// 0x402dea only calls the CRC check (0x4036af) when the stored dword at
    /// block+8 is not zero; zero means "no checksum in this header". When the
    /// field is present it must match the CRC over the stub.
    pub fn crc_ok(&self) -> bool {
        self.crc_stored == 0 || self.crc_stored == self.crc_computed
    }

    /// True when the stub has this behaviour bit set (0x403218, 0x402dea,
    /// 0x402511, 0x401fbe).
    pub fn flag(&self, bit: u32) -> bool {
        self.flags & bit != 0
    }
}

/// The stub's own settings block (0x403858): the value of DAT_00407924 minus
/// the value of DAT_00407928 = 62 raw-Deflate bytes at file offset 28 160
/// (0x40A000, the `_winzip_` payload start), holding eight null-terminated
/// strings. Verified against this package; the mapping to the stub's globals is
/// the order 0x403858 copies them in.
#[derive(Clone, Debug, Default)]
pub struct SfxSettings {
    /// 1 -> DAT_00407ce8: the "Unzip to folder" default. "." means the current
    /// directory, which WinMain (0x403218) set to the .exe's own folder.
    pub folder: String,
    /// 2 -> DAT_00407e40: the file the "when done unzipping open" box runs.
    pub open_file: String,
    /// 3 -> DAT_00407e44: arguments for that file.
    pub open_args: String,
    /// 4 -> DAT_00407c80: licensee name. 0x402511 only tests whether it is
    /// empty: empty puts message 42 in the status line and posts WM_COMMAND
    /// 199; the About button (0x70) shows message 43 or 44. Message 41
    /// "Licensed to %s" exists in the table but no stub function calls it.
    pub licensee: String,
    /// 5 -> DAT_00407ce4: extra message shown in its own box before the window.
    pub message: Option<String>,
    /// 6 -> DAT_00407e4c: window title, used only when flag 0x10 is set
    /// (0x403858 checks that flag before copying this string).
    pub title: String,
    /// 7 -> DAT_00407e48.
    pub text7: String,
    /// 8 -> DAT_00407e50.
    pub text8: String,
    pub compressed: usize,
    pub inflated: usize,
}

/// Message table: 54 dword offsets at 0x407000, the OEM text length at
/// 0x4070d4 (3410 here), and a 1808-byte Deflate block at 0x4070d8 that
/// 0x4037a3 inflates into a 5424-byte buffer (0x1530) and converts from OEM
/// (CP866) with OemToCharBuffA. Lookup is 0x40108f: table[i] + base.
///
/// Entries 0..52 are the messages. Entry 53 points at 3410, the dialog template
/// that WinMain (0x403218) hands to DialogBoxIndirectParamA as FUN_0040108f(0x35).
/// Text + template = 4060 bytes; 650 bytes belong to the template.
pub const MESSAGE_COUNT: usize = 53;
pub const MESSAGE_TABLE_ENTRIES: usize = 54;
pub const MESSAGE_TEXT_LEN: usize = 3410;
pub const MESSAGE_INFLATED: usize = 4060;
pub const DIALOG_TEMPLATE_OFFSET: usize = 3410;
pub const DIALOG_TEMPLATE_LEN: usize = 650;
const MESSAGE_TABLE_VA: usize = 0x407000;
const MESSAGE_TEXT_LEN_VA: usize = 0x4070d4;
const MESSAGE_BLOCK_VA: usize = 0x4070d8;
/// 0x4037a3 passes this number to the inflater as the compressed size
/// (`DAT_004083d4 = 0x710`), i.e. the 1808 bytes that unpack to 4060.
const MESSAGE_BLOCK_LEN: usize = 1808;
const MESSAGE_BUFFER: usize = 0x1530;
/// 0x4037a3 writes 0xDEAD just past the usable 0x152E bytes and refuses the
/// block if the inflater overwrites that guard.
const MESSAGE_SENTINEL_OFFSET: usize = 0x152e;
const MESSAGE_SENTINEL: u16 = 0xdead;
/// 0x403178 compares the PE entry point with the dword stored here.
const EXPECTED_ENTRY_RVA_VA: usize = 0x40794e;
/// Word at block+0x2A (0x407942): this value means the header block is
/// complete. WinMain (0x403218) shows message 0 when the word is zero.
pub const HEADER_READY: u16 = 0xFFFF;

const SFX_MARKER: &[u8; 8] = b"NMC\x01sfx\x02";
/// 0x403d36 refuses a name longer than 200 bytes.
pub const MAX_NAME: usize = 200;
/// Paths are built in 0x105 = 261-byte buffers (0x40176e, 0x401877).
/// Both functions append while `folder + 1 + name < 0x105`, so a finished
/// path of 260 bytes is accepted and 261 is the first rejected length.
pub const PATH_BUFFER: usize = 261;
/// 0x403a27 writes a file in 2048-byte pieces (`cmp ...,0x800` flushes the buffer).
pub const EXTRACT_CHUNK: usize = 2048;
/// 0x4015a5 moves the progress counter forward every 65536 bytes (0x10000).
pub const PROGRESS_STEP: u64 = 65536;
/// 0x402511 starts the 0x45 timer at 500 ms only while the end of the central
/// directory is below 0x80000 and header flag 0x1000 (multi-part) is clear.
pub const METER_TIMER_MS: u32 = 500;
pub const METER_TIMER_MAX_EOCD: usize = 524_288;
/// 0x402511 compares the counter with `total / 3`; while it is smaller the
/// timer hides the status line and reveals the bar, then removes itself.
pub const METER_DIVISOR: u64 = 3;
/// 0x403218 copies header flag 0x100 into the same global that 0x403d36 later
/// sets from each ZIP record's encryption bit 0x1.
pub const FLAG_ENCRYPTED_DEFAULT: u32 = 0x100;
/// Message 40 from the table at 0x407000: "%s\n\n%s\n".
/// 0x402511's About button passes only one argument (the seventh settings
/// string), so the original prints the second %s from whatever is on the stack.
pub const MESSAGE_ABOUT_FORMAT: &str = "%s\n\n%s\n";

// Message numbers the stub passes to 0x40108f. The dialog procedure (0x402511)
// and the record reader (0x403d36) use these indices; naming them here keeps
// the capsule's wording tied to the table instead of to remembered numbers.
/// 0x403d36: encrypted record without a password.
pub const MSG_NO_PASSWORD: usize = 5;
/// 0x405575: the password did not decrypt the 12-byte header.
pub const MSG_BAD_PASSWORD: usize = 6;
/// 0x402511: status line after a failed unpack.
pub const MSG_UNZIP_ABORTED: usize = 13;
/// 0x401ab2: MB_YESNOCANCEL question about an existing file.
pub const MSG_OVERWRITE: usize = 16;
/// 0x402511: the folder edit box was empty.
pub const MSG_NO_FOLDER: usize = 17;
/// 0x402511: "%d file(s) unzipped successfully".
pub const MSG_UNZIPPED_OK: usize = 21;
/// 0x403a27: any method other than 0 (stored) and 8 (deflate).
pub const MSG_UNSUPPORTED_METHOD: usize = 29;
/// 0x403a27: CRCs differ, with both values.
pub const MSG_BAD_CRC: usize = 30;
/// 0x402511: long file name replaces the title.
pub const MSG_LONG_NAME: usize = 51;
/// 0x402511: status line when the licensee string is empty.
pub const MSG_NOT_LICENSED: usize = 42;
/// 0x403d36 / 0x403f09: a stored name longer than 200 bytes.
pub const MSG_NAME_TOO_LONG: usize = 50;
/// 0x40176e / 0x401877: the path no longer fits 0x105 bytes.
pub const MSG_CANT_CREATE: usize = 28;
/// 0x401849: GetDriveTypeA said 0 or 1.
pub const MSG_BAD_DRIVE: usize = 45;
/// 0x40176e / 0x401877: the folder field cannot be used.
pub const MSG_BAD_FOLDER: usize = 52;
/// 0x402511: the status line while records are being written.
pub const MSG_UNZIPPING: usize = 34;

// The record scanner 0x403fb4 and the disk-set rules 0x40132a / 0x4014d8.
// 0x402dea writes these dwords into DAT_00408668 .. before the scan starts,
// and 0x403fb4 compares each 4 bytes it reads with 0x401028. Reading them from
// the file instead of trusting the zip crate is what lets the capsule say
// "the same 34 records the original walks" and refuse a foreign archive with
// the original's own sentence.
pub const SIG_LOCAL: [u8; 4] = *b"PK\x03\x04";
pub const SIG_CENTRAL: [u8; 4] = *b"PK\x01\x02";
pub const SIG_EOCD: [u8; 4] = *b"PK\x05\x06";
pub const SIG_EOCD_OLD: [u8; 4] = *b"PK\x05\x05";
pub const SIG_DESCRIPTOR: [u8; 4] = *b"PK\x07\x08";
/// DAT_00407e90 = 'P','K','0','0': the marker a spanned archive starts with.
pub const SIG_SPANNING: [u8; 4] = *b"PK00";
/// 0x403d36 reads 0x1A bytes after the local signature.
pub const LOCAL_TAIL: usize = 0x1a;
/// 0x403f09 reads 0x2A bytes after the central signature.
pub const CENTRAL_TAIL: usize = 0x2a;
/// 0x403f79 reads 0x12 bytes after the end-of-directory signature, then
/// skips that record's comment (the word at +16 of the read buffer).
pub const EOCD_TAIL: usize = 0x12;
/// 0x40132a swaps the archive's last extension for ".ZIP" (first try) or
/// ".EXE" (second try): 0x40132a compares param_2 with 0 and copies
/// DAT_004079b0 or DAT_004079b8 over the dot.
pub const VOLUME_FIRST_EXT: &str = ".ZIP";
pub const VOLUME_SECOND_EXT: &str = ".EXE";
/// 0x4014d8 only accepts a volume whose label begins with this and then holds
/// a decimal disk number.
pub const VOLUME_LABEL_PREFIX: &str = "PKBACK#";
/// 0x40132a asks for one disk; 0x402511 never touches these.
pub const MSG_INSERT_DISK: usize = 1;
pub const MSG_INSERT_LAST: usize = 2;
pub const MSG_LABEL_MISSING: usize = 3;
pub const MSG_BAD_LABEL: usize = 4;
/// 0x403fb4: a dword that is none of the signatures above.
pub const MSG_INVALID_HEADER: usize = 31;
/// 0x401dc7: seeking to the end of the stub before the scan failed.
pub const MSG_IO_ERROR: usize = 37;
/// 0x402dea / 0x403178: the archive is damaged, truncated or patched.
pub const MSG_DAMAGED: usize = 39;
/// 0x40132a's label question is MB_YESNOCANCEL|MB_ICONQUESTION (0x22), and
/// message 11's cancel question is MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2
/// (0x124): both were read in 0x402511 / 0x401c2b.
pub const MB_RETRY_STYLE: u32 = 0x22;
pub const MB_ABORT_QUESTION_STYLE: u32 = 0x124;
/// 0x401c2b: "Abort unzip operation?" is asked between records.
pub const MSG_ABORT_QUESTION: usize = 11;

// The dialog procedure 0x402511, read again in this session. These are the
// exact control ids, messages and numbers it uses; the package report quotes
// them so the capsule describes the original window instead of a generic bar.
/// 0x402511: SetTimer(param_1, 0x45, 500, 0) and the WM_TIMER branch.
pub const TIMER_ID: usize = 0x45;
pub const WM_TIMER_MESSAGE: u32 = 0x113;
pub const WM_COMMAND_MESSAGE: u32 = 0x111;
/// Progress bar control, class "Meter" (0x4040d6 / 0x40412b).
pub const METER_CONTROL: usize = 0xc9;
/// Status line that carries "Unzipping %s" and the result.
pub const STATUS_CONTROL: usize = 0x6d;
/// "Unzip to folder:" edit box (EM_SETLIMITTEXT below).
pub const FOLDER_CONTROL: usize = 0x6a;
/// "Overwrite files without prompting" checkbox.
pub const OVERWRITE_CONTROL: usize = 0x66;
/// 0x40412b: custom messages the dialog sends to the Meter window.
pub const PBM_SETRANGE: u32 = 0x400;
pub const PBM_GETRANGE: u32 = 0x401;
pub const PBM_SETPOS: u32 = 0x402;
pub const PBM_GETPOS: u32 = 0x403;
/// 0x40412b: WM_CREATE sets range 100 and position 50.
pub const METER_RANGE: u16 = 100;
pub const METER_START: u16 = 50;
/// Button messages used on the overwrite checkbox.
pub const BM_GETCHECK: u32 = 0xf0;
pub const BM_SETCHECK: u32 = 0xf1;
/// 0x402511 sends EM_SETLIMITTEXT (0xc5) with 0x104 to the folder box.
pub const EM_SETLIMITTEXT: u32 = 0xc5;
/// 0x402511 puts message 51 in the title once the file name is longer than 24.
pub const TITLE_NAME_LIMIT: usize = 24;
/// MessageBox styles the stub passes: errors 0x10, the fifth settings string
/// 0x2000 (MB_TASKMODAL), and the overwrite question MB_YESNOCANCEL.
pub const MB_ICONHAND: u32 = 0x10;
pub const MB_TASKMODAL: u32 = 0x2000;
pub const MB_YESNOCANCEL: u32 = 3;
/// Answers of that question: 6 writes, 7 skips this file, 2 aborts the unpack.
pub const IDYES: i32 = 6;
pub const IDNO: i32 = 7;
pub const IDCANCEL: i32 = 2;
/// 0x402511 centering: SetWindowPos with SWP_NOSIZE | SWP_NOZORDER.
pub const DIALOG_CENTER_FLAGS: u32 = 0x11;
/// Control ids of the two dialog buttons.
pub const BUTTON_UNZIP: usize = 1;
pub const BUTTON_CLOSE: usize = 2;
/// 0x4036af reads exactly `header_len` bytes and its loop runs
/// `header_len - 7` times, so a marker that starts in the last seven bytes is
/// never found. Its four checksum bytes live at marker+8..marker+0xb.
pub const SFX_MARKER_TAIL: usize = 8;
/// String buffers 0x403218 allocates before 0x403858 fills them (bytes).
pub const SETTINGS_TITLE_BUFFER: usize = 0x41;
pub const SETTINGS_FILE_BUFFER: usize = 0x101;
pub const SETTINGS_MESSAGE_BUFFER: usize = 0x202;
pub const SETTINGS_TEXT7_BUFFER: usize = 0x204;
pub const SETTINGS_TEXT8_BUFFER: usize = 0x200;
/// Folder and licensee are static buffers read with a 0x105 limit.
pub const SETTINGS_STATIC_LIMIT: usize = 0x105;
/// The folder edit box accepts this many characters (0x402511 sends
/// EM_SETLIMITTEXT with 0x104).
pub const FOLDER_LIMIT: usize = 260;
/// 0x403858 splits the inflated block into exactly eight strings, in the order
/// it copies them into DAT_00407ce8, 0x407e40, 0x407e44, 0x407c80, 0x407ce4,
/// 0x407e4c, 0x407e48, 0x407e50. An empty string leaves its global empty or,
/// for the fifth, unallocated.
pub const SETTINGS_STRINGS: usize = 8;
/// Where the archive's end-of-directory record sits (0x40792c), used when the
/// header block does not carry the field.
pub const EOCD_OFFSET: usize = 1954529;
/// Sum of the compressed sizes in the directory.
pub const COMPRESSED_BYTES: u64 = 1919849;
/// 0x4016e9 fills this 256-entry CRC-32 table (1024 bytes) at startup; every
/// 0x401709 call indexes it, and 0x403a27 compares the result with the record.
pub const CRC_TABLE_VA: usize = 0x407ea0;
/// 0x401056 is a memset. 0x402dea calls it with (0x407ea0, 0, 0x400) when the
/// licensee string is empty, after 0x4016e9 has built the table. A zeroed
/// table makes 0x401709 return the same value for every file, so the first
/// 0x403a27 CRC check fails with message 30: an unlicensed build cannot
/// unpack. In this package the licensee is "Canon Europe Ltd", so the wipe
/// never happens.
pub const CRC_TABLE_BYTES: usize = 0x400;
/// 0x4036af hashes the header in one of two ways. It passes the buffer to
/// 0x401709 from offset `iVar6`, and `iVar6` is zero unless bit 0x800 of
/// DAT_00407934 is set; only then does 0x403a1a supply `e_lfanew + 0xF8`.
/// This package has 0x800 (flags 0x10A0A), so its CRC starts after the PE
/// headers — but the other branch is a real rule, not a constant.
pub const CRC_FROM_PE_HEADERS: u32 = 0x800;
/// WinMain 0x403218 builds the buttons of the pre-window message (the fifth
/// settings string) from two flags: 0x80000 adds MB_YESNO (4) and 0x100000
/// adds MB_OKCANCEL (1); MB_TASKMODAL (0x2000) is always there. Answers IDNO
/// (7) and IDCANCEL (2) both return from WinMain without opening the dialog.
pub const FLAG_PREFLIGHT_YESNO: u32 = 0x80000;
pub const FLAG_PREFLIGHT_OKCANCEL: u32 = 0x100000;
pub const MB_OK: u32 = 0;
pub const MB_OKCANCEL: u32 = 1;
pub const MB_YESNO: u32 = 4;

#[derive(Clone, Debug)]
pub struct Package {
    pub data: Vec<u8>,
    /// Where the reader starts the archive: 0 when the archive uses absolute
    /// offsets (this package does — its central directory points at absolute
    /// file positions), otherwise the archive's own start.
    pub offset: usize,
    /// Where the first local file header is (0x407924), for display.
    pub zip_start: usize,
    pub entries: Vec<PkgEntry>,
    pub note: String,
    pub sfx: Option<SfxHeader>,
    /// The eight strings 0x403858 reads out of the settings block.
    pub settings: Option<SfxSettings>,
    /// The 53 strings 0x40108f looks up, in index order.
    pub messages: Option<Vec<String>>,
    /// The 54 dword offsets at 0x407000 that index those strings: entry 53 is
    /// 3410, where the dialog template starts.
    pub message_offsets: Option<Vec<u32>>,
    /// A read-only pass over every entry with the original's rules and the
    /// stub's progress formula; done once when the package is loaded.
    pub verification: Option<Result<Unpacked, String>>,
    /// The 0x403fb4 signature walk over this archive, so the report can say
    /// how many records the original itself would step over.
    pub scan: Option<Result<ArchiveScan, String>>,
    /// Set when the archive had to be taken from the next disk of a set
    /// (0x40132a: same name with .ZIP, then .EXE).
    pub volume_from: Option<String>,
}

/// What an unpack produced.
#[derive(Clone, Copy, Debug)]
pub struct Unpacked {
    pub files: usize,
    pub bytes: u64,
    pub replaced: usize,
    /// Bytes the stub's counter would have seen: only complete 2048-byte
    /// buffers count (0x403a27 flushes 0x800 at a time and 0x4015a5 adds that
    /// buffer). The last partial buffer of every file is written but never
    /// added to the counter — this package ends at 3 336 192 of 3 368 567.
    pub counted: u64,
    /// The stub's own percentage formula (0x4015a5) against 0x407930. Because
    /// of the missing partial buffers it stops at 99, not 100.
    pub percent: u32,
    /// How many times the stub would have moved its counter forward
    /// (`0x4015a5` only refreshes every 0x10000 bytes).
    pub updates: u64,
}

/// What one pass of 0x403fb4 found. The stub walks the archive with 4-byte
/// reads: a local record (0x403d36), a central record (0x403f09), the
/// end-of-directory (0x403f79), a "PK00" spanning marker, and refuses
/// anything else, including a bare PK 07 08 data descriptor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArchiveScan {
    pub local: usize,
    pub central: usize,
    pub spanning: usize,
    /// File offset of the end-of-directory signature, when the walk reached it.
    pub eocd: Option<usize>,
}

/// The record walk of 0x403fb4, on the bytes of the archive. Sizes are the
/// stub's: 0x403d36 reads 0x1A bytes after the local signature (name length
/// at +22, extra length at +24, compressed size at +14), 0x403f09 reads 0x2A
/// after the central signature (name +24, extra +26, comment +28), 0x403f79
/// reads 0x12 and skips the comment length at +16. A name over 200 bytes is
/// message 50; an unknown dword is message 31; running out of bytes is 37.
pub fn scan_archive(data: &[u8], start: usize) -> Result<ArchiveScan, String> {
    let mut scan = ArchiveScan::default();
    let mut pos = start;
    loop {
        let Some(sig) = data.get(pos..pos + 4) else {
            return Err(format!(
                "0x403fb4: чтение за концом файла на байте {pos} — сообщение №{MSG_IO_ERROR}"
            ));
        };
        match [sig[0], sig[1], sig[2], sig[3]] {
            SIG_LOCAL => {
                let tail = data.get(pos + 4..pos + 4 + LOCAL_TAIL).ok_or_else(|| {
                    format!("0x403d36: заголовок файла обрывается на байте {pos}")
                })?;
                let name_len = u16::from_le_bytes([tail[22], tail[23]]) as usize;
                let extra = u16::from_le_bytes([tail[24], tail[25]]) as usize;
                let compressed = u32::from_le_bytes([tail[14], tail[15], tail[16], tail[17]]) as usize;
                if name_len > MAX_NAME {
                    return Err(format!(
                        "0x403d36: имя длиной {name_len} Б — сообщение №{MSG_NAME_TOO_LONG}"
                    ));
                }
                scan.local += 1;
                pos += 4 + LOCAL_TAIL + name_len + extra + compressed;
            }
            SIG_CENTRAL => {
                let tail = data.get(pos + 4..pos + 4 + CENTRAL_TAIL).ok_or_else(|| {
                    format!("0x403f09: запись каталога обрывается на байте {pos}")
                })?;
                let name_len = u16::from_le_bytes([tail[24], tail[25]]) as usize;
                let extra = u16::from_le_bytes([tail[26], tail[27]]) as usize;
                let comment = u16::from_le_bytes([tail[28], tail[29]]) as usize;
                if name_len > MAX_NAME {
                    return Err(format!(
                        "0x403f09: имя длиной {name_len} Б — сообщение №{MSG_NAME_TOO_LONG}"
                    ));
                }
                scan.central += 1;
                pos += 4 + CENTRAL_TAIL + name_len + extra + comment;
            }
            SIG_EOCD | SIG_EOCD_OLD => {
                let tail = data.get(pos + 4..pos + 4 + EOCD_TAIL).ok_or_else(|| {
                    format!("0x403f79: конец каталога обрывается на байте {pos}")
                })?;
                let comment = u16::from_le_bytes([tail[16], tail[17]]) as usize;
                scan.eocd = Some(pos);
                // 0x403f79 reads 0x12 bytes and then skips the comment, so a
                // record whose comment runs past the file is a broken archive.
                let end = pos + 4 + EOCD_TAIL + comment;
                if end > data.len() {
                    return Err(format!(
                        "0x403f79: комментарий длиной {comment} Б выходит за файл (байт {end} при длине {}) — сообщение №{MSG_DAMAGED}",
                        data.len()
                    ));
                }
                return Ok(scan);
            }
            SIG_SPANNING => {
                scan.spanning += 1;
                pos += 4;
            }
            SIG_DESCRIPTOR => {
                // A data descriptor belongs after a record's data, where
                // 0x403d36 skips it; on its own it is not a signature the
                // scan accepts, so the stub answers message 31.
                return Err(format!(
                    "0x403fb4: подпись PK 07 08 на байте {pos} без записи перед ней — сообщение №{MSG_INVALID_HEADER}"
                ));
            }
            _ => {
                return Err(format!(
                    "0x403fb4: подпись {:02X} {:02X} {:02X} {:02X} на байте {pos} не из таблицы 0x402dea — сообщение №{MSG_INVALID_HEADER}",
                    sig[0], sig[1], sig[2], sig[3]
                ))
            }
        }
    }
}

/// 0x4014d8: GetVolumeInformationA must succeed and the label must begin
/// with "PKBACK#"; the stub then skips everything up to the first decimal
/// digit and builds the disk number from consecutive digits. Any other label
/// is 0xFFFF, which 0x40132a turns into its "wrong disk" message.
pub fn volume_number(label: &str) -> Option<u32> {
    let rest = label.strip_prefix(VOLUME_LABEL_PREFIX)?;
    let start = rest.find(|c: char| c.is_ascii_digit())?;
    let digits: String = rest[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// 0x40132a: when the next disk has to be read, the stub copies the archive
/// path and overwrites everything from its last dot with ".ZIP" on the first
/// try and ".EXE" on the second (0x4079b0 / 0x4079b8). A path without a dot
/// gets the extension appended, which is the only place the capsule is more
/// forgiving than the original's unguarded backwards loop.
pub fn volume_path(path: &Path, second: bool) -> PathBuf {
    let ext = if second {
        VOLUME_SECOND_EXT
    } else {
        VOLUME_FIRST_EXT
    };
    let text = path.to_string_lossy().to_string();
    let dot = text
        .rfind('.')
        .filter(|d| text.rfind(['\\', '/']).map(|s| *d > s).unwrap_or(true));
    let stem = match dot {
        Some(d) => &text[..d],
        None => text.as_str(),
    };
    PathBuf::from(format!("{stem}{ext}"))
}

fn crc32_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    crc
}

/// The stub's progress percentage, exactly as 0x4015a5 (and 0x401ab2) does
/// it: with a total below 100 the multiply comes first, otherwise it divides
/// the total by 100 to keep the value in a word.
pub fn progress_percent(done: u64, total: u64) -> u32 {
    if total == 0 {
        return 0;
    }
    if total < 100 {
        ((done.saturating_mul(100) / total) & 0xffff) as u32
    } else {
        ((done / (total / 100)) & 0xffff) as u32
    }
}

/// 0x40176e and 0x401877 accept a finished path only while it is shorter than
/// the 0x105-byte buffer. The comparison is `< 0x105`, not `<= 0x104`: 260
/// bytes fit, 261 do not.
pub fn path_fits(path_len: usize) -> bool {
    path_len < PATH_BUFFER
}

/// 0x4036af reads exactly `header_len` bytes with `_lread` and then runs a loop
/// of `header_len - 7` steps from the buffer start, comparing eight bytes at
/// `pcVar5`. The last position it can try is therefore `header_len - 8`; a
/// marker that begins in the final seven bytes is invisible to the original.
pub fn marker_search_end(header_len: usize) -> Option<usize> {
    header_len.checked_sub(SFX_MARKER_TAIL)
}

/// After finding the marker, 0x4036af writes four zero bytes at marker+8 to
/// blank the checksum before hashing. Those four bytes must lie inside the
/// `header_len` bytes the stub read; otherwise the original would write past
/// its own buffer, so this reader treats such a header as unreadable.
pub fn sfx_crc_fits(header_len: usize, marker: usize) -> bool {
    marker
        .checked_add(12)
        .map(|end| end <= header_len)
        .unwrap_or(false)
}

/// 0x4015a5 moves the bar only while the dialog has revealed it
/// (`DAT_00407e24 != 0`). The byte counter always grows; the percentage is
/// turned into PBM_SETPOS only in that state.
pub fn progress_percent_when_visible(done: u64, total: u64, meter_visible: bool) -> Option<u32> {
    meter_visible.then(|| progress_percent(done, total))
}

/// The answer to 0x401ab2's question, with the ids MessageBoxA returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverwriteAction {
    /// IDYES (6) or no question at all.
    Write,
    /// IDNO (7): the original leaves this file alone and moves on.
    Skip,
    /// IDCANCEL (2): `_longjmp(..., 1)` stops the whole unpack.
    Abort,
}

/// 0x401ab2: with the "overwrite without prompting" flag set, or with no file
/// at that path, the stub writes at once. Otherwise it asks message 16 with
/// MB_YESNOCANCEL (3); only IDYES writes, IDNO skips the single file and any
/// other answer (IDCANCEL) aborts everything.
pub fn overwrite_action(overwrite_allowed: bool, exists: bool, answer: i32) -> OverwriteAction {
    if overwrite_allowed || !exists {
        return OverwriteAction::Write;
    }
    match answer {
        IDYES => OverwriteAction::Write,
        IDNO => OverwriteAction::Skip,
        _ => OverwriteAction::Abort,
    }
}

/// 0x402511: the 500 ms timer exists only for archives whose end-of-directory
/// record is below 0x80000 and which are not multi-part (flag 0x1000).
pub fn meter_uses_timer(eocd_offset: usize, flags: u32) -> bool {
    eocd_offset < METER_TIMER_MAX_EOCD && flags & 0x1000 == 0
}

/// 0x402511's WM_TIMER branch: while the counter is below `total / 3` it hides
/// the status line, shows the bar and keeps the timer; once the counter reaches
/// that threshold it kills the timer. Without a timer the bar is shown at once.
pub fn meter_reveal_threshold(total: u64) -> u64 {
    total / METER_DIVISOR
}

/// 0x401224 clamps the ZIP record's DOS time before setting it on the file:
/// seconds field <= 29, minutes <= 0x760, hours <= 0xB800.
pub fn clamp_dos_time(dos: u16) -> u16 {
    let mut sec = dos & 0x1f;
    if sec > 0x1d {
        sec = 0x1d;
    }
    let min = if dos & 0x7e0 < 0x761 { dos & 0x7e0 } else { 0x760 };
    let hour = if dos & 0xf800 < 0xb801 { dos & 0xf800 } else { 0xb800 };
    sec | min | hour
}

/// 0x401224 clamps the DOS date too: day 1..31 (0 becomes 1), month 1..12,
/// where a month field below 0x20 becomes January and 0x181 or more December.
pub fn clamp_dos_date(dos: u16) -> u16 {
    let mut day = dos & 0x1f;
    if day == 0 {
        day = 1;
    } else if day > 0x1f {
        day = 0x1f;
    }
    let month = match dos & 0x1e0 {
        0..=0x1f => 0x20,
        0x20..=0x180 => dos & 0x1e0,
        _ => 0x180,
    };
    day | month | (dos & 0xfe00)
}

fn pe_layout(data: &[u8]) -> Option<(usize, Vec<(usize, usize, usize, usize)>)> {
    if data.len() < 0x40 || &data[0..2] != b"MZ" {
        return None;
    }
    let lfanew = u32::from_le_bytes(data.get(0x3c..0x40)?.try_into().ok()?) as usize;
    let coff = data.get(lfanew..lfanew + 24)?;
    if &coff[0..4] != b"PE\0\0" {
        return None;
    }
    let nsec = u16::from_le_bytes(coff.get(6..8)?.try_into().ok()?) as usize;
    let opt_size = u16::from_le_bytes(coff.get(20..22)?.try_into().ok()?) as usize;
    let opt = data.get(lfanew + 24..lfanew + 24 + opt_size)?;
    let base = u32::from_le_bytes(opt.get(28..32)?.try_into().ok()?) as usize;
    let mut off = lfanew + 24 + opt_size;
    let mut sections = Vec::with_capacity(nsec);
    for _ in 0..nsec {
        let hdr = data.get(off..off + 40)?;
        let vsize = u32::from_le_bytes(hdr[8..12].try_into().ok()?) as usize;
        let vaddr = u32::from_le_bytes(hdr[12..16].try_into().ok()?) as usize;
        let raw_size = u32::from_le_bytes(hdr[16..20].try_into().ok()?) as usize;
        let raw_ptr = u32::from_le_bytes(hdr[20..24].try_into().ok()?) as usize;
        sections.push((vaddr, vsize, raw_ptr, raw_size));
        off += 40;
    }
    Some((base, sections))
}

/// Translate a virtual address in the .exe (image base + RVA) to a file byte.
fn va_to_offset(data: &[u8], va: usize) -> Option<usize> {
    let (base, sections) = pe_layout(data)?;
    let rva = va.checked_sub(base)?;
    for (vaddr, vsize, raw_ptr, raw_size) in sections {
        if rva >= vaddr && rva < vaddr + vsize.max(raw_size) {
            let offset = raw_ptr.checked_add(rva - vaddr)?;
            return (offset < data.len()).then_some(offset);
        }
    }
    None
}

fn read_u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(offset..offset + 4)?.try_into().ok()?))
}

/// AddressOfEntryPoint, the dword 0x403178 compares with the value at 0x40794e:
/// the PE signature starts at e_lfanew, the optional header at +0x18, and its
/// AddressOfEntryPoint field at +0x10 (so PE+0x28).
fn pe_entry_rva(data: &[u8]) -> Option<u32> {
    let lfanew = read_u32_at(data, 0x3c)? as usize;
    read_u32_at(data, lfanew.checked_add(0x28)?)
}

/// Raw Deflate (no zlib header), refusing output beyond `max`.
fn inflate_raw(raw: &[u8], max: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut decoder = DeflateDecoder::new(raw).take(max as u64 + 1);
    decoder.read_to_end(&mut out).ok()?;
    (out.len() <= max).then_some(out)
}

/// OEM text as OemToCharBuffA reads it on a Russian system: CP866.
fn decode_oem(bytes: &[u8]) -> String {
    const CP866: [char; 128] = [
        'А', 'Б', 'В', 'Г', 'Д', 'Е', 'Ж', 'З', 'И', 'Й', 'К', 'Л', 'М', 'Н', 'О', 'П',
        'Р', 'С', 'Т', 'У', 'Ф', 'Х', 'Ц', 'Ч', 'Ш', 'Щ', 'Ъ', 'Ы', 'Ь', 'Э', 'Ю', 'Я',
        'а', 'б', 'в', 'г', 'д', 'е', 'ж', 'з', 'и', 'й', 'к', 'л', 'м', 'н', 'о', 'п',
        '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐',
        '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧',
        '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀',
        'р', 'с', 'т', 'у', 'ф', 'х', 'ц', 'ч', 'ш', 'щ', 'ъ', 'ы', 'ь', 'э', 'ю', 'я',
        'Ё', 'ё', 'Є', 'є', 'Ї', 'ї', 'Ў', 'ў', '°', '∙', '·', '√', '№', '¤', '■', '\u{a0}',
    ];
    bytes
        .iter()
        .map(|b| {
            if *b < 0x80 {
                *b as char
            } else {
                CP866[(*b - 0x80) as usize]
            }
        })
        .collect()
}

fn split_strings(bytes: &[u8], count: usize) -> Vec<String> {
    let mut out: Vec<String> = bytes.split(|b| *b == 0).map(decode_oem).collect();
    out.resize(count, String::new());
    out
}

/// Reads the settings block the way 0x403858 does, including the length it
/// computes from the two header fields (0x407924 - 0x407928).
pub fn read_sfx_settings(data: &[u8], h: &SfxHeader) -> Option<SfxSettings> {
    let len = h.header_len.checked_sub(h.payload_start)?;
    if len == 0 {
        return None;
    }
    let raw = data.get(h.payload_start..h.payload_start + len)?;
    let out = inflate_raw(raw, 4096)?;
    let mut s = split_strings(&out, SETTINGS_STRINGS);
    let take = |v: &mut Vec<String>, i: usize| std::mem::take(&mut v[i]);
    let folder = take(&mut s, 0);
    let open_file = take(&mut s, 1);
    let open_args = take(&mut s, 2);
    let licensee = take(&mut s, 3);
    let message = take(&mut s, 4);
    let title_raw = take(&mut s, 5);
    let text7 = take(&mut s, 6);
    let text8 = take(&mut s, 7);
    Some(SfxSettings {
        folder,
        open_file,
        open_args,
        licensee,
        message: Some(message).filter(|m| !m.is_empty()),
        // 0x403858 reads the sixth string into DAT_00407e4c only when the
        // header has flag 0x10; otherwise the bytes are skipped over.
        title: if h.flag(0x10) { title_raw } else { String::new() },
        text7,
        text8,
        compressed: len,
        inflated: out.len(),
    })
}

/// The 54 offsets at 0x407000, exactly as `0x40108f` uses them
/// (`return table[i] + base`). Kept next to the text so the app can show the
/// original's own numbering instead of guessing it.
pub fn read_message_offsets(data: &[u8]) -> Option<Vec<u32>> {
    let table = va_to_offset(data, MESSAGE_TABLE_VA)?;
    let mut offsets = Vec::with_capacity(MESSAGE_TABLE_ENTRIES);
    for i in 0..MESSAGE_TABLE_ENTRIES {
        offsets.push(read_u32_at(data, table + i * 4)?);
    }
    Some(offsets)
}

/// Reads the 53 message strings: 54 offsets at 0x407000, Deflate block at
/// 0x4070d8 (1808 bytes -> 4060 here), text in CP866. The 54th offset is the
/// dialog template at 3410, so only the first 53 become strings.
pub fn read_message_table(data: &[u8]) -> Option<Vec<String>> {
    let table = va_to_offset(data, MESSAGE_TABLE_VA)?;
    let block = va_to_offset(data, MESSAGE_BLOCK_VA)?;
    let text_len = read_u32_at(data, va_to_offset(data, MESSAGE_TEXT_LEN_VA)?)? as usize;
    let mut offsets = Vec::with_capacity(MESSAGE_TABLE_ENTRIES);
    for i in 0..MESSAGE_TABLE_ENTRIES {
        offsets.push(read_u32_at(data, table + i * 4)? as usize);
    }
    let raw = data.get(block..block + MESSAGE_BLOCK_LEN)?;
    let out = inflate_raw(raw, MESSAGE_BUFFER)?;
    // The template must follow the text exactly, and nothing may reach the
    // 0xDEAD guard 0x4037a3 puts at 0x152e.
    if text_len != MESSAGE_TEXT_LEN
        || out.len() != MESSAGE_INFLATED
        || out.len() > MESSAGE_SENTINEL_OFFSET
        || offsets.get(MESSAGE_COUNT).copied() != Some(DIALOG_TEMPLATE_OFFSET)
        || offsets.get(MESSAGE_COUNT).copied().map(|o| o + DIALOG_TEMPLATE_LEN) != Some(MESSAGE_INFLATED)
    {
        return None;
    }
    let text = out.get(..text_len)?;
    let mut messages = Vec::with_capacity(MESSAGE_COUNT);
    for off in offsets.into_iter().take(MESSAGE_COUNT) {
        let rest = text.get(off..)?;
        let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
        messages.push(decode_oem(&rest[..end]));
    }
    Some(messages)
}

/// 0x4036af reads `DAT_00407934._1_1_ & 8` before choosing the start of the
/// hashed range. `_1_1_` is byte 1 of the dword, so the test is bit 0x800 of
/// the flags, not bit 0x8 of the first byte.
pub fn crc_covers_pe_headers(flags: u32) -> bool {
    flags & CRC_FROM_PE_HEADERS != 0
}

/// 0x4036af's checksum covers the buffer from `iVar6` to `header_len`, where
/// `iVar6 = 0x403a1a(buffer)` only under bit 0x800; otherwise it is zero.
pub fn crc_start(flags: u32, e_lfanew: usize) -> usize {
    if crc_covers_pe_headers(flags) {
        e_lfanew + 0xf8
    } else {
        0
    }
}

/// The buttons on WinMain 0x403218's pre-window message, evaluated the way the
/// original's expression does: `A & (B & 0xfffffffd) + 4 | 0x2000`, where A is
/// all ones only with flag 0x80000 and B only with 0x100000. So 0x80000 alone
/// gives MB_YESNO + MB_TASKMODAL, and 0x100000 changes that pair into
/// MB_OKCANCEL + MB_TASKMODAL; with 0x80000 clear the message is MB_OK, no
/// matter what 0x100000 says.
pub fn preflight_buttons(flags: u32) -> u32 {
    let a: u32 = if flags & FLAG_PREFLIGHT_YESNO != 0 {
        0xffff_ffff
    } else {
        0
    };
    let b: u32 = if flags & FLAG_PREFLIGHT_OKCANCEL != 0 {
        0xffff_fffd
    } else {
        0
    };
    (a & b.wrapping_add(MB_YESNO)) | MB_TASKMODAL
}

/// WinMain 0x403218 treats IDNO (7) and IDCANCEL (2) from that message as
/// "stop": both branches return 0 before the dialog is created.
pub fn preflight_closes(answer: i32) -> bool {
    answer == IDNO || answer == IDCANCEL
}

/// The stub's own integrity check, exactly as 0x4036af does it: standard
/// CRC-32 over the bytes from `crc_start` to `header_len`, with the four
/// checksum bytes at marker+8 zeroed in the buffer before hashing. The marker
/// itself has to lie inside the covered header: 0x4036af searches only the
/// first `header_len` bytes, and zeroes `marker+8 .. marker+0xb` there.
fn stub_crc(data: &[u8], block_offset: usize, header_len: usize, flags: u32) -> u32 {
    if data.len() < 0x40
        || header_len > data.len()
        || block_offset + 12 > header_len
        || block_offset < 0x40
    {
        return 0;
    }
    let Some(lfanew) = read_u32_at(data, 0x3c).map(|v| v as usize) else {
        return 0;
    };
    let start = crc_start(flags, lfanew);
    let field = block_offset + 8;
    if start > field || field + 4 > header_len {
        return 0;
    }
    let mut crc = crc32_update(0xFFFF_FFFF, &data[start..field]);
    crc = crc32_update(crc, &[0, 0, 0, 0]);
    crc = crc32_update(crc, &data[field + 4..header_len]);
    crc ^ 0xFFFF_FFFF
}

pub fn read_sfx_header(data: &[u8]) -> Option<SfxHeader> {
    // 0x4036af only ever looks inside the bytes it read, i.e. inside
    // `header_len`, and its loop stops at `header_len - 8`. Try each marker
    // candidate against that window instead of taking the first one in the
    // whole file, so a stray marker after the header cannot hide the real one.
    let mut from = 0usize;
    let (block_offset, header_len) = loop {
        let rel = data.get(from..)?.windows(SFX_MARKER.len()).position(|w| w == SFX_MARKER)?;
        let candidate = from + rel;
        let len = data
            .get(candidate + 0x0c..candidate + 0x10)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        if let Some(len) = len {
            if len <= data.len()
                && marker_search_end(len).map(|end| candidate <= end).unwrap_or(false)
                && sfx_crc_fits(len, candidate)
            {
                break (candidate, len);
            }
        }
        from = candidate + 1;
    };
    let word = |offset: usize| -> Option<u32> {
        data.get(block_offset + offset..block_offset + offset + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let crc_stored = word(8)?;
    let flags = word(0x1c)?;
    Some(SfxHeader {
        block_offset,
        crc_stored,
        crc_computed: stub_crc(data, block_offset, header_len, flags),
        header_len,
        payload_start: word(0x10)? as usize,
        eocd_offset: word(0x14)? as usize,
        unpacked_total: word(0x18)? as u64,
        flags,
        expected_entry_rva: va_to_offset(data, EXPECTED_ENTRY_RVA_VA)
            .and_then(|o| read_u32_at(data, o))
            .unwrap_or(0),
        entry_rva: pe_entry_rva(data).unwrap_or(0),
        header_ready: word(0x2a)? as u16,
    })
}

/// Find the raw-data range of the `_winzip_` section in a PE file.
fn pe_section(data: &[u8]) -> Option<(usize, usize, String)> {
    if data.len() < 0x40 || &data[0..2] != b"MZ" {
        return None;
    }
    let lfanew = u32::from_le_bytes(data.get(0x3c..0x40)?.try_into().ok()?) as usize;
    let coff = data.get(lfanew..lfanew + 24)?;
    let nsec = u16::from_le_bytes(coff.get(6..8)?.try_into().ok()?) as usize;
    let opt_size = u16::from_le_bytes(coff.get(20..22)?.try_into().ok()?) as usize;
    let mut off = lfanew + 24 + opt_size;
    for _ in 0..nsec {
        let hdr = data.get(off..off + 40)?;
        let raw_name = &hdr[0..8];
        let name_end = raw_name.iter().position(|b| *b == 0).unwrap_or(8);
        let name = String::from_utf8_lossy(&raw_name[..name_end]).to_string();
        let raw_size = u32::from_le_bytes(hdr[16..20].try_into().ok()?) as usize;
        let raw_ptr = u32::from_le_bytes(hdr[20..24].try_into().ok()?) as usize;
        if name.starts_with("_winzip_") && raw_size > 0 && raw_ptr + raw_size <= data.len() {
            return Some((raw_ptr, raw_size, name));
        }
        off += 40;
    }
    None
}

fn read_entries(data: &[u8], offset: usize) -> Result<Vec<PkgEntry>, String> {
    let slice = data.get(offset..).unwrap_or(&[]);
    let mut archive = ZipArchive::new(Cursor::new(slice))
        .map_err(|e| format!("Архив не читается: {e}"))?;
    let mut entries = Vec::new();
    for i in 0..archive.len() {
        let f = archive.by_index(i).map_err(|e| e.to_string())?;
        entries.push(PkgEntry {
            name: f.name().to_string(),
            size: f.size(),
            is_dir: f.is_dir(),
        });
    }
    Ok(entries)
}

/// 0x401849 builds "X:\" from the first byte of the name and asks
/// GetDriveTypeA. Only DRIVE_UNKNOWN (0) and DRIVE_NO_ROOT_DIR (1) are
/// invalid; a removable, fixed, remote, CD-ROM or RAM disk all pass, even if
/// no medium is inserted. Path::exists would wrongly reject an empty drive.
#[cfg(windows)]
fn drive_is_valid(letter: u8) -> bool {
    extern "system" {
        fn GetDriveTypeA(root_path_name: *const u8) -> u32;
    }
    let root = [letter, b':', b'\\', 0];
    unsafe { GetDriveTypeA(root.as_ptr()) > 1 }
}

#[cfg(not(windows))]
fn drive_is_valid(letter: u8) -> bool {
    let root = format!("{}:\\", letter as char);
    std::path::Path::new(&root).exists()
}

impl Package {
    /// Where the archive can start, in the order the stub tries it: at the
    /// stub's own header length (0x407924), at the `_winzip_` payload, or at
    /// byte 0. Returns the entries and the offset that worked.
    fn try_open(data: &[u8]) -> Option<(usize, Vec<PkgEntry>)> {
        let mut candidates: Vec<usize> = vec![0];
        if let Some(h) = read_sfx_header(data) {
            candidates.push(h.header_len);
        }
        if let Some((ptr, _, _)) = pe_section(data) {
            candidates.push(ptr);
        }
        for offset in candidates {
            if let Ok(entries) = read_entries(data, offset) {
                return Some((offset, entries));
            }
        }
        None
    }

    pub fn load(path: &Path) -> Result<Package, String> {
        let mut data = std::fs::read(path).map_err(|e| format!("Не удалось прочитать файл: {e}"))?;
        // 0x40132a: when a read fails, the stub closes the archive and asks for
        // the next disk of the set, which is the same name with its last
        // extension replaced by ".ZIP" first and ".EXE" second (0x4079b0 /
        // 0x4079b8). The capsule has no disk prompt, so it looks for those two
        // files next to the one it was given and says which one it used.
        let mut volume_from = None;
        let mut hit = Package::try_open(&data);
        if hit.is_none() {
            for second in [false, true] {
                let sibling = volume_path(path, second);
                if sibling == path {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&sibling) else {
                    continue;
                };
                if let Some(found) = Package::try_open(&bytes) {
                    volume_from = Some(sibling.to_string_lossy().to_string());
                    data = bytes;
                    hit = Some(found);
                    break;
                }
            }
        }
        let (offset, entries) = hit.ok_or_else(|| {
            format!(
                "Архив не читается: 0x403fb4 не нашёл ни одного заголовка файла — сообщение №{MSG_DAMAGED}"
            )
        })?;
        let sfx = read_sfx_header(&data);
        let settings = sfx.as_ref().and_then(|h| read_sfx_settings(&data, h));
        let messages = read_message_table(&data);
        let message_offsets = read_message_offsets(&data);
        let section = pe_section(&data);
        let mut note = match &sfx {
            Some(h) => format!("Самораспаковщик: шапка {} Б, флаги {:#x}", h.header_len, h.flags),
            None => match &section {
                Some((_, size, name)) => {
                    format!("Архив найден в секции {name} ({} КБ)", size / 1024)
                }
                None => "Архив ZIP найден внутри файла".to_string(),
            },
        };
        if let Some(disk) = &volume_from {
            note.push_str(&format!(" · взят том {disk} (0x40132a)"));
        }
        let zip_start = match (&sfx, offset) {
            (Some(h), 0) => h.header_len,
            (_, other) => other,
        };
        // 0x401dc7 seeks to DAT_00407924 and 0x403fb4 walks from there.
        let scan = Some(scan_archive(&data, zip_start));
        let mut package = Package {
            data,
            offset,
            zip_start,
            entries,
            note,
            sfx,
            settings,
            messages,
            message_offsets,
            verification: None,
            scan,
            volume_from,
        };
        // Read every entry the way 0x403fb4 -> 0x403d36 -> 0x403a27 does,
        // without writing anything: this is where the method, path, name and
        // CRC rules are actually exercised.
        package.verification = Some(package.verify());
        Ok(package)
    }

    /// One of the original's own message strings (0x40108f). `None` when the
    /// table could not be read or the index is empty, so callers can fall back
    /// to their own wording.
    pub fn message(&self, index: usize) -> Option<&str> {
        self.messages
            .as_ref()?
            .get(index)
            .map(|s| s.as_str())
            .filter(|s| !s.is_empty())
    }

    /// The original's sentence with a substitution, or `fallback`.
    pub fn message_or<'a>(&'a self, index: usize, fallback: &'a str) -> &'a str {
        self.message(index).unwrap_or(fallback)
    }

    pub fn slice(&self) -> &[u8] {
        &self.data[self.offset.min(self.data.len())..]
    }

    pub fn file_count(&self) -> usize {
        self.entries.iter().filter(|e| !e.is_dir).count()
    }

    pub fn total_size(&self) -> u64 {
        self.entries.iter().map(|e| e.size).sum()
    }

    /// Sentences for the interface: the stub's claim against what is actually
    /// in the archive. Each one quotes the address the rule comes from.
    pub fn cross_checks(&self) -> Vec<(bool, String)> {
        let mut out = Vec::new();
        let Some(h) = &self.sfx else {
            out.push((
                false,
                "Блока NMC/SFX в файле нет: это не самораспаковывающийся архив.".into(),
            ));
            return out;
        };
        let crc_text = if h.crc_stored == 0 {
            "Контрольная сумма шапки не задана (поле +8 = 0): 0x402dea тогда не вызывает 0x4036af".to_string()
        } else {
            format!(
                "Контрольная сумма шапки: {:#010x} против {:#010x} (0x4036af, 0x403a1a)",
                h.crc_computed, h.crc_stored
            )
        };
        out.push((h.crc_ok(), crc_text));
        // 0x4036af chooses the first hashed byte from bit 0x800: with it set,
        // 0x403a1a returns e_lfanew + 0xF8; without it, the range starts at
        // the beginning of the header buffer.
        let lfanew = read_u32_at(&self.data, 0x3c).unwrap_or(0) as usize;
        out.push((
            true,
            format!(
                "Начало CRC 0x4036af/0x403a1a: флаг 0x800 {}, поэтому хэш идёт {} — с байта {} до {} (четыре байта суммы по метке+8 обнуляются в буфере)",
                if crc_covers_pe_headers(h.flags) { "включён" } else { "снят" },
                if crc_covers_pe_headers(h.flags) {
                    "от конца PE-заголовков (e_lfanew + 0xF8)"
                } else {
                    "с начала шапки"
                },
                crc_start(h.flags, lfanew),
                h.header_len
            ),
        ));
        // 0x403218 tests the word at 0x407942 (block+0x2A) before it opens the
        // dialog; zero means the header block is incomplete.
        out.push((
            h.header_ready == HEADER_READY,
            format!(
                "Слово готовности 0x407942: {:#06x} — WinMain 0x403218 при нуле показывает сообщение №0 «This is an incomplete self-extractor…» вместо окна",
                h.header_ready
            ),
        ));
        out.push((
            h.header_len == self.zip_start,
            format!(
                "Архив начинается на байте {}: так говорит шапка (0x407924) и первый заголовок файла",
                self.zip_start
            ),
        ));
        out.push((
            h.unpacked_total == self.total_size(),
            format!(
                "Распакованный объём: {} Б по шапке 0x407930, {} Б по каталогу архива",
                h.unpacked_total,
                self.total_size()
            ),
        ));
        // 0x403178: only the entry-point RVA is compared, nothing else. The
        // expected value sits at 0x40794e; a patched stub fails with message 39.
        out.push((
            h.expected_entry_rva == h.entry_rva,
            format!(
                "Точка входа: 0x{:x} в заголовке PE и 0x{:x} в поле 0x40794e — их сверяет 0x403178 (иначе сообщение №39)",
                h.entry_rva, h.expected_entry_rva
            ),
        ));
        // 0x402dea accepts both signatures the central directory can end with.
        let eocd_ok = self
            .data
            .get(h.eocd_offset..h.eocd_offset + 4)
            .map(|b| b == [0x50, 0x4b, 0x05, 0x06] || b == [0x50, 0x4b, 0x05, 0x05])
            .unwrap_or(false);
        out.push((
            eocd_ok,
            format!(
                "Конец каталога на байте {} — подпись PK 05 06 или PK 05 05 {} (0x402dea читает её при запуске)",
                if h.eocd_offset != 0 { h.eocd_offset } else { EOCD_OFFSET },
                if eocd_ok { "на месте" } else { "не найдена" }
            ),
        ));
        out.push((
            h.flag(0x2) && h.flag(0x200) && h.flag(0x800),
            format!(
                "Флаги 0x{:X} (0x407934): 0x2 — перезапись без вопроса (0x403218), 0x200 — тихий режим (0x402511), 0x800 — CRC от конца PE-заголовков (0x4036af); 0x8 — это бит записи ZIP (0x403d36), 0x100 — начальное значение «нужен пароль» (0x403218), 0x10000 в прочитанном коде шапки не используется",
                h.flags
            ),
        ));
        // 0x402511: the timer hides the status line and shows the bar while the
        // counter is below total/3, then kills itself; without a timer the bar
        // is shown straight away.
        let timer = meter_uses_timer(h.eocd_offset, h.flags);
        out.push((
            true,
            if timer {
                format!(
                    "Полоса прогресса (0x402511): таймер {TIMER_ID:#x} заводится с WM_TIMER {WM_TIMER_MESSAGE:#x} каждые {METER_TIMER_MS} мс, потому что конец каталога {0} < {METER_TIMER_MAX_EOCD}; пока счётчик 0x4015a5 меньше {1}/3 = {2} Б, строка «Unzipping %s» скрыта и показана полоса, затем таймер снимается",
                    h.eocd_offset,
                    h.unpacked_total,
                    meter_reveal_threshold(h.unpacked_total)
                )
            } else {
                format!(
                    "Полоса прогресса (0x402511): таймер {TIMER_ID:#x} не заводится (конец каталога {0} ≥ {METER_TIMER_MAX_EOCD} или флаг 0x1000), поэтому полоса показывается сразу, без строки «Unzipping %s»",
                    h.eocd_offset
                )
            },
        ));
        // 0x402511 as it was read again in this session: the exact control ids
        // and messages, not a described bar. The first line covers the meter,
        // the second the buttons and the folder box.
        out.push((
            true,
            format!(
                "Окно 0x402511: полоса {METER_CONTROL:#x} — диапазон {METER_RANGE} (PBM_SETRANGE {PBM_SETRANGE:#x}), старт {METER_START} (PBM_SETPOS {PBM_SETPOS:#x}), чтение — PBM_GETRANGE {PBM_GETRANGE:#x} и PBM_GETPOS {PBM_GETPOS:#x}; окно центрируется SetWindowPos с флагами {DIALOG_CENTER_FLAGS:#x}; 0x4015a5 двигает полосу только при DAT_00407e24 ≠ 0, поэтому при скрытой полосе байты считаются, а позиция нет"
            ),
        ));
        out.push((
            true,
            format!(
                "Кнопки и поле папки 0x402511: Unzip — {BUTTON_UNZIP}, Close — {BUTTON_CLOSE} (тихий режим закрывает окно через WM_COMMAND {WM_COMMAND_MESSAGE:#x} с командой 2); поле {FOLDER_CONTROL:#x} читается как 0x105 байт при EM_SETLIMITTEXT ({EM_SETLIMITTEXT:#x}) = {FOLDER_LIMIT}; флажок {OVERWRITE_CONTROL:#x} — BM_GETCHECK {BM_GETCHECK:#x} и BM_SETCHECK {BM_SETCHECK:#x}; заголовок «%s - %s», при имени длиннее {TITLE_NAME_LIMIT} символов — сообщение №{MSG_LONG_NAME}"
            ),
        ));
        // 0x401ab2: the three possible answers and what each does.
        out.push((
            true,
            format!(
                "Перезапись 0x401ab2: {}; вопрос №{MSG_OVERWRITE} — MB_YESNOCANCEL ({MB_YESNOCANCEL}), Да {IDYES} пишет, Нет {IDNO} пропускает файл, Отмена {IDCANCEL} прекращает распаковку",
                if h.flag(0x2) {
                    "флаг 0x2 включён, вопрос не задаётся"
                } else {
                    "флаг 0x2 снят, существующий файл вызовет вопрос"
                }
            ),
        ));
        // 0x4015a5 only feeds PBM_SETPOS while the bar is revealed; this is
        // what the first tick of the original's own bar would be.
        let visible_at_start = !timer;
        out.push((
            true,
            format!(
                "Начало полосы 0x402511/0x4015a5: {}. Отдельные окна: ошибки — MB_ICONHAND ({MB_ICONHAND:#x}), пятая строка настроек — MB_TASKMODAL ({MB_TASKMODAL:#x})",
                match progress_percent_when_visible(0, h.unpacked_total, visible_at_start) {
                    Some(p) => format!("полоса видна сразу, позиция {p}"),
                    None => "полоса ещё скрыта, позиция не задаётся до порога".to_string(),
                }
            ),
        ));
        // 0x403218's message before the dialog: the fifth settings string,
        // shown with buttons chosen by flags 0x80000 / 0x100000 and always
        // MB_TASKMODAL. This package's fifth string is empty, so no window.
        let preflight = self.settings.as_ref().and_then(|s| s.message.as_ref());
        out.push((
            true,
            format!(
                "Пятое сообщение 0x403218: строка {}. Кнопки по флагам 0x80000/0x100000 — {:#06x} ({} + MB_TASKMODAL {MB_TASKMODAL:#x}); ответы IDNO {IDNO} и IDCANCEL {IDCANCEL} закрывают программу до окна",
                if preflight.is_some() { "задана — окно показывается" } else { "пуста — окна нет" },
                preflight_buttons(h.flags),
                match preflight_buttons(h.flags) & !MB_TASKMODAL {
                    MB_YESNO => "MB_YESNO",
                    MB_OKCANCEL => "MB_OKCANCEL",
                    _ => "MB_OK",
                }
            ),
        ));
        // 0x402511's status line and the messages it swaps in for each state.
        out.push((
            true,
            format!(
                "Строка состояния 0x6d (0x402511): во время записи — №{MSG_UNZIPPING} «Unzipping %s», итог — №{MSG_UNZIPPED_OK} «%d file(s) unzipped successfully», сбой — №{MSG_UNZIP_ABORTED} «Unzip Aborted»; пустое поле папки — №{MSG_NO_FOLDER}, недопустимые символы — №{MSG_BAD_FOLDER}, пустой лицензиат — №{MSG_NOT_LICENSED}"
            ),
        ));
        // 0x403d36 asks for a password only when the record's bit 0x1 is set.
        out.push((
            true,
            format!(
                "Пароль (0x403d36, 0x405575): бит 0x1 записи включает вопрос; пустой ответ — сообщение №{MSG_NO_PASSWORD}, неверный — №{MSG_BAD_PASSWORD}; в этом пакете шифрованных записей нет, ветка не выполняется"
            ),
        ));
        match &self.verification {
            Some(Ok(v)) => out.push((
                v.percent >= 99,
                format!(
                    "Чтение по правилам 0x403fb4: {} файлов, {} байт; счётчик 0x4015a5 видит {} Б (полные блоки по 2048), это {} % и {} обновлений — последний неполный блок оригинал не считает",
                    v.files, v.bytes, v.counted, v.percent, v.updates
                ),
            )),
            Some(Err(e)) => out.push((false, format!("Проверка чтения архива не прошла: {e}"))),
            None => {}
        }
        // 0x403fb4 steps over the archive four bytes at a time and compares
        // each dword with the five signatures 0x402dea writes at 0x408668..
        // 0x403d36 reads 0x1A bytes after a file record, 0x403f09 reads 0x2A
        // after a directory record, 0x403f79 reads 0x12 and skips the
        // comment, "PK00" marks a spanned set, and anything else — including
        // a bare PK 07 08 — is message 31.
        match &self.scan {
            Some(Ok(s)) => out.push((
                s.eocd.is_some() && s.local == self.entries.len() && s.central == self.entries.len(),
                format!(
                    "Обход 0x403fb4: {} записей файлов (0x403d36, 0x1A байт заголовка), {} записей каталога (0x403f09, 0x2A байта), {} меток PK00; конец каталога {} — каталог архива перечисляет {} записей",
                    s.local,
                    s.central,
                    s.spanning,
                    match s.eocd {
                        Some(at) => format!("на байте {at} (0x403f79, 0x12 байт + комментарий)"),
                        None => "не найден".to_string(),
                    },
                    self.entries.len()
                ),
            )),
            Some(Err(e)) => out.push((false, e.clone())),
            None => {}
        }
        // 0x40132a / 0x4014d8: the disk-set rules, and whether this package is
        // a single file. The EOCD words at +4 (this disk), +6 (disk with the
        // directory), +8 (records here) and +10 (records in total) say so.
        let disks = self
            .sfx
            .as_ref()
            .and_then(|h| self.data.get(h.eocd_offset..h.eocd_offset + 12))
            .map(|b| {
                (
                    u16::from_le_bytes([b[4], b[5]]),
                    u16::from_le_bytes([b[6], b[7]]),
                    u16::from_le_bytes([b[8], b[9]]),
                    u16::from_le_bytes([b[10], b[11]]),
                )
            });
        let set = match (disks, &self.volume_from) {
            (Some((disk, with_dir, here, total)), Some(from)) => format!(
                "набор: том {disk} из {total} (каталог на томе {with_dir}, записей здесь {here}); архив взят из соседнего файла {from}"
            ),
            (Some((disk, with_dir, here, total)), None) => format!(
                "это один файл: том {disk} из {total}, каталог на томе {with_dir}, записей здесь {here}"
            ),
            (None, _) => "конец каталога не прочитан".to_string(),
        };
        out.push((
            true,
            format!(
                "Набор дисков (0x40132a, 0x4014d8): при сбое чтения оригинал просит следующий диск, подменяя последнее расширение сначала на {VOLUME_FIRST_EXT}, потом на {VOLUME_SECOND_EXT} (0x4079b0 / 0x4079b8), и принимает том только с меткой «{VOLUME_LABEL_PREFIX} N», где N — число после префикса; вопрос №{MSG_INSERT_DISK} «Please insert disk %d in drive %s.», последний диск — №{MSG_INSERT_LAST}, метка не та — №{MSG_LABEL_MISSING} и №{MSG_BAD_LABEL}, окно в стиле {MB_RETRY_STYLE:#x}. Здесь {set}"
            ),
        ));
        // 0x401c2b: between records the stub pumps messages and offers to stop.
        out.push((
            true,
            format!(
                "Отмена 0x401c2b: между записями PeekMessage разбирает клавиши и кнопки мыши, и при событии в своём окне спрашивает №{MSG_ABORT_QUESTION} «Abort unzip operation?» с кнопками {MB_ABORT_QUESTION_STYLE:#x} (Да/Нет + значок вопроса + вторая кнопка по умолчанию); Да {IDYES} прекращает распаковку, любое другое — продолжает"
            ),
        ));
        if let Some(s) = &self.settings {
            out.push((
                !s.licensee.is_empty(),
                format!(
                    "Свои настройки (0x403858): папка «{}», лицензия «{}»; восьмую строку «{}» оригинал печатает по ключу -info — {} байт, после распаковки {}",
                    s.folder, s.licensee, s.text8, s.compressed, s.inflated
                ),
            ));
            // 0x403218 allocates the buffers 0x403858 copies into: 0x41 for the
            // title, 0x101 for the file and its arguments, 0x202 for the fifth
            // string, 0x204 and 0x200 for strings seven and eight. Folder and
            // licensee are static buffers read with a 0x105 limit.
            let fits = s.title.len() < SETTINGS_TITLE_BUFFER
                && s.open_file.len() < SETTINGS_FILE_BUFFER
                && s.open_args.len() < SETTINGS_FILE_BUFFER
                && s.message.as_ref().map(|m| m.len()).unwrap_or(0) < SETTINGS_MESSAGE_BUFFER
                && s.text7.len() < SETTINGS_TEXT7_BUFFER
                && s.text8.len() < SETTINGS_TEXT8_BUFFER;
            out.push((
                fits,
                format!(
                    "Буферы строк 0x403218/0x403858: заголовок {SETTINGS_TITLE_BUFFER} Б, файл и аргументы {SETTINGS_FILE_BUFFER} Б, пятая строка {SETTINGS_MESSAGE_BUFFER} Б, седьмая {SETTINGS_TEXT7_BUFFER} Б, восьмая {SETTINGS_TEXT8_BUFFER} Б; папка и лицензиат — статические, предел {SETTINGS_STATIC_LIMIT} Б. {}",
                    if fits {
                        "Все строки этого пакета помещаются."
                    } else {
                        "Одна из строк длиннее буфера: оригинал скопировал бы её через lstrcpyA за границу."
                    }
                ),
            ));
            // 0x402dea builds the CRC table with 0x4016e9, then wipes it with
            // 0x401056 when the licensee is empty; 0x401709 would then return
            // the same value for every file and 0x403a27 would fail on the
            // first CRC check (message 30).
            out.push((
                !s.licensee.is_empty(),
                format!(
                    "Таблица CRC-32: {} байт по адресу {:#x} (строит 0x4016e9, читает 0x401709). {}",
                    CRC_TABLE_BYTES,
                    CRC_TABLE_VA,
                    if s.licensee.is_empty() {
                        "Лицензиат пуст, поэтому 0x402dea обнуляет её через 0x401056 — ни один файл не пройдёт проверку 0x403a27 (сообщение №30)."
                    } else {
                        "Лицензиат не пуст, поэтому 0x402dea таблицу не трогает и проверка файлов работает."
                    }
                ),
            ));
        } else {
            out.push((
                false,
                "Блок настроек (смещение 28 160, разбор 0x403858) не распаковался.".into(),
            ));
        }
        match &self.messages {
            Some(m) if m.len() == MESSAGE_COUNT => out.push((
                m[29].contains("Unsupported compression") && m[30].contains("Bad CRC"),
                format!(
                    "Таблица сообщений (0x407000, 0x4037a3): {} смещений, {} строк, 1808 байт сжатого текста, {} байт после распаковки ({} текста + {} шаблона окна); страж 0xDEAD на 0x152E; строка 29 — «{}»",
                    MESSAGE_TABLE_ENTRIES,
                    m.len(),
                    MESSAGE_INFLATED,
                    MESSAGE_TEXT_LEN,
                    DIALOG_TEMPLATE_LEN,
                    m[29]
                ),
            )),
            Some(m) => out.push((
                false,
                format!("В таблице сообщений {} строк вместо {MESSAGE_COUNT}.", m.len()),
            )),
            None => out.push((
                false,
                "Таблицу сообщений (0x407000) прочитать не удалось.".into(),
            )),
        }
        out
    }

    pub fn read_text(&self, file_name: &str) -> Option<String> {        let mut archive = ZipArchive::new(Cursor::new(self.slice())).ok()?;
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).ok()?;
            if f.name().rsplit('/').next() == Some(file_name) {
                let mut bytes = Vec::new();
                f.read_to_end(&mut bytes).ok()?;
                return Some(String::from_utf8_lossy(&bytes).to_string());
            }
        }
        None
    }

    /// Extract every file, dropping the package's own root folder. The limits
    /// and the path rules are the original's: 0x403d36 refuses names over 200
    /// bytes, 0x40176e/0x401877 build paths in 0x105-byte buffers, and a drive
    /// letter from the archive is rejected (0x401877 + 0x401849).
    pub fn extract_to(&self, dest: &Path) -> Result<Unpacked, String> {
        self.walk(dest, true)
    }

    /// Reads every entry with the same rules and CRC check as extraction,
    /// writing nothing; a short virtual root keeps the path limit honest.
    pub fn verify(&self) -> Result<Unpacked, String> {
        self.walk(Path::new("C:\\LBP810"), false)
    }

    fn walk(&self, dest: &Path, write: bool) -> Result<Unpacked, String> {
        if let Some(e) = self.entries.iter().find(|e| e.name.len() > MAX_NAME) {
            return Err(format!(
                "В архиве есть имя длиннее {MAX_NAME} байт ({}): «{}» — 0x403d36, сообщение №50.",
                e.name,
                self.message_or(MSG_NAME_TOO_LONG, "Zip file contains filenames longer than are allowed by Windows")
            ));
        }
        if write {
            std::fs::create_dir_all(dest).map_err(|e| format!("Не удалось создать папку: {e}"))?;
        }
        let mut archive =
            ZipArchive::new(Cursor::new(self.slice())).map_err(|e| e.to_string())?;
        let mut report = Unpacked {
            files: 0,
            bytes: 0,
            replaced: 0,
            counted: 0,
            percent: 0,
            updates: 0,
        };
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).map_err(|e| {
                let text = e.to_string();
                if text.contains("Password required") {
                    // 0x403d36 sees the encrypted bit and asks for a password;
                    // without one the stub prints message 5.
                    format!(
                        "{} — 0x403d36, сообщение №5",
                        self.message_or(MSG_NO_PASSWORD, "No password specified")
                    )
                } else {
                    text
                }
            })?;
            let stored_name = f.name().to_string();
            let raw = stored_name.replace('\\', "/");
            // 0x403d36 treats an entry as a folder when its stored name ends
            // in a slash, not when the ZIP attributes say so.
            let is_dir = stored_name.ends_with('/') || stored_name.ends_with('\\');
            let bytes = raw.as_bytes();
            // 0x401877 hands a name whose second character is ':' to
            // 0x401849, which builds "X:\" and calls GetDriveTypeA; 0 and 1
            // (unknown / no root) abort with message 45.
            if bytes.len() >= 2 && bytes[1] == b':' {
                if !drive_is_valid(bytes[0]) {
                    let drive = format!("{}:", bytes[0] as char);
                    return Err(format!(
                        "{} — 0x401877 / 0x401849, сообщение №45",
                        self.message_or(MSG_BAD_DRIVE, "Drive %s is not a valid drive").replace("%s", &drive)
                    ));
                }
            }
            let rel: PathBuf = raw
                .split('/')
                .filter(|part| !part.is_empty() && *part != "." && *part != "..")
                .skip(1)
                .collect();
            if rel.as_os_str().is_empty() {
                continue;
            }
            let target = dest.join(&rel);
            let target_text = target.to_string_lossy().to_string();
            // 0x40176e and 0x401877 append only while
            // folder + 1 + name < 0x105 (261) bytes: 260 fits, 261 does not.
            if !path_fits(target_text.len()) {
                return Err(format!(
                    "Путь «{target_text}» не влезает в {PATH_BUFFER} байт: «{}» — 0x40176e / 0x401877, сообщения №28 и №32.",
                    self.message_or(MSG_CANT_CREATE, "Can't create output file: %s")
                ));
            }
            if is_dir {
                if write {
                    std::fs::create_dir_all(&target).ok();
                }
                continue;
            }
            // 0x403a27 knows only method 0 (stored) and 8 (deflate); anything
            // else is message 29.
            match f.compression() {
                CompressionMethod::Stored | CompressionMethod::Deflated => {}
                other => {
                    return Err(format!(
                        "Файл «{}»: {} (метод {other:?}) — 0x403a27, сообщение №29.",
                        rel.display(),
                        self.message_or(MSG_UNSUPPORTED_METHOD, "Unsupported compression method")
                    ))
                }
            }
            let existed = write && target.exists();
            // 0x401ab2: the question about an existing file. The capsule
            // extracts into its own folder and answers IDYES, but the rule and
            // the answers are the original's: flag 0x2 writes without asking,
            // IDNO skips one file, IDCANCEL stops the whole unpack.
            let overwrite_allowed = self
                .sfx
                .as_ref()
                .map(|h| h.flag(0x2))
                .unwrap_or(false);
            match overwrite_action(overwrite_allowed, existed, IDYES) {
                OverwriteAction::Write => {}
                OverwriteAction::Skip => continue,
                OverwriteAction::Abort => {
                    return Err(format!(
                        "Распаковка остановлена на «{}»: 0x401ab2 получил IDCANCEL ({IDCANCEL}).",
                        rel.display()
                    ))
                }
            }
            let mut out = if write {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).ok();
                }
                Some(
                    std::fs::File::create(&target)
                        .map_err(|e| format!("Не удалось записать {}: {e}", rel.display()))?,
                )
            } else {
                None
            };
            // The original moves data in 2048-byte pieces (0x403a27).
            let mut buf = vec![0u8; EXTRACT_CHUNK];
            let mut file_bytes = 0u64;
            loop {
                let n = match f.read(&mut buf) {
                    Ok(n) => n,
                    Err(e) => {
                        let text = e.to_string();
                        if text.contains("Invalid checksum") {
                            return Err(format!(
                                "У файла «{}» не сошлась контрольная сумма: «{}» — 0x403a27, сообщение №30.",
                                rel.display(),
                                self.message_or(MSG_BAD_CRC, "ZIP damaged: file %s: Bad CRC")
                            ));
                        }
                        return Err(format!("Не удалось прочитать {}: {e}", rel.display()));
                    }
                };
                if n == 0 {
                    break;
                }
                if let Some(file) = out.as_mut() {
                    file.write_all(&buf[..n])
                        .map_err(|e| format!("Не удалось записать {}: {e}", rel.display()))?;
                }
                report.bytes += n as u64;
                file_bytes += n as u64;
            }
            // 0x4015a5 adds a buffer to the counter only when it is full; the
            // last partial buffer of a file is written by 0x403a27 but never
            // added. So each file counts floor(size / 2048) * 2048 bytes.
            report.counted += file_bytes / EXTRACT_CHUNK as u64 * EXTRACT_CHUNK as u64;
            drop(out);
            if write {
                // 0x401224: the record's DOS date and time go onto the file,
                // after the clamps that function applies.
                let stamp = f.last_modified();
                let dos_time = clamp_dos_time(
                    ((stamp.second() / 2) as u16)
                        | ((stamp.minute() as u16) << 5)
                        | ((stamp.hour() as u16) << 11),
                );
                let dos_date = clamp_dos_date(
                    (stamp.day() as u16)
                        | ((stamp.month() as u16) << 5)
                        | (((stamp.year().saturating_sub(1980)) & 0x7f) << 9),
                );
                apply_dos_time(&target, dos_date, dos_time);
            }
            report.files += 1;
            if existed {
                report.replaced += 1;
            }
        }
        let total = self
            .sfx
            .as_ref()
            .map(|h| h.unpacked_total)
            .unwrap_or_else(|| self.total_size());
        report.updates = report.counted / PROGRESS_STEP;
        report.percent = progress_percent(report.counted, total);
        Ok(report)
    }
}

/// The stub sets the record's date on every file it writes (0x401224 calls
/// 0x4011a3 with a DOS date/time). Here the clamped words go back through
/// SYSTEMTIME and SetFileTime; a failure is not fatal, the file is already out.
#[cfg(windows)]
fn apply_dos_time(path: &Path, dos_date: u16, dos_time: u16) {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }

    extern "system" {
        fn SystemTimeToFileTime(st: *const SystemTime, ft: *mut FileTime) -> i32;
        fn SetFileTime(
            handle: *mut std::ffi::c_void,
            creation: *const FileTime,
            access: *const FileTime,
            write: *const FileTime,
        ) -> i32;
    }

    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    let Ok(file) = std::fs::OpenOptions::new()
        .write(true)
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .open(path)
    else {
        return;
    };
    let st = SystemTime {
        year: 1980 + ((dos_date >> 9) & 0x7f),
        month: (dos_date >> 5) & 0x0f,
        day_of_week: 0,
        day: dos_date & 0x1f,
        hour: dos_time >> 11,
        minute: (dos_time >> 5) & 0x3f,
        second: (dos_time & 0x1f) * 2,
        milliseconds: 0,
    };
    let mut ft = FileTime { low: 0, high: 0 };
    unsafe {
        if SystemTimeToFileTime(&st, &mut ft) != 0 {
            // 0x4011a3 passes the same FILETIME for creation, access and write.
            let _ = SetFileTime(
                file.as_raw_handle() as *mut std::ffi::c_void,
                &ft,
                &ft,
                &ft,
            );
        }
    }
}

#[cfg(not(windows))]
fn apply_dos_time(_path: &Path, _dos_date: u16, _dos_time: u16) {}

/// What each file in the package does. `basis` says where the statement comes
/// from: the INF/export table, or only the file name.
pub fn role_of(name: &str) -> (&'static str, &'static str) {
    match name.to_ascii_uppercase().as_str() {
        "CAP1K.DLL" => ("Драйвер печати (графический модуль)", "INF"),
        "CAP1UIK.DLL" => ("Окна настроек принтера", "INF"),
        "CAP1A.HLP" | "CAP1A.CNT" => ("Справка драйвера (русская)", "INF"),
        "CAPMONK.DLL" => ("Языковой монитор: состояние принтера", "INF"),
        "CAPSMK.DLL" => ("Модуль очереди печати CAPT", "INF"),
        "CAPPTMN.DLL" | "CAP1EMN.DLL" | "CAPRENN.DLL" | "CAP1PMN.DLL" => {
            ("Языковой модуль драйвера", "INF")
        }
        "CAPRPCSK.EXE" => ("Служба обмена заданиями с принтером", "по имени"),
        "CAPPSWK.EXE" => ("Обработчик заданий печати", "по имени"),
        "CAPLPTN.SYS" => ("Драйвер порта LPT (ядро системы)", "INF"),
        "CAP1AHT.BIN" => ("Таблицы полутонов", "по имени"),
        "CAPZWAV.BIN" => ("Данные растрирования", "по имени"),
        "CAP1AAPP.DAT" | "CAP1AINK.DAT" => ("Настройки по умолчанию", "по имени"),
        "CAP1SETK.DLL" => ("Установка параметров драйвера", "по имени"),
        "CAP1UNIK.EXE" => ("Удаление драйвера", "по имени"),
        "CAPAFEN.EXE" | "CAPONN.EXE" => ("Служебная программа установки", "по имени"),
        n if n.ends_with(".INF") => ("Файл установки драйвера", "текст INF"),
        n if n.ends_with(".CAT") => ("Цифровая подпись пакета", "текст INF"),
        n if n.ends_with(".PDF") => ("Документация", "файл"),
        n if n.ends_with(".TXT") => ("Лицензия и примечания", "файл"),
        _ => ("Файл пакета", "файл"),
    }
}

// Facts of the original package, measured once and used in the interface.
// 37 entries and 34 files come from the ZIP central directory; the offsets and
// the unpacked total come from the stub's own header block (0x407918…0x407934)
// and were confirmed against the directory: both say 3 368 567 bytes.
pub const ARCHIVE_ENTRIES: usize = 37;
pub const PACKAGE_FILES: usize = 34;
/// Start of the `_winzip_` payload section (0x407928 = 0x6e00, raw pointer 0x6e00).
pub const PAYLOAD_SECTION_START: usize = 28160;
/// Where the first local file header sits (0x407924 = 0x6e3e): the ZIP proper.
pub const ARCHIVE_OFFSET: usize = 28222;
/// File size minus the archive offset.
pub const ARCHIVE_BYTES: usize = 1_926_594;
/// Sum of the uncompressed sizes (0x407930), which the stub divides by for its
/// progress percentage (0x4015a5).
pub const UNPACKED_BYTES: u64 = 3_368_567;
pub const DEST_DRIVER_DIR: u32 = 66000;
pub const DEST_SPOOL_DIR: u32 = 66002;

pub fn human_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} МБ", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} КБ", bytes / 1024)
    } else {
        format!("{bytes} Б")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The original package on this machine; the test is skipped elsewhere.
    const SAMPLE: &str = r"C:\Users\user\Downloads\LBP-810_R110_V110_Win_x32_RU_7.exe";

    #[test]
    fn reads_and_extracts_the_original_package() {
        let path = Path::new(SAMPLE);
        if !path.exists() {
            return;
        }
        let package = Package::load(path).expect("архив должен читаться");
        assert_eq!(package.entries.len(), ARCHIVE_ENTRIES);
        assert_eq!(package.file_count(), PACKAGE_FILES);

        // The stub's header block, read the way 0x403858 does it.
        let sfx = package.sfx.as_ref().expect("блок NMC/SFX в шапке");
        assert_eq!(sfx.header_len, ARCHIVE_OFFSET);
        assert_eq!(sfx.payload_start, PAYLOAD_SECTION_START);
        assert!(sfx.crc_ok(), "CRC шапки должен совпасть: 0x4036af");
        assert_eq!(sfx.unpacked_total, UNPACKED_BYTES);
        assert_eq!(sfx.flags, 0x10a0a, "флаги этого пакета (0x407934)");
        assert_eq!(sfx.header_ready, HEADER_READY, "слово 0x407942, проверяемое 0x403218");
        assert_eq!(sfx.entry_rva, 0x39d8, "AddressOfEntryPoint из PE-заголовка");
        assert_eq!(
            sfx.expected_entry_rva, 0x39d8,
            "0x403178 сверяет PE+0x28 с полем 0x40794e"
        );
        assert_eq!(MESSAGE_TABLE_ENTRIES, 54);
        assert_eq!(MESSAGE_TEXT_LEN, 3410);
        assert_eq!(DIALOG_TEMPLATE_LEN, 650);
        assert_eq!(MESSAGE_INFLATED, 4060);
        assert_eq!(MESSAGE_SENTINEL_OFFSET, 0x152e);
        assert_eq!(MESSAGE_SENTINEL, 0xdead);
        assert_eq!(package.offset, 0, "каталог архива хранит абсолютные смещения");
        assert_eq!(package.zip_start, ARCHIVE_OFFSET);
        assert_eq!(package.total_size(), UNPACKED_BYTES);
        assert!(package.cross_checks().iter().all(|(ok, _)| *ok));

        // 0x403858: eight strings out of 62 raw-Deflate bytes.
        let s = package.settings.as_ref().expect("блок настроек");
        assert_eq!(s.folder, ".");
        assert_eq!(s.licensee, "Canon Europe Ltd");
        assert_eq!(s.text8, "-win32 -le -auto -d* -overwrite");
        // 0x402dea keeps the CRC table when the licensee is non-empty; 0x4016e9
        // builds 0x400 bytes at 0x407ea0, 0x401056 would wipe them otherwise.
        assert_eq!(CRC_TABLE_VA, 0x407ea0);
        assert_eq!(CRC_TABLE_BYTES, 1024);
        assert!(
            package
                .cross_checks()
                .iter()
                .any(|(ok, text)| *ok && text.contains("0x402dea") && text.contains("0x407ea0")),
            "отчёт должен называть правило лицензиата и адрес таблицы CRC"
        );
        assert_eq!(s.compressed, 62);
        assert_eq!(s.inflated, 56);
        assert!(s.open_file.is_empty());

        // 0x407000 + 0x4037a3: 54 offsets, 53 messages, 1808 -> 4060 bytes
        // (3410 text + 650 dialog template).
        let m = package.messages.as_ref().expect("таблица сообщений");
        assert_eq!(m.len(), MESSAGE_COUNT);
        assert_eq!(m[MSG_NO_PASSWORD], "No password specified");
        assert_eq!(m[7], "NOAUTO");
        assert_eq!(m[9], "AUTO");
        assert_eq!(m[MSG_OVERWRITE], "File %s already exists.  Overwrite file?");
        assert_eq!(m[40], MESSAGE_ABOUT_FORMAT, "сообщение №40 — две строки");
        assert_eq!(m[MSG_UNSUPPORTED_METHOD], "Unsupported compression method");
        assert!(m[MSG_BAD_CRC].starts_with("ZIP damaged: file %s: Bad CRC"));
        assert!(m[MSG_NAME_TOO_LONG].starts_with("Zip file contains filenames longer"));

        // 0x40108f returns base + table[i]; the 54 offsets themselves are the
        // part of the table that says where each message starts.
        let offs = package.message_offsets.as_ref().expect("смещения сообщений");
        assert_eq!(offs.len(), MESSAGE_TABLE_ENTRIES);
        assert_eq!(offs[0], 0, "первое сообщение начинается с нуля");
        assert_eq!(
            offs[53] as usize, DIALOG_TEMPLATE_OFFSET,
            "запись 53 — шаблон окна"
        );
        assert_eq!(
            offs[53] as usize + DIALOG_TEMPLATE_LEN,
            MESSAGE_INFLATED,
            "3410 + 650 = 4060"
        );
        assert_eq!(offs[52], 3323, "последнее сообщение №52");
        for pair in offs.windows(2) {
            assert!(pair[0] < pair[1], "смещения идут по возрастанию");
        }
        assert_eq!(
            offs[7], 367,
            "NOAUTO лежит по смещению 367 в распакованном тексте"
        );
        // 0x403858 + flag 0x10: the sixth string only reaches DAT_00407e4c when
        // the stub flag 0x10 is set, and this package has 0x10A0A (bit clear).
        assert!(!sfx.flag(0x10));
        assert!(s.title.is_empty(), "заголовок окна берётся из №8, а не из настроек");
        assert!(s.text7.is_empty(), "седьмая строка — текст регистрации в About");
        assert!(s.open_args.is_empty());
        assert!(s.message.is_none(), "пятой строки нет, отдельного окна не будет");

        let inf = package.read_text("CAP1ASTK.INF").expect("INF внутри архива");
        assert!(inf.contains("1.10.1.014"));
        assert!(inf.contains("USBPRINT\\CanonLBP-810AC2D"));
        assert!(inf.contains("CAPMONK.DLL"));

        let dest = std::env::temp_dir().join("lbp810-capsule-test");
        let _ = std::fs::remove_dir_all(&dest);
        let report = package.extract_to(&dest).expect("распаковка");
        assert_eq!(report.files, PACKAGE_FILES);
        assert_eq!(report.bytes, UNPACKED_BYTES);
        // 0x4015a5 counts only the full 2048-byte buffers handed over by
        // 0x403a27: 3 336 192 of 3 368 567 bytes, so the stub's own bar ends
        // at 99 %, not 100 %.
        assert_eq!(report.counted, 3_336_192, "0x403a27 + 0x4015a5");
        assert_eq!(report.percent, 99, "0x4015a5: 3336192 из 3368567");
        assert_eq!(report.updates, 50, "0x4015a5: шаг 0x10000");
        assert!(package.verification.as_ref().unwrap().is_ok());
        let dll = dest.join("WinVista").join("CAP1K.DLL");
        assert!(dll.exists());
        assert_eq!(std::fs::metadata(dll).unwrap().len(), 95809);
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn progress_formula_is_the_stubs_two_branches() {
        // 0x4015a5: total < 100 multiplies first, otherwise divides it.
        assert_eq!(progress_percent(50, 80), 62);
        assert_eq!(progress_percent(1_684_283, 3_368_567), 50);
        assert_eq!(progress_percent(0, 0), 0);
    }

    #[test]
    fn path_limit_and_meter_rules_match_0x40176e_and_0x402511() {
        // 0x40176e / 0x401877 compare `folder + 1 + name < 0x105`.
        assert!(path_fits(260), "260 байт ещё влезают");
        assert!(!path_fits(261), "261 байт — уже нет");
        // 0x402511: timer only below 0x80000 and without flag 0x1000.
        assert!(meter_uses_timer(METER_TIMER_MAX_EOCD - 1, 0));
        assert!(!meter_uses_timer(METER_TIMER_MAX_EOCD, 0));
        assert!(!meter_uses_timer(METER_TIMER_MAX_EOCD - 1, 0x1000));
        // WM_TIMER acts while progress < total/3 (integer division).
        assert_eq!(meter_reveal_threshold(3_368_567), 1_122_855);
        assert_eq!(METER_TIMER_MS, 500);
        // This package: EOCD 1 954 529 > 0x80000, so the bar shows at once.
        assert!(!meter_uses_timer(1_954_529, 0x10a0a));
    }

    #[test]
    fn header_window_and_dialog_rules_are_the_stubs_own() {
        // 0x4036af: the loop runs header_len - 7 times, so the last marker
        // start it can try is header_len - 8; the four checksum bytes at +8
        // must still fit inside header_len.
        assert_eq!(marker_search_end(28_222), Some(28_214));
        assert_eq!(marker_search_end(8), Some(0));
        assert_eq!(marker_search_end(7), None);
        assert!(sfx_crc_fits(28_222, 28_210));
        assert!(!sfx_crc_fits(28_222, 28_211));
        // 0x402511 and 0x40412b: timer 0x45/275, range 100 starting at 50.
        assert_eq!(TIMER_ID, 0x45);
        assert_eq!(WM_TIMER_MESSAGE, 0x113);
        assert_eq!((METER_CONTROL, STATUS_CONTROL), (0xc9, 0x6d));
        assert_eq!((METER_RANGE, METER_START), (100, 50));
        assert_eq!((PBM_SETRANGE, PBM_SETPOS), (0x400, 0x402));
        assert_eq!((PBM_GETRANGE, PBM_GETPOS), (0x401, 0x403));
        assert_eq!(EM_SETLIMITTEXT, 0xc5);
        assert_eq!(FOLDER_LIMIT, 0x104);
        // 0x4036af: bit 0x800 (byte 1, bit 3) picks e_lfanew+0xF8; without it
        // the hash starts at the first byte of the header buffer.
        assert!(crc_covers_pe_headers(0x10a0a));
        assert!(!crc_covers_pe_headers(0x202));
        assert_eq!(crc_start(0x10a0a, 0x98), 0x98 + 0xf8);
        assert_eq!(crc_start(0x202, 0x98), 0);
        // 0x403218: buttons of the fifth-string message from flags
        // 0x80000 / 0x100000, always with MB_TASKMODAL; 7 and 2 close it.
        assert_eq!(preflight_buttons(0), 0x2000);
        assert_eq!(preflight_buttons(0x80000), 0x2004);
        assert_eq!(preflight_buttons(0x100000), 0x2000);
        assert_eq!(preflight_buttons(0x180000), 0x2001);
        assert_eq!(preflight_buttons(0x10a0a), 0x2000);
        assert!(preflight_closes(7));
        assert!(preflight_closes(2));
        assert!(!preflight_closes(1));
        assert!(!preflight_closes(6));
        assert_eq!(TITLE_NAME_LIMIT, 0x18);
        assert_eq!((BUTTON_UNZIP, BUTTON_CLOSE), (1, 2));
        // Message box styles and the three answers of 0x401ab2.
        assert_eq!((MB_ICONHAND, MB_TASKMODAL, MB_YESNOCANCEL), (0x10, 0x2000, 3));
        assert_eq!((IDYES, IDNO, IDCANCEL), (6, 7, 2));
        assert_eq!(overwrite_action(true, true, IDNO), OverwriteAction::Write);
        assert_eq!(overwrite_action(false, false, IDCANCEL), OverwriteAction::Write);
        assert_eq!(overwrite_action(false, true, IDYES), OverwriteAction::Write);
        assert_eq!(overwrite_action(false, true, IDNO), OverwriteAction::Skip);
        assert_eq!(overwrite_action(false, true, IDCANCEL), OverwriteAction::Abort);
        // 0x4015a5 turns the counter into a bar position only while the dialog
        // has revealed the bar (DAT_00407e24 != 0).
        assert_eq!(progress_percent_when_visible(1_684_283, 3_368_567, false), None);
        assert_eq!(
            progress_percent_when_visible(1_684_283, 3_368_567, true),
            Some(50)
        );
        // 0x403218 allocates these buffers before 0x403858 copies into them.
        assert_eq!(
            (
                SETTINGS_TITLE_BUFFER,
                SETTINGS_FILE_BUFFER,
                SETTINGS_MESSAGE_BUFFER,
                SETTINGS_TEXT7_BUFFER,
                SETTINGS_TEXT8_BUFFER,
                SETTINGS_STATIC_LIMIT
            ),
            (65, 257, 514, 516, 512, 261)
        );
    }

    #[test]
    fn dos_date_and_time_clamps_match_0x401224() {        // minutes 0x7e0 -> 0x760, hours 0xf800 -> 0xb800, seconds 31 -> 29.
        assert_eq!(clamp_dos_time(0xffff), 0xb800 | 0x760 | 0x1d);
        assert_eq!(clamp_dos_date(0), 1 | 0x20);
        assert_eq!(clamp_dos_date(0xffff), 0x1f | 0x180 | 0xfe00);
    }

    #[test]
    fn report_quotes_the_walk_and_the_disk_rules() {
        let path = Path::new(SAMPLE);
        if !path.exists() {
            return;
        }
        let package = Package::load(path).expect("пакет");
        assert!(package.volume_from.is_none(), "этот пакет — один файл");
        let joined = package
            .cross_checks()
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n");
        // The two lines this session added, with the stub's own numbers.
        assert!(joined.contains("Обход 0x403fb4"), "{joined}");
        assert!(joined.contains("37 записей файлов"), "{joined}");
        assert!(joined.contains("1 954 529") || joined.contains("1954529"), "{joined}");
        assert!(joined.contains("Набор дисков (0x40132a, 0x4014d8)"), "{joined}");
        assert!(joined.contains("PKBACK#"), "{joined}");
        assert!(joined.contains("Abort unzip operation?"), "{joined}");
    }

    #[test]
    fn signature_walk_and_disk_set_rules_are_the_stubs_own() {
        // 0x402dea's table, in the order 0x403fb4 compares it.
        assert_eq!(SIG_LOCAL, [0x50, 0x4b, 0x03, 0x04]);
        assert_eq!(SIG_CENTRAL, [0x50, 0x4b, 0x01, 0x02]);
        assert_eq!(SIG_EOCD, [0x50, 0x4b, 0x05, 0x06]);
        assert_eq!(SIG_EOCD_OLD, [0x50, 0x4b, 0x05, 0x05]);
        assert_eq!(SIG_DESCRIPTOR, [0x50, 0x4b, 0x07, 0x08]);
        assert_eq!(SIG_SPANNING, [0x50, 0x4b, 0x30, 0x30]);
        // Header tails: 0x403d36 / 0x403f09 / 0x403f79.
        assert_eq!((LOCAL_TAIL, CENTRAL_TAIL, EOCD_TAIL), (0x1a, 0x2a, 0x12));
        // A bare data descriptor is not accepted at the top level.
        let descriptor = scan_archive(&SIG_DESCRIPTOR, 0).unwrap_err();
        assert!(descriptor.contains("31"), "{descriptor}");

        let path = Path::new(SAMPLE);
        if !path.exists() {
            return;
        }
        let data = std::fs::read(path).expect("файл пакета");
        let scan = scan_archive(&data, ARCHIVE_OFFSET).expect("обход 0x403fb4");
        assert_eq!(scan.local, ARCHIVE_ENTRIES, "0x403d36 столько раз");
        assert_eq!(scan.central, ARCHIVE_ENTRIES, "0x403f09 столько раз");
        assert_eq!(scan.spanning, 0);
        assert_eq!(scan.eocd, Some(EOCD_OFFSET), "0x403f79");
        // 0x4014d8: only "PKBACK#" plus a number counts as a volume label.
        assert_eq!(volume_number("PKBACK# 12"), Some(12));
        assert_eq!(volume_number("PKBACK#3"), Some(3));
        assert_eq!(volume_number("PKBACK#"), None);
        assert_eq!(volume_number("DATA"), None);
        // 0x40132a: last extension replaced by .ZIP, then .EXE.
        assert_eq!(
            volume_path(Path::new(r"C:\a\setup.exe"), false),
            PathBuf::from(r"C:\a\setup.ZIP")
        );
        assert_eq!(
            volume_path(Path::new(r"C:\a\setup.exe"), true),
            PathBuf::from(r"C:\a\setup.EXE")
        );
        assert_eq!(
            volume_path(Path::new(r"C:\a\set.ext.exe"), false),
            PathBuf::from(r"C:\a\set.ext.ZIP"),
            "заменяется только последняя точка"
        );
    }
}

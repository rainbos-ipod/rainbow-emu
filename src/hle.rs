//! The simulated boot loader: what the flash ROM's loader leaves behind
//! when it starts `osos`, as clicky's `hle_bootloader` does it, plus the
//! `'IsyS'` tag RetailOS 3.1.1 checks for.

use armv4t_emu::{reg, Cpu, Mode};

use crate::board::{Board, IRAM_BASE, SDRAM_BASE};
use crate::ctx::Ctx;
use crate::devices::Dev;

pub struct Image {
    pub name: [u8; 4],
    pub dev_offset: u32,
    pub len: u32,
    pub addr: u32,
    pub entry_offset: u32,
    pub checksum: u32,
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Lists the images in a firmware partition image (format version 3, or 2
/// on the 3G).
/// See http://www.ipodlinux.org/Firmware.html
pub fn parse_firmware(fw: &[u8]) -> Result<Vec<Image>, String> {
    if fw.len() < 0x10c || &fw[0x100..0x104] != b"]ih[" {
        return Err("no \"[hi]\" volume header at 0x100".into());
    }
    let dir = le32(fw, 0x104) as usize + 0x200;
    let version = u16::from_le_bytes([fw[0x10a], fw[0x10b]]);
    if version != 3 && version != 2 {
        return Err(format!("firmware format version {version} is not supported"));
    }
    let mut images = Vec::new();
    for entry in fw.get(dir..).unwrap_or(&[]).chunks_exact(40) {
        if entry[0..4] == [0; 4] {
            break;
        }
        images.push(Image {
            name: le32(entry, 4).to_be_bytes(),
            dev_offset: le32(entry, 12),
            len: le32(entry, 16),
            addr: le32(entry, 20),
            entry_offset: le32(entry, 24),
            checksum: le32(entry, 28),
        });
    }
    Ok(images)
}

/// An image's bytes. The data starts one device sector after `dev_offset`:
/// 0x200 on 512-byte-sector disks and 0x800 on the 5.5G's 2048-byte ones.
/// The sector size is the one whose bytes sum to the image's checksum, as
/// iPod5.5Firm finds it; 0x200 when neither does.
pub fn image_data<'a>(fw: &'a [u8], image: &Image) -> Result<&'a [u8], String> {
    let at = |base: usize| {
        let start = image.dev_offset as usize + base;
        fw.get(start..start + image.len as usize)
    };
    let sums = |d: &[u8]| d.iter().fold(0u32, |a, &b| a.wrapping_add(b as u32)) == image.checksum;
    if let Some(d) = at(0x800).filter(|d| sums(d)) {
        if !at(0x200).is_some_and(sums) {
            return Ok(d);
        }
    }
    let name = String::from_utf8_lossy(&image.name).into_owned();
    at(0x200).ok_or(format!("{name} runs past the end of the file"))
}

/// The device sector size a firmware partition image is laid out for: the
/// image base `image_data` finds for `osos`, 0x800 on the 5.5G's 2048-byte
/// layout and 0x200 everywhere else.
pub fn sector_size(fw: &[u8]) -> usize {
    let Ok(images) = parse_firmware(fw) else { return 0x200 };
    let Some(os) = images.iter().find(|i| &i.name == b"osos") else { return 0x200 };
    match image_data(fw, os) {
        Ok(d) if d.as_ptr() as usize - fw.as_ptr() as usize == os.dev_offset as usize + 0x800 => 0x800,
        _ => 0x200,
    }
}

/// Where the loader leaves the `sysinfo` record, and the tag-and-pointer
/// pair that tells RetailOS where to find it.
pub const SYSINFO_LOC: u32 = 0x4000_ff18;
pub const SYSINFO_TAG: u32 = 0x4001_7f18;
/// RetailOS looks for the tag here instead when the chip ID's second digit
/// is '2' (1.4.1's functions at 0x5fc and 0x944; 3.1.1 has the same test at
/// 0x10fa60): 0x100 bytes below the top of the PP5022's fast RAM, as
/// `SYSINFO_TAG` is below the PP5020's.
pub const SYSINFO_TAG_PP5022: u32 = 0x4001_ff18;
pub const SYSINFO_LEN: u32 = 0x184;
/// Offset of `boardHwSwInterfaceRev` in `sysinfo`.
pub const BOARD_REV_OFFSET: usize = 0x128;
/// Offset of `PolicyFlags` in `sysinfo`, as iPodLinux's loader names the
/// word. 3.1.1 copies `sysinfo` to `0x1039da34` and reads bit 0 of this word
/// at `0x799e8`; set, it caps the volume as on players sold in the EU.
pub const POLICY_FLAGS_OFFSET: usize = 0x138;

/// The `sysinfo` record the loader leaves: the tag, the length, the board
/// revision and, if given, the policy flags. Past the board revision the
/// record is RAM's fill, `0x2d` bytes, so without policy flags bit 0 reads
/// set.
fn sysinfo(board_rev: u32, policy_flags: Option<u32>) -> Vec<u8> {
    let len = if policy_flags.is_some() { POLICY_FLAGS_OFFSET + 4 } else { BOARD_REV_OFFSET + 4 };
    let mut s = vec![0u8; len];
    s[BOARD_REV_OFFSET + 4..].fill(crate::board::RAM_FILL);
    s[0..4].copy_from_slice(b"IsyS");
    s[4..8].copy_from_slice(&SYSINFO_LEN.to_le_bytes());
    s[BOARD_REV_OFFSET..BOARD_REV_OFFSET + 4].copy_from_slice(&board_rev.to_le_bytes());
    if let Some(flags) = policy_flags {
        s[POLICY_FLAGS_OFFSET..].copy_from_slice(&flags.to_le_bytes());
    }
    s
}

/// The fields the Video's 1.3 reads beyond the 4G's: the SDRAM base at
/// `+0x7c` (iPodLinux's `sdram_base`), the hardware revision at `+0x84`
/// (1.3 copies 248 bytes of `sysinfo` at 0x281224 and reads the model from
/// `+0x84` at 0x265164) and the RAM size at `+0xe0` (read at 0x13e8; the
/// offset is from siggifly/ipod-emulator's research/02).
pub const VIDEO_SDRAM_BASE_OFFSET: usize = 0x7c;
pub const VIDEO_HW_REV_OFFSET: usize = 0x84;
pub const VIDEO_RAM_SIZE_OFFSET: usize = 0xe0;

fn video_sysinfo(s: &mut [u8], board_rev: u32) {
    let mut put = |o: usize, v: u32| s[o..o + 4].copy_from_slice(&v.to_le_bytes());
    put(VIDEO_SDRAM_BASE_OFFSET, SDRAM_BASE);
    put(VIDEO_HW_REV_OFFSET, board_rev);
    put(VIDEO_RAM_SIZE_OFFSET, crate::board::SDRAM_SIZE as u32);
}

/// Loads `osos` and sets up both cores and fast RAM as the boot loader would.
pub fn boot(
    fw: &[u8],
    board: &mut Board,
    ctx: &mut Ctx,
    cpu: &mut Cpu,
    cop: &mut Cpu,
    board_rev: u32,
    policy_flags: Option<u32>,
) -> Result<(), String> {
    if board.model.pp5002() {
        return boot_pp5002(fw, board, cpu, cop, board_rev, policy_flags);
    }
    let images = parse_firmware(fw)?;
    let os = images.iter().find(|i| &i.name == b"osos").ok_or("no osos image")?;
    let data = image_data(fw, os)?;
    let at = os.addr.checked_sub(SDRAM_BASE).ok_or("osos does not load into SDRAM")? as usize;
    board.sdram.get_mut(at..at + data.len()).ok_or("osos does not fit in SDRAM")?.copy_from_slice(data);

    *cpu = Cpu::new();
    cpu.reg_set(Mode::User, reg::PC, os.addr + os.entry_offset);
    cpu.reg_set(Mode::User, reg::CPSR, 0xd3);
    *cop = *cpu;
    cpu.reg_set(Mode::Irq, reg::SP, 0x4001_7bfc);

    let mut sysinfo = sysinfo(board_rev, policy_flags);
    if board.model.is_video() {
        video_sysinfo(&mut sysinfo, board_rev);
    }
    let iram = |a: u32| (a - IRAM_BASE) as usize;
    board.iram[iram(SYSINFO_LOC)..iram(SYSINFO_LOC) + sysinfo.len()].copy_from_slice(&sysinfo);
    let tag = if board.model.pp5022() { SYSINFO_TAG_PP5022 } else { SYSINFO_TAG };
    board.iram[iram(tag)..iram(tag) + 4].copy_from_slice(b"IsyS");
    board.iram[iram(tag) + 4..iram(tag) + 8].copy_from_slice(&SYSINFO_LOC.to_le_bytes());

    // The loader enables GPIO A5, the Hold switch.
    board.gpio[0].w32(ctx, 0x00, 0x20);
    Ok(())
}

/// The 3G's loader, as far as 2.3 shows it. In format version 2 an image's
/// data starts at its `devOffset`, with no leading block (ticket 0174). `osos`
/// loads at 0x28000000 and both cores enter at its first word, `b 0x188`, in
/// supervisor mode with interrupts off: the reset code computes where it runs
/// from the PC (`osos+0x194`), copies a stub to fast RAM that maps logical 0
/// to SDRAM, and each core then tells itself apart by `PROCESSOR_ID`
/// (`osos+0x23c`). 2.3 finds `sysinfo` through the same `'IsyS'` tag at
/// 0x40017f18 as the 4G's 3.1.1 (`osos+0x126ef0`, which checks the core's ID
/// first).
fn boot_pp5002(
    fw: &[u8],
    board: &mut Board,
    cpu: &mut Cpu,
    cop: &mut Cpu,
    board_rev: u32,
    policy_flags: Option<u32>,
) -> Result<(), String> {
    use crate::board::Model;
    // parse_firmware checks the header is there before the version is read.
    let images = parse_firmware(fw)?;
    let version = u16::from_le_bytes([fw[0x10a], fw[0x10b]]);
    let os = images.iter().find(|i| &i.name == b"osos").ok_or("no osos image")?;
    let start = os.dev_offset as usize + if version == 2 { 0 } else { 0x200 };
    let data = fw.get(start..start + os.len as usize).ok_or("osos runs past the end of the file")?;
    let base = crate::board::PP5002_SDRAM_BASE;
    let at = os.addr.checked_sub(base).ok_or("osos does not load into SDRAM")? as usize;
    board.sdram.get_mut(at..at + data.len()).ok_or("osos does not fit in SDRAM")?.copy_from_slice(data);
    debug_assert_eq!(board.model, Model::G3);
    board.eide.drive.irq_on_set_multiple = true;

    *cpu = Cpu::new();
    cpu.reg_set(Mode::User, reg::PC, os.addr + os.entry_offset);
    cpu.reg_set(Mode::User, reg::CPSR, 0xd3);
    *cop = *cpu;

    let sysinfo = sysinfo(board_rev, policy_flags);
    let iram = |a: u32| (a - IRAM_BASE) as usize;
    board.iram[iram(SYSINFO_LOC)..iram(SYSINFO_LOC) + sysinfo.len()].copy_from_slice(&sysinfo);
    board.iram[iram(SYSINFO_TAG)..iram(SYSINFO_TAG) + 4].copy_from_slice(b"IsyS");
    board.iram[iram(SYSINFO_TAG) + 4..iram(SYSINFO_TAG) + 8].copy_from_slice(&SYSINFO_LOC.to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sysinfo_holds_the_policy_flags_only_when_given() {
        let plain = sysinfo(0x0005_0013, None);
        assert_eq!(plain.len(), BOARD_REV_OFFSET + 4);
        assert_eq!(&plain[0..8], b"IsyS\x84\x01\0\0");
        assert_eq!(&plain[BOARD_REV_OFFSET..], &0x0005_0013u32.to_le_bytes());
        let flags = sysinfo(0x0005_0013, Some(0));
        assert_eq!(flags.len(), POLICY_FLAGS_OFFSET + 4);
        assert_eq!(&flags[..plain.len()], &plain[..]);
        assert!(flags[plain.len()..POLICY_FLAGS_OFFSET].iter().all(|&b| b == crate::board::RAM_FILL));
        assert_eq!(&flags[POLICY_FLAGS_OFFSET..], &[0; 4]);
    }

    /// A format 2 firmware partition holding one `osos` for the 3G, its data
    /// at its `devOffset` with no leading block, loading at 0x28000000:
    /// 0x00 mov r0, #1; 0x04 ldr r1, =0x28001000; 0x08 str r0, [r1];
    /// 0x0c b 0x0c.
    fn format_2_firmware() -> Vec<u8> {
        let code: [u32; 5] = [0xe3a0_0001, 0xe59f_1004, 0xe581_0000, 0xeaff_fffe, 0x2800_1000];
        let mut fw = vec![0u8; 0x400];
        fw[0x100..0x104].copy_from_slice(b"]ih[");
        fw[0x10a..0x10c].copy_from_slice(&2u16.to_le_bytes());
        let entry = |o: usize, v: u32, fw: &mut Vec<u8>| fw[0x200 + o..0x204 + o].copy_from_slice(&v.to_le_bytes());
        entry(0, u32::from_be_bytes(*b"!ATA"), &mut fw);
        entry(4, u32::from_be_bytes(*b"osos"), &mut fw);
        entry(12, 0x300, &mut fw);
        entry(16, 20, &mut fw);
        entry(20, 0x2800_0000, &mut fw);
        for (i, w) in code.iter().enumerate() {
            fw[0x300 + 4 * i..0x304 + 4 * i].copy_from_slice(&w.to_le_bytes());
        }
        fw
    }

    #[test]
    fn a_short_firmware_file_is_an_error_on_the_3g_not_a_panic() {
        use crate::board::Model;
        use crate::system::{Config, System};
        for len in [0, 0x10a, 0x10b] {
            let fw = vec![0u8; len];
            assert!(System::new(&Config::for_model(Model::G3), &fw, vec![0; 1 << 20]).is_err(), "{len} bytes");
        }
    }

    #[test]
    fn the_3g_loads_a_format_2_image_at_its_dev_offset_and_enters_at_its_first_word() {
        use crate::board::Model;
        use crate::system::{Config, System};
        let mut sys = System::new(&Config::for_model(Model::G3), &format_2_firmware(), vec![0; 1 << 20]).unwrap();
        sys.ctx.quiet = true;
        sys.run(10, None);
        assert_eq!(sys.board.sdram[0x1000], 1);
        assert_eq!(sys.pc(crate::ctx::Core::Cpu), 0x2800_000c);
        assert_eq!(&sys.board.iram[(SYSINFO_TAG - IRAM_BASE) as usize..][..4], b"IsyS");
    }
}

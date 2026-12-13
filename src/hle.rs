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
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Lists the images in a firmware partition image (format version 3).
/// See http://www.ipodlinux.org/Firmware.html
pub fn parse_firmware(fw: &[u8]) -> Result<Vec<Image>, String> {
    if fw.len() < 0x10c || &fw[0x100..0x104] != b"]ih[" {
        return Err("no \"[hi]\" volume header at 0x100".into());
    }
    let dir = le32(fw, 0x104) as usize + 0x200;
    let version = u16::from_le_bytes([fw[0x10a], fw[0x10b]]);
    if version != 3 {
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
        });
    }
    Ok(images)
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
    let images = parse_firmware(fw)?;
    let os = images.iter().find(|i| &i.name == b"osos").ok_or("no osos image")?;
    let start = os.dev_offset as usize + 0x200;
    let data = fw.get(start..start + os.len as usize).ok_or("osos runs past the end of the file")?;
    let at = os.addr.checked_sub(SDRAM_BASE).ok_or("osos does not load into SDRAM")? as usize;
    board.sdram.get_mut(at..at + data.len()).ok_or("osos does not fit in SDRAM")?.copy_from_slice(data);

    *cpu = Cpu::new();
    cpu.reg_set(Mode::User, reg::PC, os.addr + os.entry_offset);
    cpu.reg_set(Mode::User, reg::CPSR, 0xd3);
    *cop = *cpu;
    cpu.reg_set(Mode::Irq, reg::SP, 0x4001_7bfc);

    let sysinfo = sysinfo(board_rev, policy_flags);
    let iram = |a: u32| (a - IRAM_BASE) as usize;
    board.iram[iram(SYSINFO_LOC)..iram(SYSINFO_LOC) + sysinfo.len()].copy_from_slice(&sysinfo);
    let tag = if board.model.pp5022() { SYSINFO_TAG_PP5022 } else { SYSINFO_TAG };
    board.iram[iram(tag)..iram(tag) + 4].copy_from_slice(b"IsyS");
    board.iram[iram(tag) + 4..iram(tag) + 8].copy_from_slice(&SYSINFO_LOC.to_le_bytes());

    // The loader enables GPIO A5, the Hold switch.
    board.gpio[0].w32(ctx, 0x00, 0x20);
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
}

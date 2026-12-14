//! Blank disks for models whose firmware reads its own firmware partition.
//!
//! The Video's 1.3 reads its `rsrc` image (fonts and the BCM2722's program)
//! from the firmware partition on the disk, and before that mounts the data
//! partition, so it needs both. [`video`] builds a disk the way a restored
//! Windows-formatted 5.5G holds one: an MBR whose entries count 2048-byte
//! blocks (1.3 reads the data partition's first block at 512-byte LBA
//! 4 x its start, V), the firmware partition image at block 63, and an empty
//! FAT32 volume with 2048-byte sectors after it.

/// The logical block size of the 5.5G's disk.
pub const VIDEO_BLOCK: usize = 2048;
/// Where the firmware partition starts, in blocks.
pub const VIDEO_FIRMWARE_START: u32 = 63;
/// The firmware partition's length, in bytes: the images and room after them.
pub const VIDEO_FIRMWARE_LEN: usize = 32 << 20;

/// A disk of `size` bytes holding `firmware` (a firmware partition image such
/// as `Firmware-25.6.3`) and an empty FAT32 data partition labelled `IPOD`.
pub fn video(firmware: &[u8], size: usize) -> Result<Vec<u8>, String> {
    let block = VIDEO_BLOCK;
    let fw_start = VIDEO_FIRMWARE_START as usize;
    let fw_blocks = VIDEO_FIRMWARE_LEN / block;
    if firmware.len() > VIDEO_FIRMWARE_LEN {
        return Err(format!("the firmware image is larger than {} bytes", VIDEO_FIRMWARE_LEN));
    }
    let data_start = fw_start + fw_blocks;
    let blocks = size / block;
    // FAT32 needs at least 65,525 clusters.
    if blocks < data_start + 66_000 {
        return Err(format!("a disk of {size} bytes is too small for a FAT32 data partition"));
    }
    let data_blocks = blocks - data_start;
    let mut disk = vec![0u8; blocks * block];

    let entry = |mbr: &mut [u8], i: usize, kind: u8, start: usize, len: usize| {
        let e = &mut mbr[0x1be + 16 * i..0x1ce + 16 * i];
        e[4] = kind;
        e[8..12].copy_from_slice(&(start as u32).to_le_bytes());
        e[12..16].copy_from_slice(&(len as u32).to_le_bytes());
    };
    entry(&mut disk, 0, 0x00, fw_start, fw_blocks);
    entry(&mut disk, 1, 0x0b, data_start, data_blocks);
    disk[0x1fe..0x200].copy_from_slice(&[0x55, 0xaa]);

    disk[fw_start * block..fw_start * block + firmware.len()].copy_from_slice(firmware);
    fat32(&mut disk[data_start * block..], block, data_start as u32);
    Ok(disk)
}

/// Formats `vol` as FAT32 with one sector per cluster, two FATs and an empty
/// root directory in cluster 2. `hidden` is the volume's first sector on the
/// disk.
fn fat32(vol: &mut [u8], sector: usize, hidden: u32) {
    let total = vol.len() / sector;
    let reserved = 32;
    // Each FAT sector maps sector / 4 clusters; grow the FATs until the
    // clusters left over fit in them.
    let mut fat = 1;
    while (total - reserved - 2 * fat) + 2 > fat * sector / 4 {
        fat += 1;
    }
    let put16 = |b: &mut [u8], o: usize, v: u16| b[o..o + 2].copy_from_slice(&v.to_le_bytes());
    let put32 = |b: &mut [u8], o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());

    let boot = &mut vol[..sector];
    boot[0..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
    boot[3..11].copy_from_slice(b"RAINBOW ");
    put16(boot, 0x0b, sector as u16);
    boot[0x0d] = 1;
    put16(boot, 0x0e, reserved as u16);
    boot[0x10] = 2;
    boot[0x15] = 0xf8;
    put16(boot, 0x18, 63);
    put16(boot, 0x1a, 255);
    put32(boot, 0x1c, hidden);
    put32(boot, 0x20, total as u32);
    put32(boot, 0x24, fat as u32);
    put32(boot, 0x2c, 2);
    put16(boot, 0x30, 1);
    put16(boot, 0x32, 6);
    boot[0x40] = 0x80;
    boot[0x42] = 0x29;
    put32(boot, 0x43, 0x5241_494e);
    boot[0x47..0x52].copy_from_slice(b"IPOD       ");
    boot[0x52..0x5a].copy_from_slice(b"FAT32   ");
    boot[0x1fe..0x200].copy_from_slice(&[0x55, 0xaa]);

    let info = &mut vol[sector..2 * sector];
    put32(info, 0, 0x4161_5252);
    put32(info, 0x1e4, 0x6141_7272);
    put32(info, 0x1e8, (total - reserved - 2 * fat - 1) as u32);
    put32(info, 0x1ec, 3);
    put32(info, 0x1fc, 0xaa55_0000);
    vol.copy_within(0..2 * sector, 6 * sector);

    for f in 0..2 {
        let at = (reserved + f * fat) * sector;
        put32(vol, at, 0x0fff_fff8);
        put32(vol, at + 4, 0x0fff_ffff);
        put32(vol, at + 8, 0x0fff_ffff);
    }
    let root = (reserved + 2 * fat) * sector;
    vol[root..root + 11].copy_from_slice(b"IPOD       ");
    vol[root + 11] = 0x08;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_partitions_count_2048_byte_blocks() {
        let fw = vec![0xa5u8; 0x5000];
        let disk = video(&fw, 256 << 20).unwrap();
        assert!(video(&fw, 128 << 20).is_err());
        let word = |o: usize| u32::from_le_bytes(disk[o..o + 4].try_into().unwrap());
        assert_eq!(word(0x1c6), VIDEO_FIRMWARE_START);
        let data = word(0x1d6) as usize;
        assert_eq!(data, 63 + VIDEO_FIRMWARE_LEN / 2048);
        assert_eq!(&disk[63 * 2048..63 * 2048 + 0x5000], &fw[..]);
        let boot = &disk[data * 2048..];
        assert_eq!(&boot[0x52..0x5a], b"FAT32   ");
        assert_eq!(u16::from_le_bytes([boot[0x0b], boot[0x0c]]), 2048);
        let total = u32::from_le_bytes(boot[0x20..0x24].try_into().unwrap()) as usize;
        assert_eq!(data + total, disk.len() / 2048);
        // FAT32 needs at least 65,525 clusters, and the FATs must map them all.
        let fat = u32::from_le_bytes(boot[0x24..0x28].try_into().unwrap()) as usize;
        let clusters = total - 32 - 2 * fat;
        assert!(clusters >= 65_525 && clusters + 2 <= fat * 512);
    }
}

//! Blank disks for models whose firmware reads its own firmware partition.
//!
//! The Video's 1.3 reads its `rsrc` image (fonts and the BCM2722's program)
//! from the firmware partition on the disk, and before that mounts the data
//! partition, so it needs both. [`video`] builds a disk the way a restored
//! Windows-formatted 5.5G holds one: an MBR whose entries count 2048-byte
//! blocks (1.3 reads the data partition's first block at 512-byte LBA
//! 4 x its start, V), the firmware partition image at block 63, and an empty
//! FAT32 volume with 2048-byte sectors after it. The 5G's disk is the same
//! in 512-byte blocks. [`for_video`] fits a disk made for the 4G, such as a
//! testlib library, to either. The 3G's disk is laid out as the 5G's, in
//! 512-byte blocks.

/// The logical block size of the 5.5G's disk.
pub const VIDEO_BLOCK: usize = 2048;
/// The logical block size of the 5G's disk.
pub const VIDEO_5G_BLOCK: usize = 512;
/// Where the firmware partition starts, in blocks.
pub const VIDEO_FIRMWARE_START: u32 = 63;
/// The firmware partition's length, in bytes: the images and room after them.
pub const VIDEO_FIRMWARE_LEN: usize = 32 << 20;

/// A disk of `size` bytes holding `firmware` (a firmware partition image such
/// as `Firmware-25.6.3`) and an empty FAT32 data partition labelled `IPOD`.
pub fn video(firmware: &[u8], size: usize) -> Result<Vec<u8>, String> {
    video_blocks(firmware, size, VIDEO_BLOCK)
}

/// The same disk with `block`-byte blocks: 2048 for the 5.5G, 512 for the 5G.
pub fn video_blocks(firmware: &[u8], size: usize, block: usize) -> Result<Vec<u8>, String> {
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

/// What [`for_video`] did to a disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fitted {
    /// The disk was already laid out in the model's blocks; at most the
    /// firmware went into an empty firmware partition.
    InPlace,
    /// The disk was rebuilt in 2048-byte blocks, so its sectors no longer
    /// match the file it came from.
    Rebuilt,
}

fn le16(b: &[u8], o: usize) -> usize {
    u16::from_le_bytes([b[o], b[o + 1]]) as usize
}

fn le32(b: &[u8], o: usize) -> usize {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize
}

/// Fits `disk`, an MBR disk whose first entry is the firmware partition and
/// whose second is a FAT32 volume, to a Video whose blocks are `block`
/// bytes. A disk already in those blocks keeps its bytes. A 512-byte disk,
/// such as testlib's, gets a 2048-byte copy for the 5.5G: the MBR counts
/// 2048-byte blocks, the firmware partition is at block 63 and the FAT32
/// volume has 2048-byte sectors, holding the same clusters, FAT and files.
/// Either way, a firmware partition without a firmware header (`]ih[` at
/// 0x100) gets `firmware`, which 1.3 reads `rsrc` from.
pub fn for_video(disk: Vec<u8>, firmware: &[u8], block: usize) -> Result<(Vec<u8>, Fitted), String> {
    if disk.len() < 512 || disk[0x1fe..0x200] != [0x55, 0xaa] {
        return Err("the disk has no MBR".into());
    }
    let entry = |i: usize| (le32(&disk, 0x1c6 + 16 * i), le32(&disk, 0x1ca + 16 * i));
    let ((fw_start, fw_len), (data_start, _)) = (entry(0), entry(1));
    let bytes_per_sector = |unit: usize| {
        let at = data_start * unit;
        let boot = disk.get(at..at + 512)?;
        (boot[0x52..0x57] == *b"FAT32" && boot[0x1fe..0x200] == [0x55, 0xaa]).then(|| le16(boot, 0x0b))
    };
    let (mut disk, fitted) = if bytes_per_sector(block) == Some(block) {
        (disk, Fitted::InPlace)
    } else if block == VIDEO_BLOCK && bytes_per_sector(512) == Some(512) {
        let volume = &disk[data_start * 512..];
        (rebuild_2048(volume)?, Fitted::Rebuilt)
    } else {
        return Err(format!("the disk's second partition is not a FAT32 volume in {block}- or 512-byte sectors"));
    };
    let (fw_start, fw_len) = match fitted {
        Fitted::InPlace => (fw_start * block, fw_len * block),
        Fitted::Rebuilt => (VIDEO_FIRMWARE_START as usize * block, VIDEO_FIRMWARE_LEN),
    };
    let part = disk.get_mut(fw_start..fw_start + fw_len).ok_or("the firmware partition runs past the disk's end")?;
    if part.get(0x100..0x104) != Some(b"]ih[") {
        if firmware.len() > part.len() {
            return Err(format!("the firmware image is larger than the {}-byte firmware partition", part.len()));
        }
        part[..firmware.len()].copy_from_slice(firmware);
    }
    Ok((disk, fitted))
}

/// A 2048-byte-block Video disk holding `volume`, a FAT32 volume with
/// 512-byte sectors, re-laid in 2048-byte sectors.
fn rebuild_2048(volume: &[u8]) -> Result<Vec<u8>, String> {
    const OLD: usize = 512;
    let block = VIDEO_BLOCK;
    let boot = &volume[..OLD];
    let (spc, reserved, fats, fat_len, total) =
        (boot[0x0d] as usize, le16(boot, 0x0e), boot[0x10] as usize, le32(boot, 0x24), le32(boot, 0x20));
    let cluster = spc * OLD;
    if cluster % block != 0 || fats == 0 || fat_len == 0 {
        return Err(format!("FAT32 clusters of {cluster} bytes do not fill whole 2048-byte sectors"));
    }
    let old_data = reserved + fats * fat_len;
    let clusters = (total - old_data) / spc;
    let up = |sectors: usize| (sectors * OLD).div_ceil(block);
    // The FSInfo sector and the boot sector's backup keep their numbers, 1 and 6.
    let new_reserved = up(reserved).max(8);
    let new_fat_len = up(fat_len);
    let new_data = new_reserved + fats * new_fat_len;
    let new_total = new_data + clusters * cluster / block;

    let data_start = VIDEO_FIRMWARE_START as usize + VIDEO_FIRMWARE_LEN / block;
    let mut disk = vec![0u8; (data_start + new_total) * block];
    let put32 = |b: &mut [u8], o: usize, v: usize| b[o..o + 4].copy_from_slice(&(v as u32).to_le_bytes());
    let entries = [(0x00, VIDEO_FIRMWARE_START as usize, VIDEO_FIRMWARE_LEN / block), (0x0b, data_start, new_total)];
    for (i, (kind, start, len)) in entries.into_iter().enumerate() {
        disk[0x1c2 + 16 * i] = kind;
        put32(&mut disk, 0x1c6 + 16 * i, start);
        put32(&mut disk, 0x1ca + 16 * i, len);
    }
    disk[0x1fe..0x200].copy_from_slice(&[0x55, 0xaa]);

    let vol = &mut disk[data_start * block..];
    let fsinfo = le16(boot, 0x30);
    for (old, new) in [(0, 0), (fsinfo, 1)] {
        vol[new * block..new * block + OLD].copy_from_slice(&volume[old * OLD..(old + 1) * OLD]);
    }
    let b = &mut vol[..block];
    b[0x0b..0x0d].copy_from_slice(&(block as u16).to_le_bytes());
    b[0x0d] = (cluster / block) as u8;
    b[0x0e..0x10].copy_from_slice(&(new_reserved as u16).to_le_bytes());
    put32(b, 0x1c, data_start);
    put32(b, 0x20, new_total);
    put32(b, 0x24, new_fat_len);
    b[0x30..0x32].copy_from_slice(&1u16.to_le_bytes());
    b[0x32..0x34].copy_from_slice(&6u16.to_le_bytes());
    vol.copy_within(0..2 * block, 6 * block);
    for f in 0..fats {
        let (from, to) = ((reserved + f * fat_len) * OLD, (new_reserved + f * new_fat_len) * block);
        vol[to..to + fat_len * OLD].copy_from_slice(&volume[from..from + fat_len * OLD]);
    }
    let len = clusters * cluster;
    if volume.len() < old_data * OLD + len {
        return Err("the FAT32 volume runs past the disk's end".into());
    }
    vol[new_data * block..new_data * block + len].copy_from_slice(&volume[old_data * OLD..old_data * OLD + len]);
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

    /// A 512-byte disk as testlib lays one out: the firmware partition at 63 and a FAT32 volume with 4 KiB
    /// clusters, 32 reserved sectors and two FATs of `fat` sectors, holding `clusters` clusters.
    fn disk_512(fat: usize, clusters: usize) -> Vec<u8> {
        let (fw_len, reserved) = (80_262, 32);
        let start = 63 + fw_len;
        let total = reserved + 2 * fat + clusters * 8;
        let mut d = vec![0u8; (start + total) * 512];
        for (i, (kind, s, l)) in [(0u8, 63, fw_len), (0x0b, start, total)].into_iter().enumerate() {
            d[0x1c2 + 16 * i] = kind;
            d[0x1c6 + 16 * i..0x1ca + 16 * i].copy_from_slice(&(s as u32).to_le_bytes());
            d[0x1ca + 16 * i..0x1ce + 16 * i].copy_from_slice(&(l as u32).to_le_bytes());
        }
        d[0x1fe..0x200].copy_from_slice(&[0x55, 0xaa]);
        let v = &mut d[start * 512..];
        v[0x0b..0x0d].copy_from_slice(&512u16.to_le_bytes());
        v[0x0d] = 8;
        v[0x0e..0x10].copy_from_slice(&(reserved as u16).to_le_bytes());
        v[0x10] = 2;
        v[0x20..0x24].copy_from_slice(&(total as u32).to_le_bytes());
        v[0x24..0x28].copy_from_slice(&(fat as u32).to_le_bytes());
        v[0x30..0x32].copy_from_slice(&1u16.to_le_bytes());
        v[0x52..0x5a].copy_from_slice(b"FAT32   ");
        v[0x1fe..0x200].copy_from_slice(&[0x55, 0xaa]);
        v[512..516].copy_from_slice(b"RRaA");
        // Marks: the first FAT's entry for cluster 3, the second FAT's last byte, and the clusters' first and last.
        v[reserved * 512 + 12] = 0xc3;
        v[(reserved + 2 * fat) * 512 - 1] = 0xf2;
        let data = (reserved + 2 * fat) * 512;
        v[data] = 0xd0;
        v[data + clusters * 4096 - 1] = 0xd1;
        d
    }

    #[test]
    fn a_512_byte_disk_is_rebuilt_in_2048_byte_blocks_with_the_same_clusters() {
        let fw = vec![0xa5u8; 0x5000];
        let (disk, fitted) = for_video(disk_512(5, 100), &fw, VIDEO_BLOCK).unwrap();
        assert_eq!(fitted, Fitted::Rebuilt);
        let word = |o: usize| u32::from_le_bytes(disk[o..o + 4].try_into().unwrap()) as usize;
        let start = word(0x1d6);
        assert_eq!((word(0x1c6), start), (63, 63 + VIDEO_FIRMWARE_LEN / 2048));
        assert_eq!(&disk[63 * 2048..63 * 2048 + 0x5000], &fw[..]);
        let v = &disk[start * 2048..];
        let half = |o: usize| u16::from_le_bytes([v[o], v[o + 1]]) as usize;
        // 32 reserved 512-byte sectors are 8 of 2048; 5 FAT sectors round up to 2.
        let vword = |o: usize| u32::from_le_bytes(v[o..o + 4].try_into().unwrap()) as usize;
        assert_eq!((half(0x0b), v[0x0d], half(0x0e), vword(0x24)), (2048, 2, 8, 2));
        assert_eq!(vword(0x1c), start, "hidden sectors");
        let total = vword(0x20);
        assert_eq!(total, 8 + 2 * 2 + 100 * 2);
        assert_eq!(word(0x1da), total);
        assert_eq!(disk.len(), (start + total) * 2048);
        assert_eq!(&v[2048..2052], b"RRaA", "FSInfo in sector 1");
        assert_eq!(v[8 * 2048 + 12], 0xc3);
        assert_eq!(v[(8 + 2) * 2048 + 5 * 512 - 1], 0xf2);
        assert_eq!((v[12 * 2048], v[12 * 2048 + 100 * 4096 - 1]), (0xd0, 0xd1));
    }

    #[test]
    fn a_disk_in_the_models_blocks_keeps_its_bytes_and_gains_the_firmware() {
        let fw = vec![0xa5u8; 0x5000];
        let disk = disk_512(5, 100);
        let (fitted_disk, fitted) = for_video(disk.clone(), &fw, VIDEO_5G_BLOCK).unwrap();
        assert_eq!(fitted, Fitted::InPlace);
        assert_eq!(&fitted_disk[63 * 512..63 * 512 + 0x5000], &fw[..]);
        assert_eq!(fitted_disk[63 * 512 + 0x5000..], disk[63 * 512 + 0x5000..]);
        // A firmware partition that already holds firmware keeps it.
        let mut other = fw.clone();
        other[0x100..0x104].copy_from_slice(b"]ih[");
        let (again, _) = for_video(for_video(disk, &other, 512).unwrap().0, &fw, 512).unwrap();
        assert_eq!(&again[63 * 512..63 * 512 + 0x5000], &other[..]);
        // 512-byte clusters do not fill 2048-byte sectors.
        let mut small = disk_512(5, 100);
        small[(63 + 80_262) * 512 + 0x0d] = 1;
        assert!(for_video(small, &fw, VIDEO_BLOCK).is_err());
    }
}
